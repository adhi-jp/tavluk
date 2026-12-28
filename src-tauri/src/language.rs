use crate::files;
use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};
use windows::Win32::Globalization::GetUserDefaultUILanguage;

pub(crate) mod text;
pub(crate) use text::Text;
pub use text::{AgentText, NotifyText};

/// Fixed wording shared by the application and the agent bridge.
pub mod fixed {
    include!(concat!(env!("OUT_DIR"), "/fixed_catalog.rs"));
}

pub const ENV: &str = "TAVLUK_LANGUAGE";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Locale {
    Ja,
    En,
}

// Keep the historical language for library callers that do not start a desktop.
static JAPANESE: AtomicBool = AtomicBool::new(true);

impl Locale {
    fn from_language_id(id: u16) -> Self {
        // LANGID uses its low ten bits for the primary language.
        if id & 0x03ff == 0x11 {
            Self::Ja
        } else {
            Self::En
        }
    }

    pub fn system() -> Self {
        // This API reads the user's Windows UI language and takes no arguments.
        Self::from_language_id(unsafe { GetUserDefaultUILanguage() })
    }

    pub fn from_tab() -> Self {
        std::env::var(ENV)
            .ok()
            .as_deref()
            .and_then(Self::from_code)
            .unwrap_or_else(Self::system)
    }

    pub fn from_code(code: &str) -> Option<Self> {
        match code {
            "ja" => Some(Self::Ja),
            "en" => Some(Self::En),
            _ => None,
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::Ja => "ja",
            Self::En => "en",
        }
    }

    pub(crate) fn current() -> Self {
        if JAPANESE.load(Ordering::Relaxed) {
            Self::Ja
        } else {
            Self::En
        }
    }

    pub(crate) fn apply(self) {
        JAPANESE.store(self == Self::Ja, Ordering::Relaxed);
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LocalizedText {
    en: String,
    ja: String,
}

impl LocalizedText {
    pub(crate) fn new(render: impl Fn(Locale) -> String) -> Self {
        Self {
            en: render(Locale::En),
            ja: render(Locale::Ja),
        }
    }

    pub fn in_locale(&self, locale: Locale) -> &str {
        match locale {
            Locale::En => &self.en,
            Locale::Ja => &self.ja,
        }
    }
}

impl From<Text> for LocalizedText {
    fn from(text: Text) -> Self {
        Self::new(|locale| text.in_locale(locale).into())
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Preference {
    System,
    Ja,
    En,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Language {
    pub preference: Preference,
    pub locale: Locale,
}

impl Language {
    fn resolve(preference: Preference, system: Locale) -> Self {
        let locale = match preference {
            Preference::System => system,
            Preference::Ja => Locale::Ja,
            Preference::En => Locale::En,
        };
        Self { preference, locale }
    }
}

pub(crate) struct Store {
    path: PathBuf,
    pub(crate) current: Language,
    pub(crate) warning: Option<LocalizedText>,
}

impl Store {
    pub(crate) fn load(dir: &Path, system: Locale) -> Self {
        let path = dir.join("language.json");
        let (preference, warning) = match read(&path) {
            Ok(preference) => (preference, None),
            Err(e) => (
                Preference::System,
                Some(files::preserve(&path, |_| &e).unwrap_or_else(|warning| warning)),
            ),
        };
        Self {
            path,
            current: Language::resolve(preference, system),
            warning,
        }
    }

    pub(crate) fn save(
        &mut self,
        preference: Preference,
        system: Locale,
    ) -> Result<Language, LocalizedText> {
        if let Err(e) = read(&self.path) {
            // A temporarily locked or unreadable file must never be overwritten.
            files::preserve(&self.path, |_| &e)?;
        }
        let result = fs::create_dir_all(self.path.parent().unwrap()).and_then(|()| {
            let data = serde_json::to_vec(&preference).map_err(io::Error::other)?;
            files::replace(&self.path, &data)
        });
        result.map_err(|e| LocalizedText::new(|locale| text::language_save(locale, &e)))?;
        self.current = Language::resolve(preference, system);
        Ok(self.current)
    }
}

fn read(path: &Path) -> io::Result<Preference> {
    match fs::read_to_string(path) {
        Ok(text) => serde_json::from_str(&text).map_err(|_| io::ErrorKind::InvalidData.into()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Preference::System),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::os::windows::fs::OpenOptionsExt;
    use windows::Win32::Storage::FileSystem::FILE_SHARE_READ;

    const RENDERING: &str = include_str!("../tests/fixtures/language/rendering.json");

    fn rendering_fixture() -> serde_json::Value {
        serde_json::from_str(RENDERING).unwrap()
    }

    #[test]
    fn unnamed_update_holder_has_a_localized_process_id() {
        let sample = rendering_fixture();
        for locale in [Locale::En, Locale::Ja] {
            assert_eq!(
                text::update_process_id(locale, 8421),
                sample[locale.code()]["update_process_id"].as_str().unwrap()
            );
        }
    }

    #[test]
    fn message_guidance_preserves_the_tab_name_in_both_locales() {
        let sample = rendering_fixture();
        let tab = sample["tab"].as_str().unwrap();
        let tab_with_braces = sample["tab_with_braces"].as_str().unwrap();
        for locale in [Locale::En, Locale::Ja] {
            let expected = &sample[locale.code()];
            assert_eq!(
                text::read_messages(locale, tab),
                expected["read_messages"].as_str().unwrap()
            );
            assert_eq!(
                text::read_messages(locale, tab_with_braces),
                expected["read_messages_with_braces"].as_str().unwrap()
            );
            assert_eq!(
                text::undelivered(locale, tab),
                expected["undelivered"].as_str().unwrap()
            );
            assert!(
                Text::SendLimit
                    .in_locale(locale)
                    .contains(expected["send_limit_fragment"].as_str().unwrap())
            );
        }
    }

    #[test]
    fn file_diagnostics_preserve_each_interpolated_value() {
        let sample = rendering_fixture();
        let path = sample["file_path"].as_str().unwrap();
        let backup = sample["backup_path"].as_str().unwrap();
        let error = sample["file_error"].as_str().unwrap();
        for locale in [Locale::En, Locale::Ja] {
            assert_eq!(
                text::file_preserved(locale, path, backup, error),
                sample[locale.code()]["file_preserved"].as_str().unwrap()
            );
        }
    }

    #[test]
    fn windows_primary_ui_language_selects_japanese_or_english() {
        assert_eq!(Locale::from_language_id(0x0411), Locale::Ja);
        assert_eq!(Locale::from_language_id(0x0811), Locale::Ja);
        assert_eq!(Locale::from_language_id(0x0409), Locale::En);
        assert_eq!(Locale::from_language_id(0x0407), Locale::En);
        assert_eq!(Locale::from_language_id(0), Locale::En);
    }

    #[test]
    fn missing_preferences_follow_windows_without_creating_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::load(dir.path(), Locale::Ja);
        assert_eq!(
            store.current,
            Language::resolve(Preference::System, Locale::Ja)
        );
        assert!(store.warning.is_none());
        assert!(!store.path.exists());
    }

    #[test]
    fn field_values_and_override_round_trip_independently_of_windows_language() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::load(dir.path(), Locale::Ja);
        for (preference, locale, system, expected) in [
            (
                Preference::En,
                Locale::En,
                Locale::Ja,
                json!({"preference":"en","locale":"en"}),
            ),
            (
                Preference::Ja,
                Locale::Ja,
                Locale::En,
                json!({"preference":"ja","locale":"ja"}),
            ),
            (
                Preference::System,
                Locale::En,
                Locale::En,
                json!({"preference":"system","locale":"en"}),
            ),
        ] {
            let saved = store.save(preference, system).unwrap();
            assert_eq!(saved.locale, locale);
            assert_eq!(serde_json::to_value(saved).unwrap(), expected);
            assert_eq!(Store::load(dir.path(), system).current, saved);
        }
        assert_eq!(
            Store::load(dir.path(), Locale::Ja).current.locale,
            Locale::Ja
        );
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn invalid_and_unreadable_preferences_are_backed_up_before_the_next_save() {
        let sample = rendering_fixture();
        let backup_fragment = sample["en"]["backup_fragment"].as_str().unwrap();
        for invalid in [br#""de""#.as_slice(), b"ja", b"{}", &[0xff, 0xfe]] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("language.json");
            fs::write(&path, invalid).unwrap();
            let mut store = Store::load(dir.path(), Locale::En);
            assert_eq!(
                store.current,
                Language::resolve(Preference::System, Locale::En)
            );
            assert!(
                store
                    .warning
                    .as_ref()
                    .is_some_and(|warning| warning.in_locale(Locale::En).contains(backup_fragment))
            );
            assert!(!path.exists());
            let backup = fs::read_dir(dir.path())
                .unwrap()
                .next()
                .unwrap()
                .unwrap()
                .path();
            assert_eq!(backup.extension().unwrap(), "broken");

            store.save(Preference::Ja, Locale::En).unwrap();
            assert_eq!(fs::read(backup).unwrap(), invalid);
            assert_eq!(
                Store::load(dir.path(), Locale::En).current.locale,
                Locale::Ja
            );
        }
    }

    #[test]
    fn a_failed_replacement_keeps_the_active_preference_and_can_be_retried() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::load(dir.path(), Locale::Ja);
        let before = store.save(Preference::En, Locale::Ja).unwrap();
        let lock = fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ.0)
            .open(&store.path)
            .unwrap();

        let error = store.save(Preference::Ja, Locale::Ja).unwrap_err();
        for locale in [Locale::En, Locale::Ja] {
            let sample = text::language_save(locale, "{error}");
            let (prefix, suffix) = sample.split_once("{error}").unwrap();
            assert!(error.in_locale(locale).starts_with(prefix));
            assert!(error.in_locale(locale).ends_with(suffix));
        }
        assert_eq!(store.current, before);
        assert_eq!(Store::load(dir.path(), Locale::Ja).current, before);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
        drop(lock);

        let after = store.save(Preference::Ja, Locale::En).unwrap();
        assert_eq!(after.locale, Locale::Ja);
        assert_eq!(Store::load(dir.path(), Locale::En).current, after);
    }
}
