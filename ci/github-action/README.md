# ripbi scan action

Check whether a pull request leaves Power BI measures, columns, or tables
unused by the reports in your repository. By default, the action compares the
pull request with its base branch. Existing findings can stay on the cleanup
list while reviewers focus on what this change introduces.

Save this workflow as `.github/workflows/ripbi.yml`. If your repository has
several Power BI projects, add `with: { path: "Sales.pbip" }` to the action
step, using your own project path.

```yaml
name: ripbi
on: pull_request

permissions:
  contents: read
  security-events: write # upload findings to code scanning

jobs:
  scan:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v7
      - uses: bgarcevic/ripbi-action@v1
```

Open the run's **Summary** to see the counts and findings. When code scanning
is available, GitHub can also annotate changes in the pull request. To post
the summary as a comment, set `comment: true` on the action and add
`pull-requests: write` to the workflow permissions. Later runs update the same
comment.

The action installs a checksum-verified [ripbi](https://github.com/bgarcevic/ripbi)
release and scans local files, including PBIP, PBIR, TMDL, `model.bim`, PBIX,
PBIT, and ABF inputs. To compare a pull request, it fetches the base branch
and scans it in a separate checkout with `--compare-root`. The default shallow
checkout works. The job reports the results before applying the `fail-on` rule.

## Inputs

| Input | Default | When to use it |
|---|---|---|
| `path` | Discover a project in the repository root | Choose a `.pbip`, `.pbix`, project folder, `.SemanticModel`, or `.Report`. |
| `compare` | `base` on a pull request, otherwise `none` | Compare with the PR base, a branch, or a release tag. Use `none` for a standalone scan. |
| `fail-on` | `new` with a comparison, otherwise `any` | Use `new` for findings the change adds, `any` to include existing findings, or `never` to report without failing on findings. |
| `version` | `latest` | Pin the ripbi CLI version installed by the action, for example `0.8.0`. |
| `upload-sarif` | `auto` | `auto` attempts to upload to code scanning and continues if the upload fails. Use `true` to require the upload or `false` to skip it. |
| `comment` | `false` | Set to `true` for one updatable PR comment. The action skips the comment with a warning on forks with a read-only token. |
| `args` | Empty | Pass extra scan flags, for example `--type measure --strict`. Arguments split on whitespace. |
| `binary` | Empty | Supply the folder containing a ripbi binary to use for this scan. |
| `github-token` | `github.token` | Supply a token for the release lookup and PR comment. |

A scan error still fails the step with `fail-on: never`. Examples include a
missing model file and a parser notice when you set `--strict`.

## Outputs

Give the action step an `id`, such as `scan`, to use its outputs in later
steps. For example, `${{ steps.scan.outputs.new-findings }}` gives the count.

| Output | Meaning |
|---|---|
| `new-findings` | Findings reported in this run. With a comparison, this counts new findings. |
| `fixed-findings` | Findings present in the comparison checkout that have since been resolved. A standalone scan returns `0`. |
| `sarif-file` | Path to the SARIF log for this run. |

## Keeping an object on purpose

If a measure appears unused but an external Excel PivotTable needs it, record
that reason in the model. The annotation keeps the measure and its dependencies.

```tmdl
measure 'Budget Variance' = [Budget] - [Actual]
    annotation ripbi_keep = Used by the Finance Excel pivot (FIN-231)
```

To hide findings that match an object-name pattern, use `[scan].ignore` in
`ripbi.toml`. See [Keeping objects on purpose](https://bgarcevic.github.io/ripbi/scan/keep.html).

## Versions

`@v1` follows compatible action releases. Pin an exact tag such as `@v1.0.0`
to keep the workflow on that action version. Use the separate `version` input
to pin the CLI that the action runs.

## Several models

Run one action step per model with a different `path` for each step. Each
model gets its own code scanning category and PR comment when comments are
enabled.

Development and [issue tracking](https://github.com/bgarcevic/ripbi/issues)
live in the ripbi repository. The action is mirrored to `bgarcevic/ripbi-action`
on each ripbi release.
