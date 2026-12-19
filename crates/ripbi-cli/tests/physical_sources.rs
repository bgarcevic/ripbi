//! Physical evidence is opt-in. The graph and the gate remain identical.
#[expect(dead_code, reason = "other test binaries use these helpers")]
mod common;

use common::{TempDir, json_payload, mini_pbip, run_deps, run_scan};
use ripbi_cli::cli::{DepsArgs, ScanArgs};
use std::fs;

fn project(table: &str) -> TempDir {
    let temp = TempDir::new("source-index");
    temp.copy_tree(&mini_pbip());
    let definition = temp.0.join("Mini.SemanticModel/definition");
    let model = definition.join("model.tmdl");
    let original = fs::read_to_string(&model).expect("model");
    fs::write(model, original + "\nref table Native\n").expect("reference");
    fs::write(definition.join("tables/Native.tmdl"), table).expect("table");
    temp
}

const NATIVE: &str = include_str!("fixtures/physical-source/Native.tmdl");

#[test]
fn native_sql_is_visible_unknown_and_does_not_change_findings() {
    let temp = project(NATIVE);
    let args = ScanArgs {
        json: true,
        ..ScanArgs::default()
    };
    let (before, text, _) = run_scan(&args, &temp.0, "");
    let reference = json_payload(&text);
    assert!(reference.get("sources").is_none());
    let (code, text, stderr) = run_scan(
        &ScanArgs {
            sources: true,
            json_file: Some("index.json".into()),
            ..args
        },
        &temp.0,
        "",
    );
    assert_eq!(code, before, "{stderr}");
    assert_eq!(
        fs::read_to_string(temp.0.join("index.json")).expect("file"),
        text
    );
    let mut result = json_payload(&text);
    let rows = result
        .as_object_mut()
        .expect("document")
        .remove("sources")
        .expect("index");
    assert_eq!(result, reference);
    assert_eq!(rows.as_array().expect("paths").len(), 2);
    assert_eq!(rows[0]["source"]["server"], serde_json::Value::Null);
    assert_eq!(rows[0]["source"]["database"], "Warehouse");
    assert_eq!(rows[0]["source"]["schema"], "dbo");
    assert_eq!(rows[0]["source"]["table"], "DimProduct");
    assert_eq!(rows[1]["source"]["table"], "FactSales");
    for i in [0, 1] {
        assert_eq!(rows[i]["status"], "unknown");
        assert_eq!(rows[i]["consumers"][0]["table"], "Native");
        assert_eq!(rows[i]["consumers"][0]["reachable"], false);
    }
    let (strict, _, _) = run_scan(
        &ScanArgs {
            strict: true,
            sources: true,
            ..ScanArgs::default()
        },
        &temp.0,
        "",
    );
    assert_eq!(strict, 2, "opaque source continues to gate strict scans");
}

#[test]
fn complete_scan_and_dependency_views_agree_even_with_a_type_filter() {
    let table = r#"table Native
    column Amount
        dataType: double
        sourceColumn: Amount

    partition Native = m
        source = Sql.Database("server","Warehouse"){[Schema="dbo",Item="Unseen"]}[Data]
"#
    .replace("    ", "\t");
    let temp = project(&table);
    let args = ScanArgs {
        sources: true,
        types: vec!["relationship".into()],
        ..ScanArgs::default()
    };
    let (code, human, stderr) = run_scan(&args, &temp.0, "");
    assert_eq!(code, 0, "{stderr}");
    assert!(human.contains("unused in this model scan"), "{human}");
    assert!(human.contains("other models, Excel and thin reports"));
    let (_, scan, _) = run_scan(&ScanArgs { json: true, ..args }, &temp.0, "");
    let index = json_payload(&scan)["sources"].clone();
    assert_eq!(index[0]["status"], "unused");
    for (name, expected) in [("Native", index), ("Sales", serde_json::json!([]))] {
        let (code, text, stderr) = run_deps(
            &DepsArgs {
                sources: true,
                json: true,
                object: Some(format!("'{name}'[Amount]")),
                ..DepsArgs::default()
            },
            &temp.0,
            "",
        );
        assert_eq!(code, 0, "{stderr}");
        assert_eq!(json_payload(&text)["sources"], expected);
    }
}

#[test]
fn native_without_a_static_identifier_can_never_be_unused() {
    let temp = project(&NATIVE.replace(
        "SELECT s.Amount FROM dbo.FactSales s JOIN dbo.DimProduct p ON s.ProductId = p.Id",
        "SELECT 1",
    ));
    let (_, text, _) = run_scan(
        &ScanArgs {
            sources: true,
            json: true,
            ..ScanArgs::default()
        },
        &temp.0,
        "",
    );
    let result = json_payload(&text);
    assert_eq!(result["sources"][0]["status"], "unknown");
    assert_eq!(result["sources"][0]["reason"], "no_static_relation");
}
