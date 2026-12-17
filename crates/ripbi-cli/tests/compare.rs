//! Integration tests for `scan --compare-root` (issue #141): the same scan
//! reruns in another checkout, only findings that did not exist there are
//! reported and gate the exit code, and findings gone since are listed as
//! fixed.

#[expect(dead_code, reason = "other test binaries use these helpers")]
mod common;

use std::fs;
use std::path::{Path, PathBuf};

use ripbi_cli::cli::ScanArgs;

use common::{TempDir, auto_datetime_pbip, broken_visual_pbip, json_payload, mini_pbip, run_scan};

/// Two checkouts of one fixture: `base/` (the comparison) and `head/` (the
/// change under test). Scans run in `head/` by discovery, exactly like CI
/// running `rib scan --compare-root ../base` from the repository root.
struct Checkouts {
    temp: TempDir,
}

impl Checkouts {
    fn of(name: &str, fixture: &Path) -> Self {
        let temp = TempDir::new(name);
        for side in ["base", "head"] {
            let dir = temp.mkdir(side);
            copy(fixture, &dir);
        }
        Self { temp }
    }

    fn base(&self) -> PathBuf {
        self.temp.0.join("base")
    }

    fn head(&self) -> PathBuf {
        self.temp.0.join("head")
    }

    /// Rewrites one file in `side`, replacing `from` with `to` exactly once.
    fn edit(&self, side: &str, relative: &str, from: &str, to: &str) {
        let path = self.temp.0.join(side).join(relative);
        // Multiline edit patterns use LF even when Git checks out CRLF on Windows.
        let text = fs::read_to_string(&path)
            .expect("read fixture file")
            .replace("\r\n", "\n");
        assert_eq!(text.matches(from).count(), 1, "{from:?} in {relative}");
        fs::write(&path, text.replace(from, to)).expect("write fixture file");
    }

    fn scan(&self, extra: ScanArgs) -> (i32, String, String) {
        let args = ScanArgs {
            compare_root: Some(self.base()),
            ..extra
        };
        run_scan(&args, &self.head(), "")
    }
}

fn copy(from: &Path, to: &Path) {
    for entry in fs::read_dir(from).expect("read fixture") {
        let entry = entry.expect("entry");
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            fs::create_dir_all(&target).expect("mkdir");
            copy(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), &target).expect("copy");
        }
    }
}

const SALES: &str = "Mini.SemanticModel/definition/tables/Sales.tmdl";
const VISUAL: &str = "Mini.Report/definition/pages/P1/visuals/V1/visual.json";

/// A measure no visual binds and no expression names.
const DEAD_MEASURE: &str = "\tmeasure 'Draft KPI' = 1\n\t\tlineageTag: 99999999-9999-9999-9999-999999999990\n\n\tcolumn Amount";

#[test]
fn identical_checkouts_report_nothing_new() {
    let checkouts = Checkouts::of("compare-same", &mini_pbip());
    let (code, stdout, stderr) = checkouts.scan(ScanArgs::default());

    assert_eq!(code, 0, "nothing new:\n{stdout}\n{stderr}");
    assert!(stdout.contains("No unused objects"), "{stdout}");
    assert!(stdout.contains("(2 findings already in"), "{stdout}");
    assert!(stdout.contains("No unused objects"), "{stdout}");
    assert!(!stdout.contains("Fixed since"), "{stdout}");
}

#[test]
fn a_new_dead_measure_is_the_only_finding_and_gates() {
    let checkouts = Checkouts::of("compare-new", &mini_pbip());
    checkouts.edit("head", SALES, "\tcolumn Amount", DEAD_MEASURE);

    let (code, stdout, stderr) = checkouts.scan(ScanArgs::default());
    assert_eq!(code, 1, "{stdout}");
    assert!(stdout.contains("1 unused object "), "{stdout}");
    assert!(stdout.contains("'Sales'[Draft KPI]"), "{stdout}");
    assert!(!stdout.contains("'Sales'[Legacy Total]"), "{stdout}");
    assert!(
        stderr.contains("hint: Remove the new unused objects") && stderr.contains("ripbi_keep"),
        "the gate points at the annotation:\n{stderr}"
    );
}

/// The keep hint belongs to a failing comparison only: not to a clean one,
/// and not to a plain scan whose findings are not "new".
#[test]
fn the_keep_hint_needs_new_unused_findings() {
    let checkouts = Checkouts::of("compare-hint", &mini_pbip());
    let (code, _, stderr) = checkouts.scan(ScanArgs::default());
    assert_eq!(code, 0);
    assert!(!stderr.contains("ripbi_keep"), "{stderr}");

    let (code, _, stderr) = run_scan(&ScanArgs::default(), &checkouts.head(), "");
    assert_eq!(code, 1);
    assert!(!stderr.contains("ripbi_keep"), "{stderr}");
}

/// Issue #151: the same new measure, annotated as deliberately kept, is a
/// root rather than a finding — the PR passes the gate.
#[test]
fn a_new_measure_kept_by_annotation_passes_the_gate() {
    let checkouts = Checkouts::of("compare-kept", &mini_pbip());
    let kept = DEAD_MEASURE.replace(
        "\n\n\tcolumn Amount",
        "\n\t\tannotation ripbi_keep = Used by the Finance Excel pivot\n\n\tcolumn Amount",
    );
    checkouts.edit("head", SALES, "\tcolumn Amount", &kept);

    let (code, stdout, _) = checkouts.scan(ScanArgs::default());
    assert_eq!(code, 0, "{stdout}");
    assert!(stdout.contains("No unused objects"), "{stdout}");
    assert!(!stdout.contains("Draft KPI"), "{stdout}");

    let args = ScanArgs {
        ignore_keep: true,
        markdown_file: Some(checkouts.head().join("summary.md")),
        ..ScanArgs::default()
    };
    let (code, stdout, stderr) = checkouts.scan(args.clone());
    assert_eq!(code, 1, "{stdout}");
    assert!(stdout.contains("Draft KPI"), "{stdout}");
    assert!(!stderr.contains("annotation ripbi_keep ="), "{stderr}");
    let summary = fs::read_to_string(checkouts.head().join("summary.md")).unwrap();
    assert!(!summary.contains("annotation ripbi_keep ="), "{summary}");

    checkouts.edit("base", SALES, "\tcolumn Amount", &kept);
    let (code, stdout, _) = checkouts.scan(args);
    assert_eq!(code, 0, "the baseline must also ignore keeps: {stdout}");
    assert!(stdout.contains("(3 findings already in"), "{stdout}");
}

/// Report changes count too: rebinding the card from `Total` to `Legacy
/// Total` kills `Total` and `Amount` (new) and revives the legacy pair (fixed).
#[test]
fn report_changes_are_compared_across_both_sides() {
    let checkouts = Checkouts::of("compare-report", &mini_pbip());
    checkouts.edit(
        "head",
        VISUAL,
        "\"Property\": \"Total\"",
        "\"Property\": \"Legacy Total\"",
    );

    let (code, stdout, _) = checkouts.scan(ScanArgs::default());
    assert_eq!(code, 1, "{stdout}");
    assert!(stdout.contains("'Sales'[Total]"), "{stdout}");
    assert!(stdout.contains("'Sales'[Amount]"), "{stdout}");
    assert!(stdout.contains("Fixed since"), "{stdout}");
    assert!(
        stdout.contains("'Sales'[Legacy Total]  measure"),
        "{stdout}"
    );
    assert!(stdout.contains("'Sales'[Legacy]  column"), "{stdout}");
}

#[test]
fn findings_removed_since_the_base_are_listed_as_fixed() {
    let checkouts = Checkouts::of("compare-fixed", &mini_pbip());
    checkouts.edit("base", SALES, "\tcolumn Amount", DEAD_MEASURE);

    let (code, stdout, _) = checkouts.scan(ScanArgs::default());
    assert_eq!(code, 0, "a fixed finding never fails the run:\n{stdout}");
    assert!(stdout.contains("Fixed since"), "{stdout}");
    assert!(stdout.contains("'Sales'[Draft KPI]  measure"), "{stdout}");

    let (_, plain, _) = checkouts.scan(ScanArgs {
        plain: true,
        ..ScanArgs::default()
    });
    assert_eq!(plain, "fixed:measure\t'Sales'[Draft KPI]\n");

    let (_, summary, _) = checkouts.scan(ScanArgs {
        summary: true,
        ..ScanArgs::default()
    });
    assert!(summary.contains(": 1\n"), "{summary}");
    assert!(summary.contains("Fixed since"), "{summary}");
}

/// A finding hidden by type selection is still detected: it must not read as
/// fixed just because this run did not report it.
#[test]
fn filtered_findings_are_not_fixed() {
    let checkouts = Checkouts::of("compare-filtered", &mini_pbip());
    let (code, stdout, _) = checkouts.scan(ScanArgs {
        types: vec!["measure".to_string()],
        ..ScanArgs::default()
    });
    assert_eq!(code, 0, "{stdout}");
    assert!(!stdout.contains("Fixed since"), "{stdout}");
}

#[test]
fn json_carries_the_comparison_only_when_asked() {
    let checkouts = Checkouts::of("compare-json", &mini_pbip());
    checkouts.edit("head", SALES, "\tcolumn Amount", DEAD_MEASURE);
    let json = || ScanArgs {
        json: true,
        ..ScanArgs::default()
    };

    let (code, stdout, _) = checkouts.scan(json());
    assert_eq!(code, 1);
    let payload = json_payload(&stdout);
    assert_eq!(payload["summary"]["unused"], 1);
    assert_eq!(payload["unused"][0]["id"], "'Sales'[Draft KPI]");
    assert_eq!(payload["compare"]["existing"], 2);
    assert!(
        payload["compare"]["fixed"]
            .as_array()
            .expect("fixed")
            .is_empty()
    );

    let (_, stdout, _) = run_scan(&json(), &checkouts.head(), "");
    assert!(
        json_payload(&stdout).get("compare").is_none(),
        "no --compare-root, no field: other scans' JSON is unchanged"
    );
}

#[test]
fn a_missing_compare_root_is_an_error_with_a_hint() {
    let checkouts = Checkouts::of("compare-missing", &mini_pbip());
    let args = ScanArgs {
        compare_root: Some(checkouts.temp.0.join("nope")),
        ..ScanArgs::default()
    };
    let (code, _, stderr) = run_scan(&args, &checkouts.head(), "");
    assert_eq!(code, 2);
    assert!(stderr.contains("is not a folder"), "{stderr}");
    assert!(
        stderr.contains("hint: check out the base revision"),
        "{stderr}"
    );
}

/// A model this change adds has nothing to compare against: a note, and every
/// finding is new.
#[test]
fn a_base_without_the_model_makes_every_finding_new() {
    let checkouts = Checkouts::of("compare-empty", &mini_pbip());
    fs::remove_dir_all(checkouts.base()).expect("clear base");
    fs::create_dir_all(checkouts.base()).expect("empty base");

    let (code, stdout, stderr) = checkouts.scan(ScanArgs::default());
    assert_eq!(code, 1, "{stdout}");
    assert!(stderr.contains("! nothing to compare in"), "{stderr}");
    assert!(stdout.contains("2 unused objects"), "{stdout}");
    assert!(stdout.contains("(0 findings already in"), "{stdout}");
}

/// A base checkout with the model but no report connected to it.
fn without_reports(name: &str) -> Checkouts {
    let checkouts = Checkouts::of(name, &mini_pbip());
    fs::remove_dir_all(checkouts.base().join("Mini.Report")).expect("drop base report");
    fs::remove_file(checkouts.base().join("Mini.pbip")).expect("drop base project");
    checkouts
}

impl Checkouts {
    /// The CI command line, run by the real binary from `head/`: the model as
    /// a relative PATH and a report search folder, so both resolve against
    /// each checkout exactly as they do in a pipeline.
    fn ci_scan(&self, extra: &[&str]) -> (i32, String, String) {
        let output = assert_cmd::Command::cargo_bin("ripbi")
            .expect("the ripbi binary")
            .current_dir(self.head())
            .args(["scan", "Mini.SemanticModel", "--report", "."])
            .arg("--compare-root")
            .arg(self.base())
            .args(["--no-input", "--no-color"])
            .args(extra)
            .env("NO_COLOR", "1")
            .env("RIPBI_NO_UPDATE_CHECK", "1")
            .output()
            .expect("run ripbi");
        (
            output.status.code().expect("exit code"),
            String::from_utf8(output.stdout).expect("utf-8 stdout"),
            String::from_utf8(output.stderr).expect("utf-8 stderr"),
        )
    }
}

/// The first report connected to an existing model: the base skipped the
/// model, so its dead objects are unverified — never "new", never clean —
/// with or without `--allow-no-reports`.
#[test]
fn a_base_without_connected_reports_is_a_skipped_baseline_not_a_clean_one() {
    for flags in [&["--strict", "--allow-no-reports"][..], &["--strict"][..]] {
        let checkouts = without_reports(&format!("compare-skipped-{}", flags.len()));
        let (code, stdout, stderr) = checkouts.ci_scan(flags);

        assert_eq!(
            code, 0,
            "unverified findings never gate:\n{stdout}\n{stderr}"
        );
        assert!(stdout.contains("No unused objects"), "{stdout}");
        assert!(stdout.contains("(2 unused unverified"), "{stdout}");
        assert!(stderr.contains("! baseline skipped in"), "{stderr}");
        assert!(stderr.contains("no connected reports"), "{stderr}");
        assert!(!stdout.contains("Fixed since"), "{stdout}");
    }
}

#[test]
fn a_skipped_baseline_is_explicit_in_machine_readable_output() {
    let checkouts = without_reports("compare-skipped-json");
    let (code, stdout, _) = checkouts.ci_scan(&["--json"]);
    assert_eq!(code, 0, "{stdout}");
    let payload = json_payload(&stdout);
    assert!(payload["unused"].as_array().expect("unused").is_empty());
    assert_eq!(payload["compare"]["baseline"], "skipped");
    assert_eq!(payload["compare"]["existing"], 0);
    assert!(
        payload["compare"]["baseline_detail"]
            .as_str()
            .expect("detail")
            .contains("no connected reports"),
        "{stdout}"
    );
    let unverified: Vec<&str> = payload["compare"]["unverified"]
        .as_array()
        .expect("unverified")
        .iter()
        .map(|entry| entry["id"].as_str().expect("id"))
        .collect();
    assert_eq!(unverified, ["'Sales'[Legacy]", "'Sales'[Legacy Total]"]);

    let (_, plain, _) = checkouts.ci_scan(&["--plain"]);
    assert_eq!(
        plain,
        "unverified:column\t'Sales'[Legacy]\nunverified:measure\t'Sales'[Legacy Total]\n"
    );

    let markdown = checkouts.temp.0.join("summary.md");
    checkouts.ci_scan(&["--markdown-file", markdown.to_str().expect("utf-8 path")]);
    let markdown = fs::read_to_string(markdown).expect("markdown written");
    assert!(markdown.contains("**Baseline skipped:**"), "{markdown}");
}

/// Objects the change adds are still compared against a skipped baseline:
/// identity says they did not exist there, so they are new and gate.
#[test]
fn a_new_dead_measure_still_gates_against_a_skipped_baseline() {
    let checkouts = without_reports("compare-skipped-new");
    checkouts.edit("head", SALES, "\tcolumn Amount", DEAD_MEASURE);

    let (code, stdout, _) = checkouts.ci_scan(&["--strict", "--allow-no-reports"]);
    assert_eq!(code, 1, "{stdout}");
    assert!(stdout.contains("1 unused object "), "{stdout}");
    assert!(stdout.contains("'Sales'[Draft KPI]"), "{stdout}");
    assert!(!stdout.contains("'Sales'[Legacy Total]"), "{stdout}");
}

#[test]
fn comparable_baselines_say_so_and_missing_ones_too() {
    let checkouts = Checkouts::of("compare-coverage", &mini_pbip());
    let json = || ScanArgs {
        json: true,
        ..ScanArgs::default()
    };
    let (_, stdout, _) = checkouts.scan(json());
    let payload = json_payload(&stdout);
    assert_eq!(payload["compare"]["baseline"], "scanned");
    assert!(payload["compare"].get("baseline_detail").is_none());
    assert!(
        payload["compare"]["unverified"]
            .as_array()
            .expect("unverified")
            .is_empty()
    );

    fs::remove_dir_all(checkouts.base()).expect("clear base");
    fs::create_dir_all(checkouts.base()).expect("empty base");
    let (code, stdout, _) = checkouts.scan(json());
    assert_eq!(code, 1, "{stdout}");
    assert_eq!(json_payload(&stdout)["compare"]["baseline"], "unavailable");
}

#[test]
fn unchanged_breakage_does_not_gate_under_broken() {
    let checkouts = Checkouts::of("compare-broken", &broken_visual_pbip());
    let broken = || ScanArgs {
        broken: true,
        ..ScanArgs::default()
    };

    let (code, stdout, _) = run_scan(&broken(), &checkouts.head(), "");
    assert_eq!(code, 1, "the fixture has breakage:\n{stdout}");

    let (code, stdout, _) = checkouts.scan(broken());
    assert_eq!(
        code, 0,
        "breakage the base already had no longer gates:\n{stdout}"
    );
}

/// Auto date/time rows compare per table; a dead table's own finding goes
/// with its row instead of resurfacing as a generic table finding.
#[test]
fn unchanged_auto_date_time_rows_do_not_gate() {
    let checkouts = Checkouts::of("compare-adt", &auto_datetime_pbip());
    let (code, stdout, _) = checkouts.scan(ScanArgs {
        json: true,
        ..ScanArgs::default()
    });
    assert_eq!(code, 0, "{stdout}");
    let payload = json_payload(&stdout);
    assert!(
        payload["unused"].as_array().expect("unused").is_empty(),
        "{stdout}"
    );
    assert!(
        payload["auto_date_time"]
            .as_array()
            .expect("rows")
            .iter()
            .all(|row| row["verdict"] == "in_use"),
        "only informational rows remain:\n{stdout}"
    );
}

/// The hand-edit that first exposed this: a measure indented with spaces. It
/// must cost nothing else in its table, so the comparison reports exactly the
/// new measure — never the rest of the table as "fixed".
#[test]
fn a_space_indented_measure_is_new_and_breaks_nothing_else() {
    let checkouts = Checkouts::of("compare-spaces", &mini_pbip());
    checkouts.edit(
        "head",
        SALES,
        "\tcolumn Amount",
        "    measure 'Try Me' = 1\n\n\tcolumn Amount",
    );

    let (code, stdout, stderr) = checkouts.scan(ScanArgs::default());
    assert_eq!(code, 1, "{stdout}");
    assert!(stdout.contains("1 unused object "), "{stdout}");
    assert!(stdout.contains("'Sales'[Try Me]"), "{stdout}");
    assert!(!stdout.contains("Fixed since"), "{stdout}");
    assert!(stderr.contains("indented with spaces"), "{stderr}");
}

/// A skip that drops an object makes every "fixed" claim suspect: the list
/// carries a caveat, and JSON says so.
#[test]
fn fixed_findings_carry_a_caveat_when_the_parse_dropped_objects() {
    let checkouts = Checkouts::of("compare-damage", &mini_pbip());
    checkouts.edit("base", SALES, "\tcolumn Amount", DEAD_MEASURE);
    checkouts.edit(
        "head",
        SALES,
        "\tcolumn Amount",
        "    isHidden\n\tcolumn Amount",
    );

    let (code, stdout, stderr) = checkouts.scan(ScanArgs::default());
    assert_eq!(code, 0, "{stdout}");
    assert!(stdout.contains("'Sales'[Draft KPI]  measure"), "{stdout}");
    assert!(stdout.contains("may be parse damage"), "{stdout}");
    assert!(stderr.contains("could not be placed"), "{stderr}");

    let (_, json, _) = checkouts.scan(ScanArgs {
        json: true,
        ..ScanArgs::default()
    });
    assert_eq!(json_payload(&json)["compare"]["fixed_uncertain"], true);

    let (_, clean, _) = Checkouts::of("compare-damage-clean", &mini_pbip()).scan(ScanArgs {
        json: true,
        ..ScanArgs::default()
    });
    assert_eq!(json_payload(&clean)["compare"]["fixed_uncertain"], false);
}

mod impact {
    use super::*;
    use serde_json::json;

    fn summary(checkouts: &Checkouts) -> (serde_json::Value, String) {
        let md = checkouts.head().join("summary.md");
        let (code, stdout, stderr) = checkouts.scan(ScanArgs {
            json: true,
            markdown_file: Some(md.clone()),
            ..ScanArgs::default()
        });
        assert_eq!(code, 0, "{stdout}\n{stderr}");
        let payload = json_payload(&stdout);
        assert_eq!(payload["summary"]["findings"], 0);
        (payload, fs::read_to_string(md).unwrap())
    }

    #[test]
    fn adventureworks_profit_change_groups_six_bindings_in_three_visuals() {
        let samples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples");
        let checkouts = Checkouts {
            temp: TempDir::new("compare-adventure"),
        };
        for side in ["base", "head"] {
            let dir = checkouts.temp.mkdir(side);
            for item in [
                "AdventureWorks Sales.Report",
                "AdventureWorks Sales.SemanticModel",
            ] {
                let target = dir.join(item);
                fs::create_dir(&target).unwrap();
                copy(&samples.join(item), &target);
            }
            let project = "AdventureWorks Sales.pbip";
            fs::copy(samples.join(project), dir.join(project)).unwrap();
        }
        let (same, md) = summary(&checkouts);
        assert!(same["compare"].get("impact").is_none());
        assert!(!md.contains("Measure impact"));

        checkouts.edit(
            "head",
            "AdventureWorks Sales.SemanticModel/definition/tables/Sales.tmdl",
            "DIVIDE([Profit], [Sales])",
            "DIVIDE([Profit], [Sales], 0)",
        );
        let (payload, md) = summary(&checkouts);
        let impact = &payload["compare"]["impact"];
        assert_eq!(impact["changed"], json!(["'Sales'[Profit %]"]));
        assert_eq!(impact["deleted"], json!([]));
        assert_eq!(impact["coverage_gaps"], json!([]));
        assert_eq!(impact["binding_count"], 6);
        let sites = impact["visuals"].as_array().unwrap();
        assert_eq!(sites.len(), 3);
        assert!(
            sites
                .iter()
                .all(|v| v["report"] == "AdventureWorks Sales.Report"
                    && v["page"] == "ReportSection")
        );
        assert_eq!(
            sites
                .iter()
                .map(|v| v["bindings"].as_array().unwrap().len())
                .sum::<usize>(),
            6
        );
        for text in [
            "1 changed measure",
            "3 visuals",
            "6 bindings",
            "Overview",
            "Product details",
            "Values",
            "sort",
            "conditional formatting",
        ] {
            assert!(md.contains(text), "{text} missing from {md}");
        }
    }

    #[test]
    fn deletion_traces_the_base_visual_even_after_it_has_been_rebound() {
        let checkouts = Checkouts::of("compare-deletion", &mini_pbip());
        checkouts.edit("head", SALES, "measure Total =", "measure Revenue =");
        checkouts.edit(
            "head",
            VISUAL,
            "\"Property\": \"Total\"",
            "\"Property\": \"Revenue\"",
        );
        let (payload, md) = summary(&checkouts);
        let impact = &payload["compare"]["impact"];
        assert_eq!(impact["deleted"], json!(["'Sales'[Total]"]));
        assert_eq!(impact["changed"], json!([]));
        assert_eq!(impact["visuals"][0]["visual"], "V1");
        assert_eq!(impact["binding_count"], 1);
        assert!(md.contains("Deleted (base checkout)"), "{md}");
    }

    #[test]
    fn two_changed_measures_reaching_the_same_binding_show_both_paths_once() {
        let checkouts = Checkouts::of("compare-indirect", &mini_pbip());
        for side in ["base", "head"] {
            checkouts.edit(
                side,
                SALES,
                "measure Total = SUM('Sales'[Amount])",
                "measure Input = SUM('Sales'[Amount])\n\n\tmeasure Total = [Input]",
            );
        }
        checkouts.edit(
            "head",
            SALES,
            "SUM('Sales'[Amount])",
            "SUM('Sales'[Amount]) + 1",
        );
        checkouts.edit("head", SALES, "Total = [Input]", "Total = [Input] * 2");
        let (payload, md) = summary(&checkouts);
        let impact = &payload["compare"]["impact"];
        assert_eq!(impact["binding_count"], 1);
        assert_eq!(
            impact["visuals"][0]["bindings"][0]["paths"],
            json!([["'Sales'[Input]", "'Sales'[Total]"], ["'Sales'[Total]"]])
        );
        assert!(md.contains("`'Sales'[Input]` → `'Sales'[Total]`"), "{md}");
    }

    #[test]
    fn ambiguous_names_are_neither_changed_nor_deleted() {
        let checkouts = Checkouts::of("compare-impact-ambiguous", &mini_pbip());
        checkouts.edit(
            "head",
            SALES,
            "\tcolumn Amount",
            "\tmeasure TOTAL = 1\n\n\tcolumn Amount",
        );
        let (payload, md) = summary(&checkouts);
        let impact = &payload["compare"]["impact"];
        assert_eq!(impact["changed"], json!([]));
        assert_eq!(impact["deleted"], json!([]));
        assert_eq!(impact["binding_count"], 0);
        assert!(
            md.contains("ambiguous or unreadable measure [Total]"),
            "{md}"
        );
    }

    #[test]
    fn deleting_a_used_measure_preserves_the_broken_reference_gate() {
        let checkouts = Checkouts::of("compare-impact-broken", &mini_pbip());
        // Keep Amount live through another measure in both checkouts.
        for side in ["base", "head"] {
            checkouts.edit(side, SALES, "\tcolumn Amount", "\tmeasure Other = SUM('Sales'[Amount])\n\t\tannotation ripbi_keep = External client\n\n\tcolumn Amount");
        }
        checkouts.edit("head", SALES, "\tmeasure Total = SUM('Sales'[Amount])\n\t\tformatString: \"$\"#,0\n\t\tlineageTag: 99999999-9999-9999-9999-999999999902\n", "");
        for broken in [false, true] {
            let (code, stdout, stderr) = checkouts.scan(ScanArgs {
                broken,
                json: true,
                ..ScanArgs::default()
            });
            assert_eq!(code, i32::from(broken), "{stdout}\n{stderr}");
            let payload = json_payload(&stdout);
            let impact = &payload["compare"]["impact"];
            assert_eq!(impact["deleted"], json!(["'Sales'[Total]"]));
            assert_eq!(impact["visuals"][0]["visual"], "V1");
            assert_eq!(payload["summary"]["broken"], 1);
            assert!(
                impact["coverage_gaps"][0]
                    .as_str()
                    .unwrap()
                    .contains("Broken references")
            );
        }
    }

    #[test]
    fn a_missing_base_report_is_a_coverage_gap() {
        let checkouts = without_reports("compare-impact-gap");
        checkouts.edit(
            "head",
            SALES,
            "SUM('Sales'[Amount])",
            "SUM('Sales'[Amount]) + 1",
        );
        let (code, stdout, _) = checkouts.ci_scan(&["--json", "--markdown-file", "summary.md"]);
        assert_eq!(code, 0, "{stdout}");
        let payload = json_payload(&stdout);
        assert_eq!(
            payload["compare"]["impact"]["coverage_gaps"][0],
            "Base: No canvas reports were available."
        );
        let md = fs::read_to_string(checkouts.head().join("summary.md")).unwrap();
        assert!(md.contains("Coverage gap"), "{md}");
    }

    #[test]
    fn identical_visual_ids_in_two_unnamed_reports_remain_distinct() {
        let checkouts = Checkouts::of("compare-two-reports", &mini_pbip());
        for dir in [checkouts.base(), checkouts.head()] {
            common::report_into(
                &dir,
                "Other.Report",
                Some(&common::by_path("../Mini.SemanticModel")),
            );
        }
        checkouts.edit(
            "head",
            SALES,
            "SUM('Sales'[Amount])",
            "SUM('Sales'[Amount]) + 1",
        );
        let (code, stdout, stderr) = checkouts.ci_scan(&["--json"]);
        assert_eq!(code, 0, "{stdout}\n{stderr}");
        let payload = json_payload(&stdout);
        let sites = payload["compare"]["impact"]["visuals"].as_array().unwrap();
        assert_eq!(sites.len(), 2);
        assert_eq!(sites[0]["report"], "Mini.Report");
        assert_eq!(sites[1]["report"], "Other.Report");
    }
}
