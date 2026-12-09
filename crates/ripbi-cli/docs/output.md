# Lint JSON output

`ripbi lint --json` writes one UTF-8 document with `schema_version: 1`. The [result schema](lint-result.schema.json) defines the fields and their types. The [lint guide](lint.md#automation) describes severity thresholds and exit codes.

Imported Tabular Editor rules preserve the file’s ID and expose `bpa_scope` and optional `category` in the rule descriptor. A skipped expression has a `skipped_reason`. Each selected model has a coverage entry explaining an unsupported expression, a compatibility level mismatch, or missing evidence.

The [model-cleanup golden](../tests/fixtures/lint-cleanup/findings.json) shows the findings for a model with a storage sidecar and one suppressed variable.

Each entry in `findings` identifies the rule, artifact, owner, display label, remediation and source location. Findings are sorted by artifact, rule ID and owner. Suppressed findings are included with `--show-suppressed`. The total suppressed count includes hidden rows. For unused DAX variables, the label includes their names. A removal candidate can include a measured estimate:

```json
"reclaimable": {"bytes": 1350, "basis": "engine"}
```

`files` measures attributed bytes on disk, `lower_bound` counts the known subset of those files and `engine` measures engine memory. Missing measurements omit this field. Multiple findings can refer to the same storage. Consult `coverage` for incomplete evaluations and `verdict` for the overall result.
