# `ripbi scan`: find unused objects

Run `scan` to find measures, columns, and other objects that your reports do
not use. From the repository root, try the sample project:

```sh
ripbi scan "samples/AdventureWorks Sales.pbip"
```

Check the model name and report count at the top. Under each finding, an
arrow explains why the object appears. The final line gives the verdict.
Before removing a field, check whether a thin report or Excel workbook
outside the scan might still use it.
See [What counts as unused](https://bgarcevic.github.io/ripbi/unused.html).

| If you want to… | Use |
|---|---|
| Start with counts on a large model | [`--summary`](text-formats.md) |
| Understand a finding or an arrow | [Read the human output](human-output.md) |
| See which inputs and filters are available | [Scan flags](flags.md) |
| Read results in a script | [Tab-separated records](text-formats.md) or [JSON](json.md) |
| Show findings in a pull request or pipeline | [SARIF, Markdown, and Azure DevOps](ci-formats.md) |
| Check what the scan could have missed | [Validation and known boundaries](boundaries.md) |

For a cleanup, you can [compare two checkouts](compare.md), [mark objects to
keep](keep.md), [include logged queries](queries.md), [rank findings by storage
size](storage.md), or [preview removal with tomix](tx-rm.md). Save settings
you use repeatedly in [`ripbi.toml`](../config.md).

<!-- Maintainers: render.rs implements this contract; change both together. -->

## Inputs and pairing

```
ripbi scan [PATH] [flags]
ripbi scan --model PATH [--report PATH]... [flags]
```

Choose the input that matches what you have.

| Starting point | Example | What gets checked |
|---|---|---|
| One project | `ripbi scan "samples/AdventureWorks Sales.pbip"` | The project's semantic model and paired reports. A project folder also works. |
| A model and a directory of reports | `ripbi scan --model Sales.SemanticModel --report reports/` | Reports in that directory and its subdirectories that connect to the selected model. |
| A model and specific reports | `ripbi scan --model Sales.SemanticModel --report Sales.Report --report Budget.Report` | Each report item you named. |
| Reports whose model you want ripbi to find | `ripbi scan --report Sales.Report` | Exactly the named reports. They must all point to the same model. |
| A single file | `ripbi scan Sales.pbix` | The embedded report and model when both are present. See [supported inputs](https://bgarcevic.github.io/ripbi/inputs.html) for thin reports, backups and other formats. |

With no input, ripbi uses the [configuration](../config.md) or searches the current
directory. It names the project it selects. If there are several candidates, an
interactive terminal offers a picker. In a script, specify a path to resolve the
ambiguity.

**Starting from a report.** For a `.Report` folder, ripbi looks for a model folder
with the same stem (`Sales.Report` beside `Sales.SemanticModel`), then a sole
model sibling, then the path in `definition.pbir`. For a `byConnection`
reference it looks for exactly one sibling model whose folder stem or display
name matches the dataset name. A project containing only a report can find its
model in the same way. Passing a `.pbip` to `--report` adds its project's reports.

**Starting from a model.** `--model` accepts a semantic model folder, its
`definition/` folder, a folder containing `model.tmdl`, the project's `.pbip`,
or a supported model file. With no `--report` or configured reports, it searches
the enclosing app or snapshot project if it packages the model, otherwise the
model's parent directory. When walking directories, ripbi checks a report's
written model path first, then the sibling naming convention, then the dataset
name in its connection. A positional path naming the semantic model also accepts
search directories, but keeps its conventionally paired reports and adds no
default search directory. Other positional targets accept individual report items.

**When no reports connect.** The scan normally exits `2` and explains what it
found. A stub report made by `ripbi stub-report` supplies no field bindings.
If the only reports are stubs, the same rule applies. For a pipeline that
visits every model, `--allow-no-reports` skips these models with a notice on
stderr and exits `0`.

## Streams

Redirect stdout to save the results. You'll still see the model name,
report count and diagnostics in your terminal.

```sh
ripbi scan "samples/AdventureWorks Sales.pbip" --json > scan.json
```

| Destination | What you'll find |
|---|---|
| stdout | The selected output, such as the terminal report, JSON, tab-separated records, SARIF, Azure logging commands or a removal list. |
| stderr | Project selection, model and report names, matching decisions, storage warnings, reminders about external consumers, errors and hints. |
| Skip notices | Normally on stderr above the report. With `--json`, read `skips.notices` in the result. |

`--quiet` suppresses both streams. Files requested with `--sarif-file`,
`--json-file` or `--markdown-file` are still written.
[Save several outputs from one scan](ci-formats.md#several-outputs-from-one-scan).

<a id="model-centric-scans---model-or-a-path-naming-a-semantic-model"></a>

## Which reports did ripbi include?

When you give `--report` a directory to search, check the messages on stderr.
In this example, ripbi included **Thin.Report** in the three reports it
scanned. It excluded **HR.Report**.

```text
Sales.SemanticModel · 3 reports
  ! 1 report(s) matched by dataset name only (byConnection 'initial catalog' = 'Sales'): Thin.Report
  · ignored 1 report(s) bound to other models: HR.Report
```

| Message | What to check | Does `--strict` fail? |
|---|---|---|
| Matched by dataset name only | Confirm the connection's initial catalog names the right model. Two workspaces can use the same name. | No |
| Ignored because it uses another model | Expected when several projects share a directory. The report contributes no findings or usage. | No |
| `unresolved_dataset_reference` | The saved reference didn't lead to a model. Check the path or connection. | Yes |
| `malformed_report_item` | A `.Report` folder lacks the expected `report.json`. Check the export. | Yes |

By default, each matching or exclusion message names up to three reports.
Name matches are grouped by initial catalog. Add `--verbose` for full paths
and the complete list. Storage warnings, such as a stale or unreadable cache,
also appear on stderr and don't trigger `--strict`. See [storage sizes](storage.md).

**If you name an individual report alongside a model**, ripbi trusts the
pairing. Check it yourself. A model passed as a positional path also includes
conventionally named sibling reports this way. The header counts all reports
read. With `--model`, discovered reports appear in canonical path order,
then the explicitly named reports. With a positional model path, siblings
and explicit reports come first.

### Fabric apps and Data Agents

- **Possibly used by app code** lists objects kept only by ambiguous evidence,
  such as a label matching a measure, together with the dependencies they protect.
  The terminal shows them on stderr (`--summary` gives the count). The desktop
  Coverage tab and JSON expose the same set. A confirmed reference from another
  report or query log removes an object from this review list. Incomplete app
  analysis is reported separately through parser notices. Check these before
  removing anything, especially when apps compose query text at runtime.
- For Fabric apps and Data Agents in search folders, ripbi first checks
  `[apps]` in `ripbi.toml`, then the fetched model's item ID, then its name.
  Name matching ignores case, spaces and punctuation. A conflicting service ID
  takes precedence over a name. The scan lists consumers paired with this model
  and those assigned elsewhere.
- If an app declares no models, ripbi can infer a pairing when a query's fields
  fit exactly one local sibling `.SemanticModel` folder. This produces a review
  notice and fails `--strict`. When several configured models share a measure,
  an additional qualified field can disambiguate a complete query. Partial or
  ambiguous matches within the configured set stay possible. Inference never
  upgrades a reference to confirmed usage. If discovery cannot determine a
  pairing, check `unresolved_app_binding` or `unresolved_agent_binding`.
- Data Agent selections protect the selected tables and their fields. Both
  draft and published configurations count. Instructions and DAX examples
  can also supply possible references. To specify a known pairing, add an
  entry like this to `ripbi.toml`.

  ```toml
  [apps]
  "apps/sales-dashboard" = "models/Sales.SemanticModel"
  ```
- For Rayfin apps, a configured model ID takes priority over a similar
  name. A dynamic connector can leave possible references and a skip notice.

## Exit codes

| Code | Meaning |
|---|---|
| `0` | No selected findings require action, or a model with no connected reports was skipped with `--allow-no-reports`. |
| `1` | The scan found unused objects or unused auto date/time tables. With `--broken`, broken bindings and DAX artifacts can also produce this result. |
| `2` | The scan could not complete, or `--strict` found a parser skip notice. Read stderr or, with `--json`, check `skips.notices`. |

Try these checks on the same project. A default scan can display a broken
visual as advice even when it exits 0.

| Options | What can give exit code 1? |
|---|---|
| No selection flags | Unused objects and unused auto date/time tables |
| `--broken` | Broken report references or DAX expressions |
| `--type measure` | Unused measures |
| `--broken --type measure,column` | Broken references, unused measures or unused columns |

Ignored and filtered findings don't affect the exit code. With
[`--compare-root`](compare.md), only new findings count.
[Diagnose an unexpected result](https://bgarcevic.github.io/ripbi/troubleshooting.html).

## Paginated reports

```sh
ripbi scan Invoice.rdl
ripbi scan Invoice.rdl --broken --sarif
ripbi scan --model Sales.SemanticModel --report Invoice.rdl
ripbi scan --model Sales.SemanticModel --report reports/
```

A standalone RDL scan finds unused fields, datasets and data sources. Filter diagnostics name the
missing field or parameter, the owning report item, the property and its RDL line.
Use `--type rdl_field`, `rdl_dataset` or `rdl_source` to narrow unused findings. Parameters are
external inputs. The existing `--broken`, `--compare-root` and `--strict` controls apply.
Report-local findings are skipped comments in `--emit tx-rm`.

With a paired model, each dataset's static DAX or MDX command keeps its verified dependencies
alive, including columns used only by the query. Directory discovery matches a semantic source's
catalog or service identity. An explicit report anchor can pair one semantic source by itself.
SQL and embedded data contribute local report lineage. Dynamic field access, custom code and
missing shared definitions produce coverage notices. A model query with indeterminate dependencies
retains potential model objects. Use `--strict` to gate CI on these coverage gaps.
