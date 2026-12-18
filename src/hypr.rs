//! The Hyprland interface.
//!
//! hyprgroup talks to the running compositor through `hyprctl`: `hyprctl -j <what>` for
//! state (monitors, workspaces, clients) and `hyprctl dispatch` / `hyprctl --batch` to act.
//! Shelling out to `hyprctl` is the canonical, dependency-free interface and it is exactly
//! what the rest of this machine's desktop tooling already uses (`~/.local/bin/desktop-layout`),
//! so hyprgroup and that tooling agree on what a workspace and a client are.

use std::process::Command;
use std::sync::OnceLock;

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
    /// Hyprland omits this for a client on a *named* workspace (it reports `address`/`name`
    /// only), so it must default; numbered workspaces always carry it. Matching keys off `name`
    /// for named targets, so a defaulted `0` here is never consulted for those clients.
    #[serde(default)]
    pub id: i64,
    #[serde(default)]
    pub name: String,
}

/// An existing workspace.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Workspace {
    /// Omitted by Hyprland for a *named* workspace (see [`WorkspaceRef::id`]); defaults, and
    /// matching keys off `name` for those, so a defaulted `0` is never consulted for them.
    #[serde(default)]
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

/// Which `hyprctl dispatch` calling convention the running compositor speaks.
///
/// Hyprland 0.57 replaced the string dispatcher syntax (`hyprctl dispatch workspace 2`) with a
/// Lua one (`hyprctl dispatch 'hl.dsp.focus({ workspace = "2" })'`). The old form is rejected on
/// 0.57+ and the new form is unknown before it, so hyprgroup detects which the live Hyprland
/// accepts and builds every dispatch to match rather than pinning a version.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DispatchMode {
    /// Pre-0.57: `hyprctl dispatch <dispatcher> <args...>`.
    Legacy,
    /// 0.57+: `hyprctl dispatch '<lua dispatcher expression>'`.
    Lua,
}

/// The detected dispatch convention, probed once and cached for the life of the process.
static DISPATCH_MODE: OnceLock<DispatchMode> = OnceLock::new();

/// Detect which dispatch convention the running Hyprland accepts, caching the result.
///
/// `hl.dsp.no_op()` is a do-nothing dispatcher that exists only under the Lua engine, so it
/// succeeds (printing `ok`) on 0.57+ and errors on older compositors. A probe that cannot run
/// `hyprctl` at all falls back to [`DispatchMode::Legacy`]; the real dispatch that follows then
/// surfaces the underlying failure with its own context.
fn dispatch_mode() -> DispatchMode {
    *DISPATCH_MODE.get_or_init(|| {
        let speaks_lua = Command::new("hyprctl")
            .args(["dispatch", "hl.dsp.no_op()"])
            .output()
            .ok()
            .filter(|out| out.status.success())
            .is_some_and(|out| String::from_utf8_lossy(&out.stdout).trim() == "ok");
        if speaks_lua {
            DispatchMode::Lua
        } else {
            DispatchMode::Legacy
        }
    })
}

/// Run `hyprctl dispatch <args...>`, treating anything but an `ok` result as an error. `args` is
/// a bare dispatcher and its parameters under [`DispatchMode::Legacy`], or a single Lua
/// dispatcher expression under [`DispatchMode::Lua`]; either way it is passed to `hyprctl` as
/// separate arguments, never through a shell.
fn run_dispatch(args: &[&str]) -> Result<()> {
    log::trace!("hyprctl dispatch {}", args.join(" "));
    let output = Command::new("hyprctl")
        .arg("dispatch")
        .args(args)
        .output()
        .context("running `hyprctl dispatch`")?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let trimmed = stdout.trim();
    if !output.status.success() {
        // Hyprland prints Lua dispatch errors on stdout and plainer ones on stderr; report both.
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail: Vec<&str> = [stderr.trim(), trimmed]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect();
        bail!(
            "hyprctl dispatch {} failed: {}",
            args.join(" "),
            detail.join("; ")
        );
    }
    // hyprctl prints "ok" on success and the error text (sometimes still exit 0) otherwise.
    if !trimmed.is_empty() && trimmed != "ok" {
        return Err(anyhow!("hyprctl dispatch {}: {trimmed}", args.join(" ")));
    }
    Ok(())
}

/// Launch `argv` so its first window opens on `workspace`, without moving the view there — an
/// `exec` with a `workspace … silent` rule, so the window is placed at creation rather than
/// opened-then-moved.
pub fn exec_on_workspace(workspace: &str, argv: &[String]) -> Result<()> {
    let command = shell_join(argv);
    match dispatch_mode() {
        DispatchMode::Legacy => {
            run_dispatch(&["exec", &format!("[workspace {workspace} silent]"), &command])
        }
        DispatchMode::Lua => run_dispatch(&[&lua_exec_on_workspace(workspace, &command)]),
    }
}

/// Move a mapped window to `workspace` without focusing it.
pub fn move_to_workspace_silent(address: &str, workspace: &str) -> Result<()> {
    match dispatch_mode() {
        DispatchMode::Legacy => run_dispatch(&[
            "movetoworkspacesilent",
            &format!("{workspace},address:{address}"),
        ]),
        DispatchMode::Lua => run_dispatch(&[&lua_move_to_workspace_silent(address, workspace)]),
    }
}

/// Move the active window to `workspace`. With `follow`, the view moves there too; otherwise the
/// window goes silently and the view stays put. Acts on the active window (no selector).
pub fn move_active_to_workspace(workspace: &str, follow: bool) -> Result<()> {
    match dispatch_mode() {
        DispatchMode::Legacy => {
            let disp = if follow {
                "movetoworkspace"
            } else {
                "movetoworkspacesilent"
            };
            run_dispatch(&[disp, workspace])
        }
        DispatchMode::Lua => run_dispatch(&[&lua_move_active_to_workspace(workspace, follow)]),
    }
}

/// Bind an existing workspace to a monitor (by connector or any monitor selector Hyprland
/// accepts). No view change.
pub fn move_workspace_to_monitor(workspace: &str, monitor: &str) -> Result<()> {
    match dispatch_mode() {
        DispatchMode::Legacy => {
            run_dispatch(&["moveworkspacetomonitor", &format!("{workspace} {monitor}")])
        }
        DispatchMode::Lua => run_dispatch(&[&lua_move_workspace_to_monitor(workspace, monitor)]),
    }
}

/// Focus a workspace (switches the active monitor to it if need be).
pub fn focus_workspace(workspace: &str) -> Result<()> {
    match dispatch_mode() {
        DispatchMode::Legacy => run_dispatch(&["workspace", workspace]),
        DispatchMode::Lua => run_dispatch(&[&lua_focus_workspace(workspace)]),
    }
}

/// Ask a window to close, the way Super+W does (the application may still prompt to save).
pub fn close_window(address: &str) -> Result<()> {
    match dispatch_mode() {
        DispatchMode::Legacy => run_dispatch(&["closewindow", &format!("address:{address}")]),
        DispatchMode::Lua => run_dispatch(&[&lua_close_window(address)]),
    }
}

// Lua dispatcher expressions for Hyprland 0.57+. Each returns one Lua expression that is handed
// to `hyprctl dispatch` as a single argument — never a shell. Selectors and command lines go
// through `lua_quote`, so a quote or backslash in a value cannot break out of the expression.

/// `exec_on_workspace` as a Lua `exec_cmd` dispatcher carrying a silent workspace rule.
fn lua_exec_on_workspace(workspace: &str, command: &str) -> String {
    format!(
        "hl.dsp.exec_cmd({}, {{ workspace = {} }})",
        lua_quote(command),
        lua_quote(&format!("{workspace} silent")),
    )
}

/// `move_to_workspace_silent` as a Lua `window.move` dispatcher that does not follow the window.
fn lua_move_to_workspace_silent(address: &str, workspace: &str) -> String {
    format!(
        "hl.dsp.window.move({{ workspace = {}, window = {}, follow = false }})",
        lua_quote(workspace),
        lua_quote(&format!("address:{address}")),
    )
}

/// `move_active_to_workspace` as a Lua `window.move` dispatcher with no window selector, so it
/// moves the active window; `follow` carries the view along.
fn lua_move_active_to_workspace(workspace: &str, follow: bool) -> String {
    format!(
        "hl.dsp.window.move({{ workspace = {}, follow = {follow} }})",
        lua_quote(workspace),
    )
}

/// `move_workspace_to_monitor` as a Lua `workspace.move` dispatcher.
fn lua_move_workspace_to_monitor(workspace: &str, monitor: &str) -> String {
    format!(
        "hl.dsp.workspace.move({{ workspace = {}, monitor = {} }})",
        lua_quote(workspace),
        lua_quote(monitor),
    )
}

/// `focus_workspace` as a Lua `focus` dispatcher.
fn lua_focus_workspace(workspace: &str) -> String {
    format!("hl.dsp.focus({{ workspace = {} }})", lua_quote(workspace))
}

/// `close_window` as a Lua `window.close` dispatcher.
fn lua_close_window(address: &str) -> String {
    format!(
        "hl.dsp.window.close({{ window = {} }})",
        lua_quote(&format!("address:{address}")),
    )
}

/// Quote `value` as a Lua double-quoted string literal, escaping everything that could break out
/// of it. Control characters become 3-digit decimal escapes (`\ddd`), which Lua reads
/// unambiguously whatever character follows.
fn lua_quote(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\{:03}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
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

    #[test]
    fn lua_quote_escapes_breakouts() {
        assert_eq!(lua_quote("htop"), r#""htop""#);
        assert_eq!(lua_quote(""), r#""""#);
        assert_eq!(lua_quote(r#"a "b" c"#), r#""a \"b\" c""#);
        assert_eq!(lua_quote(r"back\slash"), r#""back\\slash""#);
        assert_eq!(lua_quote("line\nbreak"), r#""line\nbreak""#);
        assert_eq!(lua_quote("tab\tgap"), r#""tab\tgap""#);
        // A control char becomes a zero-padded decimal escape, unambiguous before a digit.
        assert_eq!(lua_quote("\u{7}5"), r#""\0075""#);
    }

    #[test]
    fn builds_lua_dispatchers() {
        assert_eq!(
            lua_focus_workspace("31"),
            r#"hl.dsp.focus({ workspace = "31" })"#
        );
        assert_eq!(
            lua_focus_workspace("name:DEF"),
            r#"hl.dsp.focus({ workspace = "name:DEF" })"#
        );
        assert_eq!(
            lua_close_window("0x5570a"),
            r#"hl.dsp.window.close({ window = "address:0x5570a" })"#
        );
        assert_eq!(
            lua_move_workspace_to_monitor("11", "DP-2"),
            r#"hl.dsp.workspace.move({ workspace = "11", monitor = "DP-2" })"#
        );
        assert_eq!(
            lua_move_to_workspace_silent("0xabc", "12"),
            r#"hl.dsp.window.move({ workspace = "12", window = "address:0xabc", follow = false })"#
        );
    }

    #[test]
    fn builds_lua_exec_with_silent_rule() {
        let cmd = shell_join(&["kitty".into(), "--title".into(), "My Term".into()]);
        assert_eq!(
            lua_exec_on_workspace("name:DEF", &cmd),
            r#"hl.dsp.exec_cmd("kitty --title 'My Term'", { workspace = "name:DEF silent" })"#
        );
        // A double quote in the command stays inside the Lua string literal.
        assert_eq!(
            lua_exec_on_workspace("5", r#"echo "hi""#),
            r#"hl.dsp.exec_cmd("echo \"hi\"", { workspace = "5 silent" })"#
        );
    }

    #[test]
    fn parses_clients_on_named_and_numbered_workspaces() {
        // Hyprland 0.57 omits `workspace.id` for a client on a *named* workspace (it reports
        // `address`/`name` only); a numbered workspace carries `id`. Both must parse (#12).
        let json = r#"[
            {"address":"0xaaa","class":"org.omarchy.opencode","title":"OpenCode","pid":100,
             "workspace":{"address":"OPC","type":"normal","name":"OPC"}},
            {"address":"0xbbb","class":"kitty","title":"~","pid":200,
             "workspace":{"address":"20","id":20,"type":"normal","name":"20"}}
        ]"#;
        let clients: Vec<Client> = serde_json::from_str(json).expect("clients parse");
        assert_eq!(clients[0].workspace.id, 0, "named workspace: id defaults");
        assert_eq!(clients[0].workspace.name, "OPC");
        assert_eq!(clients[1].workspace.id, 20, "numbered workspace: id kept");
        assert_eq!(clients[1].workspace.name, "20");

        // `hyprctl -j workspaces` omits `id` for named workspaces the same way.
        let ws_json = r#"[
            {"name":"OPC","monitor":"DP-2","monitorID":1,"windows":1},
            {"id":20,"name":"20","monitor":"DP-2","monitorID":1,"windows":2}
        ]"#;
        let workspaces: Vec<Workspace> = serde_json::from_str(ws_json).expect("workspaces parse");
        assert_eq!(workspaces[0].id, 0);
        assert_eq!(workspaces[0].name, "OPC");
        assert_eq!(workspaces[1].id, 20);
    }
}
