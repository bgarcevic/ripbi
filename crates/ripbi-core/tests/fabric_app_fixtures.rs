//! Fabric apps as report consumers: the app's string literals are roots once
//! resolved against the model — written DAX, and bare names composed into
//! DAX at run time — while tests, comments, agent kits, and dependencies are
//! never read.

use std::path::PathBuf;

use ripbi_core::graph::DependencyGraph;
use ripbi_core::ingest::{is_fabric_app, report, semantic_model};
use ripbi_core::{BindingSite, BrokenReason, NameKey, ObjectId, Provenance};

fn fixture(part: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/fabric-app")
        .join(part)
}

fn column(table: &str, column: &str) -> ObjectId {
    ObjectId::Column {
        table: NameKey::new(table),
        column: NameKey::new(column),
    }
}

fn measure(table: &str, measure: &str) -> ObjectId {
    ObjectId::Measure {
        table: NameKey::new(table),
        measure: NameKey::new(measure),
    }
}

#[test]
fn an_app_reads_its_own_source_only() {
    let app = fixture("app");
    assert!(is_fabric_app(&app));
    let ingested = report(&app).expect("reads the app");
    assert!(ingested.skips.is_empty(), "{:?}", ingested.skips);
    let app = ingested.value;
    assert_eq!(app.name.as_deref(), Some("Ledger App"));
    assert!(app.pages.is_empty());
    let files: std::collections::BTreeSet<&str> = app
        .code
        .iter()
        .map(|literal| literal.file.as_str())
        .collect();
    assert_eq!(
        files.into_iter().collect::<Vec<_>>(),
        ["src/config.ts", "src/lib/query.ts"]
    );
}

#[test]
fn app_literals_keep_what_the_app_queries() {
    let model = semantic_model(&fixture("Ledger.SemanticModel"))
        .expect("reads the model")
        .value;
    let app = report(&fixture("app")).expect("reads the app").value;
    let graph = DependencyGraph::build(&model, &[&app]);
    let unused: Vec<ObjectId> = graph
        .unused_objects()
        .into_iter()
        .map(|unused| unused.id)
        .collect();

    // Bare names from the config, scoped to the table the app names.
    for live in [column("Ledger", "Year"), column("Ledger", "Account")] {
        assert!(!unused.contains(&live), "{live:?} should be live");
    }
    // A column name no named table has falls back to every such column.
    assert!(!unused.contains(&column("Date", "Month")));
    // Written DAX in a template run, and what the measure reads.
    assert!(!unused.contains(&measure("Metrics", "Revenue")));
    assert!(!unused.contains(&column("Ledger", "Value")));

    // Scoped away: 'Year' names Ledger's column, not Date's.
    assert!(unused.contains(&column("Date", "Year")));
    // Named only in a comment and a test file.
    assert!(unused.contains(&column("Ledger", "Quarter")));
    // Named only by the agent kit and node_modules.
    assert!(unused.contains(&measure("Metrics", "Kit Example")));
}

#[test]
fn an_app_root_says_where_the_literal_is() {
    let model = semantic_model(&fixture("Ledger.SemanticModel"))
        .expect("reads the model")
        .value;
    let app = report(&fixture("app")).expect("reads the app").value;
    let graph = DependencyGraph::build(&model, &[&app]);
    let sites: Vec<String> = graph
        .roots_of(&column("Ledger", "Year"))
        .into_iter()
        .filter_map(|provenance| match provenance {
            Provenance::Binding(edge) => match &edge.kind {
                BindingSite::Code { file, line, .. } => Some(format!("{file}:{line}")),
                _ => None,
            },
            _ => None,
        })
        .collect();
    assert_eq!(sites, ["src/config.ts:5"]);
    let edge = graph
        .roots_of(&column("Ledger", "Year"))
        .into_iter()
        .find_map(|provenance| match provenance {
            Provenance::Binding(edge) => Some(edge.to_string()),
            _ => None,
        })
        .expect("bound");
    assert_eq!(edge, "code at src/config.ts:5 in report 'Ledger App'");
}

#[test]
fn an_unmatched_literal_is_never_a_broken_binding() {
    let model = semantic_model(&fixture("Ledger.SemanticModel"))
        .expect("reads the model")
        .value;
    let app = report(&fixture("app")).expect("reads the app").value;
    let graph = DependencyGraph::build(&model, &[&app]);
    assert!(graph.broken_bindings().is_empty());
}

#[test]
fn raw_query_imports_keep_fields_and_preserve_the_query_file_as_evidence() {
    use std::fs;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("fabric.yaml"), "semanticModels: {}").unwrap();
    fs::create_dir(root.join("src")).unwrap();
    fs::write(
        root.join("src/factory.ts"),
        r#"
        import q from /* raw query */ "../group.dax?raw";
        export { default as groups } from "../group.dax?raw";
        // import stale from "../old.dax?raw";
        const help = "../old.dax?raw";
        import missing from "./missing.dax?raw";
    "#,
    )
    .unwrap();
    fs::write(root.join("group.dax"),
        "EVALUATE VAR g = SUMMARIZECOLUMNS(Ledger[Quarter]) RETURN FILTER(g, [Quarter] > 0 && [Revenue] > 0)").unwrap();
    fs::write(root.join("old.dax"), "EVALUATE ROW(\"old\", [Kit Example])").unwrap();

    let app = report(root).unwrap();
    assert_eq!(app.skips.len(), 1);
    assert_eq!(app.skips[0].kind, ripbi_core::ingest::SkipKind::NotAnalyzed);
    assert_eq!(app.skips[0].location.as_deref(), Some("line 6"));
    assert_eq!(
        app.value
            .code
            .iter()
            .filter(|lit| lit.file.ends_with(".dax"))
            .count(),
        1
    );
    let model = semantic_model(&fixture("Ledger.SemanticModel"))
        .unwrap()
        .value;
    let graph = DependencyGraph::build(&model, &[&app.value]);
    for id in [column("Ledger", "Quarter"), measure("Metrics", "Revenue")] {
        assert!(graph.roots_of(&id).iter().any(|site| matches!(site,
            Provenance::Binding(edge) if matches!(&edge.kind, BindingSite::Code { file, line: 1, .. } if file == "group.dax")
        )));
    }
    assert!(
        graph
            .unused_objects()
            .iter()
            .any(|u| u.id == measure("Metrics", "Kit Example"))
    );
    assert!(
        graph.broken_bindings().is_empty(),
        "{:?}",
        graph.broken_bindings()
    );
}

#[test]
fn an_interpolated_dax_query_keeps_its_shared_m_parameter() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("fabric.yaml"), "").unwrap();
    std::fs::write(
        dir.path().join("factory.ts"),
        r#"
        const query = `DEFINE MPARAMETER 'Selected Vehicle' = "${id}" EVALUATE ROW("x", 1)`;
    "#,
    )
    .unwrap();
    let mut model = semantic_model(&fixture("Ledger.SemanticModel"))
        .unwrap()
        .value;
    model.expressions.push(ripbi_core::SharedExpression {
        name: "Selected Vehicle".into(),
        ..Default::default()
    });
    let app = report(dir.path()).unwrap().value;
    let graph = DependencyGraph::build(&model, &[&app]);
    let parameter = ObjectId::Expression {
        name: NameKey::new("Selected Vehicle"),
    };
    assert!(graph.roots_of(&parameter).iter().any(|site| matches!(site,
        Provenance::Binding(edge) if matches!(&edge.kind, BindingSite::Code { file, line: 2, .. } if file == "factory.ts")
    )));
}

#[test]
fn shared_rayfin_hook_keeps_query_and_connector_from_the_same_caller() {
    use ripbi_core::ingest::fabric_app_report;
    use std::fs;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("rayfin")).unwrap();
    fs::write(
        root.join("rayfin/rayfin.yml"),
        r#"
connectors:
  books:
    connector: fabric-semanticmodel
    config: {itemId: 11111111-2222-3333-4444-555555555555}
  payroll:
    connector: fabric-semanticmodel
    config: {itemId: 22222222-2222-3333-4444-555555555555}
"#,
    )
    .unwrap();
    fs::write(
        root.join("run.ts"),
        r#"
        const connectors = getRayfinClient().connectors;
        export function send({connection, query}: Options) {
            return execute(connectors[connection], query);
        }
        function execute(handle, query) {
            return handle.executeQuery({query});
        }
    "#,
    )
    .unwrap();
    fs::write(root.join("main.ts"), r#"
        import {send as run} from "./run";
        import statement from "./statement.dax?raw";
        const ui = "Example: [Revenue] / [Oops]";
        run({connection: "books", query: statement});
        run({connection: "payroll", query: "EVALUATE ROW(\"value\", [Kit Example])"});
        let mutable = "[Initial UI text]";
        mutable = externalQuery();
        run({connection: "payroll", query: mutable});
        useSemanticModelQuery({connection: "books", query: "EVALUATE ROW(\"value\", [Unused Example])"});
    "#).unwrap();
    let query = "EVALUATE ROW(\"value\", [Revenue])";
    fs::write(root.join("statement.dax"), query).unwrap();
    let read = |names: &[&str], id| fabric_app_report(root, names, id).unwrap();
    let books = read(&["payroll"], Some("11111111-2222-3333-4444-555555555555"));
    assert!(books.skips.is_empty(), "{:?}", books.skips);
    assert_eq!(books.value.code.len(), 1);
    let literal = &books.value.code[0];
    assert_eq!(literal.text, query);
    assert_eq!(literal.file, "statement.dax");
    assert_eq!(literal.connector.as_deref(), Some("books"));
    let payroll = read(&["payroll"], None);
    assert!(
        payroll
            .skips
            .iter()
            .any(|s| s.detail.contains("partly dynamic"))
    );
    assert_eq!(payroll.value.code.len(), 1);
    assert!(payroll.value.code[0].text.contains("[Kit Example]"));
    assert_eq!(payroll.value.code[0].connector.as_deref(), Some("payroll"));
    let ambiguous = read(&["books", "payroll"], None);
    assert!(ambiguous.value.code.is_empty());
    assert!(!ambiguous.skips.is_empty());
    let unknown = read(&["unrelated"], None);
    assert!(unknown.value.code.is_empty());
    assert!(!unknown.skips.is_empty());
}

#[test]
fn snapshot_hooks_and_ui_examples_do_not_bind_a_rayfin_model() {
    use std::fs;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("rayfin")).unwrap();
    fs::write(root.join("rayfin/rayfin.yml"), "name: Offline app").unwrap();
    fs::write(root.join("query.dax"), "EVALUATE ROW(\"x\", [Revenue])").unwrap();
    fs::write(
        root.join("main.ts"),
        r#"
        import query from "./query.dax?raw";
        const help = "[Gross Profit] / [Revenue]";
        function useSemanticModelQuery({ query }) { return snapshot[query]; }
        useSemanticModelQuery({ connection: "finance", query });
        // client.connectors.finance.executeQuery({query});
    "#,
    )
    .unwrap();
    let app = report(root).unwrap();
    assert!(app.value.code.is_empty());
    assert_eq!(app.skips.len(), 1);
    assert_eq!(app.skips[0].kind, ripbi_core::SkipKind::NotAnalyzed);
}

/// Inside a DAX literal anchored to the model by a reference that resolves,
/// a reference that does not is breakage. Names the app's queries introduce
/// count wherever the app writes them; selectors and a literal with nothing
/// left to anchor it are text.
#[test]
fn an_anchored_query_literal_reports_what_no_longer_resolves() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fabric-app-broken");
    let model = semantic_model(&root.join("Books.SemanticModel"))
        .expect("reads the model")
        .value;
    let app = report(&root.join("app")).expect("reads the app").value;
    let graph = DependencyGraph::build(&model, &[&app]);
    let mut broken: Vec<String> = graph
        .broken_bindings()
        .iter()
        .map(|binding| {
            let BindingSite::Code { file, line, .. } = &binding.edge.kind else {
                panic!("an app binding sits in code: {binding:?}");
            };
            let reason = match &binding.reason {
                BrokenReason::BoundArtifactBroken { artifact, .. } => {
                    format!("bound artifact {artifact}")
                }
                reason => format!("{reason:?}"),
            };
            format!("{file}:{line} {} {reason}", binding.target)
        })
        .collect();
    broken.sort();
    assert_eq!(
        broken,
        [
            "src/queries.ts:11 'Budget'[Amount] TableNotFound",
            "src/queries.ts:9 'Ledger'[Region] FieldNotFound",
            "src/queries.ts:9 [Margin] MeasureNotFound",
            "src/queries.ts:9 [Stale Margin] bound artifact 'Metrics'[Stale Margin]",
        ]
    );
}

#[test]
fn interpolated_query_preserves_scope_across_scalar_holes_and_skips_dynamic_identifiers() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir(root.join("rayfin")).unwrap();
    std::fs::write(
        root.join("rayfin/rayfin.yml"),
        "connectors:\n  books:\n    connector: fabric-semanticmodel\n",
    )
    .unwrap();
    std::fs::write(root.join("run.ts"),r#"
        const sales = client.connectors.books;
        const id = readSelectedId();
        sales.executeQuery({query:`EVALUATE FILTER('Ledger', 'Ledger'[Account] = "${id}" && 'Ledger'[Quarter] <> "${id}")`});
        sales.executeQuery({query:'EVALUATE FILTER(Ledger, Ledger[Year] = "' + id + '" && Ledger[Value] > 0)'});
        sales.executeQuery({query:`EVALUATE VALUES('${id}'[Month])`});
    "#).unwrap();
    let app = ripbi_core::ingest::fabric_app_report(root, &["books"], None).unwrap();
    let model = semantic_model(&fixture("Ledger.SemanticModel"))
        .unwrap()
        .value;
    let graph = DependencyGraph::build(&model, &[&app.value]);
    for name in ["Account", "Quarter", "Year", "Value"] {
        assert!(
            !graph.roots_of(&column("Ledger", name)).is_empty(),
            "{name}"
        );
    }
    assert!(graph.roots_of(&column("Date", "Month")).is_empty());
    assert!(graph.broken_bindings().is_empty());
    assert!(
        app.skips
            .iter()
            .any(|s| s.detail.contains("partly dynamic"))
    );
}
