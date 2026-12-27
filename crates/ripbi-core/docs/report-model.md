# Report AST

A report tells ripbi where a model field is used. For example, a page filter
on `'Date'[Year]` can be the only reason that column stays alive.
`ReportModel` records the field and the site that uses it so the graph can
resolve the name and explain the result.

## What is modeled, and what is not

| Input | What the reader records |
|---|---|
| PBIR or legacy Layout | Report identity, model connection, desktop and phone pages, visuals, field wells, filters, sorts, drillthrough, conditional formatting, tooltip references, bookmarks, and report-level measures. |
| Fabric app | Rayfin query text in `code` carries the receiving connector, source file, and line. Fabric-only apps record source literals and imported raw DAX. |
| Excel workbook | Sheets as pages. PivotTables, slicers, timelines, and CUBE formula cells as visuals. Fields retain their `FieldTarget::Mdx` unique names. A query on an OLAP connection can also contribute a `ReportQuery`. |
| Paginated report | Report-scoped datasets, fields, parameters, connections, and expression sites in the `paginated` member. |

See the [source format guide](formats.md) for how each reader finds this
evidence. Report-level measures in a PBIR project live in
`reportExtensions.json`.

A separate `definition.mobile/` page tree can contain a visual that only phone
users see. Its pages go into `ReportModel::mobile_pages` and supply roots just
like desktop pages. Report-level state, measures, and bookmarks come from the
desktop tree. The per-visual `mobile.json` in that tree describes placement
and styling. Its selectors in the sample corpus name fields already bound by
the visual, so the reader skips that file.

The reader uses `pages.json`'s `pageOrder` to check whether a bookmark refers to
a deleted page. The AST omits navigation order, landing page, theme, resource
packages, diagram layout, and literal selections such as the *year chosen* in
a filter. It retains the *field* the filter applies to.

## Power BI semantics the types don't show

**Model sharing.** Each report has its own `ReportModel`. The analyzer
combines their bindings when they share a semantic model. A [`BindingRef`]
identifies the page, visual, bookmark, and kind of use. Its owning report's
name completes the explanation.

**Slicers.** Look for a visual with `visual_type: "slicer"`. Its field well
identifies the model field the slicer uses.

**Bindings are written-form, never resolved.** PBIR binds structured JSON entity trees
(`Column`/`Measure`/`HierarchyLevel`/`Aggregation`, plus inline `NativeMeasure` DAX); legacy Layout binds written names.
Both normalize into `FieldTarget`, which keeps the column-vs-measure discrimination the
entity states outright. Resolution against `ModelIndex` is the graph layer's job; a
`Measure` target should resolve against *report* measures first — within its report, a
report measure shadows a model measure of the same name — then the model.

**Query aliases are the parser's problem.** PBIR filter condition trees introduce
aliases (`From: [{Name: "p", Entity: "Product"}]`, then `SourceRef: {Source: "p"}`).
By the time a filter reaches this AST, `Filter::references` holds alias-resolved
targets. Anything the parser cannot resolve lands in `FieldTarget::Written` — kept
rather than dropped, because a binding we cannot read is still a binding.

**Placement.** The visual facts retain the page-relative rectangle and canvas
size when available. Resolve group offsets before testing for overlap.
The off-canvas check only inspects the desktop layout. A visual outside the
page still contributes all its bindings.

**Hidden is not dead.** Hidden pages and locked/hidden filters still apply; every flag
here is display-only, never liveness. Inactive projections bind too — they are one
toggle away from live.

**Applicable bookmark state is a root.** Applying a bookmark re-applies its saved filters and
projections, so a field kept alive only by a bookmark is still alive. Bookmark
bindings enumerate with `bookmark` set, alongside the page and visual they
captured. One bound: a section whose page the report no longer defines is not
a binding — Power BI leaves deleted pages' sections inside bookmarks forever,
and a filter on a page nobody can reach would keep its columns alive with no
way to re-apply it. Those sections live in `Bookmark::stale_sections` for
unused-chain explanations (see the bookmark staleness rule in
[formats.md](formats.md)); `ReportModel::bindings` never enumerates them. A
bookmark with only stale sections and no report-level filters is itself unused.

**Report measures bridge both directions.** A report-level measure's DAX body
references model objects (so `ReportModel::dax_expressions` is an expression source on
top of `TabularDatabase::dax_expressions`), and visuals reference it by name. Its graph
identity is `ObjectId::ReportMeasure` — deliberately not `ObjectId::Measure`, so a
report measure can never be conflated with a model measure of the same name. It is a
graph node, not a root: a report measure no visual binds and no other DAX names is
dead, like any other object (see [graph.md](graph.md)).

**Tooltip pages are report-internal references.** A visual's `tooltip_page` keeps a
*page* reachable, not a model object, so it lives on the AST but never enumerates as a
binding. The page's own visuals bind fields like any other page's.

## Bindings hide in unobvious places

Mirroring the model side's rule for expressions: missing one binding site means the
objects it references get no roots and are reported unused — a false positive the scan
design forbids. `ReportModel::bindings` is the single enumeration; a new binding-bearing
field must be added there or it is silently invisible to reachability. Beyond visual
field wells, report-side roots also live in:

- report-, page-, and visual-level filters (`filterConfig`) — the declared field *and*
  the fields inside the condition tree
- enabled DirectQuery page-refresh change detection. The page implicitly binds the
  measure marked with `ChangeDetectionMetadata` in the paired model.
- drillthrough parameters (`pageBinding.parameters[].fieldExpr`)
- sort definitions (`sortDefinition.sort[].field`)
- conditional-formatting rule keys
- bookmarks' saved filters — at all three levels, mirroring a live report:
  report-level (`explorationState.filters`), per page section, and per visual —
  and their saved projections
- report-level measures, whose *bodies* consume model objects even though the measure
  itself is report-owned

## Provenance vocabulary

A binding's site answers "where does this come from", which later powers explanations
like `'Sales'[Amount]` ← visual `Card 1` on *Sales overview* (page 2) and per-report
slicing:

| Field | `None` means |
|---|---|
| `page` | report-level (report filter, or a report measure reference) |
| `visual` | page-level or report-level |
| `bookmark` | a live binding, not saved state |

The kind (`FieldWell { role }`, `Filter`, `Sort`, `Drillthrough`,
`ConditionalFormatting`, and, outside the page tree, `Code` for a Fabric app literal
and `Query` for a workbook connection's query) says what the binding *does*; the role string preserves the
well's name as written (`"Category"`, `"Y"`, `"Tooltips"`). The `mobile` flag says
which surface the binding lives on — the desktop tree or the phone layout
(`definition.mobile/`); both bind identically, the flag exists so an audit of a
survivor names the right surface (issue #49).

[`BindingRef`]: ../src/report.rs
