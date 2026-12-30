//! Render and Output Module templates in the interface: the name dialog and the
//! thin localized adapter over the headless `bae-render-templates` crate. The
//! template data, library, store, built-in lookup and application live there and
//! are re-exported here so the existing paths keep working.
use super::*;
use bae_ui::dialog::{self, Outcome};

pub(crate) use bae_render_templates::{Library, Output, Render, Store, Template};

/// The interface's words for a template error.
pub(crate) fn error_text(error: bae_render_templates::TemplateError) -> String {
    use bae_render_templates::TemplateError as E;
    match error {
        E::NotReady => tr("Please wait.").to_owned(),
        E::NotTemplates(file) => tr("{file} has no templates.").replace("{file}", &file),
        E::Settings(message) => message,
    }
}

/// The Render Settings templates [`apply_render`] takes, with the interface's
/// names for AE's own.
pub(crate) fn render_names(library: Option<&Library>) -> Vec<&str> {
    bae_render_templates::render_names(library, &tr)
}

/// The Output Module templates [`apply_output`] takes, with the interface's
/// names for AE's own; a built-in format this computer cannot write is left out.
pub(crate) fn output_names(library: Option<&Library>) -> Vec<&str> {
    bae_render_templates::output_names(library, &|format| ui_format_available(format), &tr)
}

/// The template `item`'s Render Settings are now.
pub(super) fn render_name<'a>(
    item: &'a QueueItem,
    settings: &Render,
    library: Option<&Library>,
) -> Option<&'a str> {
    bae_render_templates::render_name(item, settings, library, &tr)
}

/// The template the settings of `module` are now.
pub(super) fn output_name<'a>(
    module: &'a QueueOutput,
    library: Option<&Library>,
) -> Option<&'a str> {
    bae_render_templates::output_name(module, library, &tr)
}

/// Gives `item` the Render Settings of the template `name`; whether there is
/// one.
pub(crate) fn apply_render(
    item: &mut QueueItem,
    comp: &CompInfo,
    library: Option<&Library>,
    name: &str,
) -> bool {
    bae_render_templates::apply_render(item, comp, library, name)
}

/// Gives `module` the settings of the template `name`; whether there is one.
pub(crate) fn apply_output(
    module: &mut QueueOutput,
    library: Option<&Library>,
    name: &str,
) -> bool {
    bae_render_templates::apply_output(module, library, name)
}

pub(super) fn register(app: &mut bae_app::AppBuilder) {
    let store = Arc::new(Store::new(
        app.resource::<bae_platform::AppDirs>()
            .map(|d| d.config_file("render-queue-templates.json")),
    ));
    let _ = app.register_arc::<dyn bae_gpu::WarmUp>("bae.render/queue-templates", store.clone());
    app.insert_resource(store);
}

#[derive(Debug)]
pub(super) struct NameDialog {
    pub value: Template,
    pub name: String,
    pub saved: bool,
    error: Option<String>,
}

impl NameDialog {
    pub fn new(value: Template) -> Self {
        Self {
            value,
            name: String::new(),
            saved: false,
            error: None,
        }
    }

    /// Draws the dialog; whether it is done.
    pub fn show(&mut self, ui: &egui::Ui, store: &Store) -> bool {
        let id = ui.id().with("make_template");
        let title = tr("Make Template...").trim_end_matches("...");
        let value = &self.value;
        let available = |name: &str| {
            !name.is_empty()
                && store.snapshot().is_some_and(|library| {
                    let taken = |s: &str| name.eq_ignore_ascii_case(s);
                    let reserved = |s: &str| taken(s) || taken(tr(s));
                    match value {
                        Template::Filename(_) | Template::DefaultFilename(_) => false,
                        Template::Render(_) => {
                            !RS_TEMPLATES.iter().any(|(s, ..)| reserved(s))
                                && !library.render.keys().any(|s| taken(s))
                        }
                        Template::Output(_) => {
                            !OM_TEMPLATES.iter().any(|(s, _)| reserved(s))
                                && !library.outputs.keys().any(|s| taken(s))
                        }
                    }
                })
        };
        let (name, error) = (&mut self.name, self.error.as_deref());
        match dialog::ask_name(ui.ctx(), id, title, tr("Name:"), name, available, error) {
            Outcome::Ok => match store.save(self.name.trim(), &self.value) {
                Ok(()) => {
                    self.saved = true;
                    true
                }
                Err(e) => {
                    self.error = Some(error_text(e));
                    false
                }
            },
            outcome => outcome == Outcome::Cancel,
        }
    }
}
