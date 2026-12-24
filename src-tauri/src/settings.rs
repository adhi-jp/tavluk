use crate::shell::{self, Profile};
use serde::Serialize;
use std::{
    fs,
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
    time::SystemTime,
};
use toml::Value;

const FONTS: [&str; 6] = [
    "Cascadia Mono",
    "Consolas",
    "BIZ UDGothic",
    "MS Gothic",
    "Segoe UI Emoji",
    "monospace",
];

#[derive(Serialize, Debug, Clone)]
pub struct Terminal {
    pub scrollback: u32,
    pub font_size: u32,
    pub line_height: f64,
    pub font_families: Vec<String>,
}

#[derive(Serialize, Debug, Clone)]
pub struct Settings {
    pub terminal: Terminal,
    pub new_tab: Profile,
    pub enabled: bool,
    pub agent_text: bool,
    pub errors: Vec<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            terminal: Terminal {
                scrollback: 1000,
                font_size: 15,
                line_height: 1.,
                font_families: FONTS.map(String::from).into(),
            },
            new_tab: Profile {
                shell: shell::default_shell().into(),
                directory: "~".into(),
            },
            enabled: true,
            agent_text: true,
            errors: vec![],
        }
    }
}

pub fn template() -> String {
    format!(
        r#"# Tavluk 設定   行頭の # を外して保存すると反映されます。
[terminal]
# scrollback = 1000
# font_size = 15
# line_height = 1.0
# font_families = {}

[new_tab]
# shell = "{}"   # pwsh / powershell / wsl / wsl:Ubuntu
# directory = '~'   # ホーム、Windows の絶対パス、または WSL の / から始まるパス

[notifications]
# enabled = true
# agent_text = true   # 返答・質問・承認の内容を通知に入れる。新しいタブから反映
"#,
        serde_json::to_string(&FONTS).unwrap(),
        shell::default_shell()
    )
}

fn invalid(key: &str) -> String {
    format!("tavluk.toml の {key} が無効です。設定例に合わせて修正してください。既定値を使います。")
}

pub fn parse(text: &str) -> Settings {
    parse_with_previous(text, None)
}

fn parse_with_previous(text: &str, previous: Option<&Settings>) -> Settings {
    let table = match text.trim_start_matches('\u{feff}').parse::<toml::Table>() {
        Ok(t) => t,
        Err(e) => {
            let mut result = previous.cloned().unwrap_or_default();
            let action = if previous.is_some() {
                "現在の設定を使い続けます。"
            } else {
                "既定値を使います。"
            };
            result.errors = vec![format!("tavluk.toml の書式を修正してください。{action}{e}")];
            return result;
        }
    };
    let mut result = Settings::default();
    let terminal = &mut result.terminal;
    for (section, values) in &table {
        let Some(values) = values
            .as_table()
            .filter(|_| matches!(section.as_str(), "terminal" | "new_tab" | "notifications"))
        else {
            result.errors.push(invalid(section));
            continue;
        };
        for (name, v) in values {
            let key = format!("{section}.{name}");
            let number = v.as_float().or_else(|| v.as_integer().map(|n| n as f64));
            match (key.as_str(), v) {
                ("terminal.scrollback", Value::Integer(n @ 0..=1_000_000)) => {
                    terminal.scrollback = *n as u32
                }
                ("terminal.font_size", Value::Integer(n @ 6..=96)) => {
                    terminal.font_size = *n as u32
                }
                ("terminal.line_height", _) if number.is_some_and(|n| (1.0..=3.0).contains(&n)) => {
                    terminal.line_height = number.unwrap()
                }
                ("terminal.font_families", Value::Array(a))
                    if !a.is_empty()
                        && a.iter().all(|f| {
                            f.as_str().is_some_and(|s| {
                                !s.trim().is_empty() && !s.contains(char::is_control)
                            })
                        }) =>
                {
                    terminal.font_families = a
                        .iter()
                        .map(|f| f.as_str().unwrap().trim().into())
                        .collect();
                }
                ("new_tab.shell", Value::String(s)) if shell::parse_shell(s).is_some() => {
                    result.new_tab.shell = s.clone()
                }
                ("new_tab.directory", Value::String(s))
                    if !s.is_empty() && !s.contains(char::is_control) =>
                {
                    result.new_tab.directory = s.clone()
                }
                ("notifications.enabled", Value::Boolean(b)) => result.enabled = *b,
                ("notifications.agent_text", Value::Boolean(b)) => result.agent_text = *b,
                _ => result.errors.push(invalid(&key)),
            }
        }
    }
    let p = &mut result.new_tab;
    let wsl = p.shell.starts_with("wsl");
    if p.directory != "~"
        && !(if wsl {
            p.directory.starts_with('/')
        } else {
            Path::new(&p.directory).is_absolute()
        })
    {
        result.errors.push(invalid("new_tab.directory"));
        p.directory = "~".into();
    }
    result
}

pub struct Watcher {
    pub path: PathBuf,
    stamp: Option<(SystemTime, u64)>,
    settings: Settings,
}

impl Watcher {
    pub fn new(dir: &Path) -> Self {
        let path = dir.join("tavluk.toml");
        let mut watcher = Self {
            path,
            stamp: None,
            settings: Settings::default(),
        };
        let create = |path: &Path| {
            fs::create_dir_all(dir)
                .and_then(|_| match fs::File::create_new(path) {
                    Ok(mut f) => f.write_all(template().as_bytes()),
                    Err(e) if e.kind() == ErrorKind::AlreadyExists => Ok(()),
                    Err(e) => Err(e),
                })
                .map_err(|e| {
                    format!("tavluk.toml を作成できません。保存先の権限を確認してください。({e})")
                })
        };
        if let Err(e) = create(&watcher.path) {
            watcher.settings.errors.push(e);
        } else if let Err(e) = watcher.refresh() {
            match crate::files::preserve(&watcher.path, e) {
                Ok(warning) => {
                    if let Err(e) = create(&watcher.path).and_then(|_| watcher.refresh()) {
                        watcher.settings.errors.push(e);
                    }
                    watcher.settings.errors.push(warning);
                }
                Err(e) => watcher.settings.errors.push(e),
            }
        }
        watcher
    }

    pub fn settings(&self) -> Settings {
        self.settings.clone()
    }

    pub fn refresh(&mut self) -> Result<Option<Settings>, String> {
        let error =
            |e| format!("tavluk.toml を読めません。ファイルと権限を確認してください。({e})");
        let meta = fs::metadata(&self.path).map_err(error)?;
        let stamp = Some((meta.modified().map_err(error)?, meta.len()));
        if self.stamp == stamp {
            return Ok(None);
        }
        let text = fs::read_to_string(&self.path).map_err(error)?;
        self.settings = parse_with_previous(&text, self.stamp.map(|_| &self.settings));
        self.stamp = stamp;
        Ok(Some(self.settings()))
    }
}
