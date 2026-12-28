use super::{Activation, content};
use crate::{
    language::{Locale, Text, text},
    messages::Card,
};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};
use tauri_winrt_notification::{HSTRING, ToastNotification};
use windows::{
    Data::Xml::Dom::{XmlDocument, XmlElement},
    Foundation::{
        Collections::ValueSet, DateTime, IPropertyValue, IReference, PropertyType, PropertyValue,
        TypedEventHandler,
    },
    UI::Notifications::ToastActivatedEventArgs,
    Win32::System::SystemInformation::GetSystemTimeAsFileTime,
    core::{IInspectable, Interface, Result as WinResult, h},
};

pub(super) const GROUP: &HSTRING = h!("questions");

const OPEN: &str = "open";
const CHOICE: &str = "choice";
const TEXT: &str = "text";
const MAX_CHOICES: usize = 5;
const MAX_REPLY_CHARS: usize = 1000;

#[derive(Debug, PartialEq, Eq)]
pub enum QuestionAction {
    Open,
    Choice(usize),
    Text(String),
}

pub(super) fn valid_id(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn single_line_fits(text: &str, budget: usize) -> bool {
    if text.is_empty()
        || text.trim() != text
        || text.contains("  ")
        || text
            .get(..12)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("ms-resource:"))
    {
        return false;
    }
    let mut width = 0;
    for c in text.chars() {
        // A conservative budget for one line in the toast or selection menu.
        // Wider scripts, combining marks and formatting controls use the app view.
        width += match c as u32 {
            0x0020..=0x007e => 1,
            0x3001..=0x303f
            | 0x3041..=0x3096
            | 0x30a0..=0x30ff
            | 0x3400..=0x4dbf
            | 0x4e00..=0x9fff
            | 0xff01..=0xff60 => 2,
            _ => return false,
        };
        if width > budget {
            return false;
        }
    }
    true
}

fn can_reply(title: &str, question: &str, labels: &[String]) -> bool {
    single_line_fits(title, 24)
        && single_line_fits(question, 36)
        && labels.len() <= MAX_CHOICES
        && labels
            .iter()
            .enumerate()
            .all(|(i, label)| single_line_fits(label, 20) && !labels[..i].contains(label))
}

fn display_text(value: &str) -> String {
    // Remove controls that can invalidate the XML or visually reorder a preview.
    value.replace(
        |c: char| {
            c.is_control()
                || matches!(c, '\u{061c}' | '\u{200e}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
                    | '\u{2066}'..='\u{2069}' | '\u{fffe}'..='\u{ffff}')
        },
        " ",
    )
}

fn argument(id: &str, action: &str) -> HSTRING {
    format!("{id}:{action}").into()
}

fn append(
    xml: &XmlDocument,
    parent: &XmlElement,
    tag: &HSTRING,
    attributes: &[(&HSTRING, &HSTRING)],
) -> WinResult<XmlElement> {
    let element = xml.CreateElement(tag)?;
    for (name, value) in attributes {
        element.SetAttribute(name, value)?;
    }
    parent.AppendChild(&element)?;
    Ok(element)
}

fn button(
    xml: &XmlDocument,
    actions: &XmlElement,
    id: &str,
    action: &str,
    caption: Text,
    locale: Locale,
) -> WinResult<()> {
    append(
        xml,
        actions,
        h!("action"),
        &[
            (h!("content"), &caption.in_locale(locale).into()),
            (h!("arguments"), &argument(id, action)),
        ],
    )?;
    Ok(())
}

fn question_content(
    id: &str,
    title: &str,
    question: Option<&str>,
    labels: &[String],
    inline: bool,
    locale: Locale,
) -> WinResult<XmlDocument> {
    let mut lines = vec![display_text(title)];
    lines.extend(question.map(display_text));
    let xml = content(&lines)?;
    let root = xml.DocumentElement()?;
    root.SetAttribute(h!("launch"), &argument(id, OPEN))?;
    let actions = append(&xml, &root, h!("actions"), &[])?;
    if inline {
        if !labels.is_empty() {
            let choices = append(
                &xml,
                &actions,
                h!("input"),
                &[
                    (h!("id"), h!("choice")),
                    (h!("type"), h!("selection")),
                    (
                        h!("title"),
                        &Text::ToastQuestionChoose.in_locale(locale).into(),
                    ),
                ],
            )?;
            // An omitted defaultInput leaves the selection empty.
            for (i, label) in labels.iter().enumerate() {
                append(
                    &xml,
                    &choices,
                    h!("selection"),
                    &[
                        (h!("id"), &i.to_string().into()),
                        (h!("content"), &label.as_str().into()),
                    ],
                )?;
            }
        }
        append(
            &xml,
            &actions,
            h!("input"),
            &[
                (h!("id"), h!("text")),
                (h!("type"), h!("text")),
                (
                    h!("placeHolderContent"),
                    &Text::ToastQuestionType.in_locale(locale).into(),
                ),
            ],
        )?;
        if !labels.is_empty() {
            button(
                &xml,
                &actions,
                id,
                CHOICE,
                Text::ToastQuestionSendChoice,
                locale,
            )?;
        }
        button(
            &xml,
            &actions,
            id,
            TEXT,
            Text::ToastQuestionSubmitAnswer,
            locale,
        )?;
    }
    button(&xml, &actions, id, OPEN, Text::ToastQuestionOpen, locale)?;
    Ok(xml)
}

fn presentation(card: &Card, show_body: bool, locale: Locale) -> WinResult<(XmlDocument, bool)> {
    let title = text::toast_live_question(locale, card.tab);
    let question = show_body.then_some(card.question.as_str());
    let labels: Vec<_> = if show_body {
        card.options
            .iter()
            .map(|choice| {
                if choice.description.is_empty() {
                    choice.label.clone()
                } else {
                    format!("{} ({})", choice.label, choice.description)
                }
            })
            .collect()
    } else {
        Vec::new()
    };
    let inline = question.is_some_and(|body| can_reply(&title, body, &labels));
    Ok((
        question_content(&card.id, &title, question, &labels, inline, locale)?,
        inline,
    ))
}

fn expiration(until: Instant) -> WinResult<IReference<DateTime>> {
    // FILETIME and WinRT DateTime both count 100 ns intervals from 1601 UTC.
    let now = unsafe { GetSystemTimeAsFileTime() };
    let ticks = (i64::from(now.dwHighDateTime) << 32) | i64::from(now.dwLowDateTime);
    let remaining = until.saturating_duration_since(Instant::now());
    let remaining_ticks = i64::try_from(remaining.as_nanos() / 100).unwrap_or(i64::MAX);
    PropertyValue::CreateDateTime(DateTime {
        UniversalTime: ticks.saturating_add(remaining_ticks),
    })?
    .cast()
}

fn input_text(inputs: &ValueSet, input: &str) -> Option<String> {
    let value = inputs.Lookup(&input.into()).ok()?;
    let value = value.cast::<IPropertyValue>().ok()?;
    if value.Type().ok()? != PropertyType::String {
        return None;
    }
    String::from_utf16(&value.GetString().ok()?).ok()
}

fn valid_reply(text: &str) -> bool {
    !text.trim().is_empty()
        && text.chars().count() <= MAX_REPLY_CHARS
        && !text.contains(|c: char| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
}

fn decode(
    argument: &str,
    id: &str,
    inline: bool,
    choices: usize,
    input: impl FnOnce(&str) -> Option<String>,
) -> Option<QuestionAction> {
    let (target, action) = argument.split_once(':')?;
    if target != id {
        return None;
    }
    match action {
        OPEN => Some(QuestionAction::Open),
        CHOICE if inline && choices > 0 => Some(
            input(CHOICE)
                .and_then(|value| {
                    // Accept only the canonical single digit in the emitted menu.
                    let [byte] = *value.as_bytes() else {
                        return None;
                    };
                    let index = byte.checked_sub(b'0')? as usize;
                    (index < choices).then_some(QuestionAction::Choice(index))
                })
                .unwrap_or(QuestionAction::Open),
        ),
        TEXT if inline => Some(
            input(TEXT)
                .filter(|value| valid_reply(value))
                .map(QuestionAction::Text)
                .unwrap_or(QuestionAction::Open),
        ),
        _ => None,
    }
}

fn activated(
    args: &IInspectable,
    id: &str,
    inline: bool,
    choices: usize,
) -> Option<QuestionAction> {
    let args = args.cast::<ToastActivatedEventArgs>().ok()?;
    let argument = String::from_utf16(&args.Arguments().ok()?).ok()?;
    decode(&argument, id, inline, choices, |input| {
        input_text(&args.UserInput().ok()?, input)
    })
}

#[derive(Default)]
struct ActivationGate(AtomicBool);

impl ActivationGate {
    fn accept(&self, action: QuestionAction) -> Option<QuestionAction> {
        let revoked = match action {
            QuestionAction::Open => self.0.load(Ordering::Acquire),
            _ => self.0.swap(true, Ordering::AcqRel),
        };
        (!revoked).then_some(action)
    }

    fn revoke(&self) -> bool {
        !self.0.swap(true, Ordering::AcqRel)
    }
}

pub(super) struct QuestionToast {
    pub(super) toast: ToastNotification,
    gate: Arc<ActivationGate>,
}

impl QuestionToast {
    pub(super) fn new(
        card: &Card,
        show_body: bool,
        until: Instant,
        activate: impl Fn(QuestionAction) + Send + 'static,
        failed: impl Fn() + Send + 'static,
    ) -> WinResult<Self> {
        let (xml, inline) = presentation(card, show_body, Locale::current())?;
        let active = Self {
            toast: ToastNotification::CreateToastNotification(&xml)?,
            gate: Arc::default(),
        };
        active.toast.SetGroup(GROUP)?;
        active.toast.SetTag(&card.id.as_str().into())?;
        active.toast.SetExpirationTime(&expiration(until)?)?;
        let gate = active.gate.clone();
        let id = card.id.clone();
        let choices = card.options.len();
        active.toast.Activated(&Activation::new(move |_, args| {
            if let Some(action) = args
                .as_ref()
                .and_then(|args| activated(args, &id, inline, choices))
                .and_then(|action| gate.accept(action))
            {
                activate(action);
            }
            Ok(())
        }))?;
        let gate = active.gate.clone();
        active.toast.Failed(&TypedEventHandler::new(move |_, _| {
            if gate.revoke() {
                failed();
            }
            Ok(())
        }))?;
        Ok(active)
    }

    pub(super) fn revoke(&self) {
        self.gate.revoke();
    }
}

impl Drop for QuestionToast {
    fn drop(&mut self) {
        self.revoke();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notify::{Notifications, history, test_data};
    use std::time::Duration;

    static STRINGS: test_data::Strings = test_data::Strings::new(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/unit-notify-question.json"
    )));
    const ID: &str = "1234567890abcdef1234567890abcdef";
    const OTHER_ID: &str = "aabbccdd00112233aabbccdd00112233";

    fn activation(
        target: &str,
        action: &str,
        input: impl FnOnce(&str) -> Option<String>,
    ) -> Option<QuestionAction> {
        decode(&argument(target, action).to_string(), ID, true, 2, input)
    }

    #[test]
    fn only_the_explicit_action_chooses_its_input() {
        let reply = STRINGS.get("reply_ja");
        let inputs = |name: &str| match name {
            "choice" => Some("1".into()),
            "text" => Some(reply.into()),
            _ => None,
        };
        assert_eq!(activation(ID, OPEN, inputs), Some(QuestionAction::Open));
        assert_eq!(
            activation(ID, CHOICE, inputs),
            Some(QuestionAction::Choice(1))
        );
        assert_eq!(
            activation(ID, TEXT, inputs),
            Some(QuestionAction::Text(reply.into()))
        );
    }

    #[test]
    fn absent_or_invalid_input_opens_the_question() {
        assert_eq!(activation(ID, CHOICE, |_| None), Some(QuestionAction::Open));
        assert_eq!(activation(ID, TEXT, |_| None), Some(QuestionAction::Open));
        for choice in ["", "00", "+1", "2", " 1", "1:open"] {
            assert_eq!(
                activation(ID, CHOICE, |_| Some(choice.into())),
                Some(QuestionAction::Open)
            );
        }
        for text in [
            String::new(),
            STRINGS.get("blank").into(),
            STRINGS.get("multiline_reply").into(),
            STRINGS.get("control_reply").into(),
            STRINGS.get("reply_ja").repeat(MAX_REPLY_CHARS),
        ] {
            assert_eq!(
                activation(ID, TEXT, |_| Some(text)),
                Some(QuestionAction::Open)
            );
        }
    }

    #[test]
    fn windows_values_accept_only_well_formed_strings() {
        let inputs = ValueSet::new().unwrap();
        assert_eq!(input_text(&inputs, TEXT), None);
        inputs
            .Insert(h!("choice"), &PropertyValue::CreateUInt32(0).unwrap())
            .unwrap();
        assert_eq!(input_text(&inputs, CHOICE), None);

        let invalid_utf16 = HSTRING::from_wide(&[0xd800]);
        inputs
            .Insert(
                h!("text"),
                &PropertyValue::CreateString(&invalid_utf16).unwrap(),
            )
            .unwrap();
        assert_eq!(input_text(&inputs, TEXT), None);

        let reply = STRINGS.get("reply_ja");
        inputs
            .Insert(
                h!("text"),
                &PropertyValue::CreateString(&reply.into()).unwrap(),
            )
            .unwrap();
        assert_eq!(input_text(&inputs, TEXT).as_deref(), Some(reply));
    }

    #[test]
    fn wrong_metadata_and_actions_are_ignored() {
        assert!(valid_id(ID));
        assert!(!valid_id(&ID.to_uppercase()));
        assert!(!valid_id(&ID[..31]));
        assert!(!valid_id(&format!("{ID}0")));
        for (id, action) in [
            (OTHER_ID, TEXT),
            (ID, "TEXT"),
            (ID, "open:text"),
            (ID, "dismiss"),
            (ID, ""),
        ] {
            assert_eq!(activation(id, action, |_| unreachable!()), None);
        }
        for (action, inline, choices) in [(CHOICE, true, 0), (CHOICE, false, 2), (TEXT, false, 0)] {
            assert_eq!(
                decode(
                    &argument(ID, action).to_string(),
                    ID,
                    inline,
                    choices,
                    |_| unreachable!()
                ),
                None
            );
        }
    }

    #[test]
    fn a_native_answer_consumes_the_binding_and_removal_revokes_it() {
        let gate = ActivationGate::default();
        assert_eq!(
            gate.accept(QuestionAction::Open),
            Some(QuestionAction::Open)
        );
        assert_eq!(
            gate.accept(QuestionAction::Choice(0)),
            Some(QuestionAction::Choice(0))
        );
        assert_eq!(gate.accept(QuestionAction::Choice(1)), None);
        assert_eq!(gate.accept(QuestionAction::Open), None);

        let gate = ActivationGate::default();
        gate.revoke();
        assert_eq!(gate.accept(QuestionAction::Open), None);
        assert_eq!(
            gate.accept(QuestionAction::Text(STRINGS.get("reply_ja").into())),
            None
        );
    }

    fn elements(xml: &XmlDocument, name: &HSTRING) -> Vec<XmlElement> {
        let list = xml.GetElementsByTagName(name).unwrap();
        (0..list.Length().unwrap())
            .map(|i| list.Item(i).unwrap().cast().unwrap())
            .collect()
    }

    #[test]
    fn native_xml_escapes_text_and_uses_localized_action_labels() {
        let title = STRINGS.get("title");
        let question = STRINGS.get("question");
        let labels = [
            STRINGS.get("choice").into(),
            STRINGS.get("other_choice").into(),
        ];
        assert!(can_reply(title, question, &labels));

        for (locale, prefix) in [(Locale::Ja, "ja"), (Locale::En, "en")] {
            let xml = question_content(ID, title, Some(question), &labels, true, locale).unwrap();
            assert_eq!(
                xml.DocumentElement()
                    .unwrap()
                    .GetAttribute(h!("launch"))
                    .unwrap()
                    .to_string(),
                format!("{ID}:open")
            );
            let text: Vec<_> = elements(&xml, h!("text"))
                .iter()
                .map(|element| element.InnerText().unwrap().to_string())
                .collect();
            assert_eq!(text, [title, question]);

            let inputs = elements(&xml, h!("input"));
            assert_eq!(inputs.len(), 2);
            assert_eq!(
                inputs[0]
                    .GetAttribute(h!("defaultInput"))
                    .unwrap()
                    .to_string(),
                ""
            );
            for (index, input) in inputs.iter().enumerate() {
                let (attribute, name, expected) = if index == 0 {
                    (h!("title"), CHOICE, "choose")
                } else {
                    (h!("placeHolderContent"), TEXT, "type")
                };
                assert_eq!(input.GetAttribute(h!("id")).unwrap().to_string(), name);
                assert_eq!(
                    input.GetAttribute(attribute).unwrap().to_string(),
                    STRINGS.get(&format!("{prefix}_{expected}"))
                );
            }
            let selections = elements(&xml, h!("selection"));
            assert_eq!(selections.len(), 2);
            for (i, item) in selections.iter().enumerate() {
                assert_eq!(
                    item.GetAttribute(h!("content")).unwrap().to_string(),
                    labels[i]
                );
                assert_eq!(
                    item.GetAttribute(h!("id")).unwrap().to_string(),
                    i.to_string()
                );
            }

            let actions = elements(&xml, h!("action"));
            assert_eq!(actions.len(), 3);
            for (element, (action, suffix)) in
                actions
                    .iter()
                    .zip([(CHOICE, "send_choice"), (TEXT, "send_text"), (OPEN, "open")])
            {
                assert_eq!(
                    element.GetAttribute(h!("arguments")).unwrap().to_string(),
                    format!("{ID}:{action}")
                );
                assert_eq!(
                    element.GetAttribute(h!("content")).unwrap().to_string(),
                    STRINGS.get(&format!("{prefix}_{suffix}"))
                );
            }
            assert!(elements(&xml, h!("injected")).is_empty());
        }
    }

    fn short_card(prefix: &str) -> Card {
        Card {
            id: ID.into(),
            tab: 144,
            generation: 3,
            agent: "codex",
            conversation: "c".into(),
            question: STRINGS.get(&format!("{prefix}_short_question")).into(),
            options: serde_json::from_value(serde_json::json!([
                {
                    "label": STRINGS.get(&format!("{prefix}_short_choice")),
                    "description": STRINGS.get(&format!("{prefix}_choice_description")),
                },
                {
                    "label": STRINGS.get(&format!("{prefix}_second_choice")),
                    "description": "",
                }
            ]))
            .unwrap(),
            remaining_ms: 120_000,
            state: "waiting",
        }
    }

    #[test]
    fn production_question_title_allows_native_answers_in_both_languages() {
        for (locale, prefix) in [(Locale::En, "en"), (Locale::Ja, "ja")] {
            let card = short_card(prefix);
            let (xml, inline) = presentation(&card, true, locale).unwrap();
            assert!(inline);
            assert_eq!(elements(&xml, h!("input")).len(), 2);
            assert_eq!(
                elements(&xml, h!("selection"))[0]
                    .GetAttribute(h!("content"))
                    .unwrap()
                    .to_string(),
                STRINGS.get(&format!("{prefix}_choice_with_description"))
            );
            let lines: Vec<_> = elements(&xml, h!("text"))
                .iter()
                .map(|element| element.InnerText().unwrap().to_string())
                .collect();
            assert_eq!(
                lines,
                [STRINGS.get(&format!("{prefix}_tab_title")), &card.question]
            );
            assert!(can_reply(
                &text::toast_live_question(locale, u32::MAX),
                &card.question,
                &[]
            ));
        }
    }

    #[test]
    fn windows_question_history_withdrawal_keeps_tab_notifications() {
        use history::{STRINGS as HISTORY, wait_for};

        let folder = tempfile::tempdir_in("target").unwrap();
        let mut app = Notifications::new(
            &folder.path().canonicalize().unwrap(),
            true,
            "app.adhi.questiontest",
        );
        let card = short_card("ja");
        let tab_lines = [
            HISTORY.get("xml_title").into(),
            HISTORY.get("done_title").into(),
        ];
        let live_lines = [
            text::toast_live_question(Locale::current(), card.tab),
            card.question.clone(),
        ];
        let hidden_lines = [live_lines[0].clone()];
        let until = Instant::now() + Duration::from_millis(card.remaining_ms);

        app.show(144, &tab_lines, None, |_| {}, || {}, || true)
            .unwrap();
        wait_for(app.id(), &[("tabs", "144", &tab_lines)]);
        let before_exit = std::cell::Cell::new(true);
        assert!(
            !app.show_question(
                &card,
                true,
                until,
                |_| {},
                || {},
                || before_exit.replace(false)
            )
            .unwrap()
        );
        assert!(app.questions.is_empty());
        wait_for(app.id(), &[("tabs", "144", &tab_lines)]);
        app.show_question(&card, true, until, |_| {}, || {}, || true)
            .unwrap();
        wait_for(
            app.id(),
            &[("tabs", "144", &tab_lines), ("questions", ID, &live_lines)],
        );
        assert!(app.questions[ID].toast.SuppressPopup().unwrap());
        assert!(
            app.show_question(&card, true, until, |_| {}, || {}, || true)
                .is_err()
        );
        app.remove_questions();
        wait_for(app.id(), &[("tabs", "144", &tab_lines)]);

        app.show_question(&card, false, until, |_| {}, || {}, || true)
            .unwrap();
        wait_for(
            app.id(),
            &[
                ("tabs", "144", &tab_lines),
                ("questions", ID, &hidden_lines),
            ],
        );
        assert!(app.questions[ID].toast.SuppressPopup().unwrap());
        app.remove(144, crate::notify::ToastGroup::Tabs).unwrap();
        wait_for(app.id(), &[("questions", ID, &hidden_lines)]);
        app.remove_question(ID).unwrap();
        wait_for(app.id(), &[]);
    }

    #[test]
    fn hidden_questions_expose_only_the_tab_title_and_open_action() {
        for (locale, prefix) in [(Locale::En, "en"), (Locale::Ja, "ja")] {
            let card = short_card(prefix);
            let (xml, inline) = presentation(&card, false, locale).unwrap();
            assert!(!inline);
            assert!(elements(&xml, h!("input")).is_empty());
            assert!(elements(&xml, h!("selection")).is_empty());
            let lines = elements(&xml, h!("text"));
            assert_eq!(lines.len(), 1);
            assert_eq!(
                lines[0].InnerText().unwrap().to_string(),
                STRINGS.get(&format!("{prefix}_tab_title"))
            );
            let actions = elements(&xml, h!("action"));
            assert_eq!(actions.len(), 1);
            assert_eq!(
                actions[0]
                    .GetAttribute(h!("arguments"))
                    .unwrap()
                    .to_string(),
                format!("{ID}:open")
            );
        }
    }

    #[test]
    fn production_questions_keep_multiline_descriptions_in_the_app() {
        let mut card = short_card("ja");
        card.options[0].description = STRINGS.get("multiline_choice").into();
        let (xml, inline) = presentation(&card, true, Locale::Ja).unwrap();
        assert!(!inline);
        assert!(elements(&xml, h!("input")).is_empty());
    }

    #[test]
    fn questions_that_need_more_space_have_only_an_open_action() {
        let title = STRINGS.get("title");
        let question = STRINGS.get("question");
        let label = STRINGS.get("choice");
        assert!(can_reply(title, question, &[]));
        assert!(!can_reply(title, &question.repeat(5), &[]));
        assert!(!can_reply(title, question, &[label.repeat(3)]));
        assert!(!can_reply(title, question, &[label.into(), label.into()]));
        assert!(!can_reply(
            title,
            question,
            &[STRINGS.get("multiline_choice").into()]
        ));
        assert!(!can_reply(
            title,
            question,
            &[STRINGS.get("bidi_choice").into()]
        ));
        let choices: Vec<_> = (0..=MAX_CHOICES)
            .map(|index| format!("{label}{index}"))
            .collect();
        assert!(!can_reply(title, question, &choices));

        let question = question.repeat(10);
        let xml =
            question_content(ID, title, Some(&question), &choices, false, Locale::Ja).unwrap();
        assert!(elements(&xml, h!("input")).is_empty());
        let actions = elements(&xml, h!("action"));
        assert_eq!(actions.len(), 1);
        assert_eq!(
            actions[0]
                .GetAttribute(h!("arguments"))
                .unwrap()
                .to_string(),
            format!("{ID}:open")
        );
    }
}
