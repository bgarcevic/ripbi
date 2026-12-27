# Compare semantic models

Use `ripbi similarity` to find copies of a model that might be worth maintaining
together. Pass two or more [local models or projects](inventory.md).

```sh
ripbi similarity "samples/AdventureWorks Sales.pbip" "samples/AdventureWorks Sales.pbit"
ripbi similarity "samples/Revenue Opportunities.pbip" "samples/Revenue Opportunities Features.pbip"
```

The AdventureWorks project and template share all 20 measure formulas. Their
measure names also match. The second comparison shows what needs review.

```text
Model similarity  75.0%  ·  6/8 distinct formulas shared

  Revenue Opportunities.pbip           9 tables · 6 measures · 6 distinct formulas
  Revenue Opportunities Features.pbip  10 tables · 9 measures · 8 distinct formulas

Only in Revenue Opportunities Features.pbip (2 formulas)
  'Calculations'[Revenue Dynamic], 'Calculations'[Revenue KPI]
  'Calculations'[Revenue With Margin]
```

There are three extra measures but only two extra formulas. Revenue Dynamic
and Revenue KPI use the same DAX, so they share a row and count once.

## What to review

With three or more models, read the pairs from highest to lowest overlap.
Start with a high-scoring pair and rerun with just those paths to focus on
their differences. The summary groups differences across all readable models
so a measure does not repeat for every pair.

- **Same name, different formulas** — Check whether the business definition
  drifted. For example, a measure called `'Sales'[Label]` might return `"Yes"`
  in one model and `"yes"` in another. Models on the same side of `↔` agree.
- **Same formula, different names** — Check which names reports depend on
  before standardizing them. Each block groups the names for one formula.
  A measure called Total in one model might appear as Gross in another.
- **Only in** — Decide whether the listed measures are model-specific or
  should be carried over. The heading names the models that contain them.
  Unchanged measures stay out of the list.

Use [deps](deps.md) to trace downstream measures and report bindings.

```sh
ripbi deps "'Sales'[Profit]" --model "samples/AdventureWorks Sales.pbip" --impact
```

Even a perfect score can hide two measures that swapped formulas. Check
relationships, data sources, security and external consumers before
consolidating. A matching formula alone cannot justify removal.

## How the score works

The score is the number of shared formulas divided by the number of distinct
formulas in either model (Jaccard similarity). For example, models with
formulas A, B, B and B, C share one of three formulas, or 33.3%. Repeating B
adds no weight. Two empty sets have no score (shown as `—` in the ranking).
One empty set and one nonempty set score zero.

The comparison uses the duplicate-measure rule's DAX tokens. Comments,
whitespace, identifier case and quoting a table name make no difference.
Renaming the measure itself preserves the match. Changing a reference in the
formula, a number, operator or string literal (including case) can break it.
Even short expressions like `0` count once per model. The comparison skips
empty and incomplete bodies and excludes report-local measures.

## Inspect the evidence

```sh
ripbi similarity Current.bim Archive.bim --verbose
ripbi similarity Current.bim Archive.bim Region.bim --json
```

Use `-v` or `--verbose` for the full listing in input order. Each model lists
the measures that use each formula. For example, `Only [0]  E4` means the first
model has a formula absent from the other model in that pair. Find `E4` in
the first model's list for the measure names. IDs apply only within that run.

Use `--no-color` to disable color or `--no-input` to disable interactive paging.
The machine formats below ignore `--verbose` and never use a pager.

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
