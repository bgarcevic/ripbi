//! Integration tests for model-centric scans: `scan --model X` pairs one
//! semantic model with every PBIR report bound to it, and reinterprets
//! `--report` values that are plain folders as search folders (issue #32).

#[expect(dead_code, reason = "other test binaries use these helpers")]
mod common;

use std::fs;
use std::path::{Path, PathBuf};

use ripbi_cli::cli::ScanArgs;

use common::{
    TempDir, by_connection, by_path, json_payload, mini_pbip, model_into, project_into,
    report_into, run_scan, run_scan_tty,
};

/// Model-centric scan args: `--model` plus the given `--report` values.
fn model_args(model: impl Into<PathBuf>, reports: Vec<PathBuf>) -> ScanArgs {
    ScanArgs {
        model: Some(model.into()),
        reports,
        ..ScanArgs::default()
    }
}

/// Writes a Fabric app folder: `fabric.yaml` plus one source file.
fn fabric_app_into(dir: &Path, relative: &str, yaml: &str, source: &str) -> PathBuf {
    let app = dir.join(relative);
    fs::create_dir_all(app.join("src")).unwrap();
    fs::write(app.join("fabric.yaml"), yaml).unwrap();
    fs::write(app.join("src/query.ts"), source).unwrap();
    app
}

/// The service ID the PROD profile of [`fabric_yaml`] names.
const PROD_ITEM_ID: &str = "3f2a9c41-7d0e-4b6a-9e15-c8d4a2b7f603";

/// A `fabric.yaml` naming one model under `alias` in three profiles, the way
/// the app template writes it: a nil-GUID placeholder for local development,
/// a substitution for test, a real ID for production.
fn fabric_yaml(alias: &str) -> String {
    format!(
        "activeProfile: DEV\n\
         profiles:\n\
         \x20 DEV:\n\
         \x20   semanticModels:\n\
         \x20     {alias}:\n\
         \x20       workspaceId: 00000000-0000-0000-0000-000000000000\n\
         \x20       itemId: 00000000-0000-0000-0000-000000000000\n\
         \x20 TEST:\n\
         \x20   semanticModels:\n\
         \x20     {alias}:\n\
         \x20       itemId: ${{MODEL_ITEM_ID}}\n\
         \x20 PROD:\n\
         \x20   semanticModels:\n\
         \x20     {alias}:\n\
         \x20       workspaceId: 9b1d4e72-0c3f-4a85-b6e9-2f7c1a8d5e40\n\
         \x20       itemId: {PROD_ITEM_ID}\n"
    )
}

/// A query that reads one live measure and one column no mini model has.
const APP_QUERY: &str =
    "export const q = `EVALUATE SUMMARIZECOLUMNS('Sales'[Region], \"t\", [Total])`;\n";

/// Discovered Fabric apps pair with a model only when `fabric.yaml` (or
/// `ripbi.toml`) says they read it — never by being in the search folder.
mod fabric_app_pairing {
    use super::*;

    /// Models X and Y, each with a report bound by path, and one app under
    /// the shared search folder that names its model `alias`.
    fn two_models(name: &str, alias: &str) -> TempDir {
        let temp = TempDir::new(name);
        model_into(&temp.0, "X");
        model_into(&temp.0, "Y");
        report_into(
            &temp.0,
            "reports/X.Report",
            Some(&by_path("../../X.SemanticModel")),
        );
        report_into(
            &temp.0,
            "reports/Y.Report",
            Some(&by_path("../../Y.SemanticModel")),
        );
        fabric_app_into(
            &temp.0,
            "reports/apps/billing",
            &fabric_yaml(alias),
            APP_QUERY,
        );
        temp
    }

    fn broken_strict(model: PathBuf, reports: PathBuf) -> ScanArgs {
        ScanArgs {
            broken: true,
            strict: true,
            ..model_args(model, vec![reports])
        }
    }

    #[test]
    fn strict_app_scans_trace_profile_and_wrapper_without_hiding_opaque_dax() {
        let temp = TempDir::new("app-strict");
        let model = temp.mkdir("Sales.SemanticModel");
        temp.write(
            "Sales.SemanticModel/definition.pbism",
            r#"{"version":"4.0"}"#,
        );
        temp.write(
            "Sales.SemanticModel/definition/model.tmdl",
            "model Sales\nref table Orders\n",
        );
        temp.write(
            "Sales.SemanticModel/definition/tables/Orders.tmdl",
            "table Orders\n\tcolumn Year\n\t\tdataType: int64\n\t\tsourceColumn: Year\n\tmeasure Revenue = 1\n\tmeasure Unused = 0\n",
        );
        let profiles = r#"activeProfile: DEV
profiles:
  DEV:
    semanticModels:
      sales:
        itemId: 20000000-0000-4000-8000-000000000001
  PP:
    semanticModels:
      sales:
        itemId: 20000000-0000-4000-8000-000000000002
  PROD:
    semanticModels:
      sales:
        itemId: 20000000-0000-4000-8000-000000000003
"#;
        let single = profiles.split_once("  PP:").unwrap().0;
        let direct = r#"getFabricClient().semanticModel('sales').query(`EVALUATE ROW("Total", CALCULATE([Revenue], 'Orders'[Year] = 2026))`);"#;
        let wrap = |body: &str| {
            r#"
            type Query = (dax: string) => Promise<unknown>;
            const fabricQuery: Query = (dax) =>
                getFabricClient().semanticModel('sales').query(dax, { bypassCache: true });
            export function App({ query = fabricQuery }: { query?: Query }) {
                return load(query, 2026);
            }
            function load(query: Query, year: number) {
                BODY
            }
        "#
            .replace("BODY", body)
        };
        let wrapped = wrap(
            r#"return query(`EVALUATE ROW("Total", CALCULATE([Revenue], 'Orders'[Year] = ${year}))`);"#,
        );
        let entries = wrap(
            r#"
            const queries = {
              total: 'EVALUATE ROW("Total", [Revenue])',
              years: "EVALUATE VALUES('Orders'[Year])",
            };
            return Promise.all(Object.entries(queries).map(([name, dax]) => query(dax)));
        "#,
        );
        let batch = wrap(
            r#"
            const queries = {
              first: 'EVALUATE ROW("Ready", 1)',
              total: 'EVALUATE ROW("Total", [Revenue])',
              years: "EVALUATE VALUES('Orders'[Year])",
            };
            const entries = Object.entries(queries);
            const details = entries.filter(([name]) => name !== 'first');
            return Promise.all(details.slice(0, 4).map(async ([name, dax]) => {
              await query(dax);
            }));
        "#,
        );
        let map = wrap(
            r#"
            const counts = ['Orders'].map(table => `COUNTROWS('${table}')`).join(' + ');
            return query(`EVALUATE ROW("Count", ${counts}, "Total", [Revenue], "Year", MAX('Orders'[Year]))`);
        "#,
        );
        let nested = wrap(
            r#"
            const base = `COUNTROWS('Orders')`;
            const total = `IF(MAX('Orders'[Year]) > 2026, ${base}, ${base})`;
            const catalogQueries = { orders: `EVALUATE ROW("Count", ${total}, "Value", [Revenue])` };
            return query(catalogQueries.orders);
        "#,
        );
        let args = ScanArgs {
            json: true,
            allow_no_reports: true,
            ..broken_strict(model, temp.0.clone())
        };
        for (case, yaml, source, roots) in [
            ("control", single, direct, 2),
            ("profiles", profiles, direct, 2),
            ("wrapper", single, &wrapped, 2),
            ("combined", profiles, &wrapped, 2),
            ("entries", single, &entries, 2),
            ("batch", single, &batch, 2),
            ("map", single, &map, 3),
            ("nested", single, &nested, 3),
        ] {
            temp.write("app/fabric.yaml", yaml);
            temp.write("app/src/App.tsx", source);
            let (exit, stdout, stderr) = run_scan(&args, &temp.0, "");
            assert_eq!(exit, 0, "{case}: {stdout} {stderr}");
            let scan = json_payload(&stdout);
            assert_eq!(scan["reports"].as_array().unwrap().len(), 1);
            assert_eq!(scan["skips"]["count"], 0);
            assert_eq!(scan["summary"]["roots"], roots, "{case}");
            assert_eq!(scan["summary"]["reachable"], 3);
            assert_eq!(scan["summary"]["broken_total"], 0);
            let inventory = ScanArgs {
                broken: false,
                ..args.clone()
            };
            let (_, stdout, _) = run_scan(&inventory, &temp.0, "");
            let inventory = json_payload(&stdout);
            assert_eq!(inventory["unused"].as_array().unwrap().len(), 1);
            assert_eq!(inventory["unused"][0]["id"], "'Orders'[Unused]");
        }

        temp.write(
            "app/src/App.tsx",
            &wrapped.replace("[Year]", "[MissingYear]"),
        );
        let (exit, stdout, stderr) = run_scan(&args, &temp.0, "");
        assert_eq!(exit, 1, "{stdout} {stderr}");
        assert_eq!(json_payload(&stdout)["summary"]["broken_total"], 1);

        temp.write("app/fabric.yaml", single);
        temp.write(
            "app/src/App.tsx",
            "getFabricClient().semanticModel('sales').query(externalInput());",
        );
        let (exit, stdout, _) = run_scan(&args, &temp.0, "");
        assert_eq!(exit, 2);
        let scan = json_payload(&stdout);
        assert_eq!(scan["skips"]["count"], 1);
        assert_eq!(scan["skips"]["notices"][0]["kind"], "not_analyzed");
    }

    #[test]
    fn an_app_bound_to_another_model_is_ignored_not_checked() {
        let temp = two_models("app-pair-other", "x");
        let args = broken_strict(temp.0.join("Y.SemanticModel"), temp.0.join("reports"));
        let (code, stdout, stderr) = run_scan(&args, &temp.0, "");

        assert_eq!(code, 0, "no invented breakage:\n{stdout}\n{stderr}");
        assert!(!stdout.contains("Region"), "findings:\n{stdout}");
        assert!(stderr.contains("1 report"), "header:\n{stderr}");
        assert!(
            stderr.contains(
                "ignored 1 Fabric app(s) whose manifests name other models: billing ('x')"
            ),
            "the exclusion is announced:\n{stderr}"
        );
    }

    #[test]
    fn a_correctly_paired_app_still_fails_on_a_missing_field() {
        let temp = two_models("app-pair-broken", "x");
        let args = broken_strict(temp.0.join("X.SemanticModel"), temp.0.join("reports"));
        let (code, stdout, stderr) = run_scan(&args, &temp.0, "");

        assert_eq!(code, 1, "breakage gates:\n{stdout}\n{stderr}");
        assert!(
            stdout.contains("'Sales'[Region]\n    ← field not found in the model"),
            "findings:\n{stdout}"
        );
        assert!(
            stderr.contains("billing (manifest model name 'x')"),
            "pairing:\n{stderr}"
        );
    }

    #[test]
    fn rayfin_connector_pairs_the_app_alongside_its_packaged_report() {
        let temp = TempDir::new("rayfin-pair");
        model_into(&temp.0, "X");
        let project = temp.0.join("apps/project");
        fs::create_dir_all(project.join("rayfin")).unwrap();
        fs::write(
            project.join("rayfin/rayfin.yml"),
            "connectors:\n  x:\n    connector: fabric-semanticmodel\n",
        )
        .unwrap();
        fs::write(
            project.join("main.ts"),
            format!("{APP_QUERY}client.connectors.x.executeQuery({{ query: q }});"),
        )
        .unwrap();
        report_into(
            &temp.0,
            "apps/project/fabric/X.Report",
            Some(&by_path("../../../../X.SemanticModel")),
        );
        let args = broken_strict(temp.0.join("X.SemanticModel"), temp.0.join("apps"));
        let (code, stdout, stderr) = run_scan(&args, &temp.0, "");
        assert_eq!(code, 1, "{stdout}\n{stderr}");
        assert!(stderr.contains("2 reports"), "{stderr}");
        assert!(stderr.contains("manifest model name 'x'"), "{stderr}");
        assert!(stdout.contains("'Sales'[Region]"), "{stdout}");
    }

    #[test]
    fn model_scan_discovers_the_packaged_models_python_snapshot_builder() {
        let temp = TempDir::new("snapshot-discovery");
        let project = temp.0.join("dashboard");
        let nested = project.join("warehouse/models");
        fs::create_dir_all(&nested).unwrap();
        let model = model_into(&nested, "Mini");
        fs::write(
            project.join("pyproject.toml"),
            "[project]\nname='dashboard'\n",
        )
        .unwrap();
        fs::write(
            project.join("config.json"),
            format!(r#"{{"datasetId":"{PROD_ITEM_ID}","datasetName":"Mini"}}"#),
        )
        .unwrap();
        fs::write(
            project.join("publish.py"),
            r#"
import json, httpx
from pathlib import Path
cfg = json.loads(Path("config.json").read_text())
uri = f"https://api.powerbi.com/v1.0/myorg/datasets/{cfg['datasetId']}/executeQueries"
rows = httpx.post(uri, json={"queries":[{"query":"EVALUATE ROW(\"x\", [Total])"}]}).json()
Path("built.json").write_text(json.dumps(rows))
"#,
        )
        .unwrap();
        let args = ScanArgs {
            json: true,
            ..model_args(model, vec![])
        };
        let (exit, stdout, stderr) = run_scan(&args, &temp.0, "");
        assert_ne!(exit, 2, "{stderr}");
        let scan = json_payload(&stdout);
        assert_eq!(scan["reports"].as_array().unwrap().len(), 1);
        assert!(scan["summary"]["roots"].as_u64().unwrap() > 0, "{scan}");
        assert_eq!(scan["summary"]["queried"], 0);
        assert!(
            !scan["unused"]
                .as_array()
                .unwrap()
                .iter()
                .any(|f| f["id"] == "'Sales'[Total]")
        );
    }

    #[test]
    fn a_model_name_matches_ignoring_case_and_punctuation() {
        let temp = TempDir::new("app-pair-fold");
        model_into(&temp.0, "Sales Model");
        report_into(
            &temp.0,
            "reports/A.Report",
            Some(&by_path("../../Sales Model.SemanticModel")),
        );
        fabric_app_into(
            &temp.0,
            "reports/app",
            &fabric_yaml("sales_model"),
            APP_QUERY,
        );
        let args = broken_strict(
            temp.0.join("Sales Model.SemanticModel"),
            temp.0.join("reports"),
        );
        let (code, stdout, _) = run_scan(&args, &temp.0, "");

        assert_eq!(code, 1, "{stdout}");
        assert!(stdout.contains("'Sales'[Region]"), "findings:\n{stdout}");
    }

    #[test]
    fn an_app_naming_no_models_is_a_notice_not_findings() {
        let temp = two_models("app-pair-unresolved", "x");
        fs::write(
            temp.0.join("reports/apps/billing/fabric.yaml"),
            "activeProfile: DEV\nprofiles: {}\n",
        )
        .unwrap();
        let json = ScanArgs {
            broken: true,
            json: true,
            ..model_args(temp.0.join("X.SemanticModel"), vec![temp.0.join("reports")])
        };
        let (code, stdout, _) = run_scan(&json, &temp.0, "");

        assert_eq!(code, 0, "nothing invented:\n{stdout}");
        assert!(!stdout.contains("Region"), "findings:\n{stdout}");
        let payload = json_payload(&stdout);
        let skips = payload["skips"]["notices"].as_array().expect("notices");
        assert!(
            skips
                .iter()
                .any(|skip| skip["kind"] == "unresolved_app_binding"
                    && skip["detail"]
                        .as_str()
                        .is_some_and(|detail| detail.contains("ripbi.toml [apps]"))),
            "the uncertainty is a notice: {payload}"
        );

        let strict = broken_strict(temp.0.join("X.SemanticModel"), temp.0.join("reports"));
        let (code, _, stderr) = run_scan(&strict, &temp.0, "");
        assert_eq!(code, 2, "--strict fails on the notice:\n{stderr}");
    }

    #[test]
    fn ripbi_toml_pairs_an_app_whose_names_match_nothing() {
        let temp = two_models("app-pair-mapped", "billing");
        fs::write(
            temp.0.join("ripbi.toml"),
            "[apps]\n\"reports/apps/billing\" = \"Y.SemanticModel\"\n",
        )
        .unwrap();

        let args = broken_strict(temp.0.join("Y.SemanticModel"), temp.0.join("reports"));
        let (code, stdout, stderr) = run_scan(&args, &temp.0, "");
        assert_eq!(code, 1, "mapped and checked:\n{stdout}\n{stderr}");
        assert!(stdout.contains("'Sales'[Region]"), "findings:\n{stdout}");
        assert!(
            stderr.contains("billing (ripbi.toml [apps])"),
            "pairing:\n{stderr}"
        );

        let args = broken_strict(temp.0.join("X.SemanticModel"), temp.0.join("reports"));
        let (code, stdout, stderr) = run_scan(&args, &temp.0, "");
        assert_eq!(code, 0, "mapped elsewhere:\n{stdout}\n{stderr}");
        assert!(stderr.contains("ignored 1 Fabric app(s)"), "{stderr}");
    }

    #[test]
    fn a_fetched_models_service_id_pairs_the_app() {
        let temp = two_models("app-pair-id", "billing");
        fs::create_dir_all(temp.0.join(".ripbi")).unwrap();
        fs::write(
            temp.0.join(".ripbi/source.json"),
            format!(
                "{{\"schema_version\": 1, \"model\": {{\"id\": \"{}\", \"name\": \"X\", \
                 \"path\": \"X.SemanticModel\"}}, \"complete\": true}}",
                PROD_ITEM_ID.to_uppercase()
            ),
        )
        .unwrap();

        let args = broken_strict(temp.0.join("X.SemanticModel"), temp.0.join("reports"));
        let (code, stdout, stderr) = run_scan(&args, &temp.0, "");
        assert_eq!(code, 1, "{stdout}\n{stderr}");
        assert!(
            stderr.contains("billing (manifest itemId)"),
            "pairing:\n{stderr}"
        );

        let args = broken_strict(temp.0.join("Y.SemanticModel"), temp.0.join("reports"));
        let (code, stdout, _) = run_scan(&args, &temp.0, "");
        assert_eq!(code, 0, "the ID names X only:\n{stdout}");
    }

    #[test]
    fn an_explicit_app_path_pairs_with_the_named_model() {
        let temp = two_models("app-pair-explicit", "x");
        let args = ScanArgs {
            broken: true,
            ..model_args(
                temp.0.join("Y.SemanticModel"),
                vec![temp.0.join("reports/apps/billing")],
            )
        };
        let (code, stdout, _) = run_scan(&args, &temp.0, "");

        assert_eq!(code, 1, "the user's pairing stands:\n{stdout}");
        assert!(stdout.contains("'Sales'[Region]"), "findings:\n{stdout}");
    }
}

mod happy_path {
    use super::*;

    #[test]
    fn a_search_folder_discovers_every_bound_report() {
        let temp = TempDir::new("model-happy");
        model_into(&temp.0, "X");
        report_into(
            &temp.0,
            "reports/A.Report",
            Some(&by_path("../../X.SemanticModel")),
        );
        report_into(
            &temp.0,
            "reports/sub/B.Report",
            Some(&by_path("../../../X.SemanticModel")),
        );

        let args = ScanArgs {
            verbose: true,
            ..model_args(temp.0.join("X.SemanticModel"), vec![temp.0.join("reports")])
        };
        let (code, stdout, stderr) = run_scan(&args, &temp.0, "");

        assert_eq!(code, 1, "the mini model keeps its dead chain");
        assert!(
            stderr.contains("2 reports: A.Report, B.Report"),
            "--verbose names every bound report:\n{stderr}"
        );
        assert!(
            !stderr.contains("Ignored"),
            "nothing is bound elsewhere:\n{stderr}"
        );
        assert!(stdout.contains("2 unused"), "findings:\n{stdout}");
    }

    #[test]
    fn a_fabric_app_folder_is_a_report_root() {
        let fixture =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../ripbi-core/tests/fixtures/fabric-app");
        let args = model_args(
            fixture.join("Ledger.SemanticModel"),
            vec![fixture.join("app")],
        );
        let (code, stdout, stderr) = run_scan(&args, &fixture, "");

        assert_eq!(code, 1, "stderr:\n{stderr}");
        assert!(stdout.contains("3 unused objects"), "findings:\n{stdout}");
        assert!(stdout.contains("'Ledger'[Quarter]"), "findings:\n{stdout}");
        assert!(!stdout.contains("'Ledger'[Year]"), "findings:\n{stdout}");
        assert!(!stdout.contains("[Revenue]"), "findings:\n{stdout}");
    }

    #[test]
    fn broken_reports_a_fabric_app_query_by_file_and_line() {
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../ripbi-core/tests/fixtures/fabric-app-broken");
        let args = ScanArgs {
            broken: true,
            ..model_args(
                fixture.join("Books.SemanticModel"),
                vec![fixture.join("app")],
            )
        };
        let (code, stdout, stderr) = run_scan(&args, &fixture, "");

        assert_eq!(code, 1, "breakage gates:\n{stdout}\n{stderr}");
        assert!(
            stdout.contains(
                "'Ledger'[Region]\n    ← field not found in the model — code at src/queries.ts:9 in report 'app'"
            ),
            "findings:\n{stdout}"
        );
        assert!(!stdout.contains("[Total]"), "a query-time name:\n{stdout}");
        assert!(!stdout.contains("data-account"), "a selector:\n{stdout}");
    }

    #[test]
    fn a_search_folder_includes_the_fabric_apps_beside_its_reports() {
        let temp = TempDir::new("model-fabric-app-search");
        model_into(&temp.0, "X");
        report_into(
            &temp.0,
            "reports/A.Report",
            Some(&by_path("../../X.SemanticModel")),
        );
        fabric_app_into(
            &temp.0,
            "reports/ledger-app",
            &fabric_yaml("x"),
            "export const q = `EVALUATE ROW(\"t\", [Legacy Total])`;\n",
        );

        let args = model_args(temp.0.join("X.SemanticModel"), vec![temp.0.join("reports")]);
        let (code, stdout, stderr) = run_scan(&args, &temp.0, "");

        assert_eq!(code, 0, "the app keeps the dead chain alive:\n{stdout}");
        assert!(stderr.contains("2 reports"), "header:\n{stderr}");
        assert!(
            stderr.contains(
                "included 1 Fabric app(s) from the search folder: \
                 ledger-app (manifest model name 'x')"
            ),
            "the paired app is announced:\n{stderr}"
        );
    }

    #[test]
    fn json_lists_every_connected_report() {
        let temp = TempDir::new("model-happy-json");
        model_into(&temp.0, "X");
        report_into(
            &temp.0,
            "reports/A.Report",
            Some(&by_path("../../X.SemanticModel")),
        );
        report_into(
            &temp.0,
            "reports/sub/B.Report",
            Some(&by_path("../../../X.SemanticModel")),
        );

        let args = ScanArgs {
            json: true,
            ..model_args(temp.0.join("X.SemanticModel"), vec![temp.0.join("reports")])
        };
        let (code, stdout, _) = run_scan(&args, &temp.0, "");

        assert_eq!(code, 1);
        let payload = json_payload(&stdout);
        let reports = payload["reports"].as_array().expect("reports array");
        assert_eq!(reports.len(), 2, "connected reports: {reports:?}");
        assert!(
            reports
                .iter()
                .any(|path| path.as_str().unwrap_or_default().ends_with("A.Report"))
        );
        assert!(
            reports
                .iter()
                .any(|path| path.as_str().unwrap_or_default().ends_with("B.Report"))
        );
    }
}

mod exclusions_and_unresolved {
    use super::*;

    #[test]
    fn a_report_bound_elsewhere_is_ignored_and_a_dangling_reference_is_a_notice() {
        let temp = TempDir::new("model-mixed");
        model_into(&temp.0, "X");
        model_into(&temp.0, "Y");
        report_into(
            &temp.0,
            "reports/A.Report",
            Some(&by_path("../../X.SemanticModel")),
        );
        report_into(
            &temp.0,
            "reports/HR.Report",
            Some(&by_path("../../Y.SemanticModel")),
        );
        report_into(
            &temp.0,
            "reports/Dangling.Report",
            Some(&by_path("../../Gone.SemanticModel")),
        );

        let args = model_args(temp.0.join("X.SemanticModel"), vec![temp.0.join("reports")]);
        let (code, _, stderr) = run_scan(&args, &temp.0, "");

        assert_eq!(code, 1, "the connected report keeps the scan running");
        assert!(
            stderr.contains("ignored 1 report(s) bound to other models: HR.Report"),
            "exclusions are listed:\n{stderr}"
        );
        assert!(
            stderr.contains("[unresolved_dataset_reference]"),
            "the dangling reference is a skip notice:\n{stderr}"
        );
        assert!(
            stderr.contains("Dangling.Report"),
            "the notice names the report:\n{stderr}"
        );
    }

    /// A long ignored list reads as one capped line in the default output —
    /// three names, then the tail as a count and the pointer at `--verbose` —
    /// and as the full list under the flag.
    #[test]
    fn a_long_ignored_list_is_capped_and_verbose_lists_it() {
        let temp = TempDir::new("model-ignored-cap");
        model_into(&temp.0, "X");
        report_into(
            &temp.0,
            "reports/A.Report",
            Some(&by_path("../../X.SemanticModel")),
        );
        model_into(&temp.0, "Y");
        for name in ["HR", "Finans", "Salg", "Drift", "Support"] {
            report_into(
                &temp.0,
                &format!("reports/{name}.Report"),
                Some(&by_path("../../Y.SemanticModel")),
            );
        }

        let args = model_args(temp.0.join("X.SemanticModel"), vec![temp.0.join("reports")]);
        let (_, _, stderr) = run_scan(&args, &temp.0, "");

        assert!(
            stderr.contains(
                "ignored 5 report(s) bound to other models: \
                 Drift.Report, Finans.Report, HR.Report, … and 2 more \
                 — rerun with --verbose to list them"
            ),
            "the ignored list is capped with the pointer:\n{stderr}"
        );

        let args = ScanArgs {
            verbose: true,
            ..model_args(temp.0.join("X.SemanticModel"), vec![temp.0.join("reports")])
        };
        let (_, _, stderr) = run_scan(&args, &temp.0, "");
        assert!(
            stderr.contains("ignored 5 report(s) bound to other models: ")
                && stderr.contains("Support.Report"),
            "--verbose lists every ignored report:\n{stderr}"
        );
    }

    #[test]
    fn unresolved_references_ride_the_json_skips_channel() {
        let temp = TempDir::new("model-mixed-json");
        model_into(&temp.0, "X");
        report_into(
            &temp.0,
            "reports/A.Report",
            Some(&by_path("../../X.SemanticModel")),
        );
        report_into(
            &temp.0,
            "reports/HR.Report",
            Some(&by_path("../../Gone.SemanticModel")),
        );

        let args = ScanArgs {
            json: true,
            ..model_args(temp.0.join("X.SemanticModel"), vec![temp.0.join("reports")])
        };
        let (code, stdout, _) = run_scan(&args, &temp.0, "");

        assert_eq!(code, 1);
        let payload = json_payload(&stdout);
        assert_eq!(payload["skips"]["count"], 1);
        let notices = payload["skips"]["notices"].as_array().expect("notices");
        assert_eq!(notices[0]["kind"], "unresolved_dataset_reference");
        assert!(
            notices[0]["detail"]
                .as_str()
                .expect("detail")
                .contains("Gone.SemanticModel"),
            "the detail names the dangling path: {notices:?}"
        );
    }

    #[test]
    fn an_anchorless_report_folder_in_a_search_walk_is_a_notice() {
        let temp = TempDir::new("model-walk-malformed");
        model_into(&temp.0, "X");
        report_into(
            &temp.0,
            "reports/A.Report",
            Some(&by_path("../../X.SemanticModel")),
        );
        temp.mkdir("reports/Broken.Report");

        let args = model_args(temp.0.join("X.SemanticModel"), vec![temp.0.join("reports")]);
        let (code, _, stderr) = run_scan(&args, &temp.0, "");

        assert_eq!(code, 1, "the valid report keeps the scan running");
        assert!(
            stderr.contains("[malformed_report_item]"),
            "the anchor-less folder is a skip notice:\n{stderr}"
        );
        assert!(
            stderr.contains("Broken.Report"),
            "the notice names the folder:\n{stderr}"
        );

        let args = ScanArgs {
            json: true,
            ..model_args(temp.0.join("X.SemanticModel"), vec![temp.0.join("reports")])
        };
        let (code, stdout, _) = run_scan(&args, &temp.0, "");

        assert_eq!(code, 1);
        let payload = json_payload(&stdout);
        assert_eq!(payload["skips"]["count"], 1);
        let notices = payload["skips"]["notices"].as_array().expect("notices");
        assert_eq!(notices[0]["kind"], "malformed_report_item");
        assert!(
            notices[0]["path"]
                .as_str()
                .expect("path")
                .ends_with("Broken.Report"),
            "the notice carries the folder path: {notices:?}"
        );
    }
}

mod refusals {
    use super::*;

    #[test]
    fn an_empty_search_folder_refuses_with_the_report_hint() {
        let temp = TempDir::new("model-empty");
        model_into(&temp.0, "X");
        temp.mkdir("reports");

        let args = model_args(temp.0.join("X.SemanticModel"), vec![temp.0.join("reports")]);
        let (code, stdout, stderr) = run_scan(&args, &temp.0, "");

        assert_eq!(code, 2);
        assert!(stdout.is_empty());
        assert!(
            stderr.contains("has no reports (no report items found under"),
            "message:\n{stderr}"
        );
        assert!(stderr.contains("--report"), "hint:\n{stderr}");
    }

    #[test]
    fn a_folder_with_only_unbound_items_counts_each_category() {
        let temp = TempDir::new("model-no-bounds");
        model_into(&temp.0, "X");
        model_into(&temp.0, "Y");
        report_into(
            &temp.0,
            "reports/HR.Report",
            Some(&by_path("../../Y.SemanticModel")),
        );
        report_into(
            &temp.0,
            "reports/Dangling.Report",
            Some(&by_path("../../Gone.SemanticModel")),
        );

        let args = model_args(temp.0.join("X.SemanticModel"), vec![temp.0.join("reports")]);
        let (code, _, stderr) = run_scan(&args, &temp.0, "");

        assert_eq!(code, 2);
        assert!(
            stderr.contains(
                "has no reports (1 bound to other models, 1 unresolved dataset references under"
            ),
            "per-category counts:\n{stderr}"
        );
    }
}

mod allow_no_reports {
    use super::*;

    /// The flag turns the model-mode refusal into a skip: exit 0, a notice
    /// with the walk's per-category counts, no scan output. A pipeline can
    /// point the scan at every model and let each run decide whether it has
    /// anything to scan against — a model that gains a report is scanned,
    /// with no exclusion list to keep honest.
    #[test]
    fn an_unbound_model_is_skipped_with_a_notice_instead_of_refused() {
        let temp = TempDir::new("model-allow-empty");
        model_into(&temp.0, "X");
        temp.mkdir("reports");

        let args = ScanArgs {
            allow_no_reports: true,
            ..model_args(temp.0.join("X.SemanticModel"), vec![temp.0.join("reports")])
        };
        let (code, stdout, stderr) = run_scan(&args, &temp.0, "");

        assert_eq!(code, 0);
        assert!(stdout.is_empty(), "nothing was scanned:\n{stdout}");
        assert!(
            stderr.contains("Skipped") && stderr.contains("no connected reports"),
            "the skip names the model:\n{stderr}"
        );
        assert!(
            stderr.contains("(no report items found under"),
            "the skip carries the walk's detail:\n{stderr}"
        );
    }

    #[test]
    fn the_skip_notice_counts_the_categories_like_the_refusal() {
        let temp = TempDir::new("model-allow-mixed");
        model_into(&temp.0, "X");
        model_into(&temp.0, "Y");
        report_into(
            &temp.0,
            "reports/HR.Report",
            Some(&by_path("../../Y.SemanticModel")),
        );
        report_into(
            &temp.0,
            "reports/Dangling.Report",
            Some(&by_path("../../Gone.SemanticModel")),
        );

        let args = ScanArgs {
            allow_no_reports: true,
            ..model_args(temp.0.join("X.SemanticModel"), vec![temp.0.join("reports")])
        };
        let (code, _, stderr) = run_scan(&args, &temp.0, "");

        assert_eq!(code, 0);
        assert!(
            stderr.contains(
                "no connected reports (1 bound to other models, \
                 1 unresolved dataset references under"
            ),
            "the same per-category counts as the refusal:\n{stderr}"
        );
    }

    #[test]
    fn a_model_that_gains_a_report_is_scanned_normally() {
        let temp = TempDir::new("model-allow-gained");
        model_into(&temp.0, "X");
        report_into(&temp.0, "X.Report", Some(&by_path("../X.SemanticModel")));

        let args = ScanArgs {
            allow_no_reports: true,
            ..model_args(temp.0.join("X.SemanticModel"), Vec::new())
        };
        let (code, stdout, stderr) = run_scan(&args, &temp.0, "");

        assert_eq!(code, 1, "the mini model keeps its dead chain");
        assert!(
            stderr.contains("1 report"),
            "the report is found and scanned:\n{stderr}"
        );
        assert!(
            !stderr.contains("Skipped"),
            "nothing is skipped once a report binds:\n{stderr}"
        );
        assert!(stdout.contains("2 unused"), "findings:\n{stdout}");
    }

    /// A model-naming PATH without reports never had a walk, so the skip
    /// carries no per-category detail — the fact and the model are enough.
    #[test]
    fn a_model_path_without_reports_is_skipped_without_a_walk_detail() {
        let temp = TempDir::new("model-allow-path");
        let model = model_into(&temp.0, "X");

        let args = ScanArgs {
            allow_no_reports: true,
            path: Some(model),
            ..ScanArgs::default()
        };
        let (code, stdout, stderr) = run_scan(&args, &temp.0, "");

        assert_eq!(code, 0);
        assert!(stdout.is_empty());
        assert!(
            stderr.contains("no connected reports"),
            "the skip notice:\n{stderr}"
        );
        assert!(
            !stderr.contains("bound to other models"),
            "no walk ran, so no per-category counts:\n{stderr}"
        );
    }

    /// A skip is an announcement, not a parse skip notice: `--strict` leaves
    /// it at 0, so a strict pipeline can still sweep report-less models.
    #[test]
    fn strict_does_not_fail_a_skipped_model() {
        let temp = TempDir::new("model-allow-strict");
        model_into(&temp.0, "X");
        temp.mkdir("reports");

        let args = ScanArgs {
            allow_no_reports: true,
            strict: true,
            ..model_args(temp.0.join("X.SemanticModel"), vec![temp.0.join("reports")])
        };
        let (code, _, _) = run_scan(&args, &temp.0, "");

        assert_eq!(code, 0);
    }

    /// The JSON schema is untouched: a skipped model prints nothing on
    /// stdout — the notice rides on stderr, the exit code carries the rest.
    #[test]
    fn json_mode_skips_without_stdout_output() {
        let temp = TempDir::new("model-allow-json");
        model_into(&temp.0, "X");
        temp.mkdir("reports");

        let args = ScanArgs {
            allow_no_reports: true,
            json: true,
            ..model_args(temp.0.join("X.SemanticModel"), vec![temp.0.join("reports")])
        };
        let (code, stdout, stderr) = run_scan(&args, &temp.0, "");

        assert_eq!(code, 0);
        assert!(stdout.is_empty(), "no partial JSON payload:\n{stdout}");
        assert!(
            stderr.contains("Skipped"),
            "the notice stays on stderr:\n{stderr}"
        );
    }

    /// `-q` keeps the exit code as the only output, as everywhere else.
    #[test]
    fn quiet_skips_silently() {
        let temp = TempDir::new("model-allow-quiet");
        model_into(&temp.0, "X");
        temp.mkdir("reports");

        let args = ScanArgs {
            allow_no_reports: true,
            quiet: true,
            ..model_args(temp.0.join("X.SemanticModel"), vec![temp.0.join("reports")])
        };
        let (code, stdout, stderr) = run_scan(&args, &temp.0, "");

        assert_eq!(code, 0);
        assert!(stdout.is_empty() && stderr.is_empty());
    }
}

mod default_search_folder {
    use super::*;

    #[test]
    fn no_report_flag_defaults_to_the_models_parent_folder() {
        let temp = TempDir::new("model-default");
        model_into(&temp.0, "X");
        report_into(&temp.0, "X.Report", Some(&by_path("../X.SemanticModel")));

        let args = ScanArgs {
            verbose: true,
            ..model_args(temp.0.join("X.SemanticModel"), Vec::new())
        };
        let (code, _, stderr) = run_scan(&args, &temp.0, "");

        assert_eq!(code, 1);
        assert!(
            stderr.contains("1 report: X.Report"),
            "--verbose names the sibling report:\n{stderr}"
        );
    }
}

mod explicit_reports {
    use super::*;

    #[test]
    fn an_explicit_unbound_report_wins_without_a_notice() {
        let temp = TempDir::new("model-explicit-unbound");
        model_into(&temp.0, "X");
        report_into(
            &temp.0,
            "Loose.Report",
            Some(&by_path("../../Gone.SemanticModel")),
        );

        let args = model_args(
            temp.0.join("X.SemanticModel"),
            vec![temp.0.join("Loose.Report")],
        );
        let (code, stdout, stderr) = run_scan(&args, &temp.0, "");

        assert_eq!(code, 1, "explicit reports are scanned at face value");
        assert!(
            !stderr.contains("unresolved_dataset_reference"),
            "explicit is explicit, no notice:\n{stderr}"
        );
        assert!(stdout.contains("2 unused"), "findings:\n{stdout}");
    }

    #[test]
    fn an_explicit_report_is_not_duplicated_by_its_search_folder() {
        let temp = TempDir::new("model-explicit-dedupe");
        model_into(&temp.0, "X");
        report_into(
            &temp.0,
            "reports/A.Report",
            Some(&by_path("../../X.SemanticModel")),
        );
        report_into(
            &temp.0,
            "reports/sub/B.Report",
            Some(&by_path("../../../X.SemanticModel")),
        );

        let args = ScanArgs {
            json: true,
            ..model_args(
                temp.0.join("X.SemanticModel"),
                vec![temp.0.join("reports/A.Report"), temp.0.join("reports")],
            )
        };
        let (code, stdout, stderr) = run_scan(&args, &temp.0, "");

        assert_eq!(code, 1);
        assert!(
            stderr.contains("2 reports"),
            "A.Report is not counted twice:\n{stderr}"
        );
        let payload = json_payload(&stdout);
        let reports = payload["reports"].as_array().expect("reports array");
        assert_eq!(reports.len(), 2, "reports: {reports:?}");
        assert_eq!(payload["skips"]["count"], 0, "no walk notice for explicit");
    }

    #[test]
    fn nested_search_folders_do_not_duplicate_reports() {
        let temp = TempDir::new("model-overlap");
        model_into(&temp.0, "X");
        report_into(
            &temp.0,
            "reports/A.Report",
            Some(&by_path("../../X.SemanticModel")),
        );
        report_into(
            &temp.0,
            "reports/sub/B.Report",
            Some(&by_path("../../../X.SemanticModel")),
        );

        let args = ScanArgs {
            json: true,
            ..model_args(
                temp.0.join("X.SemanticModel"),
                vec![temp.0.join("reports"), temp.0.join("reports/sub")],
            )
        };
        let (code, stdout, _) = run_scan(&args, &temp.0, "");

        assert_eq!(code, 1);
        let payload = json_payload(&stdout);
        assert_eq!(payload["reports"].as_array().expect("reports").len(), 2);
    }
}

mod discovery_is_disabled {
    use super::*;

    #[test]
    fn model_mode_never_touches_cwd_discovery_or_the_picker() {
        let temp = TempDir::new("model-cwd");
        model_into(&temp.0, "X");
        project_into(&temp.0, "Alpha");
        project_into(&temp.0, "Beta");
        report_into(
            &temp.0,
            "reports/A.Report",
            Some(&by_path("../../X.SemanticModel")),
        );

        let args = model_args(temp.0.join("X.SemanticModel"), vec![temp.0.join("reports")]);
        let (code, _, stderr) = run_scan_tty(&args, &temp.0, "1\n", true);

        assert_eq!(code, 1);
        assert!(!stderr.contains("Discovered"), "no discovery:\n{stderr}");
        assert!(!stderr.contains("Selected"), "no selection:\n{stderr}");
        assert!(!stderr.contains("Select a project"), "no picker:\n{stderr}");
    }

    #[test]
    fn the_config_target_is_ignored_but_its_reports_are_search_folders() {
        let temp = TempDir::new("model-config");
        model_into(&temp.0, "X");
        model_into(&temp.0, "Other");
        report_into(
            &temp.0,
            "reports/A.Report",
            Some(&by_path("../../X.SemanticModel")),
        );
        temp.write(
            "ripbi.toml",
            "target = \"Other.SemanticModel\"\nreports = [\"reports\"]\n",
        );

        let args = ScanArgs {
            verbose: true,
            ..model_args(temp.0.join("X.SemanticModel"), Vec::new())
        };
        let (code, stdout, stderr) = run_scan(&args, &temp.0, "");

        assert_eq!(code, 1, "the explicit model wins over the config target");
        assert!(
            stderr.contains("X.SemanticModel · "),
            "the explicit model is scanned:\n{stderr}"
        );
        assert!(
            stderr.contains("1 report: A.Report"),
            "the config reports value was walked as a search folder:\n{stderr}"
        );
        assert!(stdout.contains("2 unused"), "findings:\n{stdout}");
    }
}

mod name_based_binding {
    use super::*;

    #[test]
    fn by_connection_connects_by_dataset_name_with_a_note() {
        let temp = TempDir::new("model-by-connection");
        model_into(&temp.0, "X");
        temp.write(
            "X.SemanticModel/.platform",
            "{\"metadata\": {\"displayName\": \"Sales Model\"}}",
        );
        report_into(
            &temp.0,
            "reports/Thin.Report",
            Some(&by_connection(
                "Data Source=powerbi://api;Initial Catalog=\\\"Sales Model\\\"",
            )),
        );
        report_into(&temp.0, "reports/X.Report", None); // stem tier

        let args = model_args(temp.0.join("X.SemanticModel"), vec![temp.0.join("reports")]);
        let (code, _, stderr) = run_scan(&args, &temp.0, "");

        assert_eq!(code, 1);
        assert!(
            stderr.contains("2 reports"),
            "both tiers connect:\n{stderr}"
        );
        assert!(
            stderr.contains("  ! ")
                && stderr.contains(
                    "1 report(s) matched by dataset name only (byConnection 'initial catalog' = 'Sales Model'): Thin.Report"
                ),
            "name-only matches are flagged, capped to one line:\n{stderr}"
        );
    }

    /// A model whose display name `Sales Model` and `count` thin reports
    /// connected only through it, plus the stem-tier `X.Report`.
    fn thin_reports(dir: &Path, count: usize) -> Vec<PathBuf> {
        model_into(dir, "X");
        fs::write(
            dir.join("X.SemanticModel/.platform"),
            "{\"metadata\": {\"displayName\": \"Sales Model\"}}",
        )
        .expect("write .platform");
        let connection =
            by_connection("Data Source=powerbi://api;Initial Catalog=\\\"Sales Model\\\"");
        let mut reports = vec![report_into(dir, "reports/X.Report", None)];
        for index in 1..=count {
            reports.push(report_into(
                dir,
                &format!("reports/Thin{index}.Report"),
                Some(&connection),
            ));
        }
        reports
    }

    /// The #65 collapse is every mode's shape now: the human default reads
    /// one line per catalog, not one line per report.
    #[test]
    fn the_default_mode_collapses_to_one_line_per_catalog() {
        let temp = TempDir::new("model-notes-human");
        thin_reports(&temp.0, 2);

        let args = model_args(temp.0.join("X.SemanticModel"), vec![temp.0.join("reports")]);
        let (_, _, stderr) = run_scan(&args, &temp.0, "");

        assert_eq!(
            stderr
                .lines()
                .filter(|line| line.starts_with("  ! ")
                    && line.contains("matched by dataset name only"))
                .count(),
            1,
            "the human mode reads the collapsed line:\n{stderr}"
        );
    }

    /// `--verbose` restores the per-report audit trail: one note per report,
    /// with its full path.
    #[test]
    fn verbose_keeps_one_note_per_report() {
        let temp = TempDir::new("model-notes-verbose");
        thin_reports(&temp.0, 2);

        let args = ScanArgs {
            verbose: true,
            ..model_args(temp.0.join("X.SemanticModel"), vec![temp.0.join("reports")])
        };
        let (_, _, stderr) = run_scan(&args, &temp.0, "");

        assert_eq!(
            stderr
                .lines()
                .filter(|line| line.starts_with("  ! ")
                    && line.contains("matched by dataset name only"))
                .count(),
            2,
            "--verbose lists every report:\n{stderr}"
        );
    }

    #[test]
    fn count_oriented_modes_collapse_the_notes_to_one_line_per_catalog() {
        let temp = TempDir::new("model-notes-collapsed");
        thin_reports(&temp.0, 2);

        for mode in ["summary", "plain", "json"] {
            let mut args = ScanArgs {
                summary: mode == "summary",
                plain: mode == "plain",
                json: mode == "json",
                ..ScanArgs::default()
            };
            args.model = Some(temp.0.join("X.SemanticModel"));
            args.reports = vec![temp.0.join("reports")];
            let (code, _, stderr) = run_scan(&args, &temp.0, "");

            assert_eq!(code, 1, "{mode}: exit code");
            let notes: Vec<&str> = stderr
                .lines()
                .filter(|line| line.contains("matched by dataset name only"))
                .collect();
            assert_eq!(notes.len(), 1, "{mode}: one line per catalog:\n{stderr}");
            assert!(
                notes[0].contains("2 report(s) matched by dataset name only")
                    && notes[0].contains("'initial catalog' = 'Sales Model'")
                    && notes[0].contains("Thin1.Report")
                    && notes[0].contains("Thin2.Report"),
                "{mode}: the line carries count, catalog, and names:\n{stderr}"
            );
        }
    }

    #[test]
    fn a_long_name_tail_is_capped_with_and_n_more() {
        let temp = TempDir::new("model-notes-cap");
        thin_reports(&temp.0, 5);

        let args = ScanArgs {
            summary: true,
            ..model_args(temp.0.join("X.SemanticModel"), vec![temp.0.join("reports")])
        };
        let (_, _, stderr) = run_scan(&args, &temp.0, "");

        assert!(
            stderr.contains(
                "5 report(s) matched by dataset name only \
                 (byConnection 'initial catalog' = 'Sales Model'): \
                 Thin1.Report, Thin2.Report, Thin3.Report, … and 2 more"
            ),
            "the tail is capped:\n{stderr}"
        );
    }
}

mod binding_spellings {
    use super::*;

    #[test]
    fn a_backslash_by_path_resolves_on_every_platform() {
        let temp = TempDir::new("model-backslash");
        model_into(&temp.0, "X");
        report_into(
            &temp.0,
            "reports/A.Report",
            Some(&by_path(r"..\\..\\X.SemanticModel")),
        );

        let args = ScanArgs {
            verbose: true,
            ..model_args(temp.0.join("X.SemanticModel"), vec![temp.0.join("reports")])
        };
        let (code, _, stderr) = run_scan(&args, &temp.0, "");

        assert_eq!(code, 1);
        assert!(
            stderr.contains("1 report: A.Report"),
            "--verbose names the report the backslash spelling connects:\n{stderr}"
        );
    }
}

mod strict_mode {
    use super::*;

    #[test]
    fn a_healthy_multi_model_folder_passes_strict() {
        let temp = TempDir::new("model-strict-healthy");
        model_into(&temp.0, "X");
        model_into(&temp.0, "Y");
        report_into(&temp.0, "X.Report", Some(&by_path("../X.SemanticModel")));
        report_into(&temp.0, "Y.Report", Some(&by_path("../Y.SemanticModel")));

        let args = ScanArgs {
            strict: true,
            ..model_args(temp.0.join("X.SemanticModel"), Vec::new())
        };
        let (code, _, stderr) = run_scan(&args, &temp.0, "");

        assert_eq!(
            code, 1,
            "bound-elsewhere is informational, only the dead chain gates:\n{stderr}"
        );
        assert!(
            stderr.contains("ignored 1 report(s) bound to other models: Y.Report"),
            "the exclusion is still visible:\n{stderr}"
        );
    }

    #[test]
    fn an_unresolved_reference_fails_strict() {
        let temp = TempDir::new("model-strict-unresolved");
        model_into(&temp.0, "X");
        report_into(&temp.0, "X.Report", Some(&by_path("../X.SemanticModel")));
        report_into(
            &temp.0,
            "Dangling.Report",
            Some(&by_path("../Gone.SemanticModel")),
        );

        let strict = ScanArgs {
            strict: true,
            ..model_args(temp.0.join("X.SemanticModel"), Vec::new())
        };
        let (code, _, stderr) = run_scan(&strict, &temp.0, "");
        assert_eq!(code, 2, "unresolved references are strict-fatal:\n{stderr}");

        let lenient = model_args(temp.0.join("X.SemanticModel"), Vec::new());
        let (code, _, _) = run_scan(&lenient, &temp.0, "");
        assert_eq!(code, 1, "without --strict the scan still runs");
    }

    #[test]
    fn an_anchorless_report_folder_in_a_search_walk_fails_strict() {
        let temp = TempDir::new("model-strict-walk-malformed");
        model_into(&temp.0, "X");
        report_into(
            &temp.0,
            "reports/A.Report",
            Some(&by_path("../../X.SemanticModel")),
        );
        temp.mkdir("reports/Broken.Report");

        let strict = ScanArgs {
            strict: true,
            ..model_args(temp.0.join("X.SemanticModel"), vec![temp.0.join("reports")])
        };
        let (code, _, stderr) = run_scan(&strict, &temp.0, "");
        assert_eq!(code, 2, "malformed walk items are strict-fatal:\n{stderr}");

        let lenient = model_args(temp.0.join("X.SemanticModel"), vec![temp.0.join("reports")]);
        let (code, _, _) = run_scan(&lenient, &temp.0, "");
        assert_eq!(code, 1, "without --strict the scan still runs");
    }

    #[test]
    fn malformed_reference_drift_surfaces_through_skips() {
        let temp = TempDir::new("model-strict-malformed");
        model_into(&temp.0, "X");
        report_into(&temp.0, "X.Report", Some(&by_path("../X.SemanticModel")));
        report_into(&temp.0, "Bad.Report", Some("{\"datasetReference\": {}}"));

        let args = ScanArgs {
            json: true,
            ..model_args(temp.0.join("X.SemanticModel"), Vec::new())
        };
        let (code, stdout, _) = run_scan(&args, &temp.0, "");

        assert_eq!(code, 1);
        let payload = json_payload(&stdout);
        let notices = payload["skips"]["notices"].as_array().expect("notices");
        let kinds: Vec<&str> = notices
            .iter()
            .map(|notice| notice["kind"].as_str().unwrap_or_default())
            .collect();
        assert!(kinds.contains(&"malformed_value"), "core drift: {kinds:?}");
        assert!(
            kinds.contains(&"unresolved_dataset_reference"),
            "the unresolved item: {kinds:?}"
        );
    }
}

mod argument_validation {
    use super::*;

    #[test]
    fn a_plain_folder_needs_model_to_be_a_search_folder() {
        let temp = TempDir::new("model-plain-without");
        temp.mkdir("plain");
        let args = ScanArgs {
            path: Some(mini_pbip().join("Mini.pbip")),
            reports: vec![temp.0.join("plain")],
            ..ScanArgs::default()
        };
        let (code, _, stderr) = run_scan(&args, &temp.0, "");

        assert_eq!(code, 2);
        assert!(
            stderr.contains("is a folder, but not a report item"),
            "error:\n{stderr}"
        );
        assert!(
            stderr.contains("--model"),
            "the hint points at model mode:\n{stderr}"
        );
    }

    #[test]
    fn a_report_suffixed_folder_without_an_anchor_is_malformed() {
        let temp = TempDir::new("model-malformed");
        model_into(&temp.0, "X");
        temp.mkdir("broken.Report");

        let args = model_args(
            temp.0.join("X.SemanticModel"),
            vec![temp.0.join("broken.Report")],
        );
        let (code, _, stderr) = run_scan(&args, &temp.0, "");

        assert_eq!(code, 2);
        assert!(
            stderr.contains("malformed report folder") && stderr.contains("missing report.json"),
            "error:\n{stderr}"
        );
    }
}

/// `--model` accepts a `.pbip` naming the project, and a `.pbip` passed to
/// `--report` expands to its project's reports.
mod pbip_anchors {
    use super::*;

    #[test]
    fn the_model_flag_accepts_a_pbip() {
        let temp = TempDir::new("model-pbip");
        project_into(&temp.0, "Mini");

        let args = ScanArgs {
            model: Some(temp.0.join("Mini.pbip")),
            ..ScanArgs::default()
        };
        let (code, stdout, stderr) = run_scan(&args, &temp.0, "");

        assert_eq!(
            code, 1,
            "the mini fixture's dead chain:\n{stdout}\n{stderr}"
        );
        assert!(
            stderr.contains("Mini.SemanticModel"),
            "the pbip resolved to its model:\n{stderr}"
        );
        assert!(stdout.contains("2 unused"), "findings:\n{stdout}");
    }

    #[test]
    fn a_pbip_report_anchor_expands_to_its_project_reports() {
        let temp = TempDir::new("pbip-anchor");
        project_into(&temp.0, "Mini");

        let args = model_args(
            temp.0.join("Mini.SemanticModel"),
            vec![temp.0.join("Mini.pbip")],
        );
        let (code, stdout, stderr) = run_scan(&args, &temp.0, "");

        assert_eq!(code, 1, "{stdout}\n{stderr}");
        assert!(
            stdout.contains("2 unused"),
            "the project's report is a root:\n{stdout}"
        );
    }
}

#[test]
fn possible_app_usage_is_visible_in_json_and_excluded_from_removal() {
    let dir = TempDir::new("app-confidence");
    let app = fabric_app_into(&dir.0, "labels", "", "const label = 'Revenue';");
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../ripbi-core/tests/fixtures/fabric-app");
    let mut args = model_args(fixture.join("Ledger.SemanticModel"), vec![app]);
    args.json = true;
    let (code, out, err) = run_scan(&args, &dir.0, "");
    assert_eq!(code, 1, "{err}");
    let payload = json_payload(&out);
    let held = payload["possibly_used"].as_array().unwrap();
    assert!(held.iter().any(|id| id == "'Metrics'[Revenue]"));
    assert!(held.iter().any(|id| id == "'Ledger'[Value]"));
    args.json = false;
    args.emit = Some(ripbi_cli::cli::EmitFormat::TxRm);
    let (code, out, err) = run_scan(&args, &dir.0, "");
    assert_eq!(code, 1, "{err}");
    assert!(out.contains("Quarter"));
    assert!(
        !out.contains("Revenue") && !out.contains("[Value]"),
        "{out}"
    );
}

#[test]
fn metadata_inference_requires_a_unique_fit_for_discovery() {
    let dir = TempDir::new("metadata-discovery");
    let first = model_into(&dir.0, "First");
    let second = model_into(&dir.0, "Second");
    let app = fabric_app_into(
        &dir.0,
        "reports/app",
        "",
        r#"const q='EVALUATE ROW("x",[Legacy Total])';"#,
    );
    let scan = |model: &Path| {
        let args = ScanArgs {
            json: true,
            ..model_args(model, vec![dir.0.join("reports")])
        };
        let (_, out, _) = run_scan(&args, &dir.0, "");
        json_payload(&out)
    };
    for name in ["First", "Second"] {
        report_into(
            &dir.0,
            &format!("reports/{name}.Report"),
            Some(&by_path(&format!("../../{name}.SemanticModel"))),
        );
    }
    assert!(
        scan(&first)["skips"]["notices"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n["kind"] == "unresolved_app_binding")
    );
    let file = second.join("definition/tables/Sales.tmdl");
    fs::write(
        &file,
        fs::read_to_string(&file)
            .unwrap()
            .replace("Legacy Total", "Past Total"),
    )
    .unwrap();
    let result = scan(&first);
    assert!(
        result["possibly_used"]
            .as_array()
            .is_some_and(|ids| ids.iter().any(|id| id == "'Sales'[Legacy Total]")),
        "{result}"
    );
    assert!(
        result["skips"]["notices"].to_string().contains("inferred"),
        "{result}"
    );
    fs::write(app.join("fabric.yaml"), fabric_yaml("Second")).unwrap();
    assert!(
        !scan(&first)["possibly_used"]
            .to_string()
            .contains("Legacy Total")
    );
}

#[test]
fn mapped_queries_use_all_fields_to_disambiguate_shared_measures() {
    let dir = TempDir::new("metadata-mapped");
    let first = model_into(&dir.0, "First");
    let second = model_into(&dir.0, "Second");
    let file = first.join("definition/tables/Sales.tmdl");
    fs::write(
        &file,
        fs::read_to_string(&file)
            .unwrap()
            .replace("Amount", "Price"),
    )
    .unwrap();
    fabric_app_into(
        &dir.0,
        "reports/app",
        "",
        r#"const q='EVALUATE SUMMARIZECOLUMNS(Sales[Price],"t",[Legacy Total])';"#,
    );
    fs::write(
        dir.0.join("ripbi.toml"),
        "[apps]\n\"reports/app\" = [\"First.SemanticModel\",\"Second.SemanticModel\"]\n",
    )
    .unwrap();
    for (model, expected) in [(&first, true), (&second, false)] {
        let args = ScanArgs {
            json: true,
            ..model_args(model, vec![dir.0.join("reports")])
        };
        let (_, out, err) = run_scan(&args, &dir.0, "");
        let payload = json_payload(&out);
        assert_eq!(
            payload["possibly_used"]
                .to_string()
                .contains("Legacy Total"),
            expected,
            "{err} {payload}"
        );
    }
    // A configured destination whose metadata is unavailable must prevent
    // negative inference even if the remaining models look unambiguous.
    fs::create_dir(dir.0.join("Missing.SemanticModel")).unwrap();
    let config = dir.0.join("ripbi.toml");
    fs::write(
        config,
        r#"[apps]
"reports/app" = ["First.SemanticModel","Second.SemanticModel","Missing.SemanticModel"]
"#,
    )
    .unwrap();
    let args = ScanArgs {
        json: true,
        ..model_args(second, vec![dir.0.join("reports")])
    };
    let (_, out, err) = run_scan(&args, &dir.0, "");
    assert!(
        json_payload(&out)["possibly_used"]
            .to_string()
            .contains("Legacy Total"),
        "{err} {out}"
    );
}
