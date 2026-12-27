//! Exercise the public lint interface, including settings shared across sessions.
#[expect(dead_code, reason = "other test binaries use these helpers")]
mod common;

use std::path::Path;
use std::process::{Command, Output};

use common::TempDir;
use serde_json::{Value, json};

const DAX: &str = "EVALUATEANDLOG_SHOULD_NOT_BE_USED_IN_PRODUCTION_MODELS";
const PAGE: &str = "HIDE_TOOLTIP_DRILLTROUGH_PAGES";

fn project(name: &str) -> TempDir {
    let dir = TempDir::new(name);
    dir.copy_tree(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/lint-project"));
    dir
}

fn cli(dir: &TempDir, args: &[&str], expected: i32) -> Output {
    let out = Command::new(env!("CARGO_BIN_EXE_ripbi"))
        .current_dir(&dir.0)
        .env("XDG_CONFIG_HOME", dir.0.join("personal"))
        .env("RIPBI_NO_UPDATE_CHECK", "1")
        .arg("lint")
        .args(args)
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(expected),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    out
}

fn document(out: Output) -> Value {
    serde_json::from_slice(&out.stdout).unwrap()
}

fn validate_result(doc: &Value) {
    let schema: Value =
        serde_json::from_str(include_str!("../docs/lint-result.schema.json")).unwrap();
    jsonschema::validator_for(&schema)
        .unwrap()
        .validate(doc)
        .unwrap();
}

#[test]
fn lint_baseline_uses_current_policy_and_stable_owners_and_gates_only_new() {
    let dir = project("lint-current");
    let base = project("lint-before");
    let root = base.0.to_str().unwrap();
    // Only the current checkout contains this pack and severity override.
    dir.write("team.yaml","version: 1\nrules:\n  - id: TEAM\n    title: Page count\n    severity: info\n    scope: report\n    when: {field: desktop_page_count, gt: 2}\n    message: Review pages.\n");
    dir.write("ripbi.toml",&format!("[lint]\nprofile='minimal'\npacks=['team.yaml']\n[lint.rules.TEAM]\nseverity='warning'\n[lint.rules.{DAX}]\nseverity='warning'\n[lint.rules.{PAGE}]\nenabled=false\n"));
    let file = "Lint.SemanticModel/definition/tables/Sales.tmdl";
    let original = std::fs::read_to_string(dir.0.join(file)).unwrap();
    let args = [
        "Lint.pbip",
        "--compare-root",
        root,
        "--compare-label",
        "main",
        "--json",
    ];
    for pad in ["", "\n\n\n"] {
        dir.write(file, &format!("{pad}{original}"));
        let result = document(cli(&dir, &args, 0));
        validate_result(&result);
        assert_eq!(result["compare"]["label"], "main");
        assert_eq!(result["compare"]["new"], 0);
        assert_eq!(result["compare"]["existing"], 2);
        assert_eq!(result["compare"]["fixed"], json!([]));
        assert!(
            result["compare"]["disabled_rules"]
                .as_array()
                .unwrap()
                .contains(&json!(PAGE))
        );
        assert!(
            result["findings"]
                .as_array()
                .unwrap()
                .iter()
                .all(|f| f["baseline_state"] == "existing" && f["severity"] == "warning")
        );
    }
    dir.write(file, &original.replace("Debug Margin", "New Debug"));
    let result = document(cli(&dir, &args, 1));
    validate_result(&result);
    assert_eq!(result["compare"]["new"], 1);
    assert_eq!(result["compare"]["existing"], 1);
    assert_eq!(
        result["compare"]["fixed"][0]["owner"],
        "'Sales'[Debug Margin]"
    );
    let sarif = document(cli(
        &dir,
        &["Lint.pbip", "--compare-root", root, "--sarif"],
        1,
    ));
    let schema: Value =
        serde_json::from_str(include_str!("fixtures/sarif-schema-2.1.0.json")).unwrap();
    jsonschema::draft4::new(&schema)
        .unwrap()
        .validate(&sarif)
        .unwrap();
    let mut states: Vec<_> = sarif["runs"][0]["results"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|row| row["baselineState"].as_str())
        .collect();
    states.sort();
    assert_eq!(states, ["absent", "new", "unchanged"]);
    let text = cli(
        &dir,
        &["Lint.pbip", "--compare-root", root, "--fail-on", "error"],
        0,
    );
    assert!(String::from_utf8_lossy(&text.stdout).contains("1 new · 1 existing · 1 fixed"));
    let ignored = document(cli(
        &dir,
        &[
            "Lint.pbip",
            "--compare-root",
            root,
            "--ignore-rule",
            DAX,
            "--json",
        ],
        0,
    ));
    assert_eq!(ignored["compare"]["new"], 0);
    assert_eq!(ignored["compare"]["fixed"], json!([]));
}

#[test]
fn lint_baseline_incomplete_checks_never_count_as_fixes() {
    let dir = project("lint-gaps");
    let base = project("lint-gaps-base");
    let root = base.0.to_str().unwrap();
    let path = "Lint.Report/definition/pages/Tip/page.json";
    let valid = std::fs::read_to_string(dir.0.join(path)).unwrap();
    let args = [
        "Lint.pbip",
        "--profile",
        "minimal",
        "--compare-root",
        root,
        "--strict",
        "--json",
    ];
    dir.write(path, "{");
    let result = document(cli(&dir, &args, 2));
    assert_eq!(result["verdict"], "incomplete");
    assert_eq!(result["compare"]["fixed"], json!([]));
    assert_eq!(result["compare"]["unverified_before"][0]["owner"], "Tip");
    dir.write(path, &valid);
    base.write(path, "{");
    let result = document(cli(&dir, &args, 2));
    assert_eq!(result["compare"]["new"], 0);
    assert_eq!(result["compare"]["unverified"], 1);
    assert!(result["compare"]["gaps"].to_string().contains("baseline"));
    let err = cli(&dir, &["Lint.pbip", "--compare-root", "missing"], 2);
    assert!(String::from_utf8_lossy(&err.stderr).contains("baseline"));
    cli(&dir, &["--compare-label", "main"], 2);
    cli(&dir, &["--compare-root", root, "rules"], 2);
}

#[test]
fn canvas_edges_groups_missing_geometry_and_mobile_layouts_are_distinct() {
    let dir = TempDir::new("canvas");
    let id = "RIPBI_OFF_CANVAS_VISUAL";
    dir.write("Test.Report/definition/report.json", "{}");
    dir.write(
        "Test.Report/definition/pages/p/page.json",
        r#"{"name":"p","displayName":"Overview","width":100,"height":80}"#,
    );
    for (name, x, y, parent) in [
        ("left", -10., 0., None),
        ("right", 100., 0., None),
        ("above", 0., -11., None),
        ("below", 0., 80., None),
        ("clipped", -9.9, 10., None),
        ("inside", 90., 70., None),
        ("translated", -30., 1., Some("inner")),
        ("offset", 70., 0., Some("inner")),
        ("lost", 200., 1., Some("missing")),
        ("cycle", 200., 1., Some("cycle")),
    ] {
        let mut visual = json!({"name":name,"visual":{"visualType":"card"},"position":{"x":x,"y":y,"width":10,"height":10}});
        if let Some(parent) = parent {
            visual["parentGroupName"] = json!(parent);
        }
        dir.write(
            &format!("Test.Report/definition/pages/p/visuals/{name}/visual.json"),
            &visual.to_string(),
        );
    }
    for (name, x, parent) in [
        ("outer", 20, None),
        ("inner", 10, Some("outer")),
        ("cycle", 0, Some("cycle")),
    ] {
        let group =
            json!({"name":name,"visualGroup":{},"position":{"x":x,"y":0},"parentGroupName":parent});
        dir.write(
            &format!("Test.Report/definition/pages/p/visuals/z-{name}/visual.json"),
            &group.to_string(),
        );
    }
    dir.write(
        "Test.Report/definition/pages/unknown/page.json",
        r#"{"name":"unknown","height":80}"#,
    );
    dir.write("Test.Report/definition/pages/unknown/visuals/v/visual.json",r#"{"name":"v","position":{"x":500,"y":0,"width":10,"height":10},"visual":{"visualType":"card"}}"#);
    dir.write(
        "Test.Report/definition.mobile/pages/p/page.json",
        r#"{"name":"p","width":100,"height":80}"#,
    );
    dir.write("Test.Report/definition.mobile/pages/p/visuals/m/visual.json",r#"{"name":"m","position":{"x":500,"y":0,"width":10,"height":10},"visual":{"visualType":"card"}}"#);
    let args = ["Test.Report", "--enable-rule", id, "--json"];
    let result = document(cli(&dir, &args, 1));
    validate_result(&result);
    let rows = result["findings"].as_array().unwrap();
    let owners: Vec<_> = rows.iter().map(|r| r["owner"].as_str().unwrap()).collect();
    assert_eq!(
        owners,
        ["p/above", "p/below", "p/left", "p/offset", "p/right"]
    );
    assert!(
        rows[3]["label"]
            .as_str()
            .unwrap()
            .contains("Overview · card")
    );
    assert!(
        rows[3]["label"]
            .as_str()
            .unwrap()
            .contains("(100, 0), 10 × 10 on a 100 × 80 canvas")
    );
    assert_eq!(rows[3]["location"]["pointer"], "/position");
    let coverage = result["coverage"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["rule_id"] == id)
        .unwrap();
    assert_eq!(coverage["status"], "incomplete");
    assert_eq!(coverage["unknown"], 3);
    dir.write(
        "ripbi.toml",
        &format!("[lint.rules.{id}]\nignore=['p/*']\n"),
    );
    let ignored = document(cli(&dir, &args, 0));
    assert_eq!(ignored["suppressed"], 5);
    cli(&dir, &["Test.Report", "--enable-rule", id, "--strict"], 2);
}

#[test]
fn legacy_off_canvas_visual_keeps_its_bindings() {
    let dir = TempDir::new("canvas-layout");
    dir.write("model.bim",r#"{"model":{"tables":[{"name":"Sales","measures":[{"name":"Profit","expression":"1"}]}]}}"#);
    let config = json!({"name":"v","singleVisual":{"visualType":"card","prototypeQuery":{"Select":[{"Measure":{"Expression":{"SourceRef":{"Entity":"Sales"}},"Property":"Profit"}}]}}});
    let report = |x| json!({"sections":[{"name":"p","height":80,"width":100,"visualContainers":[{"x":x,"y":5,"width":5,"height":5,"config":config.to_string()}]}]});
    let scan = || {
        let output = Command::new(env!("CARGO_BIN_EXE_ripbi"))
            .current_dir(&dir.0)
            .args([
                "scan",
                "--model",
                "model.bim",
                "--report",
                "Test.Report",
                "--json",
            ])
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(0), "{output:?}");
        document(output)
    };
    dir.write("Test.Report/report.json", &report(0).to_string());
    let before = scan();
    dir.write("Test.Report/report.json", &report(200).to_string());
    let result = document(cli(
        &dir,
        &[
            "Test.Report",
            "--enable-rule",
            "RIPBI_OFF_CANVAS_VISUAL",
            "--json",
        ],
        1,
    ));
    assert_eq!(
        result["findings"][0]["location"]["pointer"],
        "/sections/0/visualContainers/0"
    );
    assert_eq!(scan()["summary"], before["summary"]);
}

#[test]
fn implicit_aggregations_preserve_distinct_projection_sites_in_both_layouts() {
    const ID: &str = "RIPBI_IMPLICIT_AGGREGATION";
    for legacy in [false, true] {
        let dir = TempDir::new("aggregation");
        let source = if legacy {
            json!({"Source":"s"})
        } else {
            json!({"Entity":"Sales"})
        };
        let column =
            |name: &str| json!({"Column":{"Expression":{"SourceRef":source},"Property":name}});
        let sum =
            json!({"Aggregation":{"Function":0,"Expression":column("Amount")},"Name":"total"});
        let count =
            json!({"Aggregation":{"Function":5,"Expression":column("Order")},"Name":"orders"});
        let explicit = json!({"Measure":{"Expression":{"SourceRef":source},"Property":"Profit"}});
        let group = column("Category");
        if legacy {
            let query = json!({"From":[{"Name":"s","Entity":"Sales"}],"Select":[sum,count,explicit,group],"OrderBy":[{"Expression":sum}]});
            let config = json!({"name":"v","singleVisual":{"visualType":"tableEx","prototypeQuery":query,"projections":{"Values":[{"queryRef":"total"},{"queryRef":"orders"}]}}});
            let command = json!({"Commands":[{"SemanticQueryDataShapeCommand":{"Query":query}}]});
            dir.write("Test.Report/report.json",&json!({"sections":[{"name":"p","displayName":"Overview","visualContainers":[{"config":config.to_string(),"query":command.to_string()}]}]}).to_string());
        } else {
            dir.write("Test.Report/definition/report.json", "{}");
            dir.write(
                "Test.Report/definition/pages/Page/page.json",
                r#"{"name":"p","displayName":"Overview"}"#,
            );
            let visual = json!({"name":"v","visual":{"visualType":"tableEx","query":{"queryState":{"Values":{"projections":[{"field":sum},{"field":count},{"field":explicit},{"field":group}]}},"sortDefinition":{"sort":[{"field":sum,"direction":"Ascending"}]}}}});
            dir.write(
                "Test.Report/definition/pages/Page/visuals/Card/visual.json",
                &visual.to_string(),
            );
        }
        let args = ["Test.Report", "--enable-rule", ID, "--json"];
        let result = document(cli(&dir, &args, 1));
        validate_result(&result);
        let rows = result["findings"].as_array().unwrap();
        assert_eq!(rows.len(), 2, "{rows:?}");
        for (row, expected) in rows
            .iter()
            .zip(["Count('Sales'[Order])", "Sum('Sales'[Amount])"])
        {
            assert_eq!(row["rule_id"], ID);
            assert_eq!(row["owner"], format!("p/v/Values · {expected}"));
            assert!(row["label"].as_str().unwrap().contains("Overview"));
            let file = std::fs::read(row["location"]["path"].as_str().unwrap()).unwrap();
            let raw: Value = serde_json::from_slice(&file).unwrap();
            let pointer = row["location"]["pointer"].as_str().unwrap();
            assert!(raw.pointer(pointer).is_some(), "{pointer}");
            assert!(pointer.ends_with(if legacy {
                "/config"
            } else {
                "/field/Aggregation"
            }));
        }
        let sarif = document(cli(
            &dir,
            &["Test.Report", "--enable-rule", ID, "--sarif"],
            1,
        ));
        assert_eq!(
            sarif["runs"][0]["results"][0]["properties"]["jsonPointer"],
            rows[0]["location"]["pointer"]
        );
        dir.write(
            "ripbi.toml",
            &format!("[lint.rules.{ID}]\nignore=['p/v']\n"),
        );
        let ignored = document(cli(&dir, &args, 0));
        assert_eq!(ignored["suppressed"], 2);
    }
}

#[test]
fn unknown_aggregation_function_marks_coverage_incomplete_without_guessing() {
    let dir = TempDir::new("aggregation-drift");
    dir.write("Test.Report/definition/report.json", "{}");
    dir.write(
        "Test.Report/definition/pages/p/page.json",
        r#"{"name":"p"}"#,
    );
    dir.write("Test.Report/definition/pages/p/visuals/v/visual.json",r#"{"name":"v","visual":{"visualType":"card","query":{"queryState":{"Y":{"projections":[{"field":{"Aggregation":{"Function":99,"Expression":{"Column":{"Expression":{"SourceRef":{"Entity":"Sales"}},"Property":"Amount"}}}}}]}}}}}"#);
    let id = "RIPBI_IMPLICIT_AGGREGATION";
    let result = document(cli(
        &dir,
        &["Test.Report", "--enable-rule", id, "--json", "--strict"],
        2,
    ));
    assert_eq!(result["findings"], json!([]));
    let coverage = result["coverage"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["rule_id"] == id)
        .unwrap();
    assert_eq!(coverage["status"], "incomplete");
}

#[test]
fn cli_reports_expected_owners_source_locations_and_verdicts() {
    let dir = project("lint-owners");
    let report = document(cli(&dir, &["Lint.pbip", "--json", "--fail-on", "info"], 1));
    validate_result(&report);
    let findings = report["findings"].as_array().unwrap();
    assert_eq!(findings.len(), 2);
    let measure = findings.iter().find(|f| f["rule_id"] == DAX).unwrap();
    assert_eq!(measure["owner"], "'Sales'[Debug Margin]");
    assert_eq!(measure["location"]["line"], 4);
    let page = findings.iter().find(|f| f["rule_id"] == PAGE).unwrap();
    assert_eq!(page["owner"], "Tip");
    assert_eq!(page["location"]["pointer"], "/type");
    let plain = cli(&dir, &["Lint.pbip", "--plain", "--fail-on", "error"], 0);
    let rows = String::from_utf8(plain.stdout).unwrap();
    assert_eq!(rows.lines().count(), 2);
    for row in rows.lines() {
        let fields: Vec<_> = row.split('\t').collect();
        assert_eq!(fields.len(), 6, "{row}");
        let (severity, owner, location) = match fields[0] {
            PAGE => ("warning", "Tip", "page.json#/type"),
            DAX => ("info", "'Sales'[Debug Margin]", "Sales.tmdl:4"),
            id => panic!("unexpected rule ID {id}"),
        };
        assert_eq!((fields[1], fields[2]), (severity, owner));
        assert!(fields[3].ends_with(location), "{row}");
        assert!(!fields[4].is_empty());
        assert!(fields[5].is_empty());
    }
    let quiet = cli(&dir, &["Lint.pbip", "--quiet"], 1);
    assert!(quiet.stdout.is_empty() && quiet.stderr.is_empty());
    let sarif = document(cli(&dir, &["Lint.pbip", "--sarif"], 1));
    let schema: Value =
        serde_json::from_str(include_str!("fixtures/sarif-schema-2.1.0.json")).unwrap();
    jsonschema::draft4::new(&schema)
        .unwrap()
        .validate(&sarif)
        .unwrap();
    assert_eq!(sarif["runs"][0]["results"].as_array().unwrap().len(), 2);
}

#[test]
fn human_output_shows_the_issue_and_fix_with_one_hint_for_details() {
    let dir = project("lint-readable");
    let file = "Lint.Report/definition/pages/Tip/page.json";
    dir.write(
        file,
        r#"{"name":"Tip","displayName":"Help page","type":"Tooltip"}"#,
    );
    let out = cli(&dir, &["Lint.pbip", "--no-color"], 1);
    let text = String::from_utf8(out.stdout).unwrap();
    for (severity, title) in [
        ("Warning", "Visible tooltip or drillthrough page"),
        ("Info", "Debug logging in a measure"),
    ] {
        assert!(
            text.lines()
                .any(|line| line.contains(severity) && line.contains(title)),
            "{text}"
        );
    }
    for expected in [
        "Help page",
        "Hide this tooltip or drillthrough page from report navigation.",
        "'Sales'[Debug Margin]",
        "Remove EVALUATEANDLOG from this measure before publishing.",
        "2 findings · 22 rules run",
    ] {
        assert!(text.contains(expected), "{text}");
    }
    for detail in [PAGE, DAX, "page.json", "/type", "Sales.tmdl"] {
        assert!(!text.contains(detail), "{text}");
    }
    assert_eq!(text.matches("--verbose").count(), 1);

    let singular = cli(&dir, &["Lint.pbip", "--no-color", "--ignore-rule", DAX], 1);
    let singular = String::from_utf8(singular.stdout).unwrap();
    assert!(singular.contains("1 finding · 22 rules run"), "{singular}");
}

#[test]
fn verbose_output_exposes_relative_source_files_and_rule_ids() {
    let dir = project("lint-detail");
    let out = cli(&dir, &["Lint.pbip", "--verbose", "--no-color"], 1);
    let text = String::from_utf8(out.stdout).unwrap().replace('\\', "/");
    for expected in [
        PAGE,
        DAX,
        "Lint.Report/definition/pages/Tip/page.json",
        "/type",
        "Lint.SemanticModel/definition/tables/Sales.tmdl:4",
    ] {
        assert!(text.contains(expected), "{text}");
    }
    assert!(
        !text.contains(&dir.0.to_string_lossy().replace('\\', "/")),
        "{text}"
    );
}

#[test]
fn human_summary_explains_why_visible_findings_pass_the_gate() {
    let dir = project("lint-threshold");
    let out = cli(&dir, &["Lint.pbip", "--no-color", "--fail-on", "error"], 0);
    let text = String::from_utf8(out.stdout).unwrap().to_lowercase();
    assert!(text.contains("2 findings · 22 rules run"), "{text}");
    assert!(
        text.lines()
            .any(|line| line.contains("threshold") && line.contains("error")),
        "{text}"
    );
}

#[test]
fn ignores_accumulate_and_remain_reversible_across_cli_processes() {
    let dir = project("lint-ignores");
    cli(&dir, &["ignore", DAX, "--model", "Lint.SemanticModel"], 0);
    cli(&dir, &["ignore", DAX, "--user"], 0);
    let first = document(cli(&dir, &["Lint.pbip", "--show-suppressed", "--json"], 1));
    validate_result(&first);
    let debug = first["findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["rule_id"] == DAX)
        .unwrap();
    assert_eq!(debug["suppressions"].as_array().unwrap().len(), 2);
    cli(
        &dir,
        &["unignore", DAX, "--model", "Lint.SemanticModel/definition"],
        0,
    );
    let personal = document(cli(&dir, &["Lint.pbip", "--json"], 1));
    assert_eq!(personal["suppressed"], 1);
    let isolated = document(cli(&dir, &["Lint.pbip", "--no-user-config", "--json"], 1));
    assert_eq!(isolated["suppressed"], 0);
    cli(&dir, &["unignore", DAX, "--user"], 0);
    cli(&dir, &["ignore", PAGE, "--project"], 0);
    let ignored = document(cli(
        &dir,
        &[
            "Lint.pbip",
            "--ignore-rule",
            DAX,
            "--json",
            "--fail-on",
            "info",
        ],
        0,
    ));
    assert_eq!(ignored["suppressed"], 2);
    assert!(ignored["findings"].as_array().unwrap().is_empty());
}

#[test]
fn custom_column_pack_matches_editor_schema_and_runtime() {
    let dir = TempDir::new("lint-column-pack");
    dir.write("ripbi.toml", "[lint]\ndefaults = false\n");
    let model = json!({"model":{"tables":[{"name":"Sales","columns":[
        {"name":"Order Cost","dataType":"double","sourceColumn":"Cost"},
        {"name":"Order ID","dataType":"int64","sourceColumn":"ID"},
        {"name":"Order Discount","dataType":"double","sourceColumn":"Discount","isHidden":true}
    ]}]}});
    dir.write("model.bim", &model.to_string());
    let mut pack = json!({"version":1,"rules":[{
        "id":"TEAM_ORDER_PRECISION","title":"Review amount precision","scope":"model.column",
        "severity":"error","message":"Review the decimal precision of this column.",
        "when":{"all":[{"field":"name","starts_with":"Order"},
                       {"field":"floating_point","eq":true},
                       {"not":{"field":"hidden","eq":true}}]}
    }]});
    let schema: Value =
        serde_json::from_str(include_str!("../docs/lint-rule-pack.schema.json")).unwrap();
    let validator = jsonschema::validator_for(&schema).unwrap();
    validator.validate(&pack).unwrap();
    dir.write("team.json", &pack.to_string());
    let result = document(cli(
        &dir,
        &["model.bim", "--pack", "team.json", "--json"],
        1,
    ));
    let findings = result["findings"].as_array().unwrap();
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0]["owner"], "'Sales'[Order Cost]");

    pack["rules"][0]["when"] = json!({"field":"floating_point","gt":0});
    assert!(!validator.is_valid(&pack));
    dir.write("team.json", &pack.to_string());
    cli(&dir, &["validate", "--pack", "team.json"], 2);
}

#[test]
fn yaml_and_json_packs_share_predicates_and_validation() {
    let dir = project("lint-packs");
    dir.write("ripbi.toml", "[lint]\ndefaults = false\n");
    dir.write("team.yaml","version: 1\nrules:\n  - id: TEAM\n    title: Page count\n    severity: warning\n    scope: report\n    when: {field: desktop_page_count, gt: 2}\n    message: Review pages.\n");
    let json_pack = json!({"version":1,"rules":[{"id":"TEAM","title":"Page count","severity":"warning","scope":"report","when":{"field":"desktop_page_count","gt":2},"message":"Review pages."}]});
    dir.write("team.json", &json_pack.to_string());
    let schema: Value =
        serde_json::from_str(include_str!("../docs/lint-rule-pack.schema.json")).unwrap();
    jsonschema::validator_for(&schema)
        .unwrap()
        .validate(&json_pack)
        .unwrap();
    for file in ["team.yaml", "team.json"] {
        let valid = document(cli(&dir, &["validate", "--pack", file, "--json"], 0));
        assert_eq!(valid["rule_count"], 1);
        let run = document(cli(&dir, &["Lint.pbip", "--pack", file, "--json"], 1));
        assert_eq!(run["findings"].as_array().unwrap().len(), 1);
        assert_eq!(run["findings"][0]["owner"], "report");
        assert_eq!(run["findings"][0]["rule_id"], "TEAM");
    }
    let rules = document(cli(&dir, &["rules", "--pack", "team.yaml", "--json"], 0));
    assert_eq!(rules["rules"][0]["id"], "TEAM");
    cli(
        &dir,
        &["validate", "--pack", "team.yaml", "--pack", "team.json"],
        2,
    );
    dir.write(
        "bad.json",
        &json_pack
            .to_string()
            .replace("desktop_page_count", "unknown_field"),
    );
    let bad = cli(&dir, &["validate", "--pack", "bad.json"], 2);
    let diagnostic = String::from_utf8(bad.stderr).unwrap();
    assert!(
        diagnostic.contains("bad.json")
            && diagnostic.contains("unknown_field")
            && diagnostic.contains("TEAM")
    );
}

#[test]
fn incomplete_coverage_precedes_the_findings_exit_code() {
    let dir = project("lint-coverage");
    dir.write(
        "Lint.Report/definition/pages/Tip/visuals/Corrupt/visual.json",
        "{",
    );
    let report = document(cli(&dir, &["Lint.pbip", "--strict", "--json"], 2));
    assert_eq!(report["verdict"], "incomplete");
    assert!(
        report["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["rule_id"] == PAGE)
    );
    assert!(
        report["coverage"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["status"] == "incomplete")
    );
    let plain_text = cli(&dir, &["Lint.pbip", "--no-color", "--strict"], 2);
    let text = String::from_utf8(plain_text.stdout).unwrap().to_lowercase();
    assert!(text.contains("incomplete"), "{text}");
}

#[test]
fn subcommand_options_require_explicit_destinations_and_conflicting_formats_fail() {
    let dir = project("lint-args");
    for args in [
        vec!["ignore", DAX],
        vec!["ignore", DAX, "--project", "--user"],
        vec!["validate"],
        vec!["rules", "--enabled", "--disabled"],
        vec!["rules", "--severity", "critical"],
        vec!["Lint.pbip", "--sarif", "--json"],
        vec!["Lint.pbip", "--plain", "--json"],
    ] {
        cli(&dir, &args, 2);
    }
}

#[test]
fn rule_filters_use_effective_settings_and_preserve_severity_order_in_both_formats() {
    let dir = project("lint-rule-filters");
    const DUPLICATE: &str = "AVOID_DUPLICATE_MEASURES";
    const CALC: &str = "CALCULATION_GROUPS_WITH_NO_CALCULATION_ITEMS";
    dir.write(
        "ripbi.toml",
        &format!(
            "[lint]\nprofile='minimal'\n\
             [lint.rules.{DAX}]\nseverity='error'\n\
             [lint.rules.{PAGE}]\nseverity='error'\n\
             [lint.rules.{CALC}]\nseverity='warning'\n\
             [lint.rules.{DUPLICATE}]\nenabled=true\nseverity='info'\n"
        ),
    );
    let check = |filters: &[&str], expected: &[&str]| {
        let mut args = vec!["rules", "Lint.pbip"];
        args.extend_from_slice(filters);
        let text = String::from_utf8(cli(&dir, &args, 0).stdout).unwrap();
        let ids: Vec<_> = text
            .lines()
            .filter(|line| !line.starts_with(' '))
            .filter_map(|line| line.split_once("  ").map(|(id, _)| id))
            .collect();
        assert_eq!(ids, expected, "{text}");
        if expected.is_empty() {
            assert!(text.contains("No rules match"), "{text}");
        }

        args.push("--json");
        let catalog = document(cli(&dir, &args, 0));
        assert_eq!(catalog["schema_version"], 1);
        assert_eq!(catalog["profile"], "minimal");
        let ids: Vec<_> = catalog["rules"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, expected);
    };
    check(&["--enabled"], &[DAX, PAGE, CALC, DUPLICATE]);
    check(
        &[
            "--enabled",
            "--severity",
            "error",
            "--search",
            "TOOLtip report.page",
        ],
        &[PAGE],
    );
    check(&["--enabled", "--severity", "warning"], &[CALC]);
    check(&["--enabled", "--severity", "info"], &[DUPLICATE]);
    check(
        &["--enabled", "--search", "model.measure duplicate"],
        &[DUPLICATE],
    );
    check(
        &["--disabled", "--search", "unused custom visuals"],
        &["REMOVE_UNUSED_CUSTOM_VISUALS"],
    );
    check(&["--disabled", "--search", "duplicate measure"], &[]);
}

#[test]
fn revenue_opportunities_pbip_and_pbix_agree_on_the_one_visible_drillthrough_page() {
    // This Microsoft sample has the same page definitions in both formats.
    let samples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples");
    let dir = TempDir::new("lint-revenue");
    for extension in ["pbip", "pbix"] {
        let path = samples.join(format!("Revenue Opportunities.{extension}"));
        let doc = document(cli(
            &dir,
            &[path.to_str().unwrap(), "--json", "--no-user-config"],
            1,
        ));
        let owners: Vec<_> = doc["findings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["rule_id"] == PAGE)
            .map(|f| f["owner"].as_str().unwrap())
            .collect();
        assert_eq!(owners, ["ReportSection9380eec50a2a0165bb4b"]);
    }
}

#[test]
fn profiles_select_the_pinned_catalogs_and_preserve_explicit_overrides() {
    use std::collections::BTreeSet;
    let dir = project("lint-profiles");
    let selection = |profile: &str| {
        let doc = document(cli(&dir, &["rules", "--profile", profile, "--json"], 0));
        assert_eq!(doc["profile"], profile);
        doc["rules"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| r["enabled"] == true)
            .map(|r| r["id"].as_str().unwrap().to_owned())
            .collect::<BTreeSet<_>>()
    };
    let minimal = selection("minimal");
    let essential = selection("essential");
    let full = selection("full");
    let default_catalog = document(cli(&dir, &["rules", "--json"], 0));
    let essential_catalog = document(cli(&dir, &["rules", "--profile", "essential", "--json"], 0));
    assert_eq!(default_catalog, essential_catalog);
    let pinned: BTreeSet<_> = include_str!("fixtures/lint-bundled-ids.txt")
        .lines()
        .filter(|s| !s.starts_with('#'))
        .map(str::to_owned)
        .collect();
    assert_eq!(minimal.len(), 3);
    assert!(minimal.is_subset(&essential));
    assert_eq!(essential.len(), 22);
    let guide = include_str!("../docs/lint.md");
    let mut lines = guide.lines();
    assert!(lines.any(|line| line == "### Why these rules are Essential"));
    let documented: BTreeSet<_> = lines
        .take_while(|line| !line.starts_with("## "))
        .filter_map(|line| line.strip_prefix("| `")?.split_once("` |"))
        .map(|(id, _)| id.to_owned())
        .collect();
    assert_eq!(essential, documented, "give each default rule a rationale");
    assert!(essential.is_subset(&full) && essential.len() < full.len());
    assert_eq!(full, pinned);
    assert_eq!(full.len(), 87);
    dir.write("personal/ripbi/lint.toml", "[lint]\nprofile='minimal'\n");
    let personal = document(cli(&dir, &["rules", "--json"], 0));
    assert_eq!(personal["profile"], "minimal");
    dir.write(
        "ripbi.toml",
        "[lint]\nprofile='full'\n[lint.rules.HIDE_TOOLTIP_DRILLTROUGH_PAGES]\nenabled=false\n",
    );
    let configured = document(cli(&dir, &["rules", "--json"], 0));
    assert_eq!(configured["profile"], "full");
    let run = document(cli(
        &dir,
        &["Lint.pbip", "--profile", "minimal", "--json"],
        0,
    ));
    validate_result(&run);
    assert_eq!(run["profile"], "minimal");
    assert_eq!(
        run["rules"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| r["enabled"] == true)
            .count(),
        2
    );
    assert!(
        run["findings"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["rule_id"] != PAGE)
    );
    let err = cli(&dir, &["rules", "--profile", "typo"], 2);
    assert!(String::from_utf8_lossy(&err.stderr).contains("full"));
}

#[test]
fn every_bundled_rule_can_be_expressed_in_the_published_pack_schema() {
    let schema: Value =
        serde_json::from_str(include_str!("../docs/lint-rule-pack.schema.json")).unwrap();
    let validator = jsonschema::validator_for(&schema).unwrap();
    for rule in ripbi_core::lint::curated_rules() {
        let id = rule.id.clone();
        let data = json!({"version":1,"rules":[rule]});
        assert!(
            validator.is_valid(&data),
            "pack schema rejects bundled rule {id}: {data}"
        );
    }
}

#[test]
fn model_only_cleanup_matches_the_golden_with_storage_and_scoped_suppressions() {
    const VAR: &str = "RIPBI_UNUSED_DAX_VARIABLE";
    const ORPHAN: &str = "RIPBI_MODEL_INTERNAL_ORPHAN";
    let dir = TempDir::new("lint-cleanup");
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    dir.copy_tree(&fixtures.join("lint-cleanup"));
    std::fs::copy(
        fixtures.join("../../../ripbi-core/tests/fixtures/vpax/tiny.vpax"),
        dir.0.join("tiny.vpax"),
    )
    .unwrap();
    let args = [
        "--model",
        "model.bim",
        "--enable-rule",
        VAR,
        "--stats-from",
        "tiny.vpax",
        "--show-suppressed",
        "--json",
    ];
    let mut result = document(cli(&dir, &args, 1));
    validate_result(&result);
    assert_eq!(document(cli(&dir, &args, 1)), result);
    assert_eq!(result["suppressed"], 1);
    // Keep only the machine-dependent prefix out of the committed golden.
    for row in result["findings"].as_array_mut().unwrap() {
        for pointer in ["/artifact", "/location/path"] {
            let path = row.pointer_mut(pointer).unwrap();
            assert!(Path::new(path.as_str().unwrap()).ends_with("model.bim"));
            *path = json!("model.bim");
        }
    }
    let golden: Value =
        serde_json::from_str(include_str!("fixtures/lint-cleanup/findings.json")).unwrap();
    assert_eq!(result["findings"], golden);

    let defaults = document(cli(
        &dir,
        &[
            "--model",
            "model.bim",
            "--ruleset",
            "default",
            "--disable-rule",
            VAR,
            "--min-severity",
            "error",
            "--json",
        ],
        0,
    ));
    assert_eq!(defaults["profile"], "essential");
    assert!(
        defaults["findings"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["rule_id"] != VAR && r.get("reclaimable").is_none())
    );
    let disabled = document(cli(
        &dir,
        &["--model", "model.bim", "--disable-rule", ORPHAN, "--json"],
        0,
    ));
    assert!(disabled["findings"].as_array().unwrap().is_empty());
    assert!(
        String::from_utf8_lossy(
            &cli(
                &dir,
                &["--model", "model.bim", "--stats-from", "missing.vpax"],
                2
            )
            .stderr
        )
        .contains("cannot read stats")
    );
}

#[test]
fn imported_microsoft_rules_match_the_adventureworks_tabular_editor_capture() {
    let dir = TempDir::new("lint-bpa-reference");
    // Run entirely from a copied model so developer settings in samples/ cannot affect the golden.

    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../samples/AdventureWorks Sales.SemanticModel");
    let model = TempDir(dir.mkdir("AdventureWorks.SemanticModel"));
    model.copy_tree(&source);
    dir.write("ripbi.toml", "[lint]\ndefaults = false\n");
    dir.write(
        "BPARules.json",
        include_str!("../../ripbi-core/src/lint/bpa/BPARules.json"),
    );
    let out = document(cli(
        &dir,
        &[
            "--model",
            "AdventureWorks.SemanticModel",
            "--bpa-rules",
            "BPARules.json",
            "--no-input",
            "--json",
        ],
        1,
    ));
    validate_result(&out);
    let golden: std::collections::BTreeMap<String, Vec<String>> =
        serde_json::from_str(include_str!("fixtures/adventureworks-bpa.json")).unwrap();
    let rules = out["rules"].as_array().unwrap();
    assert_eq!(rules.len(), golden.len());
    let mut skipped = Vec::new();
    for rule in rules {
        let id = rule["id"].as_str().unwrap();
        let coverage = out["coverage"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["rule_id"] == id)
            .unwrap();
        if let Some(reason) = rule["skipped_reason"].as_str() {
            assert_eq!(coverage["status"], "incomplete", "{id}");
            assert!(coverage["reason"].as_str().unwrap().contains(reason));
            skipped.push(id);
            continue;
        }
        assert!(
            coverage["reason"]
                .as_str()
                .is_none_or(|s| !s.contains("compatibility level")),
            "{id}"
        );
        let mut found: Vec<_> = out["findings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["rule_id"] == id)
            .map(|f| f["owner"].as_str().unwrap().to_owned())
            .collect();
        found.sort();
        assert_eq!(found, golden[id], "{id}");
    }
    skipped.sort_unstable();
    assert_eq!(skipped, ["AVOID_DUPLICATE_MEASURES"]);
    assert!(
        out["coverage"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| c["status"] == "evaluated")
            .count()
            >= 57
    );
}

#[test]
fn imported_column_and_division_rules_match_tabular_editor_examples() {
    const COLUMNS: &str = "UNNECESSARY_COLUMNS";
    const DIVISION: &str = "USE_THE_DIVIDE_FUNCTION_FOR_DIVISION";
    let dir = TempDir::new("lint-bpa-columns-division");
    dir.write("model.bim", include_str!("fixtures/bpa-import-model.bim"));
    dir.write("ripbi.toml", "[lint]\ndefaults = false\n");
    let mut rules: Vec<Value> =
        serde_json::from_str(include_str!("../../ripbi-core/src/lint/bpa/BPARules.json")).unwrap();
    rules.retain(|rule| rule["ID"] == COLUMNS || rule["ID"] == DIVISION);
    dir.write("team.json", &serde_json::to_string(&rules).unwrap());
    let result = document(cli(
        &dir,
        &["--model", "model.bim", "--bpa-rules", "team.json", "--json"],
        1,
    ));
    let owners = |id: &str| -> Vec<&str> {
        result["findings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["rule_id"] == id)
            .map(|row| row["owner"].as_str().unwrap())
            .collect()
    };
    // BPALib's reference run also matches the literal and the slash at end of input.
    assert_eq!(owners(COLUMNS), ["'Sales'[Draft]"]);
    assert_eq!(
        owners(DIVISION),
        [
            "'Sales'[Fraction]",
            "'Sales'[Literal]",
            "'Sales'[Ratio]",
            "'Sales'[Trailing slash]",
            "calculation item 'Calculations'[Half]"
        ]
    );
    assert!(
        result["coverage"]
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row["status"] == "evaluated")
    );
}

#[test]
fn custom_bpa_rules_use_the_file_expression_scope_and_compatibility() {
    let dir = TempDir::new("lint-bpa-custom");
    dir.write("model.bim",r#"{"compatibilityLevel":1500,"model":{"tables":[{"name":"Sales","columns":[{"name":"Amount","dataType":"double","sourceColumn":"amount"}],"measures":[{"name":"Base","expression":"1"},{"name":"Draft net","expression":"[Base]+1","annotations":[{"name":"BestPracticeAnalyzer_IgnoreRules","value":"{\"RuleIDs\":[\"TEAM_PREFIX\"]}"}]}]}]}}"#);
    let rule = |id: &str, scope: &str, expression: &str| json!({"ID":id,"Name":id,"Category":"Team","Severity":2,"Scope":scope,"Expression":expression,"FixExpression":"Name = \"changed\""});
    let mut higher = rule("FUTURE", "Measure", "true");
    higher["CompatibilityLevel"] = json!(1600);
    let rows = json!([
        rule(DAX, "Measure", r#"Name.EndsWith("net")"#),
        rule(
            "TEAM_PREFIX",
            "Measures",
            r#"Table.Name == "Sales" and Name.StartsWith("Draft")"#
        ),
        rule(
            "TEAM_COLUMNS",
            "Table",
            r#"Columns.Any(DataType = DataType.Double and Name.Contains("mou")) and Measures.Count() >= 2"#
        ),
        rule("TEAM_RE", "Measure", r#"RegEx.IsMatch(Name,"(?i)^base$")"#),
        rule("TEAM_REFERENCED", "Measure", "ReferencedBy.Any()"),
        rule("TEAM_DEPENDS", "Measure", "DependsOn.Count > 0"),
        rule("TEAM_UNKNOWN", "Measure", "UnknownHelper(Name)"),
        higher
    ]);
    dir.write("team.json", &format!("\u{feff}{rows}"));
    let args = [
        "--model",
        "model.bim",
        "--bpa-rules",
        "team.json",
        "--show-suppressed",
        "--json",
    ];
    let result = document(cli(&dir, &args, 1));
    validate_result(&result);
    for (id, owner) in [
        (DAX, "'Sales'[Draft net]"),
        ("TEAM_PREFIX", "'Sales'[Draft net]"),
        ("TEAM_COLUMNS", "table 'Sales'"),
        ("TEAM_RE", "'Sales'[Base]"),
        ("TEAM_REFERENCED", "'Sales'[Base]"),
        ("TEAM_DEPENDS", "'Sales'[Draft net]"),
    ] {
        let found: Vec<_> = result["findings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["rule_id"] == id)
            .collect();
        assert_eq!(found.len(), 1, "{id}");
        assert_eq!(found[0]["owner"], owner, "{id}");
        assert_eq!(
            !found[0]["suppressions"].as_array().unwrap().is_empty(),
            id == "TEAM_PREFIX"
        );
    }
    let coverage = result["coverage"].as_array().unwrap();
    let future = coverage.iter().find(|c| c["rule_id"] == "FUTURE").unwrap();
    assert_eq!(future["status"], "inapplicable");
    assert!(future["reason"].as_str().unwrap().contains("1600"));
    let validated = document(cli(
        &dir,
        &["validate", "--bpa-rules", "team.json", "--json"],
        0,
    ));
    assert!(
        validated["skipped_rules"]["TEAM_UNKNOWN"]
            .as_str()
            .unwrap()
            .contains("UnknownHelper")
    );
    let mut strict = args.to_vec();
    strict.push("--strict");
    cli(&dir, &strict, 2);
    let sarif = document(cli(
        &dir,
        &[
            "--model",
            "model.bim",
            "--bpa-rules",
            "team.json",
            "--sarif",
        ],
        1,
    ));
    assert!(
        sarif["runs"][0]["results"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["ruleId"] == "TEAM_RE")
    );
}
