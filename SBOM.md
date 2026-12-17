# Software Bill of Materials (SBOM)

This document lists what goes into a hyprgroup binary. hyprgroup is a single Rust binary with
a deliberately small, mainstream dependency set and **no network dependencies**. Every
dependency is distributed under a permissive license compatible with hyprgroup's own
[MIT License](LICENSE).

- **Component:** hyprgroup
- **Version:** 0.2.0
- **License:** MIT
- **Language / edition:** Rust (edition 2024, minimum toolchain per `Cargo.toml` `rust-version`)
- **Source of truth:** `Cargo.toml` + `Cargo.lock` (exact pinned versions)

A machine-readable SBOM can be generated with
[`cargo cyclonedx`](https://github.com/CycloneDX/cyclonedx-rust-cargo) or
[`cargo sbom`](https://github.com/psastras/sbom-rs); this file is the human-readable summary
and may lag the lockfile by a patch version. Regenerate the tables below with:

```sh
cargo metadata --format-version 1 --locked   # authoritative version + license data
cargo tree --edges normal,build              # the dependency graph
cargo tree --duplicates                      # check for duplicate versions
```

## Direct dependencies

Declared in `Cargo.toml`:

| Crate        | Purpose                                          | License            |
| ------------ | ------------------------------------------------ | ------------------ |
| `serde`      | Derive-based (de)serialization for config/JSON   | MIT OR Apache-2.0  |
| `serde_json` | JSON for `hyprctl` output, the MCP server, state | MIT OR Apache-2.0  |
| `toml`       | Reading/writing the TOML config file             | MIT OR Apache-2.0  |
| `regex`      | Window class/title matching (linear-time engine) | MIT OR Apache-2.0  |
| `clap`       | Command-line parsing (derive)                    | MIT OR Apache-2.0  |
| `anyhow`     | Error handling / context                         | MIT OR Apache-2.0  |
| `libc`       | `getuid` for the runtime-dir fallback            | MIT OR Apache-2.0  |
| `log`        | Logging facade used throughout the code          | MIT OR Apache-2.0  |
| `env_logger` | Logger backend (stderr, `RUST_LOG`); no timestamp/`jiff` | MIT OR Apache-2.0 |

### Development-only (not shipped in the binary)

| Crate      | Purpose                     | License           |
| ---------- | --------------------------- | ----------------- |
| `tempfile` | Temp dirs/files for tests   | MIT OR Apache-2.0 |

## Transitive dependencies

The full resolved set pulled in to build and link the release binary (from
`cargo metadata --locked`). All licenses are permissive (MIT / Apache-2.0 / Unlicense /
BSD-style / Unicode-3.0); there is no copyleft dependency.

| Crate                  | Version          | License                              |
| ---------------------- | ---------------- | ------------------------------------ |
| aho-corasick           | 1.1.5            | Unlicense OR MIT                     |
| anstream               | 1.0.1            | MIT OR Apache-2.0                   |
| anstyle                | 1.0.15           | MIT OR Apache-2.0                   |
| anstyle-parse          | 1.0.1            | MIT OR Apache-2.0                   |
| anstyle-query          | 1.1.6            | MIT OR Apache-2.0                   |
| anstyle-wincon         | 3.0.12           | MIT OR Apache-2.0                   |
| anyhow                 | 1.0.105          | MIT OR Apache-2.0                   |
| clap                   | 4.6.10           | MIT OR Apache-2.0                   |
| clap_builder           | 4.6.10           | MIT OR Apache-2.0                   |
| clap_derive            | 4.6.9            | MIT OR Apache-2.0                   |
| clap_lex               | 1.1.2            | MIT OR Apache-2.0                   |
| colorchoice            | 1.0.6            | MIT OR Apache-2.0                   |
| env_filter             | 2.1.0            | MIT OR Apache-2.0                   |
| env_logger             | 0.11.13          | MIT OR Apache-2.0                   |
| equivalent             | 1.0.3            | Apache-2.0 OR MIT                   |
| hashbrown              | 0.17.2           | MIT OR Apache-2.0                   |
| heck                   | 0.5.0            | MIT OR Apache-2.0                   |
| indexmap               | 2.15.0           | Apache-2.0 OR MIT                   |
| is_terminal_polyfill   | 1.70.2           | MIT OR Apache-2.0                   |
| itoa                   | 1.0.19           | MIT OR Apache-2.0                   |
| libc                   | 0.2.191          | MIT OR Apache-2.0                   |
| log                    | 0.4.35           | MIT OR Apache-2.0                   |
| memchr                 | 2.8.4            | Unlicense OR MIT                    |
| once_cell_polyfill     | 1.70.2           | MIT OR Apache-2.0                   |
| proc-macro2            | 1.0.107          | MIT OR Apache-2.0                   |
| quote                  | 1.0.47           | MIT OR Apache-2.0                   |
| regex                  | 1.13.2           | MIT OR Apache-2.0                   |
| regex-automata         | 0.4.19           | MIT OR Apache-2.0                   |
| regex-syntax           | 0.8.12           | MIT OR Apache-2.0                   |
| serde                  | 1.0.230          | MIT OR Apache-2.0                   |
| serde_core             | 1.0.230          | MIT OR Apache-2.0                   |
| serde_derive           | 1.0.230          | MIT OR Apache-2.0                   |
| serde_json             | 1.0.157          | MIT OR Apache-2.0                   |
| serde_spanned          | 1.1.3            | MIT OR Apache-2.0                   |
| strsim                 | 0.11.1           | MIT                                 |
| syn                    | 3.0.10           | MIT OR Apache-2.0                   |
| toml                   | 1.2.3            | MIT OR Apache-2.0                   |
| toml_datetime          | 1.1.3            | MIT OR Apache-2.0                   |
| toml_parser            | 1.1.7            | MIT OR Apache-2.0                   |
| toml_writer            | 1.2.0            | MIT OR Apache-2.0                   |
| unicode-ident          | 1.0.27           | (MIT OR Apache-2.0) AND Unicode-3.0 |
| utf8parse              | 0.2.2            | Apache-2.0 OR MIT                   |
| windows-link           | 0.101.0          | MIT OR Apache-2.0                   |
| windows-sys            | 0.101.0          | MIT OR Apache-2.0                   |
| winnow                 | 1.0.5            | MIT                                 |
| zmij                   | 1.0.23           | MIT                                 |

> The `windows-*` crates are platform shims pulled in transitively (e.g. by `anstream` for
> colored terminal output); they are not used at runtime on Linux, hyprgroup's only target.

## System / runtime requirements

These are expected to be present on the host and are **not** bundled:

- **Hyprland** — the Wayland compositor hyprgroup manages.
- **`hyprctl`** — Hyprland's control binary (ships with Hyprland); invoked for all compositor
  queries and actions.
- Optional, for `hyprgroup menu`: a dmenu-style launcher — **fuzzel**, **wofi**, or **rofi**.

## Provenance and verification

- Exact versions are pinned in `Cargo.lock` (committed).
- No `build.rs` in hyprgroup itself; no code is downloaded or executed at build time beyond
  the crates listed above.
- No telemetry, analytics, or network calls at runtime.
