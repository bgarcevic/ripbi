use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{self, accesskit::Role};
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use ripbi_core::{Column, Relationship, Table, TabularDatabase};

use crate::{App, results_tests::analyze_model};

const ORDER_DATE: &str = "'Date'[DateKey] (1) → 'Sales'[OrderDateKey] (*) · single · active";
const SHIP_DATE: &str = "'Date'[DateKey] (1) → 'Sales'[ShipDateKey] (*) · single · inactive";
const DUE_DATE: &str = "'Date'[DateKey] (1) → 'Sales'[DueDateKey] (*) · single · inactive";

fn pick_table(harness: &mut Harness<'_, App>, endpoint: &str, table: &str) {
    harness
        .get_by_role_and_label(Role::ComboBox, endpoint)
        .click();
    harness.run();
    harness
        .get_by_role(Role::ListBox)
        .get_by_label(table)
        .click();
    harness.run_ok();
}

fn wait_for<S>(harness: &mut Harness<'_, S>, label: &str) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while harness.query_all_by_label(label).next().is_none() {
        assert!(Instant::now() < deadline, "timed out waiting for {label}");
        std::thread::sleep(Duration::from_millis(5));
        harness.step();
    }
}

fn assert_report_visible(harness: &Harness<'_, App>) {
    let report = harness.get_by_label("AdventureWorks Sales.Report");
    let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 560.0));
    assert!(
        bounds.contains_rect(report.rect()),
        "checked report is clipped"
    );
}

fn assert_selection(harness: &Harness<'_, App>, column: &str, status: &str) {
    harness.get_by_label("Relationship details");
    harness.get_by_label(&format!("'Date'[DateKey] → 'Sales'[{column}]"));
    harness.get_by_label("1 → *");
    harness.get_by_label("single");
    harness.get_by_label(status);
    assert_report_visible(harness);
}

#[test]
fn graph_and_list_inspect_the_same_date_relationships_and_keep_the_checked_report_visible() {
    let model = Path::new(env!("CARGO_MANIFEST_DIR")).join("../samples/AdventureWorks Sales.pbip");
    let mut harness = analyze_model(&model);
    harness
        .get_by_role_and_label(Role::Button, "Filter paths")
        .click();
    harness.run_ok();
    pick_table(&mut harness, "From", "Date");
    pick_table(&mut harness, "To", "Sales");
    wait_for(&mut harness, ORDER_DATE);
    harness.get_by_role_and_label(Role::Button, ORDER_DATE);
    assert!(
        harness
            .query_by_role_and_label(Role::Button, SHIP_DATE)
            .is_none()
    );
    assert_report_visible(&harness);

    harness
        .get_by_label("Include inactive relationships")
        .click();
    harness.run_ok();
    wait_for(&mut harness, SHIP_DATE);
    for label in [ORDER_DATE, DUE_DATE, SHIP_DATE] {
        harness.get_by_role_and_label(Role::Button, label);
    }
    harness
        .get_by_role_and_label(Role::Button, SHIP_DATE)
        .click();
    harness.run_ok();
    assert_selection(&harness, "ShipDateKey", "Inactive");
    let ship = harness
        .get_by_role_and_label(Role::Button, SHIP_DATE)
        .rect();
    let details = harness.get_by_label("Relationship details").rect();
    assert!(
        (0.0..70.0).contains(&(details.top() - ship.bottom())),
        "the inspector should sit directly below a short graph"
    );
    harness.get_by_label("No measure calls USERELATIONSHIP on these columns.");
    harness.get_by_label("'Date Role'[By Ship Date]");
    assert!(harness.query_by_label("'Date Role'[By Due Date]").is_none());

    harness.get_by_label("List").click();
    harness.run_ok();
    assert_selection(&harness, "ShipDateKey", "Inactive");
    harness.get_by_label("'Date Role'[By Ship Date]");
    harness
        .get_by_role_and_label(Role::Button, DUE_DATE)
        .click();
    harness.run_ok();
    harness.get_by_label("'Date Role'[By Due Date]");
    assert!(
        harness
            .query_by_label("'Date Role'[By Ship Date]")
            .is_none()
    );
    harness
        .get_by_role_and_label(Role::Button, ORDER_DATE)
        .focus();
    harness.run_ok();
    harness.key_press(egui::Key::Enter);
    harness.run_ok();
    assert_selection(&harness, "OrderDateKey", "Active");

    harness.get_by_label("Graph").click();
    harness.run_ok();
    assert_selection(&harness, "OrderDateKey", "Active");
    harness.get_by_role_and_label(Role::Button, SHIP_DATE);
    harness.get_by_label("Swap").click();
    harness.run_ok();
    wait_for(&mut harness, "No filter path in this direction.");
    assert!(harness.query_by_label("Relationship details").is_none());
    assert_report_visible(&harness);
}

#[test]
fn relationship_details_name_the_model_and_report_measures_that_call_userelationship() {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../samples/AdventureWorks Sales.SemanticModel");
    let mut model = ripbi_core::ingest::semantic_model(&path).unwrap().value;
    let ship_expression =
        "CALCULATE(COUNTROWS(Sales), USERELATIONSHIP(Sales[ShipDateKey], 'Date'[DateKey]))";
    model
        .tables
        .iter_mut()
        .find(|table| table.name == "Sales")
        .unwrap()
        .measures
        .push(ripbi_core::Measure {
            name: "Shipped orders".into(),
            expression: ship_expression.into(),
            ..Default::default()
        });
    let mut graph = super::FilterGraph::build(&model);
    graph.include_report_measures(
        "Reporting/Fulfillment.Report",
        &[ripbi_core::ReportMeasure {
            name: ripbi_core::NameKey::new("Shipments"),
            expression: ship_expression.into(),
            format_string: None,
        }],
    );
    let query = graph.query("Date", "Sales", true).unwrap();
    let step = query
        .paths()
        .flatten()
        .find(|step| step.target.column == "ShipDateKey")
        .unwrap();
    let harness = Harness::builder()
        .with_size(egui::vec2(690.0, 300.0))
        .with_context_setup(|ctx| {
            ctx.add_font_provider(std::sync::Arc::new(
                egui_system_font_provider::SystemFontProvider::new(),
            ));
        })
        .build_ui(|ui| {
            super::relationship_details(ui, step, graph.activation_owners(step), 180.0);
        });
    harness.get_by_label("Measures using USERELATIONSHIP (2)");
    harness.get_by_label("'Sales'[Shipped orders]");
    harness.get_by_label("[Shipments]");
    harness.get_by_label("Fulfillment.Report");
    harness.get_by_label("'Date Role'[By Ship Date]");
    assert!(harness.query_by_label("'Date Role'[By Due Date]").is_none());
}

const RETAIL_CHAIN: [&str; 7] = [
    "Region",
    "Country",
    "Territory",
    "District",
    "Store",
    "Sales Order",
    "Sales",
];

fn six_hop_model() -> TabularDatabase {
    TabularDatabase {
        tables: RETAIL_CHAIN
            .iter()
            .map(|name| Table {
                name: (*name).into(),
                columns: vec![Column {
                    name: "Key".into(),
                    ..Default::default()
                }],
                ..Default::default()
            })
            .collect(),
        relationships: RETAIL_CHAIN
            .windows(2)
            .map(|tables| Relationship {
                from_table: tables[1].into(),
                from_column: "Key".into(),
                to_table: tables[0].into(),
                to_column: "Key".into(),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    }
}

#[test]
fn all_six_hops_stay_reachable_across_window_sizes() {
    let model = six_hop_model();
    let graph = Arc::new(super::FilterGraph::build(&model));
    let labels: Vec<_> = RETAIL_CHAIN
        .windows(2)
        .map(|tables| {
            format!(
                "'{}'[Key] (1) → '{}'[Key] (*) · single · active",
                tables[0], tables[1]
            )
        })
        .collect();
    let mut view = super::View::default();
    view.set_preset("Region".into(), "Sales".into(), false);
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1510.0, 740.0))
        .with_context_setup(|ctx| {
            ctx.add_font_provider(Arc::new(
                egui_system_font_provider::SystemFontProvider::new(),
            ));
        })
        .build_ui_state(|ui, view| view.ui(ui, &graph), view);
    let deadline = Instant::now() + Duration::from_secs(15);
    while harness.state().paths.is_empty() {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for the six-hop path"
        );
        std::thread::sleep(Duration::from_millis(5));
        harness.step();
    }

    for size in [egui::vec2(1510.0, 740.0), egui::vec2(780.0, 460.0)] {
        harness.set_size(size);
        harness.run_ok();
        let viewport = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
        for label in &labels {
            let edge = harness.get_by_role_and_label(Role::Button, label);
            assert!(
                viewport.contains_rect(edge.rect()),
                "{label} was clipped at {size:?}"
            );
        }
        harness
            .get_by_role_and_label(Role::Button, &labels[3])
            .focus();
        harness.run_ok();
        harness.key_press(egui::Key::Enter);
        harness.run_ok();
        assert_eq!(harness.state().selected, Some((0, 3)));
        let details = harness.get_by_label("'District'[Key] → 'Store'[Key]");
        assert!(viewport.contains_rect(details.rect()));
        let edge = harness
            .get_by_role_and_label(Role::Button, &labels[3])
            .rect();
        let heading = harness.get_by_label("Relationship details").rect();
        let close = harness.get_by_label("Close details");
        let card = heading.union(close.rect());
        assert!(
            card.x_range().contains(edge.center().x),
            "inspector drifted away from the selected edge"
        );
        assert!(card.width() < size.x * 0.8, "inspector spans the window");
        close.click();
        harness.run_ok();
    }
}

#[test]
fn long_path_pages_keep_global_order_and_focus_the_exact_parallel_route() {
    let mut model = six_hop_model();
    let country = model
        .tables
        .iter_mut()
        .find(|t| t.name == "Country")
        .unwrap();
    country.columns.push(Column {
        name: "OriginalRegionKey".into(),
        ..Default::default()
    });
    model.relationships.push(Relationship {
        from_column: "OriginalRegionKey".into(),
        is_active: false,
        ..model.relationships[0].clone()
    });
    let sales = model.tables.iter_mut().find(|t| t.name == "Sales").unwrap();
    for i in 0..super::PAGE_SIZE {
        let column = format!("RegionKey{i}");
        sales.columns.push(Column {
            name: column.clone(),
            ..Default::default()
        });
        model.relationships.push(Relationship {
            from_table: "Sales".into(),
            from_column: column,
            to_table: "Region".into(),
            to_column: "Key".into(),
            ..Default::default()
        });
    }

    let graph = Arc::new(super::FilterGraph::build(&model));
    let query = graph.query("Region", "Sales", true).unwrap();
    assert!(query.paths().take(super::PAGE_SIZE).all(|p| p[0].active));
    let expected = query.paths().find(|p| !p[0].active).unwrap();
    let expected = expected.into_iter().cloned().collect::<Vec<_>>();
    let inactive_step = expected[0].to_string();
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1250.0, 700.0))
        .with_context_setup(|ctx| {
            ctx.add_font_provider(Arc::new(
                egui_system_font_provider::SystemFontProvider::new(),
            ));
        })
        .build_ui_state(|ui, view| view.ui(ui, &graph), super::View::default());

    let open_long_paths = |harness: &mut Harness<'_, super::View>| {
        harness
            .get_by_role_and_label(Role::ComboBox, super::long_paths::LABEL)
            .click();
        harness.run_ok();
        let deadline = Instant::now() + Duration::from_secs(15);
        while !harness.query_by_role(Role::ListBox).is_some_and(|menu| {
            menu.query_all_by_label_contains("Region → Sales · 6 hops")
                .next()
                .is_some()
        }) {
            assert!(Instant::now() < deadline, "missing six-hop route");
            std::thread::sleep(Duration::from_millis(5));
            harness.step();
        }
    };
    open_long_paths(&mut harness);
    let menu = harness.get_by_role(Role::ListBox);
    assert!(menu.query_by_label_contains("OriginalRegionKey").is_none());
    let hop_counts = |harness: &Harness<'_, super::View>| {
        harness
            .get_by_role(Role::ListBox)
            .query_all_by_label_contains(" hops")
            .map(|node| {
                let label = node.accesskit_node().label().unwrap();
                let hops = label.split(" · ").nth(1).unwrap();
                hops.strip_suffix(" hops")
                    .unwrap()
                    .parse::<usize>()
                    .unwrap()
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(hop_counts(&harness), [6, 5, 5, 4, 4, 4, 3, 3, 3, 3]);
    assert!(menu.query_by_label("Next").is_none());
    menu.query_all_by_label_contains(" · 3 hops")
        .last()
        .unwrap()
        .click();
    harness.run_ok();
    assert_eq!(
        harness.state().paths[harness.state().focused_path.unwrap()].len(),
        3,
        "the final row should be visible and clickable"
    );
    open_long_paths(&mut harness);
    harness
        .get_by_role(Role::ListBox)
        .get_by_label_contains("Region → Sales · 6 hops")
        .click();
    harness.run_ok();
    assert_eq!(harness.state().source.as_deref(), Some("Region"));
    assert_eq!(harness.state().target.as_deref(), Some("Sales"));
    let active = harness.state().paths[harness.state().focused_path.unwrap()].clone();
    assert_eq!(active.len(), 6);
    assert!(active.iter().all(|step| step.active));

    harness
        .get_by_label("Include inactive relationships")
        .click();
    harness.run_ok();
    assert_eq!(
        harness.state().paths[harness.state().focused_path.unwrap()],
        active
    );
    open_long_paths(&mut harness);
    assert_eq!(hop_counts(&harness), [6, 6, 5, 5, 5, 4, 4, 4, 4, 3]);
    harness
        .get_by_role(Role::ListBox)
        .get_by_label("Next")
        .click();
    harness.run_ok();
    let deadline = Instant::now() + Duration::from_secs(15);
    while hop_counts(&harness).is_empty() {
        assert!(Instant::now() < deadline, "timed out waiting for page two");
        std::thread::sleep(Duration::from_millis(5));
        harness.step();
    }
    assert_eq!(hop_counts(&harness), [3, 3, 3, 3]);
    let menu = harness.get_by_role(Role::ListBox);
    menu.get_by_label("Page 2");
    assert!(menu.get_by_label("Next").accesskit_node().is_disabled());
    menu.get_by_label("Previous").click();
    harness.run_ok();
    harness
        .get_by_role(Role::ListBox)
        .get_by_label("Region → Sales · 6 hops · 'Country'[OriginalRegionKey] · inactive")
        .click();
    harness.run_ok();
    assert_eq!(
        harness.state().paths[harness.state().focused_path.unwrap()],
        expected
    );
    harness
        .get_by_role_and_label(Role::Button, &inactive_step)
        .click();
    harness.run_ok();
    harness.get_by_label("'Region'[Key] → 'Country'[OriginalRegionKey]");

    harness.get_by_label("List").click();
    harness.run_ok();
    harness.get_by_label("'Region'[Key] → 'Country'[OriginalRegionKey]");
    for step in &expected {
        harness.get_by_role_and_label(Role::Button, &step.to_string());
    }
    wait_for(&mut harness, "Show more paths");
    harness.get_by_label("Show more paths").click();
    harness.run_ok();
    wait_for(&mut harness, &format!("{} paths", query.paths().count()));
    assert_eq!(
        harness
            .state()
            .paths
            .iter()
            .filter(|p| **p == expected)
            .count(),
        1,
        "loading the remaining paths duplicated the chosen route"
    );
    harness
        .get_by_label("Include inactive relationships")
        .click();
    harness.run_ok();
    wait_for(&mut harness, "Show more paths");
    assert!(
        harness
            .query_by_role_and_label(Role::Button, &inactive_step)
            .is_none()
    );
    assert!(harness.query_by_label("Relationship details").is_none());
    open_long_paths(&mut harness);
    assert!(
        harness
            .get_by_role(Role::ListBox)
            .query_by_label_contains("OriginalRegionKey")
            .is_none()
    );
}
