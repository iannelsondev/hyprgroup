<!--
A human is accountable for every change: you have read and understood every line and tested it.
AI assistance is welcome, but do not forward raw, unreviewed model output.
Open PRs against `dev`, keep history linear (rebase, no merge commits), and do not bump the version.
-->

## What & why

<!-- What does this change do, and why? Link the issue it closes, e.g. "Closes #123". -->

## How tested

<!-- The exact commands you ran and their result. Real output, not a description. -->

```text

```

## Checklist

- [ ] `cargo fmt --all --check` passes
- [ ] `cargo clippy --all-targets --locked -- -D warnings` passes
- [ ] `cargo test` passes
- [ ] `cargo build --release` succeeds
- [ ] `RUSTDOCFLAGS="-D missing_docs" cargo rustdoc` is clean (public items documented)
- [ ] Docs updated with behavior (README / `--help` / doc comments), if user-facing
- [ ] No new runtime dependency (or discussed in an issue first); `SBOM.md` updated if deps changed
- [ ] No bundled GUI / UI-toolkit dependency, no shell strings built from input
