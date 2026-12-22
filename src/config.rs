use crate::{Result, engine::action};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Write,
    os::unix::fs::OpenOptionsExt,
    path::Path,
};

pub const DEFAULT: &str = include_str!("../packaging/config.toml");
#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub version: u8,
    pub active_profile: String,
    pub profiles: Vec<Profile>,
    #[serde(default = "window")]
    pub wheel_reversal_ms: u32,
    #[serde(default = "default_log_limit")]
    pub log_limit: usize,
}
pub fn default_log_limit() -> usize {
    33
}
fn window() -> u32 {
    10
}
fn cycle() -> String {
    "dial.next_mode".into()
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub name: String,
    pub group: String,
    pub mode: String,
    #[serde(default = "cycle")]
    pub center: String,
    #[serde(default = "window")]
    pub dial_reversal_ms: u32,
    #[serde(default)]
    pub dial_confirmations: u16,
    pub groups: Vec<Group>,
    pub modes: Vec<Mode>,
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Group {
    pub name: String,
    pub buttons: BTreeMap<String, String>,
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Mode {
    pub name: String,
    pub clockwise: String,
    pub counterclockwise: String,
}

fn names<'a>(items: impl Iterator<Item = &'a String>, active: &str) -> Result<()> {
    let mut seen = BTreeSet::new();
    for n in items {
        if matches!(n.as_str(), "next" | "previous")
            || n.is_empty()
            || !n
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
            || !seen.insert(n.as_str())
        {
            return Err(format!("invalid or duplicate name {n:?}").into());
        }
    }
    if !seen.contains(active) {
        return Err(format!("unknown selection {active:?}").into());
    }
    Ok(())
}
pub fn button(s: &str) -> bool {
    (1..=10).any(|n| s == format!("K{n}"))
}
impl Config {
    pub fn parse(text: &str) -> Result<Self> {
        let c: Self = toml::from_str(text)?;
        c.validate()?;
        Ok(c)
    }
    pub fn load(path: &Path) -> Result<Self> {
        Self::parse(&fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?)
    }
    pub fn validate(&self) -> Result<()> {
        if self.log_limit > 1000 {
            return Err("log_limit must be 0..1000".into());
        }
        if self.version != 1 {
            return Err("unsupported config version".into());
        }
        names(self.profiles.iter().map(|p| &p.name), &self.active_profile)?;
        for p in &self.profiles {
            names(p.groups.iter().map(|g| &g.name), &p.group)?;
            names(p.modes.iter().map(|m| &m.name), &p.mode)?;
            if p.dial_confirmations > 0 && p.dial_reversal_ms == 0 {
                return Err("dial_confirmations requires a nonzero dial_reversal_ms".into());
            }
            action(&p.center)?;
            for g in &p.groups {
                for (k, v) in &g.buttons {
                    if !button(k) {
                        return Err(format!("unknown button {k}").into());
                    }
                    action(v)?;
                }
            }
            for m in &p.modes {
                action(&m.clockwise)?;
                action(&m.counterclockwise)?;
            }
        }
        Ok(())
    }
    pub fn save(&self, path: &Path) -> Result<()> {
        self.validate()?;
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?
        }
        let temp = path.with_extension(format!("tmp-{}", std::process::id()));
        let mut f = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&temp)?;
        let result = (|| -> Result<()> {
            f.write_all(toml::to_string_pretty(self)?.as_bytes())?;
            f.sync_all()?;
            fs::rename(&temp, path)?;
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(temp);
        }
        result
    }
}
