# Filter paths

`ripbi filter-paths` shows how filtering one table can restrict the rows of
another. Choose two distinct table names. Names are case-insensitive.
Use `--long` to browse routes across the whole model.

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

Here, filtering `Category` narrows the rows of `Product`. Those products
then narrow the rows of `Sales`. That is **two hops** across three tables.
Each arrow follows the direction the filter travels. `1` marks the “one”
side of a relationship, `*` the “many” side, and `?` an unknown cardinality.

A route visits each table at most once. Two relationships between the same
tables can produce separate routes, such as order date and ship date. Swap
`--from` and `--to` to check whether the filter can travel the other way.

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

## Browse long paths

`--long` lists every directed path of **three or more relationships**, longest
first. A six-hop chain also contributes its three-, four-, and five-hop
subpaths. Parallel relationships give separate routes. Add `--include-inactive`
to include routes that require activation.

```sh
ripbi filter-paths --model "samples/AdventureWorks Sales.SemanticModel" --long
```

Try it with the synthetic retail model. From the repository root, enter the
fixture directory and ask for five routes. The six-hop route from Region to
Sales ranks first. Use the offset printed below the results to load the next page.

```sh
cd crates/ripbi-cli/tests/fixtures/six-hop
ripbi filter-paths --long --limit 5
ripbi filter-paths --long --limit 5 --offset 5
```

The second page starts at rank 6 and ends at rank 10 with a three-hop route.

![CLI walkthrough showing a six-hop Region to Sales route at rank 1, then loading ranks 6–10 with --offset 5](../../../docs/media/filter-paths.gif)

By default a page contains up to 10 routes. Set `--limit` to a positive page
size and `--offset` to the number of routes to skip. The order of ties stays
stable across pages for the same model and inactive setting. An offset beyond
the last route returns an empty page. `--from` and `--to` select the separate
two-table query. In models with many overlapping cycles, determining the
longest routes can take time even for a small first page.

Human output shows the global rank, hop count and table sequence, and identifies
any inactive joins by column. When more routes are available, the footer gives
the next offset. `--plain` uses the step records described below and keeps path
numbers continuous across pages. Ranked `--json` returns `schema_version` (1),
`min_hops` (3), `include_inactive`, `offset`, `limit`, `has_more`, and `paths`.
Each path uses the same ordered step array as the two-table query. When
`has_more` is true, add the number of returned paths to `offset` for the
next page.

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
