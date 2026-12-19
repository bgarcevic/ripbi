# Cleaning up a model

Can you remove **Average Sales per Order**? Work through that question
using the AdventureWorks sample. Run each command from the ripbi repository
root. The scans return exit code 1 because they find unused objects.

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

For this measure, **Impact** says `nothing`. Try the [interactive
example](example.md) to see how one logged query changes the answer.

On your own project, check for thin reports in other workspaces, Excel
workbooks and XMLA clients. Include their report files or add a [workspace-monitoring query log](scan/queries.md) with
`--queries-from` to count objects those clients actually queried.

## 4. Keep what is unused on purpose

If an external workbook needs a measure, add a `ripbi_keep` annotation to the
measure and record which workbook uses it. The next scan keeps that measure
and its dependencies. See [Keeping objects on purpose](scan/keep.md). To hide
findings that match a naming pattern, use `[scan].ignore` in
[`ripbi.toml`](config.md).

## 5. Preview the changes

You can edit your own model in Power BI Desktop, Tabular Editor or TMDL.
To try a [selected cleanup](scan/tx-rm.md#preview-a-selected-cleanup), use
`ripbi cleanup` or open **Cleanup preview** in the desktop app. Choose the
objects to remove and give a reason for each measure you keep. Review the
diff and rescan results, then discard the preview or export a patch or
project copy. The original project stays unchanged.

Both the selected and batch previews use [tomix](https://github.com/bgarcevic/tomix).
Run `tx rm --help` and check for `--from` first. The example below works
with [tomix 0.15.1](https://github.com/bgarcevic/tomix/releases/tag/v0.15.1).

For a batch preview, export the sample's unused measures.

```sh
ripbi scan "samples/AdventureWorks Sales.pbip" --strict --type measure --emit tx-rm > removals.jsonl
```

Check the exit code **before using the file**. Expect 1 and eleven
measures for this sample. With `--strict`, a skip notice makes ripbi exit
2 and leaves the file empty. [Resolve the coverage problem](troubleshooting.md)
and rerun the scan before continuing.

Review the names in `removals.jsonl`, then preview the changes.

```sh
tx rm --from removals.jsonl "samples/AdventureWorks Sales.SemanticModel"
```

You should see `Would remove 11 object(s)`. The sample stays unchanged. For your own project,
[review the dependent changes](scan/tx-rm.md) before saving anything.

## 6. Check the result

Run the original scan again after editing your model. Removing a relationship,
for example, can leave its key column unused. Run a second check with
`--broken` to look for references to missing objects. A [CI check](ci.md)
can flag new findings on future pull requests.
