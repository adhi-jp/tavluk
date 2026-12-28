use crate::language::{
    Locale, Text,
    fixed::{agents, common::ELLIPSIS, desk as wording},
    text,
};
use crate::{pty::transport::Key, status::State};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    borrow::Cow,
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    time::{Duration, Instant},
};

const HISTORY: usize = 200;
const TOOL_USES: usize = 64;
const CODEX_OWNERS: usize = 256;
const PROBE_TIMEOUT: Duration = Duration::from_secs(10);
const LOOKUP_TIMEOUT: Duration = Duration::from_secs(70);
const CODEX_GRACE: Duration = Duration::from_secs(30);
const BUDGET: usize = 10;
const INBOX: usize = 20;
const TEXT: usize = 4000;
const BATCH: usize = 12000;
const LIST_BYTES: usize = 11 * 1024;
const LIST_FRAME: usize = 512;
const READ_BYTES: usize = 44 * 1024;
const READ_FRAME: usize = 1024;
const SENT_RESERVE: usize = 4 * 1024;
const ENDED: &str = wording::WAIT_ENDED;
const OFF_SCREEN: &str = wording::OFF_SCREEN_CODEX;
const AMBIGUOUS_CODEX: &str = wording::AMBIGUOUS_CODEX;
const RECIPIENT: &str = wording::VERIFY_RECIPIENT;
pub(super) const AFTER: &str = wording::INVALID_AGENT_CURSOR;
pub(super) const SENT_FROM: &str = wording::INVALID_SENT_CURSOR;
const NO_REPLY: &str = wording::REPLY_NOT_SENT;
const NO_PLACE: &str = wording::TAB_LOCATION_UNAVAILABLE;
const FOLDER: usize = 1000;
const NOTE: &str = wording::MESSAGE_READ_NOTE;

#[derive(Clone)]
pub struct Place {
    pub tab: String,
    pub group_id: u32,
    pub group: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Setting {
    #[default]
    Off,
    Group,
    All,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Claude,
    Codex,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Self::Claude => agents::CLAUDE_DISPLAY_NAME,
            Self::Codex => agents::CODEX_DISPLAY_NAME,
        }
    }
}

/// The time of a message: for the page in milliseconds, for the agents as "14:03".
#[derive(Clone, Debug)]
pub struct Stamp {
    pub millis: u64,
    pub clock: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Startup,
    Resume,
    Clear,
    Stop,
}

#[derive(Clone, Copy)]
pub enum Caller<'a> {
    Claude {
        link: Option<u64>,
        tool_use_id: Option<&'a str>,
    },
    Codex {
        thread: &'a str,
        started: Instant,
        link: Option<u64>,
        user_turn: bool,
    },
}

pub enum Tool<'a> {
    Invalid(&'static str),
    List,
    ListAfter(&'a str),
    Send {
        to: &'a str,
        text: &'a str,
        time: Stamp,
        priority: Priority,
    },
    Revise {
        id: &'a str,
        priority: Priority,
    },
    Read {
        wait_seconds: u64,
    },
    ReadFrom(&'a str),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ReadTrigger {
    User,
    Queue,
    Unknown,
}

#[derive(Debug, PartialEq)]
pub enum Reply {
    Retry,
    Result(Value),
    Wait(u64),
    Read(u64, Value),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Hook(u64),
    Link(u64),
}

// UTC year through milliseconds, in calendar order.
pub(super) type Utc = [u16; 7];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Wake {
    pub id: u64,
    pub target: Target,
    pub(super) since: Option<Utc>,
}

#[derive(Clone)]
struct Side {
    address: u64,
    key: Key,
    group: u32,
    tab: String,
    agent: Kind,
}

#[derive(Serialize)]
struct PageSide {
    tab: u32,
    name: String,
    agent: &'static str,
}

impl Side {
    fn page(&self) -> PageSide {
        let agent = match self.agent {
            Kind::Claude => "claude",
            Kind::Codex => "codex",
        };
        PageSide {
            tab: self.key.id,
            name: self.tab.clone(),
            agent,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
enum Delivery {
    Unread,
    Read,
    Undelivered,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Priority {
    #[default]
    Normal,
    Important,
    Urgent,
}

impl Priority {
    pub(super) fn parse(value: &Value) -> Option<Self> {
        match value.as_str()? {
            "normal" => Some(Self::Normal),
            "important" => Some(Self::Important),
            "urgent" => Some(Self::Urgent),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PriorityUse {
    Send,
    Revise,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Origin {
    Claude(u64),
    Codex(CodexParent),
}

struct Letter {
    id: u64,
    from: Side,
    to: Side,
    time: Stamp,
    answers: Option<u64>,
    text: String,
    priority: Priority,
    state: Delivery,
    arrives: Option<&'static str>,
}

#[derive(Serialize)]
pub(super) struct PageLetter {
    id: u64,
    time: u64,
    from: PageSide,
    to: PageSide,
    #[serde(skip_serializing_if = "Option::is_none")]
    text: Option<String>,
    priority: Priority,
    #[serde(skip_serializing_if = "Option::is_none")]
    answers: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    arrives: Option<&'static str>,
    state: Delivery,
}

// Only the tools expose ids across service restarts. Keep the counters
// numeric inside the desk and on the history page.
#[cfg_attr(test, derive(Default))]
struct Ids(String);

impl Ids {
    fn address(&self, number: u64) -> String {
        format!("a{number}{}", self.0)
    }

    fn message(&self, number: u64) -> String {
        format!("m{number}{}", self.0)
    }

    fn number(&self, id: &str, prefix: char) -> Option<u64> {
        let digits = id.strip_prefix(prefix)?.strip_suffix(&self.0)?;
        match digits.as_bytes() {
            [b'1'..=b'9', ..] => digits.parse().ok(),
            _ => None,
        }
    }
}

#[derive(Clone, Copy)]
struct Called {
    attempt: u64,
    at: Instant,
}

#[derive(PartialEq, Eq)]
enum Told {
    No,
    InRead(u64),
    Yes,
}

struct Message {
    letter: Letter,
    session: Option<String>,
    origin: Option<Origin>,
    bound: Option<String>,
    signalled: bool,
    called: Option<Called>,
    read: Option<u64>,
    answered: bool,
    needs_at: Option<Instant>,
    told: Told,
}

// A message can leave the page as soon as its first read is acknowledged.
#[derive(Clone)]
struct Receipt {
    id: u64,
    address: u64,
    session: Option<String>,
    free: bool,
}

// Keep the sender's outstanding notice when the letter leaves the page.
struct FailedDelivery {
    id: u64,
    priority: Priority,
    session: Option<String>,
    to: Side,
    told: Told,
    dropped: bool,
}

impl FailedDelivery {
    fn ready(&self, session: &Option<String>) -> bool {
        self.told == Told::No && &self.session == session
    }
}

impl Message {
    fn receipt(&self) -> Receipt {
        Receipt {
            id: self.letter.id,
            address: self.letter.from.address,
            session: self.session.clone(),
            free: self.letter.answers.is_none() && !self.answered,
        }
    }

    fn pending(&self) -> bool {
        self.letter.state == Delivery::Unread || self.read.is_some()
    }

    fn keep(&self) -> bool {
        self.pending() || matches!(self.told, Told::InRead(_))
    }

    fn awaits_call(&self) -> bool {
        self.letter.state == Delivery::Unread && self.called.is_none()
    }

    fn waiting(&self, address: u64) -> bool {
        self.awaits_call() && self.letter.to.address == address
    }

    fn mine(&self, address: u64, session: &Option<String>) -> bool {
        self.letter.from.address == address && &self.session == session
    }

    fn wakes_reader(&self, now: Instant) -> bool {
        self.told == Told::No
            && match self.letter.state {
                Delivery::Undelivered => true,
                Delivery::Unread => self
                    .needs_at
                    .is_some_and(|at| now >= at + Duration::from_secs(10)),
                Delivery::Read => false,
            }
    }
}

struct Hook {
    id: u64,
    source: Source,
}

// The last OSC report may belong to the previous conversation. Keep this
// guard even if the SessionStart hook disconnects before the next report.
#[derive(PartialEq, Eq)]
enum AfterSwitch {
    Ready,
    AwaitWorkOrStop,
    AwaitWork,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    Lookup,
    Given(Instant),
    Failed,
}

struct Attempt {
    wake: Wake,
    ends: u64,
    started: Instant,
    stage: Stage,
}

#[derive(PartialEq, Eq)]
enum QueueState {
    Starting,
    NeedsCheck,
    OtherThread,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Progress {
    Running(Instant),
    Landed,
    Worked,
}

struct QueuedTurn {
    attempt: u64,
    parent: CodexParent,
    thread: String,
    state: QueueState,
    progress: Progress,
    // A positive woken reply survives later changes to progress and attempt.
    confirmed: bool,
    // Another caller may be waiting for the same screen report.
    conflict_until: Option<Instant>,
    // A guarded call in another thread matters only if no tool succeeds.
    guarded_until: Option<Instant>,
    // Work that a user requested before the screen report is not a queued turn.
    manual_until: Option<Instant>,
}

impl QueuedTurn {
    fn guard(&mut self) {
        if self.state == QueueState::Starting {
            self.state = QueueState::NeedsCheck;
        }
    }

    fn accounted_for(&self) -> bool {
        self.progress == Progress::Worked
            && self.guarded_until.is_none()
            && self.manual_until.is_none()
    }

    fn require_new_work(&mut self) {
        if self.progress == Progress::Worked {
            self.progress = Progress::Landed;
        }
    }

    fn manual_work(&mut self) {
        self.require_new_work();
        // A link without a known owner cannot resume past a guard.
        if matches!(self.parent, CodexParent::Owner(_)) {
            self.guard();
        }
    }
}

// A check can share the helper's lookup with a call, but cannot start a turn.
struct Check {
    wake: Wake,
    parent: CodexParent,
    ends: u64,
    started: Instant,
    can_start: bool,
}

struct Agent {
    address: u64,
    kind: Kind,
    receipts: VecDeque<Receipt>,
    failures: Vec<FailedDelivery>,
    attempt: Option<Attempt>,
    // A later lookup can replace the attempt before the queue command replies.
    unconfirmed: Option<u64>,
    queued: Vec<QueuedTurn>,
    check: Option<Check>,
    last_check: Option<(CodexParent, u64)>,
}

impl Agent {
    fn trim_failures(&mut self, current: &Option<String>) {
        if self.failures.len() <= HISTORY {
            return;
        }
        let pending = self.failures.iter().filter(|f| f.told == Told::No);
        let count = pending.clone().count();
        if count <= HISTORY {
            return;
        }

        // Preserve one notice per conversation so a waiting reader can
        // still wake. Only more than HISTORY conversations can lose their last.
        let mut left = HashMap::new();
        for f in pending.clone() {
            *left.entry(&f.session).or_insert(0usize) += 1;
        }
        let mut singles = left.len().saturating_sub(HISTORY);
        let mut repeats = count - HISTORY - singles;
        let mut removed = HashSet::new();
        let mut warnings = HashMap::<_, Option<u64>>::new();
        for f in pending {
            let remaining = left.get_mut(&f.session).unwrap();
            if *remaining > 1 && repeats > 0 {
                repeats -= 1;
            } else if *remaining == 1 && singles > 0 && &f.session != current {
                singles -= 1;
            } else {
                // Notices leave the page in a different order from their
                // message IDs. Warn on the first one the reader will see.
                if let Some(first) = warnings.get_mut(&f.session) {
                    *first = Some(first.map_or(f.id, |id| id.min(f.id)));
                }
                continue;
            }
            *remaining -= 1;
            removed.insert(f.id);
            warnings.insert(f.session.clone(), None);
        }
        self.failures.retain_mut(|f| {
            if f.told == Told::No
                && let Some(first) = warnings.get(&f.session)
            {
                f.dropped = *first == Some(f.id);
            }
            !removed.contains(&f.id)
        });
    }

    // Work in another program cannot account for a turn we queued here,
    // even if the helper hasn't reported back yet.
    fn guard_others(&mut self, parent: CodexParent) {
        for turn in &mut self.queued {
            if turn.parent != parent {
                turn.guard();
            }
        }
    }

    fn ambiguous_queue(&self, parent: CodexParent, thread: &str) -> bool {
        self.queued
            .iter()
            .any(|q| q.thread == thread && q.parent != parent && !q.parent.distinct_owner(parent))
    }

    fn report(&mut self, before: State, state: State, now: Instant) {
        let busy = matches!(state, State::Working | State::Blocked);
        if busy && !matches!(before, State::Working | State::Blocked) {
            // A turn already under way when queue finished may be the user's.
            // If the reply was lost, require fresh work after the grace period.
            // One screen transition can account for at most one queued
            // turn per conversation, in the order they were handed off.
            let mut starts = (self.queued.len() > 1).then(HashMap::new);
            for q in &mut self.queued {
                if q.conflict_until.is_some() {
                    q.guard();
                }
                if q.manual_until.is_some() {
                    q.manual_work();
                    continue;
                }
                if matches!(q.progress, Progress::Running(at) if now < at + CODEX_GRACE) {
                    continue;
                }
                let Some(starts) = &mut starts else {
                    q.progress = Progress::Worked;
                    continue;
                };
                let key = (q.parent, q.thread.as_str());
                if q.progress == Progress::Worked {
                    // An unresolved start already occupies this conversation's
                    // slot, even if an older queue has only just landed.
                    starts.insert(key, None);
                } else {
                    starts.entry(key).or_insert(Some(&mut q.progress));
                }
            }
            if let Some(starts) = starts {
                for progress in starts.into_values().flatten() {
                    *progress = Progress::Worked;
                }
            }
        } else if !busy {
            // No other caller accounted for this work before it ended.
            self.queued
                .retain(|q| q.state != QueueState::Starting || !q.accounted_for());
            if state != State::Done {
                self.guard_others(CodexParent::Unknown);
            }
        }
    }

    fn confirm(&mut self, parent: CodexParent, thread: &str, busy: bool) {
        self.queued.retain_mut(|q| {
            // A lookup for the previous Done cannot override newer evidence.
            if q.parent != parent
                || q.conflict_until.is_some()
                || (q.manual_until.is_some() && matches!(q.parent, CodexParent::Owner(_)))
            {
                return true;
            }
            if q.thread != thread {
                q.require_new_work();
                q.state = QueueState::OtherThread;
                return true;
            }
            // The lookup can finish before queue or after new work starts.
            // In either case the actual caller can still be another thread.
            q.state = QueueState::Starting;
            busy || !q.accounted_for()
        });
    }

    fn mark_called(&self, messages: &mut [Message], attempt: u64, at: Instant) -> bool {
        let mut any = false;
        for m in messages {
            if m.waiting(self.address) {
                m.called = Some(Called { attempt, at });
                any = true;
            }
        }
        any
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LinkState {
    Ready,
    Checking(Instant),
    // A previously active Codex helper may identify a queued conversation,
    // but a disconnect is never enough to give it another paid turn.
    CheckOnly,
    Pending,
    Suspended,
}

#[derive(Clone, Copy)]
struct Link {
    state: LinkState,
    owner: Option<usize>,
    // A foreground Codex helper needs its parent to look up a conversation.
    // The helper can still do that when our owner table is full.
    can_wake: bool,
    draft: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum CodexParent {
    Owner(usize),
    Link(u64),
    Unknown,
}

impl CodexParent {
    // Two different helpers can belong to the same program.
    fn distinct_owner(self, other: Self) -> bool {
        matches!((self, other), (Self::Owner(a), Self::Owner(b)) if a != b)
    }
}

// The two latest times from different parents suffice to decide whether
// any other parent has a later call or deadline.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Parents {
    latest: Option<(CodexParent, Instant)>,
    other: Option<(CodexParent, Instant)>,
}

impl Parents {
    fn record(&mut self, parent: CodexParent, end: Instant) {
        if let Some((last, until)) = &mut self.latest
            && *last == parent
        {
            *until = (*until).max(end);
        } else if self.latest.is_none_or(|(_, until)| end > until) {
            self.other = self.latest;
            self.latest = Some((parent, end));
        } else if self.other.is_none_or(|(_, until)| end > until) {
            self.other = Some((parent, end));
        }
    }

    fn expire(&mut self, now: Instant) {
        self.latest.take_if(|(_, end)| now > *end);
        self.other.take_if(|(_, end)| now > *end);
    }

    fn parent(self) -> Option<CodexParent> {
        self.latest.map(|(parent, _)| {
            if self.other.is_some() {
                CodexParent::Unknown
            } else {
                parent
            }
        })
    }

    fn entries(self) -> impl Iterator<Item = (CodexParent, Instant)> {
        self.latest.into_iter().chain(self.other)
    }

    fn overtook(self, parent: CodexParent, started: Instant) -> bool {
        self.entries()
            .any(|(other, at)| other != parent && started < at)
    }
}

impl Link {
    fn parent(self, id: u64) -> CodexParent {
        self.owner.map_or(CodexParent::Link(id), CodexParent::Owner)
    }
}

struct ToolUse {
    id: String,
    // Reuse across conversations makes the id inconclusive.
    session: Option<String>,
    priority: Option<PriorityUse>,
}

struct Wait {
    end: Instant,
    // A read and a competing tool can both retry while waiting for Working.
    started: Instant,
    parent: Option<CodexParent>,
    // Only for matching a late registration in this tab.
    client: Option<u32>,
    user_turn: bool,
    // A newer call can make delivery conditional on matching its parent.
    later: Option<CodexParent>,
}

impl Wait {
    fn awaiting_parent(&self) -> bool {
        self.parent.is_none() && self.later.is_some()
    }

    fn keep_for(&mut self, parent: CodexParent) -> bool {
        if let Some(reader) = self.parent {
            return reader == parent;
        }
        // An ownerless link cannot match a later registration, but this wait
        // still orders earlier reads once its client registers.
        if self.client.is_none() || self.later.is_some_and(|previous| previous != parent) {
            return false;
        }
        self.later = Some(parent);
        true
    }
}

struct Tab {
    token: String,
    folder: String,
    state: State,
    draft: Draft,
    /// Counts how often the work ended, in whatever way.
    ends: u64,
    /// Only while the last Done still belongs to the current program.
    done_at: Option<Instant>,
    /// Earliest acceptable rollout timestamp for a Windows Codex lookup.
    since: Option<Utc>,
    screen_since: Option<Instant>,
    /// Earliest start time for a newly observed call to count toward this turn.
    turn_boundary: Instant,
    /// A change of connections also invalidates a waiting tool.
    screen_reset: Instant,
    /// Only this parent may still have a valid earlier tool in flight.
    screen_parent: Option<(CodexParent, Instant)>,
    /// A parent identified at registration can rule out an older call without
    /// taking the foreground. Keep the read's start time after delivery.
    late_readers: Parents,
    /// Calls can identify the thread even before their link is registered.
    screen_thread: Option<(String, Instant)>,
    worked: bool,
    after_switch: AfterSwitch,
    sent: usize,
    hook: Option<Hook>,
    last_rest: u64,
    /// Calls through this serial no longer promise delivery after an interruption.
    interrupted_through: u64,
    session: Option<String>,
    // A delayed Claude call can arrive even after the shell prompt.
    tool_uses: Vec<ToolUse>,
    agent: Option<Agent>,
    /// The last registered or foreground program comes last.
    links: Vec<(u64, Kind, Link)>,
    /// Keep the first registration of each parent across disconnects and prompts.
    codex_owners: Vec<String>,
    /// Screen reports name the tab but cannot distinguish two active parents.
    accepted: Parents,
    /// A refused tool can identify a conflict but never claim the foreground.
    refused: Parents,
    /// An unguarded tool may be ahead of Working, even on the current link.
    early_tool: Option<Instant>,
    /// Parents registered during this work with at least one live link left.
    new_parents: Vec<CodexParent>,
    /// Only a guard hit after the overlap ended can request a check while paused.
    paused_guard: Option<Instant>,
    mixed_parents: bool,
    /// A disconnect alone cannot tell us which program is on screen.
    paused: bool,
    waits: BTreeMap<u64, Wait>,
}

enum Way {
    Now,
    Call(Target),
    Soon(Instant),
    AfterTurn,
    Grace(Instant),
    NeedsUser,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DraftInput {
    Edit,
    Enter,
    AcceptedEnter,
    AcceptedEditEnter,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum DraftSubmission {
    #[default]
    None,
    Accepted(Instant),
    // An unaccepted Enter does not erase the earlier submission.
    Retrying,
    Ambiguous,
}

enum DraftQueue {
    // The competing starts agree on the conversation even if their queue
    // outcomes differ. Only a user read can resolve the draft's start.
    Conversation(String),
    Ambiguous,
}

struct DraftRead {
    owner: usize,
    began: Instant,
    screen_reset: Instant,
    read_id: Option<u64>,
}

#[derive(Default)]
struct Draft {
    possible: bool,
    submission: DraftSubmission,
    // The marker lasts until a parent is selected or the shell returns.
    // The flag records edits still waiting for the first agent report or link.
    startup_edit: Option<bool>,
    carried: bool,
    unbound_edit: bool,
    parent: Option<CodexParent>,
    owners: HashSet<usize>,
    queues: HashMap<usize, DraftQueue>,
    unknown_queue: bool,
    read: Option<DraftRead>,
}

impl Draft {
    fn remember_owner(&mut self, link: &mut Link) {
        if let Some(owner) = link.owner {
            self.owners.insert(owner);
        } else {
            link.draft = true;
        }
    }
}

// Even with six-byte JSON escapes, two copies of a label fit in a single
// delivery report within SENT_RESERVE. Keep the original name on the page.
fn tool_label(text: &str) -> Cow<'_, str> {
    let label = if text.chars().nth(128).is_none() {
        Cow::Borrowed(text)
    } else {
        let head = text.char_indices().nth(60).unwrap().0;
        let tail = text.char_indices().rev().nth(59).unwrap().0;
        Cow::Owned(format!("{}{ELLIPSIS}{}", &text[..head], &text[tail..]))
    };
    if label.contains(char::is_control) {
        Cow::Owned(label.replace(char::is_control, " "))
    } else {
        label
    }
}

fn read_prompt(tab: &str) -> String {
    text::read_messages(Locale::current(), tab)
}

impl Way {
    fn arrives(&self) -> &'static str {
        match self {
            Self::Now | Self::Call(_) | Self::Soon(_) => "now",
            Self::AfterTurn | Self::Grace(_) => "after_turn",
            Self::NeedsUser => "needs_user",
        }
    }

    fn describe(&self, result: &mut Value, tab: &str) {
        result["arrives"] = self.arrives().into();
        if matches!(self, Self::NeedsUser) {
            result["tell_user"] = read_prompt(tab).into();
        }
    }
}

impl Tab {
    fn new(token: String, now: Instant) -> Self {
        Self {
            token,
            folder: String::new(),
            state: State::Unknown,
            draft: Draft::default(),
            ends: 0,
            done_at: None,
            since: None,
            screen_since: Some(now),
            turn_boundary: now,
            screen_reset: now,
            screen_parent: None,
            late_readers: Parents::default(),
            screen_thread: None,
            worked: false,
            after_switch: AfterSwitch::Ready,
            sent: 0,
            hook: None,
            last_rest: 0,
            interrupted_through: 0,
            session: None,
            tool_uses: Vec::new(),
            agent: None,
            links: Vec::new(),
            codex_owners: Vec::new(),
            accepted: Parents::default(),
            refused: Parents::default(),
            early_tool: None,
            new_parents: Vec::new(),
            paused_guard: None,
            mixed_parents: false,
            paused: false,
            waits: BTreeMap::new(),
        }
    }

    fn ready_link(&self, kind: Kind) -> Option<(u64, Link)> {
        self.links.iter().rev().find_map(|&(id, k, link)| {
            (k == kind && link.state == LinkState::Ready).then_some((id, link))
        })
    }

    fn link(&self, kind: Kind) -> Option<u64> {
        self.ready_link(kind).map(|(id, _)| id)
    }

    fn codex_wake_link(&self) -> Option<u64> {
        let (id, link) = self.ready_link(Kind::Codex)?;
        link.can_wake.then_some(id)
    }

    fn connected(&self, kind: Kind) -> bool {
        self.links
            .iter()
            .any(|&(_, k, link)| k == kind && link.state != LinkState::Suspended)
    }

    fn blockers(&self, kind: Kind) -> impl Iterator<Item = u64> + '_ {
        self.links.iter().filter_map(move |&(id, k, link)| {
            (k != kind && link.state != LinkState::Suspended).then_some(id)
        })
    }

    fn codex_parent(&self, target: Target) -> Option<CodexParent> {
        let Target::Link(id) = target else {
            return None;
        };
        self.links
            .iter()
            .find_map(|&(l, kind, link)| (l == id && kind == Kind::Codex).then(|| link.parent(id)))
    }

    fn check_only(&self) -> Option<(u64, CodexParent)> {
        // All live helpers must belong to one program. Prefer its most recent
        // main, but even a pending sibling can check an existing queued turn.
        let mut main = None;
        let mut last = None;
        for &(id, kind, link) in &self.links {
            if link.state == LinkState::Suspended {
                continue;
            }
            let parent = link.parent(id);
            if kind != Kind::Codex
                || !link.can_wake
                || last.is_some_and(|(_, previous)| previous != parent)
            {
                return None;
            }
            last = Some((id, parent));
            match link.state {
                LinkState::Ready if self.mixed_parents => main = last,
                LinkState::CheckOnly => main = last,
                LinkState::Pending => {}
                _ => return None,
            }
        }
        if main.is_some() {
            return main;
        }
        let (_, parent) = last?;
        let queued = &self.agent.as_ref()?.queued;
        last.filter(|_| {
            matches!(parent, CodexParent::Owner(_)) && queued.iter().any(|q| q.parent == parent)
        })
    }

    fn recheck_link(&self, ready: Option<u64>) -> Option<u64> {
        ready
            .filter(|_| !self.mixed_parents)
            .or_else(|| self.check_only().map(|(id, _)| id))
    }

    fn sole_ready_codex(&self) -> Option<(u64, CodexParent)> {
        let (id, ready) = self.ready_link(Kind::Codex)?;
        let parent = ready.parent(id);
        self.links
            .iter()
            .all(|&(id, kind, link)| {
                link.state == LinkState::Suspended
                    || (kind == Kind::Codex && link.can_wake && link.parent(id) == parent)
            })
            .then_some((id, parent))
    }

    fn remember_unbound_draft(&mut self) {
        if self.draft.unbound_edit {
            return;
        }
        self.draft.unbound_edit = true;
        let could_be_codex = self
            .agent
            .as_ref()
            .map_or(self.session.is_none(), |agent| agent.kind == Kind::Codex);
        if !could_be_codex {
            return;
        }
        if self.draft.startup_edit.is_some() {
            // A resumed program may still be reconnecting. The owner table
            // keeps its process identity even when its previous link closed.
            self.draft.owners.extend(0..self.codex_owners.len());
        } else if self.agent.is_some() {
            return;
        }
        for (_, kind, link) in &mut self.links {
            if *kind == Kind::Codex && link.state == LinkState::Suspended {
                self.draft.remember_owner(link);
            }
        }
    }

    fn remember_draft_edit(&mut self) {
        self.draft.possible = true;
        if self.draft.parent.is_none() {
            self.remember_unbound_draft();
            return;
        }
        self.draft.unbound_edit = false;
        // A newly registered helper can overlap the program that still
        // owns the terminal. Keep the edit with each possible owner.
        for (_, kind, link) in &mut self.links {
            if *kind == Kind::Codex && link.state != LinkState::Suspended {
                self.draft.remember_owner(link);
            }
        }
    }

    fn confirm_startup_draft(&mut self) {
        if let Some(edited) = &mut self.draft.startup_edit {
            self.draft.possible |= std::mem::take(edited);
        }
    }

    fn select_draft_parent(&mut self, parent: CodexParent) {
        self.draft.parent = Some(parent);
        self.draft.startup_edit = None;
        self.draft.possible |= match parent {
            CodexParent::Owner(owner) => {
                self.draft.owners.contains(&owner) || self.draft.queues.contains_key(&owner)
            }
            CodexParent::Link(id) => self.links.iter().any(|link| link.0 == id && link.2.draft),
            CodexParent::Unknown => false,
        };
        if self.draft.unbound_edit {
            self.remember_draft_edit();
        }
    }

    fn clear_started_draft(&mut self) {
        if let Some((_, parent)) = self.sole_ready_codex()
            && self.draft.parent == Some(parent)
        {
            match parent {
                CodexParent::Owner(owner) => {
                    self.draft.owners.remove(&owner);
                }
                CodexParent::Link(id) => {
                    if let Some((_, _, link)) = self.links.iter_mut().find(|link| link.0 == id) {
                        link.draft = false;
                    }
                }
                CodexParent::Unknown => return,
            }
        } else if self.agent.is_some()
            || self.session.is_some()
            || self.draft.carried
            || (self.draft.startup_edit.is_some() && self.draft.unbound_edit)
        {
            return;
        }
        self.draft.possible = false;
        self.draft.carried = false;
        self.draft.unbound_edit = false;
    }

    fn queued_codex_start(&self) -> bool {
        let Some(agent) = self.agent.as_ref().filter(|agent| !agent.queued.is_empty()) else {
            return false;
        };
        let Some((_, parent)) = self.sole_ready_codex() else {
            return true;
        };
        // OSC does not identify the thread or the program. Only a sole
        // active parent can rule out a queue for a distinct known owner.
        agent
            .queued
            .iter()
            .any(|turn| !turn.parent.distinct_owner(parent))
    }

    fn unresolved_draft_queue(&self) -> bool {
        self.draft.unknown_queue
            || match self.sole_ready_codex() {
                Some((_, CodexParent::Owner(owner))) => self.draft.queues.contains_key(&owner),
                _ => !self.draft.queues.is_empty(),
            }
    }

    fn remember_draft_queues(&mut self) {
        let parent = self.sole_ready_codex().map(|(_, parent)| parent);
        let Some(agent) = &self.agent else { return };
        for turn in &agent.queued {
            if parent.is_some_and(|parent| turn.parent.distinct_owner(parent)) {
                continue;
            }
            let CodexParent::Owner(owner) = turn.parent else {
                self.draft.unknown_queue = true;
                continue;
            };
            let queue = self
                .draft
                .queues
                .entry(owner)
                .or_insert_with(|| DraftQueue::Conversation(turn.thread.clone()));
            if !matches!(queue, DraftQueue::Conversation(thread) if !thread.is_empty() && *thread == turn.thread)
            {
                *queue = DraftQueue::Ambiguous;
            }
        }
    }

    fn expect_draft_read(&mut self, now: Instant) {
        if !matches!(self.state, State::Done | State::Idle) || self.refusals(now).latest.is_some() {
            return;
        }
        let Some((_, CodexParent::Owner(owner))) = self.sole_ready_codex() else {
            return;
        };
        if self.same_draft_thread(owner, self.session.as_deref()) {
            self.draft.read = Some(DraftRead {
                owner,
                began: now,
                screen_reset: self.screen_reset,
                read_id: None,
            });
        }
    }

    fn same_draft_thread(&self, owner: usize, thread: Option<&str>) -> bool {
        !self.draft.unknown_queue
            && self.draft.parent == Some(CodexParent::Owner(owner))
            && matches!(
                self.draft.queues.get(&owner),
                Some(DraftQueue::Conversation(expected))
                    if Some(expected.as_str()) == thread && self.session.as_deref() == thread
            )
    }

    fn same_draft_work(&self, read: &DraftRead, now: Instant) -> bool {
        self.state == State::Working
            && self.screen_reset == read.screen_reset
            && !self.paused
            && !self.mixed_parents
            && !self.uncertain_registration()
            && !self.different_parent(self.refusals(now).parent())
            && matches!(self.sole_ready_codex(), Some((_, CodexParent::Owner(owner))) if owner == read.owner)
    }

    fn busy(&self) -> bool {
        matches!(self.state, State::Working | State::Blocked)
    }

    fn refusals(&self, now: Instant) -> Parents {
        let mut active = self.refused;
        if !self.busy() {
            active.expire(now);
        }
        active
    }

    // A guard can reject the tool while still identifying the work as manual.
    fn manual_call(
        &mut self,
        parent: Option<CodexParent>,
        thread: &str,
        on_screen: bool,
        until: Instant,
    ) {
        if let Some(agent) = &mut self.agent {
            for turn in &mut agent.queued {
                if turn.thread == thread && parent.is_none_or(|p| !turn.parent.distinct_owner(p)) {
                    if on_screen {
                        turn.manual_work();
                    } else {
                        turn.manual_until = turn.manual_until.max(Some(until));
                    }
                }
            }
        }
    }

    fn refuse(
        &mut self,
        parent: Option<CodexParent>,
        thread: &str,
        until: Instant,
        now: Instant,
        guarded: bool,
    ) -> bool {
        let parent = parent.unwrap_or(CodexParent::Unknown);
        // A late call already stopped by its own guard does not displace
        // the turn in progress. It still counts when deciding who finished.
        let previous_tool = self.early_tool;
        let busy = self.busy();
        if !guarded && !busy {
            self.early_tool = self.early_tool.max(Some(until));
        }
        if let Some(agent) = &mut self.agent {
            for turn in &mut agent.queued {
                if guarded {
                    if turn.parent == parent && turn.thread != thread {
                        turn.guarded_until = turn.guarded_until.max(Some(until));
                    }
                } else if turn.parent != parent || turn.thread != thread {
                    turn.conflict_until = turn.conflict_until.max(Some(until));
                    if busy {
                        turn.guard();
                    }
                }
            }
        }
        if self.paused
            && guarded
            && matches!(parent, CodexParent::Owner(_))
            && self.check_only().is_some_and(|(_, owner)| owner == parent)
        {
            self.paused_guard = Some(self.paused_guard.map_or(until, |end| end.max(until)));
        }
        let previous = self.refused;
        self.refused = self.refusals(now);
        self.refused.record(parent, until);
        self.refused != previous || self.early_tool != previous_tool
    }

    fn expire_refusals(&mut self, now: Instant) {
        if !self.busy() {
            if self.refused.latest.is_some()
                && let Some(agent) = &mut self.agent
            {
                agent.queued.retain_mut(|turn| {
                    turn.conflict_until.take_if(|end| now > *end);
                    // A confirmed turn may have been kept only for this retry.
                    let guarded = turn.guarded_until.take_if(|end| now > *end);
                    let manual = turn.manual_until.take_if(|end| now > *end);
                    !((guarded.is_some() || manual.is_some())
                        && turn.state == QueueState::Starting
                        && turn.conflict_until.is_none()
                        && turn.accounted_for())
                });
            }
            self.refused.expire(now);
            self.paused_guard.take_if(|end| now > *end);
            self.early_tool.take_if(|end| now > *end);
        }
    }

    fn codex_candidate(&self) -> Option<CodexParent> {
        self.links.iter().find_map(|&(id, kind, link)| {
            (kind == Kind::Codex && matches!(link.state, LinkState::Ready | LinkState::Checking(_)))
                .then(|| link.parent(id))
        })
    }

    fn uncertain_registration(&self) -> bool {
        // Even a program ineligible for a wake could have produced the work.
        self.accepted.latest.is_none()
            && self.new_parents.first().is_some_and(|&new| {
                self.links.iter().any(|&(id, _, link)| {
                    link.state != LinkState::Suspended && link.parent(id) != new
                })
            })
    }

    fn different_parent(&self, refused: Option<CodexParent>) -> bool {
        let accepted = self.accepted.parent();
        if accepted == Some(CodexParent::Unknown)
            || accepted.zip(refused).is_some_and(|(a, r)| a != r)
        {
            return true;
        }
        accepted
            .or(refused)
            .is_some_and(|first| self.codex_candidate().is_some_and(|p| p != first))
    }

    // Before retiring a queued turn, check who could have done the work.
    // A registration alone cannot identify either program as the caller.
    fn guard_unclaimed_work(&mut self) {
        let other = if self.uncertain_registration() {
            self.mixed_parents = true;
            Some(CodexParent::Unknown)
        } else if self.accepted.latest.is_none() {
            self.refused.parent()
        } else {
            None
        };
        self.new_parents.clear();
        self.early_tool = None;
        if let Some(agent) = &mut self.agent {
            if let Some(parent) = other {
                agent.guard_others(parent);
            }
            for turn in &mut agent.queued {
                if turn.guarded_until.take().is_some() && self.accepted.latest.is_none() {
                    turn.guard();
                }
                turn.conflict_until = None;
                turn.manual_until = None;
            }
        }
    }

    fn finish_work(&mut self, state: State) -> bool {
        let busy = self.busy();
        if !busy && state != State::Done {
            self.mixed_parents |= self.accepted.other.is_some();
            // A reset before Working leaves only the original two-second
            // window in which each early caller can rule out another parent.
            for (parent, end) in std::mem::take(&mut self.accepted).entries() {
                self.refused.record(parent, end);
                self.early_tool = self.early_tool.max(Some(end));
            }
            return !self.paused;
        }
        // A direct Done consumes successful tools. Refused tools may still
        // be waiting for the next Working and keep their own deadlines.
        let refused = if busy {
            std::mem::take(&mut self.refused).parent()
        } else {
            None
        };
        let guarded = busy && self.paused_guard.take().is_some();
        // Claude's session hook can precede its first link.
        if self
            .agent
            .as_ref()
            .map_or(self.session.is_some(), |a| a.kind == Kind::Claude)
        {
            self.accepted = Parents::default();
            self.mixed_parents = false;
            return !self.paused;
        }
        // A conflict survives the end of work. Without a successful tool,
        // the sole remaining program may still recheck its own queued turn.
        self.mixed_parents |= self.different_parent(refused);
        let accepted = std::mem::take(&mut self.accepted).parent();
        if accepted.is_some() && self.mixed_parents {
            return false;
        }
        if self.paused {
            return guarded
                && self
                    .check_only()
                    .is_some_and(|(_, parent)| Some(parent) == refused);
        }
        let Some(observed) = accepted.or(refused) else {
            return true;
        };
        observed == CodexParent::Unknown
            || self
                .check_only()
                .is_none_or(|(_, parent)| observed == parent)
    }

    fn retire_codex(&mut self) {
        for (_, kind, link) in &mut self.links {
            if *kind == Kind::Codex {
                link.state = match link.state {
                    LinkState::Ready => LinkState::CheckOnly,
                    LinkState::Checking(_) => LinkState::Pending,
                    other => other,
                };
            }
        }
    }

    // The parent identifies siblings, not a caller's right to use the tools.
    // A sibling cannot replace the main link or invalidate its Done.
    fn codex_link(&mut self, origin: Option<(&str, Option<bool>)>, now: Instant) -> (Link, bool) {
        let mut link = Link {
            state: LinkState::Pending,
            owner: None,
            can_wake: origin.is_some(),
            draft: false,
        };
        if let Some((owner, clear)) = origin {
            if let Some(index) = self.codex_owners.iter().position(|o| o == owner) {
                link.owner = Some(index);
                if self.links.iter().any(|(_, _, old)| {
                    old.owner == link.owner
                        && matches!(old.state, LinkState::Ready | LinkState::Checking(_))
                }) {
                    return (link, true);
                }
            } else if self.codex_owners.len() < CODEX_OWNERS {
                link.owner = Some(self.codex_owners.len());
                self.codex_owners.push(owner.to_owned());
                link.state = match clear {
                    Some(true) => LinkState::Ready,
                    Some(false) => LinkState::Pending,
                    None => LinkState::Checking(now + PROBE_TIMEOUT),
                };
            }
        }
        self.retire_codex();
        (link, false)
    }

    fn invalidate_done(&mut self) {
        self.done_at = None;
        self.paused_guard = None;
        if let Some(agent) = &mut self.agent {
            agent.check = None;
        }
    }

    fn pause(&mut self) {
        // Reports identify a tab, not a program. Neither the previous Done
        // nor a waiting hook can establish who owns the next turn.
        self.paused = true;
        self.invalidate_done();
        self.hook = None;
        for (_, _, link) in &mut self.links {
            if link.state != LinkState::Suspended {
                link.state = LinkState::Pending;
            }
        }
    }

    fn foreground(&mut self, kind: Kind, link: Option<u64>, now: Instant) {
        // Even an unregistered Claude tool rules out an uncontested Codex check.
        if self.paused && (kind == Kind::Claude || link.is_some()) {
            self.invalidate_done();
        }
        let id = match (link, self.links.as_slice()) {
            (Some(id), _) => id,
            // Only Claude can recover a lone suspended link after fg without a client id.
            (None, [(id, _, link)])
                if kind == Kind::Claude
                    && link.state == LinkState::Suspended
                    && !self.paused
                    && self.agent.is_none() =>
            {
                *id
            }
            _ => return,
        };
        if let Some(i) = self
            .links
            .iter()
            .position(|&(l, k, _)| l == id && k == kind)
        {
            if self.link(Kind::Codex).is_some_and(|old| old != id) {
                self.screen_reset = now;
            }
            if kind == Kind::Codex {
                self.retire_codex();
            }
            self.links[i].2.state = LinkState::Ready;
            self.links[i..].rotate_left(1);
            if self.blockers(kind).next().is_some() {
                self.pause();
            } else {
                self.paused = false;
            }
        }
    }

    fn identify_parent(&mut self, parent: CodexParent, now: Instant) {
        if let Some((previous, at)) = self.screen_parent.replace((parent, now))
            && previous != parent
        {
            self.screen_reset = self.screen_reset.max(at);
        }
    }

    fn identify_readers(&mut self, client: u32, parent: CodexParent, now: Instant) {
        // A call that would have failed the queue check cannot displace another reader.
        if let (Some(agent), Some(thread)) = (&self.agent, &self.session)
            && agent.ambiguous_queue(parent, thread)
        {
            self.waits.retain(|_, wait| {
                wait.client != Some(client)
                    || (wait.user_turn && matches!(parent, CodexParent::Owner(_)))
            });
        }
        // Even a superseded read identifies who could have held an earlier wait.
        let Some(latest) = self
            .waits
            .iter()
            .filter(|(_, wait)| wait.client == Some(client))
            .map(|(&id, wait)| (wait.started, id))
            .max()
        else {
            return;
        };
        self.waits.retain(|&id, wait| {
            if wait.client != Some(client) {
                return (wait.started, id) > latest || wait.keep_for(parent);
            }
            if wait
                .later
                .is_some_and(|expected| expected != parent || now >= wait.end)
                || self.late_readers.overtook(parent, wait.started)
            {
                return false;
            }
            wait.client = None;
            wait.parent = Some(parent);
            true
        });
        self.late_readers.record(parent, latest.0);
    }

    fn codex_tool(
        &mut self,
        caller: Option<CodexParent>,
        thread: &str,
        started: Instant,
        end: Instant,
        now: Instant,
    ) {
        self.change_session(thread);
        if let Some(parent) = caller {
            self.identify_parent(parent, now);
            if !self.paused {
                self.select_draft_parent(parent);
            }
            self.waits
                .retain(|_, wait| wait.started > started || wait.keep_for(parent));
        }
        // Use receipt order even if one tool had to wait for Working.
        match &mut self.screen_thread {
            Some((current, at)) if current == thread => *at = (*at).max(started),
            previous => {
                if let Some((_, at)) = previous.replace((thread.into(), started)) {
                    self.screen_reset = self.screen_reset.max(at);
                }
            }
        }
        if self.busy() && self.accepted.latest.is_none() && caller.is_some() {
            self.mixed_parents = false;
        }
        // A tool that arrived before its link cannot identify this turn.
        self.accepted
            .record(caller.unwrap_or(CodexParent::Unknown), end);
    }

    fn make_room(&mut self, kind: Kind) -> Result<(), String> {
        if let Some(agent) = &self.agent
            && agent.kind != kind
        {
            if self.blockers(kind).next().is_some() {
                return Err(wording::MAIN_AGENT_ONLY.into());
            }
            // A change of program can happen within one turn. Keep its
            // callers and any refusal still waiting for Working.
            self.mixed_parents &= self.accepted.latest.is_some();
            self.end_address();
        }
        Ok(())
    }

    fn ensure(&mut self, kind: Kind, count: &mut u64) -> Result<(), String> {
        self.make_room(kind)?;
        self.agent.get_or_insert_with(|| {
            if kind == Kind::Codex {
                // A hook can come before the link of its own program.
                self.hook = None;
                self.session = None;
            }
            *count += 1;
            Agent {
                address: *count,
                kind,
                receipts: VecDeque::new(),
                failures: Vec::new(),
                attempt: None,
                unconfirmed: None,
                queued: Vec::new(),
                check: None,
                last_check: None,
            }
        });
        Ok(())
    }

    fn clear_parents(&mut self) {
        self.accepted = Parents::default();
        self.refused = Parents::default();
        self.early_tool = None;
        self.new_parents.clear();
        self.paused_guard = None;
        self.mixed_parents = false;
    }

    fn end_address(&mut self) {
        self.done_at = None;
        self.paused_guard = None;
        self.after_switch = AfterSwitch::Ready;
        self.agent = None;
        self.session = None;
        self.draft.parent = None;
        self.draft.unbound_edit = false;
        self.draft.unknown_queue = false;
        self.draft.read = None;
        self.hook = None;
        self.waits.clear();
    }

    fn change_session(&mut self, session: &str) {
        if self.session.as_deref() != Some(session) {
            self.waits.clear();
            self.hook = None;
            self.after_switch = AfterSwitch::Ready;
            self.session = Some(session.into());
        }
    }

    fn remember_use(&mut self, id: &str, session: &str, priority: Option<PriorityUse>) {
        if let Some(i) = self.tool_uses.iter().position(|u| u.id == id) {
            if self.tool_uses[i].session.as_deref() != Some(session) {
                self.tool_uses[i].session = None;
            }
            self.tool_uses[i].priority = None;
            self.tool_uses[i..].rotate_left(1);
            return;
        }
        if self.tool_uses.len() == TOOL_USES {
            self.tool_uses.remove(0);
        }
        self.tool_uses.push(ToolUse {
            id: id.into(),
            session: Some(session.into()),
            priority,
        });
    }

    fn priority_origin(
        &mut self,
        caller: Caller,
        operation: PriorityUse,
        now: Instant,
    ) -> Option<Origin> {
        let (kind, link) = match caller {
            Caller::Claude { link, .. } => (Kind::Claude, link?),
            Caller::Codex { link, .. } => (Kind::Codex, link?),
        };
        let session = self.session.as_deref()?;
        if self.paused || self.agent.as_ref()?.kind != kind {
            return None;
        }
        let (ready, registration) = self.ready_link(kind)?;
        let parent = registration.parent(ready);
        if ready != link
            || self.links.iter().any(|&(id, kind_of_link, other)| {
                other.state != LinkState::Suspended
                    && (kind_of_link != kind || other.parent(id) != parent)
            })
        {
            return None;
        }
        match caller {
            Caller::Claude { tool_use_id, .. } => {
                let use_id = tool_use_id?;
                let used = self.tool_uses.iter_mut().find(|used| {
                    used.id == use_id
                        && used.session.as_deref() == Some(session)
                        && used.priority == Some(operation)
                })?;
                // A registration can authorize only the matching MCP call.
                used.priority = None;
                Some(Origin::Claude(link))
            }
            Caller::Codex {
                thread, started, ..
            } => {
                // Revision cannot identify a new foreground thread or account
                // for a queued turn. It requires the existing screen binding.
                if thread != session
                    || self.mixed_parents
                    || self.different_parent(self.refusals(now).parent())
                    || now >= started + Duration::from_secs(5)
                    || started < self.screen_reset
                    || self.screen_since.is_none_or(|at| started < at)
                    || self
                        .screen_thread
                        .as_ref()
                        .is_none_or(|(name, at)| name != thread || started < *at)
                {
                    return None;
                }
                Some(Origin::Codex(parent))
            }
        }
    }

    fn attempt(&mut self) -> Option<&mut Attempt> {
        self.agent.as_mut()?.attempt.as_mut()
    }

    fn expire_lookups(&mut self, now: Instant) {
        self.expire_refusals(now);
        for (_, _, link) in &mut self.links {
            if matches!(link.state, LinkState::Checking(end) if now >= end) {
                link.state = LinkState::Pending;
            }
        }
        let ready = self.codex_wake_link();
        let target = ready.map(Target::Link);
        let check_target = self.recheck_link(ready).map(Target::Link);
        let hold = ready.is_some()
            && self.done_at.is_some()
            && !self.mixed_parents
            && self.refused.latest.is_some();
        let discard_check =
            hold && (self.early_tool.is_some() || self.different_parent(self.refused.parent()));
        let Some(agent) = self.agent.as_mut().filter(|a| a.kind == Kind::Codex) else {
            return;
        };
        let stale =
            |ends: u64, started: Instant| self.ends != ends || now >= started + LOOKUP_TIMEOUT;
        // Working or Blocked may follow Done immediately. The lookup can
        // still identify the conversation, but cannot authorize a new turn.
        agent
            .check
            .take_if(|c| check_target != Some(c.wake.target) || stale(c.ends, c.started));
        if self.draft.possible
            && let Some(check) = &mut agent.check
        {
            check.can_start = false;
        }
        if let Some(a) = &mut agent.attempt
            && a.stage == Stage::Lookup
            && (self.draft.possible
                || self.paused
                || self.mixed_parents
                || self.done_at.is_none()
                || target != Some(a.wake.target)
                || stale(a.ends, a.started))
        {
            a.stage = Stage::Failed;
        }
        // A tool can precede Working. Restore only live, unpaid lookups if
        // the expected screen report never arrives.
        if hold {
            agent.attempt.take_if(|a| a.stage == Stage::Lookup);
            if discard_check {
                if let Some(check) = agent.check.take()
                    && agent.last_check == Some((check.parent, check.ends))
                {
                    agent.last_check = None;
                }
            } else if let Some(check) = &mut agent.check {
                // The waiting caller can still use this result. Paid work
                // needs a new lookup even after the screen deadline passes.
                check.can_start = false;
            }
        }
    }

    fn way(&self, called: Option<Called>, now: Instant) -> Way {
        let agent = self.agent.as_ref().unwrap();
        if self
            .waits
            .values()
            .any(|wait| wait.end > now && !wait.awaiting_parent())
            && (!self.paused || self.connected(agent.kind))
        {
            return Way::Now;
        }
        if self.paused || (agent.kind == Kind::Codex && self.mixed_parents) {
            return Way::NeedsUser;
        }
        let last = agent.attempt.as_ref().filter(|a| a.ends == self.ends);
        let can_start = self.done_at.is_some() && last.is_none();
        let refused = self.refusals(now);
        if agent.kind == Kind::Codex {
            if called.is_none()
                && self.draft.possible
                && !last.is_some_and(|a| matches!(a.stage, Stage::Given(_)))
            {
                return Way::NeedsUser;
            }
            if called.is_none() && self.uncertain_registration() {
                return Way::NeedsUser;
            }
            if called.is_none()
                && can_start
                && let Some((_, end)) = refused.latest
                && self.codex_wake_link().is_some()
            {
                return Way::Soon(end);
            }
            if self.different_parent(refused.parent()) {
                return Way::NeedsUser;
            }
        }
        let busy = self.busy();
        if let Some(call) = called {
            if call.attempt <= self.interrupted_through {
                return Way::NeedsUser;
            }
            if busy && self.last_rest < call.attempt {
                return Way::AfterTurn;
            }
            return Self::grace(agent.kind, call.at, now).unwrap_or(Way::NeedsUser);
        }
        // A called turn that has not begun yet can read this message as well.
        let starting = || match last?.stage {
            Stage::Lookup => Some(Way::Now),
            Stage::Given(at) => Self::grace(agent.kind, at, now),
            Stage::Failed => None,
        };
        match agent.kind {
            Kind::Claude => {
                if let Some(hook) = &self.hook
                    && self.link(Kind::Claude).is_some()
                    && self.after_switch == AfterSwitch::Ready
                    && (self.state == State::Working
                        || self.done_at.is_some()
                        || (self.state == State::Idle
                            && hook.source == Source::Startup
                            && !self.worked))
                {
                    return Way::Call(Target::Hook(hook.id));
                }
                if busy {
                    Way::AfterTurn
                } else if let Some(end) = self.done_at.map(|at| at + Duration::from_secs(5))
                    && now < end
                {
                    Way::Soon(end)
                } else {
                    starting().unwrap_or(Way::NeedsUser)
                }
            }
            Kind::Codex => {
                let Some(link) = self.codex_wake_link() else {
                    if let Some(end) = self.links.iter().find_map(|(_, _, link)| match link.state {
                        LinkState::Checking(end) if now < end => Some(end),
                        _ => None,
                    }) {
                        if busy {
                            return Way::Grace(end);
                        }
                        if self.done_at.is_some() {
                            return Way::Soon(end);
                        }
                    }
                    return starting().unwrap_or(Way::NeedsUser);
                };
                if can_start {
                    Way::Call(Target::Link(link))
                } else if busy {
                    Way::AfterTurn
                } else {
                    starting().unwrap_or(Way::NeedsUser)
                }
            }
        }
    }

    fn grace(kind: Kind, called: Instant, now: Instant) -> Option<Way> {
        let grace = match kind {
            Kind::Codex => CODEX_GRACE,
            Kind::Claude => Duration::from_secs(10),
        };
        let end = called + grace;
        (now < end).then_some(Way::Grace(end))
    }
}

#[cfg_attr(test, derive(Default))]
pub struct Desk {
    ids: Ids,
    setting: Setting,
    places: BTreeMap<u32, Place>,
    tabs: BTreeMap<Key, Tab>,
    messages: Vec<Message>,
    retained: RetainedIds,
    agents: u64,
    letters: u64,
    serial: u64,
    changed: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct RetainedIds {
    pub tab: u32,
    pub group: u32,
}

fn replaced(bound: &Option<String>, session: &Option<String>) -> bool {
    bound.is_some() && session.is_some() && bound != session
}

impl Desk {
    pub(super) fn new(run: u64) -> Self {
        Self {
            ids: Ids(format!("-{run:016x}")),
            setting: Setting::Off,
            places: BTreeMap::new(),
            tabs: BTreeMap::new(),
            messages: Vec::new(),
            retained: RetainedIds::default(),
            agents: 0,
            letters: 0,
            serial: 0,
            changed: false,
        }
    }

    fn in_range(&self, from: &Key, to: &Key) -> bool {
        self.setting != Setting::Off
            && self
                .places
                .get(&from.id)
                .zip(self.places.get(&to.id))
                .is_some_and(|(a, b)| !self.apart(a.group_id, b.group_id))
    }

    fn apart(&self, from: u32, to: u32) -> bool {
        self.setting == Setting::Group && from != to
    }

    fn next(&mut self) -> u64 {
        self.serial += 1;
        self.serial
    }

    pub(super) fn key(&self, token: &str) -> Result<Key, String> {
        self.tabs
            .iter()
            .find(|(_, t)| t.token == token)
            .map(|(key, _)| *key)
            .ok_or_else(|| "off".into())
    }

    #[cfg(test)]
    fn valid(&self, token: &str) -> bool {
        self.tabs.values().any(|t| t.token == token)
    }

    /// Whether the page's list changed since the last call.
    pub fn take_changed(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }

    pub fn retained_ids(&self) -> RetainedIds {
        self.retained
    }

    /// The newest first.
    pub(super) fn snapshot(&self, known: &HashSet<u64>) -> Vec<PageLetter> {
        let letters = self.messages.iter().rev().map(|m| &m.letter);
        letters
            .map(|l| PageLetter {
                id: l.id,
                time: l.time.millis,
                from: l.from.page(),
                to: l.to.page(),
                text: (!known.contains(&l.id)).then(|| l.text.clone()),
                priority: l.priority,
                answers: l.answers,
                arrives: (l.state == Delivery::Unread).then_some(l.arrives).flatten(),
                state: l.state,
            })
            .collect()
    }

    #[cfg(test)]
    pub fn page(&self) -> Vec<Value> {
        self.snapshot(&HashSet::new())
            .into_iter()
            .map(|letter| serde_json::to_value(letter).unwrap())
            .collect()
    }

    pub fn open(&mut self, key: Key, token: String, now: Instant) {
        if self.setting != Setting::Off {
            self.tabs.retain(|k, _| k.id != key.id);
            self.tabs.insert(key, Tab::new(token, now));
            self.refresh(now);
        }
    }

    pub fn close(&mut self, key: &Key, now: Instant) {
        self.tabs.remove(key);
        self.refresh(now);
    }

    pub fn folder(&mut self, key: &Key, folder: String) {
        if let Some(tab) = self.tabs.get_mut(key) {
            // Any program in the tab can print it.
            let printable = |c: char| if c.is_control() { ' ' } else { c };
            tab.folder = folder.chars().take(FOLDER).map(printable).collect();
        }
    }

    pub fn enter(&mut self, key: &Key) {
        if let Some(tab) = self.tabs.get_mut(key) {
            tab.sent = 0;
        }
    }

    pub(super) fn draft_input(&mut self, key: &Key, input: DraftInput) -> bool {
        let Some(tab) = self.tabs.get_mut(key) else {
            return false;
        };
        tab.draft.read = None;
        let edited = matches!(input, DraftInput::Edit | DraftInput::AcceptedEditEnter);
        // Shell launch input precedes the command marker. Later edits may
        // belong to a new program, but cannot yet identify a submission.
        if tab.state == State::Unknown && tab.agent.is_none() {
            if edited && tab.draft.startup_edit.is_some() {
                tab.draft.startup_edit = Some(true);
                tab.remember_unbound_draft();
            }
            return false;
        }
        let before = tab.draft.possible;
        let accepted = matches!(
            input,
            DraftInput::AcceptedEnter | DraftInput::AcceptedEditEnter
        ) && matches!(tab.state, State::Idle | State::Done | State::Error);
        tab.draft.submission = match (tab.draft.submission, edited, accepted) {
            // The next Working could belong to a request already sent
            // before this edit. A later Enter cannot identify that start.
            (DraftSubmission::Ambiguous, _, _)
            | (DraftSubmission::Accepted(_) | DraftSubmission::Retrying, true, _) => {
                DraftSubmission::Ambiguous
            }
            (_, _, true) => DraftSubmission::Accepted(tab.screen_reset),
            (DraftSubmission::Accepted(_), _, _) => DraftSubmission::Retrying,
            (submission, _, _) => submission,
        };
        // A bare Enter can answer an existing terminal prompt while blocked.
        // It cannot establish that an earlier draft was submitted.
        if edited || tab.state == State::Working {
            tab.remember_draft_edit();
        }
        before != tab.draft.possible && tab.agent.as_ref().is_some_and(|a| a.kind == Kind::Codex)
    }

    pub(super) fn shell_command(&mut self, key: &Key) {
        if let Some(tab) = self.tabs.get_mut(key) {
            tab.draft.startup_edit.get_or_insert(false);
        }
    }

    pub fn prompt(&mut self, key: &Key, now: Instant) {
        if let Some(tab) = self.tabs.get_mut(key) {
            tab.state = State::Unknown;
            tab.draft.submission = DraftSubmission::None;
            tab.draft.startup_edit = None;
            tab.draft.carried = tab.draft.possible;
            tab.since = None;
            tab.screen_since = Some(now);
            tab.turn_boundary = now;
            tab.screen_reset = now;
            tab.screen_parent = None;
            tab.late_readers = Parents::default();
            tab.screen_thread = None;
            tab.worked = false;
            tab.end_address();
            tab.clear_parents();
            tab.paused = false;
            for (_, _, link) in &mut tab.links {
                link.state = LinkState::Suspended;
            }
            self.refresh(now);
        }
    }

    #[cfg(test)]
    pub fn report(&mut self, key: &Key, state: State, now: Instant) {
        self.report_at(key, state, now, [2026, 12, 26, 0, 0, 0, 0]);
    }

    pub(super) fn report_at(&mut self, key: &Key, state: State, now: Instant, utc: Utc) -> bool {
        if state == State::Shell {
            self.prompt(key, now);
            return false;
        }
        let Some(tab) = self.tabs.get_mut(key) else {
            return false;
        };
        if state != State::Unknown {
            tab.confirm_startup_draft();
        }
        let mut user_work = false;
        tab.worked |= state == State::Working;
        if state == State::Working {
            tab.after_switch = AfterSwitch::Ready;
        }
        let busy = matches!(state, State::Working | State::Blocked);
        if state != State::Done && (!busy || !tab.busy()) {
            tab.since = Some(utc);
        }
        if state != tab.state {
            tab.draft.read = None;
            let submission = std::mem::take(&mut tab.draft.submission);
            if state == State::Working
                && !tab.busy()
                && tab.agent.as_ref().is_none_or(|a| a.kind == Kind::Codex)
            {
                let submitted = submission == DraftSubmission::Accepted(tab.screen_reset)
                    && !tab.paused
                    && !tab.mixed_parents
                    && !tab.uncertain_registration()
                    && !tab.different_parent(tab.refusals(now).parent());
                let competing = tab.draft.possible && submission != DraftSubmission::None;
                let queued = (submitted || competing) && tab.queued_codex_start();
                if competing && queued {
                    // Queue delivery can retire its own guard based on this
                    // screen transition. That does not identify the draft's turn.
                    tab.remember_draft_queues();
                }
                let unresolved = submitted && tab.draft.possible && tab.unresolved_draft_queue();
                user_work = submitted && !queued && !unresolved;
                if unresolved {
                    tab.expect_draft_read(now);
                } else if user_work {
                    tab.clear_started_draft();
                }
            }
            if !tab.busy() {
                tab.expire_refusals(now);
            } else if !busy {
                tab.guard_unclaimed_work();
            }
            if let Some(agent) = &mut tab.agent {
                agent.report(tab.state, state, now);
            }
            if matches!(state, State::Idle | State::Error | State::Unknown) {
                tab.waits.clear();
            }
            if tab.busy() && matches!(state, State::Idle | State::Error) {
                tab.interrupted_through = self.serial;
            }
            tab.done_at = None;
            if !busy {
                let current = tab.finish_work(state);
                tab.done_at = (state == State::Done && current).then_some(now);
                tab.ends += 1;
                tab.turn_boundary = now;
                tab.screen_reset = now;
            }
        }
        if busy {
            tab.screen_since.get_or_insert(now);
        } else if state != State::Unknown || tab.state != State::Unknown {
            tab.screen_since = None;
        }
        tab.state = state;
        self.refresh(now);
        user_work
    }

    pub fn blockers(&self, token: &str, kind: Kind) -> Vec<u64> {
        self.tabs
            .values()
            .find(|tab| tab.token == token)
            .into_iter()
            .flat_map(|tab| tab.blockers(kind))
            .collect()
    }

    // Before reading a request we know only the helper, not the tab token.
    pub(super) fn codex_blockers(&self, id: u64) -> Option<(Instant, Vec<u64>)> {
        let tab = self.tabs.values().find(|tab| {
            tab.links
                .iter()
                .any(|&(link, kind, _)| link == id && kind == Kind::Codex)
        })?;
        Some((tab.screen_reset, tab.blockers(Kind::Codex).collect()))
    }

    #[cfg(test)]
    pub fn link(&mut self, token: &str, kind: Kind, now: Instant) -> Result<u64, String> {
        let owner = format!("fixture{}", self.serial);
        self.register(token, kind, Some((&owner, Some(true))), now)
            .map(|(id, _)| id)
    }

    #[cfg(test)]
    pub fn register(
        &mut self,
        token: &str,
        kind: Kind,
        origin: Option<(&str, Option<bool>)>,
        now: Instant,
    ) -> Result<(u64, bool), String> {
        self.register_with_client(token, kind, origin, None, now)
    }

    pub fn register_with_client(
        &mut self,
        token: &str,
        kind: Kind,
        origin: Option<(&str, Option<bool>)>,
        client: Option<u32>,
        now: Instant,
    ) -> Result<(u64, bool), String> {
        let key = self.key(token)?;
        let id = self.next();
        let tab = self.tabs.get_mut(&key).unwrap();
        if kind == Kind::Codex {
            tab.confirm_startup_draft();
        }
        let (mut link, sibling) = match kind {
            Kind::Claude => (
                Link {
                    state: LinkState::Ready,
                    owner: None,
                    can_wake: true,
                    draft: false,
                },
                false,
            ),
            Kind::Codex => tab.codex_link(origin, now),
        };
        if !tab.busy()
            && let Some(agent) = &mut tab.agent
        {
            agent.guard_others(link.parent(id));
        }
        // The helper registers only once. Keep an overlapping connection for
        // its next tool call without letting it take over the current address.
        if tab.blockers(kind).next().is_none() {
            // The first link can arrive after Done. A later Codex link can
            // belong to a new program even before the old one disconnects.
            let replacement = !sibling
                && tab.agent.is_some()
                && (kind == Kind::Codex || tab.link(kind).is_some());
            if kind == Kind::Codex && tab.agent.is_none() {
                tab.identify_parent(link.parent(id), now);
            }
            tab.ensure(kind, &mut self.agents)?;
            if replacement {
                tab.invalidate_done();
                tab.screen_reset = now;
            }
        } else {
            tab.pause();
            tab.screen_reset = now;
        }
        if tab.paused {
            link.state = LinkState::Pending;
        }
        if !sibling {
            tab.draft.read = None;
        }
        let parent = link.parent(id);
        if tab.busy() && !sibling && !tab.new_parents.contains(&parent) {
            tab.new_parents.push(parent);
        }
        tab.links.push((id, kind, link));
        if kind == Kind::Codex && !sibling && !tab.paused {
            tab.select_draft_parent(parent);
        }
        if kind == Kind::Codex
            && !tab.waits.is_empty()
            && let Some(client) = client
        {
            tab.identify_readers(client, parent, now);
        }
        self.refresh(now);
        Ok((id, matches!(link.state, LinkState::Checking(_))))
    }

    pub fn checked(&mut self, token: &str, id: u64, clear: bool, now: Instant) {
        let Ok(key) = self.key(token) else {
            return;
        };
        let tab = self.tabs.get_mut(&key).unwrap();
        if let Some((_, _, link)) = tab.links.iter_mut().find(|l| l.0 == id)
            && let LinkState::Checking(end) = link.state
        {
            link.state = if clear && now < end {
                LinkState::Ready
            } else {
                LinkState::Pending
            };
            self.refresh(now);
        }
    }

    pub fn unlink(&mut self, id: u64, now: Instant) {
        for tab in self.tabs.values_mut() {
            let Some(i) = tab.links.iter().position(|l| l.0 == id) else {
                continue;
            };
            let active = tab
                .agent
                .as_ref()
                .is_some_and(|a| tab.link(a.kind) == Some(id));
            let previous = tab.check_only();
            let (_, kind, removed) = tab.links.remove(i);
            if removed.state != LinkState::Suspended {
                tab.draft.read = None;
            }
            // A newly eligible helper cannot recheck against the other program's Done.
            if active || previous != tab.check_only() {
                tab.invalidate_done();
                tab.screen_reset = now;
            } else if removed.state != LinkState::Suspended
                && !tab.connected(kind)
                && tab.blockers(kind).next().is_some()
            {
                // A tool received during overlap cannot resume the survivor.
                tab.screen_reset = now;
            }
            let parent = removed.parent(id);
            if tab.draft.parent == Some(parent)
                && !tab.links.iter().any(|&(l, _, link)| {
                    link.state != LinkState::Suspended && link.parent(l) == parent
                })
            {
                tab.draft.parent = None;
            }
            if tab.new_parents.contains(&parent)
                && !tab.links.iter().any(|&(l, _, link)| {
                    link.state != LinkState::Suspended && link.parent(l) == parent
                })
            {
                tab.new_parents.retain(|&registered| registered != parent);
            }
            if let Some(agent) = &mut tab.agent
                && !tab
                    .links
                    .iter()
                    .any(|&(l, _, link)| link.parent(l) == parent)
            {
                // Even without an owner, a disconnected helper can leave
                // queued work behind. A late failure clears only its own turn.
                for q in &mut agent.queued {
                    if q.parent == parent {
                        q.guard();
                    }
                }
            }
            if let Some(a) = tab.attempt()
                && a.wake.target == Target::Link(id)
                && a.stage == Stage::Lookup
            {
                fail(a, &mut self.messages);
            }
        }
        self.refresh(now);
    }

    pub fn use_session(
        &mut self,
        token: &str,
        session: &str,
        tool_use_id: Option<&str>,
        now: Instant,
    ) -> Result<(), String> {
        self.use_tool_session(token, session, tool_use_id, None, now)
    }

    pub(super) fn use_tool_session(
        &mut self,
        token: &str,
        session: &str,
        tool_use_id: Option<&str>,
        operation: Option<PriorityUse>,
        now: Instant,
    ) -> Result<(), String> {
        let key = self.key(token)?;
        let tab = self.tabs.get_mut(&key).unwrap();
        if operation == Some(PriorityUse::Revise) {
            // A delayed revision hook cannot bring another session into view.
            if let Some(id) = tool_use_id {
                tab.remember_use(id, session, operation);
            }
            return Ok(());
        }
        tab.make_room(Kind::Claude)?;
        tab.change_session(session);
        if let Some(id) = tool_use_id {
            tab.remember_use(id, session, operation);
        }
        self.refresh(now);
        Ok(())
    }

    pub fn rest(
        &mut self,
        token: &str,
        session: &str,
        source: Source,
        now: Instant,
    ) -> Result<u64, String> {
        let key = self.key(token)?;
        let tab = self.tabs.get_mut(&key).unwrap();
        let same = tab.session.as_deref() == Some(session);
        let different = tab.session.as_deref().is_some_and(|old| old != session);
        // Only SessionStart and a tool call identify a switch. Stop can
        // arrive late, after the user has moved to a different conversation.
        if source == Source::Stop
            && (tab.paused
                || different
                || tab.after_switch == AfterSwitch::AwaitWork
                || tab.agent.as_ref().is_some_and(|a| a.kind != Kind::Claude))
        {
            return Err(ENDED.into());
        }
        if tab.paused {
            // SessionStart runs in a separate process. It cannot choose
            // between two live servers, and can precede its own server.
            let mut live = tab
                .links
                .iter()
                .filter(|l| l.2.state != LinkState::Suspended);
            let one_claude = live.clone().filter(|l| l.1 == Kind::Claude).count() == 1;
            match (live.next(), live.next()) {
                (Some(&(id, Kind::Claude, _)), None) => {
                    tab.foreground(Kind::Claude, Some(id), now);
                    tab.ensure(Kind::Claude, &mut self.agents)?;
                }
                (None, None) => tab.paused = false,
                _ => {
                    // The sole live Claude can end its old conversation even
                    // while the other program prevents any automatic call.
                    if !same
                        && matches!(source, Source::Clear | Source::Resume)
                        && one_claude
                        && tab.agent.as_ref().is_some_and(|a| a.kind == Kind::Claude)
                    {
                        tab.change_session(session);
                        self.refresh(now);
                    }
                    return Err(ENDED.into());
                }
            }
        }
        self.use_session(token, session, None, now)?;
        let id = self.next();
        let tab = self.tabs.get_mut(&key).unwrap();
        if source == Source::Startup && different {
            tab.done_at = None;
        }
        // Working can precede SessionStart. Clear always creates a new id,
        // which a tool may have reported already. Only a same-id resume
        // makes a new Stop indistinguishable from a delayed old one.
        tab.after_switch = match source {
            Source::Resume if same => AfterSwitch::AwaitWork,
            Source::Clear | Source::Resume => AfterSwitch::AwaitWorkOrStop,
            _ => AfterSwitch::Ready,
        };
        tab.hook = Some(Hook { id, source });
        tab.last_rest = id;
        self.refresh(now);
        Ok(id)
    }

    fn hook_tab(&self, id: u64) -> Option<&Tab> {
        self.tabs
            .values()
            .find(|t| t.hook.as_ref().is_some_and(|h| h.id == id))
    }

    pub fn resting(&self, id: u64) -> bool {
        self.hook_tab(id).is_some()
    }

    pub(super) fn may_wake_hook(&self, id: u64, now: Instant) -> bool {
        let Some(tab) = self.hook_tab(id) else {
            return false;
        };
        let Some(agent) = &tab.agent else {
            return false;
        };
        tab.waits.is_empty()
            && matches!(tab.way(None, now), Way::Call(Target::Hook(h)) if h == id)
            && self.messages.iter().any(|m| m.waiting(agent.address))
    }

    pub fn gone(&mut self, id: u64, now: Instant) {
        for tab in self.tabs.values_mut() {
            if tab.hook.as_ref().is_some_and(|h| h.id == id) {
                tab.hook = None;
            }
        }
        self.refresh(now);
    }
}

fn clean(text: &str) -> Result<String, String> {
    let text = text
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace(|c: char| !matches!(c, '\n' | '\t') && c.is_control(), " ");
    let text = text.trim();
    if text.is_empty() {
        return Err(wording::MESSAGE_REQUIRED.into());
    }
    if text.chars().count() > TEXT {
        return Err(wording::MESSAGE_TOO_LONG.into());
    }
    Ok(text.into())
}

// The helper returns the compact JSON as one text. Charge each item once,
// including its comma. The frame covers array brackets, counters and notes.
struct JsonBudget {
    left: usize,
    scratch: Vec<u8>,
}

impl JsonBudget {
    fn take(&mut self, item: &Value, comma: bool) -> bool {
        self.scratch.clear();
        serde_json::to_writer(&mut self.scratch, item).unwrap();
        let bytes = self.scratch.len() + usize::from(comma);
        if bytes > self.left {
            return false;
        }
        self.left -= bytes;
        true
    }
}

const RECHECK_LIMIT: &str = wording::RECHECK_LIMIT;

fn list_frame(total: usize, remaining: usize, next: &Value, missing: bool) -> Value {
    let mut note = wording::partial_agent_list(total, remaining);
    if missing {
        // A tab saved before the last page may fall behind the cursor.
        note.push_str(wording::PARTIAL_UNSAVED_LOCATIONS);
        note.push_str(RECHECK_LIMIT);
    }
    json!({"agents": [], "next": next, "note": note})
}

fn read_frame(
    more: usize,
    sent_more: usize,
    sent_omitted: usize,
    sent_from: u64,
    sent_next: Option<String>,
    failures_dropped: bool,
) -> Value {
    let mut note = NOTE.to_owned();
    if failures_dropped {
        note.push_str(wording::DELIVERY_FAILURES_OMITTED);
    }
    if sent_from > 0 {
        note.push_str(wording::EARLIER_REMINDERS_OMITTED);
    }
    if sent_omitted > 0 {
        note.push_str(wording::OMITTED_STATUS_EXPLANATION);
    }
    if sent_from > 0 || sent_omitted > 0 {
        note.push_str(wording::MISSING_MESSAGE_STATUS);
    }
    if more > 0 || sent_more > 0 {
        note.push_str(wording::READ_AGAIN);
        if sent_next.is_some() {
            note.push_str(wording::ADVANCE_SENT_CURSOR);
        } else {
            note.push_str(wording::REUSE_SENT_CURSOR);
        }
    } else if sent_next.is_some() {
        note.push_str(wording::READ_REMAINING_STATUSES);
    }
    let mut result = json!({ "note": note, "messages": [], "more": more, "sent": [] });
    if failures_dropped {
        result["failures_dropped"] = true.into();
    }
    if sent_more > 0 {
        result["sent_more"] = sent_more.into();
    }
    if sent_omitted > 0 {
        result["sent_omitted"] = sent_omitted.into();
    }
    if let Some(next) = sent_next {
        result["sent_next"] = next.into();
    }
    result
}

struct Outgoing<'a> {
    to: &'a str,
    text: &'a str,
    time: Stamp,
    priority: Priority,
}

struct SendReport<'a> {
    id: u64,
    priority: Priority,
    to: &'a Side,
    way: Option<Way>,
    dropped: bool,
    // Only a first notice needs confirmation from this read.
    notify: Option<&'a mut Told>,
}

impl SendReport<'_> {
    fn item(
        &self,
        ids: &Ids,
        places: &BTreeMap<u32, Place>,
        setting: Setting,
        group: Option<u32>,
    ) -> Value {
        // Show a new name only while the sender may still see it.
        let place = places
            .get(&self.to.key.id)
            .filter(|p| setting == Setting::All || Some(p.group_id) == group);
        let tab = tool_label(place.map_or(&self.to.tab, |p| &p.tab));
        let mut item = json!({
            "id": ids.message(self.id), "to": ids.address(self.to.address), "tab": tab,
            "priority": self.priority,
        });
        if let Some(way) = &self.way {
            item["state"] = json!(Delivery::Unread);
            way.describe(&mut item, &tab);
        } else {
            item["state"] = json!(Delivery::Undelivered);
            item["tell_user"] = text::undelivered(Locale::current(), &tab).into();
        }
        item
    }
}

impl Desk {
    #[cfg(test)]
    pub fn call(
        &mut self,
        token: &str,
        caller: Caller,
        tool: Tool,
        now: Instant,
    ) -> Result<Reply, String> {
        self.call_with_client(token, caller, tool, None, now)
    }

    #[cfg(test)]
    pub fn call_with_client(
        &mut self,
        token: &str,
        caller: Caller,
        tool: Tool,
        client: Option<u32>,
        now: Instant,
    ) -> Result<Reply, String> {
        self.call_with_trigger(token, caller, tool, client, ReadTrigger::Unknown, now)
    }

    pub(super) fn call_with_trigger(
        &mut self,
        token: &str,
        caller: Caller,
        tool: Tool,
        client: Option<u32>,
        read_trigger: ReadTrigger,
        now: Instant,
    ) -> Result<Reply, String> {
        let key = self.key(token)?;
        let tab = self.tabs.get_mut(&key).unwrap();
        // Match the conversation before a tool can replace the tab's
        // session. Only successful tools can return this evidence to the tab.
        let draft_read = tab.draft.read.take().filter(|read| {
            read.read_id.is_none()
                && read_trigger != ReadTrigger::Queue
                && matches!(
                    caller,
                    Caller::Codex { thread, started, link: Some(link), user_turn: true }
                        if tab.codex_parent(Target::Link(link)) == Some(CodexParent::Owner(read.owner))
                            && started >= read.began
                            && tab.same_draft_thread(read.owner, Some(thread))
                            && tab.same_draft_work(read, now)
                )
        });
        if let Tool::Revise { id, priority } = tool {
            let result = self.revise(&key, caller, id, priority, now);
            if result.is_ok() {
                self.tabs.get_mut(&key).unwrap().draft.read = draft_read;
            }
            return result.map(Reply::Result);
        }
        let (kind, link, session) = match caller {
            Caller::Claude { link, tool_use_id } => {
                if let Some(id) = tool_use_id
                    && let Some(used) = tab.tool_uses.iter().find(|u| u.id == id)
                    && used.session.is_some()
                    && used.session != tab.session
                {
                    return Err(wording::OTHER_CLAUDE_CONVERSATION.into());
                }
                (Kind::Claude, link, None)
            }
            Caller::Codex {
                thread,
                started,
                link,
                user_turn,
            } => {
                if now >= started + Duration::from_secs(5) {
                    return Err(OFF_SCREEN.into());
                }
                let end = started + Duration::from_secs(2);
                let on_screen = tab.screen_since.is_some_and(|since| since <= end);
                let timely = now <= end || (on_screen && tab.busy());
                let parent = link.and_then(|id| tab.codex_parent(Target::Link(id)));
                // An unregistered read can still wait for its own link below.
                let unregistered_read =
                    parent.is_none() && matches!(tool, Tool::Read { .. } | Tool::ReadFrom(_));
                let record_refusal = |tab: &mut Tab, guarded| {
                    if user_turn {
                        tab.manual_call(parent, thread, on_screen, end);
                    }
                    tab.refuse(parent, thread, end, now, guarded)
                };
                if started < tab.screen_reset
                    || tab
                        .screen_parent
                        .is_some_and(|(owner, at)| parent != Some(owner) && started < at)
                    || (!unregistered_read
                        && tab
                            .late_readers
                            .overtook(parent.unwrap_or(CodexParent::Unknown), started))
                    || tab
                        .screen_thread
                        .as_ref()
                        .is_some_and(|(current, at)| current != thread && started < *at)
                {
                    // A link change can overtake a tool from this turn. Its
                    // parent can still rule out a call to a different program.
                    if started >= tab.turn_boundary && timely && record_refusal(tab, false) {
                        self.refresh(now);
                    }
                    return Err(OFF_SCREEN.into());
                }
                let done_parent = tab
                    .done_at
                    .and_then(|_| tab.recheck_link(tab.codex_wake_link()))
                    .and_then(|id| tab.codex_parent(Target::Link(id)));
                // A user can resume a conversation while a queued turn for it
                // is still pending. Trust this call alone, never the queued turn.
                let manual = user_turn && matches!(parent, Some(CodexParent::Owner(_)));
                if !manual
                    && let Some(parent) = parent
                    && tab
                        .agent
                        .as_ref()
                        .is_some_and(|a| a.ambiguous_queue(parent, thread))
                {
                    if timely && record_refusal(tab, true) {
                        self.refresh(now);
                    }
                    return Err(AMBIGUOUS_CODEX.into());
                }
                if !manual
                    && let Some(agent) = &mut tab.agent
                    && let Some(turn) = agent.queued.iter_mut().find(|q| {
                        q.thread == thread
                            && parent.is_none_or(|p| p == q.parent)
                            && q.state != QueueState::Starting
                    })
                {
                    let retry = agent.check.as_ref().is_some_and(|check| {
                        check.parent == turn.parent
                            && now < check.started + LOOKUP_TIMEOUT
                            && (on_screen || now < end)
                    });
                    if !retry {
                        // A refused call can be the first sign of a resumed thread.
                        // Only a later Done can confirm it.
                        if turn.state == QueueState::OtherThread && done_parent == Some(turn.parent)
                        {
                            // This Done is spent even if another tool later delays a lookup.
                            agent.last_check = Some((turn.parent, tab.ends));
                            agent
                                .check
                                .take_if(|c| c.parent == turn.parent && c.ends == tab.ends);
                        }
                        turn.state = QueueState::NeedsCheck;
                    }
                    // Even on Retry, the guard can justify a free check of
                    // the same parent on the next Done.
                    if timely && record_refusal(tab, true) {
                        self.refresh(now);
                    }
                    return if retry {
                        Ok(Reply::Retry)
                    } else {
                        Err(OFF_SCREEN.into())
                    };
                }
                if !on_screen {
                    // At the deadline a user call still identifies work starting
                    // at this instant, even though the caller can no longer wait.
                    if (now < end || (user_turn && now == end)) && record_refusal(tab, false) {
                        self.refresh(now);
                    }
                    if now < end {
                        return Ok(Reply::Retry);
                    }
                    return Err(wording::CODEX_NOT_ON_SCREEN.into());
                }
                (
                    Kind::Codex,
                    link.filter(|_| parent.is_some()),
                    Some((thread, parent, started, end, timely, user_turn)),
                )
            }
        };
        tab.foreground(kind, link, now);
        if let Err(error) = tab.ensure(kind, &mut self.agents) {
            // A suspended program can create an overlap even on a refused call.
            if let Some((thread, parent, _, end, true, _)) = session {
                tab.refuse(parent, thread, end, now, false);
            }
            self.refresh(now);
            return Err(error);
        }
        if let Some((thread, parent, started, end, _, user_turn)) = session {
            tab.codex_tool(parent, thread, started, end, now);
            // The tool identifies the foreground conversation. Queued calls
            // in a resumed thread still need a fresh check on Done.
            let agent = tab.agent.as_mut().unwrap();
            agent.guard_others(parent.unwrap_or(CodexParent::Unknown));
            agent.check = None;
            agent.queued.retain_mut(|turn| {
                if parent.is_some_and(|p| turn.parent != p) {
                    turn.require_new_work();
                    return true;
                }
                // Neither a manual turn nor work in a different conversation
                // can account for this queued turn.
                let other = turn.thread != thread;
                if other || user_turn {
                    turn.require_new_work();
                }
                if other {
                    turn.state = QueueState::OtherThread;
                } else if user_turn {
                    // Only known owners can make another tool call past a guard.
                    if matches!(parent, Some(CodexParent::Owner(_))) {
                        turn.state = QueueState::NeedsCheck;
                    }
                } else if turn.state != QueueState::Starting {
                    turn.state = QueueState::NeedsCheck;
                } else if turn.progress == Progress::Worked {
                    return false;
                }
                true
            });
        }
        self.refresh(now);
        let (wait_seconds, sent_from) = match tool {
            Tool::Invalid(reason) => return Err(reason.into()),
            Tool::List => {
                self.tabs.get_mut(&key).unwrap().draft.read = draft_read;
                return Ok(Reply::Result(self.list(&key, 0, now)));
            }
            Tool::ListAfter(after) => {
                let after = self.ids.number(after, 'a').ok_or(AFTER)?;
                self.tabs.get_mut(&key).unwrap().draft.read = draft_read;
                return Ok(Reply::Result(self.list(&key, after, now)));
            }
            Tool::Send {
                to,
                text,
                time,
                priority,
            } => {
                let outgoing = Outgoing {
                    to,
                    text,
                    time,
                    priority,
                };
                let origin = self.tabs.get_mut(&key).unwrap().priority_origin(
                    caller,
                    PriorityUse::Send,
                    now,
                );
                let result = self.send(&key, outgoing, origin, now);
                if result.is_ok() {
                    self.tabs.get_mut(&key).unwrap().draft.read = draft_read;
                }
                return result.map(Reply::Result);
            }
            Tool::Revise { .. } => unreachable!(),
            Tool::Read { wait_seconds } => {
                if wait_seconds > 100 {
                    return Err(wording::WAIT_RANGE.into());
                }
                (wait_seconds, 0)
            }
            Tool::ReadFrom(from) => (0, self.ids.number(from, 'm').ok_or(SENT_FROM)?),
        };
        let (parent, started, user_turn) = session.map_or(
            (None, now, false),
            |(_, parent, started, _, _, user_turn)| (parent, started, user_turn),
        );
        let mut wait = Wait {
            end: now + Duration::from_secs(wait_seconds),
            started,
            parent,
            client: client.filter(|_| kind == Kind::Codex && parent.is_none()),
            user_turn,
            later: None,
        };
        if kind == Kind::Codex && parent.is_none() {
            // Another read may have registered while this one was waiting for Working.
            for (reader, at) in self.tabs[&key].late_readers.entries() {
                if started < at && (wait_seconds == 0 || !wait.keep_for(reader)) {
                    return Err(ENDED.into());
                }
            }
        }
        let id = self.next();
        if read_trigger == ReadTrigger::User
            && let Some(mut read) = draft_read
        {
            read.read_id = Some(id);
            self.tabs.get_mut(&key).unwrap().draft.read = Some(read);
        }
        if wait_seconds == 0 {
            return Ok(self.read(&key, id, now, now, sent_from));
        }
        self.tabs.get_mut(&key).unwrap().waits.insert(id, wait);
        self.poll_wait(&key, id, now)
    }

    fn list(&self, key: &Key, after: u64, now: Instant) -> Value {
        if !self.places.contains_key(&key.id) {
            return json!({ "agents": [], "note": NO_PLACE });
        }
        let mut candidates = Vec::new();
        let mut total = 0;
        let mut outside = false;
        let mut missing = false;
        for (other, tab) in &self.tabs {
            let Some(agent) = &tab.agent else { continue };
            if other == key {
                continue;
            }
            let Some(place) = self.places.get(&other.id) else {
                missing = true;
                continue;
            };
            if !self.in_range(key, other) {
                outside = true;
                continue;
            }
            total += 1;
            if agent.address > after {
                candidates.push((agent, tab, place));
            }
        }
        if candidates.is_empty() && !missing {
            let note = if after > 0 {
                wording::NO_FOLLOWING_AGENTS
            } else if outside {
                wording::AGENTS_OUTSIDE_GROUP
            } else {
                wording::NO_OTHER_AGENT
            };
            return json!({ "agents": [], "note": note });
        }
        // Addresses increase even when a tab changes agents. Only build JSON
        // for this page, plus the first item that does not fit.
        candidates.sort_unstable_by_key(|(agent, _, _)| agent.address);
        let mut budget = JsonBudget {
            left: LIST_BYTES - LIST_FRAME,
            scratch: Vec::new(),
        };
        let mut agents = Vec::new();
        let count = candidates.len();
        for (agent, tab, place) in candidates {
            let item = json!({
                "to": self.ids.address(agent.address), "tab": tool_label(&place.tab), "group": tool_label(&place.group),
                "folder": tab.folder, "agent": agent.kind.name(), "state": tab.state,
                "arrives": tab.way(None, now).arrives()
            });
            if !budget.take(&item, !agents.is_empty()) {
                break;
            }
            agents.push(item);
        }
        let mut result = if agents.len() < count {
            // Even at six bytes per character, one folder and both labels fit.
            list_frame(
                total,
                count - agents.len(),
                &agents.last().unwrap()["to"],
                missing,
            )
        } else if missing {
            let note = wording::missing_agent_locations(RECHECK_LIMIT);
            json!({ "note": note })
        } else {
            json!({})
        };
        result["agents"] = Value::Array(agents);
        result
    }

    fn side(&self, key: &Key) -> Result<Side, String> {
        let place = self.places.get(&key.id).ok_or(NO_PLACE)?;
        let agent = self.tabs[key].agent.as_ref().unwrap();
        Ok(Side {
            address: agent.address,
            key: *key,
            group: place.group_id,
            tab: place.tab.clone(),
            agent: agent.kind,
        })
    }

    fn receipt(&self, key: &Key, to: &str) -> Option<Receipt> {
        let id = self.ids.number(to, 'm')?;
        let agent = self.tabs[key].agent.as_ref().unwrap();
        // The tool can answer before the helper confirms the read.
        if let Some(m) = self.messages.iter().find(|m| m.letter.id == id) {
            return (m.letter.to.address == agent.address && m.letter.state == Delivery::Read)
                .then(|| m.receipt());
        }
        agent.receipts.iter().find(|r| r.id == id).cloned()
    }

    fn send(
        &mut self,
        key: &Key,
        outgoing: Outgoing,
        origin: Option<Origin>,
        now: Instant,
    ) -> Result<Value, String> {
        let Outgoing {
            to,
            text,
            time,
            priority,
        } = outgoing;
        let text = clean(text)?;
        let from = self.side(key)?;
        let answer = if to.starts_with('m') {
            Some(self.receipt(key, to).ok_or(wording::INVALID_REPLY_ID)?)
        } else {
            None
        };
        let address = match &answer {
            Some(r) => r.address,
            None => self.ids.number(to, 'a').ok_or(RECIPIENT)?,
        };
        let Some((other, target)) = self.tabs.iter().find(|(_, tab)| {
            tab.agent
                .as_ref()
                .is_some_and(|agent| agent.address == address)
        }) else {
            if answer.is_some() {
                return Err(wording::asking_agent_gone(NO_REPLY));
            }
            return Err(RECIPIENT.into());
        };
        if other == key || !self.in_range(key, other) {
            if answer.is_some() {
                return Err(wording::asking_agent_out_of_range(NO_REPLY));
            }
            return Err(RECIPIENT.into());
        }
        // A tool call from the other kind of agent would end this address.
        let kind = target.agent.as_ref().unwrap().kind;
        if !target.connected(kind) && target.blockers(kind).next().is_some() {
            if answer.is_some() {
                return Err(wording::asking_agent_disconnected(NO_REPLY));
            }
            let prompt = read_prompt(&tool_label(&self.places[&other.id].tab));
            return Err(wording::recipient_disconnected(&prompt));
        }
        if answer
            .as_ref()
            .is_some_and(|r| replaced(&r.session, &target.session))
        {
            return Err(wording::asking_conversation_changed(
                NO_REPLY,
                &self.ids.address(address),
            ));
        }
        let mut pending = self
            .messages
            .iter()
            .filter(|m| m.letter.to.address == address && m.pending());
        if pending.clone().count() >= INBOX {
            let kind = if answer.is_some() {
                wording::REPLY_LABEL
            } else {
                wording::MESSAGE_LABEL
            };
            let mut error = wording::inbox_full(kind);
            if pending.all(|m| {
                m.letter.state == Delivery::Unread
                    && matches!(target.way(m.called, now), Way::NeedsUser)
            }) {
                let prompt = read_prompt(&tool_label(&self.places[&other.id].tab));
                error.push_str(&wording::tell_user_to_read(&prompt));
            }
            error.push_str(wording::RETRY_AFTER_INBOX_CLEARS);
            if answer.is_some() {
                error.push_str(wording::REUSE_REPLY_ID);
            }
            return Err(error);
        }
        let free = answer.as_ref().is_some_and(|r| r.free);
        if !free && self.tabs[key].sent >= BUDGET {
            return Err(Text::SendLimit.get().into());
        }
        let to = self.side(other)?;
        self.letters += 1;
        let id = self.letters;
        let mut result = json!({ "id": self.ids.message(id), "priority": priority });
        target
            .way(None, now)
            .describe(&mut result, &tool_label(&to.tab));
        let tab = self.tabs.get_mut(key).unwrap();
        if let Some(answer) = &answer {
            if let Some(m) = self.messages.iter_mut().find(|m| m.letter.id == answer.id) {
                m.answered = true;
            }
            let agent = tab.agent.as_mut().unwrap();
            if let Some(r) = agent.receipts.iter_mut().find(|r| r.id == answer.id) {
                r.free = false;
            }
        }
        tab.sent += usize::from(!free);
        self.messages.push(Message {
            letter: Letter {
                id,
                from,
                to,
                time,
                answers: answer.as_ref().map(|r| r.id),
                text,
                priority,
                state: Delivery::Unread,
                arrives: None,
            },
            session: tab.session.clone(),
            origin,
            bound: answer.and_then(|r| r.session),
            signalled: false,
            called: None,
            read: None,
            answered: false,
            needs_at: None,
            told: Told::No,
        });
        self.changed = true;
        self.refresh(now);
        Ok(result)
    }

    fn revise(
        &mut self,
        key: &Key,
        caller: Caller,
        id: &str,
        priority: Priority,
        now: Instant,
    ) -> Result<Value, String> {
        let id = self
            .ids
            .number(id, 'm')
            .ok_or(include_str!("../../i18n/messages/revision-invalid-id.txt").trim())?;
        let tab = self.tabs.get_mut(key).unwrap();
        let origin = tab
            .priority_origin(caller, PriorityUse::Revise, now)
            .ok_or(include_str!("../../i18n/messages/revision-unverified.txt").trim())?;
        let address = tab.agent.as_ref().unwrap().address;
        let not_original = include_str!("../../i18n/messages/revision-not-original.txt").trim();
        let index = self
            .messages
            .iter()
            .position(|m| {
                m.letter.id == id && m.letter.from.key == *key && m.mine(address, &tab.session)
            })
            .ok_or(not_original)?;
        let m = &self.messages[index];
        let sent_from = m
            .origin
            .ok_or(include_str!("../../i18n/messages/revision-sender-unverified.txt").trim())?;
        if sent_from != origin {
            return Err(not_original.into());
        }
        if !self.in_range(key, &m.letter.to.key) || m.letter.state == Delivery::Undelivered {
            return Err(include_str!("../../i18n/messages/revision-unavailable.txt")
                .trim()
                .into());
        }
        if m.letter.state == Delivery::Read {
            let text = if m.read.is_some() {
                include_str!("../../i18n/messages/revision-in-flight.txt")
            } else {
                include_str!("../../i18n/messages/revision-handed-off.txt")
            };
            return Err(text.trim().into());
        }
        if m.letter.priority == priority {
            return Err(
                include_str!("../../i18n/messages/revision-same-priority.txt")
                    .trim()
                    .into(),
            );
        }
        self.messages[index].letter.priority = priority;
        self.changed = true;
        Ok(json!({ "id": self.ids.message(id), "priority": priority }))
    }

    pub fn poll(&mut self, token: &str, id: u64, now: Instant) -> Result<Reply, String> {
        let key = self.key(token)?;
        self.poll_wait(&key, id, now)
    }

    fn poll_wait(&mut self, key: &Key, id: u64, now: Instant) -> Result<Reply, String> {
        let wait = self.tabs[key].waits.get(&id).ok_or(ENDED)?;
        let end = wait.end;
        if wait.awaiting_parent() {
            if now < end {
                return Ok(Reply::Wait(id));
            }
            self.tabs.get_mut(key).unwrap().waits.remove(&id);
            self.refresh(now);
            return Err(ENDED.into());
        }
        Ok(self.read(key, id, end, now, 0))
    }

    pub fn cancel(&mut self, id: u64, now: Instant) {
        for tab in self.tabs.values_mut() {
            tab.waits.remove(&id);
            tab.draft.read.take_if(|read| read.read_id == Some(id));
        }
        self.refresh(now);
    }

    fn read(&mut self, key: &Key, id: u64, end: Instant, now: Instant, sent_from: u64) -> Reply {
        let tab = &self.tabs[key];
        let agent = tab.agent.as_ref().unwrap();
        let address = agent.address;
        if now < end
            && !agent.failures.iter().any(|f| f.ready(&tab.session))
            && !self.messages.iter().any(|m| {
                (m.letter.to.address == address && m.letter.state == Delivery::Unread)
                    || (m.mine(address, &tab.session) && m.wakes_reader(now))
            })
        {
            self.refresh(now);
            return Reply::Wait(id);
        }
        let mut messages = Vec::new();
        let mut more = 0;
        let mut chars = BATCH;
        let mut budget = JsonBudget {
            left: READ_BYTES - READ_FRAME - SENT_RESERVE,
            scratch: Vec::new(),
        };
        let mut reports = Vec::new();
        for m in &mut self.messages {
            if m.mine(address, &tab.session) {
                let letter = &m.letter;
                let way = match letter.state {
                    Delivery::Unread => Some(self.tabs[&letter.to.key].way(m.called, now)),
                    Delivery::Undelivered if m.told == Told::No => None,
                    _ => continue,
                };
                let first = m.told == Told::No && matches!(way, None | Some(Way::NeedsUser));
                // The cursor only skips reminders, never a new notice.
                if !first && letter.id < sent_from {
                    continue;
                }
                reports.push(SendReport {
                    id: letter.id,
                    priority: letter.priority,
                    to: &letter.to,
                    way,
                    dropped: false,
                    notify: first.then_some(&mut m.told),
                });
            } else if m.letter.to.address == address && m.letter.state == Delivery::Unread {
                let letter = &mut m.letter;
                let len = letter.text.chars().count();
                if more > 0 || len > chars {
                    more += 1;
                    continue;
                }
                let mut item = json!({
                    "id": self.ids.message(letter.id), "from": self.ids.address(letter.from.address), "tab": tool_label(&letter.from.tab),
                    "agent": letter.from.agent.name(), "time": letter.time.clock, "text": letter.text,
                    "priority": letter.priority,
                });
                if let Some(answers) = letter.answers {
                    item["answers"] = self.ids.message(answers).into();
                }
                if !budget.take(&item, !messages.is_empty()) {
                    more += 1;
                    continue;
                }
                chars -= len;
                messages.push(item);
                letter.state = Delivery::Read;
                m.read = Some(id);
                m.needs_at = None;
                self.changed = true;
            }
        }
        let tab = self.tabs.get_mut(key).unwrap();
        tab.waits.remove(&id);
        for f in &mut tab.agent.as_mut().unwrap().failures {
            if f.ready(&tab.session) {
                reports.push(SendReport {
                    id: f.id,
                    priority: f.priority,
                    to: &f.to,
                    way: None,
                    dropped: f.dropped,
                    notify: Some(&mut f.told),
                });
            }
        }
        // Repeated reminders must leave room for new notices. Present the
        // selected reports in message order, including failures off the page.
        reports.sort_unstable_by_key(|r| (r.notify.is_none(), r.id));
        budget.left += SENT_RESERVE;
        let group = self.places.get(&key.id).map(|p| p.group_id);
        let mut sent = BTreeMap::new();
        let mut failures_dropped = false;
        for report in &mut reports {
            let item = report.item(&self.ids, &self.places, self.setting, group);
            if !budget.take(&item, !sent.is_empty()) {
                break;
            }
            if let Some(told) = report.notify.take() {
                *told = Told::InRead(id);
            }
            failures_dropped |= report.dropped;
            sent.insert(report.id, item);
        }
        let rest = &reports[sent.len()..];
        let sent_more = rest.iter().filter(|r| r.notify.is_some()).count();
        let sent_next = rest
            .first()
            .filter(|_| sent_more == 0)
            .map(|r| self.ids.message(r.id));
        let mut result = read_frame(
            more,
            sent_more,
            rest.len() - sent_more,
            sent_from,
            sent_next,
            failures_dropped,
        );
        result["messages"] = Value::Array(messages);
        result["sent"] = Value::Array(sent.into_values().collect());
        let tab = self.tabs.get_mut(key).unwrap();
        if let Some(read) = tab.draft.read.take_if(|read| read.read_id == Some(id))
            && tab.same_draft_work(&read, now)
            && tab.same_draft_thread(read.owner, tab.session.as_deref())
        {
            tab.draft.queues.remove(&read.owner);
            tab.clear_started_draft();
        }
        self.refresh(now);
        Reply::Read(id, result)
    }

    pub fn settle(&mut self, id: u64) {
        for m in &mut self.messages {
            if m.read == Some(id) {
                m.read = None;
                let to = &m.letter.to;
                if let Some(agent) = self
                    .tabs
                    .get_mut(&to.key)
                    .and_then(|tab| tab.agent.as_mut())
                    && agent.address == to.address
                {
                    if agent.receipts.len() == INBOX {
                        agent.receipts.pop_front();
                    }
                    agent.receipts.push_back(m.receipt());
                }
            }
            if m.told == Told::InRead(id) {
                m.told = Told::Yes;
            }
        }
        for agent in self.tabs.values_mut().filter_map(|t| t.agent.as_mut()) {
            agent.failures.retain(|f| f.told != Told::InRead(id));
        }
        self.trim();
    }

    pub fn undo(&mut self, id: u64, now: Instant) {
        for m in &mut self.messages {
            if m.read == Some(id) {
                m.read = None;
                m.letter.state = Delivery::Unread;
                self.changed = true;
            }
            if m.told == Told::InRead(id) {
                m.told = Told::No;
            }
        }
        for tab in self.tabs.values_mut() {
            let Some(agent) = &mut tab.agent else {
                continue;
            };
            let mut restored = false;
            for f in &mut agent.failures {
                if f.told == Told::InRead(id) {
                    f.told = Told::No;
                    restored = true;
                }
            }
            if restored {
                agent.trim_failures(&tab.session);
            }
        }
        self.refresh(now);
    }
}

fn limit_history<T>(items: &mut Vec<T>, keep: impl Fn(&T) -> bool, removed: impl FnMut(T)) {
    if items.len() <= HISTORY {
        return;
    }
    let excess = items
        .iter()
        .filter(|m| !keep(m))
        .count()
        .saturating_sub(HISTORY);
    items
        .extract_if(.., |m| !keep(m))
        .take(excess)
        .for_each(removed);
}

fn clear_called(messages: &mut [Message], id: u64) {
    for m in messages {
        if m.pending() && m.called.is_some_and(|c| c.attempt == id) {
            m.called = None;
        }
    }
}

fn fail(attempt: &mut Attempt, messages: &mut [Message]) {
    if matches!(attempt.stage, Stage::Given(_)) {
        clear_called(messages, attempt.wake.id);
    }
    attempt.stage = Stage::Failed;
}

impl Desk {
    pub fn sweep(&mut self, setting: Setting, places: BTreeMap<u32, Place>, now: Instant) {
        self.setting = setting;
        // Both sides of every letter come from these places. Keep the maxima
        // after a tab or group disappears, including while a delivery is in flight.
        for (&tab, place) in &places {
            self.retained.tab = self.retained.tab.max(tab);
            self.retained.group = self.retained.group.max(place.group_id);
        }
        self.places = places;
        if setting == Setting::Off {
            self.tabs.clear();
        }
        self.refresh(now);
    }

    fn expire(&mut self, now: Instant) {
        for tab in self.tabs.values_mut() {
            tab.expire_lookups(now);
        }
    }

    fn refresh(&mut self, now: Instant) {
        self.expire(now);
        let mut messages = std::mem::take(&mut self.messages);
        for m in &mut messages {
            if !m.pending() {
                continue;
            }
            let letter = &mut m.letter;
            // Either place can disappear before a change of range or a read rollback.
            for side in [&mut letter.from, &mut letter.to] {
                if let Some(place) = self.places.get(&side.key.id) {
                    side.group = place.group_id;
                }
            }
            if letter.state != Delivery::Unread {
                continue;
            }
            let Some(tab) = self.tabs.get(&letter.to.key).filter(|t| {
                t.agent
                    .as_ref()
                    .is_some_and(|a| a.address == letter.to.address)
                    && !self.apart(letter.from.group, letter.to.group)
                    && !replaced(&m.bound, &t.session)
            }) else {
                letter.state = Delivery::Undelivered;
                m.told = Told::No;
                self.changed = true;
                continue;
            };
            let way = tab.way(m.called, now);
            let arrives = Some(way.arrives());
            if letter.arrives != arrives {
                letter.arrives = arrives;
                self.changed = true;
            }
            // A sweep may cross both the grace period and the sender's wait.
            m.needs_at = match way {
                Way::Soon(end) | Way::Grace(end) => Some(end),
                Way::NeedsUser => Some(m.needs_at.unwrap_or(now).min(now)),
                _ => None,
            };
        }
        self.messages = messages;
        self.trim();
    }

    fn trim(&mut self) {
        let mut overflow = HashSet::new();
        limit_history(&mut self.messages, Message::keep, |m| {
            self.changed = true;
            let letter = m.letter;
            if letter.state == Delivery::Undelivered
                && m.told == Told::No
                && let Some(agent) = self
                    .tabs
                    .get_mut(&letter.from.key)
                    .and_then(|t| t.agent.as_mut())
                && agent.address == letter.from.address
            {
                agent.failures.push(FailedDelivery {
                    id: letter.id,
                    priority: letter.priority,
                    session: m.session,
                    to: letter.to,
                    told: Told::No,
                    dropped: false,
                });
                if agent.failures.len() > HISTORY {
                    overflow.insert(letter.from.key.id);
                }
            }
        });
        if !overflow.is_empty() {
            for (key, tab) in &mut self.tabs {
                if overflow.contains(&key.id)
                    && let Some(agent) = &mut tab.agent
                {
                    agent.trim_failures(&tab.session);
                }
            }
        }
    }

    /// Offer an in-turn signal without taking a tool or delivery opportunity.
    pub(super) fn signal(
        &mut self,
        token: &str,
        link: u64,
        thread: &str,
        started: Instant,
    ) -> Option<Priority> {
        let key = self.key(token).ok()?;
        let tab = &self.tabs[&key];
        let agent = tab.agent.as_ref().filter(|a| a.kind == Kind::Codex)?;
        let (ready, registration) = tab.ready_link(Kind::Codex)?;
        let parent = registration.parent(ready);
        if thread.is_empty()
            || ready != link
            || !matches!(parent, CodexParent::Owner(_))
            || tab.state != State::Working
            || !tab.waits.is_empty()
            || !matches!(tab.way(None, started), Way::AfterTurn)
            || started < tab.turn_boundary
            || started < tab.screen_reset
            || tab.screen_since.is_none_or(|at| started < at)
            || tab
                .screen_parent
                .is_none_or(|(owner, at)| owner != parent || started < at)
            || tab.late_readers.overtook(parent, started)
            || tab.links.iter().any(|&(id, kind, other)| {
                other.state != LinkState::Suspended
                    && (kind != Kind::Codex
                        || other.parent(id) != parent
                        || (id != link && other.state == LinkState::Ready))
            })
            || tab.session.as_deref().is_some_and(|name| name != thread)
            || tab
                .screen_thread
                .as_ref()
                .is_some_and(|(name, at)| name != thread || started < *at)
            || agent.ambiguous_queue(parent, thread)
            || agent.queued.iter().any(|turn| {
                turn.parent == parent && turn.thread == thread && turn.state != QueueState::Starting
            })
        {
            return None;
        }

        let candidates = self
            .messages
            .iter()
            .enumerate()
            .filter(|(_, m)| {
                let letter = &m.letter;
                letter.to.key == key
                    && letter.to.address == agent.address
                    && letter.state == Delivery::Unread
                    && letter.priority != Priority::Normal
                    && !m.signalled
                    && m.bound.as_deref().is_none_or(|name| name == thread)
                    && self.in_range(&letter.from.key, &key)
            })
            .map(|(i, m)| (i, m.letter.priority))
            .collect::<Vec<_>>();
        // One signal prompts a read of the inbox. A later tool boundary only
        // needs another signal for a letter that has since become eligible.
        let mut highest = None;
        for (i, priority) in candidates {
            self.messages[i].signalled = true;
            if highest != Some(Priority::Urgent) {
                highest = Some(priority);
            }
        }
        highest
    }

    pub fn calls(&mut self, now: Instant, accept: impl Fn(Target) -> bool) -> Vec<Wake> {
        self.expire(now);
        let mut calls = Vec::new();
        let mut first = true;
        let mut candidates = None;
        for tab in self.tabs.values_mut() {
            // Even after its deadline, a waiting read can take the message on its final poll.
            if tab.agent.is_none() || !tab.waits.is_empty() {
                continue;
            }
            let (target, can_call) = if let Way::Call(target) = tab.way(None, now) {
                (target, true)
            } else if tab.done_at.is_some() {
                let check = tab.check_only().or_else(|| {
                    // A draft blocks paid work. A sole foreground program
                    // can still confirm the conversation for its old queue.
                    if tab.draft.possible
                        && !tab.paused
                        && !tab.mixed_parents
                        && tab.refusals(now).latest.is_none()
                    {
                        tab.sole_ready_codex()
                    } else {
                        None
                    }
                });
                let Some((link, _)) = check else {
                    continue;
                };
                (Target::Link(link), false)
            } else {
                continue;
            };
            if !accept(target) {
                continue;
            }
            let parent = tab.codex_parent(target);
            let agent = tab.agent.as_mut().unwrap();
            if agent.check.is_some() {
                continue;
            }
            let waiting = if !can_call {
                false
            } else if first {
                first = false;
                self.messages.iter().any(|m| m.waiting(agent.address))
            } else {
                // Only index the inboxes when several recipients can wake.
                // Claude hooks may mark messages during this pass.
                let indices = candidates.get_or_insert_with(|| {
                    self.messages
                        .iter()
                        .enumerate()
                        .filter_map(|(i, m)| m.awaits_call().then_some(i))
                        .collect::<Vec<_>>()
                });
                indices
                    .iter()
                    .any(|&i| self.messages[i].waiting(agent.address))
            };
            let check = parent.filter(|&parent| {
                agent.last_check != Some((parent, tab.ends))
                    && agent
                        .queued
                        .iter()
                        .any(|q| q.state == QueueState::NeedsCheck && q.parent == parent)
            });
            if !waiting && check.is_none() {
                continue;
            }
            self.serial += 1;
            let wake = Wake {
                id: self.serial,
                target,
                since: tab.since,
            };
            calls.push(wake);
            if let Some(parent) = check {
                agent.last_check = Some((parent, tab.ends));
                agent.check = Some(Check {
                    wake,
                    parent,
                    ends: tab.ends,
                    started: now,
                    can_start: can_call,
                });
            }
            // Starting a check alone does not spend this Done. Its result
            // can still rule out answers to a previous conversation.
            if !waiting {
                continue;
            }
            let stage = match agent.kind {
                Kind::Codex => Stage::Lookup,
                Kind::Claude => {
                    tab.hook = None;
                    agent.mark_called(&mut self.messages, wake.id, now);
                    Stage::Given(now)
                }
            };
            agent.attempt = Some(Attempt {
                wake,
                ends: tab.ends,
                started: now,
                stage,
            });
        }
        self.refresh(now);
        calls
    }

    pub fn looking(&mut self, token: &str, id: u64, now: Instant) -> bool {
        let Ok(key) = self.key(token) else {
            return false;
        };
        let tab = self.tabs.get_mut(&key).unwrap();
        tab.expire_lookups(now);
        // Even an empty inbox can receive a new letter before go().
        tab.agent.as_ref().is_some_and(|agent| {
            agent.check.as_ref().is_some_and(|c| c.wake.id == id)
                || agent
                    .attempt
                    .as_ref()
                    .is_some_and(|a| a.wake.id == id && a.stage == Stage::Lookup)
        })
    }

    pub(super) fn go_with_owner(
        &mut self,
        token: &str,
        id: u64,
        thread: &str,
        now: Instant,
    ) -> Result<(bool, Option<String>), String> {
        let key = self.key(token)?;
        let tab = self.tabs.get_mut(&key).unwrap();
        tab.expire_lookups(now);
        let check = tab
            .agent
            .as_mut()
            .and_then(|a| a.check.take_if(|c| c.wake.id == id));
        let lookup = tab
            .attempt()
            .filter(|a| a.wake.id == id && a.stage == Stage::Lookup)
            .map(|a| a.wake.target);
        let parent = match lookup {
            Some(target) => tab.codex_parent(target),
            None => check.as_ref().map(|c| c.parent),
        };
        let Some(parent) = parent else {
            return Ok((false, None));
        };
        let busy = tab.busy();
        tab.agent.as_mut().unwrap().confirm(parent, thread, busy);
        // A guard can be checked even after work resumes. Only a current
        // foreground Done can identify the session for delivery.
        let check_only = check.filter(|_| lookup.is_none());
        if let Some(c) = &check_only
            && (!c.can_start || !matches!(tab.way(None, now), Way::Call(t) if t == c.wake.target))
        {
            return Ok((false, None));
        }
        tab.change_session(thread);
        // Answers to an earlier conversation do not arrive any more.
        self.refresh(now);
        // One call covers all messages still waiting, including arrivals during lookup.
        let tab = self.tabs.get_mut(&key).unwrap();
        let agent = tab.agent.as_mut().unwrap();
        // Only late mail can turn a free check into an attempted start.
        if check_only.is_some() && !self.messages.iter().any(|m| m.waiting(agent.address)) {
            return Ok((false, None));
        }
        let given = !agent.ambiguous_queue(parent, thread)
            && agent.mark_called(&mut self.messages, id, now);
        let stage = if given {
            agent.unconfirmed = Some(id);
            agent.queued.push(QueuedTurn {
                attempt: id,
                parent,
                thread: thread.into(),
                state: QueueState::Starting,
                progress: Progress::Running(now),
                confirmed: false,
                conflict_until: None,
                guarded_until: None,
                manual_until: None,
            });
            Stage::Given(now)
        } else {
            Stage::Failed
        };
        if let Some(check) = check_only {
            agent.attempt = Some(Attempt {
                wake: check.wake,
                ends: check.ends,
                started: check.started,
                stage,
            });
        } else {
            agent.attempt.as_mut().unwrap().stage = stage;
        }
        let owner = match (given, parent) {
            (true, CodexParent::Owner(index)) => tab.codex_owners.get(index).cloned(),
            _ => None,
        };
        self.refresh(now);
        Ok((given, owner))
    }

    pub fn woken(&mut self, token: &str, id: u64, ok: bool, now: Instant) -> Result<(), String> {
        let key = self.key(token)?;
        let tab = self.tabs.get_mut(&key).unwrap();
        if let Some(agent) = &mut tab.agent {
            if !ok && agent.queued.iter().any(|q| q.attempt == id && q.confirmed) {
                return Ok(());
            }
            let pending = agent.unconfirmed.take_if(|last| *last == id).is_some();
            if ok {
                if let Some(q) = agent.queued.iter_mut().find(|q| q.attempt == id) {
                    q.confirmed = true;
                    if matches!(q.progress, Progress::Running(_)) {
                        q.progress = Progress::Landed;
                    }
                }
            } else {
                // Only the last unconfirmed handoff can release its letters.
                // An older failed queue still retires its own guard.
                if pending {
                    clear_called(&mut self.messages, id);
                }
                if let Some(a) = &mut agent.attempt
                    && a.wake.id == id
                    && matches!(a.wake.target, Target::Link(_))
                {
                    if !pending && matches!(a.stage, Stage::Given(_)) {
                        return Ok(());
                    }
                    a.stage = Stage::Failed;
                }
                agent.queued.retain(|q| q.attempt != id);
                agent.check.take_if(|c| c.wake.id == id);
            }
        }
        self.refresh(now);
        Ok(())
    }

    pub fn unwritten(&mut self, id: u64, now: Instant) {
        for tab in self.tabs.values_mut() {
            if let Some(agent) = &mut tab.agent {
                agent.check.take_if(|c| c.wake.id == id);
            }
            if let Some(a) = tab.attempt()
                && a.wake.id == id
            {
                fail(a, &mut self.messages);
            }
        }
        self.refresh(now);
    }
}

#[cfg(test)]
#[path = "desk/tests.rs"]
mod tests;
