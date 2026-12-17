//! hyprgroup — groupings of Hyprland virtual desktops.
//!
//! A group is a named arrangement of workspaces: which workspaces, on which monitors, running
//! which apps. Bring a group up and its apps launch (or are adopted) onto their workspaces and
//! the view jumps to it; take it down and they close. Groups are captured from the live desktop,
//! imported from an Omarchy login layout, or written by hand, and they can be driven from the
//! command line, a bar, a keybind, a shell panel, or over MCP.
//!
//! Modules: `hypr` (the hyprctl interface), `config` (the group model + TOML), `engine`
//! (activate/park/status), `capture` and `layout` (building groups from real state), `watch`
//! (the bar state updater), `cli`, and `mcp`. The UI is the shell's: a Quickshell/QML panel,
//! a Waybar module, or the `menu` picker — not a toolkit window baked into the binary.

mod capture;
mod cli;
mod config;
mod engine;
mod hypr;
mod layout;
mod mcp;
mod watch;

fn main() -> std::process::ExitCode {
    cli::main()
}
