//! Integration tests for `ripbi scan` against the broken-visual PBIP fixture
//! (issue #60): field bindings that no longer resolve in the model surface as
//! `broken_visual` findings — advisory by default (they never change the exit
//! code), gating under `--broken` exactly the way type selection gates its
//! kinds. The fixture carries one healthy card (V1 → `Total`), one card on a
//! dropped column (V2 → `Sales.Color`), one card on a measure whose own DAX
//! is broken (V3 → `Broken Total`), and one KPI-style card (V4 → `Total
//! Goal`), which must resolve rather than flag.

#[expect(dead_code, reason = "other test binaries use these helpers")]
mod common;

use std::path::PathBuf;

use ripbi_cli::cli::ScanArgs;

use common::{
    TempDir, auto_datetime_pbip, broken_visual_pbip, by_path, field_parameters_pbip, json_payload,
    mini_pbip, report_into, run_scan, scan_path,
};

fn fixture_args(path: impl Into<PathBuf>) -> ScanArgs {
    ScanArgs {
        path: Some(path.into()),
        ..ScanArgs::default()
    }
}

fn json_args(path: impl Into<PathBuf>) -> ScanArgs {
    ScanArgs {
        json: true,
        path: Some(path.into()),
        ..ScanArgs::default()
    }
}

#[test]
fn an_unbound_broken_measure_is_an_artifact_finding_without_a_visual_finding() {
    let temp = TempDir::new("unbound-broken-artifact");
    temp.copy_tree(&mini_pbip());
    let table = temp
        .0
        .join("Mini.SemanticModel/definition/tables/Sales.tmdl");
    let source = std::fs::read_to_string(&table).expect("read table");
    std::fs::write(
        &table,
        source.replace(
            "column Amount",
            "measure 'Unbound Broken' = SUM('Sales'[Gone])\n\n\tcolumn Amount",
        ),
    )
    .expect("add unbound measure");

    let args = ScanArgs {
        json: true,
        broken: true,
        path: Some(temp.0.join("Mini.pbip")),
        ..ScanArgs::default()
    };
    let (code, stdout, _) = run_scan(&args, &temp.0, "");
    let payload = json_payload(&stdout);
    assert_eq!(code, 1);
    assert_eq!(payload["summary"]["broken"], 0);
    assert_eq!(payload["summary"]["broken_artifacts"], 1);
    assert_eq!(
        payload["broken_artifacts"][0]["id"],
        "'Sales'[Unbound Broken]"
    );
    assert_eq!(payload["summary"]["unused"], 0, "--broken hides unused");

    let args = ScanArgs {
        json: true,
        types: vec!["measure".to_string()],
        path: Some(temp.0.join("Mini.pbip")),
        ..ScanArgs::default()
    };
    let (_, stdout, _) = run_scan(&args, &temp.0, "");
    let payload = json_payload(&stdout);
    assert_eq!(payload["summary"]["broken_artifacts"], 0);
    assert_eq!(payload["summary"]["broken_artifacts_total"], 1);

    temp.write(
        "ripbi.toml",
        "target = \"Mini.SemanticModel\"\n\n[scan]\nignore = [\"*Unbound Broken*\"]\n",
    );
    let (_, stdout, _) = run_scan(&json_args(temp.0.join("Mini.pbip")), &temp.0, "");
    let payload = json_payload(&stdout);
    assert_eq!(payload["summary"]["broken_artifacts"], 0);
    assert_eq!(payload["summary"]["broken_artifacts_total"], 1);
}

#[test]
fn report_measure_breakage_is_scoped_to_its_report_in_scan_output() {
    let temp = TempDir::new("report-measure-identity");
    temp.copy_tree(&broken_visual_pbip());
    let reference = by_path("../Broken.SemanticModel");
    let healthy = report_into(&temp.0, "Healthy.Report", Some(&reference));
    let broken = report_into(&temp.0, "Other.Report", Some(&reference));
    for report in [&healthy, &broken] {
        let visual = report.join("definition/pages/P1/visuals/V1/visual.json");
        let source = std::fs::read_to_string(&visual).expect("read visual");
        std::fs::write(&visual, source.replace("Total", "Local")).expect("bind Local");
    }
    temp.write(
        "Healthy.Report/definition/reportExtensions.json",
        r#"{"entities":[{"measures":[{"name":"Local","expression":"1"}]}]}"#,
    );
    temp.write(
        "Other.Report/definition/reportExtensions.json",
        r#"{"entities":[{"measures":[{"name":"Local","expression":"SUM('Sales'[Gone])"}]}]}"#,
    );

    let args = ScanArgs {
        json: true,
        broken: true,
        model: Some(temp.0.join("Broken.SemanticModel")),
        reports: vec![healthy.clone(), broken.clone()],
        ..ScanArgs::default()
    };
    let (code, stdout, _) = run_scan(&args, &temp.0, "");
    assert_eq!(code, 1, "the broken report's measure gates");
    let payload = json_payload(&stdout);
    let locals: Vec<_> = payload["broken_artifacts"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["id"] == "report measure 'Local'")
        .collect();
    assert_eq!(locals.len(), 1, "one report's Local is broken: {stdout}");
    assert_eq!(locals[0]["report"], broken.display().to_string());
    let inherited: Vec<_> = payload["broken"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["bound_artifact"] == "report measure 'Local'")
        .collect();
    assert_eq!(
        inherited.len(),
        1,
        "only one visual inherits Local: {stdout}"
    );
    assert_eq!(
        inherited[0]["bound_artifact_report"],
        broken.display().to_string()
    );

    let args = ScanArgs {
        plain: true,
        broken: true,
        model: Some(temp.0.join("Broken.SemanticModel")),
        reports: vec![healthy, broken.clone()],
        ..ScanArgs::default()
    };
    let (_, plain, _) = run_scan(&args, &temp.0, "");
    assert!(
        plain.contains(&format!(
            "broken_artifact\treport measure 'Local'\t{}",
            broken.display()
        )),
        "report path is the third field: {plain}"
    );
}

fn broken_targets(payload: &serde_json::Value) -> Vec<&str> {
    payload["broken"]
        .as_array()
        .expect("broken array")
        .iter()
        .map(|binding| binding["target"].as_str().expect("broken target"))
        .collect()
}

#[test]
fn matching_sites_in_same_named_reports_retain_their_owning_paths() {
    let temp = TempDir::new("broken-report-locations");
    temp.copy_tree(&broken_visual_pbip());
    let model = temp.0.join("Broken.SemanticModel");
    let reference = by_path("../../Broken.SemanticModel");
    let reports = ["east/Monthly.Report", "west/Monthly.Report"]
        .map(|name| report_into(&temp.0, name, Some(&reference)));
    for path in &reports {
        let visual = path.join("definition/pages/P1/visuals/V1/visual.json");
        let contents = std::fs::read_to_string(&visual).unwrap();
        std::fs::write(visual, contents.replace("Total", "Missing Measure")).unwrap();
        std::fs::write(
            path.join("definition/reportExtensions.json"),
            r#"{"entities":[{"measures":[{"name":"Local","expression":"SUM('Sales'[Gone])"}]}]}"#,
        )
        .unwrap();
    }

    let request = ripbi_app::scan::ScanRequest {
        cwd: temp.0.clone(),
        model: Some(model),
        reports: reports.to_vec(),
        locate: true,
        ..Default::default()
    };
    let ripbi_app::scan::Scan::Done(scan) = ripbi_app::scan::run(&request, &mut ()).unwrap() else {
        panic!("expected report scan");
    };
    let origins: std::collections::BTreeSet<_> = scan
        .output
        .broken
        .iter()
        .filter(|binding| binding.target.contains("Missing Measure"))
        .map(|binding| std::path::Path::new(&binding.report))
        .collect();
    assert_eq!(
        origins,
        reports.iter().map(|report| report.as_path()).collect()
    );

    let artifacts: Vec<_> = scan
        .output
        .broken_artifacts
        .iter()
        .filter(|a| a.kind == "report_measure")
        .collect();
    assert_eq!(artifacts.len(), 2);
    for artifact in artifacts {
        let report = std::path::Path::new(artifact.report.as_deref().unwrap());
        assert_eq!(
            artifact.source.as_ref().unwrap().path,
            report.join("definition/reportExtensions.json")
        );
    }

    let mut buffer = Vec::new();
    ripbi_app::sarif::write(
        &mut buffer,
        &scan.output,
        &scan.existing,
        scan.locator.as_ref().unwrap(),
        &temp.0,
    )
    .unwrap();
    let sarif: serde_json::Value = serde_json::from_slice(&buffer).unwrap();
    let results = sarif["runs"][0]["results"].as_array().unwrap();
    for (rule, name, file) in [
        ("RIPBI-BROKEN-VISUAL", "Missing Measure", "report.json"),
        (
            "RIPBI-BROKEN-ARTIFACT",
            "report measure 'Local'",
            "reportExtensions.json",
        ),
    ] {
        let locations: std::collections::BTreeSet<_> = results
            .iter()
            .filter(|result| result["ruleId"] == rule)
            .filter(|result| result["message"]["text"].as_str().unwrap().contains(name))
            .map(|result| {
                result["locations"][0]["physicalLocation"]["artifactLocation"]["uri"]
                    .as_str()
                    .unwrap()
                    .to_string()
            })
            .collect();
        assert_eq!(
            locations,
            ["east", "west"]
                .map(|region| format!("{region}/Monthly.Report/definition/{file}"))
                .into()
        );
    }
}

/// Exactly the two broken bindings, with their reasons: the dropped column,
/// and the measure whose expression names a dropped column (the visual
/// inherits the breakage with the artifact named). The KPI-style `Total
/// Goal` binding resolves and flags nothing; the healthy card is untouched.
#[test]
fn the_fixture_flags_exactly_the_two_broken_bindings() {
    let args = json_args(broken_visual_pbip());
    let (code, stdout, _) = run_scan(&args, &std::env::temp_dir(), "");

    assert_eq!(code, 0, "breakage is advisory by default (issue #60)");
    let payload = json_payload(&stdout);
    assert_eq!(
        broken_targets(&payload),
        ["'Sales'[Color]", "'Sales'[Broken Total]"]
    );

    let color = &payload["broken"][0];
    assert_eq!(color["reason"], "field_not_found");
    assert!(color["bound_artifact"].is_null());
    assert!(
        color["provenance"]
            .as_str()
            .expect("provenance")
            .contains("field well 'Values' — visual 'V2' on page 'P1'"),
        "the site names the visual:\n{color}"
    );
    assert!(
        color["location"]
            .as_str()
            .expect("location")
            .contains("card visual 'Colors sold' (id 'V2') on page 'Overview' (id 'P1')"),
        "the location names the visual and page as Power BI Desktop shows them:\n{color}"
    );

    let broken_total = &payload["broken"][1];
    assert_eq!(broken_total["reason"], "bound_artifact_broken");
    assert_eq!(broken_total["bound_artifact"], "'Sales'[Broken Total]");
    assert!(broken_total["bound_artifact_report"].is_null());
    assert_eq!(payload["summary"]["broken_artifacts"], 1);
    assert_eq!(payload["summary"]["broken_artifacts_total"], 1);
    assert_eq!(payload["broken_artifacts"].as_array().unwrap().len(), 1);
    assert_eq!(
        payload["broken_artifacts"][0]["id"],
        "'Sales'[Broken Total]"
    );
    assert_eq!(payload["broken_artifacts"][0]["type"], "measure");
    assert_eq!(
        payload["broken_artifacts"][0]["unresolved_references"],
        serde_json::json!(["'Sales'[Nope]"])
    );

    // The KPI variant and the healthy card flag nothing; the summary counts
    // what is reported, and the model's objects are all live. The fixture's
    // database carries the standard Fabric metadata keys, so a zero skip
    // count also locks the whitelist end to end.
    assert_eq!(payload["summary"]["broken"], 2);
    assert_eq!(payload["summary"]["broken_artifacts"], 1);
    assert_eq!(payload["summary"]["broken_total"], 2);
    assert_eq!(payload["summary"]["unused"], 0);
    assert_eq!(
        payload["skips"]["count"], 0,
        "standard export metadata must parse silently"
    );
}

/// The human section renders the field, the reason phrase, and the binding
/// site — the provenance the issue promises: page, visual, field, reason.
#[test]
fn the_human_output_names_field_reason_and_site() {
    let (_, stdout, _) = scan_path(&broken_visual_pbip(), &std::env::temp_dir());

    assert!(
        stdout.contains("Broken visual bindings (2)"),
        "section header:\n{stdout}"
    );
    assert!(stdout.contains("Broken artifacts (1)"), "{stdout}");
    assert!(stdout.contains("← 'Sales'[Nope] not found"), "{stdout}");
    assert!(
        stdout.contains("  'Sales'[Color]\n    ← field not found in the model — field well 'Values' — card visual 'Colors sold' (id 'V2') on page 'Overview' (id 'P1')"),
        "the dropped-column binding names the visual and page as Power BI Desktop shows them:\n{stdout}"
    );
    assert!(
        stdout.contains("← bound artifact 'Sales'[Broken Total] has a DAX error — field well 'Values' — card visual 'V3' on page 'Overview' (id 'P1')"),
        "the inherited breakage names the artifact:\n{stdout}"
    );
    assert!(
        !stdout.contains("Total Goal"),
        "the KPI variant resolves, not flags:\n{stdout}"
    );
}

/// `--broken` scopes the run to breakage and gates on it: unused findings
/// are filter-hidden and the exit code follows the broken bindings alone —
/// the mirror image of object type selection.
#[test]
fn broken_scopes_the_run_and_gates_the_exit_code() {
    let args = ScanArgs {
        json: true,
        broken: true,
        path: Some(broken_visual_pbip()),
        ..ScanArgs::default()
    };
    let (code, stdout, _) = run_scan(&args, &std::env::temp_dir(), "");

    assert_eq!(code, 1, "two broken bindings gate the run");
    let payload = json_payload(&stdout);
    assert_eq!(payload["summary"]["broken"], 2);
    assert_eq!(payload["summary"]["unused"], 0);

    let args = ScanArgs {
        plain: true,
        broken: true,
        path: Some(broken_visual_pbip()),
        ..ScanArgs::default()
    };
    let (_, stdout, _) = run_scan(&args, &std::env::temp_dir(), "");
    assert!(
        stdout.contains("broken_visual:field_not_found\t'Sales'[Color]\n"),
        "plain carries the broken records:\n{stdout}"
    );
    assert!(
        stdout.contains("broken_visual:bound_artifact_broken\t'Sales'[Broken Total]\n"),
        "{stdout}"
    );
    assert!(
        stdout.contains("broken_artifact\t'Sales'[Broken Total]\n"),
        "{stdout}"
    );
    assert!(
        !stdout.contains("\nmeasure\t"),
        "--broken hides the unused findings:\n{stdout}"
    );
}

/// In human output a lone `--broken` speaks for its scope: the bindings are
/// listed without a `No unused objects.` line stacked above them (the empty
/// findings list is the filter's doing, not a result), and a run that flags
/// nothing reads `No broken reports or artifacts.` — the placeholder the flag's consumer
/// actually asked about.
#[test]
fn the_broken_only_human_output_speaks_for_its_scope() {
    let args = ScanArgs {
        broken: true,
        path: Some(broken_visual_pbip()),
        ..ScanArgs::default()
    };
    let (code, stdout, _) = run_scan(&args, &std::env::temp_dir(), "");

    assert_eq!(code, 1, "the two broken bindings gate the run");
    assert!(
        stdout.contains("Broken visual bindings (2)"),
        "the bindings are listed:\n{stdout}"
    );
    assert!(
        !stdout.contains("No unused objects"),
        "no reachability verdict in a breakage-scoped run:\n{stdout}"
    );

    let args = ScanArgs {
        broken: true,
        path: Some(field_parameters_pbip()),
        ..ScanArgs::default()
    };
    let (code, stdout, _) = run_scan(&args, &std::env::temp_dir(), "");

    assert_eq!(code, 0, "nothing broken in the machinery fixture");
    assert!(
        stdout.contains("No broken reports or artifacts"),
        "the clean placeholder names the scope:\n{stdout}"
    );
    assert!(!stdout.contains("No unused objects"), ":\n{stdout}");
}

/// The advisory default: a `--broken`-less run over the same fixture exits
/// clean because nothing is *unused* — a repo that was clean before the
/// feature must not start failing (issue #84's constraint, this side).
#[test]
fn breakage_alone_does_not_fail_the_default_exit_code() {
    let args = ScanArgs {
        path: Some(broken_visual_pbip()),
        ..ScanArgs::default()
    };
    let (code, stdout, _) = run_scan(&args, &std::env::temp_dir(), "");

    assert_eq!(code, 0);
    assert!(
        stdout.contains("Broken visual bindings (2)"),
        "the findings still show:\n{stdout}"
    );
}

/// A type flag without `--broken` hides the broken bindings — an
/// unused-only gate never sees them (issue #84's constraint, the other
/// side) — and the JSON summary keeps the totals honest.
#[test]
fn a_type_flag_hides_breakage_into_its_own_count() {
    let args = ScanArgs {
        json: true,
        types: vec!["measure".to_string()],
        path: Some(broken_visual_pbip()),
        ..ScanArgs::default()
    };
    let (code, stdout, _) = run_scan(&args, &std::env::temp_dir(), "");

    assert_eq!(code, 0);
    let payload = json_payload(&stdout);
    assert_eq!(payload["summary"]["broken"], 0);
    assert_eq!(payload["summary"]["broken_total"], 2);
    assert_eq!(payload["summary"]["broken_artifacts"], 0);
    assert_eq!(payload["summary"]["broken_artifacts_total"], 1);
    assert!(
        stdout.contains("\"broken\": []"),
        "the (present, empty) array:\n{stdout}"
    );

    // In human modes the hidden breakage is accounted for like every other
    // summary-arithmetic gap.
    let args = ScanArgs {
        types: vec!["measure".to_string()],
        path: Some(broken_visual_pbip()),
        ..ScanArgs::default()
    };
    let (_, stdout, _) = run_scan(&args, &std::env::temp_dir(), "");
    assert!(
        stdout.contains("(2 broken-visual bindings hidden by type filters)"),
        "the hidden breakage is accounted for:\n{stdout}"
    );
    assert!(stdout.contains("(1 broken artifacts hidden by type filters)"));
}

/// Combining `--broken` with a type flag gates on the union, the same
/// reported-only rule type selection obeys.
#[test]
fn broken_and_a_type_flag_gate_on_their_union() {
    let args = ScanArgs {
        json: true,
        broken: true,
        types: vec!["measure".to_string()],
        path: Some(broken_visual_pbip()),
        ..ScanArgs::default()
    };
    let (code, stdout, _) = run_scan(&args, &std::env::temp_dir(), "");

    assert_eq!(code, 1);
    let payload = json_payload(&stdout);
    assert_eq!(payload["summary"]["broken"], 2);
    assert_eq!(payload["summary"]["broken_artifacts"], 1);
    assert_eq!(
        payload["broken"][1]["reason"], "bound_artifact_broken",
        "the broken records survive the type flag's scoping:\n{stdout}"
    );
}

/// The #52 fixtures pin the resolution side of the precision bar: field
/// parameters and auto date/time hierarchies resolve through their
/// machinery, so neither fixture may grow a broken finding now that misses
/// are reported (issue #60, detection notes).
#[test]
fn the_field_parameter_and_auto_datetime_fixtures_flag_nothing_broken() {
    for (name, path) in [
        ("field parameters", field_parameters_pbip()),
        ("auto date/time", auto_datetime_pbip()),
    ] {
        let args = json_args(path);
        let (_, stdout, _) = run_scan(&args, &std::env::temp_dir(), "");
        let payload = json_payload(&stdout);
        assert_eq!(
            payload["summary"]["broken_total"], 0,
            "{name} machinery must resolve, not flag:\n{stdout}"
        );
        assert_eq!(payload["summary"]["broken_artifacts_total"], 0);
    }
}

/// Issue #60's precision bar, narrowed to the drift that can actually hide a
/// name: an `unknown_property` skip means the object was parsed with its
/// name regardless, so breakage stays reported. The findings still show, and
/// `--strict` still fails on the drift itself.
#[test]
fn an_unknown_property_does_not_suppress_breakage() {
    let temp = TempDir::new("broken-property-drift");
    temp.copy_tree(&broken_visual_pbip());
    // An unknown database property: real drift, recorded as a notice — but
    // it names no object and hides no name.
    let database_tmdl = temp.0.join("Broken.SemanticModel/definition/database.tmdl");
    let text = std::fs::read_to_string(&database_tmdl).expect("read database.tmdl");
    std::fs::write(&database_tmdl, format!("{text}\tfrobnicate: true\n"))
        .expect("write drifted database.tmdl");

    let args = json_args(temp.0.join("Broken.pbip"));
    let (code, stdout, _) = run_scan(&args, &temp.0, "");

    let payload = json_payload(&stdout);
    assert_eq!(code, 0, "nothing unused, breakage advisory");
    assert_eq!(payload["skips"]["count"], 1, "the drift is still recorded");
    assert_eq!(
        payload["summary"]["broken"], 2,
        "property drift does not suppress:\n{stdout}"
    );
    assert_eq!(payload["summary"]["broken_total"], 2);
    assert_eq!(payload["summary"]["broken_artifacts"], 1);

    // --broken still gates on the reported breakage; --strict still fails on
    // the drift notice itself.
    let args = ScanArgs {
        json: true,
        broken: true,
        path: Some(temp.0.join("Broken.pbip")),
        ..ScanArgs::default()
    };
    let (broken_code, _, _) = run_scan(&args, &temp.0, "");
    assert_eq!(broken_code, 1, "the two broken bindings gate");

    let args = ScanArgs {
        strict: true,
        path: Some(temp.0.join("Broken.pbip")),
        ..ScanArgs::default()
    };
    let (strict_code, _, _) = run_scan(&args, &temp.0, "");
    assert_eq!(strict_code, 2, "the drift notice is still strict-fatal");
}

/// Issue #60's precision bar: a "broken" claim fires only when the model
/// ingest was clean. A model whose TMDL carries an unknown property records
/// a skip, and the same broken bindings are suppressed with the count
/// explained — while `--strict` still fails the run on the skips themselves.
#[test]
fn skips_in_the_model_ingest_suppress_breakage() {
    let temp = TempDir::new("broken-suppressed");
    temp.copy_tree(&broken_visual_pbip());
    // An unknown table property: parse drift the engine of issue #60 cannot
    // reason past, recorded as a skip notice.
    let model_tmdl = temp.0.join("Broken.SemanticModel/definition/model.tmdl");
    let text = std::fs::read_to_string(&model_tmdl).expect("read model.tmdl");
    let drifted = text.replace("ref table Sales", "ref table Sales\n\nunknownProp: true");
    std::fs::write(&model_tmdl, drifted).expect("write drifted model.tmdl");

    let args = json_args(temp.0.join("Broken.pbip"));
    let (code, stdout, _) = run_scan(&args, &temp.0, "");

    let payload = json_payload(&stdout);
    assert_eq!(payload["summary"]["broken"], 0, "nothing is claimed");
    assert_eq!(payload["summary"]["broken_total"], 2, "detection still ran");
    assert_eq!(payload["summary"]["broken_artifacts"], 0);
    assert_eq!(payload["summary"]["broken_artifacts_total"], 1);
    assert_eq!(code, 0, "suppressed breakage gates nothing");

    // Human modes explain the suppression, like every summary-arithmetic gap.
    let args = fixture_args(temp.0.join("Broken.pbip"));
    let (_, stdout, _) = run_scan(&args, &temp.0, "");
    assert!(
        stdout.contains("(2 possible broken-visual bindings suppressed — the model ingest reported skips, listed on stderr; --strict fails on those skips)"),
        "the suppression is explained:\n{stdout}"
    );
    assert!(stdout.contains("(1 possible broken artifacts suppressed"));

    // --strict surfaces the skips behind the suppression as the error they
    // are, independent of the breakage machinery.
    let args = ScanArgs {
        strict: true,
        path: Some(temp.0.join("Broken.pbip")),
        ..ScanArgs::default()
    };
    let (strict_code, _, _) = run_scan(&args, &temp.0, "");
    assert_eq!(strict_code, 2);
}

#[test]
fn unknown_iterator_source_is_a_strict_coverage_notice_and_keeps_possible_columns() {
    let temp = TempDir::new("unknown-dax-row-source");
    temp.copy_tree(&mini_pbip());
    let path = temp
        .0
        .join("Mini.SemanticModel/definition/tables/Sales.tmdl");
    let source = std::fs::read_to_string(&path).unwrap().replace(
        "SUM('Sales'[Amount])",
        r#"MAXX(UNION(ROW("Legacy",41), ROW("Legacy",91)), [Legacy])"#,
    );
    std::fs::write(path, source).unwrap();
    let args = json_args(temp.0.join("Mini.pbip"));
    let (_, out, _) = run_scan(&args, &temp.0, "");
    let json = json_payload(&out);
    let notices = json["skips"]["notices"].as_array().unwrap();
    let notice = notices
        .iter()
        .find(|row| row["kind"] == "unknown_dax_row_source")
        .unwrap();
    assert_eq!(notice["location"], "'Sales'[Total]");
    assert!(notice["detail"].as_str().unwrap().contains("[Legacy]"));
    assert_eq!(json["summary"]["broken_artifacts"], 0);
    assert!(
        !json["unused"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["id"] == "'Sales'[Legacy]")
    );
    let (code, _, _) = run_scan(
        &ScanArgs {
            strict: true,
            ..args
        },
        &temp.0,
        "",
    );
    assert_eq!(code, 2);
}

#[test]
fn invalid_column_argument_reaches_cli_output_and_the_bound_visual() {
    let temp = TempDir::new("column-argument");
    temp.copy_tree(&mini_pbip());
    let path = temp
        .0
        .join("Mini.SemanticModel/definition/tables/Sales.tmdl");
    let source = std::fs::read_to_string(&path).unwrap();
    let mut args = json_args(temp.0.join("Mini.pbip"));
    args.broken = true;
    std::fs::write(
        &path,
        source.replace("SUM('Sales'[Amount])", "MAX([Legacy Total])"),
    )
    .unwrap();
    let (code, out, _) = run_scan(&args, &temp.0, "");
    let json = json_payload(&out);
    assert_eq!(code, 1);
    let artifact = &json["broken_artifacts"][0];
    assert_eq!(artifact["id"], "'Sales'[Total]");
    assert_eq!(artifact["unresolved_references"], serde_json::json!([]));
    assert_eq!(
        artifact["invalid_arguments"],
        serde_json::json!([{"function":"MAX","position":1,"argument":"[Legacy Total]","actual":"measure"}])
    );
    assert_eq!(json["broken"][0]["bound_artifact"], "'Sales'[Total]");
    args.json = false;
    let message = "MAX argument 1 requires a column reference. [Legacy Total] is a measure.";
    let markdown = temp.0.join("scan.md");
    args.markdown_file = Some(markdown.clone());
    let (_, out, _) = run_scan(&args, &temp.0, "");
    assert!(out.contains(message), "{out}");
    assert!(std::fs::read_to_string(markdown).unwrap().contains(message));
    args.markdown_file = None;
    args.sarif = true;
    let (_, out, _) = run_scan(&args, &temp.0, "");
    let sarif = json_payload(&out);
    assert!(
        sarif["runs"][0]["results"]
            .as_array()
            .unwrap()
            .iter()
            .any(|issue| issue["message"]["text"]
                .as_str()
                .is_some_and(|text| text.contains(message)))
    );
    args.sarif = false;
    std::fs::write(
        path,
        source.replace("SUM('Sales'[Amount])", "MAX([Legacy Total], 0)"),
    )
    .unwrap();
    let (code, _, _) = run_scan(&args, &temp.0, "");
    assert_eq!(code, 0);
}

#[test]
fn json_distinguishes_a_column_or_table_argument_from_a_scalar_measure() {
    let temp = TempDir::new("table-argument");
    temp.copy_tree(&mini_pbip());
    let path = temp
        .0
        .join("Mini.SemanticModel/definition/tables/Sales.tmdl");
    let source = std::fs::read_to_string(&path).unwrap();
    let mut args = json_args(temp.0.join("Mini.pbip"));
    args.broken = true;
    for (argument, expected_code) in [("[Legacy Total]", 1), ("'Sales'", 0)] {
        std::fs::write(
            &path,
            source.replace(
                "SUM('Sales'[Amount])",
                &format!("COUNTROWS(VALUES({argument}))"),
            ),
        )
        .unwrap();
        let (code, out, _) = run_scan(&args, &temp.0, "");
        assert_eq!(code, expected_code, "{out}");
        if code == 1 {
            let json = json_payload(&out);
            let error = &json["broken_artifacts"][0]["invalid_arguments"][0];
            assert_eq!(error["expected"], "column_or_table");
            assert_eq!(error["actual"], "measure");
            assert_eq!(json["broken"][0]["bound_artifact"], "'Sales'[Total]");
        }
    }
}

#[test]
fn visual_calculation_errors_follow_the_projected_names_and_report_location() {
    use serde_json::json;
    let temp = TempDir::new("visual-calculation-bindings");
    temp.copy_tree(&mini_pbip());
    let path = temp
        .0
        .join("Mini.Report/definition/pages/P1/visuals/V1/visual.json");
    let mut visual: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    visual["visual"]["visualType"] = json!("pivotTable");
    let state = &mut visual["visual"]["query"]["queryState"];
    state["Rows"] = json!({"projections":[{
        "field":{"Column":{"Expression":{"SourceRef":{"Entity":"Sales"}},"Property":"Amount"}},
        "queryRef":"Sales.Amount","nativeQueryRef":"Year"
    }]});
    let values = state["Values"]["projections"].as_array_mut().unwrap();
    values[0]["nativeQueryRef"] = json!("Revenue");
    for (name, expression) in [
        ("Lookup revenue", "LOOKUP([Revenue],[Year],2024)"),
        ("Check level", "ISATLEVEL([Revenue])"),
        ("Missing coordinate", "LOOKUP([Revenue],[Legacy],0)"),
    ] {
        values.push(json!({"field":{"NativeVisualCalculation":{"Name":name,"Language":"dax","Expression":expression}},
                           "queryRef":name,"nativeQueryRef":name}));
    }
    std::fs::write(&path, visual.to_string()).unwrap();
    let args = ScanArgs {
        broken: true,
        ..json_args(temp.0.join("Mini.pbip"))
    };
    let (code, stdout, _) = run_scan(&args, &temp.0, "");
    let payload = json_payload(&stdout);
    assert_eq!(code, 1);
    let broken = payload["broken"].as_array().unwrap();
    assert_eq!(broken.len(), 2, "{stdout}");
    for row in broken {
        assert_eq!(row["reason"], "invalid_visual_calculation");
        let location = row["location"].as_str().unwrap();
        assert!(
            location.contains("P1") && location.contains("V1"),
            "{location}"
        );
    }
    assert!(broken.iter().any(|r| {
        r["detail"]
            .as_str()
            .unwrap()
            .contains("[Revenue]) is a value")
    }));
    assert!(broken.iter().any(|r| {
        r["detail"]
            .as_str()
            .unwrap()
            .contains("[Legacy]) is absent")
    }));
    // When a field parameter supplies the rows, the complete list of names is
    // determined at runtime. The statically projected value still has a known role.
    let mut dynamic = visual.clone();
    dynamic["visual"]["query"]["queryState"]["Rows"]["fieldParameters"] = json!([{
        "index": 0, "length": 1, "parameterExpr": {
            "Column": {"Expression": {"SourceRef": {"Entity": "Sales"}}, "Property": "Amount"}
        }
    }]);
    std::fs::write(&path, dynamic.to_string()).unwrap();
    let (_, stdout, _) = run_scan(&args, &temp.0, "");
    let payload = json_payload(&stdout);
    let broken = payload["broken"].as_array().unwrap();
    assert_eq!(broken.len(), 1, "{stdout}");
    assert!(broken[0]["detail"].as_str().unwrap().contains("ISATLEVEL"));

    let fixed = visual
        .to_string()
        .replace("ISATLEVEL([Revenue])", "ISATLEVEL([Year])")
        .replace("LOOKUP([Revenue],[Legacy],0)", "LOOKUP([Revenue],[Year],0)");
    std::fs::write(&path, fixed).unwrap();
    let (code, stdout, _) = run_scan(&args, &temp.0, "");
    assert_eq!(code, 0, "{stdout}");
}

#[test]
fn weekly_calendar_category_fix_clears_the_measure_and_its_visual() {
    let temp = TempDir::new("weekly-calendar-category");
    temp.copy_tree(&mini_pbip());
    let file = temp
        .0
        .join("Mini.SemanticModel/definition/tables/Sales.tmdl");
    let source = std::fs::read_to_string(&file).unwrap().replace(
        "SUM('Sales'[Amount])",
        "COUNTROWS(DATESWTD('Work Calendar'))",
    );
    let date_only = format!(
        "{source}\n\tcalendar 'Work Calendar'\n\t\tcalendarColumnGroup = date\n\t\t\tprimaryColumn: Amount\n"
    );
    std::fs::write(&file, &date_only).unwrap();
    let args = ScanArgs {
        broken: true,
        ..json_args(temp.0.join("Mini.pbip"))
    };
    let (code, stdout, _) = run_scan(&args, &temp.0, "");
    assert_eq!(code, 1, "{stdout}");
    let payload = json_payload(&stdout);
    assert_eq!(payload["summary"]["broken"], 1);
    let error = &payload["broken_artifacts"][0]["invalid_arguments"][0];
    assert_eq!(error["function"], "DATESWTD");
    assert_eq!(error["argument"], "'Work Calendar'");
    assert_eq!(error["actual"], "calendar");
    assert_eq!(error["expected"], "calendar_with_week");

    std::fs::write(
        &file,
        format!("{date_only}\t\tcalendarColumnGroup = week\n\t\t\tprimaryColumn: Legacy\n"),
    )
    .unwrap();
    let (code, stdout, _) = run_scan(&args, &temp.0, "");
    assert_eq!(code, 0, "{stdout}");
}
