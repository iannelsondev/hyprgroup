# Security Policy

Thank you for helping keep hyprgroup and its users safe.

## Supported versions

hyprgroup is pre-1.0 and ships from a single release line. Security fixes land on the
latest released version (`main`). Please reproduce any report against the latest release
or the current `main` before filing it.

| Version        | Supported          |
| -------------- | ------------------ |
| latest release | ✅                 |
| older releases | ❌ (please upgrade) |

## Reporting a vulnerability

**Please do not open a public issue for a security problem.**

Report privately through GitHub's **"Report a vulnerability"** button under the
repository's **Security** tab (GitHub Private Vulnerability Reporting). This opens a
private advisory visible only to you and the maintainers.

In your report, please include:

- The version (`hyprgroup --version`) and your Hyprland version.
- A description of the issue and its impact.
- Concrete steps to reproduce — ideally a minimal config, MCP message, or command.
- Any proof-of-concept, logs, or crash output you have.

**What to expect:**

- Acknowledgement of your report, typically within a few days (best effort; this is a
  volunteer project).
- An assessment and, where warranted, a fix on a coordinated timeline.
- Credit in the release notes for the fix, if you would like it.

## Scope and threat model

hyprgroup is a local, single-user desktop tool. Understanding what it trusts helps
tell a bug from a vulnerability.

**Trusted by design (not vulnerabilities):**

- **The config file** (`~/.config/hyprgroup/config.toml`). A group's `launch` entries are
  commands hyprgroup runs on your behalf — this is arbitrary local code execution *by
  design*, exactly like a `.desktop` file or a shell rc. Anyone who can write your config
  can already run code as you. Protect the file with normal file permissions.
- **`$EDITOR` / `$VISUAL`** (used by `hyprgroup edit`) and **`$PATH`** (used to find
  `hyprctl` and dmenu launchers). These are your environment; hyprgroup trusts them.
- **The local MCP client.** `hyprgroup mcp` speaks JSON-RPC on stdio to whatever process
  launched it. That process is as trusted as the agent you connected.
- **The local Hyprland instance** it talks to over `hyprctl` and the event socket.

**In scope (these would be vulnerabilities):**

- A crafted **window title, class, or workspace name**, or malformed **`hyprctl` output**,
  that causes a crash, a shell/argument injection, or unintended command execution when a
  group is activated, captured, or when `watch`/`status` runs.
- A malformed or hostile **MCP message** that causes a crash, a panic, resource exhaustion,
  or escape beyond the documented tool behavior.
- **Path traversal, symlink, or TOCTOU** problems in how the config file or the
  `$XDG_RUNTIME_DIR/hyprgroup/state.json` file are read or written, or insecure permissions
  on files hyprgroup creates.
- Any **memory-safety** issue (hyprgroup is written in safe Rust apart from two small,
  documented `unsafe` calls — `libc::getuid` and setting an env var before threads start).

If you are unsure whether something is in scope, report it privately anyway and we will
work it out together.
