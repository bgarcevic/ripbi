# ripbi-core — CONTEXT

Start here to change how ripbi reads a report or decides that a model object is
used. Parsers produce a common model and report representation. The DAX and M
lexers identify references, and the graph follows those references from the
known consumers. The [routing table](#routing) points to the guide for each step.

Core returns typed results and errors. Keep terminal output, process exits,
network access, and OS-dependent orchestration in the front ends or app
layer. Core reads the input files it is given and uses a temporary file for
ABF decoding. It has no dependency on threads and forbids unsafe code.
The XPress9 C codec and SQLite are the current obstacles to a WebAssembly
build. Native orchestration belongs in `ripbi-app`.

## Responsibilities

- **Lint** (`src/lint.rs`) checks each rule against a model or report. The
  evaluator returns matched owners, annotation suppressions and coverage.
  Custom rules use the same predicates and scope-specific fields as the
  curated catalog. `model::BpaObject` retains authored TOM metadata and source
  coordinates for lint owners. The bundled profiles cover the pinned Microsoft
  model BPA and Fab Inspector PBIR catalogs. The app layer loads packs and
  applies external policy.
- **Semantic model** (`src/model.rs`, `src/identity.rs`): the normalized `TabularDatabase`
  AST and the case-insensitive object identity every other layer refers to objects by.
  Columns carry their `variations` (the date-variation declarations report bindings
  resolve through); tables carry the auto date/time identity flags. Tables, columns,
  measures, hierarchies, calculation items, relationships, shared expressions, and
  functions carry `keep` — the `ripbi_keep` annotation's reason (issue #151), read by
  every ingest format; `kept_objects` enumerates them by graph identity. Pure data — no
  parsing, no I/O.
- **Report** (`src/report.rs`): the normalized `ReportModel` AST — pages, visuals,
  filters, bookmarks, and report-level measures. Its `bindings()` enumeration is the
  reachability-root surface; deleted-page bookmark sections stay in
  `Bookmark::stale_sections` for unused chains and never enumerate as roots.
  `ReportModel::stub` flags a report written by `ripbi stub-report`.
- **Report stub** (`src/stub.rs`): `report_stub` builds the files of the minimal
  PBIR report `ripbi stub-report` writes (issue #130) — one empty page, no
  bindings, marked with the `ripbi.stub` `report.json` annotation. Contents only;
  the CLI writes them. Pinned by `tests/fixtures/stub/`.
- **Ingestion** (`src/ingest/`). Model readers take TMDL folders, TMSL
  (`model.bim`), embedded PBIX/PBIT models, and ABF backups. Report readers
  accept PBIR, legacy Layout, RDL, Fabric apps and Excel workbooks. A PBIP
  project points to its model and reports. All readers supply
  `TabularDatabase` or `ReportModel` to the analysis layer.
  - ABF decoding reads the backup log and extracts `metadata.sqlitedb`.
    `abf/metadata/storage.rs` attributes file sizes to model objects.
    `ingest::storage_source` and `TabularDatabase::attach_storage` attach
    statistics by identity to another model. `ingest/vpax.rs` also reads VPAX
    statistics. Native XPress9 decoding lives in the separate FFI crate.
  - Rayfin apps trace query arguments to the selected model's connector in
    `ReportModel::code`. Python and Node snapshot producers contribute model-scoped
    `executeQueries` calls to `ReportModel::queries`. Fabric-only apps use JS/TS literals and raw imports.
    Excel readers turn PivotTables, slicers, timelines, and CUBE formula cells
    into report sites with MDX field names. Workbook queries go into
    `ReportModel::queries`. Binary Excel workbooks are unsupported.
    RDL readers collect datasets, fields, parameters, connections, and expression
    sites. Each reader is described in the [formats guide](docs/formats.md).
  - `ingest::source_locations` is a separate pass. It finds TMDL declaration
    files and header lines for diagnostics. Single-file formats return an
    empty map. Lint uses `ingest::semantic_model_for_lint` to collect TOM
  properties and locations as declarations are read. Ordinary scans use
  `ingest::semantic_model` and skip that metadata index.
- **DAX lexing** (`src/dax/`): tokenize DAX expressions to extract object references
  (fields, bare table uses, function calls) and resolve them against the model as data.
  Zero-copy `&str` tokens; a conservative port of SQLBI Whiteboard's lexer.
  `dax/duplicates.rs` reuses the tokens for `fingerprint` (comments and
  whitespace dropped, names case-folded, quoted and bare table names equal) and
  `duplicate_measures`, which groups model and report-level measures sharing a
  fingerprint. It resolves nothing and under-claims: expressions shorter than
  four tokens never group.
- **Expression search** (`src/search.rs`): `search` walks every DAX and M
  expression (`dax_expressions`, `m_expressions`, and each report's
  `dax_expressions`) line by line with a caller-supplied matcher and returns
  `SearchHit`s (owner, property, line, column). `literal` is the
  case-insensitive substring matcher; regular expressions live in `ripbi-app`,
  so core takes no regex dependency.
- **M lexing** (`src/m/`): tokenize Power Query (M) expressions — table partitions and
  shared expressions — to extract the columns, tables, and shared expressions they
  name. A column named in M is that column's supply chain, never a consumer (unloading
  it cannot break refresh); tables and shared expressions named in M do keep alive,
  because deleting them deletes a query another expression reads (issue #39). Same
  zero-copy, total-lexer, conservatism-first design as the DAX side.
- **Filter paths** (`src/filter_paths.rs`): `FilterGraph` indexes model relationships by the direction of filter propagation. Each two-table query streams simple paths with endpoint cardinalities and active state. `long_paths` streams all simple paths with at least three relationships across the model, longest first. `activation_owners` lists measures and calculation items whose value expressions call `USERELATIONSHIP` on those exact columns. `include_report_measures` adds checked report-local callers with their source report.
- **Graph** (`src/graph/`). `DependencyGraph` uses petgraph to connect objects
  to their dependencies. Reachability starts from known consumers and handles
  cycles. `DependencyGraph::kept` records explicit `ripbi_keep` declarations.
  `auto_date_time_tables` distinguishes generated date tables bound by a report
  from those retained by the model alone. To investigate a missing field, check
  `broken_bindings` for report sites and `broken_artifacts` for DAX owners
  (`graph/broken.rs`). When a reference is ambiguous, keep plausible targets.
  Report breakage only when the evidence identifies a missing reference.
- **Query-log usage** (`src/usage.rs`): reads a workspace-monitoring export
  (`SemanticModelLogs` / Log Analytics `PowerBIDatasetsWorkspace` — CSV, a JSON row
  array, a Kusto v1/v2 or Log Analytics query API response, optionally gzipped or
  zipped; columns matched by name) into a source-agnostic
  `QueryLog` of `QueryEnd` queries (each tagged with its model's `ItemName`/`ItemId`;
  `QueryLog::retain_item` narrows a workspace-wide export to one model), and resolves each DAX query through the DAX binder
  and each MDX query through a small bracketed-chain lexer. `DependencyGraph::build_with_queries`
  adds the directly referenced objects as roots (`DependencyGraph::queried`), beside
  report bindings and kept objects. User principal names stay in `LoggedQuery` for
  distinct counts only. Pinned by `tests/fixtures/query-log/` (synthetic, shaped like a
  real export).

## Rules

- Handle Power BI schema drift gracefully — unknown JSON fields must never panic.
- Ingestion output must be format-agnostic: downstream code never branches on source format.
- Module files sit *beside* their directory (`src/model.rs` + `src/model/`), not inside it
  as `mod.rs`. `ingest`, `dax`, `m`, and `graph` follow the same shape — with five modules a
  crate full of `mod.rs` tabs is unnavigable.

## Routing

| Task | Read | Notes |
|---|---|---|
| Semantic model AST | [docs/semantic-model.md](docs/semantic-model.md) | What is modeled and what is not; where DAX hides. Read before changing the AST |
| Report AST & root bindings | [docs/report-model.md](docs/report-model.md) | What binds model objects and why; where roots hide. Read before changing the report AST |
| Name resolution & identity | [docs/name-resolution.md](docs/name-resolution.md) | Case-insensitivity, model-global measures, why `[Name]` resolves to *all* candidates |
| Format specs & detection | [docs/formats.md](docs/formats.md) | What each format's parser accepts, the TMDL grammar subset, the PBIR key policies, and the drift/skip policy. Read before changing any ingest module |
| DAX token grammar | [docs/dax-lexing.md](docs/dax-lexing.md) | Token grammar, extraction rules, the conservatism rule, and the SQLBI provenance. Read before changing the lexer |
| M token grammar | [docs/m-lexing.md](docs/m-lexing.md) | The M lexer/extraction/binding rules, the column-string function whitelist, and what is deliberately not modeled. Read before changing the `m` module |
| Graph, reachability & liveness policy | [docs/graph.md](docs/graph.md) | The edge catalog, the two-pass relationship rule, and what "unused" means. Read before changing the graph module |
| Broken bindings and artifacts | [docs/graph.md](docs/graph.md), [docs/name-resolution.md](docs/name-resolution.md) | The `broken_visual` and `broken_artifact` records: what counts as broken and what under-claims (KPI variants, variation hierarchies, calculated-table expressions, `Written`). Read `graph/broken.rs` before touching resolution-miss handling |
