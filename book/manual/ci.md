# CI in five minutes

A pull request can introduce an unused measure simply by removing the last
visual that used it. The default CI check compares the pull request with its
target branch. If the branch already had 20 unused measures and the pull
request adds one, the check flags the new one. You can adopt this check
before cleaning up the existing 20.

Choose [GitHub Actions](#github-actions), [Azure Pipelines](#azure-pipelines)
or [another CI system](#other-ci-systems). You can also [try the comparison
locally](scan/compare.md) before changing your pipeline.

**Decide what should fail the build.** By default, the scan flags new unused
objects on a pull request. Broken references appear as advice. Add
`--broken` to check only breakage, or `--broken --type measure,column` to
include unused measures and columns. Add `--strict` to fail on skip notices.
[Lint checks](lint.md#automation) run separately.

## GitHub Actions

Save this workflow as `.github/workflows/ripbi.yml`.

```yaml
name: ripbi
on: pull_request

permissions:
  contents: read
  security-events: write # inline annotations through code scanning

jobs:
  scan:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v7
      - uses: bgarcevic/ripbi-action@v1
```

Open the workflow run's **Summary** to see counts and findings. If code
scanning is enabled, GitHub can also annotate the changed files. By default
the scan can still report findings when GitHub cannot accept the SARIF upload.

If your repository contains several projects, add a `path` input to the
action step. To post the summary as a pull request comment, set
`comment: true` and grant `pull-requests: write`. Later runs update the same
comment. See the [action inputs](https://github.com/bgarcevic/ripbi/tree/main/ci/github-action#inputs).

For example, to check a single project for new broken references and fail
on skip notices, replace the action step with this one.

```yaml
- uses: bgarcevic/ripbi-action@v1
  with:
    path: "Sales.pbip"
    args: "--broken --strict"
```

## Azure Pipelines

The [RipbiScan@1 preview](https://github.com/bgarcevic/ripbi/tree/main/ci/azure-pipelines)
packages a Node.js task for organizations that install the VSIX. It can
compare a pull request, log issues and publish SARIF without Bash or a
GitHub service connection to the template repository.

```yaml
steps:
  - checkout: self
  - task: RipbiScan@1
    name: ripbi
    inputs:
      path: Sales.pbip
```

### Use the YAML template without an extension

Save this as `azure-pipelines.yml`. It uses the template from this repository.

```yaml
trigger: [main]
pr: [main]

resources:
  repositories:
    - repository: ripbi
      type: github
      name: bgarcevic/ripbi
      ref: refs/tags/v0.8.0
      endpoint: github # a GitHub service connection in the project

pool:
  vmImage: ubuntu-latest

steps:
  - checkout: self
  - template: templates/ripbi-scan.yml@ripbi
```

Set `endpoint` to the name of your project's
[GitHub service connection](https://learn.microsoft.com/azure/devops/pipelines/library/service-endpoints#github-service-connection).
You can also copy the [template](https://github.com/bgarcevic/ripbi/blob/main/templates/ripbi-scan.yml)
into your repository and use `- template: ripbi-scan.yml`. If you reference the
template on GitHub, pin `ref` to a release tag so the pipeline uses a known
version.

For Azure Repos Git, add this pipeline as a
[build validation policy](https://learn.microsoft.com/azure/devops/repos/git/branch-policies#build-validation)
on the target branch. That policy starts the check on pull requests.

Open the build summary to see file and line annotations for new findings. The
**Extensions** tab shows counts and a findings table. The `CodeAnalysisLogs`
artifact contains the SARIF log. Installing the
[SARIF SAST Scans Tab](https://marketplace.visualstudio.com/items?itemName=sariftools.scans)
extension lets you view it in the build.

### Post the summary on an Azure Repos pull request

Use a template revision that includes the `comment` parameter. The older
`v0.8.0` example above predates this option. If you copied the current
template into your repository, enable comments on the template step.

```yaml
- template: ripbi-scan.yml
  parameters:
    path: Sales.pbip
    comment: true
```

In **Project settings → Repositories**, select the target repository and
open **Security**. Give the pipeline's build service identity
[Contribute to pull requests](https://learn.microsoft.com/azure/devops/organizations/security/permissions#git-repository-object-level)
on that repository. The step uses the job's `System.AccessToken`.

The comment contains the same Markdown as the build summary, including
measure impact when the scan reports it. The template creates a closed
thread so reviewers can read the results without having to resolve it.
Later runs update the original comment and preserve replies. Each pipeline,
scan name and project path gets its own comment on the PR.

The step skips fork PRs, branch builds and repositories hosted outside
Azure Repos Git. If Azure DevOps rejects a comment, the pipeline logs a
warning and keeps the scan verdict. The build summary remains available.

### Template parameters

All template parameters are optional.

| Parameter | Default | Meaning |
|---|---|---|
| `path` | discovery | Path to a `.pbip`, `.pbix`, project folder, `.SemanticModel`, or `.Report` |
| `compare` | `auto` | `auto` (the target branch on a pull request build, else `none`), `none`, or any git ref, e.g. the last release tag |
| `failOn` | `auto` | `new` fails on new findings, `any` on all findings, and `never` reports only. `auto` chooses `new` with a comparison and `any` otherwise. |
| `version` | `latest` | The ripbi release to install, e.g. `0.8.0` |
| `logIssues` | `true` | Each finding as a warning or error on the run's summary |
| `publishSarif` | `true` | The SARIF log as the `CodeAnalysisLogs` build artifact |
| `comment` | `false` | Post or update the scan summary on an Azure Repos pull request |
| `args` | | Extra `rib scan` flags, e.g. `--type measure --strict` |
| `binary` | | A folder holding a ripbi binary to use instead of downloading a release |
| `workingDirectory` | `$(System.DefaultWorkingDirectory)` | Repository root used for relative finding paths |
| `name` | `ripbi` | Scan step name and output-variable prefix. Use a distinct name for each scan in one job. |

The scan step sets `$(ripbi.newFindings)`, `$(ripbi.fixedFindings)`,
`$(ripbi.sarifFile)`, and `$(ripbi.markdownFile)` for later steps.

The template runs Bash and uses curl, git, and jq. Microsoft-hosted Linux,
macOS, and Windows images include these tools. On Windows the template uses
Git Bash. Azure Repos uses the job's access token to fetch the target branch.
For a private repository on another host, set `persistCredentials: true` on
the checkout step.

<a id="anything-else"></a>

## Other CI systems

Other CI systems can run the same comparison directly. Starting in your
checkout, fetch the target branch and give ripbi the path to its separate
working tree.

```sh
git fetch --depth=1 origin main
git worktree add --detach ../base FETCH_HEAD
ripbi scan --compare-root ../base \
  --sarif-file ripbi.sarif --json-file ripbi.json --markdown-file ripbi.md
```

Use the exit code to decide whether to fail the job. Exit 1 means a new
finding matched the selected checks. Exit 2 means the check couldn't
complete. The `summary.findings` count in `ripbi.json` can include advisory
findings. Use `ripbi.md` for the job summary and `ripbi.sarif` for annotations. See
[Several outputs from one scan](scan/ci-formats.md#several-outputs-from-one-scan).

## When the check fails

- **An object appears unused.** Check the reports the scan included and any
  external consumers. If the object is no longer needed, remove it and rerun
  the check.
- **An external consumer uses the object.** Include that consumer's report or
  workbook when possible. For an intentionally retained object, record the
  reason with a [`ripbi_keep` annotation](scan/keep.md).
- **Your team wants to exclude a group of findings.** Add a matching
  `[scan].ignore` pattern to [`ripbi.toml`](config.md).
- **The scan could not run.** Read the first error in the scan step. For
  example, if it lists several projects, set the `path` to the project you
  want the job to check.
