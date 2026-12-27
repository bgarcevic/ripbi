# `scan` flags

Start with `ripbi scan "samples/AdventureWorks Sales.pbip"` from the repository root.
Add `--summary` for counts, `--type measure` to investigate measures, or
`--verbose` to check exactly which reports ripbi read.

## Choose what to scan

| Flag | When to use it |
|---|---|
| `--model <PATH>` | Choose the model explicitly. This overrides the configuration target and turns off project discovery. Use either a positional path or `--model`. |
| `--report <PATH>` | Add a report, a project’s reports, or a supported consumer such as an Excel workbook. Repeat the flag for multiple inputs. It replaces the list in `ripbi.toml`. |
| `--queries-from <PATH>` | Include objects named by queries in a workspace-monitoring export. See [Logged queries](queries.md) for accepted formats. |
| `--queries-item <NAME>` | Choose the model in the query log by name or item ID. Useful when the model has a different name locally. |
| `--ignore-keep` | Check usage without [`ripbi_keep` annotations](keep.md). This applies to both sides of a comparison. |
| `--stats-from <PATH>` | Add storage sizes from an ABF, a PBIX saved with data, or a VertiPaq Analyzer export (`.vpax`). Use `none` to turn off automatic cache detection. See [Storage sizes](storage.md). |
| `--allow-no-reports` | Skip models that have no connected reports. A skipped run exits `0`, writes a notice to stderr unless quiet, and leaves stdout empty. |

With `--model`, an ordinary folder passed to `--report` is searched recursively for
matching reports. A positional path naming the semantic model also supports search
folders. With only `--report`, ripbi finds the model from the named reports. Pass
Excel workbooks explicitly (`.xlsx` or `.xlsm`). A search folder can also include
Fabric apps whose queries use the selected model. See [Inputs and pairing](overview.md#inputs-and-pairing),
[paginated reports](overview.md#paginated-reports), and
[supported formats](https://bgarcevic.github.io/ripbi/formats.html) for the matching rules.

## Choose which findings to show

| Flag | Effect |
|---|---|
| `--type <TYPE>` | Show unused objects of these types. Repeat the flag or separate types with commas. The selection applies to every output and the exit code. |
| `--broken` | Select broken report bindings and artifacts with unresolved DAX references. Combine with `--type` to report either kind of finding. A default scan shows breakage as advice. |
| `--declarations` | Add [declaration locations](json.md#declaration-locations) to `--json` or `--json-file`, including used objects. |
| `--sources` | Include the [physical source index](json.md#physical-sources) in the human or JSON output. This information never changes the verdict. |
| `--sort name\|size` | Sort by object name (default) or by storage size, largest first. Size ties use name order. Unknown sizes come last. Without storage data, ripbi uses name order and explains why on stderr. |
| `--power-query` | In human output, show which Power Query steps also name a column. The JSON already contains this information. |
| `--compare-root <DIR>` | Run the same scan against another checkout and report new findings. See [Comparing against another checkout](compare.md). |
| `--compare-label <NAME>` | Give the comparison checkout a readable label such as `main`. Requires `--compare-root`. JSON keeps the actual directory in `compare.root`. |
| `--strict` | Return exit code `2` if any parser skip notice was recorded. |

Supported `--type` values are `table`, `column`, `measure`, `hierarchy`,
`partition`, `relationship`, `role`, `calculation_item`, `expression`,
`function`, `report_measure`, `bookmark`, `rdl_field`, `rdl_dataset`,
`rdl_source`, and `rdl_parameter`.

## Choose an output format

With no output flag you get a [grouped list of findings](human-output.md).
Choose one of the following formats for stdout.

| Flag | What you get |
|---|---|
| `-s`, `--summary` | Counts by type and the tables with the most findings. |
| `--plain` | One tab-separated record per finding for shell scripts. See [Text formats](text-formats.md). |
| `--json` | A [structured scan result](json.md), including the reports checked and parser notices. |
| `--sarif` | A [SARIF 2.1.0 log](ci-formats.md#sarif) for code scanning. |
| `--azure-devops` | [Azure Pipelines logging commands](ci-formats.md#azure-devops) that create warnings and errors. |
| `--emit tx-rm` | A list that [tomix can preview and remove](tx-rm.md). |

To save additional outputs from the same run, add `--sarif-file <PATH>`,
`--json-file <PATH>`, `--markdown-file <PATH>`, or [**`--html-file <PATH>`**](ci-formats.md#offline-html). These also work with
`--quiet`. See [Several outputs from one scan](ci-formats.md#several-outputs-from-one-scan).

## Control the terminal

| Flag | Effect |
|---|---|
| `-q`, `--quiet` | Suppress stdout and stderr. Scripts can still read the exit code and any requested output files. |
| `-v`, `--verbose` | List every report checked, matched by dataset name, or excluded. |
| `--no-color` | Turn off color and the progress indicator. `NO_COLOR` or `TERM=dumb` also disables both. Outside a terminal, `CLICOLOR_FORCE=1` enables color only. |
| `--no-input` | Disable interactive prompts. If ripbi needs a project selection, it exits with an error. |
