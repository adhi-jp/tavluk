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

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum IconTarget {
    Tab,
    Group,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub(crate) struct IconChange {
    pub target: IconTarget,
    pub id: u32,
    pub name: String,
    pub before: Option<String>,
    pub after: Option<String>,
}

impl Layout {
    pub(crate) fn icon_target(&self, source: u32, target: IconTarget) -> Option<IconChange> {
        let (group, tab) = self.groups.iter().find_map(|group| {
            let tab = group
                .tabs
                .iter()
                .find(|tab| tab.id == source && tab.kind.is_none())?;
            Some((group, tab))
        })?;
        let (id, name, icon) = match target {
            IconTarget::Tab => (tab.id, &tab.name, &tab.icon),
            IconTarget::Group => (group.id, &group.name, &group.icon),
        };
        Some(IconChange {
            target,
            id,
            name: name.clone(),
            before: icon.clone(),
            after: None,
        })
    }

    fn icon_mut(&mut self, change: &IconChange) -> Option<&mut Option<String>> {
        match change.target {
            IconTarget::Tab => self
                .groups
                .iter_mut()
                .flat_map(|g| &mut g.tabs)
                .find(|t| t.id == change.id && t.kind.is_none())
                .map(|t| &mut t.icon),
            IconTarget::Group => self
                .groups
                .iter_mut()
                .find(|g| g.id == change.id)
                .map(|g| &mut g.icon),
        }
    }
}

pub struct Store {
    path: PathBuf,
    pub current: Option<Layout>,
    pub warning: Option<LocalizedText>,
    blocked: bool,
    dirty: bool,
    saved: Option<(std::time::SystemTime, u64)>,
    pub(crate) pending_icons: Vec<IconChange>,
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
            saved: None,
            pending_icons: vec![],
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
            Ok(layout) => {
                store.saved = store.file_stamp().ok().flatten();
                store.current = Some(layout);
            }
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
        // Saver sends snapshots in order. Until the page echoes a change, a
        // snapshot copied before approval can still carry the old artwork.
        self.pending_icons.retain(|change| {
            let Some(icon) = layout.icon_mut(change) else {
                return false;
            };
            if *icon != change.before {
                return false;
            }
            *icon = change.after.clone();
            true
        });
        layout.window = self
            .current
            .as_ref()
            .and_then(|v| v.window)
            .or(layout.window);
        self.current = Some(layout);
        self.dirty = true;
        Ok(())
    }

    fn file_stamp(&self) -> std::io::Result<Option<(std::time::SystemTime, u64)>> {
        match fs::metadata(&self.path) {
            Ok(meta) => Ok(Some((meta.modified()?, meta.len()))),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub(crate) fn save_icon(
        &mut self,
        source: u32,
        change: IconChange,
        authorized: impl FnOnce() -> bool,
    ) -> Option<()> {
        if self.blocked
            || change.before == change.after
            || self
                .pending_icons
                .iter()
                .any(|p| p.target == change.target && p.id == change.id)
        {
            return None;
        }
        let mut candidate = self.current.clone()?;
        let mut actual = candidate.icon_target(source, change.target.clone())?;
        actual.after.clone_from(&change.after);
        if actual != change {
            return None;
        }
        *candidate.icon_mut(&change)? = change.after.clone();
        let data = serde_json::to_vec_pretty(&candidate).ok()?;
        let staged = files::Staged::write(&self.path, &data, None).ok()?;
        // Authorization rereads settings. Check the layout after that I/O too.
        if !authorized() || self.file_stamp().ok()? != self.saved {
            return None;
        }
        staged.commit().ok()?;
        self.saved = self.file_stamp().ok().flatten();
        self.current = Some(candidate);
        self.dirty = false;
        self.pending_icons.push(change);
        Some(())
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
        self.saved = self.file_stamp().ok().flatten();
        self.dirty = false;
        Ok(())
    }
}
