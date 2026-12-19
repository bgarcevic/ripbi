//! Cleanup never hands the original model to tomix. The external-tool tests
//! can also be run locally with cargo test -p ripbi --test cleanup -- --include-ignored.
#[expect(dead_code, reason = "other test binaries use these helpers")]
mod common;

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use common::{TempDir, mini_pbip};
use ripbi_app::cleanup::Plan;
use ripbi_cli::cli::ScanArgs;

fn cleanup(cwd: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ripbi"))
        .current_dir(cwd)
        .env("RIPBI_NO_UPDATE_CHECK", "1")
        .arg("cleanup")
        .args(args)
        .output()
        .unwrap()
}

fn success(out: Output) -> String {
    assert!(
        out.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

fn refused(out: Output, text: &str) {
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains(text),
        "{out:?}"
    );
}

fn fixture() -> TempDir {
    let dir = TempDir::new("cleanup");
    dir.copy_tree(&mini_pbip());
    dir
}

#[test]
fn incomplete_strict_scan_fails_before_invoking_tomix_or_writing_a_plan() {
    let dir = fixture();
    dir.write(".ripbi/source.json",r#"{"schema_version":1,"model":{"path":"Mini.SemanticModel"},"reports":[{"name":"External","status":"no_access"}]}"#);
    let result = cleanup(
        &dir.0,
        &[
            "Mini.pbip",
            "--strict",
            "--remove",
            "'Sales'[Legacy Total]",
            "--plan",
            "review.json",
        ],
    );
    assert!(result.stdout.is_empty());
    refused(result, "strict cleanup refused");
    assert!(!dir.0.join("review.json").exists());
}

#[test]
fn live_objects_unknown_names_empty_reasons_and_implicit_exports_are_rejected() {
    let dir = fixture();
    for name in ["'Sales'[Total]", "'Sales'[Unknown]"] {
        refused(
            cleanup(&dir.0, &["Mini.pbip", "--remove", name]),
            "not an unused cleanup candidate",
        );
    }
    refused(
        cleanup(&dir.0, &["Mini.pbip", "--keep", "'Sales'[Legacy Total]= "]),
        "single-line reason",
    );
    refused(
        cleanup(
            &dir.0,
            &[
                "Mini.pbip",
                "--remove",
                "'Sales'[Legacy Total]",
                "--copy",
                "sample",
            ],
        ),
        "--export",
    );
    assert!(!dir.0.join("sample").exists());
}

#[test]
fn stale_and_unapproved_reviews_fail_before_export_without_needing_tomix() {
    let dir = fixture();
    let mut plan = serde_json::json!({
        "schema_version":1,"fingerprint":"previous-project","strict":true,
        "selection":{"remove":["'Sales'[Legacy Total]"]},"removed":["'Sales'[Legacy Total]"],
        "retained":[],"dependents":[],"cascades":["sort by"],"requires_cascade":true,
        "blocked":[],"storage":[],"new_broken":[],"gaps_before":[],"gaps_after":[],
        "reports":1,"patch":"untrusted"
    });
    let args = [
        "Mini.pbip",
        "--export",
        "review.json",
        "--patch",
        "change.patch",
    ];
    dir.write("review.json", &plan.to_string());
    refused(cleanup(&dir.0, &args), "separate approval");
    plan["requires_cascade"] = false.into();
    dir.write("review.json", &plan.to_string());
    refused(cleanup(&dir.0, &args), "stale");
    assert!(!dir.0.join("change.patch").exists());
}

#[test]
#[ignore = "uses the installed tomix CLI with batch removal and annotation support"]
fn adventureworks_keeps_one_removes_one_and_replays_the_patch() {
    let dir = TempDir::new("adventure-cleanup");
    let samples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples");
    let pbip = "AdventureWorks Sales.pbip";
    let model = "AdventureWorks Sales.SemanticModel";
    let table = Path::new(model).join("definition/tables/Sales.tmdl");
    let original = fs::read(samples.join(&table)).unwrap();
    let mut preview = Command::new(env!("CARGO_BIN_EXE_ripbi"));
    let out = preview
        .current_dir(&dir.0)
        .arg("cleanup")
        .arg(samples.join(pbip))
        .args([
            "--strict",
            "--remove",
            "'Sales'[Order Quantity]",
            "--remove",
            "'Sales'[Sales MTD]",
            "--keep",
            "'Sales'[Order Quantity]=Finance dashboard",
            "--plan",
            "review.json",
            "--json",
        ])
        .output()
        .unwrap();
    let plan: Plan = serde_json::from_str(&success(out)).unwrap();
    assert_eq!(plan.removed, ["'Sales'[Sales MTD]"]);
    assert!(
        plan.retained
            .contains(&"'Sales'[Order Quantity (base)]".to_owned())
    );
    assert!(plan.storage.is_empty() && plan.new_broken.is_empty());
    assert!(plan.gaps_before.is_empty() && plan.gaps_after.is_empty());
    assert!(
        plan.patch
            .contains("annotation ripbi_keep = Finance dashboard")
    );
    assert_eq!(
        plan,
        serde_json::from_slice(&fs::read(dir.0.join("review.json")).unwrap()).unwrap()
    );
    for (flag, dest) in [("--copy", "edited"), ("--patch", "change.patch")] {
        success(
            Command::new(env!("CARGO_BIN_EXE_ripbi"))
                .current_dir(&dir.0)
                .arg("cleanup")
                .arg(samples.join(pbip))
                .args(["--export", "review.json", flag, dest])
                .output()
                .unwrap(),
        );
    }
    assert_eq!(fs::read(samples.join(&table)).unwrap(), original);
    let copy = dir.0.join("edited");
    let changed = fs::read_to_string(copy.join(&table)).unwrap();
    assert!(changed.contains("measure 'Order Quantity'"));
    assert!(!changed.contains("measure 'Sales MTD'"));
    assert!(copy.join(pbip).is_file());
    let (exit, out, err) = common::run_scan(
        &ScanArgs {
            strict: true,
            json: true,
            ..ScanArgs::default()
        },
        &copy,
        "",
    );
    assert_ne!(exit, 2, "{err}");
    let doc = common::json_payload(&out);
    assert_eq!(doc["summary"]["kept"], 1);
    assert_eq!(doc["summary"]["broken"], 0);
    assert_eq!(doc["summary"]["broken_artifacts"], 0);
    let replay = dir.mkdir("replay");
    fs::create_dir_all(replay.join(&table).parent().unwrap()).unwrap();
    fs::write(replay.join(&table), original).unwrap();
    success(
        Command::new("git")
            .current_dir(&replay)
            .args(["apply", "../change.patch"])
            .output()
            .unwrap(),
    );
    assert_eq!(fs::read_to_string(replay.join(table)).unwrap(), changed);
}

#[test]
#[ignore = "uses the installed tomix CLI with batch removal support"]
fn sort_cascade_requires_review_and_changed_report_bytes_invalidate_the_plan() {
    let dir = fixture();
    let table = dir
        .0
        .join("Mini.SemanticModel/definition/tables/Sales.tmdl");
    let mut text = fs::read_to_string(&table).unwrap();
    text.push_str("\n\tcolumn Review\n\t\tdataType: string\n\t\tsourceColumn: Review\n\t\tsortByColumn: Legacy\n");
    fs::write(&table, &text).unwrap();
    let blocked = cleanup(&dir.0, &["Mini.pbip", "--remove", "'Sales'[Legacy]"]);
    refused(blocked, "Legacy Total");
    let output = success(cleanup(
        &dir.0,
        &[
            "Mini.pbip",
            "--remove",
            "'Sales'[Legacy]",
            "--remove",
            "'Sales'[Legacy Total]",
            "--plan",
            "review.json",
        ],
    ));
    assert!(
        output.contains("Cleanup preview · 1 report · 2 removals"),
        "{output}"
    );
    assert!(output.contains("sort-by") && output.contains("--accept-cascade"));
    let mut export = vec!["Mini.pbip", "--export", "review.json", "--copy", "copy"];
    refused(cleanup(&dir.0, &export), "separate approval");
    assert!(!dir.0.join("copy").exists());
    export.push("--accept-cascade");
    success(cleanup(&dir.0, &export));
    assert!(
        !fs::read_to_string(
            dir.0
                .join("copy/Mini.SemanticModel/definition/tables/Sales.tmdl")
        )
        .unwrap()
        .contains("sortByColumn: Legacy")
    );
    let report = dir.0.join("Mini.Report/definition/report.json");
    fs::write(
        &report,
        format!("{}\n", fs::read_to_string(&report).unwrap()),
    )
    .unwrap();
    export[4] = "stale";
    refused(cleanup(&dir.0, &export), "stale");
    assert!(!dir.0.join("stale").exists());
    assert_eq!(fs::read_to_string(table).unwrap(), text);
}

#[test]
#[ignore = "uses the installed tomix CLI with batch removal support"]
fn deleting_a_table_discloses_its_members_and_requires_separate_approval() {
    let dir = fixture();
    dir.write("Mini.SemanticModel/definition/tables/Archive.tmdl","table Archive\n\n\tcolumn Label\n\t\tdataType: string\n\t\tsourceColumn: Label\n\n\tpartition Archive = m\n\t\tmode: import\n\t\tsource = #table({\"Label\"},{})\n");
    let path = dir.0.join("Mini.SemanticModel/definition/model.tmdl");
    let mut definition = fs::read_to_string(&path).unwrap();
    definition.push_str("\nref table Archive\n");
    fs::write(&path, definition).unwrap();
    let review: Plan = serde_json::from_str(&success(cleanup(
        &dir.0,
        &["Mini.pbip", "--remove", "table 'Archive'", "--json"],
    )))
    .unwrap();
    assert!(review.requires_cascade);
    assert!(
        review
            .cascades
            .iter()
            .any(|d| d.contains("'Archive'[Label]"))
    );
    assert!(review.check(false).is_err());
    review.check(true).unwrap();
}
