//! Verify the score independently from the per-model evidence.
use std::{collections::BTreeSet, fs, path::Path};

use assert_cmd::Command;
use predicates::prelude::*;
use serde_json::{Value, json};

fn model(dir: &Path, file: &str, formulas: &[(&str, &str)]) {
    let measures: Vec<_> = formulas
        .iter()
        .map(|(name, expression)| json!({ "name":name, "expression":expression }))
        .collect();
    fs::write(
        dir.join(file),
        json!({"model":{"tables":[{"name":"Sales","measures":measures}]}}).to_string(),
    )
    .unwrap();
}

fn run(dir: &Path) -> Command {
    let mut command = Command::cargo_bin("ripbi").unwrap();
    command.current_dir(dir).arg("similarity");
    command
}

#[test]
fn normalization_renames_duplicates_and_literals_have_reproducible_scores() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    model(
        dir,
        "a.bim",
        &[("Total", "SUM(Sales[X])"), ("Message", "\"Yes\"")],
    );
    model(
        dir,
        "renamed.bim",
        &[
            ("Gross", "sum ( 'sales'[x] ) // same"),
            ("Label", "\"Yes\""),
        ],
    );
    model(
        dir,
        "part.bim",
        &[
            ("First", "SUM(Sales[X])"),
            ("Duplicate", "SUM(Sales[X])"),
            ("B", "\"yes\""),
        ],
    );
    model(dir, "other.bim", &[("Other", "42")]);
    let args = [
        "a.bim",
        "renamed.bim",
        "part.bim",
        "other.bim",
        "a.bim",
        "--json",
    ];
    let result = run(dir).args(args).assert().success();
    let bytes = &result.get_output().stdout;
    run(dir).args(args).assert().success().stdout(bytes.clone());
    let data: Value = serde_json::from_slice(bytes).unwrap();
    assert_eq!(data["schema_version"], 1);
    let pairs = data["pairs"].as_array().unwrap();
    assert_eq!(pairs.len(), 10);
    assert_eq!(pairs[0]["score"], 1.0);
    assert_eq!(pairs[1]["score"], 1.0 / 3.0);
    assert_eq!(pairs[2]["score"], 0.0);
    assert_eq!(pairs[3]["score"], 1.0);
    assert_eq!(data["models"][2]["measures"], 3);
    assert_eq!(
        data["models"][2]["groups"]["0"],
        json!(["'Sales'[Duplicate]", "'Sales'[First]"])
    );
    for pair in pairs {
        let keys = |side: &str| {
            data["models"][pair[side].as_u64().unwrap() as usize]["groups"]
                .as_object()
                .unwrap()
                .keys()
                .map(|id| id.parse::<usize>().unwrap())
                .collect::<BTreeSet<_>>()
        };
        let (a, b) = (keys("left"), keys("right"));
        assert_eq!(
            pair["matched"],
            json!(a.intersection(&b).collect::<Vec<_>>())
        );
        assert_eq!(pair["union"], a.union(&b).count());
    }
    run(dir)
        .args(["a.bim", "renamed.bim"])
        .assert()
        .success()
        .stdout(
            predicate::str::contains("100.0%  (2/2 shared)")
                .and(predicate::str::contains("'Sales'[Total] ↔ 'Sales'[Gross]")),
        );
}

#[test]
fn empty_and_unreadable_inputs_are_distinguishable() {
    let dir = tempfile::tempdir().unwrap();
    model(dir.path(), "empty.bim", &[]);
    let args = ["empty.bim", "bad.bim", "empty.bim"];
    let result = run(dir.path()).args(args).arg("--json").assert().code(2);
    let data: Value = serde_json::from_slice(&result.get_output().stdout).unwrap();
    assert_eq!(
        data["pairs"],
        json!([{"left":0,"right":2,"matched":[],"union":0,"score":null}])
    );
    assert!(
        data["models"][1]["error"]
            .as_str()
            .unwrap()
            .contains("bad.bim")
    );
    run(dir.path())
        .args(args)
        .arg("-q")
        .assert()
        .code(2)
        .stdout("")
        .stderr("");
    run(dir.path())
        .args(["empty.bim", "empty.bim", "--plain"])
        .assert()
        .success()
        .stdout(predicate::str::contains("pair\t0\t1\t0\t0"));
    run(dir.path()).arg("empty.bim").assert().code(2);
}

#[test]
fn human_pairs_point_to_formulas_found_in_only_one_model() {
    let dir = tempfile::tempdir().unwrap();
    model(dir.path(), "a.bim", &[("First", "1"), ("Second", "2")]);
    model(dir.path(), "b.bim", &[("Renamed", "1"), ("Extra", "3")]);
    model(dir.path(), "c.bim", &[("Common", "1")]);
    let result = run(dir.path())
        .args(["a.bim", "b.bim", "c.bim"])
        .assert()
        .success();
    let text = std::str::from_utf8(&result.get_output().stdout).unwrap();
    assert!(
        text.contains("1 table, 1 measure, 1 distinct expression\n"),
        "{text}"
    );
    assert!(
        text.contains("1 table, 2 measures, 2 distinct expressions\n"),
        "{text}"
    );
    assert!(text.contains("  Only [0]  E1\n  Only [1]  E2\n"), "{text}");
    assert!(!text.contains("Only [2]"), "{text}");
}
