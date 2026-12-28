use super::Locale;
use std::fmt::Display;

include!(concat!(env!("OUT_DIR"), "/language_catalog.rs"));

impl Text {
    pub(crate) fn get(self) -> &'static str {
        self.in_locale(Locale::current())
    }
}
