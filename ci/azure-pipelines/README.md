# ripbi for Azure Pipelines

Find unused Power BI objects and broken references in pull requests.
The Node.js task compares the checked-out project with the target branch
and shows individual findings and a Markdown build summary. The existing
[YAML template](https://github.com/bgarcevic/ripbi/blob/main/templates/ripbi-scan.yml)
also works without installing an extension.

```yaml
steps:
  - checkout: self
  - task: RipbiScan@1
    name: ripbi
    inputs:
      path: Sales.pbip
      args: --type measure --strict
```

## Run a scan

This is a Marketplace preview package. Until an organization administrator
installs it from a publisher you trust, use the steps template above.
Run with a single Git checkout on an
[agent with Node 24](https://learn.microsoft.com/en-us/azure/devops/extend/develop/add-build-task?view=azure-devops)
(4.265.1 or later). The task supports Windows x64, Linux x64 and arm64,
and Apple silicon macOS. It needs Git for comparisons and access to GitHub
Releases on cache misses. No Bash step or GitHub service connection is needed
for the task. For reproducible builds, pin `version` to a release. The task
checks the archive against the published SHA-256 list and caches the CLI by
version and platform on the agent.

| Input | Default | Behavior |
| --- | --- | --- |
| `path` | empty | Project or model relative to the checkout. Leave empty to discover it. |
| `compare` | `auto` | Compare with the PR target on pull requests, otherwise skip comparison. Also accepts `base`, `none`, or one remote branch, tag or commit. |
| `failOn` | `auto` | Gate on `new` findings with a base, `any` findings otherwise. `never` reports findings without failing. A scan error always fails. |
| `version` | `latest` | Stable CLI release, for example `0.18.2`. |
| `logIssues` | `true` | Annotate findings in Azure Pipelines. |
| `publishSarif` | `true` | Publish SARIF to `CodeAnalysisLogs` before evaluating the gate. |
| `args` | empty | Whitespace-separated scan flags and values. Shell quoting and redirection are unsupported. The task manages comparison and output files. |

Shallow clones work. A comparison fetches the base from `origin` into a
temporary detached worktree. Give the build service read access to that
repository. For Azure Repos the task can use the job token for a matching
HTTPS remote. For other private Git providers, use checkout credentials
appropriate to your pipeline. Use `compare: none` for an offline checkout
with the selected CLI version already cached.

## Read the result

Name the step to access `$(ripbi.verdict)` (`pass`, `fail` or `error`)
and `$(ripbi.newFindings)`, `$(ripbi.existingFindings)` and
`$(ripbi.fixedFindings)`. With no comparison all findings count as new.
The task attaches a Markdown summary. The output variables `markdownFile`,
`jsonFile` and `sarifFile` are agent-local paths. To keep the JSON even
when a gate fails, add this step to the same job.

```yaml
  - publish: $(ripbi.jsonFile)
    artifact: ripbi-json
    condition: and(succeededOrFailed(), ne(variables['ripbi.jsonFile'], ''))
```

## Build and release

From `ci/azure-pipelines` run `npm ci --ignore-scripts`, `npm test` and
`npm run package` with Node 24. Build `cargo build --locked -p ripbi`
from the repository root first to run `npm run test:e2e`. To exercise
the archive, extract `dist/ripbi-azure.vsix` as a ZIP and set
`RIPBI_TASK_ENTRY` to the absolute path of the extracted `RipbiScan/index.js`.
The Action workflow also exercises that package against the template's
three shallow-checkout scenarios on all agent OS families.

Tag builds package the VSIX with the release workflow run number as the
task and extension patch. Before enabling publication, a maintainer must
[register or verify a publisher](https://learn.microsoft.com/en-us/azure/devops/extend/publish/overview?view=azure-devops)
and confirm its ID in `vss-extension.json` (proposed ID `bgarcevic`).
Test the extension privately in a QA organization before public release.
Configure review protection on the `azure-devops-marketplace` environment
and store a Marketplace publish token as `RIPBI_AZURE_MARKETPLACE_PAT`
there. Only set the repository variable `RIPBI_PUBLISH_AZURE_TASK` to
`true` when the public preview is ready. Packaging and PR checks use no
publisher credentials.
