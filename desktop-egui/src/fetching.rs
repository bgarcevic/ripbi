//! Desktop adapter over `ripbi_app::fetch`: the flow `ripbi fetch --scan`
//! runs, on a worker thread. The fetch's questions (which workspace, which
//! model, fetch an incomplete set?) arrive as [`Event`]s and block the worker
//! until the UI sends an [`Answer`].

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, atomic::AtomicBool};
use std::time::Duration;

use eframe::egui;
use ripbi_app::ScanError;
use ripbi_app::fetch::{self, AuthMode, FetchOutcome, FetchRequest, Observer, ReportStatus};
use ripbi_service::Service;
use ripbi_service::desktop_auth::Session;
use ripbi_service::downstream::{Access, Downstream, ModelRef, ReportRef, Verification};
use ripbi_service::http::UreqTransport;

use crate::analysis::{self, Analysis};

/// One request's budget, as the CLI's.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(120);

/// What the fetch form asks for.
#[derive(Clone)]
pub struct Form {
    pub link: String,
    pub workspace: String,
    pub model: String,
    /// The folder the project folder goes into.
    pub parent: Option<PathBuf>,
    /// An explicitly selected alternative to interactive browser sign-in.
    pub auth: Option<AuthMode>,
    pub session: Option<Session>,
    pub verify: bool,
    pub include_downstream: bool,
    pub inventory: bool,
    pub inventory_workspaces: String,
    pub force: bool,
}

impl Default for Form {
    fn default() -> Self {
        Self {
            link: String::new(),
            workspace: String::new(),
            model: String::new(),
            parent: default_parent(),
            auth: None,
            session: None,
            verify: false,
            include_downstream: false,
            inventory: false,
            inventory_workspaces: String::new(),
            force: false,
        }
    }
}

impl Form {
    pub fn can_request(&self) -> bool {
        self.session.is_some() || self.auth.is_some()
    }
}

/// `~/Documents/ripbi`, where it can be found.
fn default_parent() -> Option<PathBuf> {
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"))?;
    Some(PathBuf::from(home).join("Documents").join("ripbi"))
}

/// A forecast line and how it reads.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Plain,
    Good,
    Warn,
    Bad,
}

/// The model and report definitions the user reviewed before starting a fetch.
#[derive(Clone)]
pub struct Preview {
    pub model: ModelRef,
    pub model_access: Access,
    pub reports: Vec<ReportRef>,
    pub notes: Vec<String>,
    tenant: Option<String>,
    form: Form,
}

impl Preview {
    /// Destination and overwrite policy affect writing the project, not discovery.
    pub fn matches(&self, form: &Form) -> bool {
        let same_session = match (&self.form.session, &form.session) {
            (Some(reviewed), Some(current)) => reviewed.same_session(current),
            (None, None) => true,
            _ => false,
        };
        same_session
            && self.form.auth == form.auth
            && self.form.verify == form.verify
            && self.form.include_downstream == form.include_downstream
            && self.form.inventory == form.inventory
            && self.form.inventory_workspaces == form.inventory_workspaces
            && self.form.workspace.trim() == form.workspace.trim()
            && self.form.model.trim() == form.model.trim()
            && self.form.link.trim() == form.link.trim()
    }

    fn same_scope(&self, other: &Self) -> bool {
        if self.tenant != other.tenant
            || self.model != other.model
            || self.model_access != other.model_access
            || self.reports.len() != other.reports.len()
            || ((self.form.include_downstream || self.form.inventory) && self.notes != other.notes)
        {
            return false;
        }
        let by_id: BTreeMap<_, _> = self
            .reports
            .iter()
            .map(|r| ((&r.workspace_id, &r.id), r))
            .collect();
        other
            .reports
            .iter()
            .all(|r| by_id.get(&(&r.workspace_id, &r.id)) == Some(&r))
    }
}

pub(super) fn service(form: &Form) -> Result<Service, String> {
    let env = |name: &str| std::env::var(name).ok().filter(|value| !value.is_empty());
    let tokens: Box<dyn ripbi_service::auth::TokenSource> = match (&form.session, form.auth) {
        (Some(session), _) => Box::new(session.clone()),
        (None, Some(mode)) => fetch::token_source(mode, &env).map_err(|error| error.to_string())?,
        (None, None) => return Err("Sign in with Microsoft to access your tenant.".into()),
    };
    Ok(Service::new(
        Box::new(UreqTransport::new(REQUEST_TIMEOUT)),
        tokens,
    ))
}

/// Worker → UI.
pub enum Event {
    Status(String),
    Forecast(Box<Preview>),
    /// Answer with [`Answer::Pick`].
    Pick {
        title: String,
        prompt: String,
        labels: Vec<String>,
    },
    /// Answer with [`Answer::Confirm`].
    ConfirmIncomplete {
        unreadable: usize,
        total: usize,
    },
    Done(Result<Box<Fetched>, String>),
}

/// UI → worker.
pub enum Answer {
    Pick(usize),
    Confirm,
    Cancel,
}

/// A fetched project and its analysis.
pub struct Fetched {
    /// The project folder.
    pub root: PathBuf,
    /// The fetched model folder, for re-analysis from the local tab.
    pub model: Option<PathBuf>,
    /// Closing notes: what was written, what is missing.
    pub summary: Vec<(Tone, String)>,
    /// `None` on a dry run.
    pub analysis: Option<Analysis>,
}

/// Runs the whole fetch and its scan; every outcome ends in [`Event::Done`].
pub fn run(
    form: &Form,
    reviewed: Option<&Preview>,
    events: &Sender<Event>,
    answers: &Receiver<Answer>,
    ctx: &egui::Context,
    cancelled: Arc<AtomicBool>,
) {
    let mut observer = GuiObserver {
        events,
        answers,
        ctx,
        form,
        reviewed,
        tenant: None,
    };
    let done = fetch_and_scan(&mut observer, cancelled).map(Box::new);
    _ = events.send(Event::Done(done));
    ctx.request_repaint();
}

fn fetch_and_scan(
    observer: &mut GuiObserver<'_>,
    cancelled: Arc<AtomicBool>,
) -> Result<Fetched, String> {
    let form = observer.form;
    let reviewed = observer.reviewed;
    if reviewed.is_some_and(|preview| !preview.matches(form)) {
        return Err("The model selection changed. Preview the reports again.".into());
    }
    let parent = match &form.parent {
        Some(parent) => parent.clone(),
        None if reviewed.is_none() => PathBuf::from("."),
        None => return Err("Choose a folder for the downloaded project.".into()),
    };
    let field = |text: &str| Some(text.trim().to_owned()).filter(|text| !text.is_empty());
    // Resolve the reviewed model by ID even if the original input was a name,
    // a report link, or an interactive choice.
    let link = match reviewed {
        Some(preview) => Some(format!(
            "https://app.powerbi.com/groups/{}/datasets/{}",
            preview.model.workspace_id, preview.model.id
        )),
        None => field(&form.link),
    };
    let request = FetchRequest {
        cwd: parent.clone(),
        workspace: link.is_none().then(|| field(&form.workspace)).flatten(),
        model_name: link.is_none().then(|| field(&form.model)).flatten(),
        link,
        out: None,
        verify: form.verify,
        include_downstream: form.include_downstream,
        inventory: form.inventory,
        inventory_workspaces: if form.inventory {
            form.inventory_workspaces
                .lines()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect()
        } else {
            Vec::new()
        },
        dry_run: reviewed.is_none(),
        allow_incomplete: false,
        force: form.force,
        interactive: true,
    };
    let service = service(form)?.with_cancellation(Arc::clone(&cancelled));
    observer.status("Signing in…");
    let outcome = fetch::run(&request, &service, observer).map_err(|error| error.to_string())?;
    let FetchOutcome::Written {
        root,
        written,
        refused,
    } = outcome
    else {
        return Ok(Fetched {
            root: parent,
            model: None,
            summary: Vec::new(),
            analysis: None,
        });
    };

    let manifest = &written.manifest;
    let downloaded = manifest
        .reports
        .iter()
        .filter(|report| report.status == ReportStatus::Downloaded)
        .count();
    let mut summary = vec![(
        Tone::Good,
        format!(
            "Fetched {} and {} into {}",
            manifest.model.name,
            count(downloaded, "report", "reports"),
            root.display()
        ),
    )];
    for report in manifest
        .reports
        .iter()
        .filter(|report| report.http_status.is_some() || report.status == ReportStatus::Failed)
    {
        let why = report
            .error
            .clone()
            .unwrap_or_else(|| "not readable (HTTP 404: item-level permissions)".into());
        summary.push((
            Tone::Warn,
            format!("'{}' in '{}': {why}", report.name, report.workspace_name),
        ));
    }
    let missing = manifest.unreadable_count();
    if missing > 0 {
        summary.push((
            Tone::Warn,
            format!(
                "{} missing — objects only they use will show as unused.",
                count(missing, "report is", "reports are")
            ),
        ));
    }
    if !written.config_written {
        summary.push((
            Tone::Warn,
            "Kept the existing ripbi.toml (not written by fetch); point its target and reports at the fetched folders.".into(),
        ));
    }
    if refused {
        return Err(format!(
            "More reports failed than the forecast predicted; the project is in {}, but it was not analyzed.",
            root.display()
        ));
    }

    let model = Some(root.join(&manifest.model.path)).filter(|path| path.exists());
    observer.status("Analyzing the fetched project…");
    let analysis = analysis::run_project(&root, &cancelled)?;
    Ok(Fetched {
        root,
        model,
        summary,
        analysis: Some(analysis),
    })
}

struct GuiObserver<'a> {
    events: &'a Sender<Event>,
    answers: &'a Receiver<Answer>,
    ctx: &'a egui::Context,
    form: &'a Form,
    reviewed: Option<&'a Preview>,
    tenant: Option<String>,
}

impl GuiObserver<'_> {
    fn send(&self, event: Event) {
        _ = self.events.send(event);
        self.ctx.request_repaint();
    }

    fn status(&self, text: impl Into<String>) {
        self.send(Event::Status(text.into()));
    }
}

impl Observer for GuiObserver<'_> {
    fn signed_in(&mut self, auth: &str, tenant: Option<&str>) -> Result<(), ScanError> {
        self.tenant = tenant.map(str::to_owned);
        let tenant = tenant
            .map(|tenant| format!(" (tenant {tenant})"))
            .unwrap_or_default();
        self.status(format!(
            "Signed in via {auth}{tenant}. Finding downstream reports…"
        ));
        Ok(())
    }

    fn pick(&mut self, title: &str, prompt: &str, labels: &[String]) -> Result<usize, ScanError> {
        self.send(Event::Pick {
            title: title.to_owned(),
            prompt: prompt.to_owned(),
            labels: labels.to_vec(),
        });
        match self.answers.recv() {
            Ok(Answer::Pick(index)) if index < labels.len() => Ok(index),
            _ => Err(ScanError::new("cancelled; nothing was downloaded")),
        }
    }

    fn forecast(
        &mut self,
        found: &Downstream,
        verification: Option<&Verification>,
    ) -> Result<(), ScanError> {
        let current = Preview {
            form: self.form.clone(),
            model: found.model.clone(),
            model_access: found.model_access,
            reports: found.reports.clone(),
            notes: forecast_notes(
                found,
                verification,
                self.form.include_downstream || self.form.inventory,
            ),
            tenant: self.tenant.clone(),
        };
        let changed = self
            .reviewed
            .is_some_and(|reviewed| !reviewed.same_scope(&current));
        self.send(Event::Forecast(Box::new(current)));
        if changed {
            return Err(ScanError::new(
                "The downstream reports or permissions changed. Review the updated preview before fetching.",
            ));
        }
        Ok(())
    }

    fn confirm_incomplete(&mut self, unreadable: usize, total: usize) -> Result<bool, ScanError> {
        self.send(Event::ConfirmIncomplete { unreadable, total });
        Ok(matches!(self.answers.recv(), Ok(Answer::Confirm)))
    }

    fn exporting(&mut self, done: usize, total: usize) {
        self.status(format!("Exporting definitions… {done}/{total}"));
    }

    fn writing(&mut self) {
        self.status("Writing the project…");
    }
}

/// Details about the discovery that are separate from the report list.
fn forecast_notes(
    found: &Downstream,
    verification: Option<&Verification>,
    expanded: bool,
) -> Vec<String> {
    let mut notes = found.notes.clone();
    if !found.app_copies.is_empty() {
        notes.push(format!(
            "Skipped {} published app {}.",
            found.app_copies.len(),
            if found.app_copies.len() == 1 {
                "copy"
            } else {
                "copies"
            }
        ));
    }
    if !expanded && !found.other_items.is_empty() {
        let mut kinds = BTreeMap::new();
        for item in &found.other_items {
            *kinds.entry(&item.kind).or_insert(0_u32) += 1;
        }
        let counts: Vec<_> = kinds
            .iter()
            .map(|(kind, n)| format!("{n} {kind}"))
            .collect();
        notes.push(format!(
            "Other downstream items outside this scan: {}.",
            counts.join(", ")
        ));
    }
    if let Some(verification) = verification {
        if verification.only_in_listing.is_empty() && verification.only_in_downstream.is_empty() {
            notes.push(format!(
                "Workspace listings agree with the downstream list ({} checked).",
                verification.workspaces_checked
            ));
        }
        for item in &verification.only_in_listing {
            notes.push(format!(
                "'{}' in '{}' appears only in its workspace listing and will be skipped.",
                item.name, item.workspace_name
            ));
        }
        for item in &verification.only_in_downstream {
            notes.push(format!(
                "'{}' in '{}' is missing from its workspace listing.",
                item.name, item.workspace_name
            ));
        }
    }
    notes
}

fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn preview() -> Preview {
        let report = |id: &str| ReportRef {
            fabric_app: false,
            via_connector: false,
            data_agent: false,
            id: id.into(),
            name: "Sales".into(),
            workspace_id: "west".into(),
            workspace_name: "West".into(),
            access: Access::Downloadable,
            paginated: false,
        };
        Preview {
            model: ModelRef {
                id: "model".into(),
                ..ModelRef::default()
            },
            model_access: Access::Downloadable,
            reports: vec![report("one"), report("two")],
            notes: Vec::new(),
            tenant: None,
            form: Form {
                auth: Some(AuthMode::Env),
                ..Form::default()
            },
        }
    }

    #[test]
    fn download_checks_identity_and_access_independent_of_report_order() {
        let reviewed = preview();
        let mut current = reviewed.clone();
        current.reports.reverse();
        assert!(reviewed.same_scope(&current));
        current.reports[0].access = Access::Viewer;
        assert!(!reviewed.same_scope(&current));
        current.reports[0].access = Access::Downloadable;
        current.reports[0].id = "replacement".into();
        assert!(!reviewed.same_scope(&current));
    }

    #[test]
    fn updated_report_list_reaches_the_ui_before_the_worker_aborts_a_changed_fetch() {
        let reviewed = preview();
        let mut found = Downstream {
            model: reviewed.model.clone(),
            model_access: reviewed.model_access,
            reports: reviewed.reports.clone(),
            app_copies: Vec::new(),
            other_items: Vec::new(),
            relations: Vec::new(),
            notes: Vec::new(),
        };
        found.reports[0].access = Access::Viewer;
        let (send, events) = std::sync::mpsc::channel();
        let (_send_answer, answers) = std::sync::mpsc::channel();
        let mut observer = GuiObserver {
            events: &send,
            answers: &answers,
            ctx: &egui::Context::default(),
            form: &reviewed.form,
            reviewed: Some(&reviewed),
            tenant: None,
        };
        assert!(observer.forecast(&found, None).is_err());
        assert!(
            matches!(events.try_recv(), Ok(Event::Forecast(new)) if new.reports == found.reports)
        );
    }

    fn sample_tenant() -> crate::App {
        let mut reviewed = preview();
        reviewed.model.name = "Retail model".into();
        reviewed.model.workspace_name = "Retail workspace".into();
        reviewed.form.model = reviewed.model.name.clone();
        reviewed.form.workspace = reviewed.model.workspace_name.clone();
        reviewed.form.parent = None;
        reviewed.reports[0].name = "Store sales".into();
        reviewed.reports[1].name = "Returns".into();
        reviewed.reports[1].access = Access::Viewer;
        let mut app = crate::App {
            source: crate::Source::Tenant,
            form: reviewed.form.clone(),
            ..crate::App::default()
        };
        app.tenant.preview = Some(Box::new(reviewed));
        app
    }

    #[test]
    fn tenant_review_shows_each_report_and_fetches_only_after_a_current_preview() {
        use egui::accesskit::Role;
        use egui_kittest::{
            Harness,
            kittest::{NodeT, Queryable},
        };

        let app = sample_tenant();
        let mut harness = Harness::builder()
            .with_size(egui::vec2(900.0, 560.0))
            .build_eframe(|_| app);

        let viewport = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 560.0));
        let fetch = harness.get_by_label("Fetch & analyze").rect();
        let refresh = harness.get_by_label("Refresh preview").rect();
        assert!(viewport.contains_rect(fetch) && viewport.contains_rect(refresh));
        assert_eq!(fetch.y_range(), refresh.y_range());
        assert_eq!(fetch.width(), refresh.width());
        harness.get_by_label("Store sales");
        harness.get_by_label("Returns");
        harness.get_by_label("Will fetch");
        harness.get_by_label("Skipped · Viewer access");
        harness.get_by_label("1 of 2 available to download");
        assert!(
            harness
                .get_by_label("Fetch & analyze")
                .accesskit_node()
                .is_disabled()
        );

        harness.state_mut().form.parent = Some(PathBuf::from("sample-downloads"));
        harness.run_ok();
        assert!(
            !harness
                .get_by_label("Fetch & analyze")
                .accesskit_node()
                .is_disabled()
        );

        harness.get_by_label("Change selection").click();
        harness.run_ok();
        let model = harness.get_by_role_and_label(Role::TextInput, "Semantic model");
        model.focus();
        model.type_text(" revised");
        harness.run_ok();
        assert!(harness.query_by_label("Fetch & analyze").is_none());
        assert!(harness.query_by_label("Store sales").is_none());
        assert!(
            !harness
                .get_by_label("Preview reports")
                .accesskit_node()
                .is_disabled()
        );
        assert!(harness.state().fetch.is_none());
    }

    #[test]
    fn cancel_during_preview_or_export_returns_to_the_tenant_selection() {
        use egui_kittest::{Harness, kittest::Queryable};
        use std::sync::atomic::Ordering;
        use std::sync::mpsc::channel;

        for preview_only in [true, false] {
            let mut app = sample_tenant();
            let (send, events) = channel();
            let (answers, receive_answer) = channel();
            let cancelled = Arc::new(AtomicBool::new(false));
            app.fetch = Some(crate::FetchJob {
                cancelled: Arc::clone(&cancelled),
                preview_only,
                answers,
                events,
                status: "Exporting definitions… 6/75".into(),
                prompt: None,
            });
            let mut harness = Harness::builder().build_eframe(|_| app);
            harness.get_by_label("Cancel").click();
            harness.step();
            assert!(cancelled.load(Ordering::Acquire));
            assert!(matches!(receive_answer.try_recv(), Ok(Answer::Cancel)));
            send.send(Event::ConfirmIncomplete {
                unreadable: 1,
                total: 75,
            })
            .unwrap();
            harness.step();
            harness.get_by_label("Cancelling…");
            assert!(harness.state().fetch.as_ref().unwrap().prompt.is_none());
            send.send(Event::Done(Err("cancelled".into()))).unwrap();
            harness.run_ok();
            harness.get_by_label("Fetch & analyze");
            harness.get_by_label("Tenant operation cancelled.");
            assert!(harness.state().tenant.error.is_none());
            assert!(harness.state().analysis.is_none());
        }
    }

    #[test]
    fn changing_download_options_keeps_preview_but_changing_identity_invalidates_it() {
        let reviewed = preview();
        let mut form = reviewed.form.clone();
        form.parent = None;
        form.force = !form.force;
        assert!(reviewed.matches(&form));
        form.auth = Some(AuthMode::Az);
        assert!(!reviewed.matches(&form));
        form.auth = reviewed.form.auth;
        form.model = "Another model".into();
        assert!(!reviewed.matches(&form));
    }
}
