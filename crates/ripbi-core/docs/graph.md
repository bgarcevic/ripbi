# Graph and liveness rules

Suppose a card displays `[Total Sales]`, and the measure reads `Sales[Amount]`.
The card gives ripbi a starting point. Following the measure's dependencies
marks both the measure and the column as used. Remove the card and the next
scan looks for any *other* way to reach those objects. For help interpreting
the results, see [What counts as unused](https://bgarcevic.github.io/ripbi/unused.html).

## Shape

ripbi builds one `DependencyGraph` per semantic model. Each node represents an
`ObjectId`, including objects with no references. Each edge points from an
object to something it uses. Its `Provenance` records the reason, such as a
measure expression or a role filter. `consumers_of` reads those same edges in
reverse when you ask what depends on an object.

The graph shares one set of starting points, called *roots*, across all checked
reports. A visual, page filter, or applicable bookmark can supply a root. The
binding records which report and site supplied it. A fully stale bookmark has
its own node so ripbi can explain which fields it used to reference. Those
historical edges do not keep the fields alive.

## The conservatism rule

If a reference could mean more than one object, keep every plausible target.
Otherwise a scan could recommend reviewing an object that a report still
needs. For example, an unqualified `[Name]` can refer to a measure or a column
on the home table. Use all the matches for dependency edges.
`UnqualifiedMatches::primary` is suitable for display only.

## The edge catalog

**DAX references.** For every expression from `TabularDatabase::dax_expressions` and
`ReportModel::dax_expressions`, every reference binds through `dax::bind` and edges to
each target carry the expression kind as provenance. This is the only path a measure's
body, a calculated column, a KPI, an RLS filter, a calculation item, or a function body
can keep anything alive.

**Extended resolution.** Beyond the binder's own answers, a qualified `'Table'[Name]`
also keeps a same-named hierarchy (`ISINSCOPE('Date'[Calendar])`) and, when the table is
a calculation group, a same-named calculation item
(`'Time Intelligence'[YTD]`) alive. A qualified reference matching **nothing** keeps its
qualifying table alive — the nearest resolvable candidate the written form asserts.
Unqualified, bare, and call references that match nothing keep nothing alive: there is
nothing resolvable to point at.

**M references.** A Power Query partition reads inputs and produces columns.
The graph follows these rules for partitions and shared expressions. See
[Power Query (M) lexing](m-lexing.md) for the shapes recognized by `m::bind`.

| If the expression names… | What happens when its owner is used |
|---|---|
| A shared expression, such as a parameter or staging query | Keep the expression and follow its dependencies. |
| A table, such as `#"Dim Lookup"` in `Table.NestedJoin` or `#"Dim Lookup"[Key]` | Keep the table. Deleting its query could break refresh. A partition's reference to its own table adds no edge. |
| A column, such as `each [Amount]` or a column-name argument to `Table.ExpandTableColumn` | Record the mention on a data column's finding. A model can stop loading the column while M continues to produce it. Removing it from the query itself may require changes to the named steps. |

A partition can keep its inputs alive only if the graph can reach the
partition. Column mentions appear in `UnusedObject::named_by_m`, the
`named_in_power_query` JSON field, and the terminal annotation
`⭘ Power Query also names it`. Only data columns receive this context. A
calculated column can share a name with an M output column by coincidence.

Matching is by identifier tokens, case-insensitively: names inside comments and
unrelated strings do not count (the one deliberate narrowing against the old substring
scan, which this rule replaced), while bare identifiers still over-mark — most are
`let` variables that resolve to nothing. Unresolved references stay data, never errors.

**Dynamic M parameters.** A dynamic M query parameter is a shared expression whose
view-time values come from a model column, so a report slicer feeds the M query
directly (issue #50). The model records the binding in two halves: the column carries
an anonymous marker extended property (`ParameterMetadata` with `"kind": 1`), and the
parameter expression names the column — `parameterValuesColumn: DaysList.Days`. Only
the second half is modeled: a consumed parameter keeps its bound column alive with the
`dynamic M parameter binding` provenance, because deleting the column breaks the
binding and every partition whose M consumes the parameter. The chain is report →
consuming table → partition → parameter (M references) → bound column, so the column
needs no DAX or report reference of its own. The edge flows one way only: an
unconsumed parameter is itself dead, and its bound column dies with it; a binding
naming a column the model no longer has keeps nothing alive (misses are data). The
other `ParameterMetadata` shapes are not bindings: `"kind": 2` marks field parameters
and `"version": 0` marks what-if parameters — both stay unmodeled, since their columns
are kept alive by ordinary DAX (`SELECTEDVALUE`) and report references.

**Report bindings.** Every `ReportModel::bindings` target is a reachability root with
its provenance. Measure targets resolve report-first: within its report, a report
measure shadows a model measure of the same name. `Aggregation` unwraps to its inner
field; `HierarchyLevel` keeps the hierarchy and the level's underlying column;
`Written` falls through the same ladder as a written qualified reference. A
`NativeMeasure` roots every object its DAX names (report measures first for an
unqualified name, plus any model column of that name, since an iterator may
read it in row context); each reference that names nothing is its own broken
binding, written as the column or measure it names, while columns of a `VAR`
table and query-time names never break. The phone
layout's pages (`ReportModel::mobile_pages`, issue #49) enumerate like any other
page's: a field bound only by a `definition.mobile/` visual is live, because phone
users see it, and its roots carry the `mobile` marker so an audit can tell the two
layouts apart.

**App evidence.** `possibly_used()` compares normal reachability with another
run excluding uncertain app roots and their selection edges. Both runs apply
the same rules for bridges, relationships, kept objects, roles and logged queries.
The difference includes dependencies of tentative roots. Only objects unreachable
in the inclusive run qualify as unused. Bare-name matches are tentative.

A direct `EVALUATE 'Sales'` result, including one followed by `ORDER BY`, keeps
the returned columns. A table argument to `COUNTROWS` or `SELECTCOLUMNS` does
not by itself keep every column. Snapshot builders use the same explicit
projection rule. Other query consumers retain their conservative schema policy.

**Fabric-app literals.** A Fabric app's `ReportModel::code` literals are roots too,
with a `BindingSite::Code` site carrying the source file and line. Rayfin sites also
carry the connector whose query argument supplied the text. A literal carrying `[` or `EVALUATE`
uses the DAX binder, including row scopes inside iterators. Imported raw queries
use the same binder. A DAX `MPARAMETER` assignment keeps the named shared M
expression alive, including in an interpolated template. For apps with only a Fabric manifest, a whole literal also resolves as a bare
name — a table, a measure, or a column. Bare column names are scoped: they bind the
same-named columns of the tables the app names anywhere (as a literal or inside its
DAX), falling back to every same-named column in the model when no named table has
one, because an app composing `'${table}'[${column}]` writes the column name with no
table beside it. A literal that matches nothing is text — a label, a route, a CSS
selector like `[data-id]` — and never a `BrokenBinding`: the app's literals
can also match names in labels and examples.

Breakage is claimed only inside an *anchored* DAX literal: one carrying `[` or
`EVALUATE` in which at least one field reference resolves against the model — the
evidence that the literal is a query against this model at all. Every other field
reference in it that does not resolve becomes a `BrokenBinding` at the literal's
`Code` site (`TableNotFound`, `FieldNotFound`, or `MeasureNotFound` for an
unqualified name), and one that resolves onto a broken artifact becomes
`BoundArtifactBroken` (`graph/broken.rs`, `code_breakage`). The usual resolution
allowances apply (`field_resolves`), with one difference: the query-time names are
the whole app's. An app splits a query at its `${…}` interpolations, so a name one
literal introduces (`SUMMARIZECOLUMNS(…, "Total", …)`) is often read in another
(`ORDER BY [Total]`) or in another file, and every DAX string in every literal of the
app counts. A literal whose references all fail has nothing to anchor it and is not
read — an under-claim, as breakage must be.

**Excel MDX names.** A workbook's pivot, slicer, timeline, and CUBE bindings are
`FieldTarget::Mdx` unique names (issue #172). `[Measures].[X]` resolves as a
`Measure` binding (KPI variants included). Any other dimension must be a table
(`TableNotFound` otherwise); a table alone (`[Ship Date]`) roots the table. Its
next segment is the column when one matches — every column is an attribute
hierarchy in MDX — else a user hierarchy, whose third segment roots the level's
column through `HierarchyLevel`'s rules. Only `exact` names (what Excel stored for
a field) flag a missing hierarchy (`FieldNotFound`) or level (`LevelNotFound`); a
name scanned out of MDX text may go on with a member name, so it claims only a
missing table or measure and otherwise keeps the table.

**Workbook queries.** `ReportModel::queries` — a workbook connection's DAX or MDX
command — resolve with the query-log resolver and root with a
`BindingSite::Query { connection }` site. A queried table also roots its columns,
as a logged table query does, since `EVALUATE 'Sales'` returns every column. A miss
is a query-local name, never a `BrokenBinding`.

**Date-hierarchy bindings over a variation.** A visual's date hierarchy under auto
date/time is written against the *varied* (base) table — `HierarchyLevel` with a
`PropertyVariationSource` — but the hierarchy lives on the engine's hidden
`LocalDateTable_*`. When the named table carries no such hierarchy, resolution follows
the model's declaration: the varied column's `variation` names the relationship (and
the default hierarchy), and the binding lands on the related date table's hierarchy
and level column. If the serialization dropped the variation object, the relationship
is found by shape instead — the one touching the varied column whose other endpoint is
a flagged auto date/time table. Without a resolution the coarse fallback applies: the
table the binding names stays alive.

**Calculation-item selection.** A report binding that lands on a calculation-group
column — a slicer over the field column, a filter naming an item — can select any of
the group's items at query time, so it keeps every item of the group alive, carrying
the binding's provenance. Written uses only: structural liveness of the group (its
table kept alive by one explicitly named item) deliberately does not spread to the
unselected items. DAX that references the column without naming an item
(`'Date Role'[Date Role] = "By Ship Date"`) currently keeps only the column alive —
the string is data, not a reference the lexer can bind.

**Kept objects (issue #151).** An object carrying the `ripbi_keep` annotation
(`TabularDatabase::kept_objects`) is a root beside the report bindings — the model's
own declaration that a consumer ripbi cannot see reads it. It is live, and so is
everything it references: the inputs of a measure Excel reads are needed too, which is
why the annotation roots instead of suppressing a finding. A kept table seeds every
member (columns, measures, hierarchies, calculation items, partitions), not just
itself, since containment only flows member → table. A kept relationship counts as
activated: its key columns seed the weak pass directly, so they stay live even when
it is inactive, but — like every relationship — it never keeps its tables alive.
Kept objects live in `DependencyGraph::kept`, not in `roots`, so `roots()` stays the
report bindings and the scan summary's root count is unchanged; `kept_by` answers
which annotation keeps an object (its own, or its kept table's).

**Report measures are nodes, not roots.** An unused report measure is dead — it is
exactly the accumulated bloat this tool looks for. Its body's references stay alive
only through it, so they die with it, annotated.

**Stale bookmarks.** A bookmark with at least one saved section, no applicable
sections, and no report-level filters is an unused node. Its saved filters and
projections on deleted pages carry `stale bookmark` edges for dead-chain
explanations, but those edges never confer liveness. A bookmark with any live
section or report-level filters remains a root site for its applicable bindings;
a bookmark with no sections is page-independent and is not a finding.

**Containment.** A used member — column, measure, hierarchy, calculation item — keeps
its table alive. A used table keeps its partitions, its relationships, and its
engine-managed columns alive (calculated-table columns, calculation-group columns, and
calendar columns are materialized with the table and cannot be dropped independently).
A table also keeps the columns it designates as its model key (`isKey`) and
default row label (`isDefaultLabel`). These table-to-column edges carry the
`model_key` and `default_row_label` reasons. A table unreachable from every
root stays unused even when it declares both designations.

**Sort-by, group-by, hierarchy levels.** A used column keeps its `sortByColumn` and
`groupByColumns` alive; a used hierarchy keeps its levels' columns alive. Dead chains
form the other way: an unused sorted column drags its unused sort column along,
annotated.

**Relationships.** Live if either endpoint table is reachable. An **active** relationship
keeps **both** key columns alive; an **inactive** one is live only when a live DAX
reference (`USERELATIONSHIP`) activates it — switching one on at query time is DAX's
job, and nothing else can. Unactivated, the relationship is itself a finding, and its
key columns are findings chained under it (`only used by … (also unused)`).

**Role permissions.** Roles keep their granted tables and their object-level (OLS)
columns alive — a grant and a `none` revocation both count, since dropping either object
breaks the role on deploy. A kept-alive column carries its table along through
containment for the same reason. Roles themselves are seeds, never findings, because
security configuration is not bloat.

## The relationship rule and the two-pass traversal

The subtle decision: a live table keeps its relationships and key columns alive, but a
key column kept alive *only* as a relationship endpoint does **not** keep its table
alive. A table referenced by nothing but a relationship is still unused — deleting it
together with the relationship is safe, and in a star schema where every table is
related, this is the difference between table findings and none.

The one exception is a **bridge**: a table on the filter path between two distinct live
tables. In a snowflake `Sales → Bridge → User`, a filter on `User` reaches `Sales` only
through `Bridge`, so deleting `Bridge` breaks the report even though nothing references
it. Filters run from the "to" (one) side to the "from" (many) side, and back again when
the relationship filters both ways (`crossFilteringBehavior: bothDirections`, or
one-to-one; `automatic` or an unknown value counts as both ways too). Only active or
`USERELATIONSHIP`-activated relationships carry filters. Direction matters: a dead `Date`
dimension filtering two live fact tables carries nothing *between* them, so it stays a
finding. A bridge joins the strong set with everything it keeps (its partitions and
relationships, not its other columns), and the search repeats until no new bridge
appears. Bridges are not edges, because a bridge is live only when *both* ends are, and
no single edge can say that.

One plain BFS cannot express that (containment would drag the far table in), so
reachability runs two passes and the policy falls out of what each pass excludes:

1. **Strong pass** — from the roots over every edge except relationship endpoints and
   the inactive-relationship edges. Containment fires; the result is everything that
   can keep its table alive.
2. **Weak pass** — extends the strong set over every edge *except* containment and the
   inactive-relationship edges. The relationships of live tables and their active key
   columns join here, without propagation into tables; an inactive relationship joins
   only through a live `USERELATIONSHIP` reference, whose Dax edge the strong pass
   already carries.

Unused = every node in neither pass. For any unused object, every referencing object is
provably either itself unused, a weakly-live key column, or the table of an inactive
relationship the relationship cannot keep alive — which is exactly the
`also_unused: false` case in `UsedBy`, and the reason `unused_objects` needs no
special-casing to annotate chains.

## Zero roots means everything is unused

A graph with no roots has no starting point, so traversal reaches no objects.
Check all sources of roots when investigating an apparently empty scan. A
security role, a `ripbi_keep` annotation, or an observed query can supply
roots alongside report bindings. At the application layer, `ripbi scan`
normally asks for a connected report. With `--allow-no-reports`, it skips a
model for which it has no connected reports.

## The second verdict: auto date/time is a provenance question

Reachability answers "does anything keep this alive?" For the engine's auto date/time
machinery (`LocalDateTable_*` / `DateTableTemplate_*`) that answer is misleading, because
the framework relationship to the user's date column keeps the machinery alive for as
long as that column is used — a framework-generated edge, not a real consumer. So the
graph carries a second, deliberately *non-reachability* verdict beside `unused_objects`:
`auto_date_time_tables` reads the same resolved roots and the same reachability set with
a different question — does a *report binding* land on the machinery?

- **In use** — a `Provenance::Binding` root (or selection edge) lands on the table or
  one of its members. Alive and used; the advice is to replace it with a real date table.
- **Unused by reports** — nothing binds it, yet reachability keeps it alive: pure bloat
  no dead-code finding can express, because the object is not dead. Disable auto date/time.
- **Dead** — reachability never reached it; its own finding moves into the section so
  the verdict and the dead chain read together.

The flags identifying the machinery (`is_local_date_table`, `is_template_date_table`,
`is_private`) are display-only metadata and never touch either verdict's inputs.

## The inverted question: broken bindings (issue #60)

Where the liveness question is "does anything keep this alive?", the broken-bindings
records (`broken_bindings`, built in `graph/broken.rs`) ask the opposite: did a
written report binding name anything at all? During root construction every binding's
resolution is classified — resolved, resolved only to its qualifying table (the field
is gone), or resolved to nothing — and the misses become `BrokenBinding`s carrying the
binding's full provenance (`BindingEdge`), the written `FieldTarget`, and a
`BrokenReason`. A second, standalone pass walks every DAX expression the model and the
reports own. `broken_artifacts()` reports each owner with unresolved field references
once, whether or not a visual binds it; report measures are distinguished by their
position in the input report slice. A binding that *resolves* onto such an artifact
stays a root and also reports inherited breakage (`bound_artifact_broken`). Neither
finding changes reachability.

The conservatism rule inverts: a liveness claim may over-keep, a breakage claim must
under-claim — a false "broken" is itself a breakage claim. So the classification never
flags what the machinery might resolve: KPI-suffixed measure variants (`… Goal`,
`… Status`, `… Trend`, `… Value`) resolve when the base measure exists; a
variation-flavored hierarchy the variation machinery cannot resolve stays silent
(rather than risk calling auto date/time serialization drift a breakage); a
same-named hierarchy or calculation item behind a stale column qualifier resolves;
a qualified field miss on a *calculated* table resolves when the name is lexically
visible in that table's partition expression — its string literals, the constructor
defaults, the columns it writes, and every column of the tables it references, the
over-approximation of an output schema the TMDL never declares; and a `Written`
reference the parser could not structure never flags. The
qualifying-table fallback keeps its liveness role unchanged — the records ride along,
they never move a node in or out of the unused set.

## The deps view

The per-object exploration view is pure CLI rendering over the queries this
graph already answers: `producers_of` (upstream), `consumers_of` (downstream),
`roots_of` (the report bindings beside the graph), and — since the `deps`
command landed — the multi-hop slices `dependencies_of`/`impact_of`
(`graph/slice.rs`: BFS with a depth cutoff, cycle-safe, the *induced* edge
set, every edge followed). The visual impact query uses the same edges.

Column lineage uses `visual_lineage` to find one shortest field path per
visual binding. It follows strong-pass edges except the table metadata
that retains model keys, default labels and engine-managed columns.
This keeps a visual that reads a measure from appearing to read every
relationship key on the measure’s home table. Explicit DAX references,
sort columns, groups and hierarchy levels still supply paths.

`graph/provenance.rs` carries the stable snake_case machine keys beside the
`Display` phrases, and `lookup.rs` resolves user-written references to
`ObjectId`s (shared, never `deps`-specific).

### Following a filter between tables

To trace how a date selection reaches sales, start with the relationship
index in `filter_paths.rs`. For example, an active relationship from the
date dimension to the sales fact table can filter orders by order date.
A second, inactive relationship can connect the same tables by ship date.
The query treats those as two routes with different columns. A caller can
ask which measures or calculation items explicitly activate the second join
with `USERELATIONSHIP`.

`FilterGraph::query` follows a specified pair of tables.
`FilterGraph::long_paths` visits model-wide routes of at least three hops
in descending hop count. Both follow filter direction and visit each table
at most once per route. See the [filter paths guide](https://bgarcevic.github.io/ripbi/filter-paths.html)
for the commands, paging, and inactive relationship setting.

## Determinism

Node and edge construction follows model and report source order; identical
`(from, to, provenance)` triples dedupe; `unused_objects` sorts by `ObjectId` (folded
names, so case never changes the order), and `broken_bindings` sorts by where the
binding lives (report, page, visual, bookmark, layout), then the written target, then
the reason. Two runs over the same input produce the same
output, byte for byte.
