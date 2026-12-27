# Lint JSON output

For the optional `sources` field in *scan* JSON, see [Physical sources](scan/json.md#physical-sources).

`ripbi lint --json` writes one UTF-8 document with `schema_version: 1`. The [result schema](lint-result.schema.json) defines the fields and their types. The [lint guide](lint.md#automation) describes severity thresholds and exit codes.

Imported Tabular Editor rules preserve the file’s ID and expose `bpa_scope` and optional `category` in the rule descriptor. A skipped expression has a `skipped_reason`. Each selected model has a coverage entry explaining an unsupported expression, a compatibility level mismatch, or missing evidence.

The [model-cleanup golden](../tests/fixtures/lint-cleanup/findings.json) shows the findings for a model with a storage sidecar and one suppressed variable.

Each entry in `findings` identifies the rule, artifact, owner, display label, remediation and source location. Findings are sorted by artifact, rule ID and owner. Suppressed findings are included with `--show-suppressed`. The total suppressed count includes hidden rows. For unused DAX variables, the label includes their names. A removal candidate can include a measured estimate:

```json
"reclaimable": {"bytes": 1350, "basis": "engine"}
```

`files` measures attributed bytes on disk, `lower_bound` counts the known subset of those files and `engine` measures engine memory. Missing measurements omit this field. Multiple findings can refer to the same storage. Consult `coverage` for incomplete evaluations and `verdict` for the overall result.

## Baseline results

With [`--compare-root`](lint.md#compare-with-a-baseline-checkout), current
`findings` gain `baseline_state` (`new`, `existing` or `unverified`). The
`compare` object records the baseline `root` and optional `label`, current
active counts by state, `fixed` and `unverified_before` finding arrays with
baseline locations, `gaps` and `disabled_rules`. Baseline rows omit indices
into the current duplicate groups. The plain format appends a state column
and includes baseline-only rows after current findings.

SARIF maps new, existing and fixed results to `baselineState` values
`new`, `unchanged` and `absent`. Fixed results have level `none`.
Unverified current rows carry only `properties.comparison` for their state.
See `runs[0].properties.compare` for all counts and baseline-only evidence,
and the invocation notifications for gaps.
