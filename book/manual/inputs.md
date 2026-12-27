# Supported inputs

Start with the model that owns the fields. Add each report, workbook or
app that could use them. A finding means ripbi found no path to the object
from the consumers it read. [Check coverage](#when-a-file-has-something-ripbi-does-not-know)
before removing anything.

The tables describe [ripbi 0.18.2](https://github.com/bgarcevic/ripbi/releases/tag/v0.18.2).
Each linked input name opens a representative test for that release.
[Upcoming coverage](#upcoming-coverage) is listed separately. **Auto** means
ripbi can find the input within the search scope. **Explicit** means you
name it on the command line or in [`ripbi.toml`](config.md). **Partial**
means only the evidence described counts. **No** means this input supplies
none of that evidence.

## Models and projects

| Input | How to include it | Field usage and broken references | Storage |
|---|---|---|---|
| [PBIP project][project] | Auto in a project folder, or name the `.pbip` | Paired reports supply usage. Checks their bindings and model DAX. A thin project still needs its model. | Optional cache or export |
| [TMDL][tmdl] | `--model` with a `.SemanticModel` folder, its `definition/` or a folder with `model.tmdl` | Internal dependencies and model DAX. Add consumers for field usage. | Optional cache or export |
| [TMSL][archives] | Explicit `--model model.bim` | Internal dependencies and model DAX. Add consumers for field usage. | Optional cache or export |
| [Analysis Services backup][abf] | Explicit `--model Sales.abf` | Internal dependencies and model DAX. Add consumers for field usage. | Own catalog |
| [PBIX with a model][archives] | Name the `.pbix` or select it in a folder | Embedded report bindings, field usage and model DAX | Own catalog when saved with data |
| [PBIT template][archives] | Name the `.pbit` or select it in a folder | Embedded schema and report support the same checks as a project | Optional export |
| [Fetched project][fetch-tests] | Explicit [`fetch`](fetch.md), then scan its folder or use `--scan` | Partial if some definitions cannot be exported. Checks the downloaded model and the consumers listed in the generated config. | Definitions only. Supply an export. |

A model alone is enough for [`inventory`](inventory.md) and for internal
[`deps`](deps.md) paths. A model `scan` normally requires a consumer, even
with `--broken`. With no connected reports, or only empty reports created by
`stub-report`, it exits `2`. `--allow-no-reports` skips that model and exits
`0`. A skipped model has no unused-object verdict.

## How reports find their model

With `--model`, add a search directory or repeat `--report` for individual
items. To see which reports match, try this from the repository root.

```sh
ripbi scan --model "samples/AdventureWorks Sales.SemanticModel" --report samples/ --verbose
```

A directory search checks saved paths, sibling names and connection catalogs.
With `--model` alone, the search normally starts in the model's parent or
the enclosing app. An explicit report paired with `--model` is trusted.
Starting from a `.Report` instead uses the same-stem or sole sibling model
before consulting `definition.pbir`. Check name-only matches and exclusions
with `--verbose`. [Pairing rules](scan/overview.md#inputs-and-pairing)
explain how positional paths and configured lists change the search.
See the [discovery tests][discovery] for examples with multiple models.

## Include other consumers

Each row describes what one consumer contributes. **None supplies model
storage sizes.** For a report without a local model, use
[`report --allow-no-model`](report.md#inputs-and-pairing) to inspect written
fields. Usage and broken model bindings require the model. A standalone
RDL has its own local checks.

| Consumer | How to include it | Field usage | Broken references |
|---|---|---|---|
| [PBIR][pbir] or [legacy][legacy] `.Report` | Auto or explicit folder | Visuals, filters, sorts and supported phone layouts | Model bindings and referenced broken DAX. See [PBIR gaps](formats.md#pbir-known-gaps). |
| [Thin PBIX][archives] | Name the file with a single matching model nearby, or use `--model` and `--report` | Report fields with the paired model. A directory walk skips archives. | With the model only |
| [RDL alone][rdl] | Explicit `scan Invoice.rdl` | Local dataset fields, datasets and data sources only | Local missing fields and parameters, including filters |
| [RDL with a model][rdl] | Auto for matching semantic sources, or explicit `--report` | Partial. Static DAX and MDX dataset commands and supported query filters | Local checks. Query name misses alone do not flag broken model bindings. |
| [Excel][excel] | Explicit `--report` for each workbook | Partial. OLAP pivots, slicers, timelines, literal CUBE arguments and query tables | Partial. Stale pivot fields can break. Computed arguments can leave notices. |
| [Fabric or Rayfin app][apps] | Auto or explicit folder with `fabric.yaml`, `fabric.yml` or `rayfin/rayfin.yml` | Partial. Traced DAX, raw imports and supported bundles. Ambiguous source literals can keep possible matches. | Partial. A traced DAX query with a resolved field can expose another missing field. |
| [Snapshot builder][builders] | Auto in a recognized project or explicit builder folder | Partial. Static Node or Python query requests mapped to the model | Partial for traced DAX. Dynamic requests can leave notices. |
| [Fabric Data Agent][apps] | Auto or explicit agent folder, including `DataAgentV1.json` definitions | Partial. Draft and published table selections protect their fields. Instructions and examples provide possible usage. | Missing selections give coverage notices. No check of answers generated at runtime. |

### Excel workbooks

Directory discovery skips Excel. Supply each `.xlsx`, `.xlsm`, `.xltx` or
`.xltm` file separately. **Every OLAP connection in a supplied workbook
counts against the selected model.** Check multi-model workbooks first.
Binary `.xls`, `.xlsb` and `.xlt` files are unsupported. Macros, the workbook's
own Data Model and general formula evaluation are outside
[Excel coverage](formats.md#excel-workbooks).

```sh
ripbi scan --model Sales.SemanticModel --report Sales.Report --report Budget.xlsx
ripbi report Budget.xlsx --allow-no-model --fields
```

### Paginated reports

Try the included [Invoice fixture][invoice] from the repository root.
The first command reports four unused local declarations. The second
locates the missing `Invoices.Missing` field in a filter on line 22.
Both exit `1` because they found something to review.

```sh
ripbi scan crates/ripbi-cli/tests/fixtures/rdl/Invoice.rdl
ripbi scan crates/ripbi-cli/tests/fixtures/rdl/Invoice.rdl --broken
```

For model usage, run `ripbi scan --model Sales.SemanticModel --report Invoice.rdl`.
SQL and embedded data contribute only local report lineage. Dynamic field
access and missing shared definitions can leave gaps. See
[paginated reports](scan/overview.md#paginated-reports).

### Fetched consumers

[Fetch](fetch.md#scanning-a-fetched-folder) writes a model and an explicit
report list. Direct paginated reports, deployed Fabric apps and Data Agents
can be included when the service exposes their relations and definitions.
Check the manifest for unreadable items. `--verify` cross-checks report
listings, which cannot establish complete app or agent coverage. For
multi-model projects, review [app and agent attribution](scan/overview.md#fabric-apps-and-data-agents)
and [snapshot builder limitations](scan/queries.md#snapshot-builders).

## Optional evidence

| Input | How to add it | Effect on usage and breakage | Storage |
|---|---|---|---|
| [Query log][logs] | Explicit `--queries-from` with a CSV or JSON export | Partial. Observed DAX and MDX references and their dependencies count as used. Missing names do not produce broken bindings. | No |
| [Desktop cache][archives] | Auto at `.SemanticModel/.pbi/cache.abf` when present | No change | On-disk estimate |
| [PBIX with data or ABF][archives] | Explicit `--stats-from` | No change | On-disk estimate |
| [VertiPaq Analyzer export][vpax] | Explicit `--stats-from Sales.vpax` | No change | In-memory estimate |

A [query log](scan/queries.md#export-format-and-coverage) supplements a scan.
It cannot replace a required report. Check the time window, export limits and
model identity. Use `--queries-item` for a different name or a model ID.
A field absent from the log might still be used. In the Mini fixture, three
logged queries account for usage the report alone would miss.

```sh
ripbi scan crates/ripbi-cli/tests/fixtures/mini-pbip/Mini.pbip \
  --queries-from crates/ripbi-core/tests/fixtures/query-log/semantic-model-logs.csv \
  --summary
```

A PBIP normally commits definitions while the Desktop cache stays out of
Git. To see sizes in CI, attach a matching backup or export. Try this pair
from the repository root.

```sh
ripbi scan --model "samples/Revenue Opportunities.SemanticModel" \
  --report "samples/Revenue Opportunities.Report" \
  --stats-from "samples/Revenue Opportunities.pbix" --sort size --summary
```

Only tables, columns and relationships have size estimates. Renamed or
missing objects can lack sizes. Check stale or partial coverage warnings.
A PBIX or ABF **used as the model** already supplies its own catalog and
rejects `--stats-from`. See [storage precedence and limits](scan/storage.md#storage-sources-for-pbip-and-tmdl-models).

## When a file has something ripbi does not know

Check the matched reports and skip notices. `--strict` makes a parser skip
exit `2`. An intentionally excluded report for another model and a storage
warning do not trigger this gate. A clean run cannot establish coverage of
files you never supplied. See [known boundaries](scan/boundaries.md#known-boundaries)
and [source formats](formats.md).

## Upcoming coverage

The following options are under review and absent from 0.18.2.
[Expanded discovery](fetch.md#expanded-analysis) can follow downstream
semantic models and inspect selected workspaces for notebooks, user data
functions and dashboard links. Static code can contribute field usage.
A connection or dataset link alone supplies no field bindings or sizes.
[A workspace review](fetch.md#reviewing-a-workspace) runs separate scans
for multiple models. Check `ripbi fetch --help` for availability.

[project]: https://github.com/bgarcevic/ripbi/blob/v0.18.2/crates/ripbi-cli/tests/adventure_works.rs
[tmdl]: https://github.com/bgarcevic/ripbi/blob/v0.18.2/crates/ripbi-core/tests/tmdl_fixtures.rs
[archives]: https://github.com/bgarcevic/ripbi/blob/v0.18.2/crates/ripbi-cli/tests/archive_inputs.rs
[abf]: https://github.com/bgarcevic/ripbi/blob/v0.18.2/crates/ripbi-core/tests/abf_fixtures.rs
[discovery]: https://github.com/bgarcevic/ripbi/blob/v0.18.2/crates/ripbi-cli/tests/model_scan.rs
[fetch-tests]: https://github.com/bgarcevic/ripbi/blob/v0.18.2/crates/ripbi-cli/tests/fetch.rs
[pbir]: https://github.com/bgarcevic/ripbi/blob/v0.18.2/crates/ripbi-core/tests/pbir_fixtures.rs
[legacy]: https://github.com/bgarcevic/ripbi/blob/v0.18.2/crates/ripbi-core/tests/legacy_archives.rs
[rdl]: https://github.com/bgarcevic/ripbi/blob/v0.18.2/crates/ripbi-cli/tests/paginated.rs
[excel]: https://github.com/bgarcevic/ripbi/blob/v0.18.2/crates/ripbi-cli/tests/excel_workbooks.rs
[apps]: https://github.com/bgarcevic/ripbi/blob/v0.18.2/crates/ripbi-core/tests/fabric_app_fixtures.rs
[builders]: https://github.com/bgarcevic/ripbi/blob/v0.18.2/crates/ripbi-core/tests/snapshot_builders.rs
[invoice]: https://github.com/bgarcevic/ripbi/blob/v0.18.2/crates/ripbi-cli/tests/fixtures/rdl/Invoice.rdl
[logs]: https://github.com/bgarcevic/ripbi/blob/v0.18.2/crates/ripbi-core/tests/query_log_fixtures.rs
[vpax]: https://github.com/bgarcevic/ripbi/blob/v0.18.2/crates/ripbi-core/tests/vpax_fixtures.rs
