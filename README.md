# <img src="docs/media/ripbi-mark.svg" alt="" width="36" height="36"> ripbi

[![CI](https://github.com/bgarcevic/ripbi/actions/workflows/ci.yml/badge.svg)](https://github.com/bgarcevic/ripbi/actions/workflows/ci.yml)
[![crates.io](https://img.shields.io/crates/v/ripbi.svg)](https://crates.io/crates/ripbi)

Static analysis, linting, and tree-shaking for Power BI semantic models and DAX.

Docs: [bgarcevic.github.io/ripbi](https://bgarcevic.github.io/ripbi/).

![ripbi scan --summary on the AdventureWorks sample: 130 objects, 74 reachable, 56 unused, with per-type counts and the worst tables](docs/media/scan.svg)

I created ripbi because I liked Measure Killer, but I was looking for an
agent-friendly, free, fast tool to scan semantic models and the connected
reports to identify potentially unused semantic model objects. I tested it on a
shared semantic model with 14 connected reports, and it's 99% faster than
Measure Killer, reducing processing time from almost 4 minutes to a couple of
seconds.

It works without opening the reports or semantic models, so it can run as part
of a CI pipeline. It's also cross-platform, with no dependency on Power BI
Desktop or similar.

It reads local PBIP projects, TMSL `model.bim` files, PBIT templates, PBIX
files (the embedded model is decoded from its compressed `DataModel`; only
metadata is read, never the data), and standalone `.abf` backups. A thin PBIX
report pairs with a separate model. Paginated reports (`.rdl`) can be scanned alone for
unused dataset fields and broken filters, or paired with a model to trace DAX and MDX queries. I plan to implement guided
automated cleanup and tenant scanning.

## Install

macOS and Linux:

```sh
curl -fsSL https://raw.githubusercontent.com/bgarcevic/ripbi/main/install.sh | sh
```

Windows (PowerShell):

```powershell
irm https://raw.githubusercontent.com/bgarcevic/ripbi/main/install.ps1 | iex
```

Both scripts verify the download against the release's sha256 checksums and
install the binary into `~/.local/bin` as both `ripbi` and its short alias
`rib` — the two names are the same tool, so `rib scan` works anywhere
`ripbi scan` does. Or `cargo install ripbi`.

## Quickstart

Clone the repository to get the sample projects, then scan one:

```sh
git clone https://github.com/bgarcevic/ripbi.git
cd ripbi
ripbi scan "samples/AdventureWorks Sales.pbip"
ripbi scan "samples/AdventureWorks Sales.pbit"
ripbi scan "samples/Revenue Opportunities.pbix"
ripbi scan --model model.bim --report report.pbix
```

Output from the committed AdventureWorks sample (trimmed):

```text
AdventureWorks Sales.SemanticModel · 1 report

Measures (11)
  'Sales'[Average Sales per Order]
    ← nothing references it
Columns (28)
  'Customer'[City]
    ← only used by hierarchy 'Customer'[Geography] — hierarchy level (also unused)
  …

✗ 56 unused objects   74 of 130 reachable from 51 roots
  check thin reports, Excel and XMLA clients before removing; ripbi can't see them
```

The last line is the verdict: how many objects are unused, and how many of the
model's objects the reports reach. Each finding says why it is dead: nothing references it,
or its only consumer is itself unused. Broken report bindings surface too
(issue #60): a visual whose field no longer resolves in the model — the
renamed column, the broken measure — is reported with its page, visual, and
reason. `--broken` scopes a run to breakage alone so CI can gate on it
separately from unused findings.

`ripbi scan` discovers the project itself: pass a `.pbip` file, a project
folder, a `.SemanticModel`, or a `.Report`, or nothing to scan the current
directory. A `.Report` pairs with its model by stem sibling (`X.Report` beside
`X.SemanticModel`), sole model sibling, its `definition.pbir` path — or, for a
thin report bound by connection, the dataset name, when exactly one sibling
model's stem or display name carries it. A model-less `.pbip` project pairs
with the model its report names, the same way.

To scan one named model against every report bound to it, pass `--model`
(a `.SemanticModel` folder or the project's `.pbip`); each `--report` folder is
searched recursively for reports bound to that model:

```sh
ripbi scan --model "samples/AdventureWorks Sales.SemanticModel" --report samples/
```

The same search works without the flag when the path already names a semantic
model — `ripbi scan "samples/AdventureWorks Sales.SemanticModel" --report samples/`
walks plain `--report` folders exactly like `--model` mode. With `--report`
alone, the model is derived from the named reports' pairing and exactly those
reports are scanned:

```sh
ripbi scan --report "samples/AdventureWorks Sales.Report"
```

## Gate pull requests on new findings

A long-lived model can have hundreds of findings, so a gate on "anything
unused" is red from day one. `--compare-root` reruns the same scan in another
checkout, such as the pull request's base branch, and reports and fails only
on what the change introduces:

![A branch adds a Sales Target measure; rib scan --compare-root ../base reports only that measure as unused, with 56 findings already in the base](docs/media/compare-root.svg)

```sh
git worktree add ../base origin/main
ripbi scan --compare-root ../base
```

Every connected report is compared on both sides, so a report change that
orphans a measure counts too. Findings gone since the base are listed as fixed.
ripbi only compares folders; the pipeline supplies the other checkout.

In CI, the [GitHub Action](ci/github-action/) (`uses: bgarcevic/ripbi-action@v1`)
and the [Azure Pipelines template](templates/ripbi-scan.yml) do this on every
pull request; see [CI in five minutes](https://bgarcevic.github.io/ripbi/ci.html).

## Exit codes

| Code | Meaning |
|------|---------|
| `0`  | Nothing unused |
| `1`  | Unused objects found |
| `2`  | Error (bad path, ingestion failure, …) |

```sh
ripbi scan "samples/AdventureWorks Sales.pbip" -q   # no output; exit code only
```

For version pinning, script review, source builds, and updates, see the
[installation guide](https://bgarcevic.github.io/ripbi/installation.html).

## Seeing what ripbi sees

When a scan result looks wrong — "why is this measure live?" — `ripbi report`
prints the ingested report as data: pages → visuals → fields, with each
visual's type, the fields it binds (and through which well, sort, or
formatting rule), its filters, and any bindings that resolve to nothing in the
model:

```sh
ripbi report "samples/AdventureWorks Sales.pbip"
```

```text
AdventureWorks Sales — 1 page, 17 visuals
  Pages
    └── Overview (ReportSection) — 17 visuals
        ├── 11a03bbd46fd39147235 — donutChart
        │     Category   column 'Product'[Category]
        │     Y          measure 'Sales'[Cost] (inactive)
        │     sort       column 'Product'[Category]
        └── 3a1aeaede6fc79fe5066 — pivotTable
              Rows       hierarchy 'Product'[Products] level 'Category'
              …
```

`--json` (schema_version 1) and `--plain` (one tab-separated record per line)
carry the same inventory for scripts. The command is informational: it always
exits `0` on a produced inventory and `2` only on a real error, so it never
disturbs `scan`'s exit-code contract. The full contract is documented in the
user guide's [report chapter](https://bgarcevic.github.io/ripbi/report.html).

## Why is something alive? What goes with it?

`ripbi deps` explores one object from both sides: what it relies on
(Dependencies) and what relies on it (Impact) — model objects and report
bindings, each with its provenance. It is the deletion-planning view of the
same graph `scan` uses for findings: the `used_by` annotation shows one hop,
`deps --impact` shows the whole chain at once.

![rib deps --impact for the Profit % measure on Sales: no model object uses it, and three visuals on one report page bind it](docs/media/deps.svg)

```sh
ripbi deps "'Sales'[Sales]" --model "samples/AdventureWorks Sales.SemanticModel"
ripbi deps "'Sales'[Sales]" --model "samples/AdventureWorks Sales.SemanticModel" --impact --depth 1
ripbi deps --model "samples/AdventureWorks Sales.SemanticModel" --table Sales
```

The command is read-only and informational: it exits `0` on any produced view
(empty impact included) and `2` only on errors. `--graph` draws the slice as a
topology diagram; `--plain` and `--json` never truncate. The full contract is
documented in the user guide's
[deps chapter](https://bgarcevic.github.io/ripbi/deps.html).

## How can one table filter another?

Trace the relationships a filter can follow from a source table to a target
table, including paths through intermediate tables. Each step shows both
columns, their cardinalities, the cross-filter direction, and the active state.

```sh
ripbi filter-paths --model "samples/AdventureWorks Sales.SemanticModel" --from Date --to Sales --include-inactive
```

In this sample, Date filters Sales by order date. The option also shows the
inactive due-date and ship-date relationships. To browse routes across the
whole model, use `ripbi filter-paths --long`. Results start with the longest
route and show the offset for the next page. [Command guide](https://bgarcevic.github.io/ripbi/filter-paths.html)

## Where is this used in the code?

`ripbi search` finds text in every DAX and Power Query expression of a model
and its reports: measures, calculated columns and tables, calculation items,
RLS filters, partitions, and report-level measures. It matches a
case-insensitive substring by default, or a regular expression with `--regex`.

```sh
ripbi search DIVIDE --model "samples/AdventureWorks Sales.SemanticModel"
ripbi search "'Sales'[Sales Amount]" --model "samples/AdventureWorks Sales.SemanticModel" --type measure
ripbi search --regex "Table\.\w+" --model "samples/AdventureWorks Sales.SemanticModel" --m
```

`scan` also lists **duplicate measures**: measures whose DAX is the same once
whitespace, comments, and name casing are ignored. They are advice and never
change the exit code. The full contract is in the user guide's
[search chapter](https://bgarcevic.github.io/ripbi/search.html).

## Desktop app (experimental)

The same analysis in a window, for Windows, macOS and Linux: pick a model (or
fetch one from your tenant), then browse what is unused and why. Each release
attaches it as `ripbi-desktop-<version>-<target>`, and it updates itself.
See [desktop-egui](desktop-egui/README.md).

![The ripbi desktop app analyzing the AdventureWorks sample: 56 unused objects, filtered to measures, one selected to show what references it, then the light theme and the update card](docs/media/ripbi-desktop.gif)

## Output

Every flag and output format (human, `--summary`, `--plain`, `--json`, SARIF,
Markdown, Azure DevOps) is documented in the user guide's
[scan reference](https://bgarcevic.github.io/ripbi/scan/overview.html), and
project settings in [`ripbi.toml`](https://bgarcevic.github.io/ripbi/config.html).

## Contributing

Dev setup, workflow, and CI checks are in [CONTRIBUTING.md](CONTRIBUTING.md).

## License

Dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE).
The `samples/` are Microsoft's own sample projects (MIT) and are not covered by
ripbi's license.
