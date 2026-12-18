//! The group model and its on-disk configuration.
//!
//! A *group* is a named arrangement of virtual desktops. Each group lists the workspaces it
//! owns; each workspace targets a monitor and carries the windows that belong on it. The
//! window specification — a class regex plus optional `title`/`cmdline` and an `adopt` flag —
//! is deliberately the same shape as `~/.config/omarchy/desktop-layout.json`, so a group and
//! the login layout describe and match windows identically and a group can be seeded from it.
//!
//! The file lives at `$XDG_CONFIG_HOME/hyprgroup/config.toml` (or `~/.config/...`). It is
//! human-editable TOML; the CLI, the MCP server and a shell panel all read and write this file.

use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

/// A window `count` above this is rejected: a group that would launch hundreds of copies of an
/// app is a mistake (or a hostile config/MCP peer), not an intent. Keeps activation bounded.
const MAX_WINDOW_COUNT: usize = 64;
/// Activation timing fields must be finite and within this many seconds.
const MAX_TIMING_SECS: f64 = 3600.0;

/// The whole configuration: the groups plus a few activation knobs.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub settings: Settings,
    #[serde(default, rename = "group")]
    pub groups: Vec<Group>,
}

/// Activation behaviour, shared by every group.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Settings {
    /// After launching, keep adopting late-arriving windows onto their workspace until nothing
    /// has moved for this long (seconds).
    #[serde(default = "default_settle")]
    pub settle_secs: f64,
    /// Give up adopting after this long regardless (seconds).
    #[serde(default = "default_deadline")]
    pub deadline_secs: f64,
    /// The launcher `hyprgroup menu` drives, if present on PATH; the first found is used when
    /// this is empty.
    #[serde(default)]
    pub menu_launcher: Option<String>,
}

fn default_settle() -> f64 {
    6.0
}
fn default_deadline() -> f64 {
    45.0
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            settle_secs: default_settle(),
            deadline_secs: default_deadline(),
            menu_launcher: None,
        }
    }
}

/// A named group of workspaces.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Group {
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// An icon name or path, for a shell panel or menu to show. Optional.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// Which workspace to focus once the group is up. A workspace `name` or a raw target; the
    /// first workspace is focused when this is unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focus: Option<String>,
    /// Keep this group up: `hyprgroup autostart` brings it up at login and `hyprgroup ensure`
    /// relaunches anything of it that has gone away, and a bulk teardown leaves it alone. A
    /// persistent group is the desktop you always want running.
    #[serde(default, skip_serializing_if = "is_false")]
    pub persistent: bool,
    /// Draw a separator before this group in a shell's switcher panel, to cluster groups into
    /// visual sections. Purely presentational — it changes nothing about how the group behaves,
    /// and a shell that does not render separators ignores it. The first group's value is moot
    /// (nothing precedes it).
    #[serde(default, skip_serializing_if = "is_false")]
    pub separator_before: bool,
    #[serde(default, rename = "workspace")]
    pub workspaces: Vec<Workspace>,
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// One workspace within a group.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Workspace {
    /// A friendly label for the workspace (e.g. `Tools`, `Agents`). Optional.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The Hyprland workspace this maps to: a numeric id (`"33"`) or a named workspace in
    /// Hyprland's `name:` form (`"name:notes"`). `capture` and `import-layout` emit numeric ids.
    pub target: String,
    /// The monitor the workspace should live on: a connector (`DP-1`), or any substring of the
    /// monitor's description/make/model/serial (`"32-inch"`, `"U3219Q"`). Unset leaves it where
    /// Hyprland puts it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monitor: Option<String>,
    #[serde(default, rename = "window", skip_serializing_if = "Vec::is_empty")]
    pub windows: Vec<Window>,
}

/// A window that belongs on a workspace.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Window {
    /// The command to launch, as an argv. Empty means match-only: adopt a window that already
    /// exists but never start one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub launch: Vec<String>,
    /// A regex matched against the window's `class` (app-id). The primary identity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub class: Option<String>,
    /// A regex matched against the window title. Optional refinement.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// A substring that must appear in the process command line. Distinguishes windows of one
    /// class (e.g. browser profiles), exactly as `desktop-layout.json` does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cmdline: Option<String>,
    /// A regex matched against process command lines. When a workspace is parked (see
    /// `hyprgroup park`), a process whose command line matches is sent `SIGTERM` if it is still
    /// running after a short grace — for an app that lives on with no window after its window
    /// closes. Matched against `/proc/<pid>/cmdline`; hyprgroup never signals its own process.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub process: Option<String>,
    /// Adopt any already-open matching window onto this workspace. Off for windows that cannot
    /// be told apart (terminals, editor windows), where each launch claims one fresh window.
    #[serde(default = "default_adopt")]
    pub adopt: bool,
    /// How many instances to ensure. Defaults to 1.
    #[serde(default = "default_count")]
    pub count: usize,
}

fn default_adopt() -> bool {
    true
}
fn default_count() -> usize {
    1
}

impl Config {
    /// The config file path: `$HYPRGROUP_CONFIG`, else `$XDG_CONFIG_HOME/hyprgroup/config.toml`,
    /// else `~/.config/hyprgroup/config.toml`.
    pub fn path() -> PathBuf {
        if let Ok(explicit) = std::env::var("HYPRGROUP_CONFIG")
            && !explicit.is_empty()
        {
            return PathBuf::from(explicit);
        }
        config_dir().join("hyprgroup").join("config.toml")
    }

    /// Load the configuration, returning an empty one if the file does not exist yet.
    pub fn load() -> Result<Config> {
        Self::load_from(&Self::path())
    }

    pub fn load_from(path: &Path) -> Result<Config> {
        match std::fs::read_to_string(path) {
            Ok(text) => {
                let config: Config =
                    toml::from_str(&text).with_context(|| format!("parsing {}", path.display()))?;
                config.validate()?;
                Ok(config)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
            Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
        }
    }

    /// Write the configuration back to its file, creating the directory and writing atomically
    /// (write a sibling temp file, then rename) so a crash never leaves a half-written config.
    pub fn save(&self) -> Result<()> {
        self.save_to(&Self::path())
    }

    pub fn save_to(&self, path: &Path) -> Result<()> {
        self.validate()?;
        let header = "# hyprgroup — groupings of Hyprland virtual desktops.\n\
                      # Edit here, with `hyprgroup edit`, a shell panel, or the MCP server.\n\
                      # Docs: `hyprgroup --help` and the project README.\n\n";
        let body = toml::to_string_pretty(self).context("serialising config")?;
        write_atomic(path, format!("{header}{body}").as_bytes())
    }

    /// Reject the structural mistakes that would make a group silently do nothing.
    pub fn validate(&self) -> Result<()> {
        for (field, v) in [
            ("settle_secs", self.settings.settle_secs),
            ("deadline_secs", self.settings.deadline_secs),
        ] {
            // An inclusive-range check also rejects NaN and infinity (both fall outside it).
            if !(0.0..=MAX_TIMING_SECS).contains(&v) {
                bail!("settings.{field} must be a number between 0 and {MAX_TIMING_SECS} seconds");
            }
        }
        let mut seen = std::collections::HashSet::new();
        for group in &self.groups {
            if group.name.trim().is_empty() {
                bail!("a group has an empty name");
            }
            if !seen.insert(group.name.to_lowercase()) {
                bail!(
                    "two groups are named {:?} (names must be unique)",
                    group.name
                );
            }
            for ws in &group.workspaces {
                if ws.target.trim().is_empty() {
                    bail!(
                        "group {:?} has a workspace with an empty target",
                        group.name
                    );
                }
                for win in &ws.windows {
                    if let Some(pat) = &win.class {
                        regex::Regex::new(pat).with_context(|| {
                            format!("group {:?}: invalid class regex {pat:?}", group.name)
                        })?;
                    }
                    if let Some(pat) = &win.title {
                        regex::Regex::new(pat).with_context(|| {
                            format!("group {:?}: invalid title regex {pat:?}", group.name)
                        })?;
                    }
                    if let Some(pat) = &win.process {
                        regex::Regex::new(pat).with_context(|| {
                            format!("group {:?}: invalid process regex {pat:?}", group.name)
                        })?;
                    }
                    if win.launch.is_empty() && win.class.is_none() {
                        bail!(
                            "group {:?}: a window has neither a launch command nor a class to match",
                            group.name
                        );
                    }
                    if win.count > MAX_WINDOW_COUNT {
                        bail!(
                            "group {:?}: a window count of {} exceeds the maximum of {} \
                             (activation would launch that many copies)",
                            group.name,
                            win.count,
                            MAX_WINDOW_COUNT
                        );
                    }
                }
            }
        }
        Ok(())
    }

    /// Find a group by name, case-insensitively.
    pub fn group(&self, name: &str) -> Option<&Group> {
        self.groups
            .iter()
            .find(|g| g.name.eq_ignore_ascii_case(name))
    }

    pub fn group_mut(&mut self, name: &str) -> Option<&mut Group> {
        self.groups
            .iter_mut()
            .find(|g| g.name.eq_ignore_ascii_case(name))
    }

    /// Remove a group by name; returns it if it was present.
    pub fn remove_group(&mut self, name: &str) -> Option<Group> {
        let idx = self
            .groups
            .iter()
            .position(|g| g.name.eq_ignore_ascii_case(name))?;
        Some(self.groups.remove(idx))
    }
}

/// `$XDG_CONFIG_HOME`, else `~/.config`.
pub fn config_dir() -> PathBuf {
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME")
        && !xdg.is_empty()
    {
        return PathBuf::from(xdg);
    }
    home_dir().join(".config")
}

pub fn home_dir() -> PathBuf {
    std::env::var("HOME").map(PathBuf::from).unwrap_or_default()
}

/// Write `contents` to `path` atomically and safely: create the parent directory, write to a
/// uniquely named sibling temp file opened with `O_EXCL` (so a pre-planted symlink or a
/// concurrent writer cannot be followed or clobbered), then rename it over `path`. The rename is
/// atomic on one filesystem, so a reader sees either the old file or the whole new one — never a
/// half-written file.
pub(crate) fn write_atomic(path: &Path, contents: &[u8]) -> Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    std::fs::create_dir_all(&parent).with_context(|| format!("creating {}", parent.display()))?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "hyprgroup".into());
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp = parent.join(format!(".{name}.{}.{nanos}.tmp", std::process::id()));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true) // O_CREAT | O_EXCL: never follow or reuse an existing path
        .open(&tmp)
        .with_context(|| format!("creating {}", tmp.display()))?;
    if let Err(e) = file.write_all(contents).and_then(|()| file.sync_all()) {
        drop(file);
        let _ = std::fs::remove_file(&tmp);
        return Err(e).with_context(|| format!("writing {}", tmp.display()));
    }
    drop(file);
    if let Err(e) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e).with_context(|| format!("replacing {}", path.display()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Config {
        Config {
            settings: Settings::default(),
            groups: vec![Group {
                name: "Game Dev".into(),
                description: "Tools and agents".into(),
                icon: None,
                focus: Some("Tools".into()),
                persistent: false,
                separator_before: true,
                workspaces: vec![Workspace {
                    name: Some("Tools".into()),
                    target: "33".into(),
                    monitor: Some("32-inch".into()),
                    windows: vec![Window {
                        launch: vec!["code".into()],
                        class: Some("^code$".into()),
                        adopt: true,
                        count: 1,
                        ..Default::default()
                    }],
                }],
            }],
        }
    }

    #[test]
    fn round_trips_through_toml() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let config = sample();
        config.save_to(&path).unwrap();
        let back = Config::load_from(&path).unwrap();
        assert_eq!(back.groups.len(), 1);
        assert_eq!(back.groups[0].name, "Game Dev");
        assert_eq!(back.groups[0].workspaces[0].target, "33");
        assert_eq!(back.groups[0].workspaces[0].windows[0].launch, vec!["code"]);
        assert!(back.groups[0].workspaces[0].windows[0].adopt);
    }

    #[test]
    fn missing_file_is_empty() {
        let dir = tempfile::tempdir().unwrap();
        let config = Config::load_from(&dir.path().join("none.toml")).unwrap();
        assert!(config.groups.is_empty());
    }

    #[test]
    fn rejects_duplicate_names() {
        let mut config = sample();
        config.groups.push(config.groups[0].clone());
        assert!(config.validate().is_err());
    }

    #[test]
    fn rejects_bad_class_regex() {
        let mut config = sample();
        config.groups[0].workspaces[0].windows[0].class = Some("(".into());
        assert!(config.validate().is_err());
    }

    #[test]
    fn rejects_empty_group_name() {
        let mut config = sample();
        config.groups[0].name = "   ".into();
        assert!(config.validate().is_err());
    }

    #[test]
    fn rejects_empty_workspace_target() {
        let mut config = sample();
        config.groups[0].workspaces[0].target = String::new();
        assert!(config.validate().is_err());
    }

    #[test]
    fn rejects_window_with_neither_launch_nor_class() {
        let mut config = sample();
        let win = &mut config.groups[0].workspaces[0].windows[0];
        win.class = None;
        win.launch = Vec::new();
        assert!(config.validate().is_err());
    }

    #[test]
    fn rejects_absurd_window_count() {
        let mut config = sample();
        config.groups[0].workspaces[0].windows[0].count = MAX_WINDOW_COUNT + 1;
        assert!(config.validate().is_err());
        config.groups[0].workspaces[0].windows[0].count = MAX_WINDOW_COUNT;
        assert!(config.validate().is_ok());
    }

    #[test]
    fn rejects_non_finite_timing() {
        let mut config = sample();
        config.settings.settle_secs = f64::INFINITY;
        assert!(config.validate().is_err());
        config.settings.settle_secs = -1.0;
        assert!(config.validate().is_err());
        config.settings.settle_secs = 6.0;
        assert!(config.validate().is_ok());
    }

    #[test]
    fn write_atomic_replaces_and_leaves_no_temp() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub").join("data.txt");
        write_atomic(&path, b"first").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "first");
        write_atomic(&path, b"second").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "second");
        // No leftover temp files beside it.
        let leftovers: Vec<_> = std::fs::read_dir(path.parent().unwrap())
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp"))
            .collect();
        assert!(
            leftovers.is_empty(),
            "temp files left behind: {leftovers:?}"
        );
    }
}
