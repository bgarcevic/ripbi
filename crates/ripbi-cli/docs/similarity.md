# Compare semantic models

Use `ripbi similarity` to find models that share measure formulas. Pass two
or more local inputs of the kinds accepted by [inventory](inventory.md).

```sh
ripbi similarity "samples/AdventureWorks Sales.pbip" "samples/AdventureWorks Sales.pbit"
ripbi similarity Current.SemanticModel Archive.SemanticModel Region.bim --json
```

Each model lists its tables and measures by count, then the measures grouped
by expression. Follow an expression number such as `E4` across the inputs.
In each pair, `Only [0]  E4, E5` means the first model has two formulas
missing from the other model. Look up E4 and E5 in the first model's list
to see which measures differ.

Each pair shows the number of shared expressions divided by the number of
distinct expressions in either model (Jaccard similarity). For example,
models with expressions A, B, B and B, C share one of three expressions.
Repeating B adds no weight. Two empty sets have no score. One empty set and
one nonempty set score zero.

The comparison uses the duplicate-measure rule's DAX tokens. Comments,
whitespace, identifier case and quoting a table name make no difference.
Renaming the measure itself preserves the match. Changing a reference in the
formula, a number, operator or string literal (including case) can break it.
Even short expressions like `0` count once per model. The comparison skips
empty and incomplete bodies and excludes report-local measures. Review the
underlying data, dependencies and security settings before consolidating.
Matching text alone cannot establish equivalence or justify removal.

## Results and exit status

`--json` returns schema version 1. Array indices start at zero and apply
only within that run.

- `expressions` holds one original DAX body for each normalized formula.
  Treat the output as model source when sharing it.
- `models` follows input order. Each entry has `path`, `tables`, `measures`,
  `groups` mapping expression indices to all measure names, `excluded`
  names, ingestion `skips` and an optional `error`.
- `pairs` names the `left` and `right` model indices, the `matched`
  expression indices, the `union` count and `score` from 0 to 1 (null for
  an empty union). Keys in just one model's groups identify distinct formulas.

`--plain` writes tab-separated rows for model (index, path, tables, measures,
groups), measure (model index, expression index, name) and pair (left, right,
shared count, union count). `-q` suppresses output.

Similarity never fails a scan. The command exits 0 on success and 2 on
invalid arguments or an unreadable input. If one input fails, results for
the other readable pairs remain available. Check skips before relying on
partial results.
