use super::*;
use Kind::{Claude, Codex};
use State::*;

mod test_data {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/strings.rs"
    ));
}

static STRINGS: test_data::Strings = test_data::Strings::new(include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/desk.json"
)));

const A: &str = "one";
const B: &str = "two";

impl Desk {
    fn go(&mut self, token: &str, id: u64, thread: &str, now: Instant) -> Result<bool, String> {
        self.go_with_owner(token, id, thread, now).map(|(go, _)| go)
    }
}

fn name(id: u64) -> String {
    format!("m{id}")
}

fn claude(link: Option<u64>, tool_use_id: Option<&str>) -> Caller<'_> {
    Caller::Claude { link, tool_use_id }
}

fn key(token: &str) -> Key {
    Key {
        id: if token == A { 1 } else { 2 },
        generation: 1,
    }
}

fn stamp() -> Stamp {
    Stamp {
        millis: 1798167780000,
        clock: STRINGS.get("place.clock").into(),
    }
}

fn places(group: &str) -> BTreeMap<u32, Place> {
    [(A, 1), (B, if group == "same" { 1 } else { 2 })]
        .into_iter()
        .map(|(token, id)| {
            (
                key(token).id,
                Place {
                    tab: format!("{}{token}", STRINGS.get("place.tabPrefix")),
                    group_id: id,
                    group: STRINGS.get("place.group").into(),
                },
            )
        })
        .collect()
}

struct Pair {
    d: Desk,
    now: Instant,
}

impl Pair {
    fn new(a: Kind, b: Kind) -> Self {
        Self::with_desk(a, b, Desk::default())
    }

    fn with_desk(a: Kind, b: Kind, d: Desk) -> Self {
        let mut p = Self {
            d,
            now: Instant::now(),
        };
        p.sweep(Setting::All, "same");
        for (t, kind) in [(A, a), (B, b)] {
            p.d.open(key(t), t.into(), p.now);
            p.d.link(t, kind, p.now).unwrap();
            if kind == Claude {
                p.d.use_session(t, t, None, p.now).unwrap();
            }
        }
        p
    }

    fn sweep(&mut self, setting: Setting, group: &str) {
        self.d.sweep(setting, places(group), self.now);
    }

    fn advance(&mut self, millis: u64) {
        self.now += Duration::from_millis(millis);
    }

    fn state(&mut self, t: &str, state: State) {
        self.d.report(&key(t), state, self.now);
    }

    fn call(&mut self, t: &str, tool: Tool) -> Result<Reply, String> {
        let tab = &self.d.tabs[&key(t)];
        let session = tab.session.clone();
        let caller = match tab.agent.as_ref().unwrap().kind {
            Claude => claude(None, None),
            Codex => Caller::Codex {
                thread: session.as_deref().unwrap_or(t),
                started: self.now,
                link: tab.link(Codex),
                user_turn: false,
            },
        };
        self.d.call(t, caller, tool, self.now)
    }

    fn list(&mut self, t: &str) -> Value {
        let Reply::Result(v) = self.call(t, Tool::List).unwrap() else {
            panic!()
        };
        v
    }

    fn list_after(&mut self, t: &str, after: u64) -> Value {
        let after = self.d.ids.address(after);
        let Reply::Result(v) = self.call(t, Tool::ListAfter(&after)).unwrap() else {
            panic!()
        };
        v
    }

    fn send(&mut self, t: &str, to: &str, text: &str) -> Result<Value, String> {
        let Reply::Result(v) = self.call(
            t,
            Tool::Send {
                to,
                text,
                time: stamp(),
                priority: Priority::Normal,
            },
        )?
        else {
            panic!()
        };
        Ok(v)
    }

    fn post(&mut self, t: &str, to: &str) -> Value {
        self.send(t, to, STRINGS.get("payload.hello")).unwrap()
    }

    fn read(&mut self, t: &str) -> (u64, Value) {
        let r = self.call(t, Tool::Read { wait_seconds: 0 }).unwrap();
        let Reply::Read(id, v) = r else {
            panic!("{r:?}")
        };
        (id, v)
    }

    fn take(&mut self, t: &str) -> Value {
        let (id, v) = self.read(t);
        self.d.settle(id);
        v
    }

    fn wait(&mut self, t: &str) -> u64 {
        let r = self.call(t, Tool::Read { wait_seconds: 100 }).unwrap();
        let Reply::Wait(id) = r else { panic!("{r:?}") };
        id
    }

    fn poll(&mut self, t: &str, id: u64) -> Reply {
        self.d.poll(t, id, self.now).unwrap()
    }

    fn rest(&mut self, t: &str, source: Source) -> u64 {
        self.d.rest(t, t, source, self.now).unwrap()
    }

    fn delivery(&self, n: usize) -> Delivery {
        self.d.messages[n].letter.state
    }

    fn calls(&mut self) -> Vec<Wake> {
        self.d.calls(self.now, |_| true)
    }

    fn wake(&mut self) -> Wake {
        let calls = self.calls();
        let [wake] = calls.as_slice() else {
            panic!("{calls:?}")
        };
        *wake
    }
}

#[test]
fn tools_and_page() {
    let mut p = Pair::new(Claude, Codex);
    p.d.folder(&key(B), "/work".into());
    p.state(B, Working);
    assert_eq!(
        p.list(A),
        json!({"agents": [{
            "to":"a2", "tab":STRINGS.get("place.secondTab"), "folder":"/work", "group":STRINGS.get("place.group"),
            "agent":STRINGS.get("agent.codex"), "state":"working", "arrives":"after_turn"
        }]})
    );
    assert!(!p.d.take_changed());
    assert_eq!(
        p.post(A, "a2"),
        json!({"id":"m1","arrives":"after_turn","priority":"normal"})
    );
    assert!(p.d.take_changed());
    let mut page = json!({
        "id": 1, "time": 1798167780000u64, "text": STRINGS.get("payload.hello"), "state": "unread",
        "priority": "normal", "arrives": "after_turn",
        "from": {"tab": 1, "name": STRINGS.get("place.firstTab"), "agent": "claude"},
        "to": {"tab": 2, "name": STRINGS.get("place.secondTab"), "agent": "codex"}
    });
    assert_eq!(p.d.page(), [page.clone()]);
    assert!(!p.d.take_changed());
    assert_eq!(
        p.take(A)["sent"],
        json!([{"id":"m1","to":"a2","tab":STRINGS.get("place.secondTab"),"state":"unread","arrives":"after_turn","priority":"normal"}])
    );
    let v = p.take(B);
    assert!(
        v["note"]
            .as_str()
            .unwrap()
            .contains(STRINGS.get("notes.noPermission"))
    );
    assert_eq!(
        v["messages"],
        json!([{"id":"m1","from":"a1","tab":STRINGS.get("place.firstTab"),"agent":STRINGS.get("agent.claude"),"time":STRINGS.get("place.clock"),"text":STRINGS.get("payload.hello"),"priority":"normal"}])
    );
    assert!(p.d.take_changed());
    page["state"] = "read".into();
    page.as_object_mut().unwrap().remove("arrives");
    assert_eq!(p.d.page(), [page]);
    let v = p.post(B, "m1");
    assert_eq!(v["arrives"], "needs_user");
    assert!(
        v["tell_user"]
            .as_str()
            .unwrap()
            .contains(STRINGS.get("guidance.firstTab"))
    );
    assert_eq!(p.take(A)["messages"][0]["answers"], "m1");
}

#[test]
fn revision_preserves_the_original_signal_and_send_budget() {
    let mut p = Pair::with_desk(Claude, Claude, Desk::new(0xab));
    let to = p.d.ids.address(2);
    let link = p.d.tabs[&key(A)].link(Claude);
    p.state(B, Working);
    p.d.use_tool_session(A, A, Some("send"), Some(PriorityUse::Send), p.now)
        .unwrap();
    let Reply::Result(sent) =
        p.d.call(
            A,
            claude(link, Some("send")),
            Tool::Send {
                to: &to,
                text: STRINGS.get("payload.first"),
                time: stamp(),
                priority: Priority::Important,
            },
            p.now,
        )
        .unwrap()
    else {
        panic!();
    };
    let id = sent["id"].as_str().unwrap();
    for _ in 1..BUDGET {
        p.post(A, &to);
    }
    p.rest(B, Source::Stop);
    let wake = p.wake();
    let call = p.d.messages[0].called.unwrap();
    assert_eq!(call.attempt, wake.id);
    let serial = p.d.serial;

    let revise = |p: &mut Pair, t, use_id, selected| {
        p.d.use_tool_session(A, t, Some(use_id), Some(PriorityUse::Revise), p.now)
            .unwrap();
        let tool = Tool::Revise {
            id,
            priority: selected,
        };
        p.d.call(A, claude(link, Some(use_id)), tool, p.now)
    };
    assert!(p.d.take_changed());
    let after = serde_json::to_value(p.d.snapshot(&HashSet::from([1]))).unwrap();
    assert_eq!(after[9]["priority"], "important");
    assert!(after[9].get("text").is_none());
    assert!(
        revise(
            &mut p,
            "other",
            STRINGS.get("payload.wrong"),
            Priority::Urgent
        )
        .is_err()
    );
    let updated = revise(&mut p, A, STRINGS.get("payload.escalate"), Priority::Urgent).unwrap();
    assert_eq!(updated, Reply::Result(json!({"id":id,"priority":"urgent"})));
    assert!(p.d.take_changed());
    assert_eq!(p.d.serial, serial);
    assert_eq!(p.d.messages[0].called.unwrap().at, call.at);
    assert_eq!(p.d.messages[0].called.unwrap().attempt, call.attempt);
    assert_eq!(p.d.tabs[&key(A)].sent, BUDGET);
    assert!(p.calls().is_empty());

    p.state(B, Working);
    let (read, body) = p.read(B);
    assert_eq!(body["messages"][0]["priority"], "urgent");
    assert!(
        revise(
            &mut p,
            A,
            STRINGS.get("payload.duringRead"),
            Priority::Normal
        )
        .is_err()
    );
    p.d.undo(read, p.now);
    assert!(
        revise(
            &mut p,
            A,
            STRINGS.get("payload.downgrade"),
            Priority::Normal
        )
        .is_ok()
    );
    assert!(
        revise(
            &mut p,
            A,
            STRINGS.get("payload.downgrade"),
            Priority::Important
        )
        .is_err()
    );
    assert_eq!(p.take(B)["messages"][0]["priority"], "normal");
    assert!(
        revise(
            &mut p,
            A,
            STRINGS.get("payload.afterRead"),
            Priority::Important
        )
        .is_err()
    );
    assert!(p.send(A, &to, STRINGS.get("payload.overBudget")).is_err());
}

#[test]
fn codex_revision_keeps_the_original_thread_and_waiting_read() {
    let mut p = Pair::new(Codex, Claude);
    p.state(A, Working);
    let wait = p.wait(B);
    let Reply::Result(sent) = p
        .call(
            A,
            Tool::Send {
                to: "a2",
                text: STRINGS.get("payload.urgent"),
                time: stamp(),
                priority: Priority::Important,
            },
        )
        .unwrap()
    else {
        panic!();
    };
    let id = sent["id"].as_str().unwrap();
    let link = p.d.tabs[&key(A)].link(Codex);
    let wrong = Caller::Codex {
        thread: "other",
        started: p.now,
        link,
        user_turn: false,
    };
    let tool = || Tool::Revise {
        id,
        priority: Priority::Urgent,
    };
    assert!(p.d.call(A, wrong, tool(), p.now).is_err());
    assert_eq!(p.d.tabs[&key(A)].session.as_deref(), Some(A));
    assert!(p.call(A, tool()).is_ok());
    assert!(p.calls().is_empty());
    let Reply::Read(receipt, result) = p.poll(B, wait) else {
        panic!();
    };
    assert_eq!(result["messages"][0]["id"], id);
    assert_eq!(result["messages"][0]["priority"], "urgent");
    p.d.settle(receipt);
    assert!(p.call(A, tool()).is_err());
}

#[test]
fn codex_revision_explains_a_send_started_before_working() {
    let mut p = Pair::with_desk(Codex, Claude, Desk::new(0xab));
    p.state(A, Idle);
    let link = p.d.tabs[&key(A)].link(Codex);
    let caller = codex(A, link, p.now);
    let to = p.d.ids.address(2);
    let send = || Tool::Send {
        to: &to,
        text: STRINGS.get("payload.first"),
        time: stamp(),
        priority: Priority::Important,
    };
    assert_eq!(p.d.call(A, caller, send(), p.now).unwrap(), Reply::Retry);
    p.advance(1);
    p.state(A, Working);
    let Reply::Result(sent) = p.d.call(A, caller, send(), p.now).unwrap() else {
        panic!();
    };
    let id = sent["id"].as_str().unwrap();
    assert!(p.d.messages[0].origin.is_none());

    let revise = || Tool::Revise {
        id,
        priority: Priority::Urgent,
    };
    assert_eq!(
        p.call(A, revise()).unwrap_err(),
        STRINGS.get("errors.revisionSenderUnverified")
    );

    let recipient_link = p.d.tabs[&key(B)].link(Claude);
    p.d.use_tool_session(B, B, Some("other-tab"), Some(PriorityUse::Revise), p.now)
        .unwrap();
    assert_eq!(
        p.d.call(
            B,
            claude(recipient_link, Some("other-tab")),
            revise(),
            p.now
        )
        .unwrap_err(),
        STRINGS.get("errors.revisionNotOriginal")
    );
    p.d.call(A, codex("other", link, p.now), Tool::List, p.now)
        .unwrap();
    assert_eq!(
        p.call(A, revise()).unwrap_err(),
        STRINGS.get("errors.revisionNotOriginal")
    );
    assert_eq!(p.d.page()[0]["priority"], "important");
    assert_eq!(p.take(B)["messages"][0]["id"], id);
}

fn post_for_signal(p: &mut Pair, priority: Priority) -> Value {
    let link = p.d.tabs[&key(A)].link(Claude);
    let tool_use = format!("send-{}", p.d.letters);
    p.d.use_tool_session(A, A, Some(&tool_use), Some(PriorityUse::Send), p.now)
        .unwrap();
    let Reply::Result(sent) =
        p.d.call(
            A,
            claude(link, Some(&tool_use)),
            Tool::Send {
                to: "a2",
                text: STRINGS.get("payload.first"),
                time: stamp(),
                priority,
            },
            p.now,
        )
        .unwrap()
    else {
        panic!();
    };
    sent
}

#[test]
fn early_signal_prioritizes_pending_letters_without_changing_delivery() {
    let mut p = Pair::new(Claude, Codex);
    p.state(B, Working);
    p.advance(1);
    let link = p.d.tabs[&key(B)].link(Codex).unwrap();
    post_for_signal(&mut p, Priority::Normal);
    assert_eq!(p.d.signal(B, link, B, p.now), None);
    post_for_signal(&mut p, Priority::Important);
    post_for_signal(&mut p, Priority::Urgent);

    let mut renamed = places("same");
    renamed.get_mut(&key(A).id).unwrap().tab = STRINGS.get("place.secondTab").into();
    renamed.get_mut(&key(B).id).unwrap().tab = STRINGS.get("place.firstTab").into();
    p.d.sweep(Setting::Group, renamed, p.now);
    let before = p.d.page();
    assert!(p.d.take_changed());
    let serial = p.d.serial;

    assert_eq!(p.d.signal(B, link, B, p.now), Some(Priority::Urgent));
    assert_eq!(p.d.signal(B, link, B, p.now), None);
    assert_eq!(p.d.page(), before);
    assert!(!p.d.take_changed());
    assert_eq!(p.d.serial, serial);
    assert_eq!(p.d.tabs[&key(A)].sent, 3);
    let recipient = &p.d.tabs[&key(B)];
    assert_eq!(recipient.sent, 0);
    assert_eq!(recipient.state, Working);
    assert!(recipient.session.is_none());
    assert!(recipient.screen_thread.is_none());
    assert!(recipient.accepted.latest.is_none());
    assert!(recipient.waits.is_empty());
    assert!(recipient.agent.as_ref().unwrap().attempt.is_none());
    assert!(p.d.messages.iter().all(|m| m.called.is_none()));
    assert!(p.calls().is_empty());

    post_for_signal(&mut p, Priority::Important);
    assert_eq!(p.d.signal(B, link, B, p.now), Some(Priority::Important));
    assert_eq!(p.d.signal(B, link, B, p.now), None);
    let result = p.take(B);
    let messages = result["messages"].as_array().unwrap();
    let priorities = [
        Priority::Normal,
        Priority::Important,
        Priority::Urgent,
        Priority::Important,
    ];
    assert_eq!(messages.len(), priorities.len());
    for (index, priority) in priorities.into_iter().enumerate() {
        assert_eq!(messages[index]["id"], name(index as u64 + 1));
        assert_eq!(messages[index]["priority"], json!(priority));
    }
}

#[test]
fn early_signal_survives_revisions_and_the_existing_delivery_retry() {
    let mut p = Pair::new(Claude, Codex);
    p.state(B, Working);
    let link = p.d.tabs[&key(B)].link(Codex).unwrap();
    let sender_link = p.d.tabs[&key(A)].link(Claude);
    let sent = post_for_signal(&mut p, Priority::Normal);
    let id = sent["id"].as_str().unwrap();
    let revise = |p: &mut Pair, session, tool_use, priority| {
        p.d.use_tool_session(A, session, Some(tool_use), Some(PriorityUse::Revise), p.now)
            .unwrap();
        p.d.call(
            A,
            claude(sender_link, Some(tool_use)),
            Tool::Revise { id, priority },
            p.now,
        )
    };

    assert!(revise(&mut p, B, "wrong-session", Priority::Urgent).is_err());
    assert_eq!(p.d.signal(B, link, B, p.now), None);
    assert!(revise(&mut p, A, "escalate", Priority::Important).is_ok());
    assert_eq!(p.d.signal(B, link, B, p.now), Some(Priority::Important));
    assert!(revise(&mut p, A, "downgrade", Priority::Normal).is_ok());
    assert_eq!(p.d.signal(B, link, B, p.now), None);
    assert!(revise(&mut p, A, "escalate-again", Priority::Urgent).is_ok());
    assert_eq!(p.d.signal(B, link, B, p.now), None);

    p.advance(1);
    let (read, incoming) = p.read(B);
    assert_eq!(incoming["messages"][0]["id"], id);
    assert_eq!(incoming["messages"][0]["priority"], "urgent");
    assert_eq!(
        incoming["messages"][0]["text"],
        STRINGS.get("payload.first")
    );
    assert!(revise(&mut p, A, "during-read", Priority::Normal).is_err());
    p.d.undo(read, p.now);
    assert_eq!(p.d.signal(B, link, B, p.now), None);

    p.advance(1);
    p.state(B, Done);
    let wake = p.wake();
    assert_eq!(wake.target, Target::Link(link));
    assert!(p.d.go(B, wake.id, B, p.now).unwrap());
    p.d.woken(B, wake.id, false, p.now).unwrap();
    assert!(p.d.messages[0].called.is_none());
    assert!(p.calls().is_empty());

    p.advance(1);
    p.state(B, Working);
    assert_eq!(p.d.signal(B, link, B, p.now), None);
    assert_eq!(p.take(B)["messages"], incoming["messages"]);
    assert!(revise(&mut p, A, "after-read", Priority::Normal).is_err());
    assert_eq!(p.d.tabs[&key(A)].sent, 1);
}

#[test]
fn early_signal_requires_the_active_codex_link_and_screen() {
    let mut p = Pair::new(Claude, Codex);
    let link = p.d.tabs[&key(B)].link(Codex).unwrap();
    let claude_link = p.d.tabs[&key(A)].link(Claude).unwrap();
    post_for_signal(&mut p, Priority::Urgent);
    assert_eq!(p.d.signal(B, link, B, p.now), None);
    p.state(B, Working);
    p.advance(1);
    p.list(B);
    let earlier = p.now;
    assert_eq!(p.d.signal(A, link, B, p.now), None);
    assert_eq!(p.d.signal(A, claude_link, A, p.now), None);
    assert_eq!(p.d.signal(B, claude_link, B, p.now), None);
    assert_eq!(p.d.signal(B, link, A, p.now), None);

    p.advance(1);
    p.state(B, Blocked);
    assert_eq!(p.d.signal(B, link, B, p.now), None);
    p.advance(1);
    p.state(B, Idle);
    assert_eq!(p.d.signal(B, link, B, p.now), None);
    p.advance(1);
    p.state(B, Working);
    assert_eq!(p.d.signal(B, link, B, earlier), None);

    let owner = p.d.tabs[&key(B)].codex_owners[0].clone();
    let (alias, _) =
        p.d.register(B, Codex, Some((&owner, Some(true))), p.now)
            .unwrap();
    assert_eq!(p.d.signal(B, alias, B, p.now), None);
    p.d.unlink(alias, p.now);

    let (overlap, _) =
        p.d.register(B, Codex, Some(("overlap", Some(true))), p.now)
            .unwrap();
    assert_eq!(p.d.signal(B, link, B, p.now), None);
    assert_eq!(p.d.signal(B, overlap, B, p.now), None);
    p.d.unlink(overlap, p.now);
    p.d.call(B, codex(B, Some(link), p.now), Tool::List, p.now)
        .unwrap();
    assert_eq!(p.d.signal(B, link, B, p.now), Some(Priority::Urgent));
}

#[test]
fn early_signal_leaves_a_waiting_read_and_range_changes_to_existing_delivery() {
    let mut p = Pair::new(Claude, Codex);
    p.state(B, Working);
    let link = p.d.tabs[&key(B)].link(Codex).unwrap();
    let wait = p.wait(B);
    let sent = post_for_signal(&mut p, Priority::Urgent);
    assert_eq!(sent["arrives"], "now");
    assert_eq!(p.d.signal(B, link, B, p.now), None);
    let Reply::Read(receipt, incoming) = p.poll(B, wait) else {
        panic!();
    };
    assert_eq!(incoming["messages"][0]["id"], sent["id"]);
    p.d.undo(receipt, p.now);

    p.sweep(Setting::Group, "different");
    assert_eq!(p.delivery(0), Delivery::Undelivered);
    assert_eq!(p.d.signal(B, link, B, p.now), None);
    p.sweep(Setting::Group, "same");
    assert_eq!(p.d.signal(B, link, B, p.now), None);
    p.sweep(Setting::Off, "same");
    assert_eq!(p.d.signal(B, link, B, p.now), None);
}

#[test]
fn revision_before_and_after_waiting_handoff() {
    for (initial, changed) in [
        (Priority::Normal, Priority::Urgent),
        (Priority::Urgent, Priority::Normal),
    ] {
        let mut p = Pair::new(Codex, Claude);
        p.state(A, Working);
        let cancelled = p.wait(B);
        let pending = p.wait(B);
        let text = STRINGS.get("payload.urgent");
        let Reply::Result(sent) = p
            .call(
                A,
                Tool::Send {
                    to: "a2",
                    text,
                    time: stamp(),
                    priority: initial,
                },
            )
            .unwrap()
        else {
            panic!();
        };
        assert_eq!(sent["priority"], json!(initial));
        assert_eq!(sent["arrives"], "now");
        p.d.cancel(cancelled, p.now);
        assert_eq!(p.d.poll(B, cancelled, p.now).unwrap_err(), ENDED);
        let id = sent["id"].as_str().unwrap();
        let revise = |priority| Tool::Revise { id, priority };
        p.advance(1);
        let before = p.d.page()[0].clone();
        assert!(p.d.take_changed());
        let serial = p.d.serial;
        assert_eq!(
            p.call(A, revise(changed)).unwrap(),
            Reply::Result(json!({"id":id,"priority":changed}))
        );
        let mut expected = before;
        expected["priority"] = json!(changed);
        assert_eq!(p.d.page(), [expected]);
        assert!(p.d.take_changed());
        assert!(p.calls().is_empty());
        assert_eq!(p.d.tabs[&key(A)].sent, 1);
        assert!(p.d.tabs[&key(B)].agent.as_ref().unwrap().attempt.is_none());
        assert_eq!(p.d.serial, serial);

        p.advance(1);
        let Reply::Read(receipt, incoming) = p.poll(B, pending) else {
            panic!();
        };
        let messages = incoming["messages"].as_array().unwrap();
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0]["id"], id);
        assert_eq!(messages[0]["text"], text);
        assert_eq!(messages[0]["priority"], json!(changed));
        assert_eq!(
            p.call(A, revise(initial)).unwrap_err(),
            STRINGS.get("errors.revisionInFlight")
        );
        p.d.settle(receipt);
        assert_eq!(
            p.call(A, revise(initial)).unwrap_err(),
            STRINGS.get("errors.revisionHandedOff")
        );
        assert_eq!(p.d.page()[0]["priority"], json!(changed));
        assert_eq!(p.take(B)["messages"], json!([]));
        assert!(p.calls().is_empty());
    }
}

#[test]
fn revision_respects_regroup_disconnect_and_off() {
    let mut p = Pair::new(Codex, Claude);
    p.state(A, Working);
    let sent = p.post(A, "a2");
    let link = p.d.tabs[&key(A)].link(Codex);
    let caller = codex(A, link, p.now);
    let revise = || Tool::Revise {
        id: sent["id"].as_str().unwrap(),
        priority: Priority::Urgent,
    };

    assert!(p.call(A, revise()).is_ok());
    p.sweep(Setting::Group, "different");
    assert_eq!(p.delivery(0), Delivery::Undelivered);
    let downgrade = || Tool::Revise {
        id: sent["id"].as_str().unwrap(),
        priority: Priority::Normal,
    };
    assert_eq!(
        p.d.call(A, caller, downgrade(), p.now).unwrap_err(),
        STRINGS.get("errors.revisionUnavailable")
    );
    p.sweep(Setting::Group, "same");
    assert_eq!(
        p.d.call(A, caller, downgrade(), p.now).unwrap_err(),
        STRINGS.get("errors.revisionUnavailable")
    );

    let pending = p.post(A, "a2");
    let pending_revision = || Tool::Revise {
        id: pending["id"].as_str().unwrap(),
        priority: Priority::Important,
    };
    p.d.unlink(link.unwrap(), p.now);
    assert_eq!(
        p.d.call(A, caller, pending_revision(), p.now).unwrap_err(),
        STRINGS.get("errors.revisionRequestUnverified")
    );
    assert_eq!(p.delivery(1), Delivery::Unread);

    p.advance(1);
    p.state(A, Idle);
    let successor = p.d.link(A, Codex, p.now).unwrap();
    p.state(A, Working);
    p.list(A);
    let tab = &p.d.tabs[&key(A)];
    assert!(p.d.messages[1].mine(tab.agent.as_ref().unwrap().address, &tab.session));
    let caller = codex(A, Some(successor), p.now);
    assert_eq!(
        p.d.call(A, caller, pending_revision(), p.now).unwrap_err(),
        STRINGS.get("errors.revisionNotOriginal")
    );
    assert_eq!(p.d.messages[1].letter.priority, Priority::Normal);
    p.sweep(Setting::Off, "same");
    assert_eq!(
        p.d.call(A, caller, pending_revision(), p.now).unwrap_err(),
        "off"
    );
    assert!(p.calls().is_empty());
}

#[test]
fn free_reply_can_be_revised_in_a_full_inbox_with_no_budget_left() {
    let mut p = Pair::new(Codex, Claude);
    p.state(A, Working);
    p.state(B, Working);
    let question = p.post(B, "a1");
    let parent = question["id"].as_str().unwrap();
    assert_eq!(p.take(A)["messages"][0]["id"], parent);

    for _ in 0..(INBOX - BUDGET - 1) {
        p.post(A, "a2");
    }
    p.d.enter(&key(A));
    for _ in 0..BUDGET {
        p.post(A, "a2");
    }
    assert_eq!(p.d.tabs[&key(A)].sent, BUDGET);
    let sent = p.post(A, parent);
    let id = sent["id"].as_str().unwrap();
    assert_eq!(p.d.tabs[&key(A)].sent, BUDGET);
    assert_eq!(p.d.messages.iter().filter(|m| m.pending()).count(), INBOX);
    let tool = Tool::Revise {
        id,
        priority: Priority::Important,
    };
    assert_eq!(
        p.call(A, tool).unwrap(),
        Reply::Result(json!({"id":id,"priority":"important"}))
    );
    assert_eq!(p.d.tabs[&key(A)].sent, BUDGET);
    assert!(p.calls().is_empty());

    let result = p.take(B);
    let messages = result["messages"].as_array().unwrap();
    assert_eq!(messages.len(), INBOX);
    assert_eq!(messages[INBOX - 1]["id"], id);
    assert_eq!(messages[INBOX - 1]["answers"], parent);
    assert_eq!(messages[INBOX - 1]["priority"], "important");
    assert!(p.send(A, parent, STRINGS.get("payload.reply")).is_err());
}

#[test]
fn opportunity_changes_refresh_the_page_without_repeating_the_body() {
    let mut p = Pair::new(Claude, Claude);
    p.state(B, Working);
    p.post(A, "a2");
    assert!(p.d.take_changed());
    assert_eq!(p.d.page()[0]["arrives"], "after_turn");

    let (read, _) = p.read(B);
    assert!(p.d.take_changed());
    assert_eq!(p.d.page()[0]["state"], "read");
    p.d.undo(read, p.now);
    assert!(p.d.take_changed());

    p.state(B, Error);
    assert!(p.d.take_changed());
    let page = serde_json::to_value(p.d.snapshot(&HashSet::from([1]))).unwrap();
    assert_eq!(page[0]["arrives"], "needs_user");
    assert_eq!(page[0]["state"], "unread");
    assert!(page[0].get("text").is_none());
}

#[test]
fn service_ids_require_the_current_suffix_before_reading_or_sending() {
    let mut p = Pair::with_desk(Claude, Claude, Desk::new(0xab));
    let address = "a2-00000000000000ab";
    let question = "m1-00000000000000ab";
    assert_eq!(p.list(A)["agents"][0]["to"], address);
    assert_eq!(p.post(A, address)["id"], question);
    assert_eq!(p.d.page()[0]["id"], 1);
    let sent = p.take(A);
    assert_eq!(sent["sent"][0]["id"], question);
    assert_eq!(sent["sent"][0]["to"], address);

    for suffix in [
        "",
        "-00000000000000ac",
        "-00000000000000AB",
        "-0000000000000ab",
        "-000000000000000ab",
    ] {
        let to = format!("a2{suffix}");
        let id = format!("m1{suffix}");
        assert_eq!(
            p.send(A, &to, STRINGS.get("payload.wrong")).unwrap_err(),
            STRINGS.get("errors.recipient")
        );
        assert_eq!(p.call(A, Tool::ListAfter(&to)).unwrap_err(), AFTER);
        assert_eq!(p.call(B, Tool::ReadFrom(&id)).unwrap_err(), SENT_FROM);
    }
    assert_eq!(p.delivery(0), Delivery::Unread);
    let read = p.take(B);
    assert_eq!(read["messages"][0]["id"], question);
    assert_eq!(read["messages"][0]["from"], "a1-00000000000000ab");
    for id in [
        "m1",
        "m1-00000000000000ac",
        "m1-00000000000000AB",
        "m01-00000000000000ab",
    ] {
        assert!(
            p.send(B, id, STRINGS.get("payload.wrong"))
                .unwrap_err()
                .contains(STRINGS.get("errors.noSubstitution"))
        );
    }
    assert_eq!(p.post(B, question)["id"], "m2-00000000000000ab");
    assert_eq!(p.take(A)["messages"][0]["answers"], question);

    // Switching off closes the tabs but does not restart the counters.
    p.sweep(Setting::Off, "same");
    p.sweep(Setting::All, "same");
    for t in [A, B] {
        p.d.open(key(t), t.into(), p.now);
        p.d.link(t, Claude, p.now).unwrap();
    }
    assert_eq!(p.list(A)["agents"][0]["to"], "a4-00000000000000ab");
    assert_eq!(
        p.post(A, "a4-00000000000000ab")["id"],
        "m3-00000000000000ab"
    );
}

#[test]
fn page_omits_only_the_bodies_the_client_already_has() {
    let mut p = Pair::new(Claude, Codex);
    p.send(A, "a2", STRINGS.get("payload.olderMessage"))
        .unwrap();
    p.take(B);
    p.send(A, "a2", STRINGS.get("payload.alreadyVisibleMessage"))
        .unwrap();
    let cached = p.d.page();
    assert_eq!(cached[0]["state"], "unread");

    p.take(B);
    p.send(B, "a1", STRINGS.get("payload.newMessage")).unwrap();
    // The client can remember a message that has since left the history.
    p.d.messages.remove(0);
    let full = p.d.page();
    assert_eq!(full.len(), 2);
    assert_eq!(full[0]["id"], 3);
    assert_eq!(full[1]["id"], 2);
    assert_eq!(full[1]["state"], "read");

    let known = [1, 2, 2, 99].into_iter().collect();
    let mut compact = serde_json::to_value(p.d.snapshot(&known)).unwrap();
    let mut expected = full.clone();
    expected[1].as_object_mut().unwrap().remove("text");
    assert_eq!(compact, Value::Array(expected));

    for row in compact.as_array_mut().unwrap() {
        if row.get("text").is_none() {
            let cached = cached.iter().find(|item| item["id"] == row["id"]).unwrap();
            row["text"] = cached["text"].clone();
        }
    }
    assert_eq!(compact, Value::Array(full));
}

#[test]
fn a_folder_from_the_terminal_is_one_short_line() {
    let mut p = Pair::new(Claude, Claude);
    p.d.folder(
        &key(B),
        format!("/a\n\u{1b}b{}", STRINGS.get("unicode.cat").repeat(2000)),
    );
    let v = p.list(A);
    let folder = v["agents"][0]["folder"].as_str().unwrap();
    assert!(folder.starts_with(STRINGS.get("place.normalizedFolderPrefix")));
    assert_eq!(folder.chars().count(), 1000);
}

fn tabs_for_list(count: u32) -> Pair {
    let mut p = Pair::new(Claude, Claude);
    let mut layout = places("same");
    for id in 3..=count {
        let key = Key { id, generation: 1 };
        let token = format!("tab{id}");
        p.d.open(key, token.clone(), p.now);
        p.d.link(&token, Claude, p.now).unwrap();
        p.d.folder(&key, STRINGS.get("place.japaneseFolder").repeat(12));
        layout.insert(
            id,
            Place {
                tab: token,
                ..layout[&2].clone()
            },
        );
    }
    p.d.sweep(Setting::Group, layout, p.now);
    p
}

#[test]
fn list_waits_for_missing_places_before_suggesting_a_group_move() {
    for setting in [Setting::Group, Setting::All] {
        let mut p = Pair::new(Claude, Claude);
        let mut layout = places("same");
        layout.remove(&2);
        p.d.sweep(setting, layout, p.now);
        for result in [p.list(A), p.list_after(A, 1)] {
            assert_eq!(result["agents"], json!([]));
            let note = result["note"].as_str().unwrap();
            assert!(
                note.contains("list_tab_agents") && !note.contains(STRINGS.get("errors.group"))
            );
        }
    }
    let mut p = tabs_for_list(3);
    p.d.sweep(Setting::Group, places("different"), p.now);
    assert!(
        p.list(A)["note"]
            .as_str()
            .unwrap()
            .contains("list_tab_agents")
    );
    p.d.close(
        &Key {
            id: 3,
            generation: 1,
        },
        p.now,
    );
    assert!(
        p.list(A)["note"]
            .as_str()
            .unwrap()
            .contains(STRINGS.get("notes.sameGroup"))
    );
}

#[test]
fn list_budget_keeps_the_partial_result_and_its_directions_within_11_kib() {
    let mut p = tabs_for_list(100);
    let result = p.list(A);
    assert!(result.to_string().len() <= 11 * 1024);
    let agents = result["agents"].as_array().unwrap();
    assert!((1..99).contains(&agents.len()));
    assert_eq!(result["next"], agents.last().unwrap()["to"]);
    let note = result["note"].as_str().unwrap().to_lowercase();
    assert!(
        note.contains(STRINGS.get("notes.after"))
            && (note.contains(STRINGS.get("notes.partial"))
                || note.contains(STRINGS.get("notes.more")))
    );
}

#[test]
fn list_budget_recommends_one_more_pass_when_some_places_are_missing() {
    for setting in [Setting::Group, Setting::All] {
        let mut p = tabs_for_list(100);
        p.d.ids = Desk::new(u64::MAX).ids;
        let saved = p.d.places.clone();
        let mut layout = saved.clone();
        layout.remove(&2);
        p.d.sweep(setting, layout, p.now);
        let first = p.list(A);
        let last = p.list_after(A, 99);
        let empty = p.list_after(A, 100);
        for page in [&first, &last, &empty] {
            let text = page.to_string();
            assert!(text.len() <= 11 * 1024);
            assert!(!text.contains(STRINGS.get("place.secondTab")));
            let note = page["note"].as_str().unwrap();
            for hint in [
                "list_tab_agents",
                STRINGS.get("notes.once"),
                STRINGS.get("notes.withoutAfter"),
                STRINGS.get("notes.doNotRetry"),
                STRINGS.get("notes.incomplete"),
                STRINGS.get("notes.nameOrFolder"),
            ] {
                assert!(note.contains(hint), "{note}");
            }
        }
        let agents = first["agents"].as_array().unwrap();
        assert_eq!(agents[0]["to"], p.d.ids.address(3));
        assert_eq!(first["next"], agents.last().unwrap()["to"]);
        assert!(
            first["note"]
                .as_str()
                .unwrap()
                .contains(STRINGS.get("notes.afterLastPage"))
        );
        assert_eq!(last["agents"][0]["to"], p.d.ids.address(100));
        assert_eq!(empty["agents"], json!([]));
        assert!(empty.to_string().len() <= LIST_FRAME);
        assert_eq!(last["note"], empty["note"]);
        assert!(
            last["note"]
                .as_str()
                .unwrap()
                .contains(STRINGS.get("notes.nameOrFolder"))
        );
        assert!(last.get("next").is_none() && empty.get("next").is_none());

        // A tab without an agent is not a missing recipient.
        p.d.open(
            Key {
                id: 101,
                generation: 1,
            },
            "shell".into(),
            p.now,
        );
        p.d.sweep(setting, saved, p.now);
        let restored = p.list(A);
        assert_eq!(restored["agents"][0]["to"], p.d.ids.address(2));
        assert!(
            !restored["note"]
                .as_str()
                .unwrap()
                .contains(STRINGS.get("notes.incomplete"))
        );
        assert!(p.list_after(A, 99).get("note").is_none());
    }
}

#[test]
fn list_budget_orders_visible_addresses_numerically_from_the_first_page() {
    let mut p = tabs_for_list(10);
    let mut layout = p.d.places.clone();
    layout.remove(&3);
    layout.get_mut(&4).unwrap().group_id = 2;
    p.d.sweep(Setting::Group, layout, p.now);
    // The newest address now belongs to the lowest numbered peer.
    p.d.prompt(&key(B), p.now);
    p.d.link(B, Codex, p.now).unwrap();
    let result = p.list(A);
    let addresses: Vec<_> = result["agents"]
        .as_array()
        .unwrap()
        .iter()
        .map(|agent| agent["to"].as_str().unwrap())
        .collect();
    assert_eq!(addresses, ["a5", "a6", "a7", "a8", "a9", "a10", "a11"]);
    assert!(result.get("next").is_none());
}

#[test]
fn list_budget_shortens_only_the_displayed_tab_and_group() {
    let mut p = Pair::new(Claude, Claude);
    let mut layout = places("same");
    let tab = format!(
        "{}\n{}{}",
        STRINGS.get("label.before"),
        STRINGS.get("unicode.cat").repeat(200),
        STRINGS.get("label.tail")
    );
    let group = format!(
        "{}{}\u{1}{}",
        STRINGS.get("label.left"),
        STRINGS.get("unicode.crab").repeat(200),
        STRINGS.get("label.right")
    );
    let place = layout.get_mut(&2).unwrap();
    place.tab = tab.clone();
    place.group = group.clone();
    p.d.sweep(Setting::All, layout, p.now);
    let folder = STRINGS.get("unicode.cat").repeat(1000);
    p.d.folder(&key(B), folder.clone());
    let result = p.list(A);
    let peer = &result["agents"][0];
    assert_eq!(
        peer["tab"],
        format!(
            "{} {}{}{}{}",
            STRINGS.get("label.before"),
            STRINGS.get("unicode.cat").repeat(58),
            STRINGS.get("unicode.ellipsis"),
            STRINGS.get("unicode.cat").repeat(59),
            STRINGS.get("label.tail")
        )
    );
    assert_eq!(
        peer["group"],
        format!(
            "{}{}{}{} {}",
            STRINGS.get("label.left"),
            STRINGS.get("unicode.crab").repeat(59),
            STRINGS.get("unicode.ellipsis"),
            STRINGS.get("unicode.crab").repeat(58),
            STRINGS.get("label.right")
        )
    );
    assert_eq!(peer["folder"], folder);
    assert_eq!(p.d.places[&2].group, group);
    p.post(A, "a2");
    assert_eq!(p.d.page()[0]["to"]["name"], tab);
}

#[test]
fn list_budget_follows_every_page_without_splitting_or_skipping_agents() {
    let mut p = tabs_for_list(12);
    p.d.ids = Desk::new(u64::MAX).ids;
    for missing in [false, true] {
        let frame = list_frame(
            usize::MAX,
            usize::MAX,
            &json!(p.d.ids.address(u64::MAX)),
            missing,
        );
        assert!(frame.to_string().len() <= LIST_FRAME);
    }
    let mut layout = p.d.places.clone();
    let folder = STRINGS.get("unicode.crab").repeat(999) + "\"";
    for (&id, place) in &mut layout {
        place.tab = "\"\\".repeat(64);
        place.group = STRINGS.get("unicode.catWithControl").repeat(64);
        p.d.folder(&Key { id, generation: 1 }, folder.clone());
    }
    p.d.sweep(Setting::Group, layout, p.now);
    let mut result = p.list(A);
    let mut last = 1;
    loop {
        assert!(result.to_string().len() <= 11 * 1024);
        let agents = result["agents"].as_array().unwrap();
        assert!(!agents.is_empty());
        for agent in agents {
            last += 1;
            assert_eq!(agent["to"], format!("a{last}-ffffffffffffffff"));
            assert_eq!(agent["folder"], folder);
            assert_eq!(agent["tab"], "\"\\".repeat(64));
            assert_eq!(
                agent["group"],
                STRINGS.get("unicode.catWithSpace").repeat(64)
            );
        }
        if last == 12 {
            assert!(result.get("next").is_none());
            assert!(result.get("note").is_none());
            break;
        }
        assert_eq!(result["next"], format!("a{last}-ffffffffffffffff"));
        let note = result["note"].as_str().unwrap();
        assert!(note.contains("11") && note.contains(&(12 - last).to_string()));
        result = p.list_after(A, last);
    }
}

#[test]
fn list_budget_after_uses_the_current_group_and_accepts_an_ended_address() {
    let mut p = tabs_for_list(5);
    p.d.prompt(&key(B), p.now);
    p.d.link(B, Codex, p.now).unwrap(); // a2 ended, a6 now occupies its tab.
    let mut layout = p.d.places.clone();
    layout.get_mut(&4).unwrap().group_id = 2;
    p.d.sweep(Setting::Group, layout.clone(), p.now);
    let result = p.list_after(A, 2);
    let agents = result["agents"].as_array().unwrap();
    assert_eq!(agents.len(), 3);
    assert_eq!(agents[0]["to"], "a3");
    assert_eq!(agents[1]["to"], "a5");
    assert_eq!(agents[2]["to"], "a6");
    assert_eq!(p.list_after(A, 4)["agents"], json!([agents[1], agents[2]]));
    assert!(p.send(A, "a2", STRINGS.get("payload.ended")).is_err());
    assert!(p.send(A, "a4", STRINGS.get("payload.outside")).is_err());

    let end = p.list_after(A, 6);
    assert_eq!(end["agents"], json!([]));
    assert!(end.get("next").is_none());
    let note = end["note"].as_str().unwrap();
    assert!(note.contains(STRINGS.get("notes.withoutAfter")));
    layout.remove(&1);
    p.d.sweep(Setting::Group, layout, p.now);
    assert_eq!(p.list_after(A, u64::MAX)["note"], NO_PLACE);
}

#[test]
fn send_twice_to_an_idle_agent_asks_nobody_for_help() {
    for kind in [Claude, Codex] {
        let mut p = Pair::new(Claude, kind);
        p.state(B, Working);
        p.state(B, Done);
        if kind == Claude {
            p.rest(B, Source::Stop);
        }
        p.advance(60000);
        assert_eq!(p.post(A, "a2")["arrives"], "now");
        let w = p.wake();
        if kind == Codex {
            assert_eq!(p.post(A, "a2")["arrives"], "now");
            assert!(p.d.go(B, w.id, B, p.now).unwrap());
        }
        assert_eq!(p.post(A, "a2")["arrives"], "after_turn");
        assert!(p.calls().is_empty());
        p.advance(30000);
        assert_eq!(p.post(A, "a2")["arrives"], "needs_user");
        p.state(B, Working);
        assert_eq!(p.post(A, "a2")["arrives"], "after_turn");
        let all = p.take(B)["messages"].as_array().unwrap().len();
        assert_eq!(all, if kind == Codex { 5 } else { 4 });
    }
}

#[test]
fn send_only_to_another_live_agent() {
    let mut p = Pair::new(Claude, Claude);
    assert!(p.send(A, "a1", "x").is_err());
    assert!(p.send(A, "a3", "x").is_err());
    assert!(p.send(A, "a02", "x").is_err());
    p.post(A, "a2");
    assert!(p.send(B, "m1", "x").is_err());
    p.take(B);
    assert!(p.send(A, "m1", "x").is_err());
    assert!(p.send(B, "m01", "x").is_err());
    p.d.prompt(&key(B), p.now);
    assert!(
        p.list(A)["note"]
            .as_str()
            .unwrap()
            .contains(STRINGS.get("notes.noOtherAgent"))
    );
    p.d.call(B, claude(None, None), Tool::List, p.now).unwrap();
    assert_eq!(p.list(A)["agents"][0]["to"], "a3");
    assert!(p.send(B, "m1", "x").is_err());
    assert!(p.send(A, "a2", "x").is_err());
    p.post(A, "a3");
}

#[test]
fn send_text_counts_characters_and_keeps_lines() {
    let mut p = Pair::new(Codex, Claude);
    assert!(p.send(A, "a2", STRINGS.get("unicode.whitespace")).is_err());
    let text = STRINGS.get("unicode.crab").repeat(4000);
    let error = p
        .send(A, "a2", &format!("{text}{}", STRINGS.get("unicode.cat")))
        .unwrap_err();
    assert!(error.contains(STRINGS.get("errors.file")));
    p.send(
        A,
        "a2",
        &format!("{}{text}\n", STRINGS.get("unicode.ideographicSpace")),
    )
    .unwrap();
    p.send(A, "a2", STRINGS.get("unicode.unnormalizedMessage"))
        .unwrap();
    let v = p.take(B);
    assert_eq!(v["messages"][0]["text"], text);
    assert_eq!(
        v["messages"][1]["text"],
        STRINGS.get("unicode.normalizedMessage")
    );
}

#[test]
fn send_inbox_includes_unsettled_reads() {
    let mut p = Pair::new(Claude, Codex);
    for _ in 0..2 {
        p.d.enter(&key(A));
        for _ in 0..10 {
            p.post(A, "a2");
        }
    }
    p.d.enter(&key(A));
    assert!(
        p.send(A, "a2", "x")
            .unwrap_err()
            .contains(STRINGS.get("errors.full"))
    );
    let (r, v) = p.read(B);
    assert_eq!(v["messages"].as_array().unwrap().len(), 20);
    assert!(
        p.send(A, "a2", "x")
            .unwrap_err()
            .contains(STRINGS.get("errors.full"))
    );
    p.d.settle(r);
    p.post(A, "a2");
}

#[test]
fn reply_to_a_full_inbox_keeps_the_same_id_and_free_answer() {
    let mut p = Pair::new(Claude, Claude);
    p.post(A, "a2");
    p.take(B);
    p.post(B, "a1");
    let (read, _) = p.read(A);
    for _ in 1..INBOX {
        p.d.enter(&key(B));
        p.post(B, "a1");
    }
    let error = p.send(B, "m1", STRINGS.get("payload.answer")).unwrap_err();
    assert!(
        error.contains(STRINGS.get("errors.full"))
            && !error.contains(STRINGS.get("place.productName"))
    );
    p.d.undo(read, p.now);
    p.state(A, Working);
    let error = p.send(B, "m1", STRINGS.get("payload.answer")).unwrap_err();
    assert!(
        error.contains(STRINGS.get("errors.full"))
            && !error.contains(STRINGS.get("place.productName"))
    );

    p.state(A, Idle);
    let mut layout = places("same");
    layout.get_mut(&1).unwrap().tab = STRINGS.get("place.renamedTab").into();
    p.d.sweep(Setting::All, layout, p.now);
    let error = p.send(B, "m1", STRINGS.get("payload.answer")).unwrap_err();
    assert!(
        error.contains(STRINGS.get("errors.full")) && error.contains(STRINGS.get("errors.sameId"))
    );
    assert!(
        error.contains(STRINGS.get("errors.replyNotSent"))
            && error.contains(STRINGS.get("guidance.readRenamed"))
    );
    assert!(!p.d.messages[0].answered);
    assert_eq!(p.d.tabs[&key(B)].sent, 1);
    assert_eq!(
        p.send(B, "a1", STRINGS.get("payload.new")).unwrap_err(),
        STRINGS.get("errors.fullInbox")
    );
    assert_eq!(p.d.tabs[&key(B)].sent, 1);
    p.take(A);
    p.post(B, "m1");
    assert_eq!(p.d.tabs[&key(B)].sent, 1);
    assert_eq!(p.take(A)["messages"][0]["answers"], "m1");
}

#[test]
fn full_inbox_uses_each_messages_call_history() {
    let mut p = Pair::new(Claude, Codex);
    for _ in 1..INBOX {
        p.d.enter(&key(A));
        p.post(A, "a2");
    }
    p.state(B, Done);
    for all_called in [false, true] {
        let w = p.wake();
        assert!(p.d.go(B, w.id, B, p.now).unwrap());
        p.d.woken(B, w.id, true, p.now).unwrap();
        p.state(B, Working);
        p.state(B, Done);
        p.advance(30_000);
        if !all_called {
            p.post(A, "a2");
        }
        assert_eq!(p.list(A)["agents"][0]["arrives"], "now");
        let error = p.send(A, "a2", STRINGS.get("payload.extra")).unwrap_err();
        assert!(error.contains(STRINGS.get("errors.full")));
        assert_eq!(
            error.contains(STRINGS.get("guidance.readSecond")),
            all_called
        );
    }
    assert!(p.calls().is_empty());
}

#[test]
fn send_budget_follows_enter_and_only_the_first_answer_is_free() {
    let mut p = Pair::new(Claude, Claude);
    p.post(B, "a1");
    p.take(A);
    p.post(A, "m1");
    p.post(A, "m1");
    p.take(B);
    p.post(B, "m2");
    p.take(A);
    p.post(A, "m4");
    for _ in 0..8 {
        p.post(A, "a2");
    }
    assert!(
        p.send(A, "a2", "x")
            .unwrap_err()
            .contains(STRINGS.get("errors.enter"))
    );
    let id = p.post(B, "a1")["id"].as_str().unwrap().to_owned();
    p.take(A);
    p.post(A, &id);
    assert!(p.send(A, &id, "x").is_err());
    p.d.prompt(&key(A), p.now);
    p.d.link(A, Claude, p.now).unwrap();
    assert!(p.send(A, "a2", "x").is_err());
    p.d.enter(&key(A));
    p.post(A, "a2");
}

#[test]
fn send_automatic_answers_stop() {
    let mut p = Pair::new(Codex, Claude);
    let mut id = p.post(A, "a2")["id"].as_str().unwrap().to_owned();
    for turn in 0..19 {
        let t = if turn % 2 == 0 { B } else { A };
        assert_eq!(p.take(t)["messages"][0]["id"], id);
        id = p.post(t, &id)["id"].as_str().unwrap().to_owned();
    }
    assert_eq!(p.take(A)["messages"][0]["id"], id);
    assert!(
        p.send(A, &id, STRINGS.get("payload.again"))
            .unwrap_err()
            .contains(STRINGS.get("errors.enter"))
    );
}

#[test]
fn send_crossing_questions_and_answers() {
    for (a, b) in [
        (Claude, Claude),
        (Codex, Codex),
        (Claude, Codex),
        (Codex, Claude),
    ] {
        let mut p = Pair::new(a, b);
        p.post(A, "a2");
        p.post(B, "a1");
        let (x, left) = p.read(A);
        let (y, right) = p.read(B);
        assert_eq!(left["messages"][0]["id"], "m2");
        assert_eq!(right["messages"][0]["id"], "m1");
        p.d.settle(y);
        p.d.settle(x);
        p.post(A, "m2");
        p.post(B, "m1");
        assert_eq!(p.take(A)["messages"][0]["answers"], "m1");
        assert_eq!(p.take(B)["messages"][0]["answers"], "m2");
    }
}

#[test]
fn read_in_order_once_up_to_the_character_limit() {
    let mut p = Pair::new(Claude, Claude);
    for _ in 0..3 {
        p.send(A, "a2", &STRINGS.get("unicode.cat").repeat(4000))
            .unwrap();
    }
    p.post(A, "a2");
    p.post(A, "a2");
    let (r, v) = p.read(B);
    assert_eq!(v["messages"].as_array().unwrap().len(), 3);
    assert_eq!(v["messages"][2]["id"], "m3");
    assert_eq!(v["more"], 2);
    assert!(
        v["note"]
            .as_str()
            .unwrap()
            .contains(STRINGS.get("notes.againInThisTurn"))
    );
    let (s, v) = p.read(B);
    assert_eq!(v["messages"][0]["id"], "m4");
    assert_eq!(v["more"], 0);
    assert_eq!(p.take(B)["messages"], json!([]));
    p.d.settle(s);
    p.d.undo(r, p.now);
    let v = p.take(B);
    assert_eq!(v["messages"][0]["id"], "m1");
    assert_eq!(v["more"], 0);
    p.d.undo(s, p.now);
    assert_eq!(p.take(B)["messages"], json!([]));
}

fn check_read_budget(v: &Value) {
    let bytes = v.to_string().len();
    assert!(bytes <= 44 * 1024, "{bytes} bytes");
    let chars: usize = v["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["text"].as_str().unwrap().chars().count())
        .sum();
    assert!(chars <= 12_000);
    let new = v["sent_more"].as_u64().unwrap_or(0) > 0;
    let again = v["more"] != 0 || new;
    let note = v["note"].as_str().unwrap();
    assert_eq!(note.contains(STRINGS.get("notes.againInThisTurn")), again);
    if again {
        assert!(note.contains("wait_seconds") && note.contains('0'));
    }
    let omitted = v["sent_omitted"].as_u64().unwrap_or(0) > 0;
    assert_eq!(v.get("sent_next").is_some(), omitted && !new);
    if omitted {
        assert!(note.contains("sent_omitted") && note.contains(STRINGS.get("notes.unread")));
        assert!(
            note.contains(STRINGS.get("notes.repeated"))
                && note.contains(STRINGS.get("notes.firstNotices"))
                && note.contains("sent_more")
        );
        assert!(note.contains("sent_from"));
        assert_eq!(note.contains("sent_next"), !new);
    }
}

#[test]
fn read_budget_reserves_room_for_the_longest_note_and_counts() {
    let ids = Desk::new(u64::MAX).ids;
    for more in [0, usize::MAX] {
        for new in [0, usize::MAX] {
            for omitted in [0, usize::MAX] {
                let next = (new == 0 && omitted > 0).then(|| ids.message(u64::MAX));
                for from in [0, u64::MAX] {
                    for dropped in [false, true] {
                        let frame = read_frame(more, new, omitted, from, next.clone(), dropped);
                        assert!(frame.to_string().len() <= 1024);
                        assert_eq!(
                            frame["note"]
                                .as_str()
                                .unwrap()
                                .contains(STRINGS.get("notes.earlierReminders")),
                            from > 0
                        );
                        assert_eq!(frame.get("failures_dropped").is_some(), dropped);
                    }
                }
            }
        }
    }
    let label = STRINGS.get("unicode.crab").repeat(128);
    assert_eq!(tool_label(&label), label);
    let long = format!(
        "{}{}",
        STRINGS.get("unicode.crab").repeat(65),
        STRINGS.get("unicode.cat").repeat(64)
    );
    assert_eq!(
        tool_label(&long),
        format!(
            "{}{}{}",
            STRINGS.get("unicode.crab").repeat(60),
            STRINGS.get("unicode.ellipsis"),
            STRINGS.get("unicode.cat").repeat(60)
        )
    );
}

#[test]
fn read_budget_counts_json_escapes_and_commas_at_the_byte_limit() {
    for extra in [0, 1] {
        let mut p = Pair::with_desk(Claude, Claude, Desk::new(u64::MAX));
        let to = "a2-ffffffffffffffff";
        for _ in 0..2 {
            p.send(A, to, &STRINGS.get("unicode.crab").repeat(4000))
                .unwrap();
        }
        let (id, v) = p.read(B);
        p.d.undo(id, p.now);
        let mut third = v["messages"][0].clone();
        third["id"] = json!("m3-ffffffffffffffff");
        third["text"] = json!("");
        // The empty array brackets belong to the frame. Include the next comma.
        let used = v["messages"].to_string().len() - 2 + 1 + third.to_string().len();
        let left = 39_936 - used;
        let text = "\"".repeat(left / 2) + &"x".repeat(left % 2 + extra);
        p.send(A, to, &text).unwrap();
        let v = p.take(B);
        check_read_budget(&v);
        assert_eq!(v["messages"].as_array().unwrap().len(), 3 - extra);
        assert_eq!(v["more"], extra);
    }
}

#[test]
fn read_budget_keeps_whole_messages_in_order_across_undo() {
    let mut p = Pair::new(Claude, Claude);
    let text = STRINGS.get("unicode.crab").repeat(4000);
    for _ in 0..3 {
        p.send(A, "a2", &text).unwrap();
    }
    p.post(A, "a2");
    let (id, v) = p.read(B);
    check_read_budget(&v);
    assert_eq!(v["more"], 2);
    assert_eq!(v["messages"].as_array().unwrap().len(), 2);
    for i in 0..2 {
        assert_eq!(v["messages"][i]["id"], name(i as u64 + 1));
        assert_eq!(v["messages"][i]["text"], text);
    }
    assert_eq!(p.delivery(2), Delivery::Unread);
    assert_eq!(p.delivery(3), Delivery::Unread);
    p.d.undo(id, p.now);
    assert_eq!(p.take(B), v);
    let next = p.take(B);
    check_read_budget(&next);
    assert_eq!(next["more"], 0);
    assert_eq!(next["messages"][0]["id"], "m3");
    assert_eq!(next["messages"][0]["text"], text);
    assert_eq!(next["messages"][1]["id"], "m4");
    assert_eq!(next["messages"][1]["text"], STRINGS.get("payload.hello"));
    assert_eq!(p.take(B)["messages"], json!([]));
}

#[test]
fn read_budget_shortens_only_the_tool_labels() {
    fn shortened(text: &str) {
        assert!(text.contains(STRINGS.get("unicode.ellipsis")) || text.contains("..."));
        assert!(
            text.contains(STRINGS.get("unicode.escapedLabel")) && !text.contains(char::is_control)
        );
        assert!(text.len() < 44 * 1024);
    }
    assert_eq!(
        tool_label(STRINGS.get("unicode.asciiControlLabel")),
        STRINGS.get("unicode.normalizedAsciiLabel")
    );
    let mut p = Pair::new(Claude, Claude);
    let label = STRINGS.get("unicode.repeatedLabel").repeat(10_000);
    let mut layout = places("same");
    for place in layout.values_mut() {
        place.tab = label.clone();
    }
    p.d.sweep(Setting::All, layout, p.now);
    let text = STRINGS.get("unicode.repeatedText").repeat(800);
    let result = p.send(A, "a2", &text).unwrap();
    shortened(result["tell_user"].as_str().unwrap());
    let sent = p.take(A);
    check_read_budget(&sent);
    let status = &sent["sent"][0];
    assert_eq!(status["id"], "m1");
    assert_eq!(status["to"], "a2");
    shortened(status["tab"].as_str().unwrap());
    shortened(status["tell_user"].as_str().unwrap());
    let read = p.take(B);
    check_read_budget(&read);
    let message = &read["messages"][0];
    assert_eq!(message["id"], "m1");
    assert_eq!(message["from"], "a1");
    assert_eq!(message["text"], text);
    shortened(message["tab"].as_str().unwrap());
    let page = p.d.page();
    assert_eq!(page[0]["from"]["name"], label);
    assert_eq!(page[0]["to"]["name"], label);
    assert_eq!(page[0]["text"], text);
    let old = p.d.tabs[&key(B)].links[0].0;
    p.d.link(B, Codex, p.now).unwrap();
    p.d.unlink(old, p.now);
    shortened(
        &p.send(A, "a2", STRINGS.get("payload.duringHandoff"))
            .unwrap_err(),
    );
}

#[test]
fn read_budget_prioritizes_new_notices_and_only_confirms_those_returned() {
    let mut p = Pair::new(Claude, Claude);
    let mut layout = places("same");
    layout.get_mut(&2).unwrap().tab = STRINGS.get("unicode.crabWithControl").repeat(45);
    layout.insert(3, places("different").remove(&2).unwrap());
    p.d.sweep(Setting::All, layout.clone(), p.now);
    p.d.open(
        Key {
            id: 3,
            generation: 1,
        },
        "third".into(),
        p.now,
    );
    p.d.link("third", Claude, p.now).unwrap();
    // m1..m19 are recurring reminders. Only messages to the third tab fail.
    for _ in 0..19 {
        p.d.enter(&key(A));
        p.post(A, "a2");
    }
    assert_eq!(p.take(A)["sent"].as_array().unwrap().len(), 19);
    for _ in 0..400 {
        p.d.enter(&key(A));
        p.post(A, "a3");
        p.d.sweep(Setting::Group, layout.clone(), p.now);
        p.d.sweep(Setting::All, layout.clone(), p.now);
    }
    p.post(A, "a2"); // m420 needs the user and has never been reported.
    let incoming = |p: &mut Pair| {
        for _ in 0..3 {
            p.send(B, "a1", &STRINGS.get("unicode.cat").repeat(4000))
                .unwrap();
        }
    };
    incoming(&mut p);
    let (read, first) = p.read(A);
    check_read_budget(&first);
    assert_eq!(first["messages"].as_array().unwrap().len(), 3);
    assert!(first["sent_more"].as_u64().unwrap() > 0);
    assert!(first["sent_omitted"].as_u64().unwrap() > 0);
    let number = |item: &Value| -> u64 {
        item["id"]
            .as_str()
            .unwrap()
            .strip_prefix('m')
            .unwrap()
            .parse()
            .unwrap()
    };
    let listed: HashSet<_> = first["sent"]
        .as_array()
        .unwrap()
        .iter()
        .map(number)
        .collect();
    for f in &p.d.tabs[&key(A)].agent.as_ref().unwrap().failures {
        assert_eq!(f.told == Told::InRead(read), listed.contains(&f.id));
    }
    for m in &p.d.messages {
        let id = m.letter.id;
        assert_eq!(
            m.told == Told::InRead(read),
            id >= 20 && listed.contains(&id)
        );
    }
    p.d.undo(read, p.now);

    let mut pending: HashSet<u64> = (20..=420).collect();
    for round in 0..8 {
        let v = p.take(A);
        check_read_budget(&v);
        if round == 0 {
            assert_eq!(v, first);
        }
        let before = pending.len();
        let mut omitted = 20 - usize::from(pending.contains(&420));
        let mut previous = 0;
        for item in v["sent"].as_array().unwrap() {
            let id = number(item);
            assert!(id > previous);
            previous = id;
            if !pending.remove(&id) {
                assert!(
                    id < 20 || id == 420,
                    "{}",
                    STRINGS
                        .get("diagnostic.duplicateNotice")
                        .replace("{id}", &id.to_string())
                );
                omitted -= 1;
            }
            if id < 20 || id == 420 {
                assert_eq!(item["arrives"], "needs_user");
            } else {
                assert_eq!(item["state"], "undelivered");
            }
        }
        assert!(pending.len() < before);
        assert_eq!(v["sent_more"].as_u64().unwrap_or(0), pending.len() as u64);
        assert_eq!(v["sent_omitted"].as_u64().unwrap_or(0), omitted as u64);
        if pending.is_empty() {
            break;
        }
    }
    assert!(pending.is_empty());
    incoming(&mut p);
    let last = p.take(A);
    check_read_budget(&last);
    assert!(last["sent_omitted"].as_u64().unwrap() > 0);
    assert_eq!(last["sent_more"].as_u64().unwrap_or(0), 0);
}

#[test]
fn sent_page_points_to_the_first_omitted_reminder_only_after_new_notices_fit() {
    let mut p = tabs_for_list(5);
    let mut layout = p.d.places.clone();
    for place in layout.values_mut() {
        place.tab = STRINGS.get("unicode.cat").repeat(100);
    }
    p.d.sweep(Setting::All, layout, p.now);
    for to in ["a2", "a3", "a4", "a5"] {
        for _ in 0..20 {
            p.d.enter(&key(A));
            p.post(A, to);
        }
        if to == "a2" {
            assert_eq!(p.take(A)["sent"].as_array().unwrap().len(), 20);
        }
    }

    // m1..m20 are reminders. The 60 new notices cannot all fit.
    let first = p.take(A);
    check_read_budget(&first);
    let left = first["sent_more"].as_u64().unwrap();
    assert!(left > 0);
    assert_eq!(first["sent_omitted"], 20);
    assert!(first.get("sent_next").is_none());

    let second = p.take(A);
    check_read_budget(&second);
    assert_eq!(second["sent_more"].as_u64().unwrap_or(0), 0);
    let sent = second["sent"].as_array().unwrap();
    let reminders = sent.len() as u64 - left;
    assert_eq!(sent.last().unwrap()["id"], "m80");
    assert_eq!(second["sent_next"], name(reminders + 1));
    assert_eq!(second["sent_omitted"], 80 - sent.len());
}

fn read_from(p: &mut Pair, from: u64) -> (u64, Value) {
    let from = p.d.ids.message(from);
    let Reply::Read(id, result) = p.call(A, Tool::ReadFrom(&from)).unwrap() else {
        panic!("{}", STRINGS.get("diagnostic.pageMustNeverWait"));
    };
    check_read_budget(&result);
    (id, result)
}

#[test]
fn sent_page_incoming_mail_and_new_notices_can_fill_the_entire_page() {
    let mut p = Pair::new(Claude, Claude);
    let mut layout = places("same");
    layout.get_mut(&2).unwrap().tab = STRINGS.get("place.longTabCharacter").repeat(100);
    p.d.sweep(Setting::All, layout, p.now);
    for _ in 0..10 {
        p.post(A, "a2");
    }
    p.take(A);
    p.d.enter(&key(A));
    for _ in 0..8 {
        p.post(A, "a2");
    }
    for _ in 0..4 {
        p.send(B, "a1", &STRINGS.get("unicode.cat").repeat(4000))
            .unwrap();
    }
    // Only m10 is a reminder at this cursor. The eight new notices fit first.
    let (id, page) = read_from(&mut p, 10);
    assert_eq!(page["more"], 1);
    assert_eq!(page["sent"].as_array().unwrap().len(), 8);
    assert_eq!(page["sent"][0]["id"], "m11");
    assert_eq!(page["sent_omitted"], 1);
    assert_eq!(page["sent_next"], "m10");
    p.d.undo(id, p.now);
    let (id, retry) = read_from(&mut p, 10);
    assert_eq!(retry, page);
    p.d.settle(id);
    let (id, next) = read_from(&mut p, 10);
    assert_eq!(next["messages"][0]["id"], "m22");
    assert_eq!(next["sent"][0]["id"], "m10");
    assert_eq!(next["sent"].as_array().unwrap().len(), 9);
    assert!(next.get("sent_next").is_none());
    p.d.settle(id);
}

#[test]
fn sent_page_delivers_earlier_first_notices_without_consuming_a_wait() {
    let mut p = tabs_for_list(3);
    p.post(A, "a2");
    p.post(A, "a3");
    let wait = p.wait(A);
    p.d.close(
        &Key {
            id: 3,
            generation: 1,
        },
        p.now,
    );
    let (id, page) = read_from(&mut p, 3);
    assert_eq!(page["sent"][0]["arrives"], "needs_user");
    assert_eq!(page["sent"][1]["state"], "undelivered");
    assert_eq!(p.poll(A, wait), Reply::Wait(wait));
    p.d.settle(id);
    let (id, next) = read_from(&mut p, 3);
    assert_eq!(next["sent"], json!([]));
    let note = next["note"].as_str().unwrap();
    assert!(
        note.contains(STRINGS.get("notes.omittedReminders"))
            && note.contains(STRINGS.get("notes.doesNotMean"))
    );
    p.d.settle(id);
    p.post(B, "a1");
    let Reply::Read(id, result) = p.poll(A, wait) else {
        panic!()
    };
    assert_eq!(result["messages"][0]["id"], "m3");
    p.d.settle(id);
}

#[test]
fn sent_page_skips_a_newly_read_id_and_other_sending_sessions() {
    let mut p = tabs_for_list(3);
    for to in ["a3", "a2", "a3"] {
        p.post(A, to);
    }
    p.take(A);
    assert_eq!(p.take(B)["messages"][0]["id"], "m2");
    p.d.use_session(A, "different", None, p.now).unwrap();
    p.post(A, "a3");
    for (session, expected) in [("different", "m4"), (A, "m3")] {
        p.d.use_session(A, session, None, p.now).unwrap();
        let (id, page) = read_from(&mut p, 2);
        assert_eq!(page["sent"].as_array().unwrap().len(), 1);
        assert_eq!(page["sent"][0]["id"], expected);
        p.d.settle(id);
    }
}

#[test]
fn read_budget_a_pending_needs_user_receipt_cannot_hide_a_later_failure() {
    for got in [true, false] {
        let mut p = Pair::new(Claude, Claude);
        p.post(A, "a2");
        let (id, v) = p.read(A);
        assert_eq!(v["sent"][0]["arrives"], "needs_user");
        p.d.close(&key(B), p.now);
        if got {
            p.d.settle(id);
        } else {
            p.d.undo(id, p.now);
        }
        assert_eq!(p.take(A)["sent"][0]["state"], "undelivered");
        assert_eq!(p.take(A)["sent"], json!([]));
    }
}

#[test]
fn read_wait_beats_both_wakes_and_can_be_cancelled() {
    for kind in [Codex, Claude] {
        let mut p = Pair::new(Claude, kind);
        let first = p.wait(B);
        let second = p.wait(B);
        p.state(B, Done);
        if kind == Claude {
            p.rest(B, Source::Stop);
        }
        assert_eq!(p.post(A, "a2")["arrives"], "now");
        assert!(p.calls().is_empty());
        let Reply::Read(id, v) = p.poll(B, second) else {
            panic!()
        };
        assert_eq!(v["messages"][0]["id"], "m1");
        p.d.settle(id);
        assert_eq!(p.poll(B, first), Reply::Wait(first));
        p.d.cancel(first, p.now);
        p.post(A, "a2");
        p.wake();
    }
}

fn waiting_at_done(kind: Kind) -> (Pair, u64) {
    let mut p = Pair::new(Claude, kind);
    p.state(B, Working);
    let wait = p.wait(B);
    p.state(B, Done);
    if kind == Claude {
        p.rest(B, Source::Stop);
    }
    (p, wait)
}

fn check_read_deadline(kind: Kind) {
    for elapsed in [99_999, 100_000, 100_001, 100_499] {
        let (mut p, wait) = waiting_at_done(kind);
        p.advance(elapsed);
        p.post(A, "a2");
        // The pipe can still return this message on its next poll.
        assert!(
            p.calls().is_empty(),
            "{}",
            STRINGS
                .get("diagnostic.deadline")
                .replace("{kind}", &format!("{kind:?}"))
                .replace("{elapsed}", &elapsed.to_string())
        );
        let Reply::Read(id, v) = p.poll(B, wait) else {
            panic!()
        };
        assert_eq!(v["messages"][0]["id"], "m1");
        p.d.settle(id);
        assert_eq!(p.delivery(0), Delivery::Read);
        assert!(p.calls().is_empty());
    }
}

#[test]
fn read_wait_deadline_keeps_the_claude_hook_quiet() {
    check_read_deadline(Claude);
}

#[test]
fn read_wait_deadline_keeps_codex_from_starting_a_lookup() {
    check_read_deadline(Codex);
}

fn expect_one_call(p: &mut Pair, kind: Kind) {
    let wake = p.wake();
    if kind == Codex {
        assert!(p.d.go(B, wake.id, B, p.now).unwrap());
    }
    assert_eq!(p.d.messages[0].called.unwrap().attempt, wake.id);
    assert!(p.calls().is_empty());
}

#[test]
fn read_wait_deadline_cancel_or_undo_keeps_the_same_opportunity() {
    for kind in [Claude, Codex] {
        for cancel in [true, false] {
            let (mut p, wait) = waiting_at_done(kind);
            p.advance(100_001);
            p.post(A, "a2");
            assert!(p.calls().is_empty());
            if cancel {
                p.d.cancel(wait, p.now);
            } else {
                let Reply::Read(id, v) = p.poll(B, wait) else {
                    panic!()
                };
                assert_eq!(v["messages"][0]["id"], "m1");
                assert!(p.calls().is_empty());
                p.d.undo(id, p.now);
            }
            assert_eq!(p.delivery(0), Delivery::Unread);
            expect_one_call(&mut p, kind);
        }
    }
}

#[test]
fn read_wait_deadline_an_empty_poll_and_another_tabs_wait_do_not_block_a_call() {
    for kind in [Claude, Codex] {
        let (mut p, wait) = waiting_at_done(kind);
        p.advance(100_000);
        let Reply::Read(id, v) = p.poll(B, wait) else {
            panic!()
        };
        assert_eq!(v["messages"], json!([]));
        p.d.settle(id);
        let other = p.wait(A);
        p.post(A, "a2");
        expect_one_call(&mut p, kind);
        assert_eq!(p.poll(A, other), Reply::Wait(other));
    }
}

#[test]
fn interrupted_read_ends_outstanding_waits_but_keeps_an_unsettled_reply() {
    for kind in [Claude, Codex] {
        for stop in [Idle, Error, Unknown] {
            let mut p = Pair::new(Claude, kind);
            let wait = p.wait(B);
            for state in [Unknown, Working, Blocked, Done, Working] {
                p.state(B, state);
                assert_eq!(p.poll(B, wait), Reply::Wait(wait));
            }
            let second = p.wait(B);
            p.post(A, "a2");
            let (read, _) = p.read(B);
            p.state(B, stop);
            for id in [wait, second] {
                assert_eq!(p.d.poll(B, id, p.now).unwrap_err(), ENDED);
            }
            assert_eq!(p.post(A, "a2")["arrives"], "needs_user");
            assert!(p.calls().is_empty());
            assert_eq!(p.delivery(0), Delivery::Read);
            p.d.undo(read, p.now);
            assert_eq!(p.delivery(0), Delivery::Unread);
        }
    }
    let mut p = Pair::new(Claude, Claude);
    let startup = p.rest(B, Source::Startup);
    let wait = p.wait(B);
    p.state(B, Idle);
    assert!(p.d.poll(B, wait, p.now).is_err());
    let next = p.wait(B);
    p.state(B, Idle);
    assert_eq!(p.poll(B, next), Reply::Wait(next));
    p.d.cancel(next, p.now);
    p.post(A, "a2");
    assert_eq!(p.wake().target, Target::Hook(startup));
}

#[test]
fn read_wait_timeout_and_wrong_owner() {
    let mut p = Pair::new(Claude, Claude);
    assert!(p.call(B, Tool::Read { wait_seconds: 101 }).is_err());
    let id = p.wait(B);
    assert!(p.d.poll(A, id, p.now).is_err());
    p.advance(99999);
    assert_eq!(p.poll(B, id), Reply::Wait(id));
    p.advance(1);
    p.sweep(Setting::All, "same");
    assert_eq!(p.list(A)["agents"][0]["arrives"], "needs_user");
    let Reply::Read(_, v) = p.poll(B, id) else {
        panic!()
    };
    assert_eq!(v["messages"], json!([]));
    assert!(p.d.poll(B, id, p.now).is_err());
}

#[test]
fn read_wait_needs_user_then_undelivered_once_each() {
    let mut p = Pair::new(Claude, Claude);
    p.state(B, Done);
    p.post(A, "a2");
    let w = p.wait(A);
    p.advance(14999);
    assert_eq!(p.poll(A, w), Reply::Wait(w));
    p.advance(1);
    let Reply::Read(r, v) = p.poll(A, w) else {
        panic!()
    };
    assert_eq!(v["sent"][0]["arrives"], "needs_user");
    assert!(
        v["sent"][0]["tell_user"]
            .as_str()
            .unwrap()
            .contains(STRINGS.get("place.secondTab"))
    );
    p.d.undo(r, p.now);
    let Reply::Read(r, _) = p.call(A, Tool::Read { wait_seconds: 1 }).unwrap() else {
        panic!()
    };
    p.d.settle(r);
    let w = p.wait(A);
    p.d.prompt(&key(B), p.now);
    let Reply::Read(r, v) = p.poll(A, w) else {
        panic!()
    };
    assert_eq!(v["sent"][0]["state"], "undelivered");
    assert_eq!(p.take(A)["sent"], json!([]));
    p.d.undo(r, p.now);
    let (r, v) = p.read(A);
    assert_eq!(v["sent"][0]["id"], "m1");
    p.d.settle(r);
    p.d.undo(r, p.now);
    assert_eq!(p.take(A)["sent"], json!([]));
    p.wait(A);
}

#[test]
fn read_wait_needs_ten_continuous_seconds() {
    let mut p = Pair::new(Claude, Claude);
    p.post(A, "a2");
    let w = p.wait(A);
    p.advance(9000);
    p.state(B, Working);
    p.advance(10000);
    p.state(B, Error);
    p.advance(9999);
    assert_eq!(p.poll(A, w), Reply::Wait(w));
    p.advance(1);
    assert!(matches!(p.poll(A, w), Reply::Read(..)));
}

#[test]
fn read_undone_starts_the_ten_seconds_again() {
    let mut p = Pair::new(Claude, Claude);
    p.post(A, "a2");
    p.advance(9000);
    let (r, _) = p.read(B);
    p.d.undo(r, p.now);
    let w = p.wait(A);
    p.advance(9999);
    assert_eq!(p.poll(A, w), Reply::Wait(w));
    p.advance(1);
    assert!(matches!(p.poll(A, w), Reply::Read(..)));
}

#[test]
fn read_replaced_session_ends_wait_and_keeps_sent_private() {
    for kind in [Claude, Codex] {
        let mut p = Pair::new(kind, Claude);
        p.post(A, "a2");
        let w = p.wait(A);
        match kind {
            Claude => p.d.use_session(A, "clear", None, p.now).unwrap(),
            Codex => {
                let caller = Caller::Codex {
                    thread: "new",
                    started: p.now,
                    link: None,
                    user_turn: false,
                };
                p.d.call(A, caller, Tool::List, p.now).unwrap();
            }
        }
        assert!(p.d.poll(A, w, p.now).is_err());
        assert_eq!(p.take(A)["sent"], json!([]));
        p.d.close(&key(B), p.now);
        assert_eq!(p.take(A)["sent"], json!([]));
    }
}

#[test]
fn claude_tool_use_rejects_an_old_call_before_it_changes_links_or_reads() {
    let mut p = Pair::new(Claude, Claude);
    let old = p.d.tabs[&key(B)].links[0].0;
    p.d.use_session(B, B, Some("old"), p.now).unwrap();
    let late = || claude(Some(old), Some("old"));
    p.d.prompt(&key(B), p.now);
    assert!(p.d.call(B, late(), Tool::List, p.now).is_err());
    assert_eq!(p.list(A)["agents"], json!([]));
    let current = p.d.link(B, Claude, p.now).unwrap();
    p.d.use_session(B, "new", Some("current"), p.now).unwrap();
    let wait = p.wait(B);
    let read = Tool::Read { wait_seconds: 100 };
    assert!(p.d.call(B, late(), read, p.now).is_err());
    assert_eq!(p.poll(B, wait), Reply::Wait(wait));
    assert_eq!(p.d.tabs[&key(B)].link(Claude), Some(current));
    p.post(A, "a3");
    let Reply::Read(id, v) = p.poll(B, wait) else {
        panic!()
    };
    assert_eq!(v["messages"][0]["id"], "m1");
    p.d.settle(id);
    assert_ne!(p.list(A)["agents"][0]["arrives"], "now");
}

#[test]
fn claude_tool_use_is_local_to_the_tab_and_reused_ids_can_be_ambiguous() {
    let mut p = Pair::new(Claude, Claude);
    let call = || claude(None, Some("shared"));
    p.d.use_session(A, A, Some("shared"), p.now).unwrap();
    p.d.use_session(B, B, Some("shared"), p.now).unwrap();
    p.d.use_session(B, "new", None, p.now).unwrap();
    assert!(p.d.call(B, call(), Tool::List, p.now).is_err());
    assert!(p.d.call(A, call(), Tool::List, p.now).is_ok());
    p.d.use_session(B, "new", Some("shared"), p.now).unwrap();
    p.d.use_session(B, "third", None, p.now).unwrap();
    assert!(p.d.call(B, call(), Tool::List, p.now).is_ok());
    p.d.close(&key(A), p.now);
    p.d.open(key(A), A.into(), p.now);
    assert!(p.d.call(A, call(), Tool::List, p.now).is_ok());
}

#[test]
fn claude_tool_use_keeps_the_last_64_distinct_ids() {
    let mut p = Pair::new(Claude, Claude);
    for i in 0..64 {
        p.d.use_session(B, B, Some(&i.to_string()), p.now).unwrap();
    }
    p.d.use_session(B, B, Some("63"), p.now).unwrap();
    p.d.use_session(B, "new", None, p.now).unwrap();
    let allowed = |p: &mut Pair, id| p.d.call(B, claude(None, id), Tool::List, p.now).is_ok();
    assert!(!allowed(&mut p, Some("0")));
    assert!(!allowed(&mut p, Some("63")));
    p.d.use_session(B, "new", Some("64"), p.now).unwrap();
    assert!(allowed(&mut p, Some("0")));
    assert!(!allowed(&mut p, Some("1")));
    assert!(allowed(&mut p, Some("64")));
    assert!(allowed(&mut p, Some("unseen")));
    assert!(allowed(&mut p, None));
}

#[test]
fn read_answers_stay_with_the_asking_session_even_on_undo() {
    for kind in [Claude, Codex] {
        let mut p = Pair::new(kind, Claude);
        p.post(A, "a2");
        p.take(B);
        p.post(B, "m1");
        let (r, _) = p.read(A);
        p.post(B, "m1");
        p.post(B, "a1");
        match kind {
            Claude => {
                p.d.rest(A, "other", Source::Clear, p.now).unwrap();
            }
            Codex => {
                let caller = Caller::Codex {
                    thread: "other",
                    started: p.now,
                    link: None,
                    user_turn: false,
                };
                p.d.call(A, caller, Tool::List, p.now).unwrap();
            }
        }
        assert_eq!(p.delivery(2), Delivery::Undelivered);
        assert!(p.send(B, "m1", "x").unwrap_err().contains("a1"));
        p.d.undo(r, p.now);
        assert_eq!(p.delivery(1), Delivery::Undelivered);
        let v = p.take(A);
        assert_eq!(v["messages"].as_array().unwrap().len(), 1);
        assert_eq!(v["messages"][0]["id"], "m4");
    }
}

#[test]
fn read_unknown_asking_session_does_not_bind_the_answer() {
    let mut p = Pair::new(Claude, Claude);
    p.d.prompt(&key(A), p.now);
    p.d.call(A, claude(None, None), Tool::List, p.now).unwrap();
    p.post(A, "a2");
    p.take(B);
    p.d.use_session(A, "new", None, p.now).unwrap();
    p.post(B, "m1");
    assert_eq!(p.take(A)["messages"][0]["id"], "m2");
}

#[test]
fn read_history_protects_pending_messages() {
    let mut p = Pair::new(Claude, Codex);
    p.post(A, "a2");
    let (r, _) = p.read(B);
    p.post(A, "a2");
    for _ in 0..205 {
        p.d.enter(&key(B));
        p.post(B, "a1");
        p.take(A);
    }
    let ids = |p: &Pair| p.d.messages.iter().map(|m| m.letter.id).collect::<Vec<_>>();
    assert_eq!(ids(&p).len(), 202);
    assert_eq!(ids(&p)[..3], [1, 2, 8]);
    p.d.settle(r);
    assert!(p.d.take_changed());
    assert_eq!(ids(&p).len(), 201);
    assert_eq!(ids(&p)[0], 2);
    p.take(B);
    assert_eq!(p.d.page().len(), 200);
}

#[test]
fn expired_reply_id_warns_against_substituting_an_address() {
    let mut p = Pair::new(Claude, Claude);
    p.post(A, "a2");
    p.take(B);
    for _ in 0..200 {
        p.d.enter(&key(A));
        p.post(A, "a2");
        p.take(B);
    }
    let error = p.send(B, "m1", STRINGS.get("payload.late")).unwrap_err();
    assert!(error.contains(STRINGS.get("errors.address")));
    assert!(
        error.contains(STRINGS.get("errors.doNot"))
            && error.contains(STRINGS.get("errors.newMessage"))
    );
    assert!(
        error.contains(STRINGS.get("errors.messageId"))
            && error.contains(STRINGS.get("errors.user"))
    );
    p.post(B, "a1");
}

#[test]
fn reply_errors_keep_the_original_recipient_and_the_free_answer() {
    let gone = STRINGS.get("errors.gone");
    let out_of_range = STRINGS.get("errors.outOfRange");
    let changed = STRINGS.get("errors.changed");
    for reason in [gone, out_of_range, changed] {
        let mut p = Pair::new(Claude, Claude);
        p.post(A, "a2");
        p.take(B);
        match reason {
            r if r == gone => p.d.prompt(&key(A), p.now),
            r if r == out_of_range => p.sweep(Setting::Group, "different"),
            _ => p.d.use_session(A, "other", None, p.now).unwrap(),
        }
        let error = p.send(B, "m1", STRINGS.get("payload.answer")).unwrap_err();
        assert!(error.contains(reason), "{error}");
        assert!(
            error.contains(STRINGS.get("errors.doNotForward"))
                && error.contains(STRINGS.get("errors.tellUser"))
        );
        assert_eq!(p.d.tabs[&key(B)].sent, 0);
        assert!(!p.d.messages[0].answered);
        if reason == gone {
            assert!(
                p.send(B, "a1", STRINGS.get("payload.new"))
                    .unwrap_err()
                    .contains(STRINGS.get("errors.intended"))
            );
            continue;
        }
        assert!(error.contains(STRINGS.get("errors.sameId")));
        if reason == changed {
            assert!(error.contains("a1"));
            p.d.use_session(A, A, None, p.now).unwrap();
        } else {
            p.sweep(Setting::Group, "same");
        }
        assert_eq!(p.post(B, "m1")["id"], "m2");
        assert_eq!(p.d.tabs[&key(B)].sent, 0);
        assert_eq!(p.take(A)["messages"][0]["answers"], "m1");
    }
}

// Fill the page without adding any newer receipts for B.
fn fill_history_from_b(p: &mut Pair) {
    for _ in 0..HISTORY {
        p.d.enter(&key(B));
        p.post(B, "a1");
        p.take(A);
    }
    p.d.enter(&key(B));
}

#[test]
fn trimmed_failure_ends_the_senders_wait_without_starting_a_turn() {
    let mut p = Pair::new(Claude, Claude);
    p.post(A, "a2");
    fill_history_from_b(&mut p);
    p.state(A, Done);
    let hook = p.rest(A, Source::Stop);
    let wait = p.wait(A);
    p.d.close(&key(B), p.now);
    let page = p.d.page();
    assert_eq!(page.len(), HISTORY);
    assert_eq!(page.last().unwrap()["id"], 2);
    let Reply::Read(id, v) = p.poll(A, wait) else {
        panic!("{}", STRINGS.get("diagnostic.senderStillWaiting"))
    };
    assert_eq!(v["sent"][0]["id"], "m1");
    assert_eq!(v["sent"][0]["state"], "undelivered");
    assert_eq!(p.take(A)["sent"], json!([]));
    p.d.undo(id, p.now);
    assert!(p.calls().is_empty());
    assert_eq!(p.take(A)["sent"], v["sent"]);
    assert_eq!(p.take(A)["sent"], json!([]));
    assert!(p.d.resting(hook));
    assert_eq!(p.d.page(), page);
}

#[test]
fn trimmed_failures_keep_send_order_and_respect_the_current_range() {
    let mut p = Pair::new(Claude, Claude);
    p.post(A, "a2");
    let (read, _) = p.read(B);
    p.post(A, "a2");
    fill_history_from_b(&mut p);
    let last = p.post(A, "a2");
    // m2 leaves the page before m1. The last message stays on it.
    let mut moved = places("different");
    moved.get_mut(&key(B).id).unwrap().tab = STRINGS.get("payload.private").into();
    p.d.sweep(Setting::Group, moved.clone(), p.now);
    p.d.undo(read, p.now);
    let (id, v) = p.read(A);
    let sent = v["sent"].as_array().unwrap();
    assert_eq!(sent.len(), 3);
    for (item, expected) in sent
        .iter()
        .zip([json!("m1"), json!("m2"), last["id"].clone()])
    {
        let mut notice = sent[2].clone();
        notice["id"] = expected;
        assert_eq!(*item, notice);
        assert_eq!(item["tab"], STRINGS.get("place.secondTab"));
        assert!(!item.to_string().contains(STRINGS.get("payload.private")));
    }
    p.d.undo(id, p.now);
    p.d.sweep(Setting::All, moved, p.now);
    let v = p.take(A);
    assert_eq!(v["sent"][0]["tab"], STRINGS.get("payload.private"));
    assert!(
        v["sent"][0]["tell_user"]
            .as_str()
            .unwrap()
            .contains(STRINGS.get("payload.private"))
    );
    assert_eq!(p.take(A)["sent"], json!([]));
}

#[test]
fn trimmed_failures_settle_and_undo_by_read_even_in_another_session() {
    let mut p = Pair::new(Claude, Claude);
    p.post(A, "a2");
    p.d.use_session(A, "other", None, p.now).unwrap();
    p.post(A, "a2");
    fill_history_from_b(&mut p);
    p.d.close(&key(B), p.now);
    let (second, v) = p.read(A);
    assert_eq!(v["sent"].as_array().unwrap().len(), 1);
    assert_eq!(v["sent"][0]["id"], "m2");
    p.d.use_session(A, A, None, p.now).unwrap();
    let (first, v) = p.read(A);
    assert_eq!(v["sent"][0]["id"], "m1");
    p.d.settle(second);
    p.d.use_session(A, "other", None, p.now).unwrap();
    p.d.undo(first, p.now);
    assert_eq!(p.take(A)["sent"], json!([]));
    p.d.use_session(A, A, None, p.now).unwrap();
    assert_eq!(p.take(A)["sent"], v["sent"]);
    assert_eq!(p.take(A)["sent"], json!([]));
}

#[test]
fn trimmed_failure_confirmed_before_leaving_the_page_is_not_reported_again() {
    let mut p = Pair::new(Claude, Claude);
    p.post(A, "a2");
    p.sweep(Setting::Group, "different");
    assert_eq!(p.take(A)["sent"][0]["state"], "undelivered");
    p.sweep(Setting::Group, "same");
    fill_history_from_b(&mut p);
    assert_eq!(p.d.page().last().unwrap()["id"], 2);
    assert_eq!(p.take(A)["sent"], json!([]));
}

#[test]
fn trimmed_failure_after_sender_replacement_cannot_reach_the_same_session() {
    let mut p = Pair::new(Claude, Claude);
    p.post(A, "a2");
    fill_history_from_b(&mut p);
    p.d.prompt(&key(A), p.now);
    p.d.link(A, Claude, p.now).unwrap();
    p.d.use_session(A, A, None, p.now).unwrap();
    assert_eq!(p.list(B)["agents"][0]["to"], "a3");
    assert_eq!(p.delivery(0), Delivery::Unread);
    p.d.close(&key(B), p.now);
    assert_eq!(p.d.page().last().unwrap()["id"], 2);
    assert_eq!(p.take(A)["sent"], json!([]));
}

#[test]
fn trimmed_failures_do_not_follow_the_tab_to_a_new_address() {
    for off in [false, true] {
        let mut p = Pair::new(Claude, Claude);
        p.post(A, "a2");
        fill_history_from_b(&mut p);
        p.d.close(&key(B), p.now);
        let (id, v) = p.read(A);
        assert_eq!(v["sent"][0]["id"], "m1");
        if off {
            p.sweep(Setting::Off, "same");
            p.sweep(Setting::All, "same");
            p.d.open(key(A), A.into(), p.now);
        } else {
            p.d.prompt(&key(A), p.now);
        }
        p.d.link(A, Claude, p.now).unwrap();
        p.d.use_session(A, A, None, p.now).unwrap();
        p.d.undo(id, p.now);
        assert_eq!(p.take(A)["sent"], json!([]));
    }
}

fn lose_messages(p: &mut Pair, count: usize) {
    for _ in 0..count {
        p.d.enter(&key(A));
        p.post(A, "a2");
        p.sweep(Setting::Group, "different");
        p.sweep(Setting::Group, "same");
    }
}

#[test]
fn trimmed_failures_share_one_limit_across_sessions_excluding_unconfirmed_reads() {
    for settle_others_first in [false, true] {
        let mut p = Pair::new(Claude, Claude);
        p.post(A, "a2");
        p.d.use_session(A, "other", None, p.now).unwrap();
        lose_messages(&mut p, HISTORY);
        p.d.use_session(A, A, None, p.now).unwrap();
        let (id, v) = p.read(A);
        assert_eq!(v["sent"][0]["id"], "m1");
        p.d.use_session(A, "other", None, p.now).unwrap();
        lose_messages(&mut p, HISTORY + 1);
        // m1 is still in flight. The extra failure must already have displaced m2.
        if !settle_others_first {
            p.d.undo(id, p.now);
        }
        // Restoring m1 drops another notice from the other conversation.
        let mut next = if settle_others_first { 3 } else { 4 };
        let mut warning = true;
        loop {
            let v = p.take(A);
            assert_eq!(v["failures_dropped"].as_bool().unwrap_or(false), warning);
            warning = false;
            let sent = v["sent"].as_array().unwrap();
            if sent.is_empty() {
                break;
            }
            for item in sent {
                assert_eq!(item["id"], name(next));
                next += 1;
            }
        }
        assert_eq!(next, 3 + 2 * HISTORY as u64);
        if settle_others_first {
            p.d.undo(id, p.now);
        }
        p.d.use_session(A, A, None, p.now).unwrap();
        assert_eq!(p.take(A), v);
    }
}

#[test]
fn trimmed_failures_the_warning_follows_delivery_and_survives_more_losses() {
    let mut p = Pair::new(Claude, Claude);
    lose_messages(&mut p, 2 * HISTORY + 1);
    let (read, v) = p.read(A);
    assert_eq!(v["sent"][0]["id"], "m2");
    assert_eq!(v["failures_dropped"], true);
    let note = v["note"].as_str().unwrap();
    assert!(
        note.contains(STRINGS.get("errors.cannotRecover"))
            && note.contains(STRINGS.get("errors.user"))
            && note.contains(STRINGS.get("errors.resend"))
    );
    p.d.undo(read, p.now);
    assert_eq!(p.take(A), v);
    assert!(p.take(A).get("failures_dropped").is_none());

    // Another overflow while a warning is in flight needs its own warning.
    lose_messages(&mut p, 2 * HISTORY + 2);
    let (read, v) = p.read(A);
    assert_eq!(v["failures_dropped"], true);
    lose_messages(&mut p, 2 * HISTORY + 1);
    p.d.settle(read);
    assert_eq!(p.take(A)["failures_dropped"], true);
    assert!(p.take(A).get("failures_dropped").is_none());
}

#[test]
fn trimmed_failures_warn_only_on_the_page_with_the_lowest_retained_id() {
    let mut p = Pair::new(Claude, Claude);
    for _ in 0..12 {
        p.d.enter(&key(A));
        p.post(A, "a2");
    }
    let (early, _) = p.read(B);
    p.post(A, "a2");
    let (late, _) = p.read(B);
    lose_messages(&mut p, 2 * HISTORY);
    // m13 leaves the history last, displacing m14, but sorts before m15.
    p.sweep(Setting::Group, "different");
    p.d.undo(late, p.now);
    let failures = &p.d.tabs[&key(A)].agent.as_ref().unwrap().failures;
    assert!(failures.iter().any(|f| f.id == 13 && f.dropped));

    // The twelve earlier notices and incoming text leave no room for m13.
    let mut layout = places("same");
    layout.get_mut(&2).unwrap().tab = STRINGS.get("place.longTabCharacter").repeat(128);
    p.d.sweep(Setting::All, layout, p.now);
    p.d.undo(early, p.now);
    for _ in 0..3 {
        p.send(B, "a1", &STRINGS.get("unicode.cat").repeat(4000))
            .unwrap();
    }
    let (id, first) = p.read(A);
    assert!(first["sent_more"].as_u64().unwrap() > 0);
    assert!(first.get("failures_dropped").is_none());
    let next = p.take(A);
    assert!(
        next["sent"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["id"] == "m13")
    );
    assert_eq!(next["failures_dropped"], true);
    p.d.settle(id);
}

#[test]
fn trimmed_failures_wake_only_the_sending_session_and_do_not_share_warnings() {
    let mut p = Pair::new(Claude, Claude);
    p.post(A, "a2");
    let (incoming, _) = p.read(B);
    p.d.use_session(A, "other", None, p.now).unwrap();
    lose_messages(&mut p, 2 * HISTORY);
    p.d.use_session(A, A, None, p.now).unwrap();
    let wait = p.wait(A);
    p.sweep(Setting::Group, "different");
    p.d.undo(incoming, p.now);
    let Reply::Read(id, v) = p.poll(A, wait) else {
        panic!()
    };
    assert_eq!(v["sent"][0]["id"], "m1");
    assert!(v.get("failures_dropped").is_none());
    p.d.settle(id);
    p.d.use_session(A, "other", None, p.now).unwrap();
    let v = p.take(A);
    assert_eq!(v["sent"][0]["id"], "m3");
    assert_eq!(v["failures_dropped"], true);
}

#[test]
fn trimmed_failures_keep_the_current_session_even_with_more_sessions_than_slots() {
    let mut p = Pair::new(Claude, Claude);
    for session in 0..=HISTORY {
        p.d.use_session(A, &session.to_string(), None, p.now)
            .unwrap();
        lose_messages(&mut p, 1);
    }
    p.d.use_session(A, "0", None, p.now).unwrap();
    lose_messages(&mut p, HISTORY);
    let v = p.take(A);
    assert_eq!(v["sent"][0]["id"], "m1");
    assert!(v.get("failures_dropped").is_none());
    p.d.use_session(A, "1", None, p.now).unwrap();
    assert_eq!(p.take(A)["sent"], json!([]));
    p.d.use_session(A, "2", None, p.now).unwrap();
    assert_eq!(p.take(A)["sent"][0]["id"], "m3");
}

#[test]
fn recent_reply_survives_leaving_the_page_on_receipt() {
    let mut p = Pair::new(Claude, Claude);
    p.post(A, "a2");
    fill_history_from_b(&mut p);
    let (id, _) = p.read(B);
    p.d.undo(id, p.now);
    assert!(p.send(B, "m1", STRINGS.get("payload.notRead")).is_err());
    assert_eq!(p.take(B)["messages"][0]["id"], "m1");
    let page = p.d.page();
    assert_eq!(page.len(), HISTORY);
    assert_eq!(page.last().unwrap()["id"], 2);
    assert!(p.send(A, "m1", STRINGS.get("payload.notMine")).is_err());
    for invalid in ["m01", "m+1", "m", "m18446744073709551616"] {
        assert!(
            p.send(B, invalid, STRINGS.get("errors.invalidId")).is_err(),
            "{invalid}"
        );
    }
    p.sweep(Setting::Group, "different");
    assert!(p.send(B, "m1", STRINGS.get("errors.outOfRange")).is_err());
    p.sweep(Setting::Group, "same");
    p.post(B, "m1");
    assert_eq!(p.d.tabs[&key(B)].sent, 0);
    p.post(B, "m1");
    assert_eq!(p.d.tabs[&key(B)].sent, 1);
    assert_eq!(p.take(A)["messages"][0]["answers"], "m1");
}

#[test]
fn recent_reply_cannot_pass_to_an_agent_that_started_before_the_read_was_confirmed() {
    let mut p = Pair::new(Claude, Claude);
    p.post(A, "a2");
    fill_history_from_b(&mut p);
    let (id, v) = p.read(B);
    assert_eq!(v["messages"][0]["id"], "m1");
    p.d.prompt(&key(B), p.now);
    p.d.link(B, Claude, p.now).unwrap();
    assert_eq!(p.list(A)["agents"][0]["to"], "a3");
    p.d.settle(id);
    assert_eq!(p.d.page().last().unwrap()["id"], 2);
    assert!(p.send(B, "m1", STRINGS.get("payload.newAgent")).is_err());
}

#[test]
fn recent_reply_keeps_the_cost_of_earlier_answers() {
    let mut p = Pair::new(Claude, Claude);
    p.post(A, "a2");
    p.post(A, "a2");
    let (id, _) = p.read(B);
    p.post(B, "m1");
    p.d.settle(id);
    p.post(B, "m2");
    assert_eq!(p.d.tabs[&key(B)].sent, 0);
    p.take(A);
    p.post(A, "m3");
    assert_eq!(p.take(B)["messages"][0]["answers"], "m3");
    p.post(A, "a2");
    let (id, _) = p.read(B);
    p.post(B, "m6");
    p.d.undo(id, p.now);
    assert!(
        p.send(B, "m6", STRINGS.get("payload.beforeRereading"))
            .is_err()
    );
    assert_eq!(p.take(B)["messages"][0]["id"], "m6");
    fill_history_from_b(&mut p);
    // m5 was itself a reply. Undoing the read of m6 left its answer in place.
    for (i, id) in ["m1", "m2", "m5", "m6"].into_iter().enumerate() {
        p.post(B, id);
        assert_eq!(p.d.tabs[&key(B)].sent, i + 1);
    }
}

#[test]
fn recent_reply_counts_messages_in_receipt_order_including_batches() {
    let mut p = Pair::new(Claude, Claude);
    p.post(A, "a2");
    let (first, _) = p.read(B);
    for _ in 1..INBOX {
        p.d.enter(&key(A));
        p.post(A, "a2");
    }
    assert_eq!(p.take(B)["messages"].as_array().unwrap().len(), INBOX - 1);
    p.d.settle(first);
    fill_history_from_b(&mut p);
    // The new message is still on the page. Its receipt displaces m2 since m1 settled later.
    p.post(A, "a2");
    let (id, _) = p.read(B);
    p.d.undo(id, p.now);
    p.post(B, "m2");
    p.take(B);
    assert!(
        p.send(B, "m2", STRINGS.get("errors.tooOld"))
            .unwrap_err()
            .contains(STRINGS.get("errors.address"))
    );
    p.post(B, "m1");
    p.post(B, "m3");
}

#[test]
fn recent_reply_stays_with_the_recipient_address_and_asking_conversation() {
    for off in [false, true] {
        let mut p = Pair::new(Claude, Claude);
        p.post(A, "a2");
        p.take(B);
        fill_history_from_b(&mut p);
        p.d.use_session(A, "other", None, p.now).unwrap();
        assert!(
            p.send(B, "m1", STRINGS.get("errors.wrongConversation"))
                .unwrap_err()
                .contains("a1")
        );
        p.d.use_session(A, A, None, p.now).unwrap();
        p.post(B, "m1");
        assert_eq!(p.d.tabs[&key(B)].sent, 0);
        if off {
            p.sweep(Setting::Off, "same");
            p.sweep(Setting::All, "same");
            for t in [A, B] {
                p.d.open(key(t), t.into(), p.now);
                p.d.link(t, Claude, p.now).unwrap();
            }
        } else {
            p.d.prompt(&key(B), p.now);
            p.d.link(B, Claude, p.now).unwrap();
        }
        assert!(p.send(B, "m1", STRINGS.get("payload.newAgent")).is_err());
    }
}

#[test]
fn sweep_group_ids_and_moves() {
    let mut p = Pair::new(Claude, Claude);
    p.sweep(Setting::Group, "different");
    assert!(
        p.list(A)["note"]
            .as_str()
            .unwrap()
            .contains(STRINGS.get("errors.group"))
    );
    assert!(p.send(A, "a2", STRINGS.get("payload.hi")).is_err());
    p.sweep(Setting::All, "different");
    p.post(A, "a2");
    p.sweep(Setting::Group, "different");
    assert_eq!(p.delivery(0), Delivery::Undelivered);
    p.sweep(Setting::Group, "same");
    p.post(A, "a2");
    p.sweep(Setting::Group, "different");
    p.sweep(Setting::All, "different");
    assert_eq!(p.delivery(1), Delivery::Undelivered);
    assert_eq!(p.take(B)["messages"], json!([]));

    p.sweep(Setting::Group, "same");
    p.post(A, "a2");
    let mut places = places("same");
    places.get_mut(&key(A).id).unwrap().group_id = 2;
    p.d.sweep(Setting::Group, places, p.now);
    assert_eq!(p.delivery(2), Delivery::Undelivered);
}

#[test]
fn sweep_without_a_place_keeps_the_tab_and_messages_of_a_closed_sender() {
    let mut p = Pair::new(Claude, Claude);
    p.sweep(Setting::Group, "same");
    p.post(A, "a2");
    p.d.close(&key(A), p.now);
    p.d.sweep(Setting::Group, BTreeMap::new(), p.now);
    assert!(p.d.valid(B));
    p.sweep(Setting::Group, "same");
    assert_eq!(p.take(B)["messages"][0]["id"], "m1");
}

#[test]
fn last_group_of_a_missing_recipient_limits_reads_and_calls() {
    for (before, last) in [
        ("different", "different"),
        ("same", "different"),
        ("different", "same"),
        ("same", "same"),
    ] {
        let mut p = Pair::new(Claude, Claude);
        p.sweep(Setting::All, before);
        p.post(A, "a2");
        p.sweep(Setting::All, last);
        let mut visible = places(last);
        visible.remove(&key(B).id);
        p.d.sweep(Setting::Group, visible, p.now);
        p.state(B, Done);
        let hook = p.rest(B, Source::Stop);
        if last == "same" {
            assert_eq!(p.wake().target, Target::Hook(hook));
            assert_eq!(p.take(B)["messages"][0]["id"], "m1");
        } else {
            assert!(p.calls().is_empty());
            assert_eq!(p.take(B)["messages"], json!([]));
            assert_eq!(p.delivery(0), Delivery::Undelivered);
        }
    }
}

#[test]
fn last_group_includes_a_move_during_a_read_that_is_undone() {
    let mut p = Pair::new(Claude, Claude);
    p.post(A, "a2");
    let (read, _) = p.read(B);
    p.sweep(Setting::All, "different");
    p.d.sweep(Setting::Group, BTreeMap::new(), p.now);
    assert_eq!(p.delivery(0), Delivery::Read);
    p.d.undo(read, p.now);
    assert_eq!(p.delivery(0), Delivery::Undelivered);
    assert_eq!(p.take(B)["messages"], json!([]));
}

#[test]
fn sweep_keeps_settled_history_and_reports_later_failures_once() {
    let mut p = Pair::new(Claude, Claude);
    p.post(A, "a2");
    p.take(B);
    let settled = p.d.page().remove(0);
    p.post(A, "a2");
    let (read, _) = p.read(B);
    p.post(A, "a2");

    p.sweep(Setting::Group, "different");
    assert_eq!(p.delivery(1), Delivery::Read);
    assert_eq!(p.delivery(2), Delivery::Undelivered);
    // The recipient's last group still matters if its place disappears before rollback.
    let mut visible = places("different");
    visible.remove(&key(B).id);
    p.d.sweep(Setting::Group, visible, p.now);
    p.d.undo(read, p.now);
    assert_eq!(p.delivery(1), Delivery::Undelivered);
    p.d.close(&key(B), p.now);

    let result = p.take(A);
    let sent = result["sent"].as_array().unwrap();
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[0]["id"], "m2");
    assert_eq!(sent[1]["id"], "m3");
    assert!(sent.iter().all(|item| item["state"] == "undelivered"));
    p.sweep(Setting::All, "same");
    assert_eq!(p.take(A)["sent"], json!([]));
    assert_eq!(p.d.page()[2], settled);
}

#[test]
fn sweep_to_the_group_ends_messages_of_a_sender_that_was_closed_before() {
    let mut p = Pair::new(Claude, Claude);
    p.sweep(Setting::All, "different");
    p.post(A, "a2");
    p.d.close(&key(A), p.now);
    let mut places = places("different");
    places.remove(&key(A).id);
    p.d.sweep(Setting::All, places.clone(), p.now);
    assert_eq!(p.delivery(0), Delivery::Unread);
    p.d.sweep(Setting::Group, places, p.now);
    assert_eq!(p.delivery(0), Delivery::Undelivered);
}

#[test]
fn sweep_to_a_new_group_after_the_sender_moved_and_closed() {
    let mut p = Pair::new(Claude, Claude);
    p.post(A, "a2");
    let mut places = places("same");
    places.get_mut(&key(A).id).unwrap().group_id = 2;
    p.d.sweep(Setting::All, places.clone(), p.now);
    p.d.close(&key(A), p.now);
    places.remove(&key(A).id);
    p.d.sweep(Setting::All, places.clone(), p.now);
    assert_eq!(p.delivery(0), Delivery::Unread);

    let recipient = places.get_mut(&key(B).id).unwrap();
    recipient.group_id = recipient.group_id.max(p.d.retained_ids().group) + 1;
    assert_eq!(recipient.group_id, 3);
    p.d.sweep(Setting::Group, places, p.now);
    assert_eq!(p.delivery(0), Delivery::Undelivered);
    assert_eq!(p.take(B)["messages"], json!([]));
}

#[test]
fn retained_ids_include_both_parties_in_every_delivery_state() {
    for (sender, recipient, address) in [(A, B, "a2"), (B, A, "a1")] {
        for state in [Delivery::Unread, Delivery::Read, Delivery::Undelivered] {
            let mut p = Pair::new(Claude, Claude);
            p.post(sender, address);
            let mut places = places("same");
            places.get_mut(&key(B).id).unwrap().group_id = 3;
            p.d.sweep(Setting::All, places.clone(), p.now);
            places.remove(&key(B).id);
            p.d.sweep(Setting::All, places, p.now);

            let expected = RetainedIds { tab: 2, group: 3 };
            match state {
                Delivery::Read => {
                    let (id, _) = p.read(recipient);
                    assert_eq!(p.delivery(0), Delivery::Read);
                    assert_eq!(p.d.retained_ids(), expected);
                    p.d.settle(id);
                }
                Delivery::Undelivered => p.d.close(&key(recipient), p.now),
                Delivery::Unread => (),
            }
            assert_eq!(p.delivery(0), state);
            assert_eq!(p.d.retained_ids(), expected);
        }
    }
}

#[test]
fn retained_ids_keep_seen_places_without_any_messages() {
    let mut desk = Desk::default();
    let now = Instant::now();
    assert_eq!(desk.retained_ids(), RetainedIds::default());
    desk.sweep(Setting::All, places("different"), now);
    desk.sweep(Setting::Off, BTreeMap::new(), now);
    assert!(desk.page().is_empty());
    assert_eq!(desk.retained_ids(), RetainedIds { tab: 2, group: 2 });
}

#[test]
fn a_sender_does_not_learn_a_new_name_outside_its_group() {
    let mut p = Pair::new(Claude, Claude);
    p.sweep(Setting::Group, "same");
    p.post(A, "a2");
    let mut moved = places("different");
    moved.get_mut(&key(B).id).unwrap().tab = STRINGS.get("place.newTabName").into();
    p.d.sweep(Setting::Group, moved, p.now);
    let sent = p.take(A)["sent"][0].clone();
    assert_eq!(sent["state"], "undelivered");
    assert_eq!(sent["tab"], STRINGS.get("place.secondTab"));
    assert!(
        !sent["tell_user"]
            .as_str()
            .unwrap()
            .contains(STRINGS.get("place.newTabName"))
    );
}

#[test]
fn read_names_the_tab_of_the_other_agent_as_it_is_called_now() {
    let mut p = Pair::new(Claude, Codex);
    p.post(A, "a2");
    let mut places = places("same");
    places.get_mut(&key(B).id).unwrap().tab = STRINGS.get("place.renamed").into();
    p.d.sweep(Setting::All, places, p.now);
    let sent = p.take(A)["sent"][0].clone();
    assert_eq!(sent["tab"], STRINGS.get("place.renamed"));
    assert!(
        sent["tell_user"]
            .as_str()
            .unwrap()
            .contains(STRINGS.get("place.quotedRename"))
    );
    p.d.prompt(&key(B), p.now);
    let sent = p.take(A)["sent"][0].clone();
    assert!(
        sent["tell_user"]
            .as_str()
            .unwrap()
            .contains(STRINGS.get("place.quotedRename"))
    );
}

#[test]
fn sweep_without_the_place_of_the_caller_shows_and_reaches_nobody() {
    for setting in [Setting::Group, Setting::All] {
        let mut p = Pair::new(Claude, Claude);
        let mut places = places("different");
        places.remove(&key(A).id);
        p.d.sweep(setting, places, p.now);
        let v = p.list(A);
        assert_eq!(v["agents"], json!([]));
        assert_eq!(v["note"], NO_PLACE);
        assert_eq!(
            p.send(A, "a2", STRINGS.get("payload.hi")),
            Err(NO_PLACE.into())
        );
        p.sweep(setting, "same");
        assert_eq!(p.list(A)["agents"][0]["to"], "a2");
    }
}

#[test]
fn sweep_undo_after_the_sender_moved_and_closed() {
    let mut p = Pair::new(Claude, Claude);
    p.post(A, "a2");
    let (r, _) = p.read(B);
    let mut places = places("same");
    places.get_mut(&key(A).id).unwrap().group_id = 2;
    p.d.sweep(Setting::All, places.clone(), p.now);
    places.remove(&key(A).id);
    p.d.sweep(Setting::All, places.clone(), p.now);
    p.d.undo(r, p.now);
    assert_eq!(p.delivery(0), Delivery::Unread);
    p.d.sweep(Setting::Group, places, p.now);
    assert_eq!(p.delivery(0), Delivery::Undelivered);
}

#[test]
fn sweep_undo_after_exit_prompt_or_move() {
    for change in 0..5 {
        let mut p = Pair::new(Claude, Claude);
        p.post(A, "a2");
        let (r, _) = p.read(B);
        match change {
            0 => p.d.close(&key(B), p.now),
            1 => p.d.prompt(&key(B), p.now),
            2 => p.sweep(Setting::Group, "moved"),
            3 => p.sweep(Setting::Off, "same"),
            _ => p.state(B, Shell),
        }
        assert_eq!(p.delivery(0), Delivery::Read);
        p.d.undo(r, p.now);
        assert_eq!(p.delivery(0), Delivery::Undelivered);
    }
}

#[test]
fn sweep_off_ends_waits_hooks_and_tokens_until_reopened() {
    let mut p = Pair::new(Claude, Codex);
    let w = p.wait(A);
    let h = p.rest(A, Source::Stop);
    p.post(A, "a2");
    p.sweep(Setting::Off, "same");
    assert!(!p.d.resting(h));
    assert_eq!(p.d.poll(A, w, p.now).unwrap_err(), "off");
    assert_eq!(p.delivery(0), Delivery::Undelivered);
    p.d.open(key(B), STRINGS.get("payload.tooEarly").into(), p.now);
    p.sweep(Setting::All, "same");
    for token in [A, B, "a1", "wrong", STRINGS.get("payload.tooEarly")] {
        assert!(!p.d.valid(token));
        assert_eq!(p.d.link(token, Claude, p.now).unwrap_err(), "off");
        assert_eq!(
            p.d.call(token, claude(None, None), Tool::List, p.now)
                .unwrap_err(),
            "off"
        );
        assert!(p.d.use_session(token, "test", None, p.now).is_err());
        assert!(p.d.rest(token, "test", Source::Startup, p.now).is_err());
        assert!(p.d.go(token, h, "test", p.now).is_err());
        assert!(p.d.woken(token, h, false, p.now).is_err());
    }
    p.d.open(key(A), "fresh".into(), p.now);
    assert!(p.d.valid("fresh"));
}

#[test]
fn sweep_late_events_cannot_reach_the_next_generation() {
    let mut p = Pair::new(Claude, Claude);
    p.post(A, "a2");
    let old = key(B);
    let mut next = old;
    next.generation += 1;
    p.d.open(next, "new".into(), p.now);
    p.sweep(Setting::All, "same");
    p.d.link("new", Codex, p.now).unwrap();
    p.d.report(&old, Done, p.now);
    p.d.prompt(&old, p.now);
    p.d.close(&old, p.now);
    assert!(!p.d.valid(B));
    assert!(p.d.valid("new"));
    assert_eq!(p.delivery(0), Delivery::Undelivered);
    assert_eq!(p.list(A)["agents"][0]["state"], "unknown");
    assert_eq!(p.list(A)["agents"][0]["to"], "a3");
}

#[test]
fn sweep_between_send_lookup_go_and_result() {
    for setting in [Setting::Group, Setting::Off] {
        for step in 0..=4 {
            let mut p = Pair::new(Claude, Codex);
            p.state(B, Done);
            let mut id = 0;
            for i in 0..=4 {
                if step == i {
                    p.sweep(setting, "moved");
                }
                match i {
                    0 => {
                        let result = p.d.call(
                            A,
                            claude(None, None),
                            Tool::Send {
                                to: "a2",
                                text: "x",
                                time: stamp(),
                                priority: Priority::Normal,
                            },
                            p.now,
                        );
                        assert_eq!(result.is_ok(), step > 0);
                    }
                    1 => {
                        let calls = p.calls();
                        assert_eq!(calls.len(), usize::from(step > 1));
                        if let Some(c) = calls.first() {
                            id = c.id;
                        }
                    }
                    2 => assert_eq!(p.d.go(B, id, "b", p.now).unwrap_or(false), step > 2),
                    3 => {
                        let _ = p.d.woken(B, id, true, p.now);
                    }
                    _ => assert!(p.calls().is_empty()),
                }
            }
            assert!(
                p.d.messages
                    .iter()
                    .all(|m| m.letter.state == Delivery::Undelivered)
            );
        }
    }
}

#[test]
fn claude_hook_precheck_follows_the_final_poll_and_rollback() {
    fn quiet(p: &mut Pair, hook: u64) {
        assert!(!p.d.may_wake_hook(hook, p.now));
        assert!(p.d.calls(p.now, |t| t == Target::Hook(hook)).is_empty());
    }

    let mut p = Pair::new(Claude, Claude);
    p.state(B, Working);
    p.post(B, "a1");
    let hook = p.rest(B, Source::Stop);
    quiet(&mut p, hook); // Only the other tab has mail.
    let wait = p.wait(B);
    p.post(A, "a2");
    quiet(&mut p, hook);
    p.advance(100_001);
    quiet(&mut p, hook);
    let Reply::Read(id, _) = p.poll(B, wait) else {
        panic!()
    };
    quiet(&mut p, hook);
    p.d.undo(id, p.now);
    assert!(p.d.may_wake_hook(hook, p.now));
    p.state(B, Error);
    quiet(&mut p, hook);
    p.state(B, Working);
    assert!(p.d.may_wake_hook(hook, p.now));
    let wake = p.wake();
    assert_eq!(wake.target, Target::Hook(hook));
    quiet(&mut p, hook);
    p.d.unwritten(wake.id, p.now);
    quiet(&mut p, hook);
    let next = p.rest(B, Source::Stop);
    assert!(p.d.may_wake_hook(next, p.now));
    assert_eq!(p.wake().target, Target::Hook(next));
    let last = p.rest(B, Source::Stop);
    quiet(&mut p, last); // Already handed off.
}

#[test]
fn choosing_one_hook_leaves_the_other_hook_and_its_messages_alone() {
    let mut p = Pair::new(Claude, Claude);
    for t in [A, B] {
        p.state(t, Done);
    }
    let first = Target::Hook(p.rest(A, Source::Stop));
    let second = Target::Hook(p.rest(B, Source::Stop));
    p.post(A, "a2");
    p.post(B, "a1");
    let calls = p.d.calls(p.now, |t| t == second);
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].target, second);
    assert!(p.d.calls(p.now, |t| t == second).is_empty());
    assert_eq!(p.wake().target, first);
}

#[test]
fn calls_isolate_hook_cancellation_from_other_hooks_and_codex_checks() {
    let mut p = tabs_for_list(3);
    let third = Key {
        id: 3,
        generation: 1,
    };
    p.d.prompt(&third, p.now);
    let link = p.d.link("tab3", Codex, p.now).unwrap();
    p.post(A, "a4");
    p.d.report(&third, Done, p.now);
    let initial = p.wake();
    assert!(p.d.go("tab3", initial.id, "main", p.now).unwrap());
    p.d.woken("tab3", initial.id, true, p.now).unwrap();
    for state in [Idle, Working, Done] {
        p.d.report(&third, state, p.now);
    }

    p.post(B, "a1");
    p.post(A, "a2");
    p.post(B, "a1");
    p.state(A, Done);
    p.state(B, Done);
    let first = p.rest(A, Source::Stop);
    let second = p.rest(B, Source::Stop);
    let calls = p.calls();
    assert_eq!(
        calls.iter().map(|w| w.target).collect::<Vec<_>>(),
        [
            Target::Hook(first),
            Target::Hook(second),
            Target::Link(link)
        ]
    );
    assert!(!p.d.go("tab3", calls[2].id, "main", p.now).unwrap());
    p.d.unwritten(calls[0].id, p.now);
    let marked =
        p.d.messages
            .iter()
            .map(|m| m.called.map(|c| c.attempt))
            .collect::<Vec<_>>();
    assert_eq!(marked, [Some(initial.id), None, Some(calls[1].id), None]);
    assert!(p.calls().is_empty());
    p.state(A, Working);
    p.state(A, Done);
    let retry = p.rest(A, Source::Stop);
    assert_eq!(p.wake().target, Target::Hook(retry));
}

#[test]
fn claude_only_startup_can_wake_idle_before_work() {
    for source in [Source::Stop, Source::Resume, Source::Clear, Source::Startup] {
        let mut p = Pair::new(Claude, Claude);
        p.state(B, Idle);
        let hook = p.rest(B, source);
        let v = p.post(A, "a2");
        if source == Source::Startup {
            assert_eq!(v["arrives"], "now");
            assert_eq!(p.wake().target, Target::Hook(hook));
            assert!(!p.d.resting(hook));
        } else {
            assert_eq!(v["arrives"], "needs_user");
            assert!(p.calls().is_empty());
            p.state(B, Working);
            assert_eq!(p.wake().target, Target::Hook(hook));
        }
    }
    let mut p = Pair::new(Claude, Claude);
    p.state(B, Working);
    p.state(B, Idle);
    p.rest(B, Source::Startup);
    p.post(A, "a2");
    assert!(p.calls().is_empty());
    p.d.prompt(&key(B), p.now);
    p.state(B, Idle);
    p.rest(B, Source::Startup);
    assert_eq!(p.list(A)["agents"], json!([]));
    p.d.link(B, Claude, p.now).unwrap();
    p.post(A, "a3");
    p.wake();
}

#[test]
fn claude_no_call_on_esc_error_block_or_unknown() {
    for state in [Idle, Error, Blocked, Unknown] {
        let mut p = Pair::new(Claude, Claude);
        p.state(B, Working);
        p.state(B, state);
        p.rest(B, Source::Stop);
        let expected = if state == Blocked {
            "after_turn"
        } else {
            "needs_user"
        };
        assert_eq!(p.post(A, "a2")["arrives"], expected);
        assert!(p.calls().is_empty());
        p.state(B, Working);
        p.wake();
    }
}

#[test]
fn claude_without_its_server_is_not_called() {
    let mut p = Pair::new(Claude, Claude);
    p.state(B, Working);
    p.rest(B, Source::Stop);
    let link = p.d.tabs[&key(B)].links[0].0;
    p.d.unlink(link, p.now);
    p.state(B, Done);
    p.post(A, "a2");
    p.advance(5000);
    assert!(p.calls().is_empty());
    assert_eq!(p.list(A)["agents"][0]["arrives"], "needs_user");
    p.d.link(B, Claude, p.now).unwrap();
    p.wake();
}

#[test]
fn claude_clear_and_resume_do_not_reuse_the_previous_turn() {
    for source in [Source::Clear, Source::Resume] {
        for state in [Working, Done] {
            let mut p = Pair::new(Claude, Claude);
            p.state(B, state);
            let hook = p.d.rest(B, "next", source, p.now).unwrap();
            p.post(A, "a2");
            assert!(p.calls().is_empty());
            p.state(B, Working);
            assert_eq!(p.wake().target, Target::Hook(hook));
        }
    }
}

#[test]
fn a_late_claude_stop_cannot_restore_the_previous_conversation() {
    for source in [Some(Source::Clear), Some(Source::Resume), None] {
        let mut p = Pair::new(Claude, Claude);
        p.state(B, Done);
        let hook = match source {
            Some(source) => Some(p.d.rest(B, "next", source, p.now).unwrap()),
            None => {
                p.d.use_session(B, "next", None, p.now).unwrap();
                None
            }
        };
        p.post(A, "a2");
        let _ = p.d.rest(B, B, Source::Stop, p.now);
        assert_eq!(p.d.tabs[&key(B)].session.as_deref(), Some("next"));
        assert!(p.calls().is_empty());
        p.state(B, Working);
        assert!(p.d.rest(B, B, Source::Stop, p.now).is_err());
        if let Some(hook) = hook {
            assert_eq!(p.wake().target, Target::Hook(hook));
        } else {
            assert!(p.calls().is_empty());
        }
    }
}

#[test]
fn a_stop_from_the_new_session_can_follow_an_early_work_report() {
    for (source, tool_first) in [
        (Source::Clear, false),
        (Source::Clear, true),
        (Source::Resume, false),
    ] {
        let mut p = Pair::new(Claude, Claude);
        p.state(B, Working);
        if tool_first {
            p.d.use_session(B, "next", None, p.now).unwrap();
        }
        let start = p.d.rest(B, "next", source, p.now).unwrap();
        p.post(A, "a2");
        assert!(p.calls().is_empty());
        p.d.gone(start, p.now);
        assert!(p.d.rest(B, B, Source::Stop, p.now).is_err());
        let stop = p.d.rest(B, "next", Source::Stop, p.now).unwrap();
        p.state(B, Done);
        assert_eq!(p.wake().target, Target::Hook(stop));
        assert!(p.calls().is_empty());
    }
}

#[test]
fn a_resume_needs_new_work_even_if_the_session_name_is_the_same() {
    let mut p = Pair::new(Claude, Claude);
    p.state(B, Done);
    let hook = p.rest(B, Source::Resume);
    p.d.gone(hook, p.now);
    p.post(A, "a2");
    assert!(p.d.rest(B, B, Source::Stop, p.now).is_err());
    assert!(p.calls().is_empty());
    p.state(B, Working);
    let current = p.rest(B, Source::Stop);
    assert_eq!(p.wake().target, Target::Hook(current));
}

#[test]
fn claude_done_on_either_side_of_stop() {
    let mut p = Pair::new(Codex, Claude);
    p.state(B, Working);
    assert_eq!(p.post(A, "a2")["arrives"], "after_turn");
    let h = p.rest(B, Source::Stop);
    assert_eq!(p.wake().target, Target::Hook(h));
    p.take(B);
    p.post(B, "m1");
    assert_eq!(p.take(A)["messages"][0]["answers"], "m1");
    p.state(B, Done);
    p.advance(4999);
    p.state(B, Done);
    assert_eq!(p.post(A, "a2")["arrives"], "now");
    assert!(p.calls().is_empty());
    p.advance(1);
    assert_eq!(p.list(A)["agents"][0]["arrives"], "needs_user");
    let h = p.rest(B, Source::Stop);
    assert_eq!(p.wake().target, Target::Hook(h));
}

#[test]
fn claude_replaced_or_refused_stop_cannot_wake() {
    let mut p = Pair::new(Claude, Claude);
    p.state(B, Working);
    let old = p.rest(B, Source::Stop);
    p.d.gone(old, p.now);
    p.post(A, "a2");
    assert!(p.calls().is_empty());
    let first = p.rest(B, Source::Stop);
    let second = p.rest(B, Source::Stop);
    assert!(!p.d.resting(first));
    p.d.gone(first, p.now);
    assert_eq!(p.wake().target, Target::Hook(second));
    let h = p.rest(B, Source::Stop);
    p.d.use_session(B, "other", None, p.now).unwrap();
    p.post(A, "a2");
    assert!(!p.d.resting(h));
    assert!(p.calls().is_empty());
}

#[test]
fn claude_failed_write_retries_only_its_batch_on_the_next_hook() {
    let mut p = Pair::new(Claude, Claude);
    p.state(B, Working);
    p.post(A, "a2");
    p.post(A, "a2");
    p.rest(B, Source::Stop);
    let first = p.wake();
    p.post(A, "a2");
    p.rest(B, Source::Stop);
    let second = p.wake();
    p.d.unwritten(first.id, p.now);
    p.d.unwritten(second.id, p.now);
    assert!(p.calls().is_empty());
    p.rest(B, Source::Stop);
    let last = p.wake();
    let ids: Vec<_> =
        p.d.messages
            .iter()
            .map(|m| m.called.unwrap().attempt)
            .collect();
    assert_eq!(ids, [first.id, first.id, last.id]);
}

#[test]
fn claude_ignored_call_never_repeats_even_after_undo() {
    let mut p = Pair::new(Claude, Claude);
    for (t, address) in [(A, "a1"), (B, "a2")] {
        p.state(t, Working);
        p.rest(t, Source::Stop);
        p.post(if t == A { B } else { A }, address);
    }
    assert_eq!(p.calls().len(), 2);
    let (r, _) = p.read(B);
    p.d.undo(r, p.now);
    p.state(B, Done);
    p.advance(9999);
    let (r, v) = p.read(A);
    assert_eq!(v["sent"][0]["arrives"], "after_turn");
    p.d.undo(r, p.now);
    p.advance(1);
    let (r, v) = p.read(B);
    assert_eq!(v["sent"][0]["arrives"], "after_turn");
    p.d.undo(r, p.now);
    for _ in 0..4 {
        for t in [A, B] {
            p.rest(t, Source::Stop);
            p.state(t, Done);
            assert!(p.calls().is_empty());
            p.state(t, Working);
            let (r, v) = p.read(if t == A { B } else { A });
            assert_eq!(v["sent"][0]["arrives"], "needs_user");
            p.d.undo(r, p.now);
        }
    }
}

fn looking() -> (Pair, Wake) {
    let mut p = Pair::new(Claude, Codex);
    p.post(A, "a2");
    p.state(B, Done);
    let wake = p.wake();
    (p, wake)
}

fn codex_draft_enter(p: &mut Pair) {
    p.d.draft_input(&key(B), DraftInput::Enter);
    p.d.draft_input(&key(B), DraftInput::AcceptedEnter);
}

#[test]
fn codex_draft_waits_for_a_manual_turn_after_work_finishes() {
    let mut p = Pair::new(Claude, Codex);
    p.sweep(Setting::Group, "same");
    p.state(B, Working);
    p.advance(10);
    p.d.draft_input(&key(B), DraftInput::Edit);
    let sent = post_for_signal(&mut p, Priority::Urgent);
    assert_eq!(sent["arrives"], "needs_user");
    p.advance(100);
    p.state(B, Done);
    assert!(p.calls().is_empty());
    p.advance(1500);
    p.state(B, Done);
    assert!(p.calls().is_empty());
    assert_eq!(p.d.page()[0]["arrives"], "needs_user");
    assert_eq!(p.delivery(0), Delivery::Unread);
    assert!(p.d.messages[0].called.is_none());

    codex_draft_enter(&mut p);
    assert!(p.calls().is_empty());
    p.advance(10);
    p.state(B, Working);
    assert!(p.calls().is_empty());
    p.advance(100);
    p.state(B, Done);
    let wake = p.wake();
    assert!(p.d.go(B, wake.id, B, p.now).unwrap());
    assert_eq!(p.d.messages[0].called.unwrap().attempt, wake.id);
}

#[test]
fn codex_draft_invalidates_a_lookup_before_go() {
    for check_first in [false, true] {
        let (mut p, wake) = looking();
        assert!(p.d.looking(B, wake.id, p.now));
        p.advance(20);
        p.d.draft_input(&key(B), DraftInput::Edit);
        if check_first {
            assert!(!p.d.looking(B, wake.id, p.now));
        }
        assert!(!p.d.go(B, wake.id, B, p.now).unwrap());
        assert!(p.calls().is_empty());
        assert!(p.d.messages[0].called.is_none());
        assert_eq!(p.d.page()[0]["arrives"], "needs_user");
        p.advance(10);
        p.state(B, Working);
        assert_eq!(p.take(B)["messages"][0]["id"], "m1");
    }
}

#[test]
fn codex_draft_keeps_a_waiting_read_and_claude_hook_available() {
    let mut p = Pair::new(Claude, Codex);
    p.state(B, Working);
    let wait = p.wait(B);
    p.d.draft_input(&key(B), DraftInput::Edit);
    let sent = post_for_signal(&mut p, Priority::Urgent);
    assert_eq!(sent["arrives"], "now");
    p.state(B, Done);
    assert!(p.calls().is_empty());
    let Reply::Read(receipt, incoming) = p.poll(B, wait) else {
        panic!();
    };
    assert_eq!(incoming["messages"][0]["id"], sent["id"]);
    p.d.settle(receipt);

    p.state(A, Working);
    p.d.draft_input(&key(A), DraftInput::Edit);
    let hook = p.rest(A, Source::Stop);
    p.advance(10);
    p.state(B, Working);
    p.post(B, "a1");
    p.state(A, Done);
    assert_eq!(p.wake().target, Target::Hook(hook));
}

#[test]
fn codex_draft_requires_an_accepted_enter_without_a_later_edit() {
    for action in 0..3 {
        let mut p = Pair::new(Claude, Codex);
        p.state(B, Working);
        p.d.draft_input(&key(B), DraftInput::Edit);
        if action == 0 {
            codex_draft_enter(&mut p);
        }
        p.state(B, Done);
        p.advance(10);
        match action {
            1 => {
                p.d.draft_input(&key(B), DraftInput::Enter);
            }
            2 => {
                codex_draft_enter(&mut p);
                p.d.draft_input(&key(B), DraftInput::Edit);
            }
            _ => (),
        }
        p.state(B, Working);
        p.advance(10);
        p.state(B, Done);
        assert_eq!(p.post(A, "a2")["arrives"], "needs_user");
        assert!(p.calls().is_empty());
    }
}

#[test]
fn codex_draft_a_later_enter_cannot_account_for_work_after_an_intervening_edit() {
    for later in [DraftInput::Edit, DraftInput::AcceptedEditEnter] {
        let mut p = Pair::new(Claude, Codex);
        p.state(B, Done);
        p.d.draft_input(&key(B), DraftInput::Edit);
        p.d.draft_input(&key(B), DraftInput::AcceptedEnter);
        if later == DraftInput::Edit {
            p.d.draft_input(&key(B), DraftInput::Enter);
        }
        p.d.draft_input(&key(B), later);
        p.d.draft_input(&key(B), DraftInput::AcceptedEnter);
        p.state(B, Done);
        p.advance(10);
        p.state(B, Working);
        p.advance(10);
        p.state(B, Done);
        assert_eq!(p.post(A, "a2")["arrives"], "needs_user");
        assert!(p.calls().is_empty());

        p.d.draft_input(&key(B), DraftInput::AcceptedEditEnter);
        p.advance(10);
        p.state(B, Working);
        p.advance(10);
        p.state(B, Done);
        let wake = p.wake();
        assert!(p.d.go(B, wake.id, B, p.now).unwrap());
    }
}

#[test]
fn codex_draft_enters_without_intervening_edits_can_still_start_work() {
    use DraftInput::{AcceptedEnter, Enter};
    for enters in [
        &[AcceptedEnter, AcceptedEnter][..],
        &[Enter, AcceptedEnter],
        &[AcceptedEnter, Enter, AcceptedEnter],
    ] {
        let mut p = Pair::new(Claude, Codex);
        p.state(B, Done);
        p.d.draft_input(&key(B), DraftInput::Edit);
        for &input in enters {
            p.d.draft_input(&key(B), input);
        }
        p.advance(10);
        p.state(B, Working);
        p.advance(10);
        p.state(B, Done);
        p.post(A, "a2");
        let wake = p.wake();
        assert!(p.d.go(B, wake.id, B, p.now).unwrap());
    }
}

#[test]
fn codex_draft_a_blocked_answer_keeps_the_previous_draft_state() {
    for edited in [true, false] {
        let mut p = Pair::new(Claude, Codex);
        p.state(B, Working);
        if edited {
            p.d.draft_input(&key(B), DraftInput::Edit);
        }
        p.advance(10);
        p.state(B, Blocked);
        codex_draft_enter(&mut p);
        p.advance(10);
        p.state(B, Working);
        p.advance(10);
        p.state(B, Done);
        p.post(A, "a2");
        assert_eq!(p.calls().is_empty(), edited);
    }
}

#[test]
fn codex_draft_an_edit_during_a_blocked_answer_holds_until_new_work() {
    let mut p = Pair::new(Claude, Codex);
    p.state(B, Working);
    p.advance(10);
    p.state(B, Blocked);
    p.d.draft_input(&key(B), DraftInput::Edit);
    codex_draft_enter(&mut p);
    p.advance(10);
    p.state(B, Working);
    p.advance(10);
    p.state(B, Done);
    assert_eq!(p.post(A, "a2")["arrives"], "needs_user");
    assert!(p.calls().is_empty());

    p.d.draft_input(&key(B), DraftInput::Edit);
    codex_draft_enter(&mut p);
    p.advance(10);
    p.state(B, Working);
    p.advance(10);
    p.state(B, Done);
    let wake = p.wake();
    assert!(p.d.go(B, wake.id, B, p.now).unwrap());
}

#[test]
fn codex_draft_is_local_to_a_generation_even_without_places() {
    let mut p = Pair::new(Claude, Codex);
    p.state(B, Working);
    p.d.sweep(Setting::Group, BTreeMap::new(), p.now);
    p.d.draft_input(&key(B), DraftInput::Edit);
    p.sweep(Setting::Group, "same");
    p.state(B, Done);
    assert_eq!(p.post(A, "a2")["arrives"], "needs_user");
    assert!(p.calls().is_empty());

    let next = Key {
        generation: key(B).generation + 1,
        ..key(B)
    };
    p.d.open(next, B.into(), p.now);
    let link = p.d.link(B, Codex, p.now).unwrap();
    p.d.draft_input(&key(B), DraftInput::Edit);
    p.d.report(&next, Done, p.now);
    p.post(A, "a3");
    assert_eq!(p.wake().target, Target::Link(link));
}

#[test]
fn codex_draft_does_not_clear_on_a_shell_launch_or_link_replacement() {
    let mut p = Pair::new(Claude, Codex);
    p.state(B, Working);
    p.d.draft_input(&key(B), DraftInput::Edit);
    p.advance(10);
    p.state(B, Done);
    codex_draft_enter(&mut p);
    p.d.prompt(&key(B), p.now);
    p.d.draft_input(&key(B), DraftInput::Edit);
    codex_draft_enter(&mut p);
    p.d.link(B, Codex, p.now).unwrap();
    p.state(B, Working);
    p.list(B);
    p.advance(10);
    p.state(B, Done);
    let agents = p.list(A);
    let address = agents["agents"][0]["to"].as_str().unwrap();
    assert_eq!(p.post(A, address)["arrives"], "needs_user");
    assert!(p.calls().is_empty());
}

#[test]
fn codex_draft_clean_shell_launch_preserves_the_first_done() {
    let mut p = Pair::new(Claude, Codex);
    p.d.prompt(&key(B), p.now);
    p.d.draft_input(&key(B), DraftInput::Edit);
    codex_draft_enter(&mut p);
    let link = p.d.link(B, Codex, p.now).unwrap();
    p.state(B, Working);
    p.list(B);
    p.advance(10);
    p.state(B, Done);
    let agents = p.list(A);
    p.post(A, agents["agents"][0]["to"].as_str().unwrap());
    assert_eq!(p.wake().target, Target::Link(link));
}

#[test]
fn codex_draft_only_edits_after_the_first_link_hold_the_first_done() {
    for edited in [false, true] {
        for starts_working in [false, true] {
            let mut p = Pair::new(Claude, Codex);
            p.d.open(key(B), B.into(), p.now);
            p.d.prompt(&key(B), p.now);
            assert!(p.d.tabs[&key(B)].agent.is_none());
            p.d.draft_input(&key(B), DraftInput::Edit);
            codex_draft_enter(&mut p);
            let link = p.d.link(B, Codex, p.now).unwrap();
            assert!(p.d.tabs[&key(B)].agent.is_some());
            if edited {
                p.advance(10);
                p.d.draft_input(&key(B), DraftInput::Edit);
            }
            if starts_working {
                p.advance(10);
                p.state(B, Working);
            }
            p.advance(10);
            p.state(B, Done);
            let agents = p.list(A);
            let sent = p.post(A, agents["agents"][0]["to"].as_str().unwrap());
            if edited {
                assert_eq!(sent["arrives"], "needs_user");
                assert!(p.calls().is_empty());
            } else {
                assert_eq!(p.wake().target, Target::Link(link));
            }
        }
    }
}

#[test]
fn codex_draft_denies_paid_work_from_a_free_check() {
    let (mut p, first, _, check) = checking();
    p.d.draft_input(&key(B), DraftInput::Edit);
    assert_eq!(p.post(A, "a2")["arrives"], "needs_user");
    assert!(p.d.looking(B, check.id, p.now));
    assert!(!p.d.go(B, check.id, "old", p.now).unwrap());
    assert_eq!(p.d.messages[0].called.unwrap().attempt, first.id);
    assert!(p.d.messages[1].called.is_none());
    assert!(p.calls().is_empty());
}

#[test]
fn codex_draft_checks_a_guarded_queue_on_the_ready_link_without_allowing_paid_work() {
    let (mut p, main) = landed_main();
    let first = p.d.messages[0].called.unwrap().attempt;
    p.d.draft_input(&key(B), DraftInput::Edit);
    codex_draft_enter(&mut p);
    p.advance(10);
    p.state(B, Working);
    let user = user_main(Some(main), p.now);
    assert!(matches!(
        p.d.call(B, user, Tool::List, p.now),
        Ok(Reply::Result(_))
    ));
    p.advance(10);
    p.state(B, Done);
    let tab = &p.d.tabs[&key(B)];
    assert_eq!(tab.link(Codex), Some(main));
    assert!(tab.draft.possible);
    assert!(tab.agent.as_ref().unwrap().queued.iter().any(|queued| {
        queued.attempt == first && matches!(queued.state, QueueState::NeedsCheck)
    }));

    let check = p.wake();
    assert_eq!(check.target, Target::Link(main));
    let agent = p.d.tabs[&key(B)].agent.as_ref().unwrap();
    assert!(!agent.check.as_ref().unwrap().can_start);
    assert!(
        agent
            .attempt
            .as_ref()
            .is_none_or(|attempt| attempt.wake.id != check.id)
    );
    assert_eq!(p.post(A, "a2")["arrives"], "needs_user");
    assert!(p.d.looking(B, check.id, p.now));
    assert!(!p.d.go(B, check.id, "main", p.now).unwrap());
    p.d.woken(B, check.id, false, p.now).unwrap();
    assert_eq!(p.d.messages[0].called.unwrap().attempt, first);
    assert!(p.d.messages[1].called.is_none());
    assert!(p.calls().is_empty());

    p.advance(10);
    p.state(B, Working);
    assert!(matches!(
        main_call(&mut p, main, Tool::List),
        Ok(Reply::Result(_))
    ));
    p.advance(10);
    p.state(B, Done);
    assert!(p.calls().is_empty());
    assert!(p.d.tabs[&key(B)].draft.possible);

    codex_draft_submit_at_rest(&mut p);
    p.state(B, Done);
    assert!(p.calls().is_empty());
    assert!(p.d.tabs[&key(B)].draft.possible);

    p.d.draft_input(&key(B), DraftInput::Edit);
    codex_draft_enter(&mut p);
    p.advance(10);
    p.state(B, Working);
    let user = user_main(Some(main), p.now);
    let Reply::Read(receipt, result) = codex_draft_read(&mut p, user, ReadTrigger::User).unwrap()
    else {
        panic!()
    };
    assert_eq!(result["messages"][1]["id"], "m2");
    p.d.settle(receipt);
    p.advance(10);
    p.state(B, Done);
    assert_eq!(p.post(A, "a2")["arrives"], "now");
    let wake = p.wake();
    assert_eq!(wake.target, Target::Link(main));
    assert!(p.d.go(B, wake.id, "main", p.now).unwrap());
    assert_eq!(p.d.messages[2].called.unwrap().attempt, wake.id);
}

#[test]
fn codex_draft_after_go_keeps_the_handoff_without_resuming_on_automatic_work() {
    let (mut p, first, link) = queued();
    p.d.draft_input(&key(B), DraftInput::Edit);
    codex_draft_enter(&mut p);
    p.d.woken(B, first.id, true, p.now).unwrap();
    assert_eq!(p.d.messages[0].called.unwrap().attempt, first.id);
    p.advance(10);
    p.state(B, Working);
    p.d.call(B, codex("old", Some(link), p.now), Tool::List, p.now)
        .unwrap();
    p.advance(10);
    p.state(B, Done);
    assert_eq!(p.post(A, "a2")["arrives"], "needs_user");
    assert!(p.calls().is_empty());
    assert_eq!(p.d.messages[0].called.unwrap().attempt, first.id);
    assert!(p.d.messages[1].called.is_none());
}

#[test]
fn codex_draft_allows_manual_recovery_after_relaunch_with_an_unreported_queue() {
    let (mut p, first, link) = queued();
    p.d.draft_input(&key(B), DraftInput::Edit);
    p.advance(10);
    p.d.unlink(link, p.now);
    p.d.prompt(&key(B), p.now);
    p.d.draft_input(&key(B), DraftInput::Edit);
    codex_draft_enter(&mut p);
    let replacement = p.d.link(B, Codex, p.now).unwrap();
    p.advance(10);
    p.state(B, Done);
    let agents = p.list(A);
    let address = agents["agents"][0]["to"].as_str().unwrap();
    assert_eq!(p.post(A, address)["arrives"], "needs_user");
    assert!(p.calls().is_empty());
    assert_eq!(p.delivery(0), Delivery::Undelivered);
    assert_eq!(p.d.messages[0].called.unwrap().attempt, first.id);

    p.d.draft_input(&key(B), DraftInput::Edit);
    codex_draft_enter(&mut p);
    p.advance(10);
    p.state(B, Working);
    p.advance(10);
    p.state(B, Done);
    assert_eq!(p.wake().target, Target::Link(replacement));
}

#[test]
fn codex_draft_allows_manual_recovery_after_the_owner_of_two_queues_changes() {
    let (mut p, first, old_link) = queued();
    p.state(B, Idle);
    p.advance(10);
    p.state(B, Done);
    p.post(A, "a2");
    let second = p.wake();
    assert!(p.d.go(B, second.id, "old", p.now).unwrap());
    p.d.draft_input(&key(B), DraftInput::Edit);
    p.advance(10);
    p.d.unlink(old_link, p.now);
    let replacement = p.d.link(B, Codex, p.now).unwrap();
    p.state(B, Idle);
    p.advance(10);
    p.state(B, Done);
    assert_eq!(p.post(A, "a2")["arrives"], "needs_user");
    assert!(p.calls().is_empty());

    p.d.draft_input(&key(B), DraftInput::Edit);
    codex_draft_enter(&mut p);
    p.advance(10);
    p.state(B, Working);
    p.advance(10);
    p.state(B, Done);
    assert_eq!(p.wake().target, Target::Link(replacement));
    assert_eq!(p.d.messages[0].called.unwrap().attempt, first.id);
    assert_eq!(p.d.messages[1].called.unwrap().attempt, second.id);
}

#[test]
fn codex_draft_keeps_a_queued_start_ambiguous_while_the_old_owner_is_still_connected() {
    let (mut p, old) = landed_main();
    let first = p.d.messages[0].called.unwrap().attempt;
    p.advance(10);
    let replacement = origin_link(&mut p, 11, Some(true));
    let tab = &p.d.tabs[&key(B)];
    assert_eq!(tab.link(Codex), Some(replacement));
    assert!(
        tab.links
            .iter()
            .any(|&(id, _, link)| id == old && matches!(link.state, LinkState::CheckOnly))
    );
    p.state(B, Idle);
    p.advance(10);
    p.state(B, Done);
    p.d.draft_input(&key(B), DraftInput::Edit);
    codex_draft_enter(&mut p);
    p.advance(10);
    p.state(B, Working);
    p.advance(10);
    p.state(B, Done);

    assert!(p.d.tabs[&key(B)].draft.possible);
    assert_eq!(p.post(A, "a2")["arrives"], "needs_user");
    assert!(p.calls().is_empty());
    assert_eq!(p.d.messages[0].called.unwrap().attempt, first);
    assert!(p.d.messages[1].called.is_none());
}

#[test]
fn codex_draft_keeps_a_disconnected_queue_with_an_unknown_owner_ambiguous() {
    let (mut p, _) = queued_without_owner();
    let links: Vec<_> = p.d.tabs[&key(B)]
        .links
        .iter()
        .map(|&(id, _, _)| id)
        .collect();
    for id in links {
        p.d.unlink(id, p.now);
    }
    let replacement = origin_link(&mut p, 11, Some(true));
    p.state(B, Idle);
    p.advance(10);
    p.state(B, Done);
    assert_eq!(p.d.tabs[&key(B)].link(Codex), Some(replacement));

    p.d.draft_input(&key(B), DraftInput::Edit);
    codex_draft_enter(&mut p);
    p.advance(10);
    p.state(B, Working);
    p.advance(10);
    p.state(B, Done);
    assert_eq!(p.post(A, "a2")["arrives"], "needs_user");
    assert!(p.calls().is_empty());
}

#[test]
fn codex_draft_does_not_infer_the_thread_of_new_work_from_the_previous_turn() {
    let (mut p, main) = landed_main();
    p.state(B, Idle);
    p.advance(10);
    p.state(B, Working);
    let other = codex("other", Some(main), p.now);
    assert!(matches!(
        p.d.call(B, other, Tool::List, p.now),
        Ok(Reply::Result(_))
    ));
    p.advance(10);
    p.state(B, Done);
    assert_eq!(p.d.tabs[&key(B)].session.as_deref(), Some("other"));

    p.d.draft_input(&key(B), DraftInput::Edit);
    codex_draft_enter(&mut p);
    p.advance(10);
    p.state(B, Working);
    p.advance(10);
    p.state(B, Done);
    assert_eq!(p.post(A, "a2")["arrives"], "needs_user");
    assert!(p.calls().is_empty());
}

#[test]
fn codex_draft_keeps_an_unreported_queue_ambiguous_after_the_grace_period() {
    let (mut p, first, _) = queued();
    p.d.draft_input(&key(B), DraftInput::Edit);
    p.advance(70_001);
    codex_draft_enter(&mut p);
    p.advance(10);
    p.state(B, Working);
    p.advance(10);
    p.state(B, Done);
    assert_eq!(p.post(A, "a2")["arrives"], "needs_user");
    assert!(p.calls().is_empty());
    assert_eq!(p.d.messages[0].called.unwrap().attempt, first.id);
}

#[test]
fn codex_draft_a_blocked_turn_cannot_consume_another_queued_start() {
    let (mut p, first, _) = queued();
    p.d.woken(B, first.id, true, p.now).unwrap();
    p.state(B, Idle);
    p.advance(10);
    p.state(B, Done);
    p.post(A, "a2");
    let second = p.wake();
    assert!(p.d.go(B, second.id, "old", p.now).unwrap());
    p.d.woken(B, second.id, true, p.now).unwrap();
    p.d.draft_input(&key(B), DraftInput::Edit);

    p.advance(10);
    p.state(B, Working);
    p.advance(10);
    p.state(B, Blocked);
    p.advance(10);
    p.state(B, Working);
    p.advance(10);
    p.state(B, Done);
    codex_draft_enter(&mut p);
    p.advance(10);
    p.state(B, Working);
    p.advance(10);
    p.state(B, Done);
    assert_eq!(p.post(A, "a2")["arrives"], "needs_user");
    assert!(p.calls().is_empty());
}

#[test]
fn codex_draft_does_not_treat_work_as_manual_after_a_late_negative_woken() {
    let (mut p, first, _) = queued();
    p.d.woken(B, first.id, true, p.now).unwrap();
    p.d.woken(B, first.id, false, p.now).unwrap();
    p.d.draft_input(&key(B), DraftInput::Edit);
    codex_draft_enter(&mut p);
    p.advance(10);
    p.state(B, Working);
    p.advance(10);
    p.state(B, Done);
    assert_eq!(p.post(A, "a2")["arrives"], "needs_user");
    assert!(p.calls().is_empty());
    assert_eq!(p.d.messages[0].called.unwrap().attempt, first.id);
}

#[test]
fn codex_draft_keeps_a_confirmed_queue_after_a_new_attempt_replaces_it() {
    let (mut p, first, _) = queued();
    p.state(B, Idle);
    p.now += CODEX_GRACE;
    p.state(B, Working);
    p.d.woken(B, first.id, true, p.now).unwrap();
    p.advance(10);
    p.state(B, Done);
    p.post(A, "a2");
    let second = p.wake();
    assert!(p.d.go(B, second.id, "other", p.now).unwrap());

    p.d.woken(B, first.id, false, p.now).unwrap();
    p.d.woken(B, second.id, false, p.now).unwrap();
    assert_eq!(p.d.messages[0].called.unwrap().attempt, first.id);
    assert!(p.d.messages[1].called.is_none());
    assert!(
        p.d.tabs[&key(B)]
            .agent
            .as_ref()
            .unwrap()
            .queued
            .iter()
            .any(|q| q.attempt == first.id)
    );

    p.d.draft_input(&key(B), DraftInput::Edit);
    codex_draft_enter(&mut p);
    p.advance(10);
    p.state(B, Working);
    p.advance(10);
    p.state(B, Done);
    assert_eq!(p.post(A, "a2")["arrives"], "needs_user");
    assert!(p.calls().is_empty());
}

#[test]
fn codex_rollout_uses_the_start_of_work_or_the_last_reset() {
    let at = |second| [2026, 12, 26, 10, 52, second, 810];
    for (reports, since) in [
        (&[Done][..], None),
        (&[Working, Blocked, Working, Done], Some(1)),
        (&[Idle, Blocked, Working, Done], Some(2)),
        (&[Working, Done, Idle, Idle, Done], Some(4)),
        (&[Working, Error, Unknown, Done], Some(3)),
        (&[Working, Done, Idle, Working, Done], Some(4)),
    ] {
        let mut p = Pair::new(Claude, Codex);
        for (i, &state) in reports.iter().enumerate() {
            p.d.report_at(&key(B), state, p.now, at(i as u16 + 1));
        }
        p.post(A, "a2");
        assert_eq!(p.wake().since, since.map(at));
    }
}

#[test]
fn codex_rollout_also_dates_a_free_check_and_forgets_the_previous_program() {
    let (mut p, _) = queued_main();
    let start = [2026, 12, 26, 10, 52, 3, 810];
    p.d.report_at(&key(B), Working, p.now, start);
    p.state(B, Done);
    let check = p.wake();
    assert_eq!(check.since, Some(start));
    assert!(!p.d.go(B, check.id, "main", p.now).unwrap());
    p.state(B, Shell);
    p.d.link(B, Codex, p.now).unwrap();
    p.state(B, Done);
    p.post(A, "a3");
    assert_eq!(p.wake().since, None);
}

#[test]
fn codex_queued_turn_cannot_use_any_tool_after_a_reset() {
    for reset in [Idle, Error, Unknown] {
        let (mut p, w, link) = queued();
        p.state(B, reset);
        p.state(B, Working);
        for client in [Some(link), None, Some(u64::MAX)] {
            for tool in [
                Tool::Read { wait_seconds: 100 },
                Tool::Send {
                    to: "a1",
                    text: STRINGS.get("payload.old"),
                    time: stamp(),
                    priority: Priority::Normal,
                },
                Tool::List,
            ] {
                let caller = codex("old", client, p.now);
                assert!(p.d.call(B, caller, tool, p.now).is_err());
            }
        }
        assert_eq!(p.d.messages.len(), 1);
        assert_eq!(p.delivery(0), Delivery::Unread);
        assert_eq!(p.d.messages[0].called.unwrap().attempt, w.id);
        assert_eq!(p.d.tabs[&key(B)].sent, 0);
        assert!(p.d.tabs[&key(B)].waits.is_empty());
        let new = codex("new", Some(link), p.now);
        p.d.call(B, new, Tool::List, p.now).unwrap();
        let old = codex("old", Some(link), p.now);
        assert!(p.d.call(B, old, Tool::List, p.now).is_err());
        assert_eq!(p.d.tabs[&key(B)].session.as_deref(), Some("new"));
        assert_eq!(p.take(B)["messages"][0]["id"], "m1");
    }
}

fn queued() -> (Pair, Wake, u64) {
    let (mut p, w) = looking();
    let Target::Link(link) = w.target else {
        panic!()
    };
    assert!(p.d.go(B, w.id, "old", p.now).unwrap());
    (p, w, link)
}

fn codex(thread: &str, link: Option<u64>, started: Instant) -> Caller<'_> {
    Caller::Codex {
        thread,
        started,
        link,
        user_turn: false,
    }
}

fn origin_link(p: &mut Pair, owner: u64, clear: Option<bool>) -> u64 {
    let owner = format!("parent{owner}");
    p.d.register(B, Codex, Some((&owner, clear)), p.now)
        .unwrap()
        .0
}

fn link_over_owner_limit(p: &mut Pair) -> u64 {
    // Only this registration needs to exceed the limit. Other owners in
    // the same test still need to be distinguishable.
    let owners = &mut p.d.tabs.get_mut(&key(B)).unwrap().codex_owners;
    let len = owners.len();
    owners.resize(CODEX_OWNERS, String::new());
    let link = origin_link(p, u64::MAX, Some(true));
    p.d.tabs
        .get_mut(&key(B))
        .unwrap()
        .codex_owners
        .truncate(len);
    link
}

fn confirmed(p: &mut Pair, id: u64, ok: bool) {
    p.d.checked(B, id, ok, p.now);
}

fn with_main_link() -> (Pair, u64) {
    let mut p = Pair::new(Claude, Codex);
    let initial = p.d.tabs[&key(B)].links[0].0;
    p.d.unlink(initial, p.now);
    let main = origin_link(&mut p, 10, Some(true));
    (p, main)
}

fn main_call(p: &mut Pair, link: u64, tool: Tool) -> Result<Reply, String> {
    p.d.call(B, codex("main", Some(link), p.now), tool, p.now)
}

fn main_read(p: &mut Pair, link: u64) -> Result<Value, String> {
    let Reply::Read(id, result) = main_call(p, link, Tool::Read { wait_seconds: 0 })? else {
        panic!()
    };
    p.d.settle(id);
    Ok(result)
}

fn wait_main(p: &mut Pair, link: Option<u64>) -> u64 {
    let caller = codex("main", link, p.now);
    let tool = Tool::Read { wait_seconds: 100 };
    let Reply::Wait(id) = p.d.call(B, caller, tool, p.now).unwrap() else {
        panic!()
    };
    id
}

fn unlinked_wait(p: &mut Pair, client: u32) -> u64 {
    let caller = codex("main", None, p.now);
    let tool = Tool::Read { wait_seconds: 100 };
    let Ok(Reply::Wait(id)) = p.d.call_with_client(B, caller, tool, Some(client), p.now) else {
        panic!()
    };
    id
}

fn register_reader(p: &mut Pair, client: u32, owner: u64) -> u64 {
    let owner = format!("parent{owner}");
    p.d.register_with_client(B, Codex, Some((&owner, Some(true))), Some(client), p.now)
        .unwrap()
        .0
}

#[test]
fn codex_wait_registration_resolves_all_matching_reads_before_any_poll() {
    let (mut p, first) = with_main_link();
    p.state(B, Working);
    let superseded = unlinked_wait(&mut p, 20);
    let old = wait_main(&mut p, Some(first));
    let current = unlinked_wait(&mut p, 20);
    let other = unlinked_wait(&mut p, 30);
    let latest = unlinked_wait(&mut p, 20);
    let anonymous = wait_main(&mut p, None);
    register_reader(&mut p, 20, 11);
    p.post(A, "a2");
    for id in [old, superseded] {
        assert_eq!(p.d.poll(B, id, p.now).unwrap_err(), ENDED);
    }
    assert_eq!(p.delivery(0), Delivery::Unread);
    let Reply::Read(id, result) = p.poll(B, current) else {
        panic!()
    };
    assert_eq!(result["messages"][0]["id"], "m1");
    p.d.settle(id);
    assert_eq!(p.poll(B, other), Reply::Wait(other));
    register_reader(&mut p, 30, 10);
    assert_eq!(p.d.poll(B, other, p.now).unwrap_err(), ENDED);
    assert_eq!(p.poll(B, latest), Reply::Wait(latest));
    assert_eq!(p.poll(B, anonymous), Reply::Wait(anonymous));
}

#[test]
fn codex_wait_only_matches_a_codex_registration_in_the_same_tab() {
    let (mut p, first) = with_main_link();
    let old = wait_main(&mut p, Some(first));
    let new = unlinked_wait(&mut p, 1);
    for (token, kind) in [(A, Codex), (B, Claude)] {
        p.d.register_with_client(token, kind, None, Some(1), p.now)
            .unwrap();
        assert_eq!(p.poll(B, old), Reply::Wait(old));
    }
    register_reader(&mut p, 1, 11);
    assert_eq!(p.d.poll(B, old, p.now).unwrap_err(), ENDED);
    assert_eq!(p.poll(B, new), Reply::Wait(new));
}

#[test]
fn codex_wait_holds_messages_and_failures_until_the_parent_matches() {
    let (mut p, main) = with_main_link();
    p.state(B, Working);
    main_list(&mut p, main);
    p.post(B, "a1");
    let wait = unlinked_wait(&mut p, 1);
    main_list(&mut p, main);
    p.sweep(Setting::Group, "different");
    p.sweep(Setting::Group, "same");
    assert_eq!(p.poll(B, wait), Reply::Wait(wait));
    p.state(B, Done);
    p.state(B, Working);
    main_list(&mut p, main);
    assert_eq!(p.post(A, "a2")["arrives"], "after_turn");
    assert_eq!(p.poll(B, wait), Reply::Wait(wait));
    assert_eq!(p.delivery(1), Delivery::Unread);
    p.state(B, Done);
    assert!(p.calls().is_empty());
    register_reader(&mut p, 1, 10);
    let Reply::Read(id, result) = p.poll(B, wait) else {
        panic!()
    };
    assert_eq!(result["sent"][0]["id"], "m1");
    assert_eq!(result["messages"][0]["id"], "m2");
    p.d.settle(id);
    assert!(p.calls().is_empty());
}

#[test]
fn codex_wait_ends_when_matching_is_impossible_or_time_runs_out() {
    let (mut p, first) = with_main_link();
    let second = origin_link(&mut p, 11, Some(true));
    p.state(B, Working);
    let anonymous = wait_main(&mut p, None);
    let conflicting = unlinked_wait(&mut p, 1);
    main_list(&mut p, first);
    assert_eq!(p.d.poll(B, anonymous, p.now).unwrap_err(), ENDED);
    let held = unlinked_wait(&mut p, 2);
    let too_late = unlinked_wait(&mut p, 3);
    main_list(&mut p, second);
    assert_eq!(p.d.poll(B, conflicting, p.now).unwrap_err(), ENDED);
    let normal = wait_main(&mut p, Some(second));
    assert_eq!(p.post(A, "a2")["arrives"], "now");
    p.d.cancel(normal, p.now);
    p.advance(99_999);
    assert_eq!(p.poll(B, held), Reply::Wait(held));
    p.advance(1);
    assert_eq!(p.d.poll(B, held, p.now).unwrap_err(), ENDED);
    register_reader(&mut p, 3, 11);
    assert_eq!(p.d.poll(B, too_late, p.now).unwrap_err(), ENDED);
    assert!(p.d.tabs[&key(B)].waits.is_empty());
    assert_eq!(p.delivery(0), Delivery::Unread);
    assert_eq!(
        main_read(&mut p, second).unwrap()["messages"][0]["id"],
        "m1"
    );
}

#[test]
fn codex_wait_an_older_unregistered_retry_cannot_take_a_message_immediately() {
    let (mut p, _) = with_main_link();
    origin_link(&mut p, 11, Some(true));
    p.state(B, Idle);
    let early = p.now;
    let read = |p: &mut Pair, tool| {
        p.d.call_with_client(B, codex("main", None, early), tool, Some(1), p.now)
    };
    assert_eq!(
        read(&mut p, Tool::Read { wait_seconds: 100 }),
        Ok(Reply::Retry)
    );
    p.advance(1);
    p.state(B, Working);
    let new = unlinked_wait(&mut p, 2);
    register_reader(&mut p, 2, 11);
    p.post(A, "a2");
    let Ok(Reply::Wait(old)) = read(&mut p, Tool::Read { wait_seconds: 100 }) else {
        panic!()
    };
    assert_eq!(
        read(&mut p, Tool::Read { wait_seconds: 0 }).unwrap_err(),
        ENDED
    );
    assert_eq!(read(&mut p, Tool::ReadFrom("m1")).unwrap_err(), ENDED);
    assert_eq!(p.poll(B, old), Reply::Wait(old));
    register_reader(&mut p, 1, 10);
    assert_eq!(p.d.poll(B, old, p.now).unwrap_err(), ENDED);
    assert_eq!(p.delivery(0), Delivery::Unread);
    assert!(matches!(p.poll(B, new), Reply::Read(..)));
}

#[test]
fn codex_wait_a_late_registration_blocks_older_unregistered_tools() {
    let (mut p, _) = with_main_link();
    origin_link(&mut p, 11, Some(true));
    p.state(B, Idle);
    let early = p.now;
    let tools = || {
        [
            Tool::Send {
                to: "a1",
                text: STRINGS.get("payload.late"),
                time: stamp(),
                priority: Priority::Normal,
            },
            Tool::List,
            Tool::ListAfter("a1"),
            Tool::Invalid(STRINGS.get("errors.invalidTool")),
        ]
    };
    let call = |p: &mut Pair, tool| {
        p.d.call_with_client(B, codex("main", None, early), tool, Some(1), p.now)
    };
    for tool in tools() {
        assert_eq!(call(&mut p, tool), Ok(Reply::Retry));
    }
    p.advance(1);
    p.state(B, Working);
    let new = unlinked_wait(&mut p, 2);
    register_reader(&mut p, 2, 11);
    for tool in tools() {
        assert_eq!(call(&mut p, tool).unwrap_err(), OFF_SCREEN);
    }
    assert_eq!(p.d.tabs[&key(B)].sent, 0);
    assert!(p.d.messages.is_empty());
    let current = codex("main", None, p.now);
    assert!(matches!(
        p.d.call(B, current, Tool::List, p.now),
        Ok(Reply::Result(_))
    ));
    p.post(A, "a2");
    let Reply::Read(id, result) = p.poll(B, new) else {
        panic!()
    };
    assert_eq!(result["messages"][0]["id"], "m1");
    p.d.settle(id);
}

#[test]
fn codex_wait_follows_the_parent_even_when_two_programs_share_a_thread() {
    let (mut p, first) = with_main_link();
    p.state(B, Working);
    let wait = wait_main(&mut p, Some(first));
    main_list(&mut p, first);
    let sibling = origin_link(&mut p, 10, Some(false));
    main_list(&mut p, sibling);
    p.d.unlink(first, p.now);
    p.d.unlink(sibling, p.now);
    let before = p.now;
    p.advance(1);
    let second = origin_link(&mut p, 11, Some(true));
    assert!(list_started(&mut p, second, before).is_err());
    assert_eq!(p.poll(B, wait), Reply::Wait(wait));

    // This tool passed the foreground checks even though its arguments were bad.
    assert_eq!(
        main_call(
            &mut p,
            second,
            Tool::Invalid(STRINGS.get("errors.invalidTool"))
        )
        .unwrap_err(),
        STRINGS.get("errors.invalidTool")
    );
    p.post(A, "a2");
    assert_eq!(p.d.poll(B, wait, p.now).unwrap_err(), ENDED);
    assert_eq!(p.delivery(0), Delivery::Unread);
    assert_eq!(
        main_read(&mut p, second).unwrap()["messages"][0]["id"],
        "m1"
    );
}

#[test]
fn codex_wait_distinguishes_links_without_an_owner() {
    let (mut p, _) = with_main_link();
    let first = p.d.register(B, Codex, None, p.now).unwrap().0;
    let second = p.d.register(B, Codex, None, p.now).unwrap().0;
    let wait = wait_main(&mut p, Some(first));
    p.state(B, Done);
    assert_eq!(main_call(&mut p, second, Tool::List), Ok(Reply::Retry));
    assert_eq!(p.poll(B, wait), Reply::Wait(wait));
    p.state(B, Working);
    main_list(&mut p, second);
    assert_eq!(p.d.poll(B, wait, p.now).unwrap_err(), ENDED);
}

#[test]
fn codex_wait_interleaved_reads_keep_their_order_across_ownerless_registrations() {
    for order in [[1, 2], [2, 1]] {
        for known in [false, true] {
            let (mut p, _) = with_main_link();
            p.state(B, Working);
            let [first, second, third, last] =
                [1, 2, 2, 1].map(|client| unlinked_wait(&mut p, client));
            p.post(A, "a2");
            for client in order {
                let origin = (client == 2 && known).then_some(("other", Some(true)));
                p.d.register_with_client(B, Codex, origin, Some(client), p.now)
                    .unwrap();
                if client == 1 && order[0] == 1 {
                    for id in [second, third] {
                        assert_eq!(p.poll(B, id), Reply::Wait(id));
                    }
                }
            }
            for id in [first, second, third] {
                assert_eq!(p.d.poll(B, id, p.now).unwrap_err(), ENDED);
            }
            assert_eq!(p.delivery(0), Delivery::Unread);
            let Reply::Read(id, result) = p.poll(B, last) else {
                panic!()
            };
            assert_eq!(result["messages"][0]["id"], "m1");
            p.d.settle(id);
        }
    }
}

#[test]
fn codex_wait_checks_a_late_registration_before_reading() {
    for (register_first, poll_first) in [(true, true), (true, false), (false, false)] {
        let (mut p, second) = with_main_link();
        p.state(B, Working);
        let wait = unlinked_wait(&mut p, 1);
        if register_first {
            register_reader(&mut p, 1, 11);
        }
        if poll_first {
            assert_eq!(p.poll(B, wait), Reply::Wait(wait));
        }
        main_list(&mut p, second);
        if !register_first {
            assert_eq!(p.poll(B, wait), Reply::Wait(wait));
            register_reader(&mut p, 1, 11);
        }
        p.post(A, "a2");
        assert_eq!(p.d.poll(B, wait, p.now).unwrap_err(), ENDED);
        assert_eq!(p.delivery(0), Delivery::Unread);
        assert_eq!(
            main_read(&mut p, second).unwrap()["messages"][0]["id"],
            "m1"
        );
    }
}

#[test]
fn codex_wait_a_late_parent_supersedes_earlier_reads_even_if_superseded_itself() {
    for identified in [false, true] {
        for superseded in [false, true] {
            let (mut p, first) = with_main_link();
            p.state(B, Working);
            // All three can arrive in the same clock tick. The wait id breaks ties.
            let old = if identified {
                wait_main(&mut p, Some(first))
            } else {
                unlinked_wait(&mut p, 1)
            };
            let middle = unlinked_wait(&mut p, 2);
            let newest = superseded.then(|| wait_main(&mut p, Some(first)));
            register_reader(&mut p, 2, 11);
            let result = p.d.poll(B, middle, p.now);
            if superseded {
                assert_eq!(result.unwrap_err(), ENDED);
            } else {
                assert_eq!(result, Ok(Reply::Wait(middle)));
            }
            p.post(A, "a2");
            if !identified {
                register_reader(&mut p, 1, 10);
            }
            assert_eq!(p.d.poll(B, old, p.now).unwrap_err(), ENDED);
            assert_eq!(p.delivery(0), Delivery::Unread);
            assert!(matches!(
                p.poll(B, newest.unwrap_or(middle)),
                Reply::Read(..)
            ));
        }
    }
}

#[test]
fn codex_wait_an_older_retry_checks_a_newer_read_identified_at_registration() {
    for known in [true, false] {
        for same in [false, true] {
            let (mut p, first) = with_main_link();
            let owner = if same { 10 } else { 11 };
            origin_link(&mut p, owner, Some(true));
            p.state(B, Idle);
            let read = |p: &mut Pair, client, link, started| {
                let caller = codex("main", link, started);
                let tool = Tool::Read { wait_seconds: 100 };
                p.d.call_with_client(B, caller, tool, Some(client), p.now)
            };
            let link = known.then_some(first);
            let early = p.now;
            assert_eq!(read(&mut p, 1, link, early), Ok(Reply::Retry));
            p.advance(1);
            let late = p.now;
            assert_eq!(read(&mut p, 2, None, late), Ok(Reply::Retry));
            p.state(B, Working);
            let Ok(Reply::Wait(new)) = read(&mut p, 2, None, late) else {
                panic!()
            };
            register_reader(&mut p, 2, owner);
            assert_eq!(p.poll(B, new), Reply::Wait(new));
            p.advance(5);
            let retry = read(&mut p, 1, link, early);
            p.post(A, "a2");
            if known && !same {
                assert_eq!(retry.unwrap_err(), OFF_SCREEN);
            } else {
                let Ok(Reply::Wait(old)) = retry else {
                    panic!()
                };
                if !known {
                    register_reader(&mut p, 1, 10);
                }
                let result = p.d.poll(B, old, p.now);
                if same {
                    assert!(matches!(result, Ok(Reply::Read(..))));
                    assert_eq!(p.poll(B, new), Reply::Wait(new));
                    continue;
                }
                assert_eq!(result.unwrap_err(), ENDED);
            }
            assert_eq!(p.delivery(0), Delivery::Unread);
            assert!(matches!(p.poll(B, new), Reply::Read(..)));
        }
    }
}

#[test]
fn codex_wait_a_late_parent_still_blocks_older_tools_after_delivery() {
    let (mut p, old) = with_main_link();
    let current = origin_link(&mut p, 11, Some(true));
    p.state(B, Idle);
    let early = p.now;
    assert_eq!(list_started(&mut p, old, early), Ok(Reply::Retry));
    p.advance(1);
    p.state(B, Working);
    let wait = unlinked_wait(&mut p, 1);
    register_reader(&mut p, 1, 11);
    p.post(A, "a2");
    let Ok(Reply::Read(id, _)) = p.d.poll(B, wait, p.now) else {
        panic!()
    };
    p.d.settle(id);
    p.post(A, "a2");
    for tool in [
        Tool::List,
        Tool::Read { wait_seconds: 0 },
        Tool::Read { wait_seconds: 90 },
        Tool::ReadFrom("m1"),
        Tool::Send {
            to: "a1",
            text: STRINGS.get("payload.late"),
            time: stamp(),
            priority: Priority::Normal,
        },
    ] {
        let caller = codex("main", Some(old), early);
        assert_eq!(p.d.call(B, caller, tool, p.now).unwrap_err(), OFF_SCREEN);
    }
    assert_eq!(p.d.tabs[&key(B)].link(Codex), Some(current));
    assert_eq!(p.d.tabs[&key(B)].sent, 0);
    assert_eq!(p.d.messages.len(), 2);
    assert_eq!(p.delivery(1), Delivery::Unread);
    assert!(matches!(
        list_started(&mut p, current, early),
        Ok(Reply::Result(_))
    ));
    p.state(B, Done);
    assert!(p.calls().is_empty());
}

#[test]
fn codex_wait_even_a_superseded_reader_orders_tools_from_the_other_parent() {
    let (mut p, first) = with_main_link();
    let second = origin_link(&mut p, 11, Some(true));
    p.state(B, Working);
    let early = p.now;
    p.advance(1);
    let middle = p.now;
    let older = unlinked_wait(&mut p, 2);
    p.advance(1);
    let newer = unlinked_wait(&mut p, 1);
    register_reader(&mut p, 1, 10);
    assert_eq!(p.poll(B, newer), Reply::Wait(newer));
    register_reader(&mut p, 2, 11);
    assert_eq!(p.d.poll(B, older, p.now).unwrap_err(), ENDED);
    p.d.cancel(newer, p.now);

    // Registration can also advance screen_reset. Check the original read times separately.
    let tab = &p.d.tabs[&key(B)];
    let parent = tab.codex_parent(Target::Link(first)).unwrap();
    let other = tab.codex_parent(Target::Link(second)).unwrap();
    assert!(tab.late_readers.overtook(parent, early));
    assert!(!tab.late_readers.overtook(parent, middle));
    assert!(tab.late_readers.overtook(other, middle));
    assert_eq!(list_started(&mut p, first, early).unwrap_err(), OFF_SCREEN);
    main_list(&mut p, first);
}

#[test]
fn codex_wait_only_counts_later_tools_when_identifying_its_parent() {
    for older in [true, false] {
        let (mut p, other) = with_main_link();
        main_list(&mut p, other);
        let started = p.now;
        p.advance(1);
        let wait = unlinked_wait(&mut p, 1);
        let when = if older { started } else { p.now };
        list_started(&mut p, other, when).unwrap();
        let own = register_reader(&mut p, 1, 11);
        main_list(&mut p, own);
        p.post(A, "a2");
        let result = p.d.poll(B, wait, p.now);
        if older {
            assert!(matches!(result, Ok(Reply::Read(..))));
        } else {
            assert_eq!(result.unwrap_err(), ENDED);
        }
    }
}

#[test]
fn codex_wait_orders_retried_tools_by_their_original_arrival() {
    for read_first in [true, false] {
        let (mut p, other) = with_main_link();
        p.state(B, Idle);
        let request = |p: &mut Pair, read, at| {
            if read {
                let tool = Tool::Read { wait_seconds: 100 };
                p.d.call_with_client(B, codex("main", None, at), tool, Some(1), p.now)
            } else {
                list_started(p, other, at)
            }
        };
        let first = p.now;
        assert_eq!(request(&mut p, read_first, first), Ok(Reply::Retry));
        p.advance(1);
        let second = p.now;
        assert_eq!(request(&mut p, !read_first, second), Ok(Reply::Retry));
        p.advance(1);
        p.state(B, Working);
        // Both retries reach the desk in the same order, read before list.
        let (read, list) = if read_first {
            (first, second)
        } else {
            (second, first)
        };
        let Reply::Wait(id) = request(&mut p, true, read).unwrap() else {
            panic!()
        };
        assert!(matches!(request(&mut p, false, list), Ok(Reply::Result(_))));
        register_reader(&mut p, 1, 11);
        p.post(A, "a2");
        let result = p.d.poll(B, id, p.now);
        if read_first {
            assert_eq!(result.unwrap_err(), ENDED);
            assert_eq!(p.delivery(0), Delivery::Unread);
        } else {
            assert!(matches!(result, Ok(Reply::Read(..))));
        }
    }
}

#[test]
fn codex_origin_extra_links_cannot_steal_done_lookup_or_the_queued_turn_guard() {
    let (mut p, main) = with_main_link();
    p.post(A, "a2");
    p.state(B, Working);
    origin_link(&mut p, 10, Some(false));
    p.state(B, Done);
    origin_link(&mut p, 10, Some(true));
    let wake = p.wake();
    assert_eq!(wake.target, Target::Link(main));
    let extra = origin_link(&mut p, 10, None);
    confirmed(&mut p, extra, true);
    assert!(p.d.looking(B, wake.id, p.now));
    assert!(p.d.go(B, wake.id, "main", p.now).unwrap());
    p.d.woken(B, wake.id, true, p.now).unwrap();

    p.state(B, Idle);
    p.state(B, Working);
    assert!(main_read(&mut p, main).is_err());
    assert_eq!(p.delivery(0), Delivery::Unread);
}

#[test]
fn codex_origin_extra_link_after_queue_keeps_the_free_recheck_on_the_main() {
    let (mut p, main) = with_main_link();
    p.post(A, "a2");
    p.state(B, Done);
    let first = p.wake();
    assert_eq!(first.target, Target::Link(main));
    assert!(p.d.go(B, first.id, "main", p.now).unwrap());
    p.d.woken(B, first.id, true, p.now).unwrap();
    origin_link(&mut p, 10, Some(false));
    p.state(B, Idle);
    p.state(B, Working);
    p.state(B, Done);
    let check = p.wake();
    assert_eq!(check.target, first.target);
    assert!(!p.d.go(B, check.id, "main", p.now).unwrap());
    p.d.woken(B, check.id, false, p.now).unwrap();
    assert!(p.calls().is_empty());
    assert_eq!(p.d.messages[0].called.unwrap().attempt, first.id);
    p.state(B, Working);
    assert_eq!(main_read(&mut p, main).unwrap()["messages"][0]["id"], "m1");
}

#[test]
fn codex_origin_remembers_a_parent_even_with_no_links_left() {
    for overlap in [false, true] {
        let (mut p, main) = with_main_link();
        if !overlap {
            p.d.unlink(main, p.now);
        }
        let next = origin_link(&mut p, 10, Some(true));
        if overlap {
            p.d.unlink(main, p.now);
        }
        p.post(A, "a2");
        p.state(B, Working);
        p.state(B, Done);
        assert!(p.calls().is_empty());
        p.state(B, Working);
        assert_eq!(main_read(&mut p, next).unwrap()["messages"][0]["id"], "m1");
        p.post(A, "a2");
        p.state(B, Done);
        assert_eq!(p.wake().target, Target::Link(next));
    }
}

#[test]
fn codex_origin_disconnect_does_not_restore_paid_calls_on_an_older_link() {
    for owner in [10, 11] {
        let (mut p, old) = with_main_link();
        let current = origin_link(&mut p, owner, Some(true));
        p.state(B, Working);
        if owner == 10 {
            // A second link of the same parent needs evidence from a tool.
            main_call(&mut p, current, Tool::List).unwrap();
        }
        p.post(A, "a2");
        p.d.unlink(current, p.now);
        p.state(B, Done);
        assert!(p.calls().is_empty());
        p.state(B, Working);
        p.state(B, Done);
        assert!(p.calls().is_empty());
        p.state(B, Working);
        main_call(&mut p, old, Tool::List).unwrap();
        p.state(B, Done);
        assert_eq!(p.wake().target, Target::Link(old));
    }
}

#[test]
fn codex_origin_the_first_clear_result_can_use_the_pending_done() {
    let mut p = Pair::new(Claude, Codex);
    let next = origin_link(&mut p, 10, None);
    p.post(A, "a2");
    p.state(B, Working);
    p.state(B, Done);
    assert!(p.calls().is_empty());
    p.advance(9_999);
    confirmed(&mut p, next, true);
    let wake = p.wake();
    assert_eq!(wake.target, Target::Link(next));
    assert!(p.d.go(B, wake.id, "main", p.now).unwrap());
    assert!(p.calls().is_empty());
}

#[test]
fn codex_origin_an_unclear_parent_cannot_wake_either_program() {
    for clear in [Some(false), None] {
        let mut p = Pair::new(Claude, Codex);
        if clear.is_some() {
            // Only a secondary helper managed to register for this program.
            let initial = p.d.tabs[&key(B)].links[0].0;
            p.d.unlink(initial, p.now);
        }
        let next = origin_link(&mut p, 10, clear);
        if clear.is_none() {
            confirmed(&mut p, next, false);
        }
        p.post(A, "a2");
        p.state(B, Working);
        p.state(B, Done);
        assert!(p.calls().is_empty());
        p.state(B, Working);
        main_call(&mut p, next, Tool::List).unwrap();
        p.state(B, Done);
        assert_eq!(p.wake().target, Target::Link(next));
    }
}

#[test]
fn codex_origin_a_late_result_cannot_override_a_tool_or_a_new_parent() {
    for replaced in [false, true] {
        let mut p = Pair::new(Claude, Codex);
        let checking = origin_link(&mut p, 10, None);
        p.state(B, Working);
        let current = if replaced {
            let other = origin_link(&mut p, 11, Some(true));
            confirmed(&mut p, checking, true);
            other
        } else {
            main_call(&mut p, checking, Tool::List).unwrap();
            confirmed(&mut p, checking, false);
            checking
        };
        p.post(A, "a2");
        p.state(B, Done);
        if replaced {
            assert_eq!(p.d.tabs[&key(B)].link(Codex), Some(current));
            assert!(p.calls().is_empty());
            p.state(B, Working);
            main_list(&mut p, current);
            p.state(B, Done);
        }
        assert_eq!(p.wake().target, Target::Link(current));
    }
}

#[test]
fn codex_evidence_keeps_displaced_parents_until_their_last_live_link_closes() {
    for case in [
        "still_live",
        "earlier_sibling",
        "later_sibling",
        "multiple",
        "all_gone",
        "main_tool",
    ] {
        let (mut p, first) = with_main_link();
        if case == "earlier_sibling" {
            origin_link(&mut p, 10, Some(false));
        }
        p.state(B, Working);
        let started = p.now;
        p.advance(1);
        let intermediate = origin_link(&mut p, 11, Some(case == "multiple"));
        if case == "later_sibling" {
            origin_link(&mut p, 10, Some(false));
        }
        p.state(B, Blocked);
        let last = origin_link(&mut p, 12, None);
        if !matches!(case, "still_live" | "main_tool") {
            p.d.unlink(first, p.now);
        } else if case == "still_live" {
            assert!(list_started(&mut p, last, started).is_err());
        }
        if case != "multiple" {
            p.d.unlink(intermediate, p.now);
        }
        let blocked = !matches!(case, "all_gone" | "main_tool");
        if case == "main_tool" {
            main_list(&mut p, last);
        }
        let sent = p.post(A, "a2");
        assert_eq!(
            sent["arrives"],
            if blocked { "needs_user" } else { "after_turn" },
            "{case}"
        );
        p.state(B, Done);
        confirmed(&mut p, last, true);
        if blocked {
            assert!(p.calls().is_empty(), "{case}");
            p.state(B, Working);
            main_list(&mut p, last);
            p.state(B, Done);
        }
        start_main(&mut p, last);
    }
}

#[test]
fn codex_evidence_a_replacement_cannot_account_for_the_old_queue() {
    for case in [
        "unidentified",
        "interrupted",
        "sibling",
        "gone",
        "original_worked",
    ] {
        let (mut p, old) = with_main_link();
        p.post(A, "a2");
        p.state(B, Done);
        let id = start_main(&mut p, old);
        p.d.woken(B, id, true, p.now).unwrap();
        p.state(B, Working);
        let owner = if case == "sibling" { 10 } else { 11 };
        let new = origin_link(&mut p, owner, Some(true));
        if case == "gone" {
            p.d.unlink(new, p.now);
        } else if case == "original_worked" {
            main_list(&mut p, old);
        }
        p.state(B, if case == "interrupted" { Idle } else { Done });
        p.state(B, Working);
        if matches!(case, "unidentified" | "interrupted") {
            assert!(main_read(&mut p, old).is_err());
            assert_eq!(p.delivery(0), Delivery::Unread);
            assert_eq!(p.post(A, "a2")["arrives"], "needs_user");
            p.state(B, Done);
            assert!(p.calls().is_empty());
            p.state(B, Working);
            main_list(&mut p, new);
            p.state(B, Done);
            start_main(&mut p, new);
        } else {
            assert_eq!(main_read(&mut p, old).unwrap()["messages"][0]["id"], "m1");
        }
    }
}

#[test]
fn codex_evidence_a_new_parent_cannot_claim_the_work_of_an_unverified_one() {
    for known in [false, true] {
        let (mut p, first) = with_main_link();
        p.d.unlink(first, p.now);
        if known {
            origin_link(&mut p, 11, Some(false));
        } else {
            p.d.register(B, Codex, None, p.now).unwrap();
        }
        p.state(B, Working);
        let new = origin_link(&mut p, 12, Some(true));
        assert_eq!(p.post(A, "a2")["arrives"], "needs_user");
        p.state(B, Done);
        assert!(p.calls().is_empty());
        p.state(B, Working);
        main_list(&mut p, new);
        p.state(B, Done);
        start_main(&mut p, new);
    }
}

#[test]
fn codex_evidence_an_unverified_registration_can_still_protect_a_queued_turn() {
    for case in [
        "pending",
        "unknown",
        "failed",
        "expired",
        "claude",
        "returning",
        "check_only",
        "closed",
        "closed_claude",
    ] {
        let (mut p, old) = with_main_link();
        let prior = matches!(case, "check_only" | "closed").then(|| {
            let prior = origin_link(&mut p, 11, Some(true));
            p.state(B, Working);
            main_list(&mut p, old);
            prior
        });
        p.post(A, "a2");
        p.state(B, Done);
        let id = start_main(&mut p, old);
        if case != "unknown" {
            p.d.woken(B, id, true, p.now).unwrap();
        }
        p.state(B, Working);
        let new = match case {
            "unknown" => p.d.register(B, Codex, None, p.now).unwrap().0,
            "failed" | "expired" => {
                let new = origin_link(&mut p, 12, None);
                if case == "expired" {
                    p.advance(10_000);
                    p.sweep(Setting::All, "same");
                } else {
                    confirmed(&mut p, new, false);
                }
                new
            }
            "claude" | "closed_claude" => p.d.link(B, Claude, p.now).unwrap(),
            "check_only" => origin_link(&mut p, 11, Some(false)),
            "returning" => {
                let new = origin_link(&mut p, 12, Some(true));
                origin_link(&mut p, 10, Some(false));
                new
            }
            _ => origin_link(&mut p, 12, Some(false)),
        };
        let closed = matches!(case, "closed" | "closed_claude");
        if closed || case == "check_only" {
            p.d.unlink(new, p.now);
        }
        p.state(B, Done);
        if !closed {
            p.d.unlink(prior.unwrap_or(new), p.now);
            p.state(B, Working);
            assert!(main_read(&mut p, old).is_err(), "{case}");
            p.state(B, Done);
            let check = p.wake();
            assert_eq!(check.target, Target::Link(old));
            assert!(!p.d.go(B, check.id, "main", p.now).unwrap());
        }
        p.state(B, Working);
        assert_eq!(main_read(&mut p, old).unwrap()["messages"][0]["id"], "m1");
    }
}

#[test]
fn codex_origin_a_stale_positive_result_cannot_restore_automatic_calls() {
    for reason in ["timeout", "disconnect", "prompt", "overlap"] {
        let mut p = Pair::new(Claude, Codex);
        let checking = origin_link(&mut p, 10, None);
        match reason {
            "timeout" => p.advance(10_000),
            "disconnect" => p.d.unlink(checking, p.now),
            "prompt" => p.d.prompt(&key(B), p.now),
            _ => {
                let other = p.d.link(B, Claude, p.now).unwrap();
                p.d.unlink(other, p.now);
            }
        }
        confirmed(&mut p, checking, true);
        if reason == "prompt" {
            assert_eq!(p.list(A)["agents"], json!([]));
            assert_eq!(p.d.tabs[&key(B)].link(Codex), None);
            continue;
        }
        p.post(A, "a2");
        p.state(B, Working);
        p.state(B, Done);
        assert!(p.calls().is_empty(), "{reason}");
    }
}

#[test]
fn codex_origin_only_a_matching_unexpired_probe_can_clear_a_link() {
    let mut p = Pair::new(Claude, Codex);
    let id = origin_link(&mut p, 10, None);
    p.state(B, Done);
    assert_eq!(p.post(A, "a2")["arrives"], "now");
    p.d.checked(A, id, true, p.now);
    confirmed(&mut p, id + 1, true);
    assert!(p.calls().is_empty());
    p.advance(10_000);
    assert_eq!(p.list(A)["agents"][0]["arrives"], "needs_user");

    let next = origin_link(&mut p, 11, None);
    confirmed(&mut p, next, false);
    confirmed(&mut p, next, true);
    p.state(B, Working);
    p.state(B, Done);
    assert!(p.calls().is_empty());
}

#[test]
fn codex_origin_free_recheck_cannot_start_a_turn_for_new_messages() {
    let (mut p, first, old) = queued();
    p.d.woken(B, first.id, true, p.now).unwrap();
    p.state(B, Idle);
    let other = origin_link(&mut p, 10, Some(false));
    p.state(B, Working);
    p.state(B, Done);
    p.d.unlink(other, p.now);
    assert!(p.calls().is_empty());
    p.post(A, "a2");
    p.state(B, Working);
    p.state(B, Done);
    let check = p.wake();
    assert_eq!(check.target, Target::Link(old));
    assert_eq!(p.post(A, "a2")["arrives"], "needs_user");
    assert!(!p.d.go(B, check.id, "old", p.now).unwrap());
    assert!(p.d.messages[1..].iter().all(|m| m.called.is_none()));
    p.state(B, Working);
    p.state(B, Done);
    assert!(p.calls().is_empty());
}

#[test]
fn codex_origin_a_prompt_keeps_the_parent_history_until_the_tab_closes() {
    let (mut p, _) = with_main_link();
    p.d.prompt(&key(B), p.now);
    origin_link(&mut p, 10, Some(true));
    assert_eq!(p.d.tabs[&key(B)].link(Codex), None);
    p.d.close(&key(B), p.now);
    p.d.open(key(B), B.into(), p.now);
    let fresh = origin_link(&mut p, 10, Some(true));
    assert_eq!(p.d.tabs[&key(B)].link(Codex), Some(fresh));
}

#[test]
fn codex_origin_missing_or_excess_parents_cannot_inherit_a_ready_link() {
    for missing in [false, true] {
        let mut p = Pair::new(Claude, Codex);
        let initial = p.d.tabs[&key(B)].link(Codex).unwrap();
        let link = if missing {
            p.d.register(B, Codex, None, p.now).unwrap().0
        } else {
            for owner in 1..256 {
                let id = origin_link(&mut p, owner, Some(true));
                if owner < 255 {
                    p.d.unlink(id, p.now);
                }
            }
            assert!(p.d.tabs[&key(B)].link(Codex).is_some());
            origin_link(&mut p, 256, Some(true))
        };
        p.post(A, "a2");
        p.state(B, Working);
        p.state(B, Done);
        assert!(p.calls().is_empty());

        p.state(B, Working);
        main_list(&mut p, link);
        assert_eq!(p.d.tabs[&key(B)].link(Codex), Some(link));
        assert_eq!(
            p.post(A, "a2")["arrives"],
            if missing { "needs_user" } else { "after_turn" }
        );
        p.state(B, Done);
        assert_eq!(main_call(&mut p, link, Tool::List), Ok(Reply::Retry));
        assert_eq!(
            p.list(A)["agents"][0]["arrives"],
            if missing { "needs_user" } else { "now" }
        );
        assert!(p.calls().is_empty());
        p.advance(2_001);
        if missing {
            assert_eq!(p.post(A, "a2")["arrives"], "needs_user");
            assert!(p.calls().is_empty());
            p.state(B, Working);
            let read = main_read(&mut p, link).unwrap();
            assert_eq!(read["messages"].as_array().unwrap().len(), 3);
            let wait = wait_main(&mut p, Some(link));
            assert_eq!(p.post(A, "a2")["arrives"], "now");
            let Reply::Read(id, _) = p.poll(B, wait) else {
                panic!()
            };
            p.d.settle(id);
            // A manual-only caller still rules out a paid turn for another parent.
            main_list(&mut p, initial);
            assert_eq!(p.post(A, "a2")["arrives"], "needs_user");
            p.state(B, Done);
            assert!(p.calls().is_empty());
            p.state(B, Working);
            main_list(&mut p, initial);
            p.state(B, Done);
            start_main(&mut p, initial);
        } else {
            start_main(&mut p, link);
        }
    }
}

#[test]
fn codex_mixed_parents_need_a_new_turn_with_one_main_tool() {
    for thread in ["main", "other"] {
        let (mut p, first) = with_main_link();
        let second = origin_link(&mut p, 11, Some(true));
        p.post(A, "a2");
        p.state(B, Done);
        let stale = p.wake();
        p.state(B, Working);
        if thread == "main" {
            assert!(!p.d.go(B, stale.id, thread, p.now).unwrap());
        }
        main_call(&mut p, first, Tool::List).unwrap();
        let caller = codex(thread, Some(second), p.now);
        p.d.call(B, caller, Tool::List, p.now).unwrap();
        main_call(&mut p, first, Tool::List).unwrap();
        assert!(!p.d.go(B, stale.id, thread, p.now).unwrap());
        p.d.unlink(second, p.now);

        // Neither the last caller nor a repeated screen report identifies who finished.
        p.state(B, Working);
        p.state(B, Blocked);
        p.state(B, Working);
        p.state(B, Done);
        assert!(p.calls().is_empty());
        assert_eq!(p.delivery(0), Delivery::Unread);
        let sent = p.take(A);
        assert_eq!(sent["sent"][0]["arrives"], "needs_user");
        assert!(
            sent["sent"][0]["tell_user"]
                .as_str()
                .unwrap()
                .contains(STRINGS.get("place.secondTab"))
        );
        p.state(B, Done);
        assert!(p.calls().is_empty());
        p.advance(70_001);
        assert!(p.calls().is_empty());
        p.state(B, Working);
        p.state(B, Done);
        assert!(p.calls().is_empty());

        p.state(B, Working);
        main_call(&mut p, first, Tool::List).unwrap();
        p.state(B, Done);
        let wake = p.wake();
        assert_eq!(wake.target, Target::Link(first));
        assert!(p.d.go(B, wake.id, "main", p.now).unwrap());
        assert!(p.calls().is_empty());
    }
}

#[test]
fn codex_mixed_parents_include_a_main_tool_accepted_before_working() {
    let (mut p, first) = with_main_link();
    let second = origin_link(&mut p, 11, Some(true));
    assert!(matches!(
        main_call(&mut p, first, Tool::List),
        Ok(Reply::Result(_))
    ));
    p.state(B, Working);
    main_call(&mut p, second, Tool::List).unwrap();
    p.post(A, "a2");
    p.state(B, Done);
    assert!(p.calls().is_empty());
    assert_eq!(p.list(A)["agents"][0]["arrives"], "needs_user");
}

#[test]
fn codex_mixed_parents_exclude_siblings_and_rejected_calls() {
    let (mut p, first) = with_main_link();
    let other = origin_link(&mut p, 11, Some(true));
    p.state(B, Working);
    let expired = codex("other", Some(other), p.now);
    main_call(&mut p, first, Tool::List).unwrap();
    p.advance(5_000);
    assert!(p.d.call(B, expired, Tool::List, p.now).is_err());
    let next = origin_link(&mut p, 10, Some(false));
    main_call(&mut p, next, Tool::List).unwrap();
    origin_link(&mut p, 10, Some(false));
    p.post(A, "a2");
    p.state(B, Done);
    let wake = p.wake();
    assert_eq!(wake.target, Target::Link(next));
    assert!(p.d.go(B, wake.id, "main", p.now).unwrap());
}

fn main_list(p: &mut Pair, link: u64) {
    assert!(matches!(
        main_call(p, link, Tool::List),
        Ok(Reply::Result(_))
    ));
}

fn start_main(p: &mut Pair, link: u64) -> u64 {
    let wake = p.wake();
    assert_eq!(wake.target, Target::Link(link));
    assert!(p.d.go(B, wake.id, "main", p.now).unwrap());
    assert!(p.calls().is_empty());
    wake.id
}

fn list_started(p: &mut Pair, link: u64, started: Instant) -> Result<Reply, String> {
    p.d.call(B, codex("main", Some(link), started), Tool::List, p.now)
}

#[test]
fn codex_transition_a_retry_after_the_prompt_cannot_overtake_a_new_parent() {
    for owner in [Some(11), None, Some(10)] {
        let (mut p, one) = with_main_link();
        p.state(B, Shell);
        p.state(B, Idle);
        let started = p.now;
        assert_eq!(main_call(&mut p, one, Tool::List), Ok(Reply::Retry));
        p.advance(100);
        let two = match owner {
            Some(id) => origin_link(&mut p, id, Some(true)),
            None => link_over_owner_limit(&mut p),
        };
        p.advance(100);
        p.state(B, Working);
        let result = list_started(&mut p, one, started);
        let list = p.list(A);
        p.post(A, list["agents"][0]["to"].as_str().unwrap());
        p.state(B, Done);
        if owner == Some(10) {
            assert!(matches!(result, Ok(Reply::Result(_))));
            start_main(&mut p, one);
        } else {
            assert!(result.is_err());
            assert!(p.calls().is_empty());
            p.state(B, Working);
            main_list(&mut p, two);
            p.state(B, Done);
            start_main(&mut p, two);
        }
    }
}

#[test]
fn codex_transition_another_programs_work_cannot_consume_a_queued_turn() {
    for case in ["after_woken", "before_woken", "already_linked", "claude"] {
        let (mut p, one) = with_main_link();
        let existing = (case == "already_linked").then(|| {
            let two = origin_link(&mut p, 11, Some(true));
            p.state(B, Working);
            main_list(&mut p, one);
            two
        });
        p.post(A, "a2");
        p.state(B, Done);
        let id = start_main(&mut p, one);
        p.advance(1);
        let early = (case == "before_woken").then(|| origin_link(&mut p, 11, Some(true)));
        p.advance(1);
        p.d.woken(B, id, true, p.now).unwrap();
        p.advance(1);
        if case == "claude" {
            let other = p.d.link(B, Claude, p.now).unwrap();
            p.state(B, Working);
            p.d.unlink(other, p.now);
        } else {
            let two = existing
                .or(early)
                .unwrap_or_else(|| origin_link(&mut p, 11, Some(true)));
            let started = p.now;
            assert_eq!(main_call(&mut p, two, Tool::List), Ok(Reply::Retry));
            p.advance(100);
            p.state(B, Working);
            assert!(matches!(
                list_started(&mut p, two, started),
                Ok(Reply::Result(_))
            ));
        }
        p.state(B, Idle);
        p.state(B, Working);
        assert!(main_call(&mut p, one, Tool::List).is_err(), "{case}");
        p.post(A, "a2");
        p.state(B, Done);
        // A lone paused parent may still receive a free check.
        for wake in p.calls() {
            assert!(!p.d.go(B, wake.id, "main", p.now).unwrap());
        }
    }
}

#[test]
fn codex_transition_working_alone_does_not_identify_the_queued_conversation() {
    for (source, end) in [
        ("other_parent", Done),
        ("other_thread", Idle),
        ("unlinked", Error),
    ] {
        let (mut p, one) = with_main_link();
        p.post(A, "a2");
        p.state(B, Done);
        let id = start_main(&mut p, one);
        if source == "unlinked" {
            p.advance(30_000);
        } else {
            p.d.woken(B, id, true, p.now).unwrap();
        }
        p.state(B, Working);
        p.state(B, Blocked);
        let caller = match source {
            "other_parent" => codex("main", Some(origin_link(&mut p, 11, Some(true))), p.now),
            "other_thread" => codex("next", Some(one), p.now),
            _ => codex("main", None, p.now),
        };
        assert!(matches!(
            p.d.call(B, caller, Tool::List, p.now),
            Ok(Reply::Result(_))
        ));
        p.state(B, end);
        p.state(B, Working);
        assert!(main_read(&mut p, one).is_err(), "{source}");
        assert_eq!(p.delivery(0), Delivery::Unread);
        if source == "other_parent" {
            p.post(A, "a2");
            p.state(B, Done);
            assert!(p.calls().is_empty());
            p.state(B, Working);
        }
        let manual = user_main(Some(one), p.now);
        assert!(matches!(
            p.d.call(B, manual, Tool::List, p.now),
            Ok(Reply::Result(_))
        ));
    }
}

#[test]
fn codex_transition_only_a_matching_tool_after_fresh_work_consumes_the_queue() {
    for landed in ["before_work", "during_work", "not_yet"] {
        let (mut p, first, link) = queued();
        if landed == "before_work" {
            p.d.woken(B, first.id, true, p.now).unwrap();
        }
        p.state(B, Working);
        if landed == "during_work" {
            p.d.woken(B, first.id, true, p.now).unwrap();
        }
        let caller = |thread| codex(thread, Some(link), p.now);
        p.d.call(B, caller("old"), Tool::List, p.now).unwrap();
        p.d.call(B, caller("next"), Tool::List, p.now).unwrap();
        let result = p.d.call(B, caller("old"), Tool::List, p.now);
        assert_eq!(result.is_ok(), landed == "before_work");
    }
}

#[test]
fn codex_transition_a_sibling_or_an_expired_retry_does_not_displace_the_queued_turn() {
    for sibling in [true, false] {
        let (mut p, one) = with_main_link();
        let old = (!sibling).then(|| origin_link(&mut p, 11, Some(true)));
        p.state(B, Working);
        main_list(&mut p, one);
        p.post(A, "a2");
        p.state(B, Done);
        let id = start_main(&mut p, one);
        p.d.woken(B, id, true, p.now).unwrap();
        let other = old.unwrap_or_else(|| origin_link(&mut p, 10, Some(true)));
        assert_eq!(main_call(&mut p, other, Tool::List), Ok(Reply::Retry));
        if !sibling {
            p.advance(2_001);
        }
        p.state(B, Working);
        origin_link(&mut p, 10, Some(false));
        assert_eq!(main_read(&mut p, one).unwrap()["messages"][0]["id"], "m1");
    }
}

#[test]
fn codex_transition_a_call_before_working_survives_a_handoff_through_claude() {
    let (mut p, one) = with_main_link();
    main_list(&mut p, one);
    p.d.unlink(one, p.now);
    let claude = p.d.link(B, Claude, p.now).unwrap();
    p.state(B, Working);
    p.d.unlink(claude, p.now);
    let two = origin_link(&mut p, 11, Some(true));
    main_list(&mut p, two);
    let list = p.list(A);
    p.post(A, list["agents"][0]["to"].as_str().unwrap());
    p.state(B, Done);
    assert!(p.calls().is_empty());
    p.state(B, Working);
    main_list(&mut p, two);
    p.state(B, Done);
    start_main(&mut p, two);
}

#[test]
fn codex_transition_each_parent_waits_for_working_on_its_own_deadline() {
    for (delay, third) in [(2_500, false), (2_000, false), (2_500, true), (3_001, true)] {
        let (mut p, one) = with_main_link();
        let middle = third.then(|| origin_link(&mut p, 12, Some(true)));
        let two = origin_link(&mut p, 11, Some(true));
        p.state(B, Idle);
        assert_eq!(main_call(&mut p, one, Tool::List), Ok(Reply::Retry));
        p.advance(1_000);
        if let Some(link) = middle {
            assert_eq!(main_call(&mut p, link, Tool::List), Ok(Reply::Retry));
        }
        p.advance(500);
        let started = p.now;
        assert_eq!(main_call(&mut p, two, Tool::List), Ok(Reply::Retry));
        p.advance(delay - 1_500);
        p.state(B, Working);
        assert!(matches!(
            list_started(&mut p, two, started),
            Ok(Reply::Result(_))
        ));
        p.post(A, "a2");
        p.state(B, Done);
        let last_other_deadline = if third { 3_000 } else { 2_000 };
        if delay <= last_other_deadline {
            assert!(p.calls().is_empty());
        } else {
            start_main(&mut p, two);
        }
    }
}

#[test]
fn codex_transition_retries_without_working_only_delay_the_next_done() {
    let (mut p, one) = with_main_link();
    let two = origin_link(&mut p, 11, Some(true));
    p.state(B, Idle);
    assert_eq!(main_call(&mut p, one, Tool::List), Ok(Reply::Retry));
    p.advance(1_500);
    assert_eq!(main_call(&mut p, two, Tool::List), Ok(Reply::Retry));
    p.post(A, "a2");
    p.state(B, Done);
    assert!(p.calls().is_empty());
    p.advance(2_001);
    start_main(&mut p, two);
}

#[test]
fn codex_transition_done_without_working_does_not_keep_a_previous_caller_forever() {
    let (mut p, one) = with_main_link();
    main_list(&mut p, one);
    p.state(B, Done);
    p.advance(6_000);
    p.d.unlink(one, p.now);
    let two = origin_link(&mut p, 11, Some(true));
    p.state(B, Working);
    main_list(&mut p, two);
    p.post(A, "a2");
    p.state(B, Done);
    start_main(&mut p, two);
}

#[test]
fn codex_transition_idle_does_not_hide_two_recent_callers_before_working() {
    let (mut p, one) = with_main_link();
    let two = origin_link(&mut p, 11, Some(true));
    main_list(&mut p, one);
    main_list(&mut p, two);
    p.state(B, Idle);
    p.advance(1_000);
    p.state(B, Working);
    main_list(&mut p, two);
    p.post(A, "a2");
    p.state(B, Done);
    assert!(p.calls().is_empty());
}

#[test]
fn codex_transition_two_accepted_tools_before_idle_still_need_a_new_main_tool() {
    let (mut p, one) = with_main_link();
    let two = origin_link(&mut p, 11, Some(true));
    main_list(&mut p, one);
    main_list(&mut p, two);
    p.state(B, Idle);
    p.advance(2_001);
    p.state(B, Working);
    p.post(A, "a2");
    p.state(B, Done);
    assert!(p.calls().is_empty());
    p.state(B, Working);
    main_list(&mut p, two);
    p.state(B, Done);
    start_main(&mut p, two);
}

#[test]
fn codex_transition_only_a_call_received_after_overlap_can_resume_the_main() {
    for case in ["before", "at", "after", "two_claudes", "sibling"] {
        let (mut p, one) = with_main_link();
        let last = if case == "sibling" {
            origin_link(&mut p, 10, Some(false))
        } else {
            p.d.link(B, Claude, p.now).unwrap()
        };
        p.state(B, Working);
        if case == "two_claudes" {
            let extra = p.d.link(B, Claude, p.now).unwrap();
            p.d.unlink(extra, p.now);
        }
        let before = p.now;
        p.advance(1);
        p.d.unlink(last, p.now);
        let at = p.now;
        p.advance(1);
        let started = match case {
            "at" => at,
            "after" => p.now,
            _ => before,
        };
        let result = list_started(&mut p, one, started);
        p.post(A, "a2");
        p.state(B, Done);
        if matches!(case, "before" | "two_claudes") {
            assert!(result.is_err());
            assert!(p.calls().is_empty());
        } else {
            assert!(matches!(result, Ok(Reply::Result(_))));
            start_main(&mut p, one);
        }
    }
}

fn unlinked_list(p: &mut Pair, thread: &str, link: Option<u64>) {
    let caller = codex(thread, link, p.now);
    assert!(matches!(
        p.d.call(B, caller, Tool::List, p.now),
        Ok(Reply::Result(_))
    ));
}

#[test]
fn codex_unlinked_calls_need_a_known_main_in_a_new_turn() {
    for case in [
        "none",
        "other_tab",
        "known_first",
        "known_last",
        "twice",
        "new_thread",
        "late_link",
    ] {
        let mut p = Pair::new(Codex, Codex);
        let mut main = p.d.tabs[&key(B)].link(Codex).unwrap();
        let foreign = p.d.tabs[&key(A)].link(Codex).unwrap();
        p.state(B, Working);
        if matches!(case, "known_first" | "new_thread") {
            main_list(&mut p, main);
        }
        let thread = if case == "new_thread" {
            "other"
        } else {
            "main"
        };
        unlinked_list(&mut p, thread, (case == "other_tab").then_some(foreign));
        p.state(B, Blocked);
        p.state(B, Working);
        match case {
            "known_last" => main_list(&mut p, main),
            "twice" => unlinked_list(&mut p, thread, None),
            "late_link" => {
                p.d.unlink(main, p.now);
                main = origin_link(&mut p, 11, Some(true));
                main_list(&mut p, main);
            }
            _ => {}
        }
        let sent = p.post(A, "a2");
        p.state(B, Done);
        assert!(p.calls().is_empty(), "{case}");
        assert_eq!(sent["arrives"], "needs_user");
        assert!(sent["tell_user"].is_string());
        p.state(B, Working);
        p.state(B, Done);
        assert!(p.calls().is_empty());
        p.state(B, Working);
        main_list(&mut p, main);
        p.state(B, Done);
        start_main(&mut p, main);
    }
}

#[test]
fn codex_unlinked_tools_can_exchange_messages_without_waking_a_suspended_program() {
    let (mut p, _) = with_main_link();
    p.d.prompt(&key(B), p.now);
    p.state(B, Working);
    unlinked_list(&mut p, "main", None);
    p.post(A, "a3");
    let caller = |now| codex("main", None, now);
    let read = Tool::Read { wait_seconds: 0 };
    let Reply::Read(id, result) = p.d.call(B, caller(p.now), read, p.now).unwrap() else {
        panic!()
    };
    assert_eq!(result["messages"][0]["id"], "m1");
    p.d.settle(id);
    let answer = Tool::Send {
        to: "m1",
        text: STRINGS.get("payload.reply"),
        time: stamp(),
        priority: Priority::Normal,
    };
    p.d.call(B, caller(p.now), answer, p.now).unwrap();
    assert_eq!(
        p.take(A)["messages"][0]["text"],
        STRINGS.get("payload.reply")
    );
    p.post(A, "a3");
    p.state(B, Done);
    assert!(p.calls().is_empty());
    assert_eq!(p.list(A)["agents"][0]["arrives"], "needs_user");
}

#[test]
fn codex_unlinked_call_cannot_resume_the_previous_lookup() {
    let (mut p, wake) = looking();
    p.state(B, Working);
    unlinked_list(&mut p, "main", None);
    assert!(!p.d.go(B, wake.id, "main", p.now).unwrap());
    p.state(B, Done);
    assert!(p.calls().is_empty());
    assert!(p.d.messages[0].called.is_none());
}

#[test]
fn codex_cross_recheck_recovers_the_only_remaining_parent_after_mixed_tools() {
    for scenario in ["alone", "sibling", "disconnect_after_done"] {
        let (mut p, first) = with_main_link();
        let second = origin_link(&mut p, 11, Some(true));
        p.post(A, "a2");
        p.state(B, Done);
        let initial = start_main(&mut p, second);
        // Before queue finishes, the other parent can already be on screen.
        p.advance(1_000);
        p.state(B, Working);
        main_list(&mut p, first);
        assert!(main_call(&mut p, second, Tool::List).is_err());
        let user = user_main(Some(second), p.now);
        assert!(matches!(
            p.d.call(B, user, Tool::List, p.now),
            Ok(Reply::Result(_))
        ));
        p.d.woken(B, initial, true, p.now).unwrap();
        p.state(B, Idle);
        if scenario == "sibling" {
            origin_link(&mut p, 11, Some(false));
        }
        if scenario != "disconnect_after_done" {
            p.d.unlink(first, p.now);
        }
        p.post(A, "a2");
        p.state(B, Working);
        assert!(main_call(&mut p, second, Tool::List).is_err());
        p.state(B, Done);
        if scenario == "disconnect_after_done" {
            assert!(p.calls().is_empty());
            p.d.unlink(first, p.now);
            assert!(p.calls().is_empty());
            p.state(B, Working);
            assert!(main_call(&mut p, second, Tool::List).is_err());
            p.state(B, Done);
        }
        let check = p.wake();
        assert_eq!(check.target, Target::Link(second));
        assert!(!p.d.go(B, check.id, "main", p.now).unwrap());
        assert!(p.calls().is_empty());
        assert!(p.d.messages[1].called.is_none());
        p.state(B, Working);
        main_list(&mut p, second);
        p.state(B, Done);
        let next = start_main(&mut p, second);
        assert_eq!(p.d.messages[0].called.unwrap().attempt, initial);
        assert_eq!(p.d.messages[1].called.unwrap().attempt, next);
    }
}

#[test]
fn codex_cross_a_new_registration_cannot_claim_the_callers_done() {
    for confirmation in ["inline", "before_done", "after_done"] {
        for caller in ["working", "disconnected", "before_working"] {
            let (mut p, first) = with_main_link();
            if caller != "before_working" {
                p.state(B, Working);
            }
            main_list(&mut p, first);
            if caller == "disconnected" {
                p.d.unlink(first, p.now);
            }
            p.state(B, Working);
            let second = origin_link(&mut p, 11, (confirmation == "inline").then_some(true));
            if confirmation == "before_done" {
                confirmed(&mut p, second, true);
            }
            let sent = p.post(A, "a2");
            p.state(B, Blocked);
            p.state(B, Working);
            p.state(B, Done);
            assert!(p.calls().is_empty(), "{confirmation}, {caller}");
            if confirmation == "after_done" {
                confirmed(&mut p, second, true);
                assert!(p.calls().is_empty());
            }
            assert_eq!(sent["arrives"], "needs_user");
            assert!(sent["tell_user"].is_string());
            assert_eq!(p.list(A)["agents"][0]["arrives"], "needs_user");
            p.state(B, Working);
            main_list(&mut p, second);
            p.state(B, Done);
            start_main(&mut p, second);
        }
    }
}

#[test]
fn codex_cross_a_disconnected_callers_done_cannot_recheck_another_parent() {
    let (mut p, first) = with_main_link();
    let second = origin_link(&mut p, 11, Some(true));
    p.post(A, "a2");
    p.state(B, Done);
    let initial = start_main(&mut p, second);
    p.d.woken(B, initial, true, p.now).unwrap();
    p.state(B, Idle);
    p.state(B, Working);
    main_list(&mut p, first);
    p.d.unlink(first, p.now);
    p.state(B, Done);
    assert!(p.calls().is_empty());
    p.state(B, Working);
    p.state(B, Done);
    let check = p.wake();
    assert_eq!(check.target, Target::Link(second));
    assert!(!p.d.go(B, check.id, "main", p.now).unwrap());
}

#[test]
fn codex_cross_the_same_caller_can_reclaim_the_turn_or_idle_can_end_it() {
    for idle in [false, true] {
        let (mut p, first) = with_main_link();
        p.state(B, Working);
        main_list(&mut p, first);
        let second = origin_link(&mut p, 11, Some(true));
        assert_eq!(p.post(A, "a2")["arrives"], "needs_user");
        if idle {
            p.state(B, Idle);
            p.state(B, Working);
            p.state(B, Done);
            assert!(p.calls().is_empty());
            p.state(B, Working);
            main_list(&mut p, second);
        } else {
            main_list(&mut p, first);
        }
        assert_eq!(p.list(A)["agents"][0]["arrives"], "after_turn");
        p.state(B, Done);
        start_main(&mut p, if idle { second } else { first });
    }
}

fn landed_main() -> (Pair, u64) {
    let (mut p, main) = with_main_link();
    p.post(A, "a2");
    p.state(B, Done);
    let wake = p.wake();
    assert_eq!(wake.target, Target::Link(main));
    assert!(p.d.go(B, wake.id, "main", p.now).unwrap());
    p.d.woken(B, wake.id, true, p.now).unwrap();
    (p, main)
}

fn queued_main() -> (Pair, u64) {
    let (mut p, main) = landed_main();
    p.state(B, Idle);
    (p, main)
}

fn replace_and_disconnect(p: &mut Pair) {
    let other = origin_link(p, 11, Some(true));
    p.d.unlink(other, p.now);
}

fn user_main(link: Option<u64>, started: Instant) -> Caller<'static> {
    Caller::Codex {
        thread: "main",
        started,
        link,
        user_turn: true,
    }
}

#[test]
fn codex_boundary_a_negative_probe_keeps_the_parent_for_later_user_turns() {
    let mut p = Pair::new(Claude, Codex);
    let main = origin_link(&mut p, 10, None);
    confirmed(&mut p, main, false);
    p.state(B, Working);
    assert_eq!(p.post(A, "a2")["arrives"], "needs_user");
    main_list(&mut p, main);
    p.state(B, Done);
    let id = start_main(&mut p, main);
    p.d.woken(B, id, true, p.now).unwrap();
    p.state(B, Idle);
    let sibling = origin_link(&mut p, 10, None);
    p.state(B, Working);
    assert!(main_read(&mut p, sibling).is_err());
    let caller = user_main(Some(sibling), p.now);
    assert!(matches!(
        p.d.call(B, caller, Tool::List, p.now),
        Ok(Reply::Result(_))
    ));
    assert!(main_read(&mut p, main).is_err());
    assert_eq!(p.delivery(0), Delivery::Unread);
}

#[test]
fn codex_evidence_a_user_turn_does_not_consume_the_queue() {
    for end in [Done, Idle, Error] {
        let (mut p, main) = with_main_link();
        p.post(A, "a2");
        p.state(B, Done);
        let id = start_main(&mut p, main);
        p.d.woken(B, id, true, p.now).unwrap();
        p.state(B, Working);
        let user = user_main(Some(main), p.now);
        assert!(matches!(
            p.d.call(B, user, Tool::List, p.now),
            Ok(Reply::Result(_))
        ));
        p.state(B, end);
        p.state(B, Working);
        assert!(main_read(&mut p, main).is_err());
        assert_eq!(p.delivery(0), Delivery::Unread);
        p.state(B, Done);
        let check = p.wake();
        assert!(!p.d.go(B, check.id, "main", p.now).unwrap());
        p.state(B, Working);
        assert_eq!(main_read(&mut p, main).unwrap()["messages"][0]["id"], "m1");
    }
}

#[test]
fn codex_evidence_a_manual_turn_still_needs_a_later_start_after_confirmation() {
    for known in [false, true] {
        let (mut p, mut link) = with_main_link();
        if !known {
            link = link_over_owner_limit(&mut p);
            p.state(B, Working);
            main_list(&mut p, link);
        }
        p.post(A, "a2");
        p.state(B, Done);
        let id = start_main(&mut p, link);
        p.d.woken(B, id, true, p.now).unwrap();
        p.state(B, Working);
        for _ in 0..2 {
            let user = user_main(Some(link), p.now);
            assert!(matches!(
                p.d.call(B, user, Tool::List, p.now),
                Ok(Reply::Result(_))
            ));
        }
        if known {
            p.state(B, Done);
            let check = p.wake();
            assert!(!p.d.go(B, check.id, "main", p.now).unwrap());
        }
        p.state(B, Idle);
        p.state(B, Working);
        assert!(main_read(&mut p, link).is_err());
    }
}

#[test]
fn codex_evidence_a_late_confirmation_needs_the_current_work_to_match() {
    for switched in [true, false] {
        let (mut p, link) = queued_main();
        p.state(B, Working);
        p.state(B, Done);
        let check = p.wake();
        p.state(B, Working);
        assert!(!p.d.go(B, check.id, "main", p.now).unwrap());
        if switched {
            let call = codex("next", Some(link), p.now);
            p.d.call(B, call, Tool::List, p.now).unwrap();
            assert!(main_read(&mut p, link).is_err());
            assert_eq!(p.delivery(0), Delivery::Unread);
        } else {
            assert_eq!(main_read(&mut p, link).unwrap()["messages"][0]["id"], "m1");
        }
    }
}

#[test]
fn codex_lock_a_user_call_overtaken_by_a_link_change_still_identifies_manual_work() {
    for (busy, end) in [(true, Idle), (true, Done), (false, Done)] {
        let (mut p, link) = landed_main();
        if busy {
            p.state(B, Working);
        }
        p.advance(1);
        let user = user_main(Some(link), p.now);
        p.advance(1);
        replace_and_disconnect(&mut p);
        assert_eq!(
            p.d.call(B, user, Tool::List, p.now).unwrap_err(),
            OFF_SCREEN
        );
        if !busy {
            p.state(B, Working);
        }
        p.state(B, end);
        if !busy {
            // Confirmation alone cannot account for a queued turn.
            let check = p.wake();
            assert!(!p.d.go(B, check.id, "main", p.now).unwrap());
            p.state(B, Idle);
        }
        p.state(B, Working);
        assert!(main_read(&mut p, link).is_err());
        assert_eq!(p.delivery(0), Delivery::Unread);
        p.state(B, Done);
        let check = p.wake();
        assert!(!p.d.go(B, check.id, "main", p.now).unwrap());
        assert!(p.calls().is_empty());
        p.state(B, Working);
        assert_eq!(main_read(&mut p, link).unwrap()["messages"][0]["id"], "m1");
    }
}

#[test]
fn codex_lock_a_user_call_at_the_screen_deadline_still_counts() {
    for (manual, delay) in [(true, 2_000), (true, 2_001), (false, 2_000)] {
        let (mut p, link) = landed_main();
        let caller = if manual {
            user_main(Some(link), p.now)
        } else {
            codex("main", Some(link), p.now)
        };
        p.advance(delay);
        let error = p.d.call(B, caller, Tool::List, p.now).unwrap_err();
        assert!(error.contains(STRINGS.get("errors.offScreen")));
        p.state(B, Working);
        p.state(B, Done);
        p.state(B, Working);
        if manual && delay == 2_000 {
            assert!(main_read(&mut p, link).is_err());
            let user = user_main(Some(link), p.now);
            p.d.call(B, user, Tool::List, p.now).unwrap();
            assert!(main_read(&mut p, link).is_err());
        } else {
            main_list(&mut p, link);
        }
    }
}

#[test]
fn codex_retry_a_user_call_before_work_does_not_consume_the_queue() {
    for delay in [0, 2_000, 2_001] {
        let (mut p, link) = with_main_link();
        p.post(A, "a2");
        p.state(B, Done);
        let start = start_main(&mut p, link);
        p.d.woken(B, start, true, p.now).unwrap();
        let user = user_main(Some(link), p.now);
        assert_eq!(p.d.call(B, user, Tool::List, p.now), Ok(Reply::Retry));
        p.advance(delay);
        p.state(B, Working);
        p.advance(3_000);
        p.state(B, Blocked);
        // Esc before the manual call can retry.
        p.state(B, Idle);
        p.state(B, Working);
        if delay > 2_000 {
            main_list(&mut p, link);
            continue;
        }
        assert!(main_read(&mut p, link).is_err());
        assert_eq!(p.delivery(0), Delivery::Unread);
        p.state(B, Done);
        let check = p.wake();
        assert!(!p.d.go(B, check.id, "main", p.now).unwrap());
        p.state(B, Working);
        assert_eq!(main_read(&mut p, link).unwrap()["messages"][0]["id"], "m1");
    }
}

#[test]
fn codex_retry_a_late_check_cannot_consume_a_manual_start() {
    let (mut p, link) = queued_main();
    replace_and_disconnect(&mut p);
    p.state(B, Working);
    p.state(B, Done);
    let check = p.wake();
    let user = user_main(Some(link), p.now);
    assert_eq!(p.d.call(B, user, Tool::List, p.now), Ok(Reply::Retry));
    p.state(B, Working);
    assert!(p.d.looking(B, check.id, p.now));
    assert!(!p.d.go(B, check.id, "main", p.now).unwrap());
    assert!(main_read(&mut p, link).is_err());
    p.state(B, Done);
    let fresh = p.wake();
    assert!(!p.d.go(B, fresh.id, "main", p.now).unwrap());
    p.state(B, Idle);
    p.state(B, Working);
    assert!(main_read(&mut p, link).is_err());
}

fn queued_without_owner() -> (Pair, u64) {
    let (mut p, _) = with_main_link();
    let link = link_over_owner_limit(&mut p);
    p.state(B, Working);
    main_list(&mut p, link);
    p.post(A, "a2");
    p.state(B, Done);
    let start = start_main(&mut p, link);
    p.d.woken(B, start, true, p.now).unwrap();
    (p, link)
}

#[test]
fn codex_ambiguous_parent_cannot_read_or_send_for_a_guarded_thread() {
    for exhausted in [false, true] {
        let (mut p, old) = queued_main();
        p.d.unlink(old, p.now);
        let new = if exhausted {
            for owner in 20..20 + CODEX_OWNERS as u64 {
                let link = origin_link(&mut p, owner, Some(true));
                p.d.unlink(link, p.now);
            }
            origin_link(&mut p, 999, Some(true))
        } else {
            p.d.register(B, Codex, None, p.now).unwrap().0
        };
        p.state(B, Working);
        let error = main_read(&mut p, new).unwrap_err();
        assert!(
            error.contains(STRINGS.get("errors.cannotTell"))
                && error.contains(STRINGS.get("errors.doNotRetry"))
        );
        let send = Tool::Send {
            to: "a1",
            text: STRINGS.get("payload.early"),
            time: stamp(),
            priority: Priority::Normal,
        };
        assert_eq!(main_call(&mut p, new, send).unwrap_err(), error);
        let user = user_main(Some(new), p.now);
        assert_eq!(p.d.call(B, user, Tool::List, p.now).unwrap_err(), error);
        assert_eq!(p.delivery(0), Delivery::Unread);
        assert_eq!(p.d.messages.len(), 1);
        assert_eq!(p.d.tabs[&key(B)].sent, 0);
    }
}

#[test]
fn codex_ambiguous_parent_cannot_take_a_turn_that_is_still_starting() {
    for manual in [false, true] {
        let (mut p, main) = landed_main();
        p.state(B, Working);
        let other = p.d.register(B, Codex, None, p.now).unwrap().0;
        let caller = if manual {
            user_main(Some(other), p.now)
        } else {
            codex("main", Some(other), p.now)
        };
        assert!(p.d.call(B, caller, Tool::List, p.now).is_err());
        if manual {
            // The user may have started this work in the original program.
            assert_eq!(main_read(&mut p, main).unwrap_err(), OFF_SCREEN);
            assert_eq!(p.delivery(0), Delivery::Unread);
        } else {
            assert_eq!(main_read(&mut p, main).unwrap()["messages"][0]["id"], "m1");
        }
    }
}

#[test]
fn codex_wait_checks_queue_ambiguity_when_the_link_arrives() {
    for (known_queue, known_reader, manual) in [
        (true, false, false),
        (true, false, true),
        (true, true, false),
        (false, true, false),
        (false, true, true),
    ] {
        let (mut p, _) = if known_queue {
            landed_main()
        } else {
            queued_without_owner()
        };
        p.sweep(Setting::Group, "different");
        p.sweep(Setting::Group, "same");
        p.state(B, Working);
        let caller = if manual {
            user_main(None, p.now)
        } else {
            codex("main", None, p.now)
        };
        let read = Tool::Read { wait_seconds: 100 };
        let Ok(Reply::Wait(id)) = p.d.call_with_client(B, caller, read, Some(1), p.now) else {
            panic!()
        };
        if known_reader {
            register_reader(&mut p, 1, 10);
        } else {
            p.d.register_with_client(B, Codex, None, Some(1), p.now)
                .unwrap();
        }
        p.post(A, "a2");
        let result = p.d.poll(B, id, p.now);
        if known_reader && (known_queue || manual) {
            assert!(matches!(result, Ok(Reply::Read(..))));
        } else {
            assert_eq!(result.unwrap_err(), ENDED);
            assert_eq!(p.delivery(1), Delivery::Unread);
        }
    }
}

#[test]
fn codex_wait_an_ambiguous_reader_cannot_displace_an_earlier_main() {
    let (mut p, main) = with_main_link();
    p.post(A, "a2");
    p.state(B, Done);
    let wake = start_main(&mut p, main);
    p.sweep(Setting::Group, "different");
    p.sweep(Setting::Group, "same");
    p.state(B, Working);
    p.d.woken(B, wake, true, p.now).unwrap();
    let valid = wait_main(&mut p, Some(main));
    let other = unlinked_wait(&mut p, 1);
    p.d.register_with_client(B, Codex, None, Some(1), p.now)
        .unwrap();
    p.post(A, "a2");
    assert_eq!(p.d.poll(B, other, p.now).unwrap_err(), ENDED);
    assert!(matches!(p.poll(B, valid), Reply::Read(..)));
}

#[test]
fn codex_ambiguous_parent_keeps_each_unconfirmed_attempt_after_disconnect() {
    let (mut p, _) = with_main_link();
    let old = link_over_owner_limit(&mut p);
    p.state(B, Working);
    main_list(&mut p, old);
    p.post(A, "a2");
    p.state(B, Done);
    let first = start_main(&mut p, old);
    p.state(B, Working);
    p.post(A, "a2");
    p.state(B, Done);
    let second = start_main(&mut p, old);
    p.d.unlink(old, p.now);
    let known = origin_link(&mut p, 11, Some(true));
    p.state(B, Working);
    p.d.woken(B, second, false, p.now).unwrap();
    assert!(main_read(&mut p, known).is_err());
    p.d.woken(B, first, false, p.now).unwrap();
    assert_eq!(
        main_read(&mut p, known).unwrap()["messages"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn codex_ambiguous_parent_after_disconnect_requires_a_known_user_turn() {
    let (mut p, old) = queued_without_owner();
    p.d.unlink(old, p.now);
    let other = p.d.register(B, Codex, None, p.now).unwrap().0;
    p.state(B, Working);
    assert!(main_read(&mut p, other).is_err());
    let known = origin_link(&mut p, 11, Some(true));
    assert!(main_read(&mut p, known).is_err());
    let user = user_main(Some(known), p.now);
    let tool = Tool::Read { wait_seconds: 0 };
    let Reply::Read(id, v) = p.d.call(B, user, tool, p.now).unwrap() else {
        panic!()
    };
    assert_eq!(v["messages"][0]["id"], "m1");
    p.d.settle(id);
    assert!(main_call(&mut p, known, Tool::List).is_err());
}

#[test]
fn codex_ambiguous_parent_blocks_paid_starts_including_late_arrivals() {
    let (mut p, old) = queued_without_owner();
    p.d.unlink(old, p.now);
    let known = origin_link(&mut p, 11, Some(true));
    for late in [false, true] {
        p.state(B, Working);
        p.state(B, Done);
        if !late {
            p.post(A, "a2");
        }
        let w = p.wake();
        assert_eq!(w.target, Target::Link(known));
        if late {
            p.post(A, "a2");
        }
        assert!(!p.d.go(B, w.id, "main", p.now).unwrap());
        assert!(p.d.messages.last().unwrap().called.is_none());
        assert_eq!(p.list(A)["agents"][0]["arrives"], "needs_user");
        assert!(p.calls().is_empty());
        if !late {
            // A different conversation can start. Its free check on the
            // next Done must not start the ambiguous conversation either.
            p.state(B, Working);
            p.state(B, Done);
            let fresh = p.wake();
            assert!(p.d.go(B, fresh.id, "other", p.now).unwrap());
            p.d.woken(B, fresh.id, true, p.now).unwrap();
            p.state(B, Idle);
        }
    }
}

#[test]
fn codex_retry_a_guarded_user_call_does_not_consume_the_queue() {
    for checking in [false, true] {
        for delay in [None, Some(2_000), Some(2_001)] {
            let (mut p, link) = queued_without_owner();
            p.state(B, Idle);
            let check = checking.then(|| {
                p.state(B, Working);
                p.state(B, Done);
                p.wake()
            });
            if delay.is_none() {
                p.state(B, Working);
            }
            let user = user_main(Some(link), p.now);
            let result = p.d.call(B, user, Tool::List, p.now);
            if checking {
                assert_eq!(result, Ok(Reply::Retry));
            } else {
                assert_eq!(result.unwrap_err(), OFF_SCREEN);
            }
            if let Some(ms) = delay {
                p.advance(ms);
                p.state(B, Working);
            }
            if let Some(check) = check {
                assert!(p.d.looking(B, check.id, p.now));
                assert!(!p.d.go(B, check.id, "main", p.now).unwrap());
                p.state(B, Done);
            } else {
                p.state(B, Done);
                let check = p.wake();
                assert!(!p.d.go(B, check.id, "main", p.now).unwrap());
            }
            p.state(B, Idle);
            p.state(B, Working);
            if delay != Some(2_001) {
                assert!(main_read(&mut p, link).is_err());
                assert_eq!(p.delivery(0), Delivery::Unread);
                p.state(B, Done);
                let fresh = p.wake();
                assert!(!p.d.go(B, fresh.id, "main", p.now).unwrap());
                p.state(B, Working);
            }
            assert_eq!(main_read(&mut p, link).unwrap()["messages"][0]["id"], "m1");
        }
    }
}

#[test]
fn codex_retry_a_user_call_on_a_link_without_an_owner_can_still_resume() {
    let (mut p, link) = queued_without_owner();
    let started = p.now;
    let user = || user_main(Some(link), started);
    assert_eq!(p.d.call(B, user(), Tool::List, p.now), Ok(Reply::Retry));
    p.state(B, Working);
    p.d.call(B, user(), Tool::List, p.now).unwrap();
    p.state(B, Idle);
    p.state(B, Working);
    assert!(main_read(&mut p, link).is_err());
}

#[test]
fn codex_user_turn_can_resume_on_either_link_without_clearing_the_guard() {
    for sibling in [false, true] {
        let (mut p, first) = queued_main();
        let second = origin_link(&mut p, 10, Some(false));
        let link = if sibling { second } else { first };
        let started = p.now;
        let user = || user_main(Some(link), started);
        assert_eq!(p.d.call(B, user(), Tool::List, p.now), Ok(Reply::Retry));
        p.advance(2_000);
        p.state(B, Working);
        assert!(matches!(
            p.d.call(B, user(), Tool::List, p.now),
            Ok(Reply::Result(_))
        ));
        for id in [first, second] {
            assert!(main_read(&mut p, id).is_err());
        }
        assert_eq!(p.delivery(0), Delivery::Unread);
        p.state(B, Done);
        let check = p.wake();
        assert_eq!(check.target, Target::Link(link));
        assert!(!p.d.go(B, check.id, "main", p.now).unwrap());
        assert!(p.calls().is_empty());
        p.state(B, Working);
        assert_eq!(main_read(&mut p, first).unwrap()["messages"][0]["id"], "m1");
    }
}

#[test]
fn codex_user_turn_requests_a_new_check_only_on_the_next_done() {
    for other in [false, true] {
        let (mut p, link) = queued_main();
        p.state(B, Working);
        p.state(B, Done);
        let old = p.wake();
        if other {
            assert!(!p.d.go(B, old.id, "other", p.now).unwrap());
        }
        p.state(B, Working);
        let caller = user_main(Some(link), p.now);
        assert!(matches!(
            p.d.call(B, caller, Tool::List, p.now),
            Ok(Reply::Result(_))
        ));
        assert!(!p.d.looking(B, old.id, p.now));
        assert!(!p.d.go(B, old.id, "main", p.now).unwrap());
        assert!(p.calls().is_empty());
        // No refused tool is needed to request this check.
        p.state(B, Done);
        let fresh = p.wake();
        assert_ne!(fresh.id, old.id);
        assert!(!p.d.go(B, fresh.id, "main", p.now).unwrap());
        assert!(p.calls().is_empty());
    }
}

#[test]
fn codex_user_turn_still_requires_a_known_parent_for_a_guarded_thread() {
    let (mut p, _) = with_main_link();
    let unknown = link_over_owner_limit(&mut p);
    p.state(B, Working);
    main_list(&mut p, unknown);
    p.post(A, "a2");
    p.state(B, Done);
    let id = start_main(&mut p, unknown);
    p.d.woken(B, id, true, p.now).unwrap();
    p.state(B, Idle);
    p.state(B, Working);
    for link in [None, Some(u64::MAX), Some(unknown)] {
        assert!(
            p.d.call(B, user_main(link, p.now), Tool::List, p.now)
                .is_err()
        );
    }
}

#[test]
fn codex_user_turn_still_requires_a_current_screen_report() {
    for case in ["off_screen", "late_screen", "reset", "expired"] {
        let (mut p, link) = queued_main();
        let caller = user_main(Some(link), p.now);
        match case {
            "off_screen" => p.advance(2_000),
            "late_screen" => {
                p.advance(2_001);
                p.state(B, Working);
            }
            "reset" => {
                p.advance(1);
                p.state(B, Error);
                p.state(B, Working);
            }
            _ => {
                p.state(B, Working);
                p.advance(5_000);
            }
        }
        assert!(p.d.call(B, caller, Tool::List, p.now).is_err(), "{case}");
    }
}

#[test]
fn codex_invalid_arguments_count_as_a_main_call_without_sending_or_reading() {
    for same_parent in [false, true] {
        let (mut p, first) = with_main_link();
        let second = origin_link(&mut p, if same_parent { 10 } else { 11 }, Some(true));
        p.state(B, Working);
        main_list(&mut p, second);
        p.post(A, "a2");
        let error = main_call(
            &mut p,
            first,
            Tool::Invalid(STRINGS.get("errors.badAddress")),
        )
        .unwrap_err();
        assert_eq!(error, STRINGS.get("errors.badAddress"));
        let tab = &p.d.tabs[&key(B)];
        assert_eq!(tab.link(Codex), Some(first));
        assert_eq!(tab.sent, 0);
        assert!(tab.waits.is_empty());
        assert_eq!(p.delivery(0), Delivery::Unread);
        p.state(B, Done);
        if same_parent {
            start_main(&mut p, first);
        } else {
            assert!(p.calls().is_empty());
            assert_eq!(p.list(A)["agents"][0]["arrives"], "needs_user");
        }
    }
}

#[test]
fn codex_invalid_arguments_still_wait_for_the_screen_and_respect_the_queue_guard() {
    let (mut p, main) = queued_main();
    let started = p.now;
    let invalid = |p: &mut Pair, thread: &str| {
        let caller = codex(thread, Some(main), started);
        p.d.call(
            B,
            caller,
            Tool::Invalid(STRINGS.get("errors.badWait")),
            p.now,
        )
    };
    assert_eq!(invalid(&mut p, "other"), Ok(Reply::Retry));
    p.advance(1);
    p.state(B, Working);
    assert_eq!(invalid(&mut p, "main").unwrap_err(), OFF_SCREEN);
    assert_eq!(
        invalid(&mut p, "other").unwrap_err(),
        STRINGS.get("errors.badWait")
    );
    assert_eq!(p.d.tabs[&key(B)].session.as_deref(), Some("other"));
    assert_eq!(p.delivery(0), Delivery::Unread);
}

#[test]
fn codex_lock_a_registration_before_the_first_call_cannot_claim_the_turn() {
    for source in ["known", "missing", "disconnected"] {
        let (mut p, old) = with_main_link();
        p.state(B, Working);
        let caller = codex("main", (source != "missing").then_some(old), p.now);
        p.advance(1);
        let next = origin_link(&mut p, 11, Some(true));
        if source == "disconnected" {
            p.d.unlink(old, p.now);
        }
        assert!(p.d.call(B, caller, Tool::List, p.now).is_err());
        let sent = p.post(A, "a2");
        p.state(B, Done);
        assert!(p.calls().is_empty(), "{source}");
        assert_eq!(sent["arrives"], "needs_user");
        p.state(B, Working);
        main_list(&mut p, next);
        p.state(B, Done);
        start_main(&mut p, next);
    }
}

#[test]
fn codex_lock_a_foreground_change_distinguishes_parents_from_siblings() {
    for same in [false, true] {
        let (mut p, first) = with_main_link();
        let next = origin_link(&mut p, 10, Some(false));
        let old = if same {
            first
        } else {
            origin_link(&mut p, 11, Some(true))
        };
        p.state(B, Working);
        let caller = codex("main", Some(old), p.now);
        p.advance(1);
        main_list(&mut p, next);
        assert!(p.d.call(B, caller, Tool::List, p.now).is_err());
        assert_eq!(p.d.tabs[&key(B)].link(Codex), Some(next));
        p.post(A, "a2");
        p.state(B, Done);
        if same {
            start_main(&mut p, next);
        } else {
            assert!(p.calls().is_empty());
        }
    }
}

#[test]
fn codex_evidence_a_new_main_tool_can_overtake_an_older_send() {
    for case in [
        "checking",
        "pending",
        "unknown",
        "unlinked",
        "already_ready",
        "same",
        "sibling",
    ] {
        let (mut p, current) = with_main_link();
        let old = match case {
            "checking" => Some(origin_link(&mut p, 11, None)),
            "pending" => Some(origin_link(&mut p, 11, Some(false))),
            "unknown" => Some(p.d.register(B, Codex, None, p.now).unwrap().0),
            "unlinked" => None,
            "already_ready" => {
                let old = origin_link(&mut p, 11, Some(true));
                main_list(&mut p, current);
                Some(old)
            }
            "same" => Some(current),
            _ => Some(origin_link(&mut p, 10, Some(false))),
        };
        p.state(B, Idle);
        let started = p.now;
        let send = |p: &mut Pair| {
            let tool = Tool::Send {
                to: "a1",
                text: STRINGS.get("payload.early"),
                time: stamp(),
                priority: Priority::Normal,
            };
            p.d.call(B, codex("main", old, started), tool, p.now)
        };
        assert_eq!(send(&mut p), Ok(Reply::Retry));
        p.advance(1);
        p.state(B, Working);
        main_list(&mut p, current);
        if matches!(case, "same" | "sibling") {
            assert!(matches!(send(&mut p), Ok(Reply::Result(_))));
        } else {
            assert!(send(&mut p).is_err(), "{case}");
            assert!(p.d.messages.is_empty());
            assert_eq!(p.d.tabs[&key(B)].link(Codex), Some(current));
            p.state(B, Done);
            p.state(B, Working);
            main_list(&mut p, current);
            assert_eq!(p.post(B, "a1")["id"], "m1");
        }
    }
}

fn retry_send(p: &mut Pair, link: Option<u64>, started: Instant) -> Result<Reply, String> {
    let tool = Tool::Send {
        to: "a1",
        text: STRINGS.get("payload.old"),
        time: stamp(),
        priority: Priority::Normal,
    };
    p.d.call(B, codex("old", link, started), tool, p.now)
}

#[test]
fn codex_retry_an_older_send_cannot_end_another_threads_wait() {
    for sibling in [false, true] {
        let (mut p, main) = with_main_link();
        let old = if sibling {
            origin_link(&mut p, 10, Some(false))
        } else {
            main
        };
        p.state(B, Idle);
        let started = p.now;
        assert_eq!(retry_send(&mut p, Some(old), started), Ok(Reply::Retry));
        p.advance(1);
        p.state(B, Working);
        let Reply::Wait(id) = main_call(&mut p, main, Tool::Read { wait_seconds: 100 }).unwrap()
        else {
            panic!()
        };
        assert!(retry_send(&mut p, Some(old), started).is_err());
        assert_eq!(p.d.tabs[&key(B)].sent, 0);
        assert_eq!(p.poll(B, id), Reply::Wait(id));
        p.post(A, "a2");
        p.state(B, Done);
        assert!(p.calls().is_empty());
        p.d.cancel(id, p.now);
        start_main(&mut p, main);
    }
}

#[test]
fn codex_retry_a_newer_thread_orders_calls_even_before_identifying_its_link() {
    for wait in [true, false] {
        let (mut p, old) = with_main_link();
        p.state(B, Idle);
        let started = p.now;
        assert_eq!(retry_send(&mut p, Some(old), started), Ok(Reply::Retry));
        p.advance(1);
        p.state(B, Working);
        let caller = codex("main", None, p.now);
        let waiting = if wait {
            let Reply::Wait(id) =
                p.d.call(B, caller, Tool::Read { wait_seconds: 100 }, p.now)
                    .unwrap()
            else {
                panic!()
            };
            Some(id)
        } else {
            assert_eq!(
                p.d.call(
                    B,
                    caller,
                    Tool::Invalid(STRINGS.get("errors.invalidTool")),
                    p.now
                )
                .unwrap_err(),
                STRINGS.get("errors.invalidTool")
            );
            origin_link(&mut p, 10, Some(false));
            None
        };
        assert!(retry_send(&mut p, Some(old), started).is_err());
        assert_eq!(p.d.tabs[&key(B)].sent, 0);
        // An equally old call for the current thread can still proceed.
        list_started(&mut p, old, started).unwrap();
        if let Some(id) = waiting {
            assert_eq!(p.poll(B, id), Reply::Wait(id));
        }
    }
}

#[test]
fn codex_retry_orders_threads_by_start_and_never_rolls_the_boundary_back() {
    let (mut p, link) = with_main_link();
    p.state(B, Working);
    let x = p.now;
    p.advance(1);
    let y = p.now;
    p.advance(1);
    let list = |p: &mut Pair, thread, started| {
        p.d.call(B, codex(thread, Some(link), started), Tool::List, p.now)
    };
    // Both tools started before either was accepted.
    list(&mut p, "x", x).unwrap();
    list(&mut p, "y", y).unwrap();
    list(&mut p, "y", x).unwrap();
    assert!(list(&mut p, "x", x).is_err());
    let again = p.now;
    list(&mut p, "x", again).unwrap();
    assert!(list(&mut p, "x", x).is_err());
}

#[test]
fn codex_retry_before_the_first_registration_requires_its_parent() {
    for identified in [false, true] {
        let mut p = Pair::new(Claude, Codex);
        p.d.open(key(B), B.into(), p.now);
        p.state(B, Idle);
        let started = p.now;
        assert_eq!(retry_send(&mut p, None, started), Ok(Reply::Retry));
        p.advance(1);
        let link = origin_link(&mut p, 10, Some(true));
        p.state(B, Working);
        let result = retry_send(&mut p, identified.then_some(link), started);
        if identified {
            assert!(matches!(result, Ok(Reply::Result(_))));
        } else {
            assert!(result.is_err());
            assert_eq!(p.d.tabs[&key(B)].sent, 0);
            assert_eq!(p.post(B, "a1")["id"], "m1");
        }
    }
}

#[test]
fn codex_lock_the_original_screen_and_tool_deadlines_still_apply() {
    for (busy, delay, hold) in [
        (false, 2_000, true),
        (false, 2_001, false),
        (true, 4_999, true),
        (true, 5_000, false),
    ] {
        let (mut p, old) = with_main_link();
        p.state(B, Idle);
        let caller = codex("main", Some(old), p.now);
        p.advance(1);
        let next = origin_link(&mut p, 11, Some(true));
        if busy {
            p.state(B, Working);
        }
        p.advance(delay - 1);
        assert!(p.d.call(B, caller, Tool::List, p.now).is_err());
        p.state(B, Blocked);
        p.post(A, "a2");
        p.state(B, Done);
        if hold {
            assert!(p.calls().is_empty(), "{delay}");
        } else {
            start_main(&mut p, next);
        }
    }
}

#[test]
fn codex_lock_a_previous_turn_or_prompt_cannot_block_the_new_parent() {
    for boundary in [Idle, Error, Unknown, Shell] {
        let (mut p, old) = with_main_link();
        p.state(B, Working);
        let caller = codex("main", Some(old), p.now);
        p.advance(1);
        p.state(B, boundary);
        p.advance(1);
        let next = origin_link(&mut p, 11, Some(true));
        p.state(B, Working);
        assert!(p.d.call(B, caller, Tool::List, p.now).is_err());
        p.post(A, if boundary == Shell { "a3" } else { "a2" });
        p.state(B, Done);
        start_main(&mut p, next);
    }
}

#[test]
fn codex_lock_a_call_started_before_done_cannot_cancel_its_lookup() {
    let (mut p, old) = with_main_link();
    p.state(B, Working);
    let caller = codex("main", Some(old), p.now);
    p.advance(1);
    let next = origin_link(&mut p, 11, Some(true));
    p.state(B, Done);
    p.post(A, "a2");
    assert!(p.calls().is_empty());
    p.state(B, Working);
    main_list(&mut p, next);
    p.state(B, Done);
    let wake = p.wake();
    assert_eq!(wake.target, Target::Link(next));
    assert!(p.d.call(B, caller, Tool::List, p.now).is_err());
    assert!(p.d.go(B, wake.id, "main", p.now).unwrap());
}

#[test]
fn codex_lock_a_rejected_tool_is_not_a_request_to_recheck_the_queue() {
    for overlap in [true, false] {
        let (mut p, main) = queued_main();
        if !overlap {
            p.state(B, Working);
            p.state(B, Done);
            let check = p.wake();
            assert!(!p.d.go(B, check.id, "other", p.now).unwrap());
        }
        p.state(B, Working);
        let caller = codex("main", Some(main), p.now);
        p.advance(1);
        if overlap {
            let other = p.d.link(B, Claude, p.now).unwrap();
            p.d.unlink(other, p.now);
        } else {
            let sibling = origin_link(&mut p, 10, Some(false));
            let other = codex("other", Some(sibling), p.now);
            p.d.call(B, other, Tool::List, p.now).unwrap();
        }
        assert!(p.d.call(B, caller, Tool::List, p.now).is_err());
        p.state(B, Done);
        assert!(p.calls().is_empty());
    }
}

#[test]
fn codex_evidence_a_retry_from_another_thread_protects_the_queue_through_work() {
    for (thread, delay) in [("next", 2_000), ("next", 2_001), ("old", 2_000)] {
        let (mut p, first, link) = queued();
        p.d.woken(B, first.id, true, p.now).unwrap();
        let caller = |thread, now| codex(thread, Some(link), now);
        assert_eq!(
            p.d.call(B, caller(thread, p.now), Tool::List, p.now),
            Ok(Reply::Retry)
        );
        p.advance(1);
        assert_eq!(
            p.d.call(B, caller("old", p.now), Tool::List, p.now),
            Ok(Reply::Retry)
        );
        p.advance(delay - 1);
        p.state(B, Working);
        p.advance(3_000);
        let result = p.d.call(B, caller("old", p.now), Tool::List, p.now);
        if thread == "next" && delay == 2_000 {
            assert!(result.is_err());
            p.state(B, Done);
            let check = p.wake();
            assert!(!p.d.go(B, check.id, "old", p.now).unwrap());
            p.state(B, Working);
            assert_eq!(p.take(B)["messages"][0]["id"], "m1");
        } else {
            assert!(matches!(result, Ok(Reply::Result(_))));
        }
    }
}

#[test]
fn codex_evidence_a_check_cannot_clear_a_newer_conflicting_retry() {
    // A paused parent can still finish its free check during the new work.
    let (mut p, link, check) = paused_check();
    let next = codex("next", Some(link), p.now);
    assert_eq!(p.d.call(B, next, Tool::List, p.now), Ok(Reply::Retry));
    assert!(p.d.looking(B, check.id, p.now));
    p.state(B, Working);
    p.advance(2_001);
    assert!(!p.d.go(B, check.id, "main", p.now).unwrap());
    assert!(main_call(&mut p, link, Tool::List).is_err());
    p.state(B, Done);
    let fresh = p.wake();
    assert!(!p.d.go(B, fresh.id, "main", p.now).unwrap());
    p.state(B, Working);
    main_list(&mut p, link);
}

#[test]
fn codex_guarded_thread_does_not_account_for_the_new_queue() {
    for ended in [Idle, Done, Error, Unknown] {
        for delay in [None, Some(2_000), Some(2_001)] {
            let (mut p, link) = done_in_another_thread();
            p.post(A, "a2");
            let id = start_main(&mut p, link);
            p.d.woken(B, id, true, p.now).unwrap();
            if delay.is_none() {
                p.state(B, Working);
            }
            let old = codex("old", Some(link), p.now);
            assert!(p.d.call(B, old, Tool::List, p.now).is_err());
            p.advance(delay.unwrap_or(0));
            p.state(B, Working);
            p.advance(3_000);
            p.state(B, ended);
            p.state(B, Working);
            assert_eq!(main_read(&mut p, link).is_ok(), delay == Some(2_001));
        }
    }
}

fn done_in_another_thread() -> (Pair, u64) {
    let (mut p, first, link) = queued();
    p.d.woken(B, first.id, true, p.now).unwrap();
    p.state(B, Working);
    main_list(&mut p, link);
    p.state(B, Done);
    (p, link)
}

fn confirmed_during_retry() -> (Pair, u64) {
    let (mut p, link) = done_in_another_thread();
    p.post(A, "a2");
    let id = start_main(&mut p, link);
    p.d.woken(B, id, true, p.now).unwrap();
    p.state(B, Idle);
    p.state(B, Working);
    p.state(B, Done);
    let check = p.wake();
    let old = codex("old", Some(link), p.now);
    assert_eq!(p.d.call(B, old, Tool::List, p.now), Ok(Reply::Retry));
    assert!(!p.d.go(B, check.id, "main", p.now).unwrap());
    (p, link)
}

#[test]
fn codex_guarded_thread_does_not_displace_a_confirmed_caller() {
    for called in [false, true] {
        let (mut p, link) = confirmed_during_retry();
        p.state(B, Working);
        if called {
            main_list(&mut p, link);
        }
        p.state(B, Idle);
        p.state(B, Working);
        assert_eq!(main_read(&mut p, link).is_ok(), called);
    }
}

#[test]
fn codex_guarded_thread_retires_a_confirmed_turn_after_the_retry_expires() {
    for delay in [2_000, 2_001] {
        let (mut p, link) = confirmed_during_retry();
        p.advance(delay);
        p.state(B, Working);
        let third = codex("third", Some(link), p.now);
        p.d.call(B, third, Tool::List, p.now).unwrap();
        p.state(B, Done);
        p.state(B, Working);
        assert_eq!(main_read(&mut p, link).is_ok(), delay == 2_001);
    }
}

#[test]
fn codex_guarded_thread_requires_a_fresh_paid_lookup_after_the_screen_wait() {
    for underway in [true, false] {
        let (mut p, link) = done_in_another_thread();
        p.post(A, "a2");
        let lookup = underway.then(|| p.wake());
        let old = codex("old", Some(link), p.now);
        assert!(p.d.call(B, old, Tool::List, p.now).is_err());
        assert_eq!(p.list(A)["agents"][0]["arrives"], "now");
        p.advance(2_000);
        assert!(p.calls().is_empty());
        p.advance(1);
        if let Some(wake) = lookup {
            assert!(!p.d.go(B, wake.id, "main", p.now).unwrap());
        }
        start_main(&mut p, link);
    }
}

#[test]
fn codex_guarded_thread_keeps_a_live_check_free_even_after_the_wait() {
    for late in [false, true] {
        for thread in ["main", "other"] {
            let (mut p, link) = queued_main();
            p.state(B, Working);
            p.state(B, Done);
            if !late {
                p.post(A, "a2");
            }
            let wake = p.wake();
            assert_eq!(main_call(&mut p, link, Tool::List), Ok(Reply::Retry));
            assert!(p.d.looking(B, wake.id, p.now));
            if late {
                p.post(A, "a2");
            }
            p.advance(2_001);
            assert!(!p.d.go(B, wake.id, thread, p.now).unwrap());
            assert!(p.d.messages[1].called.is_none());
            let fresh = start_main(&mut p, link);
            assert_ne!(wake.id, fresh);
        }
    }
}

#[test]
fn codex_guarded_thread_needs_the_other_program_to_leave_before_rechecking() {
    for known in [false, true] {
        let (mut p, mut link) = with_main_link();
        if !known {
            p.d.unlink(link, p.now);
            link = link_over_owner_limit(&mut p);
            p.state(B, Working);
            main_list(&mut p, link);
        }
        p.post(A, "a2");
        p.state(B, Done);
        let id = start_main(&mut p, link);
        p.d.woken(B, id, true, p.now).unwrap();
        p.state(B, Idle);
        let other = origin_link(&mut p, 11, Some(true));
        for _ in 0..2 {
            p.state(B, Working);
            let caller = if known {
                codex("main", Some(link), p.now)
            } else {
                user_main(Some(link), p.now)
            };
            let error = p.d.call(B, caller, Tool::List, p.now).unwrap_err();
            assert!(
                error.contains(STRINGS.get("errors.anotherCodex"))
                    && error.contains(STRINGS.get("errors.user"))
            );
            p.state(B, Done);
            assert!(p.calls().is_empty());
        }
        p.d.unlink(other, p.now);
        p.state(B, Working);
        p.state(B, Done);
        let check = p.wake();
        assert_eq!(check.target, Target::Link(link));
        assert!(!p.d.go(B, check.id, "main", p.now).unwrap());
        p.state(B, Working);
        assert_eq!(main_read(&mut p, link).unwrap()["messages"][0]["id"], "m1");
    }
}

#[test]
fn codex_evidence_a_guarded_parent_cannot_displace_the_current_queued_tool() {
    for order in ["before_work", "during_work", "no_successful_tool"] {
        let (mut p, old) = queued_main();
        let current = origin_link(&mut p, 11, Some(true));
        p.post(A, "a2");
        p.state(B, Done);
        let id = start_main(&mut p, current);
        p.d.woken(B, id, true, p.now).unwrap();
        if order == "during_work" {
            p.state(B, Working);
        }
        assert!(main_call(&mut p, old, Tool::List).is_err());
        p.state(B, Working);
        if order != "no_successful_tool" {
            main_list(&mut p, current);
        }
        p.post(A, "a2");
        p.state(B, Done);
        assert!(p.calls().is_empty());
        if order == "no_successful_tool" {
            p.state(B, Working);
            assert!(main_call(&mut p, current, Tool::List).is_err());
        }
    }
}

#[test]
fn codex_evidence_a_retry_holds_unpaid_work_even_on_the_same_parent() {
    for underway in [false, true] {
        let (mut p, link) = with_main_link();
        p.state(B, Done);
        p.post(A, "a2");
        let lookup = underway.then(|| p.wake());
        assert_eq!(main_call(&mut p, link, Tool::List), Ok(Reply::Retry));
        assert_eq!(p.post(A, "a2")["arrives"], "now");
        if let Some(wake) = lookup {
            assert!(!p.d.go(B, wake.id, "main", p.now).unwrap());
        }
        p.advance(2_000);
        assert!(p.calls().is_empty());
        p.advance(1);
        start_main(&mut p, link);
    }
}

#[test]
fn codex_retry_before_working_holds_even_an_existing_lookup_for_another_parent() {
    for underway in [false, true] {
        let (mut p, old) = with_main_link();
        let current = origin_link(&mut p, 11, Some(true));
        p.state(B, Done);
        let lookup = underway.then(|| {
            p.post(A, "a2");
            p.wake()
        });
        assert_eq!(main_call(&mut p, old, Tool::List), Ok(Reply::Retry));
        let sent = p.post(A, "a2");
        if let Some(wake) = lookup {
            assert_eq!(wake.target, Target::Link(current));
            assert!(!p.d.go(B, wake.id, "main", p.now).unwrap());
        }
        assert_ne!(sent["arrives"], "needs_user");
        assert!(sent.get("tell_user").is_none());
        p.advance(1_999);
        assert!(p.calls().is_empty());
        p.advance(2);
        start_main(&mut p, current);
    }
}

#[test]
fn codex_retry_survives_a_screen_reset_only_until_the_working_deadline() {
    for already_ready in [false, true] {
        let (mut p, old) = with_main_link();
        let current = already_ready.then(|| origin_link(&mut p, 11, Some(true)));
        p.state(B, Done);
        let started = p.now;
        let caller = || codex("main", Some(old), started);
        assert_eq!(p.d.call(B, caller(), Tool::List, p.now), Ok(Reply::Retry));
        p.advance(1);
        p.state(B, Idle);
        let current = current.unwrap_or_else(|| origin_link(&mut p, 11, Some(true)));
        assert!(p.d.call(B, caller(), Tool::List, p.now).is_err());
        p.post(A, "a2");
        p.advance(if already_ready { 2_000 } else { 1_999 });
        p.state(B, Working);
        p.state(B, Done);
        if already_ready {
            start_main(&mut p, current);
        } else {
            assert!(p.calls().is_empty());
        }
    }
}

#[test]
fn codex_retry_restores_only_the_live_free_check_on_the_same_done() {
    for status in ["live", "failed", "completed", "consumed"] {
        let (mut p, old) = with_main_link();
        let current = origin_link(&mut p, 11, Some(true));
        p.post(A, "a2");
        p.state(B, Done);
        let id = start_main(&mut p, current);
        p.d.woken(B, id, true, p.now).unwrap();
        p.state(B, Idle);
        p.state(B, Working);
        p.state(B, Done);
        let check = p.wake();
        match status {
            "failed" => p.d.woken(B, check.id, false, p.now).unwrap(),
            "completed" => assert!(!p.d.go(B, check.id, "main", p.now).unwrap()),
            "consumed" => {
                assert!(!p.d.go(B, check.id, "other", p.now).unwrap());
                p.state(B, Working);
                p.state(B, Done);
                // A resumed thread must wait for a later Done.
                assert!(main_call(&mut p, current, Tool::List).is_err());
            }
            _ => {}
        }
        assert_eq!(main_call(&mut p, old, Tool::List), Ok(Reply::Retry));
        assert!(!p.d.looking(B, check.id, p.now));
        p.advance(1_999);
        assert!(p.calls().is_empty());
        p.advance(2);
        if status == "live" {
            let fresh = p.wake();
            assert_eq!(fresh.target, Target::Link(current));
            assert_ne!(fresh.id, check.id);
            assert!(!p.d.go(B, fresh.id, "main", p.now).unwrap());
        }
        assert!(p.calls().is_empty(), "{status}");
    }
}

#[test]
fn codex_retry_refusal_before_or_during_overlap_cannot_authorize_a_check() {
    for during in [false, true] {
        let (mut p, main) = queued_main();
        p.state(B, Working);
        let other = during.then(|| p.d.link(B, Claude, p.now).unwrap());
        assert!(main_call(&mut p, main, Tool::List).is_err());
        let other = other.unwrap_or_else(|| p.d.link(B, Claude, p.now).unwrap());
        p.d.unlink(other, p.now);
        p.state(B, Done);
        assert!(p.calls().is_empty());
    }
}

#[test]
fn codex_retry_after_overlap_can_recheck_without_resuming_paid_calls() {
    let (mut p, main) = queued_main();
    let other = p.d.link(B, Claude, p.now).unwrap();
    p.d.unlink(other, p.now);
    p.state(B, Done);
    assert!(p.calls().is_empty());
    for reconnect in [true, false] {
        p.state(B, Working);
        assert!(main_call(&mut p, main, Tool::List).is_err());
        p.state(B, Done);
        let check = p.wake();
        assert_eq!(check.target, Target::Link(main));
        assert!(p.d.looking(B, check.id, p.now));
        if reconnect {
            let other = p.d.link(B, Claude, p.now).unwrap();
            p.d.unlink(other, p.now);
            assert!(!p.d.looking(B, check.id, p.now));
        } else {
            assert_eq!(p.post(A, "a2")["arrives"], "needs_user");
        }
        assert!(!p.d.go(B, check.id, "main", p.now).unwrap());
        assert!(p.calls().is_empty());
        assert!(p.d.tabs[&key(B)].paused);
    }
    assert_eq!(p.delivery(0), Delivery::Unread);
    assert_eq!(p.delivery(1), Delivery::Unread);
    p.state(B, Working);
    main_list(&mut p, main);
    p.state(B, Done);
    start_main(&mut p, main);
}

#[test]
fn codex_retry_slow_check_can_repeat_once_after_timeout_or_cancellation() {
    for timeout in [true, false] {
        let (mut p, main, old) = paused_check();
        p.state(B, Working);
        let started = p.now;
        let caller = || codex("main", Some(main), started);
        assert_eq!(p.d.call(B, caller(), Tool::List, p.now), Ok(Reply::Retry));
        if timeout {
            p.advance(5_000);
            assert_eq!(
                p.d.call(B, caller(), Tool::List, p.now).unwrap_err(),
                OFF_SCREEN
            );
        }
        p.state(B, Done);
        assert!(!p.d.looking(B, old.id, p.now));
        assert!(!p.d.go(B, old.id, "main", p.now).unwrap());
        let fresh = p.wake();
        assert_ne!(fresh.id, old.id);
        assert_eq!(fresh.target, Target::Link(main));
        assert_eq!(p.post(A, "a2")["arrives"], "needs_user");
        assert!(!p.d.go(B, fresh.id, "main", p.now).unwrap());
        assert!(p.d.messages[1].called.is_none());
        assert!(p.calls().is_empty());
    }
}

fn paused_check() -> (Pair, u64, Wake) {
    let (mut p, main) = queued_main();
    let other = p.d.link(B, Claude, p.now).unwrap();
    p.d.unlink(other, p.now);
    p.state(B, Working);
    assert!(main_call(&mut p, main, Tool::List).is_err());
    p.state(B, Done);
    let check = p.wake();
    assert!(p.d.looking(B, check.id, p.now));
    (p, main, check)
}

#[test]
fn codex_retry_slow_check_needs_an_uninterrupted_turn_and_an_unresolved_guard() {
    for case in ["late_screen", "overlap", "idle", "error", "confirmed"] {
        let (mut p, main, check) = paused_check();
        if case != "late_screen" {
            p.state(B, Working);
        }
        assert_eq!(main_call(&mut p, main, Tool::List), Ok(Reply::Retry));
        match case {
            "late_screen" => {
                p.advance(2_001);
                p.state(B, Working);
            }
            "overlap" => {
                let other = p.d.link(B, Claude, p.now).unwrap();
                p.d.unlink(other, p.now);
            }
            "idle" | "error" => {
                p.state(B, if case == "idle" { Idle } else { Error });
                p.state(B, Working);
            }
            _ => {
                assert!(!p.d.go(B, check.id, "main", p.now).unwrap());
                main_list(&mut p, main);
            }
        }
        p.state(B, Done);
        assert!(p.calls().is_empty(), "{case}");
    }
}

#[test]
fn codex_refused_call_cannot_wake_another_parent() {
    for case in [
        "ready",
        "probe",
        "later_link",
        "tool_before",
        "tool_after",
        "unknown",
        "disconnect",
        "idle",
    ] {
        let (mut p, old) = queued_main();
        let mut next = (case != "later_link")
            .then(|| origin_link(&mut p, 11, (case != "probe").then_some(true)));
        p.state(B, Working);
        if case == "tool_before" {
            main_list(&mut p, next.unwrap());
        }
        let caller = codex("main", (case != "unknown").then_some(old), p.now);
        assert!(p.d.call(B, caller, Tool::List, p.now).is_err());
        match case {
            "later_link" => next = Some(origin_link(&mut p, 11, Some(true))),
            "tool_after" => main_list(&mut p, next.unwrap()),
            "disconnect" => p.d.unlink(old, p.now),
            _ => {}
        }
        let next = next.unwrap();
        p.state(B, Blocked);
        p.state(B, Working);
        let sent = p.post(A, "a2");
        if case == "idle" {
            p.state(B, Idle);
            p.state(B, Working);
        }
        p.state(B, Done);
        if case == "probe" {
            confirmed(&mut p, next, true);
        }
        assert!(p.calls().is_empty(), "{case}");
        assert_eq!(sent["arrives"], "needs_user");
        assert_eq!(p.post(A, "a2")["arrives"], "needs_user");
        assert!(p.calls().is_empty());
        p.state(B, Working);
        main_list(&mut p, next);
        p.state(B, Done);
        start_main(&mut p, next);
    }
}

#[test]
fn codex_refused_call_before_working_holds_the_previous_done_only_for_the_screen_wait() {
    for delay in [None, Some(2_000), Some(2_001)] {
        let (mut p, old) = queued_main();
        let next = origin_link(&mut p, 11, Some(true));
        p.state(B, Working);
        p.state(B, Done);
        assert!(main_call(&mut p, old, Tool::List).is_err());
        p.post(A, "a2");
        p.advance(1_999);
        assert!(p.calls().is_empty());
        p.advance(delay.unwrap_or(2_001) - 1_999);
        if delay.is_some() {
            p.state(B, Working);
            p.state(B, Done);
        }
        if delay == Some(2_000) {
            assert!(p.calls().is_empty());
        } else {
            start_main(&mut p, next);
        }
    }
}

#[test]
fn codex_refused_stale_calls_cannot_block_the_current_parent() {
    for reason in ["late_screen", "timeout", "reset"] {
        let (mut p, old) = queued_main();
        let next = origin_link(&mut p, 11, Some(true));
        let caller = codex("main", Some(old), p.now);
        match reason {
            "late_screen" => p.advance(2_001),
            "timeout" => {
                p.state(B, Working);
                p.advance(5_000);
            }
            _ => {
                p.advance(1);
                p.state(B, Error);
            }
        }
        p.state(B, Working);
        assert!(p.d.call(B, caller, Tool::List, p.now).is_err());
        p.post(A, "a2");
        p.state(B, Done);
        start_main(&mut p, next);
    }
}

#[test]
fn codex_refused_retry_still_counts_if_a_new_registration_interrupts_the_check() {
    let (mut p, old) = queued_main();
    p.state(B, Working);
    p.state(B, Done);
    let check = p.wake();
    p.state(B, Working);
    let started = p.now;
    let caller = || codex("main", Some(old), started);
    assert_eq!(p.d.call(B, caller(), Tool::List, p.now), Ok(Reply::Retry));
    p.advance(1);
    origin_link(&mut p, 11, Some(true));
    assert!(p.d.call(B, caller(), Tool::List, p.now).is_err());
    assert!(!p.d.go(B, check.id, "main", p.now).unwrap());
    p.post(A, "a2");
    p.state(B, Done);
    assert!(p.calls().is_empty());
}

#[test]
fn codex_refused_parents_remain_distinct_throughout_the_same_turn() {
    let (mut p, first) = queued_main();
    let second = origin_link(&mut p, 11, Some(true));
    p.post(A, "a2");
    p.state(B, Done);
    let id = start_main(&mut p, second);
    p.d.woken(B, id, true, p.now).unwrap();
    p.state(B, Idle);
    p.state(B, Working);
    assert!(main_call(&mut p, first, Tool::List).is_err());
    p.advance(3_100);
    assert!(main_call(&mut p, second, Tool::List).is_err());
    p.post(A, "a2");
    p.state(B, Done);
    assert!(p.calls().is_empty());
}

#[test]
fn codex_sibling_cannot_read_around_a_guard_even_when_the_main_disconnects() {
    for disconnect in ["neither", "main", "both"] {
        let (mut p, main) = queued_main();
        let mut other = origin_link(&mut p, 10, Some(false));
        if disconnect != "neither" {
            p.d.unlink(main, p.now);
        }
        if disconnect == "both" {
            p.d.unlink(other, p.now);
            other = origin_link(&mut p, 10, Some(true));
        }
        p.state(B, Working);
        assert!(main_read(&mut p, other).is_err());
        assert_eq!(p.delivery(0), Delivery::Unread);
        p.state(B, Done);
        let check = p.wake();
        let target = if disconnect == "neither" { main } else { other };
        assert_eq!(check.target, Target::Link(target));
        assert!(!p.d.go(B, check.id, "main", p.now).unwrap());
        assert!(p.calls().is_empty());
        p.state(B, Working);
        assert_eq!(main_read(&mut p, other).unwrap()["messages"][0]["id"], "m1");
    }
}

#[test]
fn codex_reconnect_guards_an_unfinished_queue_only_for_its_owner() {
    for landed in [false, true] {
        let (mut p, main) = with_main_link();
        p.post(A, "a2");
        p.state(B, Done);
        let id = start_main(&mut p, main);
        if landed {
            p.d.woken(B, id, true, p.now).unwrap();
        }
        p.d.unlink(main, p.now);
        let next = origin_link(&mut p, 10, Some(true));
        p.state(B, Working);
        assert!(main_read(&mut p, next).is_err());
        assert!(
            p.d.call(B, codex("main", None, p.now), Tool::List, p.now)
                .is_err()
        );
        assert_eq!(p.delivery(0), Delivery::Unread);
        p.d.call(B, user_main(Some(next), p.now), Tool::List, p.now)
            .unwrap();
        p.state(B, Idle);
        let other = origin_link(&mut p, 11, Some(true));
        p.state(B, Working);
        main_list(&mut p, other);
        p.post(A, "a2");
        p.state(B, Done);
        start_main(&mut p, other);
    }
}

#[test]
fn codex_sibling_one_check_covers_both_links_and_only_new_mail_can_start_work() {
    for case in ["ready", "both_retired", "failed", "paid"] {
        let (mut p, first) = with_main_link();
        let second = origin_link(&mut p, 10, Some(false));
        p.post(A, "a2");
        p.state(B, Done);
        let initial = start_main(&mut p, first);
        p.state(B, Working);
        main_list(&mut p, second);
        p.d.woken(B, initial, true, p.now).unwrap();
        p.state(B, Idle);
        if case == "both_retired" {
            replace_and_disconnect(&mut p);
        }
        p.state(B, Working);
        assert!(main_call(&mut p, first, Tool::List).is_err());
        let paid = case == "paid";
        if paid {
            p.post(A, "a2");
        }
        p.state(B, Done);
        if case == "failed" {
            let lost = p.wake();
            p.d.woken(B, lost.id, false, p.now).unwrap();
            assert!(p.calls().is_empty());
            p.state(B, Working);
            p.state(B, Done);
        }
        let wake = p.wake();
        if case != "both_retired" {
            assert_eq!(wake.target, Target::Link(second));
        }
        assert_eq!(main_call(&mut p, first, Tool::List), Ok(Reply::Retry));
        assert!(!p.d.go(B, wake.id, "main", p.now).unwrap());
        assert!(p.calls().is_empty());
        assert_eq!(p.d.messages[0].called.unwrap().attempt, initial);
        if paid {
            assert!(p.d.messages[1].called.is_none());
            p.advance(2_000);
            assert!(p.calls().is_empty());
            p.advance(1);
            let fresh = start_main(&mut p, second);
            assert_ne!(fresh, wake.id);
            assert_eq!(p.d.messages[0].called.unwrap().attempt, initial);
            assert_eq!(p.d.messages[1].called.unwrap().attempt, fresh);
        }
        p.state(B, Working);
        main_list(&mut p, first);
        assert_eq!(
            main_read(&mut p, second).unwrap()["messages"][0]["id"],
            "m1"
        );
    }
}

#[test]
fn codex_sibling_pending_alone_must_wait_for_a_fresh_done_to_recheck() {
    let (mut p, first) = queued_main();
    let sibling = origin_link(&mut p, 10, Some(false));
    p.d.unlink(first, p.now);
    let other = origin_link(&mut p, 11, Some(true));
    p.state(B, Working);
    p.state(B, Done);
    p.d.unlink(other, p.now);
    assert!(p.calls().is_empty());
    for thread in ["other", "main"] {
        p.state(B, Working);
        p.state(B, Done);
        let check = p.wake();
        assert_eq!(check.target, Target::Link(sibling));
        assert!(!p.d.go(B, check.id, thread, p.now).unwrap());
        if thread == "other" {
            p.state(B, Working);
            p.state(B, Done);
            assert!(p.calls().is_empty());
            assert!(main_read(&mut p, sibling).is_err());
            assert!(p.calls().is_empty());
        }
    }
    p.state(B, Working);
    assert_eq!(
        main_read(&mut p, sibling).unwrap()["messages"][0]["id"],
        "m1"
    );
}

#[test]
fn codex_pending_sibling_does_not_block_a_free_recheck_of_the_main() {
    for timing in [
        "first",
        "between",
        "last",
        "drop_before_check",
        "drop_during_check",
    ] {
        let (mut p, main) = queued_main();
        let sibling = |p: &mut Pair| origin_link(p, 10, Some(false));
        let early = (timing == "first").then(|| sibling(&mut p));
        let other = origin_link(&mut p, 11, Some(true));
        let between = (timing == "between").then(|| sibling(&mut p));
        p.d.unlink(other, p.now);
        let sibling = early.or(between).unwrap_or_else(|| sibling(&mut p));
        p.state(B, Working);
        assert!(main_read(&mut p, main).is_err());
        p.state(B, Done);
        if timing == "drop_before_check" {
            p.d.unlink(sibling, p.now);
        }
        let check = p.wake();
        assert_eq!(check.target, Target::Link(main));
        if timing == "drop_during_check" {
            p.d.unlink(sibling, p.now);
        }
        assert!(p.d.looking(B, check.id, p.now));
        assert_eq!(p.post(A, "a2")["arrives"], "needs_user");
        assert!(!p.d.go(B, check.id, "main", p.now).unwrap());
        assert!(p.calls().is_empty());
        p.state(B, Working);
        let read = main_read(&mut p, main).unwrap();
        assert_eq!(read["messages"][0]["id"], "m1");
        assert_eq!(read["messages"][1]["id"], "m2");
    }
}

#[test]
fn codex_pending_only_known_siblings_may_accompany_the_old_main() {
    for other in ["pending", "unknown", "ready", "check_only"] {
        let (mut p, main) = queued_main();
        origin_link(&mut p, 10, Some(false));
        if other == "unknown" {
            p.d.register(B, Codex, None, p.now).unwrap();
        } else {
            origin_link(&mut p, 12, Some(other != "pending"));
            if other == "check_only" {
                replace_and_disconnect(&mut p);
            }
        }
        p.state(B, Working);
        assert!(main_read(&mut p, main).is_err());
        p.state(B, Done);
        assert!(p.calls().is_empty(), "{other}");
    }
}

#[test]
fn codex_pending_new_sibling_after_done_invalidates_the_old_mains_check() {
    for started in [false, true] {
        let (mut p, main) = queued_main();
        replace_and_disconnect(&mut p);
        p.state(B, Working);
        p.state(B, Done);
        let stale = started.then(|| p.wake());
        origin_link(&mut p, 10, Some(false));
        if let Some(wake) = stale {
            assert!(!p.d.looking(B, wake.id, p.now));
            assert!(!p.d.go(B, wake.id, "main", p.now).unwrap());
        }
        assert!(p.calls().is_empty());
        p.state(B, Working);
        assert!(main_read(&mut p, main).is_err());
        p.state(B, Done);
        assert_eq!(p.wake().target, Target::Link(main));
    }
}

#[test]
fn codex_pending_refused_tool_must_wait_for_a_later_done_to_recheck() {
    let (mut p, main) = queued_main();
    replace_and_disconnect(&mut p);
    p.state(B, Working);
    p.state(B, Done);
    let check = p.wake();
    assert!(!p.d.go(B, check.id, "other", p.now).unwrap());
    p.state(B, Working);
    p.state(B, Done);
    assert!(p.calls().is_empty());
    assert!(main_read(&mut p, main).is_err());
    assert!(p.calls().is_empty());
    p.state(B, Working);
    p.state(B, Done);
    let next = p.wake();
    assert_eq!(next.target, Target::Link(main));
    assert!(!p.d.go(B, next.id, "other", p.now).unwrap());
    assert!(p.calls().is_empty());
    p.state(B, Working);
    assert!(main_read(&mut p, main).is_err());
}

#[test]
fn codex_pending_probe_reports_the_work_in_progress_until_its_deadline() {
    let mut p = Pair::new(Claude, Codex);
    origin_link(&mut p, 10, None);
    p.advance(9_999);
    for (state, expected) in [
        (Idle, "needs_user"),
        (Error, "needs_user"),
        (Working, "after_turn"),
        (Blocked, "after_turn"),
        (Done, "now"),
    ] {
        p.state(B, state);
        let sent = p.post(A, "a2");
        assert_eq!(sent["arrives"], expected);
        assert_eq!(sent.get("tell_user").is_some(), expected == "needs_user");
    }
    p.state(B, Working);
    p.advance(1);
    let sent = p.post(A, "a2");
    assert_eq!(sent["arrives"], "needs_user");
    assert!(sent["tell_user"].is_string());
}

#[test]
fn codex_pending_sender_waits_ten_seconds_after_probe_failure_or_expiry() {
    for failed in [false, true] {
        let mut p = Pair::new(Claude, Codex);
        let probe = origin_link(&mut p, 10, None);
        p.state(B, Working);
        p.post(A, "a2");
        let wait = p.wait(A);
        if failed {
            p.advance(2_000);
            confirmed(&mut p, probe, false);
        } else {
            p.advance(10_000);
        }
        p.advance(9_999);
        assert_eq!(p.poll(A, wait), Reply::Wait(wait));
        p.advance(1);
        let Reply::Read(id, report) = p.poll(A, wait) else {
            panic!()
        };
        assert_eq!(report["sent"][0]["arrives"], "needs_user");
        assert!(report["sent"][0]["tell_user"].is_string());
        p.d.settle(id);
    }
}

fn checking() -> (Pair, Wake, u64, Wake) {
    let (mut p, first, link) = queued();
    p.state(B, Idle);
    p.state(B, Working);
    p.state(B, Done);
    let check = p.wake();
    (p, first, link, check)
}

#[test]
fn codex_looking_requires_the_same_id_done_and_link() {
    let (mut p, first) = looking();
    assert!(p.d.looking(B, first.id, p.now));
    p.state(B, Working);
    assert!(!p.d.looking(B, first.id, p.now));
    p.state(B, Done);
    let next = p.wake();
    assert!(!p.d.looking(B, first.id, p.now));
    assert!(!p.d.looking(A, next.id, p.now));
    assert!(p.d.looking(B, next.id, p.now));
    p.d.link(B, Codex, p.now).unwrap();
    assert!(!p.d.looking(B, next.id, p.now));
}

#[test]
fn codex_looking_never_reuses_an_old_token_after_off() {
    let (mut p, first) = looking();
    p.sweep(Setting::Off, "same");
    assert!(!p.d.looking(B, first.id, p.now));
    p.sweep(Setting::All, "same");
    p.d.open(key(A), A.into(), p.now);
    p.d.link(A, Claude, p.now).unwrap();
    p.d.open(key(B), "next".into(), p.now);
    p.d.link("next", Codex, p.now).unwrap();
    let list = p.list(A);
    p.post(A, list["agents"][0]["to"].as_str().unwrap());
    p.state(B, Done);
    let next = p.wake();
    assert!(!p.d.looking(B, next.id, p.now));
    assert!(p.d.looking("next", next.id, p.now));
    assert!(p.d.go("next", next.id, "new", p.now).unwrap());
}

#[test]
fn codex_looking_keeps_an_empty_lookup_open_for_late_messages() {
    let (mut p, wake) = looking();
    p.sweep(Setting::Group, "different");
    assert_eq!(p.delivery(0), Delivery::Undelivered);
    assert!(p.d.looking(B, wake.id, p.now));
    p.sweep(Setting::Group, "same");
    p.post(A, "a2");
    assert!(p.d.looking(B, wake.id, p.now));
    assert!(p.d.tabs[&key(B)].session.is_none());
    assert!(p.d.messages[1].called.is_none());
    assert!(p.d.go(B, wake.id, "main", p.now).unwrap());
    assert!(!p.d.looking(B, wake.id, p.now));
    assert_eq!(p.d.messages[1].called.unwrap().attempt, wake.id);
}

#[test]
fn codex_looking_does_not_confirm_a_thread_or_allow_a_call_during_work() {
    let (mut p, first, _, check) = checking();
    p.post(A, "a2");
    p.state(B, Working);
    assert!(!p.d.looking(B, first.id, p.now));
    assert!(p.d.looking(B, check.id, p.now));
    assert_eq!(p.call(B, Tool::List), Ok(Reply::Retry));
    assert!(!p.d.go(B, check.id, "old", p.now).unwrap());
    assert!(!p.d.looking(B, check.id, p.now));
    assert!(p.d.messages[1].called.is_none());
    p.list(B);
}

#[test]
fn codex_looking_does_not_extend_either_deadline() {
    let (mut p, _, _, check) = checking();
    p.state(B, Blocked);
    for (mut p, wake) in [looking(), (p, check)] {
        p.advance(69999);
        assert!(p.d.looking(B, wake.id, p.now));
        p.advance(1);
        assert!(!p.d.looking(B, wake.id, p.now));
        assert!(!p.d.go(B, wake.id, "old", p.now).unwrap());
    }
}

#[test]
fn codex_recheck_retries_only_on_a_fresh_done_after_losing_the_result() {
    for loss in 0..4 {
        let (mut p, first, _, check) = checking();
        match loss {
            0 => p.d.woken(B, check.id, false, p.now).unwrap(),
            1 => p.d.unwritten(check.id, p.now),
            2 => p.advance(70000),
            _ => p.state(B, Idle),
        }
        assert!(p.calls().is_empty());
        p.state(B, Working);
        p.state(B, Done);
        let next = p.wake();
        assert!(!p.d.go(B, check.id, "other", p.now).unwrap());
        assert!(!p.d.go(B, next.id, "old", p.now).unwrap());
        assert!(p.calls().is_empty());
        assert_eq!(p.d.messages[0].called.unwrap().attempt, first.id);
        p.state(B, Working);
        assert_eq!(p.take(B)["messages"][0]["id"], "m1");
    }
}

#[test]
fn codex_recheck_after_a_resume_requires_a_refused_tool() {
    for state in [Working, Done] {
        let (mut p, _, link, check) = checking();
        assert!(!p.d.go(B, check.id, "other", p.now).unwrap());
        p.state(B, Working);
        p.state(B, Done);
        assert!(p.calls().is_empty());
        p.state(B, state);
        let old = codex("old", Some(link), p.now);
        let error = p.d.call(B, old, Tool::List, p.now).unwrap_err();
        assert!(p.calls().is_empty());
        p.state(B, Working);
        p.state(B, Done);
        let next = p.wake();
        assert!(error.contains(STRINGS.get("errors.afterThisTurn")));
        assert!(!p.d.go(B, next.id, "old", p.now).unwrap());
        p.state(B, Working);
        assert_eq!(p.take(B)["messages"][0]["id"], "m1");
    }
}

fn late_queue_result(before_check: bool) {
    let (mut p, first, link, check) = checking();
    if before_check {
        p.d.woken(B, first.id, true, p.now).unwrap();
    }
    assert!(!p.d.go(B, check.id, "old", p.now).unwrap());
    if !before_check {
        p.d.woken(B, first.id, true, p.now).unwrap();
    }
    // A second switch can precede the first turn after queue finished.
    p.state(B, Idle);
    p.state(B, Working);
    let old = codex("old", Some(link), p.now);
    assert!(
        p.d.call(B, old, Tool::Read { wait_seconds: 0 }, p.now)
            .is_err()
    );
    assert_eq!(p.delivery(0), Delivery::Unread);
}

#[test]
fn codex_recheck_queue_lands_just_before_the_result() {
    late_queue_result(true);
}

#[test]
fn codex_recheck_queue_lands_just_after_the_result() {
    late_queue_result(false);
}

#[test]
fn codex_queued_work_needs_separate_starts_even_with_several_tools() {
    for tools in ["none", "list", "read"] {
        let (mut p, link, _, second) = consecutive_queues(true);
        p.d.woken(B, second, true, p.now).unwrap();
        p.state(B, Working);
        if tools != "none" {
            main_list(&mut p, link);
            p.state(B, Blocked);
            p.state(B, Working);
            main_list(&mut p, link);
            if tools == "read" {
                assert_eq!(main_read(&mut p, link).unwrap()["messages"][1]["id"], "m2");
            }
        }
        p.state(B, Done);
        assert!(p.calls().is_empty());
        p.state(B, Idle);
        p.state(B, Working);
        assert!(main_read(&mut p, link).is_err());
        let next = codex("next", Some(link), p.now);
        p.d.call(B, next, Tool::List, p.now).unwrap();
        assert!(main_read(&mut p, link).is_err());
        p.state(B, Done);
        let check = p.wake();
        assert!(!p.d.go(B, check.id, "main", p.now).unwrap());
        p.state(B, Working);
        main_list(&mut p, link);
    }
}

fn consecutive_queues(landed: bool) -> (Pair, u64, u64, u64) {
    let (mut p, link) = with_main_link();
    p.post(A, "a2");
    p.state(B, Done);
    let first = start_main(&mut p, link);
    p.state(B, Working);
    if landed {
        p.d.woken(B, first, true, p.now).unwrap();
    }
    p.post(A, "a2");
    p.state(B, Done);
    let second = start_main(&mut p, link);
    (p, link, first, second)
}

#[test]
fn codex_queued_work_in_another_parent_cannot_retire_two_starts_on_confirmation() {
    let (mut p, link, _, second) = consecutive_queues(true);
    p.d.woken(B, second, true, p.now).unwrap();
    let other = origin_link(&mut p, 11, Some(true));
    p.state(B, Working);
    main_list(&mut p, other);
    assert!(
        p.d.tabs[&key(B)]
            .agent
            .as_ref()
            .unwrap()
            .queued
            .iter()
            .all(|q| q.progress == Progress::Landed)
    );
    p.state(B, Done);
    p.d.unlink(other, p.now);
    check_one_of_two_starts(&mut p, link);
}

fn check_one_of_two_starts(p: &mut Pair, link: u64) {
    p.state(B, Working);
    assert!(main_read(p, link).is_err());
    p.state(B, Done);
    let check = p.wake();
    assert!(!p.d.go(B, check.id, "main", p.now).unwrap());
    p.state(B, Idle);
    p.state(B, Working);
    assert!(main_read(p, link).is_err());
    p.state(B, Done);
    let check = p.wake();
    assert!(!p.d.go(B, check.id, "main", p.now).unwrap());
    p.state(B, Working);
    assert_eq!(main_read(p, link).unwrap()["messages"][0]["id"], "m1");
}

#[test]
fn codex_queued_work_counts_an_unresolved_start_before_the_next_one() {
    for first_landed in [true, false] {
        let (mut p, link) = done_in_another_thread();
        p.post(A, "a2");
        let first = start_main(&mut p, link);
        p.state(B, Working);
        if first_landed {
            p.d.woken(B, first, true, p.now).unwrap();
        }
        p.post(A, "a2");
        p.state(B, Done);
        let second = start_main(&mut p, link);
        p.d.woken(B, second, true, p.now).unwrap();
        p.state(B, Working);
        let old = codex("old", Some(link), p.now);
        assert!(p.d.call(B, old, Tool::List, p.now).is_err());
        p.state(B, Idle);
        if !first_landed {
            // The unresolved start may follow a late queue result in the vector.
            p.d.woken(B, first, true, p.now).unwrap();
        }
        check_one_of_two_starts(&mut p, link);
    }
}

#[test]
fn codex_queued_work_uses_the_oldest_eligible_start() {
    for landed in [true, false] {
        let (mut p, link, first, second) = consecutive_queues(landed);
        p.d.woken(B, second, true, p.now).unwrap();
        p.state(B, Blocked);
        p.state(B, Working);
        main_list(&mut p, link);
        let queued = &p.d.tabs[&key(B)].agent.as_ref().unwrap().queued;
        assert_eq!(queued.len(), 1);
        assert_eq!(queued[0].attempt, if landed { second } else { first });
        if !landed {
            p.d.woken(B, first, true, p.now).unwrap();
        }
        p.state(B, Done);
        p.state(B, Working);
        main_list(&mut p, link);
        p.state(B, Idle);
        p.state(B, Working);
        main_list(&mut p, link);
    }
}

#[test]
fn codex_queued_work_ignores_a_failed_second_start() {
    let (mut p, link, _, second) = consecutive_queues(true);
    p.d.woken(B, second, false, p.now).unwrap();
    p.state(B, Working);
    main_list(&mut p, link);
    p.state(B, Idle);
    p.state(B, Working);
    assert_eq!(main_read(&mut p, link).unwrap()["messages"][1]["id"], "m2");
}

#[test]
fn codex_queued_work_in_another_thread_does_not_count_as_a_start() {
    let (mut p, link) = queued_main();
    p.state(B, Working);
    let next = codex("next", Some(link), p.now);
    p.d.call(B, next, Tool::List, p.now).unwrap();
    assert!(main_read(&mut p, link).is_err());
    p.state(B, Done);
    let check = p.wake();
    assert!(!p.d.go(B, check.id, "main", p.now).unwrap());
    // The screen switched again before the confirmed thread began work.
    p.state(B, Idle);
    p.state(B, Working);
    assert!(main_read(&mut p, link).is_err());
    assert_eq!(p.delivery(0), Delivery::Unread);
    p.state(B, Done);
    let check = p.wake();
    assert!(!p.d.go(B, check.id, "main", p.now).unwrap());
    p.state(B, Working);
    assert_eq!(main_read(&mut p, link).unwrap()["messages"][0]["id"], "m1");
}

#[test]
fn codex_queued_work_confirmed_in_another_thread_still_needs_a_start() {
    let (mut p, link) = queued_main();
    p.state(B, Working);
    p.state(B, Done);
    let check = p.wake();
    assert!(!p.d.go(B, check.id, "next", p.now).unwrap());
    // No new work occurred before returning to the original conversation.
    p.state(B, Idle);
    p.post(A, "a2");
    p.state(B, Done);
    let second = start_main(&mut p, link);
    p.d.woken(B, second, false, p.now).unwrap();
    p.state(B, Idle);
    p.state(B, Working);
    assert!(main_read(&mut p, link).is_err());
    assert_eq!(p.delivery(0), Delivery::Unread);
}

#[test]
fn codex_recheck_second_attempt_cannot_replace_an_unfinished_first() {
    let (mut p, first, link, check) = checking();
    p.post(A, "a2");
    assert!(p.d.go(B, check.id, "old", p.now).unwrap());
    p.d.woken(B, check.id, false, p.now).unwrap();
    p.state(B, Idle);
    p.state(B, Working);
    let old = |now| codex("old", Some(link), now);
    assert!(p.d.call(B, old(p.now), Tool::List, p.now).is_err());
    p.d.woken(B, first.id, false, p.now).unwrap();
    p.d.call(B, old(p.now), Tool::List, p.now).unwrap();
    assert_eq!(p.d.messages[0].called.unwrap().attempt, first.id);
    assert!(p.d.messages[1].called.is_none());
}

#[test]
fn codex_recheck_one_lookup_covers_all_attempts_on_the_link() {
    for thread in ["old", "different"] {
        let (mut p, first, link, second) = checking();
        p.post(A, "a2");
        assert!(p.d.go(B, second.id, thread, p.now).unwrap());
        for id in [first.id, second.id] {
            p.d.woken(B, id, true, p.now).unwrap();
        }
        p.state(B, Idle);
        p.state(B, Working);
        p.state(B, Done);
        let check = p.wake();
        assert!(!p.d.go(B, check.id, "old", p.now).unwrap());
        assert!(p.calls().is_empty());
        p.state(B, Working);
        let old = codex("old", Some(link), p.now);
        assert!(matches!(
            p.d.call(B, old, Tool::List, p.now),
            Ok(Reply::Result(_))
        ));
        if thread != "old" {
            let other = codex(thread, Some(link), p.now);
            assert!(p.d.call(B, other, Tool::List, p.now).is_err());
        }
    }
}

#[test]
fn codex_recheck_does_not_count_a_question_as_the_next_turn() {
    let (mut p, first, _) = queued();
    p.state(B, Working);
    p.list(B);
    p.d.woken(B, first.id, true, p.now).unwrap();
    p.state(B, Blocked);
    p.state(B, Working);
    p.state(B, Idle);
    p.state(B, Working);
    assert!(p.call(B, Tool::List).is_err());
}

#[test]
fn codex_recheck_missing_queue_reply_needs_new_work_after_thirty_seconds() {
    for delay in [29999, 30000] {
        let (mut p, _, _) = queued();
        p.advance(delay);
        p.state(B, Working);
        p.advance(1);
        p.state(B, Idle);
        p.state(B, Working);
        assert_eq!(p.call(B, Tool::List).is_ok(), delay == 30000);
    }
}

#[test]
fn codex_recheck_can_wait_for_a_slow_lookup_only_when_on_screen_in_time() {
    for delay in [2000, 2001] {
        let (mut p, _, link, check) = checking();
        let start = p.now;
        let caller = || codex("old", Some(link), start);
        assert_eq!(p.d.call(B, caller(), Tool::List, p.now), Ok(Reply::Retry));
        p.advance(delay);
        p.state(B, Working);
        p.advance(4600 - delay);
        let waiting = p.d.call(B, caller(), Tool::List, p.now);
        if delay == 2000 {
            assert_eq!(waiting, Ok(Reply::Retry));
        } else {
            assert!(waiting.is_err());
        }
        assert!(!p.d.go(B, check.id, "old", p.now).unwrap());
        assert_eq!(
            p.d.call(B, caller(), Tool::List, p.now).is_ok(),
            delay == 2000
        );
    }
}

#[test]
fn codex_recheck_cannot_resume_a_waiting_call_in_another_turn() {
    for reset in [false, true] {
        let (mut p, _, link, check) = checking();
        p.state(B, Working);
        let start = p.now;
        let caller = || codex("old", Some(link), start);
        assert_eq!(p.d.call(B, caller(), Tool::List, p.now), Ok(Reply::Retry));
        p.advance(10);
        if reset {
            p.state(B, Idle);
            p.state(B, Working);
        }
        p.state(B, Done);
        let next = p.wake();
        assert!(p.d.call(B, caller(), Tool::List, p.now).is_err());
        assert!(!p.d.go(B, check.id, "old", p.now).unwrap());
        assert!(!p.d.go(B, next.id, "old", p.now).unwrap());
        p.state(B, Working);
        assert!(p.d.call(B, caller(), Tool::List, p.now).is_err());
        assert_eq!(p.take(B)["messages"][0]["id"], "m1");
    }
}

#[test]
fn codex_queued_turn_that_started_normally_needs_no_check() {
    for state in [Working, Blocked] {
        let (mut p, first, _) = queued();
        p.d.woken(B, first.id, true, p.now).unwrap();
        p.state(B, state);
        p.state(B, Idle);
        p.state(B, Working);
        assert_eq!(p.take(B)["messages"][0]["id"], "m1");
        p.state(B, Done);
        assert!(p.calls().is_empty());
    }
}

#[test]
fn codex_queued_turn_on_an_old_link_cannot_take_over_a_new_one() {
    let (mut p, _, old) = queued();
    p.state(B, Idle);
    let new = origin_link(&mut p, 42, Some(true));
    p.state(B, Working);
    let stale = |now| codex("old", Some(old), now);
    assert!(p.d.call(B, stale(p.now), Tool::List, p.now).is_err());
    p.post(A, "a2");
    p.state(B, Done);
    assert!(p.calls().is_empty());
    p.state(B, Working);
    let caller = codex("new", Some(new), p.now);
    p.d.call(B, caller, Tool::List, p.now).unwrap();
    p.state(B, Done);
    let w = p.wake();
    assert_eq!(w.target, Target::Link(new));
    let (go, owner) = p.d.go_with_owner(B, w.id, "new", p.now).unwrap();
    assert!(go);
    assert_eq!(owner.as_deref(), Some("parent42"));
    p.state(B, Working);
    assert!(p.d.call(B, stale(p.now), Tool::List, p.now).is_err());
    assert_eq!(p.d.tabs[&key(B)].link(Codex), Some(new));
    assert_eq!(p.d.tabs[&key(B)].session.as_deref(), Some("new"));
    let caller = codex("new", Some(new), p.now);
    p.d.call(B, caller, Tool::List, p.now).unwrap();
}

#[test]
fn codex_recheck_belongs_to_the_link_even_when_the_thread_id_matches() {
    let read = |p: &mut Pair, link| {
        let caller = codex("old", Some(link), p.now);
        p.d.call(B, caller, Tool::Read { wait_seconds: 0 }, p.now)
    };
    for new_message in [false, true] {
        let (mut p, first, old) = queued();
        p.d.woken(B, first.id, true, p.now).unwrap();
        p.state(B, Idle);
        let new = p.d.link(B, Codex, p.now).unwrap();
        p.state(B, Working);
        assert!(read(&mut p, old).is_err());
        assert_eq!(p.d.tabs[&key(B)].link(Codex), Some(new));
        p.state(B, Done);
        assert!(p.calls().is_empty());

        let active = if new_message {
            p.post(A, "a2");
            assert!(p.calls().is_empty());
            p.state(B, Working);
            let caller = codex("old", Some(new), p.now);
            p.d.call(B, caller, Tool::List, p.now).unwrap();
            p.state(B, Done);
            new
        } else {
            p.d.unlink(new, p.now);
            assert!(p.calls().is_empty());
            p.state(B, Working);
            p.state(B, Done);
            old
        };
        let wake = p.wake();
        assert_eq!(wake.target, Target::Link(active));
        assert_eq!(p.d.go(B, wake.id, "old", p.now).unwrap(), new_message);
        p.d.woken(B, wake.id, new_message, p.now).unwrap();
        assert!(p.calls().is_empty());
        p.state(B, Working);
        if new_message {
            assert!(read(&mut p, old).is_err());
            assert_eq!(p.d.tabs[&key(B)].link(Codex), Some(new));
            assert_eq!(p.delivery(1), Delivery::Unread);
        }
        assert_eq!(p.delivery(0), Delivery::Unread);
        assert_eq!(p.d.messages[0].called.unwrap().attempt, first.id);
        for count in [if new_message { 2 } else { 1 }, 0] {
            let Reply::Read(id, body) = read(&mut p, active).unwrap() else {
                panic!()
            };
            assert_eq!(body["messages"].as_array().unwrap().len(), count);
            p.d.settle(id);
        }
        p.state(B, Done);
        assert!(p.calls().is_empty());
    }
}

#[test]
fn codex_queued_turn_after_a_draft_recovers_without_another_paid_turn() {
    let (mut p, first, link) = queued();
    p.state(B, Idle);
    p.d.woken(B, first.id, true, p.now).unwrap();
    p.state(B, Working);
    let old = codex("old", Some(link), p.now);
    assert!(p.d.call(B, old, Tool::List, p.now).is_err());
    p.state(B, Done);
    let check = p.wake();
    assert_eq!(check.target, first.target);
    assert!(!p.d.go(B, check.id, "old", p.now).unwrap());
    p.d.woken(B, check.id, false, p.now).unwrap();
    assert!(p.calls().is_empty());
    assert_eq!(p.d.messages[0].called.unwrap().attempt, first.id);
    p.state(B, Idle);
    p.state(B, Working);
    assert_eq!(p.take(B)["messages"][0]["id"], "m1");
    p.state(B, Done);
    assert!(p.calls().is_empty());
}

#[test]
fn codex_queued_turn_can_start_during_the_check_but_cannot_queue_more_work() {
    for state in [Working, Blocked] {
        let (mut p, _, link, check) = checking();
        p.post(A, "a2");
        assert!(p.calls().is_empty());
        p.advance(10);
        p.state(B, state);
        let started = p.now;
        let caller = || codex("old", Some(link), started);
        assert_eq!(p.d.call(B, caller(), Tool::List, p.now), Ok(Reply::Retry));
        p.advance(100);
        assert!(!p.d.go(B, check.id, "old", p.now).unwrap());
        assert!(matches!(
            p.d.call(B, caller(), Tool::List, p.now),
            Ok(Reply::Result(_))
        ));
        assert!(p.d.messages[1].called.is_none());
        p.state(B, Done);
        let next = p.wake();
        assert!(p.d.go(B, next.id, "old", p.now).unwrap());
    }
}

#[test]
fn codex_queued_turn_requires_a_current_check_of_the_same_thread() {
    for change in 0..6 {
        let (mut p, _, link, check) = checking();
        p.state(B, Working);
        match change {
            0 => p.state(B, Idle),
            1 => p.state(B, Done),
            2 => p.advance(70000),
            3 => {
                p.d.link(B, Codex, p.now).unwrap();
            }
            4 => {
                let other = p.d.link(B, Claude, p.now).unwrap();
                p.d.unlink(other, p.now);
            }
            _ => {}
        }
        let thread = if change == 5 { "different" } else { "old" };
        assert!(!p.d.go(B, check.id, thread, p.now).unwrap());
        if change == 5 {
            p.state(B, Done);
            assert!(p.calls().is_empty());
        }
        p.state(B, Working);
        let old = codex("old", Some(link), p.now);
        assert!(p.d.call(B, old, Tool::List, p.now).is_err());
    }
}

#[test]
fn codex_queued_turn_wait_for_a_check_is_bounded() {
    let (mut p, _, link, check) = checking();
    p.state(B, Working);
    let start = p.now;
    let caller = || codex("old", Some(link), start);
    assert_eq!(p.d.call(B, caller(), Tool::List, p.now), Ok(Reply::Retry));
    p.advance(5000);
    assert!(p.d.call(B, caller(), Tool::List, p.now).is_err());
    p.d.woken(B, check.id, false, p.now).unwrap();
    let old = codex("old", Some(link), p.now);
    assert!(p.d.call(B, old, Tool::List, p.now).is_err());
}

#[test]
fn codex_queued_turn_check_cannot_displace_a_new_conversation_or_its_wait() {
    let (mut p, _, link, check) = checking();
    p.state(B, Working);
    let new = codex("new", Some(link), p.now);
    p.d.call(B, new, Tool::List, p.now).unwrap();
    p.take(B);
    let wait = p.wait(B);
    assert!(!p.d.go(B, check.id, "old", p.now).unwrap());
    let old = codex("old", Some(link), p.now);
    assert!(p.d.call(B, old, Tool::List, p.now).is_err());
    assert_eq!(p.d.tabs[&key(B)].session.as_deref(), Some("new"));
    assert_eq!(p.poll(B, wait), Reply::Wait(wait));
    p.state(B, Done);
    assert_eq!(p.post(A, "a2")["arrives"], "now");
    assert!(p.calls().is_empty());
    assert!(matches!(p.poll(B, wait), Reply::Read(_, _)));
}

#[test]
fn codex_queued_turn_can_share_a_check_with_a_late_message_on_done() {
    let (mut p, first, _, check) = checking();
    assert_eq!(p.take(A)["sent"][0]["arrives"], "after_turn");
    assert_eq!(p.post(A, "a2")["arrives"], "now");
    assert!(p.calls().is_empty());
    let (go, owner) = p.d.go_with_owner(B, check.id, "old", p.now).unwrap();
    assert!(go);
    assert_eq!(owner.as_ref(), p.d.tabs[&key(B)].codex_owners.first());
    assert_eq!(p.d.messages[0].called.unwrap().attempt, first.id);
    assert_eq!(p.d.messages[1].called.unwrap().attempt, check.id);
    p.state(B, Working);
    assert_eq!(p.take(B)["messages"].as_array().unwrap().len(), 2);
}

#[test]
fn codex_queued_turn_can_recover_after_a_failed_check_on_a_fresh_done() {
    for thread in ["old", "different"] {
        let (mut p, first, link, check) = checking();
        p.d.woken(B, first.id, true, p.now).unwrap();
        p.d.woken(B, check.id, false, p.now).unwrap();
        assert!(p.calls().is_empty());
        p.state(B, Working);
        p.post(A, "a2");
        p.state(B, Done);
        let stale = p.wake();
        p.state(B, Working);
        p.state(B, Idle);
        assert!(!p.d.go(B, stale.id, "old", p.now).unwrap());
        p.state(B, Working);
        let old = |now| codex("old", Some(link), now);
        assert!(p.d.call(B, old(p.now), Tool::List, p.now).is_err());
        p.state(B, Done);
        let fresh = p.wake();
        assert!(p.d.go(B, fresh.id, thread, p.now).unwrap());
        let agent = p.d.tabs[&key(B)].agent.as_ref().unwrap();
        assert_eq!(agent.queued.len(), if thread == "old" { 1 } else { 2 });
        p.state(B, Working);
        if thread != "old" {
            assert!(p.d.call(B, old(p.now), Tool::List, p.now).is_err());
        }
        assert_eq!(p.take(B)["messages"].as_array().unwrap().len(), 2);
    }
}

#[test]
fn codex_queued_turn_check_and_a_new_message_share_one_lookup() {
    let (mut p, first, link) = queued();
    p.state(B, Idle);
    p.state(B, Working);
    p.post(A, "a2");
    p.state(B, Done);
    let next = p.wake();
    assert!(p.d.go(B, next.id, "old", p.now).unwrap());
    assert!(p.calls().is_empty());
    p.state(B, Idle);
    p.state(B, Working);
    p.d.woken(B, first.id, false, p.now).unwrap();
    let old = |now| codex("old", Some(link), now);
    assert!(p.d.call(B, old(p.now), Tool::List, p.now).is_err());
    p.d.woken(B, next.id, false, p.now).unwrap();
    p.d.call(B, old(p.now), Tool::List, p.now).unwrap();
    assert_eq!(p.d.messages[0].called.unwrap().attempt, first.id);
    assert!(p.d.messages[1].called.is_none());
}

#[test]
fn codex_call_must_be_on_screen_within_two_seconds() {
    for state in [Done, Idle, Error, Unknown] {
        let mut p = Pair::new(Claude, Codex);
        p.list(B);
        p.state(B, Working);
        p.state(B, state);
        let started = p.now;
        let call = |p: &mut Pair| {
            p.d.call(
                B,
                Caller::Codex {
                    thread: "other",
                    started,
                    link: None,
                    user_turn: false,
                },
                Tool::List,
                p.now,
            )
        };
        p.advance(1999);
        assert_eq!(call(&mut p).unwrap(), Reply::Retry);
        p.advance(1);
        assert!(
            call(&mut p)
                .unwrap_err()
                .contains(STRINGS.get("errors.screen"))
        );
        assert_eq!(p.d.tabs[&key(B)].session.as_deref(), Some(B));
        p.advance(1);
        p.state(B, Working);
        assert!(call(&mut p).is_err());
        p.list(B);
    }
    for state in [Working, Blocked] {
        let mut p = Pair::new(Claude, Codex);
        p.state(B, Idle);
        let started = p.now;
        p.advance(2000);
        p.state(B, state);
        p.advance(1);
        let caller = Caller::Codex {
            thread: "active",
            started,
            link: None,
            user_turn: false,
        };
        assert!(matches!(
            p.d.call(B, caller, Tool::List, p.now),
            Ok(Reply::Result(_))
        ));
    }
}

#[test]
fn codex_after_a_prompt_may_be_on_screen() {
    let mut p = Pair::new(Claude, Codex);
    p.state(B, Idle);
    p.d.prompt(&key(B), p.now);
    p.d.link(B, Codex, p.now).unwrap();
    p.list(B);
}

#[test]
fn a_program_continued_after_a_prompt_is_called_again() {
    for kind in [Claude, Codex] {
        let mut p = Pair::new(Claude, kind);
        let link = p.d.tabs[&key(B)].links[0].0;
        p.d.prompt(&key(B), p.now);
        assert_eq!(p.list(A)["agents"], json!([]));
        p.state(B, Working);
        let caller = match kind {
            Claude => claude(None, None),
            Codex => Caller::Codex {
                thread: B,
                started: p.now,
                link: Some(link),
                user_turn: false,
            },
        };
        p.d.call(B, caller, Tool::List, p.now).unwrap();
        p.post(A, "a3");
        let target = if kind == Claude {
            Target::Hook(p.rest(B, Source::Stop))
        } else {
            Target::Link(link)
        };
        p.state(B, Done);
        assert_eq!(p.wake().target, target);
    }
}

#[test]
fn interrupted_read_ends_grace_only_for_calls_before_a_stopped_turn() {
    for kind in [Claude, Codex] {
        for (before, after, stopped) in [
            (Working, Idle, true),
            (Blocked, Error, true),
            (Done, Idle, false),
            (Unknown, Idle, false),
            (Working, Unknown, false),
        ] {
            let mut p = Pair::new(Claude, kind);
            p.state(B, Done);
            if kind == Claude {
                p.rest(B, Source::Stop);
            }
            p.post(A, "a2");
            let first = p.wake();
            if kind == Codex {
                assert!(p.d.go(B, first.id, B, p.now).unwrap());
                p.d.woken(B, first.id, true, p.now).unwrap();
            }
            p.state(B, before);
            p.state(B, after);
            let status = if stopped { "needs_user" } else { "after_turn" };
            assert_eq!(p.take(A)["sent"][0]["arrives"], status);
            p.state(B, Working);
            assert_eq!(p.take(A)["sent"][0]["arrives"], status);
            p.state(B, Done);
            if kind == Claude {
                p.rest(B, Source::Stop);
            } else if matches!(before, Done | Unknown) {
                let check = p.wake();
                assert!(!p.d.go(B, check.id, B, p.now).unwrap());
            }
            assert!(p.calls().is_empty());
            p.post(A, "a2");
            let second = p.wake();
            if kind == Codex {
                assert!(p.d.go(B, second.id, B, p.now).unwrap());
            }
            let sent = p.take(A);
            assert_eq!(sent["sent"][0]["arrives"], status);
            assert_eq!(sent["sent"][1]["arrives"], "after_turn");
            assert_eq!(p.d.messages[0].called.unwrap().attempt, first.id);
        }
    }
}

#[test]
fn a_call_is_not_expected_any_more_after_an_interruption() {
    for state in [Idle, Error, Unknown] {
        let mut p = Pair::new(Claude, Claude);
        p.rest(B, Source::Stop);
        p.state(B, Done);
        p.post(A, "a2");
        p.wake();
        p.state(B, Working);
        p.state(B, state);
        p.advance(3000);
        assert_eq!(p.post(A, "a2")["arrives"], "needs_user");

        let (mut p, w) = looking();
        assert_eq!(p.post(A, "a2")["arrives"], "now");
        p.state(B, state);
        assert_eq!(p.post(A, "a2")["arrives"], "needs_user");
        assert!(!p.d.go(B, w.id, B, p.now).unwrap());

        let (mut p, w) = looking();
        assert!(p.d.go(B, w.id, B, p.now).unwrap());
        assert_eq!(p.post(A, "a2")["arrives"], "after_turn");
        p.state(B, Working);
        p.state(B, state);
        assert_eq!(p.post(A, "a2")["arrives"], "needs_user");
    }
}

#[test]
fn the_sender_does_not_wait_for_an_obsolete_codex_lookup() {
    for interruption in [Some(Idle), Some(Error), None] {
        let (mut p, wake) = looking();
        let wait = p.wait(A);
        if let Some(state) = interruption {
            p.state(B, state);
        } else {
            p.d.link(B, Codex, p.now).unwrap();
        }
        p.advance(10000);
        let Reply::Read(id, v) = p.poll(A, wait) else {
            panic!("{}", STRINGS.get("diagnostic.obsoleteLookup"))
        };
        assert_eq!(v["sent"][0]["arrives"], "needs_user");
        let prompt = v["sent"][0]["tell_user"].as_str().unwrap();
        assert!(prompt.contains(STRINGS.get("place.secondTab")));
        p.d.settle(id);
        assert!(!p.d.go(B, wake.id, B, p.now).unwrap());
        assert_eq!(p.delivery(0), Delivery::Unread);
    }
}

#[test]
fn codex_latest_link_once_per_done() {
    let mut p = Pair::new(Claude, Codex);
    let link = p.d.link(B, Codex, p.now).unwrap();
    for state in [Idle, Error, Working, Blocked] {
        p.state(B, state);
        let arrives = if matches!(state, Working | Blocked) {
            "after_turn"
        } else {
            "needs_user"
        };
        assert_eq!(p.post(A, "a2")["arrives"], arrives);
        assert!(p.calls().is_empty());
    }
    p.state(B, Done);
    assert_eq!(p.list(A)["agents"][0]["arrives"], "now");
    let w = p.wake();
    assert_eq!(w.target, Target::Link(link));
    assert_eq!(p.post(A, "a2")["arrives"], "now");
    p.state(B, Done);
    assert!(p.calls().is_empty());
    assert!(!p.d.go(A, w.id, "other", p.now).unwrap());
    assert!(p.d.go(B, w.id, "new", p.now).unwrap());
    assert!(!p.d.go(B, w.id, "other", p.now).unwrap());
    assert_eq!(p.d.tabs[&key(B)].session.as_deref(), Some("new"));
    assert_eq!(p.post(A, "a2")["arrives"], "after_turn");
    p.d.woken(B, w.id, true, p.now).unwrap();
    assert!(p.calls().is_empty());
    p.state(B, Working);
    p.state(B, Done);
    let next = p.wake();
    assert_eq!(next.target, Target::Link(link));
    assert!(p.d.messages[5].called.is_none());
    assert!(p.d.go(B, next.id, "new", p.now).unwrap());
    for m in &p.d.messages[..5] {
        assert_eq!(m.called.unwrap().attempt, w.id);
    }
    assert_eq!(p.d.messages[5].called.unwrap().attempt, next.id);
}

#[test]
fn codex_that_called_last_is_called_instead_of_a_newer_suspended_one() {
    let mut p = Pair::new(Claude, Codex);
    let first = p.d.tabs[&key(B)].links[0].0;
    p.d.link(B, Codex, p.now).unwrap();
    p.d.link(B, Codex, p.now).unwrap();
    let caller = Caller::Codex {
        thread: B,
        started: p.now,
        link: Some(first),
        user_turn: false,
    };
    let nobody = Tool::Send {
        to: "a0",
        text: STRINGS.get("payload.hi"),
        time: stamp(),
        priority: Priority::Normal,
    };
    p.d.call(B, caller, nobody, p.now).unwrap_err();
    p.post(A, "a2");
    p.state(B, Done);
    assert_eq!(p.wake().target, Target::Link(first));
}

#[test]
fn codex_without_links_can_read_but_cannot_be_called() {
    let mut p = Pair::new(Claude, Codex);
    let id = p.d.tabs[&key(B)].links[0].0;
    p.d.unlink(id, p.now);
    p.state(B, Working);
    assert_eq!(p.post(A, "a2")["arrives"], "needs_user");
    p.state(B, Done);
    assert!(p.calls().is_empty());
    p.state(B, Working);
    assert_eq!(p.take(B)["messages"][0]["id"], "m1");
}

#[test]
fn codex_lookup_failures_need_a_new_done() {
    for failure in 0..5 {
        let (mut p, w) = looking();
        let Target::Link(link) = w.target else {
            panic!()
        };
        match failure {
            0 => p.d.unwritten(w.id, p.now),
            1 => p.d.woken(B, w.id, false, p.now).unwrap(),
            2 => {
                p.d.unlink(link, p.now);
                p.d.link(B, Codex, p.now).unwrap();
            }
            3 => {
                p.advance(70000);
                p.sweep(Setting::All, "same");
            }
            _ => {
                assert!(p.d.go(B, w.id, B, p.now).unwrap());
                p.d.woken(B, w.id, false, p.now).unwrap();
            }
        }
        assert!(!p.d.go(B, w.id, "other", p.now).unwrap());
        assert!(p.d.messages[0].called.is_none());
        assert!(p.calls().is_empty());
        assert_eq!(p.take(A)["sent"][0]["arrives"], "needs_user");
        p.state(B, Working);
        p.state(B, Done);
        let next = p.wake();
        assert!(p.d.go(B, next.id, B, p.now).unwrap());
    }
}

#[test]
fn codex_lookup_and_grace_are_measured_from_different_events() {
    let (mut p, w) = looking();
    p.advance(69999);
    p.sweep(Setting::All, "same");
    assert_eq!(p.take(A)["sent"][0]["arrives"], "now");
    assert!(p.d.go(B, w.id, B, p.now).unwrap());
    let Target::Link(link) = w.target else {
        panic!()
    };
    p.d.unlink(link, p.now);
    p.advance(29999);
    assert_eq!(p.take(A)["sent"][0]["arrives"], "after_turn");
    p.advance(1);
    assert_eq!(p.take(A)["sent"][0]["arrives"], "needs_user");
    p.state(B, Blocked);
    assert_eq!(p.take(A)["sent"][0]["arrives"], "after_turn");
    p.d.link(B, Codex, p.now).unwrap();
    p.state(B, Done);
    assert!(p.calls().is_empty());
}

#[test]
fn codex_lookup_ends_without_a_sweep() {
    let (mut p, w) = looking();
    p.advance(69999);
    assert_eq!(p.take(A)["sent"][0]["arrives"], "now");
    p.advance(1);
    assert!(!p.d.go(B, w.id, B, p.now).unwrap());
    let (mut p, _) = looking();
    p.advance(70000);
    assert!(p.calls().is_empty());
    assert_eq!(p.take(A)["sent"][0]["arrives"], "needs_user");
}

#[test]
fn codex_stale_go_or_woken_cannot_change_a_new_attempt() {
    let (mut p, old) = looking();
    p.post(A, "a2");
    p.state(B, Working);
    p.state(B, Done);
    let next = p.wake();
    assert!(!p.d.go(B, old.id, "other", p.now).unwrap());
    p.d.woken(B, old.id, false, p.now).unwrap();
    p.d.unwritten(old.id, p.now);
    assert!(p.d.tabs[&key(B)].session.is_none());
    assert!(p.d.messages.iter().all(|m| m.called.is_none()));
    assert!(p.d.go(B, next.id, B, p.now).unwrap());
    assert!(
        p.d.messages
            .iter()
            .all(|m| m.called.unwrap().attempt == next.id)
    );
    p.state(B, Working);
    p.state(B, Done);
    assert!(p.calls().is_empty());
}

#[test]
fn codex_next_done_ends_a_search_that_still_runs() {
    let (mut p, old) = looking();
    p.state(B, Working);
    assert!(p.calls().is_empty());
    p.state(B, Done);
    let next = p.wake();
    assert_ne!(next.id, old.id);
    assert!(!p.d.go(B, old.id, B, p.now).unwrap());
    assert!(p.d.go(B, next.id, B, p.now).unwrap());
}

#[test]
fn a_new_program_on_the_same_line_does_not_inherit_a_finished_turn() {
    for (first, second) in [(Claude, Codex), (Codex, Claude)] {
        let mut p = Pair::new(Claude, first);
        p.state(B, Working);
        p.state(B, Done);
        let link = p.d.tabs[&key(B)].links[0].0;
        p.d.unlink(link, p.now);
        p.d.link(B, second, p.now).unwrap();
        p.post(A, "a3");
        assert!(p.calls().is_empty());
        if second == Claude {
            p.rest(B, Source::Startup);
            assert!(p.calls().is_empty());
            p.state(B, Idle);
            assert!(p.calls().is_empty());
            p.state(B, Working);
        } else {
            p.state(B, Working);
            p.state(B, Done);
        }
        p.wake();
    }
}

#[test]
fn a_replacement_link_cannot_reuse_a_done_even_if_it_is_reported_again() {
    for kind in [Claude, Codex] {
        for overlap in [false, true] {
            let mut p = Pair::new(Claude, kind);
            p.state(B, Working);
            p.state(B, Done);
            let old = p.d.tabs[&key(B)].links[0].0;
            if !overlap {
                p.d.unlink(old, p.now);
            }
            let link = p.d.link(B, kind, p.now).unwrap();
            let target = match kind {
                Claude => Target::Hook(p.d.rest(B, "next", Source::Startup, p.now).unwrap()),
                Codex => Target::Link(link),
            };
            p.post(A, "a2");
            assert!(p.calls().is_empty());
            p.state(B, Done);
            assert!(p.calls().is_empty());
            p.state(B, Working);
            p.state(B, Done);
            if overlap {
                p.d.unlink(old, p.now);
            }
            assert_eq!(p.wake().target, target);
        }
    }
}

#[test]
fn a_new_claude_startup_hook_can_arrive_before_either_link_changes() {
    let mut p = Pair::new(Claude, Claude);
    p.state(B, Working);
    p.state(B, Done);
    p.post(A, "a2");
    let hook = p.d.rest(B, "next", Source::Startup, p.now).unwrap();
    assert!(p.calls().is_empty());
    p.d.link(B, Claude, p.now).unwrap();
    p.state(B, Idle);
    assert!(p.calls().is_empty());
    p.state(B, Working);
    assert_eq!(p.wake().target, Target::Hook(hook));
}

#[test]
fn claude_reconnect_needs_a_new_turn_even_in_the_same_session() {
    for stop_first in [true, false] {
        let mut p = Pair::new(Claude, Claude);
        p.state(B, Working);
        p.state(B, Done);
        let stop = stop_first.then(|| p.rest(B, Source::Stop));
        let old = p.d.tabs[&key(B)].link(Claude).unwrap();
        p.d.unlink(old, p.now);
        p.d.link(B, Claude, p.now).unwrap();
        let stop = stop.unwrap_or_else(|| p.rest(B, Source::Stop));
        assert_eq!(p.post(A, "a2")["arrives"], "needs_user");
        assert!(p.calls().is_empty());
        p.d.gone(stop, p.now);
        p.state(B, Working);
        p.state(B, Done);
        let fresh = p.rest(B, Source::Stop);
        assert_eq!(p.wake().target, Target::Hook(fresh));
        assert!(p.calls().is_empty());
    }
}

#[test]
fn a_new_codex_link_invalidates_a_lookup_on_the_old_link() {
    let (mut p, wake) = looking();
    let link = p.d.link(B, Codex, p.now).unwrap();
    assert!(!p.d.go(B, wake.id, B, p.now).unwrap());
    assert!(p.calls().is_empty());
    p.state(B, Working);
    p.state(B, Done);
    assert_eq!(p.wake().target, Target::Link(link));
}

#[test]
fn overlapping_links_wait_for_a_tool_call_from_the_new_program() {
    for (first, second) in [(Claude, Codex), (Codex, Claude)] {
        let mut p = Pair::new(Claude, first);
        let old = p.d.tabs[&key(B)].links[0].0;
        p.state(B, Working);
        p.state(B, Done);
        let new = p.d.link(B, second, p.now).unwrap();
        let caller = |now| match second {
            Claude => claude(Some(new), None),
            Codex => Caller::Codex {
                thread: "next",
                started: now,
                link: Some(new),
                user_turn: false,
            },
        };
        assert_eq!(p.list(A)["agents"][0]["to"], "a2");
        p.state(B, Working);
        assert!(p.d.call(B, caller(p.now), Tool::List, p.now).is_err());
        p.post(A, "a2");
        p.d.unlink(old, p.now);
        p.state(B, Done);
        assert!(p.calls().is_empty());
        assert_eq!(p.list(A)["agents"][0]["to"], "a2");
        assert_eq!(p.delivery(0), Delivery::Unread);
        if second == Claude {
            assert!(p.d.rest(B, "stale", Source::Stop, p.now).is_err());
            assert_eq!(p.list(A)["agents"][0]["to"], "a2");
        }

        p.state(B, Working);
        p.d.call(B, caller(p.now), Tool::List, p.now).unwrap();
        assert_eq!(p.list(A)["agents"][0]["to"], "a3");
        assert_eq!(p.delivery(0), Delivery::Undelivered);
        p.post(A, "a3");
        assert!(p.calls().is_empty());
        p.state(B, Done);
        p.d.unlink(old, p.now);
        let target = match second {
            Claude => Target::Hook(p.rest(B, Source::Stop)),
            Codex => Target::Link(new),
        };
        assert_eq!(p.wake().target, target);
        assert!(p.calls().is_empty());
    }
}

#[test]
fn overlapping_links_never_wake_a_suspended_codex_on_disconnect() {
    let mut p = Pair::new(Claude, Claude);
    let first = p.d.link(B, Codex, p.now).unwrap();
    let second = p.d.link(B, Codex, p.now).unwrap();
    p.d.prompt(&key(B), p.now);
    p.state(B, Working);
    let caller = |link, now| Caller::Codex {
        thread: "main",
        started: now,
        link: Some(link),
        user_turn: false,
    };
    p.d.call(B, caller(first, p.now), Tool::List, p.now)
        .unwrap();
    p.post(A, "a3");
    p.state(B, Done);
    let w = p.wake();
    assert_eq!(w.target, Target::Link(first));
    p.d.unlink(first, p.now);
    assert!(!p.d.go(B, w.id, "main", p.now).unwrap());
    p.state(B, Working);
    p.state(B, Done);
    assert!(p.calls().is_empty());
    p.state(B, Working);
    p.d.call(B, caller(second, p.now), Tool::List, p.now)
        .unwrap();
    p.state(B, Done);
    assert_eq!(p.wake().target, Target::Link(second));
}

#[test]
fn handoff_send_rejects_the_old_address_even_with_a_suspended_link_of_the_same_kind() {
    let mut p = Pair::new(Claude, Claude);
    p.d.prompt(&key(B), p.now);
    let owner = p.d.link(B, Claude, p.now).unwrap();
    p.d.link(B, Codex, p.now).unwrap();
    p.d.unlink(owner, p.now);
    let error = p.send(A, "a3", STRINGS.get("payload.new")).unwrap_err();
    assert!(error.contains(STRINGS.get("guidance.secondTabName")));
    assert!(error.contains(STRINGS.get("guidance.checkMessages")));
    assert!(error.contains("list_tab_agents"));
    assert!(p.d.page().is_empty());
    assert!(!p.d.take_changed());
    assert_eq!(p.d.tabs[&key(A)].sent, 0);
    p.d.link(B, Claude, p.now).unwrap();
    let sent = p.post(A, "a3");
    assert_eq!(sent["id"], "m1");
    assert_eq!(sent["arrives"], "needs_user");
    assert!(p.calls().is_empty());
}

#[test]
fn handoff_send_preserves_the_free_reply_for_the_asking_agent() {
    let mut p = Pair::new(Claude, Codex);
    let owner = p.d.tabs[&key(B)].links[0].0;
    p.post(B, "a1");
    p.take(A);
    let page = p.d.page();
    p.d.take_changed();
    let other = p.d.link(B, Claude, p.now).unwrap();
    p.d.unlink(owner, p.now);
    let error = p.send(A, "m1", STRINGS.get("payload.answer")).unwrap_err();
    assert!(error.contains(STRINGS.get("errors.reconnect")));
    assert_eq!(p.d.page(), page);
    assert!(!p.d.take_changed());
    assert!(!p.d.messages[0].answered);
    assert_eq!(p.d.tabs[&key(A)].sent, 0);
    p.state(B, Done);
    p.d.link(B, Codex, p.now).unwrap();
    p.d.unlink(other, p.now);
    let reply = p.post(A, "m1");
    assert_eq!(reply["id"], "m2");
    assert_eq!(reply["arrives"], "needs_user");
    assert_eq!(p.d.tabs[&key(A)].sent, 0);
    assert!(p.d.messages[0].answered);
    assert!(p.calls().is_empty());
    p.state(B, Working);
    assert_eq!(p.take(B)["messages"][0]["answers"], "m1");
}

#[test]
fn handoff_send_an_old_wait_does_not_promise_delivery_to_the_next_program() {
    let mut p = Pair::new(Claude, Claude);
    let owner = p.d.tabs[&key(B)].links[0].0;
    let wait = p.wait(B);
    let next = p.d.link(B, Codex, p.now).unwrap();
    assert_eq!(p.post(A, "a2")["arrives"], "now");
    p.d.unlink(owner, p.now);
    assert_eq!(p.list(A)["agents"][0]["arrives"], "needs_user");
    assert_eq!(p.take(A)["sent"][0]["arrives"], "needs_user");
    p.state(B, Working);
    let caller = Caller::Codex {
        thread: B,
        started: p.now,
        link: Some(next),
        user_turn: false,
    };
    p.d.call(B, caller, Tool::List, p.now).unwrap();
    assert!(p.d.poll(B, wait, p.now).is_err());
    assert_eq!(p.delivery(0), Delivery::Undelivered);
    p.state(B, Done);
    assert!(p.calls().is_empty());
}

#[test]
fn overlap_cancels_a_lookup_until_the_owner_calls_after_the_conflict() {
    let (mut p, w) = looking();
    let Target::Link(owner) = w.target else {
        panic!()
    };
    let other = p.d.link(B, Claude, p.now).unwrap();
    assert!(!p.d.go(B, w.id, "old", p.now).unwrap());
    assert_eq!(p.take(A)["sent"][0]["arrives"], "needs_user");
    let caller = |now| Caller::Codex {
        thread: B,
        started: now,
        link: Some(owner),
        user_turn: false,
    };
    p.state(B, Working);
    p.d.call(B, caller(p.now), Tool::List, p.now).unwrap();
    p.state(B, Done);
    assert!(p.calls().is_empty());
    p.d.unlink(other, p.now);
    assert_eq!(p.post(A, "a2")["arrives"], "needs_user");
    p.state(B, Working);
    // An unidentified caller can still read, but cannot resume automatic calls.
    p.list(B);
    p.state(B, Done);
    assert!(p.calls().is_empty());
    p.state(B, Working);
    p.d.call(B, caller(p.now), Tool::List, p.now).unwrap();
    p.state(B, Done);
    let fresh = p.wake();
    assert_eq!(fresh.target, w.target);
    assert!(!p.d.go(B, w.id, "old", p.now).unwrap());
    assert!(p.d.go(B, fresh.id, B, p.now).unwrap());
}

#[test]
fn overlap_cannot_reuse_a_given_call_or_treat_a_reconnecting_owner_as_alone() {
    let (mut p, w) = looking();
    assert!(p.d.go(B, w.id, B, p.now).unwrap());
    let Target::Link(old) = w.target else {
        panic!()
    };
    let other = p.d.link(B, Claude, p.now).unwrap();
    p.d.unlink(old, p.now);
    let link = p.d.link(B, Codex, p.now).unwrap();
    p.state(B, Working);
    p.state(B, Done);
    assert_eq!(p.post(A, "a2")["arrives"], "needs_user");
    assert!(p.calls().is_empty());
    p.d.unlink(other, p.now);
    assert!(p.calls().is_empty());
    p.state(B, Working);
    let caller = Caller::Codex {
        thread: B,
        started: p.now,
        link: Some(link),
        user_turn: false,
    };
    p.d.call(B, caller, Tool::List, p.now).unwrap();
    p.state(B, Done);
    let next = p.wake();
    assert!(p.d.go(B, next.id, B, p.now).unwrap());
    assert_eq!(p.d.messages[0].called.unwrap().attempt, w.id);
    assert_eq!(p.d.messages[1].called.unwrap().attempt, next.id);
}

#[test]
fn overlap_ends_claude_hooks_but_preserves_the_owners_waiting_read() {
    let mut p = Pair::new(Claude, Claude);
    p.state(B, Working);
    let old = p.rest(B, Source::Stop);
    let wait = p.wait(B);
    let other = p.d.link(B, Codex, p.now).unwrap();
    assert!(!p.d.resting(old));
    assert_eq!(p.post(A, "a2")["arrives"], "now");
    let Reply::Read(id, v) = p.poll(B, wait) else {
        panic!()
    };
    assert_eq!(v["messages"][0]["id"], "m1");
    p.d.settle(id);
    assert_eq!(p.post(A, "a2")["arrives"], "needs_user");
    for source in [Source::Startup, Source::Stop] {
        let _ = p.d.rest(B, B, source, p.now);
        p.state(B, Working);
        assert!(p.calls().is_empty());
    }
    p.d.unlink(other, p.now);
    let _ = p.d.rest(B, B, Source::Stop, p.now);
    assert_eq!(p.list(A)["agents"][0]["arrives"], "needs_user");
    assert!(p.calls().is_empty());
    let new = p.d.rest(B, "new", Source::Startup, p.now).unwrap();
    assert_eq!(p.wake().target, Target::Hook(new));
}

#[test]
fn claude_overlap_switch_ends_old_replies_and_waits_without_resuming_calls() {
    for source in [Source::Clear, Source::Resume] {
        let mut p = Pair::new(Claude, Claude);
        let owner = p.d.tabs[&key(B)].link(Claude).unwrap();
        p.d.use_session(B, B, Some("old"), p.now).unwrap();
        p.post(B, "a1");
        p.take(A);
        let wait = p.wait(B);
        p.post(A, "m1");
        p.state(B, Done);
        let other = p.d.link(B, Codex, p.now).unwrap();
        assert_eq!(p.d.rest(B, "next", source, p.now), Err(ENDED.into()));
        assert!(
            p.send(A, "m1", STRINGS.get("payload.late"))
                .unwrap_err()
                .contains("a2")
        );
        assert_eq!(p.delivery(1), Delivery::Undelivered);
        assert!(p.d.poll(B, wait, p.now).is_err());
        let tab = &p.d.tabs[&key(B)];
        assert!(tab.paused && tab.hook.is_none() && tab.done_at.is_none());
        assert!(tab.link(Claude).is_none());
        assert_eq!(p.post(A, "a2")["arrives"], "needs_user");
        let old = claude(Some(owner), Some("old"));
        let read = Tool::Read { wait_seconds: 0 };
        assert!(p.d.call(B, old, read, p.now).is_err());
        assert_eq!(p.delivery(2), Delivery::Unread);
        p.d.unlink(other, p.now);
        assert!(p.calls().is_empty());
        let current = claude(Some(owner), None);
        p.d.call(B, current, Tool::List, p.now).unwrap();
        assert!(p.calls().is_empty());
        p.state(B, Working);
        p.state(B, Done);
        let hook = p.d.rest(B, "next", Source::Stop, p.now).unwrap();
        assert_eq!(p.wake().target, Target::Hook(hook));
        assert!(p.calls().is_empty());
        let body = p.take(B);
        assert_eq!(body["messages"].as_array().unwrap().len(), 1);
        assert_eq!(body["messages"][0]["id"], "m3");
    }
}

#[test]
fn claude_overlap_switch_can_identify_the_first_session_despite_a_suspended_link() {
    let mut p = Pair::new(Claude, Claude);
    p.d.prompt(&key(B), p.now);
    p.d.link(B, Claude, p.now).unwrap();
    let wait = p.wait(B);
    p.d.link(B, Codex, p.now).unwrap();
    assert_eq!(p.d.rest(B, "next", Source::Clear, p.now), Err(ENDED.into()));
    assert!(p.d.poll(B, wait, p.now).is_err());
    assert_eq!(p.d.tabs[&key(B)].session.as_deref(), Some("next"));
}

#[test]
fn claude_overlap_switch_ignores_ambiguous_hooks() {
    for (owner, extra, source, session) in [
        (Claude, false, Source::Startup, "next"),
        (Claude, false, Source::Stop, "next"),
        (Claude, false, Source::Resume, B),
        (Claude, true, Source::Clear, "next"),
        (Codex, false, Source::Resume, "next"),
    ] {
        let mut p = Pair::new(Claude, owner);
        let wait = p.wait(B);
        if extra {
            p.d.link(B, Claude, p.now).unwrap();
        }
        let other = if owner == Claude { Codex } else { Claude };
        p.d.link(B, other, p.now).unwrap();
        assert_eq!(p.d.rest(B, session, source, p.now), Err(ENDED.into()));
        assert_eq!(p.d.tabs[&key(B)].session.as_deref(), Some(B));
        assert_eq!(p.poll(B, wait), Reply::Wait(wait));
    }
}

#[test]
fn overlap_a_new_claude_startup_can_identify_the_only_remaining_program() {
    let mut p = Pair::new(Claude, Codex);
    let old = p.d.tabs[&key(B)].links[0].0;
    let wait = p.wait(B);
    p.d.link(B, Claude, p.now).unwrap();
    p.d.unlink(old, p.now);
    let hook = p.d.rest(B, "new", Source::Startup, p.now).unwrap();
    assert!(p.d.poll(B, wait, p.now).is_err());
    p.state(B, Idle);
    assert_eq!(p.list(A)["agents"][0]["agent"], STRINGS.get("agent.claude"));
    p.post(A, "a3");
    assert_eq!(p.wake().target, Target::Hook(hook));
}

#[test]
fn overlap_a_prompt_excludes_suspended_links_until_they_call_again() {
    let mut p = Pair::new(Claude, Codex);
    let old = p.d.tabs[&key(B)].links[0].0;
    p.d.prompt(&key(B), p.now);
    let current = p.d.link(B, Codex, p.now).unwrap();
    assert_eq!(p.d.blockers(B, Claude), [current]);
    p.state(B, Working);
    let caller = Caller::Codex {
        thread: B,
        started: p.now,
        link: Some(old),
        user_turn: false,
    };
    p.d.call(B, caller, Tool::List, p.now).unwrap();
    assert!(p.d.blockers(B, Claude).contains(&old));
    p.d.link(B, Claude, p.now).unwrap();
    p.d.prompt(&key(B), p.now);
    assert!(p.d.blockers(B, Claude).is_empty());
    assert!(p.d.blockers(B, Codex).is_empty());
    p.d.link(B, Claude, p.now).unwrap();
    let hook = p.rest(B, Source::Startup);
    p.state(B, Idle);
    p.post(A, "a4");
    assert_eq!(p.wake().target, Target::Hook(hook));
}

#[test]
fn overlap_a_refused_call_from_a_suspended_program_still_blocks_automatic_calls() {
    let mut p = Pair::new(Claude, Claude);
    let old = p.d.tabs[&key(B)].links[0].0;
    p.d.prompt(&key(B), p.now);
    p.d.link(B, Codex, p.now).unwrap();
    p.state(B, Working);
    let caller = claude(Some(old), None);
    assert!(p.d.call(B, caller, Tool::List, p.now).is_err());
    assert_eq!(p.list(A)["agents"][0]["agent"], STRINGS.get("agent.codex"));
    assert_eq!(p.post(A, "a3")["arrives"], "needs_user");
    p.state(B, Done);
    assert!(p.calls().is_empty());
}

#[test]
fn overlap_same_kind_disconnect_requires_a_main_tool_to_restore_the_previous_parent() {
    let mut p = Pair::new(Claude, Codex);
    let parent = p.d.tabs[&key(B)].links[0].0;
    p.d.link(B, Codex, p.now).unwrap();
    p.state(B, Working);
    let caller = |now| codex(B, Some(parent), now);
    p.d.call(B, caller(p.now), Tool::List, p.now).unwrap();
    let third = p.d.link(B, Codex, p.now).unwrap();
    p.state(B, Done);
    p.d.unlink(third, p.now);
    p.post(A, "a2");
    assert!(p.calls().is_empty());
    // The third helper disconnected. Its program could still own the screen.
    p.state(B, Working);
    p.state(B, Done);
    assert!(p.calls().is_empty());
    p.advance(70_001);
    assert!(p.calls().is_empty());
    assert_eq!(p.delivery(0), Delivery::Unread);
    let sent = p.take(A);
    let report = &sent["sent"][0];
    assert_eq!(report["arrives"], "needs_user");
    assert!(
        report["tell_user"]
            .as_str()
            .unwrap()
            .contains(STRINGS.get("guidance.secondTab"))
    );

    p.state(B, Working);
    p.d.call(B, caller(p.now), Tool::List, p.now).unwrap();
    p.state(B, Done);
    let wake = p.wake();
    assert_eq!(wake.target, Target::Link(parent));
    assert!(p.d.go(B, wake.id, B, p.now).unwrap());
    p.d.woken(B, wake.id, true, p.now).unwrap();
    assert!(p.calls().is_empty());
    p.state(B, Working);
    let read =
        p.d.call(B, caller(p.now), Tool::Read { wait_seconds: 0 }, p.now)
            .unwrap();
    let Reply::Read(id, result) = read else {
        panic!()
    };
    assert_eq!(result["messages"][0]["id"], "m1");
    p.d.settle(id);
}

#[test]
fn a_program_started_in_the_same_line_takes_over_from_one_that_ended() {
    let mut p = Pair::new(Claude, Codex);
    let waiting = p.d.link(A, Codex, p.now).unwrap();
    assert_eq!(p.d.blockers(A, Codex), [p.d.tabs[&key(A)].links[0].0]);
    assert_eq!(p.list(B)["agents"][0]["agent"], STRINGS.get("agent.claude"));
    p.d.unlink(waiting, p.now);
    let link = p.d.tabs[&key(A)].links[0].0;
    p.post(B, "a1");
    p.d.unlink(link, p.now);
    p.d.link(A, Codex, p.now).unwrap();
    assert_eq!(p.delivery(0), Delivery::Undelivered);
    assert_eq!(p.list(B)["agents"][0]["agent"], STRINGS.get("agent.codex"));
}

#[test]
fn a_claude_hook_can_come_before_the_link_after_a_codex_in_the_same_line() {
    let mut p = Pair::new(Claude, Codex);
    assert!(p.d.rest(B, B, Source::Startup, p.now).is_err());
    assert!(p.d.use_session(B, B, None, p.now).is_err());
    let link = p.d.tabs[&key(B)].links[0].0;
    p.d.unlink(link, p.now);
    let hook = p.rest(B, Source::Startup);
    p.d.link(B, Claude, p.now).unwrap();
    p.state(B, Idle);
    p.post(A, "a3");
    assert_eq!(p.wake().target, Target::Hook(hook));
}

#[test]
fn codex_handoff_a_refused_tool_cannot_authorize_another_parent() {
    for case in ["other", "unknown", "late_link", "sibling"] {
        let mut p = Pair::new(Claude, Claude);
        let claude = p.d.tabs[&key(B)].link(Claude).unwrap();
        let first = origin_link(&mut p, 10, Some(true));
        let owner = if case == "sibling" { 10 } else { 11 };
        let next = (case != "late_link").then(|| origin_link(&mut p, owner, Some(true)));
        p.state(B, Working);
        let caller = codex("main", (case != "unknown").then_some(first), p.now);
        let error = p.d.call(B, caller, Tool::List, p.now).unwrap_err();
        assert!(error.contains(STRINGS.get("errors.mainAgent")));
        p.d.unlink(claude, p.now);
        let next = next.unwrap_or_else(|| origin_link(&mut p, owner, Some(true)));
        main_list(&mut p, next);
        let sent = p.post(A, "a3");
        p.state(B, Done);
        if case != "sibling" {
            assert!(p.calls().is_empty(), "{case}");
            assert_eq!(sent["arrives"], "needs_user");
            p.state(B, Working);
            main_list(&mut p, next);
            p.state(B, Done);
        }
        start_main(&mut p, next);
    }
}

#[test]
fn codex_handoff_a_refusal_before_working_has_the_same_screen_deadline() {
    for delay in [2_000, 2_001] {
        let mut p = Pair::new(Claude, Claude);
        p.state(B, Shell);
        let claude = p.d.link(B, Claude, p.now).unwrap();
        let first = origin_link(&mut p, 10, Some(true));
        let next = origin_link(&mut p, 11, Some(true));
        assert!(main_call(&mut p, first, Tool::List).is_err());
        p.advance(delay);
        p.state(B, Working);
        p.d.unlink(claude, p.now);
        main_list(&mut p, next);
        p.post(A, "a4");
        p.state(B, Done);
        if delay == 2_000 {
            assert!(p.calls().is_empty());
        } else {
            start_main(&mut p, next);
        }
    }
}

#[test]
fn codex_handoff_through_claude_keeps_the_first_caller_of_this_turn() {
    let (mut p, first) = with_main_link();
    p.state(B, Working);
    main_list(&mut p, first);
    p.d.unlink(first, p.now);
    let claude = p.d.link(B, Claude, p.now).unwrap();
    p.list(B);
    p.d.unlink(claude, p.now);
    let next = origin_link(&mut p, 11, Some(true));
    main_list(&mut p, next);
    p.post(A, "a4");
    p.state(B, Done);
    assert!(p.calls().is_empty());
    p.state(B, Working);
    main_list(&mut p, next);
    p.state(B, Done);
    start_main(&mut p, next);
}

#[test]
fn codex_handoff_mixed_work_does_not_block_a_claude_hook_or_a_new_program() {
    for previous_turn in [false, true] {
        let (mut p, first) = with_main_link();
        let second = origin_link(&mut p, 11, Some(true));
        p.state(B, Working);
        for link in [first, second] {
            main_list(&mut p, link);
            p.d.unlink(link, p.now);
        }
        let claude = previous_turn.then(|| {
            p.state(B, Done);
            p.state(B, Working);
            p.d.link(B, Claude, p.now).unwrap()
        });
        let hook = p.rest(B, Source::Startup);
        p.state(B, Done);
        let claude = claude.unwrap_or_else(|| p.d.link(B, Claude, p.now).unwrap());
        p.post(A, "a3");
        assert_eq!(p.wake().target, Target::Hook(hook));
        assert!(p.calls().is_empty());
        p.d.unlink(claude, p.now);
        let next = origin_link(&mut p, 12, Some(true));
        p.state(B, Working);
        p.post(A, "a4");
        p.state(B, Done);
        start_main(&mut p, next);
    }
}

#[test]
fn codex_go_requires_the_same_done() {
    for state in [Working, Idle, Blocked, Error, Done] {
        let (mut p, w) = looking();
        p.state(B, Working);
        p.state(B, state);
        assert!(!p.d.go(B, w.id, "other", p.now).unwrap());
        assert!(p.d.tabs[&key(B)].session.is_none());
        assert!(p.d.messages[0].called.is_none());
    }
    let mut p = Pair::new(Claude, Codex);
    p.post(A, "a2");
    p.state(B, Done);
    let w = p.wake();
    p.state(B, Working);
    let (r, _) = p.read(B);
    assert!(!p.d.go(B, w.id, B, p.now).unwrap());
    p.d.undo(r, p.now);
    p.state(B, Done);
    p.wake();
}

#[test]
fn codex_answers_to_a_replaced_conversation_end_as_soon_as_the_search_names_the_new_one() {
    let mut p = Pair::new(Claude, Codex);
    p.post(B, "a1");
    p.take(A);
    p.state(B, Done);
    p.post(A, "m1");
    let w = p.wake();
    assert!(!p.d.go(B, w.id, "new", p.now).unwrap());
    assert_eq!(p.d.tabs[&key(B)].session.as_deref(), Some("new"));
    assert_eq!(p.delivery(1), Delivery::Undelivered);
    assert!(p.send(A, "m1", STRINGS.get("payload.again")).is_err());
    p.state(B, Working);
    p.post(A, "a2");
    p.state(B, Done);
    let w = p.wake();
    assert!(p.d.go(B, w.id, "new", p.now).unwrap());
    assert_eq!(p.delivery(1), Delivery::Undelivered);
    assert_eq!(p.delivery(2), Delivery::Unread);
    p.state(B, Working);
    let v = p.take(B);
    assert_eq!(v["messages"].as_array().unwrap().len(), 1);
    assert_eq!(v["messages"][0]["id"], "m3");
}

fn rechecking_an_answer(paused: bool) -> (Pair, Wake) {
    let mut p = Pair::new(Claude, Codex);
    p.post(B, "a1");
    p.take(A);
    p.state(B, Done);
    p.post(A, "m1");
    let wake = p.wake();
    assert!(p.d.go(B, wake.id, B, p.now).unwrap());
    p.d.woken(B, wake.id, true, p.now).unwrap();
    p.state(B, Idle);
    if paused {
        let claude = p.d.link(B, Claude, p.now).unwrap();
        p.d.unlink(claude, p.now);
    }
    p.state(B, Working);
    if paused {
        let Target::Link(link) = wake.target else {
            panic!()
        };
        let old = codex(B, Some(link), p.now);
        assert!(p.d.call(B, old, Tool::List, p.now).is_err());
    }
    p.state(B, Done);
    let check = p.wake();
    assert_eq!(check.target, wake.target);
    (p, check)
}

#[test]
fn codex_handoff_a_free_check_ends_old_answers_without_spending_done() {
    for late_answer in [false, true] {
        let (mut p, check) = rechecking_an_answer(false);
        if late_answer {
            p.post(A, "m1");
        }
        assert!(!p.d.go(B, check.id, "new", p.now).unwrap());
        assert_eq!(p.delivery(1), Delivery::Undelivered);
        if late_answer {
            assert_eq!(p.delivery(2), Delivery::Undelivered);
        }
        let sent = p.d.tabs[&key(A)].sent;
        assert!(p.send(A, "m1", STRINGS.get("payload.tooLate")).is_err());
        assert_eq!(p.d.tabs[&key(A)].sent, sent);
        assert!(p.calls().is_empty());

        assert_eq!(p.post(A, "a2")["arrives"], "now");
        let next = p.wake();
        assert!(p.d.go(B, next.id, "new", p.now).unwrap());
        assert!(p.calls().is_empty());
    }
}

#[test]
fn codex_handoff_only_an_active_done_can_redirect_answers_on_a_free_check() {
    for case in ["same", "working", "paused"] {
        let (mut p, check) = rechecking_an_answer(case == "paused");
        if case == "working" {
            p.state(B, Working);
        }
        let thread = if case == "same" { B } else { "new" };
        assert!(p.d.looking(B, check.id, p.now));
        assert!(!p.d.go(B, check.id, thread, p.now).unwrap());
        assert_eq!(p.delivery(1), Delivery::Unread);
        assert!(p.calls().is_empty());
        p.post(A, "m1");
        if case == "same" {
            let next = p.wake();
            assert!(p.d.go(B, next.id, B, p.now).unwrap());
        } else {
            assert!(p.calls().is_empty());
        }
    }
}

#[test]
fn codex_message_during_lookup_joins_the_same_call_even_if_ignored() {
    let (mut p, w) = looking();
    assert_eq!(p.post(A, "a2")["arrives"], "now");
    assert!(p.d.go(B, w.id, B, p.now).unwrap());
    p.d.woken(B, w.id, true, p.now).unwrap();
    p.state(B, Working);
    p.state(B, Done);
    assert!(p.calls().is_empty());
    assert_eq!(p.delivery(0), Delivery::Unread);
    assert_eq!(p.delivery(1), Delivery::Unread);
}

#[test]
fn codex_message_during_lookup_can_replace_a_reply_to_an_old_conversation() {
    let mut p = Pair::new(Claude, Codex);
    p.post(B, "a1");
    p.take(A);
    p.state(B, Done);
    p.post(A, "m1");
    let w = p.wake();
    assert_eq!(p.post(A, "a2")["arrives"], "now");
    assert!(p.d.go(B, w.id, "new", p.now).unwrap());
    p.d.woken(B, w.id, true, p.now).unwrap();
    assert_eq!(p.delivery(1), Delivery::Undelivered);
    assert!(p.d.messages[1].called.is_none());
    assert_eq!(p.d.messages[2].called.unwrap().attempt, w.id);
    p.state(B, Working);
    let v = p.take(B);
    assert_eq!(v["messages"].as_array().unwrap().len(), 1);
    assert_eq!(v["messages"][0]["id"], "m3");
}

#[test]
fn codex_message_during_lookup_after_a_group_move_retries_on_queue_failure() {
    let (mut p, w) = looking();
    p.sweep(Setting::Group, "different");
    p.sweep(Setting::Group, "same");
    assert_eq!(p.delivery(0), Delivery::Undelivered);
    assert_eq!(p.post(A, "a2")["arrives"], "now");
    assert!(p.d.go(B, w.id, B, p.now).unwrap());
    assert_eq!(p.d.messages[1].called.unwrap().attempt, w.id);
    p.d.woken(B, w.id, false, p.now).unwrap();
    assert!(p.d.messages[1].called.is_none());
    assert!(p.calls().is_empty());
    assert_eq!(p.take(A)["sent"][1]["arrives"], "needs_user");
    p.state(B, Working);
    p.state(B, Done);
    let next = p.wake();
    assert!(p.d.go(B, next.id, B, p.now).unwrap());
    assert!(p.d.messages[0].called.is_none());
    assert_eq!(p.d.messages[1].called.unwrap().attempt, next.id);
}

#[test]
fn codex_go_skips_an_unsettled_read_even_if_it_is_undone_later() {
    for second_in_range in [false, true] {
        let mut p = Pair::new(Claude, Codex);
        p.state(B, Working);
        p.post(A, "a2");
        let (id, v) = p.read(B);
        assert_eq!(v["messages"][0]["id"], "m1");
        // A second message starts lookup while the first read is still in flight.
        p.post(A, "a2");
        p.state(B, Done);
        let w = p.wake();
        if !second_in_range {
            p.sweep(Setting::Group, "different");
            p.sweep(Setting::Group, "same");
            assert_eq!(p.delivery(1), Delivery::Undelivered);
        }
        assert!(p.d.looking(B, w.id, p.now));
        assert_eq!(p.d.go(B, w.id, B, p.now).unwrap(), second_in_range);
        p.d.undo(id, p.now);
        assert_eq!(p.delivery(0), Delivery::Unread);
        assert!(p.d.messages[0].called.is_none());
        assert!(p.calls().is_empty());
        p.state(B, Working);
        p.state(B, Done);
        let next = p.wake();
        assert!(p.d.go(B, next.id, B, p.now).unwrap());
        assert_eq!(p.d.messages[0].called.unwrap().attempt, next.id);
        assert_eq!(
            p.d.messages[1].called.map(|c| c.attempt),
            second_in_range.then_some(w.id)
        );
    }
}

#[test]
fn codex_late_failure_can_join_a_new_lookup_until_it_actually_starts_work() {
    for outcome in ["pending", "failed", "expired", "interrupted"] {
        let (mut p, first, _) = queued();
        p.post(A, "a2");
        p.state(B, Working);
        p.state(B, Done);
        let next = p.wake();
        match outcome {
            "failed" => p.d.woken(B, next.id, false, p.now).unwrap(),
            "expired" => p.advance(70_000),
            "interrupted" => p.state(B, Working),
            _ => {}
        }
        p.d.woken(B, first.id, false, p.now).unwrap();
        assert!(p.d.messages.iter().all(|m| m.called.is_none()));
        assert!(p.calls().is_empty());
        let wake = if outcome == "pending" {
            next
        } else {
            assert!(!p.d.go(B, next.id, "old", p.now).unwrap());
            p.state(B, Working);
            p.state(B, Done);
            p.wake()
        };
        assert!(p.d.go(B, wake.id, "old", p.now).unwrap());
        assert!(
            p.d.messages
                .iter()
                .all(|m| m.called.unwrap().attempt == wake.id)
        );
        assert!(p.calls().is_empty());
    }
}

#[test]
fn codex_late_failure_keeps_an_unsettled_read_retryable_on_undo() {
    let (mut p, first, _) = queued();
    p.post(A, "a2");
    p.state(B, Working);
    p.state(B, Done);
    let next = p.wake();
    p.state(B, Working);
    let (read, _) = p.read(B);
    p.d.woken(B, first.id, false, p.now).unwrap();
    p.d.undo(read, p.now);
    assert!(!p.d.go(B, next.id, "old", p.now).unwrap());
    p.state(B, Done);
    let fresh = p.wake();
    assert!(p.d.go(B, fresh.id, "old", p.now).unwrap());
    assert!(
        p.d.messages
            .iter()
            .all(|m| m.called.unwrap().attempt == fresh.id)
    );
}

#[test]
fn codex_late_failure_cannot_reverse_a_confirmed_queue() {
    let (mut p, first, link) = queued();
    p.d.woken(B, first.id, true, p.now).unwrap();
    p.d.woken(B, first.id, false, p.now).unwrap();
    assert_eq!(p.d.messages[0].called.unwrap().attempt, first.id);
    assert_eq!(p.list(A)["agents"][0]["arrives"], "after_turn");
    p.state(B, Idle);
    p.state(B, Working);
    let old = codex("old", Some(link), p.now);
    assert!(p.d.call(B, old, Tool::List, p.now).is_err());
}

#[test]
fn codex_failure_during_read_then_undo_only_retries_the_failed_batch() {
    let (mut p, first) = looking();
    assert!(p.d.go(B, first.id, B, p.now).unwrap());
    p.state(B, Working);
    p.post(A, "a2");
    p.state(B, Done);
    let second = p.wake();
    p.post(A, "a2");
    assert!(p.d.go(B, second.id, B, p.now).unwrap());
    p.state(B, Working);
    let (r, _) = p.read(B);
    p.d.woken(B, first.id, false, p.now).unwrap();
    p.d.woken(B, second.id, false, p.now).unwrap();
    p.d.undo(r, p.now);
    p.state(B, Done);
    let third = p.wake();
    assert!(p.d.messages[1].called.is_none());
    assert!(p.d.messages[2].called.is_none());
    assert!(p.d.go(B, third.id, B, p.now).unwrap());
    assert_eq!(p.d.messages[0].called.unwrap().attempt, first.id);
    assert_eq!(p.d.messages[1].called.unwrap().attempt, third.id);
    assert_eq!(p.d.messages[2].called.unwrap().attempt, third.id);
}

struct Random(u64);

impl Random {
    fn pick(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1);
        (self.0 >> 32) as usize % n
    }

    fn one<T: Copy>(&mut self, choices: &[T]) -> T {
        choices[self.pick(choices.len())]
    }
}

#[derive(Default)]
struct Trace {
    handed: BTreeMap<u64, u64>,
    called: BTreeMap<u64, u64>,
    charged: [usize; 2],
    answered: std::collections::BTreeSet<u64>,
    reads: Vec<u64>,
}

impl Trace {
    fn received(&mut self, d: &Desk, token: &str, reply: Result<Reply, String>) {
        let Ok(Reply::Read(id, result)) = reply else {
            return;
        };
        self.reads.push(id);
        let tab = &d.tabs[&key(token)];
        for item in result["messages"].as_array().unwrap() {
            let letter = item["id"].as_str().unwrap()[1..].parse().unwrap();
            assert!(self.handed.insert(letter, id).is_none());
            let m = d.messages.iter().find(|m| m.letter.id == letter).unwrap();
            assert_eq!(m.read, Some(id));
            assert_eq!(m.letter.to.address, tab.agent.as_ref().unwrap().address);
            if let Some(answer) = &m.letter.answers {
                let question = d.messages.iter().find(|q| q.letter.id == *answer).unwrap();
                if let (Some(asked), Some(current)) = (&question.session, &tab.session) {
                    assert_eq!(asked, current);
                }
            }
        }
    }

    fn sent(&mut self, d: &Desk, side: usize) {
        let m = d.messages.last().unwrap();
        if let Some(answer) = &m.letter.answers {
            let q = d.messages.iter().find(|q| q.letter.id == *answer).unwrap();
            if q.letter.answers.is_none() && self.answered.insert(*answer) {
                return;
            }
        }
        self.charged[side] += 1;
    }

    fn check(&mut self, d: &Desk, failed: &[u64]) {
        if d.setting == Setting::Off {
            assert!(d.tabs.is_empty() && !d.valid(A) && !d.valid(B));
        }
        for (i, token) in [A, B].iter().enumerate() {
            if let Some(tab) = d.tabs.get(&key(token)) {
                assert_eq!(tab.sent, self.charged[i]);
                assert!(tab.sent <= 10);
            }
        }
        assert_eq!(d.messages.len(), d.letters as usize);
        for m in &d.messages {
            let letter = &m.letter;
            if letter.state == Delivery::Unread || m.read.is_some() {
                for side in [&letter.from, &letter.to] {
                    if let Some(place) = d.places.get(&side.key.id) {
                        assert_eq!(side.group, place.group_id);
                    }
                }
            }
            let handed = self.handed.contains_key(&letter.id);
            match letter.state {
                Delivery::Unread => {
                    assert!(!handed);
                    let tab = &d.tabs[&letter.to.key];
                    assert_eq!(tab.agent.as_ref().unwrap().address, letter.to.address);
                    if let (Some(bound), Some(current)) = (&m.bound, &tab.session) {
                        assert_eq!(bound, current);
                    }
                    if d.setting == Setting::Group {
                        assert_eq!(letter.from.group, letter.to.group);
                    }
                }
                Delivery::Read => assert!(handed),
                Delivery::Undelivered => assert!(!handed),
            }
            let before = self.called.get(&letter.id).copied();
            let after = m.called.map(|c| c.attempt);
            if before != after {
                if let Some(old) = before {
                    assert!(
                        failed.contains(&old),
                        "{}",
                        STRINGS
                            .get("diagnostic.repeatedCall")
                            .replace("{id}", &letter.id.to_string())
                    );
                    self.called.remove(&letter.id);
                }
                if let Some(new) = after {
                    assert_eq!(letter.state, Delivery::Unread);
                    let agent = d.tabs[&letter.to.key].agent.as_ref().unwrap();
                    let attempt = agent.attempt.as_ref().unwrap();
                    assert_eq!(attempt.wake.id, new);
                    assert!(attempt.stage == Stage::Given(m.called.unwrap().at));
                    self.called.insert(letter.id, new);
                }
            }
        }
    }
}

fn sequence(seed: u64) {
    let mut rng = Random(seed);
    let kinds = [rng.one(&[Claude, Codex]), rng.one(&[Claude, Codex])];
    let mut p = Pair::new(kinds[0], kinds[1]);
    let mut trace = Trace::default();
    for _ in 0..100 {
        let side = rng.pick(2);
        let [t, other] = if side == 0 { [A, B] } else { [B, A] };
        let kind = kinds[side];
        let session = rng.one(&[t, t, "new"]);
        let caller = match kind {
            Claude => claude(None, None),
            Codex => Caller::Codex {
                thread: session,
                started: p.now,
                link: None,
                user_turn: false,
            },
        };
        let tab = p.d.tabs.get(&key(t));
        let agent = tab.and_then(|tab| tab.agent.as_ref());
        let attempt = agent.and_then(|agent| agent.attempt.as_ref());
        let stale = rng.pick(p.d.serial as usize + 1) as u64;
        let id = attempt.map_or(stale, |a| a.wake.id);
        let lookup = attempt.is_some_and(|a| a.stage == Stage::Lookup);
        let mut failed = Vec::new();
        match rng.pick(64) {
            0..=14 => {
                let mut to =
                    p.d.tabs
                        .get(&key(other))
                        .and_then(|t| t.agent.as_ref())
                        .map_or_else(|| "a0".to_owned(), |a| p.d.ids.address(a.address));
                if rng.pick(2) == 0
                    && let Some(q) =
                        p.d.messages
                            .iter()
                            .rev()
                            .find(|m| m.letter.to.key == key(t) && m.letter.state == Delivery::Read)
                {
                    to = name(q.letter.id);
                }
                let tool = Tool::Send {
                    to: &to,
                    text: STRINGS.get("payload.hi"),
                    time: stamp(),
                    priority: Priority::Normal,
                };
                if let Ok(Reply::Result(_)) = p.d.call(t, caller, tool, p.now) {
                    trace.sent(&p.d, side);
                }
            }
            15..=22 => {
                let tool = Tool::Read {
                    wait_seconds: rng.one(&[0, 0, 15, 100]),
                };
                let reply = p.d.call(t, caller, tool, p.now);
                trace.received(&p.d, t, reply);
            }
            23..=26 => {
                let id = tab
                    .and_then(|tab| tab.waits.keys().next())
                    .copied()
                    .unwrap_or(stale);
                if rng.pick(4) == 0 {
                    p.d.cancel(id, p.now);
                } else {
                    let reply = p.d.poll(t, id, p.now);
                    trace.received(&p.d, t, reply);
                }
            }
            27..=30 if !trace.reads.is_empty() => {
                let r = trace.reads.swap_remove(rng.pick(trace.reads.len()));
                if rng.pick(2) == 0 {
                    p.d.settle(r);
                } else {
                    p.d.undo(r, p.now);
                    trace.handed.retain(|_, id| *id != r);
                }
            }
            31..=36 => {
                let pending: Vec<_> =
                    p.d.tabs
                        .iter()
                        .filter_map(|(k, tab)| {
                            let a = tab.agent.as_ref()?.attempt.as_ref()?;
                            (a.stage == Stage::Lookup).then_some((*k, a.wake.id))
                        })
                        .collect();
                let calls = p.calls();
                for (k, old) in pending {
                    let latest = p.d.tabs[&k]
                        .agent
                        .as_ref()
                        .unwrap()
                        .attempt
                        .as_ref()
                        .unwrap();
                    if calls.contains(&latest.wake) {
                        failed.push(old);
                    }
                }
            }
            37..=39 => {
                let pending = attempt.is_some_and(|a| a.stage == Stage::Lookup);
                if pending && p.d.go(t, id, session, p.now) == Ok(false) {
                    failed.push(id);
                } else if !pending {
                    assert_ne!(p.d.go(t, id, session, p.now), Ok(true));
                }
            }
            40..=41 => {
                let ok = rng.pick(2) == 0;
                if !ok && attempt.is_some_and(|a| a.stage != Stage::Failed && kind == Codex) {
                    failed.push(id);
                }
                let _ = p.d.woken(t, id, ok, p.now);
            }
            42 => {
                if attempt.is_some_and(|a| a.stage != Stage::Failed) {
                    failed.push(id);
                    p.d.unwritten(id, p.now);
                }
            }
            43..=46 => {
                let state = rng.one(&[Working, Done, Done, Idle, Error, Blocked, Unknown]);
                if lookup && state != Done {
                    failed.push(id);
                }
                p.state(t, state);
            }
            47..=49 => {
                let source =
                    rng.one(&[Source::Startup, Source::Stop, Source::Resume, Source::Clear]);
                let _ = p.d.rest(t, session, source, p.now);
            }
            50 => {
                let hook = tab.and_then(|t| t.hook.as_ref()).map_or(stale, |h| h.id);
                p.d.gone(hook, p.now);
                assert!(!p.d.resting(hook));
            }
            51 => {
                let _ = p.d.use_session(t, session, None, p.now);
            }
            52 => {
                if lookup {
                    failed.push(id);
                }
                let _ = p.d.link(t, kind, p.now);
            }
            53 => {
                if let Some(&(link, _, _)) = tab.and_then(|t| t.links.last()) {
                    if attempt.is_some_and(|a| {
                        a.stage == Stage::Lookup && a.wake.target == Target::Link(link)
                    }) {
                        failed.push(id);
                    }
                    p.d.unlink(link, p.now);
                }
            }
            54 => p.d.prompt(&key(t), p.now),
            55 => p.d.close(&key(t), p.now),
            56 => {
                p.d.enter(&key(t));
                trace.charged[side] = 0;
            }
            57..=59 => {
                p.advance(rng.one(&[1, 500, 5000, 10000, 30000, 70000]));
                for tab in p.d.tabs.values() {
                    if let Some(a) = tab.agent.as_ref().and_then(|a| a.attempt.as_ref())
                        && a.stage == Stage::Lookup
                        && p.now.duration_since(a.started).as_secs() >= 70
                    {
                        failed.push(a.wake.id);
                    }
                }
                let setting = rng.one(&[
                    Setting::All,
                    Setting::All,
                    Setting::Group,
                    Setting::Group,
                    Setting::Off,
                ]);
                p.sweep(setting, rng.one(&["same", "different"]));
            }
            60 => {
                p.d.folder(&key(t), "project".into());
                let _ = p.d.call(t, caller, Tool::List, p.now);
            }
            61 => {
                assert_eq!(p.d.page().len(), p.d.messages.len());
            }
            _ => {
                if !p.d.valid(t) {
                    p.d.open(key(t), t.into(), p.now);
                    trace.charged[side] = 0;
                }
                if lookup {
                    failed.push(id);
                }
                let _ = p.d.link(t, kind, p.now);
            }
        }
        trace.check(&p.d, &failed);
    }
}

#[test]
fn randomized_sequences() {
    for seed in 1..=2048 {
        sequence(seed);
    }
}

#[test]
fn codex_draft_late_queue_reply_still_blocks_repeated_user_turns_after_reading() {
    let (mut p, main) = with_main_link();
    p.post(A, "a2");
    p.state(B, Done);
    let first = start_main(&mut p, main);
    p.advance(10);
    p.state(B, Working);
    p.d.draft_input(&key(B), DraftInput::Edit);
    p.advance(10);
    p.state(B, Done);
    p.d.woken(B, first, true, p.now).unwrap();

    for read in [false, true, false] {
        p.d.draft_input(&key(B), DraftInput::Edit);
        codex_draft_enter(&mut p);
        p.advance(10);
        p.state(B, Working);
        let user = user_main(Some(main), p.now);
        if read {
            let Reply::Read(receipt, result) =
                p.d.call(B, user, Tool::Read { wait_seconds: 0 }, p.now)
                    .unwrap()
            else {
                panic!()
            };
            assert_eq!(result["messages"][0]["id"], "m1");
            p.d.settle(receipt);
        } else {
            assert!(matches!(
                p.d.call(B, user, Tool::List, p.now),
                Ok(Reply::Result(_))
            ));
        }
        p.advance(10);
        p.state(B, Done);
        let check = p.wake();
        assert_eq!(check.target, Target::Link(main));
        assert!(!p.d.go(B, check.id, "main", p.now).unwrap());
        assert!(p.calls().is_empty());
    }
    assert_eq!(p.delivery(0), Delivery::Read);
    assert_eq!(p.post(A, "a2")["arrives"], "needs_user");
    assert!(p.calls().is_empty());
}

#[test]
fn codex_draft_inherits_input_from_claude_after_a_shell_prompt() {
    for edited in [false, true] {
        let mut p = Pair::new(Claude, Claude);
        p.state(B, Idle);
        if edited {
            assert!(!p.d.draft_input(&key(B), DraftInput::Edit));
            assert!(!p.d.draft_input(&key(B), DraftInput::AcceptedEnter));
        }
        p.advance(10);
        p.state(B, Working);
        p.advance(10);
        p.state(B, Done);
        p.d.prompt(&key(B), p.now);
        let main = p.d.link(B, Codex, p.now).unwrap();
        p.advance(10);
        p.state(B, Working);
        p.advance(10);
        p.state(B, Done);
        let agents = p.list(A);
        let address = agents["agents"][0]["to"].as_str().unwrap();
        let sent = p.post(A, address);
        if edited {
            assert_eq!(sent["arrives"], "needs_user");
            assert!(p.calls().is_empty());
            p.d.draft_input(&key(B), DraftInput::Edit);
            codex_draft_enter(&mut p);
            p.advance(10);
            p.state(B, Working);
            p.advance(10);
            p.state(B, Done);
            let wake = p.wake();
            assert_eq!(wake.target, Target::Link(main));
            assert!(p.d.go(B, wake.id, B, p.now).unwrap());
        } else {
            assert_eq!(p.wake().target, Target::Link(main));
        }
    }
}

#[test]
fn codex_draft_a_claude_session_without_a_link_cannot_clear_an_edit() {
    let mut p = Pair::new(Claude, Claude);
    p.d.prompt(&key(B), p.now);
    p.state(B, Idle);
    p.rest(B, Source::Startup);
    let tab = &p.d.tabs[&key(B)];
    assert!(tab.agent.is_none());
    assert_eq!(tab.session.as_deref(), Some(B));
    p.d.draft_input(&key(B), DraftInput::Edit);
    p.d.draft_input(&key(B), DraftInput::AcceptedEnter);
    p.advance(10);
    p.state(B, Working);
    p.advance(10);
    p.state(B, Done);
    p.d.prompt(&key(B), p.now);
    p.d.link(B, Codex, p.now).unwrap();
    p.advance(10);
    p.state(B, Done);
    let agents = p.list(A);
    let address = agents["agents"][0]["to"].as_str().unwrap();
    assert_eq!(p.post(A, address)["arrives"], "needs_user");
    assert!(p.calls().is_empty());
}

#[test]
fn codex_draft_startup_edits_wait_for_the_first_link_or_agent_state() {
    for idle_first in [false, true] {
        let mut p = Pair::new(Claude, Claude);
        p.d.prompt(&key(B), p.now);
        p.state(B, Unknown);
        p.d.shell_command(&key(B));
        p.d.draft_input(&key(B), DraftInput::Edit);
        p.advance(10);
        if idle_first {
            p.state(B, Idle);
        }
        let main = p.d.link(B, Codex, p.now).unwrap();
        p.state(B, Done);
        let agents = p.list(A);
        let address = agents["agents"][0]["to"].as_str().unwrap();
        assert_eq!(p.post(A, address)["arrives"], "needs_user");
        assert!(p.calls().is_empty());

        p.d.draft_input(&key(B), DraftInput::AcceptedEditEnter);
        p.advance(10);
        p.state(B, Working);
        p.advance(10);
        p.state(B, Done);
        assert_eq!(p.wake().target, Target::Link(main));
    }
}

#[test]
fn codex_draft_discards_edits_from_a_command_without_an_agent_report_or_link() {
    for previous in [Claude, Codex] {
        let mut p = Pair::new(Claude, previous);
        p.d.prompt(&key(B), p.now);
        p.state(B, Unknown);
        p.d.shell_command(&key(B));
        p.d.draft_input(&key(B), DraftInput::Edit);
        p.d.draft_input(&key(B), DraftInput::AcceptedEnter);
        p.d.prompt(&key(B), p.now);
        p.d.prompt(&key(B), p.now);

        p.state(B, Unknown);
        p.d.shell_command(&key(B));
        let main = p.d.link(B, Codex, p.now).unwrap();
        p.state(B, Done);
        let agents = p.list(A);
        p.post(A, agents["agents"][0]["to"].as_str().unwrap());
        assert_eq!(p.wake().target, Target::Link(main));
    }
}

fn codex_draft_resume_without_a_tool(state: State, submit: bool) {
    let (mut p, original) = with_main_link();
    p.d.prompt(&key(B), p.now);
    p.state(B, Unknown);
    p.d.shell_command(&key(B));
    p.advance(10);
    p.state(B, state);
    p.d.draft_input(&key(B), DraftInput::Edit);
    if submit {
        p.d.draft_input(&key(B), DraftInput::AcceptedEnter);
        p.advance(10);
        p.state(B, Working);
    }
    p.d.prompt(&key(B), p.now);
    p.d.prompt(&key(B), p.now);

    p.d.shell_command(&key(B));
    let other = origin_link(&mut p, 11, Some(true));
    p.state(B, Idle);
    p.d.draft_input(&key(B), DraftInput::AcceptedEditEnter);
    p.advance(10);
    p.state(B, Working);
    p.advance(10);
    p.state(B, Done);
    let agents = p.list(A);
    p.post(A, agents["agents"][0]["to"].as_str().unwrap());
    assert_eq!(p.wake().target, Target::Link(other));

    p.d.prompt(&key(B), p.now);
    p.d.shell_command(&key(B));
    p.advance(10);
    p.state(B, Working);
    main_list(&mut p, original);
    p.advance(10);
    p.state(B, Done);
    let agents = p.list(A);
    let address = agents["agents"][0]["to"].as_str().unwrap();
    assert_eq!(p.post(A, address)["arrives"], "needs_user");
    assert!(p.calls().is_empty());
}

#[test]
fn codex_draft_preserves_an_edit_before_the_first_report_of_a_resumed_program() {
    codex_draft_resume_without_a_tool(Unknown, false);
}

#[test]
fn codex_draft_preserves_an_idle_edit_before_identifying_a_resumed_program() {
    codex_draft_resume_without_a_tool(Idle, false);
}

#[test]
fn codex_draft_preserves_a_working_edit_before_identifying_a_resumed_program() {
    codex_draft_resume_without_a_tool(Working, false);
}

#[test]
fn codex_draft_preserves_an_edit_submitted_before_identifying_a_resumed_program() {
    codex_draft_resume_without_a_tool(Idle, true);
}

#[test]
fn codex_draft_a_startup_edit_is_kept_for_existing_and_first_registered_owners() {
    let owner = |tab: &Tab, id| match tab.codex_parent(Target::Link(id)) {
        Some(CodexParent::Owner(owner)) => owner,
        _ => panic!(),
    };
    for (state, live, first) in [
        (Unknown, true, 10),
        (Unknown, true, 11),
        (Idle, true, 11),
        (Unknown, false, 11),
        (Idle, false, 11),
    ] {
        let (mut p, original) = with_main_link();
        let original_owner = owner(&p.d.tabs[&key(B)], original);
        p.d.prompt(&key(B), p.now);
        if !live {
            p.d.unlink(original, p.now);
        }
        p.d.shell_command(&key(B));
        p.state(B, state);
        p.d.draft_input(&key(B), DraftInput::Edit);
        let registered = origin_link(&mut p, first, Some(true));
        let tab = &p.d.tabs[&key(B)];
        assert!(tab.draft.possible);
        assert!(tab.draft.owners.contains(&original_owner));
        assert!(tab.draft.owners.contains(&owner(tab, registered)));
    }
}

fn codex_draft_preserved_across_an_unrelated_submission(disconnected: bool) {
    let (mut p, original) = with_main_link();
    if disconnected {
        p.state(B, Working);
        main_list(&mut p, original);
        p.advance(10);
        p.state(B, Done);
        p.d.unlink(original, p.now);
        p.state(B, Unknown);
    } else {
        p.d.prompt(&key(B), p.now);
    }
    p.d.shell_command(&key(B));
    p.d.draft_input(&key(B), DraftInput::Edit);
    let registered = (!disconnected).then(|| origin_link(&mut p, 11, Some(true)));
    p.advance(10);
    p.d.prompt(&key(B), p.now);

    p.d.shell_command(&key(B));
    let unrelated = origin_link(&mut p, 12, Some(true));
    p.state(B, Idle);
    p.d.draft_input(&key(B), DraftInput::AcceptedEditEnter);
    p.advance(10);
    p.state(B, Working);
    p.advance(10);
    p.state(B, Done);
    let agents = p.list(A);
    p.post(A, agents["agents"][0]["to"].as_str().unwrap());
    assert_eq!(p.wake().target, Target::Link(unrelated));

    p.d.prompt(&key(B), p.now);
    p.d.shell_command(&key(B));
    let returning = registered.unwrap_or_else(|| origin_link(&mut p, 10, Some(true)));
    p.advance(10);
    p.state(B, Working);
    main_list(&mut p, returning);
    p.advance(10);
    p.state(B, Done);
    let agents = p.list(A);
    let address = agents["agents"][0]["to"].as_str().unwrap();
    assert_eq!(p.post(A, address)["arrives"], "needs_user");
    assert!(p.calls().is_empty());
}

#[test]
fn codex_draft_a_program_registering_after_an_edit_still_has_a_draft_when_resumed() {
    codex_draft_preserved_across_an_unrelated_submission(false);
}

#[test]
fn codex_draft_a_disconnected_known_owner_still_has_a_draft_when_it_reconnects() {
    codex_draft_preserved_across_an_unrelated_submission(true);
}

#[test]
fn codex_draft_a_carried_edit_is_not_cleared_until_the_new_codex_is_identified() {
    let (mut p, _) = with_main_link();
    p.state(B, Working);
    p.d.draft_input(&key(B), DraftInput::Edit);
    p.advance(10);
    p.d.prompt(&key(B), p.now);
    p.d.prompt(&key(B), p.now);
    p.state(B, Unknown);
    p.d.shell_command(&key(B));
    p.state(B, Idle);
    p.d.draft_input(&key(B), DraftInput::AcceptedEnter);
    p.advance(10);
    p.state(B, Working);
    p.advance(10);
    p.d.link(B, Codex, p.now).unwrap();
    p.state(B, Done);
    let agents = p.list(A);
    assert_eq!(
        p.post(A, agents["agents"][0]["to"].as_str().unwrap())["arrives"],
        "needs_user"
    );
    assert!(p.calls().is_empty());
}

#[test]
fn codex_draft_restores_the_first_owners_edit_after_another_owner_submits() {
    for (shell, clear) in [
        (true, Some(true)),
        (false, Some(true)),
        (true, Some(false)),
        (true, None),
    ] {
        let (mut p, main) = with_main_link();
        let original = match clear {
            Some(true) => main,
            Some(false) => {
                p.d.unlink(main, p.now);
                origin_link(&mut p, 12, clear)
            }
            None => {
                p.d.unlink(main, p.now);
                link_over_owner_limit(&mut p)
            }
        };
        p.state(B, Working);
        p.d.draft_input(&key(B), DraftInput::Edit);
        if shell && clear == Some(true) {
            origin_link(&mut p, 10, Some(false));
        }
        p.advance(10);
        p.state(B, Done);
        if shell {
            p.d.prompt(&key(B), p.now);
            p.d.prompt(&key(B), p.now);
        } else {
            p.d.unlink(original, p.now);
        }
        p.advance(10);
        let other = origin_link(&mut p, 11, Some(true));
        p.state(B, Idle);
        p.d.draft_input(&key(B), DraftInput::AcceptedEditEnter);
        p.advance(10);
        p.state(B, Working);
        p.advance(10);
        p.state(B, Done);
        let agents = p.list(A);
        p.post(A, agents["agents"][0]["to"].as_str().unwrap());
        assert_eq!(p.wake().target, Target::Link(other));

        let returning = if shell {
            p.d.prompt(&key(B), p.now);
            p.d.prompt(&key(B), p.now);
            original
        } else {
            p.d.unlink(other, p.now);
            origin_link(&mut p, 10, Some(true))
        };
        p.advance(10);
        p.state(B, Working);
        main_list(&mut p, returning);
        p.advance(10);
        p.state(B, Done);
        let agents = p.list(A);
        let address = agents["agents"][0]["to"].as_str().unwrap();
        assert_eq!(p.post(A, address)["arrives"], "needs_user");
        assert!(p.calls().is_empty());

        p.d.draft_input(&key(B), DraftInput::AcceptedEditEnter);
        p.advance(10);
        p.state(B, Working);
        p.advance(10);
        p.state(B, Done);
        assert_eq!(p.wake().target, Target::Link(returning));
    }
}

#[test]
fn codex_draft_an_unidentified_turn_does_not_retire_a_landed_queue() {
    let (mut p, _) = landed_main();
    p.d.draft_input(&key(B), DraftInput::Edit);
    codex_draft_enter(&mut p);
    p.advance(10);
    p.state(B, Working);
    p.advance(10);
    p.state(B, Done);
    assert!(p.d.tabs[&key(B)].draft.possible);

    p.d.draft_input(&key(B), DraftInput::Edit);
    codex_draft_enter(&mut p);
    p.advance(10);
    p.state(B, Working);
    p.advance(10);
    p.state(B, Done);
    assert_eq!(p.post(A, "a2")["arrives"], "needs_user");
    assert!(p.calls().is_empty());
}

fn codex_draft_submit_at_rest(p: &mut Pair) {
    p.d.draft_input(&key(B), DraftInput::AcceptedEditEnter);
    p.advance(10);
    p.state(B, Working);
    p.advance(10);
}

fn codex_draft_read(
    p: &mut Pair,
    caller: Caller<'_>,
    trigger: ReadTrigger,
) -> Result<Reply, String> {
    p.d.call_with_trigger(
        B,
        caller,
        Tool::Read { wait_seconds: 0 },
        None,
        trigger,
        p.now,
    )
}

#[test]
fn codex_draft_a_confirmed_user_read_releases_the_overlapping_draft() {
    for (woken_after, idle) in [(0, false), (1, false), (2, false), (0, true)] {
        let (mut p, main) = with_main_link();
        p.post(A, "a2");
        p.state(B, Done);
        let first = start_main(&mut p, main);
        if woken_after == 0 {
            p.d.woken(B, first, true, p.now).unwrap();
        }
        if idle {
            p.state(B, Idle);
        }
        codex_draft_submit_at_rest(&mut p);
        if woken_after == 1 {
            p.d.woken(B, first, true, p.now).unwrap();
        }
        assert!(p.d.tabs[&key(B)].draft.possible);
        let user = user_main(Some(main), p.now);
        let Reply::Read(receipt, result) =
            codex_draft_read(&mut p, user, ReadTrigger::User).unwrap()
        else {
            panic!()
        };
        assert_eq!(result["messages"][0]["id"], "m1");
        assert!(!p.d.tabs[&key(B)].draft.possible, "{woken_after}");
        assert!(
            p.d.tabs[&key(B)]
                .agent
                .as_ref()
                .unwrap()
                .queued
                .iter()
                .any(|q| { q.attempt == first && q.state == QueueState::NeedsCheck })
        );
        p.d.settle(receipt);
        if woken_after == 2 {
            p.d.woken(B, first, true, p.now).unwrap();
        }
        p.state(B, Done);
        assert_eq!(p.post(A, "a2")["arrives"], "now");
    }
}

#[test]
fn codex_draft_a_confirmed_user_read_can_release_after_the_inbox_was_emptied() {
    let (mut p, main) = landed_main();
    for trigger in [ReadTrigger::Unknown, ReadTrigger::User] {
        codex_draft_submit_at_rest(&mut p);
        let user = user_main(Some(main), p.now);
        let legacy = trigger == ReadTrigger::Unknown;
        let reply = if legacy {
            codex_draft_read(&mut p, user, trigger).unwrap()
        } else {
            let Reply::Wait(wait) =
                p.d.call_with_trigger(
                    B,
                    user,
                    Tool::Read { wait_seconds: 1 },
                    None,
                    trigger,
                    p.now,
                )
                .unwrap()
            else {
                panic!()
            };
            assert!(p.d.tabs[&key(B)].draft.possible);
            p.advance(1_000);
            p.poll(B, wait)
        };
        let Reply::Read(receipt, result) = reply else {
            panic!()
        };
        p.d.settle(receipt);
        assert_eq!(
            result["messages"].as_array().unwrap().len(),
            usize::from(legacy)
        );
        assert_eq!(p.d.tabs[&key(B)].draft.possible, legacy);
        p.state(B, Done);
        if legacy {
            let check = p.wake();
            assert!(!p.d.go(B, check.id, "main", p.now).unwrap());
        }
    }
}

#[test]
fn codex_draft_a_confirmed_user_read_releases_several_queues_for_one_conversation() {
    for first_result in ["none", "queue_read", "queue_failed"] {
        let (mut p, main, _, second) = consecutive_queues(true);
        if first_result != "queue_failed" {
            p.d.woken(B, second, true, p.now).unwrap();
        }
        codex_draft_submit_at_rest(&mut p);
        if first_result == "queue_read" {
            let queued = codex("main", Some(main), p.now);
            let Reply::Read(receipt, _) =
                codex_draft_read(&mut p, queued, ReadTrigger::Queue).unwrap()
            else {
                panic!()
            };
            p.d.settle(receipt);
            assert!(p.d.tabs[&key(B)].draft.possible);
            p.state(B, Done);
            codex_draft_submit_at_rest(&mut p);
        } else if first_result == "queue_failed" {
            p.d.woken(B, second, false, p.now).unwrap();
            assert!(p.d.tabs[&key(B)].draft.possible);
        }
        let user = user_main(Some(main), p.now);
        assert!(matches!(
            codex_draft_read(&mut p, user, ReadTrigger::User),
            Ok(Reply::Read(..))
        ));
        assert!(!p.d.tabs[&key(B)].draft.possible, "{first_result}");
        let agent = p.d.tabs[&key(B)].agent.as_ref().unwrap();
        assert_eq!(
            agent.queued.len(),
            if first_result == "none" { 2 } else { 1 }
        );
    }
}

#[test]
fn codex_draft_a_user_read_cannot_disambiguate_queues_for_different_conversations() {
    for unknown_owner in [false, true] {
        let (mut p, main) = if unknown_owner {
            let (mut p, _) = queued_without_owner();
            let links: Vec<_> = p.d.tabs[&key(B)].links.iter().map(|link| link.0).collect();
            for link in links {
                p.d.unlink(link, p.now);
            }
            let main = origin_link(&mut p, 11, Some(true));
            (p, main)
        } else {
            landed_main()
        };
        p.state(B, Idle);
        p.advance(10);
        p.state(B, Done);
        p.post(A, "a2");
        let next = p.wake();
        assert_eq!(next.target, Target::Link(main));
        assert!(p.d.go(B, next.id, "other", p.now).unwrap());
        codex_draft_submit_at_rest(&mut p);
        let user = Caller::Codex {
            thread: "other",
            started: p.now,
            link: Some(main),
            user_turn: true,
        };
        assert!(matches!(
            codex_draft_read(&mut p, user, ReadTrigger::User),
            Ok(Reply::Read(..))
        ));
        assert!(p.d.tabs[&key(B)].draft.possible);
    }
}

#[test]
fn codex_draft_a_late_queue_failure_preserves_the_thread_for_a_confirmed_user_read() {
    let (mut p, main) = with_main_link();
    p.post(A, "a2");
    p.state(B, Done);
    let first = start_main(&mut p, main);
    codex_draft_submit_at_rest(&mut p);
    p.d.woken(B, first, false, p.now).unwrap();
    assert!(p.d.tabs[&key(B)].agent.as_ref().unwrap().queued.is_empty());
    assert!(p.d.messages[0].called.is_none());
    assert!(p.d.tabs[&key(B)].draft.possible);

    let user = user_main(Some(main), p.now);
    assert!(matches!(
        codex_draft_read(&mut p, user, ReadTrigger::User),
        Ok(Reply::Read(..))
    ));
    assert!(!p.d.tabs[&key(B)].draft.possible);
}

#[test]
fn codex_draft_only_a_successful_same_conversation_revision_keeps_read_evidence() {
    for success in [false, true] {
        let (mut p, main) = with_main_link();
        p.state(B, Working);
        let Reply::Result(sent) = main_call(
            &mut p,
            main,
            Tool::Send {
                to: "a1",
                text: STRINGS.get("payload.urgent"),
                time: stamp(),
                priority: Priority::Important,
            },
        )
        .unwrap() else {
            panic!()
        };
        p.state(B, Done);
        p.post(A, "a2");
        let first = start_main(&mut p, main);
        p.d.woken(B, first, true, p.now).unwrap();
        codex_draft_submit_at_rest(&mut p);
        let user = user_main(Some(main), p.now);
        let revision = p.d.call(
            B,
            user,
            Tool::Revise {
                id: sent["id"].as_str().unwrap(),
                priority: if success {
                    Priority::Urgent
                } else {
                    Priority::Important
                },
            },
            p.now,
        );
        assert_eq!(revision.is_ok(), success);
        assert!(p.d.tabs[&key(B)].draft.possible);
        assert!(matches!(
            codex_draft_read(&mut p, user, ReadTrigger::User),
            Ok(Reply::Read(..))
        ));
        assert_eq!(p.d.tabs[&key(B)].draft.possible, !success);
    }
}

#[test]
fn codex_draft_an_ambiguous_submission_keeps_the_guard_when_osc_retires_the_queue() {
    let (mut p, _) = landed_main();
    p.d.draft_input(&key(B), DraftInput::AcceptedEditEnter);
    p.d.draft_input(&key(B), DraftInput::Edit);
    p.d.draft_input(&key(B), DraftInput::AcceptedEnter);
    p.advance(10);
    p.state(B, Working);
    p.advance(10);
    p.state(B, Done);
    assert!(p.d.tabs[&key(B)].agent.as_ref().unwrap().queued.is_empty());

    codex_draft_submit_at_rest(&mut p);
    p.state(B, Done);
    assert_eq!(p.post(A, "a2")["arrives"], "needs_user");
    assert!(p.calls().is_empty());
}

#[test]
fn codex_draft_a_queue_read_cannot_clear_an_overlap_by_consuming_the_guard() {
    let (mut p, main) = landed_main();
    codex_draft_submit_at_rest(&mut p);
    let queued = codex("main", Some(main), p.now);
    let Reply::Read(receipt, _) = codex_draft_read(&mut p, queued, ReadTrigger::Queue).unwrap()
    else {
        panic!()
    };
    p.d.settle(receipt);
    p.state(B, Done);
    codex_draft_submit_at_rest(&mut p);
    p.state(B, Done);
    assert_eq!(p.post(A, "a2")["arrives"], "needs_user");
    assert!(p.calls().is_empty());
}

#[test]
fn codex_draft_requires_evidence_from_the_same_uninterrupted_start() {
    for case in [
        "prior_retry",
        "new_input",
        "blocked",
        "queue",
        "list",
        "invalid",
        "owner",
        "thread",
    ] {
        let (mut p, mut main) = landed_main();
        let early = user_main(Some(main), p.now);
        if case == "prior_retry" {
            assert_eq!(
                codex_draft_read(&mut p, early, ReadTrigger::User),
                Ok(Reply::Retry)
            );
        }
        codex_draft_submit_at_rest(&mut p);
        match case {
            "new_input" => {
                p.d.draft_input(&key(B), DraftInput::Enter);
            }
            "blocked" => {
                p.state(B, Blocked);
                p.state(B, Working);
            }
            "queue" => {
                let queued = codex("main", Some(main), p.now);
                assert!(matches!(
                    codex_draft_read(&mut p, queued, ReadTrigger::Queue),
                    Ok(Reply::Read(..))
                ));
            }
            "list" | "invalid" => {
                let tool = if case == "list" {
                    Tool::List
                } else {
                    Tool::Read { wait_seconds: 101 }
                };
                let user = user_main(Some(main), p.now);
                let result =
                    p.d.call_with_trigger(B, user, tool, None, ReadTrigger::User, p.now);
                assert_eq!(result.is_ok(), case == "list");
                assert!(p.d.tabs[&key(B)].draft.possible, "{case}");
                continue;
            }
            "owner" => main = origin_link(&mut p, 11, Some(true)),
            _ => {}
        }
        p.advance(10);
        let user = if case == "thread" {
            Caller::Codex {
                thread: "other",
                started: p.now,
                link: Some(main),
                user_turn: true,
            }
        } else {
            user_main(Some(main), p.now)
        };
        assert!(
            matches!(
                codex_draft_read(&mut p, user, ReadTrigger::User),
                Ok(Reply::Read(..))
            ),
            "{case}"
        );
        assert!(p.d.tabs[&key(B)].draft.possible, "{case}");
    }
}
