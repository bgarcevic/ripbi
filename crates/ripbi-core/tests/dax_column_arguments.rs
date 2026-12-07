//! Column-only argument checks through the model and report graph.
use ripbi_core::dax::ArgumentKind;
use ripbi_core::{
    Column, DependencyGraph, Measure, ReportMeasure, ReportModel, Table, TabularDatabase,
};

fn measure(name: &str, expression: &str) -> Measure {
    Measure {
        name: name.into(),
        expression: expression.into(),
        ..Default::default()
    }
}

fn model(expression: &str) -> TabularDatabase {
    TabularDatabase {
        tables: vec![Table {
            name: "Probe".into(),
            columns: vec![Column {
                name: "Value".into(),
                ..Default::default()
            }],
            measures: vec![
                measure("Probe value", "137"),
                measure("Argument test", expression),
            ],
            ..Default::default()
        }],
        ..Default::default()
    }
}

#[test]
fn aggregate_filter_and_lookup_signatures_check_only_column_positions() {
    for name in [
        "MAX",
        "MIN",
        "SUM",
        "AVERAGE",
        "COUNT",
        "COUNTA",
        "COUNTBLANK",
        "DISTINCTCOUNT",
        "DISTINCTCOUNTNOBLANK",
        "PRODUCT",
        "STDEV.P",
        "STDEV.S",
        "VAR.P",
        "VAR.S",
        "GEOMEAN",
        "HASONEVALUE",
        "HASONEFILTER",
        "ISINSCOPE",
        "FILTERS",
        "SELECTEDVALUE",
    ] {
        let expression = format!("{name}('Probe'[Probe value])");
        let graph = DependencyGraph::build(&model(&expression), &[]);
        let [artifact] = graph.broken_artifacts() else {
            panic!("{expression}")
        };
        assert!(artifact.unresolved_references.is_empty());
        let [error] = artifact.invalid_arguments.as_slice() else {
            panic!("{expression}")
        };
        assert_eq!(
            (
                &*error.function,
                error.position,
                &*error.argument,
                error.actual
            ),
            (name, 1, "'Probe'[Probe value]", ArgumentKind::Measure)
        );
        let valid = format!("{name}('Probe'[Value])");
        assert!(
            DependencyGraph::build(&model(&valid), &[])
                .broken_artifacts()
                .is_empty(),
            "{valid}"
        );
    }
    for (expression, name, position) in [
        (
            "IF(TRUE(), max( /* measured */ ([Probe value]) ), 0)",
            "MAX",
            1,
        ),
        (
            "SELECTEDVALUE([Probe value], [Probe value])",
            "SELECTEDVALUE",
            1,
        ),
        (
            "LOOKUPVALUE('Probe'[Value], 'Probe'[Value], 137, [Probe value], 1, 0)",
            "LOOKUPVALUE",
            4,
        ),
        (
            "LOOKUPVALUE([Probe value], 'Probe'[Value], 137)",
            "LOOKUPVALUE",
            1,
        ),
        (
            "CONTAINS('Probe', 'Probe'[Value], 137, [Probe value], 1)",
            "CONTAINS",
            4,
        ),
        ("RANK.EQ([Probe value], [Probe value])", "RANK.EQ", 2),
        (
            "COUNTROWS(TREATAS({(1,2)}, 'Probe'[Value], [Probe value]))",
            "TREATAS",
            3,
        ),
    ] {
        let graph = DependencyGraph::build(&model(expression), &[]);
        let [artifact] = graph.broken_artifacts() else {
            panic!("{expression}")
        };
        let [error] = artifact.invalid_arguments.as_slice() else {
            panic!("{expression}")
        };
        assert_eq!(
            (&*error.function, error.position, error.actual),
            (name, position, ArgumentKind::Measure),
            "{expression}"
        );
    }
}

#[test]
fn scalars_virtual_columns_and_unknown_row_sources_avoid_false_positives() {
    for expression in [
        "MAX([Probe value], 0)",
        "MIN(0, [Probe value])",
        "MAX(MIN([Probe value], 0), SUM('Probe'[Value]))",
        "SUM(+(('Probe'[Value])))",
        "MAXX('Probe', [Probe value])",
        "MAXX(ROW(\"Probe value\", 11), MAX([Probe value]))",
        "MAXX(UNION(ROW(\"Probe value\",11), ROW(\"Probe value\",22)), MAX([Probe value]))",
        "MEDIAN([Probe value])",
        "MAXA([Probe value])",
        "MINA([Probe value])",
        "AVERAGEA([Probe value])",
        "PERCENTILE.INC([Probe value], 0.5)",
        "LOOKUPVALUE('Probe'[Value], 'Probe'[Value], [Probe value], [Probe value])",
        "SELECTEDVALUE('Probe'[Value], [Probe value])",
        "CONTAINS('Probe', 'Probe'[Value], [Probe value])",
        "MAX([Probe value]; 0)",
        "\"MAX([Probe value])\" /* SUM([Probe value]) */",
    ] {
        assert!(
            DependencyGraph::build(&model(expression), &[])
                .broken_artifacts()
                .is_empty(),
            "{expression}"
        );
    }
    // A real column in the current table and a measure with the same name elsewhere.
    let mut db = model("MAX([Value])");
    db.tables.push(Table {
        name: "Elsewhere".into(),
        measures: vec![measure("Value", "42")],
        ..Default::default()
    });
    assert!(
        DependencyGraph::build(&db, &[])
            .broken_artifacts()
            .is_empty()
    );
}

#[test]
fn lookup_search_columns_can_resolve_in_a_different_table_from_the_owner() {
    let mut db = model("1");
    db.tables.push(Table {
        name: "Other".into(),
        measures: vec![
            measure("Value", "999"),
            measure("Has row", "CONTAINS('Probe',[Value], [Value])"),
            measure(
                "Look up",
                "LOOKUPVALUE('Probe'[Value], [Value], [Value], [Value])",
            ),
            measure("Bad", "MAX([Value])"),
        ],
        ..Default::default()
    });
    let graph = DependencyGraph::build(&db, &[]);
    let [bad] = graph.broken_artifacts() else {
        panic!("expected only the aggregate to be broken")
    };
    assert_eq!(bad.id.to_string(), "'Other'[Bad]");
}

#[test]
fn expressions_and_missing_fields_get_distinct_diagnostics() {
    for expression in [
        "MAX(1)",
        "MAX([Probe value]+1)",
        "MAX(SUM('Probe'[Value]))",
        "VAR n = [Probe value] RETURN MAX(n)",
    ] {
        let graph = DependencyGraph::build(&model(expression), &[]);
        let [artifact] = graph.broken_artifacts() else {
            panic!("{expression}")
        };
        assert!(artifact.unresolved_references.is_empty());
        let [error] = artifact.invalid_arguments.as_slice() else {
            panic!("{expression}")
        };
        assert_eq!(
            (&*error.function, error.actual),
            ("MAX", ArgumentKind::Expression)
        );
    }
    let graph = DependencyGraph::build(&model("MAX([Probe value]) + SUM('Probe'[Gone])"), &[]);
    let [artifact] = graph.broken_artifacts() else {
        panic!("expected a broken measure")
    };
    assert_eq!(artifact.unresolved_references, ["'Probe'[Gone]"]);
    assert_eq!(artifact.invalid_arguments.len(), 1);
}

#[test]
fn report_local_measure_arguments_are_validated_in_their_own_report() {
    let report = ReportModel {
        measures: vec![
            ReportMeasure {
                name: "Local".into(),
                expression: "1".into(),
                format_string: None,
            },
            ReportMeasure {
                name: "Bad".into(),
                expression: "MAX([Local])".into(),
                format_string: None,
            },
            ReportMeasure {
                name: "Good".into(),
                expression: "MAX([Local],0)".into(),
                format_string: None,
            },
        ],
        ..Default::default()
    };
    let graph = DependencyGraph::build(&model("1"), &[&report]);
    let [artifact] = graph.broken_artifacts() else {
        panic!("only Bad is broken")
    };
    assert_eq!(artifact.id.to_string(), "report measure 'Bad'");
    assert_eq!(artifact.report_index, Some(0));
    assert!(artifact.unresolved_references.is_empty());
    assert_eq!(
        artifact.invalid_arguments[0].to_string(),
        "MAX argument 1 requires a column reference. [Local] is a measure."
    );
}
