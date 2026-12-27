# ripbi-service — CONTEXT

When a tenant fetch finds a report but cannot download its definition, trace
three steps here: sign-in (`auth.rs`), the downstream and access checks
(`downstream.rs`), and the definition request (`service.rs`). The desktop
and CLI use `ripbi-app::fetch` to coordinate these operations.
See the [fetch guide](../ripbi-cli/docs/fetch.md) for what the user sees.

The opt-in inventory uses `Service::items`, `group_reports`, `data_sources`,
`dashboards` and `dashboard_tiles`. Notebook and function exports share the
definition queue. The workspace and item ID together identify a candidate.
Reconciliation, temporary parsing and retained evidence live in
`ripbi-app/src/fetch/consumers/`. Test fixtures use the scripted tenant in
`ripbi-cli/tests/fetch/expanded.rs`.

Workspace reviews wrap their work in `Service::batch`. Only successful GET
metadata and definitions are reused, keyed by audience and URL or by item
type, workspace, ID and format. The in-memory cache is bounded and scoped
to one review. Never cache long-running operation polls or failed responses.

## Rules

- This crate owns communication with the tenant. It returns typed
  `Result<T, ripbi_service::Error>` values. The front end prints messages
  and sets the process exit code. The crate forbids unsafe code.
- Keep credentials in `auth::Secret`. Its debug representation is redacted.
  `http::Request` also redacts the authorization header and body. Errors may
  include the endpoint, HTTP status, and API error code. Omit response bodies
  and tokens from them.
- Use `Service::trusted` before sending a bearer token, including when polling
  a `getDefinition` location. It permits the configured endpoints' hosts and
  HTTPS hosts under `*.fabric.microsoft.com`, `*.powerbi.com`, and
  `*.analysis.windows.net`. The transport disables automatic redirects.
- Keep parsing tolerant of changing responses. Missing fields take defaults,
  unknown fields are ignored, and item types stay strings. Use
  `Item::is_report` and `Item::is_semantic_model` to interpret them.
- Inject `http::Transport` and `http::Clock` in tests. A scripted transport
  supplies responses and a fake clock advances polling and backoff. Production
  uses `ureq` and receives HTTP errors as status codes.

## Layout

| Module | Role |
|---|---|
| `api.rs` | Response shapes: `Workspace`, `Item`, `Relation(s)`, `PbiReport`, `App`, `Definition`/`Part` (`Part::decode` → bytes), operation state, error bodies (`errorCode` / `error.code`), `is_guid` |
| `auth.rs` | `Audience` (Fabric vs Power BI token audiences), `TokenSource` with `AzureCli` (`az account get-access-token`; `az.cmd` on Windows), `StaticTokens` (env), `ServicePrincipal` (client credentials via the transport); `tenant_of` reads the JWT `tid` claim for provenance only |
| `desktop_auth` | Desktop browser sign-in with the Power BI Desktop public client ID, a loopback redirect, and PKCE. The session holds delegated tokens in memory and supplies them to the same Fabric and Power BI calls used by the CLI. Enabled by the desktop package. |
| `http.rs` | `Transport`/`UreqTransport`, `Request`/`Response`, `Clock`/`SystemClock`, URL helpers (`host_of`, `endpoint_of`, `form_encode`) |
| `service.rs` | `Service`: cached tokens per audience, trusted-host check, `429`/`503` retry honouring `Retry-After`, `continuationUri` paging, the list calls, `relations` (`?beta=true`, pages merged), `start_definition` / `poll_definition` (202 + `Location`, `/result` on success), and `fetch_definitions` — fire every export (up to `max_in_flight`), then poll all together so the per-operation waits overlap |
| `downstream.rs` | `discover`: downstream relations → workspace reports bound **directly** to the model, org-app copies split off (absent from the workspace's report listing, else matched through the org-app listings), everything else as `other_items`; `Access` forecast from two workspace lists (any role / `Admin,Member,Contributor`). `verify` diffs against every workspace's Power BI report listing (`datasetId`). `model_of_report` resolves a report link upstream |
| `link.rs` | Portal links (`/groups/<ws>/datasets|semanticmodels|reports/<id>`) |
| `fake.rs` | Test doubles (scripted transport, fake clock, fixed tokens, `definition_json`); compiled for this crate's tests and behind the `fake` feature for the CLI's |
| `tests.rs` | End-to-end tests over de-identified fixtures of real tenant responses |

## What the tenant taught us

These observations come from the responses used in the test fixtures.

| If you see… | Check… |
|---|---|
| A downstream item the caller cannot open | Discovery includes the root item and reports across workspaces. Access is checked separately. The relations request needs `?beta=true`. |
| Two reports with the same name and workspace ID | Publishing an app can return the workspace report and its app copy. Fetch the workspace report. The app copy returned 404 in the recorded responses. |
| A 404 from `getDefinition` | Viewers, users without access, and app copies all returned 404. Use workspace roles and report origin to interpret the response. |
| A 202 with a regional `Location` and `Retry-After` | Poll the trusted location and retrieve `{Location}/result` on success. Recorded exports returned a 20-second interval. The first poll runs after one second and backs off up to the interval. Definition parts use `InlineBase64`. |
| A service principal that can read definitions but cannot export a PBIX | The Power BI `Export` API refused the service principal even with Contributor access. The fetch pipeline uses item definitions. |
