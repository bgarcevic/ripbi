# `ripbi fetch`: download a shared model and its connected reports

If a semantic model lives in a shared workspace, opening one local report can
miss other reports that use the same fields. `ripbi fetch` finds reports tied
to the model across workspaces and tells you which ones you can download.

If you use Azure CLI, sign in and preview the download first. Replace the
example URL with a model or report link from the Power BI service.

```sh
az login
ripbi fetch --dry-run "https://app.powerbi.com/groups/<workspace>/datasets/<model>/details"
```

Read the list of downloadable and inaccessible reports. To download the
definitions and scan them together, rerun with `--scan` in place of
`--dry-run`. To inspect them first, omit both flags. ripbi prints the folder
it wrote, where you can run `ripbi scan` later.

**Check what the download left out.** The default scope covers direct
consumers. A downstream model can have its own reports. Preview those and
other workspace consumers with [expanded analysis](#expanded-analysis)
before using the results for cleanup.

<!-- Maintainers: src/fetch.rs, src/fetch/ and crates/ripbi-service implement this contract. -->

## Inputs

```
ripbi fetch [LINK] [flags]
```

The model is resolved from, in order:

- `LINK`, a portal link to a semantic model
  (`…/groups/<ws>/datasets/<id>/details`, `…/semanticmodels/<id>`) or to a report
  (`…/groups/<ws>/reports/<id>/…`). A report link fetches the model that report is
  bound to. `My workspace` links (`/groups/me/`) are not supported.
- `--workspace NAME|ID` and `--model NAME|ID`. Names match case-insensitively; an id
  always works. `--model` without `--workspace` searches every workspace you can see
  and refuses, listing the candidates, when more than one model matches.
- On an interactive terminal, a picker for whatever is missing: a workspace, then a
  model. Type to filter the list (fuzzy, case-insensitive), move with the arrow keys,
  Enter to choose, Esc to cancel. When stderr is not a terminal, the picker is a
  numbered list answered on stdin. `--no-input` (or a non-interactive stdin) turns
  the pickers into an error with a hint.

## Signing in

`fetch` never asks for a password and has no app registration of its own. Tokens
come from, in order (`--auth auto`, the default):

| Source | Set up | `--auth` |
|---|---|---|
| A token in the environment | `RIPBI_FABRIC_TOKEN` (Fabric API audience); optional `RIPBI_POWERBI_TOKEN` (Power BI API audience) | `env` |
| A service principal | `AZURE_TENANT_ID`, `AZURE_CLIENT_ID`, `AZURE_CLIENT_SECRET` (optional `AZURE_AUTHORITY_HOST`) | `sp` |
| The Azure CLI | `az login`; ripbi runs `az account get-access-token` | `az` |

A service principal also needs the tenant setting *Service principals can use Fabric
APIs* and a workspace role (see below). Tokens are held in memory only: they never
reach a log line, an error message, or disk, and they are only ever sent to the
Fabric and Power BI API hosts. The first stderr line names the source and the tenant:
`· Signed in via Azure CLI (tenant …)`.

## The forecast

The forecast lists the reports ripbi discovered. Your workspace role helps
predict which definitions you can export. Look for **Admin**, **Member** or
**Contributor** access. A Viewer can see a report but can't export it.

```
Sales · Data · 34 downstream reports (+34 app copies skipped)
  ✓ 17 downloadable   Marketing (9), HR (7), Finance (1)
  ✗ 17 not readable   Operations (17, viewer)
  · 2 other downstream items not scanned: 2 Dashboard
Scan will be incomplete: 17 reports can't be read.
```

- The forecast can include reports in workspaces you cannot open. Check the
  **not readable** count to see where you may need help from a workspace owner.
- **Fabric code apps** listed as direct `AppBackend` consumers use the
  [item definition endpoint](https://learn.microsoft.com/en-us/rest/api/fabric/core/items/get-item-definition).
  The fetch stores their definitions under `reports/<workspace>/<name>.FabricApp`
  and marks the corresponding manifest report with `"fabric_app": true`.
  Some deployments expose only a generated `<app>_connector` function with
  a weak association to the model. In that case ripbi lists apps in the
  function's workspace. It requests a definition only for a unique matching
  name, treating spaces and hyphens as underscores. Before saving the app,
  ripbi checks that a semantic model connector in `rayfin.yml` names both the
  model and its workspace by ID. A failed check marks the fetch incomplete.
  Missing or ambiguous candidates produce a note. Renamed items can escape
  discovery.
  Access failures follow the same incomplete-download rules as other reports.
  A completed download says nothing about dynamic code or apps absent from
  downstream relations. The workspace report listing used by `--verify`
  cannot verify app coverage. Supply missing local projects with `--report`.
- **Fabric Data Agents** listed as direct `DataAgent` consumers use the
  [Data Agent definition endpoint](https://learn.microsoft.com/en-us/rest/api/fabric/dataagent/items/get-data-agent-definition).
  The fetched project stores each definition under
  `reports/<workspace>/<name>.DataAgent` with `"data_agent": true` in the
  manifest. A report listing cannot establish complete agent coverage.
  Supply local definitions with `--report` for agents missing from lineage.
- **Org-app copies** are skipped: every report published in an app comes back twice,
  and the app copy can never be exported. Copies are told apart by the workspace's
  report listing, or, in a workspace you cannot list, by the org-app listings you can
  see; when neither works, a note says that a name appearing twice is likely a copy.
- Paginated reports with a direct relation to the selected model are downloaded as RDL.
  The generated config names the RDL file and the manifest retains the relation.
- By default dashboards, other models, and reports bound to a model
  downstream of this one are counted in the `·` line and recorded in the manifest,
  but not downloaded.
- `--verify` cross-checks the list against every workspace's own report listing (the
  relations API is beta) and prints any difference as a `!` note. Paginated report coverage
  relies on direct relations because workspace listings omit their dataset IDs.

If the model itself is not exportable, `fetch` stops with exit `2`. If some reports
are not, an interactive run asks `Continue with the readable reports? [y/N]`; a
non-interactive one refuses with exit `2` unless `--allow-incomplete` is given.

## Reviewing a workspace

Select the root workspace explicitly. You can list the roots before
exporting anything and use a model ID to distinguish duplicate names.

```sh
ripbi fetch --workspace Finance --all-models --dry-run
ripbi fetch --workspace Finance --all-models --model-filter 'Sales*' --dry-run --json
ripbi fetch --workspace Finance --all-models --model-filter 'Sales*' --scan --strict --json -o reviews > finance.json
```

Repeat `--model-filter` to combine model IDs and case-insensitive name
patterns (`*` for any sequence, `?` for one character). Each model appears
once. An empty workspace returns a successful empty review. An explicit
filter that matches nothing gives an error. The preview needs the workspace
and model listings only. It writes no files and starts no exports.

This uses the normal workspace access and report permissions for each
model. It needs no tenant administrator scan. Use `--inventory` or
`--include-downstream` to widen consumer coverage for those roots.
A review processes one model at a time, follows service throttling, and
reuses successful listings and definitions in a bounded in-memory cache
that expires when the review ends.

### Results and CI

The review writes `<out>/<workspace-id>/workspace.json`. The output parent
defaults to `ripbi-workspaces`. Each model has its own `<model-id>/` project
there. With `--json`, stdout carries the same version 1 summary, suitable for
a notebook or a CI artifact. Forecasts go to stderr. For example, read the
file from the previous command in Python.

```python
import json
from pathlib import Path

review = json.loads(Path("finance.json").read_text())
folder = Path(review["index"]).parent
for model in review["models"]:
    print(model["name"], model["id"], model["status"], model["gaps"])
    if model["detail"]:
        details = json.loads((folder / model["detail"]).read_text())
        print(details["summary"]["unused"])
```

- `totals` counts selected and scanned models, models without reports,
  failures, models with gaps and the combined unused and broken findings.
  Broken counts include report bindings and model artifacts.
- Each `models` row carries its name, ID, status, counts, gaps, error and
  relative paths to the manifest and scan JSON when available. `planned`,
  `no_reports` and `failed` rows have null finding counts. A failed rerun never
  links to an old scan. Inspect the current index before opening older files.
- A readable model still gets its own results when another fails. As with
  a single fetch, `--allow-incomplete` accepts missing reports. Check the
  resulting gaps. `--strict` makes coverage gaps, including models without
  reports, fail the review.
- Exit 2 (`incomplete`) takes precedence for a model failure or strict coverage
  gap. Otherwise any unused or broken finding gives exit 1 (`findings`).
  Exit 0 (`clean`) means no gating findings. Invalid selections or a failed
  workspace lookup also return 2 before a review is available.

## Expanded analysis

Start with the model's downstream relations. Add an independent inventory
when something you expect is missing from those relations.

```sh
ripbi fetch --workspace Data --model Sales --include-downstream --dry-run
ripbi fetch --workspace Data --model Sales --inventory --inventory-workspace Marketing --dry-run
ripbi fetch --workspace Data --model Sales --inventory --inventory-workspace Marketing --scan --strict --json > scan.json
```

- `--include-downstream` follows the transitive relations returned for the
  chosen model, including consumers in other workspaces.
- `--inventory` also lists the model workspace. Repeat `--inventory-workspace
  NAME|ID` to include additional workspaces. Each extra workspace implies both
  options. Only those workspaces and the model workspace are inventoried.
  Listing the same workspace twice adds no consumers. `--verify` remains a
  separate report cross-check.
- A dry run lists the scope, candidates, and known access gaps. It reads
  listings and connection metadata without exporting definitions or writing
  a project. Inventory can require a source lookup per model and, during download,
  a definition or tile lookup per candidate.

### What counts as evidence

Reports match by workspace, item and bound model IDs. A conflicting exported
model ID prevents the report from entering the scan. Independent discovery
checks Analysis Services connections by ID or a unique model name within the
workspace identified by the Power BI server. Renamed remote fields can match
through [source lineage tags](https://learn.microsoft.com/en-us/analysis-services/tom/lineage-tags-for-power-bi-semantic-models).
When tags are absent, external measure declarations and remote source column
names can provide fallback identities. The scan follows authored DAX and
visual references through those mappings. A connection by itself protects
no fields. Multiple possible matches require review.

[Notebooks](https://learn.microsoft.com/en-us/rest/api/fabric/articles/item-management/definitions/notebook-definition)
and [User Data Functions](https://learn.microsoft.com/en-us/rest/api/fabric/articles/item-management/definitions/user-data-function-definition)
are inspected as text. ripbi reads Python, ipynb code cells and DAX, including
literal SemPy calls such as `fabric.evaluate_dax`, `evaluate_measure`,
`read_table` and common Execute Queries request bodies. It never runs code.
Generated app connectors can identify a candidate app without supplying
fields. A dashboard tile that links to a known report points to its existing
coverage. A dataset link alone leaves the tile unresolved.

### Access and limits

Use credentials for both Fabric and Power BI. For delegated access, check
[workspace listing](https://learn.microsoft.com/en-us/rest/api/fabric/core/items/list-items)
(`Workspace.Read.All`), report listing (`Report.Read.All`),
[dataset sources](https://learn.microsoft.com/en-us/rest/api/power-bi/datasets/get-datasources-in-group)
(`Dataset.Read.All` and write permission on the dataset), and
[dashboard tiles](https://learn.microsoft.com/en-us/rest/api/power-bi/dashboards/get-tiles-in-group)
(`Dashboard.Read.All`). Definition exports also require access to the item.
An unsupported format, a denied listing, a dynamic expression, or a missing
intermediate model can leave a gap. Access filtering, custom Python wrappers,
other languages, unsupported workspace types, and consumers outside the
selected scope can still hide uses.

The optional `analysis` object in `.ripbi/source.json` records the inspected
scope and per-item evidence. The top-level `complete` flag describes report
downloads. `analysis.complete` describes known gaps in the inspected
consumers. Check both. The project saves typed field references for the
offline scan and discards the extra model and code definitions. Refresh with
`fetch` when the service changes. Reviewing the saved evidence requires no
connection. Run `ripbi scan` in the fetched project to see each item's
confirmed and possible field references. In desktop, open **Scan coverage**
and expand a workspace consumer to review its fields and dependency paths.
See [scan JSON](scan/json.md#workspace-consumers).

`--scan --json` writes only the scan JSON to stdout. Add `--strict` to return
exit code 2 on a coverage gap, including an accepted partial download. Possible
fields and the objects they need stay out of removal suggestions.

## Downloading

The model and report definitions download in parallel. On a terminal, the
progress line shows how many definitions have arrived. ripbi checks the first
export results after one second, then increases the wait up to the service's
suggested interval. When the service throttles requests, ripbi waits for the
`Retry-After` interval.

Workspace roles predict whether an export will succeed. Item-level permissions
can still prevent a download. If a report expected to be readable returns
`404`, ripbi records it as `no_access` in the manifest. A partial set needs
interactive confirmation or `--allow-incomplete` to succeed.

## The folder

```
<out>/                                # -o DIR, else ./<model name>
  ripbi.toml                          # target + explicit report list
  .ripbi/source.json                  # provenance and completeness
  <Model>.SemanticModel/              # TMDL, definition.pbism, .platform
  reports/<Workspace>/<Report>.Report/
  reports/<Workspace>/<Report>.PaginatedReport/<Report>.rdl
```

- Names are made safe for every OS (`/ \ : * ? " < > |` become `_`); two reports with
  the same name in one workspace get the first block of their id appended.
- TMDL file names keep the service's escaping (`Yes%2FNo.tmdl`).
- `StaticResources/` (images, themes, custom visual packages) is not downloaded: a
  scan never reads it. Open the report from the service, not from this folder.
- Part paths come from the service and are checked before writing: one that could
  leave its item folder fails that item.
- `ripbi.toml` starts with `# Written by \`ripbi fetch\``. A re-fetch rewrites it; a
  `ripbi.toml` without that line is kept, with a note.

The output directory must be empty, or an earlier fetch of the same model, in which
case its model folder and `reports/` are replaced and everything else is left alone.
Anything else is refused with exit `2`; `--force` writes into it anyway, replacing
only those same two folders.

## `.ripbi/source.json`

```json
{
  "schema_version": 1,
  "generator": "ripbi 0.10.0",
  "fetched_at": "2026-10-20T10:10:45Z",
  "tenant_id": "…",
  "model": { "id": "…", "name": "Sales", "workspace_id": "…", "workspace_name": "Data",
             "path": "Sales.SemanticModel" },
  "complete": false,
  "reports": [
    { "id": "…", "name": "Prices", "workspace_id": "…", "workspace_name": "Marketing",
      "status": "downloaded", "path": "reports/Marketing/Prices.Report" },
    { "id": "…", "name": "Rota", "workspace_id": "…", "workspace_name": "Operations",
      "status": "viewer" }
  ],
  "app_copies": [ { "id": "…", "name": "Prices", "type": "Report", "workspace_id": "…", "workspace_name": "Marketing" } ],
  "other_items": [ { "id": "…", "name": "Overview", "type": "Dashboard", "workspace_id": "…", "workspace_name": "Marketing" } ],
  "relations": [ { "item_id": "…", "depends_on": "…", "type": "Association" } ],
  "verification": null,
  "notes": []
}
```

`status` is `downloaded`, `viewer`, `no_access` (not a member, or the export answered
`404`), or `failed` (with `http_status` and `error` when known). `complete` is `true`
only when every report is `downloaded`. `verification` holds the `--verify` result:
`workspaces_checked`, `only_in_listing`, `only_in_downstream`, `failures`.

## Scanning a fetched folder

Run `ripbi scan` from inside the folder: `ripbi.toml` names the model and every
report, so nothing is discovered or paired by name. When `source.json` lists reports
that could not be fetched, the scan emits an `incomplete_report_set` skip notice
naming them — so `--strict` fails on an incomplete set, like any other skip notice
(see [JSON output](scan/json.md)).

## Streams

The forecast, notes, the download ticker (on a terminal), and the summary go to
stderr. stdout carries one line: the output folder, as you would type it. `-q` prints
nothing. With `--scan`, the scan's own output follows on the same streams.

## Exit codes

| Code | Meaning |
|---|---|
| `0` | Fetched (or forecast, with `--dry-run`), including an incomplete set that `--allow-incomplete` or the prompt accepted |
| `2` | Usage, sign-in, network, or permission error; an incomplete set not accepted; a declined prompt |

With `--scan`, a successful single-model fetch returns the scan's exit code.
For `--all-models`, see [workspace results](#results-and-ci).
