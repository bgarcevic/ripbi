# Table-to-table filter paths

`ripbi filter-paths` shows how filtering one table can restrict the rows of
another. Choose two distinct table names. Names are case-insensitive.

```sh
ripbi filter-paths --model "samples/AdventureWorks Sales.SemanticModel" --from Category --to Sales
```

```text
AdventureWorks Sales.SemanticModel

'Category' → 'Sales'  filter paths

  1  'Category'[Category] (1) → 'Product'[Category] (*)  single · active
     'Product'[ProductKey] (1) → 'Sales'[ProductKey] (*)  single · active

1 active path
```

Each arrow points in the direction the filter travels. `1` means one,
`*` means many, and `?` means the model gave an unrecognized cardinality.
A path can cross intermediate tables and visits each table at most once.
Relationships using different columns between the same tables appear as
separate paths. Swapping the two table names can give different results.

By default, every step must be active. `--include-inactive` also lists
potential paths and labels each inactive step. For example, an order date
might filter sales by default and a measure might activate the ship-date
relationship with `USERELATIONSHIP`. The query describes the model topology.
Evaluating a particular measure's filter context or resolving competing paths
requires the DAX engine.

A single direction follows TOM's to column toward its from column. Both
directions are available for bidirectional and one-to-one relationships. For
an automatic direction, the engine chooses between single and both, so ripbi
shows the direction common to both settings, from TOM’s `to` table toward its
`from` table. Relationships with an unrecognized
direction or unresolved endpoints are skipped.

## Inputs and output

Pass a semantic model (TMDL, BIM, ABF, PBIT, or PBIX with an embedded model) or
a `.pbip` project using `--model`. Omitting `--model` uses the project's
`ripbi.toml` target or working-directory discovery. A model can be queried
without reports. Use `--no-input` to disable the project picker.

- The command identifies the resolved model on stderr. Human output names the
  source and target, numbers each path, and aligns its steps. The closing line
  counts whole paths and distinguishes those that require activation. Interactive
  terminals also show progress during loading and the elapsed time at the end.
- `--plain` writes one tab-separated row per step. The fields are path number,
  step number (both start at 1), source column, source cardinality, target
  column, target cardinality, cross-filter direction, and active state.
- `--json` writes an object with `schema_version` (1), `source`, `target`,
  `include_inactive`, and `paths`. Each path is an ordered array of steps.
  Each step has `relationship` (a name or null), `source` and `target`
  (each with `table`, `column`, and `cardinality`), `cross_filter`, and
  `active`. An empty result has `"paths": []`.
- `--quiet` suppresses output. The exit code is 0 for a valid query, including
  an empty result, and 2 for invalid inputs or an error.
