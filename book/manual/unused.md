# What counts as unused

Suppose a chart shows `[Sales per Order]`, a measure that uses `[Sales Amount]`.
Both are in use, even if nobody placed `[Sales Amount]` on a visual. ripbi
starts with the fields it can see in the reports and follows their references
through the model. If the chart is removed and nothing else reaches either
measure, both can appear as findings.

The result depends on the reports, workbooks, and query logs you included.
Use it to decide what to investigate before editing the model.

## What keeps an object alive

ripbi calls the starting points of a scan *roots*. They include the following sources.

- Fields used by visuals, filters, slicers, sorts, conditional formatting,
  drillthrough pages, and bookmarks. The desktop and phone layouts both count.
- A DirectQuery page using change detection keeps its polling measure and the
  fields read by that measure.
- Security roles, including filters and permissions on tables and columns.
  The roles themselves are kept.
- Objects you mark with [`ripbi_keep`](scan/keep.md), for example a measure
  consumed by an external application.
- Objects named in [logged DAX or MDX queries](scan/queries.md).

From each starting point, ripbi follows the dependencies it finds.

| In the model | What the scan keeps |
|---|---|
| DAX | A used measure, calculated column, calculation item, KPI, or function keeps the objects its expression uses. If a bare `[Name]` has several possible matches, ripbi keeps all of them. |
| Tables | A used measure, column, or hierarchy keeps its table. A used table keeps its partitions, engine-computed columns, designated model key, and default row label. |
| Sorting, grouping, and hierarchies | A used column keeps its sort-by and group-by columns. A used hierarchy keeps its level columns. |
| Relationships | An active relationship touching a used table keeps both key columns. A used DAX expression can activate an inactive relationship with `USERELATIONSHIP`. ripbi also keeps bridge tables that carry a filter between two used tables. |
| Power Query | A used query keeps the parameters, other queries, and merge-source tables it needs for refresh. An ordinary column can still be unused even if Power Query produces it. Pass `--power-query` to see which column findings Power Query also names. |
| Report measures and bookmarks | The scan can identify an unused report measure or a bookmark that points only at deleted pages. |

The full [graph and liveness rules](graph.md) describe how these decisions interact.

## Reading a finding

| Annotation | How to interpret it |
|---|---|
| `← nothing references it` | ripbi found no reference to the object in the inputs it checked. |
| `← only used by X (also unused)` | The objects that refer to this one also appear unused. Review them together. |
| `← used by X` | ripbi found a reference from a used object, but that kind of reference does not keep the finding alive. For example, a key column alone does not establish that its table is used. |

See the [guide to scan output](scan/human-output.md) for all sections and annotations.

## Two other verdicts

- **Auto date/time.** Power BI creates hidden `LocalDateTable_*` tables for
  date columns. ripbi checks whether a report uses the table or one of its
  fields, such as a date hierarchy. It lists the table as in use, unused by
  reports, or dead.
- **Broken references.** A visual or DAX expression can name an object that
  no longer exists. Use `--broken` to check for these findings.

## What the scan cannot see

An Excel workbook outside the project or a thin report in another workspace
might use the measure you are reviewing. Include the relevant workbook or
report, add a query log that covers the consumer, or mark the object with
`ripbi_keep` when you know it must stay. The same applies to XMLA clients
and DAX run from another dataset.

A model scan needs a connected report. By default it returns an error when
it cannot find one. See the [scan boundaries](scan/boundaries.md#known-boundaries)
for more coverage details, or use [`ripbi deps`](deps.md) to trace an individual
finding.
