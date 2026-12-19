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

fn card_paths(dir: &TempDir) -> serde_json::Value {
    let (code, text, err) = run_deps(
        &DepsArgs {
            visual: Some("V1".into()),
            json: true,
            ..Default::default()
        },
        &dir.0,
        "",
    );
    assert_eq!(code, 0, "{err}");
    json_payload(&text)["column_lineage"].clone()
}

#[test]
fn relationship_keys_do_not_invent_visual_field_paths() {
    let dir = fixture(false);
    dir.write(
        "Mini.SemanticModel/definition/tables/Customer.tmdl",
        concat!(
            "table Customer\n",
            "\tcolumn Id\n\t\tdataType: double\n\t\tsourceColumn: Id\n",
            "\n\tpartition Customer = m\n",
            "\t\tsource = Sql.Database(\"host\",\"DB\"){[Schema=\"dbo\",Item=\"Customer\"]}[Data]\n",
        ),
    );
    let model = "Mini.SemanticModel/definition/model.tmdl";
    let original = std::fs::read_to_string(dir.0.join(model)).expect("fixture");
    dir.write(model, &format!("{original}\nref table Customer\n"));
    for active in [false, true] {
        dir.write(
            "Mini.SemanticModel/definition/relationships.tmdl",
            &format!(
                "relationship salesCustomer\n\tisActive: {active}\n\tfromColumn: Sales.Legacy\n\ttoColumn: Customer.Id\n"
            ),
        );
        // A structural impact search connects both keys to the Sales table.
        // The card reads only Sales[Total], whose sole input is Sales[Amount].
        let rows = card_paths(&dir);
        assert_eq!(rows.as_array().expect("rows").len(), 1, "{rows}");
        assert_eq!(rows[0]["model_column"], "'Sales'[Amount]");
        let (_, text, _) = run_scan(
            &ScanArgs {
                json: true,
                ..Default::default()
            },
            &dir.0,
            "",
        );
        let unused = json_payload(&text)["unused"]
            .as_array()
            .expect("findings")
            .iter()
            .any(|f| f["id"] == "'Sales'[Legacy]");
        assert_eq!(unused, !active, "active keys are retained independently");

        let (code, text, err) = run_deps(
            &DepsArgs {
                object: Some("'Sales'[Legacy]".into()),
                impact: true,
                json: true,
                ..Default::default()
            },
            &dir.0,
            "",
        );
        assert_eq!(code, 0, "{err}");
        assert!(
            json_payload(&text)["bindings"]
                .as_array()
                .expect("impact")
                .iter()
                .any(|b| b["visual"] == "V1"),
            "general impact still includes structural connections"
        );
    }

    // Reading the key in DAX creates a real route even if its relationship
    // also appears in the impact graph.
    let sales = "Mini.SemanticModel/definition/tables/Sales.tmdl";
    let original = std::fs::read_to_string(dir.0.join(sales)).expect("fixture");
    dir.write(
        sales,
        &original.replace("SUM('Sales'[Amount])", "SUM('Sales'[Legacy])"),
    );
    let rows = card_paths(&dir);
    assert_eq!(rows.as_array().expect("rows").len(), 1);
    assert_eq!(
        rows[0]["visuals"][0]["path"],
        serde_json::json!(["'Sales'[Legacy]", "'Sales'[Total]"])
    );
}

#[test]
fn column_lineage_separates_table_designations_from_field_uses() {
    let dir = fixture(false);
    let path = "Mini.SemanticModel/definition/tables/Sales.tmdl";
    let original = std::fs::read_to_string(dir.0.join(path)).expect("fixture");
    for designation in ["isKey", "isDefaultLabel"] {
        dir.write(
            path,
            &original.replace(
                "column Legacy",
                &format!("column Legacy\n\t\t{designation}"),
            ),
        );
        let rows = card_paths(&dir);
        assert_eq!(rows.as_array().expect("rows").len(), 1, "{designation}");
        assert_eq!(rows[0]["model_column"], "'Sales'[Amount]");
    }

    dir.write(
        path,
        &original.replace("column Amount", "column Amount\n\t\tsortByColumn: Legacy"),
    );
    let rows = card_paths(&dir);
    assert!(
        rows.as_array().expect("rows").iter().any(|row| {
            row["visuals"][0]["path"]
                == serde_json::json!(["'Sales'[Legacy]", "'Sales'[Amount]", "'Sales'[Total]"])
        }),
        "{rows}"
    );
}
