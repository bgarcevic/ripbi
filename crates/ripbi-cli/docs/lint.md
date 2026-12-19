# Lint a Power BI project

Use `ripbi lint` to check a model and its reports against a set of rules.
To see one warning you can investigate, run this from the repository root.

```sh
ripbi lint "samples/Revenue Opportunities.pbip" --profile minimal --verbose
```

The **Detail** drillthrough page appears in report navigation. The warning
suggests hiding the page and points to its definition. With the default
warning threshold the command exits 1. In the desktop app, choose **Lint
project** and expand **Details** for the same location.

## What changes with the default checks?

```sh
ripbi lint "samples/Revenue Opportunities.pbip"
```

With the default **Essential** profile, the sample also flags four DAX
expressions that use unqualified column names. You'll see an incomplete
coverage message because some relationship properties are missing.
The findings still apply. The message tells you which checks couldn't
run on every object. Use [`--strict`](#automation) to fail on coverage gaps.

## Choose what to check

| Input | Example |
|---|---|
| A model and its reports | `ripbi lint --model models/Finance.SemanticModel --report reports/` |
| Just the model | `ripbi lint models/Finance.SemanticModel` |
| A report, even without a local model | `ripbi lint reports/Finance.Report --json` |
| A paginated report with project settings | `ripbi lint Invoice.rdl` |

Repeat `--report` to add reports. The [pairing rules](scan/overview.md#inputs-and-pairing)
also apply to lint. In CI, use `--no-input` to prevent interactive project
selection. Add `--verbose` (or `-v`) for rule IDs and locations such as line
numbers, archive members and JSON pointers. The summary counts distinct
rules across all inputs.

## Find off-canvas visuals

Use `ripbi lint Sales.pbip --enable-rule RIPBI_OFF_CANVAS_VISUAL --verbose`
or choose Full in desktop. The warning shows the visual's page-relative
(x, y), size and canvas size. The rule checks desktop PBIR and legacy Layout
rectangles, applying parent group offsets. A visual that just touches an
edge has no visible area. Even a fractional overlap counts as visible.
A custom `report.visual` rule can test `partially_clipped` separately.

The phone layout has its own coordinates and is excluded from this check.
Missing dimensions, invalid bounds and unresolved group chains make coverage
incomplete. An off-page visual still keeps its field bindings live. Suppress
an intentional layout with `ignore = ["pageId/visualId"]` under
`[lint.rules.RIPBI_OFF_CANVAS_VISUAL]`.

## Find implicit aggregations

```sh
ripbi lint "samples/Store Sales.pbip" --enable-rule RIPBI_IMPLICIT_AGGREGATION --verbose
```

Enable **Visual aggregates a column directly** in desktop **Rules**, or choose
the Full profile. Each warning names the page, visual, field well when known,
aggregation and column. Replace the projection with an explicit DAX measure
when you want a common definition across reports. To keep an intentional
aggregation, add the visual ID pair (for example `"p1/v1"`) to
`ignore` for this rule or suppress just the printed projection owner.

The check reads PBIR field wells and legacy Layout query selections on desktop
pages. Repeated query encodings and sorts add no warnings. Grouping columns
and explicit measures do not trigger it. Unsupported aggregation shapes or
missing query evidence can leave coverage incomplete. JSON and SARIF point
to the projection or the enclosing legacy JSON string. Scan usage stays the
same. Custom rules can test `has_implicit_aggregation` once per visual.

## Browse the rules

`ripbi lint rules` lists the effective catalog in severity order (error, warning, info), then by rule ID within each severity. Pass a project path to use its settings. The desktop **Rules** tab uses the same order and filters.

```sh
ripbi lint rules Finance.pbip --enabled --severity error
ripbi lint rules --search "duplicate measure"
ripbi lint rules --profile minimal --disabled --search "custom visual" --json
```

Combine `--severity` with `--enabled` or `--disabled` to narrow the list. Severity matches the exact level after overrides. Search is case-insensitive and each word must appear somewhere in the rule ID, title, scope or source. These filters also apply to JSON output.

## Choose a profile

| Profile | Bundled checks |
| --- | --- |
| **Minimal** (3) | Debugging calls in measures, empty calculation groups and visible tooltip or drillthrough pages. |
| **Essential** (default, 22) | Includes Minimal and adds checks for model definitions, DAX maintenance, relationship and row-security behavior, and unused custom visuals. |
| **Full** (87) | All 71 Microsoft model BPA rules, the 11 executable rules in Fab Inspector's Power BI base catalog and five ripbi rules for off-canvas visuals, implicit aggregations, the report page budget, unused DAX variables and model-internal orphans. |

```sh
ripbi lint "samples/Revenue Opportunities.pbip" --profile minimal
ripbi lint "samples/Revenue Opportunities.pbip" --profile full
ripbi lint rules --profile full --json
```

Choose **Project profile** in the desktop lint view to save the selection in `ripbi.toml` and refresh the results. Both clients use the project profile, then the personal profile, then Essential if neither is set. The CLI's `--profile` takes precedence for one invocation. Each rule's listing includes its minimum profile, effective enablement, severity and source. Local rule packs participate in every profile. Explicit rule overrides apply after profile selection.

Desktop findings show the severity, issue, affected page or model object and suggested fix. Expand an object's **Details** for its rule ID, file, line, archive member or JSON pointer.

Full pins the [Microsoft Analysis Services BPA catalog](https://github.com/microsoft/Analysis-Services/blob/50e8ce5028dd7046e73974ec69cb79af225e41b0/BestPracticeRules/BPARules.json) and the [Fab Inspector PBIR base catalog](https://github.com/NatVanG/fab-inspector/blob/3bd9eee3bc06f6be9f5f1c0fec60bd2c446572db/Rules/Base-rules.json). The latter also contains a disabled rule-writing example. ripbi preserves the rule IDs, including upstream punctuation and the spelling of `HIDE_TOOLTIP_DRILLTROUGH_PAGES`. Quote rule IDs containing punctuation in TOML section names. Full includes both Fab Inspector's ten-page check and the existing ripbi page budget (12 pages by default).

When a DAX iterator reads a field whose source ripbi cannot determine, hidden-object cleanup withholds affected candidates. **Coverage** identifies the expression and field.

Some model checks require measured row counts, cardinalities or VertiPaq annotations. A project folder can omit those statistics. Open **Coverage** or inspect `coverage` in JSON to distinguish a completed check from one that lacks evidence. Legacy report Layout exposes fewer visual and page properties than PBIR. Workbooks, RDL, Fabric apps and report stubs are inapplicable to canvas rules. Reader diagnostics appear under `notices`.

### Why these rules are Essential

ripbi curates the profiles. Essential takes 20 checks from Microsoft’s model BPA catalog and two from Fab Inspector’s report catalog. Each points to a specific object that an author can inspect, from a missing source field to a filter path that needs testing under a role. Full adds checks whose thresholds or conventions teams often need to tune, such as a ten-page report limit or a prescribed date format.

**Model definitions and client behavior**

| Rule ID | Why review it |
| --- | --- |
| `DATA_COLUMNS_MUST_HAVE_A_SOURCE_COLUMN` | A data column with an empty source mapping has no named field to read from its partition. Correct the mapping before refresh. |
| `EXPRESSION_RELIANT_OBJECTS_MUST_HAVE_AN_EXPRESSION` | An empty expression on a measure, calculation item or calculated column leaves its calculation undefined. |
| `AVOID_STRUCTURED_DATA_SOURCES_WITH_PROVIDER_PARTITIONS` | A query partition references a structured data source. Check this pairing when configuring refresh. |
| `SET_ISAVAILABLEINMDX_TO_TRUE_ON_NECESSARY_COLUMNS` | A hierarchy, sort or variation uses a column with its MDX attribute disabled. That dependency matters to clients such as Excel. |
| `AVOID_INVALID_NAME_CHARACTERS` | A non-whitespace control character in an object name can be invisible when an author copies or references the name. |
| `AVOID_INVALID_DESCRIPTION_CHARACTERS` | The same characters in descriptions can carry into tooltips, documentation and exported metadata. Ordinary multiline descriptions are allowed. |
| `CALCULATION_GROUPS_WITH_NO_CALCULATION_ITEMS` | An empty calculation group exposes no calculation for a report author to apply. |
| `PERSPECTIVES_WITH_NO_OBJECTS` | A perspective with zero tables gives clients an empty field list. |

**DAX and measure maintenance**

| Rule ID | Why review it |
| --- | --- |
| `EVALUATEANDLOG_SHOULD_NOT_BE_USED_IN_PRODUCTION_MODELS` | A measure still calls the DAX debugging function. Review the instrumentation before publishing. |
| `AVOID_DUPLICATE_MEASURES` | Measures with matching DAX can drift when someone updates just one copy. Review their consumers and intended meaning before consolidating them. |
| `DAX_COLUMNS_FULLY_QUALIFIED` | A bare column reference such as `[Amount]` leaves the owning table implicit. Writing `Sales[Amount]` makes the column's identity clear. |
| `DAX_MEASURES_UNQUALIFIED` | A reference such as `Sales[Margin]` ties a measure to its current home table. Writing `[Margin]` keeps the reference usable when the measure moves. |
| `PROVIDE_FORMAT_STRING_FOR_MEASURES` | A visible measure without a static or dynamic format leaves clients to choose how to display values such as percentages and currency. |

**Relationships, security and dates**

| Rule ID | Why review it |
| --- | --- |
| `RELATIONSHIP_COLUMNS_SAME_DATA_TYPE` | The relationship joins columns with different declared types. Matching types makes key comparisons predictable. |
| `FIX_REFERENTIAL_INTEGRITY_VIOLATIONS` | A positive `Vertipaq_RIViolationInvalidRows` count records unmatched relationship keys. Investigate them if totals appear under a blank member. Missing counts appear in Coverage. |
| `MANY-TO-MANY_RELATIONSHIPS_SHOULD_BE_SINGLE-DIRECTION` | Filters can travel both ways across a many-to-many link. Check that the resulting totals and filter paths are intentional. |
| `AVOID_USING_MANY-TO-MANY_RELATIONSHIPS_ON_TABLES_USED_FOR_DYNAMIC_ROW_LEVEL_SECURITY` | A many-to-many endpoint table has a row-security filter. Test which rows each role can see. The check considers any nonempty table filter, including static filters. |
| `AVOID_THE_USERELATIONSHIP_FUNCTION_AND_RLS_AGAINST_THE_SAME_TABLE` | A measure targets a secured table with `USERELATIONSHIP`. Test the measure under the affected role, where relationship activation can be restricted. |
| `INACTIVE_RELATIONSHIPS_THAT_ARE_NEVER_ACTIVATED` | No model measure or calculation item activates this inactive relationship. Check external consumers before removing a deliberately available path. |
| `REMOVE_AUTO-DATE_TABLE` | A calculated table has a generated auto-date name. Review the extra calendar and any reports using its hierarchy before adopting a shared date table. |

**Report behavior**

| Rule ID | Why review it |
| --- | --- |
| `HIDE_TOOLTIP_DRILLTROUGH_PAGES` | A tooltip or drillthrough page appears in ordinary navigation. Opening it there can skip the context supplied by the source visual. |
| `REMOVE_UNUSED_CUSTOM_VISUALS` | The report declares a custom visual type that no desktop visual uses. The author can remove an unnecessary dependency. |

### Review duplicate measures

**Duplicate measures** (`AVOID_DUPLICATE_MEASURES`) is a semantic-model measure rule in Essential and Full. It compares measures across the selected model and reports, including measures local to different reports. In desktop **Lint → Findings**, look under the semantic model, or under a defining report when the project has no local model. Each match lists the measures and where they are defined. Expand **Shared DAX** to see their formula. The CLI shows the same matches alongside the other findings. Use `--verbose` for the full formula and source locations.

The check uses ripbi's DAX tokens. `SUM('Sales'[Amount])` matches `sum ( Sales[AMOUNT] ) -- total`. Comments, whitespace between tokens, identifier case and table-name quoting do not affect the match. String literals, numeric values as written, operators and explicit table qualifiers matter. Expressions shorter than four tokens, such as `1`, `[Total]` or `BLANK()`, are skipped. These choices extend the Microsoft rule to catch formatting variants and focus on formulas worth reviewing. Check the measures' consumers, formats and intended meaning before consolidating them.

The lint result contains one finding per affected measure so each keeps its source and ignore settings. JSON links those findings to the shared formula and members in `duplicate_groups`. Existing integrations can still read the advisory duplicate records from `ripbi scan --json` and `ripbi scan --plain`.

### Review model cleanup candidates

Full includes two additional model checks. Enable either on its own with Essential:

```sh
ripbi lint Finance.pbip --enable-rule RIPBI_UNUSED_DAX_VARIABLE
ripbi lint Finance.pbip --enable-rule RIPBI_MODEL_INTERNAL_ORPHAN --stats-from Finance.vpax
```

- **Unused DAX variable** names unused declarations in measures, calculated columns, calculated tables and calculation items. It follows nested `VAR`/`RETURN` scopes. Comments, string literals and bracketed field names cannot use a variable. Expressions with unsupported variable syntax appear under incomplete coverage.
- **Hidden object with no references within the semantic model** checks hidden columns, measures and tables. A column or measure inherits its table’s hidden status. An incoming use in DAX, relationships, security, hierarchies, sorting or Power Query protects the target. For example, a hidden measure used by a visible KPI is exempt. A hidden measure that only calls other measures can still be a candidate. A hidden table is a candidate only if it and its members have no recorded uses or keep annotations. Merely declaring a column or partition is routine table structure. External reports and Excel clients may still use the object. Supply reports to `ripbi scan --report <path>` to check observed usage before removing it. This informational rule falls below the usual warning threshold.

For removal candidates, CLI and desktop show the object's measured storage when available. Lint reads embedded statistics and accepts the same `--stats-from` sources and project setting as scan. A lower bound means the catalog lists only part of the storage. In-memory measurements come from VPAX. Different rules may identify the same bytes. Editing a DAX variable has no estimated storage saving.

## Use an existing Tabular Editor BPARules.json

Pass the original JSON file to either client. A team can keep the file under version control and use the same revision locally and in CI.

```sh
ripbi lint validate --bpa-rules quality/BPARules.json
ripbi lint Finance.pbip --bpa-rules quality/BPARules.json --json
```

In desktop, open **Lint → Rules → Add rule pack…** and select the JSON file. The selection is saved in the project’s `ripbi.toml`. To configure it by hand, add `packs = ["quality/BPARules.json"]` under `[lint]`. Set `defaults = false` there to run only the imported packs. Otherwise, each imported rule takes precedence over a bundled rule with the same ID. Importing two files with the same rule ID produces a configuration error.

For example, a rule with scope `Measure` and expression `Table.Name == "Sales" and Name.StartsWith("Temp")` finds measures whose names start with **Temp** in **Sales**. Both clients honor the rule’s ID, severity, minimum model compatibility level and existing ignore annotations. Imports are read-only and ignore `FixExpression`.

The interpreter supports boolean logic, comparisons, selected TOM properties, string predicates, literal regular expressions, and collection checks such as `Columns.Any(IsHidden)` and `Measures.Count() > 5`. Direct `DependsOn` and `ReferencedBy` counts use the model’s DAX dependency graph. For recognized Microsoft expressions, ripbi can also reuse a built-in evaluator after checking the ID, scope and expression. Editing a predicate requires ripbi to evaluate the new expression.

`lint validate` lists skipped IDs and the construct that prevented evaluation. In desktop, expand the rule or open **Coverage**. In lint JSON, inspect `rules[].skipped_reason` and per-model `coverage`. SARIF includes coverage warnings as tool notifications. With `--strict`, incomplete model coverage returns exit code 2.

## Add a rule

Save the following as `quality/team.yaml`. The condition describes an object that should produce a finding.

```yaml
version: 1
rules:
  - id: TEAM_REPORT_BUDGET
    title: Review reports with more than ten pages
    scope: report
    severity: warning
    when: {field: desktop_page_count, gt: 10}
    message: Review whether the report can be split.
```

```sh
ripbi lint validate --pack quality/team.yaml
ripbi lint --pack quality/team.yaml
```

Each native ripbi `.yaml`, `.yml` or `.json` pack uses the same [version 1 rule schema](lint-rule-pack.schema.json). Rules have unique case-insensitive IDs. Use one field and one operator per leaf, or combine predicates using `all: [...]`, `any: [...]` or `not: {...}`. Unknown facts stay unknown under negation. An `all` can still be decided by a false operand, and an `any` by a true one.

| Scope | Available fields |
| --- | --- |
| `model.column` | `name`, `hidden` and the [column checks in the rule schema](lint-rule-pack.schema.json#/$defs/model_column), including `floating_point`, `missing_source_column` and `visible_foreign_key` |
| `model` | `name`, `marked_date_table`, `calculated_column_count`, `excessive_complex_relationships`, `direct_query_without_aggregations` |
| `model.graph_object` | `name`, `no_internal_references` for direct graph checks, `hidden_without_internal_references` for the hidden-object cleanup check |
| `model.object` | `name` and cross-object naming and description checks, such as `missing_description` and `name_has_outer_spaces` |
| `model.table` | `name`, `hidden`, `relationship_count` and the table checks listed in the schema |
| `model.relationship` | `name`, `cross_filter`, `from_cardinality`, `to_cardinality`, `invalid_rows` and relationship checks |
| `model.partition` | `name`, `heavy_m_transformations`, `query_on_structured_source` |
| `model.role`, `model.table_permission` | `name` in both scopes, `member_count` on roles and `dynamic_rls` on permissions |
| `model.perspective`, `model.data_source` | `name` in both scopes, `perspective_table_count` on perspectives and `unused_source` on data sources |
| `model.measure` | `name`, `hidden` (includes table visibility), `expression`, `duplicate_measure` (another measure in the model has matching DAX) |
| `model.calculation_group` | `name`, `hidden`, `item_count` |
| `report` | `name`, `desktop_page_count` |
| `report.page` | `name` (page ID), `display_name`, `hidden`, `role`, `height`, `visible_visual_count`, `top_n_visual_count`, `advanced_filter_visual_count` |
| `report.visual` | `name`, `visual_type`, `hidden`, `projection_count`, `has_alt_text`, `has_hex_colour`, `has_implicit_aggregation`, `off_canvas`, `partially_clipped`, `show_all_categories` |
| `report.custom_visual` | `name`, `used` (desktop pages) |
| `model.dax_object` | `name`, `expression`, and the boolean BPA expression checks enumerated in the rule schema |

Use `eq` for scalar equality, `gt`, `gte`, `lt` and `lte` for counts, and `starts_with` for case-sensitive text prefixes. Use `{field: expression, calls: EVALUATEANDLOG}` for a case-insensitive DAX function call.

The Fab Inspector page budget counts visible desktop visuals and excludes groups, shapes, slicers, action buttons and text boxes. Each Top N or advanced-filter check counts visuals with the given filter type once per page. The theme rule matches hex-looking text anywhere in the visual JSON, including titles. The alt-text rule accepts nonempty literal text and field-bound expressions, and exempts shapes. Enhanced PBIR supplies these facts for both folder and archive inputs. Legacy Layout supports the page budget based on page count and the visible-page height rule. The coverage result identifies missing visual facts.

Model expression checks follow Microsoft's TOM scopes. For example, the `IFERROR` rule applies to measure and calculated-column expressions. A table permission, calculation item or KPI retains its own owner ID when an applicable rule finds a violation. Hidden unused measures are checked against model DAX references. Report usage is available separately in `ripbi scan`. Function checks match complete, case-insensitive DAX calls. For example, an `INTERSECT` string literal, a comment and a call to a user-defined function named `Set.Intersect` all pass the built-in `INTERSECT` check. Column qualification follows Tabular Editor’s handling of bare names in calculation items.

## Save team settings

Add `[lint]` to the project's `ripbi.toml`. Settings and pack paths resolve from that file. Discovery starts at the explicitly selected project, model or report, or the working directory on a bare invocation.

```toml
[lint]
packs = ["quality/team.yaml"]
defaults = true
profile = "essential"
fail_on = "warning"

[lint.rules.RIPBI_REPORT_PAGE_BUDGET]
enabled = true
max_pages = 15
severity = "info"

[lint.rules.RIPBI_MODEL_INTERNAL_ORPHAN]
enabled = true
ignore = ["'Sales'[Draft*]"]

[lint.models."models/Finance.SemanticModel"]
ignore = ["EVALUATEANDLOG_SHOULD_NOT_BE_USED_IN_PRODUCTION_MODELS"]
```

Per-rule `ignore` patterns match the stable finding owner using the same case-insensitive `*` and `?` globs as scan. Use `--enable-rule ID` or `--disable-rule ID` to override rule selection for one run. `--ruleset default|strict` selects Essential or Full, and `--min-severity` aliases `--fail-on`.

Set `defaults = false` to load only team packs. User, project and invocation settings apply in that order. A rule override can set severity or enablement. `RIPBI_REPORT_PAGE_BUDGET` accepts `max_pages`, and `REDUCE_VISUALS_ON_PAGE` accepts `max_visuals`.

## Ignore a rule

```sh
ripbi lint --ignore-rule HIDE_TOOLTIP_DRILLTROUGH_PAGES
ripbi lint ignore HIDE_TOOLTIP_DRILLTROUGH_PAGES --project
ripbi lint ignore EVALUATEANDLOG_SHOULD_NOT_BE_USED_IN_PRODUCTION_MODELS --model models/Finance.SemanticModel
ripbi lint unignore HIDE_TOOLTIP_DRILLTROUGH_PAGES --project
ripbi lint --show-suppressed
```

Project and model actions edit `ripbi.toml`. Use `--user` to store the ignore for all your projects in `ripbi/lint.toml` under the platform configuration directory (an absolute `XDG_CONFIG_HOME`, or the platform default). `--no-user-config` bypasses personal settings. Matching exceptions accumulate. The last matching exception must be removed for a finding to affect the verdict again.

The CLI and desktop app leave a small lock file beside the settings file so
concurrent edits are saved in order. You can add `ripbi.toml.lock` to your
project's `.gitignore`.

The semantic model reader also recognizes the Tabular Editor model or object annotation `BestPracticeAnalyzer_IgnoreRules`, including its historical spelling `BestPractizeAnalyzer_IgnoreRules` when the canonical spelling is absent. Its value is JSON, for example `{"RuleIDs":["EVALUATEANDLOG_SHOULD_NOT_BE_USED_IN_PRODUCTION_MODELS"]}`. A model annotation applies to semantic findings throughout that model. An object annotation applies to findings on that owner. The rule ID matches without case. Existing scan ignore patterns and `ripbi_keep` apply to the unused-object analysis.

## Compare with a baseline checkout

Run from the root of your current checkout. The baseline uses the same
relative project, model and report paths under its own root. Absolute paths
are shared inputs, as with [scan comparisons](scan/compare.md).

```sh
git worktree add --detach ../base origin/main
ripbi lint Sales.pbip --compare-root ../base --compare-label main --no-user-config
```

Both sides use the **current** rule catalog, packs, profile, severity,
overrides and external exceptions. This works even if a new pack exists only
on the pull request. Each checkout supplies its own model annotations,
discovered inputs and storage evidence. Enabling a rule checks both versions.
A disabled rule runs on neither side and cannot produce a fix.

Findings match by rule ID, relative artifact and case-insensitive owner, such
as a measure or a page and visual ID. Changing a line number or display title
preserves the match. Renaming an owner can produce a new and a fixed finding.
Suppression changes alone never establish a fix.

| State | Evidence |
| --- | --- |
| New | Detected only here, with comparable coverage. |
| Existing | Detected on both checkouts. |
| Fixed | Detected only on the baseline, with comparable coverage. |
| Unverified | An input or check is missing, inapplicable on one side or incomplete. |

Only active **new** findings at or above `--fail-on` cause exit 1. Use
`--strict` to return 2 for comparison gaps on either side. An unreadable
checkout or explicitly requested input is an error (exit 2). Review the
[output fields](output.md#baseline-results) before treating an empty diff
as evidence that every check ran.

For a pull request job with the base commit available locally, use a fresh
worktree next to the repository. Preserve the command's exit code when you
upload the SARIF artifact.

```sh
git worktree add --detach ../lint-base "$BASE_SHA"
ripbi lint Sales.pbip --compare-root ../lint-base --no-input --no-user-config \
  --strict --sarif > lint.sarif
```

## Automation

Run this from a project folder to publish SARIF using only the project's
settings. The job fails if coverage is incomplete or a finding reaches the
configured threshold.

```sh
ripbi lint --no-input --strict --no-user-config --sarif > lint.sarif
```

Use `--json` for the [version 1 result contract](output.md), `--sarif` for SARIF 2.1.0, or `--plain` for tab-separated findings. JSON includes effective rules, packs, selected artifacts, findings and their locations, suppression counts, parser notices and coverage per rule and artifact. Diagnostics go to stderr. Choose `--fail-on info|warning|error` to change the default threshold of warning.

| Exit | Meaning |
| --- | --- |
| 0 | All unsuppressed findings are below the failure threshold. Check coverage when using a partial input. |
| 1 | At least one unsuppressed finding meets the threshold. |
| 2 | Invalid input or configuration, or incomplete coverage under `--strict`. This takes precedence over findings. |
