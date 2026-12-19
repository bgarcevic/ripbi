//! Expanded consumers use only scripted APIs and synthetic, inert definitions.
use super::*;
use ripbi_cli::cli::EmitFormat;
use ripbi_service::fake::POWER_BI;
use serde_json::{Value, json};

const INTERMEDIATE: &str = "00000000-0000-0000-0000-000000000091";
const COMPOSITE: &str = "00000000-0000-0000-0000-000000000092";

fn lineage(t: &FakeTransport, extras: &[String], edges: &[(&str, &str)]) {
    let mut items = vec![
        item(MODEL, "Model", "Mini", DATA),
        item(REPORT, "Report", "Mini", MARKETING),
    ];
    items.extend_from_slice(extras);
    let links: Vec<_> = std::iter::once(&(REPORT, MODEL))
        .chain(edges)
        .map(|(from, to)| {
            json!({
                "itemId":from,"dependentOnItemId":to,"relationType":"Association"
            })
        })
        .collect();
    t.replace(
        "GET",
        &format!("{FABRIC}/workspaces/{DATA}/items/{MODEL}/relations/downstream?beta=true"),
        200,
        &format!(
            r#"{{"items":[{}],"relations":{},"workspaces":[{},{},{}]}}"#,
            items.join(","),
            json!(links),
            workspace(DATA, "Data"),
            workspace(MARKETING, "Marketing"),
            workspace(OPERATIONS, "Operations")
        ),
    );
}

fn change(parts: &mut [(String, Vec<u8>)], suffix: &str, old: &str, new: &str) {
    let (_, bytes) = parts
        .iter_mut()
        .find(|(path, _)| path.ends_with(suffix))
        .unwrap();
    let value = String::from_utf8_lossy(bytes);
    assert!(value.contains(old));
    *bytes = value.replace(old, new).into_bytes();
}

fn model(t: &FakeTransport, id: &str, sales: &str) {
    let mut parts = model_parts();
    let (_, bytes) = parts
        .iter_mut()
        .find(|(path, _)| path.ends_with("Sales.tmdl"))
        .unwrap();
    *bytes = sales.as_bytes().to_vec();
    t.reply(
        "POST",
        &format!("{FABRIC}/workspaces/{MARKETING}/semanticModels/{id}/getDefinition?format=TMDL"),
        200,
        &definition_json("TMDL", &parts),
    );
}

fn report(t: &FakeTransport, ws: &str, id: &str, dataset: &str, field: &str) {
    let mut parts = report_parts();
    change(&mut parts, "definition.pbir", MODEL, dataset);
    change(&mut parts, "visual.json", "Total", field);
    t.reply(
        "POST",
        &format!("{FABRIC}/workspaces/{ws}/reports/{id}/getDefinition"),
        200,
        &definition_json("PBIR", &parts),
    );
}

fn code(t: &FakeTransport, resource: &str, id: &str, path: &str, body: &str) {
    t.reply(
        "POST",
        &format!("{FABRIC}/workspaces/{MARKETING}/{resource}/{id}/getDefinition"),
        200,
        &definition_json("Definition", &[(path.into(), body.as_bytes().to_vec())]),
    );
}

fn scan() -> FetchArgs {
    FetchArgs {
        include_downstream: true,
        scan: true,
        json: true,
        strict: true,
        ..args()
    }
}

fn payload(run: &Run) -> Value {
    serde_json::from_str(&run.out)
        .unwrap_or_else(|_| panic!("stdout: {}\nstderr: {}", run.out, run.err))
}

fn artifact<'a>(doc: &'a Value, id: &str) -> &'a Value {
    let matches: Vec<_> = doc["consumer_coverage"]["artifacts"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|a| a["item_id"] == id)
        .collect();
    assert_eq!(matches.len(), 1, "{doc}");
    matches[0]
}

const ALIAS: &str = "table Sales\n\tmeasure Alias = EXTERNALMEASURE(\"Legacy Total\", DOUBLE, \"Remote\")\n\t\tlineageTag: 99999999-9999-9999-9999-999999999908\n\t\tsourceLineageTag: 99999999-9999-9999-9999-999999999903\n";

#[test]
fn report_on_a_cyclic_chained_model_traces_renamed_fields_once() {
    let dir = TempDir::new("chained");
    let t = tenant(false);
    lineage(
        &t,
        &[
            item(INTERMEDIATE, "SemanticModel", "First", MARKETING),
            item(COMPOSITE, "Model", "Second", MARKETING),
            item(ROTA, "Report", "Rota", OPERATIONS),
        ],
        &[
            (INTERMEDIATE, MODEL),
            (COMPOSITE, INTERMEDIATE),
            (INTERMEDIATE, COMPOSITE),
            (ROTA, COMPOSITE),
            (ROTA, COMPOSITE),
        ],
    );
    let mut root = model_parts();
    change(
        &mut root,
        "Sales.tmdl",
        "\tcolumn Amount",
        "\tmeasure Unrelated = 123\n\n\tcolumn Amount",
    );
    t.replace(
        "GET",
        &format!("{REGIONAL}/model-op/result"),
        200,
        &definition_json("TMDL", &root),
    );
    model(&t, INTERMEDIATE, ALIAS);
    model(
        &t,
        COMPOSITE,
        "table Sales\n\tmeasure SecondAlias = EXTERNALMEASURE(\"Alias\", DOUBLE, \"Remote\")\n\t\tsourceLineageTag: 99999999-9999-9999-9999-999999999908\n",
    );
    report(&t, OPERATIONS, ROTA, COMPOSITE, "SecondAlias");
    let result = run(&scan(), &t, &dir.0, "", false);
    let doc = payload(&result);
    assert_eq!(result.code, 1, "{doc}\n{}", result.err);
    assert_eq!(doc["consumer_coverage"]["complete"], true);
    let row = artifact(&doc, ROTA);
    assert_eq!(row["fields"].as_array().unwrap().len(), 1, "{doc}");
    assert_eq!(row["fields"][0]["name"], "Legacy Total");
    assert_eq!(row["paths"][0].as_array().unwrap().len(), 4);
    let (exit, text, _) = run_scan(&ScanArgs::default(), &dir.0.join("Mini"), "");
    assert_eq!(exit, 1, "{text}");
    assert!(text.contains("1 field reference\n"), "{text}");
    assert!(
        text.contains("confirmed · measure 'Sales'[Legacy Total]"),
        "{text}"
    );
    let (exit, out, err) = run_scan(
        &ScanArgs {
            emit: Some(EmitFormat::TxRm),
            ..Default::default()
        },
        &dir.0.join("Mini"),
        "",
    );
    assert_ne!(exit, 2, "{err}");
    assert!(
        out.contains("Unrelated") && !out.contains("Legacy"),
        "{out}"
    );
}

#[test]
fn connections_alone_are_not_consumers_but_authored_dax_is() {
    for (extra, expected) in [("", 1), ("\n\tmeasure Local = [Alias] + 1\n", 0)] {
        let dir = TempDir::new("connection");
        let t = tenant(false);
        lineage(
            &t,
            &[item(INTERMEDIATE, "SemanticModel", "First", MARKETING)],
            &[(INTERMEDIATE, MODEL)],
        );
        model(&t, INTERMEDIATE, &format!("{ALIAS}{extra}"));
        let result = run(&scan(), &t, &dir.0, "", false);
        assert_eq!(result.code, expected, "{}\n{}", result.out, result.err);
        assert_eq!(
            artifact(&payload(&result), INTERMEDIATE)["fields"]
                .as_array()
                .unwrap()
                .len(),
            1 - expected as usize
        );
    }
}

fn inventory(t: &FakeTransport, ws: &str, items: &[String], reports: Value) {
    t.reply(
        "GET",
        &format!("{FABRIC}/workspaces/{ws}/items"),
        200,
        &list(items),
    );
    t.reply(
        "GET",
        &format!("{POWER_BI}/groups/{ws}/reports"),
        200,
        &json!({"value":reports}).to_string(),
    );
    t.reply(
        "GET",
        &format!("{POWER_BI}/groups/{ws}/dashboards"),
        200,
        &list(&[]),
    );
}

#[test]
fn inventory_reconciles_real_bindings_and_keeps_the_forecast_read_only() {
    for dry_run in [true, false] {
        let dir = TempDir::new("inventory");
        let t = tenant(false);
        lineage(&t, &[], &[]);
        inventory(
            &t,
            DATA,
            &[item(MODEL, "SemanticModel", "Mini", DATA)],
            json!([]),
        );
        inventory(
            &t,
            MARKETING,
            &[
                item(REPORT, "Report", "Mini", MARKETING),
                item(ROTA, "Report", "Mini", MARKETING),
                item("other", "Report", "Mini", MARKETING),
            ],
            json!([
                {"id":REPORT,"name":"Mini","datasetId":MODEL},
                {"id":ROTA,"name":"Mini","datasetId":MODEL},
                {"id":"other","name":"Mini","datasetId":"unrelated"}
            ]),
        );
        report(&t, MARKETING, ROTA, MODEL, "Legacy Total");
        let result = run(
            &FetchArgs {
                inventory_workspaces: vec![MARKETING.into(), MARKETING.into()],
                dry_run,
                scan: !dry_run,
                json: !dry_run,
                ..args()
            },
            &t,
            &dir.0,
            "",
            false,
        );
        assert_eq!(result.code, 0, "{}\n{}", result.out, result.err);
        assert!(
            result.err.contains("inventory") && result.err.contains(ROTA),
            "{}",
            result.err
        );
        if dry_run {
            assert_eq!(posts(&t), 0);
            assert!(!dir.0.join("Mini").exists());
        } else {
            let doc = payload(&result);
            assert_eq!(artifact(&doc, REPORT)["discovery"], "both");
            assert_eq!(artifact(&doc, ROTA)["discovery"], "inventory");
            assert_eq!(
                doc["consumer_coverage"]["artifacts"]
                    .as_array()
                    .unwrap()
                    .len(),
                2
            );
            assert_eq!(posts(&t), 3);
        }
    }
}

#[test]
fn denied_workspace_is_independent_of_download_success_and_strict_fails() {
    let dir = TempDir::new("denied");
    let t = tenant(false);
    lineage(&t, &[], &[]);
    inventory(&t, DATA, &[], json!([]));
    t.reply(
        "GET",
        &format!("{FABRIC}/workspaces/{OPERATIONS}/items"),
        403,
        r#"{"errorCode":"Denied"}"#,
    );
    let result = run(
        &FetchArgs {
            inventory_workspaces: vec![OPERATIONS.into()],
            ..scan()
        },
        &t,
        &dir.0,
        "",
        false,
    );
    let manifest = Manifest::load(&dir.0.join("Mini")).unwrap();
    assert!(manifest.complete);
    assert!(!manifest.analysis.unwrap().complete);
    assert_eq!(result.code, 2, "{}", result.err);
    let doc = payload(&result);
    assert_eq!(artifact(&doc, "")["status"], "inaccessible");
    assert!(result.err.contains("Workspace.Read.All"), "{}", result.err);
}

#[test]
fn notebook_function_and_tiles_retain_evidence_without_executing_or_duplicating_it() {
    let dir = TempDir::new("code");
    let t = tenant(false);
    lineage(
        &t,
        &[
            item("nb", "Notebook", "Analysis", MARKETING),
            item("fn", "UserDataFunction", "Forecast", MARKETING),
            item(DASHBOARD, "Dashboard", "Overview", MARKETING),
        ],
        &[("nb", MODEL), ("fn", MODEL), (DASHBOARD, REPORT)],
    );
    let cells = json!({"cells":[{"cell_type":"markdown","source":"fabric.evaluate_dax('unrelated',bad)"},{"cell_type":"code","source":["raise Exception('never execute')\n","import sempy.fabric as fabric\n","fabric.evaluate_dax('Mini', 'EVALUATE ROW(\"v\", [Legacy Total])')"]}]});
    code(
        &t,
        "notebooks",
        "nb",
        "artifact.content.ipynb",
        &cells.to_string(),
    );
    code(
        &t,
        "userDataFunctions",
        "fn",
        "function_app.py",
        &format!(
            "url='https://api.powerbi.com/v1.0/myorg/datasets/{MODEL}/executeQueries'\nrequests.post(url, json={{'queries':[{{'query':'EVALUATE ROW(\"v\", [Legacy Total])'}}]}})"
        ),
    );
    t.reply(
        "GET",
        &format!("{POWER_BI}/groups/{MARKETING}/dashboards/{DASHBOARD}/tiles"),
        200,
        &json!({"value":[{"id":"tile","reportId":REPORT,"visualId":"V1","datasetId":MODEL}]})
            .to_string(),
    );
    let result = run(&scan(), &t, &dir.0, "", false);
    let doc = payload(&result);
    assert_eq!(result.code, 0, "{doc}\n{}", result.err);
    for id in ["nb", "fn"] {
        assert_eq!(artifact(&doc, id)["fields"][0]["name"], "Legacy Total");
        assert_eq!(artifact(&doc, id)["fields"][0]["possible"], false);
    }
    let dashboard = artifact(&doc, DASHBOARD);
    assert_eq!(dashboard["fields"], json!([]));
    assert!(dashboard["reason"].as_str().unwrap().contains("V1"));
    assert!(!result.out.contains("never execute") && !result.out.contains("requests.post"));
}

#[test]
fn uncertain_references_protect_dependencies_and_all_gaps_survive_offline() {
    let dir = TempDir::new("dynamic");
    let t = tenant(false);
    lineage(
        &t,
        &[
            item("nb", "Notebook", "Analysis", MARKETING),
            item("fn", "UserDataFunction", "Forecast", MARKETING),
            item("denied", "Notebook", "Locked", MARKETING),
            item(DASHBOARD, "Dashboard", "Overview", MARKETING),
        ],
        &[
            ("nb", MODEL),
            ("fn", MODEL),
            ("denied", MODEL),
            (DASHBOARD, MODEL),
        ],
    );
    code(
        &t,
        "notebooks",
        "nb",
        "notebook-content.py",
        "fabric.evaluate_dax(dynamic(), 'EVALUATE ROW(\"v\", [Legacy Total])')",
    );
    code(&t, "userDataFunctions", "fn", "unreadable.bin", "ignored");
    t.reply(
        "POST",
        &format!("{FABRIC}/workspaces/{MARKETING}/notebooks/denied/getDefinition"),
        403,
        r#"{"errorCode":"Denied"}"#,
    );
    t.reply(
        "GET",
        &format!("{POWER_BI}/groups/{MARKETING}/dashboards/{DASHBOARD}/tiles"),
        200,
        &json!({"value":[{"id":"tile","datasetId":MODEL}]}).to_string(),
    );
    let result = run(&scan(), &t, &dir.0, "", false);
    assert_eq!(result.code, 2, "{}", result.err);
    let doc = payload(&result);
    assert_eq!(artifact(&doc, "nb")["status"], "unresolved");
    assert_eq!(artifact(&doc, "denied")["status"], "inaccessible");
    assert_eq!(artifact(&doc, "fn")["status"], "unsupported");
    assert_eq!(artifact(&doc, DASHBOARD)["status"], "unresolved");
    let (_, text, _) = run_scan(&ScanArgs::default(), &dir.0.join("Mini"), "");
    assert!(
        text.contains("possible · measure 'Sales'[Legacy Total]"),
        "{text}"
    );
    assert!(
        !text.contains("confirmed · measure 'Sales'[Legacy Total]"),
        "{text}"
    );
    let held = doc["possibly_used"].as_array().unwrap();
    for field in ["'Sales'[Legacy Total]", "'Sales'[Legacy]"] {
        assert!(held.iter().any(|id| id == field), "{doc}");
    }
    let (exit, out, err) = run_scan(
        &ScanArgs {
            emit: Some(EmitFormat::TxRm),
            ..Default::default()
        },
        &dir.0.join("Mini"),
        "",
    );
    assert_ne!(exit, 2, "{err}");
    assert!(!out.contains("Legacy"), "{out}");
}

#[test]
fn inventory_follows_workspace_qualified_composite_connections_and_calculated_columns() {
    let dir = TempDir::new("remote-source");
    let t = tenant(false);
    lineage(&t, &[], &[]);
    inventory(
        &t,
        DATA,
        &[item(MODEL, "SemanticModel", "Mini", DATA)],
        json!([]),
    );
    inventory(
        &t,
        MARKETING,
        &[item(INTERMEDIATE, "SemanticModel", "Alias", MARKETING)],
        json!([]),
    );
    t.reply("GET",&format!("{POWER_BI}/groups/{MARKETING}/datasets/{INTERMEDIATE}/datasources"),200,
        &json!({"value":[{"datasourceType":"AnalysisServices","connectionDetails":{"server":"powerbi://api.powerbi.com/v1.0/myorg/Data","database":"Mini"}}]}).to_string());
    model(
        &t,
        INTERMEDIATE,
        "table Sales\n\tcolumn Renamed\n\t\tdataType: double\n\t\tsourceColumn: Ref\n\t\tsourceLineageTag: 99999999-9999-9999-9999-999999999905\n\n\tcolumn Derived = 'Sales'[Renamed] + 1\n\t\tdataType: double\n",
    );
    let result = run(
        &FetchArgs {
            inventory_workspaces: vec![MARKETING.into()],
            ..scan()
        },
        &t,
        &dir.0,
        "",
        false,
    );
    let doc = payload(&result);
    assert_eq!(result.code, 1, "{doc}\n{}", result.err);
    let row = artifact(&doc, INTERMEDIATE);
    assert_eq!(row["discovery"], "inventory");
    assert_eq!(row["fields"][0]["kind"], "column");
    assert_eq!(row["fields"][0]["name"], "Legacy");
    assert_eq!(doc["summary"]["unused"], 1);
}

#[test]
fn exported_binding_overrides_a_stale_inventory_claim() {
    let dir = TempDir::new("stale-report");
    let t = tenant(false);
    lineage(&t, &[], &[]);
    inventory(
        &t,
        DATA,
        &[item(ROTA, "Report", "Rota", DATA)],
        json!([{"id":ROTA,"name":"Rota","datasetId":MODEL}]),
    );
    report(&t, DATA, ROTA, INTERMEDIATE, "Legacy Total");
    let result = run(
        &FetchArgs {
            inventory: true,
            allow_incomplete: true,
            ..scan()
        },
        &t,
        &dir.0,
        "",
        false,
    );
    let doc = payload(&result);
    assert_eq!(result.code, 2, "{doc}\n{}", result.err);
    assert_eq!(artifact(&doc, ROTA)["status"], "unresolved");
    assert_eq!(doc["summary"]["unused"], 2);
    assert!(!dir.0.join("Mini/reports/Data/Rota.Report").exists());
    assert!(!Manifest::load(&dir.0.join("Mini")).unwrap().complete);
}

#[test]
fn isolated_inventory_notebook_can_be_the_only_consumer() {
    let dir = TempDir::new("just-a-notebook");
    let t = tenant(false);
    t.replace(
        "GET",
        &format!("{FABRIC}/workspaces/{DATA}/items/{MODEL}/relations/downstream?beta=true"),
        200,
        &format!(
            r#"{{"items":[{}],"relations":[],"workspaces":[{}]}}"#,
            item(MODEL, "Model", "Mini", DATA),
            workspace(DATA, "Data")
        ),
    );
    inventory(
        &t,
        DATA,
        &[
            item("nb", "Notebook", "Analysis", DATA),
            item("irrelevant", "Notebook", "Analysis", DATA),
        ],
        json!([]),
    );
    for (id, model_id) in [("nb", MODEL), ("irrelevant", COMPOSITE)] {
        let snippet = format!(
            "import sempy.fabric as fabric\nfabric.evaluate_measure('{model_id}', 'Legacy Total')"
        );
        t.reply(
            "POST",
            &format!("{FABRIC}/workspaces/{DATA}/notebooks/{id}/getDefinition"),
            200,
            &definition_json(
                "Notebook",
                &[("notebook-content.py".into(), snippet.into_bytes())],
            ),
        );
    }
    let result = run(
        &FetchArgs {
            inventory: true,
            ..scan()
        },
        &t,
        &dir.0,
        "",
        false,
    );
    let doc = payload(&result);
    assert_eq!(result.code, 1, "{doc}\n{}", result.err);
    assert_eq!(artifact(&doc, "nb")["fields"][0]["name"], "Legacy Total");
    assert_eq!(
        doc["consumer_coverage"]["artifacts"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert!(!doc["unused"].to_string().contains("Legacy"));
}

#[test]
fn generated_connectors_are_links_and_an_ambiguous_app_is_a_gap() {
    for ambiguous in [true, false] {
        let dir = TempDir::new("generated-connector");
        let t = tenant_with_connector(
            false,
            None,
            None,
            false,
            Some(ConnectorFixture {
                workspace: DATA,
                model: MODEL,
                ambiguous,
            }),
        );
        code(
            &t,
            "userDataFunctions",
            "function",
            "function_app.py",
            "def route():\n    return 'generated'\n",
        );
        t.reply(
            "GET",
            &format!("{POWER_BI}/groups/{MARKETING}/dashboards/{DASHBOARD}/tiles"),
            200,
            &json!({"value":[{"id":"tile","reportId":REPORT}]}).to_string(),
        );
        let result = run(&scan(), &t, &dir.0, "", false);
        let doc = payload(&result);
        let row = artifact(&doc, "function");
        assert_eq!(row["fields"], json!([]));
        assert_eq!(
            row["status"],
            if ambiguous { "unresolved" } else { "analyzed" },
            "{doc}"
        );
        if ambiguous {
            assert_eq!(result.code, 2);
            assert!(doc["unused"].to_string().contains("Legacy"));
        } else {
            assert_eq!(artifact(&doc, "app")["status"], "analyzed");
            assert!(!doc["unused"].to_string().contains("Legacy"));
        }
    }
}
