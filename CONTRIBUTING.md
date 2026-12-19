# Contributing

To try a change locally, build the CLI and scan the bundled AdventureWorks
project. If you're working on the desktop app or the user guide, each has its
own build instructions below.

[AGENTS.md](AGENTS.md) maps tasks to crates, their `CONTEXT.MD` files, and
the project's coding standards. Human and AI contributors use the same
standards. For an introduction to the tool itself, see the [README](README.md).

## Dev setup

Install [stable Rust](https://rustup.rs/). The workspace uses the 2024 edition.
CI tracks the current stable compiler, and the project has no separate minimum
supported Rust version.

```sh
git clone https://github.com/bgarcevic/ripbi.git
cd ripbi
cargo build --workspace
```

CI runs on Linux, macOS, and Windows. Try your build on the sample project.

```sh
cargo run -p ripbi -- scan "samples/AdventureWorks Sales.pbip"
```

<a id="local-ci-parity"></a>

## Run the checks locally

Run the workspace Rust checks from the repository root.

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
cargo lint-production
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --all-features --locked
cargo test --workspace --locked
```

The `cargo doc` step checks links between Rust API docs. On PowerShell, run
`$env:RUSTDOCFLAGS='-D warnings'` before the `cargo doc` command.

The standalone desktop package has its own lockfile and platform CI. Run
`cargo lint-production` from `desktop-egui/` to check its production targets.

CI also runs Semgrep's Rust security rules across the workspace and desktop app,
including integration tests. Warning- and error-level findings fail the check.
To run it locally with [pipx](https://pipx.pypa.io/), run this from the repository root.

```sh
pipx run --spec semgrep==1.188.0 semgrep scan --config p/rust --include '*.rs' --severity WARNING --severity ERROR --error --metrics=off .
```

### Rust best practices

| What gets checked | Where it runs |
|---|---|
| Redundant clones and collections, large stack arrays, large values passed by value, and `Rc<Mutex<_>>` | Clippy on all targets |
| Lint exceptions use `#[expect(..., reason = "...")]`, stale expectations fail, and ignored tests give a reason | All-target Clippy with warnings denied |
| `panic!`, `unwrap`, `expect`, `dbg!`, `todo!`, `unimplemented!`, and unnecessary `Option` or `Result` wrappers | `cargo lint-production` checks the libraries, binaries, and build scripts. Test fixtures can use panicking assertions |
| Terminal print macros, direct stdout/stderr handles, and process exit in the core and app libraries | Crate-scoped Clippy checks |
| Unsafe Rust outside the XPress9 FFI and missing safety comments on unsafe blocks or impls | Cargo lint policy and Clippy, including the optional encoder |
| Public API documentation in core, app, service, and XPress9, rustdoc links, and runnable examples | Compiler, rustdoc, and doctests |

Reviewers still judge schema-drift handling, the semantics of test assertions,
whether a TODO's issue tracks the work, and design choices such as ownership
and dispatch. Use release-mode measurements for performance claims.
The repository includes the rationale in its [Rust handbook](.agents/skills/rust-best-practices/SKILL.md).

### Local Git hook

Enable the pre-commit hook per clone.

```sh
git config --local core.hooksPath .githooks
```

The hook uses Python 3 and rustfmt to check the staged Rust source in the
workspace and the desktop app. With a partially staged file, it checks the
version in the Git index and leaves your working copy alone.

## Where things live

| If you are changing… | Start in… |
| --- | --- |
| File parsing, DAX or M references, or which objects count as used | [ripbi-core](crates/ripbi-core/CONTEXT.MD) |
| Project discovery, shared analysis, or machine-readable results | [ripbi-app](crates/ripbi-app/CONTEXT.MD) |
| Commands, flags, terminal output, or exit codes | [ripbi-cli](crates/ripbi-cli/CONTEXT.MD) |
| Sign-in, Power BI or Fabric requests, or downloading definitions | [ripbi-service](crates/ripbi-service/CONTEXT.MD) |
| XPress9 decompression for embedded models | [ripbi-xpress9](crates/ripbi-xpress9/) |
| The graphical app | [Desktop development guide](desktop-egui/README.md#design) |

## Docs site

Edit the source page for the part of the guide you're changing.

| Page | Source |
| --- | --- |
| Getting started, cleanup, and the table of contents | `book/manual/` |
| Command and configuration references | `crates/ripbi-cli/docs/` |
| How the analysis works | `crates/ripbi-core/docs/` |
| Desktop walkthrough | `desktop-egui/README.md` |
| Release history | `CHANGELOG.md` |

`book/assemble.sh` copies these into `book/src/` and adapts links for the
published guide. The next build replaces that directory. To preview changes
with the same mdBook and link-checker versions as CI, run:

```sh
cargo install mdbook --version 0.4.52 --locked
cargo install mdbook-linkcheck --version 0.7.7 --locked
book/assemble.sh && mdbook serve book
```

The [Pages workflow](.github/workflows/pages.yml) checks internal links on
documentation pull requests and publishes from `main`. Keep the tool versions
in sync with that workflow. Pairing mdBook 0.5 with this link checker causes
an “Unable to parse RenderContext” error.

The README and user guide use recordings of real CLI runs. This command
refreshes the animated SVGs in `docs/media/`.

```sh
python scripts/record_demos.py
```

The script builds a release binary and replays each demo in a throwaway git
repository. An unchanged recording produces no diff.

To refresh the interactive AdventureWorks example and measure local scan
times, run these commands from the repository root.

```sh
cargo build --locked --release --bin ripbi
python3 scripts/benchmark_scans.py --refresh-example
python3 scripts/benchmark_scans.py
```

The refresh command writes `book/manual/example/scan.js` after confirming
that the simulated query protects exactly one measure. Check the counts
in `book/manual/example.md` against the new results. If you publish new
timings in `book/manual/benchmarks.md`, include the revision, hardware,
operating system and Rust version with the table.

Run the [offline lineage benchmark](benchmarks/lineage/README.md) to check
usage verdicts, attribution and direct and indirect dependencies against
hand-labelled fixtures. CI publishes the per-case evidence with each run.

```sh
cargo build --locked --bin rib
python3 benchmarks/lineage/run.py
python3 -m unittest discover -s benchmarks/lineage
```

To refresh the filter-path paging GIF, use Python with Pillow installed.
The recorder runs both pages against the synthetic six-hop fixture.

```sh
cargo build -p ripbi --bin ripbi
python scripts/record_filter_paths.py --binary target/debug/ripbi
```

## Contribution norms

For a behavior change, add or update the test that exercises it. Unit tests
live beside the Rust implementation. Each crate's `tests/` directory holds
its integration tests and fixtures. If CLI output changes, check the saved
output under `crates/ripbi-cli/tests/fixtures/`, including the AdventureWorks
baseline.

Two standards matter especially when adding a parser or a command. Core and
app code return results for the caller to display. Parsers must handle missing
or unfamiliar fields because Power BI schemas change between versions.
[All five coding standards](AGENTS.md#coding-standards)

For a bug report, include a small reproduction, the result you expected, the
result you saw, and your `ripbi --version`. A command against a bundled
sample or a small synthetic `.pbip` or TMDL example is often enough.

## Samples

The projects under [`samples/`](samples/) are Microsoft's own sample projects,
redistributed under MIT and attributed in [samples/README.md](samples/README.md).
They are not covered by ripbi's license. Never modify or relicense them, and
don't add new test fixtures there — fixtures belong with the crate that uses
them.

## Commits and PRs

- PRs are squash-merged, so the **PR title** becomes the commit subject on
  `main`. Write it as a [Conventional Commit](https://www.conventionalcommits.org/)
  in the imperative mood: `feat(scan): add --queries-from`,
  `fix(tmdl): keep columns named in partition M`, `docs: …`. Allowed types:
  `feat`, `fix`, `perf`, `refactor`, `docs`, `test`, `build`, `ci`, `chore`,
  `revert`, `style`. The `pr checks` workflow enforces this, because the title
  decides the next version (see [Versioning](#versioning)).
- Add an entry under `## [Unreleased]` in [CHANGELOG.md](CHANGELOG.md) for any
  change users can see: it becomes the release notes. PRs that touch shipped
  code (`crates/*/src`, the GitHub Action, the Azure Pipelines
  template) without one fail the check; a maintainer adds the `skip-changelog`
  label for changes users cannot see.
- No AI attribution: PR descriptions and commits must not carry
  `Co-authored-by: … <noreply@anthropic.com>` trailers or "Generated with
  Claude Code" footers. The check rejects them, and the project's
  `.claude/settings.json` turns them off for Claude Code sessions.
- Reference the issue in the PR description ("Closes #41").
- Keep PRs small and focused — one change per PR.
- Don't bump versions in your PR: releases are automated (below).

## Releases

Releases are automated by `.github/workflows/release-pr.yml` and
`release.yml`:

- A bot keeps one `chore(release): prepare X.Y.Z` PR open from the
  `release/next` branch, rebuilt on every merge to `main`. It moves
  `[Unreleased]` into a dated `[X.Y.Z]` section and bumps every version file
  (`python scripts/sync_version.py --set X.Y.Z`). With nothing under
  `[Unreleased]`, there is no release PR.
- Polish the notes by editing `CHANGELOG.md` on that PR just before merging;
  the next merge to `main` rebuilds the branch and drops edits made there.
- Merging it tags `vX.Y.Z` and starts `release.yml`: the CLI archives (each
  run once on its native runner first), one
  GitHub release whose body is the changelog section, then the GitHub Action
  mirror and crates.io.

The tag build also verifies the CLI archives and generates WinGet, Scoop
and Homebrew manifests. See [the package manager release guide](packaging/README.md)
for test installs and the optional publication jobs.

The release workflow also publishes the three install-tested Python wheels.
Configure a PyPI trusted publisher for project `ripbi`, repository
`bgarcevic/ripbi`, workflow `release.yml`, and GitHub environment `pypi`.
Maturin reads the version from the CLI crate's workspace metadata.

To check the wheel locally, run `maturin build --release --out dist`, install
the resulting wheel in a fresh Python 3.11+ environment, then run
`python scripts/check_installed_wheel.py` from the checkout.

### Versioning

The bump comes from the PR titles since the last release: `feat` is a minor,
everything else a patch, and `!` after the type (`feat!:`) or a
`BREAKING CHANGE:` line in the body a major. Breaking PRs need the
`breaking-approved` label. While the major version is 0, breaking changes bump
the minor instead.

A `Release-As: X.Y.Z` line in a commit body since the last release overrides
the computed version (the newest wins): use it in a squash-merge message for a
deliberate 1.0.0, or when the titles undersell a release.

### Version metadata

Every crate and the CLI archives share one version and tag.
The source of truth is `[workspace.package].version` in the root `Cargo.toml`.
`python scripts/sync_version.py --write` (Python 3.11+) propagates it to the
workspace dependency requirements, the local package versions in `Cargo.lock`,
and the pinned
install examples in `book/manual/installation.md`; `--set X.Y.Z` changes the
workspace version first. Third-party dependency versions stay unchanged. CI
rejects drift, and the release checks the tag against it before building.

To release by hand (a release candidate, or if the bot is unavailable): run
`--set`, cut the changelog section, merge, then push the `vX.Y.Z` tag
yourself. A tag pushed by hand starts `release.yml` directly.
