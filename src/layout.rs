//! Importing the Omarchy login layout.
//!
//! `~/.config/omarchy/desktop-layout.json` is this machine's single, hand-maintained login
//! layout: named workspaces per monitor, each with the window(s) that belong on it. hyprgroup
//! reads it and turns it into one group, so the existing layout becomes a group you can
//! deactivate and bring back like any other — and a worked example to split into smaller groups
//! (a "Watch floors" group, a "Messaging" group, …). The window specs carry across unchanged
//! because hyprgroup already matches windows the same way `desktop-layout` does.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::Deserialize;

use crate::config::{Group, Window, Workspace};

#[derive(Debug, Deserialize)]
struct Layout {
    #[serde(default)]
    monitors: Vec<LayoutMonitor>,
}

#[derive(Debug, Deserialize)]
struct LayoutMonitor {
    #[serde(default)]
    description: String,
    #[serde(default)]
    base: i64,
    /// A map of workspace key ("1".."12") to its slot.
    #[serde(default)]
    workspaces: std::collections::BTreeMap<String, Slot>,
}

#[derive(Debug, Deserialize)]
struct Slot {
    #[serde(default)]
    name: Option<String>,
    // A slot is either one window (these top-level fields) or several (`windows`).
    #[serde(default)]
    class: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    cmdline: Option<String>,
    #[serde(default)]
    process: Option<String>,
    #[serde(default)]
    launch: Option<Vec<String>>,
    #[serde(default)]
    adopt: Option<bool>,
    #[serde(default)]
    windows: Option<Vec<SlotWindow>>,
}

#[derive(Debug, Deserialize)]
struct SlotWindow {
    #[serde(default)]
    class: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    cmdline: Option<String>,
    #[serde(default)]
    process: Option<String>,
    #[serde(default)]
    launch: Option<Vec<String>>,
    #[serde(default)]
    adopt: Option<bool>,
}

/// The default path to the Omarchy login layout.
pub fn default_layout_path() -> PathBuf {
    crate::config::config_dir()
        .join("omarchy")
        .join("desktop-layout.json")
}

/// Read the login layout and build a single group named `name`.
pub fn import(name: &str, path: &Path) -> Result<Group> {
    let text =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let layout: Layout =
        serde_json::from_str(&text).with_context(|| format!("parsing {}", path.display()))?;

    let mut workspaces = Vec::new();
    for mon in &layout.monitors {
        let selector = (!mon.description.is_empty()).then(|| mon.description.clone());
        for (key, slot) in &mon.workspaces {
            let Ok(k) = key.parse::<i64>() else { continue };
            // A malformed layout could make base + k overflow; skip rather than wrap (release
            // builds have overflow checks off, so a wrap would yield a bogus workspace target).
            let Some(target) = mon.base.checked_add(k) else {
                continue;
            };
            let target = target.to_string();
            let windows = slot_windows(slot);
            // Keep a window-less slot only when it carries a name: a named-but-empty desktop still
            // wants its label on the bar. A slot with neither windows nor a name is nothing to
            // import — the group is about what runs and what is labelled.
            if windows.is_empty() && slot.name.is_none() {
                continue;
            }
            workspaces.push(Workspace {
                name: slot.name.clone(),
                target,
                monitor: selector.clone(),
                windows,
            });
        }
    }

    // Order by workspace id for a stable, readable config.
    workspaces.sort_by_key(|w| w.target.parse::<i64>().unwrap_or(i64::MAX));

    Ok(Group {
        name: name.to_string(),
        description: "Imported from ~/.config/omarchy/desktop-layout.json".into(),
        icon: None,
        focus: None,
        persistent: false,
        separator_before: false,
        workspaces,
    })
}

fn slot_windows(slot: &Slot) -> Vec<Window> {
    if let Some(windows) = &slot.windows {
        return windows
            .iter()
            .map(|w| Window {
                launch: w.launch.clone().unwrap_or_default(),
                class: w.class.clone(),
                title: w.title.clone(),
                cmdline: w.cmdline.clone(),
                process: w.process.clone(),
                adopt: w.adopt.unwrap_or(true),
                count: 1,
            })
            .collect();
    }
    if slot.class.is_some() || slot.launch.is_some() {
        return vec![Window {
            launch: slot.launch.clone().unwrap_or_default(),
            class: slot.class.clone(),
            title: slot.title.clone(),
            cmdline: slot.cmdline.clone(),
            process: slot.process.clone(),
            adopt: slot.adopt.unwrap_or(true),
            count: 1,
        }];
    }
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imports_single_and_multi_window_slots() {
        let json = r#"{
          "monitors": [{
            "description": "Example Display 32-inch",
            "base": 30,
            "workspaces": {
              "2": { "name": "Edit", "class": "^org\\.example\\.Editor$", "launch": ["editor"] },
              "9": { "name": "Chat", "windows": [
                 { "class": "^signal$", "launch": ["signal-desktop"] },
                 { "class": "^telegram$", "launch": ["telegram-desktop","--start"] }
              ]},
              "10": { "name": "Empty" }
            }
          }]
        }"#;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("desktop-layout.json");
        std::fs::write(&path, json).unwrap();
        let group = import("login", &path).unwrap();
        // Edit (id 32), Chat (id 39), and the named-but-app-less "Empty" (id 40) — a named desktop
        // is kept so the bar can label it, even though it launches nothing.
        assert_eq!(group.workspaces.len(), 3);
        assert_eq!(group.workspaces[0].target, "32");
        assert_eq!(group.workspaces[0].name.as_deref(), Some("Edit"));
        assert_eq!(group.workspaces[1].target, "39");
        assert_eq!(group.workspaces[1].windows.len(), 2);
        assert_eq!(
            group.workspaces[1].monitor.as_deref(),
            Some("Example Display 32-inch")
        );
        assert_eq!(group.workspaces[2].target, "40");
        assert_eq!(group.workspaces[2].name.as_deref(), Some("Empty"));
        assert!(group.workspaces[2].windows.is_empty());
    }

    #[test]
    fn skips_slots_with_neither_windows_nor_name() {
        let json = r#"{
          "monitors": [{
            "description": "Example",
            "base": 10,
            "workspaces": {
              "1": { "name": "Named" },
              "2": {}
            }
          }]
        }"#;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("desktop-layout.json");
        std::fs::write(&path, json).unwrap();
        let group = import("login", &path).unwrap();
        // The named slot is kept for its label; the anonymous app-less slot is nothing to import.
        assert_eq!(group.workspaces.len(), 1);
        assert_eq!(group.workspaces[0].target, "11");
        assert_eq!(group.workspaces[0].name.as_deref(), Some("Named"));
    }

    #[test]
    fn slot_windows_handles_single_multi_and_empty() {
        // A single-window slot (top-level fields).
        let single = Slot {
            name: None,
            class: Some("^code$".into()),
            title: None,
            cmdline: None,
            process: None,
            launch: Some(vec!["code".into()]),
            adopt: None,
            windows: None,
        };
        let w = slot_windows(&single);
        assert_eq!(w.len(), 1);
        assert_eq!(w[0].class.as_deref(), Some("^code$"));
        assert!(w[0].adopt); // defaults to true

        // A multi-window slot.
        let multi = Slot {
            name: None,
            class: None,
            title: None,
            cmdline: None,
            process: None,
            launch: None,
            adopt: None,
            windows: Some(vec![
                SlotWindow {
                    class: Some("^a$".into()),
                    title: None,
                    cmdline: None,
                    process: None,
                    launch: None,
                    adopt: Some(false),
                },
                SlotWindow {
                    class: Some("^b$".into()),
                    title: None,
                    cmdline: None,
                    process: None,
                    launch: None,
                    adopt: None,
                },
            ]),
        };
        let w = slot_windows(&multi);
        assert_eq!(w.len(), 2);
        assert!(!w[0].adopt);
        assert!(w[1].adopt);

        // An app-less slot yields nothing.
        let empty = Slot {
            name: Some("just a label".into()),
            class: None,
            title: None,
            cmdline: None,
            process: None,
            launch: None,
            adopt: None,
            windows: None,
        };
        assert!(slot_windows(&empty).is_empty());
    }

    #[test]
    fn import_reports_a_missing_file() {
        let dir = tempfile::tempdir().unwrap();
        let err = import("login", &dir.path().join("nope.json")).unwrap_err();
        assert!(format!("{err:#}").contains("reading"));
    }

    #[test]
    fn default_layout_path_ends_as_expected() {
        let p = default_layout_path();
        assert!(p.ends_with("omarchy/desktop-layout.json"));
    }
}
