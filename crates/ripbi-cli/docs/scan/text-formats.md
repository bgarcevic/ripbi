# `--summary` and `--plain`

## `--summary`

Choose `--summary` when the individual findings would fill your terminal.
It groups findings by type, names the tables with the most findings, and ends
with the same verdict and exit code as a full scan. Type filters still apply,
and notices still appear on stderr.

The summary also counts broken visual bindings when present. Its
`Auto date/time` line counts hidden tables and the distinct date columns they
serve, then groups the tables by verdict. A shared `DateTableTemplate_*`
has no source column, so there may be more tables than columns. If none of
the tables can be paired to a column, the line omits the column count.

```text
Measures: 214
Columns: 2211
Report measures: 149

Worst tables:
  'Sales'      412
  'Customer'   187
  'Date'       154
  ... and 14 more tables with findings

✗ 2574 unused objects   1207 of 3781 reachable from 2962 roots
```

Use the `Worst tables:` list to choose where to investigate first. Its counts
include only the findings shown by this scan, after ignores and type filters.

- At most 10 rows; when more tables carry findings, a footer says how many.
- Ordered by count descending, then table name folded case-insensitively — the
  model's identity ordering, so the order is stable across runs.
- A dead relationship counts under its "from" table. Report measures, shared
  expressions, and functions belong to no table and are skipped here (their counts
  above still show them); the block is omitted entirely when nothing surviving has a
  table.

## `--plain`

One record per finding on stdout, tab-separated, greppable — one
`broken_visual:<reason>` record per reported broken binding (issue #60), one
`broken_artifact` record per DAX owner (issue #84), one `duplicate_measure`
record per group of measures sharing an expression (one field per measure; none
under a type selection) — followed by one
`auto_date_time:<verdict>` record per auto date/time table. Type flags filter the
finding records (`--broken` selects the broken ones the same way); the
`auto_date_time:` records print only when the section does (no
type selection, or `--type table` among it). A report-level `broken_artifact`
record has a third field containing the report path; model artifacts have two:

```
measure	'Sales'[Legacy Total]
column	'Sales'[Legacy]
bookmark	bookmark 'FY24 view'
broken_visual:field_not_found	'Sales'[Color]
broken_visual:bound_artifact_broken	'Sales'[Broken Total]
broken_artifact	'Sales'[Broken Total]
duplicate_measure	'Sales'[Total]	'KPIs'[Revenue]
auto_date_time:in_use	table 'LocalDateTable_9e0bbdfc-…'
auto_date_time:dead	table 'DateTableTemplate_0039983e-…'
```

For PBIX and `.abf` models, an unused finding with a size gains a third field, its
bytes on disk (`column	'Opportunity'[Name]	25887`); the first two fields never change.

Under `--compare-root`, one `fixed:<type>\t<id>` record follows per finding of the
other checkout that is gone here, then one `unverified:<type>	<id>` record per unused
finding a skipped baseline could not judge (see
[Comparing against another checkout](compare.md)).
