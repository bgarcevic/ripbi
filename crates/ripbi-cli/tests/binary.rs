//! End-to-end tests of the `ripbi` and `rib` binaries themselves: the clap
//! surface (help, conflicts, exit codes) that in-process tests cannot reach.

use assert_cmd::Command;
use predicates::prelude::*;

fn ripbi() -> Command {
    Command::cargo_bin("ripbi").expect("the ripbi binary")
}

#[test]
fn no_arguments_show_help_successfully() {
    ripbi()
        .assert()
        .success()
        .stdout(predicate::str::contains("Usage:"));
}

fn rib() -> Command {
    Command::cargo_bin("rib").expect("the rib alias binary")
}

fn mini_pbip() -> String {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/mini-pbip/Mini.pbip")
        .display()
        .to_string()
}

#[test]
fn help_lists_the_scan_subcommand() {
    ripbi()
        .arg("--help")
        .assert()
        .success()
        .stdout(predicate::str::contains("scan"));
}

#[test]
fn help_lists_the_report_subcommand() {
    ripbi()
        .arg("--help")
        .assert()
        .success()
        .stdout(predicate::str::contains("report"));
}

#[test]
fn help_lists_the_deps_subcommand() {
    ripbi()
        .arg("--help")
        .assert()
        .success()
        .stdout(predicate::str::contains("deps"));
}

#[test]
fn deps_help_leads_with_examples() {
    ripbi()
        .args(["deps", "--help"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Examples:"))
        .stdout(predicate::str::contains("--dependencies"))
        .stdout(predicate::str::contains("--impact"))
        // The input ladder is part of the contract a new user learns from
        // the help: discovery, and the explicit --model/--report form.
        .stdout(predicate::str::contains("current directory"))
        .stdout(predicate::str::contains("--model"))
        .stdout(predicate::str::contains("--report"));
}

#[test]
fn report_help_leads_with_examples() {
    ripbi()
        .args(["report", "--help"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Examples:"))
        .stdout(predicate::str::contains("--json"))
        .stdout(predicate::str::contains("--plain"));
}

#[test]
fn report_json_and_plain_flags_conflict() {
    ripbi()
        .args(["report", &mini_pbip(), "--json", "--plain"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("cannot be used with"));
}

#[test]
fn deps_selectors_conflict_with_the_object_operand() {
    ripbi()
        .args(["deps", "'Sales'[Total]", "--table", "Sales"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("cannot be used with"));
}

#[test]
fn deps_graph_conflicts_with_the_machine_modes() {
    for mode in ["--json", "--plain"] {
        ripbi()
            .args(["deps", "'Sales'[Total]", mode, "--graph"])
            .assert()
            .failure()
            .stderr(predicate::str::contains("cannot be used with"));
    }
}

#[test]
fn deps_json_and_plain_flags_conflict() {
    ripbi()
        .args(["deps", "--json", "--plain"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("cannot be used with"));
}

#[test]
fn deps_sets_the_documented_exit_codes() {
    // A produced view → 0, even when the object has no impact. The object is
    // the only positional operand, so the model arrives via --model.
    let model = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/mini-pbip/Mini.SemanticModel")
        .display()
        .to_string();
    ripbi()
        .args(["deps", "'Sales'[Legacy Total]", "--model", &model])
        .assert()
        .code(0)
        .stdout(predicate::str::contains("└─ nothing"));

    // A lookup miss → 2.
    ripbi()
        .args(["deps", "'Sales'[Nope]", "--model", &model])
        .assert()
        .code(2)
        .stderr(predicate::str::contains("was not found"));
}

#[test]
fn report_view_flags_conflict_with_the_machine_modes() {
    for mode in ["--json", "--plain"] {
        for view in ["--pages", "--visuals", "--fields", "--used"] {
            ripbi()
                .args(["report", &mini_pbip(), view, mode])
                .assert()
                .failure()
                .stderr(predicate::str::contains("cannot be used with"));
        }
    }
}

#[test]
fn report_help_lists_the_view_and_filter_flags() {
    ripbi()
        .args(["report", "--help"])
        .assert()
        .success()
        .stdout(predicate::str::contains("--pages"))
        .stdout(predicate::str::contains("--visuals"))
        .stdout(predicate::str::contains("--fields"))
        .stdout(predicate::str::contains("--used"))
        .stdout(predicate::str::contains("--page"))
        .stdout(predicate::str::contains("--visual"))
        .stdout(predicate::str::contains("--match"))
        .stdout(predicate::str::contains("--broken"));
}

#[test]
fn report_sets_the_documented_exit_codes() {
    // A successful read → 0.
    ripbi()
        .args(["report", &mini_pbip(), "--plain"])
        .assert()
        .code(0)
        .stdout(predicate::str::contains("field\t"));

    // Usage error (no such path) → 2.
    ripbi()
        .args(["report", "definitely/not/here.pbip"])
        .assert()
        .code(2)
        .stderr(predicate::str::contains("no such path"));
}

#[test]
fn scan_help_leads_with_examples() {
    ripbi()
        .args(["scan", "--help"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Examples:"))
        .stdout(predicate::str::contains("--report"))
        .stdout(predicate::str::contains("--model"));
}

#[test]
fn model_and_path_conflict() {
    ripbi()
        .args(["scan", "--model", "X.SemanticModel", &mini_pbip()])
        .assert()
        .failure()
        .stderr(predicate::str::contains("cannot be used with"));
}

#[test]
fn a_typo_subcommand_suggests_the_correction() {
    ripbi()
        .arg("scna")
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "a similar subcommand exists: 'scan'",
        ));
}

#[test]
fn json_and_plain_flags_conflict() {
    ripbi()
        .args(["scan", &mini_pbip(), "--json", "--plain"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("cannot be used with"));
}

#[test]
fn summary_conflicts_with_the_finding_modes() {
    for mode in ["--json", "--plain"] {
        ripbi()
            .args(["scan", &mini_pbip(), "--summary", mode])
            .assert()
            .failure()
            .stderr(predicate::str::contains("cannot be used with"));
    }
}

#[test]
fn summary_mode_runs_the_binary_end_to_end() {
    ripbi()
        .args(["scan", &mini_pbip(), "--summary"])
        .assert()
        .code(1)
        .stdout(predicate::str::contains("Measures: 1"))
        .stdout(predicate::str::contains("Columns: 1"))
        .stdout(predicate::str::contains("Worst tables:\n  'Sales'  2"))
        .stdout(predicate::str::contains("'Sales'[Legacy Total]").not());
}

#[test]
fn scan_sets_the_documented_exit_codes() {
    // Unused objects found → 1.
    ripbi()
        .args(["scan", &mini_pbip(), "--plain"])
        .assert()
        .code(1)
        .stdout(predicate::str::contains("measure\t'Sales'[Legacy Total]"));

    // Usage error (no such path) → 2.
    ripbi()
        .args(["scan", "definitely/not/here.pbip"])
        .assert()
        .code(2)
        .stderr(predicate::str::contains("no such path"));
}

#[test]
fn scan_type_flag_splits_comma_separated_values() {
    // The comma form is clap parsing, so only the binary sees it: two kinds
    // in one flag, both groups reported.
    let pbip = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/mini-pbip/Mini.pbip")
        .display()
        .to_string();
    ripbi()
        .args(["scan", &pbip, "--type", "measure,column"])
        .assert()
        .code(1)
        .stdout(predicate::str::contains("Measures (1)"))
        .stdout(predicate::str::contains("Columns (1)"));
}

#[test]
fn deps_type_flag_splits_comma_separated_values() {
    // Two kinds in one flag, comma-separated — both explored. Uses the mini
    // fixture via --model.
    let model = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/mini-pbip/Mini.SemanticModel")
        .display()
        .to_string();
    ripbi()
        .args([
            "deps",
            "--type",
            "measure,column",
            "--dependencies",
            "--model",
            &model,
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("'Sales'[Total]  measure"))
        .stdout(predicate::str::contains("'Sales'[Amount]  column"));
}

#[test]
fn scan_help_lists_the_type_flag_and_omits_the_removed_booleans() {
    let help = ripbi()
        .args(["scan", "--help"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let help = String::from_utf8(help).expect("help is utf-8");
    assert!(help.contains("--type <TYPE>"), "help lists --type:\n{help}");
    assert!(!help.contains("--measures"), "legacy booleans are removed");
    assert!(!help.contains("--report-measures"));
}

#[test]
fn scan_help_lists_the_allow_no_reports_flag() {
    ripbi()
        .args(["scan", "--help"])
        .assert()
        .success()
        .stdout(predicate::str::contains("--allow-no-reports"));
}

#[test]
fn a_type_flag_runs_end_to_end_and_exits_by_what_it_reported() {
    // The only unused measure → exit 1 with just its record.
    ripbi()
        .args(["scan", &mini_pbip(), "--plain", "--type", "measure"])
        .assert()
        .code(1)
        .stdout(predicate::str::contains("measure\t'Sales'[Legacy Total]"))
        .stdout(predicate::str::contains("column\t").not());

    // Both findings are non-tables → nothing reported → exit 0.
    ripbi()
        .args(["scan", &mini_pbip(), "--plain", "--type", "table"])
        .assert()
        .code(0)
        .stdout(predicate::str::is_empty());
}

#[test]
fn removed_measure_flag_is_a_usage_error() {
    ripbi()
        .args(["scan", &mini_pbip(), "--measures"])
        .assert()
        .code(2)
        .stderr(predicate::str::contains("unexpected argument '--measures'"));
}

#[test]
fn bare_path_argument_no_longer_works_without_a_subcommand() {
    ripbi()
        .arg(mini_pbip())
        .assert()
        .failure()
        .stderr(predicate::str::contains("Usage"));
}

#[test]
fn the_rib_alias_is_the_same_tool() {
    rib()
        .args(["scan", &mini_pbip(), "--plain"])
        .assert()
        .code(1)
        .stdout(predicate::str::contains("measure\t'Sales'[Legacy Total]"));
}

#[test]
fn rib_help_says_rib() {
    // clap derives the displayed name from argv[0], so the alias must never
    // print "Usage: ripbi".
    rib()
        .arg("--help")
        .assert()
        .success()
        .stdout(predicate::str::contains("Usage: rib"));
}

#[test]
fn update_help_renders_with_examples() {
    ripbi()
        .args(["update", "--help"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Examples:"))
        .stdout(predicate::str::contains("--check"))
        .stdout(predicate::str::contains("--quiet"));
}

#[test]
fn update_check_and_quiet_parse() {
    // Tests run from `target/`, which the channel heuristic classifies as a
    // source build: this exits 0 with guidance and never touches the network.
    // `-q` also suppresses the guidance, so the run is completely silent.
    ripbi()
        .args(["update", "--check", "-q"])
        .assert()
        .success()
        .stdout(predicate::str::is_empty())
        .stderr(predicate::str::is_empty());
}

#[test]
fn the_update_check_child_is_hidden_from_help() {
    ripbi()
        .arg("--help")
        .assert()
        .success()
        .stdout(predicate::str::contains("__update-check").not());
}

/// `--compare-root` (issue #141) as CI runs it: relative PATH and root, from
/// the checkout's own folder. The PATH must be rebased onto the root for the
/// "before" pass — scanning the same checkout twice would find nothing new.
#[test]
fn compare_root_rebases_a_relative_path_onto_the_other_checkout() {
    fn copy(from: &std::path::Path, to: &std::path::Path) {
        std::fs::create_dir_all(to).expect("mkdir");
        for entry in std::fs::read_dir(from).expect("read fixture") {
            let entry = entry.expect("entry");
            let target = to.join(entry.file_name());
            if entry.path().is_dir() {
                copy(&entry.path(), &target);
            } else {
                std::fs::copy(entry.path(), &target).expect("copy");
            }
        }
    }
    let fixture =
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/mini-pbip");
    let root = std::env::temp_dir().join(format!("ripbi-bin-compare-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    copy(&fixture, &root.join("base"));
    copy(&fixture, &root.join("head"));
    let sales = root.join("head/Mini.SemanticModel/definition/tables/Sales.tmdl");
    let text = std::fs::read_to_string(&sales).expect("read");
    std::fs::write(
        &sales,
        text.replace(
            "\tcolumn Amount",
            "\tmeasure 'Draft KPI' = 1\n\n\tcolumn Amount",
        ),
    )
    .expect("write");

    let assert = ripbi()
        .current_dir(root.join("head"))
        .args(["scan", "Mini.pbip", "--compare-root", "../base", "--plain"])
        .assert();
    let _ = std::fs::remove_dir_all(&root);
    assert
        .code(1)
        .stdout(predicate::eq("measure\t'Sales'[Draft KPI]\n"));
}

#[test]
fn filter_paths_uses_the_model_without_reports_in_all_three_output_modes() {
    let model = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../ripbi-core/tests/fixtures/tmsl/golden/model.bim");
    let run = |from: &str, to: &str, flags: &[&str]| {
        let mut command = ripbi();
        command
            .args(["filter-paths", "--model"])
            .arg(&model)
            .args(["--from", from, "--to", to])
            .args(flags);
        command.assert()
    };
    run("sales order", "sales", &["--no-color"])
        .success()
        .stderr("model.bim\n\n")
        .stdout("'Sales Order' → 'Sales'  filter paths\n\n  1  'Sales Order'[SalesOrderLineKey] (1) → 'Sales'[SalesOrderLineKey] (*)  single · active\n\n1 active path\n");
    run("Sales", "Sales Order", &["--include-inactive"])
        .success()
        .stdout(predicate::str::contains(
            "1 path · 0 active · 1 requires activation",
        ));
    run("Sales", "Sales Order", &[])
        .success()
        .stdout(predicate::str::contains(
            "No active filter path in this direction.",
        ));
    run("Sales Order", "Sales", &["--quiet"])
        .success()
        .stdout("")
        .stderr("");
    run("Sales", "Sales Order", &["--plain"])
        .success()
        .stdout("");
    run("Sales", "Sales Order", &["--plain", "--include-inactive"])
        .success()
        .stdout(
            "1\t1\t'Sales'[SalesOrderLineKey]\t1\t'Sales Order'[SalesOrder]\t1\tboth\tinactive\n",
        );
    let json = run("Sales Order", "Sales", &["--include-inactive", "--json"]).success();
    let value: serde_json::Value = serde_json::from_slice(&json.get_output().stdout).unwrap();
    assert_eq!(value["schema_version"], 1);
    assert_eq!(value["paths"].as_array().unwrap().len(), 3);
    assert_eq!(value["paths"][0][0]["source"]["cardinality"], "one");
    assert_eq!(value["paths"][0][0]["target"]["cardinality"], "many");
    run("Missing", "Sales", &[])
        .code(2)
        .stderr(predicate::str::contains("unknown table 'Missing'"));
}

#[test]
fn filter_paths_long_pages_every_route_by_hop_count() {
    use serde_json::{Value, json};

    let names = [
        "Region",
        "Country",
        "Territory",
        "District",
        "Store",
        "Sales Order",
        "Sales",
    ];
    let tables: Vec<_> = names
        .iter()
        .map(|name| {
            json!({
                "name": name, "columns": [
                    {"name": "Key", "dataType": "int64"},
                    {"name": "OriginalKey", "dataType": "int64"}
                ]
            })
        })
        .collect();
    let mut joins: Vec<_> = names
        .windows(2)
        .map(|pair| {
            json!({
                "name": format!("{} to {}", pair[0], pair[1]),
                "fromTable": pair[1], "fromColumn": "Key",
                "toTable": pair[0], "toColumn": "Key"
            })
        })
        .collect();
    joins.push(json!({
        "name":"Original order", "isActive":false,
        "fromTable":"Sales","fromColumn":"OriginalKey",
        "toTable":"Sales Order","toColumn":"Key"
    }));
    let temp = tempfile::tempdir().unwrap();
    let model = temp.path().join("model.bim");
    let database = json!({"model":{"tables":tables,"relationships":joins}});
    std::fs::write(&model, database.to_string()).unwrap();

    let run = |mode: &[&str]| {
        ripbi()
            .args(["filter-paths", "--model"])
            .arg(&model)
            .args(mode)
            .assert()
    };
    let json_page = |flags: &[&str]| -> Value {
        let mut args = vec!["--long", "--json"];
        args.extend_from_slice(flags);
        let output = run(&args).success();
        serde_json::from_slice(&output.get_output().stdout).unwrap()
    };
    let active = json_page(&[]);
    let paths = active["paths"].as_array().unwrap();
    let lengths: Vec<_> = paths.iter().map(|p| p.as_array().unwrap().len()).collect();
    assert_eq!(lengths, [6, 5, 5, 4, 4, 4, 3, 3, 3, 3]);
    assert_eq!(active["schema_version"], 1);
    assert_eq!(active["min_hops"], 3);
    assert_eq!(active["limit"], 10);
    assert_eq!(active["has_more"], false);
    let first = json_page(&["--limit", "3"]);
    assert_eq!(first["has_more"], true);
    assert_eq!(first["offset"], 0);
    assert_eq!(first["paths"].as_array().unwrap(), &paths[..3]);
    let second = json_page(&["--offset", "3", "--limit", "7"]);
    assert_eq!(second["has_more"], false);
    assert_eq!(second["paths"].as_array().unwrap(), &paths[3..]);

    let alternatives = json_page(&["--include-inactive"]);
    assert_eq!(alternatives["has_more"], true);
    assert_eq!(alternatives["include_inactive"], true);
    assert_eq!(alternatives["paths"][1][5]["active"], false);
    assert_eq!(
        alternatives["paths"][1][5]["target"]["column"],
        "OriginalKey"
    );
    assert_eq!(json_page(&["--offset", "99"])["paths"], json!([]));
    run(&["--long", "--limit", "2", "--no-color"])
        .success()
        .stdout(predicate::str::contains("6 hops  'Region' → 'Country'"))
        .stdout(predicate::str::contains("Continue with --offset 2."));
    let plain = run(&["--long", "--offset", "1", "--limit", "1", "--plain"]).success();
    let lines = std::str::from_utf8(&plain.get_output().stdout).unwrap();
    assert_eq!(lines.lines().count(), 5);
    assert!(lines.starts_with("2\t1\t"));
    run(&["--long", "--quiet"]).success().stdout("").stderr("");
    for invalid in [
        &["--long", "--from", "Region"][..],
        &["--long", "--to", "Sales"],
        &["--from", "Region"],
        &["--to", "Sales"],
        &["--from", "Region", "--to", "Sales", "--limit", "1"],
        &["--from", "Region", "--to", "Sales", "--offset", "1"],
        &["--long", "--limit", "0"],
        &["--long", "--offset", "-1"],
    ] {
        run(invalid).code(2);
    }
}

#[test]
fn six_hop_walkthrough_loads_two_pages_from_the_fixture_directory() {
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/six-hop");
    for (offset, footer) in [
        ("0", "Showing paths 1–5. Continue with --offset 5."),
        ("5", "Showing paths 6–10."),
    ] {
        ripbi()
            .current_dir(&fixture)
            .args(["filter-paths", "--long", "--limit", "5", "--offset", offset])
            .assert()
            .success()
            .stdout(predicate::str::contains(footer));
    }
}
