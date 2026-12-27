# Removing with tomix

## Preview a selected cleanup

Use `ripbi cleanup` for local TMDL models with a report-backed scan. It
requires `tx` on PATH with batch removal and annotation support. Run
`tx rm --help` and check for `--from`. Close any model editor that might
rewrite the source during review.

Here is a two-measure example using the public AdventureWorks project.
Run it from the repository root. The JSON file and export destination
must be new paths.

```sh
ripbi cleanup "samples/AdventureWorks Sales.pbip" --strict \
  --remove "'Sales'[Order Quantity]" --remove "'Sales'[Sales MTD]" \
  --keep "'Sales'[Order Quantity]=Finance dashboard" --plan review.json
```

The preview adds the [keep annotation](keep.md) in a temporary copy first.
The rescan protects `Order Quantity` and the column it needs. Review the
remaining removal, any dependent changes and the complete TMDL diff,
including formatting changes made by tomix. Only `Sales MTD` should
disappear. No storage estimate appears for a measure. A column or table
with measured storage shows bytes and their measurement basis.

To supply a selection from another tool, replace the `--remove` and
`--keep` arguments with `--selection choices.json` using this shape.

```json
{
  "remove": ["'Sales'[Order Quantity]", "'Sales'[Sales MTD]"],
  "keep": {"'Sales'[Order Quantity]": "Finance dashboard"}
}
```

Use exact IDs from the current scan. Measures, columns and tables are
eligible for removal. Keep reasons apply to measures and must fit on one
line. A kept dependency wins over a simultaneous removal request. New
breakage, unsupported targets and refused tomix edits block export. Removing
a table also lists the affected members. If a change would affect other
objects, review each cascade before adding `--accept-cascade` **to the
export command**. ripbi never passes `--force` to tomix.

### Export or discard

After reviewing the plan, choose a new project directory or a patch file.
Repeat any `--model`, `--report`, `--queries-from`, `--queries-item` and
`--stats-from` inputs from the preview.

```sh
ripbi cleanup "samples/AdventureWorks Sales.pbip" --export review.json --copy cleaned
ripbi cleanup "samples/AdventureWorks Sales.pbip" --export review.json --patch cleanup.patch
```

Each export checks the original inputs again, reruns the experiment and
compares the result with the reviewed plan. A changed model, report,
configuration, log, size source or fetched manifest requires a fresh
preview. `--strict` on the preview refuses coverage gaps before proposing
edits and also applies to the rescan and export. With `--json` the preview
prints the full plan, including coverage before and after the edit, new
broken references and the unified patch. A refusal returns exit 2.

The project copy includes the new model, adjacent PBIR reports, the paired
PBIP when available, and scan settings. The copy keeps references to external
reports, query logs and size files in their original locations. ripbi reopens
that configuration and checks the results before publishing the directory.
Check a patch with `git apply --check` from the directory containing the
semantic model. Plans and patches can contain model text and keep reasons.
Treat them like the model itself.

To discard the change, close the preview and delete any review file, exported
copy or patch you chose to create. The original project never receives a
tomix save. The desktop **Cleanup preview** uses this same workflow.

## Export the full list

After checking which reports and workbooks use the model, export the
candidates for review. Replace `./Model.SemanticModel` with your own
model folder. Use the same report and query inputs as your original scan.

```sh
ripbi scan --model ./Model.SemanticModel --strict --emit tx-rm > removals.jsonl
```

With `--strict`, a skip notice such as a missing downstream report makes
ripbi exit `2` and leave stdout empty. Check stderr or add `--json-file scan.json`
to inspect the findings and notices. Resolve the skips and rerun the scan.
Without `--strict`, ripbi still exports findings when there are skip notices.

When ripbi [exits 1](overview.md#exit-codes) with unused objects, review
the list. Check that `tx rm --help` lists `--from`. If the option is missing,
use a [tomix release with batch support](https://github.com/bgarcevic/tomix/releases/tag/v0.15.1)
before previewing the list.

```sh
tx rm --from removals.jsonl ./Model.SemanticModel
```

Review any additional changes in the preview. To apply the same reviewed
list, add `--save`.

```sh
tx rm --from removals.jsonl ./Model.SemanticModel --save
```

tomix resolves the full list and checks its dependencies before applying it as one
change. The file contains comments and one JSON object per proposed removal.

```text
# ripbi unused objects in Mini.SemanticModel
# Remove them as one change: tx rm --from <this-file> <model> --save
{"type":"column","table":"Sales","name":"Legacy","id":"'Sales'[Legacy]"}
{"type":"measure","table":"Sales","name":"Legacy Total","id":"'Sales'[Legacy Total]"}
```

| Field | Value |
|---|---|
| `type` | `table`, `column`, `measure`, `hierarchy`, `partition`, `calculation_item`, `relationship`, `role`, `expression`, or `function`. Always set: it keeps a column and a partition that share a name apart |
| `table` | The owning table, for columns, measures, hierarchies, partitions, and calculation items |
| `name` | The object's name, as written in the model. JSON carries any name, so nothing is quoted |
| `path` | Only for a relationship the model gives no name: its endpoints, `'A'[x] -> 'B'[y]`, which `tx` resolves itself |
| `id` | ripbi's display id. `tx` ignores it but echoes the whole line back as the target's `input`, so its JSON result traces each removal to its finding |

- **What it lists.** Exactly the findings the other modes list — `[scan].ignore`, `--type`,
  and `--compare-root` filter it the same way — plus dead auto date/time tables (verdict
  `dead`). An auto date/time table still `in_use` or `unused_by_reports` is advice, not a
  removal: switch the setting off in Desktop instead. Report measures and bookmarks live in
  the report, not the model: they are `# skipped` comment lines, which `tx` skips.
- **Encoding.** The JSON lines are pure ASCII: every non-ASCII character in a name is a
  JSON `\uXXXX` escape (`"Salg \u00e6\u00f8\u00e5"`), which `tx` decodes back to the same
  name. Windows PowerShell re-encodes text piped between programs with its console code
  page; ASCII passes through that, and every other shell, unchanged. Comment lines are
  not escaped — `tx` skips them.
- **Order.** None needed. Lines follow ripbi's identity order; a dead table's members are
  listed beside it and `tx` reports them as `subsumed`.
- **Cascades.** When the set would also change objects that stay — a relationship to a live
  table, a sort-by setting, a perspective entry — `tx` lists them under `Would also change:`
  and refuses until you pass `--cascade`.
- **No findings.** The list is only comments, and `tx rm --from` exits `2` (`No objects to
  remove`). Gate the pipe on ripbi's exit code (`1` means there is something to remove).
- **Rescan after saving.** Removing objects can expose new findings — a key column whose
  only relationship is gone — so run the scan again.
