use super::*;
use serde_json::{Value, json};
use std::fs;

fn parsed(model: Value) -> TabularDatabase {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("model.bim");
    fs::write(&path, json!({"name":"Test","model":model}).to_string()).unwrap();
    crate::ingest::semantic_model_for_lint(&path).unwrap().value
}

fn result(db: &TabularDatabase, id: &str) -> Evaluation {
    let rule = catalog().into_iter().find(|r| r.id == id).unwrap();
    evaluate(&rule, db)
}

#[test]
fn microsoft_structural_rules_match_only_the_relevant_owners() {
    let months = ["Jan", "Feb", "Mar", "Apr", "May", "June"]
        .map(|name| json!({"name":name,"dataType":"double","type":"calculated","expression":"1"}));
    let db = parsed(json!({
        "defaultPowerBIDataSourceVersion":"powerBI_V3",
        "dataSources":[{"name":"DW","type":"structured"},{"name":"Unused","type":"provider"}],
        "perspectives":[{"name":"Empty"},{"name":"Sales view","tables":[{"name":"Sales"}]}],
        "roles":[{"name":"Readers","tablePermissions":[{"name":"Dim","filterExpression":"UPPER(USERPRINCIPALNAME()) = [Email]"}]}, {"name":"Populated","members":[{"memberName":"U"}]}],
        "tables":[
            {"name":"Sales","columns":[{"name":"FK","dataType":"string"}],"partitions":[{"name":"Sales extract","mode":"directQuery","source":{"type":"query","dataSource":"DW","query":"SELECT 1"}}],"measures":[{"name":"Activate","expression":"CALCULATE(1, USERELATIONSHIP(Sales[FK], Dim[PK]))"}],"annotations":[{"name":"Vertipaq_RowCount","value":"25000001"}]},
            {"name":"Dim","columns":[{"name":"PK","dataType":"int64"}],"partitions":[{"name":"Dim","source":{"type":"m","expression":"Table.Group(Source,{})"}}]},
            {"name":"Products","columns":[{"name":"Key","dataType":"int64"}]},
            {"name":"Calendar","columns":[{"name":"Key","dataType":"dateTime"}]},
            {"name":"LocalDateTable_example","partitions":[{"name":"Copy","source":{"type":"calculated","expression":"CALENDARAUTO()"}}]},
            {"name":"Monthly","columns":months}
        ],
        "relationships":[
            {"name":"r1","fromTable":"Sales","fromColumn":"FK","toTable":"Dim","toColumn":"PK","fromCardinality":"many","toCardinality":"many","crossFilteringBehavior":"bothDirections","isActive":false,"annotations":[{"name":"Vertipaq_RIViolationInvalidRows","value":"2"},{"name":"BestPracticeAnalyzer_IgnoreRules","value":"{\"RuleIDs\":[\"RELATIONSHIP_COLUMNS_SAME_DATA_TYPE\"]}"}]},
            {"name":"r2","fromTable":"Dim","fromColumn":"PK","toTable":"Products","toColumn":"Key","isActive":false}
        ]
    }));
    for (id, owners) in [
        ("LARGE_TABLES_SHOULD_BE_PARTITIONED", 1),
        ("SNOWFLAKE_SCHEMA_ARCHITECTURE", 1),
        ("MODEL_SHOULD_HAVE_A_DATE_TABLE", 1),
        ("DATE/CALENDAR_TABLES_SHOULD_BE_MARKED_AS_A_DATE_TABLE", 2),
        ("REMOVE_AUTO-DATE_TABLE", 1),
        (
            "AVOID_EXCESSIVE_BI-DIRECTIONAL_OR_MANY-TO-MANY_RELATIONSHIPS",
            1,
        ),
        ("LIMIT_ROW_LEVEL_SECURITY_(RLS)_LOGIC", 1),
        ("MODEL_USING_DIRECT_QUERY_AND_NO_AGGREGATIONS", 1),
        ("MINIMIZE_POWER_QUERY_TRANSFORMATIONS", 1),
        (
            "AVOID_USING_MANY-TO-MANY_RELATIONSHIPS_ON_TABLES_USED_FOR_DYNAMIC_ROW_LEVEL_SECURITY",
            1,
        ),
        ("UNPIVOT_PIVOTED_(MONTH)_DATA", 1),
        ("MANY-TO-MANY_RELATIONSHIPS_SHOULD_BE_SINGLE-DIRECTION", 1),
        ("REDUCE_USAGE_OF_CALCULATED_TABLES", 1),
        ("REDUCE_NUMBER_OF_CALCULATED_COLUMNS", 1),
        (
            "CHECK_IF_BI-DIRECTIONAL_AND_MANY-TO-MANY_RELATIONSHIPS_ARE_VALID",
            1,
        ),
        ("CHECK_IF_DYNAMIC_ROW_LEVEL_SECURITY_(RLS)_IS_NECESSARY", 1),
        ("INACTIVE_RELATIONSHIPS_THAT_ARE_NEVER_ACTIVATED", 1),
        ("AVOID_STRUCTURED_DATA_SOURCES_WITH_PROVIDER_PARTITIONS", 1),
        (
            "AVOID_THE_USERELATIONSHIP_FUNCTION_AND_RLS_AGAINST_THE_SAME_TABLE",
            1,
        ),
        ("RELATIONSHIP_COLUMNS_SAME_DATA_TYPE", 1),
        ("FIX_REFERENTIAL_INTEGRITY_VIOLATIONS", 1),
        ("REMOVE_DATA_SOURCES_NOT_REFERENCED_BY_ANY_PARTITIONS", 1),
        ("REMOVE_ROLES_WITH_NO_MEMBERS", 1),
        ("ENSURE_TABLES_HAVE_RELATIONSHIPS", 3),
        ("PERSPECTIVES_WITH_NO_OBJECTS", 1),
        (
            "PARTITION_NAME_SHOULD_MATCH_TABLE_NAME_FOR_SINGLE_PARTITION_TABLES",
            1,
        ),
    ] {
        assert_eq!(result(&db, id).findings.len(), owners, "{id}");
    }
    assert_eq!(
        result(&db, "RELATIONSHIP_COLUMNS_SAME_DATA_TYPE").findings[0].suppressions,
        ["object annotation"]
    );
    assert_eq!(
        result(&db, "INACTIVE_RELATIONSHIPS_THAT_ARE_NEVER_ACTIVATED").findings[0].owner,
        Owner::Model(ObjectId::Relationship {
            from_table: NameKey::new("Dim"),
            from_column: NameKey::new("PK"),
            to_table: NameKey::new("Products"),
            to_column: NameKey::new("Key")
        })
    );
}

#[test]
fn unknown_relationship_settings_and_statistics_are_not_observed_zeros() {
    let db = parsed(
        json!({"tables":[{"name":"A","columns":[{"name":"x"}]},{"name":"B","columns":[{"name":"y"}]}],"relationships":[{"name":"r","fromTable":"A","fromColumn":"x","toTable":"B","toColumn":"y","crossFilteringBehavior":17,"toCardinality":"many"}]}),
    );
    for id in [
        "MANY-TO-MANY_RELATIONSHIPS_SHOULD_BE_SINGLE-DIRECTION",
        "RELATIONSHIP_COLUMNS_SAME_DATA_TYPE",
        "FIX_REFERENTIAL_INTEGRITY_VIOLATIONS",
    ] {
        let r = result(&db, id);
        assert!(r.findings.is_empty(), "{id}");
        assert_eq!(
            (r.status, r.unknown),
            (CoverageStatus::Incomplete, 1),
            "{id}"
        );
    }
    let ratio = result(
        &db,
        "AVOID_EXCESSIVE_BI-DIRECTIONAL_OR_MANY-TO-MANY_RELATIONSHIPS",
    );
    assert_eq!(
        ratio.findings.len(),
        1,
        "a confirmed many-to-many link alone decides this ratio"
    );
}

#[test]
fn statistics_and_ratio_thresholds_are_strict() {
    let mut links = vec![];
    for i in 0..10 {
        links.push(json!({"name":format!("r{i}"),"fromTable":"A","fromColumn":format!("x{i}"),"toTable":"B","toColumn":"y","crossFilteringBehavior":if i<3 {"bothDirections"} else {"oneDirection"}}));
    }
    let db = parsed(
        json!({"relationships":links,"tables":[{"name":"A","annotations":[{"name":"Vertipaq_RowCount","value":"25000000"}],"partitions":[{"name":"A","source":{"type":"m","expression":"Source"}}]}]}),
    );
    for id in [
        "AVOID_EXCESSIVE_BI-DIRECTIONAL_OR_MANY-TO-MANY_RELATIONSHIPS",
        "LARGE_TABLES_SHOULD_BE_PARTITIONED",
    ] {
        let r = result(&db, id);
        assert!(r.findings.is_empty(), "{id}");
        assert_eq!(r.status, CoverageStatus::Evaluated);
    }
}

#[test]
fn malformed_tom_collections_keep_their_valid_owners_and_report_unreadable_entries() {
    let model = parsed(json!({
        "roles": [{"name":"Readers","tablePermissions":[{}]}, null, {"name":27}],
        "perspectives": {},
        "dataSources": "unreadable"
    }));
    for (id, checked, unknown) in [
        ("REMOVE_ROLES_WITH_NO_MEMBERS", 1, 2),
        (
            "CHECK_IF_DYNAMIC_ROW_LEVEL_SECURITY_(RLS)_IS_NECESSARY",
            0,
            3,
        ),
        ("PERSPECTIVES_WITH_NO_OBJECTS", 0, 1),
        ("REMOVE_DATA_SOURCES_NOT_REFERENCED_BY_ANY_PARTITIONS", 0, 1),
    ] {
        let r = result(&model, id);
        assert_eq!(
            (r.status, r.checked, r.unknown),
            (CoverageStatus::Incomplete, checked, unknown),
            "{id}"
        );
        let absent = result(&parsed(json!({})), id);
        assert_eq!(
            (absent.status, absent.checked, absent.unknown),
            (CoverageStatus::Evaluated, 0, 0),
            "{id}"
        );
    }
}

#[test]
fn direct_query_resolves_inheritance_without_treating_unknown_modes_as_import() {
    let mut db = parsed(json!({
        "defaultMode":"directQuery",
        "tables":[{"name":"Sales","partitions":[
            {"name":"Future","mode":"future","source":{"type":"m","expression":"1"}},
            {"name":"Inherited","source":{"type":"m","expression":"2"}}
        ]}]
    }));
    assert_eq!(direct_query(&db), Some(true));
    db.default_mode = crate::PartitionMode::Import;
    assert_eq!(direct_query(&db), None);
    db.tables[0].partitions.remove(0);
    assert_eq!(direct_query(&db), Some(false));
}
