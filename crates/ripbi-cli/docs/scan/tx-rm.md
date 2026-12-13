# Removing with tomix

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
