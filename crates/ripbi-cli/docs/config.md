# `ripbi.toml`

Put a `ripbi.toml` in your project to reuse the same model and reports on
every run. For example, this is enough to run `ripbi scan` from the root of
the sample repository:

```toml
target = "samples/AdventureWorks Sales.SemanticModel"
reports = ["samples/AdventureWorks Sales.Report"]
```

ripbi looks in the current directory, then its parents, and uses the nearest
configuration file. Relative paths start at the directory containing that file.
Command-line flags take precedence. An unknown key produces an error.

Lint accepts the same project target and reports. Put rule packs, severities, thresholds and lint ignores under `[lint]`. [Lint settings and examples](lint.md#save-team-settings)

## Optional settings

Add the following entries only when they apply to your project. The filenames
illustrate where to put your own exports and app folders.

```toml
queries_from = "exports/semantic-model-logs.csv"
queries_item = "AdventureWorks Sales"

[scan]
ignore = ["'*Time Intelligence'[*]", "*Legacy*"]
stats_from = "exports/AdventureWorks Sales.abf"
external_consumers = "none"

[apps]
"apps/sales-dashboard" = "models/Sales.SemanticModel"
```

## Settings reference

| Key | Flag it stands in for | Read by |
|---|---|---|
| `target` | Project path or `--model` | `scan`, `deps`, `report`, `search`, `inventory`, `filter-paths`, `lint` |
| `reports` | `--report` | `scan`, `deps`, `report`, `search`, `lint` |
| `queries_from` | `--queries-from` | `scan`, `deps` |
| `queries_item` | `--queries-item` | `scan`, `deps` |
| `[scan].ignore` | — | `scan` |
| `[scan].stats_from` | `--stats-from` | `scan` |
| `[scan].external_consumers` | — | `scan` |
| `[apps]` | — | `scan`, `deps`, `report`, `search`, `lint` |
| `[lint]` | `--pack`, `--fail-on`, `--ignore-rule` and saved rule and model settings | `lint` |

For commands that accept reports, see [how ripbi pairs inputs](scan/overview.md#inputs-and-pairing). Pass `--model` to override `target`, or `--report` to replace the configured report list.

`stats_from` is the config form of `--stats-from` (see [Storage sizes](scan/storage.md)):
a path resolved against the file's directory, or `none` to turn off
`.pbi/cache.abf` auto-detection. The flag replaces it. It is ignored when the
scanned model carries its own storage catalog (a PBIX or `.abf`).

`reports` may list Excel workbooks (`.xlsx`, `.xlsm`) beside report folders; their
pivots and CUBE formulas then count as consumers, as with `--report book.xlsx`.

`external_consumers = "none"` says nothing outside the scanned reports reads the
model — no thin reports in other workspaces, Analyze in Excel, or XMLA clients — and
drops the check-before-removing hint a scan with findings prints under its verdict.
It changes no finding and no exit code. `none` is the only value.

`[apps]` pairs Fabric apps and Data Agents with models during discovery.
Each key is a consumer folder and each value is a model path or a list of paths.
Paths are relative to the config file. Without a mapping, ripbi looks for a manifest item ID
matching the fetched model or a Fabric model key or Rayfin semantic-model connector
name matching the local model name (see
[inputs and pairing](scan/overview.md#inputs-and-pairing)). Apps without a
declared model can also match by query metadata. An explicit mapping restricts
discovery to the listed models.

`queries_from` is the config form of `--queries-from`, resolved against the file's
directory; it sits at the top level because `deps` reads it too. `queries_item` picks
the log's model by name or `ItemId` GUID. The flags replace both (see
[Logged queries](scan/queries.md)).

`ignore` patterns are case-insensitive globs where `*` matches any run of characters
and `?` exactly one; everything else (quotes and brackets included — they appear in
display ids) is literal. A pattern matches a finding when it matches the full display
id (`'Sales'[Draft Amount]`) or the bare object name; for a broken binding it matches
the written reference whole (`'Sales'[Color]` — a binding has no bare name of its own).
For a stale bookmark, both forms use its author-facing `displayName` when present,
falling back to its source object name.
Suppressed findings are excluded
from the output and the exit code, and counted in `summary.ignored`. The suppression
applies before type selection: an object matched by both is simply gone. The auto
date/time machinery can be silenced wholesale this way — see the recipe at the end of
[Human output](scan/human-output.md). For an object that is unused on purpose, prefer
a [`ripbi_keep` annotation](scan/keep.md). `deps` never applies `ignore`: a dependency
view shows what the graph says, ignored or not.
