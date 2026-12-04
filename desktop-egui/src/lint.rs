//! Lint can run directly from setup, including for a standalone report. Each
//! worker owns its result channel so replacing a request discards late results.
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use eframe::egui;
use ripbi_app::lint::{
    self, DuplicateGroup, Finding, IgnoreScope, LintOutcome, LintRequest, LintSession, Profile,
    RuleFilter, Severity,
};

use crate::{App, Tab, Tone, hue};

mod artifacts;
mod header;
use artifacts::{ArtifactFilter, Kind};

const STARTER_PACK: &str = r#"version: 1
rules:
  - id: TEAM_REPORT_PAGE_BUDGET
    title: Review reports with more than 12 pages
    scope: report
    severity: warning
    when: { field: desktop_page_count, gt: 12 }
    message: "Review whether the report can be split."
"#;

#[derive(Default, Copy, Clone, PartialEq, Eq)]
enum Section {
    #[default]
    Findings,
    Rules,
    Exceptions,
    Coverage,
}

type WorkerResult = Result<(Arc<LintSession>, LintOutcome), String>;

#[derive(Default)]
pub(super) struct View {
    /// The selection used for the last requested evaluation.
    request: Option<LintRequest>,
    session: Option<Arc<LintSession>>,
    result: Option<LintOutcome>,
    job: Option<Receiver<WorkerResult>>,
    stale: bool,
    show_suppressed: bool,
    no_user_config: bool,
    strict: bool,
    fail_on: Option<Severity>,
    section: Section,
    artifact_filter: ArtifactFilter,
    rule_filter: RuleFilter,
    message: Option<Result<String, String>>,
}

impl App {
    fn lint_target(&self) -> Option<&Path> {
        self.model.as_deref().or_else(|| {
            self.analysis
                .as_ref()
                .map(|analysis| analysis.deps.cwd.as_path())
        })
    }

    pub(super) fn sync_lint_inputs(&mut self) {
        if let Some(request) = &self.lint.request
            && (request.path.as_deref() != self.lint_target() || request.reports != self.reports)
        {
            self.lint.invalidate();
            // A report selection can change which local model lint resolves.
            self.path_job = None;
            self.model_paths = None;
        }
    }

    pub(super) fn open_lint(&mut self, ctx: &egui::Context) {
        let Some(target) = self.lint_target() else {
            return;
        };
        let request = LintRequest {
            cwd: if target.is_dir() {
                target
            } else {
                target.parent().unwrap_or(target)
            }
            .into(),
            path: Some(target.to_owned()),
            reports: self.reports.clone(),
            stats_from: self.scan_options.stats_from.clone(),
            no_input: true,
            no_user_config: self.lint.no_user_config,
            strict: self.lint.strict,
            fail_on: self.lint.fail_on,
            show_suppressed: self.lint.show_suppressed,
            ..Default::default()
        };
        self.tab = Tab::Lint;
        self.editing_inputs = false;
        self.lint.message = None;
        self.lint.start(ctx, request, None);
    }

    pub(super) fn lint_workspace(&mut self, ui: &mut egui::Ui) {
        if self.lint.request.is_none() && !self.lint.stale {
            self.open_lint(ui.ctx());
        }
        self.lint_header(ui);
        self.lint.ui(ui);
    }
}

impl View {
    /// The local semantic model identified by the current lint inputs, if any.
    pub(super) fn resolved_model(&self) -> Option<&Path> {
        self.result
            .as_ref()
            .filter(|_| !self.stale)
            .and_then(|result| result.model.as_deref())
    }

    fn invalidate(&mut self) {
        self.job = None;
        self.session = None;
        self.request = None;
        self.stale = true;
        self.message = None;
    }

    fn start(
        &mut self,
        ctx: &egui::Context,
        request: LintRequest,
        session: Option<Arc<LintSession>>,
    ) {
        let (send, receive) = channel();
        let ctx = ctx.clone();
        self.request = Some(request.clone());
        self.stale = self.result.is_some();
        self.job = Some(receive);
        std::thread::spawn(move || {
            let evaluated = (|| {
                let session = match session {
                    Some(session) => session,
                    None => Arc::new(lint::load(&request, &mut ())?),
                };
                let result = session.evaluate(&request)?;
                Ok((session, result))
            })()
            .map_err(|error: ripbi_app::ScanError| error.to_string());
            let _ = send.send(evaluated);
            ctx.request_repaint();
        });
    }

    pub(super) fn poll(&mut self) {
        let Some(job) = &self.job else { return };
        match job.try_recv() {
            Ok(Ok((session, result))) => {
                self.artifact_filter.retain_inputs(&result);
                self.session = Some(session);
                self.result = Some(result);
                self.stale = false;
            }
            Ok(Err(message)) => self.message = Some(Err(message)),
            Err(TryRecvError::Disconnected) => {
                self.message = Some(Err("Lint worker stopped unexpectedly.".to_owned()));
            }
            Err(TryRecvError::Empty) => return,
        }
        self.job = None;
    }

    fn ui(&mut self, ui: &mut egui::Ui) {
        if let Some(message) = &self.message {
            match message {
                Ok(message) => ui.label(message),
                Err(message) => ui.colored_label(hue(ui, Tone::Bad), message),
            };
        }
        let Some(result) = &self.result else { return };
        header::summary(ui, result, &mut self.section, &self.artifact_filter);
        ui.add_space(8.0);
        ui.separator();
        let was_showing_suppressed = self.show_suppressed;
        let changed_filter = header::navigation(
            ui,
            &mut self.section,
            result,
            &mut self.artifact_filter,
            &mut self.show_suppressed,
            self.job.is_none() && !self.stale,
        );
        let Some(request) = &self.request else { return };
        let refresh = (was_showing_suppressed != self.show_suppressed).then_some(Action::Refresh);
        let mut scroll = egui::ScrollArea::vertical().id_salt(match self.section {
            Section::Findings => "lint-findings",
            Section::Coverage => "lint-coverage",
            _ => "lint-output",
        });
        if changed_filter {
            scroll = scroll.vertical_scroll_offset(0.0);
        }
        if self.section == Section::Rules {
            scroll = scroll.id_salt("lint-rules").auto_shrink([false, true]);
            if rule_filters(ui, &mut self.rule_filter) {
                scroll = scroll.vertical_scroll_offset(0.0);
            }
        }
        let action = ui
            .add_enabled_ui(self.job.is_none() && !self.stale, |ui| {
                scroll
                    .show(ui, |ui| match self.section {
                        Section::Findings => findings(ui, result, request, &self.artifact_filter),
                        Section::Rules => rules(ui, result, request, &self.rule_filter),
                        Section::Exceptions => exceptions(ui, result),
                        Section::Coverage => {
                            coverage(ui, result, &self.artifact_filter);
                            None
                        }
                    })
                    .inner
            })
            .inner;
        if let Some(action) = refresh.or(action) {
            self.apply(ui.ctx(), action);
        }
    }

    fn apply(&mut self, ctx: &egui::Context, action: Action) {
        if let Some(mut request) = self.request.clone() {
            request.show_suppressed = self.show_suppressed;
            request.no_user_config = self.no_user_config;
            request.strict = self.strict;
            request.fail_on = self.fail_on;
            let edit = match action {
                Action::Refresh => Ok(None),
                Action::Profile(profile) => lint::set_profile(&request, profile).map(Some),
                Action::VisualBudget(id, max) => {
                    lint::set_visual_budget(&request, &id, max).map(Some)
                }
                Action::Ignore(id, scope, value) => {
                    lint::set_ignore(&request, &id, &scope, value).map(Some)
                }
                Action::AddPack(path) => lint::add_pack(&request, &path).map(Some),
                Action::RuleOptions {
                    id,
                    enabled,
                    severity,
                    max_pages,
                } => lint::set_rule_options(&request, &id, enabled, severity, max_pages).map(Some),
            };
            match edit {
                Ok(path) => {
                    self.message = path.map(|path| Ok(format!("Saved {}", path.display())));
                    self.start(ctx, request, self.session.clone());
                }
                Err(error) => self.message = Some(Err(error.to_string())),
            }
        }
    }
}

enum Action {
    Refresh,
    Profile(Profile),
    VisualBudget(String, u64),
    Ignore(String, IgnoreScope, bool),
    AddPack(PathBuf),
    RuleOptions {
        id: String,
        enabled: Option<bool>,
        severity: Option<Severity>,
        max_pages: Option<u64>,
    },
}

fn ignore_menu(
    ui: &mut egui::Ui,
    request: &LintRequest,
    id: &str,
    model: Option<&Path>,
    action: &mut Option<Action>,
) {
    ui.menu_button("Ignore rule", |ui| {
        let options = [
            (
                "Ignore for this model",
                model.map(|p| IgnoreScope::Model(p.into())),
            ),
            ("Ignore for this project", Some(IgnoreScope::Project)),
            ("Ignore for me", Some(IgnoreScope::User)),
        ];
        for (text, scope) in options {
            let Some(scope) = scope else { continue };
            let enabled = scope != IgnoreScope::User || !request.no_user_config;
            if ui
                .add_enabled(enabled, egui::Button::new(text))
                .on_disabled_hover_text("Personal settings are skipped for this run.")
                .on_hover_ui(|ui| {
                    if let Ok(path) = lint::config_path(request, &scope) {
                        ui.label(path.display().to_string());
                    }
                })
                .clicked()
            {
                *action = Some(Action::Ignore(id.into(), scope, true));
                ui.close();
            }
        }
    });
}

fn findings(
    ui: &mut egui::Ui,
    result: &LintOutcome,
    request: &LintRequest,
    filter: &ArtifactFilter,
) -> Option<Action> {
    let mut action = None;
    let mut displayed = result.display_findings();
    let rules: HashMap<_, _> = result
        .rules
        .iter()
        .map(|rule| (rule.id.as_str(), rule))
        .collect();
    let duplicate_rows: HashMap<_, _> = result
        .findings
        .iter()
        .filter(|finding| finding.duplicate_group.is_some())
        .map(|finding| {
            (
                (finding.artifact.as_path(), finding.owner.as_str()),
                finding,
            )
        })
        .collect();
    if !filter.is_all() {
        displayed.retain(|(path, finding)| {
            let scope = rules
                .get(finding.rule_id.as_str())
                .map_or("", |rule| rule.scope.as_str());
            // A PBIX can contribute a model and a report at the same path.
            let kind = if model_for_scope(result, scope) == Some(*path) {
                Kind::Model
            } else {
                Kind::Report
            };
            filter.includes(kind, path)
        });
        // A shared DAX expression has one card but each included measure counts as a finding.
        let visible: usize = displayed
            .iter()
            .map(|(_, f)| {
                f.duplicate_group
                    .and_then(|i| result.duplicate_groups.get(i))
                    .map_or(1, |group| {
                        group
                            .members
                            .iter()
                            .filter(|m| {
                                duplicate_rows
                                    .contains_key(&(m.artifact.as_path(), m.owner.as_str()))
                            })
                            .count()
                    })
            })
            .sum();
        let total = result.findings.len();
        let noun = if total == 1 { "finding" } else { "findings" };
        ui.weak(format!("Showing {visible} of {total} {noun}"));
    }
    if displayed.is_empty() {
        ui.label(if filter.is_all() {
            "No findings to display."
        } else {
            "No findings to display for this selection."
        });
        return action;
    }
    for artifact in displayed.chunk_by(|a, b| a.0 == b.0) {
        let path = artifact[0].0;
        let kind = match (
            result.model.as_deref() == Some(path) && filter.includes(Kind::Model, path),
            result.reports.iter().any(|report| report == path)
                && filter.includes(Kind::Report, path),
        ) {
            (true, true) => "Model and report",
            (true, false) => Kind::Model.label(),
            _ => Kind::Report.label(),
        };
        ui.add_space(10.0);
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new(artifact_name(path)).size(18.0).strong())
                .on_hover_text(display_path(path));
            ui.weak(kind);
        });
        for group in artifact.chunk_by(|a, b| a.1.rule_id == b.1.rule_id) {
            let first = group[0].1;
            let rule = rules.get(first.rule_id.as_str());
            let title = rule.map_or(first.message.as_str(), |r| r.title.as_str());
            let scope = rule.map_or("", |r| r.scope.as_str());
            let model = model_for_scope(result, scope);
            let scope_label = scope_label(scope);
            ui.add_space(3.0);
            ui.push_id((path, &first.rule_id), |ui| {
                crate::card(ui, |ui| {
                    finding_header(ui, first, title, request, model, &mut action);
                    ui.add_space(3.0);
                    let show_evidence = |ui: &mut egui::Ui, finding: &Finding| {
                        if let Some(evidence) = finding
                            .duplicate_group
                            .and_then(|index| result.duplicate_groups.get(index))
                        {
                            ui.push_id((&finding.artifact, &finding.owner), |ui| {
                                duplicate_evidence(ui, evidence, &duplicate_rows);
                            });
                        } else {
                            finding_owner(ui, finding, &scope_label);
                        }
                    };
                    let (preview, remaining) = group.split_at(group.len().min(3));
                    for &(_, finding) in preview {
                        show_evidence(ui, finding);
                    }
                    if !remaining.is_empty() {
                        let more = match (first.duplicate_group.is_some(), remaining.len()) {
                            (true, 1) => "more shared expression",
                            (true, _) => "more shared expressions",
                            (false, 1) => "more affected object",
                            (false, _) => "more affected objects",
                        };
                        ui.collapsing(format!("{} {more}", remaining.len()), |ui| {
                            for &(_, finding) in remaining {
                                show_evidence(ui, finding);
                            }
                        });
                    }
                });
            });
        }
    }
    action
}

fn finding_header(
    ui: &mut egui::Ui,
    finding: &Finding,
    title: &str,
    request: &LintRequest,
    model: Option<&Path>,
    action: &mut Option<Action>,
) {
    ui.horizontal_top(|ui| {
        let width = (ui.available_width() - 90.0).max(100.0);
        ui.allocate_ui(egui::vec2(width, 0.0), |ui| {
            ui.set_width(width);
            ui.horizontal_wrapped(|ui| {
                severity_badge(ui, finding.severity);
                ui.label(egui::RichText::new(title).size(16.0).strong());
            });
        });
        ignore_menu(ui, request, &finding.rule_id, model, action);
    });
    ui.label(&finding.message);
    if let Some(size) = finding.reclaimable {
        ui.label(format!("Potential saving if removed: {size}"));
    }
}

fn duplicate_evidence(
    ui: &mut egui::Ui,
    group: &DuplicateGroup,
    findings: &HashMap<(&Path, &str), &Finding>,
) {
    for member in &group.members {
        let finding = findings.get(&(member.artifact.as_path(), member.owner.as_str()));
        ui.horizontal_wrapped(|ui| {
            ui.strong(&member.owner);
            ui.weak(format!("in {}", crate::file_name(&member.artifact)))
                .on_hover_text(display_path(&member.artifact));
            if finding.is_none_or(|f| !f.suppressions.is_empty()) {
                ui.weak("Suppressed");
            }
        });
    }
    ui.collapsing("Shared DAX", |ui| {
        ui.monospace(&group.expression);
    });
    ui.collapsing("Details", |ui| {
        for member in &group.members {
            if let Some(finding) = findings.get(&(member.artifact.as_path(), member.owner.as_str()))
            {
                ui.push_id((&member.artifact, &member.owner), |ui| {
                    finding_details(ui, finding);
                });
            }
        }
    });
}

fn severity_badge(ui: &mut egui::Ui, severity: Severity) {
    let (level, tone) = match severity {
        Severity::Error => ("Error", Tone::Bad),
        Severity::Warning => ("Warning", Tone::Warn),
        Severity::Info => ("Info", Tone::Plain),
    };
    let color = hue(ui, tone);
    egui::Frame::new()
        .fill(color.gamma_multiply(0.13))
        .inner_margin(egui::Margin::symmetric(6, 2))
        .corner_radius(4)
        .show(ui, |ui| {
            ui.label(egui::RichText::new(level).small().color(color).strong());
        });
}

fn finding_owner(ui: &mut egui::Ui, finding: &Finding, scope: &str) {
    ui.push_id(&finding.owner, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.weak(scope);
            ui.strong(if scope == "Report" && finding.label == "report" {
                artifact_name(&finding.artifact)
            } else {
                &finding.label
            });
            if !finding.suppressions.is_empty() {
                ui.weak("Suppressed");
            }
        });
        ui.collapsing("Details", |ui| finding_details(ui, finding));
    });
}

/// Configuration paths often use forward slashes even on Windows.
fn display_path(path: &Path) -> String {
    let text = path.display().to_string();
    if cfg!(windows) {
        text.replace('/', r"\")
    } else {
        text
    }
}

/// The item name is enough for the overview. Exact paths live in each finding.
fn artifact_name(path: &Path) -> &str {
    let item = if path.ends_with("definition") {
        path.parent().unwrap_or(path)
    } else {
        path
    };
    if item
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("Report"))
        && let Some(stem) = item.file_stem().and_then(|s| s.to_str())
    {
        return stem;
    }
    crate::model_display_name(item)
}

fn scope_label(scope: &str) -> String {
    let mut name = scope
        .rsplit('.')
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or("object")
        .replace('_', " ");
    if let Some(first) = name.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    name
}

fn model_for_scope<'a>(result: &'a LintOutcome, scope: &str) -> Option<&'a Path> {
    result
        .model
        .as_deref()
        .filter(|_| scope == "model" || scope.starts_with("model."))
}

fn finding_details(ui: &mut egui::Ui, finding: &Finding) {
    egui::Grid::new("evidence")
        .num_columns(2)
        .max_col_width((ui.available_width() - 115.0).max(85.0))
        .show(ui, |ui| {
            ui.label("Rule ID");
            ui.monospace(&finding.rule_id);
            ui.end_row();
            ui.label("Object ID");
            ui.monospace(&finding.owner);
            ui.end_row();
            ui.label("Artifact");
            ui.label(display_path(&finding.artifact));
            ui.end_row();
            ui.label("Source file");
            ui.label(display_path(&finding.location.path));
            ui.end_row();
            if let Some(line) = finding.location.line {
                ui.label("Line");
                ui.monospace(line.to_string());
                ui.end_row();
            }
            if let Some(member) = &finding.location.member {
                ui.label("Archive member");
                ui.monospace(member);
                ui.end_row();
            }
            if let Some(pointer) = &finding.location.pointer {
                ui.label("JSON pointer");
                ui.monospace(pointer);
                ui.end_row();
            }
            for source in &finding.suppressions {
                ui.label("Suppressed by");
                ui.label(source);
                ui.end_row();
            }
        });
}

fn rule_filters(ui: &mut egui::Ui, filter: &mut RuleFilter) -> bool {
    ui.horizontal_wrapped(|ui| {
        let search = ui
            .add(
                egui::TextEdit::singleline(&mut filter.search)
                    .hint_text("Search rules")
                    .desired_width(200.0),
            )
            .on_hover_text("Search by rule ID, title, scope or source");
        ui.ctx()
            .accesskit_node_builder(search.id, |node| node.set_label("Search rules"));
        let severity_changed = rule_filter_picker(
            ui,
            "Rule severity",
            &mut filter.severity,
            &[
                (None, "All severities"),
                (Some(Severity::Error), "Error"),
                (Some(Severity::Warning), "Warning"),
                (Some(Severity::Info), "Info"),
            ],
        );
        let status_changed = rule_filter_picker(
            ui,
            "Rule status",
            &mut filter.enabled,
            &[
                (None, "All statuses"),
                (Some(true), "Enabled"),
                (Some(false), "Disabled"),
            ],
        );
        let active =
            !filter.search.is_empty() || filter.severity.is_some() || filter.enabled.is_some();
        if ui
            .add_enabled(active, egui::Button::new("Clear filters"))
            .clicked()
        {
            *filter = RuleFilter::default();
            return true;
        }
        search.changed() || severity_changed || status_changed
    })
    .inner
}

fn rule_filter_picker<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    label: &str,
    selected: &mut Option<T>,
    choices: &[(Option<T>, &str)],
) -> bool {
    let previous = *selected;
    let text = choices
        .iter()
        .find(|(value, _)| value == selected)
        .map(|(_, text)| *text);
    let picker = egui::ComboBox::from_id_salt(label)
        .selected_text(text.unwrap_or_default())
        .show_ui(ui, |ui| {
            for &(value, name) in choices {
                ui.selectable_value(selected, value, name);
            }
        });
    ui.ctx()
        .accesskit_node_builder(picker.response.id, |node| node.set_label(label));
    previous != *selected
}

fn rules(
    ui: &mut egui::Ui,
    result: &LintOutcome,
    request: &LintRequest,
    filter: &RuleFilter,
) -> Option<Action> {
    let mut action = None;
    ui.collapsing("Why Essential?", |ui| essential_guide(ui, result));
    ui.horizontal_wrapped(|ui| {
        if ui.button("Add rule pack…").clicked()
            && let Some(path) = rfd::FileDialog::new()
                .set_title("Select a lint pack or Tabular Editor BPARules.json")
                .add_filter("YAML or JSON", &["yaml", "yml", "json"])
                .pick_file()
        {
            action = Some(Action::AddPack(path));
        }
        if ui.button("Copy starter YAML").clicked() {
            ui.ctx().copy_text(STARTER_PACK.to_owned());
        }
    });
    for path in &result.packs {
        ui.label(path.display().to_string());
    }
    if result.rules.is_empty() {
        ui.label("No rules are configured.");
        return action;
    }
    let matches: Vec<_> = result
        .rules
        .iter()
        .filter(|rule| filter.matches(rule))
        .collect();
    if matches.is_empty() {
        ui.label("No rules match these filters.");
        return action;
    }
    ui.weak(format!(
        "Showing {} of {} rules",
        matches.len(),
        result.rules.len()
    ));
    let mut previous_severity = None;
    for rule in matches {
        if previous_severity != Some(rule.severity) {
            ui.add_space(4.0);
            severity_badge(ui, rule.severity);
            previous_severity = Some(rule.severity);
        }
        ui.push_id(&rule.id, |ui| {
            ui.collapsing(&rule.title, |ui| {
                ui.label(format!(
                    "{} · {} · {}",
                    rule.id,
                    rule.bpa_scope.as_deref().unwrap_or(&rule.scope),
                    rule.source
                ));
                if let Some(category) = &rule.category {
                    ui.label(category);
                }
                if let Some(reason) = &rule.skipped_reason {
                    ui.label(format!("Skipped: {reason}"));
                }
                ui.horizontal_wrapped(|ui| {
                    let mut enabled = rule.enabled;
                    if ui.checkbox(&mut enabled, "Enabled").changed() {
                        action = Some(Action::RuleOptions {
                            id: rule.id.clone(),
                            enabled: Some(enabled),
                            severity: None,
                            max_pages: None,
                        });
                    }
                    ui.menu_button(format!("Severity: {}", rule.severity), |ui| {
                        for severity in [Severity::Error, Severity::Warning, Severity::Info] {
                            if ui.button(severity.to_string()).clicked() {
                                action = Some(Action::RuleOptions {
                                    id: rule.id.clone(),
                                    enabled: None,
                                    severity: Some(severity),
                                    max_pages: None,
                                });
                                ui.close();
                            }
                        }
                    });
                    if let Some(max) = rule.max_pages
                        && let Some(value) = budget_editor(ui, "Maximum pages", max)
                    {
                        action = Some(Action::RuleOptions {
                            id: rule.id.clone(),
                            enabled: None,
                            severity: None,
                            max_pages: Some(value),
                        });
                    }
                    if let Some(max) = rule.max_visuals
                        && let Some(value) = budget_editor(ui, "Maximum visible visuals", max)
                    {
                        action = Some(Action::VisualBudget(rule.id.clone(), value));
                    }
                    let model = model_for_scope(result, &rule.scope);
                    ignore_menu(ui, request, &rule.id, model, &mut action);
                });
            });
        });
    }
    action
}

/// Display the guide's selection criteria and rule tables in the offline app.
fn essential_guide(ui: &mut egui::Ui, result: &LintOutcome) {
    let guide = include_str!("../../crates/ripbi-cli/docs/lint.md");
    let Some((_, section)) = guide.split_once("### Why these rules are Essential") else {
        return;
    };
    let section = section
        .split_once("\n#")
        .map_or(section, |(section, _)| section);
    let mut groups = section.split("\n**");
    if let Some(summary) = groups.next() {
        ui.label(summary.trim());
    }
    for group in groups {
        let Some((heading, table)) = group.split_once("**") else {
            continue;
        };
        ui.collapsing(heading, |ui| {
            for line in table.lines() {
                let Some((id, reason)) = line
                    .strip_prefix("| `")
                    .and_then(|row| row.split_once("` | "))
                else {
                    continue;
                };
                let title = result
                    .rules
                    .iter()
                    .find(|r| r.id == id)
                    .map_or(id, |r| r.title.as_str());
                ui.strong(title).on_hover_text(id);
                ui.label(reason.trim_end_matches(" |").replace('`', ""));
                ui.add_space(4.0);
            }
        });
    }
}

fn budget_editor(ui: &mut egui::Ui, label: &str, current: u64) -> Option<u64> {
    let id = ui.make_persistent_id((label, current));
    let mut value = ui.data_mut(|d| d.get_temp::<u64>(id)).unwrap_or(current);
    ui.label(label);
    if ui.add(egui::DragValue::new(&mut value)).changed() {
        ui.data_mut(|d| d.insert_temp(id, value));
    }
    if ui
        .add_enabled(value != current, egui::Button::new("Save limit"))
        .clicked()
    {
        ui.data_mut(|d| d.remove::<u64>(id));
        Some(value)
    } else {
        None
    }
}

fn exceptions(ui: &mut egui::Ui, result: &LintOutcome) -> Option<Action> {
    let mut action = None;
    if result.ignores.is_empty() {
        ui.label("No saved rule exceptions for these inputs.");
    }
    for setting in &result.ignores {
        ui.horizontal_wrapped(|ui| {
            ui.strong(&setting.rule_id);
            match &setting.scope {
                IgnoreScope::User => ui.label("Personal"),
                IgnoreScope::Project => ui.label("Project"),
                IgnoreScope::Model(path) => ui.label(format!("Model {}", path.display())),
            };
            ui.label(setting.path.display().to_string());
            if ui.button("Remove exception").clicked() {
                action = Some(Action::Ignore(
                    setting.rule_id.clone(),
                    setting.scope.clone(),
                    false,
                ));
            }
        });
    }
    action
}

fn coverage(ui: &mut egui::Ui, result: &LintOutcome, filter: &ArtifactFilter) {
    let mut rows = result
        .coverage
        .iter()
        .filter(|row| {
            let kind = if row.artifact_kind == "semantic_model" {
                Kind::Model
            } else {
                Kind::Report
            };
            filter.includes(kind, &row.artifact)
        })
        .peekable();
    if rows.peek().is_none() {
        ui.weak("No coverage entries for this selection.");
    }
    for row in rows {
        ui.label(format!(
            "{} ({}) · {} · {:?} · {} checked · {} unknown",
            display_path(&row.artifact),
            row.artifact_kind,
            row.rule_id,
            row.status,
            row.checked,
            row.unknown
        ));
        if let Some(reason) = &row.reason {
            ui.weak(reason);
        }
    }
    for notice in &result.notices {
        let path = Path::new(&notice.path);
        let model = result.model.iter().map(|p| (Kind::Model, p));
        let reports = result.reports.iter().map(|p| (Kind::Report, p));
        let mut owners = model
            .chain(reports)
            .filter(|(_, p)| path.starts_with(p))
            .peekable();
        // A parser notice outside every input belongs to the project as a whole.
        if owners.peek().is_none() || owners.any(|(kind, p)| filter.includes(kind, p)) {
            ui.label(format!("{} · {}", notice.path, notice.detail));
        }
    }
}

#[derive(Clone, Copy)]
enum Export {
    Json,
    Sarif,
}

impl Export {
    fn extension(self) -> &'static str {
        match self {
            Self::Json => "json",
            Self::Sarif => "sarif",
        }
    }
}

fn export(result: &LintOutcome, format: Export, path: &Path) -> Result<String, String> {
    let mut data = Vec::new();
    match format {
        Export::Json => result.write_json(&mut data),
        Export::Sarif => result.write_sarif(&mut data),
    }
    .map_err(|e| e.to_string())?;
    std::fs::write(path, data).map_err(|e| e.to_string())?;
    Ok(format!("Exported to {}", path.display()))
}

#[cfg(test)]
mod tests;
