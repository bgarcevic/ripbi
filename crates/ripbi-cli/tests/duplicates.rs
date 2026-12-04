//! Lint owns the duplicate review. Scan retains its advisory machine-readable records.

#[expect(dead_code, reason = "other test binaries use these helpers")]
mod common;

use ripbi_cli::cli::ScanArgs;

use common::{TempDir, json_payload, mini_pbip, run_scan};

/// The mini project plus `Total Copy`, which repeats `Total` with different
/// layout, casing, quoting, and a comment.
fn project(name: &str) -> TempDir {
    let temp = TempDir::new(name);
    temp.copy_tree(&mini_pbip());
    let table = temp
        .0
        .join("Mini.SemanticModel/definition/tables/Sales.tmdl");
    let source = std::fs::read_to_string(&table).expect("read table");
    std::fs::write(
        &table,
        source.replace(
            "column Amount",
            "measure 'Total Copy' = sum ( Sales[AMOUNT] ) -- same thing\n\n\tcolumn Amount",
        ),
    )
    .expect("add the duplicate");
    temp
}

fn args(temp: &TempDir) -> ScanArgs {
    ScanArgs {
        path: Some(temp.0.join("Mini.pbip")),
        ..ScanArgs::default()
    }
}

#[test]
fn lint_groups_the_measures_and_scan_has_no_second_review_section() {
    let temp = project("duplicates-human");
    let markdown = temp.0.join("scan.md");
    for summary in [false, true] {
        let (_, stdout, _) = run_scan(
            &ScanArgs {
                summary,
                markdown_file: Some(markdown.clone()),
                ..args(&temp)
            },
            &temp.0,
            "",
        );
        assert!(!stdout.contains("Duplicate measures"), "{stdout}");
        assert!(
            !std::fs::read_to_string(&markdown)
                .unwrap()
                .contains("Duplicate measures")
        );
    }

    let lint = |flags: &[&str]| {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripbi"))
            .current_dir(&temp.0)
            .env("RIPBI_NO_UPDATE_CHECK", "1")
            .args(["lint", "Mini.pbip", "--no-user-config", "--no-color"])
            .args(flags)
            .output()
            .unwrap();
        assert_eq!(
            output.status.code(),
            Some(1),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    };
    let human = lint(&[]);
    assert_eq!(human.matches("Duplicate measures").count(), 1);
    for expected in [
        "'Sales'[Total]",
        "'Sales'[Total Copy]",
        "Shared DAX  SUM('Sales'[Amount])",
    ] {
        assert!(human.contains(expected), "{human}");
    }
    let result = json_payload(&lint(&["--json"]));
    let schema = serde_json::from_str(include_str!("../docs/lint-result.schema.json")).unwrap();
    jsonschema::validator_for(&schema)
        .unwrap()
        .validate(&result)
        .unwrap();
    assert_eq!(result["profile"], "essential");
    let rule = result["rules"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == "AVOID_DUPLICATE_MEASURES")
        .unwrap();
    assert_eq!(rule["scope"], "model.measure");
    let groups = result["duplicate_groups"].as_array().unwrap();
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0]["expression"], "SUM('Sales'[Amount])");
    assert_eq!(groups[0]["members"].as_array().unwrap().len(), 2);
    let hits: Vec<_> = result["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["rule_id"] == "AVOID_DUPLICATE_MEASURES")
        .collect();
    assert_eq!(hits.len(), 2);
    assert!(hits.iter().all(|f| f["duplicate_group"] == 0));
}

#[test]
fn duplicates_are_advice_not_findings() {
    let baseline = TempDir::new("duplicates-json-baseline");
    baseline.copy_tree(&mini_pbip());
    let (baseline_code, baseline_out, _) = run_scan(
        &ScanArgs {
            json: true,
            ..args(&baseline)
        },
        &baseline.0,
        "",
    );
    let before = json_payload(&baseline_out);
    assert_eq!(before["summary"]["duplicates"], 0);

    let temp = project("duplicates-json");
    let (code, stdout, _) = run_scan(
        &ScanArgs {
            json: true,
            ..args(&temp)
        },
        &temp.0,
        "",
    );
    let payload = json_payload(&stdout);
    assert_eq!(code, baseline_code);
    assert_eq!(payload["summary"]["duplicates"], 1);
    assert_eq!(payload["summary"]["duplicates_total"], 1);
    let members = &payload["duplicates"][0]["members"];
    assert_eq!(members[0]["id"], "'Sales'[Total]");
    assert_eq!(members[1]["id"], "'Sales'[Total Copy]");
    assert_eq!(members[1]["type"], "measure");
    assert_eq!(
        payload["duplicates"][0]["expression"],
        "SUM('Sales'[Amount])"
    );
    // The copy is one more unused measure; the group itself adds nothing.
    assert_eq!(
        payload["summary"]["findings"].as_u64().unwrap(),
        before["summary"]["findings"].as_u64().unwrap() + 1
    );
}

#[test]
fn a_type_selection_hides_duplicates_but_still_counts_them() {
    let temp = project("duplicates-type");
    let (_, stdout, _) = run_scan(
        &ScanArgs {
            json: true,
            types: vec!["column".to_string()],
            ..args(&temp)
        },
        &temp.0,
        "",
    );
    let payload = json_payload(&stdout);
    assert_eq!(payload["summary"]["duplicates"], 0);
    assert_eq!(payload["summary"]["duplicates_total"], 1);
}

#[test]
fn plain_writes_one_record_per_group() {
    let temp = project("duplicates-plain");
    let (_, stdout, _) = run_scan(
        &ScanArgs {
            plain: true,
            ..args(&temp)
        },
        &temp.0,
        "",
    );
    assert!(
        stdout.contains("duplicate_measure\t'Sales'[Total]\t'Sales'[Total Copy]\n"),
        "{stdout}"
    );
}

#[test]
fn an_ignored_measure_leaves_no_group_behind() {
    let temp = project("duplicates-ignore");
    temp.write("ripbi.toml", "[scan]\nignore = [\"*Total Copy*\"]\n");
    let (_, stdout, _) = run_scan(
        &ScanArgs {
            json: true,
            ..args(&temp)
        },
        &temp.0,
        "",
    );
    assert_eq!(json_payload(&stdout)["summary"]["duplicates"], 0);
}

#[test]
fn a_group_the_compared_checkout_already_had_is_not_listed_again() {
    let before = project("duplicates-compare-before");
    let after = project("duplicates-compare-after");
    let (_, stdout, stderr) = run_scan(
        &ScanArgs {
            json: true,
            compare_root: Some(before.0.clone()),
            ..args(&after)
        },
        &after.0,
        "",
    );
    let payload = json_payload(&stdout);
    assert_eq!(payload["summary"]["duplicates"], 0, "{stderr}");
    assert_eq!(payload["summary"]["duplicates_total"], 1);
}
