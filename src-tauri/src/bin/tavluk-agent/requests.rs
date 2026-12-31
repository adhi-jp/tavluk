//! Opt-in requests for a user decision. This connection has no message tools,
//! wake path or access to the message token.
use super::{
    Codex, accept_stdin, alive, connect, end, exchange_until, line, parent, question, read_event,
    ticks,
};
use serde_json::{Value, json};
use std::{
    env,
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};

// One registration per helper process. Only the link reader can retire it.
static HOOKS_ONLY: AtomicBool = AtomicBool::new(false);

pub(super) fn hooks_only() -> bool {
    HOOKS_ONLY.load(Ordering::Acquire)
}

pub(super) const REFUSED: &str = include_str!("../../../i18n/requests/refused.txt");
pub(super) const NO_ANSWER: &str = include_str!("../../../i18n/requests/no-answer.txt");
pub(super) const CONFIRM_TURN: &str = "confirm_tavluk_turn";
const QUESTION: &str = include_str!("../../../i18n/requests/question-instructions.txt");
const INSTRUCTIONS: &str = include_str!("../../../i18n/requests/instructions.txt");
const PREFIX: &str = "mcp__plugin_tavluk-settings_tavluk_requests__";

#[derive(Default, Clone, Copy)]
struct Tools {
    settings: bool,
    questions: bool,
}

impl Tools {
    fn for_agent(agent: &str, flags: &str) -> Self {
        Self {
            settings: matches!(agent, "claude" | "codex") && flags.contains('s'),
            questions: agent == "codex" && flags.contains('q'),
        }
    }

    fn current(agent: &str) -> Self {
        if hooks_only() {
            return Self::default();
        }
        flags()
            .map(|f| Self::for_agent(agent, &f))
            .unwrap_or_default()
    }

    fn list(self) -> Value {
        let mut list = if self.settings {
            serde_json::from_str::<Vec<Value>>(include_str!("../../../i18n/requests/tools.json"))
                .unwrap()
        } else {
            vec![]
        };
        if self.questions {
            list.push(
                serde_json::from_str(include_str!("../../../i18n/requests/question.json")).unwrap(),
            );
        }
        Value::Array(list)
    }

    fn allows(self, tool: &str) -> bool {
        self.settings && allowed(tool) || self.questions && tool == "ask_tavluk"
    }
}

pub(super) fn tools(agent: &str) -> Value {
    Tools::current(agent).list()
}

pub(super) fn instructions(agent: &str) -> String {
    let t = Tools::current(agent);
    [
        t.questions.then_some(QUESTION.trim()),
        t.settings.then_some(INSTRUCTIONS.trim()),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join("\n")
}

fn allowed(tool: &str) -> bool {
    matches!(
        tool,
        "read_tavluk_settings" | "change_tavluk_setting" | "create_tavluk_profile"
    )
}

pub(super) fn hooks_only_refusal(tool: &str) -> &'static str {
    match tool {
        "ask_tavluk" => concat!(
            include_str!("../../../i18n/requests/hooks-only.txt"),
            include_str!("../../../i18n/requests/no-answer.txt")
        )
        .trim(),
        _ if allowed(tool) => include_str!("../../../i18n/requests/hooks-only.txt").trim(),
        _ => REFUSED.trim(),
    }
}

pub(super) fn tool_request(agent: &str, params: &Value) -> Result<Value, &'static str> {
    let name = params["name"].as_str().ok_or(REFUSED.trim())?;
    if name == CONFIRM_TURN {
        if hooks_only() {
            return Ok(json!({"op":"skip"}));
        }
        return Ok(confirm_turn(agent, params).unwrap_or_else(|| json!({"op":"skip"})));
    }
    if !Tools::current(agent).allows(name) {
        if (agent == "none" || hooks_only())
            && flags().is_some_and(|f| Tools::for_agent("codex", &f).allows(name))
        {
            return Err(hooks_only_refusal(name));
        }
        return Err(REFUSED.trim());
    }
    make_request(agent, params).ok_or_else(|| {
        if name == "ask_tavluk" {
            NO_ANSWER.trim()
        } else {
            REFUSED.trim()
        }
    })
}

fn confirm_turn(agent: &str, params: &Value) -> Option<Value> {
    let args = &params["arguments"];
    let meta = &params["_meta"];
    let session = question::session_id(&args["session"])?;
    let turn = question::session_id(&args["turn"])?;
    if agent != "codex"
        || args.as_object()?.len() != 2
        || meta["threadId"] != session
        || meta.get("sessionId").is_some_and(|id| id != session)
        || meta.get("callId").is_some()
        || meta.get("x-codex-turn-metadata").is_some()
    {
        return None;
    }
    Some(json!({
        "channel":"requests","op":"confirm_turn","agent":"codex","session":session,"turn":turn
    }))
}

fn make_request(agent: &str, params: &Value) -> Option<Value> {
    let tool = params["name"].as_str()?;
    if !(allowed(tool) || agent == "codex" && tool == "ask_tavluk") {
        return None;
    }
    let args = params["arguments"].as_object()?;
    let mut request =
        json!({"op":"review","channel":"requests","agent":agent,"tool":tool,"args":args});
    let meta = &params["_meta"];
    match agent {
        "claude" => {
            request["call"] = question::tool_use_id(&meta["claudecode/toolUseId"])?.into();
        }
        "codex" => {
            let session = question::session_id(&meta["threadId"])?;
            let turn = &meta["x-codex-turn-metadata"];
            if meta["sessionId"] != session
                || turn["thread_id"] != session
                || turn["session_id"] != session
                || turn["turn_trigger"] != "user"
                || !turn["parent_thread_id"].is_null()
                || !turn["subagent_kind"].is_null()
            {
                return None;
            }
            request["session"] = session.into();
            request["turn"] = question::session_id(&turn["turn_id"])?.into();
            request["call"] = question::tool_use_id(&meta["callId"])?.into();
            request["user_turn"] = true.into();
        }
        _ => return None,
    }
    Some(request)
}

fn flags() -> Option<String> {
    let address = env::var("TAVLUK_REQUESTS").ok()?;
    let (_, flags @ ("r" | "s" | "sr" | "q" | "sq" | "rq" | "srq")) = address.rsplit_once(',')?
    else {
        return None;
    };
    Some(flags.to_owned())
}

pub(super) fn is_hook(mode: &str) -> bool {
    matches!(
        mode,
        "replies-session"
            | "replies-end"
            | "settings-session"
            | "settings-end"
            | "settings-use"
            | "question-hold"
            | "question-done"
    )
}

fn enabled(mode: &str, flags: &str) -> bool {
    match mode {
        // Only one plugin reports the start/end of the session, even if both
        // are loaded. A duplicate start must not reset a grant or a pending call.
        "replies-session" | "replies-end" => flags.contains('r') && !flags.contains('s'),
        "settings-session" | "settings-end" | "settings-use" => flags.contains('s'),
        "question-hold" | "question-done" => flags.contains('r'),
        _ => false,
    }
}

fn session_request(mode: &str, event: &Value, session: &str) -> Option<Value> {
    let mut r = match (mode, event["hook_event_name"].as_str()?) {
        ("replies-session" | "settings-session", "SessionStart") => {
            let source @ ("startup" | "resume" | "clear" | "compact") = event["source"].as_str()?
            else {
                return None;
            };
            json!({"op":"session","source":source})
        }
        ("replies-end" | "settings-end", "SessionEnd") => json!({"op":"session_end"}),
        ("settings-use", "PreToolUse") => {
            let tool = event["tool_name"]
                .as_str()?
                .strip_prefix(PREFIX)
                .filter(|name| allowed(name))?;
            let call = question::tool_use_id(&event["tool_use_id"])?;
            json!({"op":"settings_use","tool":tool,"call":call})
        }
        _ => return None,
    };
    r["session"] = session.into();
    Some(r)
}

fn owner(parent: &Codex, agent: &str, linux: Option<&str>) -> Option<String> {
    let exe = parent.exe.file_name()?.to_str()?;
    if let Some(owner) = linux {
        if !matches!(exe.to_ascii_lowercase().as_str(), "wslhost.exe" | "wsl.exe")
            || owner.is_empty()
            || owner.len() > 126
            || !owner.bytes().all(|c| c.is_ascii_graphic())
        {
            return None;
        }
        return Some(format!("l:{owner}"));
    }
    let expected = if agent == "claude" {
        "claude.exe"
    } else {
        "codex.exe"
    };
    if !exe.eq_ignore_ascii_case(expected) {
        return None;
    }
    let process = parent.process;
    Some(format!(
        "w:{}:{}",
        process.dwProcessId,
        ticks(process.ProcessStartTime)
    ))
}

pub(super) fn serve(mode: &str, linux: Option<&str>) -> ! {
    let agent = match mode {
        "claude" => "claude",
        "codex" => "codex",
        _ => end(1),
    };
    let active = Tools::current(agent);
    if !active.settings && !active.questions {
        end(1)
    }
    let Some(parent) = parent() else { end(1) };
    let Some(owner) = owner(&parent, agent, linux) else {
        end(1)
    };
    let Ok(mut link) =
        connect(json!({"channel":"requests","op":"requests_link","agent":agent,"owner":owner}))
    else {
        end(1)
    };
    // A closed pipe or a lost parent must also end a blocked stdout writer.
    thread::spawn(move || {
        while alive(&parent.handle) {
            thread::sleep(Duration::from_millis(100))
        }
        end(0);
    });
    let agent = match line(&mut link) {
        Ok(reply) if reply == json!({"ready":true}) => agent,
        Ok(reply) if agent == "codex" && reply == json!({"hooksOnly":true}) => "none",
        _ => end(0),
    };
    accept_stdin(agent, true);
    if line(&mut link).is_ok_and(|r| r == json!({"hooksOnly":true})) && agent == "codex" {
        HOOKS_ONLY.store(true, Ordering::Release);
        let _ = line(&mut link);
    }
    end(0)
}

pub(super) fn hook(mode: &str, linux: Option<&str>) -> ! {
    if !flags().is_some_and(|flags| enabled(mode, &flags)) {
        end(0)
    }
    let hold = mode == "question-hold";
    let deadline = Instant::now() + Duration::from_secs(if hold { 124 } else { 3 });
    thread::spawn(move || {
        thread::sleep(Duration::from_secs(if hold { 127 } else { 4 }));
        end(0)
    });
    let Some(event) = read_event() else { end(0) };
    let Some(session) = question::session_id(&event["session_id"]) else {
        end(0)
    };
    if event.get("agent_id").is_some()
        || env::var("CLAUDE_CODE_SESSION_ID").as_deref() != Ok(session)
    {
        end(0)
    }
    let Some(parent) = parent() else { end(0) };
    let Some(owner) = owner(&parent, "claude", linux) else {
        end(0)
    };
    let send = |mut request: Value| {
        request["channel"] = "requests".into();
        request["owner"] = owner.into();
        let reply = exchange_until(request, deadline, || !alive(&parent.handle))?;
        (alive(&parent.handle) && Instant::now() < deadline).then_some(reply)
    };
    if let Some(request) = session_request(mode, &event, session) {
        // A settings hook reports the use ID. It never grants permission.
        let _ = send(request);
    } else if let Some(reply) = question::handle(mode, &event, send) {
        println!("{reply}");
    }
    end(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    const A: &str = "01234567-89ab-cdef-0123-456789abcdef";
    const B: &str = "11234567-89ab-cdef-0123-456789abcdef";

    #[test]
    fn settings_never_registers_a_messaging_tool_or_uses_an_implicit_conversation() {
        let schema = Tools::for_agent("claude", "s").list();
        let list = schema.as_array().unwrap();
        assert_eq!(list.len(), 3);
        assert!(
            list.iter()
                .all(|tool| allowed(tool["name"].as_str().unwrap()))
        );
        let mut params =
            json!({"name":"read_tavluk_settings","arguments":{"fields":["terminal.font_size"]}});
        assert!(make_request("claude", &params).is_none());
        params["_meta"] = json!({"claudecode/toolUseId":"abc"});
        let approved = make_request("claude", &params).unwrap();
        assert_eq!(approved["call"], "abc");
        assert_eq!(approved["channel"], "requests");
        assert_eq!(approved["op"], "review");
        assert!(make_request("codex", &params).is_none());
        params["name"] = "send_tab_message".into();
        assert!(make_request("claude", &params).is_none());
    }

    #[test]
    fn artwork_is_write_only_for_both_agents() {
        for agent in ["claude", "codex"] {
            let tools = Tools::for_agent(agent, "s").list();
            let read = &tools[0]["inputSchema"]["properties"]["fields"]["items"]["enum"];
            let write = &tools[1]["inputSchema"]["properties"];
            for field in ["tab.icon", "group.icon", "profile.icon"] {
                assert!(!read.as_array().unwrap().contains(&json!(field)));
                assert!(
                    write["field"]["enum"]
                        .as_array()
                        .unwrap()
                        .contains(&json!(field))
                );
            }
            let icon = &tools[2]["inputSchema"]["properties"]["icon"];
            for key in ["character", "font", "x", "y", "scale", "rgba"] {
                assert_eq!(
                    icon["properties"][key],
                    write["value"]["anyOf"][2]["properties"][key]
                );
                assert!(icon["properties"][key].is_object());
            }
        }
    }

    #[test]
    fn each_flag_only_exposes_its_own_tools_and_hooks() {
        for flags in ["", "q", "s", "r", "sq", "rq", "sr", "srq"] {
            let s = flags.contains('s');
            let q = flags.contains('q');
            let r = flags.contains('r');
            assert_eq!(enabled("replies-session", flags), r && !s);
            assert_eq!(enabled("settings-session", flags), s);
            assert_eq!(enabled("question-hold", flags), r);
            for agent in ["codex", "claude"] {
                let tools = Tools::for_agent(agent, flags);
                assert_eq!(tools.allows("ask_tavluk"), agent == "codex" && q);
                assert_eq!(tools.allows("read_tavluk_settings"), s);
                assert_eq!(tools.allows("create_tavluk_profile"), s);
                assert_eq!(tools.allows("change_tavluk_setting"), s);
                assert!(!tools.allows("send_tab_message"));
                let list = tools.list();
                let list = list.as_array().unwrap();
                assert_eq!(
                    list.len(),
                    usize::from(s) * 3 + usize::from(q && agent == "codex")
                );
                assert!(
                    list.iter()
                        .all(|v| tools.allows(v["name"].as_str().unwrap()))
                );
            }
        }
    }

    #[test]
    fn codex_proof_requires_a_main_user_turn_and_a_specific_call() {
        let p = json!({"name":"read_tavluk_settings","arguments":{},
        "_meta":{"callId":"qa","threadId":A,"sessionId":A,"x-codex-turn-metadata":{
            "turn_id":B,"turn_trigger":"user","thread_id":A,"session_id":A
        }}});
        let mut ask = p.clone();
        ask["name"] = "ask_tavluk".into();
        assert!(make_request("claude", &ask).is_none());
        assert_eq!(make_request("codex", &ask).unwrap()["tool"], "ask_tavluk");
        ask["_meta"]["x-codex-turn-metadata"]["subagent_kind"] = "worker".into();
        assert!(make_request("codex", &ask).is_none());
        let request = make_request("codex", &p).unwrap();
        assert_eq!(request["session"], A);
        assert_eq!(request["turn"], B);
        assert_eq!(request["call"], "qa");
        for field in ["threadId", "sessionId", "x-codex-turn-metadata", "callId"] {
            let mut bad = p.clone();
            bad["_meta"][field] = Value::Null;
            assert!(make_request("codex", &bad).is_none());
        }
        for field in [
            "thread_id",
            "session_id",
            "turn_id",
            "turn_trigger",
            "parent_thread_id",
            "subagent_kind",
        ] {
            let mut bad = p.clone();
            bad["_meta"]["x-codex-turn-metadata"][field] = "other".into();
            assert!(make_request("codex", &bad).is_none());
        }
    }

    #[test]
    fn hooks_are_disjoint_and_cannot_authorize_a_tool() {
        for flags in ["s", "r", "sr"] {
            for suffix in ["session", "end"] {
                assert_ne!(
                    enabled(&format!("settings-{suffix}"), flags),
                    enabled(&format!("replies-{suffix}"), flags)
                );
            }
        }
        assert!(!enabled("settings-use", "r"));
        assert!(!enabled("question-hold", "s"));
        let mut e = json!({"hook_event_name":"PreToolUse","tool_use_id":"t","tool_name":format!("{PREFIX}change_tavluk_setting")});
        assert_eq!(
            session_request("settings-use", &e, A),
            Some(
                json!({"op":"settings_use","session":A,"call":"t","tool":"change_tavluk_setting"})
            )
        );
        e["tool_name"] = "Bash".into();
        assert!(session_request("settings-use", &e, A).is_none());
    }
}
