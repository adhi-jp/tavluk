use crate::language::{Locale, Text, text};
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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Tab {
    pub id: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    pub name: String,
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
        let mut tabs = HashSet::new();
        let mut groups = HashSet::new();
        if self.version != 1
            || self.groups.is_empty()
            || !(200..=600).contains(&self.sidebar_width)
            || !(220..=8192).contains(&self.preview_width)
            || self.window.is_some_and(|w| w.width == 0 || w.height == 0)
        {
            return Err(Text::InvalidLayout.get().into());
        }
        for g in &self.groups {
            if g.id == 0 || !groups.insert(g.id) || g.name.trim().is_empty() {
                return Err(Text::InvalidGroup.get().into());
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
                    return Err(Text::InvalidTab.get().into());
                }
            }
        }
        if self
            .active
            .map_or(!tabs.is_empty(), |id| !tabs.contains(&id))
        {
            return Err(Text::InvalidSelection.get().into());
        }
        Ok(())
    }
}

pub struct Store {
    path: PathBuf,
    pub current: Option<Layout>,
    pub warning: Option<String>,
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
            Err(e) => Err(e.to_string()),
            Ok(data) => serde_json::from_slice::<Layout>(&data)
                .map_err(|e| e.to_string())
                .and_then(|v| {
                    v.validate()?;
                    Ok(v)
                }),
        };
        match result {
            Ok(layout) => store.current = Some(layout),
            Err(e) => match files::preserve(&store.path, e, Locale::current()) {
                Ok(w) => store.warning = Some(w),
                Err(w) => {
                    store.warning = Some(w);
                    store.blocked = true;
                }
            },
        }
        store
    }

    pub fn update(&mut self, mut layout: Layout) -> Result<(), String> {
        layout.validate()?;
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
            return Err(Text::LayoutPreserveFailed.get().into());
        }
        let data = serde_json::to_vec_pretty(layout).map_err(|e| e.to_string())?;
        files::replace(&self.path, &data)
            .map_err(|e| text::layout_save_failed(Locale::current(), e))?;
        self.dirty = false;
        Ok(())
    }
}
