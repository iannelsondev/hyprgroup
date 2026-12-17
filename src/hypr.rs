//! The Hyprland interface.
//!
//! hyprgroup talks to the running compositor through `hyprctl`: `hyprctl -j <what>` for
//! state (monitors, workspaces, clients) and `hyprctl dispatch` / `hyprctl --batch` to act.
//! Shelling out to `hyprctl` is the canonical, dependency-free interface and it is exactly
//! what the rest of this machine's desktop tooling already uses (`~/.local/bin/desktop-layout`),
//! so hyprgroup and that tooling agree on what a workspace and a client are.

use std::process::Command;

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};

/// A connected output.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Monitor {
    pub id: i64,
    /// The connector, e.g. `DP-1`. Hyprland's stable monitor handle.
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub make: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub serial: String,
    #[serde(default)]
    pub focused: bool,
    #[serde(rename = "activeWorkspace", default)]
    pub active_workspace: WorkspaceRef,
}

/// A workspace as a monitor reports its active one, or a client its home.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct WorkspaceRef {
    pub id: i64,
    #[serde(default)]
    pub name: String,
}

/// An existing workspace.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Workspace {
    pub id: i64,
    #[serde(default)]
    pub name: String,
    /// The connector of the monitor the workspace lives on.
    #[serde(default)]
    pub monitor: String,
    #[serde(rename = "monitorID", default)]
    pub monitor_id: i64,
    #[serde(default)]
    pub windows: i64,
}

/// A mapped window.
#[derive(Debug, Clone, Deserialize)]
pub struct Client {
    pub address: String,
    #[serde(default)]
    pub class: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub pid: i32,
    #[serde(default)]
    pub mapped: bool,
    #[serde(default)]
    pub hidden: bool,
    #[serde(default)]
    pub floating: bool,
    #[serde(default)]
    pub workspace: WorkspaceRef,
}

impl Client {
    /// The full command line of the owning process, spaces for NULs, or empty if unreadable.
    /// Mirrors `desktop-layout`'s `cmdline()` so the two match windows the same way.
    pub fn cmdline(&self) -> String {
        if self.pid <= 0 {
            return String::new();
        }
        std::fs::read(format!("/proc/{}/cmdline", self.pid))
            .map(|bytes| {
                String::from_utf8_lossy(&bytes)
                    .replace('\0', " ")
                    .trim_end()
                    .to_string()
            })
            .unwrap_or_default()
    }

    /// The owning process's argv (NUL-separated `/proc/pid/cmdline`), for capturing a
    /// re-launchable command from a running window. Empty if unreadable.
    pub fn argv(&self) -> Vec<String> {
        if self.pid <= 0 {
            return Vec::new();
        }
        std::fs::read(format!("/proc/{}/cmdline", self.pid))
            .map(|bytes| {
                bytes
                    .split(|b| *b == 0)
                    .filter(|part| !part.is_empty())
                    .map(|part| String::from_utf8_lossy(part).into_owned())
                    .collect()
            })
            .unwrap_or_default()
    }
}

/// Read the Hyprland socket2 path for the current instance, for following events.
pub fn event_socket_path() -> Option<std::path::PathBuf> {
    let signature = std::env::var("HYPRLAND_INSTANCE_SIGNATURE").ok()?;
    let runtime = std::env::var("XDG_RUNTIME_DIR").ok()?;
    let path = std::path::Path::new(&runtime)
        .join("hypr")
        .join(signature)
        .join(".socket2.sock");
    path.exists().then_some(path)
}

/// Run `hyprctl -j <what>` and parse its JSON.
fn query<T: for<'de> Deserialize<'de>>(what: &str) -> Result<T> {
    log::trace!("hyprctl -j {what}");
    let output = Command::new("hyprctl")
        .args(["-j", what])
        .output()
        .with_context(|| format!("running `hyprctl -j {what}` (is Hyprland running?)"))?;
    if !output.status.success() {
        bail!(
            "hyprctl -j {what} failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    serde_json::from_slice(&output.stdout)
        .with_context(|| format!("parsing `hyprctl -j {what}` output"))
}

pub fn monitors() -> Result<Vec<Monitor>> {
    query("monitors")
}

pub fn workspaces() -> Result<Vec<Workspace>> {
    query("workspaces")
}

pub fn clients() -> Result<Vec<Client>> {
    query("clients")
}

/// A single `hyprctl dispatch <dispatcher> <args...>` call.
pub fn dispatch(args: &[&str]) -> Result<()> {
    log::trace!("hyprctl dispatch {}", args.join(" "));
    let output = Command::new("hyprctl")
        .arg("dispatch")
        .args(args)
        .output()
        .context("running `hyprctl dispatch`")?;
    if !output.status.success() {
        bail!(
            "hyprctl dispatch {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    // hyprctl prints "ok" on success and the error text (still exit 0 for some) otherwise.
    let out = String::from_utf8_lossy(&output.stdout);
    let trimmed = out.trim();
    if !trimmed.is_empty() && trimmed != "ok" {
        return Err(anyhow!("hyprctl dispatch {}: {trimmed}", args.join(" ")));
    }
    Ok(())
}

/// Launch `argv` so its first window opens on `workspace`, without moving the view there.
/// Uses Hyprland's `exec` with a `[workspace N silent]` rule, so the window is placed at
/// creation rather than opened-then-moved.
pub fn exec_on_workspace(workspace: &str, argv: &[String]) -> Result<()> {
    let rule = format!("[workspace {workspace} silent]");
    let command = shell_join(argv);
    dispatch(&["exec", &rule, &command])
}

/// Move a mapped window to `workspace` without focusing it.
pub fn move_to_workspace_silent(address: &str, workspace: &str) -> Result<()> {
    let arg = format!("{workspace},address:{address}");
    dispatch(&["movetoworkspacesilent", &arg])
}

/// Bind an existing workspace to a monitor (by connector or any monitor selector Hyprland
/// accepts). No-op view change.
pub fn move_workspace_to_monitor(workspace: &str, monitor: &str) -> Result<()> {
    dispatch(&["moveworkspacetomonitor", &format!("{workspace} {monitor}")])
}

/// Focus a workspace (switches the active monitor to it if need be).
pub fn focus_workspace(workspace: &str) -> Result<()> {
    dispatch(&["workspace", workspace])
}

/// Ask a window to close, the way Super+W does (the application may still prompt to save).
pub fn close_window(address: &str) -> Result<()> {
    dispatch(&["closewindow", &format!("address:{address}")])
}

/// Join an argv into a single `/bin/sh`-safe command line for Hyprland's `exec`, expanding a
/// leading `~` in each element the way a shell would.
pub fn shell_join(argv: &[String]) -> String {
    argv.iter()
        .map(|arg| shell_quote(&expand_tilde(arg)))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Expand a leading `~/` or a bare `~` to $HOME, and `=~/` (as in `--dir=~/x`) too.
pub fn expand_tilde(value: &str) -> String {
    let home = std::env::var("HOME").ok().filter(|h| !h.is_empty());
    expand_tilde_with(value, home.as_deref())
}

/// `expand_tilde` with an explicit home directory (`None` leaves the value untouched). Pure — no
/// environment access — so it is testable without mutating the process environment.
fn expand_tilde_with(value: &str, home: Option<&str>) -> String {
    let Some(home) = home else {
        return value.to_string();
    };
    if value == "~" {
        return home.to_string();
    }
    if let Some(rest) = value.strip_prefix("~/") {
        return format!("{home}/{rest}");
    }
    // `--flag=~/path`
    if let Some(eq) = value.find("=~/") {
        let (head, tail) = value.split_at(eq + 1); // include '='
        return format!("{head}{home}/{}", &tail[2..]);
    }
    value.to_string()
}

/// POSIX single-quote a string so a shell treats it as one literal word.
fn shell_quote(value: &str) -> String {
    if !value.is_empty()
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"@%_+=:,./-".contains(&b))
    {
        return value.to_string();
    }
    let mut out = String::with_capacity(value.len() + 2);
    out.push('\'');
    for ch in value.chars() {
        if ch == '\'' {
            out.push_str("'\\''");
        } else {
            out.push(ch);
        }
    }
    out.push('\'');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotes_only_when_needed() {
        assert_eq!(shell_quote("alacritty"), "alacritty");
        assert_eq!(shell_quote("--app-id=htop"), "--app-id=htop");
        assert_eq!(shell_quote("a b"), "'a b'");
        assert_eq!(shell_quote("it's"), "'it'\\''s'");
        assert_eq!(shell_quote(""), "''");
    }

    #[test]
    fn expands_tilde_forms() {
        let home = Some("/home/u");
        assert_eq!(expand_tilde_with("~", home), "/home/u");
        assert_eq!(expand_tilde_with("~/x/y", home), "/home/u/x/y");
        assert_eq!(expand_tilde_with("--dir=~/z", home), "--dir=/home/u/z");
        assert_eq!(expand_tilde_with("plain", home), "plain");
        assert_eq!(expand_tilde_with("/abs/~", home), "/abs/~");
        // With no home set, nothing is expanded.
        assert_eq!(expand_tilde_with("~/x", None), "~/x");
        assert_eq!(expand_tilde_with("~", None), "~");
    }

    #[test]
    fn joins_argv() {
        let argv = vec![
            "xdg-terminal-exec".into(),
            "--title".into(),
            "My Term".into(),
        ];
        assert_eq!(shell_join(&argv), "xdg-terminal-exec --title 'My Term'");
    }
}
