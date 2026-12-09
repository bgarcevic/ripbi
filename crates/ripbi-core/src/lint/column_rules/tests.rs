use super::*;
use crate::ingest;
use serde_json::{Value, json};

fn fixture() -> TabularDatabase {
    let mut columns = vec![
        json!({"name":"Neutral","dataType":"string","sourceColumn":"Neutral"}),
        json!({"name":"Amount","dataType":"double","sourceColumn":"Amount","summarizeBy":"sum"}),
        json!({"name":"IsActive","dataType":"int64","sourceColumn":"Active"}),
        json!({"name":"Order Date","dataType":"dateTime","sourceColumn":"Date"}),
        json!({"name":"Order Month","dataType":"dateTime","sourceColumn":"Date"}),
        json!({"name":"Month Name","dataType":"string","sourceColumn":"Month"}),
        json!({"name":"City","dataType":"string","sourceColumn":"City"}),
        json!({"name":"Hidden","isHidden":true,"dataType":"string","sourceColumn":"H"}),
        json!({"name":"Dim ID","dataType":"int64","sourceColumn":"Key"}),
        json!({"name":"Shared Name","dataType":"string","sourceColumn":"Name"}),
        json!({"name":"No Source","dataType":"string","sourceColumn":" "}),
        json!({"name":"Required Sort","dataType":"int64","sourceColumn":"Sort","isAvailableInMdx":false}),
        json!({"name":"Sorted","dataType":"string","sourceColumn":"Name","sortByColumn":"Required Sort"}),
        json!({"name":"Lookup","type":"calculated","dataType":"string","expression":"RELATED(Dim[ID])"}),
        json!({"name":"Literal","type":"calculated","dataType":"string","expression":"\"RELATED(Dim[ID])\""}),
    ];
    for c in &mut columns {
        let stats = if c["name"] == "Dim ID" {
            [100_001, 500_001, 1]
        } else {
            [100_000, 500_000, 0]
        };
        c["annotations"] = json!([{"name":"Vertipaq_Cardinality","value":stats[0].to_string()},{"name":"LongLengthRowCount","value":stats[1].to_string()},{"name":"DateTimeWithHourMinSec","value":stats[2].to_string()}]);
    }
    let bim = json!({"model":{"tables":[
        {"name":"Sales","columns":columns,"measures":[{"name":"Total","expression":"SUM('Sales'[Amount])"}]},
        {"name":"Dim","columns":[{"name":"ID","dataType":"string","sourceColumn":"ID"},{"name":"Shared Name","dataType":"string","sourceColumn":"Name"}]}
    ],"relationships":[{"name":"Keys","fromTable":"Sales","fromColumn":"Dim ID","toTable":"Dim","toColumn":"ID","crossFilteringBehavior":"bothDirections"}]}});
    from_bim(&bim)
}

fn from_bim(bim: &Value) -> TabularDatabase {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("model.bim");
    std::fs::write(&path, bim.to_string()).unwrap();
    ingest::semantic_model_for_lint(&path).unwrap().value
}

#[test]
fn each_column_rule_distinguishes_its_authored_match_from_a_known_nonmatch() {
    let db = fixture();
    let rules = catalog();
    let checks = [
        ("AVOID_FLOATING_POINT_DATA_TYPES", "Sales", "Amount"),
        (
            "ISAVAILABLEINMDX_FALSE_NONATTRIBUTE_COLUMNS",
            "Sales",
            "Hidden",
        ),
        (
            "AVOID_BI-DIRECTIONAL_RELATIONSHIPS_AGAINST_HIGH-CARDINALITY_COLUMNS",
            "Sales",
            "Dim ID",
        ),
        (
            "REDUCE_USAGE_OF_LONG-LENGTH_COLUMNS_WITH_HIGH_CARDINALITY",
            "Sales",
            "Dim ID",
        ),
        ("SPLIT_DATE_AND_TIME", "Sales", "Dim ID"),
        (
            "REDUCE_USAGE_OF_CALCULATED_COLUMNS_THAT_USE_THE_RELATED_FUNCTION",
            "Sales",
            "Lookup",
        ),
        (
            "REMOVE_REDUNDANT_COLUMNS_IN_RELATED_TABLES",
            "Sales",
            "Shared Name",
        ),
        (
            "DATA_COLUMNS_MUST_HAVE_A_SOURCE_COLUMN",
            "Sales",
            "No Source",
        ),
        (
            "SET_ISAVAILABLEINMDX_TO_TRUE_ON_NECESSARY_COLUMNS",
            "Sales",
            "Required Sort",
        ),
        ("UNNECESSARY_COLUMNS", "Sales", "Hidden"),
        (
            "FORMAT_FLAG_COLUMNS_AS_YES/NO_VALUE_STRINGS",
            "Sales",
            "IsActive",
        ),
        ("DATECOLUMN_FORMATSTRING", "Sales", "Order Date"),
        ("MONTHCOLUMN_FORMATSTRING", "Sales", "Order Month"),
        ("NUMERIC_COLUMN_SUMMARIZE_BY", "Sales", "Amount"),
        (
            "RELATIONSHIP_COLUMNS_SHOULD_BE_OF_INTEGER_DATA_TYPE",
            "Dim",
            "ID",
        ),
        ("ADD_DATA_CATEGORY_FOR_COLUMNS", "Sales", "City"),
        ("HIDE_FOREIGN_KEYS", "Sales", "Dim ID"),
        ("MARK_PRIMARY_KEYS", "Dim", "ID"),
        ("HIDE_FACT_TABLE_COLUMNS", "Sales", "Amount"),
        ("MONTH_(AS_A_STRING)_MUST_BE_SORTED", "Sales", "Month Name"),
    ];
    assert_eq!(checks.len(), rules.len());
    for (id, table, column) in checks {
        let rule = rules.iter().find(|r| r.id == id).unwrap();
        let result = super::super::evaluate_model(rule, &db);
        let owners: Vec<_> = result.findings.iter().map(|f| &f.owner).collect();
        assert!(
            owners.contains(&&super::super::Owner::Model(column_id(table, column))),
            "{id}: {owners:?}"
        );
        let negative = if id == "REDUCE_USAGE_OF_CALCULATED_COLUMNS_THAT_USE_THE_RELATED_FUNCTION" {
            "Literal"
        } else {
            "Neutral"
        };
        assert!(
            !owners.contains(&&super::super::Owner::Model(column_id("Sales", negative))),
            "{id}: {owners:?}"
        );
    }
}

#[test]
fn incomplete_statistics_do_not_report_violations_and_column_annotations_are_exact() {
    let id = "AVOID_FLOATING_POINT_DATA_TYPES";
    let db = from_bim(
        &json!({"model":{"tables":[{"name":"Sales","columns":[{"name":"A","dataType":"double","annotations":[{"name":"BestPracticeAnalyzer_IgnoreRules","value":json!({"RuleIDs":[id]}).to_string()}]},{"name":"B","dataType":"double"}]}]}}),
    );
    let rules = catalog();
    let threshold = rules
        .iter()
        .find(|r| r.id == "REDUCE_USAGE_OF_LONG-LENGTH_COLUMNS_WITH_HIGH_CARDINALITY")
        .unwrap();
    let result = evaluate(threshold, &db);
    assert_eq!(result.status, CoverageStatus::Incomplete);
    assert_eq!(result.unknown, 2);
    assert!(result.findings.is_empty());
    let matched = evaluate(rules.iter().find(|r| r.id == id).unwrap(), &db);
    assert_eq!(matched.findings.len(), 2);
    assert_eq!(matched.findings[0].suppressions, ["object annotation"]);
    assert!(matched.findings[1].suppressions.is_empty());
}

#[test]
fn udf_iterator_references_and_security_keep_hidden_columns_in_use() {
    let db = from_bim(&json!({"model":{
        "functions":[{"name":"Cost.Fee","expression":"SUMX('Sales', COALESCE([Fee], 0))"}],
        "tables":[{"name":"Sales","columns":[{"name":"Fee","isHidden":true},{"name":"RoleOnly","isHidden":true}]},
                  {"name":"Other","columns":[{"name":"Fee","isHidden":true}]}],
        "roles":[{"name":"Reader","tablePermissions":[{"name":"Sales","columnPermissions":[{"name":"RoleOnly","metadataPermission":"none"}]}]}]
    }}));
    let rules = catalog();
    let rule = rules
        .iter()
        .find(|r| r.id == "UNNECESSARY_COLUMNS")
        .unwrap();
    let result = evaluate(rule, &db);
    assert_eq!(
        result
            .findings
            .iter()
            .map(|f| f.owner.to_string())
            .collect::<Vec<_>>(),
        ["'Other'[Fee]"]
    );
}

#[test]
fn an_unreadable_dax_expression_cannot_establish_a_hidden_column_is_unused() {
    let db = from_bim(&json!({"model":{"tables":[{"name":"Sales",
        "columns":[{"name":"Candidate","isHidden":true}],
        "measures":[{"name":"Unparsed","expression":42}]
    }]}}));
    let rules = catalog();
    let rule = rules
        .iter()
        .find(|r| r.id == "UNNECESSARY_COLUMNS")
        .unwrap();
    let result = evaluate(rule, &db);
    assert_eq!(result.status, CoverageStatus::Incomplete);
    assert!(result.findings.is_empty());
}
