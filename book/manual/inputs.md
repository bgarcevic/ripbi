# Supported inputs

For a first scan, point ripbi at a Power BI project (`.pbip`) or a `.pbix`
that contains both its model and its report. If the files are separate, use
`--model` to choose the model and `--report` to add reports that use it.

| What you have | What ripbi can read |
|---|---|
| A PBIP project file or project folder | The project's semantic model and report definitions |
| A `.SemanticModel` folder or its `definition/` folder | The TMDL model. Supply reports explicitly or use report discovery. |
| A `.Report` folder | Report fields and visuals, including the phone layout, paired with the local model |
| A `model.bim` file or an Analysis Services backup (`.abf`) | The model. Supply the reports that use it. |
| A Power BI template (`.pbit`) | The model schema and report definition |
| A `.pbix` with an embedded model | The report and the model metadata in its compressed `DataModel` |
| A thin `.pbix` with a live connection | The report. Supply its model with `--model` or keep a single local model beside it. |

Local scans read definitions and metadata from disk. To download definitions
from a workspace first, use [`ripbi fetch`](fetch.md). For storage sizes, use
a PBIX with an embedded model or an ABF backup. A PBIP or TMDL model can
also [borrow sizes from a backup, PBIX, or VertiPaq Analyzer export](scan/storage.md).

## How reports find their model

If you have one model and several reports in a repository, give ripbi the
model and a folder to search. For example, from a clone of the ripbi repository:

```sh
ripbi scan --model "samples/AdventureWorks Sales.SemanticModel" --report samples/ --verbose
```

The search checks each report's saved model path, the project naming
convention (such as `Sales.Report` beside `Sales.SemanticModel`), and the
dataset name in a live connection. `--verbose` lists which reports matched
and which were skipped. When you start from a report instead, ripbi looks for
a matching or sole sibling model before consulting the report's saved
reference. See [inputs and pairing](scan/overview.md#inputs-and-pairing)
for the full lookup order.

## Include other consumers

- **Excel workbooks.** Pass an `.xlsx` or `.xlsm` explicitly with `--report`
  when its PivotTables or queries use your model. Folder discovery skips
  workbooks. ripbi attributes every OLAP connection in each supplied workbook
  to the selected model, so check which models a workbook connects to.
- **Paginated reports.** Scan a local `.rdl` on its own to check report
  declarations. To include its model queries, pass it with `--model` and
  `--report`. See [paginated reports](scan/overview.md#paginated-reports).
- **Fabric apps.** Pass a folder containing `fabric.yaml`, `fabric.yml`, or
  `rayfin/rayfin.yml` as a report source. For Rayfin, ripbi follows DAX from JS/TS or raw imports to the
  semantic-model connector receiving the query. A frontend reading snapshots
  can also supply build-time DAX bindings through its Node or Python snapshot builder.
  Apps with only a Fabric manifest use source literals and relative raw imports.
  Folder discovery also includes apps that it can match to the selected model.

## When a file has something ripbi does not know

Read the scan's *skip notices*. They tell you where ripbi encountered a part
of the input it could not interpret. An unread reference can affect a finding.
With `--strict`, a skip notice gives the scan exit code `2`, so CI can flag
incomplete scans.

The [source formats guide](formats.md) explains the formats and what each
parser can read.
