# hyprgroup

[![CI](https://github.com/iannelsondev/hyprgroup/actions/workflows/ci.yml/badge.svg)](https://github.com/iannelsondev/hyprgroup/actions/workflows/ci.yml)
[![Release](https://github.com/iannelsondev/hyprgroup/actions/workflows/release.yml/badge.svg)](https://github.com/iannelsondev/hyprgroup/actions/workflows/release.yml)
[![Latest release](https://img.shields.io/github/v/release/iannelsondev/hyprgroup?sort=semver)](https://github.com/iannelsondev/hyprgroup/releases/latest)
[![License: MIT](https://img.shields.io/github/license/iannelsondev/hyprgroup)](LICENSE)
[![MSRV](https://img.shields.io/badge/MSRV-1.90-blue)](Cargo.toml)

**Named groups of [Hyprland](https://hyprland.org/) virtual desktops.** A *group* is a named
arrangement of workspaces — which workspaces, on which monitors, running which apps. Bring a group
up and its apps launch (or are adopted) onto their workspaces; take it down and they close. Once a
group is up, **switch** to it and the view jumps to its desktops on every monitor at once —
instantly, launching and moving nothing, like flipping between native virtual desktops.

![How hyprgroup works: switching between two named groups swaps the whole workspace-and-app layout across monitors](assets/demo.gif)

## Why

Multi-monitor Hyprland setups accumulate: several monitors, each with several virtual desktops,
each holding a cluster of applications for some activity. Over a day you might have email and the
browser on one desktop, a code editor and terminals on another, chat somewhere else, a game and
its tools on yet another — spread across screens. Keeping that **functionally organized** by hand
(opening the right apps on the right desktops on the right monitors, and tearing it all down when
you switch contexts) is tedious and easy to get wrong.

hyprgroup lets you name those clusters — **Work**, **Game Dev**, **Writing** — and bring an entire
layout up or down with one command, keybind, click, or agent call. Arrange a desktop the way you
like, `capture` it as a group, and recall it any time.

## Concepts

- **Group** — a named set of workspaces (e.g. *Work*). Has an optional description, icon, a
  workspace to focus when it comes up, and a `persistent` flag (brought up at login, relaunched by
  `ensure`, and left alone by a bulk teardown).
- **Up/down vs switch** — `up` and `down` decide whether a group's windows *exist*: `up` launches
  and adopts them, `down` closes them. `switch` just moves the *view* to an already-up group,
  showing its workspace on every monitor at once. The common setup is to bring groups up once (at
  login, via `autostart` + `persistent`) and then `switch` between them — the switch never relaunches
  or rearranges anything, so it is instant and leaves your windows exactly as you left them.
- **Workspace** — one Hyprland workspace in a group: a `target` (a numeric id like `"3"` or a named
  workspace in Hyprland's `name:` form), an optional `monitor` to bind it to, and the windows that
  belong on it.
- **Window spec** — how a window is matched and/or launched: a `launch` command (argv), a `class`
  regex (the primary identity), optional `title` regex and `cmdline` substring, whether to `adopt`
  an already-open match, and a `count`. A spec with only a `class` matches without launching; a
  spec with only a `launch` always starts a fresh window.

hyprgroup is a **CLI/daemon written in Rust**. Following the Hyprland convention, the UI belongs to
your shell — hyprgroup drives the compositor through `hyprctl` and exposes everything as
subcommands, a live state file, a dmenu picker, and an MCP server. It ships no toolkit window of
its own.

## Install

### Prebuilt releases

Each tagged release attaches static (musl) binaries and packages for **x86_64** and **aarch64**,
built by CI. Download from the [Releases](https://github.com/iannelsondev/hyprgroup/releases) page
and verify against the release's `SHA256SUMS`:

- `hyprgroup-<ver>-linux-<arch>.tar.gz` — a relocatable `bin/ lib/ share/` tree
- `hyprgroup_<ver>-1_<arch>.deb` — Debian / Ubuntu (`sudo apt install ./hyprgroup_<ver>-1_<arch>.deb`)
- `hyprgroup-<ver>-1.<arch>.rpm` — Fedora / RHEL / openSUSE (`sudo dnf install ./hyprgroup-<ver>-1.<arch>.rpm`)

The binaries are statically linked, so they carry no shared-library dependencies; `hyprctl` must
be on `PATH` at runtime.

### Arch Linux

Two AUR packages: **`hyprgroup`** installs the prebuilt static binary, **`hyprgroup-git`**
builds from the latest source. With an AUR helper: `yay -S hyprgroup` (or `yay -S hyprgroup-git`).
The recipes also live in-repo under `packaging/arch/` (`PKGBUILD` and `PKGBUILD-git`) — copy one
into an empty directory as `PKGBUILD` and run `makepkg -si`.

### From source

Requires a recent stable Rust toolchain (see `rust-version` in `Cargo.toml`) and `hyprctl` on
`PATH` at runtime.

```sh
git clone https://github.com/iannelsondev/hyprgroup && cd hyprgroup
cargo install --path .          # installs `hyprgroup` into ~/.cargo/bin
# or:
cargo build --release           # binary at target/release/hyprgroup
```

### Packaging

The `packaging/` directory contains everything a distro package needs: a `.desktop` launcher, an
SVG icon, the `hyprgroup-watch.service` user unit, a pacman upgrade hook, the `nfpm.yaml` used to
build the `.deb`/`.rpm`, the `arch/` PKGBUILDs, and a `release` helper that builds a static binary
for a target and stages a reproducible tarball (`packaging/release --target <triple>`).

### Shell plugin

A ready-made bar widget + switcher panel for [omarchy-shell](https://omarchy.org) (Quickshell/QML)
lives in `omarchy-plugin/`. See its `README.md` to install it.

## Usage

Run with no arguments to list the groups and their live state. Everything else is a subcommand.

### Global flags

| Flag | Effect |
| --- | --- |
| `--config PATH` | Use this config file instead of the default (also `HYPRGROUP_CONFIG`) |
| `-v`, `-vv`, `-vvv` | Log more: info, debug, trace (to stderr) |
| `-q`, `--quiet` | Log less: errors only |
| `-h`, `--help` / `-V`, `--version` | Help / version |

### Commands

| Command | What it does |
| --- | --- |
| `hyprgroup` / `hyprgroup list [--json]` | List the groups and their live state |
| `hyprgroup show NAME` | Print a group's definition (TOML) and status |
| `hyprgroup up NAME [--no-focus]` | Bring a group up: launch/adopt its windows, bind monitors, focus it |
| `hyprgroup down NAME` | Take a group down: close the windows it owns |
| `hyprgroup switch NAME` | Switch to a group: show its workspace on every monitor at once, instantly — pure focus, launching/moving/closing nothing |
| `hyprgroup desktop N` | Focus the N-th desktop of the focused group on the focused monitor (bind to number keys) |
| `hyprgroup desktop-move N [--no-follow]` | Move the active window to that desktop (follows unless `--no-follow`) |
| `hyprgroup desktop-cycle next\|prev` | Focus the next/previous desktop of the focused group on this monitor, wrapping |
| `hyprgroup toggle NAME [--no-focus]` | Up if it is down, down if it is up |
| `hyprgroup regroup` | Move windows stranded on workspaces no configured slot owns back to their slots — for a `monitor.added` hook, after a monitor returns |
| `hyprgroup park [--session ID] NAMES…` | Suspend the named desktops: close their windows (and `SIGTERM` a window-less `process` after a grace), remembering what ran |
| `hyprgroup unpark` | Reopen exactly what `park` closed, placed silently |
| `hyprgroup capture NAME [--monitor M] [--include-empty] [--replace]` | Snapshot the live desktop into a group |
| `hyprgroup delete NAME [--keep-windows]` | Delete a group (takes it down first unless `--keep-windows`; alias `rm`) |
| `hyprgroup import-layout [--name login] [--file F] [--replace]` | Build a group from an Omarchy `desktop-layout.json` |
| `hyprgroup autostart [--no-focus]` | Bring up every persistent group (for login) |
| `hyprgroup ensure [NAME]` | Relaunch anything missing from the persistent groups (or one group) |
| `hyprgroup persistent NAME on\|off` | Mark a group persistent (started at login) |
| `hyprgroup status [--json] [--waybar]` | Print the bar-facing status once |
| `hyprgroup watch [--no-state] [--stdout]` | Follow Hyprland events, republish the bar state on every change |
| `hyprgroup menu [--launcher fuzzel\|wofi\|rofi]` | Pick a group with a dmenu launcher and bring it up |
| `hyprgroup edit` | Open the config in `$VISUAL`/`$EDITOR` (validates it afterwards) |
| `hyprgroup mcp` | Serve the Model Context Protocol on stdio |
| `hyprgroup config-path` | Print the config file path |

### Quick start

```sh
# Arrange your desktop the way you like, then snapshot it into a group:
hyprgroup capture "Work"

# Later, bring it back (launching/adopting its apps onto their workspaces):
hyprgroup up "Work"

# Move between groups that are already up — instant, on every monitor:
hyprgroup switch "Work"

# Flip it off, or toggle from a keybind:
hyprgroup toggle "Work"

# See everything at a glance:
hyprgroup list
```

Bind a key to a picker in your Hyprland config:

```ini
bind = SUPER, G, exec, hyprgroup menu
```

Bind number keys to the focused group's desktops, so they move within the current group rather than
to absolute workspaces:

```ini
bind = SUPER, 1, exec, hyprgroup desktop 1
bind = SUPER, 2, exec, hyprgroup desktop 2
# …through 9/0, plus SUPER SHIFT N → `hyprgroup desktop-move N`
bind = SUPER, TAB, exec, hyprgroup desktop-cycle next
bind = SUPER SHIFT, TAB, exec, hyprgroup desktop-cycle prev
```

## Configuration

The config is human-editable TOML. Its path is `$HYPRGROUP_CONFIG`, else
`$XDG_CONFIG_HOME/hyprgroup/config.toml`, else `~/.config/hyprgroup/config.toml` (see
`hyprgroup config-path`). Edit it directly, with `hyprgroup edit`, or through the MCP server; the
file is written atomically and validated on every read and write.

```toml
[settings]
# Keep adopting late-arriving windows until nothing moves for this long (seconds)…
settle_secs = 6.0
# …but give up after this long regardless.
deadline_secs = 45.0
# Preferred dmenu launcher for `menu` (else the first of fuzzel/wofi/rofi found).
# menu_launcher = "fuzzel"

[[group]]
name = "Work"
description = "Mail, calendar, and the browser"
persistent = true          # brought up at login by `autostart`
focus = "Web"              # focus this workspace (by name or target) once up
separator_before = true    # draw a divider before this group in a shell switcher (cluster groups)

  [[group.workspace]]
  name = "Mail"
  target = "1"             # a numeric workspace id, or "name:mail"
  monitor = "DP-1"         # a connector, or any substring of the monitor description/model
    [[group.workspace.window]]
    launch = ["thunderbird"]
    class = "^thunderbird$"   # a regex matched against the window class (app-id)

  [[group.workspace]]
  name = "Web"
  target = "2"
  monitor = "DP-1"
    [[group.workspace.window]]
    launch = ["firefox"]
    class = "^firefox$"

[[group]]
name = "Game Dev"
focus = "Editor"

  [[group.workspace]]
  name = "Editor"
  target = "11"
  monitor = "DP-2"
    [[group.workspace.window]]
    launch = ["code"]
    class = "^[Cc]ode$"

  [[group.workspace]]
  name = "Terminals"
  target = "12"
    [[group.workspace.window]]
    launch = ["alacritty"]
    class = "^Alacritty$"
    adopt = false          # each launch claims a fresh window (don't adopt existing ones)
    count = 3              # ensure three of them
```

Window-spec fields: `launch` (argv; empty = match-only), `class` / `title` (regexes), `cmdline`
(substring of the process command line, to tell apart windows of one class), `process` (a regex
over process command lines — a matching process still running after a grace is sent `SIGTERM` when
the workspace is parked, for an app that lives on with no window), `adopt` (default true), `count`
(default 1, capped at 64).

A workspace may carry just a `name` and `target` with no windows: a named desktop that launches
nothing but is still labelled on the bar.

### Suspending desktops (`park` / `unpark`)

`hyprgroup park [--session ID] NAMES…` closes the named desktops' windows and remembers what was
running, so `hyprgroup unpark` reopens exactly that, launched silently so the view never moves.
A spec's `process` regex lets an app that keeps a background process alive after its window closes
be sent `SIGTERM` after a short grace (hyprgroup never signals its own process). Parking a
`--session` already parked is a no-op, so a config reload mid-session cannot re-park an app you
reopened by hand. Use it to free resources for something heavy — a game, say — and restore the
desktop when it exits:

```sh
hyprgroup park --session "$GAME_PID" Radio Camera   # from a window-open hook
hyprgroup unpark                                    # from the matching window-close hook
```

## Bar and shell integration

Enable the watcher so a bar stays live without polling:

```sh
systemctl --user enable --now hyprgroup-watch.service
```

It follows Hyprland's event socket and, on every change, writes
`$XDG_RUNTIME_DIR/hyprgroup/state.json`:

```json
{
  "focused_workspace": 2,
  "focused_workspace_name": "2",
  "focused_monitor": "DP-1",
  "focused_groups": ["Work"],
  "groups": [
    { "name": "Work", "workspaces_present": 2, "workspaces_total": 2,
      "windows_present": 2, "windows_expected": 2, "active": true }
  ]
}
```

Three ways to consume it:

- **A QML shell panel** reads the state file directly (see `omarchy-plugin/`).
- **Waybar** — a `custom` module running `hyprgroup status --waybar` gets
  `{"text", "tooltip", "class"}`, or `hyprgroup watch --stdout` streams one JSON object per line:

  ```jsonc
  "custom/hyprgroup": {
    "exec": "hyprgroup watch --stdout",
    "return-type": "json",
    "on-click": "hyprgroup menu"
  }
  ```

- **Anything else** can read the state file or shell out to `hyprgroup status --json`.

### Workspace labels

So a bar can show named desktops rather than bare numbers, the watcher also writes
`$XDG_RUNTIME_DIR/hyprgroup/workspaces.json` whenever the config's labels change — an ordered,
de-duplicated list of the workspaces that have a numeric target, each with its human `name` and the
`group` that owns it:

```json
{ "workspaces": [ { "id": 1, "name": "Mail", "group": "Comms" }, { "id": 2, "name": "Web", "group": "Comms" } ] }
```

The order is the order the workspaces appear in the config, so arranging the config arranges the
bar. It is derived from the config alone, so it is correct even before anything is brought up. The
`group` lets a bar show, on each monitor, only the desktops of the group that owns the focused
workspace there, instead of every group's desktops blended together.

## MCP server

`hyprgroup mcp` is a [Model Context Protocol](https://modelcontextprotocol.io/) server over stdio
(JSON-RPC 2.0, one message per line). It lets an agent read the live desktop and manage groups —
how you'd have an assistant organize your workspaces by function.

> **Security:** the stdio transport is trusted — whoever spawns `hyprgroup mcp` can call every
> tool, including launching the commands configured in a group. Only connect it to a local agent
> you trust. See [SECURITY.md](SECURITY.md).

Point an MCP client at the binary:

```jsonc
{
  "mcpServers": {
    "hyprgroup": { "command": "hyprgroup", "args": ["mcp"] }
  }
}
```

### Tools

**Read the desktop and groups**

| Tool | Arguments | Returns |
| --- | --- | --- |
| `list_groups` | — | Every group with its live status |
| `get_group` | `name` | One group's full definition and status |
| `status` | — | Focused workspace, the groups that own it, and each group's state |
| `list_monitors` | — | Connected monitors (connector, description, active workspace) |
| `list_workspaces` | — | The live Hyprland workspaces |
| `list_clients` | `workspace?` | Open windows, optionally only those on one workspace |

**Act on the desktop**

| Tool | Arguments | Does |
| --- | --- | --- |
| `activate_group` | `name`, `focus?` | Bring a group up |
| `park_group` | `name` | Take a group down |
| `toggle_group` | `name`, `focus?` | Up if down, down if up |
| `switch_group` | `name` | Switch to a group: show its workspace on every monitor at once, instantly (pure focus) |
| `focus_workspace` | `workspace` | Focus a workspace by id or name |
| `move_window` | `address`\|`class`\|`pid`; `to_workspace`\|(`group`+`workspace`); `remember?` | Move one open window to a workspace; with `remember=true` also add it to that group's workspace |

**Capture / import**

| Tool | Arguments | Does |
| --- | --- | --- |
| `capture_group` | `name`, `monitor?`, `include_empty?`, `replace?` | Snapshot the live desktop into a group |
| `import_login_layout` | `name?`, `file?`, `replace?` | Build a group from a `desktop-layout.json` |

**Create / edit groups**

| Tool | Arguments | Does |
| --- | --- | --- |
| `create_group` | full group definition, `replace?` | Create a group |
| `update_group` | `name`, `new_name?`, `description?`, `icon?`, `focus?`, `workspaces?` | Patch a group |
| `delete_group` | `name` | Delete a group |
| `add_workspace` | `group`, `workspace` | Append a workspace to a group |
| `remove_workspace` | `group`, `target` | Remove a group's workspace by its target |
| `reorder_groups` | `order` (array of names) | Reorder the groups |

Every mutation reloads the config from disk, saves atomically, and republishes the bar state, so
the CLI, the MCP server, and any bar stay in agreement. Each call returns both human-readable text
and `structuredContent`.

## Logging

Diagnostics go to stderr through the standard `log` facade. Control the level with the global
flags (`-v` info, `-vv` debug, `-vvv` trace; `-q` errors only; default: warnings), or with the
`RUST_LOG` environment variable, which overrides the flags:

```sh
hyprgroup -vv up "Work"          # debug-level detail
RUST_LOG=trace hyprgroup watch   # trace every compositor call
```

Normal command output (lists, status, etc.) goes to stdout and is unaffected by the log level.
Under systemd, the watcher's logs land in the journal (`journalctl --user -u hyprgroup-watch`).

## Build from source

```sh
cargo build --release          # optimized, LTO, stripped (the shipped profile)
cargo build --profile quick    # faster optimized build for iteration (no whole-program LTO)
cargo test                     # unit + integration tests
cargo clippy -- -D warnings
```

The build targets the generic `x86-64` baseline for portability; set `RUSTFLAGS` yourself (e.g.
`-C target-cpu=native`) if you want to tune for your own machine.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md) — including the branching model, the release pipeline, and
the policy on AI-assisted contributions. A software bill of materials is in [SBOM.md](SBOM.md).

## License

[MIT](LICENSE).
