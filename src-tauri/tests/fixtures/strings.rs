use std::{collections::BTreeMap, sync::OnceLock};

pub(super) struct Strings {
    source: &'static str,
    values: OnceLock<BTreeMap<String, String>>,
}

impl Strings {
    pub(super) const fn new(source: &'static str) -> Self {
        Self {
            source,
            values: OnceLock::new(),
        }
    }

    pub(super) fn get(&'static self, key: &str) -> &'static str {
        let values = self.values.get_or_init(|| {
            serde_json::from_str(self.source).expect(include_str!("strings/valid_fixture.txt"))
        });
        values
            .get(key)
            .unwrap_or_else(|| panic!(include_str!("strings/missing_fixture.txt"), key = key))
    }
}
