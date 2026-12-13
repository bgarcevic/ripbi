# Python API

Install with `pip install ripbi`, or `%pip install ripbi` in a notebook.
The [wheel](installation.md#python-and-fabric-notebooks) includes both the
Python module and the CLI.

## Inspect your first scan

Run this from a clone of the ripbi repository or substitute your own project
path. Check the reports and skip notices before using the findings.

```python
import ripbi

result = ripbi.scan("samples/AdventureWorks Sales.pbip")
print(result.data["reports"])
print(result.data["skips"]["notices"])

findings = result.findings_df()
print(findings["category"].value_counts())
```

The sample has one report, no skip notices and 56 unused objects.
`scan()` returns a result even when the CLI would exit 1. Use
`findings_df()` to get a pandas DataFrame, or read the [scan JSON](scan/json.md)
directly from `result.data`. If ripbi can't complete the request, it raises
[`ripbi.RipbiError`](#results-and-errors).

## Model and report paths

A PBIX with an embedded model supplies both the model and the report.
For a thin report, pass the model folder first and name the report with
`reports=`. Paths can be strings or `pathlib.Path` objects. For example,
here's how to read a model and a report from a Fabric lakehouse.

```python
from pathlib import Path

files = Path("/lakehouse/default/Files")
model = files / "Sales.SemanticModel"
overview = files / "Overview.Report"

result = ripbi.scan(model, reports=overview)
```

Use `reports=[overview, files / "Finance.Report"]` for several reports.
You can also pass a directory containing reports, such as `reports=files / "reports"`.
Include every report whose usage should count toward the scan.

## Functions and CLI coverage

| Python signature | CLI operation | Return value |
|---|---|---|
| `scan(path, *options, reports=())` | Analyze unused objects and selected findings | `ScanResult`. Use `.findings_df()` for findings or `.data["summary"]` for counts. |
| `deps(object_name, *options, model=None, reports=())` | Trace dependencies or impact for a named object | `Result`. Use `.frame("edges")` for graph edges. |
| `search(pattern, *options, model=None, reports=(), regex=False, case_sensitive=False)` | Find matching lines in DAX and Power Query | `Result`. Use `.frame("hits")` for one row per matching line, including the owner, text, line, and column. |
| `filter_paths(from_table=None, to_table=None, *, model=None, long=False, include_inactive=False, limit=None, offset=None)` | Follow filter propagation through model relationships | `Result`. Each entry in `.data["paths"]` is an ordered list of relationship steps. |
| `report(path, *options, reports=())` | Inventory report pages, visuals and fields | `Result`. Use `.frame("reports")` for one row per report, with nested pages. |
| `lint(path, *options, reports=())` | Run lint rules on a project | `Result`. Use `.frame("findings")` for rule findings. |
| `scan_fabric(link, *, allow_incomplete=False)` | Fetch a published model and its consumer reports, then scan | `ScanResult`. Accepts a Fabric model or report link and uses the notebook identity. Temporary downloads are removed when the call finishes. |

The local helpers run with JSON output and prompting disabled. Functions with
`*options` accept compatible CLI flags as extra positional arguments, one argument per token.
For example, to select measures or trace upstream dependencies:

```python
measures = ripbi.scan(model, "--type", "measure", reports=overview).findings_df()
edges = ripbi.deps("'Sales'[Total]", "--dependencies", model=model, reports=overview).frame("edges")
```

### Search expressions and trace filter paths

Search is literal and case-insensitive by default. Set `regex=True` to use a
regular expression. Supply `reports=` to include report-level measures.

```python
hits = ripbi.search("DIVIDE(", model=model).frame("hits")
dax_hits = ripbi.search(r"DIVIDE\s*\(", "--dax", model=model, regex=True).frame("hits")
```

Pass two table names in filter-flow order, or use `long=True` to list routes
of three or more hops across the model. Both modes use active relationships
by default. Use `include_inactive=True` to include potential routes.
An empty query result contains an empty list. Ranked results support
`limit` and `offset` and expose `has_more` for pagination.

```python
routes = ripbi.filter_paths("Category", "Sales", model=model).data["paths"]
page = ripbi.filter_paths(model=model, long=True, limit=5, offset=0)
```

### Other CLI operations

Use the bundled executable for `stub-report`,
standalone `fetch` (including keeping the downloaded definitions), `update`,
lint management subcommands, and output modes such as `--plain` or `--sarif`.
For a pip installation, upgrade the CLI and wrapper together with
`pip install --upgrade ripbi`. Run `ripbi --help` or `ripbi COMMAND --help`
for the complete CLI surface.

## Results and errors

- `Result.data` is the complete parsed JSON dictionary, including `schema_version`.
- `Result.frame(section)` converts a top-level array of records to a pandas DataFrame. Nested fields keep their list or dictionary values. An unknown section raises `KeyError`, and a section that is not an array raises `ValueError`.
- `ScanResult` extends `Result`. Its `findings_df()` method combines unused objects, broken bindings, broken artifacts, and actionable auto date/time rows. The `category` column identifies the source section. Duplicate-measure groups are available separately through `.frame("duplicates")`.
- `scan` and `lint` return findings even when the CLI uses exit code 1. Catch `ripbi.RipbiError` for CLI failures, missing output, or incompatible JSON. A skipped scan with no JSON also raises this exception.
- `scan_fabric` defaults to requiring complete report coverage. Pass `allow_incomplete=True` to scan the readable reports when some are inaccessible. Objects used only in omitted reports may then appear unused.
