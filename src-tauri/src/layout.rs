use crate::language::{Locale, LocalizedText, Text, text};
use crate::{files, shell::parse_shell};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Bounds {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    #[serde(default)]
    pub maximized: bool,
}

// Bad artwork must not cost the user the whole layout.
fn read_icon<'de, D: serde::Deserializer<'de>>(input: D) -> Result<Option<String>, D::Error> {
    Ok(match serde_json::Value::deserialize(input)? {
        serde_json::Value::String(icon) => Some(icon),
        _ => None,
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Tab {
    pub id: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    pub name: String,
    #[serde(
        default,
        deserialize_with = "read_icon",
        skip_serializing_if = "Option::is_none"
    )]
    pub icon: Option<String>,
    #[serde(default, rename = "autoName", skip_serializing_if = "Option::is_none")]
    pub auto_name: Option<bool>,
    pub shell: String,
    pub directory: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Group {
    pub id: u32,
    pub name: String,
    #[serde(
        default,
        deserialize_with = "read_icon",
        skip_serializing_if = "Option::is_none"
    )]
    pub icon: Option<String>,
    #[serde(default, rename = "autoName", skip_serializing_if = "Option::is_none")]
    pub auto_name: Option<bool>,
    pub collapsed: bool,
    pub tabs: Vec<Tab>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Layout {
    pub version: u32,
    pub groups: Vec<Group>,
    pub active: Option<u32>,
    pub sidebar_width: u32,
    #[serde(default = "preview_width")]
    pub preview_width: u32,
    pub window: Option<Bounds>,
}

fn preview_width() -> u32 {
    420
}

impl Layout {
    pub fn validate(&self) -> Result<(), String> {
        self.validate_text().map_err(|error| error.get().into())
    }

    fn validate_text(&self) -> Result<(), Text> {
        let mut tabs = HashSet::new();
        let mut groups = HashSet::new();
        if self.version != 1
            || self.groups.is_empty()
            || !(200..=600).contains(&self.sidebar_width)
            || !(220..=8192).contains(&self.preview_width)
            || self.window.is_some_and(|w| w.width == 0 || w.height == 0)
        {
            return Err(Text::InvalidLayout);
        }
        for g in &self.groups {
            if g.id == 0 || !groups.insert(g.id) || g.name.trim().is_empty() {
                return Err(Text::InvalidGroup);
            }
            for t in &g.tabs {
                if t.id == 0
                    || !tabs.insert(t.id)
                    || t.kind.as_deref().is_some_and(|kind| kind != "notices")
                    || t.name.trim().is_empty()
                    || parse_shell(&t.shell).is_none()
                    || t.directory.is_empty()
                    || t.directory.contains(char::is_control)
                    || t.command
                        .as_ref()
                        .is_some_and(|s| s.contains(['\0', '\r', '\n']))
                {
                    return Err(Text::InvalidTab);
                }
            }
        }
        if self
            .active
            .map_or(!tabs.is_empty(), |id| !tabs.contains(&id))
        {
            return Err(Text::InvalidSelection);
        }
        Ok(())
    }
}

pub struct Store {
    path: PathBuf,
    pub current: Option<Layout>,
    pub warning: Option<LocalizedText>,
    blocked: bool,
    dirty: bool,
}

impl Store {
    pub fn load(dir: &Path) -> Self {
        let path = dir.join("layout.json");
        let mut store = Self {
            path,
            current: None,
            warning: None,
            blocked: false,
            dirty: false,
        };
        let result = match fs::read(&store.path) {
            Err(e) if e.kind() == ErrorKind::NotFound => return store,
            Err(e) => Err(LocalizedText::new(|_| e.to_string())),
            Ok(data) => serde_json::from_slice::<Layout>(&data)
                .map_err(|e| LocalizedText::new(|_| e.to_string()))
                .and_then(|v| {
                    v.validate_text()?;
                    Ok(v)
                }),
        };
        match result {
            Ok(layout) => store.current = Some(layout),
            Err(e) => match files::preserve(&store.path, |locale| e.in_locale(locale)) {
                Ok(w) => store.warning = Some(w),
                Err(w) => {
                    store.warning = Some(w);
                    store.blocked = true;
                }
            },
        }
        store
    }

    pub fn update(&mut self, layout: Layout) -> Result<(), String> {
        self.update_text(layout).map_err(|error| error.get().into())
    }

    pub(crate) fn update_text(&mut self, mut layout: Layout) -> Result<(), Text> {
        layout.validate_text()?;
        layout.window = self
            .current
            .as_ref()
            .and_then(|v| v.window)
            .or(layout.window);
        self.current = Some(layout);
        self.dirty = true;
        Ok(())
    }

    pub fn flush(&mut self, bounds: Option<Bounds>) -> Result<(), String> {
        self.flush_localized(bounds)
            .map_err(|error| error.in_locale(Locale::current()).into())
    }

    pub(crate) fn flush_localized(&mut self, bounds: Option<Bounds>) -> Result<(), LocalizedText> {
        let Some(layout) = &mut self.current else {
            return Ok(());
        };
        if bounds.is_some() && bounds != layout.window {
            layout.window = bounds;
            self.dirty = true;
        }
        if !self.dirty {
            return Ok(());
        }
        if self.blocked {
            return Err(Text::LayoutPreserveFailed.into());
        }
        let data =
            serde_json::to_vec_pretty(layout).map_err(|e| LocalizedText::new(|_| e.to_string()))?;
        files::replace(&self.path, &data)
            .map_err(|e| LocalizedText::new(|locale| text::layout_save_failed(locale, &e)))?;
        self.dirty = false;
        Ok(())
    }
}
