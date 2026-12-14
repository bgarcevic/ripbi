# Source formats — detection, grammar, and drift policy

Start with the artifact you have. Each model reader produces a
`TabularDatabase`. Each report or other consumer produces a `ReportModel`.
The analysis can then follow a field reference the same way across file formats.

| What are you opening? | Where to look |
|---|---|
| A PBIX, PBIT, ABF backup, or `model.bim` | [How inputs are detected](#detection), [ABF metadata](#abf-backups-pbix-datamodel-and-abf), and [how TMSL and archives map to model objects](#tmsl-and-archive-mapping) |
| A semantic model folder | [TMDL grammar](#tmdl-grammar-subset) |
| A report folder | [PBIR files and the fields they contribute](#pbir-reports) |
| Another kind of consumer | [Fabric apps](#fabric-apps), [Data Agents](#fabric-data-agents), [Excel workbooks](#excel-workbooks), or [paginated reports](#paginated-reports) |
| A file that parses with warnings | [How the reader handles unrecognized content](#drift-policy-two-tiers-of-skipping) |

## Detection

`ingest::semantic_model(path)` accepts:

- a `.SemanticModel` item folder (its `definition/` subfolder is located
  automatically), or
- a `definition/` folder itself (any directory that directly contains a
  `model.tmdl`, or is named `definition`),
- a TMSL JSON file such as `model.bim`,
- an Analysis Services backup (`.abf`), recognized by its signature, or
- a ZIP archive containing `DataModelSchema` (usually PBIT) or a compressed
  `DataModel` (PBIX). When both are present, `DataModelSchema` wins.

`ingest::report(path)` also accepts PBIX and PBIT ZIPs containing
`Report/Layout` or `Report/definition/report.json`. ZIP readers load only the
schema, `DataModel`, report definition, and (when present) `DataMashup`
members needed for analysis. A PBIX without either model member is a thin
report: model ingestion fails with a "no embedded semantic model" error, and
its report pairs with a separate model. TMSL and legacy Layout JSON may be
UTF-8 or UTF-16, with or without a byte order mark. A folder containing `fabric.yaml`, `fabric.yml`, or
`rayfin/rayfin.yml` is a Fabric app and reads as a code-first report — see
[Fabric apps](#fabric-apps). A file named `.xlsx`, `.xlsm`, `.xltx`, or `.xltm`
is an Excel workbook and reads as an OLAP consumer — see
[Excel workbooks](#excel-workbooks); a binary `.xls`, `.xlsb`, or `.xlt` is
refused with `Error::UnsupportedFormat`.

Anything else is `Error::UnsupportedFormat`. The PBIP item's display name is read
from `.platform` (`metadata.displayName`) beside `definition/` — TMDL itself
records no usable model name (`model.tmdl` names its root object `Model`). A
missing or unreadable `.platform` yields `None`; a name is provenance, never
liveness.

## ABF backups (PBIX `DataModel` and `.abf`)

The reader extracts model metadata and uses storage catalog entries and logged
file sizes for size estimates. VertiPaq row values stay in the backup. The
first 102 bytes identify one of three container formats.

- `STREAM_STORAGE` — the UTF-16 signature `STREAM_STORAGE_SIGNATURE_)!@#$%^&*(`;
  already decoded.
- Single-threaded XPress9 — the UTF-16 text "This backup was created using
  XPress9 compression.", then `{u32 uncompressed, u32 compressed, payload}`
  chunks to the end, all sharing one decoder history.
- Multithreaded XPress9 — "…using multithreaded XPrs9.", five `u64` header
  fields (main chunks per thread, prefix chunks per thread, prefix thread
  count, main thread count, chunk size), then the prefix groups followed by
  the main groups; each group has its own decoder history.

The decoded stream goes to an anonymous temporary file that is deleted on
every exit path. Its 4 KiB header page holds the backup-log header XML, which
locates the `VirtualDirectory` (storage key → offset and size); the directory's
last entry is the `BackupLog`, which names each original file. Only
`metadata.sqlitedb` is extracted. Every size and offset is bounds-checked
before it is read or allocated, so a truncated or malformed backup fails with
`Error::DataModel` rather than panicking.

The XPress9 codec is Microsoft's MIT-licensed C implementation, compiled
statically into the `ripbi-xpress9` crate — the one crate allowed `unsafe`
code, for its FFI (see that crate's docs and `NOTICE.md`).

`metadata.sqlitedb` is the engine's TMSCHEMA catalog. It is opened read-only
from memory, and rows are joined by ID into the same AST as TMSL: tables,
columns (data, calculated, calculated-table; `RowNumber` dropped), measures
with format-string, detail-rows and KPI expressions, partitions (M, calculated,
query, and the other source types as `Other`), hierarchies and levels,
relationships, roles with table and column permissions, calculation groups
(items and selection expressions), refresh policies, calendars, shared
expressions, and functions. Engine-internal tables (`SystemFlags` bit 0, such
as `H$…` attribute-hierarchy tables) are dropped. Columns are read by name, so
a catalog from an older or newer schema that lacks an optional table or column
still loads. Unknown enum values, nameless objects, and foreign keys that
point nowhere become skip notices located as `Table#ID`. A catalog without
`Model`, `Table`, or `Column` tables, or one SQLite cannot read, fails. In a
PBIX, empty M expressions are recovered from `DataMashup` exactly as for PBIT.
The `Annotation` table supplies `__PBI_*DateTable` markers on tables and
the `ripbi_keep` annotation (issue #151) on tables,
columns, measures, hierarchies, calculation items, relationships, shared
expressions, and functions — matched by `ObjectType` (3, 4, 8, 9, 47, 7, 41,
63) and `ObjectID`, its `Value` becoming the object's `keep` reason.
Model, table and measure owners (types 1, 3 and 8) also retain BPA ignore rule IDs.

The storage tables and the backup log's file sizes become `StorageStats`
(issue #122) — display-only, never liveness. Each `StorageFile` is
`StorageFolder.Path` + `FileName` relative to the database folder, and its size is
what the backup log records for that path (matched case-insensitively below the file
group's `PersistLocationPath`). Files are attributed through the `StorageFileID`
of the storage rows naming them (`DictionaryStorage`, `ColumnPartitionStorage`,
`SegmentStorage`, `ColumnIndexStorage`, `StringIndexStorage`,
`AttributeHierarchyStorage`, `RelationshipIndexStorage`); `OwnerType` codes are
never interpreted. A file no row names belongs to the table owning its folder
(`TableStorage`/`PartitionStorage`). Engine-internal tables resolve to what they
serve: `H$…` to the column of `AttributeHierarchyStorage.SystemTableID`, `R$…` to
the relationship of `RelationshipIndexStorage.SystemTableID`; `RowNumber` files
stay with the table. A column's size is its files; a table's is every file it
carries, its columns' and its "from"-side relationships' included. Rows and
cardinality come from `ColumnStorage.Statistics_RowCount`/`Statistics_DistinctStates`
and, for tables, `SegmentMapStorage.RecordCount` over the table's partitions. When
an object's file is missing from the log its size is a lower bound
(`SizeBasis::LowerBound`: a column falls back to `DictionaryStorage.Size`). A
catalog without the storage tables loads with no statistics — no error, no skip
notice. Every other format leaves the statistics `None`; a caller can copy a
backup's statistics onto such a model by identity with
`TabularDatabase::attach_storage` (issue #129), reading the backup through
`ingest::storage_source` and finding a PBIP's `.pbi/cache.abf` with
`ingest::pbip_storage_cache`. On `Revenue
Opportunities.pbix` the join is exact: every logged data file is attributed.

`ingest::storage_source` also reads a VertiPaq Analyzer `.vpax` (issue #108,
`ingest/vpax.rs`): a ZIP whose `DaxModel.json` part (UTF-8 with a BOM,
Newtonsoft `$id`/`$ref` references) lists tables, columns, and relationships
with the engine's in-memory sizes. The result carries only names and
`StorageStats` on `SizeBasis::Engine`: a column's `TotalSize` (dictionary +
data + attribute hierarchies), a table's columns (the engine `RowNumber`
column included, though it is no model object) plus user hierarchies plus the
relationships it is the many side of, and relationships by endpoint columns.
`DaxVpaView.json` and `Model.bim` are optional parts and are not read. The
fixtures in `tests/fixtures/vpax` are written by the real `Dax.Vpax` library.

Microsoft's public `Revenue Opportunities.pbix` is compared with its committed
PBIP conversion in tests (object identities, DAX and M text, and the unused
set). Setting `RIPBI_PBI_DESKTOP_SAMPLES` to a local copy of
`microsoft/powerbi-desktop-samples` also runs the opt-in corpus test over every
PBIX and PBIT there.

## TMSL and archive mapping

`model.bim` and PBIT `DataModelSchema` map the same supported tables, columns,
measures, relationships, partitions, expressions, functions, roles, calculation
groups, and expression-bearing metadata as TMDL. Empty M expressions in a PBIT
are recovered from `DataMashup`'s `Formulas/*.m` section declarations; if a
required expression remains absent, ingestion fails with an M coverage error.
Bare TMSL with missing M also fails. The public AdventureWorks PBIT is compared
with its PBIP conversion for unused objects and M references in tests.

Legacy `Report/Layout` is decoded into pages, visuals, filters, bookmarks,
sorts, and formatting references. Its nested stringified JSON is traversed for
field and visual-calculation references; unknown visual types and malformed
config blobs produce skip notices while recognizable references are retained.
The small UTF-16 Layout fixture follows the shape of a public older PBIX.

## TMDL grammar subset

Stage 1 (`src/ingest/tmdl.rs`) scans tab-indented lines into a generic node
tree; stage 2 maps known descriptors into `TabularDatabase`. Tab indentation
only — a leading-tab count is the depth; spaces after the tabs are content.

Object headers, mapped into the AST:

| Descriptor | Maps to |
|---|---|
| `table N` (+ `isHidden`) | `Table` (`defaultDetailRowsDefinition` → detail rows) |
| `column N` / `column N = dax` | `Column` (data / `ColumnKind::Calculated`; `isKey`, `isDefaultLabel`, `sortByColumn`, nested `relatedColumnDetails` → group-by columns) |
| `measure N = dax` | `Measure` (+ `formatStringDefinition`, `detailRowsDefinition`, `kpi`) |
| `partition N = m\|calculated\|query\|<other>` | `PartitionSource::M`/`Calculated`/`Query`/`Other` |
| `refreshPolicy` | `Table::refresh_policy` — its `sourceExpression`/`pollingExpression` are kept-alive consumers (see below) |
| `relationship <guid>` | `Relationship` (`isActive` defaults true, like TOM) |
| `hierarchy N` + `level N`/`column:` | `Hierarchy` / `HierarchyLevel` |
| `role N` + `tablePermission T = filter` | `Role` / `TablePermission` |
| `columnPermission` (under `tablePermission`, or a sibling `'T'[C]`) | `ColumnPermission` |
| `calculationGroup` + `calculationItem N = dax` | `CalculationGroup` / `CalculationItem` |
| `expression N = m` | `SharedExpression` |
| `function N = dax` | `Function` |
| `model` / `database` | ordering/metadata only |

Property forms: `key: value` (scalar), `key = value` (raw), bare `key` (flag,
e.g. `isHidden`), `annotation N = v`, `ref table N` (fixes table order;
unreferenced table files append in file-name order). The loader skips
`cultures/` and `perspectives/` silently. Perspective membership alone does
not make an object reachable.

Names are single-quoted when they contain spaces or punctuation
(`'Sales Order'`), with `''` as an escaped quote; unquoting happens in the
format layer. Column references are `Table.Column`, `'Quoted Table'.Column`,
`'Quoted Table'.'Quoted Column'`, or a bare (possibly quoted) `Column` for
same-table references such as `sortByColumn`.

**Multi-line expressions.** A `key =` line with nothing after it captures the
following deeper-indented block verbatim (blank lines inside preserved,
dedented by the block's own first-line indent). The block closes at the first
non-blank line above that indent — which is how a sibling property at
depth+1, such as a measure's `formatString`, closes the expression. When the
expression's first line sits on the header itself (`measure M = VAR …`
followed by lines *below* the property level, i.e. deeper than depth+1), the
value continues as `first line + "\n" + block` — the shape PBI Desktop
serializes for multi-line DAX (see `samples/…/Owners.tmdl`).

A partition's `source =` uses the property's own indentation to find the end
of its expression. Lines with more tabs, or with the same tabs and additional
spaces, continue the source. This keeps every row of a calculated table when
a Power BI Service export mixes tabs and spaces. A sibling such as
`mode: import` at the property's indentation closes the source.

Only two things are `Error::Tmdl`, never notices: a line that tokenizes to
nothing (e.g. starting with `:` or `=`), and a flag-shaped node whose key is a
known descriptor that requires a name (a bare `table`). Everything else
unexpected is a skip notice; a run never fails because of drift.

## PBIR reports

PBIR stores a report as a folder of JSON files. To investigate a missing
binding, start with the row for its file in the table below. Each file has
a `$schema` URL, and Power BI exports can use newer keys than the published
schemas. In `src/ingest/pbir.rs`, the `Keys` tables identify which keys to
parse and which known metadata to skip silently. An unexpected property produces
an `UnknownProperty` notice.

**Opening a report.** Pass the `.Report` folder or the `definition/` folder
that directly contains `report.json`. The reader can open a report on its
own. It reads the dataset reference from `definition.pbir` beside
`definition/`. The schema requires either `byPath.path` or
`byConnection.connectionString`. A missing or unreadable reference stays
`DatasetReference::Unresolved`. The display name comes from `.platform`.

**Reading order.** The reader checks `report.json`, `definition.pbir`, and
`reportExtensions.json`, then visits pages in folder-name order and bookmarks
in file-name order. If `definition.mobile/pages/` exists beside the desktop
layout, it reads those folders in name order into `ReportModel::mobile_pages`.
A report can omit the phone layout. This order also makes skip notices
repeatable between runs.

**What each file contributes.**

| File | Maps to | Deliberately ignored |
|---|---|---|
| `report.json` (the anchor) | `filterConfig` → report filters; an `annotations` entry named `ripbi.stub` → `ReportModel::stub` (issue #130; other annotations are ignored) | `themeCollection`, `settings`, `resourcePackages`, `slowDataSourceSettings`, `objects` (canvas formatting) |
| `definition.pbir` | `DatasetReference` | `version` |
| `reportExtensions.json` | `entities[].measures[]` → report measures (`name`, `expression`, `formatString`) | `dataType`, `hidden`, `dataCategory`, `displayFolder`, `measureTemplate`, `references`, … |
| `pages/pages.json` | `pageOrder` only — one of the two authorities on which pages exist that a bookmark section must clear (with the `pages/` folders); page order and the active page themselves are display state | `activePageName`, `landingPageName` |
| `pages/<dir>/page.json` | `name`, `displayName`, `visibility` (`HiddenInViewMode` → `is_hidden`), `filterConfig`, `pageBinding` (`type`, `parameters[].fieldExpr` → drillthrough), top-level `type` for tooltip or drillthrough pages, `objects.pageRefresh` for change detection | `displayOption`, `height`, `width`, `visualInteractions` |
| `pages/<dir>/visuals/<dir>/visual.json` | container `name`, `filterConfig`; `visual.visualType`, `query.queryState` (wells, plus `fieldParameters` as inactive projections), `query.queryFieldParametersByRole` (a role-keyed field-parameter map some exports hang off the query — entries' `expr` joins the role's well as inactive projections), `query.sortDefinition` (sorts), `objects` (see below), `visualContainerObjects` (conditional formatting; `visualTooltip`/`visualHeaderTooltip` `section` → tooltip page) | `position`, `isHidden`, `parentGroupName`, `howCreated`, `visualGroup` (a group container carries no query and is skipped whole), `syncGroup`, `expansionStates`, `drillFilterOtherVisuals` |
| `pages/<dir>/visuals/<dir>/mobile.json` | *never read* — a visual's phone position and styling (`visualContainerMobileState`); the `objects` selectors it can carry name fields the same visual's `visual.json` already binds, so skipping it never drops a root | — |
| `definition.mobile/pages/<dir>/page.json` | same policy as the desktop `pages/<dir>/page.json` — the phone layout binds the same model, so its pages land in `ReportModel::mobile_pages` and enumerate as roots (issue #49) | same ignore list as the desktop page row |
| `definition.mobile/pages/<dir>/visuals/<dir>/visual.json` | same policy as the desktop visual row | same ignore list as the desktop visual row |
| `definition.mobile/*` (everything else) | *never read* — the layout carries no report anchor, report measures, or bookmarks; report-level state is desktop-only | — |
| `bookmarks/*.bookmark.json` | `explorationState.filters` → bookmark report-level filters; `sections.<page>.filters` → section filters, skipped whole as `StaleState` when the section's page is in neither `pageOrder` nor the `pages/` folders; `sections.<page>.visualContainers.<id>.filters` → per-visual saved filters; `singleVisual.projections`/`activeProjections` → saved wells | `options`, `explorationState.objects`/`version`/`dataSourceVariables`, `visualContainerGroups`, `singleVisual.display`/`orderBy`/`expansionStates`/… |
| `version.json` | *never read* | — |

**Persisted automatic filters.** A visual's own filter normally lives in the
container's `filterConfig`, but an *automatic* filter persists only after the
filter pane has been expanded in the report's authoring history — and then it
appears as a `filter` property inside the formatting `objects`
(`objects.general[].properties.filter`). Both shapes join the visual's
filters; the other `objects` properties are conditional formatting, whose
fields are collected structurally (a `FillRule` input, an icon rule's
comparison operands). The container's own formatting, `visualContainerObjects`
(background, border, title, subtitle, header), is conditional formatting too: a
background colour whose `Conditional` cases compare a measure binds that measure
though no well names it. Its `altText` is the separate alt-text site.

**Filters, aliases, and condition trees.** One filter-entry shape serves every
scope: the filtered field under `field` (bookmark states spell it
`expression`), and the condition under `filter` — a `FilterDefinition`
(`Version: 2`, `From`, `Where`). `From` maps query aliases to entities; a
`SourceRef.Source` resolves through it case-insensitively, a
`SourceRef.Entity` names the table directly, and a hierarchy on a date
variation sources its table through `PropertyVariationSource`, whose
`Property` (the varied column) and `Name` (the variation) are carried on the
`FieldTarget::HierarchyLevel` for the graph's variation resolution. An alias
that
matches no `From` entry yields `FieldTarget::Written` plus an
`UnresolvedAlias` notice — the alias is not a table name, so it is never
written in as one. Condition trees are walked *structurally*, not
schema-driven: known field containers (`Column`, `Measure`, `Aggregation`
with function codes 0–8, `Min`/`Max`/`Percentile`, `Hierarchy`/`HierarchyLevel`)
are extracted wherever they nest, `Literal` values are data and never
references, and a `Where` clause's `Target` arrays are references too. Known
non-drift shapes that yield no reference: `ScopedEval` wrappers (unwrapped
transparently), `RangePercent` bounds in formatting rules (they reuse the
`Min`/`Max` keys for gradient ends), and visual-calculation sources (below).

**Native measures.** A `NativeMeasure` container (`Language`, `Expression`,
`DataType`, `ProposedName`) is report-scoped DAX written inline wherever a field
is accepted — a projection, a sort, a filter, a formatting rule — and becomes
`FieldTarget::NativeMeasure`. Only `Expression` is required; a missing language
means DAX. A missing or non-string expression, any language other than DAX, or
an expression that is not lexically whole (empty, unterminated string or name,
unbalanced parentheses or braces) is a `MalformedValue` notice and binds
nothing. An unreadable `DataType` or `ProposedName` is noticed but the binding
stays.

**Bookmark staleness.** Power BI leaves a deleted page's section inside every
bookmark that captured it — the saved state survives, but nothing can ever
navigate to or re-apply it. A bookmark section therefore counts as a binding
only when its page exists, judged by *both* sources: `pages.json` `pageOrder`
and the `pages/` folders. The live set is their case-insensitive union (a page
named by either source is real; stripping its bookmarks' bindings would
under-count roots), a disagreement between the sources is itself a `StaleState`
notice, and a section outside the set contributes no bindings. Its filters and
projections remain in `Bookmark::stale_sections` for unused-chain explanations,
with one `StaleState` notice naming the bookmark and section. A
bookmark whose `activeSection` is stale gets the same treatment (folded into
the section's notice when they coincide). Report-level `explorationState.filters`
are page-independent and always bind. A bookmark is an unused finding only
when it has at least one stale section, no live sections, and no report-level
filters; a bookmark with no sections is page-independent, not stale.

**Errors.** The anchor `report.json` and unreadable `pages/`, `visuals/`, or
`bookmarks/` directories fail the run (`Error::Io` / `Error::Json`). A directory
read failure could hide bindings and produce false unused findings. An
unreadable individual page, visual, or bookmark file, a malformed filter
field, or an unknown property produces a notice.

### PBIR known gaps

- **Visual calculations.** A field sourced from `Subquery`, `SelectRef`, or
  `TransformTableRef` names a visual-calculation local, not a model object, so
  it produces no binding and no notice; a subquery's own `Select` columns are
  walked with the subquery's aliases, so the model fields behind a
  calculation do bind. A `SelectRef` name (a calculation output referenced
  elsewhere in the same visual) can still lack an identifiable source. For
  `NativeVisualCalculation` projections, ripbi reads the authored DAX and
  resolves visual column arguments against the owning visual's projected names.
  Static matrices also distinguish group levels from values. See
  [DAX name resolution](name-resolution.md).
- **Bookmark-saved display state.** `singleVisual.orderBy` (saved sort),
  saved formatting merges (`singleVisual.objects`, `explorationState.objects`
  — a conditional-formatting rule changed only inside a bookmark would be
  missed), and `highlight.selection` are deliberately unmodeled.
- **Tooltip pages** are read from `section` expr literals; any other spelling
  yields a `MalformedValue` notice rather than a silent loss.

## Fabric apps

Fabric and Rayfin apps can query semantic models from JavaScript or TypeScript.
The app reader records source literals and imported DAX as `ReportModel::code`.
The graph resolves these sites against the selected model.

- **Rayfin apps.** With `rayfin/rayfin.yml`, tracing starts at
  `client.connectors.<name>.executeQuery({query})` or
  `client.semanticModel(name).query(dax)`. It follows JavaScript and
  TypeScript bindings, local imports, query factories, and shared hooks.
  A shared hook's connector and query are resolved for the same caller.
  The reader checks positional callback arguments and destructured
  defaults even when the same helper is also called directly. A default
  callback traced to a connector with no observed override supports
  broken-reference checks. An unresolved override leaves a coverage notice.
  The reader follows destructured values from `Object.entries` over a finite
  object. Simple comparisons in `filter` and batching with `slice` retain the
  full set as possible usage because only a subset may run. Other positional
  callbacks also provide possible usage. Unknown entries, spreads and opaque
  predicates still leave a coverage notice.
  A traced `.dax?raw` import points back to line 1 of the DAX file.
  UI strings, unused imports, and queries sent to a different model contribute
  no usage. Dynamic arguments can leave a `NotAnalyzed` notice. Apps that
  serve snapshots can also contribute build-time query bindings. Query templates
  with dynamic values inside DAX string literals retain their static field
  references and query scope. Dynamic identifiers leave a coverage notice.
- **Snapshot builds.** Node and Python entry points writing local JSON can submit DAX
  through a shared HTTP client. The reader pairs each request by its dataset ID
  or a model name from its config (sibling `...Id` / `...Name` or
  `..._id` / `..._name` fields). With an absent config file it can read names
  from its sibling `*.example.json`. Query-keyed JSON outputs are inspected
  only along paths reached from the builder. A standalone project with a
  `pyproject.toml` or `package.json` can also supply this evidence. The Node
  reader follows Fetch POST bodies, local helpers, filesystem reads, JSON
  writes and temporary-file renames without executing the program.
- **Deployed code apps.** A root `rayfin.yml` identifies an exported app.
  The reader opens `frontend/static-app.zip`, `frontend/static.zip` and
  `functions/functions-app.zip` in memory. It limits each archive to 64 MiB
  compressed and 8,192 entries, each script to 8 MiB and all archived scripts
  to 32 MiB. Corrupt archives and exceeded limits produce coverage notices.
  If SDK calls cannot be traced, complete DAX literals can still provide
  candidate usage. No scripts run.
- **Production bundles.** When no source scripts are available the reader
  also checks `dist`, `build` and `out`. It can trace bracket calls, relative
  CommonJS imports, module factories with static export getters and finite
  object or array catalogs. An unknown index leaves possible references.
  Adjacent and inline base64 v3 source maps contribute embedded
  `sourcesContent`, including indexed sections. Source names are virtual.
  The reader never downloads a map or opens a source path from one. It
  limits maps to 8 MiB each and 32 MiB total including recovered source.
  Missing or incomplete maps can leave a notice alongside generated code.
- **Fabric-only apps.** Without traced calls, the reader scans source literals,
  statically composed queries and relative raw DAX imports as possible usage. It skips
  comments, regular expressions, tests and dependencies.
- **Name.** `rayfin/rayfin.yml`'s top-level `name:`, else `package.json`
  `name`, else the folder name.
- **Model pairing.** The app's `dataset` is `Unresolved`. The app layer reads
  `profiles.<P>.semanticModels.<key>.itemId` from Fabric manifests and
  `fabric-semanticmodel` connectors from `rayfin/rayfin.yml`. It accepts both
  a mapping with `connector` and a list with `name` and `type`. For both
  shapes the service ID comes from `config.itemId`. Placeholder IDs are
  ignored. Discovery reads all profiles. Local scans use `activeProfile`,
  while a fetched model's service ID can select a unique matching profile.
  Top-level declarations remain in scope. Without a clear selection, conflicting
  IDs for one connector still produce a coverage notice.
  Pass the app with an explicit model or configure `[apps]` when
  connector names and IDs cannot identify the local model.
  In a multi-connector app, the selected model's service ID or model name
  must identify the applicable connector. A direct app/model assignment can
  identify a sole connector when there are no separate snapshot destinations.
- **Breakage.** A DAX literal with at least one reference that resolves is
  checked for references that do not, and `scan --broken` reports them at the
  literal's file and line (see `graph.md`). A literal in which nothing
  resolves any more — every name it reads was renamed — is not reported.
- **Composition limits.** The static evaluator follows string concatenation,
  templates, alternative branches, and literal `replace` and `replaceAll`
  calls. A synchronous arrow expression can map up to 256 string literals
  into fragments for `join` with a known separator. The evaluator follows
  both values of a local with one conditional assignment. Templates can
  substitute decimal integers and their sums. For runtime values, explicit
  TypeScript `number` annotations on parameters or local function returns
  identify scalar slots in DAX. Dynamic names still need review.
  The reader bounds evaluation depth, work and expansion. Names supplied by
  external services or environment variables can remain unknown. Query logs
  (`--queries-from`) add positive evidence for the captured time window.

## Fabric Data Agents

The reader recognizes [Fabric Data Agent source control folders](https://learn.microsoft.com/en-us/fabric/data-science/data-agent-source-control)
and embedded semantic sources in `DataAgentV1.json`. It matches each
`datasource.json` by model ID or name and scopes `stage_config.json` instructions
to the corresponding draft or published stage. For each selected table it
protects the table, columns, measures, hierarchies and their dependencies.
Column flags cannot narrow table selection. Missing or malformed selections
produce a coverage notice.

DAX references in instructions and any supplied DAX example queries are
possible usage. Standard semantic model exports currently omit example queries.
The scanner skips SQL and KQL sources. Configuration alone cannot establish
which queries ran or which fields a user requested.

## Excel workbooks

An Excel workbook connected to a semantic model (Analyze in Excel, or any
MSOLAP connection — `pbiazure://`, `powerbi://`, an on-premises server) reads as
a report (issue #172): `src/ingest/xlsx.rs` turns each sheet into a page and
each PivotTable, slicer, timeline, and CUBE formula cell into a visual whose
wells hold `FieldTarget::Mdx` unique names. The graph resolves those against
the model (see `graph.md`), so a pivot field the model no longer has is a broken
binding, and the reason a kept object is kept names the workbook, the sheet,
and the pivot, slicer, or cell.

Parts are found through relationships (`_rels/*.rels`), never by path, and
elements and attributes are matched by local name, so ISO/IEC 29500 Strict
workbooks read like transitional ones. If a PivotTable has no usable direct
link to its cache, its `cacheId` selects the definition registered by the
workbook. A missing definition produces a skip notice for incomplete coverage.

| Part | What binds | Visual |
|---|---|---|
| `xl/connections.xml` | Nothing directly. Only OLAP connections (`olapPr`, or an MSOLAP provider) count; the rest are `not_analyzed` notices. | — |
| `xl/pivotTables/pivotTable*.xml` + its cache | `rowFields`/`colFields` (`x`, `-2` = Values skipped), `pageFields` (`fld`), `dataFields` (`fld`), all indexes into the cache's `cacheFields`. A value filter's `iMeasureHier`/`iMeasureFld` binds its measure. | `pivotTable`, wells `Rows`, `Columns`, `Filters`, `Values` |
| Implicit measures | A data field whose cache field is not a unique name (`Unsupported0`) binds `Aggregation(<subtotal or sum>, <column>)` over the cache field named by `sourceField` on `x14:dataField` or `xxpim:dataFieldFutureData`. | in `Values` |
| Show Values As | The comparison, running total, parent total, and ranking modes that use a base field bind its `baseField` index. Ordinary values can also store this index and leave it unused. | well `Show Values As` |
| `calculatedMembers` of a pivot's cache | The names each `mdx` formula scans to (a quoted set formula is unquoted first). The calculated member's or set's own name is workbook-local and binds nothing anywhere. | well `Calculated members` |
| `xl/slicerCaches/`, `xl/timelineCaches/` | Each OLAP cache's `level` unique names (`(All)` excepted), else its `sourceName`. A cache over a range pivot (a plain `sourceName`) is skipped. | `slicer`/`timeline` on the sheet that draws it (`xl/slicers/`, `xl/timelines/`); a cache no sheet draws becomes a report filter |
| `<f>` cells | String-literal member and set arguments of `CUBEVALUE` (args 2+), `CUBEMEMBER`, `CUBESET` (set and sort-by), `CUBERANKEDMEMBER`, `CUBEMEMBERPROPERTY`, and `CUBEKPIMEMBER` (a KPI name is `[Measures].[name]`), nested calls included. | `cubeFormula` named after the cell, one well per function |
| A connection's `dbPr@command` | A DAX or MDX query (not `commandType="1"`, a cube name) is a `ReportQuery`, resolved like a logged query. | — (`ReportModel::queries`) |

**Names.** A unique name splits into `dimension` / `hierarchy` / `level`; member
keys (`&[West]`) are values and are dropped. Names Excel stores whole for a
field (pivot fields, slicer levels) are `exact`; names scanned out of MDX text
(CUBE literals, calculated-member formulas) are not, because their later
segments may be member names (`[Product].[Category].[Bikes]`), so only a
missing table or measure breaks them. The cache's `cacheHierarchies` list every
hierarchy and measure in the model and are never read as roots.

**What is not guessed.** A CUBE argument that refers to another CUBE cell, is a
nested CUBE call, or names a slicer or timeline is covered where that is
defined. Any other computed argument (a cell without a CUBE formula, a defined
name, a concatenation) is a `not_analyzed` notice at `Sheet!Cell`, and only the
complete bracketed string literals inside it are read. A CUBE call whose
connection literal names a non-OLAP or embedded connection is a notice and is
not read.

**Model pairing.** None: a `pbiazure://` connection names a dataset GUID that
a local model does not record, so the workbook's `dataset` is `Unresolved`, and
every OLAP connection in a workbook passed explicitly is treated as targeting
the scanned model. That over-keeps, which is the safe direction.

**Not read.** Binary workbooks (refused); the workbook's own Data Model
(`$Embedded$` / `ThisWorkbookDataModel`, a model rather than a consumer, a
`not_analyzed` notice); macros; formula evaluation. A part that is not
well-formed XML is a `MalformedValue` notice and the rest of the workbook is
still read.

## Drift policy: two tiers of skipping

Ingestion entry points return `Ingested<T>` — the parsed value plus a
`Vec<SkipNotice>` (path, TMDL line number or JSON pointer, `SkipKind`,
detail). Notices are warnings as data: core never prints, and the CLI decides
presentation. They are collected on every run, not only in debug builds,
because a silent skip can surface later as a false "unused" finding.

**Tier 1 — deliberately unmodeled, silent.** Keys on the curated lists (the
TMDL ignore list below; the PBIR `Keys` tables in `src/ingest/pbir.rs`) are
skipped without a notice. Everything on them is metadata that cannot consume
a model object, so skipping it cannot cause a false "unused" finding. The
tests hold this honest in both directions: the samples tests fail if a list
misses something the samples carry; the golden fixtures fail if a modeled key
lands on a list.

**Tier 2 — unexpected drift, noticed.** An unknown object (root descriptor
this crate does not know, unknown file or directory under `definition/`), an
unknown property not on a list, a modeled value that fails to parse
(`MalformedValue`), or a PBIR query alias that cannot be resolved
(`UnresolvedAlias`).

### The ignore list

Universal metadata: `lineageTag`, `sourceLineageTag`, `changedProperty`,
`description`, `annotation`, `extendedProperty`. Readers retain the `__PBI_*DateTable` markers on tables (below), and
`ripbi_keep` (case-insensitive) on a table, column, measure, hierarchy,
calculation item, relationship, shared expression, or function, whose value —
empty for a bare `annotation ripbi_keep` — becomes the object's `keep` reason
(issue #151). TMSL reads the same name from each object's `annotations` array,
joining an array `value` with newlines. Model, table and measure readers
also retain the rule IDs in `BestPracticeAnalyzer_IgnoreRules`. The legacy
spelling `BestPractizeAnalyzer_IgnoreRules` applies only when the canonical
annotation is absent. A malformed payload produces a notice on its owner.
The measure extended property `ChangeDetectionMetadata` designates the polling
measure. TMDL, TMSL and ABF read that marker. An enabled PBIR page selects
it when the same `objects.pageRefresh` entry has literal `show` set to
`true` and `refreshType` set to `'CDM'`. Legacy Layout stores these properties
in the section's stringified `config`. See the [fixture and export sources](https://github.com/bgarcevic/ripbi/tree/main/crates/ripbi-core/tests/fixtures/where-used).

The dynamic M parameter binding marker on a column
(`ParameterMetadata` with `"kind": 1`) is the anonymous half of that binding —
the authoritative half is the parameter expression's `parameterValuesColumn`
property, which is modeled (see [graph.md](graph.md), "Dynamic M parameters").
The other `ParameterMetadata` shapes mark field parameters (`"kind": 2`) and
what-if parameters (`"version": 0`), whose objects stay alive through ordinary
DAX and report references.

Columns: `dataType`, `formatString` (static), `summarizeBy`, `sourceColumn`,
`sourceProviderType` (the provider-side type of a DirectQuery column),
`dataCategory`, `isNameInferred`, `isDataTypeInferred`, `isUnique`,
`isNullable`, `isDefaultImage`, `isAvailableInMdx`,
`keepUniqueRows`, `relatedColumnDetails`, `tableDetailPosition`.

Measures: `displayFolder`, `excludeFromModelRefresh`. Tables:
`excludeFromModelRefresh`, `showAsVariationsOnly` (engine-only visibility of
the auto date/time machinery — the machinery itself is identified by the
`__PBI_LocalDateTable`/`__PBI_TemplateDateTable` annotations, the `isPrivate`
flag, and the `LocalDateTable_`/`DateTableTemplate_` name prefixes, all mapped
onto `Table` flags).

Model/database: `culture`, `sourceQueryCulture`,
`defaultPowerBIDataSourceVersion`, `discourageImplicitMeasures`,
`dataAccessOptions`, `valueFilterBehavior`, `compatibilityLevel`,
`createOrReplace`, `retainDataTillForceCalculate`. Power Query query groups
(`queryGroup`) are unmodeled in every form they take: block declarations in
`model.tmdl` and membership properties on expressions and partitions.

Cultures (folder never read; keys listed for stray uses): `cultureInfo`,
`linguisticMetadata`, `contentType`.

Roles: `modelPermission`. KPIs: `statusGraphic`.
Hierarchies/levels: `ordinal`. Relationships: `joinOnDateBehavior`, `hideArrows`,
`reliability`.

The reader retains model `defaultMode`, partition `mode`, and relationship
`securityFilteringBehavior` and `relyOnReferentialIntegrity`. See
[Semantic model](semantic-model.md) for defaults. Ordinary filtering uses
`crossFilteringBehavior`, `fromCardinality`, and
`toCardinality`. These properties determine which way a filter can travel
and help the scan recognize bridge tables. See [Graph and liveness rules](graph.md).

Refresh policies (TMDL `refreshPolicy`, a table-level object) are modeled for
their two expression properties only: `sourceExpression` (the
RangeStart/RangeEnd-filtered query new policy-range partitions are created
from) and `pollingExpression` (change detection). Both are evaluated at
refresh time — deleting what they reference breaks refresh — so they flow
through the same keep-alive pipeline as partition M (`sourceExpression`
always; `pollingExpression` additionally through the DAX lexer, which
resolves the measure references of the measure-based change-detection form).
The policy's scalar vocabulary — `policyType` (kept for diagnostics),
`incrementalGranularity`, `incrementalPeriods`, `incrementalPeriodsOffset`,
`rollingWindowGranularity`, `rollingWindowPeriods` — names no model object
and stays silent; an unrecognized key inside the policy is ordinary Tier-2
drift.

### Verified spellings (validated against the AS engine)

No `samples/` model exercises these, so the spellings were verified by loading
probe models in the Analysis Services TMDL engine (via
[tomix-cli](https://github.com/bgarcevic/tomix-cli)'s `tx load`), and the
golden fixture is held to the same standard — it loads clean in the engine:

- **KPI**: `kpi` blocks carry `statusGraphic` plus `targetExpression`,
  `statusExpression`, `trendExpression`. The short forms (`target =`,
  `status =`, `trend =`) are *not* valid TMDL — the engine rejects them — so
  this parser notices them as drift rather than mapping them.
- **Detail rows**: measures use `detailRowsDefinition`; tables use
  `defaultDetailRowsDefinition` (the engine rejects the measure spelling on a
  table).
- **Calculation-group selection expressions**: `noSelectionExpression` and
  `multipleOrEmptySelectionExpression` are *objects* — the expression itself,
  with an optional nested `formatStringDefinition` child for its dynamic
  format string. Standalone format-string spellings are rejected by the engine.
- **`tablePermission`**: the filter is the `=` expression (inline or block);
  a `filterExpression` child property also loads. A permission with no filter
  is just `tablePermission <table>`. All three shapes verified.
- **`columnPermission`** (object-level security): a `columnPermission <column>`
  child of the table permission it rides on — Desktop's serialization, value
  inline (`= none`) or in a `metadataPermission: none|read` child property. A
  role-level sibling with a qualified `'Table'[Column]` name also loads; one
  without a table qualifier is a `MalformedValue` notice. Every permission
  loads even when its value does not parse (a `MalformedValue` notice) — the
  column stays referenced either way. Whole-table OLS is a `metadataPermission`
  child on the `tablePermission` itself; it is unmodeled because the permission
  edge keeps the table alive regardless.
- **`relatedColumnDetails`**: a nameless object under a column with one
  `groupByColumn: <column>` per grouped column (the shape in
  `samples/…/Toggle for breakdown.tmdl`); it feeds `Column::group_by_columns`.
- **`calendar`**: a named object under a table (calendars require
  compatibility level 1701). Its column bindings live inside nameless
  `calendarColumnGroup` objects in two shapes — a time-related group lists
  plain `column: <column>` lines, and a time-unit association carries the
  unit as the group's `=` value plus `primaryColumn:`/`associatedColumn:`
  references. All of them name columns of the owning table and all feed
  `Calendar::columns`; the shapes were verified against the Analysis Services
  engine by round-tripping through tomix-cli.
- The engine also *resolves* relationship `fromColumn`/`toColumn` against the
  model's tables, and rejects `///` doc comments (descriptions) on
  `tablePermission`. This parser does not cross-validate references — missing
  targets are the graph layer's findings, not parse failures — but the golden
  fixture keeps self-consistent references to stay engine-loadable.

### TMDL known gaps

- **Refresh policies are parsed at table level**, matching TOM
  (`Table.RefreshPolicy`) and the folder TMDL Desktop serializes. A model
  that nests `refreshPolicy` under a `partition` is therefore not the modeled
  position; the drift policy notices it (`unknown property 'refreshPolicy'
  on partition …`) rather than silently reading it — the correct signal,
  since the policy's expressions keep objects alive.
- **Date variations are modeled** (`Column::variations`): a `variation` object
  on a date column declares the relationship and the table-qualified default
  hierarchy through which the engine serves the column — for auto date/time,
  a hidden relationship to an engine-generated `LocalDateTable_*`. The graph
  layer resolves a report's date-hierarchy binding written over the varied
  column through this declaration, so a hierarchy reachable only through a
  variation is no longer mis-reported as unused. Only
  `showAsVariationsOnly` (engine-only table visibility) stays on the ignore
  list; the machinery's identity comes from the `__PBI_LocalDateTable` /
  `__PBI_TemplateDateTable` annotations, `isPrivate`, and the name prefixes,
  all mapped onto `Table` flags.
- **`ColumnKind::CalculatedTableColumn`** has no TMDL form: TMDL writes no
  `type: calculatedTableColumn` line, and a calculated table's columns look
  like data columns (`isNameInferred`, `sourceColumn: [Date]`). The reader
  infers the kind from the table instead: once a table is parsed, every
  non-calculated column of a table with a `calculated` partition (and no
  calculation group) becomes `CalculatedTableColumn`, matching what TOM, TMSL,
  and the ABF catalog record — so a PBIP scan agrees with a PBIT/PBIX scan of
  the same model.
- A multi-line expression that continues at exactly the property level
  (depth+1) after a non-empty `=` value is indistinguishable from properties
  and reads as a sibling; TMDL serialization keeps expression bodies below
  the property level, so this has not been observed.

## Paginated reports

RDL ingestion reads XML report definitions, including older single-body layouts and
ReportSections. It collects declarations before resolving expression references. Dataset fields
are scoped to the declaring dataset. Data regions, lookup functions and explicit aggregate scopes
determine where each expression reads its fields. Named report parameters can also receive values
from external callers. Designer metadata and embedded data rows contribute no bindings.

The source connection determines which dataset commands are eligible for model lineage.
Semantic model IDs, initial catalogs and explicit report anchors supply pairing evidence.
Model queries reuse the query-log DAX and MDX binders. Report Builder's RSCustomDaxFilter
column argument also contributes a model dependency. Static analysis reads the RDL locally,
including for reports downloaded by fetch.

Linux CI checks Microsoft's seven pinned sample definitions on pull requests that touch
paginated analysis. To run the same baseline locally, run `cargo build --locked -p ripbi --bin ripbi`
and then `python3 scripts/check_paginated_samples.py`. Pass `--sample-dir DIR` to use a local copy.
