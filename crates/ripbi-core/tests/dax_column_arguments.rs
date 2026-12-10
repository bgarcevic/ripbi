//! Column-only argument checks through the model and report graph.
use ripbi_core::dax::ArgumentKind;
use ripbi_core::{
    Column, DependencyGraph, Measure, Relationship, ReportMeasure, ReportModel, Table,
    TabularDatabase,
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
        relationships: vec![Relationship {
            from_table: "Rows".into(),
            from_column: "Key".into(),
            to_table: "Probe".into(),
            to_column: "Value".into(),
            ..Default::default()
        }],
        tables: vec![
            Table {
                name: "Probe".into(),
                columns: ["Value", "Parent", "Date"]
                    .map(|name| Column {
                        name: name.into(),
                        ..Default::default()
                    })
                    .into(),
                measures: vec![
                    measure("Probe value", "137"),
                    measure("Argument test", expression),
                ],
                ..Default::default()
            },
            Table {
                name: "Rows".into(),
                columns: vec![Column {
                    name: "Key".into(),
                    ..Default::default()
                }],
                ..Default::default()
            },
        ],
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

fn assert_clean(expression: &str) {
    let graph = DependencyGraph::build(&model(expression), &[]);
    assert!(
        graph.broken_artifacts().is_empty(),
        "{expression}: {:?}",
        graph.broken_artifacts()
    );
}

fn assert_argument(expression: &str, function: &str, position: usize) {
    let graph = DependencyGraph::build(&model(expression), &[]);
    let [broken] = graph.broken_artifacts() else {
        panic!("{expression}")
    };
    assert!(
        broken.unresolved_references.is_empty(),
        "{expression}: {:?}",
        broken.unresolved_references
    );
    let [error] = broken.invalid_arguments.as_slice() else {
        panic!("{expression}: {:?}", broken.invalid_arguments)
    };
    assert_eq!(
        (error.function.as_str(), error.position, error.actual),
        (function, position, ArgumentKind::Measure),
        "{expression}"
    );
}

fn check_column_and_measure(template: &str, function: &str, position: usize) {
    assert_clean(&template.replace('@', "'Probe'[Value]"));
    assert_argument(&template.replace('@', "[Probe value]"), function, position);
}

#[test]
fn relationship_grouping_and_window_signatures_match_the_engine() {
    for (name, pos, template) in [
        (
            "ROLLUPISSUBTOTAL",
            1,
            r#"COUNTROWS(ADDMISSINGITEMS(SUMMARIZECOLUMNS(ROLLUPADDISSUBTOTAL('Probe'[Value],"S")),ROLLUPISSUBTOTAL(@,[S])))"#,
        ),
        (
            "ROLLUPISSUBTOTAL",
            2,
            r#"COUNTROWS(ADDMISSINGITEMS(SUMMARIZECOLUMNS(ROLLUPADDISSUBTOTAL('Probe'[Value],"S")),ROLLUPISSUBTOTAL('Probe'[Value],@)))"#,
        ),
        ("APPROXIMATEDISTINCTCOUNT", 1, "APPROXIMATEDISTINCTCOUNT(@)"),
        (
            "SAMPLEAXISWITHLOCALMINMAX",
            3,
            "COUNTROWS(SAMPLEAXISWITHLOCALMINMAX(3,'Probe',@,'Probe'[Value],1))",
        ),
        (
            "SAMPLEAXISWITHLOCALMINMAX",
            4,
            "COUNTROWS(SAMPLEAXISWITHLOCALMINMAX(3,'Probe','Probe'[Value],@,1))",
        ),
        (
            "SAMPLEAXISWITHLOCALMINMAX",
            6,
            "COUNTROWS(SAMPLEAXISWITHLOCALMINMAX(3,'Probe','Probe'[Value],'Probe'[Value],1,@))",
        ),
        ("RELATED", 1, "SUMX('Rows',RELATED(@))"),
        (
            "USERELATIONSHIP",
            1,
            "CALCULATE(1,USERELATIONSHIP(@,'Rows'[Key]))",
        ),
        (
            "USERELATIONSHIP",
            2,
            "CALCULATE(1,USERELATIONSHIP('Rows'[Key],@))",
        ),
        (
            "CROSSFILTER",
            1,
            "CALCULATE(1,CROSSFILTER(@,'Rows'[Key],BOTH))",
        ),
        (
            "CROSSFILTER",
            2,
            "CALCULATE(1,CROSSFILTER('Rows'[Key],@,NONE))",
        ),
        ("PATH", 1, "PATH(@,'Probe'[Parent])"),
        ("PATH", 2, "PATH('Probe'[Parent],@)"),
        ("EARLIER", 1, "SUMX('Probe',SUMX('Probe',EARLIER(@,1)))"),
        ("EARLIEST", 1, "SUMX('Probe',SUMX('Probe',EARLIEST(@)))"),
        ("GROUPBY", 2, "COUNTROWS(GROUPBY('Probe',@))"),
        (
            "SUMMARIZE",
            2,
            r#"COUNTROWS(SUMMARIZE('Probe',@,"Result",[Probe value]))"#,
        ),
        (
            "SUMMARIZECOLUMNS",
            1,
            r#"COUNTROWS(SUMMARIZECOLUMNS(@,"Result",[Probe value]))"#,
        ),
        (
            "ADDMISSINGITEMS",
            1,
            "COUNTROWS(ADDMISSINGITEMS(@,SUMMARIZECOLUMNS('Probe'[Value])))",
        ),
        ("ROLLUP", 1, "COUNTROWS(SUMMARIZE('Probe',ROLLUP(@)))"),
        (
            "ROLLUPGROUP",
            1,
            "COUNTROWS(SUMMARIZE('Probe',ROLLUP(ROLLUPGROUP(@))))",
        ),
        (
            "ISSUBTOTAL",
            1,
            r#"COUNTROWS(SUMMARIZE('Probe',ROLLUP('Probe'[Value]),"S",ISSUBTOTAL(@)))"#,
        ),
        (
            "ROLLUPADDISSUBTOTAL",
            2,
            r#"COUNTROWS(SUMMARIZECOLUMNS(ROLLUPADDISSUBTOTAL(VALUES('Probe'[Value]),@,"S")))"#,
        ),
        (
            "PARTITIONBY",
            1,
            "COUNTROWS(INDEX(1,'Probe',ORDERBY('Probe'[Value]),DEFAULT,PARTITIONBY(@)))",
        ),
        (
            "MATCHBY",
            1,
            "COUNTROWS(INDEX(1,'Probe',ORDERBY('Probe'[Value]),DEFAULT,,MATCHBY(@)))",
        ),
        ("LINEST", 1, "COUNTROWS(LINEST(@,'Probe'[Value]))"),
        ("LINEST", 2, "COUNTROWS(LINEST('Probe'[Value],@))"),
        (
            "LINEST",
            3,
            "COUNTROWS(LINEST('Probe'[Value],'Probe'[Value],@))",
        ),
        (
            "DEPENDON",
            2,
            "SUMX('Probe',COUNTROWS(DEPENDON('Probe',@)))",
        ),
        (
            "ALLSELECTEDREMOVE",
            2,
            "COUNTROWS(GROUPCROSSAPPLY('Probe'[Value],ALLSELECTEDREMOVE('Probe',@)))",
        ),
        (
            "GROUPCROSSAPPLY",
            1,
            "COUNTROWS(GROUPCROSSAPPLY(@,'Probe'))",
        ),
        (
            "GROUPCROSSAPPLYTABLE",
            1,
            r#"COUNTROWS(GROUPCROSSAPPLYTABLE(@,'Probe',"T",'Probe'))"#,
        ),
        (
            "FILTERCLUSTER",
            1,
            r#"COUNTROWS(GROUPCROSSAPPLY('Probe'[Value],FILTERCLUSTER(@,'Probe',"",'Probe')))"#,
        ),
    ] {
        check_column_and_measure(template, name, pos);
    }
}

#[test]
fn table_overloads_and_scalar_siblings_remain_valid() {
    for name in [
        "VALUES",
        "DISTINCT",
        "ISFILTERED",
        "ISCROSSFILTERED",
        "ALL",
        "ALLSELECTED",
        "ALLNOBLANKROW",
        "REMOVEFILTERS",
    ] {
        check_column_and_measure(&format!("{name}(@)"), name, 1);
        assert_clean(&format!("{name}('Probe')"));
    }
    for name in ["ALL", "ALLSELECTED", "ALLNOBLANKROW", "REMOVEFILTERS"] {
        check_column_and_measure(&format!("{name}('Probe'[Value],@)"), name, 2);
    }
    check_column_and_measure("ALLEXCEPT('Probe',@)", "ALLEXCEPT", 2);
    for expression in [
        "VAR r = FILTER('Probe',TRUE()) RETURN COUNTROWS(DISTINCT(r))",
        r#"COUNTROWS(SUMMARIZECOLUMNS(FILTER('Probe',TRUE()),"X",[Probe value]))"#,
        r#"VAR r = ROW("Probe value",1) RETURN COUNTROWS(GROUPBY(r,[Probe value]))"#,
        r#"SUMX(ROW("Probe value",8),SUMX('Probe',EARLIER([Probe value])))"#,
        r#"SUMX(ROW("Probe value",8),SUMX('Probe',EARLIEST([Probe value])))"#,
        "VAR flag = TRUE() RETURN COUNTROWS(LINEST('Probe'[Value],'Probe'[Value],flag))",
        "COUNTROWS(LINEST('Probe'[Probe value],'Probe'[Value],FALSE()))",
        "COUNTROWS(INDEX(1,'Probe',ORDERBY([Probe value]),DEFAULT,,MATCHBY('Probe'[Value])))",
        "NAMEOF([Probe value])",
        "COUNTROWS(TABLEOF([Probe value]))",
    ] {
        assert_clean(expression);
    }
    let graph = DependencyGraph::build(&model("VALUES([Probe value])"), &[]);
    assert_eq!(
        graph.broken_artifacts()[0].invalid_arguments[0].to_string(),
        "VALUES argument 1 requires a column or table. [Probe value] is a measure."
    );
}

#[test]
fn statistical_signatures_distinguish_qualified_and_bare_measures() {
    for name in [
        "MEDIAN",
        "MAXA",
        "MINA",
        "AVERAGEA",
        "PERCENTILE.EXC",
        "PERCENTILE.INC",
    ] {
        let suffix = if name.starts_with("PERCENTILE") {
            ",0.5"
        } else {
            ""
        };
        assert_clean(&format!("{name}([Probe value]{suffix})"));
        assert_clean(&format!("{name}('Probe'[Value]{suffix})"));
        assert_argument(&format!("{name}('Probe'[Probe value]{suffix})"), name, 1);
        let expr = format!("{name}(1+2{suffix})");
        let graph = DependencyGraph::build(&model(&expr), &[]);
        assert_eq!(
            graph.broken_artifacts()[0].invalid_arguments[0].actual,
            ArgumentKind::Expression
        );
    }
}

#[test]
fn time_intelligence_validates_only_the_date_input() {
    let check_date_and_measure = |template: &str, name: &str, position| {
        assert_clean(&template.replace('@', "'Probe'[Date]"));
        assert_argument(&template.replace('@', "[Probe value]"), name, position);
    };
    for name in [
        "FIRSTDATE",
        "LASTDATE",
        "DATESMTD",
        "DATESQTD",
        "DATESYTD",
        "STARTOFMONTH",
        "STARTOFQUARTER",
        "STARTOFYEAR",
        "ENDOFMONTH",
        "ENDOFQUARTER",
        "ENDOFYEAR",
        "NEXTDAY",
        "NEXTMONTH",
        "NEXTQUARTER",
        "NEXTYEAR",
        "PREVIOUSDAY",
        "PREVIOUSMONTH",
        "PREVIOUSQUARTER",
        "PREVIOUSYEAR",
        "SAMEPERIODLASTYEAR",
    ] {
        check_date_and_measure(&format!("COUNTROWS({name}(@))"), name, 1);
    }
    for (name, tail) in [
        ("DATEADD", ",1,MONTH"),
        ("PARALLELPERIOD", ",1,MONTH"),
        ("DATESINPERIOD", ",DATE(2024,1,1),1,MONTH"),
        ("DATESBETWEEN", ",DATE(2024,1,1),DATE(2024,1,3)"),
        ("FIRSTNONBLANK", ",[Probe value]"),
        ("LASTNONBLANK", ",[Probe value]"),
        ("FIRSTNONBLANKVALUE", ",[Probe value]"),
        ("LASTNONBLANKVALUE", ",[Probe value]"),
    ] {
        check_date_and_measure(&format!("{name}(@{tail})"), name, 1);
    }
    for name in [
        "OPENINGBALANCEMONTH",
        "OPENINGBALANCEQUARTER",
        "OPENINGBALANCEYEAR",
        "CLOSINGBALANCEMONTH",
        "CLOSINGBALANCEQUARTER",
        "CLOSINGBALANCEYEAR",
        "TOTALMTD",
        "TOTALQTD",
        "TOTALYTD",
    ] {
        check_date_and_measure(&format!("{name}([Probe value],@)"), name, 2);
    }
    assert_clean("DATESMTD(VALUES('Probe'[Value]))");
    assert_clean("FIRSTNONBLANKVALUE(VALUES('Probe'[Value]),[Probe value])");
}

const WEEKLY_SIGNATURES: [(&str, usize, &str); 11] = [
    ("DATESWTD", 1, "COUNTROWS(DATESWTD(@))"),
    ("STARTOFWEEK", 1, "COUNTROWS(STARTOFWEEK(@))"),
    ("ENDOFWEEK", 1, "COUNTROWS(ENDOFWEEK(@))"),
    ("PREVIOUSWEEK", 1, "COUNTROWS(PREVIOUSWEEK(@))"),
    ("NEXTWEEK", 1, "COUNTROWS(NEXTWEEK(@))"),
    ("TOTALWTD", 2, "TOTALWTD([Probe value],@)"),
    (
        "OPENINGBALANCEWEEK",
        2,
        "OPENINGBALANCEWEEK([Probe value],@)",
    ),
    (
        "CLOSINGBALANCEWEEK",
        2,
        "CLOSINGBALANCEWEEK([Probe value],@)",
    ),
    ("DATEADD", 1, "COUNTROWS(DATEADD(@,1,WEEK))"),
    (
        "DATESINPERIOD",
        1,
        "COUNTROWS(DATESINPERIOD(@,DATE(2024,1,1),1,WEEK))",
    ),
    ("PARALLELPERIOD", 1, "COUNTROWS(PARALLELPERIOD(@,1,WEEK))"),
];

#[test]
fn weekly_dates_bind_named_calendars_and_enforce_week_overloads() {
    use ripbi_core::{Calendar, dax::ExpectedArgument};

    for (name, position, template) in WEEKLY_SIGNATURES {
        for (input, valid) in [
            ("'Audit Weeks'", true),
            ("+(('audit weeks'))", true),
            ("'Probe'", false),
            ("'Probe'[Date]", false),
            ("[Probe value]", false),
            ("'Undeclared'", false),
            ("CALENDAR(DATE(2024,1,1),DATE(2024,2,1))", false),
            ("weekVar", false),
        ] {
            let expression = template.replace('@', input);
            let expression = if input == "weekVar" {
                format!("VAR weekVar = 'Audit Weeks' RETURN {expression}")
            } else {
                expression
            };
            let mut db = model(&expression);
            db.tables[0].calendars.push(Calendar {
                name: "Audit Weeks".into(),
                primary_time_units: vec!["week".into(), "date".into()],
                columns: vec!["Date".into()],
            });
            let graph = DependencyGraph::build(&db, &[]);
            if valid {
                assert!(graph.broken_artifacts().is_empty(), "{expression}");
            } else {
                let [broken] = graph.broken_artifacts() else {
                    panic!("{expression}")
                };
                let [error] = broken.invalid_arguments.as_slice() else {
                    panic!("{expression}")
                };
                assert_eq!(
                    (error.function.as_str(), error.position, error.expected),
                    (name, position, ExpectedArgument::Calendar),
                    "{expression}"
                );
            }
        }
    }
}

#[test]
fn visual_only_functions_report_their_model_and_report_measure_owner() {
    for name in [
        "LOOKUP",
        "LOOKUPWITHTOTALS",
        "ISATLEVEL",
        "FIRST",
        "LAST",
        "NEXT",
        "PREVIOUS",
        "MOVINGAVERAGE",
        "RUNNINGSUM",
        "RANGE",
        "COLLAPSE",
        "COLLAPSEALL",
        "EXPAND",
        "EXPANDALL",
    ] {
        let expr = format!("{name}('Probe'[Value])");
        let report = ReportModel {
            measures: vec![ReportMeasure {
                name: "Local".into(),
                expression: expr.clone(),
                format_string: None,
            }],
            ..Default::default()
        };
        let graph = DependencyGraph::build(&model(&expr), &[&report]);
        assert_eq!(graph.broken_artifacts().len(), 2, "{expr}");
        for broken in graph.broken_artifacts() {
            assert_eq!(broken.visual_only_functions, [name]);
        }
    }
    assert_clean(r#""ISATLEVEL([Year])" /* FIRST([Value]) */"#);
}

#[test]
fn a_calendar_reference_binds_its_owning_table() {
    use ripbi_core::{Calendar, ModelIndex, NameKey, ObjectId, dax::bind_expression};
    for expression in [
        "COUNTROWS(DATESWTD(AuditWeeks))",
        "COUNTROWS(DATESWTD('auditweeks'))",
    ] {
        let mut db = model(expression);
        db.tables[1].calendars.push(Calendar {
            name: "AuditWeeks".into(),
            primary_time_units: vec!["week".into()],
            columns: vec!["Key".into()],
        });
        let owner = db
            .dax_expressions()
            .into_iter()
            .find(|e| e.text == expression)
            .unwrap();
        let bindings = bind_expression(&db, &ModelIndex::build(&db), &owner);
        let table = ObjectId::Table {
            table: NameKey::new("Rows"),
        };
        assert!(
            bindings.iter().any(|b| b.targets().contains(&table)),
            "{expression}: {bindings:?}"
        );
    }
}

#[test]
fn weekly_calendar_category_verdicts_match_the_engine() {
    use ripbi_core::{Calendar, dax::ExpectedArgument::*};
    // Expected outcomes for the three function families, captured in sandbox bkg.
    let no_week = (
        Some(CalendarWithWeek),
        Some(CalendarWithWeek),
        Some(CalendarWithWeek),
    );
    let week_only = (None, Some(CalendarWithDay), Some(CalendarWithDate));
    let day_within_week = (None, None, Some(CalendarWithDate));
    let all_pass = (None, None, None);
    for (units, (week_error, boundary_error, period_error)) in [
        ("week date", all_pass),
        ("year weekOfYear date", all_pass),
        ("quarter weekOfQuarter date", all_pass),
        ("year quarterOfYear weekOfQuarter date", all_pass),
        ("month weekOfMonth date", all_pass),
        ("year monthOfYear weekOfMonth date", all_pass),
        ("quarter monthOfQuarter weekOfMonth date", all_pass),
        (
            "year quarterOfYear monthOfQuarter weekOfMonth date",
            all_pass,
        ),
        ("semester weekOfSemester date", all_pass),
        ("year semesterOfYear weekOfSemester date", all_pass),
        ("semester quarterOfSemester weekOfQuarter date", all_pass),
        ("semester monthOfSemester weekOfMonth date", all_pass),
        ("month weekOfYear date", all_pass),
        ("quarter weekOfYear date", all_pass),
        ("month weekOfQuarter date", all_pass),
        ("futureTimeUnit date", all_pass),
        ("week dayOfWeek", day_within_week),
        ("year dayOfYear weekOfYear", day_within_week),
        ("month dayOfMonth weekOfMonth", day_within_week),
        ("semester dayOfSemester weekOfSemester", day_within_week),
        ("week dayOfYear", day_within_week),
        ("quarter dayOfQuarter weekOfQuarter", day_within_week),
        ("week dayOfMonth", day_within_week),
        ("week dayOfSemester", day_within_week),
        ("week dayOfQuarter", day_within_week),
        ("date", no_week),
        ("year monthOfYear date", no_week),
        ("year", no_week),
        ("weekOfYear", no_week),
        ("dayOfWeek", no_week),
        ("weekOfYear date", no_week),
        ("weekOfMonth monthOfYear date", no_week),
        ("year weekOfMonth date", no_week),
        ("date weekOfMonth", no_week),
        ("year dayOfYear", no_week),
        ("dayOfMonth", no_week),
        ("dayOfWeek date", no_week),
        ("week", week_only),
        ("year weekOfYear", week_only),
    ] {
        for (function, position, template) in WEEKLY_SIGNATURES {
            let expression = template.replace('@', "'Check Calendar'");
            let mut db = model(&expression);
            db.tables[1].calendars.push(Calendar {
                name: "Check Calendar".into(),
                primary_time_units: units.split_whitespace().map(str::to_owned).collect(),
                ..Default::default()
            });
            let expected = match function {
                "STARTOFWEEK" | "ENDOFWEEK" | "OPENINGBALANCEWEEK" | "CLOSINGBALANCEWEEK" => {
                    boundary_error
                }
                "DATESINPERIOD" => period_error,
                _ => week_error,
            };
            let graph = DependencyGraph::build(&db, &[]);
            if let Some(expected) = expected {
                let [broken] = graph.broken_artifacts() else {
                    panic!("{function} with {units}")
                };
                let [error] = broken.invalid_arguments.as_slice() else {
                    panic!("{broken:?}")
                };
                assert_eq!(
                    (
                        error.function.as_str(),
                        error.position,
                        error.actual,
                        error.expected
                    ),
                    (function, position, ArgumentKind::Calendar, expected),
                    "{units}"
                );
            } else {
                assert!(
                    graph.broken_artifacts().is_empty(),
                    "{function} with {units}"
                );
            }
        }
    }
}

#[test]
fn interval_literal_does_not_create_a_model_dependency() {
    use ripbi_core::ObjectId;

    let mut db = model("1");
    db.tables.push(Table {
        name: "MONTH".into(),
        ..Default::default()
    });
    let owner = ObjectId::Measure {
        table: "Probe".into(),
        measure: "Argument test".into(),
    };
    let month = ObjectId::Table {
        table: "MONTH".into(),
    };
    for (expression, reads_month) in [
        ("COUNTROWS(DATEADD('Probe'[Date], -1, MONTH))", false),
        (
            "COUNTROWS('MONTH') + COUNTROWS(DATEADD('Probe'[Date], -1, MONTH))",
            true,
        ),
    ] {
        db.tables[0].measures[1].expression = expression.into();
        let graph = DependencyGraph::build(&db, &[]);
        assert_eq!(
            graph
                .producers_of(&owner)
                .iter()
                .any(|(id, _)| id == &month),
            reads_month,
            "{expression}"
        );
    }
}
