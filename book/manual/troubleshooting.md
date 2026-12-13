# Troubleshoot a scan

Start by checking which model and reports ripbi read. From the repository
root, try this command or replace the sample path with your project.

```sh
ripbi scan "samples/AdventureWorks Sales.pbip" --verbose --summary
```

The header names one report, **AdventureWorks Sales.Report**. The summary
shows 56 unused objects. If your result looks wrong, start with the question
that best describes it.

## Why did the command fail after printing results?

Check the exit code immediately after the command. In Bash or zsh, run
`echo $?`. In PowerShell, run `$LASTEXITCODE`.

- **1** means the scan finished and found something that fails the selected
  checks. The AdventureWorks example returns 1.
- **2** means ripbi couldn't complete the check. Read the error or, with
  `--strict`, look for skip notices. With `--json`, see `skips.notices`.
  Leave off `-q` to see diagnostics.

[Choose which findings affect the exit code](scan/overview.md#exit-codes).

## Why is a report missing?

A thin report stores its visuals separately from its model. Point ripbi at
both. For a folder of reports, use the first command. To select a report
you know belongs to the model, use the second.

```sh
ripbi scan --model Sales.SemanticModel --report reports/ --verbose
ripbi scan --model Sales.SemanticModel --report reports/Finance.Report
```

Folder discovery checks the connection. An explicitly named report is
trusted, so verify the pairing yourself. Repeat `--report` for each input
you need. Specifying it replaces the report list in [ripbi.toml](config.md).
Supply [Excel workbooks](inputs.md#include-other-consumers) individually.

For an online model, [preview the download](fetch.md) and look for reports
you can't access and downstream models outside the scan.

## What if I only have the model?

Use [`ripbi inventory`](inventory.md) to list its objects, [`ripbi deps`](deps.md)
to trace formulas or [`ripbi lint`](lint.md) to check model rules. Without a
connected report, ripbi can't tell you which objects reports use.
`scan --allow-no-reports` skips that model and returns 0 with empty stdout.
A script should distinguish a skipped model from a completed, clean scan.

## Why is a measure marked unused when I know it's used?

Look for the measure where you expect to see it. These commands use the
same sample and show two views of **Profit %**.

```sh
ripbi report "samples/AdventureWorks Sales.pbip" --fields --match "'Sales'[Profit %]"
ripbi deps "'Sales'[Profit %]" --model "samples/AdventureWorks Sales.pbip" --impact
```

The first command shows direct references on **Overview**, including sorts
and conditional formatting. The second follows dependencies to three visuals.
A measure used only inside another measure can appear in the impact tree
even when the first command finds no direct references.

If neither view explains the use, check external clients and any skipped
inputs. [Add a query log](scan/queries.md) covering the relevant period or
[record why the object must stay](scan/keep.md). An ignore pattern only
hides the finding. A keep annotation protects the measure's inputs too.

## Why did CI pass with a broken visual?

A default scan displays broken references as advice. Use `--broken` to
check only breakage, or combine it with the unused types your team checks.

```sh
ripbi scan "samples/AdventureWorks Sales.pbip" --broken --type measure,column
```

When [comparing branches](scan/compare.md), only new findings affect the
result. Check `compare.baseline` in the [JSON output](scan/json.md) if the
base branch had no connected report.

## Still stuck?

Include the command, `ripbi --version`, exit code and expected result in a
[bug report](https://github.com/bgarcevic/ripbi/issues/new). A small example
using a public sample helps others reproduce the problem. Remove private
model names, query text and credentials before sharing logs.
