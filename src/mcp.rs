//! A Model Context Protocol server over stdio.
//!
//! `hyprgroup mcp` speaks JSON-RPC 2.0 on stdin/stdout, one message per line (the MCP stdio
//! transport). It lets an agent read the live desktop and the groups, and change both: create,
//! edit, reorder and delete groups (saving the config), bring a group up or take it down,
//! capture the live desktop into a group, import the login layout, and move individual windows
//! between workspaces — optionally remembering a moved window as part of a group, which is how
//! an agent organises the desktop by function.
//!
//! The protocol core is initialize, ping, tools/list, tools/call over the stdio transport. Every
//! mutation reloads the config from disk first and republishes the bar state afterwards, so the
//! MCP server, the CLI and a shell panel never disagree.
//!
//! The stdio transport is trusted: whatever process spawned `hyprgroup mcp` can call every tool,
//! including launching the configured commands in a group. Only connect it to a local agent you
//! trust (see SECURITY.md).

use std::io::{BufRead, Read, Write};

use anyhow::Result;
use serde_json::{Value, json};

use crate::capture::{self, CaptureOptions};
use crate::config::{Config, Group, Workspace};
use crate::engine;
use crate::layout;

const PROTOCOL_VERSION: &str = "2024-11-05";

/// The largest MCP request line we will buffer. A well-formed message is far smaller; this only
/// stops an unterminated or absurd line from exhausting memory.
const MAX_LINE_BYTES: u64 = 8 * 1024 * 1024;

/// Run the stdio server until stdin closes.
pub fn run() -> Result<()> {
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    let mut reader = stdin.lock();
    let mut line = String::new();
    loop {
        line.clear();
        if read_line_capped(&mut reader, &mut line)? == 0 {
            break; // EOF
        }
        if line.trim().is_empty() {
            continue;
        }
        if let Some(value) = handle_line(&line) {
            serde_json::to_writer(&mut out, &value)?;
            out.write_all(b"\n")?;
            out.flush()?;
        }
    }
    Ok(())
}

/// Read one newline-terminated line into `buf` (lossy UTF-8), reading at most `MAX_LINE_BYTES`.
/// Returns the raw byte count (0 at EOF). An over-long line is truncated to the cap and the rest,
/// up to the next newline, is discarded in bounded chunks, so the stream resyncs and the truncated
/// prefix simply fails to parse as JSON — a hostile peer cannot exhaust memory with one long line.
fn read_line_capped(reader: &mut dyn BufRead, buf: &mut String) -> Result<usize> {
    let mut bytes = Vec::new();
    let n = reader.take(MAX_LINE_BYTES).read_until(b'\n', &mut bytes)?;
    if n as u64 == MAX_LINE_BYTES && bytes.last() != Some(&b'\n') {
        loop {
            let mut chunk = Vec::new();
            let m = reader.take(MAX_LINE_BYTES).read_until(b'\n', &mut chunk)?;
            if m == 0 || chunk.last() == Some(&b'\n') {
                break;
            }
        }
    }
    *buf = String::from_utf8_lossy(&bytes).into_owned();
    Ok(n)
}

/// Handle one line. Returns a response to write, or None for a notification.
fn handle_line(line: &str) -> Option<Value> {
    let msg: Value = match serde_json::from_str(line) {
        Ok(v) => v,
        Err(e) => return Some(error(Value::Null, -32700, &format!("parse error: {e}"))),
    };
    let id = msg.get("id").cloned().unwrap_or(Value::Null);
    let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
    let params = msg.get("params").cloned().unwrap_or(Value::Null);

    // Notifications (no id) get no reply.
    let is_notification = msg.get("id").is_none();

    match method {
        "initialize" => Some(ok(
            id,
            json!({
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": { "tools": { "listChanged": false } },
                "serverInfo": { "name": "hyprgroup", "version": env!("CARGO_PKG_VERSION") },
                "instructions": "Define and drive groupings of Hyprland virtual desktops. \
                    Read the desktop with list_monitors/list_workspaces/list_clients/status; \
                    manage groups with list_groups/get_group/create_group/update_group/\
                    delete_group/add_workspace/remove_workspace/reorder_groups; act with \
                    activate_group/park_group/toggle_group/switch_group/capture_group/\
                    import_login_layout/move_window/focus_workspace.",
            }),
        )),
        "ping" => Some(ok(id, json!({}))),
        "notifications/initialized" | "notifications/cancelled" => None,
        "tools/list" => Some(ok(id, json!({ "tools": tool_list() }))),
        "tools/call" => Some(call_tool(id, &params)),
        _ if is_notification => None,
        _ => Some(error(id, -32601, &format!("method not found: {method}"))),
    }
}

fn ok(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn error(id: Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

/// Dispatch `tools/call`.
fn call_tool(id: Value, params: &Value) -> Value {
    let name = params.get("name").and_then(Value::as_str).unwrap_or("");
    let args = params.get("arguments").cloned().unwrap_or(json!({}));
    match run_tool(name, &args) {
        Ok(value) => {
            let text = summarise(name, &value);
            ok(
                id,
                json!({
                    "content": [{ "type": "text", "text": text }],
                    "structuredContent": value,
                    "isError": false,
                }),
            )
        }
        Err(e) => ok(
            id,
            json!({
                "content": [{ "type": "text", "text": format!("{e:#}") }],
                "isError": true,
            }),
        ),
    }
}

/// The body of every tool. Returns structured JSON.
fn run_tool(name: &str, args: &Value) -> Result<Value> {
    match name {
        // --- reads -------------------------------------------------------------------------
        "list_groups" => {
            let config = Config::load()?;
            let statuses = engine::status(&config.groups).unwrap_or_default();
            let groups: Vec<Value> = config
                .groups
                .iter()
                .map(|g| {
                    let st = statuses.iter().find(|s| s.name == g.name);
                    json!({
                        "name": g.name,
                        "description": g.description,
                        "icon": g.icon,
                        "workspaces": g.workspaces.len(),
                        "active": st.map(|s| s.active).unwrap_or(false),
                        "windows_present": st.map(|s| s.windows_present),
                        "windows_expected": st.map(|s| s.windows_expected),
                    })
                })
                .collect();
            Ok(json!({ "groups": groups }))
        }
        "get_group" => {
            let config = Config::load()?;
            let group = require_group(&config, arg_str(args, "name")?)?;
            let status = engine::status(std::slice::from_ref(group))
                .ok()
                .and_then(|mut v| v.pop());
            Ok(json!({ "group": group, "status": status }))
        }
        "status" => Ok(serde_json::to_value(engine::full_status(
            &Config::load()?.groups,
        )?)?),
        "list_monitors" => Ok(json!({ "monitors": crate::hypr::monitors()? })),
        "list_workspaces" => Ok(json!({ "workspaces": crate::hypr::workspaces()? })),
        "list_clients" => {
            let mut clients = crate::hypr::clients()?;
            if let Some(target) = args.get("workspace").and_then(Value::as_str) {
                clients
                    .retain(|c| c.workspace.id.to_string() == target || c.workspace.name == target);
            }
            let out: Vec<Value> = clients
                .iter()
                .map(|c| {
                    json!({
                        "address": c.address, "class": c.class, "title": c.title,
                        "pid": c.pid, "workspace": c.workspace.id,
                        "workspace_name": c.workspace.name, "floating": c.floating,
                    })
                })
                .collect();
            Ok(json!({ "clients": out }))
        }

        // --- actions -----------------------------------------------------------------------
        "activate_group" => {
            let config = Config::load()?;
            let group = require_group(&config, arg_str(args, "name")?)?.clone();
            let focus = args.get("focus").and_then(Value::as_bool).unwrap_or(true);
            let report = engine::activate(&config.settings, &group, focus)?;
            republish(&config);
            Ok(report_json(&report))
        }
        "park_group" => {
            let config = Config::load()?;
            let group = require_group(&config, arg_str(args, "name")?)?.clone();
            let report = engine::park(&group)?;
            republish(&config);
            Ok(report_json(&report))
        }
        "toggle_group" => {
            let config = Config::load()?;
            let group = require_group(&config, arg_str(args, "name")?)?.clone();
            let status = engine::status(std::slice::from_ref(&group))?
                .pop()
                .expect("status() returns one entry per input group");
            let (action, report) = if status.active {
                ("parked", engine::park(&group)?)
            } else {
                let focus = args.get("focus").and_then(Value::as_bool).unwrap_or(true);
                (
                    "activated",
                    engine::activate(&config.settings, &group, focus)?,
                )
            };
            republish(&config);
            let mut j = report_json(&report);
            j["action"] = json!(action);
            Ok(j)
        }
        "switch_group" => {
            let config = Config::load()?;
            let group = require_group(&config, arg_str(args, "name")?)?.clone();
            let report = engine::switch(&group)?;
            republish(&config);
            Ok(report_json(&report))
        }
        "focus_workspace" => {
            crate::hypr::focus_workspace(arg_str(args, "workspace")?)?;
            Ok(json!({ "focused": arg_str(args, "workspace")? }))
        }
        "move_window" => move_window(args),

        // --- capture / import --------------------------------------------------------------
        "capture_group" => {
            let name = arg_str(args, "name")?;
            let opts = CaptureOptions {
                monitor: args
                    .get("monitor")
                    .and_then(Value::as_str)
                    .map(String::from),
                include_empty: args
                    .get("include_empty")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            };
            let group = capture::capture(name, &opts)?;
            save_group(
                group,
                args.get("replace")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            )
        }
        "import_login_layout" => {
            let name = args.get("name").and_then(Value::as_str).unwrap_or("login");
            let path = args
                .get("file")
                .and_then(Value::as_str)
                .map(std::path::PathBuf::from)
                .unwrap_or_else(layout::default_layout_path);
            let group = layout::import(name, &path)?;
            save_group(
                group,
                args.get("replace")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            )
        }

        // --- CRUD --------------------------------------------------------------------------
        "create_group" => {
            let group: Group = serde_json::from_value(args.clone())?;
            save_group(
                group,
                args.get("replace")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            )
        }
        "update_group" => update_group(args),
        "delete_group" => {
            let mut config = Config::load()?;
            let name = arg_str(args, "name")?;
            if config.remove_group(name).is_none() {
                anyhow::bail!("no group named {name:?}");
            }
            config.save()?;
            republish(&config);
            Ok(json!({ "deleted": name }))
        }
        "add_workspace" => {
            let mut config = Config::load()?;
            let name = arg_str(args, "group")?.to_string();
            let ws: Workspace =
                serde_json::from_value(args.get("workspace").cloned().unwrap_or(json!({})))?;
            let group = config
                .group_mut(&name)
                .ok_or_else(|| anyhow::anyhow!("no group named {name:?}"))?;
            group.workspaces.push(ws);
            let updated = group.clone();
            config.save()?;
            republish(&config);
            Ok(json!({ "group": updated }))
        }
        "remove_workspace" => {
            let mut config = Config::load()?;
            let name = arg_str(args, "group")?.to_string();
            let target = arg_str(args, "target")?.to_string();
            let group = config
                .group_mut(&name)
                .ok_or_else(|| anyhow::anyhow!("no group named {name:?}"))?;
            let before = group.workspaces.len();
            group.workspaces.retain(|w| w.target != target);
            if group.workspaces.len() == before {
                anyhow::bail!("group {name:?} has no workspace targeting {target:?}");
            }
            let updated = group.clone();
            config.save()?;
            republish(&config);
            Ok(json!({ "group": updated }))
        }
        "reorder_groups" => {
            let mut config = Config::load()?;
            let order: Vec<String> =
                serde_json::from_value(args.get("order").cloned().unwrap_or(json!([])))?;
            config.groups.sort_by_key(|g| {
                order
                    .iter()
                    .position(|n| n.eq_ignore_ascii_case(&g.name))
                    .unwrap_or(usize::MAX)
            });
            config.save()?;
            republish(&config);
            Ok(json!({ "order": config.groups.iter().map(|g| &g.name).collect::<Vec<_>>() }))
        }

        other => anyhow::bail!("unknown tool: {other}"),
    }
}

fn update_group(args: &Value) -> Result<Value> {
    let mut config = Config::load()?;
    let name = arg_str(args, "name")?.to_string();
    let group = config
        .group_mut(&name)
        .ok_or_else(|| anyhow::anyhow!("no group named {name:?}"))?;
    if let Some(v) = args.get("new_name").and_then(Value::as_str) {
        group.name = v.to_string();
    }
    if let Some(v) = args.get("description").and_then(Value::as_str) {
        group.description = v.to_string();
    }
    if args.get("icon").is_some() {
        group.icon = args.get("icon").and_then(Value::as_str).map(String::from);
    }
    if args.get("focus").is_some() {
        group.focus = args.get("focus").and_then(Value::as_str).map(String::from);
    }
    if let Some(ws) = args.get("workspaces") {
        group.workspaces = serde_json::from_value(ws.clone())?;
    }
    let updated = group.clone();
    config.save()?;
    republish(&config);
    Ok(json!({ "group": updated }))
}

/// Resolve the one open window a `move_window` call names: by exact `address`, else by a `class`
/// regex, else by `pid`. Pure over the client list, so it is unit-testable.
fn find_window<'a>(
    clients: &'a [crate::hypr::Client],
    args: &Value,
) -> Result<&'a crate::hypr::Client> {
    let found = if let Some(addr) = args.get("address").and_then(Value::as_str) {
        clients.iter().find(|c| c.address == addr)
    } else if let Some(pat) = args.get("class").and_then(Value::as_str) {
        let re = regex::Regex::new(pat)?;
        clients.iter().find(|c| re.is_match(&c.class))
    } else if let Some(pid) = args.get("pid").and_then(Value::as_i64) {
        clients.iter().find(|c| i64::from(c.pid) == pid)
    } else {
        anyhow::bail!("move_window needs one of: address, class, pid");
    };
    found.ok_or_else(|| anyhow::anyhow!("no matching window is open"))
}

fn move_window(args: &Value) -> Result<Value> {
    let clients = crate::hypr::clients()?;
    let client = find_window(&clients, args)?;

    // Resolve the destination: a raw workspace target, or a group's named workspace.
    let target = if let Some(t) = args.get("to_workspace").and_then(Value::as_str) {
        t.to_string()
    } else if let (Some(group), Some(ws_name)) = (
        args.get("group").and_then(Value::as_str),
        args.get("workspace").and_then(Value::as_str),
    ) {
        let config = Config::load()?;
        let g = require_group(&config, group)?;
        g.workspaces
            .iter()
            .find(|w| w.name.as_deref() == Some(ws_name) || w.target == ws_name)
            .map(|w| w.target.clone())
            .ok_or_else(|| anyhow::anyhow!("group {group:?} has no workspace {ws_name:?}"))?
    } else {
        anyhow::bail!("move_window needs `to_workspace`, or `group` + `workspace`");
    };

    engine::move_window(&client.address, &target)?;

    // Optionally remember the window as part of the destination group. If remember is asked for
    // but cannot be honored (no group, or no matching workspace in it), that is an error rather
    // than a silent drop — an agent should know its intent was not recorded.
    let mut remembered = false;
    if args
        .get("remember")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        let group_name = args.get("group").and_then(Value::as_str).ok_or_else(|| {
            anyhow::anyhow!("remember=true needs a `group` to remember the window in")
        })?;
        let mut config = Config::load()?;
        let group = config
            .group_mut(group_name)
            .ok_or_else(|| anyhow::anyhow!("no group named {group_name:?}"))?;
        let ws = group
            .workspaces
            .iter_mut()
            .find(|w| w.target == target)
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "group {group_name:?} has no workspace targeting {target:?} to remember it in"
                )
            })?;
        ws.windows.push(crate::config::Window {
            launch: client.argv(),
            class: Some(format!("^{}$", regex::escape(&client.class))),
            adopt: true,
            count: 1,
            ..Default::default()
        });
        config.save()?;
        republish(&config);
        remembered = true;
    }

    Ok(json!({
        "moved": client.address,
        "class": client.class,
        "to": target,
        "remembered": remembered,
    }))
}

// --- helpers ---------------------------------------------------------------------------------

fn arg_str<'a>(args: &'a Value, key: &str) -> Result<&'a str> {
    args.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow::anyhow!("missing required argument: {key}"))
}

fn require_group<'a>(config: &'a Config, name: &str) -> Result<&'a Group> {
    config
        .group(name)
        .ok_or_else(|| anyhow::anyhow!("no group named {name:?}"))
}

/// Save a new or replacement group into the config.
fn save_group(group: Group, replace: bool) -> Result<Value> {
    let mut config = Config::load()?;
    if let Some(existing) = config.group_mut(&group.name) {
        if !replace {
            anyhow::bail!(
                "a group named {:?} already exists (pass replace=true to overwrite)",
                group.name
            );
        }
        *existing = group.clone();
    } else {
        config.groups.push(group.clone());
    }
    config.save()?;
    republish(&config);
    Ok(json!({ "group": group }))
}

fn report_json(report: &engine::Report) -> Value {
    json!({
        "launched": report.launched,
        "adopted": report.adopted,
        "bound": report.bound,
        "closed": report.closed,
        "focused": report.focused,
        "notes": report.notes,
    })
}

/// Republish the bar state file after a change (best-effort).
fn republish(config: &Config) {
    if let Ok(status) = engine::full_status(&config.groups) {
        let _ = engine::write_state_file(&status);
    }
}

fn summarise(name: &str, value: &Value) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| format!("{name} ok"))
}

/// The `tools/list` catalogue.
fn tool_list() -> Vec<Value> {
    fn tool(name: &str, description: &str, props: Value, required: &[&str]) -> Value {
        json!({
            "name": name,
            "description": description,
            "inputSchema": {
                "type": "object",
                "properties": props,
                "required": required,
                "additionalProperties": true,
            },
        })
    }
    let s = || json!({ "type": "string" });
    let b = || json!({ "type": "boolean" });
    vec![
        tool(
            "list_groups",
            "List every group with its live status.",
            json!({}),
            &[],
        ),
        tool(
            "get_group",
            "Get one group's full definition and live status.",
            json!({ "name": s() }),
            &["name"],
        ),
        tool(
            "status",
            "The whole bar-facing status: the focused workspace, the groups that own it, and each group's state.",
            json!({}),
            &[],
        ),
        tool(
            "list_monitors",
            "List connected monitors (connector, description, active workspace).",
            json!({}),
            &[],
        ),
        tool(
            "list_workspaces",
            "List the live Hyprland workspaces.",
            json!({}),
            &[],
        ),
        tool(
            "list_clients",
            "List open windows, optionally only those on one workspace (by id or name).",
            json!({ "workspace": s() }),
            &[],
        ),
        tool(
            "activate_group",
            "Bring a group up: adopt and launch its windows, bind its workspaces to their monitors, then focus it.",
            json!({ "name": s(), "focus": b() }),
            &["name"],
        ),
        tool(
            "park_group",
            "Take a group down: close the windows it owns.",
            json!({ "name": s() }),
            &["name"],
        ),
        tool(
            "toggle_group",
            "Activate the group if it is down, park it if it is up.",
            json!({ "name": s(), "focus": b() }),
            &["name"],
        ),
        tool(
            "switch_group",
            "Switch to a group: show its workspace on every monitor at once, instantly. Pure focus — launches, moves and closes nothing; use it to move between groups that are already up.",
            json!({ "name": s() }),
            &["name"],
        ),
        tool(
            "focus_workspace",
            "Focus a workspace by id or name.",
            json!({ "workspace": s() }),
            &["workspace"],
        ),
        tool(
            "move_window",
            "Move one open window to a workspace (by raw target, or a group's named workspace). With remember=true, also add it to that group's workspace.",
            json!({ "address": s(), "class": s(), "pid": { "type": "integer" },
                    "to_workspace": s(), "group": s(), "workspace": s(), "remember": b() }),
            &[],
        ),
        tool(
            "capture_group",
            "Snapshot the live desktop into a new group (real, re-launchable windows).",
            json!({ "name": s(), "monitor": s(), "include_empty": b(), "replace": b() }),
            &["name"],
        ),
        tool(
            "import_login_layout",
            "Build a group from ~/.config/omarchy/desktop-layout.json.",
            json!({ "name": s(), "file": s(), "replace": b() }),
            &[],
        ),
        tool(
            "create_group",
            "Create a group from a full definition (name, description?, icon?, focus?, workspace[]).",
            json!({ "name": s(), "description": s(), "icon": s(), "focus": s(),
                    "workspace": { "type": "array" }, "replace": b() }),
            &["name"],
        ),
        tool(
            "update_group",
            "Patch a group: rename, change description/icon/focus, or replace its workspaces.",
            json!({ "name": s(), "new_name": s(), "description": s(), "icon": s(),
                    "focus": s(), "workspaces": { "type": "array" } }),
            &["name"],
        ),
        tool(
            "delete_group",
            "Delete a group.",
            json!({ "name": s() }),
            &["name"],
        ),
        tool(
            "add_workspace",
            "Append a workspace to a group.",
            json!({ "group": s(), "workspace": { "type": "object" } }),
            &["group", "workspace"],
        ),
        tool(
            "remove_workspace",
            "Remove a group's workspace by its target.",
            json!({ "group": s(), "target": s() }),
            &["group", "target"],
        ),
        tool(
            "reorder_groups",
            "Reorder the groups by a list of names.",
            json!({ "order": { "type": "array", "items": { "type": "string" } } }),
            &["order"],
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initialize_reports_protocol_and_name() {
        let req = r#"{"jsonrpc":"2.0","id":1,"method":"initialize"}"#;
        let resp = handle_line(req).unwrap();
        assert_eq!(resp["result"]["protocolVersion"], PROTOCOL_VERSION);
        assert_eq!(resp["result"]["serverInfo"]["name"], "hyprgroup");
    }

    #[test]
    fn tools_list_is_nonempty_and_well_formed() {
        let req = r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#;
        let resp = handle_line(req).unwrap();
        let tools = resp["result"]["tools"].as_array().unwrap();
        assert!(tools.len() >= 15);
        for t in tools {
            assert!(t["name"].is_string());
            assert!(t["description"].is_string());
            assert_eq!(t["inputSchema"]["type"], "object");
        }
    }

    #[test]
    fn notification_gets_no_reply() {
        assert!(handle_line(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#).is_none());
    }

    #[test]
    fn unknown_method_errors() {
        let resp = handle_line(r#"{"jsonrpc":"2.0","id":3,"method":"nope"}"#).unwrap();
        assert_eq!(resp["error"]["code"], -32601);
    }

    #[test]
    fn read_line_capped_reads_lines_and_eof() {
        use std::io::Cursor;
        let mut r = Cursor::new(b"{\"a\":1}\n{\"b\":2}\n".to_vec());
        let mut line = String::new();
        assert!(read_line_capped(&mut r, &mut line).unwrap() > 0);
        assert_eq!(line.trim(), r#"{"a":1}"#);
        read_line_capped(&mut r, &mut line).unwrap();
        assert_eq!(line.trim(), r#"{"b":2}"#);
        assert_eq!(read_line_capped(&mut r, &mut line).unwrap(), 0); // EOF
    }

    fn client(address: &str, class: &str, pid: i32) -> crate::hypr::Client {
        crate::hypr::Client {
            address: address.into(),
            class: class.into(),
            title: String::new(),
            pid,
            mapped: true,
            hidden: false,
            floating: false,
            workspace: crate::hypr::WorkspaceRef::default(),
        }
    }

    #[test]
    fn find_window_by_address_class_pid() {
        let clients = vec![
            client("0xaaa", "firefox", 100),
            client("0xbbb", "Alacritty", 200),
        ];
        // by address
        assert_eq!(
            find_window(&clients, &json!({ "address": "0xbbb" }))
                .unwrap()
                .class,
            "Alacritty"
        );
        // by class regex
        assert_eq!(
            find_window(&clients, &json!({ "class": "^fire" }))
                .unwrap()
                .address,
            "0xaaa"
        );
        // by pid
        assert_eq!(
            find_window(&clients, &json!({ "pid": 200 }))
                .unwrap()
                .address,
            "0xbbb"
        );
    }

    #[test]
    fn find_window_errors() {
        let clients = vec![client("0xaaa", "firefox", 100)];
        // no matching window
        assert!(find_window(&clients, &json!({ "address": "0xzzz" })).is_err());
        // no criteria at all
        assert!(find_window(&clients, &json!({})).is_err());
        // invalid regex surfaces as an error, not a panic
        assert!(find_window(&clients, &json!({ "class": "(" })).is_err());
    }

    #[test]
    fn arg_str_requires_a_string() {
        assert_eq!(arg_str(&json!({ "name": "Work" }), "name").unwrap(), "Work");
        assert!(arg_str(&json!({ "name": 7 }), "name").is_err());
        assert!(arg_str(&json!({}), "name").is_err());
    }
}
