use crate::{
    layout::{IconTarget, Store},
    pty::transport::Key,
    settings::Watcher,
    settings_edit::agent::{self, Edit, Field, Shells},
    shell::{self, Shell},
};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        Arc, Mutex, OnceLock,
        mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender},
    },
    time::{Duration, Instant},
};
use windows::core::GUID;

const MAX_FIELDS: usize = 32;
const REVIEW_LIFETIME: Duration = Duration::from_secs(110);
const CHECK_INTERVAL: Duration = Duration::from_millis(30);
const RECORD_TIMEOUT: Duration = Duration::from_secs(1);
const OUTCOME_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ReviewOutcome {
    Stale,
    Refused,
    Allowed,
    Saved,
    NotApplied,
    Unknown,
}

#[derive(Default)]
pub(super) struct Consent {
    // A request takes this lease without waiting. Only this connection's scope
    // is locked during approval, so other conversations and settings stay usable.
    state: Mutex<Scope>,
}

#[derive(Default)]
struct Scope {
    source: Option<Source>,
    fields: BTreeSet<Field>,
}

struct Source {
    key: Key,
    agent: String,
    conversation: String,
}

pub(super) struct Request<'a> {
    pub(super) key: Key,
    pub(super) agent: &'a str,
    pub(super) conversation: &'a str,
    pub(super) tool: &'a str,
    pub(super) args: &'a Value,
    pub(super) consent: &'a Consent,
}

#[derive(Default)]
pub(super) struct Reviews {
    pub(super) layout: OnceLock<Arc<Mutex<Store>>>,
    pending: Mutex<BTreeMap<String, Pending>>,
}

struct Pending {
    preview: Value,
    deadline: Instant,
    submit: Option<Sender<Decision>>,
}

struct Decision {
    approve: bool,
    recorded: SyncSender<()>,
    outcome: SyncSender<ReviewOutcome>,
}

struct Approval(SyncSender<ReviewOutcome>);

impl Approval {
    fn apply(self, success: ReviewOutcome, apply: impl FnOnce() -> Option<Value>) -> Option<Value> {
        let result = apply();
        let outcome = if result.is_some() {
            success
        } else {
            ReviewOutcome::NotApplied
        };
        let _ = self.0.try_send(outcome);
        result
    }
}

impl Reviews {
    pub(super) fn busy(&self, key: Key) -> bool {
        self.pending
            .lock()
            .unwrap()
            .values()
            .any(|p| p.preview["tab"] == key.id && p.preview["generation"] == key.generation)
    }

    pub(super) fn list(&self) -> Vec<Value> {
        let now = Instant::now();
        self.pending
            .lock()
            .unwrap()
            .values()
            .filter(|item| item.deadline > now && item.submit.is_some())
            .map(|item| item.preview.clone())
            .collect()
    }

    pub(super) fn decide(&self, id: &str, approve: bool) -> ReviewOutcome {
        let (submit, deadline) = {
            let mut pending = self.pending.lock().unwrap();
            let Some(item) = pending.get_mut(id) else {
                return ReviewOutcome::Stale;
            };
            if Instant::now() >= item.deadline {
                return ReviewOutcome::Stale;
            }
            let Some(submit) = item.submit.take() else {
                return ReviewOutcome::Stale;
            };
            (submit, item.deadline)
        };
        // The request worker can verify the connection at the decision. If
        // this call times out, the rendezvous fails and the decision is void.
        let (recorded, receipt) = mpsc::sync_channel(0);
        let (outcome, completed) = mpsc::sync_channel(1);
        if submit
            .send(Decision {
                approve,
                recorded,
                outcome,
            })
            .is_err()
            || receipt
                .recv_timeout(
                    RECORD_TIMEOUT.min(deadline.saturating_duration_since(Instant::now())),
                )
                .is_err()
        {
            return ReviewOutcome::Stale;
        }
        if !approve {
            return ReviewOutcome::Refused;
        }
        completed
            .recv_timeout(OUTCOME_TIMEOUT)
            .unwrap_or(ReviewOutcome::Unknown)
    }

    pub(super) fn request(
        &self,
        request: Request<'_>,
        watcher: &mut Watcher,
        mut valid: impl FnMut() -> bool,
        changed: impl Fn(),
    ) -> Option<Value> {
        if !matches!(request.agent, "claude" | "codex")
            || request.conversation.is_empty()
            || !valid()
        {
            return None;
        }
        let operation = Operation::parse(request.tool, request.args)?;
        let mut scope = request.consent.state.try_lock().ok()?;
        let source = scope.source.get_or_insert_with(|| Source {
            key: request.key,
            agent: request.agent.into(),
            conversation: request.conversation.into(),
        });
        if source.key != request.key
            || source.agent != request.agent
            || source.conversation != request.conversation
            || !valid()
        {
            return None;
        }

        match operation {
            Operation::Read(fields) => {
                let values = agent::project(watcher, &fields).ok()?;
                let expands = fields.iter().any(|field| !scope.fields.contains(field));
                let approval = if expands {
                    let preview = json!({
                        "type": "read",
                        "values": values,
                        "granted": scope.fields,
                    });
                    Some(self.prompt(&request, preview, &mut valid, &changed)?)
                } else {
                    None
                };
                let apply = || {
                    if expands && (!valid() || agent::project(watcher, &fields).ok()? != values) {
                        return None;
                    }
                    if !valid() {
                        return None;
                    }
                    scope.fields.extend(fields);
                    Some(json!({ "values": values }))
                };
                match approval {
                    Some(approval) => approval.apply(ReviewOutcome::Allowed, apply),
                    None => apply(),
                }
            }
            Operation::LayoutIcon(target, value) => {
                agent::settings_allowed(watcher).ok()?;
                let store = self.layout.get()?;
                let mut change = store
                    .lock()
                    .ok()?
                    .current
                    .as_ref()?
                    .icon_target(request.key.id, target)?;
                change.after = agent::icon::resolve(&value, change.before.as_deref()).ok()?;
                if change.after == change.before {
                    return None;
                }
                let mut preview = serde_json::to_value(&change).ok()?;
                preview["type"] = json!("icon");
                let approval = self.prompt(&request, preview, &mut valid, &changed)?;
                approval.apply(ReviewOutcome::Saved, || {
                    if !valid() {
                        return None;
                    }
                    store.lock().ok()?.save_icon(request.key.id, change, || {
                        agent::settings_allowed(watcher).is_ok() && valid()
                    })?;
                    Some(json!({"saved":true}))
                })
            }
            Operation::Edit(edit) => {
                let wsl = Wsl::for_edit(&edit, watcher)?;
                let shells = wsl.distributions(&mut valid)?;
                let pending = agent::prepare(watcher, edit, &shells.as_shells()).ok()?;
                let preview = serde_json::to_value(pending.preview()).ok()?;
                let approval = self.prompt(&request, preview, &mut valid, &changed)?;
                approval.apply(ReviewOutcome::Saved, || {
                    if !valid() {
                        return None;
                    }
                    let shells = wsl.distributions(&mut valid)?;
                    agent::save(watcher, pending, &shells.as_shells(), valid).ok()?;
                    Some(json!({ "saved": true }))
                })
            }
        }
    }

    fn prompt(
        &self,
        request: &Request<'_>,
        preview: Value,
        valid: &mut impl FnMut() -> bool,
        changed: &impl Fn(),
    ) -> Option<Approval> {
        let guid = GUID::new().ok()?;
        let id = format!("{:032x}", guid.to_u128());
        let preview = json!({
            "id": id,
            "tab": request.key.id,
            "generation": request.key.generation,
            "agent": request.agent,
            "conversation": request.conversation,
            "preview": preview,
        });
        if !valid() {
            return None;
        }
        let (submit, receive) = mpsc::channel();
        let deadline = Instant::now() + REVIEW_LIFETIME;
        {
            let mut pending = self.pending.lock().unwrap();
            let std::collections::btree_map::Entry::Vacant(item) = pending.entry(id.clone()) else {
                return None;
            };
            item.insert(Pending {
                preview,
                deadline,
                submit: Some(submit),
            });
        }
        changed();
        let decision = await_decision(receive, deadline, valid);
        self.pending.lock().unwrap().remove(&id);
        let approved = decision
            .filter(|_| Instant::now() < deadline && valid())
            .filter(|decision| decision.recorded.send(()).is_ok() && decision.approve)
            .map(|decision| Approval(decision.outcome));
        changed();
        approved
    }
}

fn await_decision(
    receive: Receiver<Decision>,
    deadline: Instant,
    valid: &mut impl FnMut() -> bool,
) -> Option<Decision> {
    while valid() {
        let remaining = deadline.checked_duration_since(Instant::now())?;
        match receive.recv_timeout(remaining.min(CHECK_INTERVAL)) {
            Ok(decision) => return Some(decision),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return None,
        }
    }
    None
}

enum Operation {
    LayoutIcon(IconTarget, Value),
    Read(Vec<Field>),
    Edit(Edit),
}

impl Operation {
    fn parse(tool: &str, args: &Value) -> Option<Self> {
        let args = args.as_object()?;
        match tool {
            "read_tavluk_settings" if args.len() == 1 => {
                let fields = args.get("fields")?.as_array()?;
                if fields.is_empty() || fields.len() > MAX_FIELDS {
                    return None;
                }
                let mut seen = BTreeSet::new();
                for field in fields {
                    if !seen.insert(Field::parse(field.as_str()?).ok()?) {
                        return None;
                    }
                }
                Some(Self::Read(seen.into_iter().collect()))
            }
            "change_tavluk_setting" if args.len() == 2 => {
                let mut value = args.get("value")?.clone();
                Some(match args.get("field")?.as_str()? {
                    "tab.icon" => Self::LayoutIcon(IconTarget::Tab, value),
                    "group.icon" => Self::LayoutIcon(IconTarget::Group, value),
                    "profile.icon" => {
                        let name = value
                            .as_object_mut()?
                            .remove("profile")?
                            .as_str()?
                            .to_owned();
                        Self::Edit(Edit::ProfileIcon { name, value })
                    }
                    key => Self::Edit(Edit::Setting {
                        field: Field::parse(key).ok()?,
                        value,
                    }),
                })
            }
            "create_tavluk_profile"
                if args.keys().all(|key| {
                    matches!(
                        key.as_str(),
                        "name" | "command" | "shell" | "directory" | "icon"
                    )
                }) =>
            {
                let optional_text = |name| {
                    args.get(name)
                        .map(|value| value.as_str().map(str::to_owned).ok_or(()))
                        .transpose()
                        .ok()
                };
                Some(Self::Edit(Edit::CreateProfile {
                    icon: args.get("icon").cloned(),
                    name: args.get("name")?.as_str()?.into(),
                    command: optional_text("command")?,
                    shell: optional_text("shell")?,
                    directory: optional_text("directory")?,
                }))
            }
            _ => None,
        }
    }
}

enum Wsl {
    Unneeded,
    Named,
    Default,
}

#[derive(Default)]
struct Distributions {
    names: Vec<String>,
    default: Option<String>,
}

impl Distributions {
    fn as_shells(&self) -> Shells<'_> {
        Shells {
            distributions: &self.names,
            default_distribution: self.default.as_deref(),
        }
    }
}

impl Wsl {
    fn for_edit(edit: &Edit, watcher: &Watcher) -> Option<Self> {
        let Edit::CreateProfile { shell, .. } = edit else {
            return Some(Self::Unneeded);
        };
        let inherited;
        let target = match shell.as_deref() {
            Some(target) => target,
            None => {
                inherited = agent::new_tab_shell(watcher).ok()?;
                &inherited
            }
        };
        match shell::parse_shell(target)? {
            (Shell::Wsl, Some(_)) => Some(Self::Named),
            (Shell::Wsl, None) => Some(Self::Default),
            _ => Some(Self::Unneeded),
        }
    }

    fn distributions(&self, valid: &mut impl FnMut() -> bool) -> Option<Distributions> {
        if !valid() {
            return None;
        }
        if matches!(self, Self::Unneeded) {
            return Some(Distributions::default());
        }
        // These probes list registrations. Neither starts a distribution.
        let names = shell::distributions().ok()?;
        if !valid() {
            return None;
        }
        let default = if matches!(self, Self::Default) {
            Some(shell::default_distribution()?)
        } else {
            None
        };
        valid().then_some(Distributions { names, default })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        cell::Cell,
        fs,
        sync::{
            LazyLock,
            atomic::{AtomicBool, Ordering},
        },
        thread,
    };

    static FIXTURE: LazyLock<Value> = LazyLock::new(|| {
        serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/settings-access.json"
        )))
        .unwrap()
    });

    fn text(name: &str) -> &str {
        FIXTURE[name].as_str().unwrap()
    }

    fn file() -> (tempfile::TempDir, Watcher) {
        let dir = tempfile::tempdir().unwrap();
        let watcher = Watcher::reader(dir.path());
        fs::write(&watcher.path, text("settings")).unwrap();
        (dir, watcher)
    }

    fn request<'a>(consent: &'a Consent, tool: &'a str, args: &'a Value) -> Request<'a> {
        Request {
            key: Key {
                id: 12,
                generation: 13,
            },
            agent: "claude",
            conversation: text("first_conversation"),
            tool,
            args,
            consent,
        }
    }

    fn interact(
        reviews: &Reviews,
        request: Request<'_>,
        watcher: &mut Watcher,
        act: impl FnOnce(&Value, &AtomicBool),
    ) -> Option<Value> {
        interact_with_withdrawal(reviews, request, watcher, act, |_| ())
    }

    fn interact_with_withdrawal(
        reviews: &Reviews,
        request: Request<'_>,
        watcher: &mut Watcher,
        act: impl FnOnce(&Value, &AtomicBool),
        on_withdrawal: impl FnOnce(&AtomicBool) + Send,
    ) -> Option<Value> {
        struct Withdraw<'a>(&'a AtomicBool);
        impl Drop for Withdraw<'_> {
            fn drop(&mut self) {
                self.0.store(false, Ordering::Release);
            }
        }
        let live = AtomicBool::new(true);
        thread::scope(|scope| {
            let (changed, updates) = mpsc::channel();
            let live = &live;
            let worker = scope.spawn(move || {
                let shown = Cell::new(false);
                let on_withdrawal = Cell::new(Some(on_withdrawal));
                reviews.request(
                    request,
                    watcher,
                    || live.load(Ordering::Acquire),
                    || {
                        if shown.replace(true) {
                            on_withdrawal.take().unwrap()(live);
                        }
                        changed.send(()).unwrap();
                    },
                )
            });
            let _withdraw = Withdraw(live);
            updates.recv_timeout(Duration::from_secs(5)).unwrap();
            let items = reviews.list();
            assert_eq!(items.len(), 1);
            act(&items[0], live);
            let outcome = worker.join().unwrap();
            assert!(reviews.list().is_empty());
            assert_eq!(updates.try_iter().count(), 1);
            outcome
        })
    }

    fn review_id(item: &Value) -> &str {
        item["id"].as_str().unwrap()
    }

    fn no_review() {
        unreachable!();
    }

    #[test]
    fn read_scope_expands_only_with_fresh_consent() {
        let (_dir, mut watcher) = file();
        let reviews = Reviews::default();
        let consent = Consent::default();
        let first = json!({ "fields": ["terminal.font_size"] });
        let widened = json!({ "fields": ["terminal.font_size", "app.font_families"] });
        let tool = "read_tavluk_settings";
        let initial = json!({ "terminal.font_size": 18 });
        let expanded = json!({
            "terminal.font_size": 18,
            "app.font_families": FIXTURE["font_families"],
        });
        let mut first_id = String::new();

        let result = interact(
            &reviews,
            request(&consent, tool, &first),
            &mut watcher,
            |item, _| {
                assert_eq!(item["tab"], 12);
                assert_eq!(item["generation"], 13);
                assert_eq!(item["agent"], "claude");
                assert_eq!(item["conversation"], text("first_conversation"));
                assert_eq!(
                    item["preview"],
                    json!({ "type": "read", "values": initial, "granted": [] })
                );
                first_id = review_id(item).into();
                assert_eq!(json!(reviews.decide(&first_id, true)), "allowed");
                assert_eq!(json!(reviews.decide(&first_id, true)), "stale");
            },
        );
        assert_eq!(result, Some(json!({ "values": initial })));
        let result = reviews.request(
            request(&consent, tool, &first),
            &mut watcher,
            || true,
            no_review,
        );
        assert_eq!(result, Some(json!({ "values": initial })));

        let mut denied_id = String::new();
        let result = interact(
            &reviews,
            request(&consent, tool, &widened),
            &mut watcher,
            |item, _| {
                assert_eq!(item["preview"]["granted"], json!(["terminal.font_size"]));
                assert_eq!(item["preview"]["values"], expanded);
                denied_id = review_id(item).into();
                assert_ne!(denied_id, first_id);
                assert_eq!(json!(reviews.decide(&denied_id, false)), "refused");
            },
        );
        assert!(result.is_none());

        let result = interact(
            &reviews,
            request(&consent, tool, &widened),
            &mut watcher,
            |item, _| {
                assert_ne!(review_id(item), denied_id);
                assert_eq!(json!(reviews.decide(&denied_id, true)), "stale");
                assert_eq!(json!(reviews.decide(review_id(item), true)), "allowed");
            },
        );
        assert_eq!(result, Some(json!({ "values": expanded })));

        let mut other = request(&consent, tool, &first);
        other.conversation = text("second_conversation");
        assert!(
            reviews
                .request(other, &mut watcher, || true, no_review)
                .is_none()
        );
        let second_consent = Consent::default();
        let mut other = request(&second_consent, tool, &first);
        other.conversation = text("second_conversation");
        let result = interact(&reviews, other, &mut watcher, |item, _| {
            assert_eq!(item["conversation"], text("second_conversation"));
            assert_eq!(item["preview"]["granted"], json!([]));
            assert_eq!(json!(reviews.decide(review_id(item), false)), "refused");
        });
        assert!(result.is_none());
    }

    #[test]
    fn revocation_withdraws_the_review_and_refuses_a_late_decision() {
        let (_dir, mut watcher) = file();
        let reviews = Reviews::default();
        let tool = "read_tavluk_settings";
        let args = json!({ "fields": ["terminal.font_size"] });
        let result = interact(
            &reviews,
            request(&Consent::default(), tool, &args),
            &mut watcher,
            |item, live| {
                live.store(false, Ordering::Release);
                assert_eq!(json!(reviews.decide(review_id(item), true)), "stale");
            },
        );
        assert!(result.is_none());
    }

    #[test]
    fn expiry_rejects_a_decision_even_before_the_worker_withdraws_the_item() {
        let reviews = Reviews::default();
        let (submit, receive) = mpsc::channel();
        let deadline = Instant::now() - CHECK_INTERVAL;
        reviews.pending.lock().unwrap().insert(
            "expired".into(),
            Pending {
                preview: Value::Null,
                deadline,
                submit: Some(submit),
            },
        );
        assert!(reviews.list().is_empty());
        assert_eq!(json!(reviews.decide("expired", true)), "stale");
        assert!(await_decision(receive, deadline, &mut || true).is_none());
    }

    #[test]
    fn approval_is_stale_if_the_worker_does_not_record_it_in_time() {
        let reviews = Reviews::default();
        let (submit, receive) = mpsc::channel();
        reviews.pending.lock().unwrap().insert(
            "unresponsive".into(),
            Pending {
                preview: Value::Null,
                deadline: Instant::now() + REVIEW_LIFETIME,
                submit: Some(submit),
            },
        );
        assert_eq!(json!(reviews.decide("unresponsive", true)), "stale");
        assert!(receive.try_recv().unwrap().recorded.send(()).is_err());
        assert_eq!(json!(reviews.decide("unresponsive", true)), "stale");
    }

    #[test]
    fn approval_is_unknown_if_the_worker_disappears_after_recording_it() {
        let reviews = Reviews::default();
        let (submit, receive) = mpsc::channel::<Decision>();
        reviews.pending.lock().unwrap().insert(
            "disconnected".into(),
            Pending {
                preview: Value::Null,
                deadline: Instant::now() + REVIEW_LIFETIME,
                submit: Some(submit),
            },
        );
        thread::scope(|scope| {
            scope.spawn(move || {
                let decision = receive.recv_timeout(RECORD_TIMEOUT).unwrap();
                assert!(decision.recorded.send(()).is_ok());
            });
            assert_eq!(json!(reviews.decide("disconnected", true)), "unknown");
        });
    }

    #[test]
    fn a_timed_out_result_is_unknown_and_a_late_save_still_completes_once() {
        let (_dir, mut watcher) = file();
        let path = watcher.path.clone();
        let reviews = Reviews::default();
        let consent = Consent::default();
        let args = json!({ "field": "terminal.font_size", "value": 22 });
        let (withdrawn, withdrawal) = mpsc::channel();
        let (resume, paused) = mpsc::channel();
        let result = interact_with_withdrawal(
            &reviews,
            request(&consent, "change_tavluk_setting", &args),
            &mut watcher,
            |item, _| {
                let id = review_id(item);
                thread::scope(|scope| {
                    let first = scope.spawn(|| reviews.decide(id, true));
                    withdrawal.recv_timeout(OUTCOME_TIMEOUT).unwrap();
                    assert_eq!(reviews.decide(id, true), ReviewOutcome::Stale);
                    assert_eq!(first.join().unwrap(), ReviewOutcome::Unknown);
                    assert_eq!(fs::read_to_string(&path).unwrap(), text("settings"));
                    resume.send(()).unwrap();
                });
                assert_eq!(reviews.decide(id, true), ReviewOutcome::Stale);
            },
            move |_| {
                withdrawn.send(()).unwrap();
                let _ = paused.recv_timeout(OUTCOME_TIMEOUT + RECORD_TIMEOUT);
            },
        );
        assert_eq!(result, Some(json!({ "saved": true })));
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            text("settings").replace("font_size = 18", "font_size = 22"),
        );
    }

    #[test]
    fn losing_the_conversation_after_approval_does_not_save() {
        let (_dir, mut watcher) = file();
        let path = watcher.path.clone();
        let reviews = Reviews::default();
        let args = json!({ "field": "terminal.font_size", "value": 22 });
        let result = interact_with_withdrawal(
            &reviews,
            request(&Consent::default(), "change_tavluk_setting", &args),
            &mut watcher,
            |item, _| {
                assert_eq!(json!(reviews.decide(review_id(item), true)), "not_applied");
            },
            |live| live.store(false, Ordering::Release),
        );
        assert!(result.is_none());
        assert_eq!(fs::read_to_string(&path).unwrap(), text("settings"));
    }

    #[test]
    fn a_connection_cannot_open_another_review_while_one_is_pending() {
        let (_dir, mut watcher) = file();
        let (_other_dir, mut other_watcher) = file();
        let reviews = Reviews::default();
        let consent = Consent::default();
        let tool = "read_tavluk_settings";
        let args = json!({ "fields": ["terminal.font_size"] });
        let result = interact(
            &reviews,
            request(&consent, tool, &args),
            &mut watcher,
            |item, _| {
                let duplicate = request(&consent, tool, &args);
                assert!(
                    reviews
                        .request(duplicate, &mut other_watcher, || true, no_review)
                        .is_none()
                );
                assert_eq!(json!(reviews.decide(review_id(item), true)), "allowed");
            },
        );
        assert_eq!(
            result,
            Some(json!({ "values": { "terminal.font_size": 18 } }))
        );
    }

    #[test]
    fn changed_read_values_need_a_fresh_review_before_any_disclosure() {
        let (_dir, mut watcher) = file();
        let path = watcher.path.clone();
        let reviews = Reviews::default();
        let consent = Consent::default();
        let tool = "read_tavluk_settings";
        let args = json!({ "fields": ["terminal.font_size"] });
        let result = interact(
            &reviews,
            request(&consent, tool, &args),
            &mut watcher,
            |item, _| {
                assert_eq!(item["preview"]["values"]["terminal.font_size"], 18);
                fs::write(
                    &path,
                    text("settings").replace("font_size = 18", "font_size = 19"),
                )
                .unwrap();
                assert_eq!(json!(reviews.decide(review_id(item), true)), "not_applied");
            },
        );
        assert!(result.is_none());
        let result = interact(
            &reviews,
            request(&consent, tool, &args),
            &mut watcher,
            |item, _| {
                assert_eq!(item["preview"]["granted"], json!([]));
                assert_eq!(item["preview"]["values"]["terminal.font_size"], 19);
                assert_eq!(json!(reviews.decide(review_id(item), true)), "allowed");
            },
        );
        assert_eq!(
            result,
            Some(json!({ "values": { "terminal.font_size": 19 } }))
        );
    }

    #[test]
    fn projection_failure_after_approval_does_not_grant_access() {
        let (_dir, mut watcher) = file();
        let path = watcher.path.clone();
        let reviews = Reviews::default();
        let consent = Consent::default();
        let tool = "read_tavluk_settings";
        let args = json!({ "fields": ["terminal.font_size"] });
        let result = interact(
            &reviews,
            request(&consent, tool, &args),
            &mut watcher,
            |item, _| {
                fs::write(&path, [0xff]).unwrap();
                assert_eq!(json!(reviews.decide(review_id(item), true)), "not_applied");
            },
        );
        assert!(result.is_none());
        assert!(consent.state.lock().unwrap().fields.is_empty());
    }

    #[test]
    fn malformed_requests_and_protected_fields_never_open_a_review() {
        let (_dir, mut watcher) = file();
        let reviews = Reviews::default();
        let consent = Consent::default();
        let mut cases = vec![
            ("read_tavluk_settings", json!({ "fields": [] })),
            (
                "read_tavluk_settings",
                json!({ "fields": ["terminal.font_size", "terminal.font_size"] }),
            ),
            (
                "read_tavluk_settings",
                json!({ "fields": vec!["terminal.font_size"; MAX_FIELDS + 1] }),
            ),
            (
                "read_tavluk_settings",
                json!({ "fields": ["terminal.font_size"], "other": true }),
            ),
            (
                "change_tavluk_setting",
                json!({ "field": "terminal.font_size", "value": 5 }),
            ),
            (
                "change_tavluk_setting",
                json!({ "field": "terminal.font_size", "value": 24, "other": true }),
            ),
            ("create_tavluk_profile", json!({ "name": "codex" })),
            (
                "create_tavluk_profile",
                json!({ "name": FIXTURE["profile_name"], "command": null }),
            ),
            (
                "create_tavluk_profile",
                json!({ "name": FIXTURE["profile_name"], "other": true }),
            ),
        ];
        for field in FIXTURE["protected_fields"].as_array().unwrap() {
            cases.push((
                "read_tavluk_settings",
                json!({ "fields": ["terminal.font_size", field] }),
            ));
            cases.push((
                "change_tavluk_setting",
                json!({ "field": field, "value": null }),
            ));
        }
        for (tool, args) in cases {
            assert!(
                reviews
                    .request(
                        request(&consent, tool, &args),
                        &mut watcher,
                        || true,
                        no_review
                    )
                    .is_none()
            );
        }
        assert_eq!(fs::read_to_string(&watcher.path).unwrap(), text("settings"));
        assert_eq!(json!(reviews.decide("missing", true)), "stale");
    }

    #[test]
    fn an_edit_needs_its_own_confirmation_and_rechecks_the_file() {
        let (_dir, mut watcher) = file();
        let path = watcher.path.clone();
        let reviews = Reviews::default();
        let consent = Consent::default();
        let tool = "change_tavluk_setting";
        let args = json!({ "field": "terminal.font_size", "value": 22 });

        let result = interact(
            &reviews,
            request(&consent, tool, &args),
            &mut watcher,
            |item, _| {
                assert_eq!(json!(reviews.decide(review_id(item), false)), "refused");
            },
        );
        assert!(result.is_none());
        assert_eq!(fs::read_to_string(&path).unwrap(), text("settings"));

        let result = interact(
            &reviews,
            request(&consent, tool, &args),
            &mut watcher,
            |item, live| {
                assert_eq!(
                    item["preview"],
                    json!({
                        "type": "setting",
                        "changes": [{ "field": "terminal.font_size", "before": 18, "after": 22 }],
                        "was_explicit": true,
                        "will_be_explicit": true,
                    })
                );
                live.store(false, Ordering::Release);
                assert_eq!(json!(reviews.decide(review_id(item), true)), "stale");
            },
        );
        assert!(result.is_none());
        assert_eq!(fs::read_to_string(&path).unwrap(), text("settings"));

        let external_edit = format!("{}{}", text("settings"), text("external_edit"));
        let result = interact(
            &reviews,
            request(&consent, tool, &args),
            &mut watcher,
            |item, _| {
                fs::write(&path, &external_edit).unwrap();
                assert_eq!(json!(reviews.decide(review_id(item), true)), "not_applied");
            },
        );
        assert!(result.is_none());
        assert_eq!(fs::read_to_string(&path).unwrap(), external_edit);

        let result = interact(
            &reviews,
            request(&consent, tool, &args),
            &mut watcher,
            |item, _| {
                assert_eq!(json!(reviews.decide(review_id(item), true)), "saved");
            },
        );
        assert_eq!(result, Some(json!({ "saved": true })));
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            external_edit.replace("font_size = 18", "font_size = 22"),
        );
    }

    fn layout_reviews(dir: &std::path::Path) -> Reviews {
        let reviews = Reviews::default();
        let mut store = Store::load(dir);
        store.update(serde_json::from_value(json!({
            "version":1,"active":8,"sidebarWidth":280,
            "groups":[{"id":2,"name":"G","collapsed":false,"tabs":[
                {"id":12,"name":"A","shell":"powershell","directory":"~","icon":"glyph:[\"A\",\"\"]"},
                {"id":8,"name":"B","shell":"powershell","directory":"~"}
            ]},{"id":3,"name":"H","collapsed":false,"tabs":[]}]
        })).unwrap()).unwrap();
        store.flush(None).unwrap();
        assert!(reviews.layout.set(Arc::new(Mutex::new(store))).is_ok());
        reviews
    }

    #[test]
    fn layout_review_targets_the_caller_and_survives_a_queued_snapshot() {
        let (dir, mut watcher) = file();
        let reviews = layout_reviews(dir.path());
        let consent = Consent::default();
        let args = json!({"field":"tab.icon","value":{"character":"U+EC82","font":FIXTURE["icon_font"],"x":-22,"y":-6,"scale":88}});
        let after = format!(
            "glyph:{}",
            json!(["\u{ec82}", FIXTURE["icon_font"], -22, -6, 88])
        );
        let mut queued = Store::load(dir.path()).current.unwrap();
        for approve in [false, true] {
            let result = interact(
                &reviews,
                request(&consent, "change_tavluk_setting", &args),
                &mut watcher,
                |item, _| {
                    assert_eq!(
                        item["preview"],
                        json!({"type":"icon","target":"tab","name":"A","id":12,"before":"glyph:[\"A\",\"\"]","after":after})
                    );
                    assert_eq!(
                        reviews.decide(review_id(item), approve),
                        if approve {
                            ReviewOutcome::Saved
                        } else {
                            ReviewOutcome::Refused
                        }
                    );
                },
            );
            assert_eq!(result, approve.then(|| json!({"saved":true})));
        }
        let mut store = reviews.layout.get().unwrap().lock().unwrap();
        queued.sidebar_width = 300;
        store.update(queued.clone()).unwrap();
        store.flush(None).unwrap();
        let saved = Store::load(dir.path()).current.unwrap();
        assert_eq!(saved.sidebar_width, 300);
        assert_eq!(saved.groups[0].tabs[0].icon.as_ref(), Some(&after));
        assert!(saved.groups[0].tabs[1].icon.is_none());
        assert_eq!(store.pending_icons.len(), 1);
        store.update(saved).unwrap();
        assert!(store.pending_icons.is_empty());
        store.update(queued).unwrap();
        assert_ne!(
            store.current.as_ref().unwrap().groups[0].tabs[0]
                .icon
                .as_ref(),
            Some(&after)
        );
    }

    #[test]
    fn layout_review_preserves_a_change_during_final_authorization() {
        let dir = tempfile::tempdir().unwrap();
        let reviews = layout_reviews(dir.path());
        let mut store = reviews.layout.get().unwrap().lock().unwrap();
        let mut change = store
            .current
            .as_ref()
            .unwrap()
            .icon_target(12, IconTarget::Tab)
            .unwrap();
        change.after = None;
        let path = dir.path().join("layout.json");
        let external = fs::read_to_string(&path).unwrap() + "\n";
        let result = store.save_icon(12, change, || {
            fs::write(&path, &external).unwrap();
            true
        });
        assert!(result.is_none());
        assert_eq!(fs::read_to_string(path).unwrap(), external);
        assert!(store.pending_icons.is_empty());
    }

    #[test]
    fn group_review_checks_membership_access_and_storage_before_publishing() {
        use base64::{Engine, engine::general_purpose::STANDARD};
        let pixels = STANDARD.encode([127; 4096]);
        let args = json!({"field":"group.icon","value":{"rgba":pixels}});
        for case in ["move", "disable", "disk", "external", "save"] {
            let (dir, mut watcher) = file();
            let path = watcher.path.clone();
            let reviews = layout_reviews(dir.path());
            let store = reviews.layout.get().unwrap();
            let result = interact(
                &reviews,
                request(&Consent::default(), "change_tavluk_setting", &args),
                &mut watcher,
                |item, _| {
                    assert_eq!(item["preview"]["name"], "G");
                    assert_eq!(item["preview"]["after"], format!("rgba:{pixels}"));
                    match case {
                        "move" => {
                            let mut current = store.lock().unwrap();
                            let groups = &mut current.current.as_mut().unwrap().groups;
                            let tab = groups[0].tabs.remove(0);
                            groups[1].tabs.push(tab);
                        }
                        "disable" => fs::write(&path, "").unwrap(),
                        "external" => fs::write(dir.path().join("layout.json"), "{}").unwrap(),
                        "disk" => {
                            let file = dir.path().join("layout.json");
                            fs::remove_file(&file).unwrap();
                            fs::create_dir(file).unwrap();
                        }
                        _ => {}
                    }
                    assert_eq!(
                        reviews.decide(review_id(item), true),
                        if case == "save" {
                            ReviewOutcome::Saved
                        } else {
                            ReviewOutcome::NotApplied
                        }
                    );
                },
            );
            assert_eq!(result, (case == "save").then(|| json!({"saved":true})));
            let store = store.lock().unwrap();
            assert_eq!(
                store.current.as_ref().unwrap().groups[0].icon.is_some(),
                case == "save"
            );
            assert!(store.current.as_ref().unwrap().groups[1].icon.is_none());
            assert_eq!(store.pending_icons.is_empty(), case != "save");
        }
    }

    #[test]
    fn a_profile_preview_binds_the_default_shell_and_fallback() {
        let (_dir, mut watcher) = file();
        let path = watcher.path.clone();
        let reviews = Reviews::default();
        let consent = Consent::default();
        let tool = "create_tavluk_profile";
        let args = json!({ "name": FIXTURE["profile_name"], "command": FIXTURE["command"] });
        let external_edit = text("settings").replace("shell = \"powershell\"", "shell = \"pwsh\"");

        let result = interact(
            &reviews,
            request(&consent, tool, &args),
            &mut watcher,
            |item, _| {
                assert_eq!(
                    item["preview"],
                    json!({
                        "type": "profile",
                        "name": FIXTURE["profile_name"],
                        "shell": "powershell",
                        "place": {
                            "type": "active_tab_with_fallback",
                            "fallback": { "type": "new_tab", "directory": FIXTURE["fallback"] },
                        },
                        "escaped_command": FIXTURE["escaped_command"],
                    })
                );
                fs::write(&path, &external_edit).unwrap();
                assert_eq!(json!(reviews.decide(review_id(item), true)), "not_applied");
            },
        );
        assert!(result.is_none());
        assert_eq!(fs::read_to_string(&path).unwrap(), external_edit);

        let fixed = json!({
            "name": FIXTURE["profile_name"],
            "command": FIXTURE["command"],
            "shell": "powershell",
            "directory": "~",
            "icon": {"character":"A","scale":80},
        });
        let result = interact(
            &reviews,
            request(&consent, tool, &fixed),
            &mut watcher,
            |item, _| {
                assert_eq!(item["preview"]["icon"], r#"glyph:["A","",0,0,80]"#);
                assert_eq!(item["preview"]["place"], json!({ "type": "home" }));
                assert_eq!(
                    item["preview"]["escaped_command"],
                    FIXTURE["escaped_command"]
                );
                assert_eq!(json!(reviews.decide(review_id(item), true)), "saved");
            },
        );
        assert_eq!(result, Some(json!({ "saved": true })));
        let written = fs::read_to_string(&path).unwrap();
        let parsed = crate::settings::parse(&written);
        let profile = parsed.profiles.last().unwrap();
        assert_eq!(profile.icon.as_deref(), Some(r#"glyph:["A","",0,0,80]"#));
        assert_eq!(profile.name, text("profile_name"));
        assert_eq!(profile.shell.as_deref(), Some("powershell"));
        assert_eq!(profile.directory.as_deref(), Some("~"));
        assert_eq!(profile.command.as_deref(), Some(text("command")));
        assert!(written.contains(text("private_marker")));

        // The next proposal must use a fresh review, and it can change
        // position without knowing the original character, scale or command.
        let adjust = json!({
            "field": "profile.icon",
            "value": {"profile": FIXTURE["profile_name"], "x": -22},
        });
        let result = interact(
            &reviews,
            request(&consent, "change_tavluk_setting", &adjust),
            &mut watcher,
            |item, _| {
                assert_eq!(
                    item["preview"],
                    json!({
                        "type":"icon", "target":"profile", "name": FIXTURE["profile_name"],
                        "before": r#"glyph:["A","",0,0,80]"#,
                        "after": r#"glyph:["A","",-22,0,80]"#,
                    })
                );
                assert_eq!(reviews.decide(review_id(item), true), ReviewOutcome::Saved);
            },
        );
        assert_eq!(result, Some(json!({"saved":true})));
        let updated = crate::settings::parse(&fs::read_to_string(&path).unwrap());
        let saved = updated.profiles.last().unwrap();
        assert_eq!(saved.icon.as_deref(), Some(r#"glyph:["A","",-22,0,80]"#));
        assert_eq!(saved.command, profile.command);
    }
}
