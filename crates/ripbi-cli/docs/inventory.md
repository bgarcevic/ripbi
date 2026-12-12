# Inspect a semantic model

Use `ripbi inventory` to see which objects a model declares, including objects
that no report uses. Start with counts, then narrow the list to a table or kind.

```sh
ripbi inventory "samples/AdventureWorks Sales.pbip" --summary
ripbi inventory "samples/AdventureWorks Sales.pbip" --table Sales --type partition,relationship
```

A partition inherits the model default when its mode is omitted or set to
`Default`. The output shows the declared and effective modes when they differ.
For instance, `Default → Import · M` means the model supplies the Import mode
and the partition uses Power Query. A table lists every distinct effective
mode across its partitions.

Relationships appear in declaration order from the first endpoint to the
second. The arrow identifies endpoints. To follow the direction a filter travels,
use [filter paths](filter-paths.md). For example, the AdventureWorks relationship

```text
relationship 'Sales'[DueDateKey] -> 'Date'[DateKey]  inactive
  *:1 · cross-filter single · RLS single · referential integrity not assumed
```

is inactive and many-to-one. The symbols `*`, `1` and `?` mean many, one and
unknown. Cross-filter describes ordinary query filtering. RLS describes
row-level security propagation. The referential integrity setting tells you
whether the model assumes matching keys. The command does not check the data.

Use [report](report.md) to list report bindings or [deps](deps.md) to trace
dependencies for an object ID.

## Inputs and selection

```text
ripbi inventory [PATH | --model PATH] [--table NAME] [--type TYPE]…
                [--summary | --plain | --json] [-q] [--no-color] [--no-input]
```

- Pass a project directory, `.pbip`, `.SemanticModel`, TMDL folder, `.bim`,
  `.pbix` or `.pbit` with a model, or `.abf`. No report is required.
- With no path, ripbi reads the [configured target](config.md) or discovers
  a project in the working directory. Use `--no-input` to disable the picker.
- `--table` matches one table name case-insensitively. It includes the table,
  its members and relationships whose **from** table matches, as in `deps`.
- Repeat `--type` or separate values with commas. The types are `table`,
  `column`, `measure`, `hierarchy`, `partition`, `relationship`, `role`,
  `calculation_item`, `expression` and `function`. Both filters apply together.
- `-s` or `--summary` shows counts by type. `--no-color` disables color.
  `-q` or `--quiet` suppresses results and runtime diagnostics.

## Script output

```sh
ripbi inventory --model Sales.SemanticModel --type relationship --json
ripbi inventory --type partition --plain | cut -f2,5
```

Results go to stdout. The model name and diagnostics go to stderr.
Exit status is `0` for success, including an empty intersection, and `2` for
bad arguments, an unknown table or an input error.

`--json` writes one document with `schema_version: 1`, the resolved `model` path,
`default_mode`, `objects` and parser `skips`. Each object has a `kind`, a display
`id` and an owning `table` (null for model-wide objects). Objects are grouped by
kind and ordered by case-insensitive identity within each group.

| Kind | Additional JSON fields |
| --- | --- |
| Table | `storage_modes` array, empty for tables without partitions |
| Partition | `source` (kind only), `mode`, `effective_mode` |
| Relationship | `from_table`, `from_column`, `to_table`, `to_column`, `active`, `from_cardinality`, `to_cardinality`, `cross_filter`, `security_filter`, `rely_on_referential_integrity` |

`--plain` writes one tab-separated line per object with no header. The first
two fields are kind and ID. Embedded tabs and line breaks become spaces.
Tables append a comma-separated list of storage modes. Partitions append
source kind, declared mode and effective mode. Relationships append active
status, from and to cardinality symbols, cross-filter direction, RLS direction
and the referential integrity flag. Booleans are `true` or `false`.
