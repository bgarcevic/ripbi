# Power Query (M) lexing and reference resolution

Suppose a partition joins `Sales` to a staging query called `Customers` using
`Table.NestedJoin`. Refresh needs that query. The same partition may mention a
column in a type conversion. This tells ripbi where the column comes from,
but a report or DAX expression must still use the column for that mention
to matter to its usage verdict.

The tokenizer in `src/m/lexer.rs` identifies names and literals.
`src/m/refs.rs` extracts candidate references. The binder resolves them against
model objects, and the graph decides what each reference keeps alive.

## Provenance

The lexer follows the official [M lexical grammar](https://learn.microsoft.com/en-us/powerquery-m/m-spec-lexical-structure).
Microsoft's MIT-licensed [Power Query parser](https://github.com/microsoft/powerquery-parser)
is a reference for the implementation. ripbi runs its own Rust tokenizer.

Two details explain why the token grammar differs from DAX. In M,
`#"Amount {x}"` is a quoted identifier, including the braces. Brackets have
more than one meaning: `[Amount]` reads a field, while `[Amount = 2]` defines
a record field.

| The scanner recognizes | How ripbi uses it |
|---|---|
| Quoted identifiers, dotted identifiers such as `Table.SelectRows`, and `#` names such as `#table` | Preserve identifier text. `#(...)` escapes are consumed verbatim. The extractor handles contextual keywords. |
| Verbatim literals (`#!"…"`), strings, comments, hex numbers, and operators | Keep lexical boundaries. A literal or comment on its own produces no model reference. |
| Unterminated delimiters | Read to the end of the expression and keep the tokens recovered so far. |

Ingestion supplies the owner of each expression. Reference extraction can
therefore work without a section parser, formatter, or full M syntax tree.

## Token grammar

The scanner skips whitespace. Two adjacent tokens can therefore match a
reference even when spaces or line breaks separate them in the source.

| Token | Matches | Notes |
|---|---|---|
| `Identifier` | `[A-Za-z_]\w*` with Unicode letters, internal dots absorbed; `#name` included | `Source`, `let`, `Table.SelectRows`, `#table`, `Server.Name` |
| `QuotedIdentifier` | `#"…"` with `""` as the escape | `#"1998 Sales"` — never an interpolated string |
| `Verbatim` | `#!"…"` | a literal that errors at runtime; never yields a reference |
| `String` | `"…"` with `""` as the escape | only yields a reference inside a whitelisted call |
| `Number` | digits/dots, `0x` hex, exponent only when digits follow | `{1..5}` lexes tolerantly; numbers never yield references |
| `Comment` | `// …`, `/* … */` | never yields a reference |
| `[` `]` | punctuator tokens, **not** swallowed | the extractor tells field access from record literals |
| `Operator`, parens, braces, `,` `;` `.` | longest operator first (`...`, `..`, `??`, `<>`, `<=`, `>=`, `=>`) | `@` is a plain M punctuator |
| `Unknown` | anything else | scanning continues; nothing panics |
| `Eof` | — | always the last token |

Offsets are byte offsets into the expression; all token text is borrowed `&str` slices —
lexing allocates nothing but the token vector.

## Extraction rules

Three shapes (`src/m/refs.rs`), each conservative in the same direction:

1. **Field access.** `[Amount]`, `#"Sales"[Amount]`, `Source[Amount]`, `each [Amount]`.
   A bracket group is a field access exactly when its contents are one *generalized
   identifier* — identifiers, dots, digits, quoted identifiers, blanks. A group like
   `[CommandTimeout = 30]` is a record literal and names nothing; the `=` (any
   non-GID token, really) is the discriminator. Contents are walked either way, so
   strings inside a whitelisted call's record arguments still get harvested.
2. **Names.** Every bare or quoted identifier is a table/shared-expression candidate —
   most are `let` variables that resolve to nothing, which is data. Call names are
   candidates too: shared expressions frequently hold user-defined functions
   (`fnEasterSunday(year)`), and skipping calls would be the one direction this module
   must never err in. Dotted identifiers additionally emit their dot-separated parts,
   preserving the old substring matcher's deliberate `Server`-inside-`Server.Name`
   over-marking. Bare M keywords (`each`, `let`, …) are never candidates — `each
   [Amount]` is row context, not a table named `each`. The one special qualifier is
   `#shared[Name]`: its pieces are query names, not fields.
3. **Column strings.** The string arguments of a curated whitelist of column-centric
   built-ins (`Table.ExpandTableColumn`, `Table.NestedJoin`, `Table.TransformColumnTypes`,
   `Table.ReplaceValue`, `#table`, …) become column candidates. Harvesting is
   nesting-aware, so pair lists (`{{"Amount", type text}}`) count. Functions whose
   string arguments are *data* (`Table.SelectRows`, `Text.From`, `Sql.Database`) are
   deliberately absent — only a real column reference may keep a column alive.
   `Table.ReplaceValue` is the judgment call: most of its arguments are values, but its
   trailing column list is not, and a missed column is the unsafe direction.

Strings and comments never yield references by themselves: a name inside a comment or
an unrelated string is not a use. That is the one deliberate narrowing against the old
whole-word substring matcher, and it is visible in scans — a shared expression named
only inside a comment is now correctly reported unused.

An M partition that calls `Value.NativeQuery` or `Odbc.Query` receives an
`opaque_source` skip notice. Detection uses identifier tokens in call position;
the function names inside strings and comments do not count. The M around the
call is still analyzed, but references inside its SQL text are not extracted.
The whitelist is deliberately limited to these two functions until real models
provide evidence for more.

## Binding

`m::bind` resolves one raw reference against the model (`Binding::Bound { targets }` /
`Binding::Unresolved`, same shape as `dax::bind`). Naming, not keeping alive — what a
target is worth is the graph layer's call (next section):

- **Qualified** `#"Sales"[Amount]` → that table **and** its column, via
  `ModelIndex::resolve_table` + `resolve_column`. No measure fallback: an M expression
  cannot reference a measure, unlike DAX where a stale qualifier keeps a same-named
  measure alive.
- **Unqualified `[Name]` and column strings** → *every* column of that name model-wide
  (`ModelIndex::resolve_columns`). M string arguments carry no row context, so the
  conservative set is wider than the DAX home-table rule.
- **Names** → the table and/or shared expression of that name.

## What a mention is worth: supply chain vs liveness

A model column maps to a partition's output by its `sourceColumn`. If you remove
that column from the model, Power Query can still return it at refresh. Editing
the query itself is a separate change. Removing an output field from M can break
a model column that still expects it.

That distinction accounts for two results users see:

- An unused data column may carry `⭘ Power Query also names it`
  (`UnusedObject::named_by_m` or `named_in_power_query` in JSON). For
  example, a Changed Type step or join-key string might still name it. Review
  those steps if you also plan to remove the source field. A calculated
  column with a coincidentally matching name receives no such annotation.
- A live query can keep an entire source table or shared expression alive.
  For example, a merge with `#"Dim Lookup"` needs that query during refresh.
  The graph records a `Provenance::M` dependency, including when a qualified
  access such as `#"Dim Lookup"[Key]` identifies the source table.

## The conservatism rule

When several objects could satisfy a reference, ripbi keeps the plausible
candidates so that a scan can avoid flagging a live dependency.

- **A keep flows through its owner.** The liveness edges (table and expression targets)
  are ordinary `Provenance::M` edges from the partition or shared expression, so a dead
  table's partition keeps nothing alive — a reference never marks anything live on its
  own.
- **A partition naming its own table** creates no edge (no information, and it would
  cycle with the table-partition edge). Its naming its own *columns* is the supply-chain
  context, never a keep.
- **What is not modeled, on purpose:** `let`-binding dataflow (resolving which table a
  variable denotes) and a full M parser. PBIT `DataMashup` section declarations
  are split to recover query expressions, but their bodies still use this lexer.
  The `RawRef` surface is the seam a fuller parser could replace without
  touching the graph.

## Physical paths

`Partition::physical_sources()` derives connector evidence on demand from
the normalized partition. `m::sources::index` joins these rows to the
graph's raw unreachable table set. The graph never reads this index.

- `Sql.Database` accepts literal server and database names. Direct
  `{[Schema="dbo", Item="Sales"]}[Data]` navigation supplies the relation.
  A variable or expression leaves its component unresolved.
- `Value.NativeQuery`, `Odbc.Query`, the `Query` option of `Sql.Database`
  and legacy native partitions expose best-effort SQL identifiers.
  The scanner skips comments and string values, preserves quoted names
  and recognizes one to three parts after `FROM` and `JOIN`. It avoids
  CTEs, table functions and dynamic names. It cannot establish complete
  dependencies for a dialect, view or subquery.
- A parameter, opaque query or incomplete scan blocks negative usage claims.
  The CLI's [physical source index](https://bgarcevic.github.io/ripbi/scan/json.html#physical-sources)
  describes the model-scoped status and its limits.

## Column lineage

`m::lineage::traces` works backwards from the partition output named by
`Column::source_column`, defaulting to the model column name. It reads a
flat `let` plan and follows local bindings, shared queries and unambiguous
staging tables. Results present steps in data flow order. A literal
`Sql.Database` navigation or a `#table` with literal column names can supply
an origin. Native SQL remains an opaque column boundary.

Literal rename pairs map output names back to inputs. Selection and removal
constrain the surviving names. A named expansion identifies the nested join
input. A flat join requires disjoint, known projections for the field being
traced. A combination preserves each contributing input. Unsupported or
dynamic transformations, cycles and ambiguous names stop the affected path.
Each walk allows up to 128 steps and 128 branches.

A dropped column has no graph target. For other rows the dependency explorer
uses the model column's identity to find visual paths through DAX and other
existing edges. The tracing code adds no graph roots or dependency edges.
