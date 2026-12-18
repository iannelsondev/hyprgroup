//! Bringing a group up, taking it down, and reading its live state.
//!
//! The matching rules are the same as `~/.local/bin/desktop-layout`: a window matches a spec
//! when its `class` matches the class regex and, where given, its title matches the title
//! regex and its process command line contains the `cmdline` substring. New windows are placed
//! at creation with a `[workspace N silent]` rule; windows that already exist (or that an app
//! opens on the wrong workspace, like a splash screen) are adopted by a short settle loop that
//! moves them silently. The view never jumps until the final focus.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use anyhow::Result;
use regex::Regex;

use crate::config::{Group, Settings, Window};
use crate::hypr::{self, Client, Monitor};

/// What a window spec, compiled once, matches.
struct Matcher {
    class: Option<Regex>,
    title: Option<Regex>,
    cmdline: Option<String>,
    has_any: bool,
}

impl Matcher {
    fn new(win: &Window) -> Result<Self> {
        let class = win.class.as_deref().map(Regex::new).transpose()?;
        let title = win.title.as_deref().map(Regex::new).transpose()?;
        let has_any = class.is_some() || title.is_some() || win.cmdline.is_some();
        Ok(Self {
            class,
            title,
            cmdline: win.cmdline.clone(),
            has_any,
        })
    }

    fn matches(&self, client: &Client) -> bool {
        if !self.has_any {
            return false; // launch-only spec: nothing to adopt
        }
        if let Some(re) = &self.class
            && !re.is_match(&client.class)
        {
            return false;
        }
        if let Some(re) = &self.title
            && !re.is_match(&client.title)
        {
            return false;
        }
        if let Some(sub) = &self.cmdline
            && !client.cmdline().contains(sub)
        {
            return false;
        }
        true
    }
}

/// Resolve a monitor selector to a connector name. Matches a connector exactly
/// (case-insensitively), else any substring of description/make/model/serial.
pub fn resolve_monitor<'a>(selector: &str, monitors: &'a [Monitor]) -> Option<&'a Monitor> {
    let sel = selector.trim();
    if sel.is_empty() {
        return None;
    }
    if let Some(m) = monitors.iter().find(|m| m.name.eq_ignore_ascii_case(sel)) {
        return Some(m);
    }
    let lower = sel.to_lowercase();
    monitors.iter().find(|m| {
        let haystack =
            format!("{} {} {} {}", m.description, m.make, m.model, m.serial).to_lowercase();
        haystack.contains(&lower)
    })
}

/// A line of outcome, collected so the CLI can print it and the MCP server can return it.
#[derive(Debug, Default)]
pub struct Report {
    pub launched: u32,
    pub adopted: u32,
    pub bound: u32,
    pub closed: u32,
    /// How many stranded windows `regroup` moved back to their slots.
    pub regrouped: u32,
    /// How many monitors `switch` moved to the group's workspace, or desktop focus/cycle acted.
    pub focused: u32,
    /// How many windows a desktop move relocated (0 or 1).
    pub moved: u32,
    pub notes: Vec<String>,
}

impl Report {
    fn note(&mut self, msg: impl Into<String>) {
        self.notes.push(msg.into());
    }
}

/// Resolve the raw workspace target for a group's focus setting.
fn focus_target(group: &Group) -> Option<String> {
    if let Some(focus) = &group.focus {
        // A workspace name wins; otherwise treat it as a raw target.
        if let Some(ws) = group
            .workspaces
            .iter()
            .find(|w| w.name.as_deref() == Some(focus.as_str()))
        {
            return Some(ws.target.clone());
        }
        return Some(focus.clone());
    }
    group.workspaces.first().map(|w| w.target.clone())
}

/// Plan which workspace to focus on each monitor to switch to `group`, and the order to focus them.
///
/// A group spans monitors; this picks one target per monitor it covers — the group's focus
/// workspace if it sits on that monitor, else the first of the group's workspaces on it (config
/// order) — and returns `(connector, target)` pairs. The focus workspace's monitor is placed last,
/// so focusing the list in order lands the cursor there. A workspace whose `monitor` selector
/// matches no connected output is skipped; if none resolve, the group's focus target is returned
/// alone, so a single-monitor group still switches. Pure: it reads only the group and the monitor
/// list, so it is unit-tested.
fn plan_switch(group: &Group, monitors: &[Monitor]) -> Vec<(String, String)> {
    let focus_tgt = focus_target(group);
    let mut chosen: Vec<(String, String)> = Vec::new();
    for ws in &group.workspaces {
        let Some(sel) = &ws.monitor else { continue };
        let Some(mon) = resolve_monitor(sel, monitors) else {
            continue;
        };
        let is_focus = focus_tgt.as_deref() == Some(ws.target.as_str());
        if let Some(slot) = chosen.iter_mut().find(|(c, _)| c == &mon.name) {
            if is_focus {
                slot.1 = ws.target.clone();
            }
        } else {
            chosen.push((mon.name.clone(), ws.target.clone()));
        }
    }
    // Focus the group's focus-workspace monitor last, so the cursor ends there.
    if let Some(ft) = &focus_tgt
        && let Some(pos) = chosen.iter().position(|(_, t)| t == ft)
    {
        let item = chosen.remove(pos);
        chosen.push(item);
    }
    // No workspace pinned to a connected monitor: still switch to the single focus target.
    if chosen.is_empty()
        && let Some(ft) = focus_tgt
    {
        chosen.push((String::new(), ft));
    }
    chosen
}

/// Switch to a group: show its workspace on every monitor it covers, instantly.
///
/// Pure focus — it launches nothing, moves nothing and closes nothing, so a group whose apps are
/// already up (brought up once at startup) simply comes to the front on every monitor, like
/// switching native virtual desktops. Reaching the compositor to list monitors is required; each
/// per-monitor focus is best-effort, and a failure is recorded in the report's notes.
pub fn switch(group: &Group) -> Result<Report> {
    log::info!("switching to group {:?}", group.name);
    let mut report = Report::default();
    let monitors = hypr::monitors()?;
    let plan = plan_switch(group, &monitors);
    if plan.is_empty() {
        report.note(format!(
            "group {:?} has no workspace on a connected monitor to switch to",
            group.name
        ));
        return Ok(report);
    }
    for (_, target) in &plan {
        match hypr::focus_workspace(target) {
            Ok(()) => report.focused += 1,
            Err(e) => report.note(format!("could not focus workspace {target}: {e}")),
        }
    }
    log::debug!(
        "switched to {:?}: focused {} monitor(s)",
        group.name,
        report.focused
    );
    Ok(report)
}

/// The first group that owns the workspace denoted by `id`/`name` (by numeric id or named target).
fn owning_group<'a>(groups: &'a [Group], id: i64, name: &str) -> Option<&'a Group> {
    groups.iter().find(|g| {
        g.workspaces
            .iter()
            .any(|w| same_workspace(&id, name, &w.target))
    })
}

/// The targets of `group`'s workspaces that live on the monitor with connector `connector`, in
/// config order. Pure, so it is unit-tested. A workspace with no `monitor`, or whose selector
/// matches no connected output, is left out.
fn group_desktops_on_monitor(group: &Group, connector: &str, monitors: &[Monitor]) -> Vec<String> {
    group
        .workspaces
        .iter()
        .filter_map(|w| {
            let mon = resolve_monitor(w.monitor.as_deref()?, monitors)?;
            (mon.name == connector).then(|| w.target.clone())
        })
        .collect()
}

/// Resolve the focused group's desktops on the focused monitor, with the index of the one in view.
/// Returns an empty list when no monitor is focused, or the focused workspace belongs to no group.
fn focused_desktops(groups: &[Group]) -> Result<(Vec<String>, Option<usize>)> {
    let monitors = hypr::monitors()?;
    let Some(focused) = monitors.iter().find(|m| m.focused) else {
        return Ok((Vec::new(), None));
    };
    let id = focused.active_workspace.id;
    let name = &focused.active_workspace.name;
    let Some(group) = owning_group(groups, id, name) else {
        return Ok((Vec::new(), None));
    };
    let targets = group_desktops_on_monitor(group, &focused.name, &monitors);
    let current = targets.iter().position(|t| same_workspace(&id, name, t));
    Ok((targets, current))
}

/// Focus the `n`-th desktop (1-indexed, config order) of the focused group on the focused monitor.
/// Out-of-range `n`, or a focused workspace in no group, is a no-op with a note — the keybind that
/// triggers it should never error.
pub fn focus_desktop(groups: &[Group], n: usize) -> Result<Report> {
    let mut report = Report::default();
    let (targets, _) = focused_desktops(groups)?;
    match n.checked_sub(1).and_then(|i| targets.get(i)) {
        Some(target) => match hypr::focus_workspace(target) {
            Ok(()) => report.focused += 1,
            Err(e) => report.note(format!("could not focus workspace {target}: {e}")),
        },
        None => report.note(format!(
            "no desktop {n} in the focused group on this monitor"
        )),
    }
    Ok(report)
}

/// Move the active window to the `n`-th desktop of the focused group on the focused monitor.
/// `follow` carries the view along; otherwise the window moves silently. Out-of-range is a no-op.
pub fn move_to_desktop(groups: &[Group], n: usize, follow: bool) -> Result<Report> {
    let mut report = Report::default();
    let (targets, _) = focused_desktops(groups)?;
    match n.checked_sub(1).and_then(|i| targets.get(i)) {
        Some(target) => match hypr::move_active_to_workspace(target, follow) {
            Ok(()) => report.moved += 1,
            Err(e) => report.note(format!("could not move window to workspace {target}: {e}")),
        },
        None => report.note(format!(
            "no desktop {n} in the focused group on this monitor"
        )),
    }
    Ok(report)
}

/// Focus the next (`delta > 0`) or previous (`delta < 0`) desktop of the focused group on the
/// focused monitor, wrapping. A no-op when the group has no desktops on this monitor.
pub fn cycle_desktop(groups: &[Group], delta: i64) -> Result<Report> {
    let mut report = Report::default();
    let (targets, current) = focused_desktops(groups)?;
    if targets.is_empty() {
        report.note("no group desktops on the focused monitor to cycle".to_string());
        return Ok(report);
    }
    let len = targets.len() as i64;
    let base = current.map(|c| c as i64).unwrap_or(0);
    let idx = (((base + delta) % len) + len) % len;
    let target = &targets[idx as usize];
    match hypr::focus_workspace(target) {
        Ok(()) => report.focused += 1,
        Err(e) => report.note(format!("could not focus workspace {target}: {e}")),
    }
    Ok(report)
}

/// Bring a group up: adopt and launch its windows, bind its workspaces to their monitors, then
/// focus it (unless `focus` is false).
///
/// Reaching the compositor at all (listing monitors, clients and workspaces) is required and
/// fails the call. Beyond that, the individual adopt / launch / bind / focus steps are
/// best-effort: a failure is recorded in the report's `notes` and the rest proceeds, so one
/// stubborn window never aborts bringing up the rest of the group.
pub fn activate(settings: &Settings, group: &Group, focus: bool) -> Result<Report> {
    log::info!("activating group {:?}", group.name);
    let mut report = Report::default();
    let monitors = hypr::monitors()?;
    let mut clients = hypr::clients()?;

    // Compile matchers once.
    let mut per_ws: Vec<Vec<(Matcher, &Window)>> = Vec::with_capacity(group.workspaces.len());
    for ws in &group.workspaces {
        let mut v = Vec::with_capacity(ws.windows.len());
        for win in &ws.windows {
            v.push((Matcher::new(win)?, win));
        }
        per_ws.push(v);
    }

    // 1. Adopt strays and launch what is missing.
    for (ws, matchers) in group.workspaces.iter().zip(&per_ws) {
        let target = &ws.target;
        for (matcher, win) in matchers {
            let matching: Vec<&Client> = clients.iter().filter(|c| matcher.matches(c)).collect();
            let on_target = matching
                .iter()
                .filter(|c| same_workspace(&c.workspace.id, &c.workspace.name, target))
                .count();

            if win.adopt {
                for c in &matching {
                    if !same_workspace(&c.workspace.id, &c.workspace.name, target) {
                        if hypr::move_to_workspace_silent(&c.address, target).is_ok() {
                            report.adopted += 1;
                        } else {
                            report.note(format!("workspace {target}: could not adopt {}", c.class));
                        }
                    }
                }
            }

            let present = if win.adopt { matching.len() } else { on_target };
            let need = win.count.saturating_sub(present);
            for _ in 0..need {
                if win.launch.is_empty() {
                    report.note(format!(
                        "workspace {target}: no window matches {} and it has no launch command",
                        describe_win(win)
                    ));
                    break;
                }
                match hypr::exec_on_workspace(target, &win.launch) {
                    Ok(()) => report.launched += 1,
                    Err(e) => report.note(format!(
                        "workspace {target}: launch `{}` failed: {e}",
                        win.launch.join(" ")
                    )),
                }
            }
        }
    }

    // 2. Settle: keep adopting late/relocated windows until nothing moves for `settle_secs` or
    // `deadline_secs` passes. Only runs when some spec can adopt.
    let adoptable: Vec<(usize, &Matcher, &str)> = group
        .workspaces
        .iter()
        .zip(&per_ws)
        .enumerate()
        .flat_map(|(i, (ws, matchers))| {
            matchers
                .iter()
                .filter(|(_, w)| w.adopt)
                .map(move |(m, _)| (i, m, ws.target.as_str()))
        })
        .collect();
    if !adoptable.is_empty() && (report.launched > 0 || report.adopted > 0) {
        // Config validation already bounds these; try_from keeps a bad value (inf/NaN/overflow)
        // from ever panicking here, falling back to the Settings defaults (45 s / 6 s).
        let deadline = Instant::now()
            + Duration::try_from_secs_f64(settings.deadline_secs)
                .unwrap_or_else(|_| Duration::from_secs(45));
        let settle = Duration::try_from_secs_f64(settings.settle_secs)
            .unwrap_or_else(|_| Duration::from_secs(6));
        let mut last_move = Instant::now();
        loop {
            std::thread::sleep(Duration::from_millis(400));
            clients = hypr::clients().unwrap_or(clients);
            let mut moved = false;
            let mut claimed: HashSet<String> = HashSet::new();
            for (_, matcher, target) in &adoptable {
                for c in &clients {
                    if claimed.contains(&c.address) {
                        continue;
                    }
                    if matcher.matches(c)
                        && !same_workspace(&c.workspace.id, &c.workspace.name, target)
                        && hypr::move_to_workspace_silent(&c.address, target).is_ok()
                    {
                        report.adopted += 1;
                        moved = true;
                        claimed.insert(c.address.clone());
                    }
                }
            }
            let now = Instant::now();
            if moved {
                last_move = now;
            }
            if now >= deadline || now.duration_since(last_move) >= settle {
                break;
            }
        }
    }

    // 3. Bind workspaces to their monitors (only ones that now exist).
    let live = hypr::workspaces()?;
    for ws in &group.workspaces {
        let Some(sel) = &ws.monitor else { continue };
        let exists = live
            .iter()
            .any(|w| same_workspace(&w.id, &w.name, &ws.target));
        if !exists {
            continue;
        }
        match resolve_monitor(sel, &monitors) {
            Some(mon) => {
                if hypr::move_workspace_to_monitor(&ws.target, &mon.name).is_ok() {
                    report.bound += 1;
                }
            }
            None => report.note(format!(
                "workspace {}: no connected monitor matches {sel:?}",
                ws.target
            )),
        }
    }

    // 4. Focus the group (best-effort: everything is already up).
    if focus
        && let Some(target) = focus_target(group)
        && let Err(e) = hypr::focus_workspace(&target)
    {
        report.note(format!("could not focus workspace {target}: {e}"));
    }

    log::debug!(
        "group {:?} up: launched {}, adopted {}, bound {}",
        group.name,
        report.launched,
        report.adopted,
        report.bound
    );
    Ok(report)
}

/// Take a group down: close the windows it owns. A workspace with window specs closes only the
/// windows matching them; a workspace with no specs closes every window on it (the group owns
/// that desktop). Windows are asked to close the way Super+W does.
pub fn park(group: &Group) -> Result<Report> {
    log::info!("parking group {:?}", group.name);
    let mut report = Report::default();
    let clients = hypr::clients()?;
    for ws in &group.workspaces {
        let matchers: Vec<Matcher> = ws.windows.iter().map(Matcher::new).collect::<Result<_>>()?;
        for c in &clients {
            if !same_workspace(&c.workspace.id, &c.workspace.name, &ws.target) {
                continue;
            }
            let owns = matchers.is_empty() || matchers.iter().any(|m| m.matches(c));
            if owns && hypr::close_window(&c.address).is_ok() {
                report.closed += 1;
            }
        }
    }
    log::debug!("group {:?} down: closed {}", group.name, report.closed);
    Ok(report)
}

/// Decide which stranded windows to rescue, as `(window address, destination target)` pairs.
///
/// Pure, so it is tested without a compositor. A window is *stranded* when it matches a group's
/// window spec but currently sits on a workspace that is not a configured slot of any group —
/// the shape Hyprland leaves when it re-homes an unplugged monitor's windows onto low free ids.
/// Such a window is scheduled to move to its spec's workspace. A window already on its slot, or on
/// any other configured slot, is left alone; a slot whose monitor is not connected is skipped,
/// since its windows cannot be placed until it returns. Each window is moved at most once.
fn regroup_moves(
    groups: &[Group],
    monitors: &[Monitor],
    clients: &[Client],
) -> Result<Vec<(String, String)>> {
    let configured: Vec<&str> = groups
        .iter()
        .flat_map(|g| g.workspaces.iter())
        .map(|w| w.target.as_str())
        .collect();
    let mut moves = Vec::new();
    let mut claimed: HashSet<&str> = HashSet::new();
    for group in groups {
        for ws in &group.workspaces {
            // Only place onto a slot whose monitor is connected now; a slot whose monitor is gone
            // cannot receive its windows, and regroup runs again when it returns.
            if let Some(sel) = &ws.monitor
                && resolve_monitor(sel, monitors).is_none()
            {
                continue;
            }
            for win in &ws.windows {
                let matcher = Matcher::new(win)?;
                for c in clients {
                    if claimed.contains(c.address.as_str()) || !matcher.matches(c) {
                        continue;
                    }
                    // On its slot, or on some other legitimate configured slot: leave it alone.
                    let on_slot = configured
                        .iter()
                        .any(|t| same_workspace(&c.workspace.id, &c.workspace.name, t));
                    if on_slot {
                        continue;
                    }
                    moves.push((c.address.clone(), ws.target.clone()));
                    claimed.insert(c.address.as_str());
                }
            }
        }
    }
    Ok(moves)
}

/// Rescue windows stranded on workspaces no configured slot owns back to their slots, silently.
///
/// Never launches, and never touches a window already on a configured workspace — it only undoes
/// the stranding Hyprland does when a monitor is unplugged and its windows are re-homed onto free
/// low ids, which the compositor's own reconciliation returns as workspaces but not as windows.
/// Meant to run from a `monitor.added` hook, after that reconciliation.
pub fn regroup(groups: &[Group]) -> Result<Report> {
    log::info!("regrouping stranded windows");
    let monitors = hypr::monitors()?;
    let clients = hypr::clients()?;
    let moves = regroup_moves(groups, &monitors, &clients)?;
    let mut report = Report::default();
    for (address, target) in moves {
        match hypr::move_to_workspace_silent(&address, &target) {
            Ok(()) => report.regrouped += 1,
            Err(e) => {
                report.note(format!(
                    "workspace {target}: could not regroup {address}: {e}"
                ));
            }
        }
    }
    log::debug!("regroup: moved {} stranded window(s)", report.regrouped);
    Ok(report)
}

/// How long to wait after closing a parked window before signalling a process that is still
/// running — time for the app to exit on its own first.
const PARK_GRACE: Duration = Duration::from_secs(8);

/// A window that was running when a workspace was parked, so `unpark` reopens exactly it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct ParkedWindow {
    target: String,
    launch: Vec<String>,
}

/// The record of one park, written to `$XDG_RUNTIME_DIR/hyprgroup/parked.json`, so a later
/// `unpark` restores exactly what was closed — and so a second park of the same session is a
/// no-op, which keeps a config reload mid-session from re-parking an app reopened by hand.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct ParkedSession {
    session: String,
    windows: Vec<ParkedWindow>,
}

fn parked_path() -> std::path::PathBuf {
    runtime_dir().join("hyprgroup").join("parked.json")
}

fn read_parked() -> Option<ParkedSession> {
    serde_json::from_str(&std::fs::read_to_string(parked_path()).ok()?).ok()
}

/// The workspaces a park/unpark names, matched by workspace `name` (case-insensitively) or raw
/// `target`, across every group, de-duplicated by target so a workspace shared by two groups is
/// handled once.
fn workspaces_named<'a>(
    groups: &'a [Group],
    names: &[String],
) -> Vec<&'a crate::config::Workspace> {
    let mut out: Vec<&crate::config::Workspace> = Vec::new();
    for group in groups {
        for ws in &group.workspaces {
            let matches = names.iter().any(|n| {
                ws.name
                    .as_deref()
                    .is_some_and(|w| w.eq_ignore_ascii_case(n))
                    || ws.target == *n
            });
            if matches && !out.iter().any(|w| w.target == ws.target) {
                out.push(ws);
            }
        }
    }
    out
}

/// What a park entails, decided without side effects so it can be tested: the window addresses to
/// close, the windows to record for `unpark`, and the process regexes to signal afterwards.
///
/// A workspace's window is closed when it matches a spec (or, for a spec-less workspace, whenever
/// it is on that workspace — the group owns the desktop). A spec is recorded for reopen when it
/// was running (a matching window is on the workspace, or its `process` regex matches a live
/// process) and it has a launch command. Each spec with a `process` regex contributes it to the
/// signal list.
fn plan_park(
    workspaces: &[&crate::config::Workspace],
    clients: &[Client],
    procs: &[(i32, String)],
) -> Result<(Vec<String>, Vec<ParkedWindow>, Vec<String>)> {
    let mut close = Vec::new();
    let mut record = Vec::new();
    let mut regexes = Vec::new();
    for ws in workspaces {
        let matchers: Vec<Matcher> = ws.windows.iter().map(Matcher::new).collect::<Result<_>>()?;
        let on_ws: Vec<&Client> = clients
            .iter()
            .filter(|c| same_workspace(&c.workspace.id, &c.workspace.name, &ws.target))
            .collect();
        // Close the desktop's windows: matching ones, or all of them when the workspace has no
        // specs (the group owns the whole desktop).
        for c in &on_ws {
            if matchers.is_empty() || matchers.iter().any(|m| m.matches(c)) {
                close.push(c.address.clone());
            }
        }
        for (win, matcher) in ws.windows.iter().zip(&matchers) {
            let proc_live = win
                .process
                .as_deref()
                .map(Regex::new)
                .transpose()?
                .is_some_and(|re| procs.iter().any(|(_, cmd)| re.is_match(cmd)));
            let window_live = on_ws.iter().any(|c| matcher.matches(c));
            if (window_live || proc_live) && !win.launch.is_empty() {
                record.push(ParkedWindow {
                    target: ws.target.clone(),
                    launch: win.launch.clone(),
                });
            }
            if let Some(pat) = &win.process {
                regexes.push(pat.clone());
            }
        }
    }
    Ok((close, record, regexes))
}

/// The pids whose command line matches `re`, never this process and never pid 0/1. Pure, so the
/// self-exclusion that keeps a broad regex from ever signalling hyprgroup itself is testable.
fn pids_matching(re: &Regex, procs: &[(i32, String)], self_pid: i32) -> Vec<i32> {
    procs
        .iter()
        .filter(|(pid, cmd)| *pid > 1 && *pid != self_pid && re.is_match(cmd))
        .map(|(pid, _)| *pid)
        .collect()
}

/// Every pid with a readable, non-empty command line under `/proc`.
fn proc_cmdlines() -> Vec<(i32, String)> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return out;
    };
    for entry in entries.flatten() {
        let Ok(pid) = entry.file_name().to_string_lossy().parse::<i32>() else {
            continue;
        };
        if let Ok(bytes) = std::fs::read(format!("/proc/{pid}/cmdline")) {
            let cmd = String::from_utf8_lossy(&bytes)
                .replace('\0', " ")
                .trim()
                .to_string();
            if !cmd.is_empty() {
                out.push((pid, cmd));
            }
        }
    }
    out
}

/// Park the named desktops: close their windows, remember what was running so `unpark` can reopen
/// it, and — after a grace — `SIGTERM` any process whose `process` regex still matches, for an app
/// that lives on with no window. Parking a `session` already recorded is a no-op, so a reload
/// mid-session never re-parks.
pub fn park_session(groups: &[Group], session: &str, names: &[String]) -> Result<Report> {
    let mut report = Report::default();
    if read_parked().is_some_and(|p| p.session == session) {
        report.note(format!("session {session} is already parked"));
        return Ok(report);
    }
    let workspaces = workspaces_named(groups, names);
    let clients = hypr::clients()?;
    let procs = proc_cmdlines();
    let (close, record, regexes) = plan_park(&workspaces, &clients, &procs)?;

    for address in &close {
        if hypr::close_window(address).is_ok() {
            report.closed += 1;
        }
    }
    // Record before signalling: unpark must be able to restore even if a kill or a crash follows.
    crate::config::write_atomic(
        &parked_path(),
        &serde_json::to_vec(&ParkedSession {
            session: session.to_string(),
            windows: record,
        })?,
    )?;

    if !regexes.is_empty() {
        std::thread::sleep(PARK_GRACE);
        // SAFETY: getpid is always safe and never fails.
        let self_pid = unsafe { libc::getpid() };
        let survivors = proc_cmdlines();
        for pat in &regexes {
            let re = Regex::new(pat)?;
            for pid in pids_matching(&re, &survivors, self_pid) {
                // SIGTERM (not SIGKILL): ask the process to exit, as closing its window would.
                unsafe { libc::kill(pid, libc::SIGTERM) };
                report.note(format!("sent SIGTERM to pid {pid} ({pat})"));
            }
        }
    }
    log::info!(
        "parked session {session}: closed {} window(s)",
        report.closed
    );
    Ok(report)
}

/// Reopen exactly what the last [`park_session`] closed, placed silently so the view never moves,
/// then forget the record. Nothing parked is a no-op.
pub fn unpark() -> Result<Report> {
    let mut report = Report::default();
    let Some(parked) = read_parked() else {
        report.note("nothing is parked");
        return Ok(report);
    };
    for win in &parked.windows {
        match hypr::exec_on_workspace(&win.target, &win.launch) {
            Ok(()) => report.launched += 1,
            Err(e) => report.note(format!(
                "workspace {}: could not reopen `{}`: {e}",
                win.target,
                win.launch.join(" ")
            )),
        }
    }
    let _ = std::fs::remove_file(parked_path());
    log::info!("unparked: reopened {} window(s)", report.launched);
    Ok(report)
}

/// The live state of one group.
#[derive(Debug, Clone, serde::Serialize)]
pub struct GroupStatus {
    pub name: String,
    /// How many of the group's workspaces currently exist with at least one window.
    pub workspaces_present: usize,
    pub workspaces_total: usize,
    /// How many matching windows are currently open across the group.
    pub windows_present: usize,
    /// The sum of the group's `count`s — how many it expects.
    pub windows_expected: usize,
    /// True when the group looks fully up: it expects windows and at least that many are open.
    pub active: bool,
    /// Mirror of the group's `separator_before`: a shell switcher draws a divider before this
    /// group's row to cluster groups into sections. Presentational only.
    pub separator_before: bool,
}

/// The whole live picture a bar needs in one object: what is focused and the state of every
/// group. Serialised to `hyprgroup status --json`, streamed by `hyprgroup watch`, and written
/// to `$XDG_RUNTIME_DIR/hyprgroup/state.json` so a bar widget can read a file or follow a pipe.
#[derive(Debug, Clone, serde::Serialize)]
pub struct EstateStatus {
    /// The focused workspace's id.
    pub focused_workspace: i64,
    /// The focused workspace's name.
    pub focused_workspace_name: String,
    /// The connector of the focused monitor.
    pub focused_monitor: String,
    /// Names of the groups that own the focused workspace (usually zero or one).
    pub focused_groups: Vec<String>,
    pub groups: Vec<GroupStatus>,
}

/// Compute the live status of every group in one pass over the current clients/workspaces.
pub fn status(groups: &[Group]) -> Result<Vec<GroupStatus>> {
    let clients = hypr::clients()?;
    let live = hypr::workspaces()?;
    groups
        .iter()
        .map(|g| group_status(g, &clients, &live))
        .collect()
}

/// Compute the full bar-facing status: focus plus every group's state, in one pass.
pub fn full_status(groups: &[Group]) -> Result<EstateStatus> {
    let clients = hypr::clients()?;
    let live = hypr::workspaces()?;
    let monitors = hypr::monitors()?;
    let focused = monitors.iter().find(|m| m.focused);
    let (fw_id, fw_name, fmon) = match focused {
        Some(m) => (
            m.active_workspace.id,
            m.active_workspace.name.clone(),
            m.name.clone(),
        ),
        None => (0, String::new(), String::new()),
    };
    let group_statuses: Vec<GroupStatus> = groups
        .iter()
        .map(|g| group_status(g, &clients, &live))
        .collect::<Result<_>>()?;
    let focused_groups = groups
        .iter()
        .filter(|g| {
            g.workspaces
                .iter()
                .any(|w| same_workspace(&fw_id, &fw_name, &w.target))
        })
        .map(|g| g.name.clone())
        .collect();
    Ok(EstateStatus {
        focused_workspace: fw_id,
        focused_workspace_name: fw_name,
        focused_monitor: fmon,
        focused_groups,
        groups: group_statuses,
    })
}

/// Atomically write the bar state file at `$XDG_RUNTIME_DIR/hyprgroup/state.json`. Best-effort:
/// a bar reads it, nothing depends on it existing.
pub fn write_state_file(status: &EstateStatus) -> Result<std::path::PathBuf> {
    let path = runtime_dir().join("hyprgroup").join("state.json");
    crate::config::write_atomic(&path, &serde_json::to_vec(status)?)?;
    Ok(path)
}

/// The human label for one Hyprland workspace, for a bar that shows named desktops.
///
/// This is the static, config-derived companion to the live [`EstateStatus`]: it changes only
/// when the config does, so a bar can watch it as a separate, rarely-churning file instead of
/// re-reading names on every focus change.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct WorkspaceLabel {
    /// The numeric Hyprland workspace id.
    pub id: i64,
    /// The human name to show for it, if the config gave one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The name of the group that owns this workspace. A bar uses it to show, per monitor, only
    /// the desktops of the group that owns the focused workspace, instead of every group blended.
    /// When an id appears in more than one group, this is the first group to claim it (matching
    /// the name dedup above).
    pub group: String,
}

/// The on-disk shape of the labels file: a single `workspaces` array, in bar order.
#[derive(serde::Serialize)]
struct LabelsFile<'a> {
    workspaces: &'a [WorkspaceLabel],
}

/// The ordered, de-duplicated workspace labels a bar needs, derived from the config.
///
/// Only workspaces with a numeric `target` appear (a bar labels workspaces by id; a `name:`
/// target has no id until it exists live). Workspaces are emitted in the order they appear across
/// the groups — that config order *is* the bar's display order, so arranging the config arranges
/// the bar. A workspace id that appears in more than one group is emitted once, keeping the first
/// occurrence's name. A workspace that launches nothing but carries a `name` still appears, so a
/// name-only desktop is labelled on the bar. Each label also carries its owning `group` (the first
/// group to claim the id), so a bar can scope a monitor to the focused group's desktops alone.
pub fn workspace_labels(groups: &[Group]) -> Vec<WorkspaceLabel> {
    let mut labels = Vec::new();
    let mut seen = HashSet::new();
    for group in groups {
        for ws in &group.workspaces {
            if let Ok(id) = ws.target.parse::<i64>()
                && seen.insert(id)
            {
                labels.push(WorkspaceLabel {
                    id,
                    name: ws.name.clone(),
                    group: group.name.clone(),
                });
            }
        }
    }
    labels
}

/// Atomically write the bar labels file at `$XDG_RUNTIME_DIR/hyprgroup/workspaces.json`.
/// Best-effort, like [`write_state_file`]: a bar reads it, nothing depends on it existing.
pub fn write_labels_file(labels: &[WorkspaceLabel]) -> Result<std::path::PathBuf> {
    let path = runtime_dir().join("hyprgroup").join("workspaces.json");
    crate::config::write_atomic(
        &path,
        &serde_json::to_vec(&LabelsFile { workspaces: labels })?,
    )?;
    Ok(path)
}

/// `$XDG_RUNTIME_DIR`, else `/run/user/<uid>`.
pub fn runtime_dir() -> std::path::PathBuf {
    if let Ok(dir) = std::env::var("XDG_RUNTIME_DIR")
        && !dir.is_empty()
    {
        return std::path::PathBuf::from(dir);
    }
    // SAFETY: getuid is always safe and never fails.
    let uid = unsafe { libc::getuid() };
    std::path::PathBuf::from(format!("/run/user/{uid}"))
}

fn group_status(
    group: &Group,
    clients: &[Client],
    live: &[hypr::Workspace],
) -> Result<GroupStatus> {
    let mut windows_present = 0usize;
    let mut windows_expected = 0usize;
    let mut satisfied = true;
    let mut present_ws = HashSet::new();

    for ws in &group.workspaces {
        if live
            .iter()
            .any(|w| same_workspace(&w.id, &w.name, &ws.target) && w.windows > 0)
        {
            present_ws.insert(ws.target.clone());
        }
        for win in &ws.windows {
            windows_expected += win.count;
            let matcher = Matcher::new(win)?;
            let hits = clients.iter().filter(|c| matcher.matches(c)).count();
            windows_present += hits.min(win.count);
            if hits < win.count {
                satisfied = false;
            }
        }
    }

    Ok(GroupStatus {
        name: group.name.clone(),
        workspaces_present: present_ws.len(),
        workspaces_total: group.workspaces.len(),
        windows_present,
        windows_expected,
        active: windows_expected > 0 && satisfied,
        separator_before: group.separator_before,
    })
}

/// Move a single window (by its Hyprland address) to a workspace, without focusing it.
pub fn move_window(address: &str, target: &str) -> Result<()> {
    hypr::move_to_workspace_silent(address, target)
}

/// True when a client/workspace reference (id + name) denotes the target string, which may be
/// either a numeric id or a workspace name.
fn same_workspace(id: &i64, name: &str, target: &str) -> bool {
    if let Ok(n) = target.parse::<i64>() {
        return *id == n;
    }
    name == target || name == target.trim_start_matches("name:")
}

fn describe_win(win: &Window) -> String {
    if let Some(c) = &win.class {
        format!("class {c:?}")
    } else if !win.launch.is_empty() {
        format!("`{}`", win.launch.join(" "))
    } else {
        "(unspecified window)".into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hypr::WorkspaceRef;

    #[test]
    fn workspace_labels_are_ordered_deduped_and_numeric_only() {
        use crate::config::{Group, Workspace};
        let ws = |name: Option<&str>, target: &str| Workspace {
            name: name.map(String::from),
            target: target.into(),
            monitor: None,
            windows: Vec::new(),
        };
        let groups = vec![
            Group {
                name: "A".into(),
                workspaces: vec![
                    ws(Some("TER"), "11"),
                    ws(Some("AI"), "13"),
                    ws(None, "name:scratch"), // non-numeric target: no id, dropped
                ],
                ..Default::default()
            },
            Group {
                name: "B".into(),
                workspaces: vec![
                    ws(Some("TER-again"), "11"), // duplicate id 11: first name kept
                    ws(Some("SYS"), "31"),
                ],
                ..Default::default()
            },
        ];
        // Config order is bar order; id 11 appears once (keeping "TER" and group "A"); the `name:`
        // target is gone.
        assert_eq!(
            workspace_labels(&groups),
            vec![
                WorkspaceLabel {
                    id: 11,
                    name: Some("TER".into()),
                    group: "A".into(),
                },
                WorkspaceLabel {
                    id: 13,
                    name: Some("AI".into()),
                    group: "A".into(),
                },
                WorkspaceLabel {
                    id: 31,
                    name: Some("SYS".into()),
                    group: "B".into(),
                },
            ]
        );
    }

    #[test]
    fn label_json_omits_an_absent_name_but_keeps_the_group() {
        assert_eq!(
            serde_json::to_string(&WorkspaceLabel {
                id: 12,
                name: None,
                group: "Agentic Dev".into()
            })
            .unwrap(),
            r#"{"id":12,"group":"Agentic Dev"}"#
        );
        assert_eq!(
            serde_json::to_string(&WorkspaceLabel {
                id: 12,
                name: Some("WX".into()),
                group: "Agentic Dev".into()
            })
            .unwrap(),
            r#"{"id":12,"name":"WX","group":"Agentic Dev"}"#
        );
    }

    fn client(class: &str, title: &str, ws_id: i64) -> Client {
        Client {
            address: format!("0x{class}"),
            class: class.into(),
            title: title.into(),
            pid: 0,
            mapped: true,
            hidden: false,
            floating: false,
            workspace: WorkspaceRef {
                id: ws_id,
                name: format!("{ws_id}"),
            },
        }
    }

    fn mon(name: &str) -> Monitor {
        Monitor {
            id: 0,
            name: name.into(),
            description: String::new(),
            make: String::new(),
            model: String::new(),
            serial: String::new(),
            focused: false,
            active_workspace: WorkspaceRef::default(),
        }
    }

    /// A client with an explicit address, so a test can have two windows of the same class.
    fn client_at(address: &str, class: &str, ws_id: i64) -> Client {
        Client {
            address: address.into(),
            class: class.into(),
            title: String::new(),
            pid: 0,
            mapped: true,
            hidden: false,
            floating: false,
            workspace: WorkspaceRef {
                id: ws_id,
                name: ws_id.to_string(),
            },
        }
    }

    fn htop_group() -> Vec<Group> {
        use crate::config::{Group, Window, Workspace};
        vec![Group {
            name: "Sys".into(),
            workspaces: vec![
                Workspace {
                    name: Some("SYS".into()),
                    target: "33".into(),
                    monitor: Some("DP-1".into()),
                    windows: vec![Window {
                        class: Some("^htop$".into()),
                        adopt: true,
                        count: 1,
                        ..Default::default()
                    }],
                },
                // A second configured slot on the same monitor, with no windows of its own.
                Workspace {
                    target: "36".into(),
                    monitor: Some("DP-1".into()),
                    ..Default::default()
                },
            ],
            ..Default::default()
        }]
    }

    #[test]
    fn regroup_rescues_a_stranded_window_to_its_slot() {
        // htop stranded on workspace 3 (no configured slot owns it); its slot is 33.
        let moves = regroup_moves(&htop_group(), &[mon("DP-1")], &[client("htop", "", 3)]).unwrap();
        assert_eq!(moves, vec![("0xhtop".to_string(), "33".to_string())]);
    }

    #[test]
    fn regroup_leaves_windows_on_configured_slots() {
        // One htop on its own slot (33), one on another legitimate configured slot (36).
        let clients = [client_at("0x1", "htop", 33), client_at("0x2", "htop", 36)];
        let moves = regroup_moves(&htop_group(), &[mon("DP-1")], &clients).unwrap();
        assert!(
            moves.is_empty(),
            "configured-slot windows must be left alone"
        );
    }

    #[test]
    fn regroup_skips_slots_whose_monitor_is_absent() {
        // DP-1 is not connected, so the stranded htop cannot be placed and is left where it is.
        let moves =
            regroup_moves(&htop_group(), &[mon("HDMI-A-1")], &[client("htop", "", 3)]).unwrap();
        assert!(moves.is_empty());
    }

    #[test]
    fn pids_matching_never_signals_self_or_init() {
        let re = Regex::new("talon").unwrap();
        let procs = vec![
            (1, "/sbin/init talon".to_string()),     // pid 1: never
            (7, "hyprgroup park talon".to_string()), // this process: never, even if it matches
            (42, "/usr/bin/talon run".to_string()),
            (99, "firefox".to_string()), // no match
        ];
        assert_eq!(pids_matching(&re, &procs, 7), vec![42]);
    }

    fn rad_cam_groups() -> Vec<Group> {
        use crate::config::{Group, Window, Workspace};
        vec![Group {
            name: "Watch".into(),
            workspaces: vec![
                Workspace {
                    name: Some("RAD".into()),
                    target: "19".into(),
                    windows: vec![Window {
                        class: Some("^talon$".into()),
                        launch: vec!["talon-start".into()],
                        process: Some("talon".into()),
                        adopt: true,
                        count: 1,
                        ..Default::default()
                    }],
                    ..Default::default()
                },
                Workspace {
                    name: Some("CAM".into()),
                    target: "20".into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        }]
    }

    #[test]
    fn workspaces_named_matches_name_or_target_deduped() {
        let mut groups = rad_cam_groups();
        // A second group repeating RAD (same target) must not double it.
        groups.push(groups[0].clone());
        let found = workspaces_named(&groups, &["rad".into(), "20".into()]);
        let targets: Vec<&str> = found.iter().map(|w| w.target.as_str()).collect();
        assert_eq!(targets, vec!["19", "20"]);
    }

    #[test]
    fn plan_park_closes_matching_and_records_running_windows() {
        let groups = rad_cam_groups();
        let workspaces = workspaces_named(&groups, &["RAD".into()]);
        // A Talon window on RAD (19), and an unrelated window also on 19 that no spec matches.
        let clients = [
            client_at("0xt", "talon", 19),
            client_at("0xx", "chrome", 19),
        ];
        let (close, record, regexes) = plan_park(&workspaces, &clients, &[]).unwrap();
        // Only the matching window is closed; the Talon spec is recorded; its process regex listed.
        assert_eq!(close, vec!["0xt".to_string()]);
        assert_eq!(
            record,
            vec![ParkedWindow {
                target: "19".into(),
                launch: vec!["talon-start".into()],
            }]
        );
        assert_eq!(regexes, vec!["talon".to_string()]);
    }

    #[test]
    fn plan_park_records_a_windowless_process() {
        let groups = rad_cam_groups();
        let workspaces = workspaces_named(&groups, &["RAD".into()]);
        // No Talon window, but a live Talon process: the spec is still recorded for reopen.
        let procs = [(42, "/usr/bin/talon run".to_string())];
        let (close, record, _) = plan_park(&workspaces, &[], &procs).unwrap();
        assert!(close.is_empty());
        assert_eq!(record.len(), 1);
        assert_eq!(record[0].target, "19");
    }

    #[test]
    fn matcher_uses_class_and_title() {
        let win = Window {
            class: Some("^code$".into()),
            title: Some("project".into()),
            adopt: true,
            count: 1,
            ..Default::default()
        };
        let m = Matcher::new(&win).unwrap();
        assert!(m.matches(&client("code", "my project", 4)));
        assert!(!m.matches(&client("code", "other", 4)));
        assert!(!m.matches(&client("chrome", "my project", 4)));
    }

    #[test]
    fn launch_only_spec_matches_nothing() {
        let win = Window {
            launch: vec!["alacritty".into()],
            adopt: false,
            count: 1,
            ..Default::default()
        };
        let m = Matcher::new(&win).unwrap();
        assert!(!m.matches(&client("Alacritty", "", 1)));
    }

    fn ws(id: i64, windows: i64) -> hypr::Workspace {
        hypr::Workspace {
            id,
            name: id.to_string(),
            monitor: String::new(),
            monitor_id: 0,
            windows,
        }
    }

    fn one_window_group(win: Window) -> Group {
        Group {
            name: "G".into(),
            workspaces: vec![crate::config::Workspace {
                target: "1".into(),
                windows: vec![win],
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    fn code_spec(count: usize) -> Window {
        Window {
            class: Some("^code$".into()),
            adopt: true,
            count,
            ..Default::default()
        }
    }

    #[test]
    fn group_status_active_when_every_expected_window_is_present() {
        let g = one_window_group(code_spec(1));
        let s = group_status(&g, &[client("code", "", 1)], &[ws(1, 1)]).unwrap();
        assert_eq!(s.windows_expected, 1);
        assert_eq!(s.windows_present, 1);
        assert_eq!(s.workspaces_present, 1);
        assert_eq!(s.workspaces_total, 1);
        assert!(s.active);
    }

    #[test]
    fn group_status_inactive_when_short() {
        let g = one_window_group(code_spec(2)); // expects two
        let s = group_status(&g, &[client("code", "", 1)], &[ws(1, 1)]).unwrap();
        assert_eq!(s.windows_expected, 2);
        assert_eq!(s.windows_present, 1);
        assert!(!s.active);
    }

    #[test]
    fn group_status_caps_present_at_count_and_empty_ws_is_absent() {
        let g = one_window_group(code_spec(1)); // expects one
        // Two "code" windows open, but the workspace has 0 live windows reported.
        let s = group_status(
            &g,
            &[client("code", "a", 1), client("code", "b", 1)],
            &[ws(1, 0)],
        )
        .unwrap();
        assert_eq!(s.windows_present, 1); // capped at count
        assert_eq!(s.workspaces_present, 0); // ws has no windows → not "present"
        assert!(s.active); // expected met regardless of ws window count
    }

    #[test]
    fn focus_target_prefers_named_then_raw_then_first() {
        let named = Group {
            focus: Some("Tools".into()),
            workspaces: vec![
                crate::config::Workspace {
                    name: Some("Tools".into()),
                    target: "33".into(),
                    ..Default::default()
                },
                crate::config::Workspace {
                    target: "34".into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        assert_eq!(focus_target(&named).as_deref(), Some("33"));

        let raw = one_window_group_focus(Some("42"));
        assert_eq!(focus_target(&raw).as_deref(), Some("42"));

        let default = one_window_group_focus(None);
        assert_eq!(focus_target(&default).as_deref(), Some("1"));

        assert_eq!(focus_target(&Group::default()), None);
    }

    fn one_window_group_focus(focus: Option<&str>) -> Group {
        Group {
            focus: focus.map(String::from),
            workspaces: vec![crate::config::Workspace {
                target: "1".into(),
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    #[test]
    fn same_workspace_matches_id_or_name() {
        assert!(same_workspace(&33, "special", "33"));
        assert!(!same_workspace(&33, "special", "34"));
        assert!(same_workspace(&5, "notes", "notes"));
        assert!(same_workspace(&5, "notes", "name:notes"));
    }

    #[test]
    fn resolve_monitor_by_connector_and_description() {
        let monitors = vec![
            Monitor {
                id: 0,
                name: "DP-1".into(),
                description: "Dell Inc. DELL U3219Q 716PWP2".into(),
                make: "Dell".into(),
                model: "U3219Q".into(),
                serial: "716PWP2".into(),
                focused: true,
                active_workspace: WorkspaceRef::default(),
            },
            Monitor {
                id: 1,
                name: "DP-2".into(),
                description: "Dell Inc. DELL U5226KW 2J42PF4".into(),
                make: "Dell".into(),
                model: "U5226KW".into(),
                serial: "2J42PF4".into(),
                focused: false,
                active_workspace: WorkspaceRef::default(),
            },
        ];
        assert_eq!(resolve_monitor("dp-2", &monitors).unwrap().name, "DP-2");
        assert_eq!(resolve_monitor("U3219Q", &monitors).unwrap().name, "DP-1");
        assert_eq!(resolve_monitor("U5226KW", &monitors).unwrap().name, "DP-2");
        assert!(resolve_monitor("nope", &monitors).is_none());
    }

    fn two_monitors() -> Vec<Monitor> {
        vec![
            Monitor {
                id: 0,
                name: "DP-1".into(),
                description: "Dell U3219Q".into(),
                make: "Dell".into(),
                model: "U3219Q".into(),
                serial: String::new(),
                focused: true,
                active_workspace: WorkspaceRef::default(),
            },
            Monitor {
                id: 1,
                name: "DP-2".into(),
                description: "Dell U5226KW".into(),
                make: "Dell".into(),
                model: "U5226KW".into(),
                serial: String::new(),
                focused: false,
                active_workspace: WorkspaceRef::default(),
            },
        ]
    }

    // Agentic Dev: OPC on the 52-inch (U5226KW/DP-2); TRM, CLD, CDX on the 32-inch (U3219Q/DP-1).
    fn agentic_group(focus: &str) -> Group {
        let wsm = |name: &str, target: &str, mon: &str| crate::config::Workspace {
            name: Some(name.into()),
            target: target.into(),
            monitor: Some(mon.into()),
            ..Default::default()
        };
        Group {
            name: "Agentic Dev".into(),
            focus: Some(focus.into()),
            workspaces: vec![
                wsm("OPC", "12", "U5226KW"),
                wsm("TRM", "32", "U3219Q"),
                wsm("CLD", "35", "U3219Q"),
                wsm("CDX", "36", "U3219Q"),
            ],
            ..Default::default()
        }
    }

    #[test]
    fn plan_switch_one_target_per_monitor_focus_monitor_last() {
        let monitors = two_monitors();
        // One target per monitor: OPC on the 52-inch, the first (TRM) on the 32-inch. The focus
        // workspace's monitor (52-inch) is focused last, so the cursor lands there.
        assert_eq!(
            plan_switch(&agentic_group("OPC"), &monitors),
            vec![("DP-1".into(), "32".into()), ("DP-2".into(), "12".into()),]
        );
    }

    #[test]
    fn plan_switch_focus_workspace_wins_on_its_monitor() {
        let monitors = two_monitors();
        // Focus = CLD (on the 32-inch): CLD wins over TRM for that monitor, and its monitor is last.
        assert_eq!(
            plan_switch(&agentic_group("CLD"), &monitors),
            vec![("DP-2".into(), "12".into()), ("DP-1".into(), "35".into()),]
        );
    }

    #[test]
    fn plan_switch_skips_unconnected_monitors_and_falls_back_to_focus_target() {
        // A group pinned only to a monitor that is not connected yields the focus target alone, so
        // a single-monitor switch still happens.
        let group = Group {
            name: "Elsewhere".into(),
            focus: Some("X".into()),
            workspaces: vec![crate::config::Workspace {
                name: Some("X".into()),
                target: "90".into(),
                monitor: Some("NOPE".into()),
                ..Default::default()
            }],
            ..Default::default()
        };
        assert_eq!(
            plan_switch(&group, &two_monitors()),
            vec![(String::new(), "90".into())]
        );
    }

    #[test]
    fn group_desktops_on_monitor_lists_targets_in_config_order() {
        let monitors = two_monitors();
        let g = agentic_group("OPC");
        // 32-inch (DP-1): TRM, CLD, CDX in config order; 52-inch (DP-2): just OPC.
        assert_eq!(
            group_desktops_on_monitor(&g, "DP-1", &monitors),
            vec!["32".to_string(), "35".into(), "36".into()]
        );
        assert_eq!(
            group_desktops_on_monitor(&g, "DP-2", &monitors),
            vec!["12".to_string()]
        );
        // A monitor the group does not cover yields nothing.
        assert!(group_desktops_on_monitor(&g, "DP-9", &monitors).is_empty());
    }

    #[test]
    fn owning_group_finds_the_group_that_holds_a_workspace() {
        let groups = vec![agentic_group("OPC")];
        assert_eq!(
            owning_group(&groups, 35, "35").map(|g| g.name.as_str()),
            Some("Agentic Dev")
        );
        assert!(owning_group(&groups, 99, "99").is_none());
    }
}
