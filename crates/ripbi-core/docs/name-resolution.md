# Name resolution

A name like `[Amount]` can refer to a measure or a column. This matters when
a scan decides which objects a report still needs. The analyzer keeps the
spelling it found so a user can recognize the reference, then looks up the
possible target objects in `ModelIndex`.

## Analysis Services naming rules

| Name | Scope |
|---|---|
| Measure | Unique across the model. A bare name is enough for lookup. |
| Column | Unique within a table. Two tables can each have an `Amount` column. |
| Hierarchy | Unique within a table. Lookup requires the table that owns it. |

Object names are case-insensitive. `'Sales'[Amount]` and `'SALES'[amount]`
identify the same object. Use `NameKey` and the shared `fold_name` function
for comparisons, including names with non-ASCII letters such as `MÅNED` and
`måned`. Keep the model's original spelling for display.

## The conservatism rule

If two candidates are plausible, keep both. A missed candidate can cause the
scan to flag an object that a report uses. A name with no match may come from
a typo, a stale expression, or a deleted object. The resolver returns an empty
result for the graph to interpret. If a hand-edited file contains a duplicate
name where the engine requires uniqueness, lookup uses the first occurrence.

## Unqualified `[Name]` is genuinely ambiguous

In DAX row context, `[Name]` binds to a column of the current table. Outside row context
it binds to the measure of that name. Both can exist at once — a measure `[Antal]` on one
table and a column `[Antal]` on another are both legal.

A lexer cannot tell the two apart without a full parse and semantic analysis, so
resolution keeps the model-global measure and a matching column when a table
context is available. The graph layer must add an edge to every candidate. Resolving to the measure
alone would leave a live column with no incoming edge and report it unused.

Calculation items, their format strings and calculation-group selection expressions
have no implicit column table. Analysis Services rejected `MAX([Ordinal])` in a
calculation item and recorded a column dependency for `MAX('Time Intelligence'[Ordinal])`.
A bare measure can still resolve model-wide. Inside a supported iterator over a
named table, a bare column can resolve against that table. The binder follows lexical `VAR` bindings, grouped expressions, and the input
of row-preserving operations such as `FILTER`, `CALCULATETABLE`, and `TOPN`.
An iterator over a date-table function such as `DATESBETWEEN('Dates'[Day], …)`
inherits the single date column. The same projection applies to `FILTERS`,
`FIRSTNONBLANK`, and `LASTNONBLANK` over a qualified column.
Other bare fields resolve as measures. Named calendars can return multiple
tagged columns, so their output keeps uncertain row lineage.
A projected alias reads its inputs at its declaration. When the source remains
ambiguous, scan records `unknown_dax_row_source` with the field and owner. Possible
dependencies participate in reachability and carry separate provenance. Hidden-object
cleanup reports incomplete coverage for the affected candidates.

A `primary()` helper exists for diagnostics and display, where a single answer is needed.
The graph layer must not use it — it drops a candidate by design.

## Function arguments that require columns

Broken-artifact analysis checks the built-in function overload and argument
position after binding the field. For example, a single argument to `MAX` or
`MIN` must be a column, and both arguments to the two-scalar forms can be
measures. The search-column positions in `LOOKUPVALUE` and `CONTAINS` have
column requirements, while their search values can be scalar expressions.
Bare search columns can resolve in the lookup table. A known virtual column
can also serve as a column in an iterator. An uncertain row source keeps its
own coverage notice.

The [DAX Guide function catalog](https://dax.guide/)
supplied the candidate signatures. Paired Analysis Services queries on a Power BI
workspace determined which forms ripbi diagnoses. Each probe changed one argument
in a query-scoped measure and evaluated it. The regression suite exercises the
same distinctions through the dependency graph.

| Function family | What the check distinguishes |
| --- | --- |
| Relationships and parent-child hierarchies | Both endpoints of `USERELATIONSHIP`, `CROSSFILTER` and `PATH` require columns. `RELATED` requires one column. The scan checks argument types independently of whether a relationship exists. |
| Grouping and windows | `GROUPBY` and `SUMMARIZE` bind grouping columns against the input table. Named extension expressions may use measures. Subtotal flags can be local to the grouped table. `MATCHBY` and `PARTITIONBY` take columns. `ORDERBY` permits a scalar sort expression. |
| Filters and dates | `ISFILTERED`, `VALUES` and the single-input `ALL` overload accept a table or a column. Multi-column `ALL` requires columns. Date functions validate the dates input, so `TOTALYTD([Sales], 'Date'[Date])` is valid. For mixed signatures ripbi reports a known measure and leaves table expressions and calendar references available to the engine. |
| Statistics | In the tested model `MEDIAN([Sales])` accepted a bare measure while `MEDIAN('Orders'[Sales])` rejected a qualified measure. The A-aggregates and percentiles showed the same distinction. `LINEST` rejected a bare measure and evaluated a qualified measure. Its optional final Boolean flag can be a variable. |
| Sampling and query helpers | `SAMPLEAXISWITHLOCALMINMAX` requires columns for its axis and first sampled series. `DEPENDON` and `ALLSELECTEDREMOVE` require columns after their table input. |

The full per-position checks live in [arguments.rs](../src/dax/scope/arguments.rs).
Weekly time intelligence resolves a named calendar and keeps its owning table
reachable. The required primary category assignments depend on the function.

| Weekly functions | Minimum assignments |
| --- | --- |
| `DATESWTD`, `TOTALWTD`, `NEXTWEEK`, `PREVIOUSWEEK`, `DATEADD` and `PARALLELPERIOD` with `WEEK` | A unique week. |
| `STARTOFWEEK`, `ENDOFWEEK`, `OPENINGBALANCEWEEK`, `CLOSINGBALANCEWEEK` | A unique week plus a day category, such as Date or Day of Week. |
| `DATESINPERIOD` with `WEEK` | A unique week plus a primary column assigned to Date. |

A primary Week column identifies a week directly. A partial category such as
Week of Year needs a parent that identifies the period. Year plus Week of Year
works, as does a complete Month plus Week of Year. Year plus Week of Month
leaves the month ambiguous. The scan follows assignments on the referenced
calendar and defers unfamiliar category metadata to the engine. Column values,
sort order, and the result under a particular filter context are runtime concerns.
See [Microsoft’s calendar category guide](https://learn.microsoft.com/en-us/power-bi/transform-model/desktop-time-intelligence#period-uniqueness).

Visual calculations use the projected fields of their own visual. For example,
`LOOKUP([Revenue], [Year], 2024)` accepts a projected coordinate, while
`ISATLEVEL([Year])` requires a grouping level. A static PBIR matrix provides
both the field names and the Rows, Columns and Values roles. On other visuals,
legacy layouts and field-parameter-driven shapes, ripbi checks explicit argument
forms and limits name and role checks to what the report establishes.
Calling a visual-only function from a model or report measure is a broken
reference. See [visual.rs](../src/dax/scope/visual.rs) for the function list.
General arity, column data types, data-dependent results and ambiguous optional
series settings fall outside these checks. A missing field and a wrong
argument type appear separately on the same owning artifact.

## Qualified `Table[Name]` falls through to a global measure

The binder first tries a column on the named table. If it finds no matching
column, it looks for a model-wide measure, even when the table prefix is
stale. For example, after a measure moves to `Sales`, a reference written as
`'Date'[Total Sales]` still keeps the measure alive.

When both candidates exist, the column wins. Given `'Date'[Count]` and a
measure named `[Count]` on a different table, the qualified reference keeps
the `Date` column alive. The graph can add further targets for hierarchies or
calculation items. See [the edge catalog](graph.md#the-edge-catalog).
