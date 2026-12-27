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
    command
        .current_dir(dir)
        .env_remove("CLICOLOR_FORCE")
        .arg("similarity");
    command
}

fn four_models(dir: &Path) {
    model(
        dir,
        "base.bim",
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
        "changed.bim",
        &[
            ("First", "SUM(Sales[X])"),
            ("Duplicate", "SUM(Sales[X])"),
            ("Label", "\"yes\""),
        ],
    );
    model(dir, "other.bim", &[("Other", "42")]);
}

#[test]
fn normalization_renames_duplicates_and_literals_have_reproducible_scores() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    four_models(dir);
    let args = [
        "base.bim",
        "renamed.bim",
        "changed.bim",
        "other.bim",
        "base.bim",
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
        .args(["base.bim", "renamed.bim", "--verbose"])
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
fn verbose_pairs_keep_the_full_expression_inventory_and_ids() {
    let dir = tempfile::tempdir().unwrap();
    model(dir.path(), "a.bim", &[("First", "1"), ("Second", "2")]);
    model(dir.path(), "b.bim", &[("Renamed", "1"), ("Extra", "3")]);
    model(dir.path(), "c.bim", &[("Common", "1")]);
    let result = run(dir.path())
        .args(["-v", "a.bim", "b.bim", "c.bim"])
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

#[test]
fn matching_models_lead_with_the_result_and_hide_unchanged_measures() {
    let dir = tempfile::tempdir().unwrap();
    model(dir.path(), "current.bim", &[("Total", "SUM(Sales[X])")]);
    model(dir.path(), "copy.bim", &[("Total", "sum('sales'[x])")]);
    let result = run(dir.path())
        .args(["current.bim", "copy.bim", "--no-color"])
        .assert()
        .success()
        .stderr("");
    let text = std::str::from_utf8(&result.get_output().stdout).unwrap();
    assert!(
        text.starts_with("Model similarity  100.0%  ·  1/1 distinct formula shared\n"),
        "{text}"
    );
    assert!(
        text.contains("current.bim  1 table · 1 measure · 1 distinct formula"),
        "{text}"
    );
    assert!(
        text.contains("All compared measure names and formulas match."),
        "{text}"
    );
    assert!(!text.contains("E0") && !text.contains("Total"), "{text}");
}

#[test]
fn summary_ranks_pairs_and_explains_each_difference_once_across_models() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    four_models(dir);
    // Put the unrelated model first so the highest score must move.
    let args = ["other.bim", "base.bim", "renamed.bim", "changed.bim"];
    let result = run(dir).args(args).assert().success();
    run(dir)
        .args(args)
        .assert()
        .success()
        .stdout(result.get_output().stdout.clone());
    let text = std::str::from_utf8(&result.get_output().stdout).unwrap();
    assert!(text.contains("4 models · 6 pairs"), "{text}");
    assert!(
        text.contains("changed.bim  1 table · 3 measures · 2 distinct formulas"),
        "{text}"
    );
    let (_, details) = text.split_once("Formula overlap").unwrap();
    let expected = "
  100.0%  2/2  base.bim ↔ renamed.bim
   33.3%  1/3  base.bim ↔ changed.bim
   33.3%  1/3  renamed.bim ↔ changed.bim
    0.0%  0/3  other.bim ↔ base.bim
    0.0%  0/3  other.bim ↔ renamed.bim
    0.0%  0/3  other.bim ↔ changed.bim

Same name, different formulas (1)
  'Sales'[Label]  renamed.bim ↔ changed.bim

Same formula, different names (2)
  base.bim     'Sales'[Total]
  renamed.bim  'Sales'[Gross]
  changed.bim  'Sales'[Duplicate], 'Sales'[First]

  base.bim     'Sales'[Message]
  renamed.bim  'Sales'[Label]

Only in other.bim (1 formula)
  'Sales'[Other]
";
    assert!(details.contains(expected), "{text}");
    assert_eq!(text.matches("'Sales'[Other]").count(), 1);
    assert!(
        !text.contains("E0") && !text.contains("[0]") && !text.contains("SUM("),
        "{text}"
    );
}

#[test]
fn unique_formulas_group_duplicate_measures_and_disambiguate_file_names() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    fs::create_dir(dir.join("copy")).unwrap();
    model(
        dir,
        "sales.bim",
        &[("Common", "1"), ("Extra", "2"), ("Also", "2")],
    );
    model(dir, "copy/sales.bim", &[("Common", "1"), ("New", "3")]);
    let result = run(dir)
        .args(["sales.bim", "copy/sales.bim"])
        .assert()
        .success();
    let text = std::str::from_utf8(&result.get_output().stdout).unwrap();
    assert!(text.contains("1/3 distinct formulas shared"), "{text}");
    assert!(
        text.contains("Only in sales.bim (1 formula)\n  'Sales'[Also], 'Sales'[Extra]"),
        "{text}"
    );
    assert!(
        text.contains("Only in copy/sales.bim (1 formula)\n  'Sales'[New]"),
        "{text}"
    );
    assert!(!text.contains("Common"), "{text}");
}

#[test]
fn a_perfect_score_can_hide_swapped_formulas() {
    let dir = tempfile::tempdir().unwrap();
    model(dir.path(), "a.bim", &[("One", "1"), ("Two", "2")]);
    model(dir.path(), "b.bim", &[("One", "2"), ("Two", "1")]);
    run(dir.path())
        .args(["a.bim", "b.bim"])
        .assert()
        .success()
        .stdout(
            predicate::str::contains("100.0%")
                .and(predicate::str::contains(
                    "Same name, different formulas (2)",
                ))
                .and(predicate::str::contains("'Sales'[One]"))
                .and(predicate::str::contains("'Sales'[Two]"))
                .and(predicate::str::contains("All compared").not()),
        );
}

#[test]
fn empty_and_partial_summaries_do_not_claim_identical_models() {
    let dir = tempfile::tempdir().unwrap();
    model(dir.path(), "empty.bim", &[]);
    model(dir.path(), "one.bim", &[("One", "1")]);
    run(dir.path())
        .args(["empty.bim", "empty.bim"])
        .assert()
        .success()
        .stdout(predicate::str::contains("No score").and(predicate::str::contains("100.0%").not()));
    run(dir.path())
        .args(["empty.bim", "missing.bim", "one.bim"])
        .assert()
        .code(2)
        .stdout(
            predicate::str::contains("0.0%  ·  0/1")
                .and(predicate::str::contains("Only in one.bim")),
        )
        .stderr(predicate::str::contains("missing.bim"));
    run(dir.path())
        .args(["one.bim", "missing.bim"])
        .assert()
        .code(2)
        .stdout(predicate::str::contains("two readable models"));
}

#[test]
fn verbosity_and_color_leave_machine_records_alone() {
    let dir = tempfile::tempdir().unwrap();
    model(dir.path(), "a.bim", &[("One", "1")]);
    model(dir.path(), "b.bim", &[("Two", "1")]);
    let args = ["a.bim", "b.bim"];
    for mode in ["--plain", "--json"] {
        let plain = run(dir.path()).args(args).arg(mode).assert().success();
        run(dir.path())
            .env("CLICOLOR_FORCE", "1")
            .arg("--verbose")
            .arg(mode)
            .args(args)
            .assert()
            .success()
            .stdout(plain.get_output().stdout.clone())
            .stderr("");
    }
    run(dir.path())
        .args(args)
        .arg("-vq")
        .assert()
        .success()
        .stdout("")
        .stderr("");
    run(dir.path())
        .args(args)
        .env("CLICOLOR_FORCE", "1")
        .env_remove("NO_COLOR")
        .env("TERM", "xterm")
        .arg("--no-color")
        .assert()
        .success()
        .stdout(predicate::str::contains("\x1b").not());
}
