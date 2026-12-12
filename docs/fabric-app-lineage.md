# Fabric app lineage and unused detection

Review of ripbi `aa1b1ad` and [BeSmarterWithData/ImpactIQ at 56b7f8b](https://github.com/BeSmarterWithData/ImpactIQ/tree/56b7f8be6351de7cd4d40db093f58d2c0d2ba90b).
The original review inspected upstream source and Power Query expressions in the template. Its local probes ran only ripbi.

## Implementation update

The comparison and experiments below describe the original baseline. The
implementation integrates ripbi commit `1460066` from
`codex/rayfin-snapshot-lineage` and adds confidence tracking, whole-table
protection, static expression reconstruction for Fabric-only projects and
deployed app ingestion. Follow-up support covers source maps, module factories,
field catalogs, query attribution from local metadata and Fabric Data Agents.
[Issue #255](https://github.com/bgarcevic/ripbi/issues/255) tracks the
differential benchmark. See [current input support](../crates/ripbi-core/docs/formats.md#fabric-apps)
and [regression cases](../crates/ripbi-core/tests/fabric_app_fixtures.rs).
Live validation used an adapted [public Rayfin Data App](https://github.com/microsoft/rayfin/tree/0979439a7a0806abd0ee48c2619b37f297ae1324/samples/data-app)
with the Revenue Opportunities sample. Fabric exposed a generated connector
function in downstream lineage. The fetched JavaScript matched the production
build byte for byte. The static scan protected all five expected dependencies.
The test did not execute a browser session or measure runtime query activity.

## What counts as used?

ImpactIQ extracts visual and filter references from [PBIR](https://github.com/BeSmarterWithData/ImpactIQ/blob/56b7f8be6351de7cd4d40db093f58d2c0d2ba90b/Config/Report%20Detail%20Extract%20Script-PBIR.csx#L154-L183) and legacy reports. Its [model extractor](https://github.com/BeSmarterWithData/ImpactIQ/blob/56b7f8be6351de7cd4d40db093f58d2c0d2ba90b/Config/Measure%20Dependency%20Extract%20Script.csx#L44-L85) asks Tabular Editor for formula dependencies. In the [governance template](https://github.com/BeSmarterWithData/ImpactIQ/blob/56b7f8be6351de7cd4d40db093f58d2c0d2ba90b/Power%20BI%20Governance%20Model.pbit), inspect DataModelSchema → model.expressions → UsedinFabricApps and UsedObjects. The former drops Unknown objects and keys usage by model ID, type, table and object. The latter combines reports, app references, relationships, measures, calculated columns, RLS and calculation groups. Model Object Hierarchy derives the used flag from that join.

Keep [ripbi's reachability rules](../crates/ripbi-core/docs/graph.md). If an orphan measure A reads B and B reads column C, the upstream usage rollup can count B and C as used. With no other roots, ripbi can identify all three as an unused chain. An app query for A should add a single root and let the existing graph explain B and C. Preserve the distinction between *referenced by another object* and *reachable from a consumer*.

## What the app extractor adds

- **Deployment scope.** The [backup reader](https://github.com/BeSmarterWithData/ImpactIQ/blob/56b7f8be6351de7cd4d40db093f58d2c0d2ba90b/Final%20PS%20Script.txt#L2419-L2743) handles AppBackend items, frontend archives and functions, reads semantic model connectors from rayfin.yml, and tracks alias, workspace and item IDs. It can look up models outside the selected workspace. Frontend and backend routes can disagree. The scan requests up to 64 assets per side, so successful extraction alone cannot establish completeness.
- **Static reconstruction.** The [script reader](https://github.com/BeSmarterWithData/ImpactIQ/blob/56b7f8be6351de7cd4d40db093f58d2c0d2ba90b/Config/Fabric%20App%20Extract%20Script.csx#L195-L230) expands selected constants, templates and helper results. It [links imported bindings](https://github.com/BeSmarterWithData/ImpactIQ/blob/56b7f8be6351de7cd4d40db093f58d2c0d2ba90b/Config/Fabric%20App%20Extract%20Script.csx#L3920-L4017) and avoids ambiguous local names. Runtime expressions can remain unresolved.
- **Model selection.** The [resolver](https://github.com/BeSmarterWithData/ImpactIQ/blob/56b7f8be6351de7cd4d40db093f58d2c0d2ba90b/Final%20PS%20Script.txt#L3758-L4384) checks references against configured models. Without a route, a full query can match several models, with weaker partial matches for branches. Fragments have stricter matching rules. It records incomplete references and direct matches separately. A configured connection alone proves no field usage. The [whole-table heuristic](https://github.com/BeSmarterWithData/ImpactIQ/blob/56b7f8be6351de7cd4d40db093f58d2c0d2ba90b/README.md#L241-L250) looks for result keys in scripts. Protecting the entire returned schema would be a more conservative ripbi policy.

## Five local probes

Build with `cargo build --bin ripbi`. In a temporary app directory, copy only [fabric.yaml](../crates/ripbi-core/tests/fixtures/fabric-app/app/fabric.yaml) and write one row at a time to main.ts. Run from the repository root with APP pointing to that directory.

```sh
target/debug/ripbi scan --model crates/ripbi-core/tests/fixtures/fabric-app/Ledger.SemanticModel --report "$APP"
```

| main.ts | Observed in ripbi | Desired evidence |
|---|---|---|
| `const q = 'EVALUATE ROW("x", [Revenue])';` | Revenue and Ledger[Value] stay live | Direct DAX reference and transitive dependency |
| `const q = 'EVALUATE ROW("x", [Rev' + 'enue])';` | Both appear unused | Same result as the first row |
| `const label = 'Revenue';` | Same live set as the first row | Name match only, distinguish from DAX |
| `const q = "EVALUATE 'Ledger'";` | All four Ledger columns appear unused | Protect returned columns as schema dependencies |
| `const q = "EVALUATE ROW(\"x\", COUNTROWS('Ledger'))";` | All four Ledger columns appear unused | Keep table only from this reference |

These probes test static references. Declaring a query does not prove execution.

## Original recommendations

1. **Protect returned schemas and recover constant queries.** Add paired regressions to [the app fixtures](../crates/ripbi-core/tests/fabric_app_fixtures.rs). Recognize a direct table result in complete DAX, including ORDER BY. Test projections, COUNTROWS and query-local table names as negative controls. Expanding every table token would hide genuinely unused columns. In [app ingestion](../crates/ripbi-core/src/ingest/app.rs), fold adjacent constant string operands within an expression, retaining source spans. Never join arbitrary neighboring literals or execute app code. Feed recovered DAX through the existing resolver, deduplicate evidence and retain original file and line.
2. **Separate definite and possible usage.** Today [add_code_roots](../crates/ripbi-core/src/graph/builder.rs) treats a matching label as a root, and scopes bare columns using tables named anywhere in the app. Preserve conservative results while exposing which objects depend exclusively on weak evidence. Compute reachability with strong roots, then with all candidates, applying the same relationship rules in both runs. The difference includes dependencies of weak matches. Show those for review and keep them out of removal output. A strong path from any other report wins. Test a label collision, a real config-driven query, two tables sharing Year and a second report using Revenue.
3. **Route by query.** [Pairing](../crates/ripbi-app/src/discover.rs) currently matches the app as a unit. Retain profile, alias and IDs together, honor explicit mappings, and associate query calls with their connector. Do not silently fall back to a similar name when authoritative IDs conflict. Test two models sharing Revenue, a shadowed alias, and a dynamic route. Keep ambiguous candidates visible. Only use negative metadata evidence when the relevant model inventory is complete.
4. **Report coverage gaps.** [Tenant discovery](../crates/ripbi-service/src/downstream.rs) separates published org-app report copies from other items. These copies are distinct from Fabric code apps. A complete report download cannot establish complete app coverage. First flag known unscanned app consumers and apps with no readable scripts in the [manifest and scan](../crates/ripbi-app/src/manifest.rs). Reuse strict-mode skip handling. Then validate an authorized deployment sample and support saved connectors and bounded archive reads independently of source-project discovery. Do not assume downstream relations enumerate every app. Query logs can add positive evidence, while missing log entries cannot establish non-use.

Track both missed dependencies and objects retained solely by weak matches on a labeled fixture set. Include incomplete scans as a separate count. A change in the overall number of unused objects alone cannot measure accuracy.

## Licensing boundary

This analysis links to upstream and uses independent ripbi examples. No upstream scripts, template, binaries or assets are included. Keep future Rust work independent and use synthetic fixtures to preserve ripbi's [MIT OR Apache-2.0 choice](../Cargo.toml). ImpactIQ's [root license](https://github.com/BeSmarterWithData/ImpactIQ/blob/56b7f8be6351de7cd4d40db093f58d2c0d2ba90b/LICENSE) is Apache-2.0. If redistributing covered material, follow [section 4](https://www.apache.org/licenses/LICENSE-2.0#redistribution), including supplying the license, marking modified files, retaining applicable notices and carrying forward applicable NOTICE attributions if supplied. No root NOTICE was present at this revision. Do not offer copied Apache-only material under MIT alone. The [bundled tools](https://github.com/BeSmarterWithData/ImpactIQ/blob/56b7f8be6351de7cd4d40db093f58d2c0d2ba90b/README.md#L145-L154) have separate terms, including AGPL-3.0 for pbi-tools. This design needs neither bundled tool.
