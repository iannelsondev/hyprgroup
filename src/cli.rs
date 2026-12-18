//! The command line.
//!
//! hyprgroup is a CLI/daemon: every job — bringing a group up or down, capturing the desktop,
//! deleting a group, feeding a bar, serving MCP — is a subcommand. The commands a bar, panel or
//! keybind calls (`up`, `down`, `toggle`, `menu`, `status`, `watch`) are the small, fast ones;
//! `watch` and the MCP server are the long-running ones. The UI lives in the shell (a
//! Quickshell/QML panel, a Waybar module, or the `menu` picker), not in this binary.

use std::io::Write;
use std::process::{Command, ExitCode, Stdio};

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};

use crate::capture::{self, CaptureOptions};
use crate::config::Config;
use crate::engine;
use crate::layout;
use crate::watch::{self, WatchOptions};

#[derive(Parser)]
#[command(
    name = "hyprgroup",
    version,
    about = "Groupings of Hyprland virtual desktops",
    long_about = "Define, activate and capture named groups of Hyprland workspaces. \
        A CLI/daemon: the UI is the shell's (a Quickshell/QML panel, a Waybar module, or \
        the `menu` picker). Run with no command to list the groups."
)]
struct Cli {
    /// Use this config file instead of the default.
    #[arg(long, global = true, value_name = "PATH")]
    config: Option<String>,
    /// Log more: `-v` for info, `-vv` for debug, `-vvv` for trace. Overridden by `RUST_LOG`.
    #[arg(short, long, global = true, action = clap::ArgAction::Count)]
    verbose: u8,
    /// Log less: only errors. Overridden by `RUST_LOG`.
    #[arg(short, long, global = true, conflicts_with = "verbose")]
    quiet: bool,
    #[command(subcommand)]
    command: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// List the groups and their live state.
    List {
        /// Machine-readable JSON.
        #[arg(long)]
        json: bool,
    },
    /// Print one group's definition and live state.
    Show { name: String },
    /// Bring a group up: launch and adopt its windows, bind its monitors, focus it.
    #[command(alias = "activate")]
    Up {
        name: String,
        /// Do not change the focused workspace.
        #[arg(long)]
        no_focus: bool,
    },
    /// Take a group down: close the windows it owns.
    Down { name: String },
    /// Switch to a group: show its workspace on every monitor, instantly. Pure focus — it launches,
    /// moves and closes nothing, so a group brought up once (at startup) just comes to the front on
    /// every monitor, like switching native virtual desktops. Use this to move between groups;
    /// `up`/`down` manage whether a group's windows exist at all.
    Switch { name: String },
    /// Focus the N-th desktop (1-indexed) of the focused group on the focused monitor. Bind number
    /// keys to this so desktop hotkeys move within the current group, not to absolute workspaces.
    Desktop { n: usize },
    /// Move the active window to the N-th desktop of the focused group on the focused monitor.
    /// Follows by default; `--no-follow` moves it there silently without changing the view.
    DesktopMove {
        n: usize,
        #[arg(long)]
        no_follow: bool,
    },
    /// Focus the next or previous desktop of the focused group on the focused monitor, wrapping.
    DesktopCycle {
        #[arg(value_parser = ["next", "prev"])]
        direction: String,
    },
    /// Bring a group up if it is down, take it down if it is up.
    Toggle {
        name: String,
        #[arg(long)]
        no_focus: bool,
    },
    /// Snapshot the live desktop into a group.
    Capture {
        name: String,
        /// Only workspaces on the monitor this matches (connector or description substring).
        #[arg(long)]
        monitor: Option<String>,
        /// Include workspaces that have no windows.
        #[arg(long)]
        include_empty: bool,
        /// Overwrite a group of the same name.
        #[arg(long)]
        replace: bool,
    },
    /// Delete a group's definition (takes it down first if it is up).
    #[command(alias = "rm")]
    Delete {
        name: String,
        /// Do not take the group down before deleting it.
        #[arg(long)]
        keep_windows: bool,
    },
    /// Build a group from ~/.config/omarchy/desktop-layout.json.
    ImportLayout {
        #[arg(long, default_value = "login")]
        name: String,
        #[arg(long)]
        file: Option<String>,
        #[arg(long)]
        replace: bool,
    },
    /// Bring up every persistent group (for login). Focuses the first unless --no-focus.
    Autostart {
        #[arg(long)]
        no_focus: bool,
    },
    /// Re-ensure persistent groups (relaunch anything missing), or one named group.
    Ensure { name: Option<String> },
    /// Move windows stranded on workspaces no configured slot owns back to their slots. Never
    /// launches. Run it from a `monitor.added` hook: when a monitor is unplugged Hyprland
    /// re-homes its windows onto low free ids, and this returns them once it is back.
    Regroup,
    /// Park named desktops: close their windows and remember what was running, so `unpark`
    /// reopens exactly that. A process whose `process` regex still matches after a grace is sent
    /// SIGTERM, for an app that lives on with no window. Parking a `--session` already parked is a
    /// no-op (a reload mid-session won't re-park an app reopened by hand). E.g. free the GPU for a
    /// game: `hyprgroup park --session <pid> RAD CAM`.
    Park {
        /// A session id (e.g. a game's pid). Parking the same session twice does nothing.
        #[arg(long)]
        session: Option<String>,
        /// The desktops to park, by workspace name or raw target.
        #[arg(required = true)]
        names: Vec<String>,
    },
    /// Reopen exactly what the last `park` closed, placed silently, and forget the record.
    Unpark,
    /// Print the bar-facing status once.
    Status {
        #[arg(long)]
        json: bool,
        /// Waybar custom-module JSON ({text,tooltip,class}).
        #[arg(long)]
        waybar: bool,
    },
    /// Follow Hyprland events and republish the bar status on every change.
    Watch {
        /// Do not write $XDG_RUNTIME_DIR/hyprgroup/state.json.
        #[arg(long)]
        no_state: bool,
        /// Also print one JSON status object per line on stdout.
        #[arg(long)]
        stdout: bool,
    },
    /// Pick a group with a dmenu launcher (fuzzel/wofi/rofi) and bring it up.
    Menu {
        #[arg(long)]
        launcher: Option<String>,
    },
    /// Mark a group persistent or not.
    Persistent {
        name: String,
        /// on | off
        #[arg(value_parser = ["on", "off"])]
        state: String,
    },
    /// Open the config file in $EDITOR.
    Edit,
    /// Serve the Model Context Protocol on stdio.
    Mcp,
    /// Print the config file path.
    ConfigPath,
}

/// Entry point. Parses, runs, and turns an error into a message and a failing exit code.
pub fn main() -> ExitCode {
    let cli = Cli::parse();
    init_logging(cli.verbose, cli.quiet);
    if let Some(path) = &cli.config {
        // SAFETY: set before any threads start.
        unsafe { std::env::set_var("HYPRGROUP_CONFIG", path) };
    }
    match run(cli.command) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            // The program's fatal error always goes to stderr, regardless of the log level, so it
            // is never hidden by `-q` or `RUST_LOG=off`.
            eprintln!("hyprgroup: {e:#}");
            ExitCode::FAILURE
        }
    }
}

/// Initialise the logger. The verbosity flags set the default level (`-q` → errors only; default
/// → warnings; `-v`/`-vv`/`-vvv` → info/debug/trace); `RUST_LOG` overrides it. Diagnostics go to
/// stderr, without timestamps (the journal and most consumers add their own).
fn init_logging(verbose: u8, quiet: bool) {
    let level = if quiet {
        log::LevelFilter::Error
    } else {
        match verbose {
            0 => log::LevelFilter::Warn,
            1 => log::LevelFilter::Info,
            2 => log::LevelFilter::Debug,
            _ => log::LevelFilter::Trace,
        }
    };
    let mut builder = env_logger::Builder::new();
    builder.filter_level(level).format_timestamp(None);
    if let Ok(filter) = std::env::var("RUST_LOG") {
        builder.parse_filters(&filter);
    }
    builder.init();
}

fn run(command: Option<Cmd>) -> Result<()> {
    match command.unwrap_or(Cmd::List { json: false }) {
        Cmd::Mcp => crate::mcp::run(),
        Cmd::List { json } => list(json),
        Cmd::Show { name } => show(&name),
        Cmd::Up { name, no_focus } => up(&name, !no_focus),
        Cmd::Down { name } => down(&name),
        Cmd::Switch { name } => switch(&name),
        Cmd::Desktop { n } => desktop(n),
        Cmd::DesktopMove { n, no_follow } => desktop_move(n, !no_follow),
        Cmd::DesktopCycle { direction } => desktop_cycle(&direction),
        Cmd::Toggle { name, no_focus } => toggle(&name, !no_focus),
        Cmd::Capture {
            name,
            monitor,
            include_empty,
            replace,
        } => do_capture(&name, monitor, include_empty, replace),
        Cmd::Delete { name, keep_windows } => delete(&name, !keep_windows),
        Cmd::ImportLayout {
            name,
            file,
            replace,
        } => do_import(&name, file, replace),
        Cmd::Autostart { no_focus } => autostart(!no_focus),
        Cmd::Ensure { name } => ensure(name),
        Cmd::Regroup => regroup(),
        Cmd::Park { session, names } => park_session(session, names),
        Cmd::Unpark => unpark(),
        Cmd::Status { json, waybar } => status(json, waybar),
        Cmd::Watch { no_state, stdout } => watch::run(&WatchOptions {
            write_state: !no_state,
            stdout,
        }),
        Cmd::Menu { launcher } => menu(launcher),
        Cmd::Persistent { name, state } => set_persistent(&name, state == "on"),
        Cmd::Edit => edit(),
        Cmd::ConfigPath => {
            println!("{}", Config::path().display());
            Ok(())
        }
    }
}

fn list(json: bool) -> Result<()> {
    let config = Config::load()?;
    let statuses = engine::status(&config.groups).unwrap_or_default();
    if json {
        let rows: Vec<_> = config
            .groups
            .iter()
            .map(|g| {
                let s = statuses.iter().find(|s| s.name == g.name);
                serde_json::json!({
                    "name": g.name,
                    "description": g.description,
                    "persistent": g.persistent,
                    "workspaces": g.workspaces.len(),
                    "active": s.map(|s| s.active).unwrap_or(false),
                    "windows_present": s.map(|s| s.windows_present),
                    "windows_expected": s.map(|s| s.windows_expected),
                })
            })
            .collect();
        println!("{}", serde_json::to_string_pretty(&rows)?);
        return Ok(());
    }
    if config.groups.is_empty() {
        println!("No groups yet. Create one with `capture`, `import-layout`, or `edit`.");
        return Ok(());
    }
    for g in &config.groups {
        let s = statuses.iter().find(|s| s.name == g.name);
        let active = s.map(|s| s.active).unwrap_or(false);
        let dot = if active { "●" } else { "○" };
        let pin = if g.persistent { " 📌" } else { "" };
        print!("{dot} {}{pin}", g.name);
        if let Some(s) = s {
            print!(
                "  [{}/{} windows, {}/{} workspaces]",
                s.windows_present, s.windows_expected, s.workspaces_present, s.workspaces_total
            );
        }
        if !g.description.is_empty() {
            print!("  — {}", g.description);
        }
        println!();
    }
    Ok(())
}

fn show(name: &str) -> Result<()> {
    let config = Config::load()?;
    let group = config
        .group(name)
        .with_context(|| format!("no group named {name:?}"))?;
    println!("{}", toml::to_string_pretty(group)?);
    Ok(())
}

fn up(name: &str, focus: bool) -> Result<()> {
    let config = Config::load()?;
    let group = config
        .group(name)
        .with_context(|| format!("no group named {name:?}"))?;
    let report = engine::activate(&config.settings, group, focus)?;
    republish(&config);
    println!(
        "{name}: launched {}, adopted {}, bound {} workspace(s)",
        report.launched, report.adopted, report.bound
    );
    for note in &report.notes {
        println!("  note: {note}");
    }
    Ok(())
}

fn down(name: &str) -> Result<()> {
    let config = Config::load()?;
    let group = config
        .group(name)
        .with_context(|| format!("no group named {name:?}"))?;
    let report = engine::park(group)?;
    republish(&config);
    println!("{name}: closed {} window(s)", report.closed);
    Ok(())
}

fn switch(name: &str) -> Result<()> {
    let config = Config::load()?;
    let group = config
        .group(name)
        .with_context(|| format!("no group named {name:?}"))?;
    let report = engine::switch(group)?;
    republish(&config);
    println!("{name}: switched ({} monitor(s))", report.focused);
    for note in &report.notes {
        println!("  note: {note}");
    }
    Ok(())
}

fn desktop(n: usize) -> Result<()> {
    let config = Config::load()?;
    let report = engine::focus_desktop(&config.groups, n)?;
    republish(&config);
    for note in &report.notes {
        println!("note: {note}");
    }
    Ok(())
}

fn desktop_move(n: usize, follow: bool) -> Result<()> {
    let config = Config::load()?;
    let report = engine::move_to_desktop(&config.groups, n, follow)?;
    republish(&config);
    for note in &report.notes {
        println!("note: {note}");
    }
    Ok(())
}

fn desktop_cycle(direction: &str) -> Result<()> {
    let config = Config::load()?;
    let delta = if direction == "prev" { -1 } else { 1 };
    let report = engine::cycle_desktop(&config.groups, delta)?;
    republish(&config);
    for note in &report.notes {
        println!("note: {note}");
    }
    Ok(())
}

fn delete(name: &str, park_first: bool) -> Result<()> {
    let mut config = Config::load()?;
    let closed = if park_first {
        let group = config
            .group(name)
            .with_context(|| format!("no group named {name:?}"))?;
        engine::park(group)?.closed
    } else {
        if config.group(name).is_none() {
            anyhow::bail!("no group named {name:?}");
        }
        0
    };
    config.remove_group(name);
    config.save()?;
    republish(&config);
    if park_first {
        println!("{name}: deleted (closed {closed} window(s))");
    } else {
        println!("{name}: deleted (windows left open)");
    }
    Ok(())
}

fn toggle(name: &str, focus: bool) -> Result<()> {
    let config = Config::load()?;
    let group = config
        .group(name)
        .with_context(|| format!("no group named {name:?}"))?;
    let status = engine::status(std::slice::from_ref(group))?
        .pop()
        .expect("status() returns one entry per input group");
    if status.active {
        let report = engine::park(group)?;
        println!("{name}: disabled, closed {} window(s)", report.closed);
    } else {
        let report = engine::activate(&config.settings, group, focus)?;
        println!(
            "{name}: enabled, launched {}, adopted {}",
            report.launched, report.adopted
        );
    }
    republish(&config);
    Ok(())
}

fn do_capture(
    name: &str,
    monitor: Option<String>,
    include_empty: bool,
    replace: bool,
) -> Result<()> {
    let group = capture::capture(
        name,
        &CaptureOptions {
            monitor,
            include_empty,
        },
    )?;
    let count = group.workspaces.len();
    save_group(group, replace)?;
    println!("Captured {name}: {count} workspace(s).");
    Ok(())
}

fn do_import(name: &str, file: Option<String>, replace: bool) -> Result<()> {
    let path = file
        .map(std::path::PathBuf::from)
        .unwrap_or_else(layout::default_layout_path);
    let group = layout::import(name, &path)?;
    let count = group.workspaces.len();
    save_group(group, replace)?;
    println!(
        "Imported {name}: {count} workspace(s) from {}.",
        path.display()
    );
    Ok(())
}

fn autostart(focus: bool) -> Result<()> {
    let config = Config::load()?;
    let persistent: Vec<_> = config.groups.iter().filter(|g| g.persistent).collect();
    if persistent.is_empty() {
        println!("No persistent groups to start.");
        return Ok(());
    }
    for (i, g) in persistent.iter().enumerate() {
        // Focus only the first, and only if asked.
        let f = focus && i == 0;
        let r = engine::activate(&config.settings, g, f)?;
        println!("{}: launched {}, adopted {}", g.name, r.launched, r.adopted);
    }
    republish(&config);
    Ok(())
}

fn ensure(name: Option<String>) -> Result<()> {
    let config = Config::load()?;
    let groups: Vec<_> = match &name {
        Some(n) => vec![
            config
                .group(n)
                .with_context(|| format!("no group named {n:?}"))?,
        ],
        None => config.groups.iter().filter(|g| g.persistent).collect(),
    };
    for g in groups {
        let r = engine::activate(&config.settings, g, false)?;
        println!("{}: launched {}, adopted {}", g.name, r.launched, r.adopted);
    }
    republish(&config);
    Ok(())
}

fn regroup() -> Result<()> {
    let config = Config::load()?;
    let report = engine::regroup(&config.groups)?;
    println!("regrouped {} stranded window(s)", report.regrouped);
    for note in &report.notes {
        println!("  note: {note}");
    }
    Ok(())
}

fn park_session(session: Option<String>, names: Vec<String>) -> Result<()> {
    let config = Config::load()?;
    // Default the session to a fixed name, so `park` without `--session` is still idempotent.
    let session = session.unwrap_or_else(|| "default".to_string());
    let report = engine::park_session(&config.groups, &session, &names)?;
    println!(
        "parked {}: closed {} window(s)",
        names.join(" "),
        report.closed
    );
    for note in &report.notes {
        println!("  note: {note}");
    }
    Ok(())
}

fn unpark() -> Result<()> {
    let report = engine::unpark()?;
    println!("unparked: reopened {} window(s)", report.launched);
    for note in &report.notes {
        println!("  note: {note}");
    }
    Ok(())
}

fn status(json: bool, waybar: bool) -> Result<()> {
    let config = Config::load()?;
    let st = engine::full_status(&config.groups)?;
    if waybar {
        let active: Vec<&str> = st
            .groups
            .iter()
            .filter(|g| g.active)
            .map(|g| g.name.as_str())
            .collect();
        let text = st
            .focused_groups
            .first()
            .cloned()
            .unwrap_or_else(|| "—".to_string());
        let tooltip = if active.is_empty() {
            "No groups active".to_string()
        } else {
            format!("Active: {}", active.join(", "))
        };
        let class = if st.focused_groups.is_empty() {
            "idle"
        } else {
            "active"
        };
        println!(
            "{}",
            serde_json::json!({ "text": text, "tooltip": tooltip, "class": class })
        );
        return Ok(());
    }
    if json {
        println!("{}", serde_json::to_string_pretty(&st)?);
        return Ok(());
    }
    println!(
        "Focused workspace {} ({}) on {}",
        st.focused_workspace, st.focused_workspace_name, st.focused_monitor
    );
    if !st.focused_groups.is_empty() {
        println!("In group(s): {}", st.focused_groups.join(", "));
    }
    for g in &st.groups {
        println!(
            "  {} {} — {}/{} windows",
            if g.active { "●" } else { "○" },
            g.name,
            g.windows_present,
            g.windows_expected
        );
    }
    Ok(())
}

fn menu(launcher: Option<String>) -> Result<()> {
    let config = Config::load()?;
    if config.groups.is_empty() {
        anyhow::bail!("no groups to choose from");
    }
    let names: Vec<&str> = config.groups.iter().map(|g| g.name.as_str()).collect();
    // An explicit --launcher wins; otherwise fall back to the configured default.
    let chosen = pick(
        &launcher.or_else(|| config.settings.menu_launcher.clone()),
        &names,
    )?;
    let Some(chosen) = chosen else { return Ok(()) };
    up(&chosen, true)
}

/// Run a dmenu-style launcher, or fall back to the first group when none is available and
/// stdout is not a terminal (so a keybind still does something sensible).
fn pick(preferred: &Option<String>, names: &[&str]) -> Result<Option<String>> {
    let candidates: Vec<(String, Vec<&str>)> = match preferred.as_deref() {
        Some("fuzzel") => vec![("fuzzel".into(), vec!["--dmenu", "--prompt", "group: "])],
        Some("wofi") => vec![("wofi".into(), vec!["--dmenu", "--prompt", "group"])],
        Some("rofi") => vec![("rofi".into(), vec!["-dmenu", "-p", "group"])],
        Some(other) => vec![(other.to_string(), vec!["--dmenu"])],
        None => vec![
            ("fuzzel".into(), vec!["--dmenu", "--prompt", "group: "]),
            ("wofi".into(), vec!["--dmenu", "--prompt", "group"]),
            ("rofi".into(), vec!["-dmenu", "-p", "group"]),
        ],
    };
    for (bin, args) in candidates {
        if which(&bin).is_none() {
            continue;
        }
        let mut child = Command::new(&bin)
            .args(&args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .with_context(|| format!("spawning {bin}"))?;
        if let Some(stdin) = child.stdin.take() {
            let mut stdin = stdin;
            for n in names {
                writeln!(stdin, "{n}")?;
            }
        }
        let output = child.wait_with_output()?;
        let choice = String::from_utf8_lossy(&output.stdout).trim().to_string();
        return Ok((!choice.is_empty()).then_some(choice));
    }
    anyhow::bail!("no dmenu launcher found (install fuzzel, wofi or rofi)");
}

fn set_persistent(name: &str, on: bool) -> Result<()> {
    let mut config = Config::load()?;
    let group = config
        .group_mut(name)
        .with_context(|| format!("no group named {name:?}"))?;
    group.persistent = on;
    config.save()?;
    republish(&config);
    println!("{name}: persistent {}", if on { "on" } else { "off" });
    Ok(())
}

fn edit() -> Result<()> {
    let path = Config::path();
    if !path.exists() {
        // Seed an empty, valid file so the editor opens on something.
        Config::default().save_to(&path)?;
    }
    let editor = std::env::var("VISUAL")
        .or_else(|_| std::env::var("EDITOR"))
        .unwrap_or_else(|_| "nano".to_string());
    let status = Command::new(&editor)
        .arg(&path)
        .status()
        .with_context(|| format!("launching {editor}"))?;
    if !status.success() {
        anyhow::bail!("{editor} exited with an error");
    }
    // Validate what was written.
    Config::load_from(&path).context("the edited config did not parse")?;
    Ok(())
}

fn save_group(group: crate::config::Group, replace: bool) -> Result<()> {
    let mut config = Config::load()?;
    if let Some(existing) = config.group_mut(&group.name) {
        if !replace {
            anyhow::bail!(
                "a group named {:?} already exists; pass --replace to overwrite",
                group.name
            );
        }
        *existing = group;
    } else {
        config.groups.push(group);
    }
    config.save()?;
    republish(&config);
    Ok(())
}

fn republish(config: &Config) {
    if let Ok(status) = engine::full_status(&config.groups) {
        let _ = engine::write_state_file(&status);
    }
}

/// Minimal PATH lookup; avoids a dependency for `menu`.
fn which(bin: &str) -> Option<std::path::PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(bin))
        .find(|p| p.is_file())
}
