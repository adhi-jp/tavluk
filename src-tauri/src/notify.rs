use crate::{language::Text, messages::Card, status::State};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    path::Path,
    time::{Instant, SystemTime, UNIX_EPOCH},
};
use tauri_winrt_notification::{HSTRING, ToastNotification};
use windows::{
    Data::Xml::Dom::XmlDocument,
    Foundation::TypedEventHandler,
    UI::Notifications::{NotificationSetting, ToastNotificationManager as Manager, ToastNotifier},
    Win32::System::Registry::*,
    core::{IInspectable, Result as WinResult, h},
};

mod question;

pub use question::QuestionAction;

const CLASSES: &str = r"Software\Classes\AppUserModelId";
// The places where Windows keeps a notification id.
const REGISTERED: [&str; 3] = [
    CLASSES,
    r"Software\Microsoft\Windows\CurrentVersion\Notifications\Settings",
    r"Software\Microsoft\Windows\CurrentVersion\PushNotifications\Backup",
];
type Activation = TypedEventHandler<ToastNotification, IInspectable>;

fn content(lines: &[String]) -> WinResult<XmlDocument> {
    let xml = XmlDocument::new()?;
    xml.LoadXml(h!(
        "<toast><visual><binding template=\"ToastGeneric\"/></visual></toast>"
    ))?;
    let binding = xml.GetElementsByTagName(h!("binding"))?.Item(0)?;
    for line in lines {
        let text = xml.CreateElement(h!("text"))?;
        text.SetInnerText(&line.as_str().into())?;
        binding.AppendChild(&text)?;
    }
    #[cfg(test)]
    {
        let audio = xml.CreateElement(h!("audio"))?;
        audio.SetAttribute(h!("silent"), h!("true"))?;
        xml.DocumentElement()?.AppendChild(&audio)?;
    }
    Ok(xml)
}

#[cfg(test)]
mod test_data {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/strings.rs"
    ));
}

#[cfg(test)]
mod history {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/notify_history.rs"
    ));
}

#[cfg(test)]
static STRINGS: test_data::Strings = test_data::Strings::new(include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/unit-notify.json"
)));

#[test]
fn each_line_is_a_separate_literal_text_element() {
    let lines = [
        STRINGS.get("xml_title").into(),
        STRINGS.get("subject").into(),
        STRINGS.get("message").into(),
    ];
    for count in 1..=3 {
        let xml = content(&lines[..count]).unwrap();
        let elements = xml.GetElementsByTagName(h!("text")).unwrap();
        assert_eq!(elements.Length().unwrap() as usize, count);
        for (i, line) in lines[..count].iter().enumerate() {
            let text = elements.Item(i as u32).unwrap().InnerText().unwrap();
            assert_eq!(text.to_string(), *line);
        }
    }
}

#[test]
fn windows_toast_history_replacement_removal_and_cleanup() {
    use ToastGroup::{Tabs, Waits};
    use history::{STRINGS as HISTORY, wait_for};

    let tmp = tempfile::tempdir_in("target").unwrap();
    let mut app = Notifications::new(
        &tmp.path().canonicalize().unwrap(),
        true,
        "app.adhi.toasttest",
    );
    assert!(app.id().starts_with("app.adhi.toasttest.test."));
    let question: [String; 3] = [
        HISTORY.get("xml_title").into(),
        HISTORY.get("question_title").into(),
        HISTORY.get("xml_question").into(),
    ];
    let done = [
        HISTORY.get("xml_title").into(),
        HISTORY.get("done_title").into(),
    ];

    let message = ToastOwner {
        generation: 4,
        entry: 6,
        status: None,
    };
    let completion = ToastOwner {
        generation: 4,
        entry: 7,
        status: Some(State::Done),
    };
    app.show(5, &question, Some(message), |_| {}, || {}, || true)
        .unwrap();
    wait_for(app.id(), &[("tabs", "5", &question)]);
    assert!(app.active[&(5, Tabs)].toast.SuppressPopup().unwrap());
    assert_eq!(app.owners()[0].owner, message);
    assert!(
        app.show(5, &[], Some(completion), |_| {}, || {}, || true)
            .is_err()
    );
    assert_eq!(app.owners()[0].owner, message);
    let before_exit = std::cell::Cell::new(true);
    assert!(
        !app.show(
            5,
            &done,
            Some(completion),
            |_| {},
            || {},
            || before_exit.replace(false)
        )
        .unwrap()
    );
    wait_for(app.id(), &[("tabs", "5", &question)]);
    assert_eq!(app.owners()[0].owner, message);

    let wait_lines = [question[0].clone(), STRINGS.get("subject").into()];
    let wait = ToastOwner {
        generation: 4,
        entry: 8,
        status: Some(State::Blocked),
    };
    app.show(5, &wait_lines, Some(wait), |_| {}, || {}, || true)
        .unwrap();
    wait_for(
        app.id(),
        &[("tabs", "5", &question), ("waits", "5", &wait_lines)],
    );
    assert!(app.active[&(5, Waits)].toast.SuppressPopup().unwrap());
    let owners = app.owners();
    assert_eq!(owners.len(), 2);
    for expected in [message, wait] {
        assert!(owners.iter().any(|o| o.id == 5 && o.owner == expected));
    }
    app.remove(5, Waits).unwrap();
    wait_for(app.id(), &[("tabs", "5", &question)]);
    assert_eq!(app.owners()[0].owner, message);

    app.show(5, &done, Some(completion), |_| {}, || {}, || true)
        .unwrap();
    wait_for(app.id(), &[("tabs", "5", &done)]);
    assert!(app.active[&(5, Tabs)].toast.SuppressPopup().unwrap());
    assert_eq!(app.owners()[0].owner, completion);
    app.remove(5, Tabs).unwrap();
    wait_for(app.id(), &[]);

    let error = ToastOwner {
        status: Some(State::Error),
        ..wait
    };
    app.show(5, &wait_lines, Some(error), |_| {}, || {}, || true)
        .unwrap();
    app.show(5, &question, Some(message), |_| {}, || {}, || true)
        .unwrap();
    wait_for(
        app.id(),
        &[("waits", "5", &wait_lines), ("tabs", "5", &question)],
    );
    app.remove(5, Tabs).unwrap();
    wait_for(app.id(), &[("waits", "5", &wait_lines)]);
    assert_eq!(app.owners()[0].owner, error);
    app.remove(5, Waits).unwrap();
    wait_for(app.id(), &[]);
    app.show(0, &question[..2], None, |_| {}, || {}, || true)
        .unwrap();
    wait_for(app.id(), &[("tabs", "0", &question[..2])]);
    assert!(app.active[&(0, Tabs)].toast.SuppressPopup().unwrap());
    assert!(app.owners().is_empty());
    app.clear();
    wait_for(app.id(), &[]);
    for root in REGISTERED {
        let key = HSTRING::from(format!(r"{root}\{}", app.id()));
        let mut found = HKEY::default();
        let opened = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, &key, None, KEY_READ, &mut found) };
        assert_eq!(
            opened,
            windows::Win32::Foundation::ERROR_FILE_NOT_FOUND,
            "{root}"
        );
    }
}

fn register(id: &str, icon: &Path) -> WinResult<()> {
    let mut key = HKEY::default();
    let name = HSTRING::from(format!(r"{CLASSES}\{id}"));
    // The returned per-user key is closed even when one of its values fails.
    unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            &name,
            None,
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_QUERY_VALUE | KEY_SET_VALUE,
            None,
            &mut key,
            None,
        )
        .ok()?;
        let result = (|| {
            for (field, value) in [
                (h!("DisplayName"), HSTRING::from("Tavluk")),
                (h!("IconUri"), HSTRING::from(icon.as_os_str())),
            ] {
                if RegGetValueW(key, None, field, RRF_RT_REG_SZ, None, None, None).is_ok() {
                    continue;
                }
                let bytes: Vec<u8> = value
                    .iter()
                    .copied()
                    .chain([0])
                    .flat_map(u16::to_le_bytes)
                    .collect();
                RegSetValueExW(key, field, None, REG_SZ, Some(&bytes)).ok()?;
            }
            Ok(())
        })();
        let _ = RegCloseKey(key);
        result
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct ToastOwner {
    pub generation: u32,
    pub entry: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<State>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ToastGroup {
    Tabs,
    Waits,
}

impl ToastGroup {
    fn name(self) -> &'static HSTRING {
        match self {
            Self::Tabs => h!("tabs"),
            Self::Waits => h!("waits"),
        }
    }
}

#[derive(Serialize)]
pub struct AttachedToastOwner {
    id: u32,
    #[serde(flatten)]
    owner: ToastOwner,
}

struct ActiveToast {
    toast: ToastNotification,
    owner: Option<ToastOwner>,
}

pub struct Notifications {
    id: String,
    temporary: bool,
    active: HashMap<(u32, ToastGroup), ActiveToast>,
    questions: HashMap<String, question::QuestionToast>,
    error: Option<String>,
}

impl Notifications {
    pub fn new(dir: &Path, temporary: bool, app: &str) -> Self {
        let id = if temporary {
            let nonce = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos();
            format!("{app}.test.{}.{nonce}", std::process::id())
        } else {
            app.into()
        };
        let icon = dir.join("notification.png");
        let result = (|| {
            if !icon.exists() {
                crate::files::replace(&icon, include_bytes!("../icons/128x128.png"))
                    .map_err(|e| e.to_string())?;
            }
            register(&id, &icon).map_err(|e| e.to_string())
        })();
        Self {
            id,
            temporary,
            active: HashMap::new(),
            questions: HashMap::new(),
            error: result.err(),
        }
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn owners(&self) -> Vec<AttachedToastOwner> {
        self.active
            .iter()
            .filter_map(|(&(id, _), active)| {
                active.owner.map(|owner| AttachedToastOwner { id, owner })
            })
            .collect()
    }

    pub fn remove(&mut self, tab: u32, group: ToastGroup) -> WinResult<()> {
        if let Some(active) = self.active.get(&(tab, group)) {
            if let Ok(notifier) = Manager::CreateToastNotifierWithId(&self.id.as_str().into()) {
                let _ = notifier.Hide(&active.toast);
            }
            Manager::History()?.RemoveGroupedTagWithId(
                &tab.to_string().into(),
                group.name(),
                &self.id.as_str().into(),
            )?;
            self.active.remove(&(tab, group));
        }
        Ok(())
    }

    pub fn show(
        &mut self,
        tab: u32,
        lines: &[String],
        owner: Option<ToastOwner>,
        activate: impl Fn(u32) + Send + 'static,
        failed: impl Fn() + Send + 'static,
        may_publish: impl Fn() -> bool,
    ) -> Result<bool, String> {
        if !may_publish() {
            return Ok(false);
        }
        if !(1..=3).contains(&lines.len()) {
            return Err(Text::ToastLineCount.get().into());
        }
        let group = match owner.and_then(|owner| owner.status) {
            Some(State::Blocked | State::Error) => ToastGroup::Waits,
            _ => ToastGroup::Tabs,
        };
        let notifier = self.notifier()?;
        let handler = Activation::new(move |_, _| {
            activate(tab);
            Ok(())
        });
        let result: WinResult<_> = (|| {
            // The high-level builder only tags progress bars. Use its WinRT type
            // directly to replace a plain text toast and retain its event handler.
            let toast = ToastNotification::CreateToastNotification(&content(lines)?)?;
            toast.SetGroup(group.name())?;
            toast.SetTag(&tab.to_string().into())?;
            toast.Activated(&handler)?;
            toast.Failed(&TypedEventHandler::new(move |_, _| {
                failed();
                Ok(())
            }))?;
            #[cfg(test)]
            toast.SetSuppressPopup(true)?;
            if !may_publish() {
                return Ok(false);
            }
            notifier.Show(&toast)?;
            self.active
                .insert((tab, group), ActiveToast { toast, owner });
            Ok(true)
        })();
        result.map_err(|e| e.to_string())
    }

    pub(crate) fn show_question(
        &mut self,
        card: &Card,
        show_body: bool,
        until: Instant,
        activate: impl Fn(QuestionAction) + Send + 'static,
        failed: impl Fn() + Send + 'static,
        may_publish: impl Fn() -> bool,
    ) -> Result<bool, String> {
        if !may_publish() {
            return Ok(false);
        }
        if !question::valid_id(&card.id) || self.questions.contains_key(&card.id) {
            return Err(Text::ToastQuestionInvalid.get().into());
        }
        let notifier = self.notifier()?;
        let active = question::QuestionToast::new(card, show_body, until, activate, failed)
            .map_err(|e| e.to_string())?;
        #[cfg(test)]
        active
            .toast
            .SetSuppressPopup(true)
            .map_err(|e| e.to_string())?;
        if !may_publish() {
            return Ok(false);
        }
        notifier.Show(&active.toast).map_err(|e| e.to_string())?;
        self.questions.insert(card.id.clone(), active);
        Ok(true)
    }

    pub fn remove_question(&mut self, id: &str) -> WinResult<()> {
        if let Some(active) = self.questions.get(id) {
            active.revoke();
            if let Ok(notifier) = Manager::CreateToastNotifierWithId(&self.id.as_str().into()) {
                let _ = notifier.Hide(&active.toast);
            }
            Manager::History()?.RemoveGroupedTagWithId(
                &id.into(),
                question::GROUP,
                &self.id.as_str().into(),
            )?;
            self.questions.remove(id);
        }
        Ok(())
    }

    pub(crate) fn remove_questions(&mut self) {
        if self.questions.is_empty() {
            return;
        }
        for active in self.questions.values() {
            active.revoke();
        }
        let id = self.id.as_str().into();
        if let Ok(notifier) = Manager::CreateToastNotifierWithId(&id) {
            for active in self.questions.values() {
                let _ = notifier.Hide(&active.toast);
            }
        }
        if Manager::History()
            .and_then(|history| history.RemoveGroupWithId(question::GROUP, &id))
            .is_ok()
        {
            self.questions.clear();
        }
    }

    fn notifier(&self) -> Result<ToastNotifier, String> {
        if let Some(e) = &self.error {
            return Err(e.clone());
        }
        let notifier = Manager::CreateToastNotifierWithId(&self.id.as_str().into())
            .map_err(|e| e.to_string())?;
        // Windows reports no setting at all until the first toast of a new id was shown.
        if notifier
            .Setting()
            .is_ok_and(|setting| setting != NotificationSetting::Enabled)
        {
            return Err(Text::ToastDisabled.get().into());
        }
        Ok(notifier)
    }

    pub fn clear(&mut self) {
        self.error = Some(Text::ShuttingDown.get().into());
        self.questions.clear();
        if let Ok(history) = Manager::History() {
            let _ = history.ClearWithId(&self.id.as_str().into());
        }
        self.active.clear();
        if self.temporary {
            for root in REGISTERED {
                let key = HSTRING::from(format!(r"{root}\{}", self.id));
                // Test ids include both a process id and a run-specific timestamp.
                unsafe {
                    let _ = RegDeleteTreeW(HKEY_CURRENT_USER, &key);
                }
            }
        }
    }
}

impl Drop for Notifications {
    fn drop(&mut self) {
        if self.temporary {
            self.clear();
        }
    }
}
