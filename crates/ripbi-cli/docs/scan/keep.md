# Keeping objects on purpose

To try a keep reason in a temporary copy before editing the project, see
[Preview a selected cleanup](tx-rm.md#preview-a-selected-cleanup).

Suppose Finance uses a measure in an Excel workbook that you cannot include
in the scan. Add a `ripbi_keep` annotation to the measure and record who
needs it. The same approach works for a field reserved for an upcoming report.

```tmdl
measure 'Excel Margin %' = DIVIDE([Margin], [Revenue])
    annotation ripbi_keep = Used by the Finance Excel pivot (FIN-231)
```

In this example, the scan keeps `[Excel Margin %]`, both measures named in its
formula, and the columns those measures use. The reason stays with the measure
when you rename it. Even an empty annotation keeps the object, so give the next
person a reason they can check.

You can annotate tables, columns, measures, hierarchies, calculation items,
relationships, shared expressions, and functions. A kept table keeps its
members. A kept relationship keeps its key columns, even when inactive.
Its endpoint tables follow the usual table usage rules.

Add the annotation in Power BI Desktop's TMDL view, in Tabular Editor, or
directly in the TMDL file. ripbi reads annotation names case-insensitively
from TMDL, `model.bim`, PBIX, PBIT, and ABF models.

To verify a keep, check `summary.kept` in the [scan JSON](json.md). To see the
reason and the objects that depend on the field, run
[`ripbi deps --impact`](../deps.md) for that object.

For a family of findings you just want to hide, use [`[scan].ignore`](../config.md).
An ignore pattern suppresses matching findings. An annotation also keeps the
inputs the object needs.

## Check usage without annotations

To see which objects rely on annotations alone, compare a normal scan with
one that ignores them.

```sh
ripbi scan Sales.pbip
ripbi scan Sales.pbip --ignore-keep
```

In the second run, `[Excel Margin %]` and its inputs can appear as unused if
nothing else uses them. Report references, logged queries, security roles
and `[scan].ignore` still apply. The model stays unchanged. With
`--compare-root`, both scans ignore annotations.

Review the reasons before removing any newly listed objects. The Finance
workbook may still need that measure. This also applies when you
[export removal candidates](tx-rm.md) with `--ignore-keep`.
