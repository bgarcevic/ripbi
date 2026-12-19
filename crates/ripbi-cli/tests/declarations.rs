//! Stable editor locations are opt-in and include used fields for CodeLens.
#[expect(dead_code, reason = "other test binaries use these helpers")]
mod common;

use common::{TempDir, json_payload, mini_pbip, run_scan};
use ripbi_cli::cli::ScanArgs;
use std::fs;
use std::path::Path;

#[test]
fn editor_declarations_match_real_tmdl_headers_and_leave_plain_json_unchanged() {
    let dir = TempDir::new("editor-sites");
    dir.copy_tree(&mini_pbip());
    let args = ScanArgs {
        json: true,
        ..Default::default()
    };
    let (exit, stdout, _) = run_scan(&args, &dir.0, "");
    let baseline = json_payload(&stdout);
    assert!(baseline.get("declarations").is_none());

    let request = ScanArgs {
        declarations: true,
        json_file: Some("review.json".into()),
        ..args
    };
    let (code, json, stderr) = run_scan(&request, &dir.0, "");
    assert_eq!(code, exit, "{stderr}");
    let mut payload = json_payload(&json);
    assert_eq!(
        json_payload(&fs::read_to_string(dir.0.join("review.json")).unwrap()),
        payload
    );
    assert_eq!(run_scan(&request, &dir.0, "").1, json);
    let declarations = payload
        .as_object_mut()
        .unwrap()
        .remove("declarations")
        .unwrap();
    assert_eq!(payload, baseline);
    for (id, kind, expected) in [
        ("'Sales'[Total]", "measure", "measure Total ="),
        (
            "'Sales'[Legacy Total]",
            "measure",
            "measure 'Legacy Total' =",
        ),
        ("'Sales'[Amount]", "column", "column Amount"),
    ] {
        let row = declarations
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == id)
            .unwrap();
        assert_eq!(row["type"], kind);
        let path = Path::new(row["path"].as_str().unwrap());
        assert!(path.ends_with("definition/tables/Sales.tmdl"));
        let source = fs::read_to_string(dir.0.join(path)).unwrap();
        let line = row["line"].as_u64().unwrap() as usize;
        assert!(
            source
                .lines()
                .nth(line - 1)
                .unwrap()
                .trim_start()
                .starts_with(expected)
        );
    }
}

#[test]
fn declarations_need_json_output() {
    let args = ScanArgs {
        declarations: true,
        ..Default::default()
    };
    let (exit, _, stderr) = run_scan(&args, &mini_pbip(), "");
    assert_eq!(exit, 2);
    assert!(stderr.contains("--json"), "{stderr}");
}
