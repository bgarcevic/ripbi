# <img src="docs/media/ripbi-mark.svg" alt="" width="36" height="36"> ripbi

[![CI](https://github.com/bgarcevic/ripbi/actions/workflows/ci.yml/badge.svg)](https://github.com/bgarcevic/ripbi/actions/workflows/ci.yml)
[![crates.io](https://img.shields.io/crates/v/ripbi.svg)](https://crates.io/crates/ripbi)

ripbi helps you decide what you can clean up in a Power BI semantic model.
It reads the model and its reports, then shows which measures, columns, and
other objects the supplied reports use. You can also find broken visual
references and trace what would be affected by changing a measure.

Run it in a terminal, add it to a pull request, or explore the same results
in the desktop app. Local analysis works on Windows, macOS, and Linux and reads
model metadata and report definitions without opening Power BI Desktop.
[Desktop walkthrough](desktop-egui/README.md) · [User guide](https://bgarcevic.github.io/ripbi/)

## Install

Run this command on macOS or Linux.

```sh
curl -fsSL https://raw.githubusercontent.com/bgarcevic/ripbi/main/install.sh | sh
```

On Windows, run the installer in PowerShell.

```powershell
irm https://raw.githubusercontent.com/bgarcevic/ripbi/main/install.ps1 | iex
```

The installers verify the release checksums and put `ripbi` and its short
alias `rib` in your user's `.local/bin` directory. If you have Rust, you can
also run `cargo install ripbi`. For version pinning, script review, and
updates, see the [installation guide](https://bgarcevic.github.io/ripbi/installation.html).

For the desktop app on Apple silicon or Windows x64, use the
[one-line desktop installer](desktop-egui/README.md#run).

## Quickstart

Try a scan on the AdventureWorks sample from this repository.

```sh
git clone https://github.com/bgarcevic/ripbi.git
cd ripbi
ripbi scan "samples/AdventureWorks Sales.pbip"
```

Look at the report count first. This sample checks one report. Here are two
findings from its output.

```text
Measures (11)
  'Sales'[Average Sales per Order]
    ← nothing references it

Columns (28)
  'Customer'[City]
    ← only used by hierarchy 'Customer'[Geography] — hierarchy level (also unused)
```

The scan found no reference to **Average Sales per Order**. **City** does
have a reference, but it comes from a hierarchy the report never uses.
Both are candidates for review. Before removing either, include any other
reports or client queries that might use the same model.

![AdventureWorks scan summary showing 56 unused objects, grouped by object type and table](docs/media/scan.svg)

### Scan your own model

For a Power BI project, pass the `.pbip` file. For an embedded model, pass the
`.pbix` or `.pbit` file. ripbi can also read standalone `.abf` backups and
pair a thin report with a separate model.

```sh
ripbi scan "samples/AdventureWorks Sales.pbit"
ripbi scan "samples/Revenue Opportunities.pbix"
ripbi scan --model model.bim --report report.pbix
```

If several reports share a model, point `--report` at the directory that
contains them. ripbi searches its subdirectories for reports connected to the
chosen model. To check a single report instead, give its path directly.

```sh
ripbi scan --model "samples/AdventureWorks Sales.SemanticModel" --report samples/
ripbi scan --report "samples/AdventureWorks Sales.Report"
```

You can also run `ripbi scan` from the project directory. For paginated
reports (`.rdl`), scan the report alone to find unused dataset fields and
broken filters, or pair it with a model to trace DAX and MDX queries.
[Supported inputs](https://bgarcevic.github.io/ripbi/inputs.html) · [Model and report discovery](https://bgarcevic.github.io/ripbi/scan/overview.html)

## Check model and report best practices

Run `ripbi lint "samples/Revenue Opportunities.pbip"` or choose **Lint project** in the desktop app. **Essential** is the default. Its 22 checks include duplicate measures, mismatched relationship data types and visible drillthrough pages such as **Detail** in this sample. Choose **Minimal** for three checks, or **Full** for the complete Microsoft BPA and Fab Inspector catalogs plus ripbi’s checks for unused DAX variables, model-internal orphans and report page budgets. Add team rules in YAML or JSON, keep project exceptions in `ripbi.toml`, and export findings as JSON or SARIF. [Profiles and rule selection](https://bgarcevic.github.io/ripbi/lint.html)

## Gate pull requests on new findings

Use `--compare-root` to check what changed since a base commit. This lets a
team start reviewing new findings on a model that already has unused objects.

```sh
git worktree add ../base origin/main
ripbi scan --compare-root ../base
```

ripbi runs the same scan in both checkouts. Removing a visual can introduce
a finding if that visual was the last place using a measure. The comparison
also lists findings the branch fixed.

![A comparison flags the new Sales Target measure and identifies 56 findings that already existed on the base branch](docs/media/compare-root.svg)

The GitHub Action and Azure Pipelines template can prepare the base checkout
for a pull request. [CI setup](https://bgarcevic.github.io/ripbi/ci.html) ·
[GitHub Action](ci/github-action/) · [Azure Pipelines template](templates/ripbi-scan.yml)

## Exit codes

For `ripbi scan`, the status tells a script how the scan went.

| Code | What it means |
| --- | --- |
| `0` | The scan passed the checks you selected. |
| `1` | The scan finished and found something that fails those checks. The AdventureWorks quickstart returns this code. |
| `2` | ripbi could not complete the requested check. Read the error or, with `--strict`, the parser notices. |

Use `--broken` to check broken references, `--compare-root` to check new
findings, or `-q` for the exit code alone. [Scan reference](https://bgarcevic.github.io/ripbi/scan/overview.html#exit-codes)

## Seeing what ripbi sees

To inspect model objects, storage modes and relationship settings, run
[`ripbi inventory`](https://bgarcevic.github.io/ripbi/inventory.html).
It works with a model alone, including objects no report uses.

```sh
ripbi inventory "samples/AdventureWorks Sales.pbip" --type partition,relationship
```

To see which fields a visual uses, run `ripbi report`. Start at a page,
find the visual, and read the fields it uses for values, sorting, filters,
or formatting. The inventory also identifies references the model cannot
resolve, for example when someone renamed a column.

```sh
ripbi report "samples/AdventureWorks Sales.pbip"
```

In AdventureWorks, the donut chart on **Overview** uses the **Product**
table's **Category** column both to group and to sort its values. For a
script, use `--json` or `--plain`. [Report guide](https://bgarcevic.github.io/ripbi/report.html)

<a id="why-is-something-alive-what-goes-with-it"></a>

## What depends on a measure?

Before editing a measure, use `ripbi deps` to see the objects it reads.
Add `--impact` to follow the references the other way and see which measures
or report visuals depend on it. Use `--depth 1` for just the immediate
neighbors or `--graph` to draw the connections.

```sh
ripbi deps "'Sales'[Sales]" --model "samples/AdventureWorks Sales.SemanticModel"
ripbi deps "'Sales'[Sales]" --model "samples/AdventureWorks Sales.SemanticModel" --impact --depth 1
```

![Three report visuals use the Profit % measure on the Sales table](docs/media/deps.svg)

To explore a whole table, pass `--table Sales` in place of the measure.
[Dependency guide](https://bgarcevic.github.io/ripbi/deps.html)

## How can one table filter another?

Use `ripbi filter-paths` to see which relationships carry a filter from
one table to another. Each step names the columns at both ends, shows
the one or many side, and tells you which way the filter travels.

```sh
ripbi filter-paths --model "samples/AdventureWorks Sales.SemanticModel" --from Date --to Sales --include-inactive
```

In this sample, Date filters Sales by order date. The option also shows the
inactive due-date and ship-date relationships. To browse routes across the
whole model, use `ripbi filter-paths --long` or the desktop **Long paths
(3+ hops)** dropdown. Both list routes with three or more relationships,
longest first. [Command guide](https://bgarcevic.github.io/ripbi/filter-paths.html)

## Where is this used in the code?

Use `ripbi search` to find a function or column name in DAX and Power Query
expressions. It also searches row-level security filters and report-level
measures. By default it finds text regardless of case. Add `--regex` to
search for a pattern.

```sh
ripbi search DIVIDE --model "samples/AdventureWorks Sales.SemanticModel"
ripbi search "'Sales'[Sales Amount]" --model "samples/AdventureWorks Sales.SemanticModel" --type measure
ripbi search --regex "Table\.\w+" --model "samples/AdventureWorks Sales.SemanticModel" --m
```

To find model or report measures that repeat a DAX expression, run `ripbi lint`.
The **Duplicate measures** finding groups the matching names
with their shared formula so you can review whether to consolidate them.

## Desktop app (experimental)

Open a local model or fetch one from your Power BI tenant. Review the reports
to check, choose **Analyze model**, and select an object to see what references
it. Download the `ripbi-desktop` archive for your platform.
[Release downloads](https://github.com/bgarcevic/ripbi/releases/latest) · [Desktop walkthrough](desktop-egui/README.md)

![AdventureWorks walkthrough showing lint findings, rule coverage, the Essential profile, an unused measure, and the inactive ShipDateKey relationship](docs/media/ripbi-desktop.gif)

## Output

Use `--summary` for counts in the terminal, `--plain` for tab-separated
records, or `--json` for structured results. For a pull request, the same
scan can produce a Markdown summary, a SARIF file for code scanning, or
Azure DevOps annotations. [Scan reference](https://bgarcevic.github.io/ripbi/scan/overview.html) · [Project settings](https://bgarcevic.github.io/ripbi/config.html)

## Why I built ripbi

I liked Measure Killer and wanted a free tool I could run from a terminal,
in CI, or from an agent. In my test with a shared model and 14 connected
reports, the scan took a couple of seconds, compared with almost four minutes
in Measure Killer. Guided automated cleanup and tenant-wide scanning are goals
for the project.

## Contributing

Dev setup, workflow, and CI checks are in [CONTRIBUTING.md](CONTRIBUTING.md).

## License

Dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE).
The `samples/` are Microsoft's own sample projects (MIT) and are not covered by
ripbi's license.
