use std::path::PathBuf;

use ripbi_core::graph::DependencyGraph;
use ripbi_core::ingest::report;
use ripbi_core::ingest::semantic_model;

#[test]
fn golden_tmsl_matches_tmdl() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let tmdl = semantic_model(&root.join("tmdl/golden/Mini.SemanticModel")).unwrap();
    let mut tmsl = semantic_model(&root.join("tmsl/golden/model.bim")).unwrap();
    // A bare model.bim has no database name; the PBIP item's .platform names it.
    tmsl.value.name = tmdl.value.name.clone();
    assert_eq!(tmsl.value, tmdl.value);
    assert!(tmsl.skips.is_empty(), "{:#?}", tmsl.skips);

    let report = report(&root.join("pbir/golden/Mini.Report")).unwrap().value;
    let from_tmdl = DependencyGraph::build(&tmdl.value, &[&report]);
    let from_tmsl = DependencyGraph::build(&tmsl.value, &[&report]);
    assert_eq!(from_tmsl.unused_objects(), from_tmdl.unused_objects());
}

#[test]
fn dynamic_m_parameter_binding_matches_tmdl() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let tmdl =
        semantic_model(&root.join("tmdl/dynamic-m-parameters/DynamicMParameters.SemanticModel"))
            .unwrap();
    let tmsl = semantic_model(&root.join("tmsl/dynamic-m-parameters/model.bim")).unwrap();
    assert_eq!(tmsl.value.expressions, tmdl.value.expressions);
    assert_eq!(tmsl.value.tables, tmdl.value.tables);
}

#[test]
fn calendar_category_comes_from_the_unit_and_its_primary_column() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("model.bim");
    let source = serde_json::json!({"model":{"tables":[{
        "name":"FiscalTable","calendars":[{
            "name":"Fiscal","calendarColumnGroups":[
                {"primaryColumn":"WeekKey","timeUnit":"weekOfYear","associatedColumns":["Label"]},
                {"timeUnit":"year","associatedColumns":["YearLabel"]},
                {"columns":["Date"]}
            ]
        }]
    }]}});
    std::fs::write(&path, source.to_string()).unwrap();
    let parsed = semantic_model(&path).unwrap();
    let cal = &parsed.value.tables[0].calendars[0];
    assert_eq!(cal.primary_time_units, ["weekOfYear"]);
    assert_eq!(cal.columns, ["WeekKey", "Label", "YearLabel", "Date"]);
}

#[test]
fn tmdl_and_model_bim_read_column_designations_and_the_polling_measure() {
    let tmdl = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/where-used/Refresh.SemanticModel");
    let dir = tempfile::tempdir().unwrap();
    let bim = dir.path().join("model.bim");
    let source = serde_json::json!({"model":{"tables":[{
        "name":"Orders",
        "columns":[{"name":"OrderID","isKey":true},{"name":"Caption","isDefaultLabel":true},
                   {"name":"Control","isKey":false,"isDefaultLabel":false}],
        "measures":[{"name":"Poll","expression":"1","extendedProperties":[{
            "name":"ChangeDetectionMetadata","type":"json","value":{"version":0,"refreshInterval":"PT5S"}
        }]}]
    }]}});
    std::fs::write(&bim, source.to_string()).unwrap();
    for path in [tmdl, bim] {
        let parsed = semantic_model(&path).unwrap();
        assert!(parsed.skips.is_empty(), "{:?}", parsed.skips);
        let table = parsed
            .value
            .tables
            .iter()
            .find(|t| t.name == "Orders")
            .unwrap();
        for (name, flags) in [
            ("OrderID", (true, false)),
            ("Caption", (false, true)),
            ("Control", (false, false)),
        ] {
            let column = table.columns.iter().find(|c| c.name == name).unwrap();
            assert_eq!((column.is_key, column.is_default_label), flags);
        }
        assert!(
            table
                .measures
                .iter()
                .find(|m| m.name == "Poll")
                .unwrap()
                .is_change_detection_measure
        );
    }
}
