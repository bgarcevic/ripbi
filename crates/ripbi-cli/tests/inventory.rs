//! Exercise the public inventory contract through the binary, including discovery.
use assert_cmd::Command;
use predicates::prelude::*;
use serde_json::{Value, json};
use std::path::PathBuf;

fn inventory() -> Command {
    let mut cmd = Command::cargo_bin("ripbi").unwrap();
    cmd.arg("inventory").env("NO_COLOR", "1");
    cmd
}

fn mini() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/mini-pbip")
}

#[test]
fn discovery_lists_unused_declarations_and_respects_selectors() {
    inventory().current_dir(mini()).args(["--table","sales","--type","partition,measure","--type","table","--plain"])
        .assert().success()
        .stdout("table\ttable 'Sales'\tImport\nmeasure\t'Sales'[Legacy Total]\nmeasure\t'Sales'[Total]\npartition\tpartition 'Sales'[Sales]\tM\tImport\tImport\n")
        .stderr(predicate::str::contains("Mini.SemanticModel"));
    inventory()
        .arg(mini().join("Mini.pbip"))
        .arg("--summary")
        .assert()
        .success()
        .stdout(
            predicate::str::contains("6 objects").and(predicate::str::contains("Legacy").not()),
        );
}

#[test]
fn json_includes_mixed_modes_and_independent_relationship_directions_without_reports() {
    let dir = tempfile::tempdir().unwrap();
    let model = dir.path().join("orders.bim");
    std::fs::write(&model, json!({"model":{
        "defaultMode":"directQuery",
        "tables":[{"name":"Fact","partitions":[
            {"name":"Recent","source":{"type":"m","expression":"private query"}},
            {"name":"History","mode":"import","source":{"type":"m","expression":"1"}},
            {"name":"Archive","mode":"import","source":{"type":"m","expression":"1"}}]},
            {"name":"Dim"}],
        "relationships":[{"fromTable":"Fact","fromColumn":"Key","toTable":"Dim","toColumn":"ID",
            "isActive":false,"crossFilteringBehavior":"bothDirections","securityFilteringBehavior":"none",
            "relyOnReferentialIntegrity":true}]
    }}).to_string()).unwrap();
    std::fs::write(dir.path().join("ripbi.toml"), "target = 'orders.bim'\n").unwrap();
    let assertion = inventory()
        .current_dir(dir.path())
        .args(["--json", "--table", "FACT"])
        .assert()
        .success();
    let stdout = &assertion.get_output().stdout;
    let data: Value = serde_json::from_slice(stdout).unwrap();
    assert_eq!(data["schema_version"], 1);
    assert_eq!(data["default_mode"], "DirectQuery");
    assert_eq!(data["skips"], json!([]));
    let rows = data["objects"].as_array().unwrap();
    assert_eq!(rows.len(), 5);
    assert_eq!(rows[0]["storage_modes"], json!(["DirectQuery", "Import"]));
    assert_eq!(rows[3]["mode"], "Default");
    assert_eq!(rows[3]["effective_mode"], "DirectQuery");
    assert!(!data.to_string().contains("private query"));
    assert_eq!(
        rows[4],
        json!({
            "kind":"relationship","id":"relationship 'Fact'[Key] -> 'Dim'[ID]","table":"Fact",
            "from_table":"Fact","from_column":"Key","to_table":"Dim","to_column":"ID",
            "from_cardinality":"many","to_cardinality":"one","active":false,
            "cross_filter":"both","security_filter":"none","rely_on_referential_integrity":true
        })
    );
    inventory()
        .arg("--model")
        .arg(&model)
        .assert()
        .success()
        .stdout(
            predicate::str::contains("Default → DirectQuery")
                .and(predicate::str::contains("RLS none")),
        );
    inventory()
        .arg(&model)
        .args(["--type", "relationship", "--plain"])
        .assert()
        .success()
        .stdout(
            "relationship\trelationship 'Fact'[Key] -> 'Dim'[ID]\tfalse\t*\t1\tboth\tnone\ttrue\n",
        );
    inventory()
        .arg(&model)
        .args(["--table", "Dim", "--type", "relationship", "--plain"])
        .assert()
        .success()
        .stdout("");
}

#[test]
fn errors_are_actionable_and_quiet_suppresses_runtime_output() {
    inventory()
        .arg(mini())
        .args(["--table", "Typo"])
        .assert()
        .code(2)
        .stdout("")
        .stderr(predicate::str::contains("--type table"));
    inventory()
        .arg(mini())
        .args(["--type", "measur"])
        .assert()
        .code(2)
        .stdout("")
        .stderr(predicate::str::contains("measure"));
    inventory()
        .args(["--json", "--plain"])
        .assert()
        .code(2)
        .stdout("");
    inventory()
        .arg(mini())
        .arg("-q")
        .assert()
        .success()
        .stdout("")
        .stderr("");
    inventory()
        .args(["missing.bim", "-q"])
        .assert()
        .code(2)
        .stdout("")
        .stderr("");
}
