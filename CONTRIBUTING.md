# Contributing to hyprgroup

Thanks for your interest in improving hyprgroup! This is a small, focused tool — a
CLI/daemon for named groups of Hyprland virtual desktops — and contributions that keep it
small and focused are very welcome.

By contributing you agree that your work is licensed under the project's [MIT License](LICENSE).

## Before you start

- For anything non-trivial, **open an issue first** to discuss the approach. A quick
  agreement on direction saves everyone a rewrite.
- Bug fixes and docs improvements can usually go straight to a PR.
- hyprgroup deliberately has a **narrow scope** and a **small dependency set**. New runtime
  dependencies are a hard sell — please raise them in an issue before adding one.

## Development setup

You need a recent stable Rust toolchain (see `rust-version` in `Cargo.toml` for the minimum)
and a working `hyprctl` if you want to exercise it against a live Hyprland session.

```sh
git clone <your-fork> && cd hyprgroup
cargo build                 # debug build for iterating
cargo test                  # unit + doc tests — must stay green
cargo clippy -- -D warnings # lints must be clean
cargo fmt --all             # format before committing
```

Much of the logic is unit-testable without a running compositor (matching, capture, config
round-trips, the MCP protocol core). Prefer adding tests at that level.

### Release builds

Release artifacts are built optimized and stripped:

```sh
cargo build --release
```

Please make sure your change builds and tests cleanly in **both** debug and release.

## Branching and the release pipeline

hyprgroup uses a two-branch model:

- **`dev`** is the default integration branch. **Open your pull request against `dev`.**
- **`main`** is the release branch. Changes flow `dev` → `main` when a release is cut.
- A **`vX.Y.Z` tag on `main`** triggers the release pipeline (build, package, publish). Only
  maintainers cut releases and push tags.

Versioning is [SemVer](https://semver.org/); the project is pre-1.0, so expect `0.y.z` bumps.
Please **do not** bump the version in your PR — maintainers handle version bumps and tags as
part of cutting a release.

### History: linear, no merge commits

We keep history linear and readable — **no merge commits, ever**:

- **Rebase your PR branch onto the latest `dev`** before it's reviewed (`git fetch && git rebase
  origin/dev`). Don't merge `dev` into your branch.
- A PR is integrated into `dev` by **rebasing its commits on** (they're preserved, in order) —
  or squashed when the commits are just fixups/noise. Either way there is **no merge bubble**.
  So write a clean commit series: each commit should build and tell one step of the story.
- `dev` → `main` is brought across as a **clean rebased/squashed line** when a release is cut, so
  `main` stays a tidy, linear sequence of releases.

If you keep your branch rebased and your commits tidy, your change lands exactly as you wrote it.

## Pull request checklist

Before you open a PR, make sure:

- [ ] `cargo build` and `cargo build --release` succeed.
- [ ] `cargo test` passes.
- [ ] `cargo clippy -- -D warnings` is clean.
- [ ] `cargo fmt --all` has been run.
- [ ] New behavior has tests; changed behavior has updated tests.
- [ ] User-facing changes update the `README.md` and `--help` text / doc comments.
- [ ] The PR is focused — one logical change, with a clear description of **what** and **why**.
- [ ] Commits are reasonably scoped with clear messages.

## Commit and PR style

- Write imperative, present-tense summaries ("Add delete command", not "Added…").
- Keep the subject line short; put the rationale in the body.
- Reference issues with `Closes #N` / `Fixes #N` where relevant.

## AI-assisted contributions

**AI-assisted contributions are welcome.** Many maintainers use coding assistants too, and a
PR written with help from an AI tool is judged by exactly the same standard as any other PR —
on its merits.

That standard is non-negotiable:

- **A human is accountable for the PR.** The person who opens it vouches for it. "The AI wrote
  it" is not an explanation for a bug, a design choice, or a security issue.
- **You have read and understood every line** you are submitting. If you can't explain why a
  change is correct, it isn't ready.
- **It is genuinely tested.** Run the build, the tests, and clippy locally — and verify the
  behavior actually works (against a real Hyprland session where that matters), not just that
  it compiles.
- **It is well-designed and in scope.** It fits the architecture and the project's narrow
  focus; it doesn't smuggle in new dependencies, dead code, or unrelated churn.
- **It is reviewed by a human before submission** — by you. Don't forward raw model output.

What we will decline: unreviewed bulk output, speculative "AI found these issues" dumps
without a verified fix, drive-by refactors, and PRs whose author can't speak to how they work.
Low-effort AI noise wastes maintainer time and will be closed.

In short: use whatever tools you like, then do the human work of making it a good,
well-tested, well-understood change. That's the whole bar.

## Reporting security issues

Please **do not** file security problems as public issues — see [SECURITY.md](SECURITY.md)
for private reporting.
