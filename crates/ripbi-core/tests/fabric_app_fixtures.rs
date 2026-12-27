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
    assert_eq!(
        edge,
        "possible code at src/config.ts:5 in report 'Ledger App'"
    );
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
    assert_eq!(ambiguous.value.code.len(), 2);
    assert!(ambiguous.value.code.iter().all(|q| q.uncertain));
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

fn script_app(source: &str) -> ripbi_core::ReportModel {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("fabric.yaml"), "").unwrap();
    std::fs::write(dir.path().join("main.ts"), source).unwrap();
    report(dir.path()).unwrap().value
}

#[test]
fn query_measure_and_its_references_are_local_to_that_app_statement() {
    let db = semantic_model(&fixture("Ledger.SemanticModel"))
        .unwrap()
        .value;
    let app = script_app(
        r#"const q = 'DEFINE MEASURE Metrics[Local] = [Revenue] EVALUATE ROW("x",[Local],"y",[Missing])';"#,
    );
    let graph = DependencyGraph::build(&db, &[&app]);
    assert!(!graph.roots_of(&measure("Metrics", "Revenue")).is_empty());
    assert_eq!(graph.broken_bindings().len(), 1);
    assert_eq!(graph.broken_bindings()[0].target.to_string(), "[Missing]");
}

#[test]
fn direct_table_results_protect_the_schema_but_table_arguments_do_not() {
    let db = semantic_model(&fixture("Ledger.SemanticModel"))
        .unwrap()
        .value;
    for (query, returned) in [
        ("EVALUATE 'Ledger'", true),
        ("EVALUATE /*result*/ Ledger ORDER BY Ledger[Year]", true),
        ("EVALUATE ROW(\"x\",COUNTROWS('Ledger'))", false),
        ("EVALUATE SELECTCOLUMNS(Ledger,\"x\",Ledger[Year])", false),
        ("DEFINE VAR Ledger = ROW(\"x\",1) EVALUATE Ledger", false),
    ] {
        let app = script_app(&format!("const q = `{query}`;"));
        let graph = DependencyGraph::build(&db, &[&app]);
        assert_eq!(
            !graph.roots_of(&column("Ledger", "Quarter")).is_empty(),
            returned,
            "{query}"
        );
    }
}

#[test]
fn uncertain_dependencies_are_protected_until_another_consumer_confirms_them() {
    let db = semantic_model(&fixture("Ledger.SemanticModel"))
        .unwrap()
        .value;
    let label = script_app("const label = 'Revenue';");
    let strong = script_app(r#"const q = 'EVALUATE ROW("x",[Rev' + 'enue])';"#);
    let graph = DependencyGraph::build(&db, &[&label]);
    for target in [measure("Metrics", "Revenue"), column("Ledger", "Value")] {
        assert!(graph.possibly_used().contains(&target));
        assert!(!graph.unused_objects().iter().any(|u| u.id == target));
    }
    let both = DependencyGraph::build(&db, &[&label, &strong]);
    assert!(both.possibly_used().is_empty());
    assert!(
        !both
            .unused_objects()
            .iter()
            .any(|u| u.id == column("Ledger", "Value"))
    );
}

#[test]
fn imported_replacements_and_alternative_queries_are_traced() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::write(
        root.join("rayfin.yml"),
        "connectors:\n  books:\n    type: fabric-semanticmodel\n",
    )
    .unwrap();
    std::fs::write(root.join("q.ts"),r#"export const build = (col) => "EVALUATE VALUES('Ledger'[FIELD])".replaceAll("FIELD",col);"#).unwrap();
    std::fs::write(
        root.join("main.ts"),
        r#"
        import {build} from './q';
        client.semanticModel("books").query(flag ? build("Quarter") : build("Year"));
        client.semanticModel(dynamic).query('EVALUATE ROW("x", [Revenue])');
    "#,
    )
    .unwrap();
    let app = report(root).unwrap();
    assert_eq!(app.skips.len(), 1, "{:?}", app.skips);
    let db = semantic_model(&fixture("Ledger.SemanticModel"))
        .unwrap()
        .value;
    let graph = DependencyGraph::build(&db, &[&app.value]);
    for name in ["Quarter", "Year"] {
        assert!(!graph.roots_of(&column("Ledger", name)).is_empty());
    }
    assert!(
        graph
            .possibly_used()
            .contains(&measure("Metrics", "Revenue"))
    );
}

#[test]
fn deployed_archives_read_both_sides_and_report_bad_or_empty_inputs() {
    use std::{fs, io::Write};
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("rayfin.yml"),
        "connectors:\n  books:\n    type: fabric-semanticmodel\n",
    )
    .unwrap();
    assert!(!report(root).unwrap().skips.is_empty());
    for (file, field) in [
        ("frontend/static-app.zip", "Year"),
        ("functions/functions-app.zip", "Quarter"),
    ] {
        let path = root.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut zip = zip::ZipWriter::new(fs::File::create(path).unwrap());
        zip.start_file("bundle.js", zip::write::SimpleFileOptions::default())
            .unwrap();
        write!(
            zip,
            "client.semanticModel('books').query('EVALUATE VALUES(Ledger[{field}])')"
        )
        .unwrap();
        zip.finish().unwrap();
    }
    let app = report(root).unwrap();
    assert!(app.skips.is_empty(), "{:?}", app.skips);
    assert_eq!(app.value.code.len(), 2);
    fs::write(root.join("frontend/static.zip"), "invalid").unwrap();
    let partial = report(root).unwrap();
    assert_eq!(partial.value.code.len(), 2);
    assert_eq!(partial.skips.len(), 1);
}

#[test]
fn inline_profiles_keep_model_ids_attached_to_their_connectors() {
    use ripbi_core::ingest::fabric_app_report;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::write(
        root.join("fabric.yaml"),
        r#"
profiles:
  dev:
    semanticModels:
      books: {itemId: 11111111-2222-3333-4444-555555555555}
      payroll: {itemId: 22222222-2222-3333-4444-555555555555}
"#,
    )
    .unwrap();
    std::fs::write(
        root.join("main.ts"),
        r#"
        const field = flag ? "Quarter" : "Year";
        client.semanticModel("books").query(`EVALUATE VALUES(Ledger[${field}])`);
        client.semanticModel("payroll").query('EVALUATE ROW("x",[Revenue])');
    "#,
    )
    .unwrap();
    let app = fabric_app_report(
        root,
        &["payroll"],
        Some("11111111-2222-3333-4444-555555555555"),
    )
    .unwrap();
    assert!(app.skips.is_empty(), "{:?}", app.skips);
    assert_eq!(app.value.code.len(), 2);
    assert!(
        app.value
            .code
            .iter()
            .all(|q| q.connector.as_deref() == Some("books"))
    );
    let unrelated = fabric_app_report(
        root,
        &["books"],
        Some("33333333-2222-3333-4444-555555555555"),
    )
    .unwrap();
    assert!(unrelated.value.code.is_empty());
}

#[test]
fn callback_candidates_stay_paired_with_their_own_arguments() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::write(
        root.join("rayfin.yml"),
        "connectors:\n  books:\n    type: fabric-semanticmodel\n",
    )
    .unwrap();
    std::fs::write(
        root.join("dispatch.ts"),
        r#"
        export function dispatch(send, tasks) {
            Object.entries(tasks).filter(allowed).forEach(([key, value]) => send(value));
        }
    "#,
    )
    .unwrap();
    std::fs::write(root.join("main.ts"),r#"
        import {dispatch} from './dispatch';
        const submit = text => client.semanticModel("books").query(text);
        export function dashboard({deliver = submit}) {
            dispatch(deliver, {a: 'EVALUATE ROW("a", [Revenue])', b:'EVALUATE VALUES(Ledger[Quarter])'});
            dispatch(logOnly, {c: 'EVALUATE ROW("c", [Kit Example])'});
        }
    "#).unwrap();
    let input = report(root).unwrap();
    assert!(!input.skips.is_empty());
    let model = semantic_model(&fixture("Ledger.SemanticModel"))
        .unwrap()
        .value;
    let graph = DependencyGraph::build(&model, &[&input.value]);
    let possible = graph.possibly_used();
    assert!(possible.contains(&measure("Metrics", "Revenue")));
    assert!(possible.contains(&column("Ledger", "Value")));
    assert!(possible.contains(&column("Ledger", "Quarter")));
    assert!(
        graph
            .unused_objects()
            .iter()
            .any(|u| u.id == measure("Metrics", "Kit Example"))
    );
}

fn production_app() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("rayfin.yml"),
        "connectors:\n  books:\n    type: fabric-semanticmodel\n",
    )
    .unwrap();
    dir
}

#[test]
fn minified_factory_getters_and_bracket_calls_resolve_per_bundle() {
    let dir = production_app();
    for field in ["Quarter", "Year"] {
        let js = r#"var n={0:(e,t,r)=>{r.d(t,{q:()=>q});const q='EVALUATE VALUES(Ledger[FIELD])'},1:(e,t,r)=>{let a=r(0);c["semanticModel"]("books")["query"](a.q)}}"#;
        std::fs::write(
            dir.path().join(format!("{field}.js")),
            js.replace("FIELD", field),
        )
        .unwrap();
    }
    let app = report(dir.path()).unwrap();
    assert!(app.skips.is_empty(), "{:?}", app.skips);
    for field in ["Quarter", "Year"] {
        assert!(
            app.value
                .code
                .iter()
                .any(|q| q.text.contains(field) && q.file.starts_with(field) && !q.uncertain),
            "{:?}",
            app.value.code
        );
    }
}

#[test]
fn commonjs_helpers_keep_caller_specific_catalog_selections() {
    let dir = production_app();
    std::fs::write(dir.path().join("part.cjs"),r#"const fields={one:"Quarter",two:"Year"};exports.build = k => `EVALUATE VALUES(Ledger[${fields[k]}])`;"#).unwrap();
    std::fs::write(dir.path().join("main.js"),r#"const q=require('./part.cjs'); const run = k => q.build(k); client.semanticModel("books").query(run("one"));"#).unwrap();
    let app = report(dir.path()).unwrap();
    assert!(app.skips.is_empty(), "{:?}", app.skips);
    assert_eq!(app.value.code.len(), 1);
    assert_eq!(app.value.code[0].text, "EVALUATE VALUES(Ledger[Quarter])");
}

#[test]
fn dynamic_array_catalog_protects_only_possible_fields() {
    let dir = production_app();
    std::fs::write(dir.path().join("main.js"),r#"const catalog=[{name:"Quarter"},{name:"Year"}];client.semanticModel("books").query(`EVALUATE VALUES(Ledger[${catalog[key].name}])`);"#).unwrap();
    let app = report(dir.path()).unwrap();
    let db = semantic_model(&fixture("Ledger.SemanticModel"))
        .unwrap()
        .value;
    let graph = DependencyGraph::build(&db, &[&app.value]);
    for field in ["Quarter", "Year"] {
        assert!(
            graph.possibly_used().contains(&column("Ledger", field)),
            "{:?}",
            app.value.code
        );
    }
    assert!(graph.roots_of(&column("Ledger", "Account")).is_empty());
}

#[test]
fn embedded_sources_resolve_imports_in_inline_and_zipped_maps() {
    use base64::Engine as _;
    use std::{fs, io::Write};
    let map=serde_json::json!({"version":3,"sources":["webpack:///../src/q.ts","webpack:///../src/index.ts"],"sourcesContent":["export const q='EVALUATE VALUES(Ledger[Quarter])';","import {q} from './q'; client.semanticModel('books').query(q);"]}).to_string();
    for zipped in [true, false] {
        let dir = production_app();
        if zipped {
            fs::create_dir(dir.path().join("frontend")).unwrap();
            let mut zip = zip::ZipWriter::new(
                fs::File::create(dir.path().join("frontend/static-app.zip")).unwrap(),
            );
            for (file, content) in [
                ("assets/x.js", "x();\n//# sourceMappingURL=x.js.map"),
                ("assets/x.js.map", map.as_str()),
            ] {
                zip.start_file(file, zip::write::SimpleFileOptions::default())
                    .unwrap();
                zip.write_all(content.as_bytes()).unwrap();
            }
            zip.finish().unwrap();
        } else {
            fs::write(
                dir.path().join("x.js"),
                format!(
                    "x();\n//# sourceMappingURL=data:application/json;base64,{}",
                    base64::engine::general_purpose::STANDARD.encode(&map)
                ),
            )
            .unwrap();
        }
        let app = report(dir.path()).unwrap();
        assert!(app.skips.is_empty(), "{:?}", app.skips);
        assert_eq!(app.value.code.len(), 1);
        assert!(app.value.code[0].text.contains("[Quarter]"));
        assert!(!app.value.code[0].file.contains(".."));
    }
}

#[test]
fn data_agent_selection_and_instructions_are_scoped_by_stage_and_model() {
    use ripbi_core::ingest::{fabric_app_report, is_data_agent};
    use std::fs;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("Assistant.DataAgent");
    for (stage, model, query) in [
        ("draft", "Ledger", "[Revenue]"),
        ("published", "Other", "[Kit Example]"),
    ] {
        let p = root.join("Files/Config").join(stage);
        let source = p.join("semantic-model-demo");
        fs::create_dir_all(&source).unwrap();
        fs::write(
            p.join("stage_config.json"),
            serde_json::json!({"aiInstructions":query}).to_string(),
        )
        .unwrap();
        fs::write(source.join("datasource.json"),serde_json::json!({"type":"semantic_model","displayName":model,"elements":[{"type":"semantic_model.table","name":"Date","is_selected":true,"children":[{"name":"Year","is_selected":false}]},{"type":"semantic_model.table","name":"Metrics","is_selected":false}],"dataSourceInstructions":"Ledger[Quarter]"}).to_string()).unwrap();
        fs::write(
            source.join("fewshots.json"),
            r#"[{"query":"EVALUATE VALUES(Ledger[Year])"},{"query":"SELECT [Kit Example]"}]"#,
        )
        .unwrap();
    }
    assert!(is_data_agent(&root));
    let input = fabric_app_report(&root, &["Ledger"], None).unwrap();
    assert!(input.skips.is_empty(), "{:?}", input.skips);
    let db = semantic_model(&fixture("Ledger.SemanticModel"))
        .unwrap()
        .value;
    let graph = DependencyGraph::build(&db, &[&input.value]);
    let possible = graph.possibly_used();
    for id in [
        column("Date", "Year"),
        column("Date", "Month"),
        column("Ledger", "Quarter"),
        column("Ledger", "Year"),
        measure("Metrics", "Revenue"),
        column("Ledger", "Value"),
    ] {
        assert!(possible.contains(&id), "{id:?} missing in {possible:?}");
    }
    assert!(!possible.contains(&measure("Metrics", "Kit Example")));
}

#[test]
fn build_only_sidecar_maps_keep_valid_sections_after_an_invalid_one() {
    use std::fs;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("fabric.yaml"), "").unwrap();
    fs::create_dir(root.join("dist")).unwrap();
    fs::write(root.join("dist/vendor.min.js"), "x();").unwrap();
    let map = serde_json::json!({"version":3,"sections":[{"url":"external.map"},{"map":{"version":3,"sources":["../../q.ts","node_modules/demo.js"],"sourcesContent":["const q='EVALUATE VALUES(Ledger[Quarter])';","const q='EVALUATE VALUES(Ledger[Year])';"]}}]});
    fs::write(root.join("dist/vendor.min.js.map"), map.to_string()).unwrap();
    let input = report(root).unwrap();
    assert!(input.skips.iter().any(|n| n.detail.contains("source map")));
    assert!(
        input
            .value
            .code
            .iter()
            .any(|q| q.text.contains("[Quarter]") && q.uncertain)
    );
    assert!(!input.value.code.iter().any(|q| q.text.contains("[Year]")));
}

#[test]
fn agent_definition_honors_ids_and_warns_about_missing_selections() {
    use ripbi_core::ingest::fabric_app_report;
    let dir = tempfile::tempdir().unwrap();
    let id = "11111111-2222-3333-4444-555555555555";
    let source = serde_json::json!({"dataSources":[{"type":"SemanticModel","artifactId":id,"displayName":"Ledger","elements":{},"exampleQueries":[{"query":"EVALUATE VALUES(Ledger[Quarter])"}]},{"type":"warehouse","displayName":"Ledger","dataSourceInstructions":"[Kit Example]"}]});
    std::fs::write(dir.path().join("DataAgentV1.json"), source.to_string()).unwrap();
    let input = fabric_app_report(dir.path(), &["Other"], Some(id)).unwrap();
    assert!(input.skips.iter().any(|n| n.detail.contains("selection")));
    assert_eq!(input.value.code.len(), 1);
    assert!(input.value.code[0].uncertain);
    let conflict = fabric_app_report(
        dir.path(),
        &["Ledger"],
        Some("22222222-2222-3333-4444-555555555555"),
    )
    .unwrap();
    assert!(conflict.value.code.is_empty());
    assert!(!conflict.skips.is_empty());
}

#[test]
fn direct_and_callback_paths_preserve_independent_arguments_and_confidence() {
    let dir = production_app();
    std::fs::write(
        dir.path().join("entry.js"),
        r#"
        const submit = text => client.semanticModel("books").query(text);
        const relay = text => submit(text);
        const dispatch = (send, query) => send(query);
        relay('EVALUATE VALUES(Ledger[Quarter])');
        dispatch(relay, 'EVALUATE VALUES(Ledger[Year])');
        dispatch(print, 'EVALUATE VALUES(Ledger[Account])');
    "#,
    )
    .unwrap();
    let app = report(dir.path()).unwrap();
    let db = semantic_model(&fixture("Ledger.SemanticModel"))
        .unwrap()
        .value;
    let graph = DependencyGraph::build(&db, &[&app.value]);
    let possible = graph.possibly_used();
    assert!(
        possible.contains(&column("Ledger", "Year")),
        "{:?}",
        app.value.code
    );
    assert!(!graph.roots_of(&column("Ledger", "Quarter")).is_empty());
    assert!(!possible.contains(&column("Ledger", "Quarter")));
    assert!(graph.roots_of(&column("Ledger", "Account")).is_empty());
}

#[test]
fn active_profile_keeps_unscoped_conflicts_and_fetched_ids_select_their_environment() {
    use ripbi_core::ingest::fabric_app_report;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let dev = "11111111-2222-3333-4444-555555555555";
    let prod = "22222222-2222-3333-4444-555555555555";
    std::fs::write(
        root.join("fabric.yaml"),
        format!(
            r#"
activeProfile: prod
semanticModels:
  books: {{itemId: {dev}}}
profiles:
  dev:
    semanticModels:
      books: {{itemId: {dev}}}
  prod:
    semanticModels:
      books: {{itemId: {prod}}}
"#
        ),
    )
    .unwrap();
    std::fs::write(
        root.join("main.ts"),
        "client.semanticModel('books').query('EVALUATE VALUES(Ledger[Year])');",
    )
    .unwrap();
    let local = fabric_app_report(root, &["books"], None).unwrap();
    assert!(
        local
            .skips
            .iter()
            .any(|n| n.detail.contains("conflicting model IDs"))
    );
    assert!(local.value.code[0].uncertain);

    let fetched = fabric_app_report(root, &["books"], Some(dev)).unwrap();
    assert!(fetched.skips.is_empty(), "{:?}", fetched.skips);
    assert!(!fetched.value.code[0].uncertain);
}

#[test]
fn default_callbacks_keep_unresolved_values_and_overrides_visible() {
    let dir = production_app();
    let file = dir.path().join("app.ts");
    let source = r#"
        const submit = text => client.semanticModel("books").query(text);
        function App({send = submit}) { load(send, 2026); }
        function load(send, year) { send(`EVALUATE FILTER(Ledger, Ledger[Year] = ${year})`); }
    "#;
    std::fs::write(&file, source).unwrap();
    let resolved = report(dir.path()).unwrap();
    assert!(resolved.skips.is_empty());
    assert_eq!(
        resolved.value.code[0].text,
        "EVALUATE FILTER(Ledger, Ledger[Year] = 2026)"
    );
    assert!(!resolved.value.code[0].uncertain);

    for opaque in [
        source.replace("2026", "externalInput()"),
        format!("{source}\nApp({{send: externalInput()}});"),
    ] {
        std::fs::write(&file, opaque).unwrap();
        let partial = report(dir.path()).unwrap();
        assert!(!partial.skips.is_empty());
        assert!(partial.value.code[0].uncertain);
    }
}

#[test]
fn map_join_pairs_repeated_parameters_and_preserves_literal_order() {
    let dir = production_app();
    std::fs::write(
        dir.path().join("app.ts"),
        r#"
        const tables = ['Sales', 'Orders',];
        const fields = tables.map(t => `COUNTROWS('${t}') + MAX('${t}'[Year])`).join(' - ');
        client.semanticModel("books").query(`EVALUATE ROW("Result", ${fields})`);
    "#,
    )
    .unwrap();
    let app = report(dir.path()).unwrap();
    assert!(app.skips.is_empty(), "{:?}", app.skips);
    assert_eq!(app.value.code.len(), 1);
    assert_eq!(
        app.value.code[0].text,
        r#"EVALUATE ROW("Result", COUNTROWS('Sales') + MAX('Sales'[Year]) - COUNTROWS('Orders') + MAX('Orders'[Year]))"#
    );
}

#[test]
fn opaque_collection_members_and_dynamic_join_inputs_still_leave_notices() {
    let dir = production_app();
    for expression in [
        "['Orders', externalInput()].map(t => `COUNTROWS('${t}')`).join(' + ')",
        "['Orders'].map(t => `COUNTROWS('${t}')`).join(externalInput())",
        "['Orders'].map(t => externalInput(t)).join(' + ')",
        "tables.map(t => `COUNTROWS('${t}')`).join(' + ')",
    ] {
        std::fs::write(
            dir.path().join("app.ts"),
            format!(
                "client.semanticModel('books').query(`EVALUATE ROW(\"x\", ${{{expression}}})`);"
            ),
        )
        .unwrap();
        let app = report(dir.path()).unwrap();
        assert!(
            app.skips
                .iter()
                .any(|n| n.detail.contains("partly dynamic")),
            "{expression}"
        );
    }
    for field in ["other: externalInput()", "...externalInput()"] {
        let source = r#"
            const queries = {known: `EVALUATE ROW("x", [Revenue], "label", "${label}")`, FIELD};
            Object.entries(queries).map(([name, text]) => client.semanticModel('books').query(text));
        "#.replace("FIELD", field);
        std::fs::write(dir.path().join("app.ts"), source).unwrap();
        let app = report(dir.path()).unwrap();
        assert!(
            app.skips
                .iter()
                .any(|n| n.detail.contains("partly dynamic")),
            "{field}"
        );
        assert!(app.value.code.iter().any(|q| q.text.contains("[Revenue]")));
    }
}

#[test]
fn numeric_arguments_and_conditional_filters_preserve_all_static_fields() {
    let dir = production_app();
    let source = r#"
        const limit = 5000;
        function code(): number { return codes.find(c => c.active).id; }
        function build(year: number) {
            let filter = year > 2025 ? `TREATAS({${code()}}, 'Company'[ID])` : "ALL('Company')";
            if (combined) filter = "ALL('Group')";
            return `DEFINE VAR f = ${filter} EVALUATE TOPN(${limit + 1}, FILTER(Ledger, Ledger[Date] < DATE(${year},1,1)))`;
        }
        client.semanticModel('books').query(build(selectedYear));
    "#;
    std::fs::write(dir.path().join("app.ts"), source).unwrap();
    let app = report(dir.path()).unwrap();
    assert!(app.skips.is_empty(), "{:?}", app.skips);
    assert_eq!(app.value.code.len(), 3);
    for field in ["'Company'[ID]", "ALL('Company')", "ALL('Group')"] {
        assert!(app.value.code.iter().any(|q| q.text.contains(field)));
    }
    assert!(
        app.value
            .code
            .iter()
            .all(|q| q.text.contains("TOPN(5001,") && !q.uncertain)
    );
    for opaque in [
        source.replace("year: number", "year: unknown"),
        source.replace("DATE(${year},1,1)", "COUNTROWS(${year})"),
        source.replace("Ledger[Date]", "Ledger[Date${year}]"),
        source.replace("\"ALL('Group')\"", "externalInput()"),
    ] {
        std::fs::write(dir.path().join("app.ts"), opaque).unwrap();
        let app = report(dir.path()).unwrap();
        assert!(
            app.skips
                .iter()
                .any(|n| n.detail.contains("partly dynamic"))
        );
    }
}
