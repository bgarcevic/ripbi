# Semantic model AST

Every model reader produces a `TabularDatabase`. This is the abstract syntax
tree (AST) that the analyzer walks, whether a user opens a TMDL folder, a
`model.bim`, or a PBIX. When adding a reader, check which references each
object contributes. For example, a month name column can depend on its month
number through the sort order even if no measure mentions the number.

## What is modeled, and what is not

The model includes tables and their columns, measures, partitions, hierarchies,
calendars, calculation groups, KPIs, relationships, shared M expressions, DAX
functions, and roles with table and column permissions. A date column's TOM
`variation` tells the analyzer which hierarchy a report field resolves to.

Some metadata supplies evidence for a specific finding:

| Evidence | How ripbi uses it |
|---|---|
| Auto date/time flags (`is_private`, `is_local_date_table`, `is_template_date_table`) and engine annotations | Identify the generated date tables for the auto date/time finding. |
| `BestPracticeAnalyzer_IgnoreRules` on a model, table or measure | Preserve Tabular Editor exceptions for lint rules on that owner. |
| `ripbi_keep` annotation | Keep the annotated object for a consumer outside the scan. The optional text explains why. |
| `Column::source_column` | Connect the partition output field to the model column in [Power Query lineage](m-lexing.md#column-lineage). |
| `StorageStats` on tables, columns, and relationships, and database `storage_bytes` | Show bytes, row counts, or cardinality when supplied. `storage_by_object` keys statistics by graph identity. Storage can come from an embedded PBIX or an ABF catalog, or be attached from a separate source such as a VPAX file. |

`TabularDatabase::kept_objects` enumerates tables, columns, measures,
hierarchies, calculation items, relationships, shared expressions, and
functions with a `ripbi_keep` annotation. A bare annotation has an empty
reason and still keeps the object.

The AST leaves out perspectives, cultures and translations, role memberships,
data sources, linguistic metadata, and general-purpose annotations. Display
folders, data types, and calculation-item precedence also
fall outside the dependency analysis.

## Power BI semantics the types don't show

**Calculated tables.** `Table::is_calculated()` derives the answer from the
partition source. A calculated table has a DAX partition.

**Calculation groups.** A table owns its calculation group. Load its group
field column and ordinal column into `columns` along with ordinary columns.
DAX can reference them, for example in `'Time Intelligence'[Period] = "YTD"`.

**Measure names.** Measure names are unique across the model. The home table
helps identify the measure in the UI. See [Name resolution](name-resolution.md)
for how lookup handles qualified and unqualified names.

**Relationships** retain their two key columns, cardinalities, declared cross-filter
behavior, and active state. TOM defaults to many on the from end, one on the to
end, single-direction filtering, and active. The filter-path query uses these
properties to trace filters from the to table to the from table, and in reverse
for bidirectional and one-to-one relationships. Inactive relationships join a
potential path when requested. The scan tracks their liveness through
`USERELATIONSHIP` references.

The relationship also records `security_filter` (single direction by default,
both directions, or blocked) and `rely_on_referential_integrity` (false by
default). These settings leave ordinary filter paths and reachability unchanged.

**Column designations belong to the owning table.** A live table retains its model key
(`isKey`) and its default row label (`isDefaultLabel`).

**A column's sort-by column is a liveness edge.** A used column keeps the column it sorts
by alive, even when nothing else references it.

**Auto date/time is identity, not liveness.** The engine generates a hidden
`LocalDateTable_*` per date column (plus one `DateTableTemplate_*`), and the model says
which tables those are: the `__PBI_*DateTable` annotations, `isPrivate`, and — for formats
that carry neither — the `LocalDateTable_`/`DateTableTemplate_` name prefixes. The flags
are display-only metadata; they never confer or remove liveness. Two things read them:
the graph's hierarchy-binding resolution (a visual's date hierarchy over a varied column
lands on the related `LocalDateTable_*` through `Column::variations`), and
`DependencyGraph::auto_date_time_tables` — the provenance-based verdict (in use /
unused by reports / dead) that scan renders in its own section. That verdict is
deliberately *not* reachability: the engine's own relationship keeps the machinery alive
for as long as the user's date column is used, so "alive" says nothing about whether a
report binds it.

**Partition storage.** `Partition::mode` retains the declared mode. An omitted
mode or explicit `Default` inherits `TabularDatabase::default_mode`, which
defaults to Import when absent. Use `partition.effective_mode(&model)` to
resolve it. Import, DirectQuery, Dual, Push and DirectLake are distinct.
Unknown mode and security filter names or catalog codes survive as `Other`.

**Partition sources.** Readers distinguish M (Power Query), DAX (calculated
tables), native queries in the source system's language, and `Other`. The last
category includes DirectLake entity partitions, inferred partitions, and
unrecognized kinds. Only the M and DAX variants supply expressions to their
respective lexers.

## Expressions hide in unobvious places

When adding an expression-bearing field, also add it to
`TabularDatabase::dax_expressions()` or `m_expressions()`. The graph calls
these enumerators. If an expression is missing, a field referenced only there
can appear unused. The enumeration fixture tests each expression kind.

In addition to measure and calculated-column bodies, check these DAX sites:

- Dynamic format strings on measures, calculation items, and calculation group selections.
- KPI target, status, and trend expressions.
- Detail-rows definitions on both measures and tables.
- Row-level security filters for each role and table.
- Calculation items, calculation-group selection expressions, and user-defined functions.
- Calculated table partitions and refresh-policy change-detection expressions.

Enumerated expressions borrow their owner's names rather than carrying an owned
`ObjectId`, so walking every expression in a model allocates nothing. The graph layer
calls `to_object_id()` once per node it actually creates, instead of once per
expression — a measure with a format string, detail rows, and a KPI would otherwise
pay for six identical owner keys. A test pins both views as `Copy` to keep it that way.

An expression can carry a home table for binding an unqualified reference
such as `[Amount]`. For a row-level security filter, use the table named in
the permission. For a calculated-table partition, the enumerator supplies
the calculated table itself. A model-level function has no home table.
See [Name resolution](name-resolution.md) for the candidate lookup rules.
