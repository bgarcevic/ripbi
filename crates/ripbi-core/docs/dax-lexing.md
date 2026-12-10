# DAX lexing and reference resolution

In `SUM('Sales'[Amount])`, the tokenizer identifies a call and a qualified field.
The binder looks up `'Sales'[Amount]` in the model. The built-in `SUM` has no model
function to look up, so it contributes no dependency. The graph can now tell a
user why a measure keeps the column alive without evaluating the measure.

To trace a missing dependency, start with the token sequence
in `dax/lexer.rs`, the reference shapes in `dax/refs.rs`, and the candidates
returned by `dax::bind`. The [name resolution guide](name-resolution.md)
explains ambiguous field references.

## Provenance

The tokenizer (`src/dax/lexer.rs`) is a Rust port of SQLBI Whiteboard's `DaxLexer`
([sql-bi/SQLBI-Whiteboard](https://github.com/sql-bi/SQLBI-Whiteboard)), © SQLBI, MIT
licensed. The table lists the scanner behavior the Rust port preserves and the formatting
features outside its scope.

| Ported as-is | Deliberately not ported |
|---|---|
| `''` / `""` doubled-delimiter escapes (`scan_delimited`) | Comment attachment to tokens (formatter layout) |
| Dot-absorbing identifiers — `NORM.DIST` is one token | `TRUE`/`FALSE` upper-casing (printer normalization) |
| Dot-not-absorbed trailing dot — `'Date'.[Date]` is three tokens | Function-name canonicalization via the ~700-name list (printer) |
| Exponent lookahead — `1.5E+10` is a number, `Sales[E]` is a column | `DaxParser`, `DaxPrinter`, `Doc`, `DaxCodeFormatter` (formatter pipeline) |
| `dt"…"` date-time literals | `DaxClassifier`, `DefinedObjectName`, `IsQuery` — ingestion already knows each expression's owner |
| `//` and `--` line comments, `/* */` block comments | |
| Tolerance-first scanning: unterminated delimiters run to EOF, never fail | |

Two tests adapted from SQLBI's DAX smoke tests are particularly useful when
changing the lexer. In the `Tricky :=` example, `--` inside a string stays
part of the string. In `SUMX ( Sales, … )`, the expression contributes a
reference to the table. The definition header belongs to ingestion.

## Token grammar

The scanner skips whitespace. Two adjacent tokens can therefore match a
reference even when spaces or line breaks separate them in the source.

| Token | Matches | Notes |
|---|---|---|
| `Identifier` | `[A-Za-z_]\w*` with Unicode letters, internal dots absorbed | `NORM.DIST`, `CHISQ.INV.RT`, `MÅNED` |
| `QuotedTable` | `'…'` with `''` as the escape | `'Sales''s Data'` |
| `BracketName` | `[…]`, no escapes — `]` cannot appear in an object name | `[Net Price]`; measures, columns, and levels are indistinguishable here |
| `String` | `"…"` with `""` as the escape | never yields a reference |
| `DateTime` | `dt"…"` (case-insensitive prefix) | never yields a reference |
| `Number` | digits/dots, exponent only when digits follow | the `Sales[E]` trap |
| `Comment` | `// …`, `-- …`, `/* … */` | never yields a reference |
| `QueryParameter` | `@ident` | DAX queries, not model expressions |
| `Operator`, parens, braces, `,` `;` `:` `.` | the obvious spellings, two-char ops first (`==`, `<>`, `>=`, `<=`, `&&`, `||`, `=>`, `:=`) | |
| `Unknown` | anything else | scanning continues; nothing panics |
| `Eof` | — | always the last token |

Offsets are byte offsets into the expression; all token text is borrowed `&str` slices —
lexing allocates nothing but the token vector.

## Extraction rules

After tokenization, `src/dax/refs.rs` recognizes these shapes.

1. `'Table'` + `[Name]` → qualified field reference.
2. `Table` + `[Name]` → qualified field reference — unless `Table` is a keyword that
   can stand before a bracketed name (`RETURN`, `BY`, `ASC`, `DESC`, `IN`, `NOT`,
   `AND`, `OR`, `EVALUATE`, `DEFINE`): `RETURN [Total]` and `ORDER BY [Year]` are
   unqualified references. DAX makes a table named like a keyword be quoted.
3. `Table` alone, quoted or bare → a **table use** (`COUNTROWS(Sales)`).
   A documented enum literal occupying its argument in `DATEADD`, `DATEDIFF`,
   `DATESINPERIOD`, or `PARALLELPERIOD` contributes no table reference.
   For example, `MONTH` in `DATEDIFF(a, b, MONTH)` names an interval, while
   `COUNTROWS('MONTH')` reads the table.
4. `Name` + `(` → a **call** (function candidate).
5. `[Name]` alone → unqualified field reference.

Strings, comments, numbers, `dt"…"`, and `@parameters` never produce references. A
`. [Name]` after a reference (hierarchy-level syntax, not valid in DAX model
expressions) lexes as an independent unqualified reference — no special handling, no
corruption.

Two consequences worth stating outright:

- **The defined name is not special.** `[Sales Amount] = SUMX(…)` lexes `[Sales Amount]`
  as an unqualified reference like any other. That is correct: ingestion strips definition
  headers before expressions reach the lexer, so the owner/use distinction is already
  resolved by the AST.
- **No function-name list.** The rule "identifier + `(` is a call" needs no list of ~700
  built-ins. Extra references can only ever *reduce* false positives (they mark objects
  used), so the conservative direction needs no curation.

## The conservatism rule

When a reference is ambiguous, keep every plausible dependency. A finding can
otherwise lead someone to remove a column or measure that a report uses. See
[name resolution](name-resolution.md).

- **Bare identifiers are table candidates.** `COUNTROWS(Sales)` must keep `Sales` alive
  even when no column of `Sales` is referenced anywhere. A variable or keyword that
  collides with a table name can only over-mark usage — the safe direction. This is why
  there is no `VAR` tracking.
- **Calls are function candidates.** A user-defined function (`TOM` function) called by
  name is a real dependency; if calls were skipped outright, a function used only through
  calls would be reported unused. Built-ins (`SUM`, `COUNTROWS`, …) resolve to nothing
  against the model's function table and stay behind as unresolved data.
- **Unqualified `[Name]` keeps every candidate alive** — measure and home-table column
  alike. See [name resolution](name-resolution.md) for why the ambiguity is genuine.

## Resolution is data, not errors

`dax::bind` turns one raw reference into `Binding::Bound { targets }` (every candidate)
or `Binding::Unresolved` (a stale expression, a typo, a built-in call). There is no error
variant and no panic path; the graph layer decides what an unresolvable reference means.
The lexer itself is total: malformed input yields degraded tokens, never a failure.
