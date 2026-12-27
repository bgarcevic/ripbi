# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- The Supported inputs guide maps discovery, field usage, broken references and storage coverage to each input format, with reproducible examples and links to tests (#273).
- Generate WinGet, Scoop and Homebrew manifests from verified release archives. Managed CLI installs now show their own upgrade command in `ripbi update` and in update notices (#144).
- The `RipbiScan@1` Azure Pipelines task preview compares pull requests and publishes scan evidence using Node.js and the agent tool cache. The existing steps template is still available.
- A VS Code extension preview highlights unused TMDL declarations, counts visual bindings and opens a dependency view. `scan --declarations` adds opt-in source locations to JSON.
- The desktop app saves filtered scan reviews as versioned `.ripbi-session` files. Reopen them offline and check or relink local inputs before running another scan.
- Preview selected TMDL removals and measure keep reasons with `ripbi cleanup` or desktop Cleanup preview. Review cascades, rescan, and export a patch or project copy without editing the original (#263).
- Review multiple roots with `fetch --workspace NAME --all-models --scan`, filter by name or ID, and collect per-model projects and a combined JSON summary (#271).
- `fetch --include-downstream` and `--inventory` trace additional model, notebook, dashboard and function consumers. Inspect per-item gaps in the manifest, scan JSON and desktop Coverage, or enforce them with `fetch --scan --strict` (#260).
- Trace Power Query fields through renames, selections, joins, expansions and combinations to model columns and visuals with `deps --lineage`, `--source-column`, `--visual`, or desktop Lineage (#266).
- `scan --sources` and `deps --sources` list physical SQL inputs and their model-table consumers. Incomplete evidence stays unknown and does not change the scan verdict (#83).
- `ripbi mcp` serves read-only scan, dependency, report inventory and lint tools over stdio for local AI clients (#148).
- `scan --html-file review.html` creates an interactive, offline report with searchable findings, coverage, sizes, comparison status and dependency evidence (#268).
- `ripbi lint --compare-root` distinguishes new, existing and fixed findings.
  The severity threshold applies to new findings. `--strict` still fails
  when a comparison is incomplete.
- Lint can locate visuals entirely outside a report's desktop canvas,
  including visuals inside translated groups. Enable `RIPBI_OFF_CANVAS_VISUAL`
  or select the Full profile.
- Lint can flag implicit column aggregations in PBIR and legacy report visuals.
  Enable `RIPBI_IMPLICIT_AGGREGATION` or select the Full profile.
- `ripbi similarity` compares local models by distinct DAX measure formulas.
  Review pairs by overlap and see changed formulas or names in the summary.
  Use `--verbose` to inspect every match.
- `ripbi scan --compare-root` shows which visuals to test after a measure
  changes or disappears. The Markdown summary and JSON include dependency
  paths and coverage gaps. Impact alone never fails a scan.
- Set `comment: true` in the Azure Pipelines template to post the scan
  summary on Azure Repos pull requests. Later runs update the same comment.
- Use `--ignore-keep` with `ripbi scan` or `ripbi deps` to check usage
  without `ripbi_keep` annotations. In desktop, select **Ignore ripbi_keep
  annotations** under **Comparison and evidence**. The model stays unchanged.

### Fixed

- A DAX query's `DEFINE MEASURE` names stay local to that query. App scans
  no longer flag these names as missing or count a shadowed model measure
  as used. The definition's own dependencies are still traced.

## [0.18.2] - 2026-12-14

### Fixed

- Strict Fabric app scans now trace DAX from finite `Object.entries` batches
  and from literal table lists composed with `map().join()`. Unknown queries
  and dynamic field names still produce coverage notices.

## [0.18.1] - 2026-12-14

### Fixed

- Strict Fabric app scans now resolve connector IDs within the selected
  profile and trace default query callbacks with integer substitutions.
  Conflicting bindings and opaque DAX still produce coverage notices.

## [0.18.0] - 2026-12-14

### Added

- Explore an interactive AdventureWorks scan in the user guide, see how
  logged queries affect findings, and reproduce local scan benchmarks.
  The guide also includes troubleshooting steps for unexpected results.
- `ripbi fetch` discovers deployed Fabric apps and Data Agents. Scans trace
  app queries, snapshot builders and selected agent tables to their semantic
  models. The CLI, JSON and desktop show objects with only possible usage
  separately and exclude them from removal suggestions.
- `ripbi inventory` lists model objects, storage modes and relationship
  settings without requiring a report. Filter by table or type and export
  with `--json` or `--plain`. Desktop **Inventory** shows storage modes and
  relationship settings in the selected object's details.
- Desktop **Inventory** now lists **All**, **Used** and **Unused** objects
  by table, with unused column and measure counts. Follow references,
  inspect DAX and Power Query expressions, or jump to the report visual
  that uses a field.
- `ripbi-core` exposes partition storage modes and the model default, plus
  relationship security filtering and referential integrity (#17, #18).
  DirectQuery lint checks now use the same inherited modes as model readers.
- Desktop **Unused objects** separates unused tables from used tables with
  unused members. Expand each table to see its matching findings.

### Changed

- The desktop app uses IBM Plex fonts and updated light and dark themes.
  **Unused objects** highlights table groups and right-aligns reference
  counts and sizes to make them easier to compare.

### Fixed

- `ripbi scan --strict --emit tx-rm` now leaves stdout empty when skip
  notices make the scan incomplete. It still exits `2` and reports the
  notices on stderr and in any requested JSON file.

## [0.17.0] - 2026-12-10

### Added

- Python wheels bundle the CLI for Linux x86-64, Windows x86-64 and Apple Silicon.
  Fabric notebooks can scan local projects or fetch a published model and its
  reports, then inspect the findings in pandas.

## [0.16.1] - 2026-12-10

### Fixed

- Strict scans resolve bare measures inside iterators over single-column date
  results such as `DATESINPERIOD`, `DATEADD`, and `DATESYTD`, and over
  `FILTERS`, `FIRSTNONBLANK`, and `LASTNONBLANK` with a qualified column.
- Concurrent lint settings edits now share a lock beside the settings file,
  even when the editors use different temporary directories.
- Opening a second desktop instance preserves an update waiting for restart.
- XPress9 releases the codec handle after a failed chunk. Later calls on that
  encoder or decoder return the original error.
- Scan keeps the model key and default row label of a used table, along with
  measures used for DirectQuery page-refresh change detection and their inputs.
  CLI Impact and desktop Lineage identify the owning table or consuming report page.
- DAX interval and calendar-option literals no longer keep identically named
  tables alive. Explicit references to those tables still count.

## [0.16.0] - 2026-12-09

### Added

- Run `ripbi lint` or choose **Lint project** in the desktop app to check
  semantic models and reports. Essential enables 22 rules by default. Choose
  Minimal or Full to narrow or expand the checks. Desktop findings show the affected object and suggested fix, with
  source locations under Details. Both interfaces support custom YAML or JSON
  packs, Tabular Editor ignore annotations, and JSON or SARIF exports.
- Import Tabular Editor `BPARules.json` files through `ripbi lint --bpa-rules`
  or **Lint → Rules → Add rule pack…**. Both clients report unsupported expressions
  and honor existing BPA ignore annotations.
- Full also checks for unused DAX variables and hidden tables, columns and
  measures with no model-internal consumers. Removal candidates show measured storage when available.

### Changed

- Broken-reference and lint checks now agree on calculation-item DAX. A bare
  column outside row context is reported as unresolved. A qualified reference
  keeps its column in use. Iterators also resolve columns through filtered tables
  and lexical table variables. Ambiguous row sources appear in scan notices and
  lint coverage, with possible dependencies kept out of cleanup findings.

- Scan and desktop **Broken references** flag measures and expressions supplied to
  built-in DAX arguments that require a column, including single-argument `MAX`
  and `MIN`. Coverage spans 101 functions, including relationship endpoints,
  grouping columns and date inputs. Diagnostics name the function, argument
  position and supplied expression.
- Broken references now checks 14 visual-only DAX functions against their
  evaluation context. Matrix diagnostics identify the visual calculation and its
  invalid projected column or grouping level. Eight weekly time-intelligence
  functions and three `WEEK` overloads check that the named calendar identifies
  a week. Boundary and balance functions also require a day category, and
  `DATESINPERIOD` with `WEEK` requires the Date category itself.
- Desktop **Broken references** shows the report and location of each broken
  binding. Broken DAX definitions show their source file, declaration line when
  available, and any affected visuals found by the scan.
- **Duplicate measures** appears alongside the other semantic-model lint rules.
  Its finding lists model and report measures with their shared DAX. The scan JSON and plain
  formats retain their duplicate records for existing integrations.

### Fixed

- Excel scans track the base fields used by PivotTable calculations and recover
  field bindings through the workbook's cache ID when a direct cache link is
  missing. Use `ripbi report book.xlsx --allow-no-model --fields` to inspect
  workbook bindings without a local semantic model.

## [0.15.0] - 2026-12-02

### Added

- See how one table can filter another with `ripbi filter-paths --from TABLE --to TABLE`
  or the desktop **Filter paths** view. Choose a relationship to
  inspect its columns, cardinality, direction, and active state. In the desktop
  graph or list, you can also see which measures and calculation items call
  `USERELATIONSHIP` on those columns.
- Browse routes across the whole model with `ripbi filter-paths --long` or
  **Long paths (3+ hops)** in the desktop app. The longest routes appear first,
  ten per page. Choose a route to highlight its relationships. Both the CLI
  and desktop let you include inactive relationships.

- The desktop Tenant tab supports browser sign-in. Choose a workspace and
  semantic model, preview the reports to check, then fetch their definitions.

### Changed

- Desktop scan results group findings and exploration tools in a sidebar and
  show which reports were checked on every view. Filter unused objects by name
  or type and select an object to open its details. Changing the report inputs
  prompts you to analyze again. The previous scan stays available until the
  new one succeeds. **Scan coverage** shows the charts, checked reports and
  their visuals, parser notices and logs. Pass a model path to `ripbi-desktop`
  to open and analyze it.
- In the Rust API, `Relationship::filtering` replaces the `filters_both_ways`
  field. It carries both endpoint cardinalities and the declared cross-filter
  setting. Call `filtering.direction()` for the effective direction.

### Fixed

- The macOS Dock icon now has the same visible size as neighboring app icons.
- TMDL scans now ignore Finder’s `.DS_Store` files in `definition/`, `tables/`,
  and `roles/`, eliminating unexpected-file notices for these files.

## [0.14.1] - 2026-12-01

### Fixed

- TMDL models with a `definition/perspectives/` folder now load without an
  unknown-directory notice. The folder alone no longer makes a scan partial (#224).
- TMDL partition sources now retain expression lines indented with a mix of
  tabs and spaces. This fixes missing calculated-table rows and spurious
  `unknown_property` warnings on Power BI Service exports (#223).

## [0.14.0] - 2026-12-01

### Added

- **Paginated report analysis.** `ripbi scan Invoice.rdl` finds unused dataset
  fields, datasets, and data sources, and points broken filters to their RDL
  lines. Pair a report with `--model` to trace its DAX and MDX queries to model
  objects in `deps`. `ripbi fetch` downloads directly related paginated reports
  for analysis alongside other Power BI reports.
- **`ripbi search` finds text in DAX and Power Query.** `ripbi search PATTERN`
  lists every matching line of every expression in a model and its reports:
  measures (with their format strings, detail rows, and KPIs), calculated
  columns and tables, calculation items, RLS filters, functions, partitions,
  shared expressions, and report-level measures. Each hit shows the owning
  object and the line and column. The pattern is a case-insensitive substring;
  `--regex` reads it as a regular expression and `--case-sensitive` matches
  case. `--dax`, `--m`, and `--type` narrow the search, and `--plain` and
  `--json` are the machine formats. The command exits `0` with or without
  matches and `2` on an error.
- **The desktop app has a Search tab.** It runs the same search as you type,
  over the analyzed model and its reports: each object with a match, then its
  matching lines with the match highlighted. "Match case", "Regex", and a
  DAX / Power Query choice narrow it, and double-clicking a row opens that
  object's lineage.
- **`scan` lists duplicate measures.** Measures whose DAX is the same once
  whitespace, comments, name casing, and table-name quoting are ignored are
  grouped in a **Duplicate measures** section, with the expression they share.
  Report-level measures take part, so a report measure that copies a model
  measure shows up. The section is advice: it is not counted as a finding and
  never changes the exit code. `--json` adds a `duplicates` array and
  `summary.duplicates` / `summary.duplicates_total`, `--plain` adds one
  `duplicate_measure` record per group, and the Markdown summary adds a table.
  A type selection (`--type`, `--broken`) leaves the section out, and
  `--compare-root` lists only groups the other checkout did not have. SARIF and
  Azure DevOps output do not carry duplicates.

### Changed

- **Dependency updates** (#227): rusqlite 0.42 (bundled SQLite 3.54.1 used to
  read `.abf` model metadata), zip 9.6, ureq 3.5.2, flate2 1.1.11, jsonschema
  0.61, and cc 1.11.2, plus their transitive updates. No behavior change.

### Fixed

- The `ripbi-app` SARIF and Azure DevOps writers return an
  `io::ErrorKind::InvalidInput` error when a caller supplies an unknown finding
  kind. The error names the kind and is returned before any output is written.

## [0.13.0] - 2026-10-28

### Added

- **The desktop app shows inventory and lineage.** An **Inventory** tab lists
  everything an analysis read, two ways round: *Model → reports* lists tables
  and their members, and each object expands to the visuals it reaches,
  directly or through the measures built on it; *Reports → model* lists pages
  and visuals, and each visual expands to its fields and on through what they
  use. A filter and an "Unused only" switch narrow either view, and a detail
  panel shows what the selected object uses, what uses it, and where reports
  bind it. A **Lineage** tab draws one object's dependencies as a graph, what
  it uses on the left and what uses it on the right, out to the report visuals.
  Pick the object from the tree beside it, search for it, or choose "Show
  lineage" on an unused object. Click a node to focus it, and set the depth and
  direction.

## [0.12.2] - 2026-10-28

### Fixed

- **PBIR native measures are read as DAX, not skipped.** A `NativeMeasure` field
  (report-scoped DAX a visual writes inline, with `Language`, `Expression`,
  `DataType`, and `ProposedName`) was a `malformed_value` skip, so valid reports
  failed `scan --strict`, with or without `--compare-root`, and the model objects the
  expression used looked unused. It is now a binding wherever a field is accepted
  (projections, sorts, filters, formatting rules): every table, column, and measure
  its DAX names stays reachable, and each name the model lacks is its own
  `broken_visual` finding. An expression ripbi cannot read (no expression, a language
  other than DAX, or text that is not whole DAX, such as unbalanced parentheses) is
  still a `malformed_value` skip, so `--strict` still fails on it. `ripbi report`
  lists these fields with kind `native_measure`.
- **The desktop app's left pane keeps its width during a tenant fetch.** The fetch
  status beside the spinner did not wrap, so a long status (such as the sign-in
  line with its tenant id) stretched the pane wide for the rest of the session. It
  now wraps inside the pane.

## [0.12.1] - 2026-10-28

### Fixed

- **A search folder no longer attaches every Fabric app to every model.** 0.12.0
  included each app found under a `--report` search folder in every scan, so a
  multi-model folder checked one app's queries against unrelated models and
  `--broken` reported fields that exist in the app's real model. A discovered app is
  now included only when it pairs with the scanned model: by a new `ripbi.toml`
  `[apps]` entry (`"apps/sales" = "Sales.SemanticModel"`), by a `fabric.yaml`
  `itemId` equal to a fetched model's service ID, or by a `semanticModels` key equal
  to the model's name (ignoring case and punctuation). Every profile is read;
  placeholder IDs are ignored. An app naming only other models is listed as ignored
  and never fails `--strict`; an app naming no models is an `unresolved_app_binding`
  notice, which does. An app passed directly with `--report` still pairs with the
  named model as before.

## [0.12.0] - 2026-10-27

### Added

- **Excel workbooks count as report consumers** (#172). Pass a workbook connected to
  the model (Analyze in Excel, or any MSOLAP connection) with `--report book.xlsx`, or
  list it in `ripbi.toml`'s `reports`, and the fields its PivotTables, slicers,
  timelines, CUBE formulas and DAX query tables use stay alive. Each one says where it
  is used, e.g. `field well 'Rows' — visual 'Sales Model' on page 'Sheet2' in report
  'book.xlsx'`, and a pivot field the model no longer has is a broken binding. Only
  fields placed in a pivot count, not every field the pivot could offer. A CUBE
  argument ripbi cannot evaluate (a cell reference, a computed string) and a
  connection that does not query an OLAP model are `not_analyzed` skip notices, never
  guesses. The scan names the workbooks it read on stderr, and the
  check-before-removing hint then asks about *other* Excel workbooks. Pass the model
  with `--model` (a workbook names its model by a service ID); search folders never
  pick up workbooks; binary `.xls`/`.xlsb` workbooks are refused with exit code 2.
- **Fabric apps count as report consumers.** Pass a Fabric app folder (one holding
  `fabric.yaml`) with `--report`, and the model objects its TypeScript names stay
  alive: DAX written in a string (`'Sales'[Amount]`, `[Total Sales]`), and table,
  column and measure names the app builds its queries from at run time. Each one
  shows where it was written, e.g. `code at src/config.ts:14`. A `--report` search
  folder also picks up the apps inside it, and names them on stderr. Tests, comments,
  `node_modules`, and `.agents/` skill kits are not read. The app needs `--model` (or
  a model PATH), because `fabric.yaml` names its model by a service ID that ripbi
  cannot match against local files.
- **`--broken` checks Fabric app queries.** When a model change breaks a query an
  app writes, the missing column or measure (or one that now resolves onto a broken
  measure) is reported at the line that writes it, e.g. `'Sales'[Region]` ← field
  not found in the model — `code at src/queries.ts:9`. A string counts as a query
  only when at least one of its references still resolves, so labels and CSS
  selectors like `[data-id]` are never flagged. Column names the app's queries
  introduce, such as `"Total"` read back as `[Total]`, resolve across the whole app.

### Changed

- **The desktop app is rebuilt in pure Rust, for Windows, macOS and Linux.** The
  Tauri app and its Windows installer are gone. Releases now attach an experimental
  egui app as `ripbi-desktop-<version>-<target>` archives: `ripbi-desktop.exe` for
  Windows x64, `ripbi.app` for macOS on Apple silicon, and `ripbi-desktop` for Linux
  x64. It analyzes local files or fetches a model and its reports from a tenant, like
  `ripbi fetch --scan`. The builds are unsigned. Like `ripbi update`, the app checks
  for newer releases, downloads and verifies one in the background, and offers
  "Restart to update"; `RIPBI_NO_UPDATE_CHECK` turns the check off.
- **Dependency updates** (#210): rusqlite 0.41 (bundled SQLite used to read `.abf`
  model metadata) and jsonschema 0.60, plus their transitive updates. No behavior
  change.

### Fixed

- **`--report` accepts a thin report's `.pbip`.** A report-only project that
  connects to its model live (`byConnection`) and has no model folder beside it
  failed with "no semantic model for project". It now counts as the report, like
  its `.Report` folder.
- **`RETURN [Column]` and `ORDER BY [Column]` no longer read the keyword as a
  table.** The DAX lexer took `RETURN` or `BY` before a bracketed name for an
  unquoted table qualifier. That made a calculated column ending in
  `RETURN [Column]` a false broken artifact. A keyword now never qualifies a name.
- **`scan --emit tx-rm` survives any shell's pipe.** Non-ASCII characters in the JSON
  lines are now `\uXXXX` escapes, so the output is pure ASCII. Windows PowerShell
  re-encodes text piped between native commands and mangled names like `Salg æøå` on
  the way to `tx rm --from -`; ASCII passes through unchanged and `tx` decodes the
  escapes back to the same name.

## [0.11.1] - 2026-10-21

### Fixed

- **Power Query parameters used inside a record are no longer reported as unused.** A
  name passed as a record value, such as `Source{[Schema = SchemaParam, Item = "t"]}` or
  `Headers = [Key = TokenParam]`, was skipped, so the expression it names was flagged as
  unused even though removing it breaks refresh.

## [0.11.0] - 2026-10-20

### Added

- **`ripbi fetch` downloads a model and every report built on it.** Point it at a
  semantic model (a portal link, `--workspace`/`--model`, or type-to-filter pickers) and it
  finds every downstream report across workspaces, skips org-app copies, and prints
  which reports you can read before downloading anything — a scan that sees only some
  of a model's reports flags whatever only the missing ones use as unused. An incomplete
  set asks first on a terminal and refuses (exit `2`) in CI unless
  `--allow-incomplete`. The model (TMDL) and the reports (PBIR) land in a folder with
  a `ripbi.toml`, so `ripbi scan` runs there with no flags (`--scan` does it for
  you), and `.ripbi/source.json` records where everything came from and what is
  missing. Signs in with the Azure CLI, an environment token, or a service principal;
  `--dry-run` forecasts only, `--verify` cross-checks the beta relations API.
- **`scan` warns about an incomplete fetch.** Scanning a fetched folder whose
  `source.json` lists reports that could not be downloaded emits an
  `incomplete_report_set` skip notice naming them, so `--strict` fails on it.

### Changed

- **Pickers filter as you type.** On a terminal, the project picker (`scan`, `report`,
  and `deps` in a folder with several projects) and the `fetch` workspace and model
  pickers are one shared list: type to filter, arrows to move, Enter to choose, Esc to
  cancel. Piped input still gets the numbered list.

### Fixed

- **Legacy `.Report` folders are read.** A report folder with no `definition/` (saved
  without the PBIR preview, or downloaded by `fetch` from a report the service stores
  in the older format) keeps its layout in a root `report.json`. It was parsed as a
  PBIR file: `unknown_property` notices for `config`, `sections` and `theme`, and none
  of its visuals counted, so fields only that report used were flagged unused.
- **Legacy layouts know every built-in visual.** The matrix (`pivotTable`), shapes,
  KPIs, 100% stacked charts, buttons, navigators and the newer slicers and cards no
  longer raise `unknown_object` notices; their fields were already counted.

## [0.10.1] - 2026-10-20

### Fixed

- **`scan --compare-root` no longer reports a model's existing findings as new when the
  other checkout had no connected reports.** Connecting a model's first report used to
  compare against a skipped baseline as if it were clean, so every existing unused
  object failed the gate. The comparison now records the baseline as `skipped`: unused
  objects that already existed there are *unverified* (counted under the summary line,
  `unverified:` records in `--plain`, `compare.unverified` in `--json`) and never gate,
  while objects the change adds are still new. `--json` reports every baseline's
  coverage as `compare.baseline` (`scanned`, `skipped`, or `unavailable`); the Markdown
  summary and SARIF note an incomplete baseline too.
- **Measures used only in a visual container's conditional formatting are no longer
  reported unused.** A PBIR background, border, or title rule driven by a measure
  (`visualContainerObjects`) now binds that measure, like a rule in the visual's own
  formatting.
- **A clean `scan --summary` no longer prints two blank lines above the verdict.** The
  blank line under the notes already separates them, so the summary adds its own only
  when it has counts to separate from the verdict.

## [0.10.0] - 2026-10-18

### Changed

- **`scan` output puts the verdict last and ranks its notes.** The scan now opens with
  the model's name and report count, lists its notes as indented `!` lines (they change
  how to read the result: stale or partial stats, a by-name pairing) or dim `·` lines
  (background), and closes with the verdict as the last line of the output:
  `✓ No unused objects` or `✗ 56 unused objects`, then `74 of 130 reachable from 51
  roots`. Full paths, and the stats note when coverage is complete, appear only with
  `--verbose`. The note that external consumers are invisible now appears only when there
  are findings, as a hint under the verdict to check thin reports, Excel and XMLA
  clients before removing anything. Skip notices print above the report instead of
  after it. `--json`, `--plain`, SARIF and the Markdown summary are unchanged.
- **`report` and `deps` share the layout.** Both open with the same model-name header
  and tiered notes, and end with a closing line: `report` with `✓ All bindings
  resolve` or `✗ 2 unresolved bindings` and what it read, `deps` with what the
  selection uses and what uses it. `deps` drops the every-run caveat that external
  consumers are invisible; the hint now appears only under a view with an Impact
  section. The stage ticker no longer prints a `✓ scanned … in 1.4s` line; the wall
  time sits at the end of each command's closing line.
- **`stub-report` and `update` share the layout too.** `stub-report` opens with the
  model's name, lists its notes as `!`/`·` lines, and ends with `✓ Created X.pbip` and
  the next step under it (`✓ Saved …/.pbi/cache.abf` under `--wait`); the `.pbip` path
  is still alone on stdout. `update` ends with `✓ Updated ripbi 0.9.1 → v0.9.2` or
  `✓ ripbi 0.9.1 is up to date`, and the daily new-version notice is a dim `·` line.

### Added

- **`[scan].external_consumers = "none"`** in `ripbi.toml` says nothing outside the
  scanned reports reads the model, and drops the check-before-removing hint.

## [0.9.1] - 2026-10-16

### Fixed

- **Bridge tables are no longer reported unused.** A table that nothing references but
  that sits on the filter path between two live tables, such as `Bridge` in a snowflake
  `Sales → Bridge → User`, used to be reported unused, and deleting it broke the filter
  from `User` to `Sales`. Such a table now stays live along with its partitions and
  relationships, though its unreferenced columns are still reported. Filter direction
  counts: an unused dimension shared by two live fact tables is still a finding unless a
  relationship filters both ways. Every ingest format now reads cross-filter direction and
  cardinality.

## [0.9.0] - 2026-10-15

### Added

- **`scan --emit tx-rm`**: the findings as JSON Lines for tomix's batch removal, so
  `ripbi scan --emit tx-rm | tx rm --from - ./Model.SemanticModel --save` removes every
  unused model object, dead auto date/time tables included, as one change. Each line names
  its object by `type`, `table`, and `name`, with ripbi's id beside it; report measures and
  bookmarks are comment lines. Needs a `tx` with `rm --from`.
- **Workspace-monitoring query logs** (`--queries-from PATH` on `scan` and `deps`, or
  `queries_from` in `ripbi.toml`): an export of Fabric workspace monitoring's
  `SemanticModelLogs` (or Log Analytics' `PowerBIDatasetsWorkspace`) `QueryEnd` events
  — CSV, JSON rows, a Kusto REST or Log Analytics query API response, plain,
  gzipped, or zipped — makes every object a logged DAX or MDX
  query names a reachability root, so what Excel pivots, thin reports, and XMLA
  clients read stops being reported unused. `ripbi deps --impact` shows those objects
  in a `Queried` section (how often, how many users, last seen, clients, reports) and
  in `queried` plain records and a JSON `queried` array; `scan --json` counts them in
  `summary.queried`. User names never reach the output. A workspace-wide export is
  narrowed to the scanned model by `ItemName`/`ItemId` (`--queries-item` or
  `queries_item` when the service name differs), so another model's queries never
  keep this one's objects alive; a log that does not identify the model is a
  `stale_state` skip notice, so `--strict` fails on it. A queried table keeps its
  columns alive (a table expression returns every one), not its measures.

### Changed

- **The user guide is reorganized by task.** The scan chapter, one long page, is
  split into topic pages under `scan/`, and the book gains Guides (including a
  new *Cleaning up a model* walkthrough), Concepts, and a single `ripbi.toml`
  reference page. Old `output.html#…` links redirect to their new pages. SARIF
  rules' `helpUri` now points at `scan/ci-formats.html#sarif`, and `scan --help`
  names the new doc paths.
- Broken visual bindings name the visual and page as Power BI Desktop shows them:
  the visual's type and literal title and the page's tab name, with the generated
  IDs in parentheses — `lineChart visual 'Sick leave %' (id '6caf…') on page
  'Absence' (id 'b725…')` instead of only the IDs. Human, Markdown and SARIF
  output use the new phrase; `scan --json` adds it as `broken[].location` and
  keeps `provenance` unchanged, so baselines still match.
- Builds against `zip` 9. An archive member whose name cannot be read now fails
  with an error instead of being skipped silently.

## [0.8.1] - 2026-09-29

### Added

- `scan --compare-root` points new unused objects at the `ripbi_keep` annotation
  (issue #151): a `hint:` on stderr (every mode but `--json`) and a quoted line in
  the `--markdown-file` summary say to remove them, or to mark one that something
  outside these reports reads with `annotation ripbi_keep = <reason>`.

### Changed

- The GitHub Action uploads SARIF with `github/codeql-action/upload-sarif@v4`;
  `@v3` is deprecated in December 2026 and runs on the deprecated Node.js 20.

## [0.8.0] - 2026-09-29

### Added

- **GitHub Action** (issue #143): `uses: bgarcevic/ripbi-action@v1` installs a
  checksum-verified ripbi, checks out the pull request's base branch beside the
  repository (fetching it itself, so the default shallow checkout works), and runs one
  `rib scan --compare-root`. It writes the job summary, uploads SARIF to code
  scanning, optionally keeps one pull request comment up to date (`comment: true`),
  and fails on new findings (`fail-on: new | any | never`). Outputs: `new-findings`,
  `fixed-findings`, `sarif-file`. Developed in `ci/github-action/`, tested end to end
  on Linux and Windows, and mirrored to its Marketplace repository on each release.
- **Azure Pipelines template** (issue #143): `templates/ripbi-scan.yml` does the same
  in Azure DevOps. On a pull request build it compares against the target branch,
  logs each new finding as a warning or error on the run, uploads the Markdown
  summary to the run's Extensions tab, publishes the SARIF log as the
  `CodeAnalysisLogs` artifact, and fails on new findings (`failOn`). Tested under an
  emulator of the agent (`scripts/run_ado_template.py`) in the same end-to-end
  workflow.
- **CI in five minutes** (issue #143): a user guide chapter with the one file to
  paste for GitHub Actions or Azure Pipelines, and what to do when the check fails.

- **`scan --sarif-file`, `--json-file`, and `--markdown-file`** (issue #143): write
  the SARIF log, the JSON output, or a Markdown summary to a file, whatever stdout
  shows, so a CI job gets annotations, counts, a job summary, and a readable log from
  one scan instead of rerunning it per format. The files are byte-identical to
  `--sarif` and `--json`; `-q` still writes them. The Markdown summary (new) carries
  the counts, the findings (capped at 50 rows), the `Fixed since` list under
  `--compare-root`, and the worst tables, sized for `$GITHUB_STEP_SUMMARY`, an Azure
  DevOps build summary, or a pull request comment.
- **`scan --compare-label <NAME>`** (issue #143): what the output calls the
  `--compare-root` checkout, so a CI summary reads `2 already in main` rather than
  `2 already in ../ripbi-base`. `--json`'s `compare.root` keeps the folder.
- **`summary.findings` in `--json`** (issue #143): every reported finding in one
  number (unused objects, auto date/time tables that are not in use, broken bindings,
  and broken artifacts), the unsuppressed SARIF result count. Under `--compare-root`,
  the new findings.

- **`ripbi_keep` model annotation** (issue #151): mark an object that is unused
  on purpose — a measure only an Excel pivot reads, a column kept for an
  upcoming report — in the model itself, with the reason as the value
  (`annotation ripbi_keep = Used by the Finance Excel pivot`). A kept object is
  a reachability root, like a report binding: it and everything it references
  stay live, so neither it nor its inputs is a finding and none gates, with or
  without `--compare-root`. Tables (with their members), columns, measures,
  hierarchies, calculation items, relationships, shared expressions, and
  functions can carry it, and TMDL, `model.bim`, PBIX, PBIT, and `.abf` models
  all read it. `--json` counts kept objects in `summary.kept`; `ripbi deps
  --impact` shows the reason in a `Kept` section (`kept` records in `--plain`,
  a `kept` array in `--json`). Unlike a `[scan].ignore` pattern, the reason
  sits beside the object and survives renames.

## [0.7.0] - 2026-09-28

### Added

- **`scan --compare-root <DIR>`** (issue #141): reruns the same scan in another
  checkout (the pull request's base branch, a previous release) and reports, and
  exits `1` on, only the findings that did not exist there. A CI gate on an existing
  model can start green and fail only on what a change introduces, with no file to
  maintain: accepting a finding means merging it. Both sides compare every connected
  report, so a report change that orphans a measure counts too. Findings match by
  kind and display id, case-insensitively, never by path; findings gone since are
  listed as fixed (a `Fixed since` section, `fixed:` records in `--plain`, a
  `compare` object in `--json`). ripbi only compares folders; the pipeline provides
  the other checkout (`git worktree add ../base origin/main`). Without the flag,
  output is unchanged. When the scan's ingest dropped an object it could not
  parse, the fixed list carries a caveat (`compare.fixed_uncertain` in `--json`).

- **`CLICOLOR_FORCE`**: set to anything but `0`, it turns color on when output
  is not a terminal, e.g. for CI logs that render ANSI. `NO_COLOR`, `TERM=dumb`,
  and `--no-color` still win.
- **Terminal recordings** of `scan`, `--compare-root`, and `deps` in the README
  and the user guide, generated from real runs by `scripts/record_demos.py`.

### Fixed

- **A TMDL line indented with spaces no longer swallows the rest of its table.**
  A hand-edited `    measure X = 1` read as tab depth 0, so it became a new root
  and every following member of the table was dropped with it. An object line is
  now placed under its nearest possible parent (a member under the open table),
  and any other space-indented line is skipped alone. Both cases record a skip
  notice naming the line.

## [0.6.1] - 2026-09-28

### Added

- **Storage sizes for PBIP and TMDL models** (issue #129): a PBIP saved with its
  data gets per-finding sizes and the `Unused storage:` total from
  `<Model>.SemanticModel/.pbi/cache.abf`, with no flag. `--stats-from <PATH>` (or
  `[scan].stats_from` in `ripbi.toml`) attaches them from an `.abf` backup or a PBIX
  saved with its data, for CI; `--stats-from none` turns auto-detection off. Sizes
  attach by exact object identity, a note on stderr reports how many tables and
  columns matched and warns when the source is older than the model, and `--json`
  names the source in `summary.stats_source`. The model and findings still come
  from TMDL. Without a storage source, output is unchanged.
- **`.vpax` as a stats source** (issue #108): `--stats-from` also takes a
  VertiPaq Analyzer export from DAX Studio, Tabular Editor, or semantic-link-labs.
  Its sizes are the engine's in-memory figures, shown with `size_basis: "engine"`
  in `--json`. A source with no rows in any Power Query table gets a note asking
  whether the model was refreshed before export.

- **`ripbi stub-report`** (issue #130): writes a minimal report (one empty page,
  no visuals) and `.pbip` for a model-only `.SemanticModel` into a temp folder (or
  `--out`) and opens it in Power BI Desktop, so you can refresh and save — producing
  the `.pbi/cache.abf` that `scan` reads storage sizes from. `--wait` waits for that
  save and prints the scan command; `--no-open` only prints the path. It never
  overwrites a real report. `scan` notes stub reports
  and treats a model whose only reports are stubs as having no reports.

## [0.6.0] - 2026-09-25

### Added

- **TMSL `model.bim`, PBIT templates, and PBIX report layouts** (issue #9):
  `model.bim` files and a PBIT's `DataModelSchema` normalize into the same model
  as TMDL, with empty M expressions recovered from `DataMashup`. PBIX and PBIT
  reports are read from either PBIR members or the legacy `Report/Layout`
  (pages, visuals, filters, bookmarks, sorts, and hierarchy bindings, including
  `From`-aliased ones). UTF-8 and UTF-16 JSON are both accepted.
- **Embedded PBIX models and `.abf` backups** (issue #10): a PBIX's compressed
  `DataModel` is decoded (single-threaded, multithreaded, and uncompressed ABF
  framings) and its `metadata.sqlitedb` catalog is normalized into the same model
  as TMDL/TMSL, so `scan`, `report`, and `deps` work on a PBIX alone. Standalone
  `.abf` backups are accepted as model-only inputs. Only metadata is read. A thin
  PBIX report pairs with a sibling `.SemanticModel`, `model.bim`, `.abf`, or
  model-bearing PBIT/PBIX.
- **Storage size of unused objects** (issue #122): scanning a PBIX or `.abf`
  model shows each unused table, column, and relationship's size on disk, read
  from the storage catalog and the backup's file sizes (metadata only), with an
  `Unused storage: ≈ 165.6 KB of 318.5 KB on disk` total. `--json` adds `bytes`,
  `size_basis`, `rows`, and `cardinality` per entry and `unused_bytes`/`model_bytes`
  to the summary; `--plain` adds a bytes field. `--sort size` orders findings by
  payoff. Other inputs have no storage catalog and their output is unchanged.
- **`ripbi-xpress9` crate**: a safe wrapper over Microsoft's MIT-licensed XPress9
  C decoder, compiled statically; the only crate allowed `unsafe` (FFI).

### Fixed

- **Roles in PBIP/TMDL models no longer raise drift notices**: Desktop lists
  each role as `ref role …` in `model.tmdl`, which the TMDL reader reported as
  an unknown object (and `--strict` turned into exit 2). `ref role` and
  `ref perspective` are now accepted like the other ordering directives.
- **Calculated-table columns in PBIP/TMDL models**: TMDL has no
  `calculatedTableColumn` marker, so the columns of a calculated table read as
  data columns and a PBIP scan reported them unused on their own. They now ride
  along with their table, as they already did for PBIT/PBIX/`model.bim` inputs;
  a live calculated table (a `CALENDAR` date table, a `{1}` measure-home table)
  no longer surfaces its columns as unused findings.
- **Fenced TMDL expressions read verbatim**: a ```` key = ``` ```` block now yields
  the lines between the fences with the shared tab indent removed, matching what
  TMSL and the PBIX catalog store. The fences themselves no longer leak into
  measure, column, and partition expressions.

## [0.5.0] - 2026-09-25

### Added

- **Broken DAX artifacts in `scan`** (issue #84): model objects and report measures
  with unresolved references appear in human, plain, and JSON output. They are
  advisory by default; `--broken` selects them for the exit-code gate alongside
  broken visual bindings.
- **Stale bookmarks as unused findings**: bookmarks whose saved state has no
  live page or report-level filter binding appear under the new `bookmark`
  object type. `--type bookmark` selects them, and saved fields retain dead-chain
  provenance without keeping model objects alive.
- **Opaque native-query notices**: partitions using `Value.NativeQuery` or
  `Odbc.Query` report that embedded SQL cannot be analyzed. `--strict` treats
  these notices as errors.

### Changed

- **Scan reliability and documentation**: configuration rejects unknown keys,
  report and model discovery handles more ambiguous inputs, and the scan guide
  explains the output and cleanup limits with examples.

### Removed

- **Legacy `scan` type flags** (issue #111): `--measures`, `--columns`,
  `--hierarchies`, `--tables`, `--partitions`, `--relationships`,
  `--calc-items`, `--expressions`, `--functions`, and `--report-measures`.
  Use `--type` with singular machine kinds instead, for example
  `--measures --columns` becomes `--type measure,column`.

## [0.4.1] - 2026-09-22

### Added

- **One pairing ladder for every input shape.** `scan`, `report`, and `deps`
  now resolve their target through a single shared entry point, and a new
  command inherits the whole ladder by calling it. `ripbi report` gains the
  `--model` and `--report` flags (and reads `ripbi.toml` `target`/`reports`,
  exactly like `scan` and `deps`) instead of the PATH-only input it had.
  `--model` accepts a `.pbip` file naming the project, and a `.pbip` passed to
  `--report` expands to its project's reports.
- **`ripbi report --allow-no-model`** — the explicit opt-in to inventory a
  report when no semantic model pairs with it (the shared-dataset case: a
  thin report whose dataset lives only in the workspace). Pages, visuals,
  filters, and written references are listed with no unresolved claims —
  there is nothing to resolve against — and `--used`/`--broken` are refused.
  The pairing-failure errors name the flag in their hint, and a mistyped path
  stays an error even under the flag.

### Changed

- **A thin report now pairs with its model.** A `.Report` item whose
  `definition.pbir` carries only a `byConnection` reference — no local model
  path — pairs by its `Initial Catalog` dataset name when exactly one sibling
  `.SemanticModel`'s folder stem or `.platform` display name matches
  (case-insensitively); two or zero candidates leave the pairing refused with
  a hint to pass `--model`/`--report` explicitly. The tier runs after the
  stem sibling, sole sibling, and written `byPath` pairings, in every command
  and every input shape — and it now also rescues a model-less `.pbip`
  project: one with only `X.Report` beside it pairs with the model that
  report's reference names.
- **`--report` alone derives the model.** With no PATH, no `--model`, and no
  config `target`, the model is derived from the named reports' pairing; every
  anchor must land on the same model, and the run covers exactly the named
  reports — nothing is pulled in by a walk.

## [0.4.0] - 2026-09-21

### Added

- **`ripbi scan --type <TYPE>`** — object-type selection in the same machine
  vocabulary as `deps --type` (`table`, `column`, `measure`, `hierarchy`,
  `partition`, `relationship`, `role`, `calculation_item`, `expression`,
  `function`, `report_measure`); repeatable and comma-separated
  (`--type measure,column`), unioning with the older per-type flags. The ten
  `--measures`-style booleans keep working for shipped scripts but are hidden
  from `--help` — prefer `--type` in new ones. `broken_visual` is deliberately
  outside the vocabulary: selecting breakage is what makes it gate the exit
  code, and that stays `--broken`'s job alone. Also aligns the help surface
  across commands: `scan` and `deps` both lead their options with the shared
  `--model`/`--report` inputs, `--allow-no-reports` is back to one line (the
  full contract lives in docs), and two new gates pin help length and input-flag
  order so the surface stays consistent.

- **`ripbi deps` — dependency and impact exploration (issue #20)** — a new
  subcommand that explores one object from both sides: `--dependencies` shows
  what it relies on, `--impact` shows what relies on it (model objects and
  report bindings with full site provenance), and the default view shows both
  as deterministic trees. `--depth N|all` bounds the traversal; `--table` and
  `--type` select whole groups of roots (traversal itself is never pruned);
  `--consumer`, `--in-report`, and `--on-page` filter the results after full
  traversal; `--graph` draws the slice as a layered topology diagram that
  degrades gracefully past 24 nodes. Object references resolve through a new
  shared lookup in `ripbi-core` (`'Table'[Name]`, `[Name]`, bare names, and
  full display forms) — ambiguity lists every candidate with its kind, typos
  offer the nearest match. The bare command prints a compact graph overview.
  Three output modes: the human trees, `--plain` typed tab-separated records
  for grep/awk, and `--json` (`schema_version: 1`, typed nodes/edges/
  bindings) — machine modes never truncate. Read-only and informational:
  exit `0` for any produced view (empty impact included), `2` only on errors.
  Model-only exploration is valid — unlike `scan` there is no
  zero-connected-report refusal. Core gains the multi-hop slice API
  (`dependencies_of`/`impact_of`), stable snake_case provenance keys, and
  `edge_count`.

- **`ripbi report` — print the ingested report as data (issue #33)** — a new
  subcommand that inventories what ripbi sees in a report: report → pages →
  visuals → fields, each visual with its `visualType`, every field it binds
  and through which site (field well role, sort, conditional formatting, alt
  text), its filters with their type and display name, per-page visual counts,
  bookmark and report-measure lines, and the phone layout's pages tagged
  `mobile`. Bindings that resolve to nothing in the model are attributed to
  their visual with scan's broken-binding vocabulary and counted per report.
  Three output modes: the human tree, `--plain` typed tab-separated records
  for grep/awk, and `--json` (`schema_version: 1`). Informational by design:
  exit `0` for any produced inventory, `2` only on error — `scan`'s
  exit-code contract is untouched. Filters now keep their `displayName` and
  `type` (PBIR) in the report AST, so the inventory can show
  `filter Filter5 (Categorical) — 'Product'[Category]`.

- **Exploratory views and glob filters for `ripbi report`** — four list
  views rendered as aligned tables: `--pages` (every page), `--visuals` (one
  roll-up row per visual: type, field and unresolved counts), `--fields`
  (one row per binding, at report, page, and visual level), and `--used`
  (every model object the report keeps alive — the complement of scan's
  unused findings). Every `--fields` column is searchable, and the filters
  narrow every output mode: `--page` (name or display name), `--visual`
  (name or type — `--visual donut*` finds the donut chart, since PBIR's
  folder hashes are a visual's only "name"), `--site`, `--kind`, and
  `--match` (case-insensitive globs, so `--match "'Sales'[*]"` finds every
  site of a table's fields), plus `--broken` (only the unresolved bindings).
  Repeats of one flag union, different flags intersect. `--kind` and
  `--match` also filter the `--used` table's kind and id columns. Counts
  recompute from what survives; broken bindings are now itemized at page
  and report level too; an empty result prints a stderr note instead of
  silence.

### Changed

- **A readable `ripbi report` tree** — pages and visuals now connect with
  box drawing (`├──`/`└──`, `│` carrying the stalk), visual hashes render
  dim under a bold `visualType`, and every reference prints as a property
  row aligned on a per-block label column. Page-level filters and unresolved
  bindings collect under connected `filters (n)`/`unresolved (n)` group
  nodes ahead of the page's visuals. Field rows keep a kind word only
  where it is the one disambiguation (`column`/`measure`); `conditional
  formatting` shortens to `formatting` in the tree. Targets and hashes stay
  verbatim — what a row shows is what `--match` and `--visual` match. The
  machine modes (`--fields`, `--plain`, `--json`) are unchanged.

- **Concise `--help`** — flag help is now one line each, so nothing wraps
  mid-sentence in the terminal: the ten scan type flags drop their repeated
  "combine with the other type flags" boilerplate (stated once in the examples
  block instead), and the long paragraphs behind `--model`, `--report`,
  `--verbose`, `--broken`, and friends moved to where they already lived — the
  output contract docs (`docs/output.md`, `docs/report.md`).

## [0.3.4] - 2026-09-18

### Added

- **`ripbi scan --allow-no-reports`** — skip a model with no connected reports
  instead of refusing with exit `2`: the run prints a `Skipped …: no connected
  reports (…)` notice on stderr and exits `0`, with no scan output. A pipeline can
  now point the scan at every model and let each run decide whether it has anything
  to scan against — report-less models are re-checked on every run, and any that
  gain reports are scanned automatically, so there is no exclusion list to keep
  honest.

### Changed

- **A lone `--broken` no longer prints `No unused objects.`** — under that flag the
  findings list is empty by construction (the flag scopes the run to breakage), so
  the human modes' placeholder speaks for the scope instead: `No broken reports.`
  when nothing flags, and no placeholder line when the Broken visual bindings
  section has rows. Every other selection keeps `No unused objects.`

## [0.3.3] - 2026-09-18

### Fixed

- **Linux release binaries run on Ubuntu 22.04** — both archives were linked
  against Ubuntu 24.04's glibc 2.39, so running them on older distributions
  died with `version 'GLIBC_2.39' not found`; the aarch64 archive introduced
  in 0.3.2 never ran on 22.04 ARM CI machines at all. Linux release builds
  now pin the Ubuntu 22.04 runners, restoring the glibc 2.35 baseline: the
  binaries run on Ubuntu 22.04 and every newer distribution, and no longer
  drift when `ubuntu-latest` moves on.

## [0.3.2] - 2026-09-18

### Added

- **Prebuilt binaries for Linux ARM64** — releases now carry an
  `aarch64-unknown-linux-gnu` archive, built natively on GitHub's
  `ubuntu-24.04-arm` runner (no cross-compilation, same packaging and
  sha256 checksums as the other targets). `install.sh` picks it for both
  `aarch64` and `arm64` `uname -m` output, and `ripbi update` self-replaces
  on the platform where it previously stopped with "no prebuilt ripbi binary
  for linux/aarch64" — ARM CI machines and Graviton boxes now install with
  the same one-liner as everyone else.

## [0.3.1] - 2026-09-17

### Fixed

- **No stale "update available" notice after a successful `ripbi update`** —
  the ambient daily notifier ran after `update` too, comparing the cached
  latest release against the *running* process's compile-time version, which a
  self-update cannot change: the command's last words were "Updated ripbi
  0.2.2 → 0.3.0" followed by "ripbi 0.3.0 is available (you have 0.2.2) — run
  'ripbi update'". The notice never follows `update` now (`--check` already
  prints both versions); it resumes with the next command, launched from the
  new binary.

## [0.3.0] - 2026-09-17

### Added

- **Calculated tables vouch for the names their expression makes visible** —
  a calculated table's columns exist only in its partition expression's
  output (a `DATATABLE`'s headers, an `ADDCOLUMNS`'s string-named columns,
  the columns of a wrapped `FILTER`/`VALUES` table), so a visual or measure
  reading one of them resolved to nothing and flagged as broken. A qualified
  miss on a calculated table now resolves when the name is lexically visible
  in that expression, and still flags when it is visible nowhere — so
  renaming a `DATATABLE` header out from under its bindings is real breakage
  again, the case a blanket "calculated ⇒ resolved" rule would have gone
  silent on. On a second production workspace the broken-visual findings
  fell from 24 to the 7 genuinely stale ones.
- **The artifact-breakage pass resolves query-time references** — three real
  models turned every rule into a false `broken` claim, so the pass now
  resolves them: a report measure referencing a sibling report measure (the
  graph's ordinary report-measure edge — the pass simply wasn't mirroring
  it), `@`-prefixed extension columns (the SQLBI `ADDCOLUMNS(…, "@Krav", …)`
  pattern read back as `[@Krav]`), and the column names query time
  introduces in the same expression — string-literal extension names
  (`SELECTCOLUMNS`/`GROUPBY`/`ROW`) and the table constructor's fixed
  `Value`/`Value1…N` defaults (new `dax::quoted_names` beside
  `dax::references`). Verification needs DAX scope analysis the lexer
  deliberately does not do, so each rule is under-claim; on a 26-report
  production workspace the broken-visual findings went from 30 to the one
  genuinely stale filter.
- **The pairing announce reads one line per fact in every mode; `--verbose`
  expands it** — the by-name pairing notes and the ignored-reports line of
  model-centric scans (and the report-name list in the scanning line) were
  the last uncollapsed walls on a workspace whose reports all bind
  `byConnection`: 26 thin reports printed 26 near-identical `Note:` lines
  before the actual findings. Issue #65's collapse — one line per
  `initial catalog`, count, up to three names, `… and N more` — is now every
  mode's shape, the ignored list is capped the same way, and a new
  `-v/--verbose` flag restores the full per-report audit trail (every name
  in the scanning line, one note per report, the complete ignored list).
  The pairing *facts* never disappear: a wrong pairing means wrong
  findings, so the counts and the weak-pairing warning always show.
- **Standard Fabric export properties parse without drift notices** —
  `database.tmdl`'s `id`, `compatibilityMode`, and `language`,
  `report.json`'s `publicCustomVisuals`, and `page.json`'s
  `pageBinding.referenceScope` join the known-key tables as ignored
  metadata: real exports carry them on every item and they name no model
  object. The trigger was `scan`'s clean-ingest bar for breakage findings
  (`#60`): on models whose only skips were these, every broken-visual
  finding was suppressed as if the parser had drifted past the objects the
  bindings name.
- **Broken visual bindings are findings; `--broken` gates them** (`#60`) —
  `scan` no longer stays silent when a report is broken. Every report
  binding's resolution is now classified as it becomes a root, and the misses
  surface as `broken_visual` findings naming the written field, the page,
  the visual, and the reason: `table_not_found`, `field_not_found`,
  `measure_not_found`, `hierarchy_not_found`, or `level_not_found` — the
  static form of the error state the service would render. A binding that
  resolves onto an artifact whose own DAX binds a reference to nothing
  inherits the breakage with the artifact named
  (`bound_artifact_broken`) while staying a root; the artifact's own
  bound-or-unbound finding kind remains issue #84's scope. The precision bar
  mirrors the unused findings' conservatism rule inverted — a false "broken"
  is itself a breakage claim, so KPI-suffixed variants (`… Goal`,
  `… Status`, `… Trend`, `… Value`) resolve when the base measure exists,
  field parameters and auto date/time hierarchies resolve through their
  machinery (#52, #47), variation-flavored hierarchies the machinery cannot
  resolve stay silent, stale qualifiers resolve to their model-global
  measures, `Written` references never flag, and — the clean-ingest gate —
  unknown-*object* skips from the model ingest suppress the findings entirely
  with the count explained on the summary line (`--strict` surfaces the
  skips behind it); property-level drift cannot hide a name — the object was
  parsed with it — so it never suppresses. Liveness is untouched: the
  qualifying-table fallback still roots what
  it always rooted, and the unused set is byte-identical. Breakage is
  advisory by default — reported in every output mode (a dedicated human
  section, `broken_visual:<reason>` records in `--plain`, a top-level
  `broken` array plus `summary.broken`/`broken_total` in `--json`) but never
  changing the exit code — and `--broken` joins the type-flag family to
  scope the run to breakage and gate on it, so an unused-only gate never
  fails on a broken visual and vice versa (#84's constraint). The
  broken-visual PBIP fixture (a healthy card, a card on a dropped column, a
  card on a broken measure, a KPI-style card that must resolve) pins the
  contract end to end.
- **Field-parameter role bindings parse and bind; fixture locks for field
  parameters and auto date/time** (`#52`) — a visual's `query.queryFieldParametersByRole`
  — the role-keyed map some exports hang off the query instead of the per-role
  `fieldParameters` arrays — is now a known shape: each role's entries' `expr`
  fields join that role's well as inactive projections, which bind like any
  other field, so a parameter table bound only through that key keeps its
  columns (and, via sort-by/group-by, the hidden auxiliary columns) alive
  instead of surfacing as drift plus false positives. Two PBIP fixtures lock
  the no-false-positive guarantees: a field-parameters project whose toggle
  tables are bound through both mechanisms (with the parameter expression's
  source columns kept alive by the calculated partition's `NAMEOF()` calls),
  and an auto date/time project where a date-hierarchy visual over a varied
  date column keeps the `LocalDateTable_*` machinery at an `in_use` verdict
  with none of the generated columns flagged — while a plain date-column
  binding shows the machinery reporting through its `dead` verdict instead.
  Validation showed the per-role `fieldParameters` path already bound (the
  fixtures lock it); only `queryFieldParametersByRole` was missed.
- **Dynamic M parameter bindings keep the bound column live** (`#50`) — a model's
  dynamic M query parameters now record which column they are bound from: the
  parameter expression's `parameterValuesColumn` property (the authoritative half of
  the binding; the column side is an anonymous `ParameterMetadata` marker). A consumed
  parameter keeps its bound column alive with the `dynamic M parameter binding`
  provenance, so a slicer-fed parameter's column no longer surfaces as unused just
  because no DAX or report field names it. The chain is report → consuming partition →
  parameter (Power Query references) → bound column; an unconsumed parameter stays
  dead and takes its bound column with it, and a binding naming a column the model no
  longer has keeps nothing alive. Field parameters (`"kind": 2`) and what-if
  parameters (`"version": 0`) remain unmodeled — their columns were never at risk.
  DirectQuery-column `sourceProviderType` and the model's `valueFilterBehavior` are
  now recognized as Tier-1 metadata instead of drift notices.
- **Incremental refresh change-detection expressions confer liveness** (`#53`) — a
  table's `refreshPolicy` was the one partition child the TMDL parser did not read,
  yet its expressions run at refresh time: `pollingExpression` (change detection) and
  `sourceExpression` (the `RangeStart`/`RangeEnd`-filtered source) name model objects —
  a measure-based "detect data changes" pick, the shared query a custom polling
  expression reads, the `RangeStart`/`RangeEnd` parameters named only there in the
  Desktop Full-DataView shape — and deleting any of them breaks refresh, the one
  direction the conservatism policy refuses to get wrong. The policy is now parsed and
  its two expression properties enumerated like any other expression:
  `pollingExpression` through both the DAX pipeline (provenance `change detection
  expression`) and the existing M bindings, `sourceExpression` through the M bindings
  alone. The policy's scalar vocabulary (periods, granularities) names no model object
  and stays silent; an unrecognized key inside the policy is an ordinary
  `UnknownProperty` notice.
- **Phone-layout bindings keep fields live** (`#49`) — a report's phone layout
  (`Report/definition.mobile/`) is now ingested beside the desktop tree: its pages
  parse with the same walker, their visuals bind the same model, and the bindings
  become reachability roots — so a field referenced only there, still rendered for
  phone users, no longer surfaces as an unused finding. Only the page/visual tree is
  read (no report anchor, report measures, or bookmarks); a missing or anchor-less
  layout is the common case and is silent. The bindings' provenance reads
  `mobile layout …` so an audit of a survivor names the surface that kept it alive,
  and the summary's root count includes them.

### Fixed

- **Injected streams decide the output palette** — `scan::run_in` probed the
  process's real stdout/stderr for terminal detection instead of the
  `Streams` it was given, so a test harness whose real stdout was a terminal
  got ANSI escapes inside otherwise plain output (and any embedder could hit
  the same). `Streams` now carries `stdout_is_tty` beside `stderr_is_tty`,
  both palettes derive from the injected streams, and the binary passes the
  real terminals' state. Test runs are deterministic regardless of the
  terminal `cargo test` runs in.

### Changed

- **A plain `--report` folder pairs with a PATH that names a semantic model** (`#67`) —
  `ripbi scan models/X.SemanticModel --report references/` now walks the folder as a
  search root, with the same pairing tiers, notes, exclusions, and `--strict` behavior
  as `--model` mode, instead of rejecting it with the mode-switch hint. The `ripbi.toml`
  `target` counts as the same explicit model. Other targets keep the error: a `.pbip`,
  project folder, `.Report`, or a discovered project still accepts report items only,
  and anchor-less `.Report` folders stay malformed.
- **The auto date/time section is the machinery's only surface** (`#47`) — the
  engine-generated tables' unused members (the GUID-named columns, hierarchies, and
  partitions under `LocalDateTable_*`/`DateTableTemplate_*`) no longer appear as
  generic findings indistinguishable from genuine orphans. The section's one verdict
  per table — with the date column it serves and the dead chain — is the deliberate,
  actionable report, because the members are not separately actionable: removing the
  table removes them, and disabling auto date/time on the named column is the fix.
  The summary line accounts for the covered members (`(41 unused auto date/time
  members covered by their tables' verdicts)` on the Artificial Intelligence sample),
  and `--json` counts them in `summary.auto_date_time.member_findings`.
- **The `--summary` auto date/time line aggregates the machinery** (`#47`) — it now
  reads `Auto date/time: 6 hidden tables over 5 date columns (1 in use, 5 dead)`,
  counting the distinct date columns the local tables serve; the shared
  `DateTableTemplate_*` serves none, so the columns can be fewer than the tables, and
  a model whose machinery pairs with no column drops the clause. `--json` gains
  `summary.auto_date_time.hidden_tables` and `summary.auto_date_time.date_columns`
  alongside the verdict counts.
- **A documented opt-out for legacy auto date/time models** (`#47`) — `docs/output.md`
  now gives the `[scan].ignore` recipe (`ignore = ["LocalDateTable_*",
  "DateTableTemplate_*"]`) that silences the whole section, with the exit-code
  treatment (suppressed tables count as handled) and the trade-off: the recipe also
  hides the `in use` tables' replace-with-a-real-date-table advice.

## [0.2.2] - 2026-09-13

### Fixed

- **`ripbi update` no longer fails with access denied on Windows** — the install
  scripts create the `rib` alias as a hard link to `ripbi`, so once the running
  binary had been replaced, the alias was still a link to the mapped old image and
  the plain rename into `rib.exe` failed with `os error 5`, leaving `ripbi` updated
  while `rib` stayed behind (and the next check reported "up to date"). Locked
  targets now get the same move-aside-to-`<name>.old` treatment as the running
  binary, the running binary is replaced last so a failure cannot leave a
  half-installed pair, and stale `.old` backups are swept on the next update.

## [0.2.1] - 2026-09-13

### Changed

- **By-name pairing notes collapse in count-oriented modes** (`#65`) — in `--summary`,
  `--plain`, and `--json`, the `Note:` lines for reports matched only by a `byConnection`
  `initial catalog` now print once per catalog with the count and up to three names
  (`… and N more`), instead of one line per report. The default human mode keeps the
  per-report list, and `-q` still suppresses everything. The notes stay informational:
  never `--strict`-fatal and never in the JSON `skips` array.

### Fixed

- **`--model` search walks surface malformed `.Report` folders** (`#66`) — a `*.Report`
  folder found under a search folder without a `report.json` / `definition/report.json`
  anchor was pruned silently, so its bindings could not keep objects alive and they
  surfaced as false "unused" findings. The walk now records it as a
  `malformed_report_item` skip notice, which stderr, `--json`, and `--strict` all see —
  matching the explicit `--report` error path.
- **Power Query labels escape apostrophes in names** (`#63`) — `named_in_power_query`
  labels hand-wrapped names in single quotes without doubling internal ones, so a
  table `O'Brien` rendered as `'O'Brien' partition` instead of the DAX-escaped
  `'O''Brien' partition` that ObjectId's own `Display` produces. Partition and
  shared-expression labels now go through `NameKey::quoted()`, the same escaping as
  every finding id.

## [0.2.0] - 2026-09-11

### Added

- **Model-centric scans** (`#32`) — `ripbi scan --model <path>` analyzes one named
  semantic model against every PBIR report bound to it. Plain `--report` folders become
  search folders walked recursively for report items; pairing is by `definition.pbir`
  `byPath`, then the PBIP stem convention, then `byConnection` `initial catalog` (name
  only, since service `semanticmodelid`s and local `logicalId`s are disjoint GUID
  namespaces). By-name matches are flagged with a `Note:` line; reports bound to other
  models are listed (`Ignored … bound to other models`) and never fail `--strict`, while
  dangling or malformed references join the skip notices that `--strict` and `--json`
  already carry. Zero connected reports refuse with per-category diagnostics instead of
  scanning model-only.
- **Worst-tables breakdown in `--summary`** (`#38`) — the summary mode now ends the
  per-type counts with a `Worst tables:` block: the (at most 10) tables carrying the
  most surviving findings, count descending then table name (case-insensitively, the
  model's identity order), cut from the same post-`[scan].ignore` findings as the
  counts. A dead relationship counts under its "from" table; report measures, shared
  expressions, and functions belong to no table and stay out of the block, and a
  footer announces how many further tables have findings. `--json` gains a `table`
  field on every finding — the quoted model table, `null` when it has none — so a
  consumer can group the same way without parsing ids.
- **Per-type scan filters** (`#31`) — `ripbi scan --measures`, `--columns`,
  `--tables`, `--hierarchies`, `--partitions`, `--relationships`, `--calc-items`,
  `--expressions`, `--functions`, and `--report-measures` report only unused objects
  of the passed types, in every output mode and in the exit code; the auto date/time
  section prints only when `--tables` is among them. `--json` gains
  `summary.unused_total`, the model-wide unused count, so consumers can tell a
  filtered-away finding from an absent one.
- **`--power-query` flag** (`#57`) — the "⭘ Power Query also names it" annotation on
  unused Data columns is now hidden by default and shown on request. `--json` always
  carries the underlying `named_in_power_query` field.
- **Power Query (M) reference extraction** (`#39`) — table partitions and shared
  expressions are tokenized by a hand-written lexer (mirroring the DAX lexer) and
  their references bind against the model. A table or shared expression named in M
  (a merge source, a referenced parameter query) stays live, because deleting it
  breaks refresh; a column named in M is the column's supply chain, not a consumer,
  so it rides along on the finding as `named_in_power_query` instead of an edge.
  `named_by_m` attaches to Data columns only — an M step names a column it produces —
  so auto date/time columns matching Desktop's date-template query no longer carry
  the supply-chain note. Inactive relationships are now live only through a
  `USERELATIONSHIP` call site; an unactivated inactive relationship is a finding
  itself, with its key columns.
- **Auto date/time identity and in-scan verdict** (`#16`) — tables now carry the
  engine identity flags (`is_private`, `is_local_date_table`, `is_template_date_table`)
  from TOM `isPrivate`, the `__PBI_*DateTable` annotations, and the
  `LocalDateTable_`/`DateTableTemplate_` name prefixes. `scan` renders the three-state
  verdict (in use / unused by reports / dead) in its own section; unused-by-reports
  and dead gate the exit code, while in use stays informational. Date variations are
  modeled on `Column`, so a report's date-hierarchy binding written over a varied
  column resolves through the model onto the related `LocalDateTable_*` and used
  machinery is no longer false-flagged.
- **Short `rib` alias** (`#56`) — `rib` is the same tool as `ripbi` under a shorter
  name: both binaries share one entry point, clap derives the displayed name from
  `argv[0]`, the installers hard-link the alias next to the binary, and the release
  archives ship both names.
- **`ripbi update` and a daily update notice** (`#44`) — the new `update`
  subcommand resolves the latest GitHub release, verifies the archive's sha256
  against `sha256sums.txt`, and atomically replaces `ripbi` and `rib` for
  script-installed binaries. `--check` reports latest vs. current and exits 1
  when newer; errors exit 2. Cargo-managed installs and source builds print
  the matching update command instead of self-replacing. Every foreground
  command also checks (at most once a day, via a detached hidden child) and
  prints one dim stderr line when a newer release exists; the check sends no
  data and is disabled by `RIPBI_NO_UPDATE_CHECK`, non-TTY stderr, `CI`, or
  `-q`.
- **User guide on GitHub Pages** — an mdBook at
  [bgarcevic.github.io/ripbi](https://bgarcevic.github.io/ripbi/), assembled
  by a Pages workflow from the docs that live next to the code, with a link
  checker so a broken internal link fails CI.
- **CONTRIBUTING.md** (`#41`) — dev setup, the CI gates, and where things live, so
  first contributions land against the same definition of done.

### Fixed

- **Bookmark saved filters on deleted pages no longer bind** (`#48`) — Power BI
  leaves deleted pages' sections inside bookmarks forever, and a saved filter on a
  page nobody can navigate to kept its columns alive with no way to re-apply it. A
  bookmark section now binds only when its page exists (the case-folded union of
  `pages.json` `pageOrder` and the `pages/` folders; when the two disagree, that is
  itself a notice). A stale section is skipped whole with one `StaleState` notice
  naming the bookmark and section. On the Artificial Intelligence Sample this closes
  the bookmark-kept-alive delta against the external baseline: `unused_total`
  155 → 171.

## [0.1.0] - 2026-09-07

First release: the full static-analysis pipeline plus the `ripbi scan` command
that exposes it.

### Added

- **TMDL semantic-model ingestion** — `.SemanticModel` items (folder,
  `definition/`, or a `model.tmdl` directory) normalize into a unified
  `TabularDatabase`: tables, columns, measures, hierarchies, partitions,
  calculation groups, calendars, relationships, and RLS roles.
- **PBIR report ingestion** — `.Report` items normalize into a `ReportModel`:
  pages, visuals, and every field binding (values, filters, tooltips,
  conditional formatting) with report/page/visual provenance. A report finds
  its model through `datasetReference.byPath`.
- **Resilient schemas** — unknown or drifted properties and objects produce
  skip notices, never failures; `--strict` turns them into errors.
- **DAX reference resolution** — a zero-copy lexer extracts table, column,
  measure, and function references from expression strings, including
  `USERELATIONSHIP` and calculation-item logic.
- **Dependency graph and reachability** — a `petgraph` DAG with two-pass BFS
  (strong reachability for exact dead-object findings, weak reachability for
  relationship and key-column liveness). Report bindings and RLS roles seed
  the traversal; findings carry their dead-chain annotations
  (`← only used by 'X' (also unused)`).
- **`ripbi scan [PATH]`** — discovery of `.pbip` projects, `.SemanticModel`/
  `.Report` stem pairing, and connected-report resolution; human, `--plain`,
  and `--json` output; exit code 0 (clean) / 1 (unused found) / 2 (error);
  `-q/--quiet`, `--strict`, `--report <PATH>` (repeatable), `--no-color`,
  `--no-input`, and an interactive picker when several projects share a
  directory.
- **`ripbi.toml` project config** — `target`, `reports`, and `[scan].ignore`
  object-name globs (case-insensitive `*`/`?`); flags override the config.
- **Output contract** — the JSON schema, exit codes, and config reference are
  documented in `crates/ripbi-cli/docs/output.md`.
- **Validated findings** — an end-to-end test pins the Adventure Works sample
  scan against a committed 44-object baseline from an external unused-objects
  analysis: full agreement, zero false positives.
- **One-line installers** — `install.sh` (macOS/Linux) and `install.ps1`
  (Windows) resolve the latest GitHub release, verify the archive's sha256
  against `sha256sums.txt`, and install into `~/.local/bin`; both can be piped
  straight from the repository or downloaded, reviewed, and run from a file,
  with `RIPBI_VERSION` pinning a release.
- **crates.io publishing** — the release workflow publishes `ripbi` and
  `ripbi-core` on every tag (gated on the `CARGO_REGISTRY_TOKEN` secret), so
  `cargo install ripbi` works from 0.1.0 on; the binary crate is now named
  `ripbi` (library target unchanged).
- **README** — install instructions, a 30-second quickstart with real
  AdventureWorks output, the exit-code table, and CI/release/crates.io badges.

[Unreleased]: https://github.com/bgarcevic/ripbi/compare/v0.18.2...HEAD
[0.18.2]: https://github.com/bgarcevic/ripbi/compare/v0.18.1...v0.18.2
[0.18.1]: https://github.com/bgarcevic/ripbi/compare/v0.18.0...v0.18.1
[0.18.0]: https://github.com/bgarcevic/ripbi/compare/v0.17.0...v0.18.0
[0.17.0]: https://github.com/bgarcevic/ripbi/compare/v0.16.1...v0.17.0
[0.16.1]: https://github.com/bgarcevic/ripbi/compare/v0.16.0...v0.16.1
[0.16.0]: https://github.com/bgarcevic/ripbi/compare/v0.15.0...v0.16.0
[0.15.0]: https://github.com/bgarcevic/ripbi/compare/v0.14.1...v0.15.0
[0.14.1]: https://github.com/bgarcevic/ripbi/compare/v0.14.0...v0.14.1
[0.14.0]: https://github.com/bgarcevic/ripbi/compare/v0.13.0...v0.14.0
[0.13.0]: https://github.com/bgarcevic/ripbi/compare/v0.12.2...v0.13.0
[0.12.2]: https://github.com/bgarcevic/ripbi/compare/v0.12.1...v0.12.2
[0.12.1]: https://github.com/bgarcevic/ripbi/compare/v0.12.0...v0.12.1
[0.12.0]: https://github.com/bgarcevic/ripbi/compare/v0.11.1...v0.12.0
[0.11.1]: https://github.com/bgarcevic/ripbi/compare/v0.11.0...v0.11.1
[0.11.0]: https://github.com/bgarcevic/ripbi/compare/v0.10.1...v0.11.0
[0.10.1]: https://github.com/bgarcevic/ripbi/compare/v0.10.0...v0.10.1
[0.10.0]: https://github.com/bgarcevic/ripbi/compare/v0.9.1...v0.10.0
[0.9.1]: https://github.com/bgarcevic/ripbi/compare/v0.9.0...v0.9.1
[0.9.0]: https://github.com/bgarcevic/ripbi/compare/v0.8.1...v0.9.0
[0.8.1]: https://github.com/bgarcevic/ripbi/compare/v0.8.0...v0.8.1
[0.8.0]: https://github.com/bgarcevic/ripbi/compare/v0.7.0...v0.8.0
[0.7.0]: https://github.com/bgarcevic/ripbi/compare/v0.6.1...v0.7.0
[0.6.1]: https://github.com/bgarcevic/ripbi/compare/v0.6.0...v0.6.1
[0.6.0]: https://github.com/bgarcevic/ripbi/compare/v0.5.0...v0.6.0
[0.5.0]: https://github.com/bgarcevic/ripbi/compare/v0.4.1...v0.5.0
[0.4.1]: https://github.com/bgarcevic/ripbi/compare/v0.4.0...v0.4.1
[0.4.0]: https://github.com/bgarcevic/ripbi/compare/v0.3.4...v0.4.0
[0.3.4]: https://github.com/bgarcevic/ripbi/compare/v0.3.3...v0.3.4
[0.3.3]: https://github.com/bgarcevic/ripbi/compare/v0.3.2...v0.3.3
[0.3.2]: https://github.com/bgarcevic/ripbi/compare/v0.3.1...v0.3.2
[0.3.1]: https://github.com/bgarcevic/ripbi/compare/v0.3.0...v0.3.1
[0.3.0]: https://github.com/bgarcevic/ripbi/compare/v0.2.2...v0.3.0
[0.2.2]: https://github.com/bgarcevic/ripbi/compare/v0.2.1...v0.2.2
[0.2.1]: https://github.com/bgarcevic/ripbi/compare/v0.2.0...v0.2.1
[0.2.0]: https://github.com/bgarcevic/ripbi/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/bgarcevic/ripbi/releases/tag/v0.1.0
