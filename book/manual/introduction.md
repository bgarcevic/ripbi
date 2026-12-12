<img src="media/ripbi-mark.svg" alt="ripbi" width="64" height="64">

# Introduction

Which measures and columns do your Power BI reports still use? ripbi reads a
semantic model alongside its reports. If a chart uses a measure, ripbi follows
the measure's DAX to the other measures and columns it needs. It lists objects
it cannot reach so you can review them before changing the model.

You can run a scan locally on Windows, macOS, or Linux, without starting Power BI
Desktop. [Install the CLI and try the AdventureWorks sample](installation.md), or
[open the desktop app](desktop.md)
to select a model, see which reports were checked, and inspect a finding.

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

See [supported inputs](inputs.md) for Power BI projects, standalone model files,
and other consumers such as Excel workbooks. The [scan reference](scan/overview.md)
covers flags and output formats. The [graph rules](graph.md) explain how the
analyzer decides which objects to keep.

This guide follows the [main branch](https://github.com/bgarcevic/ripbi/commits/main).
Some features may be newer than your installed release.
