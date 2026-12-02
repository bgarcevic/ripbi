# Cleaning up a model

Start with one finding and check what uses it before editing the model.
The commands below use the AdventureWorks sample and run from the root of
the ripbi repository.

## 1. Get the overview

```sh
ripbi scan "samples/AdventureWorks Sales.pbip" --summary
```

The sample summary names one report, lists 11 unused measures, and gives
`'Sales'` the highest finding count. For a PBIX or ABF scan with storage
sizes, use `--sort size` in the detailed output to review the largest findings
first. See [Storage sizes](scan/storage.md).

## 2. Work through one type at a time

```sh
ripbi scan "samples/AdventureWorks Sales.pbip" --type measure
```

Look for `'Sales'[Average Sales per Order]`. Its annotation,
`← nothing references it`, means ripbi found no incoming reference in the
inputs it checked. Another possible annotation, `← only used by … (also unused)`,
points you to related findings to review together. See
[what counts as unused](unused.md).

## 3. Check what the scan cannot see

```sh
ripbi deps "'Sales'[Average Sales per Order]" --model "samples/AdventureWorks Sales.SemanticModel" --impact
```

For this measure, **Impact** says `nothing`. The sample contains no known
consumer that depends on it. On your own project, check for thin reports in
other workspaces, Excel workbooks, and XMLA clients. Include their report
files or add a [workspace-monitoring query log](scan/queries.md) with
`--queries-from` to count objects those clients actually queried.

## 4. Keep what is unused on purpose

If an external workbook needs a measure, add a `ripbi_keep` annotation to the
measure and record which workbook uses it. The next scan keeps that measure
and its dependencies. See [Keeping objects on purpose](scan/keep.md). To hide
findings that match a naming pattern, use `[scan].ignore` in
[`ripbi.toml`](config.md).

## 5. Remove the rest

Remove the objects you reviewed in Power BI Desktop, Tabular Editor, or the
TMDL files. If you use [tomix](https://github.com/bgarcevic/tomix-cli), you
can preview a batch before saving it. These commands write a list of measure
findings from the sample and preview the changes.

```sh
ripbi scan "samples/AdventureWorks Sales.pbip" --type measure --emit tx-rm > removals.jsonl
tx rm --from removals.jsonl "samples/AdventureWorks Sales.SemanticModel"
```

For your own model, review the list and the preview, then add `--save` to
the same `tx rm` command to apply it. [Removing with tomix](scan/tx-rm.md)
explains how dependencies affect a batch. Run the scan again after saving.
For example, removing a relationship may leave its key column unused.

## 6. Keep it clean

A [CI check](ci.md) can compare each pull request with its target branch
and flag new findings while you work through existing ones.
