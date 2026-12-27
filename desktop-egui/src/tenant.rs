use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};

use eframe::egui::{self, RichText, ScrollArea, TextEdit};
use ripbi_app::fetch::AuthMode;
use ripbi_service::desktop_auth::Session;
use ripbi_service::downstream::Access;

use crate::{App, Tone, auth_hint, auth_label, fetching, hue, tenant_browser::Browser};

#[derive(Default)]
pub(super) struct Tenant {
    browser: Browser,
    sign_in: Option<SignIn>,
    use_link: bool,
    pub(super) preview: Option<Box<fetching::Preview>>,
    pub(super) error: Option<String>,
}

struct SignIn {
    cancelled: Arc<AtomicBool>,
    result: Receiver<Result<Session, String>>,
}

impl Drop for SignIn {
    fn drop(&mut self) {
        // A token exchange may still be waiting on the network. Dropping the
        // receiver discards its result without blocking the UI on cancellation.
        self.cancelled.store(true, Ordering::Release);
    }
}

impl Tenant {
    pub(super) fn signing_in(&self) -> bool {
        self.sign_in.is_some()
    }
}

impl App {
    pub(super) fn poll_sign_in(&mut self, ctx: &egui::Context) {
        let Some(job) = &self.tenant.sign_in else {
            return;
        };
        let result = match job.result.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
                return;
            }
            Err(TryRecvError::Disconnected) => Err("Sign-in stopped. Try again.".to_string()),
        };
        self.tenant.sign_in = None;
        match result {
            Ok(session) => {
                self.set_tenant_account(Some(session));
                self.tenant.browser.open_workspaces(ctx, &self.form);
            }
            Err(error) => self.tenant.error = Some(error),
        }
    }

    fn set_tenant_account(&mut self, session: Option<Session>) {
        self.form.session = session;
        self.form.auth = None;
        self.form.workspace.clear();
        self.form.model.clear();
        self.form.link.clear();
        self.tenant = Tenant::default();
    }

    fn microsoft_account(&mut self, ui: &mut egui::Ui) -> bool {
        if self.tenant.signing_in() {
            ui.horizontal_wrapped(|ui| {
                ui.spinner();
                ui.label("Finish signing in with Microsoft…");
                if ui.button("Cancel").clicked() {
                    self.tenant.sign_in = None;
                }
            });
            return false;
        }
        ui.horizontal_wrapped(|ui| {
            if let Some(session) = &self.form.session {
                ui.strong(session.account());
                let switch = ui.button("Switch account").clicked();
                if ui.button("Sign out").clicked() {
                    self.set_tenant_account(None);
                }
                switch
            } else {
                let clicked = ui
                    .button("Sign in with Microsoft")
                    .on_hover_text(
                        "Choose your work or school account in your browser. \
                             Microsoft may show Power BI Desktop as the application.",
                    )
                    .clicked();
                if !self.form.can_request() {
                    ui.weak("Sign in to browse workspaces and preview reports.");
                }
                clicked
            }
        })
        .inner
    }

    fn start_browser_sign_in(&mut self) {
        let (send, result) = mpsc::channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        let cancel = Arc::clone(&cancelled);
        self.tenant.error = None;
        std::thread::spawn(move || {
            let session = Session::login(&cancel);
            let _ = send.send(session.map_err(|error| error.to_string()));
        });
        self.tenant.sign_in = Some(SignIn { cancelled, result });
    }

    pub(super) fn tenant_inputs(&mut self, ui: &mut egui::Ui) {
        let busy = self.fetch.is_some();
        let card = egui::Frame::group(ui.style())
            .fill(ui.visuals().panel_fill)
            .corner_radius(crate::theme::RADIUS)
            .inner_margin(16);
        if self
            .tenant
            .preview
            .as_ref()
            .is_some_and(|p| !p.matches(&self.form))
        {
            self.tenant.preview = None;
        }
        let title = self
            .tenant
            .preview
            .as_deref()
            .map_or("Choose a tenant model", |preview| {
                preview.model.name.as_str()
            });
        ui.heading(RichText::new(title).size(26.0).strong());
        ui.add_space(6.0);
        if ui
            .add_enabled_ui(!busy, |ui| self.microsoft_account(ui))
            .inner
        {
            self.start_browser_sign_in();
            ui.ctx().request_repaint();
        }
        if self.tenant.signing_in() {
            return;
        }
        if let Some(preview) = self.tenant.preview.as_deref() {
            let change = ui
                .horizontal_wrapped(|ui| {
                    ui.weak(&preview.model.workspace_name);
                    ui.add_enabled(!busy, egui::Button::new("Change selection"))
                        .clicked()
                })
                .inner;
            if change {
                self.tenant.preview = None;
                self.tenant.error = None;
                return;
            }
        } else {
            ui.add_space(12.0);
            card.show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.add_enabled_ui(!busy, |ui| self.tenant_selection(ui));
            });
        }
        let has_target = if self.tenant.use_link {
            !self.form.link.trim().is_empty()
        } else {
            !self.form.model.trim().is_empty()
        };
        ui.add_space(10.0);
        if let Some(error) = &self.tenant.error {
            ui.colored_label(hue(ui, Tone::Bad), error);
        }
        if let Some(job) = &mut self.fetch {
            ui.horizontal_wrapped(|ui| job.progress(ui));
            return;
        }
        if let Some(preview) = self.tenant.preview.as_deref() {
            let can_fetch = card
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    report_preview(ui, preview)
                })
                .inner;
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                ui.label("Download folder");
                let location = self.form.parent.as_ref().map(|p| p.display().to_string());
                ui.weak(location.as_deref().unwrap_or("Choose a destination"));
                if ui.button("Choose folder…").clicked()
                    && let Some(path) = rfd::FileDialog::new()
                        .set_title("Download project into")
                        .pick_folder()
                {
                    self.form.parent = Some(path);
                }
            });
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                if primary(
                    ui,
                    "Fetch & analyze",
                    can_fetch && self.form.parent.is_some(),
                ) {
                    self.start_fetch(ui.ctx(), false);
                }
                if ui
                    .add(egui::Button::new("Refresh preview").min_size(crate::SETUP_ACTION_SIZE))
                    .clicked()
                {
                    self.start_fetch(ui.ctx(), true);
                }
            });
        } else if primary(ui, "Preview reports", has_target && self.form.can_request()) {
            self.start_fetch(ui.ctx(), true);
        }
    }
    fn tenant_selection(&mut self, ui: &mut egui::Ui) {
        if self.tenant.use_link {
            let label = ui.strong("Model or report link");
            ui.add(
                TextEdit::singleline(&mut self.form.link)
                    .hint_text("Paste a Power BI or Fabric link")
                    .desired_width(f32::INFINITY),
            )
            .labelled_by(label.id);
            if ui.link("Choose by workspace and model").clicked() {
                self.tenant.use_link = false;
                self.form.link.clear();
                self.tenant.preview = None;
                self.tenant.error = None;
            }
        } else {
            self.tenant.browser.show(ui, &mut self.form);
            ui.add_space(4.0);
            if ui.link("Use a model or report link").clicked() {
                self.tenant.use_link = true;
                self.tenant.preview = None;
                self.tenant.error = None;
            }
        }
        ui.add_space(6.0);
        ui.collapsing("Advanced settings", |ui| {
            if self.form.session.is_none() {
                let label = ui.label("Sign-in method");
                egui::ComboBox::from_id_salt("tenant-auth")
                    .selected_text(auth_label(self.form.auth))
                    .show_ui(ui, |ui| {
                        for mode in [
                            None,
                            Some(AuthMode::Auto),
                            Some(AuthMode::Az),
                            Some(AuthMode::Env),
                            Some(AuthMode::Sp),
                        ] {
                            ui.selectable_value(&mut self.form.auth, mode, auth_label(mode));
                        }
                    })
                    .response
                    .labelled_by(label.id);
                ui.weak(auth_hint(self.form.auth));
            }
            ui.checkbox(&mut self.form.verify, "Cross-check workspace listings");
            ui.checkbox(&mut self.form.include_downstream, "Inspect downstream models, dashboards and code");
            ui.checkbox(&mut self.form.inventory, "Also inventory the model’s workspace");
            if self.form.inventory {
                ui.weak("Inventory includes downstream analysis. Additional workspace names or IDs, one per line");
                ui.add(egui::TextEdit::multiline(&mut self.form.inventory_workspaces).desired_rows(2));
            }
            ui.checkbox(
                &mut self.form.force,
                "Allow replacing an existing download folder",
            );
        });
    }
}

fn primary(ui: &mut egui::Ui, label: &str, enabled: bool) -> bool {
    ui.add_enabled(
        enabled,
        crate::theme::primary(label).min_size(crate::SETUP_ACTION_SIZE),
    )
    .clicked()
}

fn report_preview(ui: &mut egui::Ui, preview: &fetching::Preview) -> bool {
    ui.heading("Reports to fetch");
    let total = preview.reports.len();
    let readable = preview
        .reports
        .iter()
        .filter(|r| r.access == Access::Downloadable)
        .count();
    let can_export = preview.model_access == Access::Downloadable;
    if !can_export {
        ui.colored_label(
            hue(ui, Tone::Warn),
            "Your account cannot export this model.",
        );
    }
    if total == 0 {
        ui.weak("No downstream reports were found for this model.");
    } else {
        ui.weak(format!("{readable} of {total} available to download"));
        ui.add_space(4.0);
        ScrollArea::vertical()
            .id_salt("tenant-forecast")
            .max_height(180.0)
            .show(ui, |ui| {
                for report in &preview.reports {
                    let name = if report.name.is_empty() {
                        &report.id
                    } else {
                        &report.name
                    };
                    let workspace = if report.workspace_name.is_empty() {
                        &report.workspace_id
                    } else {
                        &report.workspace_name
                    };
                    ui.horizontal_wrapped(|ui| {
                        ui.strong(name);
                        ui.weak(workspace);
                        match report.access {
                            Access::Downloadable => {
                                ui.label(if can_export { "Will fetch" } else { "Readable" });
                            }
                            Access::Viewer => {
                                ui.colored_label(hue(ui, Tone::Warn), "Skipped · Viewer access");
                            }
                            Access::NoAccess => {
                                ui.colored_label(hue(ui, Tone::Warn), "Skipped · No access");
                            }
                        }
                    });
                }
            });
        if readable < total {
            ui.weak("Usage in skipped reports will be missing from the scan.");
        }
    }
    if !preview.notes.is_empty() {
        ui.collapsing("Discovery details", |ui| {
            for note in &preview.notes {
                ui.label(note);
            }
        });
    }
    can_export && readable > 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::{
        Harness,
        kittest::{NodeT, Queryable},
    };

    #[test]
    fn clicking_sign_in_requests_the_account_picker_immediately() {
        let mut harness = Harness::builder().build_ui_state(
            |ui, (app, requested): &mut (App, bool)| {
                *requested |= app.microsoft_account(ui);
            },
            (App::default(), false),
        );
        harness.get_by_label("Sign in with Microsoft").click();
        harness.run_ok();
        assert!(harness.state().1);
    }

    #[test]
    fn signed_out_browsing_waits_for_an_account() {
        let app = App {
            source: crate::Source::Tenant,
            ..App::default()
        };
        let harness = Harness::builder()
            .with_size(egui::vec2(900.0, 560.0))
            .build_eframe(|_| app);
        assert!(
            harness
                .get_by_label("Browse workspaces")
                .accesskit_node()
                .is_disabled()
        );
        assert!(fetching::service(&harness.state().form).is_err());
    }

    #[test]
    fn cancelled_account_picker_returns_to_the_previous_selection() {
        let cancelled = Arc::new(AtomicBool::new(false));
        let (send, result) = mpsc::channel();
        let mut app = App {
            source: crate::Source::Tenant,
            ..App::default()
        };
        app.form.workspace = "Sample workspace".into();
        app.tenant.sign_in = Some(SignIn {
            cancelled: Arc::clone(&cancelled),
            result,
        });
        let mut harness = Harness::builder()
            .with_size(egui::vec2(900.0, 560.0))
            .build_eframe(|_| app);
        harness.get_by_label("Cancel").click();
        harness.step();
        harness.run_ok();
        assert!(cancelled.load(Ordering::Acquire));
        assert!(send.send(Err("Late sign-in result".into())).is_err());
        assert_eq!(harness.state().form.workspace, "Sample workspace");
        assert!(harness.state().form.session.is_none());
        harness.get_by_label("Sign in with Microsoft");
        harness.get_by_label("Browse workspaces");
    }
}
