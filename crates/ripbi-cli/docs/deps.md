# `ripbi deps`: explore dependencies

Before changing a measure, you may need to answer two questions. Which
columns and measures does it read? Which other objects and report visuals
use its result? `ripbi deps` shows both in one view.

Try this from the repository root:

```sh
ripbi deps "'Sales'[Sales]" --model "samples/AdventureWorks Sales.SemanticModel"
```

Read **Dependencies** for the inputs to `'Sales'[Sales]` and **Impact** for
the objects that depend on it. Add `--impact --depth 1` to see only its
immediate consumers. Use `--table Sales` in place of the measure name to
explore a whole table. A model alone is enough for its internal dependencies.
Include its reports to see where fields appear in visuals.

<!-- Maintainers: deps.rs and deps/render.rs implement this contract. -->

![rib deps --impact for the Profit % measure on Sales: no model object uses it, and three visuals on one report page bind it](../../../docs/media/deps.svg)

## Command forms

```
ripbi deps [OBJECT] [flags]
ripbi deps --table NAME [flags]
ripbi deps --type TYPE [flags]
ripbi deps [OBJECT] --model PATH [--report PATH]... [flags]
ripbi deps [OBJECT] --queries-from LOG [flags]
```

Pass the object name as the argument. Use `--model` and `--report` for file paths.

## Model and report inputs

ripbi looks for the model in this order:

1. The path in `--model`.
2. The `target` in `ripbi.toml`.
3. The model paired with the `--report` inputs. All reports must point to the same model.
4. A project in the current directory. With several candidates, an interactive terminal offers a picker.

Repeat `--report` to include multiple reports. It accepts report search directories
under the same [pairing rules as scan](scan/overview.md#inputs-and-pairing). A
`.pbip` adds the reports from that project. If there are no reports, you can
still explore the model. The header will read `X.SemanticModel · no reports`.

## Streams

| Content | Stream | Notes |
|---|---|---|
| The view: focused trees, diagrams, overview, closing line, JSON, plain records | stdout | the machine-readable side |
| Discovery/selection announce, header | stderr | one line each; the header names the model and counts the paired reports (`--verbose` gives the full path and names them) |
| Pairing and query-log notes (`!` by-name matches, `· ignored … bound to other models`, `· N logged queries …`) | stderr | the same tiered, capped lines as `scan` |
| Skip notices (parser drift, stale saved state, unresolved dataset references) | stderr | grouped under one header, above the view, in every mode — the JSON documents the graph, not the run |
| Consumer hint | stderr | under the closing line of a human view with an Impact section |
| Errors + hints | stderr | `error: …` / `hint: …` |

`-q/--quiet` suppresses everything on both streams; the exit code is the only output.

## Object lookup

References are resolved by the shared lookup in `ripbi-core`, so ambiguity rules and
suggestions behave the same here as in any future command. Accepted forms:

- member shorthands: `'Sales'[Sales]`, `Sales[Sales]` — match every member
  kind in the named table (column, measure, hierarchy, calculation item);
- an unqualified `[Name]` — matches the global measure of that name, every table's
  member of that name, and report measures;
- bare names — the global namespaces only: tables, measures, shared expressions,
  functions (so the issue's `"Sales"` matching both the table and its same-named
  measure is ambiguity, never a guess);
- every object's full display form — `table 'Sales'`,
  `hierarchy 'Date'[Calendar]`, `partition 'Sales'[Sales]`,
  `relationship 'Sales'[Key] -> 'Dim Old'[Key]` — is matchable verbatim, covering the
  kinds no shorthand addresses.

Ambiguity is never resolved silently:

```text
error: "Sales" matches multiple objects

  table    'Sales'
  measure  'Sales'[Sales]

hint: use a fully-qualified object reference, e.g. 'Table'[Name]
```

A reference matching nothing offers the nearest object by edit distance:

```text
error: object "'Sales'[Totla]" was not found

Did you mean:
  'Sales'[Total]
hint: object names are case-insensitive; quote the table: 'Table'[Name]
```

## Direction

Choose `--dependencies` to follow an object back to its inputs or `--impact`
to follow it forward to its consumers. The default shows both. The **Model**
section names other model objects, and **Reports** takes you to the report
bindings that use them. **Kept** gives reasons recorded with `ripbi_keep`.
If you supplied a query log, **Queried** shows observed use. See
[Logged queries](#logged-queries). An empty impact prints `└─ nothing`
and exits `0`.

`Kept` answers "why is this alive?" when no report is the reason. Each kept object
prints the annotation's reason — prefixed with the object unless it is the one asked
about, naming the kept table when the annotation sits on the table:

```text
'Sales'[Legacy]  column

Impact

Model
└─ 'Sales'[Legacy Total]  measure

Kept
└─ 'Sales'[Legacy Total]  kept: Used by the Finance Excel pivot (FIN-231)
```

An empty reason reads `kept (no reason given)`; a member of a kept table reads
`kept by table 'Archive': …`. The consumer and report filters leave `Kept` out: an
annotation is neither a visual, a model object, nor in a report.

Use `ripbi deps --impact --ignore-keep` with an object to match a
[`scan --ignore-keep` run](scan/keep.md). Impact still shows dependencies,
report bindings and logged queries. The `Kept` section disappears and the
JSON `kept` array is empty.

## Logged queries

`--queries-from PATH` (or `queries_from` in `ripbi.toml`) reads an export of
workspace monitoring's `SemanticModelLogs` `QueryEnd` events — the formats, the KQL
to export them, and the resolution rules are in
[Logged queries](scan/queries.md). Each object on the impact
slice that a logged query names directly gets a `Queried` line: how many queries, by
how many distinct users, the last day seen, the client applications, and
how many distinct reports the queries came from.

```text
'Sales'[Legacy]  column

Impact

Model
└─ 'Sales'[Legacy Total]  measure

Queried
└─ 'Sales'[Legacy Total]  queried 2× by 1 user · last 2026-09-30 · Excel
```

The line is prefixed with the object unless it is the one asked about. Like `Kept`,
the consumer and report filters leave `Queried` out: a logged query is neither a
visual, a model object, nor in an ingested report. A log's report ids are service
GUIDs, which no local report file carries, so they are counted, not matched to the
`Reports` section.

## Depth

`--depth N` traverses at most N edges from each root (minimum edge distance);
`--depth all` — the default — traverses to the leaves. `--depth 0` is a usage error,
not a silent empty view.

## Selection

`--table NAME` roots every member of one table; `--type TYPE` roots every object of one
kind (repeatable). Both together intersect: the members of the table with the kind.
Selectors choose where exploration starts — they never restrict what traversal reaches,
so a `Sales` root may reach `'Exchange Rates'[Rate]`. An unknown `--type` lists the
vocabulary (`table`, `column`, `measure`, `hierarchy`, `partition`, `relationship`,
`role`, `calculation_item`, `expression`, `function`, `report_measure`, `bookmark`,
`rdl_field`, `rdl_dataset`, `rdl_source`, `rdl_parameter`).
`bookmark` selects fully stale bookmarks. If a selector matches nothing,
ripbi reports an error.

## Filters

ripbi follows the dependencies within your chosen depth, then keeps the branches
that lead to a match.

- `--consumer TYPE` keeps downstream usages by that kind of consumer. `visual` hands
  the view to the report bindings (the Model section steps aside); a model kind prunes
  the impact tree and drops bindings — a binding is a visual's usage, not a measure's.
- `--in-report NAME` and `--on-page NAME` filter the report bindings by folded name. A
  binding whose site is unnamed never passes a filter it cannot be checked against.

Asking for a filter with `--dependencies` alone is a contradiction, not a silent no-op:
the run fails with a hint.

## Human output

The focused view prints the object, its kind, and one tree section per active
direction:

```text
'Sales'[Total]  measure

Dependencies
├─ table 'Sales'  table
│  └─ partition 'Sales'[Sales]  partition
└─ 'Sales'[Amount]  column
   └─ table 'Sales'  table  ↩ already shown

Impact

Model
└─ nothing

Reports
└─ Mini
   └─ P1
      └─ V1  visual
         └─ Values

'Sales'[Total]   uses 3 objects · used by 0 objects, 1 report binding
  check thin reports, Excel and XMLA clients before changing it; ripbi can't see them
```

The closing line, last because a terminal leaves it in view, counts what the
selection uses and what uses it (model objects and report bindings) and on a
terminal ends with the wall time. A selection of several objects names their count
instead. Under it, whenever the view has an Impact section, a dim hint says that
consumers ripbi cannot see (thin reports elsewhere, Analyze in Excel, XMLA clients)
are not in it; with `--queries-from` it names the consumers outside the log's window
instead. `--dependencies` alone shows no Impact, so no hint. The overview is its own
summary and ends with its `Try:` list.

The projection rules: a node on the current path prints `↺ cycle`; a node expanded
anywhere earlier prints `↩ already shown` instead of duplicating its subtree; children
are identity-sorted. Meaning never depends on colour — the markers are characters, and
the TTY/`CLICOLOR_FORCE`/`NO_COLOR`/`TERM=dumb`/`--no-color` rules are scan's.

When the tree would flood the terminal, the human view stops expanding at a fixed
budget, marks each cut branch with `… N additional branches`, and closes with the
reachable count and pointers at `--depth`, `--graph`, and `--json`. **`--plain` and
`--json` never truncate.**

With no object and no selectors the command prints the compact overview — never the
whole graph:

```text
Dependency graph

6 model objects
7 dependency edges
1 report bindings

By type
  Measures      2
  Columns       2
  Hierarchies   0
  Relationships 0
  Other         2

Try:
  ripbi deps "'Table'[Name]"
  ripbi deps --table Sales
  ripbi deps --type measure
```

`--graph` draws each root's slices as a layered topology diagram instead of a tree:
layers are BFS distances from the root, arrowheads point at the used side (away from
the root for dependencies, back at it for impact). Cycles and long jumps stay unrouted
— the tree and machine modes show them exactly. Past 24 nodes the diagram degrades to
a numbered legend rather than unreadable output.

## `--plain`

One typed record per line, tab-separated, for `grep`/`cut`/`awk`. Never truncated.

```text
dependency	'Sales'[Total]	'Sales'[Amount]	measure_expression
impact	'Sales'[Total]	'Sales'[Margin Color]	measure_expression
binding	'Sales'[Total]	Mini	P1	V1	Values
kept	'Sales'[Legacy Total]	'Sales'[Legacy Total]	Used by the Finance Excel pivot
queried	'Sales'[Legacy Total]	2	2026-09-30 09:45:00.0000000	1	Excel
```

- `dependency` — graph orientation: consumer, what it uses, provenance key.
- `impact` — the queried-object side first, then what uses it.
- `binding` — object, report, page, visual, and the binding role (`Values`) or machine
  kind (`filter`, `sort`, `drillthrough`, `conditional_formatting`, `alt_text`,
  `app_code`); `-`
  for an absent level.
- `kept` — the kept object on the impact slice, the annotated object (itself, or its
  kept table), and the reason, with tabs and line breaks inside it turned into
  spaces.
- `queried` — an object on the impact slice logged queries name, the query count,
  the last timestamp as exported (`-` when absent), the distinct user count, and the
  comma-joined client applications (`-` when none).

Selector runs merge their roots' slices and drop duplicate records. The overview prints
count records instead (`objects`, `edges`, `bindings`, then one `type	count` line per
bucket).

```console
ripbi deps "'Sales'[Total]" --plain | cut -f1
ripbi deps "'Sales'[Total]" --plain --impact | grep $'\tvisual_binding'
```

## `--json`

The graph itself, not either presentation — `schema_version` 1, pretty-printed with a
trailing newline. Never truncated.

```json
{
  "schema_version": 1,
  "root": { "id": "'Sales'[Total]", "type": "measure" },
  "nodes": [ { "id": "'Sales'[Amount]", "type": "column" } ],
  "edges": [
    {
      "from": "'Sales'[Total]",
      "to": "'Sales'[Amount]",
      "kind": "dependency",
      "provenance": "measure_expression"
    }
  ],
  "bindings": [
    {
      "object": "'Sales'[Total]",
      "report": "Mini",
      "page": "P1",
      "visual": "V1",
      "bookmark": null,
      "mobile": false,
      "binding": "Values",
      "kind": "visual_binding"
    }
  ],
  "kept": [],
  "queried": []
}
```

- `nodes` and `edges` are the union of the active slices; edges keep the graph's
  orientation (consumer → producer) with `kind: "dependency"`, except edges only the
  impact slices reached, which are flipped so `from` is always the queried-object side
  with `kind: "impact"`.
- `provenance` is the snake_case machine key of the relationship — the same key
  `--plain` emits (`measure_expression`, `hierarchy_level`, `table_member`,
  `model_key`, `default_row_label`, `power_query`, `binding`, …).
- `bindings` keep the full site identity: report, page, visual, bookmark, the
  phone-layout marker, the role, and the machine kind. `page_display_name`
  gives the tab label when available. `page_refresh_change_detection` identifies
  the page that polls the model-designated measure. Selector runs — several roots —
  set `root` to `null`.
- `kept` lists each object on the impact slices a `ripbi_keep` annotation keeps:
  `object`, `annotated` (the object itself, or its kept table), and `reason` (empty
  when the annotation gives none). Empty unless `--impact` is in the view.
- `queried` lists each object on the impact slices that `--queries-from` logged
  queries name: `object`, `count`, `last_seen` (as exported, or `null`), `users` (a
  distinct count), `applications`, and `reports` (service report ids from the
  queries' `ApplicationContext`). Empty without a log or `--impact`.
- The overview prints its counts shape: `objects`, `edges`, `bindings`, and a
  `by_type` object.

```console
ripbi deps "'Sales'[Total]" --json | jq '.edges[] | select(.provenance == "measure_expression")'
ripbi deps "'Sales'[Total]" --json | jq '.bindings[] | .report + "/" + .page'
```

## Exit codes

`deps` is inspection, not a verdict. There is no findings code.

| Code | Meaning |
|---|---|
| 0 | the requested view was produced — including an empty one |
| 2 | usage, discovery, lookup, or analysis error |

## `ripbi.toml`

`target` and `reports` participate in the input ladder exactly as in scan, and
`queries_from` supplies the query log when `--queries-from` is not passed, and
`queries_item` picks its model when `--queries-item` is not (see
[`ripbi.toml`](config.md)). There is no `[deps]` section; `[scan].ignore` does not apply here — a dependency view must show
what the graph says, ignored or not.

## Known boundaries

- Report sites are not model objects: bindings ride beside the graph as provenance, so
  a visual never appears in the Model tree.
- The auto date/time machinery appears like any other engine relationship — impact on
  a varied date column reaches `LocalDateTable_*`; scan's separate verdict section is
  the liveness view of the same machinery.
- M-named columns (the Power Query supply chain, issue #39) are deliberately not
  edges; they appear in scan findings, not in a dependency tree.
- The diagram view is for focused slices; the degradation threshold (24 nodes) is a
  readability floor, not a data limit — `--json` always carries the complete slice.

## The scan → deps workflow

`scan` answers *is this used?*; when a finding needs a second look, `deps` answers *why
does it exist and what goes with it*:

```console
ripbi scan --type measure
ripbi deps "'Sales'[Legacy Total]" --impact   # everything that references it, transitively
ripbi deps "'Sales'[Legacy Total]" --dependencies   # what it pulls in
```

The `used_by` annotation on a finding shows one hop; the impact view shows the whole
chain at once — the deletion-planning view of the same graph.

## Paginated lineage

`ripbi deps Invoice.rdl` gives a report overview. Use `--report Invoice.rdl` with an object
operand or type selector for focused lineage. For example,
`ripbi deps --report Invoice.rdl --type rdl_field` shows report-local fields.
Add `--model Sales.SemanticModel` to follow dataset queries into the model. A model object's
impact identifies the report, source and dataset that query it. Explicit output aliases in
top-level DAX ROW and SELECTCOLUMNS projections and verified MDX unique names also provide
field-level lineage. Other query shapes retain dataset-level attribution.

## Physical inputs

```sh
ripbi deps "'Sales'[Amount]" --model Sales.SemanticModel --sources --json
```

Use `--sources` to see physical paths for the selected objects' tables and
their upstream dependency tables. Without a selection, the overview includes
the whole model. A shared path keeps its complete consumer list so that a
narrow selection cannot make another consumer disappear. This is table-level
context. A measure's home table alone does not establish a column dependency.

The [source rows](scan/json.md#physical-sources) have the same shape as in a
scan. Usage is unknown where coverage is incomplete. Check other models,
thin reports and Excel before changing a source.

## Follow a source column to a visual

```sh
ripbi deps --model Sales.SemanticModel --source-column Gross
ripbi deps "'Sales'[Total]" --model Sales.SemanticModel --lineage
ripbi deps --model Sales.SemanticModel --visual "Revenue card" --json
```

`--lineage` adds Power Query steps and downstream visual paths. Use it with
an object to inspect data columns in the dependency slice, or without an
object to see the model. `--source-column` and `--visual` each enable the same
view and filter it by exact source field name or visual ID/title. Combine both
to check a specific path. These options work in human output and JSON.

For example, the warehouse field `Gross` can become `Unit price`, then
`Final`. If the model column `'Sales'[Amount]` declares `sourceColumn: Final`,
its lineage includes both renames and that final mapping. A visual bound to
`'Sales'[Total]` appears when the measure uses the column. Starting with the
visual returns the same steps in source-to-consumer order.

JSON adds a `column_lineage` array. Each row has a model `table`, `partition`,
`model_column`, `origin` query step, optional physical `source`, `source_column`,
`steps`, `stopped` reason and `visuals`. A step gives the query, step name,
operation and input/output names. Each visual includes its model `path`,
report, page, visual ID, available labels and binding site. The visual path
is one shortest field path for that binding.

A relationship alone does not mean a visual reads either key column.
Lineage follows explicit uses of the keys, including DAX references. For
example, a card showing `SUM(Sales[Amount])` has a path from `Amount`.
A relationship on `Sales[CustomerID]` does not add a path from `CustomerID`
to that card. Marking a column as a model key or default row label also
does not create a field path. A sort-by column does supply the field it
sorts. Use `deps --impact` to explore structural connections too. Scans
still retain keys required by active relationships.

- Explicitly removed fields have no model target or visuals. A mention during
  preparation never counts as a consumer.
- Combinations can have several origins. Named nested joins and literal
  expansions keep left and right columns distinct.
- An unsupported step, ambiguous join, dynamic name, native query or traversal
  limit leaves a visible reason. Inspect the remaining downstream path even
  when the source name is unavailable.

No M is executed. See the [static Power Query rules](https://bgarcevic.github.io/ripbi/m-lexing.html#column-lineage).
