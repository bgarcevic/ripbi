//! Exercise the built binary, including JSON edge orientation and finding IDs.
#[path = "../../ripbi-core/tests/support/where_used.rs"]
mod where_used;

use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;

use serde_json::{Value, json};
use where_used::{Check, MODEL, REPORT};

fn cli(dir: &Path, args: &[&str], code: i32) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_ripbi"))
        .current_dir(dir)
        .args(args)
        .args(["--model", MODEL, "--report", REPORT])
        .output()
        .unwrap();
    assert_eq!(
        output.status.code(),
        Some(code),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

fn verify(check: Check, object: &str, off: &[&str], reason: &str, label: &str) {
    let dir = tempfile::tempdir().unwrap();
    let source =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../ripbi-core/tests/fixtures/where-used");
    where_used::copy_tree(&source, dir.path());
    for enabled in [true, false] {
        if !enabled {
            check.disable(dir.path());
        }
        let scan: Value = serde_json::from_str(&cli(dir.path(), &["scan", "--json"], 1)).unwrap();
        let actual: BTreeSet<_> = scan["unused"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["id"].as_str().unwrap())
            .collect();
        let mut expected = BTreeSet::from([
            "table 'Dormant'",
            "'Dormant'[ID]",
            "'Dormant'[Label]",
            "'Orders'[Control]",
        ]);
        if !enabled {
            expected.extend(off.iter().copied());
        }
        assert_eq!(actual, expected);
        let deps: Value =
            serde_json::from_str(&cli(dir.path(), &["deps", "--impact", object, "--json"], 0))
                .unwrap();
        assert_eq!(deps["root"]["id"], object);
        match check {
            Check::ModelKey | Check::DefaultLabel => {
                let edge = json!({"from": object, "to":"table 'Orders'", "kind":"impact", "provenance":reason});
                assert_eq!(deps["edges"].as_array().unwrap().contains(&edge), enabled);
            }
            Check::PageRefresh => {
                let bindings = deps["bindings"].as_array().unwrap();
                assert_eq!(bindings.len(), usize::from(enabled));
                if enabled {
                    assert_eq!(bindings[0]["object"], object);
                    assert_eq!(bindings[0]["kind"], reason);
                    assert_eq!(bindings[0]["report"], "Operations");
                    assert_eq!(bindings[0]["page"], "P1");
                    assert_eq!(bindings[0]["page_display_name"], "Order status");
                    assert!(bindings[0]["visual"].is_null());
                }
            }
        }
        let human = cli(dir.path(), &["deps", "--impact", object], 0);
        assert_eq!(human.contains(label), enabled, "{human}");
    }
}

#[test]
fn live_table_designates_its_model_key() {
    verify(
        Check::ModelKey,
        "'Orders'[OrderID]",
        &["'Orders'[OrderID]"],
        "model_key",
        "table 'Orders'  table · model key (isKey)",
    );
}

#[test]
fn live_table_designates_its_default_row_label() {
    verify(
        Check::DefaultLabel,
        "'Orders'[Caption]",
        &["'Orders'[Caption]"],
        "default_row_label",
        "table 'Orders'  table · default row label (isDefaultLabel)",
    );
}

#[test]
fn page_refresh_consumes_the_designated_measure_and_its_input() {
    verify(
        Check::PageRefresh,
        "'Orders'[Poll]",
        &["'Orders'[Poll]", "'Orders'[Revision]"],
        "page_refresh_change_detection",
        "page-refresh change detection",
    );
}
