//! Navigate the same physical field → model → visual path from either end.
#[expect(dead_code, reason = "other test binaries use these helpers")]
mod common;

use common::{TempDir, json_payload, mini_pbip, run_deps, run_scan};
use ripbi_cli::cli::{DepsArgs, ScanArgs};

fn fixture(dynamic: bool) -> TempDir {
    let dir = TempDir::new("column-lineage");
    dir.copy_tree(&mini_pbip());
    let relative = "Mini.SemanticModel/definition/tables/Sales.tmdl";
    let original = std::fs::read_to_string(dir.0.join(relative)).expect("fixture");
    let (columns, _) = original.split_once("\tpartition").expect("partition");
    let mut definition = columns.replace("sourceColumn: Amount", "sourceColumn: Final");
    definition.push_str("\tpartition Sales = m\n\t\tsource =\n");
    for line in [
        "let",
        "    Orders = Sql.Database(\"host\",\"DB\"){[Schema=\"dbo\",Item=\"Orders\"]}[Data],",
        "    Step1 = Table.RenameColumns(Orders, {{\"Gross\",\"Unit price\"}}),",
        if dynamic {
            "    Step2 = Table.RenameColumns(Step1, Config),"
        } else {
            "    Step2 = Table.RenameColumns(Step1, {{\"Unit price\",\"Final\"}}),"
        },
        "    Removed = Table.RemoveColumns(Step2, {\"Internal\"})",
        "in Removed",
    ] {
        definition.push_str(&format!("\t\t\t\t{line}\n"));
    }
    dir.write(relative, &definition);
    dir
}

#[test]
fn trace_by_source_visual_or_measure_returns_the_same_complete_path() {
    let dir = fixture(false);
    let mut expected = None;
    for args in [
        DepsArgs {
            source_column: Some("Gross".into()),
            ..Default::default()
        },
        DepsArgs {
            visual: Some("V1".into()),
            ..Default::default()
        },
        DepsArgs {
            lineage: true,
            object: Some("'Sales'[Total]".into()),
            ..Default::default()
        },
    ] {
        let (code, text, err) = run_deps(&DepsArgs { json: true, ..args }, &dir.0, "");
        assert_eq!(code, 0, "{err}");
        let result = json_payload(&text);
        let rows = result["column_lineage"].as_array().expect("lineage");
        assert_eq!(rows.len(), 1, "{text}");
        let row = &rows[0];
        assert_eq!(row["source"]["table"], "Orders");
        assert_eq!(row["source_column"], "Gross");
        assert_eq!(row["steps"][1]["output"], "Unit price");
        assert_eq!(row["steps"][2]["output"], "Final");
        assert_eq!(row["steps"][4]["output"], "Amount");
        assert_eq!(row["model_column"], "'Sales'[Amount]");
        assert_eq!(
            row["visuals"][0]["path"],
            serde_json::json!(["'Sales'[Amount]", "'Sales'[Total]"])
        );
        assert_eq!(row["visuals"][0]["visual"], "V1");
        assert_eq!(row["visuals"][0]["page_name"], "Overview");
        if let Some(prior) = expected.replace(row.clone()) {
            assert_eq!(prior, *row);
        }
    }
    let (_, text, _) = run_deps(
        &DepsArgs {
            source_column: Some("Internal".into()),
            json: true,
            ..Default::default()
        },
        &dir.0,
        "",
    );
    let dropped = &json_payload(&text)["column_lineage"][0];
    assert!(dropped["model_column"].is_null());
    assert_eq!(dropped["visuals"], serde_json::json!([]));
}

#[test]
fn dynamic_rename_stops_upstream_without_hiding_downstream_or_marking_a_dead_field_live() {
    let dir = fixture(true);
    let (_, text, _) = run_deps(
        &DepsArgs {
            visual: Some("V1".into()),
            ..Default::default()
        },
        &dir.0,
        "",
    );
    assert!(text.contains("Dynamic column rename"), "{text}");
    assert!(text.contains("'Sales'[Total]"));
    assert!(!text.contains("Gross"));
    let (code, text, _) = run_scan(
        &ScanArgs {
            json: true,
            ..Default::default()
        },
        &dir.0,
        "",
    );
    assert_eq!(code, 1);
    let json = json_payload(&text);
    assert_eq!(json["summary"]["unused"], 2);
    assert!(json.get("column_lineage").is_none());
}

#[test]
fn tmsl_source_column_survives_a_model_rename_and_shared_query() {
    let dir = TempDir::new("source-column-bim");
    let path = dir.write("model.bim",&serde_json::json!({"model":{
        "expressions":[{"name":"Staging","kind":"m","expression":"let Q = #table({\"Original\"},{}) in Q"}],
        "tables":[{"name":"Sales","columns":[{"name":"Displayed","sourceColumn":"Final","dataType":"string"}],
            "partitions":[{"name":"p","source":{"type":"m","expression":"Table.RenameColumns(Staging, {{\"Original\",\"Final\"}})"}}]}]
    }}).to_string());
    let model = ripbi_core::ingest::semantic_model(&path)
        .expect("TMSL")
        .value;
    assert_eq!(
        model.tables[0].columns[0].source_column.as_deref(),
        Some("Final")
    );
    let traces = ripbi_core::m::lineage::traces(&model);
    assert_eq!(traces[0].origin.as_deref(), Some("Staging / Q"));
    assert_eq!(traces[0].source_column.as_deref(), Some("Original"));
    assert_eq!(
        traces[0].steps.last().expect("target").output.as_deref(),
        Some("Displayed")
    );
}
