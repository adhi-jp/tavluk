use crate::language::Text;
use std::{
    collections::HashMap,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};
use tauri_winrt_notification::{HSTRING, ToastNotification};
use windows::{
    Data::Xml::Dom::XmlDocument,
    Foundation::TypedEventHandler,
    UI::Notifications::{NotificationSetting, ToastNotificationManager as Manager},
    Win32::System::Registry::*,
    core::{IInspectable, Result as WinResult, h},
};

const CLASSES: &str = r"Software\Classes\AppUserModelId";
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
    Ok(xml)
}

#[test]
fn each_line_is_a_separate_literal_text_element() {
    let lines = ["猫 <&>".into(), "題".into(), "本文".into()];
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

pub struct Notifications {
    id: String,
    temporary: bool,
    active: HashMap<u32, ToastNotification>,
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
            error: result.err(),
        }
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn remove(&mut self, tab: u32) -> WinResult<()> {
        if let Some(toast) = self.active.get(&tab) {
            if let Ok(notifier) = Manager::CreateToastNotifierWithId(&self.id.as_str().into()) {
                let _ = notifier.Hide(toast);
            }
            Manager::History()?.RemoveGroupedTagWithId(
                &tab.to_string().into(),
                h!("tabs"),
                &self.id.as_str().into(),
            )?;
            self.active.remove(&tab);
        }
        Ok(())
    }

    pub fn show(
        &mut self,
        tab: u32,
        lines: &[String],
        activate: impl Fn(u32) + Send + 'static,
        failed: impl Fn() + Send + 'static,
    ) -> Result<(), String> {
        if !(1..=3).contains(&lines.len()) {
            return Err(Text::ToastLineCount.get().into());
        }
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
        let handler = Activation::new(move |_, _| {
            activate(tab);
            Ok(())
        });
        let result: WinResult<_> = (|| {
            // The high-level builder only tags progress bars. Use its WinRT type
            // directly to replace a plain text toast and retain its event handler.
            let toast = ToastNotification::CreateToastNotification(&content(lines)?)?;
            toast.SetGroup(h!("tabs"))?;
            toast.SetTag(&tab.to_string().into())?;
            toast.Activated(&handler)?;
            toast.Failed(&TypedEventHandler::new(move |_, _| {
                failed();
                Ok(())
            }))?;
            notifier.Show(&toast)?;
            self.active.insert(tab, toast);
            Ok(())
        })();
        result.map_err(|e| e.to_string())
    }

    pub fn clear(&mut self) {
        self.error = Some(Text::ShuttingDown.get().into());
        if let Ok(history) = Manager::History() {
            let _ = history.ClearWithId(&self.id.as_str().into());
        }
        self.active.clear();
        if self.temporary {
            for root in [
                CLASSES,
                r"Software\Microsoft\Windows\CurrentVersion\Notifications\Settings",
            ] {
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
