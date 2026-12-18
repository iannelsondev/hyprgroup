//! Capturing the live desktop into a group.
//!
//! "Capture" reads what Hyprland currently has — its workspaces, the monitors they sit on, and
//! the windows open on each — and turns it into a group definition. This is how a group is
//! made from real state rather than typed out: arrange the desktop the way you want, then
//! `hyprgroup capture "Game Dev"`. Everything in the result is a real, re-launchable window
//! (the launch command is read from each window's own process), so the captured group brings
//! the same layout back.

use std::collections::BTreeMap;

use anyhow::{Result, bail};

use crate::config::{Group, Window, Workspace};
use crate::engine::resolve_monitor;
use crate::hypr::{self, Client};

/// Options for a capture.
pub struct CaptureOptions {
    /// Limit to workspaces on the monitor this selector resolves to (connector or description
    /// substring). None captures every monitor.
    pub monitor: Option<String>,
    /// Include workspaces that currently have no windows. Off by default.
    pub include_empty: bool,
}

/// Build a group named `name` from the current Hyprland state.
pub fn capture(name: &str, opts: &CaptureOptions) -> Result<Group> {
    if name.trim().is_empty() {
        bail!("a captured group needs a name");
    }
    let monitors = hypr::monitors()?;
    let workspaces = hypr::workspaces()?;
    let clients = hypr::clients()?;

    // Which monitor connector to keep, if filtering.
    let only_connector = match &opts.monitor {
        Some(sel) => Some(
            resolve_monitor(sel, &monitors)
                .ok_or_else(|| anyhow::anyhow!("no connected monitor matches {sel:?}"))?
                .name
                .clone(),
        ),
        None => None,
    };

    // Group clients by workspace id.
    let mut by_ws: BTreeMap<i64, Vec<&Client>> = BTreeMap::new();
    for c in &clients {
        if c.hidden || !c.mapped {
            continue;
        }
        by_ws.entry(c.workspace.id).or_default().push(c);
    }

    let mut out = Vec::new();
    for ws in &workspaces {
        // Skip special workspaces (negative ids) — scratchpads, not part of a layout.
        if ws.id < 0 {
            continue;
        }
        if let Some(conn) = &only_connector
            && &ws.monitor != conn
        {
            continue;
        }
        let windows_here = by_ws.remove(&ws.id).unwrap_or_default();
        if windows_here.is_empty() && !opts.include_empty {
            continue;
        }
        out.push(Workspace {
            name: workspace_label(ws),
            target: ws.id.to_string(),
            monitor: Some(ws.monitor.clone()),
            windows: distinct_windows(&windows_here),
        });
    }

    if out.is_empty() {
        bail!(
            "nothing to capture{} — no workspace has windows",
            match &opts.monitor {
                Some(m) => format!(" on {m}"),
                None => String::new(),
            }
        );
    }

    Ok(Group {
        name: name.to_string(),
        description: format!("Captured from the live desktop on {}", today()),
        icon: None,
        focus: None,
        persistent: false,
        separator_before: false,
        workspaces: out,
    })
}

/// Collapse the windows on a workspace into one spec per distinct app, counting duplicates and
/// reading a re-launchable command from each app's own process.
fn distinct_windows(clients: &[&Client]) -> Vec<Window> {
    // Preserve first-seen order, keyed by class.
    let mut order: Vec<String> = Vec::new();
    let mut by_class: BTreeMap<String, (usize, Vec<String>)> = BTreeMap::new();
    for c in clients {
        let key = c.class.clone();
        let entry = by_class.entry(key.clone()).or_insert_with(|| {
            order.push(key.clone());
            (0, c.argv())
        });
        entry.0 += 1;
        if entry.1.is_empty() {
            entry.1 = c.argv();
        }
    }
    order
        .into_iter()
        .map(|class| {
            let (count, argv) = by_class.remove(&class).unwrap();
            Window {
                launch: argv,
                class: Some(format!("^{}$", regex::escape(&class))),
                title: None,
                cmdline: None,
                process: None,
                // More than one window of a class we cannot tell apart: don't adopt (each
                // launch claims a fresh window), as the login layout does for terminals.
                adopt: count == 1,
                count,
            }
        })
        .collect()
}

/// A friendly label from a named workspace (`name:foo` → `foo`); none for a numeric workspace.
fn workspace_label(ws: &hypr::Workspace) -> Option<String> {
    if ws.name.is_empty() || ws.name == ws.id.to_string() {
        None
    } else {
        Some(ws.name.trim_start_matches("name:").to_string())
    }
}

fn today() -> String {
    // A plain ISO date without pulling in a time crate: derive from the system clock.
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0) as i64;
    let days = secs.div_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    format!("{y:04}-{m:02}-{d:02}")
}

/// Howard Hinnant's days-from-civil, inverted: civil date from a Unix day count.
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hypr::WorkspaceRef;

    fn client(class: &str, ws: i64) -> Client {
        Client {
            address: format!("0x{class}{ws}"),
            class: class.into(),
            title: String::new(),
            pid: 0,
            mapped: true,
            hidden: false,
            floating: false,
            workspace: WorkspaceRef {
                id: ws,
                name: ws.to_string(),
            },
        }
    }

    #[test]
    fn distinct_counts_and_adopt() {
        let a = client("code", 4);
        let b1 = client("Alacritty", 1);
        let b2 = client("Alacritty", 1);
        let refs: Vec<&Client> = vec![&a, &b1, &b2];
        let windows = distinct_windows(&refs);
        assert_eq!(windows.len(), 2);
        let code = windows
            .iter()
            .find(|w| w.class.as_deref() == Some("^code$"))
            .unwrap();
        assert_eq!(code.count, 1);
        assert!(code.adopt);
        let term = windows
            .iter()
            .find(|w| w.class.as_deref() == Some("^Alacritty$"))
            .unwrap();
        assert_eq!(term.count, 2);
        assert!(!term.adopt);
    }

    fn ws(id: i64, name: &str) -> hypr::Workspace {
        hypr::Workspace {
            id,
            name: name.into(),
            monitor: String::new(),
            monitor_id: 0,
            windows: 0,
        }
    }

    #[test]
    fn workspace_label_names_only_named_workspaces() {
        // A numeric workspace (name equals its id, or empty) has no friendly label.
        assert_eq!(workspace_label(&ws(5, "5")), None);
        assert_eq!(workspace_label(&ws(5, "")), None);
        // A named workspace yields its name, with any `name:` prefix stripped.
        assert_eq!(workspace_label(&ws(5, "notes")).as_deref(), Some("notes"));
        assert_eq!(
            workspace_label(&ws(5, "name:tools")).as_deref(),
            Some("tools")
        );
    }

    #[test]
    fn civil_date_known_values() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        // 2026-12-16 is 20803 days after the epoch.
        assert_eq!(civil_from_days(20_803), (2026, 12, 16));
        // A leap day and a year boundary, to exercise the month/year carry.
        assert_eq!(civil_from_days(19_782), (2024, 2, 29));
        assert_eq!(civil_from_days(20_088), (2024, 12, 31));
        assert_eq!(civil_from_days(20_089), (2025, 1, 1));
    }
}
