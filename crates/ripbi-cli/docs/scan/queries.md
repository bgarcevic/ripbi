# Logged queries (workspace monitoring)

If a workbook or an XMLA client uses a model, its queries can explain why a
field that appears unused in reports still matters. Export completed queries
from the period you want to check. A week of logs can miss a monthly report.

With [workspace monitoring](https://learn.microsoft.com/fabric/fundamentals/workspace-monitoring-overview)
enabled, run this query against the workspace monitoring Eventhouse. Replace
the sample model name and choose a time window that covers your consumers.

```kql
SemanticModelLogs
| where OperationName == "QueryEnd" and ItemName == "AdventureWorks Sales"
| where Timestamp > ago(30d)
| project Timestamp, OperationName, OperationDetailName, ItemId, ItemName,
          ApplicationName, ApplicationContext, ExecutingUser, EventText
```

```console
ripbi scan --queries-from exports/semantic-model-logs.csv
```

### What a query contributes

When a query names a model object, the scan keeps that object and the objects
it uses. Logged DAX resolves field references the same way model DAX does.
Names defined only inside the query (for example with `VAR` or `DEFINE MEASURE`)
are local to that query. For MDX, ripbi reads measure names such as
`[Measures].[Sales]` and attribute or hierarchy names such as `[Date].[Year]`.
A reference to a whole table, as in `EVALUATE 'Sales'`, keeps all its columns.
The table expression itself provides no evidence of use for its measures.

### Export format and coverage

ripbi accepts CSV from KQL, a JSON array of records, Kusto REST v1/v2
responses and Log Analytics query API responses. You can also gzip one
of those files or place it alone in a zip archive. ripbi detects the format
from the contents. CSV may include a UTF-8 BOM and quoted multiline fields.

`EventText` is the only required column. If `OperationName` is present,
ripbi ignores events other than `QueryEnd`. Log Analytics column names
such as `TimeGenerated` and `ArtifactName` also work. An unreadable file or
missing `EventText` column produces exit code `2`. A completed query with
empty text produces a skip notice.

Check the export for truncation. Kusto's default limits are 500,000 rows
or 64 MB. A query can succeed with partial results. Filtering by model,
event type, and date reduces the size. Where appropriate you can lift the
default result limits with `set notruncation;` before the query.

### Match the log to your model

By default ripbi uses the name of the semantic model folder or model file.
Use `--queries-item NAME` if Fabric uses a different name, or pass its
`ItemId` GUID for a match that survives renaming. You can save the same
setting as `queries_item` in [`ripbi.toml`](../config.md).

ripbi uses rows for the selected model and keeps rows without a model name.
It ignores identified rows for other models. If an explicitly selected
model has no matching rows, or a multi-model log identifies only other
models, none of those identified queries count. If a single-model log uses
a different name and you did not specify `--queries-item`, ripbi uses it
and reports the mismatch. A mismatch produces a `stale_state` skip notice.
With `--strict`, it fails the run.

Read the scan notes for the accepted query count, the date range, and rows
from other models. JSON reports the number of directly queried objects in
`summary.queried`. [`ripbi deps --impact`](../deps.md) can show the evidence
for one object under **Queried**. Its output includes distinct-user counts
without identifying the users.

## Pulling the log in CI

The Eventhouse's REST endpoint returns a Kusto v1 response, which `--queries-from`
reads as is. A service principal with read access to the workspace's monitoring KQL
database (the tenant must allow service principals to use Fabric APIs) is enough;
the query URI and database name are on the KQL database's page in Fabric. Pin the
model by its item id rather than its name — the GUID after `/semanticmodels/` (or
`/datasets/`) in the model's Fabric URL — and gate with `--strict`, so a log that
stops matching fails the build instead of quietly counting nothing:

```toml
# ripbi.toml
queries_from = "query-log.json"
queries_item = "00000000-0000-0000-0000-000000000000"  # the model's ItemId
```

```bash
az login --service-principal -u "$CLIENT_ID" -p "$CLIENT_SECRET" --tenant "$TENANT_ID"
TOKEN=$(az account get-access-token --resource "$KUSTO_URI" --query accessToken -o tsv)
KQL="SemanticModelLogs
  | where Timestamp > ago(30d) and OperationName == 'QueryEnd' and ItemId == '$MODEL_ID'
  | project Timestamp, OperationName, OperationDetailName, ItemId, ItemName,
            ApplicationName, ApplicationContext, ExecutingUser, EventText"
jq -n --arg db "$KUSTO_DB" --arg csl "$KQL" '{db: $db, csl: $csl}' |
  curl -sSf -X POST "$KUSTO_URI/v1/rest/query" \
    -H "Authorization: Bearer $TOKEN" -H "Content-Type: application/json" \
    -d @- -o query-log.json
ripbi scan --strict   # queries_from and queries_item come from ripbi.toml
```

With Log Analytics instead, `az monitor log-analytics query --workspace <guid>
--analytics-query "PowerBIDatasetsWorkspace | where OperationName == 'QueryEnd' …"`
(project `ArtifactId` beside `ArtifactName` to match by id)
writes row objects ripbi reads the same way. Drop `ExecutingUser` from the projection
to keep user names out of the file entirely, at the cost of the distinct-user count.

## Snapshot builders

A normal model scan can discover a snapshot producer in an enclosing Fabric,
Rayfin, Node or Python project. For a separate builder project, pass its root with
`--report`. The app reader parses JavaScript, TypeScript and Python source offline and follows the dataset
in a Power BI `executeQueries` URL and the DAX in its POST body through local
helpers. It recognizes Node Fetch POSTs and Python urllib, requests and HTTPX calls. This evidence
appears as report query bindings in `deps --impact`.

```bash
ripbi scan --model ./fabric/Sales.SemanticModel
ripbi scan --model ./models/Sales.SemanticModel --report ./snapshot-project
```

A query can come from an inline string, a local DAX file, or a query manifest.
For generated query text, the reader can recover keys from a shipped JSON
snapshot when it traces the submitted text to the keys of that output mapping.
Recovery describes the shipped snapshot and depends on that file being current.
For builders with deployment config and environment overrides, the scan uses
checked-in configuration defaults. It does not inspect the deployment environment.
Dynamic datasets, missing query files and unresolved query text can leave
coverage notices. Workspace monitoring remains a separate source of runtime
usage evidence.
