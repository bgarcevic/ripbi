# Implementation plan for ripbi lint

Ship one offline linter for semantic models and Power BI reports. A user can open a PBIP project and run the curated rules immediately, add a team rule in YAML or JSON, and suppress one rule for an object, a model, a project, or all projects on their machine. The CLI and desktop use the same evaluator, effective settings, findings, and verdict. The examples below specify the proposed interface.

## Implementation and verification

The CLI and desktop implement the four delivery increments below. The [command guide](../crates/ripbi-cli/docs/lint.md) describes the shipped interface, defaults and supported rule fields.

| What to verify | Executable checks |
| --- | --- |
| Rule matches, exact annotation owners and incomplete input | [Core rule cases](../crates/ripbi-core/src/lint/tests.rs) and [cross-format metadata tests](../crates/ripbi-core/tests/lint_metadata.rs) |
| Portable project policy, concurrent edits, model isolation, and thin or standalone inputs | [Settings tests](../crates/ripbi-app/src/lint/tests.rs) and [input and coverage tests](../crates/ripbi-app/tests/lint_discovery.rs) |
| CLI exit codes, pack validation, JSON and SARIF | [CLI integration tests](../crates/ripbi-cli/tests/lint.rs) |
| The desktop setup button, saving policies, stale selections and exported findings | [Desktop workflow tests](../desktop-egui/src/lint/tests.rs) |

The shipped profiles are Minimal (3 rules), Essential (default, 22) and Full (85). Full includes 71 Microsoft model rules, 11 Fab Inspector report rules and ripbi’s configurable page budget, unused DAX variable and model-internal orphan checks. The [full-catalog comparison](#reproduce-the-full-catalog-comparison) checks both report fixtures and 11 model fixtures against upstream captures. The CLI and desktop suites also exercise the checked-in Microsoft Revenue Opportunities sample.

## Parser capabilities at the start of the plan

The following inventory records the starting point for the implementation. The [command guide](../crates/ripbi-cli/docs/lint.md) lists the available profiles, evidence and configuration.


| Surface | Evidence the parsers retain | Consequence for lint |
| --- | --- | --- |
| Semantic model | TMDL, TMSL/BIM and ABF normalize tables, columns, measures, calculation groups, DAX expressions, relationships, and role permissions. PBIT/PBIX delegate to the reader for the embedded model. | Check a call to `EVALUATEANDLOG` in a measure, a calculation group with zero items, or relationship direction. The DAX lexer provides call names and spans and skips comments and string literals. |
| Model properties | The AST carries visibility and dynamic format-string expressions. The readers discard properties including descriptions, static format strings and column data types. Storage bytes and cardinality are optional. | A missing dynamic expression says nothing about a static format string. Add the precise property and prove reader parity before enabling a format, description or type rule. Require measured statistics for cardinality checks. |
| Enhanced report definitions (PBIR) | Pages have IDs, visibility and binding roles. Visuals have types, wells and structured projections. Filters have scopes and types. Desktop and mobile pages are separate. | Count desktop pages once. Detect a visible tooltip/drillthrough page after also covering the top-level tooltip page type. A visual-level implicit measure check can inspect a projected aggregation of a column. Counting every numeric column binding would also flag category axes. |
| Legacy Layout and archives | Legacy pages and visuals are available, but page bindings are omitted and targets from different parts of a visual are merged into one synthetic well. Archives can contain either report format. | Run checks with equivalent evidence, such as a desktop page count. Gate role and projection rules on the facts the reader can supply. Determine capabilities from the contents of the archive. |
| Layout and accessibility | Visual alt text currently stores field dependencies. Visual visibility, page dimensions, theme overrides, packaged custom visuals and several per-projection settings are missing from the normalized AST. | Add presence of authored literal **or** dynamic alt text before an accessibility check. A visible-visual budget requires visibility and a defined treatment of groups and decorative visuals. |
| Other scan inputs | RDL, Excel, Fabric apps and generated stub reports can all produce a `ReportModel`. | Identify the artifact kind during ingestion. Canvas rules apply to Power BI report canvases. Show other consumers in coverage with their type. Keep a generated stub out of report lint totals. |

The current [model AST](../crates/ripbi-core/src/model.rs), [report AST](../crates/ripbi-core/src/report.rs), [format guide](../crates/ripbi-core/docs/formats.md), [PBIR reader](../crates/ripbi-core/src/ingest/pbir.rs), [legacy reader](../crates/ripbi-core/src/ingest/legacy.rs) and [DAX reference extractor](../crates/ripbi-core/src/dax/refs.rs) are the implementation starting points.

## What to take from the existing analyzers

- **Tabular Editor** evaluates a Dynamic LINQ expression against a scoped set of Tabular Object Model objects. Its rule metadata includes an ID, compatibility level, severity and optional fix expression. Rule collections are layered by ID. Its on-model and on-object ignore annotations are the interoperability contract ripbi should implement first. ripbi now imports the Dynamic LINQ subset described below. [Rule evaluator](https://github.com/TabularEditor/TabularEditor/blob/4e050d23b5b203aa7805ca9a06c4a2823af6968f/TabularEditor/BestPracticeAnalyzer/BestPracticeRule.cs#L173-L252) · [Collection and ignore handling](https://github.com/TabularEditor/TabularEditor/blob/4e050d23b5b203aa7805ca9a06c4a2823af6968f/TabularEditor/BestPracticeAnalyzer/Analyzer.cs)
- **Microsoft Semantic Link Labs** separates model and report execution. Model rules use Python predicates over scoped TOM objects, with optional dependency and VertiPaq data. Its Microsoft-shaped JSON import maps recognized rules to implementations. The model scan takes a set of disabled rule IDs and skips those rules before iterating objects. The report runner collects PBIR-derived facts into DataFrames for pages, visuals, filters and other scopes, then evaluates a default or caller-supplied predicate against each scope. For example, its page rule counts *visible* visuals and flags more than 15. Adopt the explicit scope and data requirements. Treat numeric limits as configurable team policy. [Model engine and JSON import](https://github.com/microsoft/semantic-link-labs/blob/ee8e9d2b8055d6dc5efdb6cfb7e6d97b0fde8ec3/src/sempy_labs/semantic_model/_bpa_engine.py) · [Report runner](https://github.com/microsoft/semantic-link-labs/blob/ee8e9d2b8055d6dc5efdb6cfb7e6d97b0fde8ec3/src/sempy_labs/report/_report_bpa.py) · [Report rules](https://github.com/microsoft/semantic-link-labs/blob/ee8e9d2b8055d6dc5efdb6cfb7e6d97b0fde8ec3/src/sempy_labs/report/_report_bpa_rules.py)
- **pbiplint** demonstrates offline evaluation, typed rule settings, model and object ignores, and testing ports against upstream findings. It supports a subset of Tabular Editor custom predicates. Its PBIR tooltip rule also checks the top-level page type, which ripbi's current binding-only reader misses. Use upstream fixture outcomes to compare behavior and document deliberate differences. [Configuration](https://github.com/pbiplint/pbiplint/blob/23965b72a42bc8e53a5822b7997d4540be5c1258/packages/cli/src/config.ts) · [Custom rule support](https://github.com/pbiplint/pbiplint/blob/23965b72a42bc8e53a5822b7997d4540be5c1258/packages/web/content/custom-rules.md) · [Ignore implementation](https://github.com/pbiplint/pbiplint/blob/23965b72a42bc8e53a5822b7997d4540be5c1258/packages/core/src/engine/ignore.ts) · [Page predicates](https://github.com/pbiplint/pbiplint/blob/23965b72a42bc8e53a5822b7997d4540be5c1258/packages/core/src/rules/pbi-inspector/pages.ts)

For each curated rule record its source URL and revision, ID, matching scope, evidence, default severity, and any behavior differences. Start from the published Microsoft and PBI Inspector catalogs. Keep upstream IDs for compatible rules and assign ripbi IDs to different checks. Where two catalogs have an equivalent rule under different IDs, accept an explicitly tested alias in suppressions and emit one canonical ID. Record any intentional differences, such as token-aware DAX matching. Bundle the curated pack with ripbi so a pinned binary reproduces the same CI result. [Microsoft model rules](https://github.com/microsoft/Analysis-Services/blob/master/BestPracticeRules/BPARules.json) · [PBI Inspector report rules](https://github.com/NatVanG/PBI-Inspector/blob/main/Rules/Base-rules.json)

## Rule packs and configuration

Use the existing nearest-parent `ripbi.toml` for project inputs and policy. Add a `[lint]` section to its strict schema. A fresh project inherits the built-in pack. `defaults = false` lets teams run only their own rules. A pack is a versioned local file with the same schema in YAML and JSON. Paths in config are relative to its directory. [Existing project configuration](../crates/ripbi-cli/docs/config.md)

```toml
[lint]
defaults = true
packs = ["quality/team.yaml"]
fail_on = "warning"
ignore = ["TEAM_MEASURE_PREFIX"]

[lint.models."models/Finance.SemanticModel"]
ignore = ["EVALUATEANDLOG_SHOULD_NOT_BE_USED_IN_PRODUCTION_MODELS"]
```

An author can express a real rule over either layer without writing Rust. This example flags visible measures with names outside a team convention and reports with more than 12 desktop pages. The project configuration above turns off only the naming convention.

```yaml
version: 1
rules:
  - id: TEAM_MEASURE_PREFIX
    title: Prefix visible measure names with KPI
    scope: model.measure
    severity: info
    when:
      all:
        - { field: hidden, eq: false }
        - not: { field: name, starts_with: "KPI " }
    message: "Prefix the visible measure name with 'KPI '."
  - id: TEAM_REPORT_PAGE_BUDGET
    title: Review reports with more than 12 pages
    scope: report
    severity: warning
    when: { field: desktop_page_count, gt: 12 }
    message: "Review whether the report can be split."
```

The report rule alone in JSON is a complete pack.

```json
{
  "version": 1,
  "rules": [{
    "id": "TEAM_REPORT_PAGE_BUDGET",
    "title": "Review reports with more than 12 pages",
    "scope": "report",
    "severity": "warning",
    "when": {"field": "desktop_page_count", "gt": 12},
    "message": "Review whether the report can be split."
  }]
}
```

Deserialize both formats to the same rule type. Publish a schema and a field reference per scope. Start with `model.measure`, `model.calculation_group`, `report` and `report.page`. Support equality, numeric comparisons, string prefixes, DAX function calls, and `all`/`any`/`not`. Define a predicate as the condition for a *violation*. An unavailable fact stays unknown even under negation. A known absent optional property can support a presence test when its reader implements it. Validate packs before ingestion and report the file, rule ID and offending field or operator. Reject duplicate IDs case-insensitively and unsupported schema versions. Keep complex graph queries in reviewed Rust predicates behind the same rule descriptor.

Allow severity and declared threshold overrides by ID in project policy. For example, ship an optional `RIPBI_REPORT_PAGE_BUDGET` rule with an integer `max_pages` setting and accept `[lint.rules.RIPBI_REPORT_PAGE_BUDGET]` with `enabled = true` and `max_pages = 12`. Distinguish an unknown configuration key (an actionable error) from a valid rule that lacks evidence in this input (a coverage entry).

## Suppression contract

1. **Existing semantic model annotations.** Read `BestPracticeAnalyzer_IgnoreRules` at model and object scope in TMDL, TMSL and ABF, including their archive forms. The value is JSON, for example `{"RuleIDs":["EVALUATEANDLOG_SHOULD_NOT_BE_USED_IN_PRODUCTION_MODELS"]}`. Match IDs case-insensitively. Support Tabular Editor's historical spelling `BestPractizeAnalyzer_IgnoreRules` when the correctly spelled annotation is absent. A model annotation covers findings owned by that semantic model. An object annotation covers only that exact owner. A table ignore does not propagate to measures in the table. Preserve unimplemented IDs for compatibility and diagnose malformed payloads with the owner and location. Interpret IDs literally, including in annotations written by another tool. [Tabular Editor annotation reader](https://github.com/TabularEditor/TabularEditor/blob/4e050d23b5b203aa7805ca9a06c4a2823af6968f/TabularEditor/BestPracticeAnalyzer/Analyzer.cs#L17-L39)
2. **Project and model policy.** `[lint].ignore` applies to every model and report run with that project config. An entry under `[lint.models."<path>"]` applies to semantic findings for the selected model. Normalize the resolved model artifact so selecting its PBIP, item folder or definition folder selects the same policy. Two models with the same display name must remain distinguishable. Attached reports keep their own lint policy.
3. **Personal and one-run ignores.** Offer a shared user config under the platform config directory, a repeatable `--ignore-rule ID` for one run and `--no-user-config` for reproducible CI. Use explicit persistent actions such as `ripbi lint ignore TEAM_REPORT_PAGE_BUDGET --project` and `ripbi lint ignore ID --model models/Finance.SemanticModel`, plus `--user` and matching `unignore`. Desktop actions use the same settings writer, show the destination, preserve comments and unrelated settings, and re-evaluate after a successful save. Guard read-modify-write against concurrent edits. A model-specific action writes project policy and also works for a read-only PBIX.
4. **Resolution and audit.** Resolve ordinary settings in order from curated defaults through user, project, model and invocation. Matching ignores from any active layer accumulate. Removing one ignore reveals any that still apply. By default suppressions are counted and excluded from the failure threshold. `--show-suppressed` and the desktop equivalent show the rule, owner and source of suppression. Validate authored ignore IDs against loaded packs. Keep `[scan].ignore` scoped to scan output and `ripbi_keep` scoped to reachability. [Current scan semantics](../crates/ripbi-cli/docs/scan/keep.md)

For example, Tabular Editor's object-level exception looks like this in TMDL. Another measure calling the same function can still produce a finding.

```tmdl
measure 'Debug Margin' = EVALUATEANDLOG([Margin])
    annotation BestPracticeAnalyzer_IgnoreRules = {"RuleIDs":["EVALUATEANDLOG_SHOULD_NOT_BE_USED_IN_PRODUCTION_MODELS"]}
```

## Engine and entry points

- **Core.** Add `ripbi_core::lint` operating on borrowed normalized objects. Retain the required facts, scoped BPA annotations and source evidence during ingestion. Give each rule a scope and required capabilities. Report three outcomes where applicable: evaluated, inapplicable (such as a canvas rule on Excel), or incomplete (required evidence missing or malformed on an applicable artifact). Record partial counts when some objects are unreadable. Reuse semantic `ObjectId` where applicable. For report owners use artifact, layout, page ID and visual ID, with display labels for people. Extend source mapping for PBIR files and JSON pointers. Use actual declaration lines for TMDL and container/member locations for archives.
- **App.** Add `ripbi_app::lint::{load, run}` and an in-memory evaluation method. Reuse the target resolution and report pairing used by search, with the unpaired-report path used by report inventory. Anchor lint project-policy discovery at the selected project's directory in both front ends, falling back to the working directory for a bare invocation. A standalone model needs no report. A thin report can run report-only checks without its model. Propagate genuine input errors. Build a dependency graph only for selected rules that require it. Parse the inputs once per lint session and reuse them when settings change. Return a typed outcome including effective rule IDs, findings, source evidence, suppressions, coverage and verdict. Sort by stable artifact, rule and owner identifiers. [Search loading pattern](../crates/ripbi-app/src/search.rs) · [Unpaired reports](../crates/ripbi-app/src/report.rs)
- **CLI.** `ripbi lint [PATH]` uses the project's curated and configured rules. Support existing `--model`, repeatable `--report` and noninteractive discovery. Offer `--pack PATH` for an additional pack, `--fail-on info|warning|error`, `--strict`, human/plain output, versioned JSON and SARIF. `ripbi lint rules` lists IDs, sources and effective settings. `ripbi lint validate --pack quality/team.yaml` checks a pack without a model. Results go to stdout and diagnostics to stderr. Exit 0 below the threshold, 1 for unsuppressed findings at or above it, and 2 for input/config failure or a strict run with incomplete coverage. Code 2 takes precedence. An incomplete non-strict run shows coverage even when it exits 0. Reuse SARIF location/URI machinery with a lint-specific rule table that can include custom IDs. [CLI dispatcher](../crates/ripbi-cli/src/entry.rs) · [Current SARIF writer](../crates/ripbi-app/src/sarif.rs)
- **Desktop.** Add **Lint project** to local setup and **Lint** to results. It must work before an unused-object scan, including for a standalone model or thin report. Use the existing project/report selection and a background worker. Show findings by model or report, rule ID, severity, object, location and reason. A rule browser exposes defaults, thresholds, loaded packs and coverage. **Add rule pack** opens YAML/JSON, validates it and saves its project-relative path. Provide a starter custom rule and show validation errors beside the file and field. Add **Ignore for this model**, **Ignore for this project**, **Ignore for me**, and a view to remove saved exceptions. Mark stale results when inputs change. Export the same lint JSON and SARIF as the CLI. [Desktop request construction](../desktop-egui/src/analysis.rs) · [Navigation](../desktop-egui/src/navigation.rs)

## Delivery order and release checks

| Increment | Deliverable | Acceptance test |
| --- | --- | --- |
| 1. End-to-end curated rules | One model rule for a real `EVALUATEANDLOG` call and one PBIR rule for visible tooltip/drillthrough pages. Wire both front ends and the coverage result. | The same PBIP produces the same two owner IDs in CLI and desktop. DAX comments and strings, a hidden tooltip, a normal page, and the alternative PBIR tooltip declaration each have a fixture. A legacy report explains its page-role coverage. |
| 2. Interoperable ignores | Model/object annotations across TMDL, BIM and ABF, plus project, model and user policy and reversible CLI/desktop actions. | A model-wide exception survives export to another supported format. An object exception leaves its sibling detectable. Two same-named models in different folders stay isolated. Both front ends show the same suppression source. Test historical spelling, case, malformed JSON, unknown upstream IDs and concurrent config edits. |
| 3. Custom rules and more defaults | Ship the YAML/JSON loader, typed predicates, schema, examples, validation, rule browser and pack import. Add an empty-calculation-group check and an opt-in page budget. | Equivalent YAML and JSON yield identical findings. A project with defaults disabled runs only the team pack. Check a page count exactly at the limit and one above it, mobile layouts, a misspelled field, duplicate IDs and a threshold override. Validate and run the example packs in CI. |
| 4. CI and desktop parity | Publish the CLI contract, effective rule list, JSON schema, SARIF and desktop export. Document scope, compatibility, configuration and suppressions. | Run with no config, project config, personal settings disabled, a model alone, a report alone, paired inputs, malformed input and a partial archive. Assert exit codes, strict coverage precedence, deterministic output, valid SARIF locations and identical exported diagnostics for the same project. Exercise the workspace and standalone desktop test suites. |

All four increments are required for the proposed first release. Expand the catalog one rule at a time after a reader can supply its facts and fixtures establish its boundaries. High-value next candidates are visible measures without descriptions, static or dynamic format coverage, literal/dynamic alt text, and visible-visual budgets. Each has a specific ingestion change in the audit above.

## How to verify the implementation

### Public samples with known outcomes

Start with the model and report pairs below. Each expected result applies to one named rule. Compare the affected owners even when other rules fire on the same input. The first three cases have published reference-tool results. The fourth has matching source evidence in two file formats already in this repository.

1. **Semantic rules — pbiplint Rule Zoo.** In the TMDL model, `'Sales'[Logged Amount]` calls `EVALUATEANDLOG`. The recorded Tabular Editor CLI 0.7.1.2 run flags only `[Logged Amount]` for `EVALUATEANDLOG_SHOULD_NOT_BE_USED_IN_PRODUCTION_MODELS`. The same run flags only `'Empty Calc Group'` for `CALCULATION_GROUPS_WITH_NO_CALCULATION_ITEMS`. Start with those two entries in the expectation file, which includes the Microsoft rule-pack checksum. [Model declaration](https://github.com/pbiplint/pbiplint/blob/23965b72a42bc8e53a5822b7997d4540be5c1258/tests/fixtures/rule-zoo.SemanticModel/definition/tables/Sales.tmdl#L132) · [Tabular Editor results](https://github.com/pbiplint/pbiplint/blob/23965b72a42bc8e53a5822b7997d4540be5c1258/tests/expectations/rule-zoo.json)
2. **Report rules — Fab Inspector's paired PBIR projects.** Run the visible tooltip/drillthrough check on `Base-rules-fails` and `Base-rules-passes`. Fab Inspector CLI 3.4.0 flags exactly two page IDs in the first project: `ReportSection8952e5fd70dcea579d3b` (Detail) and `ReportSectionadc267c0d12e40458799` (Tooltip page). Both pages are hidden in the second project and the rule has zero findings. Use the upstream spelling `HIDE_TOOLTIP_DRILLTROUGH_PAGES` when reading the captured results. The page-count rule fires in both projects. [Original PBIR projects](https://github.com/NatVanG/fab-inspector/tree/3bd9eee3bc06f6be9f5f1c0fec60bd2c446572db/FabInspector.Tests/Files/pbip) · [Failing capture](https://github.com/pbiplint/pbiplint/blob/23965b72a42bc8e53a5822b7997d4540be5c1258/tests/expectations/base-rules-fails.report.json) · [Passing capture](https://github.com/pbiplint/pbiplint/blob/23965b72a42bc8e53a5822b7997d4540be5c1258/tests/expectations/base-rules-passes.report.json)
3. **Model-wide ignores — pbiplint's paired custom-rule models.** Tabular Editor CLI 0.8.1.1 reports `HIDE_FOREIGN_KEYS` on `'Orders'[Product Key]` in the first model. The second model has a `BestPracticeAnalyzer_IgnoreRules` annotation that includes this ID, and the finding disappears. In both captures, `HIDE_FACT_TABLE_COLUMNS` still reports `'Orders'[Amount]` and `'Orders'[Quantity]`. Use these cases when implementing the corresponding rules. For the first release, exercise the same annotation on `EVALUATEANDLOG` in the small ripbi fixture below. [Model annotation](https://github.com/pbiplint/pbiplint/blob/23965b72a42bc8e53a5822b7997d4540be5c1258/tests/fixtures/custom-rules-model-ignore.SemanticModel/definition/model.tmdl) · [Before](https://github.com/pbiplint/pbiplint/blob/23965b72a42bc8e53a5822b7997d4540be5c1258/tests/expectations/custom-rules/custom-rules.json) · [After](https://github.com/pbiplint/pbiplint/blob/23965b72a42bc8e53a5822b7997d4540be5c1258/tests/expectations/custom-rules/custom-rules-model-ignore.json)
4. **CLI and desktop on a real project — Microsoft's Revenue Opportunities.** Open the checked-in PBIP and PBIX in each front end. Inspection of both report definitions gives one expected finding for the visible tooltip/drillthrough rule: `Detail` (`ReportSection9380eec50a2a0165bb4b`). The `Tooltip` page is hidden and declares its role only through its top-level type. For a second test, remove `HiddenInViewMode` from that page in a temporary PBIP copy. Expect exactly one additional owner, `ReportSectionf4c4d2dee7b9c36a1669`. This catches a parser that recognizes only `pageBinding.type`. [Sample provenance](../samples/README.md) · [PBIP](../samples/Revenue%20Opportunities.pbip) · [PBIX](../samples/Revenue%20Opportunities.pbix) · [Tooltip definition](../samples/Revenue%20Opportunities.Report/definition/pages/ReportSectionf4c4d2dee7b9c36a1669/page.json)

Use the pinned revisions in the links for reference runs. The Fab Inspector originals carry an MIT license, and ripbi already includes Microsoft's MIT notice beside its samples. For pbiplint's own fixtures and captures, use the pinned external checkout for comparison and keep ripbi-authored regression fixtures in this repository. [Fab Inspector license](https://github.com/NatVanG/fab-inspector/blob/3bd9eee3bc06f6be9f5f1c0fec60bd2c446572db/LICENSE) · [pbiplint license](https://github.com/pbiplint/pbiplint/blob/23965b72a42bc8e53a5822b7997d4540be5c1258/README.md#license) · [Fixture credits](https://github.com/pbiplint/pbiplint/blob/23965b72a42bc8e53a5822b7997d4540be5c1258/NOTICE)

**A Semantic Link Labs comparison.** Michal Molka's walkthrough shows how to run BPA on `Iowa_Facts_Dims` and export workspace results to a Lakehouse. The article provides screenshots and commands but links neither the model definition nor the exported finding rows. For a repeatable version of that exercise, Musili Adebayo's Notebook Gallery walkthrough uses Microsoft's downloadable **Sales & Returns Sample v201912** PBIX. The linked notebook retains its installation log (Semantic Link Labs 0.11.3) and executed HTML output with individual findings. For example, its duplicate-measure-definition rule lists exactly `Returns Indicator` and `Units Returned Indicator`. Use the affected measure names as a comparison case for ripbi's token-based duplicate detector. The published rows can be inspected without a Fabric workspace. Keep the notebook as an external reference. [Saved notebook output](https://github.com/Musili-Adebayo/-Musili-Adebayo-fabric_day_project_dashboard/blob/372777b7a5412ec37c118e3b5840af5d70d9e0f1/powerbi_report_notebook.ipynb) · [Molka walkthrough](https://michalmolka.medium.com/ms-fabric-sempy-labs-bpa-rules-a36c1835e941) · [Adebayo walkthrough](https://community.fabric.microsoft.com/discussions/pbi_notebookgallery/optimize-power-bi-report-with-model-best-practice-analyzer-and-vertipaq-analyzer/4803838) · [Microsoft sample PBIX](https://github.com/microsoft/powerbi-desktop-samples/blob/5b70f4219e748558394ecec59ba08c8fdd05e964/Sample%20Reports/Sales%20%26%20Returns%20Sample%20v201912.pbix)

### Establish the expected findings

During implementation, add a small PBIP fixture under `crates/ripbi-cli/tests/fixtures/lint-project` that both front ends can open. Give it a measure named `'Sales'[Debug Margin]` that calls `EVALUATEANDLOG` and a visible tooltip page with ID `Tip`. Add a normal page, a hidden tooltip, and two measures that mention the function only in a comment or string. With the curated defaults and no saved exceptions, expect exactly two findings, one on the debug measure and one on `Tip`. Record the expected rule ID, owner, severity and source location for each by inspecting the fixture. A count of two alone would also pass if the wrong measure were flagged.

For each additional curated rule, keep a violating example and its smallest passing edit. Apply the edit and assert that exactly the expected finding disappears. For a port, run the same input and settings through the relevant upstream analyzer once, and record its version, rule revision, and observed owner IDs. Use those recorded expectations in offline CI. Document intentional differences beside the case. Review changes to expected findings against the rule and fixture before accepting a new snapshot.

### Run the acceptance cases

| What to exercise | Action and expected result |
| --- | --- |
| Curated rules and input formats | Run the fixture as a paired project, a standalone model, and a standalone report. Expect both findings, only the measure finding, and only the page finding, respectively. Test the same model data and annotations in TMDL, BIM and ABF, including embedded model readers. Match logical owners across formats and check each format's own source location. A legacy report with unavailable page-role evidence records incomplete coverage. Canvas checks on Excel or a generated stub produce no canvas findings. |
| User-authored rules | Validate equivalent YAML and JSON packs, then load each independently with defaults disabled. Use a pack with both a measure rule and a report rule. Assert identical findings and effective severities. For the page budget, 12 desktop pages plus a mobile layout passes a maximum of 12. Adding a thirteenth desktop page produces one report finding. An unsupported field, case-colliding ID or invalid threshold identifies the bad rule and fails validation before scanning. An unavailable field under `not` stays unknown. |
| Ignore scope and persistence | Add a second violating measure and a second model with the same display name. Ignore the first measure in Tabular Editor and expect its sibling to remain. Move the exception to model scope and expect the other model and the report to remain detectable. Repeat with a project-wide ignore, a personal ignore and a one-run flag using a temporary user-config directory. Restart both front ends to check persistence, then remove each saved ignore. With two active ignore sources, removing one must still show the other under `--show-suppressed`. |
| Coverage and CI verdict | Run a clean fixture (exit 0), a finding at the configured threshold (1), a finding below it (0), and a bad config (2). Combine an unreadable child visual with a valid finding elsewhere. The valid finding and incomplete coverage must both be reported. Expect 1 when the finding meets the threshold and 2 with `--strict`. Verify that a solely inapplicable rule does not make a strict run incomplete. |
| Output consumers | Parse CLI stdout as JSON with diagnostics on stderr. Validate JSON against the published lint schema and SARIF against the checked-in SARIF 2.1.0 schema. Resolve a TMDL line and a PBIR JSON pointer back to the exact fixture objects. Check archive/member locations, custom rule IDs, repeatable ordering and suppression counts. [Existing SARIF schema test](../crates/ripbi-cli/tests/sarif.rs) |

### Check the desktop workflow against the CLI

Use a temporary copy of the fixture and a clean user configuration for both front ends. Once the fixture and command ship, this reference run from the repository root should print the two findings and exit 1.

```sh
cargo run --locked -p ripbi --bin ripbi -- lint crates/ripbi-cli/tests/fixtures/lint-project/Lint.pbip --no-user-config --fail-on info --json
```

1. Open that PBIP in desktop setup and choose **Lint project** before running any scan. Export lint JSON and SARIF. Compare parsed exports with CLI output for the same settings, including rule IDs, owners, severities, evidence, coverage, suppression sources and verdict. Compare findings with the independently recorded expectations as well.
2. Import the example team pack in desktop. Run the CLI from a different working directory against the same project. Both should find the saved pack and resolve its relative path. Try an invalid pack and verify the desktop identifies the bad field and the last valid configuration is still usable.
3. Use **Ignore for this model** on the debug measure's rule in desktop. The CLI should now report only the tooltip finding for the curated rules. Remove the saved exception through the CLI and reopen the project in desktop. The measure finding should return.
4. Change the selected report while a run is pending. Verify desktop labels the previous results as stale and that the older worker cannot replace results for the new selection. Export again and check the artifact path belongs to the displayed run.

### Run both test suites

Put rule semantics in core tests, input discovery and policy in app tests, exit codes and file outputs in CLI integration tests, and setup, saved settings and export behavior in the desktop suite. Run both workspaces from the repository root. The desktop package has its own manifest and lockfile. [Workspace CI](../.github/workflows/ci.yml) · [Desktop CI](../.github/workflows/desktop.yml)

```sh
cargo test --workspace --locked
cargo test --manifest-path desktop-egui/Cargo.toml --locked
```

The release check passes when every enabled default has a reviewed passing and failing case, the format and ignore cases produce their expected owners and verdicts, and both front ends reproduce the reference findings and exports.

### Reproduce the full-catalog comparison

Build the CLI in this checkout and run the comparison against a separate checkout of the public samples. The script runs both catalogs offline and exits with an error on an unexpected difference. It checks each rule's complete set of affected owners, including rules with zero findings.

```sh
cargo build --locked -p ripbi
git clone https://github.com/pbiplint/pbiplint.git /tmp/pbiplint-samples
git -C /tmp/pbiplint-samples checkout 23965b72a42bc8e53a5822b7997d4540be5c1258
python3 scripts/verify_lint_catalog.py /tmp/pbiplint-samples
```

The model comparison uses 11 Tabular Editor captures with 780 scored rule–model pairs and one upstream skip. Seven checks on the untyped-columns sample depend on data types inferred by the live engine. ripbi reports incomplete coverage for those missing types. On Rule Zoo, the bare `MAX([Ordinal])` in a calculation item is broken and leaves the hidden column unused. Qualifying it as `MAX('Time Intelligence'[Ordinal])` resolves the column. A live Fabric Analysis Services run confirmed both outcomes. In another comparison, the user-defined function `Set.Intersect` is distinct from the DAX function `INTERSECT`. The Rule Zoo duplicate-measure comparison expects the two matching SUM measures. Its two constant measures both return 1, below ripbi’s four-token minimum. The verifier checks the specific owners for each difference. Both Fab Inspector report captures contribute 11 checks each. [Verification script](../scripts/verify_lint_catalog.py)

The calculation-item row-source regression also has a live Analysis Services control.
In an isolated model, calculation items with ordinals 3, 4 and 5 evaluated
`MAXX` over a filtered table, chained table variables and `TOPN`. Each returned
its own ordinal and appeared in `DISCOVER_CALC_DEPENDENCY` with a dependency on
`'Time Intelligence'[Ordinal]`. A fourth item iterated a positional union of
two literal rows named `Ordinal`. It returned 91 and had no physical column
dependency. The offline tests require incomplete coverage for that positional
union, alongside the exact bindings for the three known row sources.

## Imported Tabular Editor rule coverage

The acceptance test imports Microsoft's pinned `BPARules.json` unchanged. **70 of 71 rules run (99%)**. The remaining skipped rule is listed below. A custom file that shares an ID with Microsoft still uses its own scope and expression. [Microsoft catalog](https://github.com/microsoft/Analysis-Services/blob/50e8ce5028dd7046e73974ec69cb79af225e41b0/BestPracticeRules/BPARules.json)

| Skipped upstream ID | Expression feature |
| --- | --- |
| `AVOID_DUPLICATE_MEASURES` | Compares normalized measure expressions using chained `Replace` calls and the outer object. The bundled token-based duplicate detector uses different matching criteria. |

The original `UNNECESSARY_COLUMNS` uses ripbi’s existing hidden-column evaluator, including DAX uses, relationships, hierarchies, sort-by columns, RLS filters and OLS permissions. The imported division check evaluates Microsoft’s two text patterns. A slash after a field or closing parenthesis qualifies when followed by the end of the expression or a character other than `/` or `*`. This can match inside quoted DAX text. The bundled division check uses DAX tokens.

On the checked-in AdventureWorks Sales model, 63 rules have complete coverage. Seven more run with partial coverage because offline metadata omits some required facts. The regression test compares the exact affected object names for each of the 70 runnable rules, including those with zero findings. Normal tests read the checked-in capture and need only Rust.

```sh
cargo test --locked -p ripbi --test lint imported_microsoft_rules_match_the_adventureworks_tabular_editor_capture
```

To regenerate the reference independently, use the .NET 10 SDK and the Tabular Editor BPALib revision below. Run these commands from the ripbi repository root. The capture uses Tabular Editor’s TOM reader and analyzer for every rule and normalizes its owner names to ripbi’s display format. [Tabular Editor analyzer](https://github.com/TabularEditor/TabularEditor/blob/0fa23b1b251fcb8157a72c8d9e1d25b5cbbfba8c/TabularEditor/BestPracticeAnalyzer/BestPracticeRule.cs)

```sh
ref_dir=$(mktemp -d)
git clone https://github.com/TabularEditor/TabularEditor.git "$ref_dir/te"
git -C "$ref_dir/te" checkout 0fa23b1b251fcb8157a72c8d9e1d25b5cbbfba8c
cp -R scripts/bpa-reference "$ref_dir/capture"
dotnet run --project "$ref_dir/capture/capture.csproj" --framework net10.0 \
  -p:TargetFrameworks=net10.0 -p:TabularEditorPath="$ref_dir/te" -- \
  "samples/AdventureWorks Sales.SemanticModel/definition" \
  crates/ripbi-core/src/lint/bpa/BPARules.json "$ref_dir/findings.json"
diff -u crates/ripbi-cli/tests/fixtures/adventureworks-bpa.json "$ref_dir/findings.json"
```
