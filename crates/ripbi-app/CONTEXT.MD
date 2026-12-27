# ripbi-app — CONTEXT

Use this crate when a CLI command or desktop view needs to find a model, pair
its reports, or present a scan result. Both front ends call the same analysis
pipelines. For example, a change to which findings count toward the scan
verdict belongs here so the terminal, CI, and desktop can agree.

For selected tomix cleanup use `cleanup::preview` and `cleanup::export`.
The only target of `tx` is a private temporary directory. `scan::rescan_copy`
substitutes its model reader while preserving report discovery, configuration
and evidence. Export repeats the trial and verifies the reviewed plan and
cascade approval before writing a fresh destination.

## Rules

- **Never prints, never exits.** Progress, notes, the pairing header, and the
  project picker go through the caller's `scan::Observer`; failures are
  `ScanError` values (message + hint). Formatting, color, and exit codes are
  the front end's.
- **Typed in, typed out.** `ScanRequest` holds what a front end asks for —
  no clap types — and `Scan`/`ScanOutcome` hold what came back. A new front
  end needs nothing from `ripbi-cli`.
- **Notes carry text, not style.** A `Note` is a level (`Info`/`Warn`) and a
  sentence; the CLI draws them as its `·`/`!` lines. Their text is part of the
  CLI's byte-for-byte output, so wording changes are output changes.
- **No analysis logic here either.** Ingestion, lexing, and graph work stay in
  `ripbi-core`; this crate decides which folders to feed it and how to bucket
  what it returns.
- **Native only.** This crate targets native front ends (CLI, desktop), not
  wasm: it may use `std::fs`, threads, processes, and `ripbi-service` freely,
  with no filesystem abstraction or wasm feature gates. A browser build, if one
  ever comes, starts from `ripbi-core` (see its CONTEXT), not from here.
- `#![forbid(unsafe_code)]`.

## Entry point

Call `scan::run(&ScanRequest, &mut dyn Observer)` to run a scan. Pass
`&mut ()` for a silent observer. A successful call returns one of two outcomes:

| Outcome | What the caller has |
|---|---|
| `Scan::Skipped` | `allow_no_reports` was set and the model has no connected reports. |
| `Scan::Done(ScanOutcome)` | The reportable `output`, the ingested model and configuration, selected kinds, existing findings for comparisons, source locations, and removable IDs for `--emit tx-rm`. |

The observer sees target selection and model ingestion first, then storage notes
and report ingestion. `report_read` includes the path and normalized report
for each report successfully read. Stub and query-log notes come before graph
construction, findings, and the final sort note. Keep that order when adding
progress events because the CLI renders them as they arrive.

The query entry points share this observer:

- `lint::run` resolves the selected model and reports, loads rule packs and
  settings, and returns a `LintOutcome`. Desktop retains the `LintSession`
  from `lint::load` and calls `evaluate` after a settings change. Both
  front ends use the outcome's JSON and SARIF writers. The rule catalog is
  ordered by effective severity (error, warning, info), then rule ID.
  `lint::RuleFilter` applies search, severity and enabled status to that catalog.
- `report::run(&ReportRequest, …) -> ReportOutcome` — the inventory, already
  narrowed by the request's filters, and whether a model paired. A model
  pairs → `resolved`; under `allow_no_model` with none → `unpaired` plus a
  warning note. `report::empty_note` is the "filters matched nothing" text.
- `deps::run(&DepsRequest, …) -> DepsOutcome` — the overview or the focused
  slices (`DepsOutput`), the skip notices (the deps JSON documents the graph,
  not the run, so the front end shows them), and whether a query log was
  read. Interactive front ends split it: `deps::load` builds the graph once
  into an `Explorer`, whose `view(&DepsRequest)` answers each object operand
  or selector from memory, and whose `uses` and `bindings` list the raw
  edges and report bindings (the desktop Lineage and Inventory tabs).

- `inventory::run` lists semantic model declarations without a graph or reports. It shares model input resolution with `filter_paths` and projects the same settings as `deps::Explorer` for desktop.

- `filter_paths::load` resolves a model without ingesting reports. `FilterGraph::query` streams paths for two tables. `FilterGraph::long_paths` enumerates model-wide routes by descending hop count. The CLI uses `filter_paths::long_path_page` for offset-based paging. The desktop keeps its iterator between page requests.

- `search::run(&SearchRequest, …) -> SearchOutcome` — the matching expression
  lines (`Hit`) and the ingest skip notices. It resolves like `deps` (no
  zero-report refusal) and builds no graph. Interactive front ends split it:
  `search::load` ingests once into a `Searcher`, whose `find(&SearchRequest)`
  answers each pattern from memory (the desktop Search tab). The matcher is chosen here: core's
  `literal`, an exact substring under `case_sensitive`, or the `regex` crate
  under `regex`. `search::write_json` is the `schema_version: 1` contract
  (`crates/ripbi-cli/docs/search.md`).

`ScanOutcome::verdict(strict)` is the gate every front end shares: `Clean`,
`Findings`, or `Incomplete` (`strict` with skip notices); breakage gates only
when the selection asked for it (issue #60). `broken_only` tells a renderer the
selection was breakage alone.

`fetch::run(&FetchRequest, &Service, &mut dyn fetch::Observer) -> FetchOutcome`
has its own observer: `signed_in`, `pick`, `forecast`, `confirm_incomplete`,
`exporting`, `writing`. The incomplete-set rule lives here, so no front end
can download a partial report set without asking or being told to.

`resolve_target` and `load_query_log` stay public for any new command.

## Layout

| Module | Role |
|---|---|
| `error.rs` | `ScanError`: a message plus an optional hint naming the fix, per `docs/cli-ux-guidelines.md` — what every front end shows on failure |
| `output.rs` | `ScanOutput` and its rows (`Finding`, `BrokenOut`, `AutoDateTimeRow`, `SkipNoticeOut`, `CompareOut`, …): the presentation-ready result every renderer reads. `KINDS` is the machine kind vocabulary `--type` validates against, locked to `kind_of` by test. Shared wording and grouping every renderer uses live here too: `GROUPS` (section order and labels), `reason_phrase`, `format_bytes`, `KEEP_HINT`, and `worst_tables` |
| `json.rs` | the scan JSON contract, schema v1 (`crates/ripbi-cli/docs/scan/json.md`): `ripbi scan --json`, `--json-file`, and the desktop export all write it |
| `sarif.rs` | `scan --sarif` (issue #142): the SARIF 2.1.0 log. A fixed `RULES` catalogue (ids are the contract, order is `ruleIndex`); a `Locator` that `scan.rs` feeds per finding (the TMDL declaration line from `ripbi_core::ingest::source_locations`, else the model or report file, including `reportExtensions.json` for PBIR report measures); fingerprints hashed from `compare::Key`; and `Existing`: under `--compare-root`, `scan.rs` keeps the findings the other modes drop so they render as `external` suppressions. Relative URIs are anchored at the scan's cwd (`%SRCROOT%`) |
| `tx_rm.rs` | `scan --emit tx-rm`: the reported findings plus dead auto date/time tables as JSON Lines for tomix's batch `tx rm --from` — `{type, table?, name, id}` per line (`serde_json`, never hand-built; non-ASCII as `\uXXXX` so the pipe survives PowerShell re-encoding), an unnamed relationship as `{type, path}` in endpoint form, report measures and bookmarks as `# skipped` comments. No ordering: `tx` judges the whole set. Contract: `docs/scan/tx-rm.md` |
| `vso.rs` | `scan --azure-devops`: one `##vso[task.logissue]` line per finding, rendered from `sarif::issues` (the same rule ids, messages, and sites; `sourcepath` is cwd-relative). Drops `--compare-root` existing findings like the non-SARIF modes; escaping follows azure-pipelines-task-lib |
| `markdown.rs` | `scan --markdown-file` (issue #143): the Markdown job summary / PR comment — headline counts (new · fixed · existing under `--compare-root`), per-type totals, the findings and `Fixed since` tables capped at `MAX_ROWS`, and `output::worst_tables`. Rendered from `ScanOutput` alone; ids go through `code`, which escapes pipes in Markdown tables. The CLI writes it as a side output |
| `locate.rs` | `Locator`: the TMDL declaration line or report file behind each finding, keyed by its comparison fingerprint (SARIF and `##vso` point annotations at it); `Existing`: the findings a comparison kept for SARIF suppressions |
| `fetch.rs` + `fetch/layout.rs` | tenant fetch (contract: `crates/ripbi-cli/docs/fetch.md`), over `ripbi-service`. `token_source` picks the sign-in (`AuthMode`; env read through a closure so tests inject it); `resolve_model` takes a portal link, workspace/model names or ids (no workspace: search all, refuse on ambiguity), or the observer's `pick`. `downstream::discover` + optional `verify` reach the observer as the forecast; a non-downloadable model is an error, and an incomplete report set asks `confirm_incomplete` when interactive and is refused otherwise unless `allow_incomplete`. `layout.rs` checks the output dir (empty, an earlier fetch of the same model, or `force`), writes parts through `safe_join` (untrusted paths), skips `StaticResources/`, and writes `ripbi.toml` (marker line; a foreign one is kept) and the `Manifest`. `refused` marks a run where more reports failed than forecast and nobody accepted that |
| `manifest.rs` | `.ripbi/source.json`, the manifest `fetch` writes (schema in `crates/ripbi-cli/docs/fetch.md`); `scan` reads it for the `incomplete_report_set` skip notice |
| `scan.rs` | Resolves inputs, reads the model and reports, builds the graph through core, applies ignore/type filters, and constructs `ScanOutput`. See [scan decisions](#scan-decisions) below. |
| `report.rs` + `report/json.rs` | `ripbi report`'s inventory (issue #33): resolve like `scan`, build the graph to read `broken_bindings` (attributed to the originating report by input index and to its pages and visuals by name; the same `unknown_object` suppression bar) and reachability (`used`). The glob filters (`page`/`visual`/`site`/`kind`/`matches`/`broken`) prune the tree and recompute counts. `allow_no_model` inventories reports with no paired model — listing only, `used`/`broken` refused; it rescues the typed no-model pairing failures (`ScanError::is_no_model`), never mistyped paths. `json.rs` is the `schema_version: 1` contract (`crates/ripbi-cli/docs/report.md`) |
| `deps.rs` + `deps/json.rs` | `ripbi deps`'s exploration (issue #20): resolve like `scan` **minus the zero-report refusal** (model-only exploration is valid), then core's `dependencies_of`/`impact_of` slices and `lookup::resolve_reference` (ambiguity lists candidates, typos offer the nearest match). `--consumer`/`--in-report`/`--on-page` restrict results after full traversal; `kept` (`ripbi_keep`, issue #151) and `queried` (`--queries-from`) ride on the impact slice and drop under any filter. `json.rs` is the `schema_version: 1` graph contract (`crates/ripbi-cli/docs/deps.md`); the human trees and `--graph` diagram stay in the CLI |
| `config.rs` | `ripbi.toml` discovery (cwd upward), parsing, path resolution; `StatsSetting` is the shared `--stats-from`/`[scan].stats_from` value (`none` or a path); top-level `queries_from` is the query log both `scan` and `deps` read, and `queries_item` picks its model |
| `discover.rs` | PATH classification, PBIP stem pairing, cwd candidate discovery; model target resolution (`.SemanticModel`/`definition/`/`model.tmdl` folders, the `.pbip` naming the project, and model files: `model.bim`, `.abf`, a PBIT/PBIX embedding its model — `is_model_file`; a model-bearing PBIX pairs with itself, a thin one with a sibling model) and bound-report folder walking (byPath → stem → `byConnection` name). Report→model pairing climbs stem sibling → sole `.SemanticModel` sibling → `definition.pbir` `byPath` → `byConnection` dataset name (pairing only when exactly one sibling model's stem or `.platform` display name carries it); a project with no model folder of its own pairs through its stem-named report's reference |
| `compare/impact.rs` | Compares model measure bodies for `scan --compare-root` (#264). Current graph paths explain edits and base graph paths explain deletions. JSON and Markdown share the grouped visual bindings. Impact never gates. |
| `compare.rs` | `scan --compare-root` fingerprints (issue #141): `Entry` (kind + display id, plus reason/site, report name, or verdict), matched case-folded through `Key` and never by path; `Detected` (the ordered map one scan fills) and `fixed`. `scan.rs` runs the "before" pass as the same scan in the other root (`baseline`: the caller's `CompareRequest` carries the rebased request, the observer stays silent, `probe` collects what it detected), fingerprints every finding before its own filters (so a filtered finding is never "fixed"), and drops existing ones after them, counting `existing` |
| `glob.rs` | case-insensitive `*`/`?` matcher for `[scan].ignore` |

### Scan decisions

- **Inputs.** `resolve_target` is the shared entry point. It handles an explicit
  model, a positional or configured target with report anchors, a model derived
  from report anchors, and discovery in the working directory. Workbooks must be
  supplied explicitly as reports. A workbook alone cannot identify its model.
  `is_report_item`, `binary_workbook_error`, and the `workbooks` flag on scan
  and dependency outcomes preserve those distinctions.
- **No connected reports.** The refusal (exit 2) and the
  `--allow-no-reports` skip (exit 0) use the same explanation. `dedupe` and
  `skip_notice_out` handle ingestion notices for callers.
- **Storage.** `attach_storage` tries the source selected by `--stats-from`,
  then `[scan].stats_from`, then an automatically detected `.pbi/cache.abf`.
  Failure to read an explicitly requested source is an error. For an
  automatically detected source it produces a note.
- **Observed queries.** `load_query_log` is shared with `deps`. An unreadable
  export is an error. Notes report its size and time window. For a multi-model
  export, select by `--queries-item` or the model's file or folder name.
  Count no queries when no model matches. A missing match, or a single-model
  log with a different name, produces a `stale_state` notice. `--strict`
  treats skip notices as incomplete coverage. `coverage_caveat` accounts for
  the query log in the explanation.
- **Auto date/time.** A dead date table's finding appears with its verdict.
  The section is visible when type selection includes tables or is unspecified.
- **Duplicate measures.** Lint owns the user-facing check. Scan preserves
  `ScanOutput::duplicates` for JSON and plain consumers using the same DAX detector. It contributes
  no rows to `reported()`, the verdict, `existing`, `fixed`, SARIF, or
  `##vso`. Ignore rules remove individual members. Type selection hides the
  list. A comparison drops a group already present in the baseline using its
  member fingerprint (`Entry::duplicate_measure`).
- **Broken bindings.** Apply ignore rules first, then type selection. Suppress
  remaining candidates if an `unknown_object` model-ingest notice could hide
  a referenced name. Report the rest. Broken bindings affect the scan exit
  code only when the caller selected `--broken`.
