# Validation and known boundaries

When a result surprises you, first check which reports the scan read and
which references it understood. The report count, `--verbose` output,
and parser notices explain the scope of a particular run.

## Known boundaries

| What you have | What the scan can tell you |
|---|---|
| A local report and model | ripbi follows references from the reports it reads. Unchecked thin reports, Excel files, XMLA clients, and other models can still use a field. Supply known workbooks with `--report`, [include logged queries](queries.md), or [mark an object to keep](keep.md). |
| A model alone | Supply a connected report with `--report`. Without one, the scan normally exits `2`. For a pipeline that visits all models, `--allow-no-reports` skips this case. |
| A thin PBIX with its model elsewhere | Pass the model with `--model`, or place one unambiguous supported model beside the report. An ABF or `model.bim` supplies only a model. PBIX files with an embedded model and PBIT templates can supply both. See [supported inputs](https://bgarcevic.github.io/ripbi/inputs.html). |
| A directory containing reports for several models | Pass a model with `--model` (or a positional path naming the semantic model) and the search directory with `--report`. ripbi lists reports it paired and those it excluded. Other positional targets accept individual report items. |
| A report that uses a `byConnection` reference | ripbi matches the dataset name from the initial catalog against the model's folder stem or display name, ignoring case. Service model IDs and local logical IDs use different identifiers. Inspect name-only matches with `--verbose`. |
| A broken field reference | `--broken` selects both broken visual bindings and broken DAX artifacts. The JSON has a separate section for each. The `unused` array lists objects, while a broken binding identifies a reference site. |

If a report under a search directory points to another model, it is excluded.
If its model reference cannot be resolved, ripbi reports a skip notice. Treat
those two outcomes differently when deciding whether your report coverage is
complete. See [inputs and pairing](overview.md#inputs-and-pairing).

## Validation

The test suite compares findings and their dependency chains against external
unused-object analyses of three public samples. The expected results also
record where the tools use different rules.

- [AdventureWorks](../../tests/fixtures/adventure-works-baseline.txt) includes
  a group of unused field-parameter objects in `Time Intelligence`.
- [Regional Sales](../../tests/fixtures/regional-sales-baseline.txt) helps
  check tables connected only by a relationship. A relationship alone does
  not establish that a report uses a table.
- [Artificial Intelligence](../../tests/fixtures/artificial-intelligence-baseline.txt)
  tests auto date/time tables and bookmarks. The date hierarchy for
  `'Opportunity Calendar'[Date]` is used. Five other date columns have local
  hierarchies that no visual uses. The scan reports a verdict for each date
  table in `auto_date_time` and avoids listing its members twice.

Some uses are easy to miss when you review the report by hand:

- A bookmark can reapply saved filters. Its references count while the page
  exists. A saved section for a deleted page produces a `stale_state`
  notice. A bookmark with only deleted pages and no report-level filters is
  itself a finding. Fields reached only through that bookmark may also become
  findings, as happens with the `Cases` and `Case Calendar` tables in the
  Artificial Intelligence sample.
- A hidden page can supply a drillthrough filter. A visual in the phone layout
  can be the only consumer of a field. Both count. Phone references carry the
  label `mobile layout` and contribute to the root count. Report-level measures
  and bookmarks are read from the desktop report definition.
- A used table retains its designated model key and default row label. Impact
  and desktop Lineage identify the owning table for either designation.
- A DirectQuery report page can poll a measure for changes. An enabled page
  keeps the designated measure and its inputs live. Impact and Lineage show
  the consuming report and page. The polling interval alone supplies no binding.
- An inactive relationship can be used by a live `USERELATIONSHIP` call.
  When nothing activates it, the relationship and columns used only by it can
  appear together as findings.
- Power Query can name a column while preparing data that no report uses.
  `named_in_power_query` records those steps for cleanup. A merge query can
  also read a source table, and a partition can depend on a shared expression.
  Those dependencies count. Incremental refresh can keep a change-detection
  measure or parameters such as `RangeStart` and `RangeEnd` in use when an
  active partition evaluates the policy. Its scalar settings do not reference
  model objects.

An additional comparison on an unpublished production model matched 99.3%
of the externally flagged objects with the same chain of unused consumers.
Reviewing the differences identified auto date/time clusters, relationships
between unused tables, fields used on hidden pages, and report-level measures
that the external tool judged using view telemetry. The public fixtures above
are the comparisons you can reproduce from this repository.
