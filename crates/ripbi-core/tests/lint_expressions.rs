//! Exercise the Microsoft BPA DAX rules through a real model reader.
use ripbi_core::{TabularDatabase, ingest, lint};
use serde_json::{Value, json};

fn measure(name: &str, expression: &str) -> Value {
    json!({"name": name, "expression": expression, "formatString": "#,0"})
}

fn read(tables: Value, roles: Value) -> TabularDatabase {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("model.bim");
    std::fs::write(
        &path,
        json!({"model": {"tables": tables, "roles":roles}}).to_string(),
    )
    .unwrap();
    ingest::semantic_model_for_lint(&path).unwrap().value
}

fn evaluate(id: &str, model: &TabularDatabase) -> lint::Evaluation {
    let rule = lint::curated_rules()
        .into_iter()
        .find(|r| r.id == id)
        .unwrap();
    lint::evaluate_model(&rule, model)
}

fn owners(id: &str, model: &TabularDatabase) -> Vec<String> {
    let evaluation = evaluate(id, model);
    evaluation
        .findings
        .iter()
        .map(|hit| hit.owner.to_string())
        .collect()
}

#[test]
fn each_measure_check_identifies_the_exact_owners() {
    let mut measures = vec![
        measure("Base", "SUM ( 'Sales'[Amount] )"),
        measure("Copy", "SUM('Sales'[Amount])"),
        measure("Time", "DATEADD ( Sales[Amount], 1, YEAR )"),
        measure("Bare", "SUM([Amount])"),
        measure("Qualified", "'Sales'[Base] + 1"),
        measure("Alias", "[Base]"),
        measure("Stale", "'Missing'[Base] + 1"),
        measure(
            "TemporaryColumn",
            r#"SUMX(ADDCOLUMNS(Sales, "Amount", 12), [Amount])"#,
        ),
        measure(
            "SourceColumn",
            r#"SELECTCOLUMNS(Sales, "Amount", [Amount])"#,
        ),
        measure("Intersect", "INTERSECT(Sales, Sales)"),
        measure("Division", "[Base] / 2"),
        measure("Error", "IFERROR([Base], 0)"),
        measure(
            "TableColumn",
            "CALCULATE([Base], FILTER(Sales, Sales[Amount] > 4))",
        ),
        measure(
            "TableMeasure",
            "CALCULATETABLE(Sales, FILTER(Sales, [Base] > 4))",
        ),
        measure("Offset", "1 - DIVIDE([Base], 2)"),
        measure("Empty", ""),
        measure(
            "String",
            r#""IFERROR(X) INTERSECT() [Amount] / 1 + DIVIDE(X, Y)""#,
        ),
        measure("Comment", "1 /* INTERSECT(X,Y), [Amount] / 2 */"),
        measure("UDF", "Set.Intersect(Sales, Sales)"),
        measure("Correct", "DIVIDE(SUM(Sales[Amount]), [Base])"),
        measure("Hidden", "1234"),
        measure("HiddenUsed", "1235"),
        measure("UsesHidden", "[HiddenUsed] + 2"),
        measure("Pct", "[Base] * 0.1"),
        measure("Integer", "987"),
        measure("GoodPct", "[Base] * 0.01"),
    ];
    for m in &mut measures {
        match m["name"].as_str().unwrap() {
            "Hidden" | "HiddenUsed" => m["isHidden"] = json!(true),
            "Pct" => m["formatString"] = json!("0%"),
            "GoodPct" => m["formatString"] = json!("#,0.0%;-#,0.0%;#,0.0%"),
            "Integer" => m["formatString"] = json!("General"),
            _ => (),
        }
    }
    measures.push(json!({"name":"Unformatted","expression":"765"}));
    measures.push(json!({"name":"Dynamic","expression":"432","formatStringDefinition":{"expression":"\"#,0\""}}));
    let model = read(
        json!([{"name":"Sales","partitions":[{"name":"Sales","mode":"directQuery","source":{"type":"m","expression":"Sales"}}],"columns":[{"name":"Amount","dataType":"int64","sourceColumn":"Amount"}],"measures":measures}]),
        json!([]),
    );
    let cases: &[(&str, &[&str])] = &[
        ("DAX_COLUMNS_FULLY_QUALIFIED", &["Bare", "SourceColumn"]),
        ("DAX_MEASURES_UNQUALIFIED", &["Qualified"]),
        ("AVOID_DUPLICATE_MEASURES", &["Base", "Copy"]),
        (
            "MEASURES_USING_TIME_INTELLIGENCE_AND_MODEL_IS_USING_DIRECT_QUERY",
            &["Time"],
        ),
        (
            "USE_THE_TREATAS_FUNCTION_INSTEAD_OF_INTERSECT",
            &["Intersect"],
        ),
        ("USE_THE_DIVIDE_FUNCTION_FOR_DIVISION", &["Division"]),
        ("AVOID_USING_THE_IFERROR_FUNCTION", &["Error"]),
        (
            "MEASURES_SHOULD_NOT_BE_DIRECT_REFERENCES_OF_OTHER_MEASURES",
            &["Alias"],
        ),
        // The upstream regex also accepts whitespace as the table qualifier.
        ("FILTER_COLUMN_VALUES", &["TableColumn", "TableMeasure"]),
        ("FILTER_MEASURE_VALUES_BY_COLUMNS", &["TableMeasure"]),
        ("AVOID_USING_'1-(X/Y)'_SYNTAX", &["Offset"]),
        (
            "EXPRESSION_RELIANT_OBJECTS_MUST_HAVE_AN_EXPRESSION",
            &["Empty"],
        ),
        ("UNNECESSARY_MEASURES", &["Hidden"]),
        ("PROVIDE_FORMAT_STRING_FOR_MEASURES", &["Unformatted"]),
        ("PERCENTAGE_FORMATTING", &["Pct"]),
        ("INTEGER_FORMATTING", &["Dynamic", "Integer", "Unformatted"]),
    ];
    for (id, names) in cases {
        let expected: Vec<_> = names
            .iter()
            .map(|name| format!("'Sales'[{name}]"))
            .collect();
        assert_eq!(owners(id, &model), expected, "{id}");
        assert_eq!(
            evaluate(id, &model).status,
            lint::CoverageStatus::Evaluated,
            "{id}"
        );
    }
}

#[test]
fn custom_duplicate_predicates_work_in_measure_and_dax_object_scopes() {
    let model = read(
        json!([{"name":"Sales", "measures":[
            measure("Base", "SUM ( 'Sales'[Amount] )"),
            measure("Alias", "sum(Sales[Amount])"),
            measure("Different", "MAX(Sales[Amount])"),
            {"name":"Unreadable","expression":42}
        ]}]),
        json!([]),
    );
    for scope in ["model.measure", "model.dax_object"] {
        let rule: lint::Rule = serde_json::from_value(json!({
            "id":"TEAM_DUPLICATES","scope":scope,"title":"Review","severity":"warning","message":"Review",
            "when":{"all":[{"field":"duplicate_measure","eq":true},{"field":"name","eq":"Alias"}]}
        })).unwrap();
        let result = lint::evaluate_model(&rule, &model);
        assert_eq!(result.findings.len(), 1);
        assert_eq!(result.findings[0].owner.to_string(), "'Sales'[Alias]");
    }
}

#[test]
fn calculated_objects_and_secondary_expressions_keep_their_owners() {
    let model = read(
        json!([
            {"name":"Sales","columns":[
                {"name":"Amount","sourceColumn":"Amount","dataType":"int64"},
                {"name":"Computed","type":"calculated","expression":"IFERROR('Sales'[Base],0)","dataType":"int64"}
            ],"measures":[
                {"name":"Base","expression":"1","formatStringDefinition":{"expression":"SUM([Amount])"},
                 "kpi":{"targetExpression":"SUM([Amount])","statusExpression":"SUM([Amount])","trendExpression":"1"}},
                {"name":"Ignored","expression":"IFERROR(0,1)","annotations":[
                    {"name":"BestPracticeAnalyzer_IgnoreRules","value":"{\"RuleIDs\":[\"AVOID_USING_THE_IFERROR_FUNCTION\"]}"}
                ]}]},
            {"name":"Group","calculationGroup":{"calculationItems":[
                {"name":"Bare","expression":"MAX([Amount])"},{"name":"Qualified","expression":"'Sales'[Base]"},
                {"name":"Set","expression":"INTERSECT(Sales, Sales)"}
            ]}}
        ]),
        json!([{"name":"Readers","tablePermissions":[{"name":"Sales","filterExpression":"[Amount] > 0"}]}]),
    );
    let bare = owners("DAX_COLUMNS_FULLY_QUALIFIED", &model);
    assert_eq!(bare.len(), 3, "{bare:?}");
    assert!(bare.contains(&"'Sales'[Base]".into()));
    assert!(bare.contains(&"KPI 'Sales'[Base]".into()));
    assert!(bare.contains(&"TablePermission 'Readers'[Sales]".into()));
    let intersect = owners("USE_THE_TREATAS_FUNCTION_INSTEAD_OF_INTERSECT", &model);
    assert_eq!(intersect, ["calculation item 'Group'[Set]"]);
    let qualified = owners("DAX_MEASURES_UNQUALIFIED", &model);
    assert_eq!(qualified.len(), 2, "{qualified:?}");
    assert!(qualified.contains(&"'Sales'[Computed]".into()));
    assert!(qualified.contains(&"calculation item 'Group'[Qualified]".into()));
    let iferror = evaluate("AVOID_USING_THE_IFERROR_FUNCTION", &model);
    assert_eq!(iferror.findings.len(), 2);
    let ignored = iferror
        .findings
        .iter()
        .find(|h| h.owner.to_string() == "'Sales'[Ignored]")
        .unwrap();
    assert_eq!(ignored.suppressions, ["object annotation"]);
    assert!(
        owners(
            "MEASURES_USING_TIME_INTELLIGENCE_AND_MODEL_IS_USING_DIRECT_QUERY",
            &model
        )
        .is_empty()
    );
}

#[test]
fn malformed_expressions_preserve_known_hits_and_independent_format_checks() {
    let model = read(
        json!([{"name":"Sales","measures":[
            {"name":"Missing","expression":""},
            {"name":"Broken","expression":42},
            {"name":"Broken format","expression":"0","formatStringDefinition":{"expression":[false]}},
            {"name":"Hidden","expression":"1","isHidden":true}
        ]}]),
        json!([]),
    );
    let missing = evaluate("EXPRESSION_RELIANT_OBJECTS_MUST_HAVE_AN_EXPRESSION", &model);
    assert_eq!(missing.status, lint::CoverageStatus::Incomplete);
    assert_eq!(missing.unknown, 1);
    assert_eq!(missing.findings[0].owner.to_string(), "'Sales'[Missing]");
    let duplicates = evaluate("AVOID_DUPLICATE_MEASURES", &model);
    assert!(duplicates.findings.is_empty());
    assert_eq!(duplicates.status, lint::CoverageStatus::Incomplete);
    let hidden = evaluate("UNNECESSARY_MEASURES", &model);
    assert!(hidden.findings.is_empty());
    assert_eq!(hidden.unknown, 1);
    let format = evaluate("PROVIDE_FORMAT_STRING_FOR_MEASURES", &model);
    assert_eq!(format.unknown, 1);
    assert_eq!(
        format
            .findings
            .iter()
            .map(|h| h.owner.to_string())
            .collect::<Vec<_>>(),
        ["'Sales'[Broken]", "'Sales'[Missing]"]
    );
}

#[test]
fn unsupported_var_syntax_marks_only_that_owner_unknown() {
    let model = read(
        json!([{"name":"Sales", "measures":[
            measure("Known", "VAR a = 1 VAR b = 2 RETURN 3"),
            measure("Used", "VAR a = 1 RETURN ABS(a)"),
            measure("Malformed", "VAR a = 1 RETURN (a"),
            measure("Unsupported", "VAR a = 1 RETURN @user")
        ]}]),
        json!([]),
    );
    let out = evaluate("RIPBI_UNUSED_DAX_VARIABLE", &model);
    assert_eq!(
        (out.status, out.checked, out.unknown),
        (lint::CoverageStatus::Incomplete, 2, 2)
    );
    assert_eq!(out.findings.len(), 1);
    assert_eq!(out.findings[0].label, "'Sales'[Known] · VAR a, b");
}

#[test]
fn an_unreadable_expression_cannot_establish_the_absence_of_consumers() {
    let model = read(
        json!([{"name":"Sales", "measures":[
            measure("Base", "1"), {"name":"Hidden", "isHidden":true,"expression":"1"}, measure("UsesBase", "[Base]"),
            {"name":"Opaque", "expression":42}
        ]}]),
        json!([]),
    );
    let out = evaluate("RIPBI_MODEL_INTERNAL_ORPHAN", &model);
    assert_eq!(out.status, lint::CoverageStatus::Incomplete);
    assert!(out.unknown > 0);
    assert!(out.findings.is_empty());
}

#[test]
fn hidden_cleanup_follows_incoming_uses_and_table_visibility() {
    let model = read(
        json!([
            {"name":"Public","measures":[
                measure("Display","[In use]"),
                {"name":"Hidden leaf","expression":"[Display]","isHidden":true},
                measure("Visible leaf","1")
            ]},
            {"name":"Helper","isHidden":true,"measures":[
                measure("In use","1"),measure("Draft","1")
            ]},
            {"name":"Retired","isHidden":true,"columns":[{"name":"Code","sourceColumn":"Code"}],
             "partitions":[{"name":"Load","source":{"type":"m","expression":"#table({}, {})"}}]},
            {"name":"Kept","isHidden":true,"measures":[{"name":"External","expression":"1",
             "annotations":[{"name":"ripbi_keep","value":"Excel"}]}]}
        ]),
        json!([]),
    );
    let mut found = owners("RIPBI_MODEL_INTERNAL_ORPHAN", &model);
    found.sort();
    assert_eq!(
        found,
        [
            "'Helper'[Draft]",
            "'Public'[Hidden leaf]",
            "'Retired'[Code]",
            "table 'Retired'"
        ]
    );
}

#[test]
fn unreadable_visibility_is_incomplete_for_otherwise_unreferenced_objects() {
    let model = read(
        json!([{"name":"T","isHidden":false,"columns":[
            {"name":"Unknown","sourceColumn":"Unknown","isHidden":"invalid"}
        ]}]),
        json!([]),
    );
    let evaluation = evaluate("RIPBI_MODEL_INTERNAL_ORPHAN", &model);
    assert_eq!(evaluation.unknown, 1);
    assert!(evaluation.findings.is_empty());
}

#[rstest::rstest]
#[case::bare("Bare Ordinal", "MAX([Ordinal])", false)]
#[case::qualified("Qualified Ordinal", "MAX('Time Intelligence'[Ordinal])", true)]
#[case::row_context("Iterator", "MAXX('Time Intelligence', [Ordinal])", true)]
#[case::filtered(
    "Filtered",
    "MAXX(FILTER('Time Intelligence', TRUE()), [Ordinal])",
    true
)]
#[case::variable(
    "Variable",
    "VAR RowsToCheck = FILTER('Time Intelligence', TRUE()) VAR AliasRows = RowsToCheck RETURN MAXX(AliasRows, [Ordinal])",
    true
)]
#[case::top(
    "Top",
    "MAXX(TOPN(1, 'Time Intelligence', [Ordinal], DESC), [Ordinal])",
    true
)]
#[case::calculate(
    "Calculate",
    "MAXX(CALCULATETABLE(VALUES('Time Intelligence'[Ordinal])), [Ordinal])",
    true
)]
#[case::addcolumns(
    "Extended",
    "MAXX(ADDCOLUMNS('Time Intelligence', \"Spare\", 7), [Ordinal])",
    true
)]
#[case::except(
    "Except",
    "MAXX(EXCEPT('Time Intelligence', 'Time Intelligence'), [Ordinal])",
    true
)]
#[case::lexical_block(
    "Nested VAR",
    "MAXX((VAR RowsToCheck = 'Time Intelligence' RETURN RowsToCheck), [Ordinal])",
    true
)]
#[case::sample(
    "Sample",
    "MAXX(SAMPLE(1, 'Time Intelligence', [Ordinal], ASC), [Ordinal])",
    true
)]
#[case::crossjoin(
    "Join",
    "MAXX(CROSSJOIN('Time Intelligence', ROW(\"Other\", 1)), [Ordinal])",
    true
)]
#[case::intersection(
    "Intersection",
    "MAXX(INTERSECT('Time Intelligence', 'Time Intelligence'), [Ordinal])",
    true
)]
#[case::group(
    "Current group",
    r#"MAXX(GROUPBY('Time Intelligence', "Score", MAXX(CURRENTGROUP(), [Ordinal])), [Score])"#,
    true
)]
#[case::same_schema_union(
    "Union",
    "VAR R = FILTER('Time Intelligence', TRUE()) RETURN MAXX(UNION(R, 'Time Intelligence'), [Ordinal])",
    true
)]
fn calculation_item_binding_agrees_across_breakage_dax_edges_and_cleanup(
    #[case] name: &str,
    #[case] maximum: &str,
    #[case] binds_column: bool,
) {
    use ripbi_core::{DependencyGraph, ObjectId, Provenance};

    let model = read(
        json!([{
            "name":"Time Intelligence",
            "columns":[{"name":"Ordinal","dataType":"int64","sourceColumn":"Ordinal","isHidden":true}],
            "calculationGroup":{"calculationItems":[{
                "name":name, "expression":format!("IF({maximum} > 1, SELECTEDMEASURE())")
            }]}
        }]),
        json!([]),
    );
    let graph = DependencyGraph::build(&model, &[]);
    let item = ObjectId::CalculationItem {
        table: "Time Intelligence".into(),
        item: name.into(),
    };
    let column = ObjectId::Column {
        table: "Time Intelligence".into(),
        column: "Ordinal".into(),
    };
    assert_eq!(
        graph
            .producers_of(&item)
            .iter()
            .any(|(id, edge)| id == &column && matches!(edge, Provenance::Dax { .. })),
        binds_column
    );
    assert!(graph.unknown_row_sources().is_empty());
    let broken = graph.broken_artifacts();
    if binds_column {
        assert!(broken.is_empty());
        assert!(owners("UNNECESSARY_COLUMNS", &model).is_empty());
    } else {
        assert_eq!(broken.len(), 1);
        assert_eq!(broken[0].id, item);
        assert_eq!(broken[0].unresolved_references, ["[Ordinal]"]);
        assert_eq!(
            owners("UNNECESSARY_COLUMNS", &model),
            ["'Time Intelligence'[Ordinal]"]
        );
    }
}

#[rstest::rstest]
#[case::firstdate("FIRSTDATE('Dates'[Day])")]
#[case::lastdate("LASTDATE('Dates'[Day])")]
#[case::datesmtd("DATESMTD('Dates'[Day])")]
#[case::datesqtd("DATESQTD('Dates'[Day])")]
#[case::datesytd("DATESYTD('Dates'[Day])")]
#[case::startofmonth("STARTOFMONTH('Dates'[Day])")]
#[case::startofquarter("STARTOFQUARTER('Dates'[Day])")]
#[case::startofyear("STARTOFYEAR('Dates'[Day])")]
#[case::endofmonth("ENDOFMONTH('Dates'[Day])")]
#[case::endofquarter("ENDOFQUARTER('Dates'[Day])")]
#[case::endofyear("ENDOFYEAR('Dates'[Day])")]
#[case::nextday("NEXTDAY('Dates'[Day])")]
#[case::nextmonth("NEXTMONTH('Dates'[Day])")]
#[case::nextquarter("NEXTQUARTER('Dates'[Day])")]
#[case::nextyear("NEXTYEAR('Dates'[Day])")]
#[case::previousday("PREVIOUSDAY('Dates'[Day])")]
#[case::previousmonth("PREVIOUSMONTH('Dates'[Day])")]
#[case::previousquarter("PREVIOUSQUARTER('Dates'[Day])")]
#[case::previousyear("PREVIOUSYEAR('Dates'[Day])")]
#[case::sameperiodlastyear("SAMEPERIODLASTYEAR('Dates'[Day])")]
#[case::filters("FILTERS('Dates'[Day])")]
#[case::dateadd("DATEADD('Dates'[Day], -1, MONTH)")]
#[case::datesinperiod("DATESINPERIOD('Dates'[Day], MAX('Dates'[Day]), -14, DAY)")]
#[case::parallelperiod("PARALLELPERIOD('Dates'[Day], -1, MONTH)")]
#[case::datesbetween("DATESBETWEEN('Dates'[Day], TODAY()-30, TODAY())")]
#[case::firstnonblank("FIRSTNONBLANK('Dates'[Day], 1)")]
#[case::lastnonblank("LASTNONBLANK('Dates'[Day], 1)")]
fn iterators_bind_only_the_column_returned_by_the_function(#[case] source: &str) {
    use ripbi_core::{DependencyGraph, ModelIndex, ObjectId, dax::bind_expression};

    let expression =
        format!("VAR Period = {source} RETURN AVERAGEX(Period, [Day] + [Daily count])");
    let model = read(
        json!([
            {"name":"Dates","columns":[{"name":"Day","dataType":"dateTime"},{"name":"Daily count"}]},
            {"name":"Metrics","measures":[measure("Daily count", "1"), measure("Rolling", &expression)]}
        ]),
        json!([]),
    );
    let graph = DependencyGraph::build(&model, &[]);
    assert!(graph.unknown_row_sources().is_empty());
    assert!(graph.broken_artifacts().is_empty());

    // Check the iterator reads themselves. The qualified input already adds a
    // dependency on Day, so inspecting the aggregate graph edges would mask a miss.
    let owner = model
        .dax_expressions()
        .into_iter()
        .find(|e| e.text == expression)
        .unwrap();
    let bindings = bind_expression(&model, &ModelIndex::build(&model), &owner);
    let [.., day, count] = bindings.as_slice() else {
        panic!("{bindings:?}")
    };
    assert_eq!(
        day.targets(),
        &[ObjectId::Column {
            table: "Dates".into(),
            column: "Day".into()
        }]
    );
    assert_eq!(
        count.targets(),
        &[ObjectId::Measure {
            table: "Metrics".into(),
            measure: "Daily count".into()
        }]
    );
}

#[test]
fn datesinperiod_calendar_input_keeps_uncertain_row_lineage() {
    let model = read(
        json!([
            {"name":"Dates","columns":[{"name":"Day","dataType":"dateTime"}],
             "calendars":[{"name":"Dates"}]},
            {"name":"Metrics","measures":[
                measure("Last day", "MAXX(DATESINPERIOD(Dates, TODAY(), -1, MONTH), [Day])")
            ]}
        ]),
        json!([]),
    );
    let graph = ripbi_core::DependencyGraph::build(&model, &[]);
    let [source] = graph.unknown_row_sources() else {
        panic!("expected uncertain calendar output columns");
    };
    assert_eq!(source.field, "[Day]");
}

#[test]
fn calculation_item_iterators_restore_scope_and_bare_measures_still_bind() {
    use ripbi_core::DependencyGraph;

    let model = read(
        json!([
            {"name":"Metrics","measures":[measure("Threshold","1")]},
            {"name":"Source","columns":[{"name":"Weight","isHidden":true}]},
            {"name":"Transforms","columns":[{"name":"Weight","isHidden":true},{"name":"Precision","isHidden":true}],
             "calculationGroup":{"calculationItems":[{
                 "name":"Weighted", "expression":"SUMX(Source, ABS([Weight])) + [Threshold] + [Weight]",
                 "formatStringDefinition":{"expression":"IF([Precision] > 0, BLANK(), BLANK())"}
             }]}}
        ]),
        json!([]),
    );
    let graph = DependencyGraph::build(&model, &[]);
    let broken = graph.broken_artifacts();
    assert_eq!(broken.len(), 1);
    assert_eq!(broken[0].unresolved_references, ["[Precision]", "[Weight]"]);
    assert_eq!(
        owners("UNNECESSARY_COLUMNS", &model),
        ["'Transforms'[Weight]", "'Transforms'[Precision]"]
    );
    let targets: Vec<_> = graph
        .producers_of(&broken[0].id)
        .into_iter()
        .map(|(id, _)| id.to_string())
        .collect();
    assert!(targets.iter().any(|id| id == "'Metrics'[Threshold]"));
    assert!(targets.iter().any(|id| id == "'Source'[Weight]"));
}

#[test]
fn unknown_row_sources_are_incomplete_without_fabricating_a_dependency_or_breakage() {
    use ripbi_core::{DependencyGraph, Provenance};
    let model = read(
        json!([{"name":"Time Intelligence","columns":[
            {"name":"Ordinal","dataType":"int64","sourceColumn":"Ordinal","isHidden":true}
        ],"calculationGroup":{"calculationItems":[{"name":"Union probe",
            "expression":r#"MAXX(UNION(ROW("Ordinal",41), ROW("Ordinal",91)), [Ordinal])"#}]}},{"name":"Independent","columns":[{"name":"Unrelated","sourceColumn":"Unrelated","dataType":"int64","isHidden":true}]}]),
        json!([]),
    );
    let graph = DependencyGraph::build(&model, &[]);
    assert!(graph.broken_artifacts().is_empty());
    let [source] = graph.unknown_row_sources() else {
        panic!("expected exactly one coverage gap")
    };
    assert_eq!(source.field, "[Ordinal]");
    assert_eq!(source.candidates.len(), 1);
    assert_eq!(
        source.candidates[0].to_string(),
        "'Time Intelligence'[Ordinal]"
    );
    assert_eq!(
        graph
            .producers_of(&source.owner)
            .into_iter()
            .filter(|(id, _)| id == &source.candidates[0])
            .collect::<Vec<_>>(),
        [(source.candidates[0].clone(), Provenance::PossibleRowColumn)]
    );
    for rule in ["UNNECESSARY_COLUMNS", "RIPBI_MODEL_INTERNAL_ORPHAN"] {
        let result = evaluate(rule, &model);
        assert_eq!(result.status, lint::CoverageStatus::Incomplete);
        assert!(result.reason.unwrap().contains("[Ordinal]"));
        assert_eq!(owners(rule, &model), ["'Independent'[Unrelated]"]);
    }
}

#[test]
fn aliased_fields_and_shadowed_variables_keep_only_their_lexically_bound_columns() {
    use ripbi_core::DependencyGraph;
    let model = read(
        json!([
            {"name":"A","columns":[{"name":"Weight","isHidden":true},{"name":"Alias","isHidden":true}]},
            {"name":"B","columns":[{"name":"Weight","isHidden":true},{"name":"Alias","isHidden":true}]},
            {"name":"CG","calculationGroup":{"calculationItems":[{
                "name":"Result","expression":r#"VAR R = A RETURN MAXX(SELECTCOLUMNS(R, "Alias", [Weight]), [Alias]) + (VAR R = B RETURN MAXX(R,[Weight]))"#
            }]}}
        ]),
        json!([]),
    );
    let graph = DependencyGraph::build(&model, &[]);
    assert!(graph.broken_artifacts().is_empty());
    assert!(graph.unknown_row_sources().is_empty());
    assert_eq!(
        owners("UNNECESSARY_COLUMNS", &model),
        ["'A'[Alias]", "'B'[Alias]"]
    );
}

#[test]
fn positional_union_preserves_possible_inputs_even_when_their_names_differ() {
    let model = read(
        json!([
            {"name":"First","columns":[{"name":"Weight","isHidden":true}]},
            {"name":"Second","columns":[{"name":"OtherName","isHidden":true}]},
            {"name":"CG","calculationGroup":{"calculationItems":[{
                "name":"Result","expression":"VAR DifferentNames = Second RETURN MAXX(UNION(First, DifferentNames), [Weight])"
            }]}}
        ]),
        json!([]),
    );
    let graph = ripbi_core::DependencyGraph::build(&model, &[]);
    let [source] = graph.unknown_row_sources() else {
        panic!("expected positional uncertainty")
    };
    let names: Vec<_> = source.candidates.iter().map(ToString::to_string).collect();
    assert_eq!(names, ["'First'[Weight]", "'Second'[OtherName]"]);
    let cleanup = evaluate("UNNECESSARY_COLUMNS", &model);
    assert_eq!(cleanup.unknown, 2);
    assert!(cleanup.findings.is_empty());
}
