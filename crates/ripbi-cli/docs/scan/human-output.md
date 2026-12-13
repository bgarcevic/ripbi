# Human output (default)

Read the header first to check which model and how many reports ripbi
scanned. Then pick a finding and follow the arrow underneath it.

![rib scan --type measure on the AdventureWorks sample: 11 unused measures, each with an explanation](../../../../docs/media/scan-findings.svg)

```text
AdventureWorks Sales.SemanticModel · 1 report

Measures (11)
  'Sales'[Average Sales per Order]
    ← nothing references it
Columns (28)
  'Customer'[City]
    ← only used by hierarchy 'Customer'[Geography] — hierarchy level (also unused)
  'Customer'[Customer ID]
    ← nothing references it

✗ 56 unused objects   74 of 130 reachable from 51 roots
  check thin reports, Excel and XMLA clients before removing; ripbi can't see them
```

If a report you expected is missing, rerun with `--verbose` to see the paths and pairing decisions.
To review measures that share a DAX expression, run `ripbi lint` on the same
project. [Duplicate measures in lint](../lint.md#review-duplicate-measures)

- **Header and notes** appear on stderr. A `!` marks something that affects
  interpretation, such as a match by dataset name or partial size data. A
  `·` marks background information such as a query log in use.
- **Findings** appear on stdout. In the example, `Customer[City]` still has a
  reference. Its only consumer is the unused Geography hierarchy, which is why
  the column appears here too.
- **Verdict** appears at the end of stdout. The example found 56 unused
  objects. The reports supplied 51 starting references (“roots”), and the
  analysis could reach 74 of the 130 objects. Both desktop and mobile
  layouts contribute references. Row-level security roles also keep objects
  in use without adding to this report-root count. On an interactive
  terminal, the verdict includes elapsed time.
- **Below the verdict**, look for [unused storage](storage.md), counts hidden
  by ignores or type filters, and auto date/time members accounted for in
  their own section.
- **Before removing an object**, account for consumers the scan could not
  read, such as an Excel workbook, a thin report in another workspace, or an
  XMLA client. With findings, ripbi prints a reminder on stderr. It adjusts
  the reminder for workbooks you have supplied and for the date range of
  a query log. If you have verified that the scanned inputs cover all
  consumers, [`external_consumers = "none"`](../config.md) hides the reminder.

## Read the arrows under a finding

The scan groups findings by object type and omits empty groups. By default,
each group is sorted by object name. A type filter narrows the groups.

| Arrow | How to read it |
|---|---|
| `← nothing references it` | ripbi found no reference in the inputs it checked. |
| `← only used by 'X' — <where> (also unused)` | Follow the reference to `X`. Its consumers are unused too. Review these objects together. |
| `← used by 'X' — <where>` | The object has a reference, but that reference alone doesn't establish use. For example, an active relationship can name a key column on an otherwise unused table. |

## Other findings and annotations

### Why does Power Query still mention an unused column?

Power Query can prepare a column that no report uses. Add `--power-query`
to see which partitions or shared expressions mention it. For example,
the AdventureWorks scan shows this for **Customer ID**.

```text
  'Customer'[Customer ID]
    ← nothing references it
    ⭘ Power Query also names it ('Customer' partition) — safe to stop loading; removing it from the script means editing those steps too
```

If you stop loading the column into the model, intermediate steps can still
use it. If you remove it from the query itself, review those steps first.
This annotation applies to data columns. Calculated columns and generated
auto date/time fields don't get it. [JSON](json.md) always includes
`named_in_power_query`, even when you omit the flag.

### Where is a broken reference?

Start with **Broken artifacts**. Each row names an object with a DAX
problem. The indented lines show missing fields or invalid arguments. For
example, `MAX([Total Sales])` requires a column if you supply just one
argument. If `[Total Sales]` is a measure, the two-argument form
`MAX([Total Sales], 0)` is valid and returns the larger value.

Several problems in the same object share one row. Report measures include
their report path. Even a measure that no visual uses can appear here.
This check doesn't evaluate Power Query expressions.

Next, look at **Broken visual bindings**. A binding is a place where a
report uses a field. In the first example, the visual asks for a missing
column. In the second, the measure exists but its formula has a problem.

```text
Broken visual bindings (2)
  'Sales'[Color]
    ← field not found in the model — field well 'Values' — card visual 'Colors sold' (id 'V2') on page 'Overview' (id 'P1')
  'Sales'[Broken Total]
    ← bound artifact 'Sales'[Broken Total] has a DAX error — field well 'Values' — card visual 'V3' on page 'Overview' (id 'P1')
```

Use the page name and visual title to find the problem in Power BI Desktop.
For PBIR, the IDs match the folders. A visual with a generated or dynamic
title appears by ID. Look for `mobile layout` for phone-only references.
ripbi skips stale bookmark sections that point to deleted pages.

A visual can still use a broken measure. That keeps the measure in use
and explains how you can see both a DAX error and **No unused objects**.
By default, broken references are advisory. Run `ripbi scan --broken` to
check only breakage. With a clean result you'll see **No broken reports or
artifacts**. [Choose which findings affect the exit code](overview.md#exit-codes).

### Why are some broken references hidden or suppressed?

**Hidden** means a type filter excluded the finding. For example,
`--type measure` hides broken references unless you also pass `--broken`.

**Suppressed** means ripbi couldn't tell whether the target was missing.
An `unknown_object` notice means the model parser may have skipped the
object being referenced. Check the notices before assuming the field was
deleted. An `unknown_property` notice leaves the object's name available.
Report-side skips can hide references but don't suppress other findings.
Use `--strict` to flag skips in CI.

<details>
<summary>How ripbi handles ambiguous DAX and report references</summary>

Some Power BI names exist only when a query runs. To avoid reporting
missing fields that might exist, ripbi allows these cases.

- **KPIs.** If the base measure exists, Power BI can generate its Goal,
  Status, Trend and Value fields.
- **Query-local names.** A report measure can reference a sibling measure.
  Extension columns such as `[@Krav]`, names introduced in strings by
  `SELECTCOLUMNS` or `GROUPBY`, and table constructor defaults such as
  `Value` and `Value1` can also resolve. A typo that matches a string in
  the expression can go undetected.
- **Calculated tables.** ripbi looks for names in the partition expression,
  including string literals, constructor defaults, explicit columns and the
  columns of referenced tables. This handles formulas such as `FILTER` and
  `VALUES` that pass columns through. A renamed header can still break a
  reference if the old name no longer appears anywhere in the expression.
- **Field parameters and date hierarchies.** Field parameters follow normal
  field lookup. For auto date/time, ripbi follows the column's variation.
  An ambiguous variation alone doesn't establish a broken hierarchy.
- **Old names.** Measure names are global to a model, so a stale table
  qualifier can still resolve. A hierarchy or calculation item can also
  match the name of a missing column.
- **Legacy layouts.** If ripbi can read only the text of a reference
  (`Written`), for example because a query alias is unresolved, it can use
  that text to find dependencies but won't report a broken binding from it.
- **Fabric apps.** To distinguish DAX from UI text such as `[data-id]`,
  ripbi reports a broken reference only inside a DAX string with at least
  one other reference it can resolve. A query may span multiple strings,
  so a name introduced in any of them can resolve elsewhere in the app.
  Look for `code at <file>:<line>`. If no reference in the string resolves,
  the check can miss the whole query.

</details>

### What should I do about auto date/time?

Power BI creates hidden date tables. A relationship can keep a table in
the model even when no visual uses its hierarchy. Look for the date column
named beside each `LocalDateTable_*` or `DateTableTemplate_*` entry.

| Verdict | What it means | What to review |
|---|---|---|
| In use | A report uses the generated table, often through a date hierarchy. This is informational. | Move those visuals to a dedicated date table before disabling the feature. |
| Unused by reports | The model still references the table, but the scanned reports don't. | Check whether you can disable auto date/time. |
| Dead | Nothing in the scan reaches the table. | Review the references listed here. The table won't appear again under **Tables**. |

The last two verdicts count as findings. This section appears when the scan
includes tables, such as a default scan or `--type table`. ripbi groups
generated columns, hierarchies and partitions under their table. The summary
counts those unused members separately, as does
`summary.auto_date_time.member_findings` in JSON.

If your project intentionally keeps auto date/time, you can hide the section
in [ripbi.toml](../config.md).

```toml
[scan]
ignore = ["LocalDateTable_*", "DateTableTemplate_*"]
```

Ignored tables don't fail the check. A dead table's finding counts toward
`summary.ignored`. This setting also hides the list of tables still used by
reports, so remove it before planning a migration.
