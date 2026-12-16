# Comparing against another checkout

Suppose your team has 50 unused measures. You remove a chart that was the
last place a report used **Sales Target**. A regular scan now lists 51
measures. With `--compare-root`, you see just **Sales Target**.

## Try it locally

From the repository root, create a second working directory for the base
branch. Use a fresh path for `../base`. Replace `Sales.pbip` with the
relative path to your project in both checkouts.

```sh
git worktree add --detach ../base origin/main
ripbi scan Sales.pbip --compare-root ../base --compare-label main
```

If you already have a copy of the base project, use its directory directly.
The comparison works with any two folders, including two releases of a
PBIX stored at the same relative path. The label changes how the base
appears in output. JSON keeps the directory in `compare.root`.

![The comparison flags Sales Target and counts 56 existing findings.](../../../../docs/media/compare-root.svg)

## Read the comparison

| Result | What happened | Does it fail the check? |
|---|---|---|
| New | The current scan found something the base scan didn't. | Yes, if it matches the [checks you selected](overview.md#exit-codes). |
| Existing | Both scans found it. Look for “already in main” under the summary. | No. |
| Fixed | The base scan found it and the current scan no longer does. | No. |
| Unverified | The object existed on the base, but there were no connected reports to check its usage. | No. Review [baseline coverage](#baseline-coverage). |

An existing finding becomes part of the baseline once your change merges.
For a measure that must stay, such as one an external workbook uses, add a
[`ripbi_keep` annotation](keep.md). When a comparison finds new unused
objects, ripbi prints a reminder on stderr unless you use `--json`, `-q`, or
`--ignore-keep`. With `--ignore-keep`, both checkouts ignore annotations.

## How the two scans match

**Paths.** ripbi runs the same command in both folders. A relative path such
as `Sales.pbip` selects `Sales.pbip` here and `../base/Sales.pbip` there.
This also applies to `--model` and `--report`. Absolute paths select the
same files twice. Use them only for inputs you intend to share, such as an
external reports folder. Each checkout uses its own discovery and `ripbi.toml`.

**Names.** ripbi matches findings by kind and display ID, ignoring case and
file paths. A rename can therefore look like one new and one fixed finding.
Broken bindings also match on reason and location, broken report expressions
on report name, and auto date/time tables on their verdict. A dead table's
finding stays with its auto date/time row.

**Filters.** Both scans compare what they detected before applying ignores
and type filters. Removing an ignore doesn't turn an existing issue into a
new one. Adding an ignore doesn't count as a fix. The current checkout's
filters control which new findings you see.

**Duplicates.** A group matches by its members. Adding a measure makes a new
group. These groups are advisory. They don't count toward the existing or
fixed totals.

## Which visuals should I test?

Changing the formula for **Profit %** can change what a chart shows even
when the scan finds no new problems. Add the Markdown or JSON output to
your comparison to see which visuals use an edited or deleted measure.

```sh
ripbi scan Sales.pbip --compare-root ../base --markdown-file review.md --json-file scan.json
```

In AdventureWorks, changing `DIVIDE([Profit], [Sales])` to
`DIVIDE([Profit], [Sales], 0)` affects three visuals on **Overview**.
The six bindings include a chart that uses the measure for its Y axis,
sort order and conditional formatting. Check what happens when sales are
zero in each of those places.

The **Measure impact** section in the CI summary and
[`compare.impact` in JSON](json.md) use the same rules.

- ripbi matches semantic model measures by home table and name, ignoring
  case. Renaming a measure or moving it to another table counts as deleting
  the old identity. Newly added measures have no earlier formula to compare.
  Duplicate measure names or unreadable bodies make a match ambiguous.
  If a measure becomes ambiguous or readable again, ripbi reports a
  coverage gap and skips that match. It also skips paths through report-local
  measures whose names occur in multiple reports.
- ripbi compares the parsed DAX body as text after trimming outer whitespace
  and normalizing CRLF. Internal formatting and comment edits can count.
  Format strings, metadata and report-local formulas do not trigger a comparison.
- For an edit, ripbi follows the current dependencies. For a deletion it
  follows the base dependencies, so a listed visual may also have been
  removed. A path such as `[Profit] → [Profit %]` means the visual binds
  **Profit %**, which reads **Profit**. Each path shows one shortest route.
- Each report path, page ID and visual ID counts once. Two measures can
  reach the same binding. Both paths appear, and the binding counts once.
  Only visual bindings in the scanned canvas reports qualify. Check coverage
  warnings before treating an empty visual list as evidence of no impact.

Impact is informational. It leaves finding counts, SARIF and the exit code
unchanged. An unchanged checkout has no impact section. The GitHub Action
and Azure Pipelines template already request both outputs.

## Baseline coverage

Look at `compare.baseline` in [JSON](json.md) if the counts surprise you.

| Value | What ripbi could check |
|---|---|
| `scanned` | The base had a model and connected reports. Both scans ran. |
| `skipped` | The base had a model but no connected reports, or only stubs. ripbi can tell whether an object existed there. |
| `unavailable` | The base scan couldn't run, for example because the project is new. All current findings count as new. |

A missing or invalid `--compare-root` directory is a command error (exit 2).
If the directory exists but the baseline was skipped or unavailable, read
the note on stderr. SARIF records a run-level notification. The baseline
status alone doesn't trigger `--strict`.

When you connect the first report to an existing model, the baseline is
usually `skipped`, even without `--allow-no-reports`. Newly added unused
objects still count as new. Existing objects that appear unused are
unverified, including auto date/time tables with an unused verdict. They
don't count as fixed either. Broken references and duplicate groups can
still be compared.

## Results in scripts

| Output | Fixed findings | Unverified usage |
|---|---|---|
| Terminal | “Fixed since” section, or a count with `--summary` | Count below the summary |
| `--plain` | `fixed:<type>\t<id>` | `unverified:<type>\t<id>` |
| `--json` | `compare.fixed` | `compare.unverified` |

If `compare.fixed_uncertain` is true, check the current scan's
`unknown_object` notices. An object might have disappeared because ripbi
couldn't read it. Markdown highlights a skipped baseline at the top.
SARIF omits unverified objects from `results` and records the warning in
`invocations[0].toolExecutionNotifications`.

## In CI

The [GitHub Action and Azure Pipelines template](https://bgarcevic.github.io/ripbi/ci.html)
prepare the base checkout and report new findings on pull requests.
For another CI system, fetch the target branch into a fresh working directory.

```sh
git fetch --depth=1 origin main
git worktree add --detach ../base FETCH_HEAD
ripbi scan Sales.pbip --compare-root ../base
```
