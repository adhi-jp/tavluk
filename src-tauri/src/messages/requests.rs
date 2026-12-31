//! Capabilities for user-reviewed tools. Their registration never registers an
//! agent on the message desk, refills its budget, or starts a turn.
use super::{
    Service,
    access::{Consent, Request, Reviews},
    available, client,
    questions::{Answer, Card, Delivery, HOLD, Origin, Questions},
    write,
};
use crate::{pty::transport::Key, settings::Watcher, status::State};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashSet},
    fs::File,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use windows::core::GUID;

const MAX_BLOCKED_CODEX_OWNERS: usize = 4096;
const MAX_RETIRED_TURNS: usize = 4096;

pub(crate) enum Event {
    Reviews,
    Questions,
    Ask(Card),
    Withdraw(String),
    Ambiguous(Key),
}

#[derive(Default, Clone, Copy)]
struct Allowed {
    settings: bool,
    replies: bool,
    codex_questions: bool,
}

impl Allowed {
    fn server(self, agent: &str) -> bool {
        self.settings || agent == "codex" && self.codex_questions
    }

    fn tool(self, agent: &str, name: &str) -> bool {
        match name {
            "ask_tavluk" => agent == "codex" && self.codex_questions,
            "read_tavluk_settings" | "change_tavluk_setting" | "create_tavluk_profile" => {
                self.settings
            }
            _ => false,
        }
    }
}

struct Session {
    id: String,
    owner: String,
    consent: Arc<Consent>,
    // Keep a separate generation for pending requests. A terminal interaction
    // can cancel an outstanding approval without changing the session id.
    current: Arc<AtomicBool>,
    questions: Arc<AtomicBool>,
    calls: HashSet<String>,
    uses: BTreeMap<String, String>,
    turn: Option<String>,
    // Reserve a Codex question at admission. A cancellation can swap the
    // questions generation before its worker sees that it must stop.
    unanswered: Option<String>,
}

impl Session {
    fn new(id: &str, owner: &str) -> Self {
        Self {
            id: id.into(),
            owner: owner.into(),
            consent: Arc::default(),
            current: Arc::new(AtomicBool::new(true)),
            questions: Arc::new(AtomicBool::new(true)),
            calls: HashSet::new(),
            uses: BTreeMap::new(),
            turn: None,
            unanswered: None,
        }
    }

    fn cancel_pending(&mut self) {
        Self::invalidate(&mut self.current);
        Self::invalidate(&mut self.questions);
    }

    fn invalidate(valid: &mut Arc<AtomicBool>) {
        valid.store(false, Ordering::Release);
        *valid = Arc::new(AtomicBool::new(true));
    }

    fn cancel(&mut self) {
        self.cancel_pending();
        self.uses.clear();
    }

    fn revoke(&mut self) {
        Self::invalidate(&mut self.questions);
        self.revoke_settings();
    }

    fn revoke_settings(&mut self) {
        Self::invalidate(&mut self.current);
        self.uses.clear();
        self.consent = Arc::default();
    }

    fn claim(&mut self, id: &str) -> bool {
        self.calls.len() < 4096 && self.calls.insert(id.to_string())
    }

    fn answer_returned(&mut self, origin: &Origin) {
        if Arc::ptr_eq(&self.questions, &origin.current)
            && self.unanswered.as_deref() == Some(origin.call.as_str())
        {
            self.unanswered = None;
        }
    }

    fn origin(&self, key: Key, agent: &'static str, call: &str) -> Origin {
        Origin {
            tab: key,
            agent,
            session: self.id.clone(),
            call: call.to_owned(),
            current: self.current.clone(),
        }
    }

    fn question(&self, key: Key, agent: &'static str, call: &str) -> Origin {
        Origin {
            current: self.questions.clone(),
            ..self.origin(key, agent, call)
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.current.store(false, Ordering::Release);
        self.questions.store(false, Ordering::Release);
    }
}

struct Link {
    pid: u32,
    agent: &'static str,
    owner: String,
    file: Arc<File>,
    monitor: thread::Thread,
    saw_agent_state: bool,
    warned: bool,
    // For overlap warnings only. Input can revoke a grant while Codex is
    // still working on the same turn.
    requested_turn: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LinkMode {
    Registered,
    HooksOnly,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum RequestInput {
    Key,
    MaySwitch,
    MayQueue,
    Paste,
    Interrupt,
    Enter,
    NonFinalEnter,
    LineFeed,
    RepeatedLineFeed,
    BracketedPaste,
}

impl RequestInput {
    pub(super) fn is_enter(self) -> bool {
        matches!(self, Self::Enter | Self::NonFinalEnter)
    }
}

enum Submission {
    None,
    Entered(Instant),
    // Busy Enter may repeat the current turn's hook or start another turn
    // later. Its hook can account for the input without granting access.
    Steering {
        at: Instant,
        previous: Option<(String, String)>,
    },
    // A possible menu or navigation key has revoked this Enter. Keep
    // watching for Working or a dedicated cancel before the next Enter.
    Withdrawn(Instant),
    // An interrupt or a user turn without a proof leaves one possible
    // late hook. It can only be retired before another Enter.
    Unconfirmed(Instant),
    // The next hook could identify either of two prompts. No more
    // submissions on this owner, even through an MCP reconnect.
    Ambiguous,
}

enum CodexSwitch {
    None,
    BeforeLink,
    Owner(String),
    // Keep a known, blocked owner distinct from a conversation that has
    // yet to register. This marker lasts until the shell prompt or a new link.
    BlockedOwner {
        // A call on the old pipe may have lost the race with registration.
        // Its PID can trigger one warning, never authorize a request.
        warn_pid: Option<u32>,
    },
}

struct ObservedHook {
    session: String,
    turn: String,
    at: Instant,
}

struct QueueWake {
    thread: String,
    at: Instant,
}

impl QueueWake {
    fn new(thread: &str, at: Instant) -> Self {
        // A malformed target still leaves a wake that cannot be matched.
        Self {
            thread: if thread.len() == 36 { thread } else { "" }.to_owned(),
            at,
        }
    }
}

struct PendingWakes {
    owner: String,
    wakes: Vec<QueueWake>,
    ambiguous: bool,
    saw_shell_prompt: bool,
}

impl PendingWakes {
    fn stop(&mut self) {
        self.ambiguous = true;
        self.wakes.clear();
    }
}

struct UnlinkedTab {
    previous_owner: Option<String>,
}

struct Tab {
    key: Key,
    shell: Option<(u32, bool)>,
    allowed: Allowed,
    state: State,
    link: Option<Link>,
    // A single Codex can keep several MCP clients across /resume and /new.
    // This owner keeps their hook transports alive, never authorizes a call.
    codex_hook_owner: Option<String>,
    session: Option<Session>,
    // UserPromptSubmit may arrive on either side of Working. Both must
    // follow the same accepted Enter before a Codex tool can run.
    submission: Submission,
    // An accepted queue wake can issue the same hook as terminal input.
    // Keep each wake until a fresh hook accounts for it or its owner is blocked.
    wakes: Vec<QueueWake>,
    // The message helper can authorize a wake before the requests helper registers.
    pending_wakes: Option<PendingWakes>,
    unknown_wake_owner: bool,
    // Only the last resolved hook can identify a repeated steering hook.
    // Tool authority stays in the session's confirmed turn.
    observed: Option<ObservedHook>,
    observed_since: Instant,
    switched: CodexSwitch,
    // Tab can queue a prompt whose hook races a wake even after Done.
    // Keep the possibility with the Codex owner in `switched`.
    may_have_queued: bool,
    // Tab after a disconnect can belong to the next owner, even if the last
    // owner briefly reconnects or a delayed shell prompt arrives first.
    unlinked_tab: Option<UnlinkedTab>,
    // A prompt can be submitted before its agent state or requests link is visible.
    early_input: bool,
    shell_launch_available: bool,
    previous_codex_owner: Option<String>,
    // A shell prompt can leave suspended Codex processes alive in this tab.
    blocked_owners: HashSet<String>,
    // This outlives the conversation and any MCP reconnection in this tab.
    retired: HashSet<String>,
}

impl Tab {
    fn new(key: Key, allowed: Allowed) -> Self {
        Self {
            key,
            shell: None,
            allowed,
            state: State::Unknown,
            link: None,
            codex_hook_owner: None,
            session: None,
            submission: Submission::None,
            wakes: Vec::new(),
            pending_wakes: None,
            unknown_wake_owner: false,
            observed: None,
            observed_since: Instant::now(),
            switched: CodexSwitch::None,
            may_have_queued: false,
            unlinked_tab: None,
            early_input: false,
            shell_launch_available: false,
            previous_codex_owner: None,
            blocked_owners: HashSet::new(),
            retired: HashSet::new(),
        }
    }

    fn reset(&mut self) {
        self.retire_turn();
        self.session = None;
        if !self.may_have_queued || !matches!(self.submission, Submission::Ambiguous) {
            self.submission = Submission::None;
        }
        self.forget_observed_hook();
    }

    fn forget_observed_hook(&mut self) {
        self.observed = None;
        self.observed_since = Instant::now();
    }

    fn current_hook(&self, at: Instant) -> bool {
        at >= self.observed_since && self.observed.as_ref().is_none_or(|old| at >= old.at)
    }

    fn observe_hook(&mut self, session: &str, turn: &str, at: Instant) {
        if self.current_hook(at) {
            self.observed = Some(ObservedHook {
                session: session.to_owned(),
                turn: turn.to_owned(),
                at,
            });
        }
    }

    fn prompt(&mut self, at_prompt_start: bool) -> bool {
        if let Some(pending) = &mut self.pending_wakes {
            pending.saw_shell_prompt = true;
        }
        // D and A may both arrive after a new helper has already registered.
        // A link alone does not show that its agent was on screen.
        let link = self.link.as_ref().filter(|link| link.agent == "codex");
        let owner = match (&self.switched, link) {
            (CodexSwitch::Owner(owner), _) => Some(owner.clone()),
            (_, Some(link))
                if link.saw_agent_state
                    || self.session.is_some()
                    || !self.wakes.is_empty()
                    || matches!(self.submission, Submission::Ambiguous) =>
            {
                Some(link.owner.clone())
            }
            _ => None,
        };
        let warn = owner.as_ref().is_some_and(|owner| {
            link.is_some_and(|link| link.owner == *owner && !link.saw_agent_state && !link.warned)
        }) && (matches!(self.submission, Submission::Ambiguous)
            || !self.wakes.is_empty());
        let resolved = owner.is_some() || matches!(self.switched, CodexSwitch::BlockedOwner { .. });
        if let Some(owner) = owner {
            self.previous_codex_owner = Some(owner.clone());
            if self.blocked_owners.len() < MAX_BLOCKED_CODEX_OWNERS {
                self.blocked_owners.insert(owner);
            }
            if link.is_some() {
                self.link = None;
            }
            self.wakes.clear();
        }
        if resolved {
            self.switched = CodexSwitch::None;
            self.may_have_queued = false;
        }
        if self.link.is_none() {
            self.codex_hook_owner = None;
        }
        self.reset();
        self.state = State::Shell;
        self.shell_launch_available = at_prompt_start;
        warn
    }

    fn retire(&mut self, turn: &str) {
        if self.retired.len() < MAX_RETIRED_TURNS {
            self.retired.insert(turn.to_owned());
        }
        if self.retired.len() == MAX_RETIRED_TURNS {
            // Never evict a turn to make room for a new one.
            self.session = None;
            self.submission = Submission::None;
        }
    }

    fn retire_turn(&mut self) {
        if let Some(s) = self.session.as_mut() {
            s.unanswered = None;
            if let Some(turn) = s.turn.take() {
                self.retire(&turn);
            }
        }
    }

    fn end_input(&mut self, interrupt: bool) {
        if let Submission::Entered(at) | Submission::Withdrawn(at) = self.submission {
            self.submission = if self.session.as_ref().is_some_and(|s| s.turn.is_some()) {
                Submission::None
            } else if interrupt || self.active() {
                self.session = None;
                Submission::Unconfirmed(at)
            } else {
                // A menu selection or an empty Enter with no Working report
                // is not by itself evidence of a missing hook.
                Submission::Withdrawn(at)
            };
        }
        self.retire_turn();
    }

    fn stop_codex(&mut self) {
        self.reset();
        self.submission = Submission::Ambiguous;
    }

    fn leave_codex_queue_risk(&mut self) {
        if !self.may_have_queued {
            return;
        }
        if let CodexSwitch::Owner(owner) = &self.switched
            && self.blocked_owners.len() < MAX_BLOCKED_CODEX_OWNERS
        {
            self.blocked_owners.insert(owner.clone());
        }
        self.switched = CodexSwitch::None;
        self.may_have_queued = false;
        if matches!(self.submission, Submission::Ambiguous) {
            self.wakes.clear();
            self.reset();
        }
    }

    fn disconnect_codex(&mut self) {
        self.previous_codex_owner = self.link.as_ref().map(|link| link.owner.clone());
        self.end_input(false);
        self.forget_observed_hook();
        if (!self.wakes.is_empty()
            || matches!(
                self.submission,
                Submission::Steering { .. } | Submission::Unconfirmed(_) | Submission::Ambiguous
            ))
            && let Some(link) = &self.link
        {
            // Keep any unmatched input or wake with the old owner.
            if self.blocked_owners.len() < MAX_BLOCKED_CODEX_OWNERS {
                self.blocked_owners.insert(link.owner.clone());
            }
            self.wakes.clear();
        }
        // An idle Enter followed by a reconnect could be a menu selection.
        // Preserve only the ability to notice a subsequent interrupt.
        if !matches!(self.submission, Submission::Withdrawn(_)) {
            self.submission = Submission::None;
        }
        self.session = None;
        self.link = None;
    }

    fn active(&self) -> bool {
        matches!(self.state, State::Working | State::Blocked)
    }

    fn report(&mut self, state: State) {
        if self.state == state {
            return;
        }
        if let Some(link) = &mut self.link {
            link.saw_agent_state |= is_agent_state(state);
        }

        if !matches!(state, State::Working | State::Blocked) {
            if let Some(link) = &mut self.link {
                link.requested_turn = None;
            }
            if self.active() || !is_agent_state(state) {
                self.forget_observed_hook();
            }
            self.end_input(false);
            if let Some(session) = &mut self.session {
                session.cancel();
            }
        } else if state == State::Blocked && !self.active() {
            self.end_input(false);
        }
        self.state = state;
        if state == State::Working && matches!(self.submission, Submission::Withdrawn(_)) {
            self.end_input(false);
        }
    }

    fn input(&mut self, input: RequestInput) {
        let enter = input.is_enter();
        let line_feed = matches!(
            input,
            RequestInput::LineFeed | RequestInput::RepeatedLineFeed
        );
        let bracketed_paste = input == RequestInput::BracketedPaste;
        if (input == RequestInput::MayQueue || enter || line_feed || bracketed_paste)
            && self
                .link
                .as_ref()
                .is_some_and(|link| link.agent == "codex" && available(&link.file).is_none())
        {
            self.disconnect_codex();
        }
        let active = self.active();
        let may_switch = matches!(
            input,
            RequestInput::MaySwitch
                | RequestInput::MayQueue
                | RequestInput::Paste
                | RequestInput::Interrupt
        );
        let may_queue = input == RequestInput::MayQueue
            && self.allowed.server("codex")
            && match &self.link {
                Some(link) => link.agent == "codex",
                None => {
                    self.session.is_none()
                        && (is_agent_state(self.state)
                            || !self.wakes.is_empty()
                            || self.pending_wakes.is_some()
                            || matches!(
                                self.switched,
                                CodexSwitch::Owner(_) | CodexSwitch::BeforeLink
                            ))
                }
            };
        let unlinked = self.link.is_none() && self.session.is_none();
        let codex = self.allowed.server("codex")
            && (unlinked || self.link.as_ref().is_some_and(|link| link.agent == "codex"));
        let early = matches!(self.state, State::Shell | State::Unknown);
        let shell_launch = unlinked && self.state == State::Shell && self.shell_launch_available;
        let early_paste_or_tab = early
            && !shell_launch
            && (bracketed_paste || input == RequestInput::MayQueue && unlinked);
        let early_return = (enter || line_feed)
            && (unlinked || early)
            && !(shell_launch && matches!(input, RequestInput::Enter | RequestInput::LineFeed));
        let early_input = codex && (early_paste_or_tab || early_return);
        if early_input {
            self.early_input = true;
        }
        if enter || line_feed {
            self.shell_launch_available = false;
        }
        // A requests link for another owner can appear while the wake waits.
        // Input during that registration can still overlap the pending wake.
        if (input == RequestInput::MayQueue || enter || early_input)
            && let Some(pending) = &mut self.pending_wakes
        {
            pending.stop();
        }
        if line_feed || bracketed_paste {
            return;
        }
        if unlinked && may_queue && self.unlinked_tab.is_none() {
            self.unlinked_tab = Some(UnlinkedTab {
                previous_owner: self.previous_codex_owner.clone(),
            });
        }
        // Framed paste revokes requests but cannot switch away from the observed turn.
        if input == RequestInput::Interrupt || may_switch && !active && input != RequestInput::Paste
        {
            self.forget_observed_hook();
        }
        if active || may_switch {
            if let Some(s) = &mut self.session {
                if may_switch {
                    s.revoke();
                } else {
                    // A CLI permission key can intervene between PreToolUse
                    // and the invocation. Only revoke already visible requests.
                    s.cancel_pending();
                }
            }
            if may_switch {
                self.end_input(input == RequestInput::Interrupt);
                let switched = match &self.link {
                    Some(link) if link.agent == "codex" => {
                        Some(CodexSwitch::Owner(link.owner.clone()))
                    }
                    // Agent state may arrive before the MCP helper. A shell
                    // command alone does not establish a conversation.
                    None if self.session.is_none()
                        && matches!(self.switched, CodexSwitch::None | CodexSwitch::BeforeLink)
                        && (is_agent_state(self.state) || may_queue) =>
                    {
                        Some(CodexSwitch::BeforeLink)
                    }
                    _ => None,
                };
                if let Some(switched) = switched {
                    self.switched = switched;
                    // /new can retain the MCP server. Its next confirmation
                    // must get a fresh consent scope even for the same id.
                    self.session = None;
                }
                if may_queue
                    && !unlinked
                    && matches!(
                        self.switched,
                        CodexSwitch::Owner(_) | CodexSwitch::BeforeLink
                    )
                {
                    self.may_have_queued = true;
                    if !self.wakes.is_empty() {
                        self.stop_codex();
                    }
                }
            }
        }
        if !enter || !codex {
            return;
        }
        if !self.wakes.is_empty()
            || matches!(
                self.submission,
                Submission::Steering { .. } | Submission::Unconfirmed(_) | Submission::Ambiguous
            )
        {
            self.stop_codex();
        } else if self.state == State::Working {
            let previous = self
                .observed
                .as_ref()
                .map(|hook| (hook.session.clone(), hook.turn.clone()));
            self.end_input(false);
            if matches!(self.submission, Submission::Unconfirmed(_)) {
                self.stop_codex();
            } else {
                self.submission = Submission::Steering {
                    at: Instant::now(),
                    previous,
                };
            }
        } else if !active && is_agent_state(self.state) {
            // In Blocked, Enter can answer a CLI permission in the current turn.
            self.retire_turn();
            self.forget_observed_hook();
            self.submission = Submission::Entered(self.observed_since);
        }
    }

    fn wake_for(&mut self, owner: Option<&str>, thread: &str, at: Instant) {
        if !self.allowed.server("codex") || self.unknown_wake_owner {
            return;
        }
        let Some(owner) = owner else {
            self.unknown_wake_owner = true;
            if self.link.as_ref().is_some_and(|link| link.agent == "codex") {
                self.stop_codex();
            }
            return;
        };
        let live_link = self
            .link
            .as_ref()
            .is_some_and(|link| available(&link.file).is_some());
        if !live_link && self.link.as_ref().is_some_and(|link| link.agent == "codex") {
            self.disconnect_codex();
        }
        if self.blocked_owners.contains(owner) {
            return;
        }
        let same_link = live_link
            && self
                .link
                .as_ref()
                .is_some_and(|link| link.agent == "codex" && link.owner == owner);
        if let Some(old) = self.pending_wakes.take_if(|pending| {
            self.blocked_owners.contains(&pending.owner)
                || (!live_link || same_link) && pending.saw_shell_prompt && pending.owner != owner
        }) && self.blocked_owners.len() < MAX_BLOCKED_CODEX_OWNERS
        {
            self.blocked_owners.insert(old.owner);
        }
        if same_link {
            self.wake(thread, at);
            return;
        }
        if live_link
            || self
                .pending_wakes
                .as_ref()
                .is_some_and(|pending| pending.owner != owner)
        {
            if self.blocked_owners.len() < MAX_BLOCKED_CODEX_OWNERS {
                self.blocked_owners.insert(owner.to_owned());
            }
            return;
        }
        if self.blocked_owners.len() >= MAX_BLOCKED_CODEX_OWNERS {
            return;
        }
        let ambiguous = self.active()
            || !matches!(self.submission, Submission::None)
            || self.unlinked_tab.is_some()
            || self.early_input
            || self.may_have_queued
                && matches!(&self.switched, CodexSwitch::Owner(previous) if previous == owner);
        let pending = self.pending_wakes.get_or_insert_with(|| PendingWakes {
            owner: owner.to_owned(),
            wakes: Vec::new(),
            ambiguous: false,
            saw_shell_prompt: false,
        });
        pending.saw_shell_prompt = false;
        if ambiguous || pending.wakes.len() >= MAX_RETIRED_TURNS {
            pending.stop();
        } else if !pending.ambiguous {
            pending.wakes.push(QueueWake::new(thread, at));
        }
    }

    fn bind_codex_queue(&mut self, owner: &str) {
        if let Some(tab) = &self.unlinked_tab {
            self.switched = CodexSwitch::Owner(owner.to_owned());
            self.may_have_queued = true;
            if tab.previous_owner.as_deref() != Some(owner) {
                self.unlinked_tab = None;
            }
        }
        if let Some(pending) = self.pending_wakes.take_if(|pending| pending.owner == owner) {
            if pending.ambiguous
                || self.may_have_queued
                || self.early_input
                || !matches!(self.submission, Submission::None)
            {
                self.stop_codex();
            } else {
                if let Some(wake) = pending.wakes.last() {
                    self.observed = None;
                    self.observed_since = self.observed_since.max(wake.at);
                }
                self.wakes = pending.wakes;
            }
        }
    }

    fn wake(&mut self, thread: &str, at: Instant) {
        if !self.allowed.server("codex")
            || self.link.as_ref().is_some_and(|link| link.agent != "codex")
            || self.link.is_none() && self.session.is_some()
        {
            return;
        }
        // An input or its hook can overtake the screen report between the
        // last Done check and this wake. A queued prompt could then consume
        // the wake's hook slot and leave the automatic turn unidentified.
        if self.may_have_queued
            || self.early_input
            || self.active()
            || !matches!(self.submission, Submission::None)
            || self.wakes.len() >= MAX_RETIRED_TURNS
        {
            self.stop_codex();
            return;
        }
        if let Some(s) = &mut self.session {
            s.cancel();
        }
        self.end_input(false);
        self.observed = None;
        self.observed_since = at;
        self.wakes.push(QueueWake::new(thread, at));
    }

    fn start_claude(&mut self, session: &str, owner: &str, source: &str) -> bool {
        if self
            .link
            .as_ref()
            .is_some_and(|l| l.agent != "claude" || l.owner != owner)
        {
            return false;
        }
        if let Some(current) = &self.session {
            if current.owner != owner {
                return false;
            }
            if source == "startup" && current.id != session {
                return false;
            }
        }
        self.leave_codex_queue_risk();
        self.submission = Submission::None;
        self.forget_observed_hook();
        self.session = Some(Session::new(session, owner));
        true
    }

    fn end_claude(&mut self, session: &str, owner: &str) {
        if self
            .session
            .as_ref()
            .is_some_and(|s| s.id == session && s.owner == owner)
        {
            self.reset();
        }
    }

    fn claude(&mut self, r: &Value) -> Option<&mut Session> {
        let s = self.session.as_mut()?;
        (r["session"] == s.id && r["owner"] == s.owner).then_some(s)
    }

    fn confirm_turn(&mut self, pid: u32, r: &Value, started: Instant) {
        let current = self.current_hook(started);
        let Some(link) = &mut self.link else { return };
        if link.pid != pid
            || link.agent != "codex"
            || r["agent"] != "codex"
            || !self.allowed.server("codex")
            || self.unknown_wake_owner
        {
            return;
        }
        let (Some(id), Some(turn)) = (codex_id(&r["session"]), codex_id(&r["turn"])) else {
            return;
        };
        if let Submission::Steering {
            at,
            previous: Some((session, previous)),
        } = &self.submission
            && started >= *at
            && session == id
            && previous == turn
        {
            self.submission = Submission::None;
            return;
        }
        if self.retired.contains(turn) || self.retired.len() == MAX_RETIRED_TURNS {
            return;
        }
        // A queued turn can start without Done, even if a wake has already
        // stopped requests. Its hook can end the warning without granting access.
        if current {
            link.requested_turn.take_if(|old| old != turn);
        }
        if matches!(self.submission, Submission::Ambiguous) {
            return;
        }
        if !self.wakes.is_empty() {
            if let Some(i) = self
                .wakes
                .iter()
                .rposition(|wake| wake.at <= started && wake.thread.eq_ignore_ascii_case(id))
            {
                let wake = self.wakes.remove(i);
                if wake.at >= self.observed_since {
                    self.observe_hook(id, turn, started);
                }
                if self.session.as_ref().is_some_and(|s| s.id != id) {
                    self.session = None;
                }
            }
            self.retire(turn);
            return;
        }
        if let Submission::Steering { at, .. }
        | Submission::Unconfirmed(at)
        | Submission::Withdrawn(at) = self.submission
        {
            // A withdrawal can precede the first hook. Its identity may
            // explain a later repeat, but cannot authorize a request.
            if at >= self.observed_since {
                self.observe_hook(id, turn, started);
                if started < at
                    && let Submission::Steering { previous, .. } = &mut self.submission
                    && let Some(hook) = &self.observed
                {
                    // A queued hook can be read before Enter but processed
                    // after it. Only a later repeat can account for Enter.
                    *previous = Some((hook.session.clone(), hook.turn.clone()));
                }
            }
            if started >= at {
                self.submission = Submission::None;
                if self.session.as_ref().is_some_and(|s| s.id != id) {
                    self.session = None;
                }
            }
            self.retire(turn);
            return;
        }
        if !matches!(self.submission, Submission::Entered(at) if started >= at) {
            if self.session.as_ref().and_then(|s| s.turn.as_deref()) == Some(turn) {
                self.reset();
            } else if matches!(self.submission, Submission::None) {
                // A prompt queued with Tab can start without an intervening Done.
                // Its repeated hook can account for steering, never a tool call.
                self.observe_hook(id, turn, started);
            }
            self.retire(turn);
            return;
        }
        let s = self
            .session
            .get_or_insert_with(|| Session::new(id, &link.owner));
        if s.id != id || s.owner != link.owner || s.turn.as_deref().is_some_and(|t| t != turn) {
            if s.turn.is_some() {
                self.stop_codex();
            } else {
                self.reset();
            }
            self.retire(turn);
            return;
        }
        // A repeated hook must not grant another question or revive a
        // cancelled call. Only this hook can set the turn.
        if s.turn.is_none() {
            s.turn = Some(turn.to_owned());
            self.early_input = false;
            self.observe_hook(id, turn, started);
        }
    }

    fn admit(
        &mut self,
        pid: u32,
        r: &Value,
        warn: &mut Option<Key>,
    ) -> Option<(Origin, Arc<Consent>)> {
        if !self.active() {
            return None;
        }
        let key = self.key;
        let call = identifier(&r["call"])?;
        let tool = r["tool"].as_str()?;
        let Some(link) = self.link.as_mut() else {
            if let CodexSwitch::BlockedOwner { warn_pid } = &mut self.switched
                && *warn_pid == Some(pid)
                && r["agent"] == "codex"
                && r["user_turn"] == true
                && self.allowed.tool("codex", tool)
                && codex_id(&r["session"]).is_some()
                && codex_id(&r["turn"]).is_some()
            {
                *warn_pid = None;
                *warn = Some(key);
            }
            return None;
        };
        let agent = link.agent;
        if link.pid != pid || r["agent"] != agent || available(&link.file).is_none() {
            return None;
        }
        if !self.allowed.tool(agent, tool) {
            return None;
        }
        let session = match agent {
            "codex" => {
                let id = codex_id(&r["session"])?;
                let turn = codex_id(&r["turn"])?;
                if r["user_turn"] != true {
                    return None;
                }
                let stopped =
                    self.unknown_wake_owner || matches!(self.submission, Submission::Ambiguous);
                if !stopped
                    && (self.retired.contains(turn) || self.retired.len() == MAX_RETIRED_TURNS)
                {
                    return None;
                }
                if stopped
                    || matches!(self.submission, Submission::Entered(_))
                        && self.session.as_ref().is_none_or(|s| s.turn.is_none())
                {
                    if !link.warned {
                        link.warned = true;
                        link.requested_turn = None;
                        *warn = Some(key);
                    }
                    return None;
                }
                if !self.wakes.is_empty() || matches!(self.submission, Submission::Steering { .. })
                {
                    return None;
                }
                if !matches!(self.submission, Submission::Entered(_)) {
                    self.retire(turn);
                    return None;
                }
                let s = self.session.as_mut()?;
                if s.turn.as_deref()? != turn || s.id != id || s.owner != link.owner {
                    self.reset();
                    self.retire(turn);
                    return None;
                }
                if tool == "ask_tavluk" && s.unanswered.is_some() {
                    return None;
                }
                s
            }
            "claude" => {
                let s = self.session.as_mut()?;
                if s.owner != link.owner || s.uses.remove(call).as_deref() != Some(tool) {
                    return None;
                }
                s
            }
            _ => return None,
        };
        if !session.claim(call) {
            return None;
        }
        if agent == "codex" {
            link.requested_turn.clone_from(&session.turn);
        }
        let origin = if tool == "ask_tavluk" {
            session.unanswered = Some(call.to_owned());
            session.question(key, agent, call)
        } else {
            session.origin(key, agent, call)
        };
        Some((origin, session.consent.clone()))
    }
}

fn is_agent_state(state: State) -> bool {
    !matches!(state, State::Unknown | State::Shell)
}

fn codex_id(v: &Value) -> Option<&str> {
    let id = v.as_str()?;
    (id.len() == 36
        && id.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            _ => matches!(b, b'0'..=b'9' | b'a'..=b'f'),
        }))
    .then_some(id)
}

fn identifier(v: &Value) -> Option<&str> {
    v.as_str()
        .filter(|s| !s.is_empty() && s.len() <= 160 && s.bytes().all(|c| c.is_ascii_graphic()))
}

#[derive(Default)]
struct Tabs {
    enabled: Allowed,
    tabs: BTreeMap<String, Tab>,
}

impl Tabs {
    fn update(&mut self, key: Key, f: impl FnOnce(&mut Tab)) {
        if let Some(tab) = self.tabs.values_mut().find(|t| t.key == key) {
            f(tab);
        }
    }
}

type Notify = Box<dyn Fn(Event) + Send + Sync>;
pub(super) struct Requests {
    dir: PathBuf,
    tabs: Mutex<Tabs>,
    pub(super) reviews: Reviews,
    pub(super) questions: Questions,
    pub(super) notify: OnceLock<Notify>,
}

impl Requests {
    pub fn new(dir: &Path) -> Self {
        Self {
            dir: dir.to_owned(),
            tabs: Mutex::default(),
            reviews: Reviews::default(),
            questions: Questions::default(),
            notify: OnceLock::new(),
        }
    }

    pub fn event(&self, event: Event) {
        if let Some(notify) = self.notify.get() {
            notify(event);
        }
    }

    pub fn configure(&self, settings: bool, replies: bool, codex_questions: bool) {
        let mut table = self.tabs.lock().unwrap();
        table.enabled = Allowed {
            settings,
            replies,
            codex_questions,
        };
        table.tabs.retain(|_, tab| {
            let codex = tab.link.as_ref().is_some_and(|l| l.agent == "codex");
            if let Some(session) = &mut tab.session {
                if tab.allowed.settings && !settings {
                    session.revoke_settings();
                }
                if codex && tab.allowed.codex_questions && !codex_questions
                    || !codex && tab.allowed.replies && !replies
                {
                    Session::invalidate(&mut session.questions);
                }
            }
            // A tab can lose a capability at runtime. Only a new launch can gain one.
            tab.allowed.settings &= settings;
            tab.allowed.replies &= replies;
            tab.allowed.codex_questions &= codex_questions;
            if tab
                .link
                .as_ref()
                .is_some_and(|l| !tab.allowed.server(l.agent))
            {
                tab.link = None;
                if codex {
                    // Replies may keep the tab alive for a Claude SessionStart.
                    tab.reset();
                }
            }
            tab.allowed.settings || tab.allowed.replies || tab.allowed.codex_questions
        });
    }

    pub fn open(&self, key: Key, name: &str) -> Option<String> {
        let mut table = self.tabs.lock().ok()?;
        let enabled = table.enabled;
        if !enabled.settings && !enabled.replies && !enabled.codex_questions {
            return None;
        }
        let token = format!("{:032x}", GUID::new().ok()?.to_u128());
        let flags = format!(
            "{}{}{}",
            if enabled.settings { "s" } else { "" },
            if enabled.replies { "r" } else { "" },
            if enabled.codex_questions { "q" } else { "" }
        );
        let address = format!("{token},{name},{flags}");
        table.tabs.insert(token, Tab::new(key, enabled));
        Some(address)
    }

    pub fn shell(&self, key: Key, pid: u32, wsl: bool) {
        self.tabs
            .lock()
            .unwrap()
            .update(key, |tab| tab.shell = Some((pid, wsl)));
    }

    fn top_level(&self, token: &str, pid: u32, r: &Value) -> bool {
        let Some((shell, wsl)) = self
            .tabs
            .lock()
            .unwrap()
            .tabs
            .get(token)
            .and_then(|tab| tab.shell)
        else {
            return false;
        };
        let Some(owner) = identifier(&r["owner"]) else {
            return false;
        };
        if wsl {
            // The WSL entry point checks the Linux shell and foreground group.
            return owner.starts_with("l:");
        }
        let Some((claimed, _)) = owner.strip_prefix("w:").and_then(|s| s.split_once(':')) else {
            return false;
        };
        let Ok(family) = crate::pty::parents() else {
            return false;
        };
        let Some(&agent) = family.get(&pid) else {
            return false;
        };
        if claimed.parse::<u32>() != Ok(agent) {
            return false;
        }
        let Some(&parent) = family.get(&agent) else {
            return false;
        };
        if parent == shell {
            return true;
        }
        // The npm launcher for Codex starts the native binary via Node.
        r["agent"] == "codex"
            && family.get(&parent) == Some(&shell)
            && crate::holders::image(parent).is_some_and(|path| {
                path.file_name()
                    .is_some_and(|name| name.eq_ignore_ascii_case("node.exe"))
            })
    }

    pub fn close(&self, key: Key) {
        self.tabs
            .lock()
            .unwrap()
            .tabs
            .retain(|_, tab| tab.key != key);
    }

    pub fn report(&self, key: Key, state: State) {
        self.tabs
            .lock()
            .unwrap()
            .update(key, |tab| tab.report(state));
    }

    pub fn prompt(&self, key: Key, at_prompt_start: bool) {
        let mut warn = false;
        self.tabs
            .lock()
            .unwrap()
            .update(key, |tab| warn = tab.prompt(at_prompt_start));
        if warn {
            self.event(Event::Ambiguous(key));
        }
    }

    pub fn input(&self, key: Key, input: RequestInput) {
        self.tabs
            .lock()
            .unwrap()
            .update(key, |tab| tab.input(input));
    }

    pub(super) fn wake(&self, key: Key, owner: Option<&str>, thread: &str) {
        self.tabs
            .lock()
            .unwrap()
            .update(key, |tab| tab.wake_for(owner, thread, Instant::now()));
    }

    pub fn expire(&self) {
        if self.questions.expire(Instant::now()) {
            self.event(Event::Questions)
        }
    }

    pub fn submit(&self, id: &str, answer: Answer) -> &'static str {
        let state = self.questions.reserve(id, answer, Instant::now());
        if state == "accepted" {
            self.event(Event::Questions)
        }
        state
    }

    fn confirm_turn(&self, token: &str, pid: u32, r: &Value, started: Instant) {
        let pipe = {
            let table = self.tabs.lock().unwrap();
            let Some(link) = table.tabs.get(token).and_then(|t| t.link.as_ref()) else {
                return;
            };
            if link.pid != pid || link.agent != "codex" {
                return;
            }
            link.file.clone()
        };
        // Never wait on the pipe with the table locked. Recheck the exact
        // registration in case its reader has already removed it.
        if available(&pipe) == Some(0)
            && let Some(tab) = self.tabs.lock().unwrap().tabs.get_mut(token)
            && tab
                .link
                .as_ref()
                .is_some_and(|l| Arc::ptr_eq(&pipe, &l.file))
        {
            tab.confirm_turn(pid, r, started);
        }
    }

    fn caller(&self, token: &str, pid: u32, r: &Value) -> Option<(Origin, Arc<Consent>)> {
        let mut warning = None;
        let result = self
            .tabs
            .lock()
            .ok()?
            .tabs
            .get_mut(token)?
            .admit(pid, r, &mut warning);
        if let Some(key) = warning {
            self.event(Event::Ambiguous(key));
        }
        result
    }

    fn edit_allowed(&self, token: &str, pid: u32, origin: &Origin) -> bool {
        let table = self.tabs.lock().unwrap();
        let Some(tab) = table.tabs.get(token) else {
            return false;
        };
        tab.allowed.settings
            && tab.active()
            && origin.current.load(Ordering::Acquire)
            && tab
                .link
                .as_ref()
                .is_some_and(|l| l.pid == pid && available(&l.file).is_some())
            && tab
                .session
                .as_ref()
                .is_some_and(|s| Arc::ptr_eq(&s.current, &origin.current))
    }

    fn register(&self, token: &str, pid: u32, r: &Value, pipe: Arc<File>) -> bool {
        let agent = match r["agent"].as_str() {
            Some("claude") => "claude",
            Some("codex") => "codex",
            _ => return false,
        };
        let Some(owner) = identifier(&r["owner"]) else {
            return false;
        };
        let mut table = self.tabs.lock().unwrap();
        let Some(tab) = table.tabs.get_mut(token) else {
            return false;
        };
        if !tab.allowed.server(agent) || agent == "codex" && tab.unknown_wake_owner {
            return false;
        }
        if let Some(link) = tab.link.as_ref().filter(|l| available(&l.file).is_some()) {
            // A Codex /new or /resume can leave both servers running under
            // the same parent. Neither PID nor arrival order identifies the
            // foreground conversation. Enter must not restore the old grant.
            if agent == "codex"
                && link.agent == agent
                && link.owner == owner
                && matches!(&tab.switched, CodexSwitch::Owner(switched) if switched == owner)
            {
                let key = tab.key;
                // Ordinary input such as a paste can also mark a possible switch.
                // Warn only if this turn used a tool, even if its UI isn't open yet.
                let warn = link.requested_turn.is_some();
                if tab.blocked_owners.len() < MAX_BLOCKED_CODEX_OWNERS {
                    tab.blocked_owners.insert(owner.to_owned());
                }
                tab.previous_codex_owner = Some(link.owner.clone());
                tab.switched = CodexSwitch::BlockedOwner {
                    warn_pid: (!warn && !link.warned).then_some(link.pid),
                };
                tab.may_have_queued = false;
                link.monitor.unpark();
                tab.link = None;
                tab.wakes.clear();
                tab.reset();
                drop(table);
                if warn {
                    self.event(Event::Ambiguous(key));
                }
                self.event(Event::Reviews);
                self.event(Event::Questions);
            }
            return false;
        }
        if tab.link.as_ref().is_some_and(|l| l.agent == "codex") {
            // The previous registration closed before its reader could
            // unregister it. Its input and proof belong to that pipe only.
            tab.disconnect_codex();
        }
        if agent != "codex"
            || matches!(&tab.switched, CodexSwitch::Owner(previous) if previous != owner)
        {
            tab.leave_codex_queue_risk();
        }
        // A stale pipe may have just blocked this same owner. Once full,
        // refuse new Codex links for this tab generation without eviction.
        if agent == "codex"
            && (tab.blocked_owners.len() >= MAX_BLOCKED_CODEX_OWNERS
                || tab.blocked_owners.contains(owner))
        {
            return false;
        }
        if let Some(session) = &mut tab.session {
            if agent == "claude" && session.owner == owner {
                if tab.link.is_some() {
                    session.revoke_settings();
                }
            } else {
                tab.reset();
            }
        }
        tab.codex_hook_owner = (agent == "codex").then(|| owner.to_owned());
        tab.link = Some(Link {
            pid,
            agent,
            owner: owner.to_owned(),
            file: pipe,
            monitor: thread::current(),
            saw_agent_state: is_agent_state(tab.state),
            warned: false,
            requested_turn: None,
        });
        match &tab.switched {
            CodexSwitch::BeforeLink if agent == "codex" => {
                tab.switched = CodexSwitch::Owner(owner.to_owned());
            }
            CodexSwitch::Owner(switched) if agent == "codex" && switched == owner => {}
            _ => {
                tab.switched = CodexSwitch::None;
            }
        }
        if agent == "codex" {
            tab.bind_codex_queue(owner);
        }
        true
    }

    fn link_mode(&self, token: &str, r: &Value, pipe: &Arc<File>) -> Option<LinkMode> {
        let table = self.tabs.lock().unwrap();
        let tab = table.tabs.get(token)?;
        if tab
            .link
            .as_ref()
            .is_some_and(|l| Arc::ptr_eq(&l.file, pipe))
        {
            return Some(LinkMode::Registered);
        }
        (r["agent"] == "codex"
            && tab.allowed.server("codex")
            && tab
                .codex_hook_owner
                .as_ref()
                .is_some_and(|owner| r["owner"] == *owner))
        .then_some(LinkMode::HooksOnly)
    }

    fn unregister(&self, token: &str, pid: u32, pipe: &Arc<File>) -> bool {
        let mut table = self.tabs.lock().unwrap();
        let Some(tab) = table.tabs.get_mut(token) else {
            return false;
        };
        if tab
            .link
            .as_ref()
            .is_none_or(|l| l.pid != pid || !Arc::ptr_eq(pipe, &l.file))
        {
            return false;
        }
        if tab.link.as_ref().unwrap().agent == "codex" {
            tab.disconnect_codex();
        } else {
            tab.link = None;
            if let Some(session) = &mut tab.session {
                session.revoke_settings();
            }
        }
        true
    }
}

fn is_request_helper(image: &Path) -> bool {
    // current_exe can retain the spelling used to launch Tavluk. Query both
    // images the same way so we can still require an exact sibling path.
    let Some(app) = crate::holders::image(std::process::id()) else {
        return false;
    };
    image == app.with_file_name("tavluk-agent.exe")
}

impl Service {
    // The same listener accepts two disjoint namespaces. A message token never
    // grants access to the human-review path, even from the same process.
    pub(super) fn review_pipe(&self, mut pipe: File, r: &Value, started: Instant) {
        let Some(pid) = client(&pipe) else { return };
        if !crate::holders::image(pid)
            .as_deref()
            .is_some_and(is_request_helper)
        {
            return;
        }
        let Some(token) = r["token"].as_str() else {
            return;
        };
        let Some(op) = r["op"].as_str() else { return };
        // Only the registered server can send review and confirm_turn.
        // Other helpers must come directly from the CLI of this shell.
        if !matches!(op, "review" | "confirm_turn") && !self.requests.top_level(token, pid, r) {
            return;
        }
        if op == "requests_link" {
            let pipe = Arc::new(pipe);
            self.requests.register(token, pid, r, pipe.clone());
            // Only this thread writes the handshake and any later demotion.
            // A duplicate cannot become the registered pipe when its peer exits.
            let mut sent = None;
            while !self.stopped() && available(&pipe) == Some(0) {
                let Some(mode) = self.requests.link_mode(token, r, &pipe) else {
                    break;
                };
                if sent != Some(mode) {
                    let reply = match mode {
                        LinkMode::Registered => json!({"ready":true}),
                        LinkMode::HooksOnly => json!({"hooksOnly":true}),
                    };
                    if !write(&mut pipe.as_ref(), reply) {
                        break;
                    }
                    sent = Some(mode);
                }
                thread::park_timeout(Duration::from_millis(100));
            }
            self.requests.unregister(token, pid, &pipe);
            return;
        }
        let response = match op {
            "confirm_turn" => {
                if available(&pipe) == Some(0) {
                    self.requests.confirm_turn(token, pid, r, started);
                }
                // Acknowledge even a stale hook without disclosing state.
                json!({"result":{}})
            }
            "review" if r["tool"] == "ask_tavluk" => {
                self.ask(&mut pipe, token, pid, r);
                return;
            }
            "review" => {
                let result = self.review_call(&mut pipe, token, pid, r);
                match result {
                    Some(value) => json!({"result":value}),
                    None => json!({"error":"refused"}),
                }
            }
            "question" => {
                self.hold(&mut pipe, token, r);
                return;
            }
            "question_done" => {
                let Some(origin) = self.question_origin(token, r, false) else {
                    return;
                };
                if self
                    .requests
                    .questions
                    .confirm(&origin, r["observed"].as_str(), Instant::now())
                {
                    self.requests.event(Event::Questions);
                }
                json!({})
            }
            "session" | "session_end" | "settings_use" => {
                if !self.hook_session(token, r, op) {
                    return;
                }
                json!({})
            }
            _ => return,
        };
        write(&mut pipe, response);
    }

    fn hook_session(&self, token: &str, r: &Value, op: &str) -> bool {
        let (Some(id), Some(owner)) = (identifier(&r["session"]), identifier(&r["owner"])) else {
            return false;
        };
        let mut table = self.requests.tabs.lock().unwrap();
        let Some(tab) = table.tabs.get_mut(token) else {
            return false;
        };
        if !tab.allowed.settings && !tab.allowed.replies {
            return false;
        }
        if op == "settings_use" {
            if !tab.allowed.settings || !tab.active() {
                return false;
            }
            let Some(s) = tab.claude(r) else { return false };
            let (Some(call), Some(tool)) = (identifier(&r["call"]), identifier(&r["tool"])) else {
                return false;
            };
            if s.uses.len() >= 64 || s.uses.contains_key(call) || s.calls.contains(call) {
                return false;
            }
            s.uses.insert(call.to_owned(), tool.to_owned());
            return true;
        }
        if op == "session_end" {
            tab.end_claude(id, owner);
            return true;
        }
        let Some(source @ ("startup" | "resume" | "clear" | "compact")) = r["source"].as_str()
        else {
            return false;
        };
        tab.start_claude(id, owner, source)
    }

    fn review_call(&self, pipe: &mut File, token: &str, pid: u32, r: &Value) -> Option<Value> {
        let (origin, consent) = self.requests.caller(token, pid, r)?;
        let mut watcher = Watcher::reader(&self.requests.dir);
        let valid = || {
            !self.stopped()
                && available(pipe) == Some(0)
                && self.requests.edit_allowed(token, pid, &origin)
        };
        let value = self.requests.reviews.request(
            Request {
                key: origin.tab,
                agent: origin.agent,
                conversation: &origin.session,
                tool: r["tool"].as_str()?,
                args: r.get("args")?,
                consent: &consent,
            },
            &mut watcher,
            valid,
            || self.requests.event(Event::Reviews),
        )?;
        if value["saved"] == true {
            return Some(value);
        }
        if origin.agent == "codex" {
            if !self.ready_to_return(pipe, &origin, Instant::now() + Duration::from_secs(10)) {
                return None;
            }
            return self
                .requests
                .edit_allowed(token, pid, &origin)
                .then_some(value);
        }
        valid().then_some(value)
    }

    fn question_origin(&self, token: &str, r: &Value, new: bool) -> Option<Origin> {
        let mut table = self.requests.tabs.lock().ok()?;
        let tab = table.tabs.get_mut(token)?;
        if !tab.allowed.replies || new && !tab.active() {
            return None;
        }
        let key = tab.key;
        let call = identifier(&r["call"])?;
        let s = tab.claude(r)?;
        if new && !s.claim(call) {
            return None;
        }
        Some(s.question(key, "claude", call))
    }

    fn ask(&self, pipe: &mut File, token: &str, pid: u32, r: &Value) {
        const STOP: &str = include_str!("../../i18n/requests/no-answer.txt");
        let caller = self.requests.caller(token, pid, r);
        let Some((origin, _)) = caller else {
            write(pipe, json!({"error":STOP.trim()}));
            return;
        };
        let now = Instant::now();
        let Some(card) = self
            .requests
            .questions
            .begin(origin.clone(), &r["args"], now)
        else {
            write(pipe, json!({"error":STOP.trim()}));
            return;
        };
        let id = card.id.clone();
        let delivery = self.wait_for_answer(pipe, card);
        if let Delivery::Answer(answer) = delivery {
            let value = match answer {
                Answer::Text { text } => Value::String(text),
                Answer::Choice { index } => r["args"]["options"][index]["label"].clone(),
                Answer::Terminal {} => unreachable!(),
            };
            let reply = json!({"result":{"status":"answered","answer":value}});
            let deadline = Instant::now() + Duration::from_secs(10);
            let sent = self.ready_to_return(pipe, &origin, deadline)
                && write(pipe, reply)
                && self.wait_for_reply(pipe, json!({"got":true}), deadline);
            if self.requests.questions.returned(&id, sent, Instant::now()) {
                if sent {
                    let mut table = self.requests.tabs.lock().unwrap();
                    if let Some(s) = table.tabs.get_mut(token).and_then(|t| t.session.as_mut()) {
                        s.answer_returned(&origin);
                    }
                }
                self.requests.event(Event::Questions);
            }
            return;
        }
        // An unanswered question stays closed for the rest of this turn.
        let status = if matches!(delivery, Delivery::Terminal) {
            "terminal"
        } else if now.elapsed() >= HOLD {
            "expired"
        } else {
            "cancelled"
        };
        if available(pipe) == Some(0) && !self.stopped() {
            write(
                pipe,
                json!({"result":{"status":status,"instructions":STOP.trim()}}),
            );
        }
    }

    // Keep the answer or settings here until the helper owns stdout. A switch
    // can revoke this exact call even if Codex reuses its registered helper.
    fn ready_to_return(&self, pipe: &mut File, origin: &Origin, deadline: Instant) -> bool {
        origin.current.load(Ordering::Acquire)
            && available(pipe) == Some(0)
            && !self.stopped()
            && write(pipe, json!({"pending":true}))
            && self.wait_for_reply(pipe, json!({"ready":true}), deadline)
            && origin.current.load(Ordering::Acquire)
    }

    fn wait_for_reply(&self, pipe: &mut File, expected: Value, deadline: Instant) -> bool {
        while !self.stopped() && Instant::now() < deadline {
            match available(pipe) {
                None => break,
                Some(0) => thread::sleep(Duration::from_millis(20)),
                Some(_) => {
                    return self
                        .line(pipe, Some(deadline))
                        .is_some_and(|(reply, _)| reply == expected);
                }
            }
        }
        false
    }

    fn hold(&self, pipe: &mut File, token: &str, r: &Value) {
        let Some(origin) = self.question_origin(token, r, true) else {
            return;
        };
        let Some(card) = self.requests.questions.begin(origin, r, Instant::now()) else {
            return;
        };
        if let Delivery::Answer(answer) = self.wait_for_answer(pipe, card) {
            // Only an observed result, never this write, confirms receipt.
            write(pipe, json!(answer));
        }
    }

    fn wait_for_answer(&self, pipe: &File, card: Card) -> Delivery {
        let id = card.id.clone();
        self.requests.event(Event::Ask(card));
        let delivery = loop {
            let live = !self.stopped() && available(pipe) == Some(0);
            match self.requests.questions.take(&id, live, Instant::now()) {
                Delivery::Wait => thread::sleep(Duration::from_millis(30)),
                ready => break ready,
            }
        };
        self.requests.event(Event::Withdraw(id));
        delivery
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use RequestInput::{
        BracketedPaste, Enter, Interrupt, LineFeed, MayQueue, MaySwitch, NonFinalEnter, Paste,
        RepeatedLineFeed,
    };
    use std::{
        io::{self, PipeWriter},
        os::windows::io::OwnedHandle,
        sync::mpsc,
    };

    const TAB: Key = Key {
        id: 8,
        generation: 23,
    };

    #[test]
    fn request_helper_matches_the_install_directory_case() {
        const CHILD: &str = "TAVLUK_TEST_LAUNCH_CASE";
        if std::env::var_os(CHILD).is_some() {
            let app = crate::holders::image(std::process::id()).unwrap();
            let sibling = app.with_file_name("tavluk-agent.exe");
            assert!(is_request_helper(&sibling));
            assert!(!is_request_helper(&app));
            assert!(!is_request_helper(
                &app.with_file_name("other").join("tavluk-agent.exe")
            ));
            return;
        }

        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("tavluk");
        std::fs::create_dir(&bin).unwrap();
        std::fs::copy(std::env::current_exe().unwrap(), bin.join("tavluk.exe")).unwrap();
        let output = std::process::Command::new(dir.path().join("Tavluk").join("tavluk.exe"))
            .args([
                "--exact",
                "messages::requests::tests::request_helper_matches_the_install_directory_case",
            ])
            .env(CHILD, "1")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("1 passed"),
            "{stdout}"
        );
    }

    fn ambiguous_events(requests: &Arc<Requests>) -> mpsc::Receiver<Key> {
        let weak = Arc::downgrade(requests);
        let (send, events) = mpsc::channel();
        assert!(
            requests
                .notify
                .set(Box::new(move |event| {
                    let requests = weak.upgrade().unwrap();
                    assert!(requests.tabs.try_lock().is_ok());
                    if let Event::Ambiguous(key) = event {
                        send.send(key).unwrap();
                    }
                }))
                .is_ok()
        );
        events
    }

    fn helper_pipe() -> (Arc<File>, PipeWriter) {
        let (read, writer) = io::pipe().unwrap();
        (Arc::new(File::from(OwnedHandle::from(read))), writer)
    }

    fn tab(agent: &'static str) -> (Tab, PipeWriter) {
        let mut t = Tab::new(
            TAB,
            Allowed {
                settings: true,
                replies: true,
                codex_questions: true,
            },
        );
        let (file, writer) = helper_pipe();
        t.link = Some(Link {
            pid: 11,
            agent,
            owner: "owner".into(),
            file,
            monitor: thread::current(),
            saw_agent_state: false,
            warned: false,
            requested_turn: None,
        });
        t.report(State::Idle);
        (t, writer)
    }

    impl Tab {
        fn caller(&mut self, pid: u32, r: &Value) -> Option<(Origin, Arc<Consent>)> {
            self.admit(pid, r, &mut None)
        }
    }

    const A: &str = "01940984-0234-7456-8abc-000000000001";
    const B: &str = "01940984-0234-7456-8abc-000000000002";
    const X: &str = "01940984-0234-7456-8abc-000000000003";
    const Y: &str = "01940984-0234-7456-8abc-000000000004";
    const Z: &str = "01940984-0234-7456-8abc-000000000005";

    fn hook(session: &str, turn: &str) -> Value {
        json!({"channel":"requests","op":"confirm_turn","agent":"codex","session":session,"turn":turn})
    }

    fn confirm(tab: &mut Tab, pid: u32, session: &str, turn: &str) {
        tab.confirm_turn(pid, &hook(session, turn), Instant::now());
    }

    fn request(session: &str, turn: &str, call: &str) -> Value {
        json!({"session":session,"turn":turn,"call":call,"user_turn":true,"agent":"codex","tool":"read_tavluk_settings"})
    }

    #[test]
    fn an_interrupt_before_working_does_not_let_the_old_hook_claim_the_next_enter() {
        let (mut t, _writer) = tab("codex");
        t.input(Enter);
        t.input(Interrupt);
        t.input(Enter);
        t.report(State::Working);
        confirm(&mut t, 11, A, X);
        assert!(t.caller(11, &request(A, X, "late")).is_none());
        confirm(&mut t, 11, B, Y);
        assert!(t.caller(11, &request(B, Y, "also-ambiguous")).is_none());
    }

    #[test]
    fn a_missed_hook_stays_ambiguous_on_a_new_pipe_for_the_same_owner() {
        let requests = Requests::new(Path::new("."));
        let (mut t, _writer) = tab("codex");
        let first = t.link.as_ref().unwrap().file.clone();
        t.input(Enter);
        t.report(State::Working);
        t.report(State::Idle);
        requests.tabs.lock().unwrap().tabs.insert("a".into(), t);
        assert!(requests.unregister("a", 11, &first));
        let (pipe, _writer2) = helper_pipe();
        let owner = json!({"agent":"codex","owner":"owner"});
        assert!(!requests.register("a", 12, &owner, pipe));
    }

    #[test]
    fn losing_a_pipe_while_waiting_for_a_hook_cannot_rebind_the_owner() {
        for working in [false, true] {
            let requests = Requests::new(Path::new("."));
            let (mut t, writer) = tab("codex");
            t.input(Enter);
            if working {
                t.report(State::Working);
            } else {
                t.input(Interrupt);
            }
            requests.tabs.lock().unwrap().tabs.insert("a".into(), t);
            drop(writer);
            let (pipe, _writer2) = helper_pipe();
            let owner = json!({"agent":"codex","owner":"owner"});
            assert!(!requests.register("a", 12, &owner, pipe.clone()));
            assert!(!requests.register("a", 13, &owner, pipe.clone()));
            requests.prompt(TAB, false);
            let restarted = json!({"agent":"codex","owner":"restarted"});
            assert!(requests.register("a", 14, &restarted, pipe));
            requests.report(TAB, State::Idle);
            requests.input(TAB, Enter);
            requests.report(TAB, State::Working);
            requests.confirm_turn("a", 14, &hook(B, Y), Instant::now());
            assert!(requests.caller("a", 14, &request(B, Y, "new")).is_some());
        }
    }

    #[test]
    fn a_cancelled_turn_can_be_retired_only_before_the_next_enter() {
        for working in [false, true] {
            for before_enter in [false, true] {
                let (mut t, _writer) = tab("codex");
                t.input(Enter);
                if working {
                    t.report(State::Working);
                }
                t.input(Interrupt);
                t.report(State::Idle);
                if before_enter {
                    confirm(&mut t, 11, A, X);
                }
                t.input(Enter);
                t.report(State::Working);
                confirm(&mut t, 11, A, X);
                assert!(t.caller(11, &request(A, X, "late")).is_none());
                confirm(&mut t, 11, B, Y);
                assert_eq!(
                    t.caller(11, &request(B, Y, "fresh")).is_some(),
                    before_enter
                );
                t.report(State::Done);
                t.input(Enter);
                t.report(State::Working);
                confirm(&mut t, 11, B, Z);
                assert_eq!(
                    t.caller(11, &request(B, Z, "again")).is_some(),
                    before_enter
                );
            }
        }
    }

    #[test]
    fn an_unrelated_hook_cannot_clear_an_interrupted_submission() {
        let (mut t, _writer) = tab("codex");
        confirm(&mut t, 11, A, Z);
        t.input(Enter);
        let Submission::Entered(entered) = t.submission else {
            panic!()
        };
        t.input(Interrupt);
        confirm(&mut t, 11, A, Z);
        confirm(&mut t, 12, A, X);
        confirm(&mut t, 11, "invalid", X);
        t.confirm_turn(11, &hook(A, Y), entered - Duration::from_millis(1));
        t.input(Enter);
        t.report(State::Working);
        confirm(&mut t, 11, A, X);
        assert!(t.caller(11, &request(A, X, "late")).is_none());
    }

    #[test]
    fn a_possible_switch_cannot_hide_a_subsequent_interrupt_or_working() {
        for interrupt in [false, true] {
            let (mut t, _writer) = tab("codex");
            t.input(Enter);
            t.input(MaySwitch);
            t.input(MaySwitch);
            if interrupt {
                t.input(Interrupt);
            } else {
                t.report(State::Working);
                t.report(State::Idle);
            }
            t.input(Enter);
            t.report(State::Working);
            confirm(&mut t, 11, A, X);
            assert!(t.caller(11, &request(A, X, "late")).is_none());
            confirm(&mut t, 11, B, Y);
            assert!(t.caller(11, &request(B, Y, "new")).is_none());
        }
    }

    #[test]
    fn a_switch_before_working_with_a_known_confirmation_retires_it() {
        let (mut t, _writer) = tab("codex");
        t.input(Enter);
        t.input(MaySwitch);
        confirm(&mut t, 11, A, X);
        t.report(State::Working);
        assert!(t.caller(11, &request(A, X, "old")).is_none());
        t.report(State::Idle);
        t.input(Enter);
        t.report(State::Working);
        confirm(&mut t, 11, B, Y);
        assert!(t.caller(11, &request(B, Y, "new")).is_some());
    }

    #[test]
    fn a_second_idle_enter_menu_navigation_and_resume_do_not_imply_missing_hooks() {
        let (mut t, _writer) = tab("codex");
        t.input(Interrupt);
        t.input(Enter);
        t.input(Enter);
        t.input(MaySwitch);
        t.input(Enter);
        t.input(MaySwitch);
        t.input(Enter);
        t.report(State::Idle);
        t.input(Enter);
        // With no interrupt, Working or hook observed on the first Enter,
        // this trace is also possible for a delayed first submission.
        confirm(&mut t, 11, A, X);
        assert!(t.caller(11, &request(A, X, "early")).is_none());
        t.report(State::Working);
        assert!(t.caller(11, &request(A, X, "fresh")).is_some());
    }

    #[test]
    fn a_valid_refused_call_warns_once_after_unlocking_even_for_a_stopped_owner() {
        for conflict in [false, true] {
            let requests = Arc::new(Requests::new(Path::new(".")));
            let events = ambiguous_events(&requests);
            let (mut t, _writer) = tab("codex");
            t.input(Enter);
            t.report(State::Working);
            if conflict {
                confirm(&mut t, 11, A, X);
                confirm(&mut t, 11, B, Y);
            }
            requests.tabs.lock().unwrap().tabs.insert("a".into(), t);
            let mut r = request(B, Y, "review");
            assert!(requests.caller("a", 12, &r).is_none());
            r["user_turn"] = false.into();
            assert!(requests.caller("a", 11, &r).is_none());
            r["user_turn"] = true.into();
            r["tool"] = "unknown".into();
            assert!(requests.caller("a", 11, &r).is_none());
            assert!(events.try_recv().is_err());
            r["tool"] = if conflict {
                "ask_tavluk"
            } else {
                "read_tavluk_settings"
            }
            .into();
            assert!(requests.caller("a", 11, &r).is_none());
            assert_eq!(events.try_recv().unwrap(), TAB);
            requests.report(TAB, State::Idle);
            requests.input(TAB, Enter);
            requests.report(TAB, State::Working);
            requests.confirm_turn("a", 11, &hook(A, Z), Instant::now());
            assert!(requests.caller("a", 11, &request(A, Z, "retry")).is_none());
            requests.prompt(TAB, false);
            requests.prompt(TAB, false);
            assert!(events.try_recv().is_err());
        }
    }

    #[test]
    fn a_launch_enter_cannot_authorize_a_codex_tool() {
        for state in [State::Shell, State::Unknown] {
            let (mut t, _writer) = tab("codex");
            t.report(state);
            t.input(Enter);
            t.report(State::Idle);
            t.report(State::Working);
            confirm(&mut t, 11, A, X);
            assert!(t.caller(11, &request(A, X, "startup")).is_none());
        }
    }

    #[test]
    fn a_codex_tool_cannot_confirm_its_own_turn() {
        for tool in [
            "read_tavluk_settings",
            "change_tavluk_setting",
            "create_tavluk_profile",
            "ask_tavluk",
        ] {
            let (mut t, _writer) = tab("codex");
            t.input(Enter);
            t.report(State::Working);
            let mut r = request(A, X, "first");
            r["tool"] = tool.into();
            assert!(t.caller(11, &r).is_none(), "{tool}");
            assert!(t.session.is_none());
        }
    }

    #[test]
    fn a_delayed_first_codex_tool_cannot_bind_after_a_switch_and_new_input() {
        let (mut t, _writer) = tab("codex");
        t.input(Enter);
        t.report(State::Working);
        t.input(MaySwitch);
        t.report(State::Idle);
        t.input(Enter);
        t.report(State::Working);
        let old = request(A, X, "late");
        assert!(t.caller(11, &old).is_none());
        confirm(&mut t, 11, A, X);
        assert!(t.caller(11, &old).is_none());
        assert!(t.session.is_none());
    }

    #[test]
    fn a_hook_needs_the_same_input_registered_server_and_main_user_metadata() {
        for first in [true, false] {
            let (mut t, _writer) = tab("codex");
            confirm(&mut t, 11, A, Z);
            t.input(Enter);
            if !first {
                t.report(State::Working);
            }
            confirm(&mut t, 11, A, Z);
            confirm(&mut t, 12, A, X);
            confirm(&mut t, 11, "not-a-session", X);
            confirm(&mut t, 11, A, &X.to_ascii_uppercase());
            let mut wrong = hook(A, X);
            wrong["agent"] = "claude".into();
            t.confirm_turn(11, &wrong, Instant::now());
            assert!(t.session.is_none());
            confirm(&mut t, 11, A, X);
            let mut r = request(A, X, "one");
            if first {
                assert!(t.caller(11, &r).is_none());
                t.report(State::Working);
            }
            r["user_turn"] = false.into();
            assert!(t.caller(11, &r).is_none());
            r["user_turn"] = true.into();
            let (review, _) = t.caller(11, &r).unwrap();
            confirm(&mut t, 11, A, X);
            assert!(review.current.load(Ordering::Acquire));
            assert!(t.caller(11, &r).is_none());
        }
    }

    #[test]
    fn a_hook_started_before_the_latest_enter_is_retired_even_if_read_late() {
        let (mut t, _writer) = tab("codex");
        t.input(Enter);
        t.input(Enter);
        t.report(State::Working);
        let Submission::Entered(entered) = t.submission else {
            panic!()
        };
        let before = entered - Duration::from_millis(1);
        t.confirm_turn(11, &hook(A, X), before);
        confirm(&mut t, 11, A, X);
        assert!(t.caller(11, &request(A, X, "late")).is_none());
        confirm(&mut t, 11, A, Y);
        assert!(t.caller(11, &request(A, Y, "fresh")).is_some());
    }

    #[test]
    fn conflicting_hooks_revoke_pending_calls_and_stop_the_owner() {
        for (id, turn) in [(A, Y), (B, X), (B, Y)] {
            let (mut t, _writer) = tab("codex");
            t.input(Enter);
            t.report(State::Working);
            confirm(&mut t, 11, A, X);
            let (review, _) = t.caller(11, &request(A, X, "read")).unwrap();
            let mut ask = request(A, X, "ask");
            ask["tool"] = "ask_tavluk".into();
            let (pending, _) = t.caller(11, &ask).unwrap();
            confirm(&mut t, 11, id, turn);
            assert!(!review.current.load(Ordering::Acquire));
            assert!(!pending.current.load(Ordering::Acquire));
            for (session, turn) in [(A, X), (id, turn)] {
                confirm(&mut t, 11, session, turn);
                assert!(t.caller(11, &request(session, turn, "retry")).is_none());
            }
            t.report(State::Done);
            t.input(Enter);
            t.report(State::Working);
            confirm(&mut t, 11, A, X);
            confirm(&mut t, 11, id, turn);
            assert!(t.session.is_none());
            confirm(&mut t, 11, A, Z);
            assert!(t.caller(11, &request(A, Z, "new")).is_none());
        }
    }

    #[test]
    fn cancellation_retires_a_confirmed_turn_even_before_its_first_tool() {
        for working in [false, true] {
            let (mut t, _writer) = tab("codex");
            t.input(Enter);
            confirm(&mut t, 11, A, X);
            if working {
                t.report(State::Working);
            }
            t.input(MaySwitch);
            t.report(State::Idle);
            t.input(Enter);
            t.report(State::Working);
            confirm(&mut t, 11, A, X);
            assert!(t.caller(11, &request(A, X, "late")).is_none());
            confirm(&mut t, 11, B, Y);
            assert!(t.caller(11, &request(B, Y, "fresh")).is_some());
        }
    }

    #[test]
    fn steering_cannot_stand_in_for_a_new_user_turn() {
        let (mut t, _writer) = tab("codex");
        t.input(Enter);
        t.report(State::Working);
        confirm(&mut t, 11, A, X);
        t.input(Enter);
        confirm(&mut t, 11, A, Y);
        assert!(t.caller(11, &request(A, X, "old")).is_none());
        assert!(t.caller(11, &request(A, Y, "steering")).is_none());
    }

    #[test]
    fn a_fresh_or_repeated_steering_hook_leaves_the_next_user_turn_usable() {
        for steering in [X, Y] {
            for after_done in [false, true] {
                let (mut t, _writer) = tab("codex");
                t.input(Enter);
                t.report(State::Working);
                confirm(&mut t, 11, A, X);
                let (pending, _) = t.caller(11, &request(A, X, "read")).unwrap();
                t.input(Enter);
                assert!(!pending.current.load(Ordering::Acquire));
                assert!(t.caller(11, &request(A, X, "old")).is_none());
                if after_done {
                    t.report(State::Done);
                }
                confirm(&mut t, 11, A, steering);
                assert!(t.caller(11, &request(A, steering, "steering")).is_none());
                if !after_done {
                    t.report(State::Done);
                }
                t.input(Enter);
                t.report(State::Working);
                confirm(&mut t, 11, A, steering);
                assert!(t.caller(11, &request(A, steering, "repeated")).is_none());
                confirm(&mut t, 11, A, Z);
                assert!(t.caller(11, &request(A, Z, "next")).is_some());
            }
        }
    }

    #[test]
    fn missing_steering_proof_cannot_bind_after_an_interrupt_and_new_enter() {
        for late_hook_before_enter in [false, true] {
            let (mut t, _writer) = tab("codex");
            t.input(Enter);
            t.report(State::Working);
            confirm(&mut t, 11, A, X);
            t.input(Enter);
            t.input(Interrupt);
            t.report(State::Idle);
            if late_hook_before_enter {
                confirm(&mut t, 11, A, X);
            }
            t.input(Enter);
            t.report(State::Working);
            confirm(&mut t, 11, A, X);
            assert!(t.caller(11, &request(A, X, "old")).is_none());
            confirm(&mut t, 11, A, Y);
            assert_eq!(
                t.caller(11, &request(A, Y, "next")).is_some(),
                late_hook_before_enter
            );
        }
    }

    #[test]
    fn working_and_done_reports_cannot_confirm_missing_steering() {
        let (mut t, _writer) = tab("codex");
        t.input(Enter);
        t.report(State::Working);
        confirm(&mut t, 11, A, X);
        t.input(Enter);
        t.report(State::Done);
        t.input(Enter);
        t.report(State::Working);
        confirm(&mut t, 11, A, Y);
        assert!(t.caller(11, &request(A, Y, "late")).is_none());
        confirm(&mut t, 11, A, Z);
        assert!(t.caller(11, &request(A, Z, "new")).is_none());
    }

    #[test]
    fn repeated_busy_inputs_can_confirm_on_the_same_manual_or_automatic_turn() {
        for automatic in [false, true] {
            for hook_before_working in [false, true] {
                let (mut t, _writer) = tab("codex");
                if automatic {
                    t.wake(A, Instant::now());
                } else {
                    t.input(Enter);
                }
                if hook_before_working {
                    confirm(&mut t, 11, A, X);
                }
                t.report(State::Working);
                if !hook_before_working {
                    confirm(&mut t, 11, A, X);
                }
                assert_eq!(t.caller(11, &request(A, X, "work")).is_some(), !automatic);
                for step in 0..3 {
                    if step == 1 {
                        t.report(State::Blocked);
                        t.report(State::Working);
                        t.input(MaySwitch);
                    }
                    t.input(Enter);
                    assert!(t.caller(11, &request(A, X, "early")).is_none());
                    confirm(&mut t, 11, A, X);
                    assert!(t.caller(11, &request(A, X, "repeat")).is_none());
                }
                t.report(State::Done);
                t.input(Enter);
                t.report(State::Working);
                confirm(&mut t, 11, A, Y);
                assert!(t.caller(11, &request(A, Y, "next")).is_some());
            }
        }
    }

    #[test]
    fn a_wake_overlapping_a_manual_turn_cannot_be_consumed_by_a_queued_prompt() {
        for hook_first in [false, true] {
            let (mut t, _writer) = tab("codex");
            t.report(State::Done);
            t.input(Enter);
            if !hook_first {
                t.report(State::Working);
            }
            confirm(&mut t, 11, A, X);
            t.wake(A, Instant::now());
            t.report(State::Working);
            t.input(MayQueue);
            confirm(&mut t, 11, A, Y);
            assert!(t.caller(11, &request(A, Y, "queued")).is_none());
            t.report(State::Done);
            t.input(Enter);
            t.report(State::Working);
            confirm(&mut t, 11, A, Z);
            assert!(t.caller(11, &request(A, Z, "automatic")).is_none());
        }
    }

    #[test]
    fn tab_queued_before_done_cannot_consume_a_later_automatic_wake() {
        let (mut t, _writer) = tab("codex");
        t.input(Enter);
        t.report(State::Working);
        confirm(&mut t, 11, A, X);
        let (edit, _) = t.caller(11, &request(A, X, "first")).unwrap();
        let mut ask = request(A, X, "pending-question");
        ask["tool"] = "ask_tavluk".into();
        let (pending, _) = t.caller(11, &ask).unwrap();

        t.input(MayQueue); // Tab queues Y while the first turn runs.
        assert!(!edit.current.load(Ordering::Acquire));
        assert!(!pending.current.load(Ordering::Acquire));
        t.report(State::Done);
        t.wake(A, Instant::now());
        t.report(State::Working);
        confirm(&mut t, 11, A, Y);
        assert!(t.caller(11, &request(A, Y, "queued")).is_none());

        t.report(State::Done);
        t.input(Enter);
        t.report(State::Working);
        confirm(&mut t, 11, A, Z);
        assert!(t.caller(11, &request(A, Z, "automatic-settings")).is_none());
        let mut ask = request(A, Z, "automatic-question");
        ask["tool"] = "ask_tavluk".into();
        assert!(t.caller(11, &ask).is_none());
    }

    #[test]
    fn a_tab_at_rest_does_not_stop_codex_until_a_wake_overlaps_it() {
        for automatic in [false, true] {
            let (mut t, _writer) = tab("codex");
            t.report(State::Done);
            t.input(MayQueue);
            if automatic {
                t.wake(A, Instant::now());
                t.report(State::Working);
                confirm(&mut t, 11, A, Y);
                assert!(t.caller(11, &request(A, Y, "tab")).is_none());
                t.report(State::Done);
            }
            t.input(Enter);
            t.report(State::Working);
            confirm(&mut t, 11, A, Z);
            assert_eq!(t.caller(11, &request(A, Z, "next")).is_some(), !automatic);
        }
    }

    #[test]
    fn tab_before_working_survives_later_keys_hooks_and_resets() {
        let (mut t, _writer) = tab("codex");
        t.input(Enter);
        confirm(&mut t, 11, A, X);
        t.input(MayQueue);
        t.input(MayQueue);
        t.report(State::Working);
        t.input(MaySwitch);
        confirm(&mut t, 11, A, Y);
        t.report(State::Done);
        t.reset();

        t.wake(A, Instant::now());
        t.reset();
        t.report(State::Working);
        t.report(State::Done);
        t.input(Enter);
        t.report(State::Working);
        confirm(&mut t, 11, A, Z);
        assert!(t.caller(11, &request(A, Z, "automatic")).is_none());
    }

    #[test]
    fn tab_and_wake_overlap_in_either_order_before_a_codex_link() {
        for wake_first in [false, true] {
            let requests = Requests::new(Path::new("."));
            let (mut t, _initial) = tab("codex");
            t.link = None;
            t.report(State::Done);
            requests.tabs.lock().unwrap().tabs.insert("a".into(), t);
            if wake_first {
                requests.wake(TAB, Some("owner"), A);
                requests.input(TAB, MayQueue);
            } else {
                requests.input(TAB, MayQueue);
                requests.wake(TAB, Some("owner"), A);
            }
            let (pipe, _writer) = helper_pipe();
            let owner = json!({"agent":"codex","owner":"owner"});
            assert!(requests.register("a", 11, &owner, pipe));

            requests.report(TAB, State::Working);
            requests.confirm_turn("a", 11, &hook(A, Y), Instant::now());
            requests.report(TAB, State::Done);
            requests.input(TAB, Enter);
            requests.report(TAB, State::Working);
            requests.confirm_turn("a", 11, &hook(A, Z), Instant::now());
            assert!(
                requests
                    .caller("a", 11, &request(A, Z, "automatic"))
                    .is_none()
            );
        }
    }

    #[test]
    fn keys_without_a_tab_do_not_stop_codex_on_a_later_wake() {
        for input in [MaySwitch, Interrupt, RequestInput::Key] {
            let (mut t, _writer) = tab("codex");
            t.input(Enter);
            t.report(State::Working);
            confirm(&mut t, 11, A, X);
            t.input(input);
            t.report(State::Done);

            t.wake(A, Instant::now());
            t.report(State::Working);
            confirm(&mut t, 11, A, Y);
            assert!(t.caller(11, &request(A, Y, "automatic")).is_none());
            t.report(State::Done);
            t.input(Enter);
            t.report(State::Working);
            confirm(&mut t, 11, A, Z);
            assert!(t.caller(11, &request(A, Z, "manual")).is_some());
        }
    }

    #[test]
    fn a_withdrawn_turn_can_explain_steering_only_before_an_interrupt() {
        for interrupt in [false, true] {
            let (mut t, _writer) = tab("codex");
            t.input(Enter);
            t.report(State::Working);
            t.input(if interrupt { Interrupt } else { MaySwitch });
            confirm(&mut t, 11, A, X);
            assert!(t.caller(11, &request(A, X, "withdrawn")).is_none());
            t.input(Enter);
            confirm(&mut t, 11, A, X);
            assert!(t.caller(11, &request(A, X, "repeat")).is_none());
            t.report(State::Done);
            t.input(Enter);
            t.report(State::Working);
            confirm(&mut t, 11, A, Y);
            assert_eq!(t.caller(11, &request(A, Y, "next")).is_some(), !interrupt);
        }
    }

    #[test]
    fn a_queued_turn_can_be_steered_but_cannot_authorize_a_tool() {
        for done_before_queue in [false, true] {
            let (mut t, _writer) = tab("codex");
            t.input(Enter);
            t.report(State::Working);
            confirm(&mut t, 11, A, X);
            let (first, _) = t.caller(11, &request(A, X, "first")).unwrap();
            t.input(MayQueue);
            assert!(!first.current.load(Ordering::Acquire));
            if done_before_queue {
                t.report(State::Done);
            }
            confirm(&mut t, 11, A, Y);
            t.report(State::Working);
            assert!(t.caller(11, &request(A, Y, "queued")).is_none());
            t.input(Enter);
            confirm(&mut t, 11, A, Y);
            assert!(t.caller(11, &request(A, Y, "steered")).is_none());
            t.report(State::Done);
            t.input(Enter);
            t.report(State::Working);
            assert!(t.caller(11, &request(A, Y, "replayed")).is_none());
            confirm(&mut t, 11, A, Z);
            assert!(t.caller(11, &request(A, Z, "next")).is_some());
        }
    }

    #[test]
    fn a_queued_hook_observed_before_steering_can_only_identify_a_repeat() {
        for repeat in [false, true] {
            let (mut t, _writer) = tab("codex");
            t.input(Enter);
            t.report(State::Working);
            confirm(&mut t, 11, A, X);
            t.input(MayQueue);
            let seen = Instant::now();
            t.input(Enter);
            let Submission::Steering { at, .. } = &mut t.submission else {
                unreachable!()
            };
            *at = seen + Duration::from_millis(1);
            t.confirm_turn(11, &hook(A, Y), seen);
            assert!(t.caller(11, &request(A, Y, "queued")).is_none());
            if repeat {
                t.confirm_turn(11, &hook(A, Y), seen + Duration::from_millis(2));
                assert!(t.caller(11, &request(A, Y, "repeat")).is_none());
            }
            t.report(State::Done);
            t.input(Enter);
            t.report(State::Working);
            confirm(&mut t, 11, A, Z);
            assert_eq!(t.caller(11, &request(A, Z, "next")).is_some(), repeat);
        }
    }

    #[test]
    fn a_delayed_queued_hook_cannot_discharge_a_later_input() {
        let (mut t, _writer) = tab("codex");
        t.input(Enter);
        t.report(State::Working);
        confirm(&mut t, 11, A, X);
        t.input(MaySwitch);
        let before = Instant::now() - Duration::from_millis(1);
        t.input(Interrupt);
        t.confirm_turn(11, &hook(A, Y), before);
        t.input(Enter);
        confirm(&mut t, 11, A, Y);
        t.report(State::Done);
        t.input(Enter);
        t.report(State::Working);
        confirm(&mut t, 11, A, Z);
        assert!(t.caller(11, &request(A, Z, "unconfirmed")).is_none());
    }

    #[test]
    fn an_old_hook_cannot_account_for_a_repeated_busy_input() {
        for interrupt in [false, true] {
            let (mut t, _writer) = tab("codex");
            t.input(Enter);
            t.report(State::Working);
            confirm(&mut t, 11, A, X);
            t.input(Enter);
            confirm(&mut t, 11, A, X);
            if interrupt {
                t.input(Interrupt);
            }

            let before = Instant::now() - Duration::from_millis(1);
            t.input(Enter);
            if interrupt {
                confirm(&mut t, 11, A, X);
            } else {
                t.confirm_turn(11, &hook(A, X), before);
                confirm(&mut t, 11, B, X);
            }
            t.report(State::Done);
            t.input(Enter);
            t.report(State::Working);
            confirm(&mut t, 11, A, Y);
            assert!(t.caller(11, &request(A, Y, "late")).is_none());
        }
    }

    #[test]
    fn late_fresh_steering_hook_cannot_seed_active_proof_after_interrupt() {
        let (mut t, _writer) = tab("codex");
        t.input(Enter);
        t.report(State::Working);
        confirm(&mut t, 11, A, X);
        t.input(Enter);
        t.input(Interrupt);
        confirm(&mut t, 11, A, Y);
        t.input(Enter);
        confirm(&mut t, 11, A, Y);
        t.report(State::Done);
        t.input(Enter);
        t.report(State::Working);
        confirm(&mut t, 11, A, Z);
        assert!(t.caller(11, &request(A, Z, "late")).is_none());
    }

    #[test]
    fn a_closed_registration_loses_the_enter_and_cannot_confirm_on_a_new_link() {
        let requests = Requests::new(Path::new("."));
        let (mut t, writer) = tab("codex");
        t.input(Enter);
        t.report(State::Working);
        confirm(&mut t, 11, A, Z);
        requests.tabs.lock().unwrap().tabs.insert("a".into(), t);
        drop(writer);
        requests.confirm_turn("a", 11, &hook(A, X), Instant::now());
        assert_eq!(
            requests.tabs.lock().unwrap().tabs["a"]
                .session
                .as_ref()
                .unwrap()
                .turn
                .as_deref(),
            Some(Z)
        );
        let (pipe, _writer) = helper_pipe();
        let owner = json!({"agent":"codex","owner":"owner"});
        assert!(requests.register("a", 12, &owner, pipe));
        requests.confirm_turn("a", 12, &hook(A, X), Instant::now());
        assert!(requests.tabs.lock().unwrap().tabs["a"].session.is_none());
        requests.report(TAB, State::Idle);
        requests.input(TAB, Enter);
        requests.report(TAB, State::Working);
        requests.confirm_turn("a", 11, &hook(A, Y), Instant::now());
        assert!(requests.tabs.lock().unwrap().tabs["a"].session.is_none());
        requests.confirm_turn("a", 12, &hook(A, Y), Instant::now());
        let mut table = requests.tabs.lock().unwrap();
        let t = table.tabs.get_mut("a").unwrap();
        assert!(t.caller(12, &request(A, Y, "fresh")).is_some());
    }

    #[test]
    fn full_turn_history_refuses_further_codex_work_without_eviction() {
        let (mut t, _writer) = tab("codex");
        t.retired
            .extend((0..MAX_RETIRED_TURNS - 1).map(|i| format!("old-{i}")));
        t.input(Enter);
        t.report(State::Working);
        confirm(&mut t, 11, A, X);
        t.report(State::Done);
        t.input(Enter);
        t.report(State::Working);
        confirm(&mut t, 11, A, Y);
        assert!(t.caller(11, &request(A, Y, "new")).is_none());
        assert!(t.retired.contains("old-0"));
        assert!(t.retired.contains(X));
        assert_eq!(t.retired.len(), MAX_RETIRED_TURNS);
    }

    #[test]
    fn codex_grants_are_bound_to_a_live_main_link_and_an_accepted_turn() {
        let (mut t, writer) = tab("codex");
        let r = request(A, X, "one");
        assert!(t.caller(11, &r).is_none());
        t.report(State::Working);
        confirm(&mut t, 11, A, Z);
        assert!(t.caller(11, &request(A, Z, "automatic")).is_none());
        t.report(State::Idle);
        t.input(Enter);
        t.report(State::Working);
        confirm(&mut t, 11, A, X);
        assert!(t.caller(12, &r).is_none());
        let (origin, scope) = t.caller(11, &r).unwrap();
        assert!(t.caller(11, &r).is_none());
        assert!(Arc::ptr_eq(
            &t.caller(11, &request(A, X, "two")).unwrap().1,
            &scope
        ));
        t.report(State::Done);
        assert!(!origin.current.load(Ordering::Acquire));
        t.input(Enter);
        t.report(State::Working);
        confirm(&mut t, 11, A, Y);
        assert!(Arc::ptr_eq(
            &t.caller(11, &request(A, Y, "three")).unwrap().1,
            &scope
        ));
        drop(writer);
        assert!(t.caller(11, &request(A, Y, "four")).is_none());
    }

    #[test]
    fn an_extra_server_at_startup_cannot_replace_the_main_link() {
        let requests = Requests::new(Path::new("."));
        let (mut t, _first) = tab("codex");
        t.input(Enter);
        t.report(State::Working);
        confirm(&mut t, 11, A, X);
        let (old, _) = t.caller(11, &request(A, X, "one")).unwrap();
        requests.tabs.lock().unwrap().tabs.insert("a".into(), t);
        let (read, _second) = io::pipe().unwrap();
        let file = Arc::new(File::from(OwnedHandle::from(read)));
        assert!(!requests.register("a", 12, &json!({"agent":"codex","owner":"owner"}), file));
        assert!(requests.edit_allowed("a", 11, &old));
    }

    #[test]
    fn codex_results_require_the_original_grant_when_stdout_becomes_ready() {
        use super::super::{Desk, instance};
        use std::io::BufRead;
        use windows::core::HSTRING;

        let service = Service::new(Path::new("."), BTreeMap::new, Desk::default());
        for question in [false, true] {
            for switch in [false, true] {
                let (mut tab, _writer) = tab("codex");
                tab.input(Enter);
                tab.report(State::Working);
                confirm(&mut tab, 11, A, X);
                let mut call = request(A, X, "call");
                if question {
                    call["tool"] = "ask_tavluk".into();
                }
                let (origin, _) = tab.caller(11, &call).unwrap();
                let name = format!(r"\\.\pipe\tavluk-review-{:?}", GUID::new().unwrap());
                let mut server = instance(&HSTRING::from(&name), true).unwrap();
                let mut client = File::options().read(true).write(true).open(name).unwrap();
                let until = Instant::now() + Duration::from_secs(3);
                thread::scope(|scope| {
                    let ready =
                        scope.spawn(|| service.ready_to_return(&mut server, &origin, until));
                    while available(&client) == Some(0) {
                        assert!(Instant::now() < until);
                        thread::sleep(Duration::from_millis(5));
                    }
                    let mut line = String::new();
                    io::BufReader::new(&client).read_line(&mut line).unwrap();
                    assert_eq!(
                        serde_json::from_str::<Value>(&line).unwrap(),
                        json!({"pending":true})
                    );
                    if switch {
                        tab.input(MaySwitch);
                        assert!(tab.link.is_some());
                    }
                    assert!(write(&mut client, json!({"ready":true})));
                    assert_eq!(ready.join().unwrap(), !switch);
                });
            }
        }
    }

    #[test]
    fn overlapping_codex_connections_warn_only_for_requests_in_the_current_turn() {
        for (input, tool, next_turn) in [
            (Paste, None, false),
            (MaySwitch, Some("ask_tavluk"), false),
            (MayQueue, Some("read_tavluk_settings"), false),
            (Paste, Some("read_tavluk_settings"), true),
        ] {
            let requests = Arc::new(Requests::new(Path::new(".")));
            let events = ambiguous_events(&requests);
            requests.configure(true, false, true);
            let address = requests.open(TAB, "pipe").unwrap();
            let token = address.split_once(',').unwrap().0;
            let owner = json!({"agent":"codex","owner":"owner"});
            let (first, _first) = helper_pipe();
            let (second, _second) = helper_pipe();
            assert!(requests.register(token, 11, &owner, first));
            requests.report(TAB, State::Idle);
            requests.input(TAB, input);
            requests.input(TAB, Enter);
            requests.report(TAB, State::Working);
            requests.confirm_turn(token, 11, &hook(A, X), Instant::now());
            let pending = tool.map(|name| {
                let mut call = request(A, X, "one");
                call["tool"] = name.into();
                requests.caller(token, 11, &call).unwrap().0
            });
            if next_turn {
                requests.report(TAB, State::Done);
                requests.input(TAB, Enter);
                requests.report(TAB, State::Working);
                requests.confirm_turn(token, 11, &hook(A, Y), Instant::now());
            }
            assert!(events.try_recv().is_err());
            assert!(!requests.register(token, 12, &owner, second.clone()));
            assert_eq!(
                requests.link_mode(token, &owner, &second),
                Some(LinkMode::HooksOnly)
            );
            if let Some(origin) = pending {
                assert!(!origin.current.load(Ordering::Acquire));
                if !next_turn {
                    assert_eq!(events.try_recv().unwrap(), TAB);
                }
            }
            assert!(events.try_recv().is_err());
        }
    }

    #[test]
    fn overlap_remembers_tool_use_after_revocation_until_the_turn_changes() {
        for (input, next, warn) in [
            (Enter, None, true),
            (Enter, Some(X), true),
            (MaySwitch, None, true),
            (Paste, None, true),
            (MayQueue, None, true),
            (Interrupt, None, true),
            (MayQueue, Some(Y), false),
            (Enter, Some(Y), false),
        ] {
            let requests = Arc::new(Requests::new(Path::new(".")));
            let events = ambiguous_events(&requests);
            let (mut t, _first) = tab("codex");
            t.input(Paste);
            t.input(Enter);
            t.report(State::Working);
            confirm(&mut t, 11, A, X);
            let (old, _) = t.caller(11, &request(A, X, "one")).unwrap();
            t.input(input);
            if let Some(turn) = next {
                confirm(&mut t, 11, A, turn);
            }
            assert!(!old.current.load(Ordering::Acquire));
            assert!(t.caller(11, &request(A, X, "retry")).is_none());
            requests.tabs.lock().unwrap().tabs.insert("a".into(), t);
            let (second, _second) = helper_pipe();
            let owner = json!({"agent":"codex","owner":"owner"});
            assert!(!requests.register("a", 12, &owner, second));
            assert_eq!(events.try_recv().ok(), warn.then_some(TAB));
            assert!(events.try_recv().is_err());
        }
    }

    #[test]
    fn a_wake_and_overlap_warn_only_once_for_the_same_question() {
        for (retry, queued) in [(false, false), (true, false), (false, true)] {
            let requests = Arc::new(Requests::new(Path::new(".")));
            let events = ambiguous_events(&requests);
            let (mut t, _first) = tab("codex");
            t.input(Paste);
            t.input(Enter);
            t.report(State::Working);
            confirm(&mut t, 11, A, X);
            let mut ask = request(A, X, "ask");
            ask["tool"] = "ask_tavluk".into();
            let (old, _) = t.caller(11, &ask).unwrap();
            requests.tabs.lock().unwrap().tabs.insert("a".into(), t);
            requests.wake(TAB, Some("owner"), A);
            assert!(!old.current.load(Ordering::Acquire));
            let stale = Instant::now() - Duration::from_secs(1);
            requests.confirm_turn("a", 11, &hook(A, Z), stale);
            if queued {
                requests.input(TAB, MayQueue);
                requests.confirm_turn("a", 11, &hook(A, Y), Instant::now());
                let table = requests.tabs.lock().unwrap();
                let tab = &table.tabs["a"];
                assert!(matches!(tab.submission, Submission::Ambiguous));
                assert!(tab.session.is_none());
            }
            if retry {
                assert!(requests.caller("a", 11, &request(A, X, "retry")).is_none());
            }
            let (second, _second) = helper_pipe();
            let owner = json!({"agent":"codex","owner":"owner"});
            assert!(!requests.register("a", 12, &owner, second));
            assert_eq!(events.try_recv().ok(), (!queued).then_some(TAB));
            assert!(events.try_recv().is_err());
        }
    }

    #[test]
    fn a_first_request_overtaken_by_overlap_warns_once_but_never_runs() {
        let requests = Arc::new(Requests::new(Path::new(".")));
        let events = ambiguous_events(&requests);
        let (mut t, _first) = tab("codex");
        t.input(Paste);
        t.input(Enter);
        t.report(State::Working);
        confirm(&mut t, 11, A, X);
        requests.tabs.lock().unwrap().tabs.insert("a".into(), t);
        let (second, _second) = helper_pipe();
        let owner = json!({"agent":"codex","owner":"owner"});
        assert!(!requests.register("a", 12, &owner, second));
        let call = request(A, X, "one");
        assert!(requests.caller("a", 12, &call).is_none());
        let mut automatic = call.clone();
        automatic["user_turn"] = false.into();
        assert!(requests.caller("a", 11, &automatic).is_none());
        assert!(events.try_recv().is_err());
        assert!(requests.caller("a", 11, &call).is_none());
        assert_eq!(events.try_recv().ok(), Some(TAB));
        assert!(requests.caller("a", 11, &request(A, X, "two")).is_none());
        assert!(events.try_recv().is_err());
    }

    #[test]
    fn overlapping_codex_connections_keep_only_the_hook_until_the_shell_returns() {
        let requests = Requests::new(Path::new("."));
        requests.configure(true, true, true);
        let address = requests.open(TAB, "pipe").unwrap();
        let token = address.split_once(',').unwrap().0;
        let owner = json!({"agent":"codex","owner":"owner"});
        let other = json!({"agent":"codex","owner":"other"});
        let claude = json!({"agent":"claude","owner":"owner"});
        let (first, _first) = helper_pipe();
        let (second, _second) = helper_pipe();
        assert!(requests.register(token, 11, &owner, first.clone()));
        requests.report(TAB, State::Idle);
        requests.input(TAB, MaySwitch);
        assert!(!requests.register(token, 12, &owner, second.clone()));
        assert_eq!(
            requests.link_mode(token, &owner, &first),
            Some(LinkMode::HooksOnly)
        );
        assert_eq!(
            requests.link_mode(token, &owner, &second),
            Some(LinkMode::HooksOnly)
        );
        assert_eq!(requests.link_mode(token, &other, &second), None);
        assert_eq!(requests.link_mode(token, &claude, &second), None);
        requests.input(TAB, Enter);
        requests.report(TAB, State::Working);
        for pid in [11, 12] {
            requests.confirm_turn(token, pid, &hook(A, X), Instant::now());
            assert!(
                requests
                    .caller(token, pid, &request(A, X, "read"))
                    .is_none()
            );
        }
        requests.prompt(TAB, true);
        assert_eq!(requests.link_mode(token, &owner, &first), None);
        assert_eq!(requests.link_mode(token, &owner, &second), None);
        let (third, _third) = helper_pipe();
        assert!(requests.register(token, 13, &other, third.clone()));
        assert!(!requests.unregister(token, 12, &second));
        assert_eq!(
            requests.link_mode(token, &other, &third),
            Some(LinkMode::Registered)
        );
        assert_eq!(requests.link_mode(token, &owner, &second), None);
        requests.configure(false, true, false);
        assert_eq!(requests.link_mode(token, &other, &third), None);
    }

    #[test]
    fn overlapping_codex_helpers_cannot_keep_a_review_or_reuse_the_old_link() {
        let requests = Requests::new(Path::new("."));
        let (mut t, _first) = tab("codex");
        t.input(MaySwitch);
        t.input(Enter);
        t.report(State::Working);
        confirm(&mut t, 11, A, X);
        let (old, _) = t.caller(11, &request(A, X, "one")).unwrap();
        let mut ask = request(A, X, "two");
        ask["tool"] = "ask_tavluk".into();
        let (pending, _) = t.caller(11, &ask).unwrap();
        requests.tabs.lock().unwrap().tabs.insert("a".into(), t);

        let (read, _second) = io::pipe().unwrap();
        let second = Arc::new(File::from(OwnedHandle::from(read)));
        let owner = json!({"agent":"codex","owner":"owner"});
        assert!(!requests.register("a", 12, &owner, second.clone()));
        assert!(!old.current.load(Ordering::Acquire));
        assert!(!pending.current.load(Ordering::Acquire));
        assert!(!requests.edit_allowed("a", 11, &old));
        requests.report(TAB, State::Idle);
        requests.input(TAB, Enter);
        requests.report(TAB, State::Working);
        {
            let mut table = requests.tabs.lock().unwrap();
            let t = table.tabs.get_mut("a").unwrap();
            assert!(t.caller(11, &request(A, X, "old")).is_none());
            assert!(t.caller(12, &request(B, Y, "new")).is_none());
        }
        assert!(!requests.register("a", 12, &owner, second.clone()));
        requests.prompt(TAB, false);
        let new_owner = json!({"agent":"codex","owner":"new-owner"});
        assert!(requests.register("a", 13, &new_owner, second));
        requests.report(TAB, State::Idle);
        requests.input(TAB, Enter);
        requests.report(TAB, State::Working);
        let mut table = requests.tabs.lock().unwrap();
        let t = table.tabs.get_mut("a").unwrap();
        confirm(t, 13, B, Y);
        assert!(t.caller(13, &request(B, Y, "one")).is_some());
        assert!(t.caller(11, &request(A, Z, "old")).is_none());
    }

    #[test]
    fn blocking_a_second_codex_owner_does_not_reenable_the_first() {
        let requests = Requests::new(Path::new("."));
        let (mut t, _initial) = tab("codex");
        t.link = None;
        requests.tabs.lock().unwrap().tabs.insert("a".into(), t);
        let (first, _first) = helper_pipe();
        let (second, _second) = helper_pipe();
        let first_owner = json!({"agent":"codex","owner":"first-owner"});
        let second_owner = json!({"agent":"codex","owner":"second-owner"});

        for owner in [&first_owner, &second_owner] {
            assert!(requests.register("a", 11, owner, first.clone()));
            requests.report(TAB, State::Idle);
            requests.input(TAB, MaySwitch);
            assert!(!requests.register("a", 12, owner, second.clone()));
            requests.prompt(TAB, false);
        }
        assert!(!requests.register("a", 13, &first_owner, first.clone()));
        assert!(!requests.register("a", 14, &second_owner, second.clone()));
        let other_owner = json!({"agent":"codex","owner":"unambiguous-owner"});
        assert!(requests.register("a", 15, &other_owner, second));
        requests.report(TAB, State::Idle);
        requests.input(TAB, Enter);
        requests.report(TAB, State::Working);
        let mut table = requests.tabs.lock().unwrap();
        let t = table.tabs.get_mut("a").unwrap();
        confirm(t, 15, B, Y);
        assert!(t.caller(15, &request(B, Y, "first")).is_some());
        assert!(t.caller(11, &request(A, X, "late")).is_none());
    }

    #[test]
    fn the_blocked_owner_limit_refuses_codex_until_a_new_tab_generation() {
        let requests = Requests::new(Path::new("."));
        requests.configure(true, true, true);
        let address = requests.open(TAB, "pipe").unwrap();
        let token = address.split_once(',').unwrap().0;
        let (first, _first) = helper_pipe();
        let (second, _second) = helper_pipe();
        for index in 0..4096 {
            let owner = json!({"agent":"codex","owner":format!("owner-{index}")});
            assert!(requests.register(token, 11, &owner, first.clone()));
            requests.report(TAB, State::Idle);
            requests.input(TAB, MaySwitch);
            assert!(!requests.register(token, 12, &owner, second.clone()));
            requests.prompt(TAB, false);
        }
        let oldest = json!({"agent":"codex","owner":"owner-0"});
        let fresh = json!({"agent":"codex","owner":"fresh-owner"});
        assert!(!requests.register(token, 11, &oldest, first.clone()));
        assert!(!requests.register(token, 11, &fresh, first.clone()));
        let claude = json!({"agent":"claude","owner":"claude-owner"});
        assert!(requests.register(token, 13, &claude, second));

        requests.close(TAB);
        let next = Key {
            generation: TAB.generation + 1,
            ..TAB
        };
        let address = requests.open(next, "pipe").unwrap();
        let token = address.split_once(',').unwrap().0;
        assert!(requests.register(token, 11, &oldest, first));
    }

    #[test]
    fn a_switch_before_the_first_codex_link_still_revokes_overlapping_helpers() {
        let requests = Requests::new(Path::new("."));
        let (mut t, _initial) = tab("codex");
        t.link = None;
        requests.tabs.lock().unwrap().tabs.insert("a".into(), t);
        requests.input(TAB, MaySwitch);

        let (first, _first) = helper_pipe();
        let (second, _second) = helper_pipe();
        let owner = json!({"agent":"codex","owner":"owner"});
        assert!(requests.register("a", 11, &owner, first.clone()));
        requests.input(TAB, Enter);
        requests.report(TAB, State::Working);
        let (edit, pending) = {
            let mut table = requests.tabs.lock().unwrap();
            let t = table.tabs.get_mut("a").unwrap();
            confirm(t, 11, A, X);
            let (edit, _) = t.caller(11, &request(A, X, "edit")).unwrap();
            let mut q = request(A, X, "ask");
            q["tool"] = "ask_tavluk".into();
            let (pending, _) = t.caller(11, &q).unwrap();
            (edit, pending)
        };
        assert!(!requests.register("a", 12, &owner, second));
        assert!(!edit.current.load(Ordering::Acquire));
        assert!(!pending.current.load(Ordering::Acquire));
        assert!(!requests.edit_allowed("a", 11, &edit));
        assert!(!requests.register("a", 11, &owner, first));
    }

    #[test]
    fn a_switch_while_busy_before_the_first_codex_link_cannot_discard_a_missing_proof() {
        let requests = Requests::new(Path::new("."));
        let (mut t, _initial) = tab("codex");
        t.link = None;
        requests.tabs.lock().unwrap().tabs.insert("a".into(), t);
        requests.input(TAB, Enter);
        requests.report(TAB, State::Working);
        requests.input(TAB, MaySwitch);

        let (first, _first) = helper_pipe();
        let owner = json!({"agent":"codex","owner":"owner"});
        assert!(requests.register("a", 11, &owner, first));
        {
            let mut table = requests.tabs.lock().unwrap();
            let t = table.tabs.get_mut("a").unwrap();
            assert!(t.caller(11, &request(A, X, "first")).is_none());
        }
        requests.report(TAB, State::Idle);
        requests.input(TAB, Enter);
        requests.report(TAB, State::Working);
        let mut table = requests.tabs.lock().unwrap();
        let t = table.tabs.get_mut("a").unwrap();
        confirm(t, 11, A, X);
        assert!(t.caller(11, &request(A, X, "retry")).is_none());
        confirm(t, 11, B, Y);
        assert!(t.caller(11, &request(B, Y, "new")).is_none());
    }

    #[test]
    fn switching_to_a_different_codex_owner_does_not_make_it_ambiguous() {
        let requests = Requests::new(Path::new("."));
        let (mut t, initial) = tab("codex");
        t.input(MaySwitch);
        drop(initial);
        requests.tabs.lock().unwrap().tabs.insert("a".into(), t);

        let (first, _first) = helper_pipe();
        let (second, _second) = helper_pipe();
        let owner = json!({"agent":"codex","owner":"different-owner"});
        assert!(requests.register("a", 12, &owner, first));
        requests.input(TAB, Enter);
        requests.report(TAB, State::Working);
        let edit = {
            let mut table = requests.tabs.lock().unwrap();
            let t = table.tabs.get_mut("a").unwrap();
            confirm(t, 12, B, Y);
            t.caller(12, &request(B, Y, "edit")).unwrap().0
        };
        assert!(!requests.register("a", 13, &owner, second));
        assert!(requests.edit_allowed("a", 12, &edit));
    }

    #[test]
    fn shell_return_retires_codex_and_a_trailing_prompt_preserves_the_new_link() {
        let requests = Arc::new(Requests::new(Path::new(".")));
        let events = ambiguous_events(&requests);
        let (mut t, _first) = tab("codex");
        let first = t.link.as_ref().unwrap().file.clone();
        t.input(Enter);
        t.report(State::Working);
        confirm(&mut t, 11, A, X);
        let (edit, consent) = t.caller(11, &request(A, X, "edit")).unwrap();
        let mut ask = request(A, X, "ask");
        ask["tool"] = "ask_tavluk".into();
        let (question, _) = t.caller(11, &ask).unwrap();
        requests.tabs.lock().unwrap().tabs.insert("a".into(), t);

        // OSC 133 D and A can bracket the registration of another process.
        requests.prompt(TAB, false);
        assert!(!edit.current.load(Ordering::Acquire));
        assert!(!question.current.load(Ordering::Acquire));
        assert!(!requests.edit_allowed("a", 11, &edit));
        let old_owner = json!({"agent":"codex","owner":"owner"});
        let new_owner = json!({"agent":"codex","owner":"new-owner"});
        let (second, _second) = helper_pipe();
        let (duplicate, _duplicate) = helper_pipe();
        assert!(!requests.register("a", 12, &old_owner, duplicate.clone()));
        assert!(requests.register("a", 13, &new_owner, second));
        requests.prompt(TAB, true);
        assert!(!requests.unregister("a", 11, &first));

        // Enter can be used to foreground a job. It cannot restore A while B runs.
        requests.report(TAB, State::Idle);
        requests.input(TAB, Enter);
        requests.report(TAB, State::Working);
        assert!(!requests.register("a", 12, &old_owner, duplicate.clone()));
        let (fresh, fresh_consent) = {
            let mut table = requests.tabs.lock().unwrap();
            let t = table.tabs.get_mut("a").unwrap();
            assert!(t.caller(11, &request(A, X, "late")).is_none());
            assert!(t.caller(11, &request(A, Y, "retry")).is_none());
            confirm(t, 13, B, Y);
            t.caller(13, &request(B, Y, "first")).unwrap()
        };
        assert!(!Arc::ptr_eq(&consent, &fresh_consent));
        assert!(!requests.register("a", 14, &new_owner, duplicate));
        assert!(requests.edit_allowed("a", 13, &fresh));
        assert!(events.try_recv().is_err());
    }

    #[test]
    fn shell_return_keeps_a_codex_link_without_agent_state() {
        let requests = Requests::new(Path::new("."));
        let t = Tab::new(
            TAB,
            Allowed {
                settings: true,
                ..Allowed::default()
            },
        );
        requests.tabs.lock().unwrap().tabs.insert("a".into(), t);
        let (first, _first) = helper_pipe();
        let owner = json!({"agent":"codex","owner":"owner"});
        assert!(requests.register("a", 11, &owner, first));
        requests.prompt(TAB, false);
        requests.report(TAB, State::Unknown);
        requests.prompt(TAB, false);
        requests.report(TAB, State::Idle);
        requests.input(TAB, Enter);
        requests.report(TAB, State::Working);
        let mut table = requests.tabs.lock().unwrap();
        let t = table.tabs.get_mut("a").unwrap();
        assert!(t.blocked_owners.is_empty());
        confirm(t, 11, A, X);
        assert!(t.caller(11, &request(A, X, "edit")).is_some());
    }

    #[test]
    fn shell_return_remembers_agent_state_after_it_has_been_cleared() {
        let requests = Requests::new(Path::new("."));
        let t = Tab::new(
            TAB,
            Allowed {
                settings: true,
                ..Allowed::default()
            },
        );
        requests.tabs.lock().unwrap().tabs.insert("a".into(), t);
        let (first, _first) = helper_pipe();
        let owner = json!({"agent":"codex","owner":"owner"});
        assert!(requests.register("a", 11, &owner, first.clone()));
        requests.report(TAB, State::Idle);
        requests.report(TAB, State::Unknown);
        requests.prompt(TAB, false);
        assert!(!requests.register("a", 11, &owner, first.clone()));

        let new_owner = json!({"agent":"codex","owner":"new-owner"});
        assert!(requests.register("a", 12, &new_owner, first));
    }

    #[test]
    fn shell_return_blocks_the_switched_codex_owner_even_after_disconnect() {
        let requests = Requests::new(Path::new("."));
        let (t, _first) = tab("codex");
        let first = t.link.as_ref().unwrap().file.clone();
        requests.tabs.lock().unwrap().tabs.insert("a".into(), t);
        requests.input(TAB, MaySwitch);
        assert!(requests.unregister("a", 11, &first));
        // Further terminal input must not forget the known owner.
        requests.input(TAB, MaySwitch);
        requests.prompt(TAB, false);

        let old_owner = json!({"agent":"codex","owner":"owner"});
        let new_owner = json!({"agent":"codex","owner":"new-owner"});
        let (second, _second) = helper_pipe();
        assert!(!requests.register("a", 11, &old_owner, first));
        assert!(requests.register("a", 12, &new_owner, second));
    }

    #[test]
    fn shell_return_after_blocking_a_known_owner_clears_the_switch_for_a_new_link() {
        let requests = Requests::new(Path::new("."));
        let (t, _first) = tab("codex");
        requests.tabs.lock().unwrap().tabs.insert("a".into(), t);
        requests.input(TAB, MaySwitch);
        let owner = json!({"agent":"codex","owner":"owner"});
        let (second, _second) = helper_pipe();
        assert!(!requests.register("a", 12, &owner, second.clone()));
        requests.input(TAB, MaySwitch);
        requests.prompt(TAB, false);

        let new_owner = json!({"agent":"codex","owner":"new-owner"});
        assert!(requests.register("a", 13, &new_owner, second.clone()));
        assert!(!requests.register("a", 14, &new_owner, second));
        requests.report(TAB, State::Idle);
        requests.input(TAB, Enter);
        requests.report(TAB, State::Working);
        let mut table = requests.tabs.lock().unwrap();
        let t = table.tabs.get_mut("a").unwrap();
        confirm(t, 13, B, Y);
        assert!(t.caller(13, &request(B, Y, "first")).is_some());
    }

    #[test]
    fn shell_return_preserves_an_ambiguous_switch_before_any_link() {
        let requests = Requests::new(Path::new("."));
        let t = Tab::new(
            TAB,
            Allowed {
                settings: true,
                ..Allowed::default()
            },
        );
        requests.tabs.lock().unwrap().tabs.insert("a".into(), t);
        requests.report(TAB, State::Idle);
        requests.input(TAB, MaySwitch);
        requests.prompt(TAB, false);
        requests.prompt(TAB, false);

        let owner = json!({"agent":"codex","owner":"owner"});
        let (first, _first) = helper_pipe();
        let (second, _second) = helper_pipe();
        assert!(requests.register("a", 11, &owner, first.clone()));
        assert!(!requests.register("a", 12, &owner, second));
        assert!(!requests.register("a", 11, &owner, first));
    }

    #[test]
    fn shell_return_reaches_the_blocked_owner_limit_without_eviction() {
        let requests = Requests::new(Path::new("."));
        let (mut t, _first) = tab("codex");
        t.blocked_owners
            .extend((0..MAX_BLOCKED_CODEX_OWNERS - 1).map(|i| format!("owner-{i}")));
        requests.tabs.lock().unwrap().tabs.insert("a".into(), t);
        requests.prompt(TAB, false);
        requests.prompt(TAB, false);
        let (second, _second) = helper_pipe();
        {
            let table = requests.tabs.lock().unwrap();
            let t = &table.tabs["a"];
            assert_eq!(t.blocked_owners.len(), MAX_BLOCKED_CODEX_OWNERS);
            assert!(t.blocked_owners.contains("owner"));
            assert!(t.blocked_owners.contains("owner-0"));
        }
        let fresh = json!({"agent":"codex","owner":"fresh"});
        assert!(!requests.register("a", 12, &fresh, second.clone()));
        let claude = json!({"agent":"claude","owner":"claude"});
        assert!(requests.register("a", 13, &claude, second));
    }

    #[test]
    fn a_busy_codex_switch_binds_the_next_user_turn_on_its_hook() {
        for resting in [State::Idle, State::Done] {
            let (mut t, _writer) = tab("codex");
            t.input(Enter);
            t.report(State::Working);
            confirm(&mut t, 11, A, X);
            let (old, old_consent) = t.caller(11, &request(A, X, "first")).unwrap();
            t.input(MaySwitch);
            assert!(!old.current.load(Ordering::Acquire));
            t.report(resting);
            t.input(Enter);
            t.report(State::Working);
            confirm(&mut t, 11, B, Y);
            let (fresh, fresh_consent) = t.caller(11, &request(B, Y, "first")).unwrap();
            assert_eq!(fresh.session, B);
            assert!(!Arc::ptr_eq(&old_consent, &fresh_consent));
            assert!(t.caller(11, &request(A, X, "late")).is_none());
            assert!(t.caller(11, &request(B, Y, "next")).is_some());
        }
    }

    #[test]
    fn a_retired_turn_cannot_start_another_request_even_with_a_new_call_id() {
        let (mut t, _writer) = tab("codex");
        t.input(Enter);
        t.report(State::Working);
        confirm(&mut t, 11, A, X);
        assert!(t.caller(11, &request(A, X, "one")).is_some());
        t.report(State::Done);
        t.input(Enter);
        t.report(State::Working);
        confirm(&mut t, 11, A, X);
        assert!(t.caller(11, &request(A, X, "late")).is_none());
    }

    #[test]
    fn new_conversation_on_a_reused_codex_server_has_no_old_grant_or_pending_question() {
        let (mut t, _writer) = tab("codex");
        t.input(Enter);
        t.report(State::Working);
        confirm(&mut t, 11, A, X);
        let (old, consent) = t.caller(11, &request(A, X, "one")).unwrap();
        let mut ask = request(A, X, "ask");
        ask["tool"] = "ask_tavluk".into();
        let pending = t.caller(11, &ask).unwrap().0;
        t.input(MaySwitch);
        t.report(State::Idle);
        t.input(MaySwitch);
        t.input(Enter);
        t.report(State::Idle);
        t.input(Enter);
        t.report(State::Working);
        assert!(!old.current.load(Ordering::Acquire));
        assert!(!pending.current.load(Ordering::Acquire));
        assert!(t.caller(11, &request(A, X, "late")).is_none());
        confirm(&mut t, 11, B, Y);
        let mut question = request(B, Y, "two");
        question["tool"] = "ask_tavluk".into();
        let (fresh, _) = t.caller(11, &question).unwrap();
        assert_eq!(fresh.session, B);
        let (_, fresh_consent) = t.caller(11, &request(B, Y, "three")).unwrap();
        assert!(!Arc::ptr_eq(&consent, &fresh_consent));
    }

    #[test]
    fn a_mismatched_thread_cannot_bring_a_previous_turn_back_to_life() {
        let (mut t, _writer) = tab("codex");
        t.input(Enter);
        t.report(State::Working);
        confirm(&mut t, 11, A, X);
        assert!(t.caller(11, &request(A, X, "one")).is_some());
        assert!(t.caller(11, &request(B, Z, "two")).is_none());
        t.report(State::Idle);
        t.input(Enter);
        t.report(State::Working);
        confirm(&mut t, 11, A, X);
        assert!(t.caller(11, &request(A, X, "three")).is_none());
        confirm(&mut t, 11, B, Z);
        assert!(t.caller(11, &request(B, Z, "replayed")).is_none());
        confirm(&mut t, 11, B, Y);
        assert!(t.caller(11, &request(B, Y, "four")).is_some());
    }

    #[test]
    fn switching_while_busy_invalidates_both_a_preview_and_later_calls_from_the_old_turn() {
        let (mut t, _writer) = tab("codex");
        t.input(Enter);
        t.report(State::Working);
        confirm(&mut t, 11, A, X);
        let (before, _) = t.caller(11, &request(A, X, "one")).unwrap();
        let mut q = request(A, X, "ask");
        q["tool"] = "ask_tavluk".into();
        let (pending, _) = t.caller(11, &q).unwrap();
        t.input(MaySwitch);
        assert!(!before.current.load(Ordering::Acquire));
        assert!(!pending.current.load(Ordering::Acquire));
        assert!(t.session.is_none());
        assert!(t.caller(11, &request(A, X, "two")).is_none());
        t.report(State::Idle);
        t.input(Enter);
        t.report(State::Working);
        confirm(&mut t, 11, A, X);
        assert!(t.caller(11, &request(A, X, "old")).is_none());
    }

    #[test]
    fn claude_needs_a_matching_pretooluse_and_never_revives_an_old_approval() {
        let (mut t, _writer) = tab("claude");
        assert!(t.start_claude("a", "owner", "startup"));
        t.report(State::Working);
        let mut r = request("a", "x", "one");
        r["agent"] = "claude".into();
        assert!(t.caller(11, &r).is_none());
        t.session
            .as_mut()
            .unwrap()
            .uses
            .insert("one".into(), "read_tavluk_settings".into());
        let (a, consent) = t.caller(11, &r).unwrap();
        assert!(t.caller(11, &r).is_none());
        assert!(!t.start_claude("child", "nested", "startup"));
        assert!(a.current.load(Ordering::Acquire));
        assert!(t.start_claude("b", "owner", "resume"));
        assert!(!a.current.load(Ordering::Acquire));
        t.end_claude("a", "owner");
        assert_eq!(t.session.as_ref().unwrap().id, "b");
        assert!(t.start_claude("a", "owner", "resume"));
        let fresh = t.session.as_ref().unwrap();
        assert!(!Arc::ptr_eq(&fresh.consent, &consent));
        assert!(!Arc::ptr_eq(&fresh.current, &a.current));
        assert!(t.caller(11, &r).is_none());
    }

    #[test]
    fn granting_the_cli_permission_does_not_consume_the_next_proof() {
        let (mut t, _writer) = tab("claude");
        assert!(t.start_claude("a", "owner", "startup"));
        t.report(State::Working);
        let s = t.session.as_mut().unwrap();
        s.uses.insert("abc".into(), "read_tavluk_settings".into());
        let pending = s.origin(TAB, "claude", "before");
        t.report(State::Blocked);
        t.input(Enter);
        assert!(!pending.current.load(Ordering::Acquire));
        t.report(State::Working);
        let mut r = request("a", "x", "abc");
        r["agent"] = "claude".into();
        assert!(t.caller(11, &r).is_some());
        let (mut t, _writer) = tab("codex");
        t.input(Enter);
        t.report(State::Working);
        confirm(&mut t, 11, A, X);
        t.report(State::Blocked);
        t.input(Enter);
        t.report(State::Working);
        assert!(t.caller(11, &request(A, X, "first")).is_some());
    }

    #[test]
    fn uncertain_turns_require_a_new_user_request_and_fresh_read_consent() {
        let (mut t, _writer) = tab("codex");
        t.input(Enter);
        t.report(State::Working);
        confirm(&mut t, 11, A, X);
        let (_, scope) = t.caller(11, &request(A, X, "old")).unwrap();
        t.input(MaySwitch);
        t.report(State::Idle);
        t.report(State::Working);
        assert!(t.caller(11, &request(A, Y, "auto")).is_none());
        t.report(State::Idle);
        t.input(Enter);
        t.report(State::Working);
        assert!(t.caller(11, &request(A, X, "late")).is_none());
        confirm(&mut t, 11, A, Z);
        let (_, fresh) = t.caller(11, &request(A, Z, "new")).unwrap();
        assert!(!Arc::ptr_eq(&scope, &fresh));
    }

    #[test]
    fn disabling_one_feature_leaves_the_other_registered_but_drops_pending_reviews() {
        let requests = Requests::new(Path::new("."));
        requests.configure(true, true, false);
        let address = requests.open(TAB, "pipe").unwrap();
        let token = address.split_once(',').unwrap().0;
        let (mut t, _writer) = tab("claude");
        assert!(t.start_claude("a", "owner", "startup"));
        let grant = t.session.as_ref().unwrap().consent.clone();
        let pending = t.session.as_ref().unwrap().origin(TAB, "claude", "before");
        requests.tabs.lock().unwrap().tabs.insert(token.into(), t);
        requests.configure(false, true, false);
        let table = requests.tabs.lock().unwrap();
        let t = &table.tabs[token];
        assert!(t.allowed.replies && !t.allowed.settings);
        assert!(!pending.current.load(Ordering::Acquire));
        let live = t.session.as_ref().unwrap();
        assert_eq!(live.id, "a");
        assert!(!Arc::ptr_eq(&grant, &live.consent));
    }

    #[test]
    fn overlapping_queue_wake_and_enter_cannot_prove_a_user_turn_in_either_order() {
        for wake_first in [false, true] {
            for working in [false, true] {
                let requests = Requests::new(Path::new("."));
                let (mut t, _writer) = tab("codex");
                if working {
                    t.input(Enter);
                    t.report(State::Working);
                    confirm(&mut t, 11, A, X);
                }
                requests.tabs.lock().unwrap().tabs.insert("a".into(), t);
                if wake_first {
                    requests.wake(TAB, Some("owner"), A);
                    requests.input(TAB, Enter);
                } else {
                    requests.input(TAB, Enter);
                    requests.wake(TAB, Some("owner"), A);
                }
                requests.report(TAB, State::Working);
                assert!(requests.caller("a", 11, &request(A, X, "old")).is_none());
                requests.confirm_turn("a", 11, &hook(A, Y), Instant::now());
                assert!(
                    requests
                        .caller("a", 11, &request(A, Y, "ambiguous"))
                        .is_none()
                );
                requests.report(TAB, State::Done);
                requests.input(TAB, Enter);
                requests.report(TAB, State::Working);
                requests.confirm_turn("a", 11, &hook(B, Z), Instant::now());
                assert!(requests.caller("a", 11, &request(B, Z, "next")).is_none());
            }
        }
    }

    #[test]
    fn two_queue_wakes_require_two_distinct_new_hook_turns_before_manual_input() {
        const NEXT: &str = "01940984-0234-7456-8abc-000000000006";
        for second_hook in [false, true] {
            let requests = Requests::new(Path::new("."));
            let (mut t, _writer) = tab("codex");
            t.input(Enter);
            t.report(State::Working);
            confirm(&mut t, 11, A, X);
            assert!(t.caller(11, &request(A, X, "first")).is_some());
            t.report(State::Done);
            requests.tabs.lock().unwrap().tabs.insert("a".into(), t);

            requests.wake(TAB, Some("owner"), A);
            requests.report(TAB, State::Working);
            requests.report(TAB, State::Done);
            requests.wake(TAB, Some("owner"), B);
            requests.report(TAB, State::Working);
            for (session, turn) in [(A, X), (A, Y), (B, Y)] {
                requests.confirm_turn("a", 11, &hook(session, turn), Instant::now());
                assert!(
                    requests
                        .caller("a", 11, &request(session, turn, "auto"))
                        .is_none()
                );
            }
            if second_hook {
                requests.confirm_turn("a", 11, &hook(B, Z), Instant::now());
                assert!(requests.caller("a", 11, &request(B, Z, "auto")).is_none());
            }
            requests.report(TAB, State::Done);
            requests.input(TAB, Enter);
            requests.report(TAB, State::Working);
            requests.confirm_turn("a", 11, &hook(B, NEXT), Instant::now());
            assert_eq!(
                requests
                    .caller("a", 11, &request(B, NEXT, "next"))
                    .is_some(),
                second_hook
            );
        }
    }

    #[test]
    fn queue_hooks_match_the_latest_eligible_wake_for_the_same_thread() {
        const OTHER: &str = "01940984-0234-7456-8abc-000000000006";
        const NEXT: &str = "01940984-0234-7456-8abc-000000000007";
        for match_last in [false, true] {
            let (mut t, _writer) = tab("codex");
            let first = Instant::now() - Duration::from_millis(3);
            let second = first + Duration::from_millis(1);
            let third = second + Duration::from_millis(1);
            t.wake(A, first);
            t.wake(A, second);
            t.wake(B, third);
            t.report(State::Working);
            t.confirm_turn(11, &hook(A, X), third);
            t.confirm_turn(11, &hook(A, Y), first);
            t.confirm_turn(11, &hook(OTHER, Z), third);
            t.confirm_turn(11, &hook(B, X), third);
            if match_last {
                confirm(&mut t, 11, B, NEXT);
                assert!(t.caller(11, &request(B, NEXT, "auto")).is_none());
            }
            assert!(t.caller(11, &request(OTHER, Z, "different")).is_none());
            t.report(State::Done);
            t.input(Enter);
            t.report(State::Working);
            confirm(&mut t, 11, B, OTHER);
            assert_eq!(
                t.caller(11, &request(B, OTHER, "next")).is_some(),
                match_last
            );
        }
    }

    #[test]
    fn an_unidentifiable_queue_thread_cannot_be_accounted_for_by_a_hook() {
        for thread in ["invalid", ""] {
            let (mut t, _writer) = tab("codex");
            t.wake(thread, Instant::now());
            t.report(State::Working);
            confirm(&mut t, 11, A, X);
            assert!(t.caller(11, &request(A, X, "auto")).is_none());
            t.report(State::Done);
            t.input(Enter);
            t.report(State::Working);
            confirm(&mut t, 11, A, Y);
            assert!(t.caller(11, &request(A, Y, "later")).is_none());
        }
    }

    #[test]
    fn a_tool_or_stale_hook_cannot_account_for_an_unmatched_queue_wake() {
        for (tool_first, matched) in [(false, false), (true, false), (true, true)] {
            let requests = Requests::new(Path::new("."));
            let (t, _writer) = tab("codex");
            requests.tabs.lock().unwrap().tabs.insert("a".into(), t);
            let before_wake = Instant::now() - Duration::from_millis(1);
            requests.wake(TAB, Some("owner"), A);
            requests.report(TAB, State::Working);
            if tool_first {
                assert!(requests.caller("a", 11, &request(A, X, "early")).is_none());
                if matched {
                    requests.confirm_turn("a", 11, &hook(A, X), Instant::now());
                    assert!(requests.caller("a", 11, &request(A, X, "auto")).is_none());
                }
            } else {
                requests.confirm_turn("a", 11, &hook(A, X), before_wake);
            }
            requests.input(TAB, Interrupt);
            requests.report(TAB, State::Idle);
            requests.input(TAB, Enter);
            requests.report(TAB, State::Working);
            requests.confirm_turn("a", 11, &hook(A, Y), Instant::now());
            assert_eq!(
                requests.caller("a", 11, &request(A, Y, "later")).is_some(),
                matched
            );
        }
    }

    #[test]
    fn a_disconnect_with_unmatched_queue_wake_blocks_only_that_codex_owner() {
        for unregister in [false, true] {
            let requests = Requests::new(Path::new("."));
            let (t, writer) = tab("codex");
            let first = t.link.as_ref().unwrap().file.clone();
            requests.tabs.lock().unwrap().tabs.insert("a".into(), t);
            requests.wake(TAB, Some("owner"), A);
            requests.report(TAB, State::Working);
            requests.report(TAB, State::Done);
            if unregister {
                assert!(requests.unregister("a", 11, &first));
            }
            drop(writer);
            let (pipe, _writer2) = helper_pipe();
            let same_owner = json!({"agent":"codex","owner":"owner"});
            assert!(!requests.register("a", 12, &same_owner, pipe.clone()));
            let other_owner = json!({"agent":"codex","owner":"restarted"});
            assert!(requests.register("a", 13, &other_owner, pipe));
            requests.report(TAB, State::Idle);
            requests.input(TAB, Enter);
            requests.report(TAB, State::Working);
            requests.confirm_turn("a", 11, &hook(A, X), Instant::now());
            assert!(requests.caller("a", 13, &request(A, X, "old")).is_none());
            requests.confirm_turn("a", 13, &hook(B, Y), Instant::now());
            assert!(requests.caller("a", 13, &request(B, Y, "new")).is_some());
        }
    }

    #[test]
    fn a_reconnected_codex_owner_keeps_its_tab_queue_risk() {
        let requests = Requests::new(Path::new("."));
        let (mut t, _initial) = tab("codex");
        let first = t.link.as_ref().unwrap().file.clone();
        t.report(State::Done);
        t.input(MayQueue);
        requests.tabs.lock().unwrap().tabs.insert("a".into(), t);
        assert!(requests.unregister("a", 11, &first));

        let (pipe, _writer) = helper_pipe();
        let owner = json!({"agent":"codex","owner":"owner"});
        assert!(requests.register("a", 12, &owner, pipe.clone()));
        requests.input(TAB, Enter);
        requests.report(TAB, State::Working);
        requests.confirm_turn("a", 12, &hook(A, X), Instant::now());
        assert!(requests.caller("a", 12, &request(A, X, "manual")).is_some());
        requests.report(TAB, State::Done);
        assert!(requests.unregister("a", 12, &pipe));

        requests.wake(TAB, Some("owner"), A);
        assert!(requests.register("a", 13, &owner, pipe));
        requests.report(TAB, State::Working);
        requests.confirm_turn("a", 13, &hook(A, Y), Instant::now());
        requests.report(TAB, State::Done);
        requests.input(TAB, Enter);
        requests.report(TAB, State::Working);
        requests.confirm_turn("a", 13, &hook(A, Z), Instant::now());
        assert!(
            requests
                .caller("a", 13, &request(A, Z, "automatic"))
                .is_none()
        );
    }

    #[test]
    fn a_tab_queue_risk_cannot_stop_a_different_codex_owner() {
        for wake_while_disconnected in [false, true] {
            let requests = Requests::new(Path::new("."));
            let (mut t, initial) = tab("codex");
            let first = t.link.as_ref().unwrap().file.clone();
            t.report(State::Done);
            t.input(MayQueue);
            requests.tabs.lock().unwrap().tabs.insert("a".into(), t);
            if wake_while_disconnected {
                assert!(requests.unregister("a", 11, &first));
                requests.wake(TAB, Some("owner"), A);
            }
            drop(initial);

            let (pipe, _writer) = helper_pipe();
            let fresh = json!({"agent":"codex","owner":"fresh"});
            assert!(requests.register("a", 12, &fresh, pipe.clone()));
            requests.wake(TAB, Some("fresh"), B);
            requests.report(TAB, State::Working);
            requests.confirm_turn("a", 12, &hook(B, X), Instant::now());
            assert!(requests.caller("a", 12, &request(B, X, "auto")).is_none());
            requests.report(TAB, State::Done);
            requests.input(TAB, Enter);
            requests.report(TAB, State::Working);
            requests.confirm_turn("a", 12, &hook(B, Y), Instant::now());
            assert!(requests.caller("a", 12, &request(B, Y, "manual")).is_some());

            assert!(requests.unregister("a", 12, &pipe));
            let old = json!({"agent":"codex","owner":"owner"});
            assert!(!requests.register("a", 13, &old, pipe));
        }
    }

    #[test]
    fn an_automatic_wake_before_a_new_codex_link_cannot_prove_a_manual_turn() {
        for unregister in [true, false] {
            let requests = Requests::new(Path::new("."));
            let (mut t, initial) = tab("codex");
            let first = t.link.as_ref().unwrap().file.clone();
            t.report(State::Working);
            t.input(MayQueue);
            t.report(State::Done);
            requests.tabs.lock().unwrap().tabs.insert("a".into(), t);
            if unregister {
                assert!(requests.unregister("a", 11, &first));
            }
            drop(initial);

            // The new owner has registered for messages before its requests link.
            requests.wake(TAB, Some("fresh"), B);
            let (pipe, _writer) = helper_pipe();
            let fresh = json!({"agent":"codex","owner":"fresh"});
            assert!(requests.register("a", 12, &fresh, pipe));
            requests.input(TAB, Enter);
            requests.report(TAB, State::Working);
            requests.confirm_turn("a", 12, &hook(B, X), Instant::now());
            assert!(
                requests
                    .caller("a", 12, &request(B, X, "automatic"))
                    .is_none()
            );
        }
    }

    #[test]
    fn tab_before_a_new_codex_link_cannot_consume_that_owners_wake() {
        for (unregister, reconnect) in [(true, false), (false, false), (true, true)] {
            let requests = Requests::new(Path::new("."));
            let (mut t, initial) = tab("codex");
            let first = t.link.as_ref().unwrap().file.clone();
            t.input(MaySwitch);
            requests.tabs.lock().unwrap().tabs.insert("a".into(), t);
            if unregister {
                assert!(requests.unregister("a", 11, &first));
            }
            drop(initial);

            requests.report(TAB, State::Working);
            requests.input(TAB, MayQueue);
            requests.report(TAB, State::Done);
            if reconnect {
                let (old_pipe, _old_writer) = helper_pipe();
                let old = json!({"agent":"codex","owner":"owner"});
                assert!(requests.register("a", 13, &old, old_pipe.clone()));
                assert!(requests.unregister("a", 13, &old_pipe));
                requests.prompt(TAB, false);
                requests.report(TAB, State::Done);
            }
            let (pipe, _writer) = helper_pipe();
            let fresh = json!({"agent":"codex","owner":"fresh"});
            assert!(requests.register("a", 12, &fresh, pipe));
            requests.wake(TAB, Some("fresh"), B);
            requests.report(TAB, State::Working);
            requests.confirm_turn("a", 12, &hook(B, Y), Instant::now());
            assert!(requests.caller("a", 12, &request(B, Y, "queued")).is_none());

            requests.report(TAB, State::Done);
            requests.input(TAB, Enter);
            requests.report(TAB, State::Working);
            requests.confirm_turn("a", 12, &hook(B, X), Instant::now());
            assert!(
                requests
                    .caller("a", 12, &request(B, X, "automatic"))
                    .is_none()
            );
        }
    }

    #[test]
    fn a_pending_wake_for_a_new_codex_owner_survives_a_late_shell_prompt() {
        for fresh_hook in [false, true] {
            let requests = Requests::new(Path::new("."));
            let (mut t, _initial) = tab("codex");
            let first = t.link.as_ref().unwrap().file.clone();
            t.report(State::Done);
            t.input(MayQueue);
            requests.tabs.lock().unwrap().tabs.insert("a".into(), t);
            assert!(requests.unregister("a", 11, &first));
            let before_wake = Instant::now() - Duration::from_millis(1);
            requests.wake(TAB, Some("fresh"), B);
            let after_wake = Instant::now();
            requests.prompt(TAB, false);
            requests.report(TAB, State::Done);

            let (pipe, _writer) = helper_pipe();
            let fresh = json!({"agent":"codex","owner":"fresh"});
            assert!(requests.register("a", 12, &fresh, pipe));
            requests.report(TAB, State::Working);
            let started = if fresh_hook { after_wake } else { before_wake };
            requests.confirm_turn("a", 12, &hook(B, X), started);
            assert!(
                requests
                    .caller("a", 12, &request(B, X, "automatic"))
                    .is_none()
            );
            requests.report(TAB, State::Done);
            requests.input(TAB, Enter);
            requests.report(TAB, State::Working);
            requests.confirm_turn("a", 12, &hook(B, Y), Instant::now());
            assert_eq!(
                requests.caller("a", 12, &request(B, Y, "manual")).is_some(),
                fresh_hook
            );
        }
    }

    #[test]
    fn a_pending_wake_and_manual_input_overlap_in_either_order() {
        for input in [Enter, MayQueue] {
            for wake_first in [false, true] {
                let requests = Requests::new(Path::new("."));
                let (mut t, _initial) = tab("codex");
                t.link = None;
                t.report(State::Done);
                requests.tabs.lock().unwrap().tabs.insert("a".into(), t);
                if wake_first {
                    requests.wake(TAB, Some("owner"), A);
                    requests.input(TAB, input);
                } else {
                    requests.input(TAB, input);
                    requests.wake(TAB, Some("owner"), A);
                }
                let (pipe, _writer) = helper_pipe();
                let owner = json!({"agent":"codex","owner":"owner"});
                assert!(requests.register("a", 11, &owner, pipe));
                requests.report(TAB, State::Working);
                requests.confirm_turn("a", 11, &hook(A, X), Instant::now());
                assert!(
                    requests
                        .caller("a", 11, &request(A, X, "ambiguous"))
                        .is_none()
                );
                requests.report(TAB, State::Done);
                requests.input(TAB, Enter);
                requests.report(TAB, State::Working);
                requests.confirm_turn("a", 11, &hook(A, Y), Instant::now());
                assert!(requests.caller("a", 11, &request(A, Y, "late")).is_none());
            }
        }
    }

    #[test]
    fn an_old_codex_reconnect_cannot_hide_input_overlapping_the_new_owners_pending_wake() {
        for input in [MayQueue, Enter] {
            let requests = Requests::new(Path::new("."));
            let (mut t, _initial) = tab("codex");
            let first = t.link.as_ref().unwrap().file.clone();
            t.report(State::Done);
            requests.tabs.lock().unwrap().tabs.insert("a".into(), t);
            assert!(requests.unregister("a", 11, &first));
            requests.wake(TAB, Some("fresh"), B);

            let (old_pipe, _old_writer) = helper_pipe();
            let old = json!({"agent":"codex","owner":"owner"});
            assert!(requests.register("a", 12, &old, old_pipe.clone()));
            requests.input(TAB, input);
            if input == Enter {
                requests.report(TAB, State::Working);
                requests.confirm_turn("a", 12, &hook(A, X), Instant::now());
                assert!(
                    requests
                        .caller("a", 12, &request(A, X, "old-manual"))
                        .is_some()
                );
                requests.report(TAB, State::Done);
            }
            assert!(requests.unregister("a", 12, &old_pipe));

            let (pipe, _writer) = helper_pipe();
            let fresh = json!({"agent":"codex","owner":"fresh"});
            assert!(requests.register("a", 13, &fresh, pipe));
            requests.report(TAB, State::Working);
            requests.confirm_turn("a", 13, &hook(B, Y), Instant::now());
            assert!(requests.caller("a", 13, &request(B, Y, "manual")).is_none());
            requests.report(TAB, State::Done);
            requests.input(TAB, Enter);
            requests.report(TAB, State::Working);
            requests.confirm_turn("a", 13, &hook(B, Z), Instant::now());
            assert!(
                requests
                    .caller("a", 13, &request(B, Z, "automatic"))
                    .is_none()
            );
        }
    }

    #[test]
    fn a_late_shell_prompt_cannot_clear_an_enter_overlapping_a_pending_wake() {
        let requests = Arc::new(Requests::new(Path::new(".")));
        let events = ambiguous_events(&requests);
        let (mut t, _initial) = tab("codex");
        t.link = None;
        t.report(State::Done);
        requests.tabs.lock().unwrap().tabs.insert("a".into(), t);
        requests.wake(TAB, Some("fresh"), B);
        requests.input(TAB, Enter);
        requests.prompt(TAB, false);
        assert!(events.try_recv().is_err());

        let (pipe, _writer) = helper_pipe();
        let fresh = json!({"agent":"codex","owner":"fresh"});
        assert!(requests.register("a", 12, &fresh, pipe));
        requests.prompt(TAB, false);
        requests.prompt(TAB, false);

        requests.report(TAB, State::Done);
        requests.input(TAB, Enter);
        requests.report(TAB, State::Working);
        requests.confirm_turn("a", 12, &hook(B, X), Instant::now());
        assert!(
            requests
                .caller("a", 12, &request(B, X, "automatic"))
                .is_none()
        );
        assert_eq!(events.try_recv().ok(), Some(TAB));
        assert!(events.try_recv().is_err());
    }

    #[test]
    fn a_shell_prompt_warns_once_when_it_removes_a_link_with_an_unresolved_wake() {
        let mut warnings = Vec::new();
        for (tab_queued, completed) in [(false, false), (true, false), (false, true)] {
            let requests = Arc::new(Requests::new(Path::new(".")));
            let events = ambiguous_events(&requests);
            let (mut t, _initial) = tab("codex");
            t.link = None;
            t.report(State::Done);
            requests.tabs.lock().unwrap().tabs.insert("a".into(), t);
            requests.wake(TAB, Some("fresh"), B);
            if tab_queued {
                requests.input(TAB, MayQueue);
            }
            requests.prompt(TAB, false);
            assert!(events.try_recv().is_err());

            let (pipe, _writer) = helper_pipe();
            let fresh = json!({"agent":"codex","owner":"fresh"});
            assert!(requests.register("a", 12, &fresh, pipe.clone()));
            if completed {
                requests.report(TAB, State::Working);
                requests.confirm_turn("a", 12, &hook(B, Y), Instant::now());
                requests.report(TAB, State::Done);
            }
            requests.prompt(TAB, false);
            assert!(!requests.unregister("a", 12, &pipe));
            warnings.push(events.try_iter().collect::<Vec<_>>());
            requests.prompt(TAB, false);
            assert!(events.try_recv().is_err());
        }
        assert_eq!(warnings, [vec![TAB], vec![TAB], vec![]]);
    }

    #[test]
    fn a_shell_prompt_retires_an_unlinked_owners_wake_before_the_next_owners_wake() {
        let requests = Requests::new(Path::new("."));
        let (mut t, _initial) = tab("codex");
        let old_pipe = t.link.as_ref().unwrap().file.clone();
        t.report(State::Done);
        requests.tabs.lock().unwrap().tabs.insert("a".into(), t);
        assert!(requests.unregister("a", 11, &old_pipe));
        requests.wake(TAB, Some("owner"), A);
        requests.prompt(TAB, false);
        requests.report(TAB, State::Done);
        requests.wake(TAB, Some("fresh"), B);

        let (fresh_pipe, _fresh_writer) = helper_pipe();
        let fresh = json!({"agent":"codex","owner":"fresh"});
        assert!(requests.register("a", 12, &fresh, fresh_pipe.clone()));
        requests.report(TAB, State::Working);
        requests.confirm_turn("a", 11, &hook(A, X), Instant::now());
        assert!(requests.caller("a", 12, &request(A, X, "old")).is_none());
        requests.confirm_turn("a", 12, &hook(B, Y), Instant::now());
        assert!(
            requests
                .caller("a", 12, &request(B, Y, "automatic"))
                .is_none()
        );
        requests.report(TAB, State::Done);
        requests.input(TAB, Enter);
        requests.report(TAB, State::Working);
        requests.confirm_turn("a", 12, &hook(B, Z), Instant::now());
        assert!(requests.caller("a", 12, &request(B, Z, "manual")).is_some());

        assert!(requests.unregister("a", 12, &fresh_pipe));
        let old = json!({"agent":"codex","owner":"owner"});
        assert!(!requests.register("a", 13, &old, old_pipe));
    }

    #[test]
    fn an_unlinked_enter_survives_a_late_prompt_before_a_new_owners_wake() {
        let mut results = Vec::new();
        for (old_wake, stale_link) in [(false, false), (true, false), (false, true)] {
            for wake_first in [false, true] {
                let requests = Requests::new(Path::new("."));
                let (mut t, initial) = tab("codex");
                if !stale_link {
                    t.link = None;
                }
                t.report(State::Done);
                requests.tabs.lock().unwrap().tabs.insert("a".into(), t);
                drop(initial);
                if old_wake {
                    requests.wake(TAB, Some("owner"), A);
                }
                requests.input(TAB, Enter);
                requests.prompt(TAB, false);
                requests.report(TAB, State::Done);

                if wake_first {
                    requests.wake(TAB, Some("fresh"), B);
                }
                let (pipe, _writer) = helper_pipe();
                let fresh = json!({"agent":"codex","owner":"fresh"});
                let registered = requests.register("a", 12, &fresh, pipe);
                if !wake_first {
                    requests.wake(TAB, Some("fresh"), B);
                }
                requests.report(TAB, State::Working);
                requests.confirm_turn("a", 12, &hook(B, Y), Instant::now());
                let manual = requests.caller("a", 12, &request(B, Y, "manual")).is_some();
                requests.report(TAB, State::Done);
                requests.input(TAB, Enter);
                requests.report(TAB, State::Working);
                requests.confirm_turn("a", 12, &hook(B, Z), Instant::now());
                let automatic = requests
                    .caller("a", 12, &request(B, Z, "automatic"))
                    .is_some();
                results.push((
                    old_wake,
                    stale_link,
                    wake_first,
                    registered,
                    [manual, automatic],
                ));
            }
        }
        let expected: Vec<_> = results
            .iter()
            .map(|&(old_wake, stale_link, wake_first, _, _)| {
                (old_wake, stale_link, wake_first, true, [false, false])
            })
            .collect();
        assert_eq!(results, expected);
    }

    #[test]
    fn early_input_cannot_consume_a_wake_at_codex_startup() {
        let mut authorizations = Vec::new();
        for state in [State::Shell, State::Unknown] {
            for (early_input, register_first) in [(Enter, false), (Enter, true), (MayQueue, false)]
            {
                let requests = Requests::new(Path::new("."));
                let (mut t, _initial) = tab("codex");
                t.link = None;
                t.report(state);
                requests.tabs.lock().unwrap().tabs.insert("a".into(), t);
                if state == State::Shell {
                    requests.prompt(TAB, true); // OSC 133 A
                    requests.input(TAB, Enter); // Launch Codex from the shell.
                }

                let (pipe, _writer) = helper_pipe();
                let fresh = json!({"agent":"codex","owner":"fresh"});
                if register_first {
                    assert!(requests.register("a", 12, &fresh, pipe.clone()));
                }
                requests.input(TAB, early_input);
                if !register_first {
                    assert!(requests.register("a", 12, &fresh, pipe));
                }
                requests.report(TAB, State::Done);
                requests.wake(TAB, Some("fresh"), B);
                requests.report(TAB, State::Working);
                requests.confirm_turn("a", 12, &hook(B, Y), Instant::now());
                let manual = requests.caller("a", 12, &request(B, Y, "manual")).is_some();
                requests.report(TAB, State::Done);
                requests.input(TAB, Enter);
                requests.report(TAB, State::Working);
                requests.confirm_turn("a", 12, &hook(B, Z), Instant::now());
                let automatic = requests
                    .caller("a", 12, &request(B, Z, "automatic"))
                    .is_some();
                authorizations.push([manual, automatic]);
            }
        }
        assert_eq!(authorizations, [[false, false]; 6]);
    }

    #[test]
    fn line_feed_at_shell_start_cannot_hide_the_next_early_enter() {
        for prompt_first in [false, true] {
            let requests = Requests::new(Path::new("."));
            let (mut t, _initial) = tab("codex");
            t.link = None;
            t.report(State::Unknown);
            requests.tabs.lock().unwrap().tabs.insert("a".into(), t);
            if prompt_first {
                requests.prompt(TAB, true);
            }
            requests.input(TAB, LineFeed);
            if !prompt_first {
                requests.prompt(TAB, true);
            }
            requests.input(TAB, Enter);

            let (pipe, _writer) = helper_pipe();
            let fresh = json!({"agent":"codex","owner":"fresh"});
            assert!(requests.register("a", 12, &fresh, pipe));
            requests.report(TAB, State::Done);
            requests.wake(TAB, Some("fresh"), B);
            requests.report(TAB, State::Working);
            requests.confirm_turn("a", 12, &hook(B, Y), Instant::now());
            assert!(requests.caller("a", 12, &request(B, Y, "early")).is_none());
            requests.report(TAB, State::Done);
            requests.input(TAB, Enter);
            requests.report(TAB, State::Working);
            requests.confirm_turn("a", 12, &hook(B, Z), Instant::now());
            assert!(
                requests
                    .caller("a", 12, &request(B, Z, "automatic"))
                    .is_none()
            );
        }
    }

    #[test]
    fn shell_paste_before_launch_preserves_the_first_enter_and_after_launch_blocks_a_wake() {
        for after_launch in [false, true] {
            let requests = Requests::new(Path::new("."));
            let (mut t, _initial) = tab("codex");
            t.link = None;
            requests.tabs.lock().unwrap().tabs.insert("a".into(), t);
            requests.prompt(TAB, true);
            if after_launch {
                requests.input(TAB, Enter);
            }
            requests.input(TAB, Paste);
            requests.input(TAB, BracketedPaste);
            if !after_launch {
                requests.input(TAB, Enter);
            }

            let (pipe, _writer) = helper_pipe();
            let fresh = json!({"agent":"codex","owner":"fresh"});
            assert!(requests.register("a", 12, &fresh, pipe));
            requests.report(TAB, State::Done);
            requests.wake(TAB, Some("fresh"), B);
            requests.report(TAB, State::Working);
            requests.confirm_turn("a", 12, &hook(B, Y), Instant::now());
            assert!(
                requests
                    .caller("a", 12, &request(B, Y, "automatic"))
                    .is_none()
            );
            requests.report(TAB, State::Done);
            requests.input(TAB, Enter);
            requests.report(TAB, State::Working);
            requests.confirm_turn("a", 12, &hook(B, Z), Instant::now());
            assert_eq!(
                requests.caller("a", 12, &request(B, Z, "next")).is_some(),
                !after_launch
            );
        }
    }

    #[test]
    fn a_busy_paste_leaves_one_submission_to_identify_with_the_current_hook() {
        for (submit, matched) in [(false, false), (true, false), (true, true)] {
            let (mut t, _writer) = tab("codex");
            t.input(Enter);
            t.report(State::Working);
            confirm(&mut t, 11, A, X);
            let (pending, _) = t.caller(11, &request(A, X, "old")).unwrap();

            t.input(Paste);
            t.input(BracketedPaste);
            t.input(Paste);
            t.input(BracketedPaste);
            assert!(!pending.current.load(Ordering::Acquire));
            if submit {
                t.input(Enter);
            }
            if matched {
                confirm(&mut t, 11, A, X);
            }
            t.report(State::Done);
            t.input(Enter);
            t.report(State::Working);
            confirm(&mut t, 11, A, Y);
            assert_eq!(
                t.caller(11, &request(A, Y, "next")).is_some(),
                !submit || matched
            );
        }
    }

    #[test]
    fn a_paste_while_working_can_precede_the_first_confirmation() {
        // The terminal may report Working before the first submit hook arrives.
        // Repeating the same turn ID after two overlapping submissions proves neither.
        for confirmed_before_steering in [false, true] {
            for tool in ["ask_tavluk", "read_tavluk_settings"] {
                let (mut t, _writer) = tab("codex");
                t.input(Enter);
                t.report(State::Working);
                t.input(Paste);
                t.input(BracketedPaste);
                if confirmed_before_steering {
                    confirm(&mut t, 11, A, X);
                }
                t.input(Enter);
                if !confirmed_before_steering {
                    confirm(&mut t, 11, A, X);
                }
                confirm(&mut t, 11, A, X);
                t.report(State::Done);
                t.report(State::Idle);
                t.input(Enter);
                t.report(State::Working);
                confirm(&mut t, 11, A, Y);
                let mut next = request(A, Y, "next");
                next["tool"] = tool.into();
                assert_eq!(
                    t.caller(11, &next).is_some(),
                    confirmed_before_steering,
                    "{tool}"
                );
            }
        }
    }

    #[test]
    fn a_paste_before_working_requires_a_matched_steering_hook_before_the_next_enter() {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        enum FirstHook {
            BeforePaste,
            BeforeWorking,
            BeforeSteering,
            AfterSteering,
        }

        #[derive(Clone, Copy, Debug)]
        enum SteeringHook {
            Repeat,
            Fresh,
            Missing,
            EarlyRepeat,
            EarlyFresh,
        }

        let first_hooks = [
            FirstHook::BeforePaste,
            FirstHook::BeforeWorking,
            FirstHook::BeforeSteering,
            FirstHook::AfterSteering,
        ];
        let steering_hooks = [
            SteeringHook::Repeat,
            SteeringHook::Fresh,
            SteeringHook::Missing,
            SteeringHook::EarlyRepeat,
            SteeringHook::EarlyFresh,
        ];
        let cases = first_hooks
            .into_iter()
            .flat_map(|first| steering_hooks.map(|steering| (true, first, steering)))
            .chain([(false, FirstHook::BeforePaste, SteeringHook::Repeat)]);
        let ask = |turn, call| {
            let mut question = request(A, turn, call);
            question["tool"] = "ask_tavluk".into();
            question
        };

        for case @ (paste, first, steering) in cases {
            let (mut t, _writer) = tab("codex");
            t.input(Enter);
            let observed_since = t.observed_since;
            let first_at = observed_since + Duration::from_millis(1);
            let steering_at = observed_since + Duration::from_millis(3);
            if first == FirstHook::BeforePaste {
                t.confirm_turn(11, &hook(A, X), first_at);
            }
            let pending = t
                .session
                .as_ref()
                .map(|s| (s.current.clone(), s.questions.clone()));
            if paste {
                t.input(Paste);
                t.input(BracketedPaste);
            } else {
                t.input(MaySwitch);
            }
            if let Some((current, questions)) = pending {
                assert!(!current.load(Ordering::Acquire));
                assert!(!questions.load(Ordering::Acquire));
            }
            if paste {
                assert_eq!(t.observed_since, observed_since, "{case:?}");
            }
            if first == FirstHook::BeforeWorking {
                t.confirm_turn(11, &hook(A, X), first_at);
            }

            t.report(State::Working);
            if first == FirstHook::BeforeSteering {
                t.confirm_turn(11, &hook(A, X), first_at);
            }
            assert!(
                t.session.as_ref().is_none_or(|s| s.turn.is_none()),
                "{case:?}"
            );
            if first != FirstHook::AfterSteering {
                assert!(t.caller(11, &ask(X, "before_steer")).is_none(), "{case:?}");
            }
            t.input(Enter);

            if first == FirstHook::AfterSteering {
                assert!(matches!(t.submission, Submission::Ambiguous), "{case:?}");
                t.confirm_turn(11, &hook(A, X), steering_at + Duration::from_millis(1));
            } else {
                let Submission::Steering { at, .. } = &mut t.submission else {
                    panic!("{case:?}");
                };
                // Set the boundary independently of how fast the test thread runs.
                *at = steering_at;
            }
            let confirmation = match steering {
                SteeringHook::Repeat => Some((X, steering_at + Duration::from_millis(2))),
                SteeringHook::Fresh => Some((Y, steering_at + Duration::from_millis(2))),
                SteeringHook::Missing => None,
                SteeringHook::EarlyRepeat => Some((X, steering_at - Duration::from_millis(1))),
                SteeringHook::EarlyFresh => Some((Y, steering_at - Duration::from_millis(1))),
            };
            if let Some((turn, started)) = confirmation {
                t.confirm_turn(11, &hook(A, turn), started);
            }
            assert!(t.caller(11, &ask(X, "old")).is_none(), "{case:?}");
            assert!(t.caller(11, &ask(Y, "steering")).is_none(), "{case:?}");

            t.report(State::Done);
            t.input(Enter);
            t.report(State::Working);
            assert!(t.caller(11, &ask(Z, "unconfirmed")).is_none(), "{case:?}");
            let next_at = t.observed_since;
            t.confirm_turn(11, &hook(A, Z), next_at);
            let expected = paste
                && first != FirstHook::AfterSteering
                && matches!(steering, SteeringHook::Repeat | SteeringHook::Fresh);
            assert_eq!(
                t.caller(11, &ask(Z, "next")).is_some(),
                expected,
                "{case:?}"
            );
        }
    }

    #[test]
    fn a_second_enter_before_working_cannot_use_a_hook_preserved_by_paste() {
        let (mut t, _writer) = tab("codex");
        t.input(Enter);
        confirm(&mut t, 11, A, X);
        t.input(Paste);
        t.input(BracketedPaste);
        t.input(Enter);
        t.report(State::Working);
        confirm(&mut t, 11, A, X);
        assert!(t.caller(11, &request(A, X, "repeated")).is_none());
        t.report(State::Done);
        t.input(Enter);
        t.report(State::Working);
        confirm(&mut t, 11, A, Y);
        assert!(t.caller(11, &request(A, Y, "next")).is_none());
    }

    #[test]
    fn a_shell_launch_enter_preserves_an_unlinked_enter_before_a_new_wake() {
        let requests = Requests::new(Path::new("."));
        let (mut t, _initial) = tab("codex");
        t.link = None;
        t.report(State::Done);
        requests.tabs.lock().unwrap().tabs.insert("a".into(), t);
        requests.wake(TAB, Some("owner"), A);
        requests.input(TAB, Enter);
        requests.prompt(TAB, true); // A delayed OSC 133 A follows the unlinked Enter.
        requests.input(TAB, Enter);
        requests.report(TAB, State::Done);
        requests.wake(TAB, Some("fresh"), B);

        let (pipe, _writer) = helper_pipe();
        let fresh = json!({"agent":"codex","owner":"fresh"});
        assert!(requests.register("a", 12, &fresh, pipe));
        requests.report(TAB, State::Working);
        requests.confirm_turn("a", 12, &hook(B, Y), Instant::now());
        assert!(
            requests
                .caller("a", 12, &request(B, Y, "automatic"))
                .is_none()
        );
        requests.report(TAB, State::Done);
        requests.input(TAB, Enter);
        requests.report(TAB, State::Working);
        requests.confirm_turn("a", 12, &hook(B, Z), Instant::now());
        assert!(
            requests
                .caller("a", 12, &request(B, Z, "automatic"))
                .is_none()
        );
    }

    #[test]
    fn multiple_returns_or_line_feeds_cannot_share_the_first_shell_launch() {
        for input in [NonFinalEnter, RepeatedLineFeed] {
            let requests = Requests::new(Path::new("."));
            let (mut t, _initial) = tab("codex");
            t.link = None;
            requests.tabs.lock().unwrap().tabs.insert("a".into(), t);
            requests.prompt(TAB, true);
            requests.input(TAB, input);

            let (pipe, _writer) = helper_pipe();
            let fresh = json!({"agent":"codex","owner":"fresh"});
            assert!(requests.register("a", 12, &fresh, pipe));
            requests.report(TAB, State::Done);
            requests.wake(TAB, Some("fresh"), B);
            requests.report(TAB, State::Working);
            requests.confirm_turn("a", 12, &hook(B, Y), Instant::now());
            assert!(requests.caller("a", 12, &request(B, Y, "early")).is_none());
            requests.report(TAB, State::Done);
            requests.input(TAB, Enter);
            requests.report(TAB, State::Working);
            requests.confirm_turn("a", 12, &hook(B, Z), Instant::now());
            assert!(
                requests
                    .caller("a", 12, &request(B, Z, "automatic"))
                    .is_none()
            );
        }
    }

    #[test]
    fn an_enter_after_shell_command_end_survives_a_later_shell_start() {
        let requests = Requests::new(Path::new("."));
        let (mut t, _initial) = tab("codex");
        t.link = None;
        requests.tabs.lock().unwrap().tabs.insert("a".into(), t);
        requests.prompt(TAB, false); // OSC 133 D
        requests.input(TAB, Enter);
        requests.prompt(TAB, true); // OSC 133 A
        requests.input(TAB, Enter);

        let (pipe, _writer) = helper_pipe();
        let fresh = json!({"agent":"codex","owner":"fresh"});
        assert!(requests.register("a", 12, &fresh, pipe));
        requests.report(TAB, State::Done);
        requests.wake(TAB, Some("fresh"), B);
        requests.report(TAB, State::Working);
        requests.confirm_turn("a", 12, &hook(B, Y), Instant::now());
        assert!(requests.caller("a", 12, &request(B, Y, "early")).is_none());
        requests.report(TAB, State::Done);
        requests.input(TAB, Enter);
        requests.report(TAB, State::Working);
        requests.confirm_turn("a", 12, &hook(B, Z), Instant::now());
        assert!(
            requests
                .caller("a", 12, &request(B, Z, "automatic"))
                .is_none()
        );
    }

    #[test]
    fn shell_completion_and_the_launch_enter_allow_a_later_manual_turn() {
        for (complete, launch) in [(false, Enter), (true, Enter), (false, LineFeed)] {
            let requests = Requests::new(Path::new("."));
            let (mut t, _initial) = tab("codex");
            t.link = None;
            requests.tabs.lock().unwrap().tabs.insert("a".into(), t);
            requests.prompt(TAB, true); // OSC 133 A
            if complete {
                requests.input(TAB, MayQueue);
            }
            requests.input(TAB, launch);

            let (pipe, _writer) = helper_pipe();
            let fresh = json!({"agent":"codex","owner":"fresh"});
            assert!(requests.register("a", 12, &fresh, pipe));
            requests.report(TAB, State::Done);
            requests.wake(TAB, Some("fresh"), B);
            requests.report(TAB, State::Working);
            requests.confirm_turn("a", 12, &hook(B, Y), Instant::now());
            assert!(
                requests
                    .caller("a", 12, &request(B, Y, "automatic"))
                    .is_none()
            );
            requests.report(TAB, State::Done);
            requests.input(TAB, Enter);
            requests.report(TAB, State::Working);
            requests.confirm_turn("a", 12, &hook(B, Z), Instant::now());
            assert!(requests.caller("a", 12, &request(B, Z, "manual")).is_some());
        }
    }

    #[test]
    fn a_confirmed_manual_hook_clears_early_input_before_a_later_wake() {
        for from_shell in [false, true] {
            let requests = Requests::new(Path::new("."));
            let (mut t, _initial) = tab("codex");
            t.link = None;
            t.report(State::Done);
            requests.tabs.lock().unwrap().tabs.insert("a".into(), t);
            if from_shell {
                requests.prompt(TAB, true);
                requests.input(TAB, Enter);
                requests.input(TAB, MayQueue);
            } else {
                requests.input(TAB, Enter);
            }

            let (pipe, _writer) = helper_pipe();
            let fresh = json!({"agent":"codex","owner":"fresh"});
            assert!(requests.register("a", 12, &fresh, pipe));
            if from_shell {
                requests.report(TAB, State::Idle);
                requests.input(TAB, Enter);
            }
            requests.report(TAB, State::Working);
            requests.confirm_turn("a", 12, &hook(B, X), Instant::now());
            assert!(
                requests
                    .caller("a", 12, &request(B, X, "first-manual"))
                    .is_some()
            );
            requests.report(TAB, State::Done);
            requests.input(TAB, RepeatedLineFeed);

            requests.wake(TAB, Some("fresh"), B);
            requests.report(TAB, State::Working);
            requests.confirm_turn("a", 12, &hook(B, Y), Instant::now());
            assert!(
                requests
                    .caller("a", 12, &request(B, Y, "automatic"))
                    .is_none()
            );
            requests.report(TAB, State::Done);
            requests.input(TAB, Enter);
            requests.report(TAB, State::Working);
            requests.confirm_turn("a", 12, &hook(B, Z), Instant::now());
            assert!(
                requests
                    .caller("a", 12, &request(B, Z, "second-manual"))
                    .is_some()
            );
        }
    }

    #[test]
    fn an_unknown_wake_owner_stops_only_codex_in_that_tab_generation() {
        let requests = Requests::new(Path::new("."));
        let (mut t, _initial) = tab("codex");
        let first = t.link.as_ref().unwrap().file.clone();
        t.input(Enter);
        t.report(State::Working);
        confirm(&mut t, 11, A, X);
        let (edit, _) = t.caller(11, &request(A, X, "first")).unwrap();
        requests.tabs.lock().unwrap().tabs.insert("a".into(), t);

        requests.wake(TAB, None, A);
        assert!(!edit.current.load(Ordering::Acquire));
        requests.confirm_turn("a", 11, &hook(A, Y), Instant::now());
        assert!(
            requests
                .caller("a", 11, &request(A, Y, "unknown"))
                .is_none()
        );
        assert!(requests.unregister("a", 11, &first));
        requests.prompt(TAB, false);
        let (pipe, _writer) = helper_pipe();
        let codex = json!({"agent":"codex","owner":"fresh"});
        assert!(!requests.register("a", 12, &codex, pipe.clone()));

        let claude = json!({"agent":"claude","owner":"claude-owner"});
        assert!(requests.register("a", 13, &claude, pipe.clone()));
        requests.report(TAB, State::Working);
        {
            let mut table = requests.tabs.lock().unwrap();
            let t = table.tabs.get_mut("a").unwrap();
            assert!(t.start_claude("claude-session", "claude-owner", "startup"));
            t.session
                .as_mut()
                .unwrap()
                .uses
                .insert("read".into(), "read_tavluk_settings".into());
        }
        let mut read = request("claude-session", "", "read");
        read["agent"] = "claude".into();
        assert!(requests.caller("a", 13, &read).is_some());

        requests.close(TAB);
        requests.configure(true, true, true);
        let next = Key {
            generation: TAB.generation + 1,
            ..TAB
        };
        let address = requests.open(next, "pipe").unwrap();
        let token = address.split_once(',').unwrap().0;
        assert!(requests.register(token, 14, &codex, pipe));
    }

    #[test]
    fn a_claude_session_before_registration_does_not_inherit_codex_queue_risk() {
        let requests = Requests::new(Path::new("."));
        let (mut t, _initial) = tab("codex");
        let first = t.link.as_ref().unwrap().file.clone();
        t.report(State::Done);
        t.input(MayQueue);
        requests.tabs.lock().unwrap().tabs.insert("a".into(), t);
        assert!(requests.unregister("a", 11, &first));
        requests.wake(TAB, Some("owner"), A);
        {
            let mut table = requests.tabs.lock().unwrap();
            let t = table.tabs.get_mut("a").unwrap();
            assert!(t.start_claude("claude-session", "claude-owner", "startup"));
            t.report(State::Working);
            t.wake(A, Instant::now());
            let session = t.session.as_mut().unwrap();
            session
                .uses
                .insert("edit".into(), "read_tavluk_settings".into());
        }

        let (pipe, _writer) = helper_pipe();
        let claude = json!({"agent":"claude","owner":"claude-owner"});
        assert!(requests.register("a", 12, &claude, pipe.clone()));
        let mut read = request("claude-session", "", "edit");
        read["agent"] = "claude".into();
        assert!(requests.caller("a", 12, &read).is_some());
        assert!(requests.unregister("a", 12, &pipe));
        let old = json!({"agent":"codex","owner":"owner"});
        assert!(!requests.register("a", 13, &old, pipe));
    }

    #[test]
    fn replacing_a_tab_queue_owner_reaches_the_existing_owner_limit() {
        let requests = Requests::new(Path::new("."));
        let (mut t, initial) = tab("codex");
        t.blocked_owners
            .extend((0..MAX_BLOCKED_CODEX_OWNERS - 1).map(|i| format!("owner-{i}")));
        t.input(MayQueue);
        requests.tabs.lock().unwrap().tabs.insert("a".into(), t);
        drop(initial);

        let (pipe, _writer) = helper_pipe();
        let fresh = json!({"agent":"codex","owner":"fresh"});
        assert!(!requests.register("a", 12, &fresh, pipe.clone()));
        let claude = json!({"agent":"claude","owner":"claude-owner"});
        assert!(requests.register("a", 13, &claude, pipe));
        let table = requests.tabs.lock().unwrap();
        let blocked = &table.tabs["a"].blocked_owners;
        assert_eq!(blocked.len(), MAX_BLOCKED_CODEX_OWNERS);
        assert!(blocked.contains("owner"));
        assert!(blocked.contains("owner-0"));
    }

    #[test]
    fn a_new_link_for_the_same_claude_needs_fresh_consent_but_not_another_start_hook() {
        let requests = Requests::new(Path::new("."));
        let (mut t, _writer) = tab("claude");
        t.allowed.replies = false;
        assert!(t.start_claude("a", "owner", "startup"));
        let grant = t.session.as_ref().unwrap().consent.clone();
        let pipe = t.link.as_ref().unwrap().file.clone();
        requests.tabs.lock().unwrap().tabs.insert("a".into(), t);
        assert!(requests.unregister("a", 11, &pipe));
        let (read, _writer) = io::pipe().unwrap();
        let helper = Arc::new(File::from(OwnedHandle::from(read)));
        assert!(requests.register("a", 12, &json!({"agent":"claude","owner":"owner"}), helper));
        let table = requests.tabs.lock().unwrap();
        let session = table.tabs["a"].session.as_ref().unwrap();
        assert_eq!(session.id, "a");
        assert!(!Arc::ptr_eq(&grant, &session.consent));
    }

    #[test]
    fn cancelling_a_pending_question_cannot_reopen_it_before_the_worker_returns() {
        let (mut t, _writer) = tab("codex");
        t.input(Enter);
        t.report(State::Working);
        confirm(&mut t, 11, A, X);
        let mut ask = request(A, X, "question");
        ask["tool"] = "ask_tavluk".into();
        let (old, _) = t.caller(11, &ask).unwrap();
        t.input(RequestInput::Key);
        assert!(!old.current.load(Ordering::Acquire));
        confirm(&mut t, 11, A, X);
        ask["call"] = "retry".into();
        assert!(t.caller(11, &ask).is_none());
        t.session.as_mut().unwrap().answer_returned(&old);
        assert!(t.caller(11, &ask).is_none());
        assert!(t.caller(11, &request(A, X, "read")).is_some());

        t.report(State::Done);
        t.input(Enter);
        t.report(State::Working);
        confirm(&mut t, 11, A, Y);
        ask["turn"] = Y.into();
        ask["call"] = "next".into();
        let (next, _) = t.caller(11, &ask).unwrap();
        t.session.as_mut().unwrap().answer_returned(&old);
        ask["call"] = "another".into();
        assert!(t.caller(11, &ask).is_none());
        t.session.as_mut().unwrap().answer_returned(&next);
        assert!(t.caller(11, &ask).is_some());
        t.session.as_mut().unwrap().answer_returned(&next);
        ask["call"] = "duplicate".into();
        assert!(t.caller(11, &ask).is_none());
    }

    #[test]
    fn terminal_timeout_and_disconnection_cannot_reopen_an_unanswered_question() {
        for (terminal, connected, elapsed) in [
            (true, true, Duration::ZERO),
            (false, false, Duration::ZERO),
            (false, true, HOLD),
        ] {
            let (mut t, _writer) = tab("codex");
            t.input(Enter);
            t.report(State::Working);
            confirm(&mut t, 11, A, X);
            let mut ask = request(A, X, "question");
            ask["tool"] = "ask_tavluk".into();
            let (origin, _) = t.caller(11, &ask).unwrap();
            let questions = Questions::default();
            let now = Instant::now();
            let args = serde_json::from_str(include_str!(
                "../../tests/fixtures/unit-request-timeout-question.json"
            ))
            .unwrap();
            let id = questions.begin(origin, &args, now).unwrap().id;
            if terminal {
                assert_eq!(questions.reserve(&id, Answer::Terminal {}, now), "accepted");
            }
            let delivery = questions.take(&id, connected, now + elapsed);
            assert!(matches!(
                (terminal, delivery),
                (true, Delivery::Terminal) | (false, Delivery::Fallback)
            ));
            ask["call"] = "retry".into();
            assert!(t.caller(11, &ask).is_none());
        }
    }

    #[test]
    fn disabling_both_codex_features_leaves_room_for_a_claude_reply_session() {
        let requests = Requests::new(Path::new("."));
        let (mut t, _writer) = tab("codex");
        t.input(Enter);
        t.report(State::Working);
        confirm(&mut t, 11, A, X);
        let (read, _) = t.caller(11, &request(A, X, "read")).unwrap();
        let mut ask = request(A, X, "question");
        ask["tool"] = "ask_tavluk".into();
        let (pending, _) = t.caller(11, &ask).unwrap();
        requests.tabs.lock().unwrap().tabs.insert("a".into(), t);

        requests.configure(false, true, false);
        let mut table = requests.tabs.lock().unwrap();
        let t = table.tabs.get_mut("a").unwrap();
        assert!(t.link.is_none());
        assert!(!read.current.load(Ordering::Acquire));
        assert!(!pending.current.load(Ordering::Acquire));
        assert!(t.start_claude("claude", "claude-owner", "startup"));
        assert!(t.retired.contains(X));
        assert!(matches!(t.submission, Submission::None));
    }

    #[test]
    fn codex_questions_and_settings_are_revoked_independently() {
        for disable_questions in [false, true] {
            let requests = Requests::new(Path::new("."));
            requests.configure(true, false, true);
            let address = requests.open(TAB, "pipe").unwrap();
            assert!(address.ends_with(",pipe,sq"));
            let (mut t, _writer) = tab("codex");
            t.input(Enter);
            t.report(State::Working);
            confirm(&mut t, 11, A, X);
            let edit = t.caller(11, &request(A, X, "s")).unwrap().0;
            let mut q = request(A, X, "q");
            q["tool"] = "ask_tavluk".into();
            let ask = t.caller(11, &q).unwrap().0;
            let token = address.split_once(',').unwrap().0;
            requests.tabs.lock().unwrap().tabs.insert(token.into(), t);
            requests.configure(disable_questions, false, !disable_questions);
            assert_eq!(edit.current.load(Ordering::Acquire), disable_questions);
            assert_eq!(ask.current.load(Ordering::Acquire), !disable_questions);
            let mut table = requests.tabs.lock().unwrap();
            let t = table.tabs.get_mut(token).unwrap();
            t.session.as_mut().unwrap().answer_returned(&ask);
            q["call"] = "q2".into();
            assert_eq!(t.caller(11, &q).is_some(), !disable_questions);
            let edit = t.caller(11, &request(A, X, "s2"));
            assert_eq!(edit.is_some(), disable_questions);
            q["call"] = "q3".into();
            assert!(t.caller(11, &q).is_none());
        }
        let allowed = Allowed {
            codex_questions: true,
            ..Allowed::default()
        };
        assert!(!allowed.server("claude"));
        assert!(!allowed.tool("claude", "ask_tavluk"));
        assert!(allowed.server("codex"));
        assert!(!allowed.tool("codex", "change_tavluk_setting"));
        assert!(!allowed.tool("codex", "create_tavluk_profile"));
    }

    #[test]
    fn revocation_and_reenable_do_not_restore_existing_tab_capabilities() {
        let requests = Requests::new(Path::new("."));
        assert!(requests.open(TAB, "pipe").is_none());
        requests.configure(true, true, false);
        let address = requests.open(TAB, "pipe").unwrap();
        let token = address.split_once(',').unwrap().0;
        assert!(address.ends_with(",pipe,sr"));
        requests.configure(false, true, false);
        requests.configure(true, true, false);
        assert!(!requests.tabs.lock().unwrap().tabs[token].allowed.settings);
        requests.close(TAB);
        assert!(!requests.tabs.lock().unwrap().tabs.contains_key(token));
    }
}
