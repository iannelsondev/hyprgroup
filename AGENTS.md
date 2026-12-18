# AGENTS.md — working on hyprgroup

Instructions for AI coding agents (and the humans driving them) working in this repository. Read
this **before** making changes. It complements [CONTRIBUTING.md](CONTRIBUTING.md); where this file
is more specific, follow it.

## The one rule

**A human is accountable for every change.** You may use AI assistance freely, but the person who
opens the PR vouches for it, has read and understood every line, and has actually tested it. "The
model wrote it" is never an explanation for a bug, a design choice, or a security issue. Do not
forward raw, unreviewed model output.

## What hyprgroup is

A small **CLI/daemon in Rust** that manages named groups of Hyprland virtual desktops. It drives
the compositor only through the external `hyprctl` binary. **All UI belongs to the shell** — there
is no bundled GUI. Keep it that way: no toolkit-window dependencies (egui/gtk/iced/etc.), no
embedded UI. UI work goes in `omarchy-plugin/` (QML) or is left to the shell/bar.

Scope is deliberately narrow. Prefer removing complexity to adding it.

## Architecture (where things live)

| Module | Responsibility |
| --- | --- |
| `src/main.rs` | Crate root, module wiring |
| `src/cli.rs` | Argument parsing (clap), command dispatch, logger init, the `menu` picker, `edit` |
| `src/config.rs` | The group model, TOML (de)serialization, **validation**, atomic writes |
| `src/engine.rs` | Bring groups up/down, switch (focus) between them, focus/move/cycle desktops within the focused group, compute status, write the state file; window matching |
| `src/hypr.rs` | The `hyprctl` interface and shell-quoting for `exec` |
| `src/capture.rs` | Snapshot the live desktop into a group |
| `src/layout.rs` | Import a group from an Omarchy `desktop-layout.json` |
| `src/watch.rs` | The event-driven daemon that republishes bar state |
| `src/mcp.rs` | The JSON-RPC MCP server over stdio |
| `omarchy-plugin/` | The Quickshell/QML bar widget + switcher panel |
| `packaging/` | `.desktop`, icon, systemd unit, upgrade hook, release helper |

Keep this map accurate if you move responsibilities around.

## Gates — all must be green before you open a PR

Run these and make them pass. CI and reviewers will.

```sh
cargo fmt --all --check          # formatting is a hard gate — run `cargo fmt --all`
cargo clippy --all-targets -- -D warnings
cargo test                       # unit + integration tests
cargo build --release            # must build on the shipped profile too
```

Also keep rustdoc coverage: `RUSTDOCFLAGS="-D missing_docs" cargo rustdoc` must stay clean —
**every public item is documented.**

## Conventions (non-negotiable)

- **Documentation.** Every module has a `//!` header; every public item has a `///` doc comment.
  New code matches. Comments say *why*, not *what*.
- **Error handling.** Use `anyhow::Result` with `.context()`/`.with_context()` at every I/O and
  subprocess boundary. Do not `unwrap()`/`expect()`/`panic!` on external input; the only `expect`s
  allowed encode a proven local invariant and say so. Propagate with `?`.
- **No shell injection.** Pass arguments to `hyprctl` as separate argv via `Command` — never build a
  shell string. The one place a shell command line is constructed (Hyprland's `exec` rule) goes
  through `hypr::shell_quote`/`shell_join`; keep it that way.
- **Untrusted-ish input is bounded.** The MCP stdin reader and the event-socket reader cap their
  reads; config values are range-checked (e.g. window `count` ≤ 64, timing fields finite). Keep new
  external inputs bounded and validated in `Config::validate` where applicable.
- **Atomic file writes.** Config and state files are written via `config::write_atomic` (unique
  temp + `O_EXCL` + rename). Use it for any new file hyprgroup writes; never write a destination
  path in place.
- **Logging.** Diagnostics go through the `log` facade (`log::info!/warn!/debug!/trace!`), not
  `eprintln!`. The sole exception is the fatal-error line in `cli::main`, which must always reach
  stderr regardless of log level. Command *output* (lists, status) is `println!` to stdout.
- **Dependencies.** The dependency set is small, mainstream, permissively licensed, and has **no
  network crates**. Do **not** add a runtime dependency without maintainer sign-off in an issue. If
  a dependency changes, update [SBOM.md](SBOM.md).
- **Builds.** Release builds are optimized and stripped (see `Cargo.toml` profiles). Don't commit a
  machine-specific `.cargo/config.toml` (it's git-ignored) — the repo default stays portable and
  overridable via `RUSTFLAGS`.
- **Tests.** New logic ships with tests. Prefer pure, compositor-free unit tests (matching, config
  validation, capture/layout parsing, MCP helpers). Tests must not mutate the process environment
  (`set_var` is unsound under the multithreaded test runner) or touch the real user config —
  inject values and use `tempfile` instead.

## Security model (know the trust boundaries)

- A group's `launch` entries are **arbitrary local commands hyprgroup runs as the user** — this is
  intended, like a `.desktop` file. The config file and the MCP stdio peer are therefore
  **trusted** inputs. Do not add features that run config/MCP-supplied strings through a shell.
- Treat **window titles/classes, `hyprctl` output, event-socket lines, and MCP messages** as
  untrusted for *robustness*: they must never crash, hang, inject, or exhaust memory. Regexes come
  from the (linear-time) `regex` crate — fine; class strings are `regex::escape`d before use.
- See [SECURITY.md](SECURITY.md) for the full model and private reporting.

## Workflow

1. **Start from an issue.** For anything non-trivial, agree the approach there first.
2. **Branch off `dev`** (`dev` is the integration branch; `main` is releases). Open your PR against
   `dev`.
3. **Keep history linear — no merge commits.** Rebase your branch onto `dev`; write a clean,
   buildable commit series (see CONTRIBUTING for the full policy).
4. **Don't bump the version** — maintainers do that when cutting a release (tag on `main`).
5. **Update docs with behavior.** User-facing changes update `README.md` and `--help`/doc comments;
   dependency changes update `SBOM.md`; architecture changes update this file's module map.
6. **Run the gates**, then open a focused PR describing *what* and *why*.

## Things that will get a change rejected

- An embedded GUI, or a UI/toolkit dependency.
- A new runtime dependency added without discussion.
- `unwrap`/`panic` on external input, swallowed errors (`let _ =` / `.ok()`) that hide real
  failures, or building shell strings from input.
- Formatting/clippy/test/doc gates left red.
- Version bumps, unrelated refactors, or churn mixed into a feature PR.
- Unreviewed bulk AI output, or a change whose author can't explain why it's correct.
