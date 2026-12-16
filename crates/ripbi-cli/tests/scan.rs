//! Integration tests for `ripbi scan` against the mini PBIP fixture: output
//! modes, exit codes, discovery, `ripbi.toml`, `--report` search folders for
//! model-naming PATHs (issue #67), and the interactive picker.

#[expect(dead_code, reason = "other test binaries use these helpers")]
mod common;

use std::path::PathBuf;

use ripbi_cli::cli::ScanArgs;

use common::{
    TempDir, by_connection, by_path, json_payload, mini_pbip, model_into, project_into,
    report_into, run_scan, run_scan_tty, scan_path,
};

fn fixture_args(path: impl Into<PathBuf>) -> ScanArgs {
    ScanArgs {
        path: Some(path.into()),
        ..ScanArgs::default()
    }
}

mod output_modes {
    use super::*;

    fn project_with_kept_measure() -> TempDir {
        let temp = TempDir::new("kept");
        project_into(&temp.0, "Mini");
        let sales = temp
            .0
            .join("Mini.SemanticModel/definition/tables/Sales.tmdl");
        let text = std::fs::read_to_string(&sales).expect("read Sales.tmdl");
        // `[Legacy Total]`'s last line, without its (possibly CRLF) ending.
        let anchor = "lineageTag: 99999999-9999-9999-9999-999999999903";
        assert_eq!(text.matches(anchor).count(), 1);
        let text = text.replace(
            anchor,
            &format!("{anchor}\n\t\tannotation ripbi_keep = Finance Excel pivot"),
        );
        std::fs::write(&sales, text).expect("write Sales.tmdl");
        temp
    }

    #[test]
    fn a_kept_measure_and_its_input_are_not_findings() {
        let temp = project_with_kept_measure();
        let (code, stdout, _) = run_scan(&ScanArgs::default(), &temp.0, "");
        assert_eq!(code, 0, "{stdout}");
        assert!(
            stdout.contains("No unused objects   6 of 6 reachable from 1 roots"),
            "{stdout}"
        );

        let args = ScanArgs {
            json: true,
            ..ScanArgs::default()
        };
        let (_, stdout, _) = run_scan(&args, &temp.0, "");
        let json = json_payload(&stdout);
        assert_eq!(json["summary"]["kept"], 1);
        assert_eq!(json["summary"]["unused"], 0);
    }

    #[test]
    fn ignore_keep_exposes_the_measure_and_its_input_but_respects_other_evidence() {
        let temp = project_with_kept_measure();
        let args = ScanArgs {
            ignore_keep: true,
            json: true,
            ..ScanArgs::default()
        };
        let (code, stdout, _) = run_scan(&args, &temp.0, "");
        assert_eq!(code, 1, "{stdout}");
        let json = json_payload(&stdout);
        assert_eq!(json["summary"]["kept"], 0);
        assert_eq!(json["summary"]["unused"], 2);
        assert!(stdout.contains("'Sales'[Legacy Total]"));
        assert!(stdout.contains("'Sales'[Legacy]"));

        let log = temp.0.join("queries.csv");
        std::fs::write(&log, "EventText\nEVALUATE VALUES('Sales'[Legacy])\n").unwrap();
        let args = ScanArgs {
            queries_from: Some(log),
            ..args
        };
        let (_, stdout, _) = run_scan(&args, &temp.0, "");
        let json = json_payload(&stdout);
        assert_eq!(json["summary"]["unused"], 1);
        assert_eq!(json["unused"][0]["id"], "'Sales'[Legacy Total]");
    }

    /// A measure referenced only by the visual container's conditional
    /// formatting (`visualContainerObjects` — here a background colour rule)
    /// is used, and so is the column it reads.
    #[test]
    fn a_container_formatting_rule_keeps_its_measure_alive() {
        let temp = TempDir::new("container-formatting");
        project_into(&temp.0, "Mini");
        let visual = temp
            .0
            .join("Mini.Report/definition/pages/P1/visuals/V1/visual.json");
        let text = std::fs::read_to_string(&visual).expect("read visual.json");
        let anchor = "\"drillFilterOtherVisuals\": true";
        assert_eq!(text.matches(anchor).count(), 1);
        let rule = r#""visualContainerObjects": {
      "background": [{ "properties": { "color": { "solid": { "color": { "expr": {
        "Conditional": { "Cases": [{
          "Condition": { "Comparison": {
            "ComparisonKind": 0,
            "Left": { "Measure": {
              "Expression": { "SourceRef": { "Entity": "Sales" } },
              "Property": "Legacy Total"
            } },
            "Right": { "Literal": { "Value": "'red'" } }
          } },
          "Value": { "Literal": { "Value": "'#B51947'" } }
        }] }
      } } } } } }]
    },
    "drillFilterOtherVisuals": true"#;
        std::fs::write(&visual, text.replace(anchor, rule)).expect("write visual.json");

        let (code, stdout, stderr) = run_scan(&ScanArgs::default(), &temp.0, "");
        assert_eq!(code, 0, "{stdout}\n{stderr}");
        assert!(stdout.contains("No unused objects"), "{stdout}");
    }

    /// Workspace monitoring: an Excel query logged against `[Legacy Total]`
    /// makes it — and the column it reads — live; the JSON summary counts
    /// the queried objects.
    #[test]
    fn logged_queries_are_roots() {
        let temp = TempDir::new("queried");
        project_into(&temp.0, "Mini");
        let log = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../ripbi-core/tests/fixtures/query-log/semantic-model-logs.csv");

        let (code, _, _) = run_scan(&ScanArgs::default(), &temp.0, "");
        assert_eq!(code, 1);

        let args = ScanArgs {
            queries_from: Some(log.clone()),
            ..ScanArgs::default()
        };
        let (code, stdout, stderr) = run_scan(&args, &temp.0, "");
        assert_eq!(code, 0, "{stdout}{stderr}");
        assert!(
            stdout.contains("No unused objects   6 of 6 reachable from 1 roots"),
            "{stdout}"
        );
        assert!(stderr.contains("· 3 logged queries"), "{stderr}");

        let args = ScanArgs {
            json: true,
            queries_from: Some(log),
            ..ScanArgs::default()
        };
        let (_, stdout, _) = run_scan(&args, &temp.0, "");
        let json = json_payload(&stdout);
        assert_eq!(json["summary"]["queried"], 3);
        assert_eq!(json["summary"]["unused"], 0);
    }

    /// A workspace-wide log: another model's query on `[Legacy Total]` does
    /// not keep this model's `[Legacy Total]` alive, unless
    /// `--queries-item` says the log's `Other` is this model.
    #[test]
    fn a_workspace_wide_log_counts_only_this_models_queries() {
        let temp = TempDir::new("queried-workspace");
        project_into(&temp.0, "Mini");
        let log = temp.0.join("workspace.csv");
        std::fs::write(
            &log,
            "OperationName,ItemName,EventText\n\
             QueryEnd,Mini,\"EVALUATE VALUES('Sales'[Amount])\"\n\
             QueryEnd,Other,\"SELECT {[Measures].[Legacy Total]} ON 0 FROM [Model]\"\n",
        )
        .expect("write log");

        let args = ScanArgs {
            queries_from: Some(log.clone()),
            ..ScanArgs::default()
        };
        let (code, stdout, stderr) = run_scan(&args, &temp.0, "");
        assert_eq!(code, 1, "{stdout}{stderr}");
        assert!(stdout.contains("2 unused"), "{stdout}");
        assert!(
            stderr.contains("covers 2 models; ignored 1 of 2"),
            "{stderr}"
        );

        let args = ScanArgs {
            queries_from: Some(log.clone()),
            queries_item: Some("Other".to_string()),
            ..ScanArgs::default()
        };
        let (code, stdout, stderr) = run_scan(&args, &temp.0, "");
        assert_eq!(code, 0, "{stdout}{stderr}");
        assert!(stdout.contains("No unused objects"), "{stdout}");

        // A log without this model is the no-log baseline, not a failure…
        let mut args = ScanArgs {
            queries_from: Some(log),
            queries_item: Some("Budget".to_string()),
            ..ScanArgs::default()
        };
        let (code, stdout, stderr) = run_scan(&args, &temp.0, "");
        assert_eq!(code, 1, "{stdout}{stderr}");
        assert!(stdout.contains("2 unused"), "{stdout}");
        assert!(
            stderr.contains("[stale_state] the query log has no queries for Budget"),
            "{stderr}"
        );

        // …but a skip notice, so a `--strict` CI gate catches the mismatch,
        // even when `--quiet` hides the notes.
        args.strict = true;
        args.quiet = true;
        let (code, stdout, stderr) = run_scan(&args, &temp.0, "");
        assert_eq!(code, 2, "{stdout}{stderr}");
    }

    #[test]
    fn human_output_summarizes_and_annotates_the_chain() {
        let temp = TempDir::new("human");
        let (code, stdout, stderr) = scan_path(&mini_pbip().join("Mini.pbip"), &temp.0);

        assert_eq!(code, 1, "unused objects found");
        assert!(
            stdout.contains("2 unused objects   4 of 6 reachable from 1 roots"),
            "summary line missing:\n{stdout}"
        );
        assert!(stdout.contains("Measures (1)"), "group header:\n{stdout}");
        assert!(
            stdout.contains("'Sales'[Legacy Total]"),
            "finding:\n{stdout}"
        );
        assert!(
            stdout.contains(
                "← only used by 'Sales'[Legacy Total] — measure expression (also unused)"
            ),
            "chain annotation:\n{stdout}"
        );
        assert!(
            stderr.contains(".SemanticModel · "),
            "announce missing:\n{stderr}"
        );
        assert!(
            stderr.contains("check thin reports, Excel and XMLA clients before removing"),
            "consumer hint missing:\n{stderr}"
        );
    }

    #[test]
    fn json_mode_emits_the_v1_schema() {
        let temp = TempDir::new("json");
        let args = ScanArgs {
            json: true,
            ..fixture_args(mini_pbip().join("Mini.pbip"))
        };
        let (code, stdout, stderr) = run_scan(&args, &temp.0, "");

        assert_eq!(code, 1);
        assert!(
            stderr.contains(".SemanticModel · "),
            "announcements stay on stderr"
        );

        let payload: serde_json::Value = serde_json::from_str(&stdout).expect("valid json");
        assert_eq!(payload["schema_version"], 1);
        assert_eq!(payload["summary"]["objects"], 6);
        assert_eq!(payload["summary"]["reachable"], 4);
        assert_eq!(payload["summary"]["roots"], 1);
        assert_eq!(payload["summary"]["unused"], 2);
        assert_eq!(payload["summary"]["ignored"], 0);
        assert_eq!(payload["skips"]["count"], 0);
        let unused = payload["unused"].as_array().expect("unused array");
        assert_eq!(unused.len(), 2);
        let legacy_total = unused
            .iter()
            .find(|finding| finding["id"] == "'Sales'[Legacy Total]")
            .expect("finding");
        assert_eq!(legacy_total["type"], "measure");
        assert_eq!(
            legacy_total["table"], "'Sales'",
            "the finding carries its model table"
        );
        assert!(
            legacy_total["used_by"]
                .as_array()
                .expect("used_by")
                .is_empty(),
            "an orphan has no consumers"
        );
        let legacy = unused
            .iter()
            .find(|finding| finding["id"] == "'Sales'[Legacy]")
            .expect("finding");
        assert_eq!(legacy["used_by"][0]["id"], "'Sales'[Legacy Total]");
        assert_eq!(legacy["used_by"][0]["also_unused"], true);
    }

    /// The model has no auto date/time machinery: the section exists in the
    /// schema, is empty, and changes neither the exit code nor the findings.
    #[test]
    fn a_model_without_auto_datetime_tables_has_an_empty_verdict_section() {
        let temp = TempDir::new("json-no-auto");
        let args = ScanArgs {
            json: true,
            ..fixture_args(mini_pbip().join("Mini.pbip"))
        };
        let (code, stdout, _) = run_scan(&args, &temp.0, "");

        assert_eq!(code, 1, "the generic findings still gate the exit code");
        let payload: serde_json::Value = serde_json::from_str(&stdout).expect("valid json");
        let auto = payload["auto_date_time"].as_array().expect("auto array");
        assert!(auto.is_empty());
        assert_eq!(payload["summary"]["auto_date_time"]["in_use"], 0);
        assert_eq!(payload["summary"]["auto_date_time"]["unused_by_reports"], 0);
        assert_eq!(payload["summary"]["auto_date_time"]["dead"], 0);
    }

    #[test]
    fn plain_mode_is_one_tab_separated_record_per_finding() {
        let temp = TempDir::new("plain");
        let args = ScanArgs {
            plain: true,
            ..fixture_args(mini_pbip().join("Mini.pbip"))
        };
        let (code, stdout, _) = run_scan(&args, &temp.0, "");

        assert_eq!(code, 1);
        let lines: Vec<&str> = stdout.lines().collect();
        assert_eq!(lines.len(), 2, "one record per finding:\n{stdout}");
        assert!(lines.contains(&"measure\t'Sales'[Legacy Total]"));
        assert!(lines.contains(&"column\t'Sales'[Legacy]"));
    }

    #[test]
    fn summary_mode_prints_counts_without_the_findings() {
        let temp = TempDir::new("summary");
        let args = ScanArgs {
            summary: true,
            ..fixture_args(mini_pbip().join("Mini.pbip"))
        };
        let (code, stdout, _) = run_scan(&args, &temp.0, "");

        assert_eq!(code, 1);
        assert!(
            stdout.contains("2 unused objects   4 of 6 reachable from 1 roots"),
            "summary line:\n{stdout}"
        );
        assert!(stdout.contains("Measures: 1"), "count line:\n{stdout}");
        assert!(stdout.contains("Columns: 1"), "count line:\n{stdout}");
        assert!(
            stdout.contains("Worst tables:\n  'Sales'  2"),
            "the breakdown counts both survivors on their one table:\n{stdout}"
        );
        assert!(
            !stdout.contains("'Sales'[Legacy"),
            "no finding ids on stdout — the breakdown names tables only:\n{stdout}"
        );
        assert!(!stdout.contains("←"), "no annotations:\n{stdout}");
    }

    #[test]
    fn quiet_mode_prints_nothing_and_still_sets_the_exit_code() {
        let temp = TempDir::new("quiet");
        let args = ScanArgs {
            quiet: true,
            ..fixture_args(mini_pbip().join("Mini.pbip"))
        };
        let (code, stdout, stderr) = run_scan(&args, &temp.0, "");

        assert_eq!(code, 1);
        assert!(stdout.is_empty(), "stdout must be empty:\n{stdout}");
        assert!(stderr.is_empty(), "stderr must be empty:\n{stderr}");
    }
}

mod type_filters {
    use super::*;

    /// The fixture has exactly one unused measure and one unused column, so
    /// every flag's effect is directly visible.
    /// `--type` uses the same machine vocabulary as `deps --type`.
    #[test]
    fn the_type_flag_selects_in_the_shared_vocabulary() {
        let temp = TempDir::new("filter-type-flag");
        let args = ScanArgs {
            types: vec!["measure".to_string()],
            ..fixture_args(mini_pbip().join("Mini.pbip"))
        };
        let (code, stdout, _) = run_scan(&args, &temp.0, "");

        assert_eq!(code, 1);
        assert!(
            stdout.contains("Measures (1)"),
            "group header:
{stdout}"
        );
        assert!(
            !stdout.contains("Columns"),
            "other groups vanish:
{stdout}"
        );
    }

    #[test]
    fn repeated_type_values_union() {
        let temp = TempDir::new("filter-type-repeat");
        let args = ScanArgs {
            types: vec!["measure".to_string(), "column".to_string()],
            ..fixture_args(mini_pbip().join("Mini.pbip"))
        };
        let (code, stdout, _) = run_scan(&args, &temp.0, "");

        assert_eq!(code, 1);
        assert!(stdout.contains("Measures (1)"));
        assert!(
            stdout.contains("Columns (1)"),
            "both groups reported:
{stdout}"
        );
    }

    #[test]
    fn an_unknown_type_is_a_usage_error_naming_the_vocabulary() {
        let temp = TempDir::new("filter-type-unknown");
        let args = ScanArgs {
            types: vec!["measures".to_string()],
            ..fixture_args(mini_pbip().join("Mini.pbip"))
        };
        let (code, _, stderr) = run_scan(&args, &temp.0, "");

        assert_eq!(code, 2);
        assert!(stderr.contains("--type measures is not an object type"));
        assert!(stderr.contains("calculation_item"), "vocabulary listed");
    }

    #[test]
    fn broken_visual_is_outside_the_type_vocabulary() {
        // Selecting breakage is what makes it gate the exit code — that is
        // --broken's job alone (issue #60).
        let temp = TempDir::new("filter-type-broken");
        let args = ScanArgs {
            types: vec!["broken_visual".to_string()],
            ..fixture_args(mini_pbip().join("Mini.pbip"))
        };
        let (code, _, stderr) = run_scan(&args, &temp.0, "");

        assert_eq!(code, 2);
        assert!(stderr.contains("--broken"));
    }

    #[test]
    fn a_type_flag_selects_only_its_group() {
        let temp = TempDir::new("filter-measures");
        let args = ScanArgs {
            types: vec!["measure".to_string()],
            ..fixture_args(mini_pbip().join("Mini.pbip"))
        };
        let (code, stdout, _) = run_scan(&args, &temp.0, "");

        assert_eq!(code, 1, "the selected measure is still unused");
        assert!(stdout.contains("Measures (1)"), "group header:\n{stdout}");
        assert!(
            stdout.contains("'Sales'[Legacy Total]"),
            "finding:\n{stdout}"
        );
        assert!(
            !stdout.contains("Columns"),
            "other groups vanish:\n{stdout}"
        );
        assert!(
            !stdout.contains("'Sales'[Legacy]"),
            "the hidden finding is gone, id included:\n{stdout}"
        );
        assert!(
            stdout.contains("(1 unused hidden by type filters)"),
            "hidden note:\n{stdout}"
        );
    }

    #[test]
    fn type_flags_passed_together_union_their_groups() {
        let temp = TempDir::new("filter-union");
        let args = ScanArgs {
            types: vec!["measure".to_string(), "column".to_string()],
            ..fixture_args(mini_pbip().join("Mini.pbip"))
        };
        let (code, stdout, _) = run_scan(&args, &temp.0, "");

        assert_eq!(code, 1);
        assert!(stdout.contains("Measures (1)"), "group header:\n{stdout}");
        assert!(stdout.contains("Columns (1)"), "group header:\n{stdout}");
        assert!(
            !stdout.contains("hidden by type filters"),
            "nothing was hidden:\n{stdout}"
        );
    }

    #[test]
    fn a_filter_that_hides_every_finding_exits_clean() {
        let temp = TempDir::new("filter-none");
        let args = ScanArgs {
            types: vec!["table".to_string()],
            ..fixture_args(mini_pbip().join("Mini.pbip"))
        };
        let (code, stdout, _) = run_scan(&args, &temp.0, "");

        assert_eq!(code, 0, "the exit code describes what was reported");
        assert!(
            stdout.contains("No unused objects   4 of 6 reachable from 1 roots"),
            "model-wide counts stand, findings do not:\n{stdout}"
        );
        assert!(
            stdout.contains("(2 unused hidden by type filters)"),
            "hidden note:\n{stdout}"
        );
        assert!(stdout.contains("No unused objects"));
    }

    #[test]
    fn quiet_mode_honors_the_filter_in_its_exit_code() {
        let temp = TempDir::new("filter-quiet");
        let args = ScanArgs {
            quiet: true,
            types: vec!["table".to_string()],
            ..fixture_args(mini_pbip().join("Mini.pbip"))
        };
        let (code, stdout, stderr) = run_scan(&args, &temp.0, "");

        assert_eq!(code, 0);
        assert!(stdout.is_empty());
        assert!(stderr.is_empty());
    }

    #[test]
    fn json_mode_reflects_the_filter_in_unused_and_summary() {
        let temp = TempDir::new("filter-json");
        let args = ScanArgs {
            json: true,
            types: vec!["measure".to_string()],
            ..fixture_args(mini_pbip().join("Mini.pbip"))
        };
        let (code, stdout, _) = run_scan(&args, &temp.0, "");

        assert_eq!(code, 1);
        let payload: serde_json::Value = serde_json::from_str(&stdout).expect("valid json");
        let unused = payload["unused"].as_array().expect("unused array");
        assert_eq!(unused.len(), 1, "only the measure survives:\n{unused:?}");
        assert_eq!(unused[0]["type"], "measure");
        assert_eq!(payload["summary"]["unused"], 1, "the filtered length");
        assert_eq!(
            payload["summary"]["unused_total"], 2,
            "the model-wide count"
        );
        assert_eq!(payload["summary"]["objects"], 6, "model-wide, unfiltered");
        assert_eq!(payload["summary"]["reachable"], 4, "model-wide, unfiltered");
    }

    #[test]
    fn plain_mode_emits_only_the_selected_records() {
        let temp = TempDir::new("filter-plain");
        let args = ScanArgs {
            plain: true,
            types: vec!["measure".to_string()],
            ..fixture_args(mini_pbip().join("Mini.pbip"))
        };
        let (code, stdout, _) = run_scan(&args, &temp.0, "");

        assert_eq!(code, 1);
        let lines: Vec<&str> = stdout.lines().collect();
        assert_eq!(
            lines,
            vec!["measure\t'Sales'[Legacy Total]"],
            "records:\n{stdout}"
        );
    }

    #[test]
    fn summary_mode_counts_only_the_selected_groups() {
        let temp = TempDir::new("filter-summary");
        let args = ScanArgs {
            summary: true,
            types: vec!["measure".to_string()],
            ..fixture_args(mini_pbip().join("Mini.pbip"))
        };
        let (code, stdout, _) = run_scan(&args, &temp.0, "");

        assert_eq!(code, 1);
        assert!(stdout.contains("Measures: 1"), "count line:\n{stdout}");
        assert!(
            !stdout.contains("Columns"),
            "unselected counts vanish:\n{stdout}"
        );
        assert!(
            stdout.contains("Worst tables:\n  'Sales'  1"),
            "the breakdown follows the type filter too:\n{stdout}"
        );
    }

    /// The breakdown is cut from the same surviving findings as the per-type
    /// counts (issue #38): what `[scan].ignore` suppresses never surfaces in
    /// it. The pattern matches the column's bare name but not the measure's
    /// (`Legacy Total` does not end in `Legacy`), so exactly one finding
    /// survives to be counted.
    #[test]
    fn the_worst_tables_breakdown_excludes_suppressed_objects() {
        let temp = TempDir::new("summary-ignore");
        project_into(&temp.0, "Mini");
        temp.write(
            "ripbi.toml",
            "target = \"Mini.SemanticModel\"\n\n[scan]\nignore = [\"*Legacy\"]\n",
        );

        let args = ScanArgs {
            summary: true,
            ..ScanArgs::default()
        };
        let (code, stdout, _) = run_scan(&args, &temp.0, "");

        assert_eq!(code, 1, "the measure survives the suppression");
        assert!(
            stdout.contains("(1 findings suppressed by [scan].ignore)"),
            "suppression note:\n{stdout}"
        );
        assert!(stdout.contains("Measures: 1"), "count line:\n{stdout}");
        assert!(
            stdout.contains("Worst tables:\n  'Sales'  1"),
            "the breakdown counts only the surviving finding:\n{stdout}"
        );
    }

    /// `[scan].ignore` runs before type selection: an object matched by both
    /// is a suppression, not a filter hiding. The measure id ends in
    /// `Legacy Total`; the column is bare `Legacy`, so this pattern only
    /// ever matches the measure.
    #[test]
    fn ignore_applies_before_the_type_filter() {
        let temp = TempDir::new("filter-ignore");
        project_into(&temp.0, "Mini");
        temp.write(
            "ripbi.toml",
            "target = \"Mini.SemanticModel\"\n\n[scan]\nignore = [\"*Legacy Total*\"]\n",
        );

        let args = ScanArgs {
            types: vec!["measure".to_string()],
            ..ScanArgs::default()
        };
        let (code, stdout, _) = run_scan(&args, &temp.0, "");
        assert_eq!(
            code, 0,
            "ignored measure + filtered column = nothing reported"
        );
        assert!(
            stdout.contains("(1 findings suppressed by [scan].ignore)"),
            "suppression note:\n{stdout}"
        );
        assert!(
            stdout.contains("(1 unused hidden by type filters)"),
            "the column is filter-hidden while the measure is ignore-suppressed:\n{stdout}"
        );

        let args = ScanArgs {
            types: vec!["column".to_string()],
            ..ScanArgs::default()
        };
        let (code, stdout, _) = run_scan(&args, &temp.0, "");
        assert_eq!(code, 1, "the selected column is still unused");
        assert!(
            stdout.contains("column\t'Sales'[Legacy]") || stdout.contains("'Sales'[Legacy]"),
            "the ignored measure must not drag the column away:\n{stdout}"
        );
        assert!(
            stdout.contains("(1 findings suppressed by [scan].ignore)"),
            "suppression note:\n{stdout}"
        );
        assert!(
            !stdout.contains("Measures ("),
            "the suppressed measure has no group of its own (its chain note may still name it):\n{stdout}"
        );
    }
}

mod power_query_annotation {
    use super::*;

    /// The supply-chain annotation is cleanup-time guidance, not verdict
    /// information: hidden by default, shown with `--power-query` (issue #57).
    #[test]
    fn the_power_query_annotation_is_hidden_by_default() {
        let temp = TempDir::new("pq-default");
        let (code, stdout, _) = scan_path(&mini_pbip().join("Mini.pbip"), &temp.0);

        assert_eq!(code, 1);
        assert!(
            !stdout.contains("Power Query also names it"),
            "default output must not annotate:\n{stdout}"
        );
    }

    #[test]
    fn power_query_flag_shows_the_annotation() {
        let temp = TempDir::new("pq-flag");
        let args = ScanArgs {
            power_query: true,
            ..fixture_args(mini_pbip().join("Mini.pbip"))
        };
        let (code, stdout, _) = run_scan(&args, &temp.0, "");

        assert_eq!(code, 1);
        assert!(
            stdout.contains(
                "⭘ Power Query also names it ('Sales' partition) — safe to stop loading; \
                 removing it from the script means editing those steps too",
            ),
            "annotation:\n{stdout}"
        );
    }

    /// The JSON field is part of the additive schema and stays unconditional:
    /// the flag is a human-output knob, machine consumers filter themselves.
    #[test]
    fn json_carries_named_in_power_query_with_and_without_the_flag() {
        let temp = TempDir::new("pq-json");
        for power_query in [false, true] {
            let args = ScanArgs {
                json: true,
                power_query,
                ..fixture_args(mini_pbip().join("Mini.pbip"))
            };
            let (code, stdout, _) = run_scan(&args, &temp.0, "");
            assert_eq!(code, 1);
            let payload: serde_json::Value = serde_json::from_str(&stdout).expect("valid json");
            let legacy = payload["unused"]
                .as_array()
                .expect("unused array")
                .iter()
                .find(|finding| finding["id"] == "'Sales'[Legacy]")
                .expect("the dead column");
            assert_eq!(
                legacy["named_in_power_query"],
                serde_json::json!(["'Sales' partition"]),
                "flag={power_query}"
            );
        }
    }
}

mod refusals {
    use super::*;

    #[test]
    fn a_model_with_no_report_refuses_and_suggests_report_flag() {
        let temp = TempDir::new("model-only");
        temp.mkdir("Lone.SemanticModel");
        let (code, stdout, stderr) = scan_path(&temp.0.join("Lone.SemanticModel"), &temp.0);

        assert_eq!(code, 2);
        assert!(stdout.is_empty());
        assert!(
            stderr.contains("nothing to scan against"),
            "refusal message:\n{stderr}"
        );
        assert!(
            stderr.contains("--report"),
            "hint must suggest --report:\n{stderr}"
        );
    }

    #[test]
    fn a_malformed_archive_path_reports_missing_inputs() {
        let temp = TempDir::new("archive");
        temp.write("Model.pbix", "PK\u{3}\u{4}");
        let (code, _, stderr) = scan_path(&temp.0.join("Model.pbix"), &temp.0);

        assert_eq!(code, 2);
        assert!(
            stderr.contains("not a supported PBIT or PBIX input"),
            "error:\n{stderr}"
        );
    }

    #[test]
    fn an_unrecognized_path_errors_with_guidance() {
        let temp = TempDir::new("unrecognized");
        temp.mkdir("plain");
        let (code, _, stderr) = scan_path(&temp.0.join("plain"), &temp.0);

        assert_eq!(code, 2);
        assert!(
            stderr.contains("not a Power BI project"),
            "error:\n{stderr}"
        );
    }

    #[test]
    fn a_missing_path_errors_clearly() {
        let temp = TempDir::new("missing");
        let (code, _, stderr) = scan_path(&temp.0.join("nope.pbip"), &temp.0);

        assert_eq!(code, 2);
        assert!(stderr.contains("no such path"), "error:\n{stderr}");
    }

    #[test]
    fn a_plain_extra_folder_without_model_errors_with_the_mode_switch_hint() {
        let temp = TempDir::new("bad-report");
        temp.mkdir("NotAReport");
        let args = ScanArgs {
            reports: vec![temp.0.join("NotAReport")],
            ..fixture_args(mini_pbip().join("Mini.pbip"))
        };
        let (code, _, stderr) = run_scan(&args, &temp.0, "");

        assert_eq!(code, 2);
        assert!(
            stderr.contains("is a folder, but not a report item"),
            "error:\n{stderr}"
        );
        assert!(
            stderr.contains("plain folders are searched only in --model mode"),
            "the mode switch is named:\n{stderr}"
        );
        assert!(
            stderr.contains("ripbi scan --model"),
            "the hint shows the rerun:\n{stderr}"
        );
    }

    #[test]
    fn a_missing_extra_report_flag_says_no_such_path() {
        let temp = TempDir::new("missing-report");
        let args = ScanArgs {
            reports: vec![temp.0.join("Gone.Report")],
            ..fixture_args(mini_pbip().join("Mini.pbip"))
        };
        let (code, _, stderr) = run_scan(&args, &temp.0, "");

        assert_eq!(code, 2);
        assert!(stderr.contains("no such path"), "error:\n{stderr}");
        assert!(
            !stderr.contains("is a folder, but not a report item"),
            "a missing path is not a folder-shape problem:\n{stderr}"
        );
    }

    #[test]
    fn a_report_suffixed_extra_without_an_anchor_is_malformed() {
        let temp = TempDir::new("broken-report-path-mode");
        temp.mkdir("Broken.Report");
        let args = ScanArgs {
            reports: vec![temp.0.join("Broken.Report")],
            ..fixture_args(mini_pbip().join("Mini.pbip"))
        };
        let (code, _, stderr) = run_scan(&args, &temp.0, "");

        assert_eq!(code, 2);
        assert!(
            stderr.contains("malformed report folder") && stderr.contains("missing report.json"),
            "error:\n{stderr}"
        );
    }

    #[test]
    fn an_extra_report_flag_that_is_a_file_is_not_a_folder() {
        let temp = TempDir::new("file-report");
        temp.write("notes.txt", "x");
        let args = ScanArgs {
            reports: vec![temp.0.join("notes.txt")],
            ..fixture_args(mini_pbip().join("Mini.pbip"))
        };
        let (code, _, stderr) = run_scan(&args, &temp.0, "");

        assert_eq!(code, 2);
        assert!(
            stderr.contains("is not a folder") && !stderr.contains("not a report item"),
            "error:\n{stderr}"
        );
    }
}

mod discovery {
    use super::*;

    #[test]
    fn a_dedicated_folder_displays_one_project_and_announces_it() {
        let temp = TempDir::new("discover-one");
        project_into(&temp.0, "Mini");
        let (code, stdout, stderr) = run_scan(&ScanArgs::default(), &temp.0, "");

        assert_eq!(code, 1);
        assert!(
            stderr.contains("Discovered 'Mini'."),
            "announce missing:\n{stderr}"
        );
        assert!(stdout.contains("2 unused"), "findings:\n{stdout}");
    }

    #[test]
    fn several_projects_fail_off_tty_with_the_candidate_list() {
        let temp = TempDir::new("discover-many");
        project_into(&temp.0, "Alpha");
        project_into(&temp.0, "Beta");
        let (code, _, stderr) = run_scan(&ScanArgs::default(), &temp.0, "");

        assert_eq!(code, 2);
        assert!(stderr.contains("multiple projects in"), "error:\n{stderr}");
        assert!(stderr.contains("- Alpha"), "candidate list:\n{stderr}");
        assert!(stderr.contains("- Beta"), "candidate list:\n{stderr}");
    }

    #[test]
    fn several_projects_prompt_on_a_tty_and_the_choice_is_scanned() {
        let temp = TempDir::new("discover-pick");
        project_into(&temp.0, "Alpha");
        project_into(&temp.0, "Beta");
        let (code, stdout, stderr) = run_scan_tty(&ScanArgs::default(), &temp.0, "2\n", true);

        assert_eq!(code, 1);
        assert!(
            stderr.contains("Select a project [1-2]:"),
            "prompt missing:\n{stderr}"
        );
        assert!(
            stderr.contains("Selected 'Beta'."),
            "selection announce missing:\n{stderr}"
        );
        assert!(stdout.contains("2 unused"), "findings:\n{stdout}");
    }

    #[test]
    fn the_picker_reprompts_on_garbage_input() {
        let temp = TempDir::new("picker-garbage");
        project_into(&temp.0, "Alpha");
        project_into(&temp.0, "Beta");
        let (code, _, stderr) = run_scan_tty(&ScanArgs::default(), &temp.0, "x\n99\n1\n", true);

        assert_eq!(code, 1);
        assert_eq!(
            stderr.matches("Enter a number between 1 and 2.").count(),
            2,
            "two invalid choices re-prompt:\n{stderr}"
        );
        assert!(stderr.contains("Selected 'Alpha'."));
    }

    #[test]
    fn an_empty_pick_fails_rather_than_guessing() {
        let temp = TempDir::new("picker-eof");
        project_into(&temp.0, "Alpha");
        project_into(&temp.0, "Beta");
        let (code, _, stderr) = run_scan(&ScanArgs::default(), &temp.0, "");

        assert_eq!(code, 2);
        assert!(stderr.contains("multiple projects"), "error:\n{stderr}");
    }

    #[test]
    fn no_input_flag_forbids_the_picker() {
        let temp = TempDir::new("picker-no-input");
        project_into(&temp.0, "Alpha");
        project_into(&temp.0, "Beta");
        let args = ScanArgs {
            no_input: true,
            ..ScanArgs::default()
        };
        let (code, _, stderr) = run_scan(&args, &temp.0, "2\n");

        assert_eq!(code, 2, "--no-input must not prompt");
        assert!(stderr.contains("multiple projects"));
    }

    #[test]
    fn discovery_in_an_empty_directory_fails_with_guidance() {
        let temp = TempDir::new("discover-none");
        let (code, _, stderr) = run_scan(&ScanArgs::default(), &temp.0, "");

        assert_eq!(code, 2);
        assert!(
            stderr.contains("no Power BI projects found"),
            "error:\n{stderr}"
        );
    }
}

mod config {
    use super::*;

    #[test]
    fn ripbi_toml_supplies_target_and_ignore_patterns() {
        let temp = TempDir::new("config");
        project_into(&temp.0, "Mini");
        temp.write(
            "ripbi.toml",
            "target = \"Mini.SemanticModel\"\n\n[scan]\nignore = [\"*Legacy*\"]\n",
        );
        let (code, stdout, stderr) = run_scan(&ScanArgs::default(), &temp.0, "");

        assert_eq!(code, 0, "both findings are ignored");
        assert!(
            stdout.contains("2 findings suppressed by [scan].ignore"),
            "suppressed note:\n{stdout}"
        );
        assert!(stdout.contains("No unused objects"));
        assert!(
            stderr.contains(".SemanticModel · "),
            "still announces:\n{stderr}"
        );
        assert!(
            !stderr.contains("before removing"),
            "a clean scan has nothing to check before removing:\n{stderr}"
        );
    }

    /// The consumer hint sits under a verdict with findings; a team that
    /// vouches nothing outside the reports reads the model turns it off.
    #[test]
    fn external_consumers_none_drops_the_consumer_hint() {
        let temp = TempDir::new("config-consumers");
        project_into(&temp.0, "Mini");
        temp.write("ripbi.toml", "target = \"Mini.SemanticModel\"\n");
        let (code, _, stderr) = run_scan(&ScanArgs::default(), &temp.0, "");
        assert_eq!(code, 1);
        assert!(stderr.contains("before removing"), "{stderr}");

        temp.write(
            "ripbi.toml",
            "target = \"Mini.SemanticModel\"\n\n[scan]\nexternal_consumers = \"none\"\n",
        );
        let (code, _, stderr) = run_scan(&ScanArgs::default(), &temp.0, "");
        assert_eq!(code, 1);
        assert!(!stderr.contains("before removing"), "{stderr}");
    }

    #[test]
    fn a_report_flag_replaces_the_config_reports() {
        let temp = TempDir::new("config-reports");
        project_into(&temp.0, "Mini");
        temp.write(
            "ripbi.toml",
            "target = \"Mini.SemanticModel\"\nreports = [\"gone.Report\"]\n",
        );
        let args = ScanArgs {
            reports: vec![temp.0.join("Mini.Report")],
            ..ScanArgs::default()
        };
        let (code, stdout, _) = run_scan(&args, &temp.0, "");

        assert_eq!(code, 1, "the flag's report is used, the config's is not");
        assert!(stdout.contains("2 unused"), "findings:\n{stdout}");
    }

    #[test]
    fn a_broken_config_is_a_hard_error() {
        let temp = TempDir::new("config-broken");
        project_into(&temp.0, "Mini");
        temp.write("ripbi.toml", "target = [nope");
        let (code, _, stderr) = run_scan(&ScanArgs::default(), &temp.0, "");

        assert_eq!(code, 2);
        assert!(stderr.contains("cannot parse"), "error:\n{stderr}");
    }
}

mod search_folders {
    use super::*;

    /// A plain `--report` folder paired with a model PATH is walked for bound
    /// reports (issue #67), with model mode's pairing and announce: the
    /// convention sibling stays a face-value root, the walked item joins it.
    #[test]
    fn a_plain_folder_with_a_model_path_is_a_search_folder() {
        let temp = TempDir::new("path-search");
        project_into(&temp.0, "X");
        report_into(
            &temp.0,
            "refs/A.Report",
            Some(&by_path("../../X.SemanticModel")),
        );

        let args = ScanArgs {
            verbose: true,
            reports: vec![temp.0.join("refs")],
            ..fixture_args(temp.0.join("X.SemanticModel"))
        };
        let (code, stdout, stderr) = run_scan(&args, &temp.0, "");

        assert_eq!(code, 1, "the mini model keeps its dead chain");
        assert!(
            stderr.contains("2 reports: X.Report, A.Report"),
            "--verbose names the convention sibling and the walked report:\n{stderr}"
        );
        assert!(stdout.contains("2 unused"), "findings:\n{stdout}");
    }

    #[test]
    fn a_walked_name_matched_report_carries_the_note() {
        let temp = TempDir::new("path-search-note");
        project_into(&temp.0, "X");
        temp.write(
            "X.SemanticModel/.platform",
            "{\"metadata\": {\"displayName\": \"Sales Model\"}}",
        );
        report_into(
            &temp.0,
            "refs/Thin.Report",
            Some(&by_connection(
                "Data Source=powerbi://api;Initial Catalog=\\\"Sales Model\\\"",
            )),
        );

        let args = ScanArgs {
            reports: vec![temp.0.join("refs")],
            ..fixture_args(temp.0.join("X.SemanticModel"))
        };
        let (code, _, stderr) = run_scan(&args, &temp.0, "");

        assert_eq!(code, 1);
        assert!(
            stderr.contains("  ! ")
                && stderr.contains(
                    "1 report(s) matched by dataset name only (byConnection 'initial catalog' = 'Sales Model'): Thin.Report"
                ),
            "the walked name-only match is flagged like in model mode:\n{stderr}"
        );
    }

    #[test]
    fn a_walked_report_bound_elsewhere_is_ignored_with_a_count() {
        let temp = TempDir::new("path-search-ignored");
        project_into(&temp.0, "X");
        model_into(&temp.0, "Other");
        report_into(
            &temp.0,
            "refs/HR.Report",
            Some(&by_path("../../Other.SemanticModel")),
        );

        let args = ScanArgs {
            reports: vec![temp.0.join("refs")],
            ..fixture_args(temp.0.join("X.SemanticModel"))
        };
        let (code, _, stderr) = run_scan(&args, &temp.0, "");

        assert_eq!(code, 1, "bound-elsewhere reports never fail the scan");
        assert!(
            stderr.contains("ignored 1 report(s) bound to other models: HR.Report"),
            "the exclusion is announced like in model mode:\n{stderr}"
        );
    }

    #[test]
    fn a_walked_unresolved_reference_surfaces_in_skips() {
        let temp = TempDir::new("path-search-skips");
        project_into(&temp.0, "X");
        report_into(
            &temp.0,
            "refs/Dangling.Report",
            Some(&by_path("../../Gone.SemanticModel")),
        );

        let args = ScanArgs {
            json: true,
            reports: vec![temp.0.join("refs")],
            ..fixture_args(temp.0.join("X.SemanticModel"))
        };
        let (code, stdout, _) = run_scan(&args, &temp.0, "");

        assert_eq!(code, 1, "the convention sibling keeps the scan alive");
        let payload = json_payload(&stdout);
        let notices = payload["skips"]["notices"].as_array().expect("notices");
        let kinds: Vec<&str> = notices
            .iter()
            .map(|notice| notice["kind"].as_str().unwrap_or_default())
            .collect();
        assert!(
            kinds.contains(&"unresolved_dataset_reference"),
            "the unresolved walked item: {kinds:?}"
        );
    }

    #[test]
    fn an_anchorless_report_folder_in_the_walk_fails_strict() {
        let temp = TempDir::new("path-search-strict");
        project_into(&temp.0, "X");
        report_into(
            &temp.0,
            "refs/A.Report",
            Some(&by_path("../../X.SemanticModel")),
        );
        temp.mkdir("refs/Broken.Report");

        let strict = ScanArgs {
            strict: true,
            reports: vec![temp.0.join("refs")],
            ..fixture_args(temp.0.join("X.SemanticModel"))
        };
        let (code, _, stderr) = run_scan(&strict, &temp.0, "");
        assert_eq!(
            code, 2,
            "walked malformed items are strict-fatal:\n{stderr}"
        );
        assert!(
            stderr.contains("skip notice(s)"),
            "the notice reaches stderr:\n{stderr}"
        );

        let lenient = ScanArgs {
            reports: vec![temp.0.join("refs")],
            ..fixture_args(temp.0.join("X.SemanticModel"))
        };
        let (code, _, _) = run_scan(&lenient, &temp.0, "");
        assert_eq!(code, 1, "without --strict the scan still runs");
    }

    #[test]
    fn an_empty_search_folder_refuses_naming_the_walked_roots() {
        let temp = TempDir::new("path-search-empty");
        model_into(&temp.0, "X");
        temp.mkdir("refs");

        let args = ScanArgs {
            reports: vec![temp.0.join("refs")],
            ..fixture_args(temp.0.join("X.SemanticModel"))
        };
        let (code, _, stderr) = run_scan(&args, &temp.0, "");

        assert_eq!(code, 2);
        assert!(
            stderr.contains("has no reports (no report items found under"),
            "the refusal names the walked folder:\n{stderr}"
        );
        assert!(stderr.contains("--report"), "hint:\n{stderr}");
    }

    /// Targets that do not name a semantic model keep the mode-switch error:
    /// a `.Report` positional pairs with its model but unlocks no walk.
    #[test]
    fn a_report_positional_still_rejects_plain_folders() {
        let temp = TempDir::new("path-search-report-pos");
        project_into(&temp.0, "X");
        temp.mkdir("refs");

        let args = ScanArgs {
            reports: vec![temp.0.join("refs")],
            ..fixture_args(temp.0.join("X.Report"))
        };
        let (code, _, stderr) = run_scan(&args, &temp.0, "");

        assert_eq!(code, 2);
        assert!(
            stderr.contains("is a folder, but not a report item"),
            "error:\n{stderr}"
        );
        assert!(
            stderr.contains("plain folders are searched only in --model mode"),
            "the mode switch is named:\n{stderr}"
        );
    }

    #[test]
    fn the_config_target_and_reports_search_too() {
        let temp = TempDir::new("path-search-config");
        project_into(&temp.0, "X");
        report_into(
            &temp.0,
            "refs/A.Report",
            Some(&by_path("../../X.SemanticModel")),
        );
        temp.write(
            "ripbi.toml",
            "target = \"X.SemanticModel\"\nreports = [\"refs\"]\n",
        );

        let (code, _, stderr) = run_scan(
            &ScanArgs {
                verbose: true,
                ..ScanArgs::default()
            },
            &temp.0,
            "",
        );

        assert_eq!(code, 1);
        assert!(
            stderr.contains("2 reports: X.Report, A.Report"),
            "config values flow through the same resolution:\n{stderr}"
        );
    }
}

mod extras {
    use super::*;

    #[test]
    fn a_report_flag_supplies_roots_for_a_model_path() {
        let temp = TempDir::new("flag-report");
        project_into(&temp.0, "Mini");
        let args = ScanArgs {
            reports: vec![temp.0.join("Mini.Report")],
            ..fixture_args(temp.0.join("Mini.SemanticModel"))
        };
        let (code, stdout, _) = run_scan(&args, &temp.0, "");

        assert_eq!(code, 1);
        assert!(stdout.contains("2 unused"), "findings:\n{stdout}");
    }

    /// The baseline mini fixture flags exactly two objects: the dead measure
    /// `'Sales'[Legacy Total]` and the column it alone names. Giving the Sales
    /// table an incremental refresh policy whose change-detection expression
    /// references that measure keeps it — and through it the column — alive,
    /// so the scan comes back clean (issue #53).
    #[test]
    fn an_incremental_refresh_policy_keeps_its_change_detection_measure_alive() {
        let temp = TempDir::new("refresh-policy");
        project_into(&temp.0, "Mini");
        let sales = temp
            .0
            .join("Mini.SemanticModel/definition/tables/Sales.tmdl");
        let text = std::fs::read_to_string(&sales).expect("read Sales.tmdl");
        let drifted = text.clone()
            + "\n\trefreshPolicy\n\t\tpolicyType: basicRefreshPolicy\n\t\tpollingExpression = EVALUATE ROW(\"Bookmark\", 'Sales'[Legacy Total])\n";
        assert_ne!(text, drifted, "the policy must actually be injected");
        std::fs::write(&sales, drifted).expect("write Sales.tmdl");

        let (code, stdout, stderr) = run_scan(&fixture_args(temp.0.join("Mini.pbip")), &temp.0, "");

        assert_eq!(
            code, 0,
            "the policy keeps the measure alive:\n{stdout}\n{stderr}"
        );
        assert!(
            !stdout.contains("'Sales'[Legacy Total]"),
            "the change-detection measure must not be flagged:\n{stdout}"
        );
        assert!(
            stdout.contains("No unused objects"),
            "nothing is left to report:\n{stdout}"
        );
    }

    #[test]
    fn strict_mode_promotes_skip_notices_to_an_error() {
        let temp = TempDir::new("strict");
        project_into(&temp.0, "Mini");
        let visual = temp
            .0
            .join("Mini.Report/definition/pages/P1/visuals/V1/visual.json");
        let text = std::fs::read_to_string(&visual).expect("read visual.json");
        let drifted = text.replace(
            "\"visualType\": \"card\",",
            "\"visualType\": \"card\",\n    \"mysteryProperty\": 42,",
        );
        assert_ne!(text, drifted, "the drift must actually be injected");
        std::fs::write(&visual, drifted).expect("write visual.json");

        let base = fixture_args(temp.0.join("Mini.pbip"));
        let (lenient_code, _, lenient_stderr) = run_scan(&base, &temp.0, "");
        let strict_args = ScanArgs {
            strict: true,
            ..fixture_args(temp.0.join("Mini.pbip"))
        };
        let (strict_code, _, _) = run_scan(&strict_args, &temp.0, "");

        assert_eq!(lenient_code, 1, "drift alone does not fail the scan");
        assert!(
            lenient_stderr.contains("skip notice(s)"),
            "notices go to stderr:\n{lenient_stderr}"
        );
        assert!(
            lenient_stderr.contains("mysteryProperty"),
            "the notice names the property:\n{lenient_stderr}"
        );
        assert_eq!(strict_code, 2, "--strict turns the notice into an error");
    }

    #[test]
    fn native_query_partition_reports_opaque_source_without_changing_findings() {
        let temp = TempDir::new("opaque-source");
        project_into(&temp.0, "Mini");
        let args = fixture_args(temp.0.join("Mini.pbip"));
        let (baseline_code, baseline_stdout, _) = run_scan(&args, &temp.0, "");

        let table_path = temp
            .0
            .join("Mini.SemanticModel/definition/tables/Sales.tmdl");
        let original = std::fs::read_to_string(&table_path).expect("read table");
        let changed = original.replace(
            "Source = #table({\"Amount\", \"Legacy\"}, {})",
            "Source = Value.NativeQuery(#table({\"Amount\", \"Legacy\"}, {}), \"SELECT 1\")",
        );
        assert_ne!(original, changed);
        std::fs::write(&table_path, changed).expect("write table");

        let (code, stdout, stderr) = run_scan(&args, &temp.0, "");
        assert_eq!(code, baseline_code);
        assert_eq!(stdout, baseline_stdout, "notice does not alter verdicts");
        assert!(stderr.contains("1 skip notice(s)"));
        assert!(stderr.contains("[opaque_source] partition 'Sales' on table 'Sales'"));

        for mode in [
            ScanArgs {
                plain: true,
                ..fixture_args(temp.0.join("Mini.pbip"))
            },
            ScanArgs {
                summary: true,
                ..fixture_args(temp.0.join("Mini.pbip"))
            },
        ] {
            let (_, _, stderr) = run_scan(&mode, &temp.0, "");
            assert!(stderr.contains("[opaque_source]"));
        }

        let json_args = ScanArgs {
            json: true,
            ..fixture_args(temp.0.join("Mini.pbip"))
        };
        let (_, json_stdout, json_stderr) = run_scan(&json_args, &temp.0, "");
        let payload = json_payload(&json_stdout);
        assert_eq!(payload["skips"]["count"], 1);
        assert_eq!(payload["skips"]["notices"][0]["kind"], "opaque_source");
        assert!(!json_stderr.contains("[opaque_source]"));

        let strict_args = ScanArgs {
            strict: true,
            ..args
        };
        let (strict_code, _, _) = run_scan(&strict_args, &temp.0, "");
        assert_eq!(strict_code, 2);
    }

    #[test]
    fn native_query_partitions_keep_distinct_notices() {
        let temp = TempDir::new("opaque-source-multiple");
        project_into(&temp.0, "Mini");
        let table_path = temp
            .0
            .join("Mini.SemanticModel/definition/tables/Sales.tmdl");
        let original = std::fs::read_to_string(&table_path).expect("read table");
        let changed = format!(
            "{original}\n\tpartition Other = m\n\t\tsource = Odbc.Query(\"dsn\", \"SELECT 1\")\n"
        )
        .replace(
            "Source = #table({\"Amount\", \"Legacy\"}, {})",
            "Source = Value.NativeQuery(#table({\"Amount\", \"Legacy\"}, {}), \"SELECT 1\")",
        );
        std::fs::write(&table_path, changed).expect("write table");

        let args = ScanArgs {
            json: true,
            ..fixture_args(temp.0.join("Mini.pbip"))
        };
        let (_, stdout, _) = run_scan(&args, &temp.0, "");
        let payload = json_payload(&stdout);
        assert_eq!(payload["skips"]["count"], 2);
        let notices = payload["skips"]["notices"].as_array().expect("notices");
        assert!(
            notices[0]["detail"]
                .as_str()
                .unwrap()
                .contains("partition 'Sales'")
        );
        assert!(
            notices[1]["detail"]
                .as_str()
                .unwrap()
                .contains("partition 'Other'")
        );
    }

    /// A bookmark's saved filter binds only when its section's page still
    /// exists (issue #48). Two bookmarks save a filter on `'Sales'[Legacy]`,
    /// which nothing else binds except the dead measure: the live-page one is
    /// a root, the deleted-page one is an unused bookmark finding with a
    /// `stale_state` notice that `--strict` promotes to an error.
    #[test]
    fn a_bookmark_filter_binds_only_on_a_live_page() {
        fn bookmark(name: &str, section: &str) -> String {
            format!(
                r#"{{
                    "$schema": "https://developer.microsoft.com/json-schemas/fabric/item/report/definition/bookmark/2.1.0/schema.json",
                    "name": "{name}",
                    "explorationState": {{
                        "activeSection": "{section}",
                        "sections": {{
                            "{section}": {{
                                "filters": {{
                                    "byExpr": [
                                        {{
                                            "name": "Filter1",
                                            "type": "Categorical",
                                            "expression": {{
                                                "Column": {{
                                                    "Expression": {{"SourceRef": {{"Entity": "Sales"}}}},
                                                    "Property": "Legacy"
                                                }}
                                            }}
                                        }}
                                    ]
                                }}
                            }}
                        }}
                    }}
                }}"#
            )
        }
        let temp = TempDir::new("stale-bookmark");
        project_into(&temp.0, "Mini");
        temp.write(
            "Mini.Report/definition/bookmarks/Live.bookmark.json",
            &bookmark("Live", "P1"),
        );
        temp.write(
            "Mini.Report/definition/bookmarks/Stale.bookmark.json",
            &bookmark("Stale", "Pgone"),
        );

        let args = ScanArgs {
            json: true,
            ..fixture_args(temp.0.join("Mini.pbip"))
        };
        let (code, stdout, _) = run_scan(&args, &temp.0, "");

        assert_eq!(code, 1, "the dead measure is still unused");
        let payload: serde_json::Value = serde_json::from_str(&stdout).expect("valid json");

        // The live bookmark's saved filter is a root: 'Sales'[Legacy] stays
        // alive, while the stale bookmark joins the dead measure as a finding.
        let unused = payload["unused"].as_array().expect("unused array");
        assert_eq!(unused.len(), 2, "measure and bookmark: {unused:?}");
        assert!(
            unused
                .iter()
                .any(|finding| finding["id"] == "'Sales'[Legacy Total]")
        );
        assert!(unused.iter().any(|finding| {
            finding["type"] == "bookmark" && finding["id"] == "bookmark 'Stale'"
        }));
        assert!(
            !unused
                .iter()
                .any(|finding| finding["id"] == "'Sales'[Legacy]")
        );

        // The deleted page's section is skipped, and the skip is reported.
        assert_eq!(payload["skips"]["count"], 1);
        let notices = payload["skips"]["notices"].as_array().expect("notices");
        assert_eq!(notices[0]["kind"], "stale_state");
        assert_eq!(
            notices[0]["location"], "/explorationState/sections/Pgone",
            "the JSON pointer names the stale section"
        );
        let detail = notices[0]["detail"].as_str().expect("detail");
        assert!(
            detail.contains("'Stale'") && detail.contains("no longer defines"),
            "the notice names the bookmark and the cause: {detail}"
        );

        let strict_args = ScanArgs {
            strict: true,
            ..fixture_args(temp.0.join("Mini.pbip"))
        };
        let (strict_code, _, _) = run_scan(&strict_args, &temp.0, "");
        assert_eq!(
            strict_code, 2,
            "--strict turns the stale-state notice into an error"
        );

        let bookmarks_only = ScanArgs {
            json: true,
            types: vec!["bookmark".to_string()],
            ..fixture_args(temp.0.join("Mini.pbip"))
        };
        let (code, stdout, _) = run_scan(&bookmarks_only, &temp.0, "");
        let selected: serde_json::Value = serde_json::from_str(&stdout).expect("valid json");
        assert_eq!(code, 1);
        assert_eq!(selected["unused"].as_array().unwrap().len(), 1);
        assert_eq!(selected["unused"][0]["id"], "bookmark 'Stale'");
        assert_eq!(selected["summary"]["unused_total"], 2);

        let measures_only = ScanArgs {
            json: true,
            types: vec!["measure".to_string()],
            ..fixture_args(temp.0.join("Mini.pbip"))
        };
        let (code, stdout, _) = run_scan(&measures_only, &temp.0, "");
        let selected: serde_json::Value = serde_json::from_str(&stdout).expect("valid json");
        assert_eq!(code, 1);
        assert_eq!(selected["unused"].as_array().unwrap().len(), 1);
        assert_eq!(selected["unused"][0]["id"], "'Sales'[Legacy Total]");
        assert_eq!(selected["summary"]["unused_total"], 2);

        let both = ScanArgs {
            json: true,
            types: vec!["measure".to_string(), "bookmark".to_string()],
            ..fixture_args(temp.0.join("Mini.pbip"))
        };
        let (code, stdout, _) = run_scan(&both, &temp.0, "");
        let selected: serde_json::Value = serde_json::from_str(&stdout).expect("valid json");
        assert_eq!(code, 1);
        assert_eq!(selected["unused"].as_array().unwrap().len(), 2);

        let (code, plain, _) = run_scan(
            &ScanArgs {
                plain: true,
                types: vec!["bookmark".to_string()],
                ..fixture_args(temp.0.join("Mini.pbip"))
            },
            &temp.0,
            "",
        );
        assert_eq!(code, 1);
        assert_eq!(plain.trim(), "bookmark\tbookmark 'Stale'");
        let (code, human, _) = run_scan(
            &ScanArgs {
                types: vec!["bookmark".to_string()],
                ..fixture_args(temp.0.join("Mini.pbip"))
            },
            &temp.0,
            "",
        );
        assert_eq!(code, 1);
        assert!(human.contains("Bookmarks (1)"));
        assert!(human.contains("(1 unused hidden by type filters)"));

        let (code, summary, _) = run_scan(
            &ScanArgs {
                summary: true,
                types: vec!["bookmark".to_string()],
                ..fixture_args(temp.0.join("Mini.pbip"))
            },
            &temp.0,
            "",
        );
        assert_eq!(code, 1);
        assert!(summary.contains("Bookmarks: 1"));
        assert!(!summary.contains("bookmark 'Stale'"));
        let (code, stdout, stderr) = run_scan(
            &ScanArgs {
                quiet: true,
                types: vec!["bookmark".to_string()],
                ..fixture_args(temp.0.join("Mini.pbip"))
            },
            &temp.0,
            "",
        );
        assert_eq!(code, 1);
        assert!(stdout.is_empty());
        assert!(stderr.is_empty());

        let named = bookmark("Stale", "Pgone").replace(
            "\"name\": \"Stale\",",
            "\"name\": \"Stale\", \"displayName\": \"FY24 view\",",
        );
        temp.write(
            "Mini.Report/definition/bookmarks/Stale.bookmark.json",
            &named,
        );
        temp.write(
            "ripbi.toml",
            "target = \"Mini.SemanticModel\"\n\n[scan]\nignore = [\"*FY24 view*\"]\n",
        );
        let (code, stdout, _) = run_scan(&bookmarks_only, &temp.0, "");
        let ignored: serde_json::Value = serde_json::from_str(&stdout).expect("valid json");
        assert_eq!(
            code, 0,
            "the display-name glob suppresses the only selected finding"
        );
        assert!(ignored["unused"].as_array().unwrap().is_empty());
        assert_eq!(ignored["summary"]["ignored"], 1);
        assert_eq!(ignored["summary"]["unused_total"], 2);
    }

    #[test]
    fn duplicate_report_paths_are_ingested_once() {
        let temp = TempDir::new("dedupe");
        let pbip = mini_pbip().join("Mini.pbip");
        let report = mini_pbip().join("Mini.Report");
        let args = ScanArgs {
            json: true,
            reports: vec![report.clone(), report],
            ..fixture_args(pbip)
        };
        let (code, stdout, _) = run_scan(&args, &temp.0, "");

        assert_eq!(code, 1);
        let payload: serde_json::Value = serde_json::from_str(&stdout).expect("valid json");
        let reports = payload["reports"].as_array().expect("reports array");
        assert_eq!(
            reports.len(),
            1,
            "the report list must be deduplicated: {reports:?}"
        );
    }
}

/// The phone layout (`Report/definition.mobile/`, issue #49): its visuals bind
/// the same model as the desktop tree, so a field referenced only there is
/// live — phone users see it — and must never surface as an "unused" finding.
mod mobile_layout {
    use super::*;

    /// A phone-layout card projecting the mini fixture's dead column, written
    /// beside the desktop `definition/` as `definition.mobile/`.
    fn plant_mobile_tree(temp: &TempDir) {
        temp.write(
            "Mini.Report/definition.mobile/pages/P1/page.json",
            &r#"{
                    "$schema": "https://developer.microsoft.com/json-schemas/fabric/item/report/definition/page/2.1.0/schema.json",
                    "name": "P1",
                    "displayName": "Overview",
                    "displayOption": "FitToPage",
                    "height": 1280,
                    "width": 720
                }"#
            .replace("    ", ""),
        );
        temp.write(
            "Mini.Report/definition.mobile/pages/P1/visuals/VM/visual.json",
            &r#"{
                    "$schema": "https://developer.microsoft.com/json-schemas/fabric/item/report/definition/visualContainer/2.13.0/schema.json",
                    "name": "VM",
                    "position": {"x": 0, "y": 0, "z": 0, "height": 200, "width": 340, "tabOrder": 10},
                    "visual": {
                        "visualType": "card",
                        "query": {
                            "queryState": {
                                "Values": {
                                    "projections": [
                                        {
                                            "field": {
                                                "Column": {
                                                    "Expression": {"SourceRef": {"Entity": "Sales"}},
                                                    "Property": "Legacy"
                                                }
                                            },
                                            "queryRef": "Sales.Legacy",
                                            "active": true
                                        }
                                    ]
                                }
                            }
                        },
                        "drillFilterOtherVisuals": true
                    }
                }"#
            .replace("    ", ""),
        );
    }

    /// The issue's acceptance: a field appearing only under the mobile tree
    /// reports zero findings — here the dead column `'Sales'[Legacy]`, kept
    /// alive by the phone card alone.
    #[test]
    fn a_field_bound_only_in_the_phone_layout_stays_live() {
        let temp = TempDir::new("mobile-live");
        project_into(&temp.0, "Mini");
        plant_mobile_tree(&temp);

        let args = ScanArgs {
            json: true,
            ..fixture_args(temp.0.join("Mini.pbip"))
        };
        let (code, stdout, _) = run_scan(&args, &temp.0, "");

        // The column is live; the untouched dead measure is still a finding.
        assert_eq!(code, 1);
        let payload: serde_json::Value = serde_json::from_str(&stdout).expect("valid json");
        let unused = payload["unused"].as_array().expect("unused array");
        assert_eq!(unused.len(), 1, "only the measure: {unused:?}");
        assert_eq!(unused[0]["id"], "'Sales'[Legacy Total]");

        // The phone card is a root beside the desktop one, so the summary's
        // root count sees both layouts.
        assert_eq!(payload["summary"]["roots"], 2);

        // No skips: the anchor-less phone layout is parsed silently.
        assert_eq!(payload["skips"]["count"], 0);
    }

    /// The flip side: with the phone layout removed, the same project flags
    /// the column — the two tests together prove the mobile tree alone
    /// decides the field's liveness.
    #[test]
    fn the_same_project_without_the_phone_layout_flags_the_field() {
        let temp = TempDir::new("mobile-absent");
        project_into(&temp.0, "Mini");

        let args = ScanArgs {
            json: true,
            ..fixture_args(temp.0.join("Mini.pbip"))
        };
        let (code, stdout, _) = run_scan(&args, &temp.0, "");

        assert_eq!(code, 1);
        let payload: serde_json::Value = serde_json::from_str(&stdout).expect("valid json");
        let unused = payload["unused"].as_array().expect("unused array");
        let ids: Vec<&str> = unused
            .iter()
            .map(|finding| finding["id"].as_str().expect("id"))
            .collect();
        assert_eq!(
            ids,
            vec!["'Sales'[Legacy]", "'Sales'[Legacy Total]"],
            "both dead objects are flagged: {unused:?}"
        );
        assert_eq!(payload["summary"]["roots"], 1, "desktop root only");
    }
}

/// `--report` anchors alone derive the model; a report PATH pairs through its
/// dataset name when nothing else ties it to a sibling model.
mod derivation {
    use super::*;

    /// The standalone-report layout: two models in one folder, so only the
    /// report's `definition.pbir` dataset name can tie it to its model.
    fn standalone_report(temp: &TempDir, catalog: &str) -> PathBuf {
        model_into(&temp.0, "Sales");
        model_into(&temp.0, "Decoy");
        report_into(
            &temp.0,
            "Standalone.Report",
            Some(&by_connection(&format!(
                "Data Source=powerbi://x;Initial Catalog={catalog}"
            ))),
        )
    }

    #[test]
    fn a_report_path_pairs_through_its_dataset_name() {
        let temp = TempDir::new("derive-path");
        let report = standalone_report(&temp, "Sales");

        let (code, stdout, stderr) = scan_path(&report, &temp.0);

        assert_eq!(
            code, 1,
            "the mini fixture's dead chain:\n{stdout}\n{stderr}"
        );
        assert!(
            stderr.contains("Sales.SemanticModel"),
            "the dataset name picked the model:\n{stderr}"
        );
        assert!(stdout.contains("2 unused"), "findings:\n{stdout}");
    }

    #[test]
    fn a_report_flag_alone_derives_its_model_and_scans_only_it() {
        let temp = TempDir::new("derive-flag");
        let report = standalone_report(&temp, "Sales");
        let args = ScanArgs {
            reports: vec![report],
            ..ScanArgs::default()
        };

        let (code, stdout, stderr) = run_scan(&args, &temp.0, "");

        assert_eq!(code, 1, "{stdout}\n{stderr}");
        assert!(
            stderr.contains("Sales.SemanticModel") && stderr.contains("1 report"),
            "the derived model is announced with only the passed report:\n{stderr}"
        );
        assert!(stdout.contains("2 unused"), "findings:\n{stdout}");
    }

    #[test]
    fn anchors_pairing_different_models_refuse() {
        let temp = TempDir::new("derive-conflict");
        model_into(&temp.0, "Sales");
        model_into(&temp.0, "Other");
        let first = report_into(
            &temp.0,
            "One.Report",
            Some(&by_connection(
                "Data Source=powerbi://x;Initial Catalog=Sales",
            )),
        );
        let second = report_into(
            &temp.0,
            "Two.Report",
            Some(&by_connection(
                "Data Source=powerbi://x;Initial Catalog=Other",
            )),
        );
        let args = ScanArgs {
            reports: vec![first, second],
            ..ScanArgs::default()
        };

        let (code, _, stderr) = run_scan(&args, &temp.0, "");

        assert_eq!(code, 2);
        assert!(stderr.contains("pairs with"), "conflict error:\n{stderr}");
        assert!(
            stderr.contains("--model"),
            "the hint names the way out:\n{stderr}"
        );
    }

    #[test]
    fn a_model_less_report_pbip_derives_through_its_report() {
        let temp = TempDir::new("derive-pbip-thin");
        model_into(&temp.0, "Sales");
        model_into(&temp.0, "Decoy");
        report_into(
            &temp.0,
            "Standalone.Report",
            Some(&by_connection(
                "Data Source=powerbi://x;Initial Catalog=Sales",
            )),
        );
        temp.write("Standalone.pbip", "{}");

        let args = ScanArgs {
            path: Some(temp.0.join("Standalone.pbip")),
            ..ScanArgs::default()
        };
        let (code, stdout, stderr) = run_scan(&args, &temp.0, "");

        assert_eq!(
            code, 1,
            "{stdout}
{stderr}"
        );
        assert!(
            stderr.contains("Sales.SemanticModel") && stderr.contains("1 report"),
            "the report's dataset name picked the model:
{stderr}"
        );
    }

    #[test]
    fn a_plain_folder_anchor_cannot_derive_a_model() {
        let temp = TempDir::new("derive-plain");
        temp.mkdir("just-a-folder");
        let args = ScanArgs {
            reports: vec![temp.0.join("just-a-folder")],
            ..ScanArgs::default()
        };

        let (code, _, stderr) = run_scan(&args, &temp.0, "");

        assert_eq!(code, 2);
        assert!(
            stderr.contains("does not name a report or a project"),
            "error:\n{stderr}"
        );
        assert!(stderr.contains("--model"), "the hint:\n{stderr}");
    }
}
