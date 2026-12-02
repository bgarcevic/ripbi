# ripbi-core — CONTEXT

Pure library crate: format ingestion, DAX/M lexing, and dependency-graph analysis.
No I/O to stdout/stderr, no `std::process::exit` — everything returns
`Result<T, ripbi_core::Error>`. `#![forbid(unsafe_code)]`.

Keep it portable: core is the only crate a browser (wasm) build could reuse, so
it stays free of network calls, processes, threads it depends on, and
OS-specific code. Its I/O is reading the inputs it is handed (plus the ABF
reader's temp file); new file access goes through those entry points. The
XPress9 C codec and `rusqlite` are the known blockers today — gating them is
the first step if a browser build is ever wanted. Orchestration that needs the
OS belongs in `ripbi-app`, which is native only.

## Responsibilities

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
- **Ingestion** (`src/ingest/`): detect and parse the source formats —
  `.pbix`/`.pbit` (unzip in-memory, `DataModelSchema` or the ABF `DataModel` +
  `Report/Layout` or PBIR), `.abf` backups (`src/ingest/abf/`: XPress9 container
  → backup log → `metadata.sqlitedb` → AST; metadata only — the storage catalog
  and logged file sizes become display-only `StorageStats` on tables, columns, and
  relationships in `abf/metadata/storage.rs`, issue #122; `ingest::storage_source` + `TabularDatabase::attach_storage` copy them by identity onto a PBIP/TMDL model, issue #129; `ingest/vpax.rs` reads a VertiPaq Analyzer `.vpax` as another such source, issue #108), `.pbip` folders
  (`.Report/` PBIR, or a root `report.json` Layout for PBIR-Legacy, + `.SemanticModel/` TMDL), standalone TMDL folders, and TMSL
  `model.bim`, plus Fabric app folders (`fabric.yaml`; `ingest/app.rs` lexes the
  app's JS/TS string literals into `ReportModel::code`, which the graph resolves as
  soft roots), plus Excel workbooks (`.xlsx`/`.xlsm`, issue #172; `ingest/xlsx.rs`
  reads PivotTables, slicers, timelines, and CUBE formula literals over OLAP
  connections as pages/visuals binding `FieldTarget::Mdx` unique names, and DAX
  query tables into `ReportModel::queries`; binary `.xls`/`.xlsb` are refused). Paginated definitions (`.rdl`) add report-scoped datasets, fields, parameters,
  source connections and expression sites through `ingest/rdl.rs`. All
  normalize into `TabularDatabase` + `ReportModel`. Source positions
  are not on the AST: `ingest::source_locations` is a separate pass that maps each TMDL
  declaration to its file and header line (issue #142; empty for single-file formats). The XPress9
  codec lives in `crates/ripbi-xpress9`, the only crate allowed `unsafe` (FFI).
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
- **Filter paths** (`src/filter_paths.rs`): `FilterGraph` indexes model relationships by the direction of filter propagation. Each two-table query streams simple paths with endpoint cardinalities and active state. `FilterGraph::long_paths` enumerates routes of three or more hops across the model in descending hop count.
- **Graph** (`src/graph/`): build a DAG with `petgraph`, BFS reachability from report
  roots (visuals, filters, slicers — and objects the model keeps with a `ripbi_keep`
  annotation, `DependencyGraph::kept`, issue #151) to isolate dead objects, plus the provenance-based
  auto-date/time verdict (`DependencyGraph::auto_date_time_tables`) read off the same
  graph, the broken-binding records (`DependencyGraph::broken_bindings`) and
  DAX-owner findings (`DependencyGraph::broken_artifacts`, `graph/broken.rs`) — written
  references that resolve to nothing, or bindings onto broken artifacts (issues #60/#84).
  The precision bar inverts the conservatism rule:
  liveness may over-keep, breakage must under-claim.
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
