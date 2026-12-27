# Unused objects and lineage benchmark

How many known dependencies does a scan recover, and does it put the right
fields on the cleanup list? This benchmark compares each tool to the same
[hand-written labels](truth.json). No tool supplies another tool's answers.

## Reproduce the offline run

Check out the commit you want to measure. Build the `rib` binary from that
checkout with the committed Cargo.lock. The reference build uses Rust
1.100.0 and CPython 3.13.15. The runner uses only the Python standard
library. With build dependencies already cached, add `--offline` to Cargo.
The benchmark needs no tenant, network calls, Power BI installation or
third-party tool. Run these commands in the repository root.

```sh
cargo build --locked --bin rib
python3 benchmarks/lineage/run.py
python3 -m unittest discover -s benchmarks/lineage
```

CI runs this on Linux and uploads `target/lineage-results.json` as
`lineage-benchmark`. A successful comparison exits 0. A missing live edge,
an extra edge, the wrong model, a changed verdict or a missing coverage
notice exits 1. An invalid import or failed subprocess exits 2. External
results are informational. The test suite deliberately removes the Gross
reference from Net in a temporary project and checks that the gate fails
on the missing dependency and both false unused findings.

## Corpus and ground truth

[fixtures.py](fixtures.py) creates original, redistributable examples
under the repository's MIT OR Apache-2.0 terms. The fixture programs are
text inputs. Never execute them. They require no real service IDs, source
data, downloaded binaries or credentials. Pass `--emit-fixtures NEW_DIR`
to retain the inputs for inspection. Use a fresh directory on every run.

The model contains three columns and four measures. Net reads Gross and
Promo. Gross reads Amount. Retired Rollup reads Archive, which reads Retired.
A reference from an unused measure alone never establishes use by a consumer.
The labels enumerate both the model edges and the known indirect paths,
including the dead chain. The runner checks them for internal consistency.

| Case | What the labels test |
|---|---|
| pbir | Two cards bind Net. A comment and string mention dead names. |
| legacy | The embedded report layout selects Gross through an alias. |
| paired/east and paired/west | Identically named fields, separate report paths and an East-only app manifest. |
| scopes | A static app query defines Local and overrides Archive. Only Net escapes the [query scope](https://learn.microsoft.com/en-us/dax/measure-statement-dax). |
| dynamic | Two possible fields, selected through a runtime catalog index. |
| bundle | Minified module factories, a getter and a bracket call. |
| snapshot | A Python snapshot publisher uses Gross in an executeQueries request. |
| agent | Published examples and instructions for Books. A draft belongs to another model. |
| opaque | A known Promo query plus an unknown runtime statement. Six other verdicts are unknowable. |
| broken | A valid card and a stale binding to Missing. |

The first offline baseline recovered 65 direct edges, 37 indirect pairs,
4 possible edges, 12 consumer-to-model assignments and 3 coverage signals.
It classified 25 confirmed, 41 unused and 5 possible fields correctly.
Six unresolved field verdicts carry no credit. These counts describe the
synthetic cases only. There is no measured ImpactIQ baseline in this repo.

## Read the results

[The JSON schema](result.schema.json) describes version 1. The top level
records the Git revision, toolchain, platform and digests for the binary,
lockfile, fixture tree and labels. Compare these before comparing runs.
Case keys combine scenario and model. A field uses `table.field`, a consumer
uses `@name`. The adapter folds case, normalizes Unicode to NFC, decodes
DAX quoting and removes the report-folder suffix. Fixture field names have
no embedded dots. Each case includes the expected and observed records,
the reasons for its labels, mismatches and denominators.

- **Usage** follows external consumer reachability. A false unused result is a
  confirmed field labelled unused. A false usage result is a known unused
  field labelled confirmed. Divide each by the number of fields of its
  expected class. Possible and unresolved answers stay separate. Missing
  observations receive no credit. The ripbi adapter requires a positive path
  and a matching field in the dependency inventory before inferring use from
  absence on the unused list.
- **Direct edges** point from consumer to producer at model-field granularity.
  Repeated visual sites count once. Table membership, partition edges and
  the internal syntax of query-local definitions fall outside the field
  graph. **Indirect** measures transitive reachability excluding self-pairs
  and direct pairs. Both include model dependencies on dead branches.
  Possible consumer edges are scored separately.
- **Attribution** compares the sets of consumer/model pairs. Accuracy is
  intersection size over union size. Pairing is discovered from the shared
  consumers folder. No expected model-to-consumer mapping is passed to the CLI.
- **Gaps** compare named missing targets and dynamic-query notices. A warning
  and a confirmed dependency can coexist. Each set metric reports true
  positives, false positives and false negatives. Precision divides matches
  by observed pairs, recall by expected pairs. Empty denominators yield
  `null`. Counts are pooled across cases. Unsupported cases stay in the
  recall denominator, with `unsupported_expected` separate from misses in
  supported cases.
- **Cost** is the sum of wall times for `scan --json` and
  `deps --type measure,column --json`, with the largest child peak RSS in
  bytes from `wait4` on macOS and Linux. Unavailable measurements are
  `null`. Totals sum elapsed time and take the maximum observed peak.
  Results depend on build mode, hardware and caches. Timings never gate CI.

## Optional ImpactIQ Local comparison

1. Use the same checkout and add `--emit-fixtures target/lineage-inputs` to
   the run. In a separate environment with the required permissions, follow
   the [pinned Local Edition instructions](https://github.com/BeSmarterWithData/ImpactIQ-Local/tree/d6babef23a506fa9ddca1d70c351b81e0b0dd9ca).
   Review its dependencies and their licensing there. Keep all external
   code, workbook exports and PBIX conversions outside this repository.
2. Use Power BI Desktop to package supported synthetic report/model pairs
   as local PBIX files. Verify their model, formula and binding identities
   survived conversion. Record the Desktop version and any conversion loss.
   Mark cases you cannot faithfully represent as unsupported. Do not copy
   unrelated reports into this input folder. Compare elapsed time only for
   equivalent work with the same scope.
3. Map the model metadata and report usage workbook observations to UTF-8
   CSV as shown in [this invented format example](impactiq-example.csv).
   The example tests the importer only. Never fill gaps using the labels
   or a ripbi run. Include each model's observed attribution independently.
   Use `any_reference` only if you verified that the external usage rule
   counts a reference from another dead object. Such disagreements appear
   under `semantic_differences` without receiving accuracy credit.
4. Save the mapped file outside the repo and run the pinned comparison.

```sh
python3 benchmarks/lineage/run.py \
  --impactiq /path/to/observations.csv \
  --impactiq-revision d6babef23a506fa9ddca1d70c351b81e0b0dd9ca \
  --semantics unspecified --output target/compared.json
```

The exact CSV header is `case,model,kind,source,target,verdict`. Use the
scenario name without a slash in `case`, and the actual model in `model`.
Blank measurements and absent verdicts remain unknown.

| kind | source | target | verdict |
|---|---|---|---|
| consumer | Observed report or app name | empty | empty |
| field | Qualified field name | empty | confirmed, unused, possible, unresolved or unsupported |
| edge | Qualified field or @consumer | Qualified producer | confirmed or possible |
| gap | A signal such as `missing:sales.missing` or `dynamic:@chooser` | empty | empty |
| timing | Elapsed milliseconds | Peak bytes if available | empty |
| unsupported | empty | empty | empty |

Transitive pairs are derived from the imported direct edges. A missing case
stays unsupported. Inspect `tools.impactiq.cases` separately from
`tools.ripbi.cases` before drawing conclusions about an individual result.
