use serde_json::{Map, Value, json};

const QUESTION_LIMIT: usize = 2000;
const LABEL_LIMIT: usize = 160;
const DESCRIPTION_LIMIT: usize = 1000;
const ANSWER_LIMIT: usize = 1000;
const CALL_LIMIT: usize = 128;

pub(super) fn session_id(value: &Value) -> Option<&str> {
    let id = value.as_str()?;
    (id.len() == 36
        && id.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            _ => b.is_ascii_hexdigit(),
        }))
    .then_some(id)
}

pub(super) fn tool_use_id(value: &Value) -> Option<&str> {
    let id = value.as_str()?;
    (!id.is_empty() && id.len() <= CALL_LIMIT && id.bytes().all(|b| b.is_ascii_graphic()))
        .then_some(id)
}

fn plain_text(value: &Value, limit: usize, multiline: bool) -> Option<&str> {
    let text = value.as_str()?;
    if text.chars().take(limit + 1).count() > limit {
        return None;
    }
    let unsupported = text.char_indices().any(|(i, c)| match c {
        '\n' => !multiline,
        '\r' => !multiline || text.as_bytes().get(i + 1) != Some(&b'\n'),
        '\u{2028}' | '\u{2029}' => true,
        _ => c.is_control(),
    });
    (!unsupported).then_some(text)
}

fn only_fields(object: &Map<String, Value>, fields: &[&str]) -> bool {
    object.keys().all(|key| fields.contains(&key.as_str()))
}

struct Question<'a> {
    text: &'a str,
    options: &'a [Value],
}

fn single_question(questions: &Value) -> Option<Question<'_>> {
    let [question] = questions.as_array()?.as_slice() else {
        return None;
    };
    let question = question.as_object()?;
    if !only_fields(question, &["question", "header", "multiSelect", "options"])
        || !matches!(question.get("multiSelect"), None | Some(Value::Bool(false)))
    {
        return None;
    }
    if let Some(header) = question.get("header") {
        plain_text(header, LABEL_LIMIT, false)?;
    }
    let text = plain_text(question.get("question")?, QUESTION_LIMIT, true)?;
    let options = question.get("options")?.as_array()?;
    if text.trim().is_empty() || !(2..=4).contains(&options.len()) {
        return None;
    }
    let mut labels = Vec::with_capacity(options.len());
    for option in options {
        let option = option.as_object()?;
        if !only_fields(option, &["label", "description"]) {
            return None;
        }
        let label = plain_text(option.get("label")?, LABEL_LIMIT, false)?;
        plain_text(option.get("description")?, DESCRIPTION_LIMIT, true)?;
        if label.trim().is_empty() || labels.contains(&label) {
            return None;
        }
        labels.push(label);
    }
    Some(Question { text, options })
}

fn answer<'a>(reply: &'a Value, options: &'a [Value]) -> Option<&'a str> {
    let reply = reply.as_object()?;
    if reply.len() != 2 {
        return None;
    }
    match reply.get("type")?.as_str()? {
        "choice" => {
            let index = usize::try_from(reply.get("index")?.as_u64()?).ok()?;
            options.get(index)?["label"].as_str()
        }
        "text" => plain_text(reply.get("text")?, ANSWER_LIMIT, false)
            .filter(|text| !text.trim().is_empty()),
        _ => None,
    }
}

fn observed_answer<'a>(result: &'a Map<String, Value>, question: &str) -> Option<&'a str> {
    if result.get("response").is_some_and(|value| !value.is_null())
        || result
            .get("afkTimeoutMs")
            .is_some_and(|value| !value.is_null())
    {
        return None;
    }
    // An answer echoed in tool_input only shows what the hook submitted.
    let answers = result.get("answers")?.as_object()?;
    if answers.len() != 1 {
        return None;
    }
    plain_text(answers.get(question)?, ANSWER_LIMIT, false).filter(|text| !text.trim().is_empty())
}

pub(super) fn handle(
    mode: &str,
    event: &Value,
    exchange: impl FnOnce(Value) -> Option<Value>,
) -> Option<Value> {
    let hold = match (mode, event["hook_event_name"].as_str()) {
        ("question-hold", Some("PreToolUse")) => true,
        ("question-done", Some("PostToolUse")) => false,
        _ => return None,
    };
    if event["tool_name"] != "AskUserQuestion" || event.get("agent_id").is_some() {
        return None;
    }
    let session = session_id(&event["session_id"])?;
    let call = tool_use_id(&event["tool_use_id"])?;
    let input = event["tool_input"].as_object()?;
    let questions = input.get("questions")?;
    let question = single_question(questions)?;

    if hold {
        if !only_fields(input, &["questions"]) {
            return None;
        }
        let reply = exchange(json!({
            "op": "question",
            "session": session,
            "call": call,
            "question": question.text,
            "options": question.options,
        }))?;
        let answer = answer(&reply, question.options)?;
        let mut updated_input = input.clone();
        updated_input.insert("answers".into(), json!({(question.text): answer}));
        return Some(json!({"hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": "allow",
            "updatedInput": updated_input,
        }}));
    }

    let result = event["tool_response"].as_object()?;
    let [completed] = result.get("questions")?.as_array()?.as_slice() else {
        return None;
    };
    if completed["question"].as_str()? != question.text {
        return None;
    }
    let mut request = json!({"op":"question_done", "session":session, "call":call});
    if let Some(observed) = observed_answer(result, question.text) {
        request["observed"] = observed.into();
    }
    let _ = exchange(request);
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Value {
        serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/unit-question-hook.json"
        )))
        .unwrap()
    }

    #[test]
    fn routes_choice_by_index_and_preserves_full_tool_input() {
        let data = fixture();
        let pre = &data["pre"];
        let question = &pre["tool_input"]["questions"][0];
        let output = handle("question-hold", pre, |request| {
            assert_eq!(
                request,
                json!({
                    "op":"question",
                    "session":pre["session_id"],
                    "call":pre["tool_use_id"],
                    "question":question["question"],
                    "options":question["options"],
                })
            );
            Some(json!({"type":"choice", "index":1}))
        })
        .unwrap();
        let mut updated_input = pre["tool_input"].clone();
        updated_input["answers"] = json!({
            (question["question"].as_str().unwrap()): question["options"][1]["label"],
        });
        assert_eq!(
            output,
            json!({"hookSpecificOutput": {
                "hookEventName":"PreToolUse",
                "permissionDecision":"allow",
                "updatedInput":updated_input,
            }})
        );
    }

    #[test]
    fn passes_free_text_exactly_and_counts_unicode_scalars() {
        let data = fixture();
        let text = &data["answer"];
        let pre = &data["pre"];
        let question = pre["tool_input"]["questions"][0]["question"]
            .as_str()
            .unwrap();
        let output = handle("question-hold", pre, |_| {
            Some(json!({"type":"text", "text":text}))
        })
        .unwrap();
        assert_eq!(
            output["hookSpecificOutput"]["updatedInput"]["answers"][question],
            *text
        );

        let text = data["scalar"].as_str().unwrap();
        for length in [ANSWER_LIMIT, ANSWER_LIMIT + 1] {
            let output = handle("question-hold", pre, |_| {
                Some(json!({"type":"text", "text":text.repeat(length)}))
            });
            assert_eq!(output.is_some(), length == ANSWER_LIMIT);
        }
    }

    #[test]
    fn invalid_reply_never_emits_hook_output() {
        let data = fixture();
        let pre = &data["pre"];
        for reply in [
            None,
            Some(json!(null)),
            Some(json!({"type":"text", "text": false})),
            Some(json!({"type":"text", "text": ""})),
            Some(json!({"type":"text", "text": data["blank"]})),
            Some(json!({"type":"text", "text": data["multiline"]})),
            Some(json!({"type":"text", "text": data["unicode_separator"]})),
            Some(json!({"type":"text", "text": data["control"]})),
            Some(json!({"type":"choice", "index": "1"})),
            Some(json!({"type":"choice", "index": -1})),
            Some(json!({"type":"choice", "index": 0.0})),
            Some(json!({"type":"choice", "index": 2})),
            Some(json!({"type":"choice", "index": 0, "text": data["answer"]})),
            Some(json!({"type":"approve", "index": 0})),
        ] {
            assert!(handle("question-hold", pre, |_| reply).is_none());
        }
    }

    #[test]
    fn unrelated_and_malformed_events_never_contact_the_pipe() {
        let pre = fixture()["pre"].clone();
        for (field, value) in [
            ("hook_event_name", json!("PermissionRequest")),
            ("tool_name", json!("Bash")),
            ("agent_id", json!(null)),
            ("agent_id", json!("agent-1")),
            ("session_id", json!(false)),
            ("session_id", json!("123456782345678934567890456789012345")),
            ("session_id", json!("12345678-2345-6789-3456-78904567890g")),
            ("tool_use_id", json!("")),
            ("tool_use_id", json!("toolu_\t123")),
            ("tool_use_id", json!("x".repeat(CALL_LIMIT + 1))),
        ] {
            let mut event = pre.clone();
            event[field] = value;
            assert!(handle("question-hold", &event, |_| unreachable!()).is_none());
        }
        assert!(handle("question-done", &pre, |_| unreachable!()).is_none());
    }

    #[test]
    fn unsupported_prompts_remain_in_claude() {
        let data = fixture();
        let pre = &data["pre"];
        let question = &pre["tool_input"]["questions"][0];
        let mut duplicate = question["options"].clone();
        duplicate[1]["label"] = duplicate[0]["label"].clone();
        let mut preview = question["options"].clone();
        preview[0]["preview"] = data["answer"].clone();
        let mut typed_description = question["options"].clone();
        typed_description[1]["description"] = json!([data["answer"]]);
        let mut multiline_label = question["options"].clone();
        multiline_label[1]["label"] = data["multiline"].clone();
        for (field, value) in [
            ("multiSelect", json!(true)),
            ("multiSelect", json!("false")),
            ("header", json!(false)),
            ("options", json!([question["options"][0]])),
            ("options", json!(vec![Value::Null; 5])),
            ("options", duplicate),
            ("options", preview),
            ("options", typed_description),
            ("options", multiline_label),
            ("question", data["blank"].clone()),
            (
                "question",
                json!(data["scalar"].as_str().unwrap().repeat(QUESTION_LIMIT + 1)),
            ),
            ("response", data["answer"].clone()),
        ] {
            let mut event = pre.clone();
            event["tool_input"]["questions"][0][field] = value;
            assert!(handle("question-hold", &event, |_| unreachable!()).is_none());
        }
        for input in [
            json!({"questions": [question, question]}),
            json!({"questions": [question], "answers": {}}),
            json!({"questions": [question], "answers": null}),
            json!({"questions": [question], "annotations": {}}),
            json!({"questions": [question], "response": data["answer"]}),
        ] {
            let mut event = pre.clone();
            event["tool_input"] = input;
            assert!(handle("question-hold", &event, |_| unreachable!()).is_none());
        }
    }

    #[test]
    fn completion_reports_observed_answer_without_writing_hook_output() {
        let data = fixture();
        let mut post = data["pre"].clone();
        post["hook_event_name"] = json!("PostToolUse");
        let questions = post["tool_input"]["questions"].clone();
        let question = questions[0]["question"].as_str().unwrap();
        let answer = &data["answer"];
        post["tool_input"]["answers"] = json!({(question):answer});
        post["tool_response"] = json!({
            "questions": [{"question": question}],
            "answers": {(question): answer},
            "annotations": null,
        });
        let mut sent = None;
        assert!(
            handle("question-done", &post, |request| {
                sent = Some(request);
                Some(json!({}))
            })
            .is_none()
        );
        assert_eq!(
            sent,
            Some(json!({
                "op":"question_done", "session":post["session_id"], "call":post["tool_use_id"], "observed":answer,
            }))
        );

        for result in [
            json!({"questions":questions, "answers":{}}),
            json!({"questions":questions, "answers":{(question):[answer]}}),
            json!({"questions":questions, "answers":{(question):answer}, "response":answer}),
            json!({"questions":questions, "answers":{(question):answer}, "afkTimeoutMs":42}),
        ] {
            post["tool_response"] = result;
            let mut sent = None;
            assert!(
                handle("question-done", &post, |request| {
                    sent = Some(request);
                    None
                })
                .is_none()
            );
            assert_eq!(
                sent,
                Some(json!({
                    "op":"question_done", "session":post["session_id"], "call":post["tool_use_id"],
                }))
            );
        }

        for result in [
            json!(null),
            data["answer"].clone(),
            json!({"questions":[]}),
            json!({"questions":[{"question":answer}], "answers":{(question):answer}}),
        ] {
            post["tool_response"] = result;
            assert!(handle("question-done", &post, |_| unreachable!()).is_none());
        }
    }
}
