<img src="media/ripbi-mark.svg" alt="ripbi" width="64" height="64">

# Review Power BI changes with ripbi

ripbi is a free, open-source analyzer for Power BI models and reports. Find
unused objects, catch broken references and check your team's rules in CI.
If a chart uses a measure, ripbi follows the measure's DAX to the other
measures and columns it needs.

## Try your first scan

- **Without installing anything**, [explore a sample scan](example.md).
  See why a single client query can change which fields look unused.
- **In a terminal**, [install ripbi](installation.md) and run
  `ripbi scan "Sales.pbip"` with your own project filename.
- **In the [desktop app](desktop.md)**, open a model, review **Reports to check**
  and choose **Analyze model**.

Local analysis works on Windows, macOS and Linux without starting Power BI
Desktop. Check the report count first. If you expected more reports or a
finding surprises you, [troubleshoot the scan](troubleshooting.md).

![A scan of the AdventureWorks sample finds 56 unused objects among 130 model objects.](media/scan.svg)

| What would you like to do? | Where to start |
|---|---|
| Decide whether you can remove a field | [Review a model for cleanup](cleanup.md) and [see what counts as unused](unused.md) |
| See which visuals use a field or which measures depend on it | [Inspect a report](report.md) or [trace an object's dependencies](deps.md) |
| Check storage modes or relationship settings | [Inspect model objects](inventory.md) |
| Understand how a filter travels between tables | [Trace filter paths](filter-paths.md) |
| Find a calculation in DAX or Power Query | [Search expressions](search.md) |
| Include reports from a workspace | [Fetch a model and its downstream reports](fetch.md) |
| Catch new findings in pull requests | [Set up a CI check](ci.md) |
| Apply team rules to a model and its reports | [Configure lint checks](lint.md) |
| Give a script or AI agent structured evidence | [Read the scan JSON](scan/json.md) or [use Python](python-api.md) |

See [supported inputs](inputs.md) for Power BI projects, standalone model files,
and other consumers such as Excel workbooks. The [scan reference](scan/overview.md)
covers flags and output formats. The [graph rules](graph.md) explain how the
analyzer decides which objects to keep.

To measure local scan times on your machine, [run the benchmarks](benchmarks.md)
with the sample projects.

This guide follows the [main branch](https://github.com/bgarcevic/ripbi/commits/main).
Some features may be newer than your installed release.
