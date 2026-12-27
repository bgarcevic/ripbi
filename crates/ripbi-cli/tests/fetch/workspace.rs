//! End-to-end multi-model review with a scripted workspace.
use super::*;
use clap::Parser;
use ripbi_cli::cli::Cli;
use serde_json::Value;

const CLEAN: &str = "00000000-0000-0000-0000-000000000002";
const DENIED: &str = "00000000-0000-0000-0000-000000000003";
const EMPTY: &str = "00000000-0000-0000-0000-000000000004";
const BROKEN: &str = "00000000-0000-0000-0000-000000000005";
const CARD: &str = "00000000-0000-0000-0000-000000000013";

fn batch() -> FetchArgs {
    FetchArgs {
        workspace: Some("Data".into()),
        all_models: true,
        json: true,
        scan: true,
        no_color: true,
        out: Some("results".into()),
        ..FetchArgs::default()
    }
}

fn models(t: &FakeTransport, items: &[String]) {
    t.replace(
        "GET",
        &format!("{FABRIC}/workspaces/{DATA}/semanticModels"),
        200,
        &list(items),
    );
}

fn synthetic_workspace() -> Rc<FakeTransport> {
    let t = tenant(false);
    models(
        &t,
        &[
            item(MODEL, "SemanticModel", "Mini", DATA),
            item(CLEAN, "SemanticModel", "Mini", DATA),
            item(DENIED, "SemanticModel", "Access denied", DATA),
            item(EMPTY, "SemanticModel", "Orphan", DATA),
            item(BROKEN, "SemanticModel", "Broken", DATA),
            item(CLEAN, "SemanticModel", "Mini", DATA),
        ],
    );
    t.replace(
        "GET",
        &format!("{FABRIC}/workspaces/{MARKETING}/reports"),
        200,
        &list(&[
            item(REPORT, "Report", "Mini", MARKETING),
            item(CARD, "Report", "Mini", MARKETING),
            item(ROTA, "Report", "Mini", MARKETING),
        ]),
    );
    for (model, report) in [
        (CLEAN, Some(CARD)),
        (DENIED, None),
        (EMPTY, None),
        (BROKEN, Some(ROTA)),
    ] {
        let mut items = vec![item(model, "Model", "Example", DATA)];
        let mut edges = Vec::new();
        if let Some(report) = report {
            items.push(item(report, "Report", "Mini", MARKETING));
            edges.push(format!(r#"{{"itemId":"{report}","dependentOnItemId":"{model}","relationType":"Association"}}"#));
            let mut parts = report_parts();
            for (file, bytes) in &mut parts {
                if file == "definition.pbir" {
                    *bytes = String::from_utf8_lossy(bytes)
                        .replace(MODEL, model)
                        .into_bytes();
                }
                if model == BROKEN && file.ends_with("visual.json") {
                    *bytes = String::from_utf8_lossy(bytes)
                        .replace("Total", "Missing")
                        .into_bytes();
                }
            }
            t.reply(
                "POST",
                &format!("{FABRIC}/workspaces/{MARKETING}/reports/{report}/getDefinition"),
                200,
                &definition_json("PBIR", &parts),
            );
        }
        let url =
            format!("{FABRIC}/workspaces/{DATA}/items/{model}/relations/downstream?beta=true");
        t.reply(
            "GET",
            &url,
            200,
            &format!(
                r#"{{"items":[{}],"relations":[{}],"workspaces":[{},{}]}}"#,
                items.join(","),
                edges.join(","),
                workspace(DATA, "Data"),
                workspace(MARKETING, "Marketing")
            ),
        );
        let url =
            format!("{FABRIC}/workspaces/{DATA}/semanticModels/{model}/getDefinition?format=TMDL");
        if model == DENIED {
            t.reply("POST", &url, 403, r#"{"errorCode":"Denied"}"#);
            continue;
        }
        let mut parts = model_parts();
        if model == CLEAN {
            for (file, bytes) in &mut parts {
                if file.ends_with("Sales.tmdl") {
                    *bytes = String::from_utf8_lossy(bytes)
                        .replace(
                            "SUM('Sales'[Amount])",
                            "SUM('Sales'[Amount]) + [Legacy Total]",
                        )
                        .into_bytes();
                }
            }
            t.reply_with("POST", &url, 429, &[("Retry-After", "3")], "");
        }
        t.reply("POST", &url, 200, &definition_json("TMDL", &parts));
    }
    t
}

fn summary(run: &Run) -> Value {
    serde_json::from_str(&run.out)
        .unwrap_or_else(|_| panic!("stdout: {}\nstderr: {}", run.out, run.err))
}

fn row<'a>(data: &'a Value, id: &str) -> &'a Value {
    data["models"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == id)
        .unwrap()
}

#[test]
fn cli_requires_a_workspace_and_an_explicit_action() {
    for argv in [
        vec!["--all-models", "--scan"],
        vec!["--workspace", "Data", "--all-models"],
        vec![
            "--workspace",
            "Data",
            "--all-models",
            "--model",
            "Mini",
            "--scan",
        ],
        vec!["--workspace", "Data", "--model-filter", "Mini", "--scan"],
        vec!["--workspace", "Data", "--all-models", "--dry-run", "--scan"],
        vec!["--workspace", "Data", "--json"],
    ] {
        assert!(
            Cli::try_parse_from(["ripbi", "fetch"].into_iter().chain(argv.clone())).is_err(),
            "{argv:?}"
        );
    }
    for action in ["--scan", "--dry-run"] {
        Cli::try_parse_from([
            "ripbi",
            "fetch",
            "--workspace",
            "Data",
            "--all-models",
            action,
            "--model-filter",
            "M*",
            "--json",
        ])
        .unwrap();
    }
}

#[test]
fn denied_first_root_does_not_hide_clean_broken_or_unconnected_models() {
    let dir = TempDir::new("workspace");
    let t = synthetic_workspace();
    let result = run(&batch(), &t, &dir.0, "", false);
    let data = summary(&result);
    assert_eq!(result.code, 2, "{data}");
    assert_eq!(data["verdict"], "incomplete");
    assert_eq!(data["totals"]["selected"], 5);
    assert_eq!(data["totals"]["scanned"], 3, "{data}\n{}", result.err);
    assert_eq!(data["totals"]["no_reports"], 1);
    assert_eq!(data["totals"]["failed"], 1);
    assert_eq!(data["totals"]["broken"], 1);
    assert_eq!(row(&data, MODEL)["unused"], 2);
    assert_eq!(row(&data, CLEAN)["status"], "clean");
    assert_eq!(row(&data, BROKEN)["status"], "findings");
    assert_eq!(row(&data, EMPTY)["status"], "no_reports");
    assert!(row(&data, EMPTY)["unused"].is_null());
    assert_eq!(row(&data, DENIED)["status"], "failed");
    assert!(row(&data, DENIED)["detail"].is_null());
    assert!(
        row(&data, DENIED)["error"]
            .as_str()
            .unwrap()
            .contains("403")
    );
    let root = dir.0.join("results").join(DATA);
    assert_eq!(
        result.out,
        fs::read_to_string(root.join("workspace.json")).unwrap()
    );
    for id in [MODEL, CLEAN, BROKEN] {
        let model = row(&data, id);
        let path = root.join(model["detail"].as_str().unwrap());
        let doc: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(doc["summary"]["unused"], model["unused"]);
        assert_eq!(Manifest::load(&root.join(id)).unwrap().model.id, id);
    }
    let requests = t.requests();
    for suffix in [
        "/workspaces",
        "/workspaces?roles=Admin,Member,Contributor",
        "/reports",
        "/semanticModels",
    ] {
        assert_eq!(
            requests.iter().filter(|r| r.ends_with(suffix)).count(),
            1,
            "{requests:?}"
        );
    }
    assert_eq!(
        requests
            .iter()
            .filter(|r| r.contains(&format!("/{CLEAN}/getDefinition")))
            .count(),
        2,
        "throttled export must be retried"
    );
}

#[test]
fn dry_run_filters_and_deduplicates_names_and_ids_without_writes_or_exports() {
    let dir = TempDir::new("workspace-preview");
    let t = synthetic_workspace();
    let result = run(
        &FetchArgs {
            dry_run: true,
            scan: false,
            model_filters: vec!["mi*".into(), CLEAN.into()],
            ..batch()
        },
        &t,
        &dir.0,
        "",
        false,
    );
    let data = summary(&result);
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(data["totals"]["selected"], 2);
    assert_eq!(data["models"][0]["id"], MODEL);
    assert_eq!(data["models"][1]["id"], CLEAN);
    assert_eq!(data["models"][1]["status"], "planned");
    assert_eq!(posts(&t), 0);
    assert_eq!(t.requests().len(), 2);
    assert!(!dir.0.join("results").exists());
}

#[test]
fn workspace_exit_codes_cover_empty_filtered_and_strict_runs() {
    let dir = TempDir::new("workspace-exits");
    let t = synthetic_workspace();
    for (filter, strict, expected) in [
        (CLEAN, false, 0),
        ("Mini", false, 1),
        (EMPTY, false, 0),
        (EMPTY, true, 2),
        (MODEL, true, 1),
        ("Absent", false, 2),
    ] {
        let result = run(
            &FetchArgs {
                model_filters: vec![filter.into()],
                strict,
                json: false,
                ..batch()
            },
            &t,
            &dir.0,
            "",
            false,
        );
        assert_eq!(
            result.code, expected,
            "{filter} {}\n{}",
            result.out, result.err
        );
        if filter == "Absent" {
            assert!(result.err.contains("no semantic models matched"));
        } else {
            let count = if filter == "Mini" {
                "2 models"
            } else {
                "1 model"
            };
            assert!(
                result.out.contains(&format!(" · {count}\n")),
                "{}",
                result.out
            );
            if filter == EMPTY {
                assert!(result.out.contains("1 without reports"), "{}", result.out);
            }
            assert!(result.out.contains("workspace.json"));
        }
    }
    models(&t, &[]);
    let result = run(&batch(), &t, &dir.0, "", false);
    assert_eq!(result.code, 0, "{}", result.err);
    let doc = summary(&result);
    assert_eq!(doc["totals"]["selected"], 0);
    assert_eq!(doc["models"].as_array().unwrap().len(), 0);
}

#[test]
fn a_rerun_does_not_reuse_an_old_detail_when_this_export_failed() {
    let dir = TempDir::new("workspace-rerun");
    let t = synthetic_workspace();
    let request = FetchArgs {
        model_filters: vec![CLEAN.into()],
        ..batch()
    };
    assert_eq!(run(&request, &t, &dir.0, "", false).code, 0);
    t.replace(
        "POST",
        &format!("{FABRIC}/workspaces/{DATA}/semanticModels/{CLEAN}/getDefinition?format=TMDL"),
        403,
        "{}",
    );
    let result = run(&request, &t, &dir.0, "", false);
    assert_eq!(result.code, 2);
    let data = summary(&result);
    assert!(row(&data, CLEAN)["detail"].is_null());
    assert!(row(&data, CLEAN)["manifest"].is_null());
    assert_eq!(data["totals"]["scanned"], 0);
}
