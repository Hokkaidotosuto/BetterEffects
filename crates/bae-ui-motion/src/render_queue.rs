//! Render Queue UI: panel, template/output dialogs and the thin `egui`/resource
//! adapter. The headless queue model, state machine and export worker live in
//! `bae-render-queue`; their public API is re-exported here so existing
//! `bae_ui_motion::render_queue::*` imports keep working.
//!
//! Rendering never blocks the UI: the stage is snapshotted when Render is
//! pressed (later edits do not affect the running render, as in AE), and the
//! worker has its own renderer on the shared GPU context. The queue is runtime
//! state of the app ([`SharedRenderQueue`]) resource, not project data.

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use bae_anim::LayerQuality;
#[cfg(test)]
use bae_app::Registry;
use bae_app::Resources;
use bae_gpu::GpuContext;
use bae_model::{FrameRate, PrimPath, Stage, Time};
use bae_motion::query::CompInfo;
#[cfg(test)]
use bae_render::AnimEvaluator;
use bae_render::{ExportFormat, ProxyUse, RenderError, SourceProvider, SwitchUse};
use bae_ui::Accessible as _;
use bae_ui::theme::color;
use bae_ui::{Panel, PanelContext, TabInfo, tr};

use crate::gpu_preview::{PreviewEffects, PreviewSources};
use crate::panel_columns::{Column, Columns};
use crate::preview_snapshot::PreviewSnapshot;

pub use bae_render_queue::*;

mod chrome;
mod filenames;
mod item_menu;
pub(crate) use filenames::add as add_to_queue;
pub mod ae_templates;
pub(crate) mod scripting;
pub(crate) mod templates;
use item_menu::ItemAction;
pub(crate) use templates::Store;
use templates::{Library, NameDialog, Template};

/// Available render presets use the composition's work area. Field rendering
/// and multi-machine output require export modes the renderer does not provide.
/// Render Settings ▸ Motion Blur and Frame Blending, in AE's menu order.
pub(crate) const SWITCH_USES: [(SwitchUse, &str); 3] = [
    (SwitchUse::Current, "Current Settings"),
    (SwitchUse::Checked, "On for Checked Layers"),
    (SwitchUse::Off, "Off for All Layers"),
];

/// The menu entry of `v`.
fn label_of<T: PartialEq>(entries: &[(T, &'static str)], v: &T) -> &'static str {
    entries.iter().find(|(e, _)| e == v).map_or("", |(_, l)| l)
}

/// Render Settings ▸ Quality, in AE's menu order.
pub(crate) const QUALITIES: [(Option<LayerQuality>, &str); 4] = [
    (None, "Current Settings"),
    (Some(LayerQuality::Best), "Best"),
    (Some(LayerQuality::Draft), "Draft"),
    (Some(LayerQuality::Wireframe), "Wireframe"),
];

/// Render Settings ▸ Effects, the same.
pub(crate) const EFFECT_USES: [(SwitchUse, &str); 3] = [
    (SwitchUse::Current, "Current Settings"),
    (SwitchUse::Checked, "All On"),
    (SwitchUse::Off, "All Off"),
];

/// Render Settings ▸ Solo Switches and Guide Layers.
pub(crate) const LAYER_USES: [(bool, &str); 2] = [(true, "Current Settings"), (false, "All Off")];

/// Render Settings ▸ Proxy Use, in AE's menu order.
pub(crate) const PROXY_USES: [(ProxyUse, &str); 4] = [
    (ProxyUse::Current, "Current Settings"),
    (ProxyUse::All, "Use All Proxies"),
    (ProxyUse::CompsOnly, "Use Comp Proxies Only"),
    (ProxyUse::None, "Use No Proxies"),
];

/// What `item`'s Render Settings are, line by line: a label and its value.
pub(crate) fn render_summary(item: &QueueItem) -> Vec<(&'static str, String)> {
    let layers = item.layers;
    let of = |set: SwitchUse| label_of(&SWITCH_USES, &set);
    let span = match item.time_span() {
        Span::WorkArea => tr("Work Area Only").to_owned(),
        Span::Composition => tr("Length of Comp").to_owned(),
        Span::Custom(..) => format!("{} – {}", item.start, item.end),
    };
    let mut lines = vec![
        (
            "Quality:",
            tr(label_of(&QUALITIES, &layers.quality)).to_owned(),
        ),
        ("Resolution:", tr(item.resolution.label()).to_owned()),
        (
            "Proxy Use:",
            tr(label_of(&PROXY_USES, &item.proxy_use)).to_owned(),
        ),
        (
            "Effects:",
            tr(label_of(&EFFECT_USES, &layers.effects)).to_owned(),
        ),
        (
            "Solo Switches:",
            tr(label_of(&LAYER_USES, &layers.solo)).to_owned(),
        ),
        (
            "Guide Layers:",
            tr(label_of(&LAYER_USES, &layers.guides)).to_owned(),
        ),
        ("Frame Blending:", tr(of(item.frame_blending)).to_owned()),
        ("Motion Blur:", tr(of(item.motion_blur)).to_owned()),
        ("Time Span:", span),
    ];
    if let Some(rate) = item.frame_rate {
        let rate = crate::dialogs::fields::trimmed(rate.as_f64(), 2);
        lines.push(("Frame Rate:", rate));
    }
    lines
}

/// The same of an output module.
pub(crate) fn output_summary(module: &QueueOutput) -> Vec<(&'static str, String)> {
    let mut lines = vec![
        ("Format:", tr(format_label(module.format)).to_owned()),
        ("Channels:", channels_label(module.channels).to_owned()),
    ];
    if has_bit_rate(module.format) {
        lines.push(("Target Bitrate:", format!("{} Mbps", module.bit_rate_mbps)));
    }
    if module.geometry.resize
        && let Some([w, h]) = module.geometry.size
    {
        lines.push(("Size:", format!("{w} x {h}")));
    }
    if !module.format.is_image() {
        let audio = module.audio;
        lines.push(("Audio:", format!("{} kHz", f64::from(audio.rate) / 1000.0)));
    }
    lines
}

/// Composition ▸ Pre-render…: asks where, in AE's Output Movie To dialog
/// (the comp's name, a QuickTime movie), then queues `comp` with
/// [`RenderQueue::add_pre_render`]. Cancel queues nothing (AE 26.2.1).
/// Returns whether it queued.
pub(crate) fn pre_render(cx: &PanelContext<'_>, comp: &CompInfo) -> bool {
    let format = shared(cx.resources).lock().format_for(Purpose::PreRender);
    let request = bae_ui::files::SaveRequest {
        title: tr("Output Movie To").to_owned(),
        filters: vec![(
            tr(format_label(format)).to_owned(),
            vec![format.extension().to_owned()],
        )],
        directory: Some(default_output_dir()),
        file_name: format!("{}.{}", sanitize(&comp.name), format.extension()),
    };
    let Some(path) = cx
        .resources
        .get::<bae_ui::files::SharedFilePicker>()
        .and_then(|picker| picker.0.save(&request))
    else {
        return false;
    };
    shared(cx.resources).lock().add_pre_render(comp, &path);
    true
}

enum TemplatePick {
    Name(String),
    Custom,
    Save,
}

/// The template arrow as AE lays it out: the current template first, a
/// separator, the others in AE's order (user templates after the built-ins),
/// Custom..., a separator and Make Template.... No check marks.
fn template_menu(
    ui: &mut egui::Ui,
    id: egui::Id,
    label: &str,
    items: Vec<(&str, bool)>,
    selected: Option<&str>,
    can_save: bool,
) -> Option<TemplatePick> {
    let resp = chrome::chevron_box(ui, label);
    let mut picked = None;
    egui::Popup::menu(&resp).id(id).show(|ui| {
        let current = items.iter().find(|(name, _)| Some(*name) == selected);
        let others = items.iter().filter(|(name, _)| Some(*name) != selected);
        if let Some(&(name, _)) = current {
            if ui.button(name).clicked() {
                picked = Some(TemplatePick::Name(name.to_owned()));
                ui.close();
            }
            ui.separator();
        }
        for &(name, enabled) in others {
            if ui.add_enabled(enabled, egui::Button::new(name)).clicked() {
                picked = Some(TemplatePick::Name(name.to_owned()));
                ui.close();
            }
        }
        if ui.button(tr("Custom...")).clicked() {
            picked = Some(TemplatePick::Custom);
            ui.close();
        }
        ui.separator();
        if ui
            .add_enabled(can_save, egui::Button::new(tr("Make Template...")))
            .clicked()
        {
            picked = Some(TemplatePick::Save);
            ui.close();
        }
    });
    picked
}

#[cfg(windows)]
fn probe_movie_formats() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        if let Err(err) = std::thread::Builder::new()
            .name("bae-output-formats".into())
            .spawn(|| {
                for format in [ExportFormat::H264, ExportFormat::Hevc] {
                    format_available(format);
                    bae_gpu::warm_up::request_redraw();
                }
            })
        {
            tracing::warn!("could not start output format detection: {err}");
        }
    });
}

/// The menu never waits for Media Foundation enumeration on the UI thread.
pub(crate) fn ui_format_available(format: ExportFormat) -> bool {
    #[cfg(windows)]
    if let Some(codec) = mf_codec(format) {
        return bae_media::media_foundation::cached_encoder_availability(codec) == Some(true);
    }
    format_available(format)
}

/// The frame the render queue renders now when it is of `comp` and the
/// queue shows its output (Preview Output During Render Queue Output).
pub(crate) fn preview_of(resources: &Resources, comp: &PrimPath) -> Option<RenderPreview> {
    resources
        .get::<SharedRenderQueue>()?
        .lock()
        .preview_of(comp)
}

/// Whether the render queue renders now.
pub(crate) fn rendering(resources: &Resources) -> bool {
    resources
        .get::<SharedRenderQueue>()
        .is_some_and(|queue| queue.lock().is_running())
}

/// The active frame counter for the Info and Flowchart panels.
pub(crate) fn panel_progress(resources: &Resources, stage: &Stage) -> Option<String> {
    if !crate::prefs::current(resources)
        .bool("appearance.show_rendering_progress_in_info_flowchart")
    {
        return None;
    }
    let queue = resources.get::<SharedRenderQueue>()?.lock();
    queue.items().iter().find_map(|item| {
        let ItemStatus::Rendering { done, total } = item.status else {
            return None;
        };
        Some(format!(
            "{} {}  {done}/{total}",
            tr("Rendering"),
            bae_motion::query::display_name_of(stage, &item.comp)
        ))
    })
}

/// The app's queue (a per-thread one where the app has none: tests).
pub(crate) fn shared(resources: &Resources) -> SharedRenderQueue {
    let queue = resources.get::<SharedRenderQueue>().cloned();
    let queue = queue.unwrap_or_else(|| {
        thread_local! {
            static LOCAL: SharedRenderQueue = SharedRenderQueue::default();
        }
        LOCAL.with(Clone::clone)
    });
    if let Some(store) = resources.get::<Arc<Store>>() {
        queue.use_templates(store);
    }
    queue
}

/// Render: as AE, asks first when files would be written over.
pub(crate) fn render(cx: &PanelContext<'_>) {
    let existing = {
        let queue = shared(cx.resources);
        let mut queue = queue.lock();
        if queue.is_running() {
            return;
        }
        queue.follow(cx.stage);
        queue.existing_files(cx.stage)
    };
    if existing.is_empty() {
        render_now(cx);
    } else {
        crate::dialogs::replace_files::ask(cx, &existing);
    }
}

/// Starts the queued items; the panel says when that fails.
pub(crate) fn render_now(cx: &PanelContext<'_>) {
    let queue = shared(cx.resources);
    let error = start(&queue, cx.stage, cx.resources).err();
    queue.lock().set_error(error);
}

fn ui_tr(en: &str) -> &str {
    tr(en)
}

/// Compatibility wrapper with the UI's translator, kept for internal tests.
#[cfg(test)]
#[doc(hidden)]
pub(crate) fn output_path(
    output: &Path,
    format: ExportFormat,
    comp: &str,
) -> Result<PathBuf, RenderError> {
    bae_render_queue::output_path_for(output, format, comp, ui_tr)
}

#[doc(hidden)]
pub(crate) fn output_path_if(
    output: &Path,
    format: ExportFormat,
    comp: &str,
    is_folder_there: impl Fn(&Path) -> bool,
) -> Result<PathBuf, RenderError> {
    bae_render_queue::output_path_if_for(output, format, comp, is_folder_there, ui_tr)
}

fn render_callbacks() -> RenderCallbacks {
    RenderCallbacks {
        translate: ui_tr,
        effect_name: crate::effects::instance_name,
    }
}

/// Compatibility wrapper for worker tests in this crate.
#[cfg(test)]
#[doc(hidden)]
pub(crate) fn run_worker(
    queue: &SharedRenderQueue,
    snapshot: &PreviewSnapshot,
    gpu: Arc<GpuContext>,
    providers: &[Arc<dyn SourceProvider>],
    effects: Option<&Registry<dyn bae_render::Effect>>,
    evaluator: AnimEvaluator,
    feedback: Option<&RenderFeedback>,
) {
    bae_render_queue::run_worker_with_callbacks(WorkerInput {
        queue,
        snapshot,
        gpu,
        providers,
        effects,
        evaluator,
        feedback,
        callbacks: render_callbacks(),
    });
}

/// Compatibility wrapper for the localized footage-warning text.
#[cfg(test)]
#[doc(hidden)]
pub(crate) fn failed_footage(stage: &Stage, failed: &bae_render::FailedFootage) -> String {
    bae_render_queue::failed_footage_with(stage, failed, ui_tr)
}

/// Compatibility wrapper for the UI's failed-effect message test.
#[cfg(test)]
pub(crate) fn failed_effect(stage: &Stage, failed: &bae_render::FailedEffect) -> String {
    bae_render_queue::failed_effect_with(stage, failed, ui_tr)
}

/// Gathers the app's resources and preferences, then hands the batch to the
/// headless `start_render`. The worker thread itself lives in the new crate;
/// the completion callback below only turns its finished item statuses into
/// the UI notice invocation (as before).
pub fn start(
    queue: &SharedRenderQueue,
    stage: &Stage,
    resources: &Resources,
) -> Result<(), String> {
    let gpu = resources
        .get::<Arc<GpuContext>>()
        .cloned()
        .ok_or_else(|| tr("Rendering needs a GPU.").to_owned())?;
    let providers: Vec<Arc<dyn SourceProvider>> = resources
        .get::<PreviewSources>()
        .map(|s| s.0.snapshot().iter().map(|e| e.item().clone()).collect())
        .unwrap_or_default();
    let effects = resources.get::<PreviewEffects>().map(|e| e.0.clone());
    let prefs = crate::prefs::current(resources);
    let setup = WorkerSetup {
        project: crate::common::project_place(resources),
        gpu,
        providers,
        effects,
        feedback: resources.get::<RenderFeedback>().cloned(),
        callbacks: render_callbacks(),
    };
    let options = RenderOptions::from_preferences(&prefs);
    let actions = resources.get::<bae_ui::Actions>().cloned();
    let on_finished: Option<FinishedCallback> = actions.map(|actions| {
        let callback = move |queue: &SharedRenderQueue, batch: &[u64]| {
            let said = {
                let q = queue.lock();
                let items = q.items().iter().filter(|item| batch.contains(&item.id));
                over(&items.collect::<Vec<_>>())
            };
            if let Some(said) = said {
                let notice = bae_ui::action::ids::NOTICE;
                actions.send(bae_ui::Invocation::with_params(notice, said));
            }
        };
        Arc::new(callback) as FinishedCallback
    });
    bae_render_queue::start_render(
        queue,
        stage,
        PreviewSnapshot::take,
        setup,
        options,
        on_finished,
    )
}

/// "Show in Finder" in the platform's words.
fn reveal_label() -> &'static str {
    if cfg!(target_os = "macos") {
        "Show in Finder"
    } else if cfg!(windows) {
        "Show in Explorer"
    } else {
        "Show in Folder"
    }
}

const COLUMNS: &[Column] = &[
    Column::new("Render", 69.0, true, false),
    Column::new("Label", 21.0, true, false),
    Column::new("#", 24.0, true, false),
    Column::new("Comp Name", 118.0, true, true),
    Column::new("Status", 100.0, true, false),
    Column::new("Started", 131.0, true, false),
    Column::new("Render Time", 129.0, true, false),
    Column::new("Comment", 132.0, false, false),
    Column::new("Notify", 78.0, true, false),
    Column::new("Comp Size", 90.0, false, false),
    Column::new("Frames", 54.0, false, false),
    Column::new("Duration", 88.0, false, false),
    Column::new("Estimated Time", 100.0, false, false),
];

/// File ▸ Create Proxy ▸ Still… / Movie…: asks where (a PNG), queues the
/// selected comp (or the active one) to render its proxy and shows the Render
/// Queue. A still is the comp's current frame.
pub(crate) fn create_proxy(cx: &mut PanelContext<'_>, session: &crate::SharedSession, still: bool) {
    let comp = {
        let s = session.lock();
        s.selected_items
            .iter()
            .find(|p| {
                cx.stage
                    .prim(p)
                    .is_some_and(|v| v.is_a(&bae_model::PrimType::COMP))
            })
            .cloned()
            .or_else(|| s.active_comp.clone())
    };
    let Some(info) = comp.and_then(|c| bae_motion::query::comp_info(cx.stage, &c)) else {
        crate::why::say(cx, "Create Proxy", crate::why::NO_COMP);
        return;
    };
    let name = sanitize(&info.name);
    let request = bae_ui::files::SaveRequest {
        title: tr("Create Proxy").to_owned(),
        filters: vec![(tr("PNG Sequence").to_owned(), vec!["png".to_owned()])],
        directory: Some(default_output_dir().join(&name)),
        file_name: format!("{name}_Proxy.png"),
    };
    let Some(path) = cx
        .resources
        .get::<bae_ui::files::SharedFilePicker>()
        .and_then(|picker| picker.0.save(&request))
    else {
        return;
    };
    let frame = still.then(|| {
        let t = session.lock().time(&info.path);
        info.frame_rate.time_to_frame(t)
    });
    shared(cx.resources).lock().add_proxy(&info, &path, frame);
    cx.open_panel("render_queue");
}

/// The Render Queue panel.
/// The Render Queue panel's own AE shortcuts (`RQOutlinePano`, `CPanoRender`).
pub(crate) mod keys {
    /// Enter / Return: Render.
    pub const START: &str = "motion.comp.start_rendering";
    /// Cmd/Ctrl+. or Esc: Stop.
    pub const STOP: &str = "motion.comp.stop_rendering";
    /// Down / Up (Shift adds): the next / previous render item.
    pub const SELECT_NEXT: &str = "motion.panel.select_next";
    pub const SELECT_PREVIOUS: &str = "motion.panel.select_previous";
    /// Right / Left: twirl the selected items open / closed.
    pub const TWIRL_OPEN: &str = "motion.panel.twirl_open";
    pub const TWIRL_CLOSED: &str = "motion.panel.twirl_closed";
}

impl RenderQueuePanel {
    /// Changes the selection of the items `order`.
    fn pick(
        &mut self,
        order: &[u64],
        change: impl FnOnce(&mut crate::pick::Picks<u64>, &mut Vec<u64>),
    ) {
        let is = |id: &&u64| self.views.get(*id).is_some_and(|v| v.selected);
        let mut selected: Vec<u64> = order.iter().filter(is).copied().collect();
        change(&mut self.picks, &mut selected);
        for id in order {
            self.views.entry(*id).or_default().selected = selected.contains(id);
        }
    }

    /// (selected, twirled closed) of a render item's row.
    #[cfg(test)]
    pub(crate) fn view_state(&self, id: u64) -> (bool, bool) {
        self.views
            .get(&id)
            .map_or((false, false), |v| (v.selected, v.collapsed))
    }

    /// Render, Stop, and moving and twirling the selection with the arrow keys.
    fn panel_key(&mut self, inv: &bae_ui::Invocation, cx: &PanelContext<'_>) -> bool {
        let queue = shared(cx.resources);
        match inv.id.as_str() {
            keys::START => {
                if !queue.lock().is_running() {
                    render(cx);
                }
            }
            keys::STOP => {
                queue.lock().stop();
            }
            keys::SELECT_NEXT | keys::SELECT_PREVIOUS => {
                let order: Vec<u64> = queue.lock().items().iter().map(|i| i.id).collect();
                let add = inv.params["add"].as_bool() == Some(true);
                let down = inv.id == keys::SELECT_NEXT;
                self.pick(&order, |picks, selected| {
                    picks.step(selected, &order, down, add);
                });
            }
            keys::TWIRL_OPEN | keys::TWIRL_CLOSED => {
                let open = inv.id == keys::TWIRL_OPEN;
                for v in self.views.values_mut().filter(|v| v.selected) {
                    v.collapsed = !open;
                }
            }
            _ => return false,
        }
        true
    }
}

#[derive(Debug, Default)]
pub struct RenderQueuePanel {
    columns: Columns,
    /// Twirl state of each render item.
    views: std::collections::HashMap<u64, ItemView>,
    picks: crate::pick::Picks<u64>,
    /// The Current Render twirl / Info.
    details: bool,
    naming: Option<(u64, Option<usize>, NameDialog)>,
    file_editor: Option<filenames::Editor>,
    disk: Disk,
}

impl Panel for RenderQueuePanel {
    fn on_action(&mut self, inv: &bae_ui::Invocation, cx: &mut PanelContext<'_>) -> bool {
        if let Some(id) = inv.params["queue_item"].as_u64() {
            let queue = shared(cx.resources);
            let mut queue = queue.lock();
            let Some(item) = queue.item_mut(id) else {
                return true;
            };
            let action = match inv.id.as_str() {
                crate::actions::ids::DUPLICATE
                    if inv.params["keep_names"].as_bool() == Some(true) =>
                {
                    ItemAction::DuplicateWithName
                }
                crate::actions::ids::DUPLICATE => ItemAction::Duplicate,
                "motion.comp.add_output_module" => ItemAction::AddOutput,
                "motion.layer.reveal_composition_in_project" => ItemAction::Reveal,
                _ => return false,
            };
            if action.enabled(
                matches!(item.status, ItemStatus::Rendering { .. }),
                cx.stage.has_prim(&item.comp),
            ) {
                match action {
                    ItemAction::Duplicate | ItemAction::DuplicateWithName => {
                        queue.duplicate(id, action == ItemAction::DuplicateWithName)
                    }
                    ItemAction::AddOutput => queue.add_output(id),
                    ItemAction::Reveal => {
                        crate::common::session(cx.resources).lock().selected_items =
                            vec![item.comp.clone()];
                        cx.open_panel("project");
                    }
                    // The panel runs these itself.
                    ItemAction::RevealOutput | ItemAction::RenderAgain | ItemAction::Remove => {}
                }
            }
            return true;
        }
        // Edit ▸ Clear (Delete): the selected render items, except one that
        // is rendering.
        if inv.id == crate::actions::ids::DELETE {
            let queue = shared(cx.resources);
            let mut queue = queue.lock();
            for (&id, _) in self.views.iter().filter(|(_, v)| v.selected) {
                queue.remove(id);
            }
            return true;
        }
        if self.panel_key(inv, cx) {
            return true;
        }
        // Edit ▸ Duplicate: the selected render items (AE).
        if inv.id == crate::actions::ids::DUPLICATE {
            let selected: Vec<u64> = {
                let of = |(id, v): (&u64, &ItemView)| v.selected.then_some(*id);
                self.views.iter().filter_map(of).collect()
            };
            if selected.is_empty() {
                crate::why::say(cx, &inv.id, crate::why::NO_RENDER_ITEM);
            }
            let queue = shared(cx.resources);
            for id in selected {
                queue.lock().duplicate(id, false);
            }
            return true;
        }
        if inv.id != CHOOSE_OUTPUT {
            // The commands of layers have none here (AE).
            return crate::item_keys::refuse(cx, &inv.id);
        }
        let (Some(id), Some(index)) = (
            inv.params["item"].as_u64(),
            inv.params["module"]
                .as_u64()
                .and_then(|i| usize::try_from(i).ok()),
        ) else {
            return true;
        };
        let queue = shared(cx.resources);
        let request = queue
            .lock()
            .item_mut(id)
            .and_then(|i| i.outputs.get(index))
            .map(|module| {
                let initial = Path::new(&module.output);
                bae_ui::files::SaveRequest {
                    title: tr("Output Movie To").to_owned(),
                    filters: vec![(
                        tr(format_label(module.format)).to_owned(),
                        vec![module.format.extension().to_owned()],
                    )],
                    directory: initial
                        .parent()
                        .filter(|dir| !dir.as_os_str().is_empty())
                        .map(Path::to_owned),
                    file_name: initial
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned(),
                }
            });
        if let Some(request) = request
            && let Some(picker) = cx.resources.get::<bae_ui::files::SharedFilePicker>()
            && let Some(path) = picker.0.save(&request)
            && let Some(module) = queue
                .lock()
                .item_mut(id)
                .and_then(|i| i.outputs.get_mut(index))
        {
            module.set_picked(&path);
            module.naming = Default::default();
        }
        true
    }

    fn menu(&mut self, ui: &mut egui::Ui, _cx: &mut PanelContext<'_>) {
        self.columns.menu(ui, COLUMNS);
    }

    fn save_state(&self) -> Option<serde_json::Value> {
        Some(serde_json::to_value(&self.columns).unwrap())
    }

    fn tab(&self, _cx: &PanelContext<'_>) -> TabInfo {
        TabInfo::new(tr("Render Queue"))
    }

    fn ui(&mut self, ui: &mut egui::Ui, cx: &mut PanelContext<'_>) {
        // Inset from the panel's edges like the other panels (#228).
        let pad = bae_ui::theme::metrics::PANEL_PADDING as i8;
        egui::Frame::new()
            .inner_margin(egui::Margin::same(pad))
            .show(ui, |ui| self.contents(ui, cx));
    }
}

impl RenderQueuePanel {
    fn contents(&mut self, ui: &mut egui::Ui, cx: &mut PanelContext<'_>) {
        ui.spacing_mut().item_spacing.y = 2.0;
        let queue = shared(cx.resources);
        let (running, queued) = {
            let mut q = queue.lock();
            let repaint = ui.ctx().clone();
            q.set_repaint(move || repaint.request_repaint());
            let attention = ui.ctx().clone();
            q.set_attention(move || {
                attention.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(
                    egui::UserAttentionType::Informational,
                ));
            });
            let selected = q
                .items()
                .iter()
                .map(|i| i.id)
                .filter(|id| self.views.get(id).is_some_and(|v| v.selected))
                .collect();
            q.set_selected(selected);
            (q.is_running(), q.queued())
        };
        // Post-Render Action, once per finished item (none after a failed
        // or stopped render): Set Proxy (File ▸ Create Proxy), Import, and
        // Import & Replace Usage (Composition ▸ Pre-render…).
        let finished: Vec<(PostRender, PathBuf, FrameRate, bool)> = queue
            .lock()
            .items_mut()
            .iter_mut()
            .filter_map(|i| match &i.status {
                ItemStatus::Done { first, .. } if i.post_render != PostRender::None => {
                    let straight = i.outputs.first().is_some_and(QueueOutput::is_straight);
                    let action = std::mem::take(&mut i.post_render);
                    let rate = i.frames((i.start, i.end)).rate;
                    Some((action, first.clone(), rate, straight))
                }
                _ => None,
            })
            .collect();
        for (action, file, rate, straight) in finished {
            match action {
                PostRender::None => {}
                PostRender::Import => {
                    crate::import::import_rendered(cx, &file, rate, straight, None)
                }
                PostRender::ImportReplace(item) => {
                    crate::import::import_rendered(cx, &file, rate, straight, Some(&item))
                }
                PostRender::SetProxy(item) => crate::import::set_proxy_to(cx, &item, &file),
            }
        }
        let store = cx.resources.get::<Arc<Store>>();
        let library = store.and_then(|s| s.snapshot());
        if let (Some(editor), Some(store)) = (&mut self.file_editor, store)
            && editor.show(ui, cx, store, &queue)
        {
            self.file_editor = None;
        }
        let project = cx
            .resources
            .get::<bae_ui::files::ProjectFile>()
            .and_then(|p| p.named());
        if let Some((id, module, dialog)) = &mut self.naming
            && let Some(store) = store
            && dialog.show(ui, store)
        {
            if dialog.saved
                && let Some(item) = queue.lock().item_mut(*id)
            {
                let name = Some(dialog.name.trim().to_owned());
                if let Some(index) = module {
                    if let Some(output) = item.outputs.get_mut(*index) {
                        output.template = name;
                    }
                } else {
                    item.render_template = name;
                }
            }
            self.naming = None;
        }
        let current = {
            let q = queue.lock();
            q.items().iter().find_map(|i| match i.status {
                ItemStatus::Rendering { done, total } => Some((
                    i.comp_name.clone(),
                    i.started,
                    (
                        done,
                        total,
                        i.started
                            .and_then(|t| t.elapsed().ok())
                            .map_or(0.0, |d| d.as_secs_f64()),
                    ),
                )),
                _ => None,
            })
        };
        let progress = chrome::Progress {
            running,
            current: current.as_ref().map(|c| c.2),
            queued,
        };
        match chrome::current_render(ui, &progress, &mut self.details) {
            // `start` locks the queue itself.
            Some(chrome::BarAction::Render) => {
                render(cx);
            }
            Some(chrome::BarAction::Stop) => {
                queue.lock().stop();
            }
            None => {}
        }
        if self.details
            && let Some((comp, _, (done, total, _))) = &current
        {
            ui.label(format!("{comp}  ·  {done} / {total}"));
        }
        let error = queue.lock().error().map(str::to_owned);
        if let Some(error) = error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        let mut open = None;
        let mut q = queue.lock();
        let panel_width = ui.available_width();
        let visible: Vec<&Column> = COLUMNS.iter().filter(|c| self.columns.visible(c)).collect();
        egui::ScrollArea::horizontal()
            .id_salt("queue_columns")
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.set_min_width(panel_width);
                ui.spacing_mut().item_spacing.y = 0.0;
                let columns = &mut self.columns;
                chrome::header(ui, &visible, |resp, col| {
                    crate::common::context_menu(resp, &mut |ui| {
                        columns.header_menu(ui, COLUMNS, col)
                    });
                });
                if q.items().is_empty() {
                    ui.add_space(6.0);
                    ui.weak(tr(
                        "Add a composition with Composition > Add to Render Queue.",
                    ));
                    return;
                }
                let mut command = None;
                let mut select = None;
                // No scroll area of its own: the dock scrolls a panel that does not fit
                // (AE opens the Render Queue in the short Timeline frame).
                for (i, item) in q.items_mut().iter_mut().enumerate() {
                    let comp = bae_motion::query::comp_info(cx.stage, &item.comp);
                    if let Some(comp) = &comp {
                        item.follow(comp);
                    }
                    let view = self.views.entry(item.id).or_default();
                    ui.push_id(item.id, |ui| {
                        item_ui(
                            ui,
                            i + 1,
                            item,
                            comp.as_ref(),
                            &visible,
                            library.as_deref(),
                            project.as_deref(),
                            view,
                            &self.disk,
                            &mut command,
                            &mut open,
                            &mut select,
                        );
                    });
                }
                if let Some((id, mods)) = select {
                    let order: Vec<u64> = q.items().iter().map(|i| i.id).collect();
                    self.pick(&order, |picks, selected| {
                        picks.click(selected, &order, &id, mods);
                    });
                }
                if let Some((id, action)) = command {
                    match action {
                        // On the queue itself: the global Duplicate is routed by
                        // focus and could duplicate the selected layers instead.
                        ItemAction::Duplicate | ItemAction::DuplicateWithName => {
                            q.duplicate(id, action == ItemAction::DuplicateWithName)
                        }
                        ItemAction::Remove => {
                            q.remove(id);
                        }
                        ItemAction::RenderAgain => q.requeue(id),
                        ItemAction::RevealOutput => {
                            if let Some(file) = q
                                .items()
                                .iter()
                                .find(|i| i.id == id)
                                .and_then(rendered_file)
                            {
                                bae_platform::reveal(file);
                            }
                        }
                        ItemAction::AddOutput | ItemAction::Reveal => cx.invoke_with(
                            action.action_id(),
                            serde_json::json!({ "queue_item": id }),
                        ),
                    }
                }
            });
        let live: std::collections::HashSet<u64> = q.items().iter().map(|i| i.id).collect();
        self.views.retain(|id, _| live.contains(id));
        if q.is_running() {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(100));
        }
        // AE's batch footer, at the bottom of the panel.
        let rest = ui.available_height();
        if rest.is_finite() && rest > 30.0 {
            ui.add_space(rest - chrome::FOOTER_H - 1.0);
        }
        chrome::rule(ui);
        let started = current.as_ref().and_then(|c| c.1).map(crate::dates::moment);
        // (Nothing while nothing renders.)
        let ram = q.is_running().then(chrome::ram).flatten();
        chrome::footer(
            ui,
            if q.is_running() { tr("Rendering") } else { "" },
            ram.as_deref(),
            started.as_deref(),
            current.as_ref().map(|c| c.2.2),
        );
        drop(q);
        // The item's settings links (the dialogs read the queue themselves).
        match open {
            Some((id, QueueLink::RenderSettings)) => crate::dialogs::render_settings(cx, id),
            Some((id, QueueLink::Output(module))) => crate::dialogs::output_module(cx, id, module),
            Some((_, QueueLink::NameFile(editor))) => self.file_editor = Some(editor),
            Some((_, QueueLink::DefaultNaming(pattern))) => {
                if let Some(store) = store
                    && let Err(e) = store.save("", &Template::DefaultFilename(pattern))
                {
                    queue.lock().set_error(Some(templates::error_text(e)));
                }
            }
            Some((id, QueueLink::Make(module, template))) => {
                self.naming = Some((id, module, NameDialog::new(template)));
            }
            Some((id, QueueLink::File(module))) => cx.invoke_with(
                CHOOSE_OUTPUT,
                serde_json::json!({"item": id, "module":module}),
            ),
            None => {}
        }
    }
}

/// Asks the disk whether a path is a folder (in tests: something that counts).
#[derive(Clone)]
struct Disk(Arc<dyn Fn(&Path) -> bool + Send + Sync>);

impl Default for Disk {
    fn default() -> Self {
        Self(Arc::new(Path::is_dir))
    }
}

impl std::fmt::Debug for Disk {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Disk")
    }
}

/// Where an output will go, for the panel. That is drawn many times a second and must not wait
/// for a disk: a share that is gone takes seconds to answer. It is asked once for each output,
/// format, comp and state, on a thread of its own; until it has answered the path counts as
/// that of a file.
#[derive(Debug, Default)]
struct Place {
    of: Option<(
        String,
        ExportFormat,
        String,
        std::mem::Discriminant<ItemStatus>,
    )>,
    answer: Arc<OnceLock<bool>>,
    answered: bool,
    /// The whole path; `None` without an output.
    path: Option<PathBuf>,
}

impl Place {
    fn follow(
        &mut self,
        module: &QueueOutput,
        comp: &str,
        state: std::mem::Discriminant<ItemStatus>,
        disk: &Disk,
        ctx: &egui::Context,
    ) {
        let same = self.of.as_ref().is_some_and(|(output, format, name, of)| {
            *output == module.output && *format == module.format && name == comp && *of == state
        });
        let given = Path::new(&module.output);
        let find = |folder: bool, asked: &mut Option<PathBuf>| {
            let there = std::cell::RefCell::new(None);
            let path = output_path_if(given, module.format, comp, |path| {
                *there.borrow_mut() = Some(path.to_owned());
                folder
            });
            *asked = there.into_inner();
            path.ok()
        };
        if !same {
            let mut asked = None;
            self.path = find(false, &mut asked);
            self.of = Some((module.output.clone(), module.format, comp.to_owned(), state));
            self.answer = Arc::default();
            // (Nothing to ask when the text says it.)
            self.answered = asked.is_none();
            if let Some(path) = asked {
                let (disk, answer, ctx) = (disk.clone(), self.answer.clone(), ctx.clone());
                let asks = std::thread::Builder::new().name("bae-output-folder".into());
                let asks = asks.spawn(move || {
                    let _ = answer.set((disk.0)(&path));
                    ctx.request_repaint();
                });
                if let Err(error) = asks {
                    tracing::warn!("not asked what an output is: {error}");
                }
            }
        } else if !self.answered
            && let Some(&folder) = self.answer.get()
        {
            self.answered = true;
            if folder {
                self.path = find(true, &mut None);
            }
        }
    }

    /// The path when it is not where `output` says: that is a folder, or not a whole path.
    /// (Another extension is told by itself, [`extension_follows_format`].)
    fn other_than(&self, output: &str) -> Option<&Path> {
        let path = self.path.as_deref()?;
        (path.parent() != Path::new(output).parent()).then_some(path)
    }
}

/// The extension the output will get when the typed one does not match the
/// format (`None` when it matches or there is none yet).
fn extension_follows_format(output: &str, format: ExportFormat) -> Option<&'static str> {
    let ext = Path::new(output.trim()).extension()?;
    let typed = ExportFormat::parse(&ext.to_string_lossy().to_ascii_lowercase())?;
    (typed.extension() != format.extension()).then(|| format.extension())
}

enum QueueLink {
    RenderSettings,
    Output(usize),
    File(usize),
    Make(Option<usize>, Template),
    NameFile(filenames::Editor),
    DefaultNaming(String),
}

const CHOOSE_OUTPUT: &str = "motion.render_queue.choose_output";

/// Twirl state of a render item's rows.
#[derive(Debug, Default)]
struct ItemView {
    /// The item's twirl is closed (AE adds items open).
    collapsed: bool,
    /// The item is selected (a click; Shift or Cmd/Ctrl adds). Delete removes
    /// the selected items.
    selected: bool,
    /// The Render Settings row's twirl is open.
    settings: bool,
    /// Output modules whose twirl is open.
    modules: std::collections::HashSet<usize>,
    /// Where the longest template name of its rows ends, from the row's left.
    links_end: f32,
    /// Where its outputs will go.
    places: Vec<Place>,
}

/// What to say when all of a render is over, wherever the user looks, and what to do about it:
/// nothing once every item was stopped by hand.
fn over(items: &[&QueueItem]) -> Option<serde_json::Value> {
    let failed: Vec<_> = (items.iter())
        .filter_map(|item| match &item.status {
            ItemStatus::Failed(why) => Some((item, why)),
            _ => None,
        })
        .collect();
    if let [(item, why), rest @ ..] = failed.as_slice() {
        let place = item.written().first().map(|p| p.display().to_string());
        let mut text = tr("“{file}” was not exported: {why}")
            .replace("{file}", place.as_deref().unwrap_or(&item.comp_name))
            .replace("{why}", why);
        if !rest.is_empty() {
            text += &tr(" ({n} more failed)").replace("{n}", &rest.len().to_string());
        }
        return Some(serde_json::json!({ "text": text, "stays": true, "action": {
            "label": tr("Render Queue"),
            "id": bae_ui::action::ids::SHOW_PANEL,
            "params": { "panel": "render_queue" },
        }}));
    }
    let done = items.iter().filter_map(|item| match &item.status {
        ItemStatus::Done { first, .. } => Some(first),
        _ => None,
    });
    let done: Vec<_> = done.collect();
    let last = done.last()?;
    let text = match done.len() {
        1 => tr("Exported to “{file}”.").to_owned(),
        n => tr("{n} exports are done. The last one is “{file}”.").replace("{n}", &n.to_string()),
    };
    Some(serde_json::json!({
        "text": text.replace("{file}", &last.display().to_string()), "stays": true, "action": {
            "label": tr(reveal_label()),
            "id": bae_ui::action::ids::REVEAL_FILE,
            "params": { "path": last },
        },
    }))
}

/// The file a finished (or stopped) render wrote first.
fn rendered_file(item: &QueueItem) -> Option<&Path> {
    match &item.status {
        ItemStatus::Done { first, .. } => Some(first),
        ItemStatus::Stopped { first, .. } => first.as_deref(),
        _ => None,
    }
}

/// Left edge (from the row's left) of the + and − buttons, as in AE; the Log
/// and Output To titles come after them.
const STEP_BOXES: f32 = 336.0;

/// Width of the widest of `titles` (row titles are right-aligned to it).
fn title_width(ui: &egui::Ui, titles: &[&str]) -> f32 {
    let font = chrome::bold(ui.ctx(), bae_ui::theme::metrics::FONT_SIZE);
    let width = |title: &&str| {
        let text = (*title).to_owned();
        let galley = ui
            .painter()
            .layout_no_wrap(text, font.clone(), egui::Color32::WHITE);
        galley.size().x
    };
    titles.iter().map(width).fold(0.0, f32::max) + 2.0
}

/// A Render Settings / Output Module row with a rule under it.
fn sub_row<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui, f32) -> R) -> R {
    let width = ui.available_width();
    let left = ui.cursor().left();
    let inner = ui
        .allocate_ui_with_layout(
            egui::vec2(width, chrome::ROW_H),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.set_min_size(egui::vec2(width, chrome::ROW_H));
                ui.spacing_mut().item_spacing.x = 4.0;
                add(ui, left)
            },
        )
        .inner;
    chrome::rule(ui);
    inner
}

/// A right-aligned row title ("Render Settings:").
fn row_title(ui: &mut egui::Ui, text: &str, width: f32) {
    ui.allocate_ui_with_layout(
        egui::vec2(width, chrome::ROW_H),
        egui::Layout::right_to_left(egui::Align::Center),
        |ui| {
            let font = chrome::bold(ui.ctx(), bae_ui::theme::metrics::FONT_SIZE);
            ui.label(egui::RichText::new(text).font(font))
        },
    );
}

/// Moves the row's cursor to `x` (at least `gap` after what is there).
fn skip_to(ui: &mut egui::Ui, x: f32, gap: f32) {
    let at = ui.cursor().left();
    ui.add_space((x - at).max(gap));
}

/// `path` after `title`, in as many lines as it needs; a click shows it in its folder.
fn whole_path(ui: &mut egui::Ui, title: &str, path: &Path) {
    ui.horizontal_wrapped(|ui| {
        ui.add_space(18.0);
        ui.label(egui::RichText::new(title).color(color::TEXT_DIM));
        let link = ui.link(path.display().to_string());
        bae_ui::a11y::value_source(&link, bae_ui::a11y::VERBATIM_VALUE);
        if link.on_hover_text(tr(reveal_label())).clicked() {
            bae_platform::reveal_nearest(path.to_owned());
        }
    });
}

/// A twirled-open row's details, dim and indented under the row title.
fn details(ui: &mut egui::Ui, indent: f32, text: &str) {
    sub_row(ui, |ui, _| {
        ui.add_space(indent);
        ui.add(egui::Label::new(egui::RichText::new(text).color(color::TEXT_DIM)).truncate());
    });
}

#[allow(clippy::too_many_arguments)]
fn item_ui(
    ui: &mut egui::Ui,
    number: usize,
    item: &mut QueueItem,
    comp: Option<&CompInfo>,
    columns: &[&Column],
    library: Option<&Library>,
    project: Option<&Path>,
    view: &mut ItemView,
    disk: &Disk,
    command: &mut Option<(u64, ItemAction)>,
    open: &mut Option<(u64, QueueLink)>,
    select: &mut Option<(u64, egui::Modifiers)>,
) {
    let rendering = matches!(item.status, ItemStatus::Rendering { .. });
    let editable = matches!(
        item.status,
        ItemStatus::Queued | ItemStatus::Failed(_) | ItemStatus::Stopped { .. }
    );
    // Screen-reader names carry the item ("Render Item 1 “Comp 1” · Output To"):
    // two items show the same controls, possibly for the same comp (#128).
    let item_ctx = tr("Render Item {n} “{comp}”")
        .replace("{n}", &number.to_string())
        .replace("{comp}", &item.comp_name);
    let name = |what: &str| bae_ui::a11y::context(&[&item_ctx, tr(what)]);
    // Row titles: right-aligned, the left ones after the twirl, the right ones
    // ending where the Log / Output To fields start.
    let title_w = title_width(ui, &[tr("Render Settings:"), tr("Output Module:")]);
    let right_w = title_width(ui, &[tr("Log:"), tr("Output To:")]);
    let indent = 18.0 + 14.0 + 4.0 + title_w + 4.0;
    // The second group stays where AE has it unless a template's name is longer.
    let second = STEP_BOXES.max(view.links_end + 16.0);
    let mut links_end: f32 = 0.0;

    // AE's columns on a gray row; a right click opens the item menu.
    let width = columns
        .iter()
        .map(|c| c.width)
        .sum::<f32>()
        .max(ui.available_width());
    let (row, row_resp) =
        ui.allocate_exact_size(egui::vec2(width, chrome::ROW_H), egui::Sense::click());
    let row_resp = row_resp.labeled(egui::WidgetType::Other, &item_ctx);
    if row_resp.clicked() || (row_resp.secondary_clicked() && !view.selected) {
        let mods = match row_resp.clicked() {
            true => ui.input(|i| i.modifiers),
            false => egui::Modifiers::NONE,
        };
        *select = Some((item.id, mods));
    }
    ui.painter().rect_filled(row, 0.0, chrome::ITEM_ROW);
    let mut x = row.left();
    for col in columns {
        let cell = egui::Rect::from_min_size(
            egui::pos2(x, row.top()),
            egui::vec2(col.width, chrome::ROW_H),
        );
        x += col.width;
        let mut cell_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(cell)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        cell_ui.set_clip_rect(cell.intersect(ui.clip_rect()));
        let ui = &mut cell_ui;
        let text = match col.title {
            "Render" => {
                let mut expanded = !view.collapsed;
                ui.add_space(1.0);
                if chrome::twirl(
                    ui,
                    &mut expanded,
                    &bae_ui::a11y::context(&[&item_ctx, tr("Expand")]),
                )
                .changed()
                {
                    view.collapsed = !expanded;
                }
                ui.add_space((col.width / 2.0 - 21.0).max(4.0));
                ui.add_enabled_ui(!rendering, |ui| {
                    let mut render = item.render;
                    if bae_ui::widgets::checkbox(ui, &mut render, "")
                        .labeled_toggle(egui::WidgetType::Checkbox, &name("Render"), render)
                        .changed()
                    {
                        item.render = render;
                    }
                });
                continue;
            }
            "Label" => {
                ui.add_space(3.0);
                let (r, resp) =
                    ui.allocate_exact_size(egui::vec2(13.0, 13.0), egui::Sense::click());
                bae_ui::icons::swatch(ui.painter(), r.center(), 12.0, chrome::SWATCH_BORDER);
                bae_ui::icons::swatch(
                    ui.painter(),
                    r.center(),
                    10.0,
                    bae_ui::theme::label_color(item.label),
                );
                egui::Popup::menu(&resp).show(|ui| {
                    for i in 0..bae_ui::theme::LABELS.len() {
                        if ui
                            .selectable_value(&mut item.label, i, bae_ui::theme::label_name(i))
                            .clicked()
                        {
                            ui.close();
                        }
                    }
                });
                continue;
            }
            "#" => number.to_string(),
            "Comp Name" => item.comp_name.clone(),
            "Status" => match &item.status {
                ItemStatus::Queued if item.outputs.iter().any(|o| o.output.trim().is_empty()) => {
                    tr("Needs Output").to_owned()
                }
                ItemStatus::Queued => {
                    tr(if item.render { "Queued" } else { "Unqueued" }).to_owned()
                }
                ItemStatus::Rendering { done, total } => {
                    format!("{} {done}/{total}", tr("Rendering"))
                }
                ItemStatus::Done { warnings, .. } if !warnings.is_empty() => {
                    tr("Done (with Warnings)").to_owned()
                }
                ItemStatus::Done { .. } => tr("Done").to_owned(),
                ItemStatus::Failed(_) => tr("Failed").to_owned(),
                ItemStatus::Stopped { done, total, .. } => tr("Stopped ({done}/{total} frames)")
                    .replace("{done}", &done.to_string())
                    .replace("{total}", &total.to_string()),
            },
            "Started" => item
                .started
                .map(crate::dates::moment)
                .unwrap_or_else(|| "-".to_owned()),
            "Render Time" => {
                let secs = match item.status {
                    ItemStatus::Done { seconds, .. } => Some(seconds),
                    ItemStatus::Rendering { .. } => item
                        .started
                        .and_then(|t| t.elapsed().ok())
                        .map(|t| t.as_secs_f64()),
                    _ => None,
                };
                secs.map_or_else(|| "-".to_owned(), |s| format!("{s:.1} s"))
            }
            "Estimated Time" => match item.status {
                ItemStatus::Rendering { done, total } if done > 0 => item
                    .started
                    .and_then(|t| t.elapsed().ok())
                    .map(|t| {
                        format!(
                            "{:.1} s",
                            t.as_secs_f64() * (total - done) as f64 / done as f64
                        )
                    })
                    .unwrap_or_default(),
                _ => String::new(),
            },
            "Comment" => {
                ui.add_space(4.0);
                ui.add(
                    egui::TextEdit::singleline(&mut item.comment)
                        .frame(egui::Frame::NONE)
                        .desired_width(col.width - 8.0),
                );
                continue;
            }
            "Notify" => {
                ui.add_space((col.width / 2.0 - 6.0).max(4.0));
                bae_ui::widgets::checkbox(ui, &mut item.notify, "");
                continue;
            }
            "Comp Size" => comp
                .map(|c| format!("{} × {}", c.width, c.height))
                .unwrap_or_default(),
            "Frames" => item.frame_count().to_string(),
            "Duration" => bae_ui::widgets::timecode(item.end - item.start + 1, item.rate.as_f64()),
            _ => unreachable!(),
        };
        // AE marks a selected item by its name.
        if view.selected && col.title == "Comp Name" {
            let field = cell.with_max_x(cell.right() - 1.0);
            ui.painter().rect_filled(field, 0.0, color::NAME_FIELD);
            ui.add_space(5.0);
            let font = chrome::bold(ui.ctx(), bae_ui::theme::metrics::FONT_SIZE);
            let text = egui::RichText::new(text).font(font);
            ui.add(egui::Label::new(text.color(color::NAME_TEXT)).truncate());
            continue;
        }
        ui.add_space(5.0);
        ui.add(egui::Label::new(text).truncate());
    }
    chrome::rule(ui);
    let has_comp = comp.is_some();
    let file = rendered_file(item).is_some();
    let rendered = !matches!(item.status, ItemStatus::Queued);
    crate::common::context_menu(&row_resp, &mut |ui| {
        if let Some(action) = ItemAction::menu(ui, rendered, |action| match action {
            ItemAction::Reveal => has_comp,
            ItemAction::RevealOutput => file,
            _ => !rendering,
        }) {
            *command = Some((item.id, action));
        }
    });
    if let ItemStatus::Failed(message) = &item.status {
        ui.colored_label(ui.visuals().error_fg_color, message);
        if let Some(path) = item.written().first() {
            whole_path(ui, tr("Not written:"), path);
        }
    }
    // AE has the name alone, and greys it: where it is, is what people ask.
    if let Some(path) = rendered_file(item) {
        whole_path(ui, tr("Saved to:"), path);
        for path in item.written().iter().skip(1) {
            whole_path(ui, tr("Saved to:"), path);
        }
    }
    if let ItemStatus::Done { warnings, .. } = &item.status {
        for w in warnings {
            ui.colored_label(ui.visuals().warn_fg_color, w);
        }
    }
    if view.collapsed {
        return;
    }

    // Render Settings: template arrow, link; Log.
    ui.add_enabled_ui(editable, |ui| {
        sub_row(ui, |ui, left| {
            ui.add_space(18.0);
            chrome::twirl(
                ui,
                &mut view.settings,
                &bae_ui::a11y::context(&[&item_ctx, tr("Render Settings"), tr("Expand")]),
            );
            row_title(ui, tr("Render Settings:"), title_w);
            let render = comp.map(|_| templates::Render::capture(item));
            let mut rs: Vec<_> = RS_TEMPLATES
                .iter()
                .map(|(label, resolution, ..)| (tr(label), resolution.is_some() && comp.is_some()))
                .collect();
            if let Some(lib) = library {
                rs.extend(lib.render.keys().map(|n| (n.as_str(), comp.is_some())));
            }
            let selected = render
                .as_ref()
                .and_then(|r| templates::render_name(item, r, library));
            let render_label = selected.unwrap_or_else(|| tr("Custom")).to_owned();
            let id = egui::Id::new(("rq-rs-templates", item.id));
            match template_menu(
                ui,
                id,
                &name("Render Settings Templates"),
                rs,
                selected,
                library.is_some() && render.is_some(),
            ) {
                Some(TemplatePick::Name(n)) => {
                    if let Some(comp) = comp {
                        templates::apply_render(item, comp, library, &n);
                    }
                }
                Some(TemplatePick::Custom) => *open = Some((item.id, QueueLink::RenderSettings)),
                Some(TemplatePick::Save) => {
                    if let Some(s) = render {
                        *open = Some((item.id, QueueLink::Make(None, Template::Render(s))));
                    }
                }
                None => {}
            }
            let link = bae_ui::widgets::link(ui, &render_label)
                .labeled(egui::WidgetType::Link, &name("Render Settings"));
            links_end = links_end.max(link.rect.right() - left);
            if link.clicked() {
                *open = Some((item.id, QueueLink::RenderSettings));
            }
            skip_to(ui, left + second + 36.0, 12.0);
            row_title(ui, tr("Log:"), right_w);
            let label = tr(LogMode::ALL.iter().find(|(m, _)| *m == item.log).unwrap().1);
            chrome::field_menu(ui, 114.0, label, &name("Log"), |ui| {
                for (mode, title) in LogMode::ALL {
                    if ui.radio_value(&mut item.log, mode, tr(title)).clicked() {
                        ui.close();
                    }
                }
            });
        });
    });
    if view.settings {
        details(
            ui,
            indent,
            &format!("{} {} – {}", tr("Time Span:"), item.start, item.end),
        );
        let layers = item.layers;
        let of = |set: SwitchUse| label_of(&SWITCH_USES, &set);
        for (title, set) in [
            ("Quality:", label_of(&QUALITIES, &layers.quality)),
            ("Effects:", label_of(&EFFECT_USES, &layers.effects)),
            ("Solo Switches:", label_of(&LAYER_USES, &layers.solo)),
            ("Guide Layers:", label_of(&LAYER_USES, &layers.guides)),
            ("Motion Blur:", of(item.motion_blur)),
            ("Frame Blending:", of(item.frame_blending)),
        ] {
            details(ui, indent, &format!("{} {}", tr(title), tr(set)));
        }
        if let Some(rate) = item.frame_rate {
            let rate = crate::dialogs::fields::trimmed(rate.as_f64(), 2);
            details(ui, indent, &format!("{} {rate}", tr("Frame Rate:")));
        }
    }
    if let Some(path) = &item.log_file {
        let link = ui.link(path.display().to_string());
        bae_ui::a11y::value_source(&link, bae_ui::a11y::VERBATIM_VALUE);
        if link.clicked() {
            bae_platform::reveal(path);
        }
    }

    // Output Modules: template arrow, link; + −, Output To.
    let id = item.id;
    let multiple = item.outputs.len() > 1;
    let count = item.outputs.len();
    let comp_name = item.comp_name.clone();
    let written = item.written().to_vec();
    let mut remove_output = None;
    let state = std::mem::discriminant(&item.status);
    view.places.resize_with(item.outputs.len(), Place::default);
    for (index, module) in item.outputs.iter_mut().enumerate() {
        // What was rendered is where it was written; the others are where they will be.
        let place = match editable {
            true => {
                let place = &mut view.places[index];
                place.follow(module, &comp_name, state, disk, ui.ctx());
                place.path.clone()
            }
            false => written.get(index).cloned(),
        };
        let place = place.as_deref();
        ui.push_id(("output_module", index), |ui| {
            let module_name =
                multiple.then(|| tr("Output Module {n}").replace("{n}", &(index + 1).to_string()));
            let name = |what: &str| match &module_name {
                Some(module) => bae_ui::a11y::context(&[&item_ctx, module, tr(what)]),
                None => name(what),
            };
            let mut twirled = view.modules.contains(&index);
            let follows = extension_follows_format(&module.output, module.format);
            ui.add_enabled_ui(editable, |ui| {
                sub_row(ui, |ui, left| {
                    ui.add_space(18.0);
                    if chrome::twirl(
                        ui,
                        &mut twirled,
                        &bae_ui::a11y::context(&[&name("Output Module"), tr("Expand")]),
                    )
                    .changed()
                    {
                        if twirled {
                            view.modules.insert(index);
                        } else {
                            view.modules.remove(&index);
                        }
                    }
                    row_title(ui, tr("Output Module:"), title_w);
                    let mut om: Vec<_> = OM_TEMPLATES
                        .iter()
                        .map(|(n, t)| (tr(n), t.is_some_and(|(f, ..)| ui_format_available(f))))
                        .collect();
                    if let Some(lib) = library {
                        om.extend(lib.outputs.iter().map(|(name, p)| {
                            (
                                name.as_str(),
                                p.settings().is_some_and(|(f, ..)| ui_format_available(f)),
                            )
                        }));
                    }
                    let selected = templates::output_name(module, library);
                    let format = tr(format_label(module.format));
                    let output_label = match selected {
                        Some(name) if module.format == ExportFormat::Png => {
                            format!("{name} ({format})")
                        }
                        _ => selected.unwrap_or(format).to_owned(),
                    };
                    let popup_id = egui::Id::new(("rq-om-templates", id, index));
                    match template_menu(
                        ui,
                        popup_id,
                        &name("Output Module Templates"),
                        om,
                        selected,
                        library.is_some(),
                    ) {
                        Some(TemplatePick::Custom) => *open = Some((id, QueueLink::Output(index))),
                        Some(TemplatePick::Save) => {
                            *open = Some((
                                id,
                                QueueLink::Make(
                                    Some(index),
                                    Template::Output(templates::Output::capture(module)),
                                ),
                            ))
                        }
                        Some(TemplatePick::Name(name)) => {
                            templates::apply_output(module, library, &name);
                        }
                        None => {}
                    }
                    let header = bae_ui::widgets::link(ui, &output_label)
                        .labeled(egui::WidgetType::Link, &name("Output Module"));
                    if header.clicked() {
                        *open = Some((id, QueueLink::Output(index)));
                    }
                    // AE's Output Module header menu: Reveal (once the file
                    // exists) and Add Output Module.
                    crate::common::context_menu(&header, &mut |ui| {
                        let file = Path::new(&module.output);
                        if ui
                            .add_enabled(file.exists(), egui::Button::new(tr(reveal_label())))
                            .clicked()
                        {
                            bae_platform::reveal(file);
                            ui.close();
                        }
                        if ui.button(tr("Add Output Module")).clicked() {
                            *command = Some((id, ItemAction::AddOutput));
                            ui.close();
                        }
                    });
                    // AE: + after the last module adds one, − removes this one.
                    links_end = links_end.max(header.rect.right() - left);
                    skip_to(ui, left + second, 12.0);
                    ui.spacing_mut().item_spacing.x = 0.0;
                    if chrome::step_box(ui, true, index + 1 == count)
                        .labeled(egui::WidgetType::Button, &name("Add Output Module"))
                        .clicked()
                    {
                        *command = Some((id, ItemAction::AddOutput));
                    }
                    if chrome::step_box(ui, false, multiple)
                        .labeled(egui::WidgetType::Button, &name("Remove Output Module"))
                        .on_hover_text(tr("Remove Output Module"))
                        .clicked()
                    {
                        remove_output = Some(index);
                    }
                    ui.spacing_mut().item_spacing.x = 4.0;
                    skip_to(ui, left + second + 36.0, 4.0);
                    row_title(ui, tr("Output To:"), right_w);
                    if let Some(comp) = comp {
                        let button =
                            chrome::chevron_box(ui, &name("File Name and Location Templates"));
                        filenames::menu(
                            &button,
                            id,
                            index,
                            module,
                            &filenames::Context {
                                comp,
                                start: item.start,
                                end: item.end,
                                project,
                            },
                            library,
                            open,
                        );
                    }
                    let target_of = Path::new(&module.output);
                    let target = target_of
                        .file_name()
                        .map(|p| p.to_string_lossy())
                        .unwrap_or_default();
                    let file_link = if target.is_empty() {
                        // AE: "Not yet specified" in italics.
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(tr("Not yet specified"))
                                    .italics()
                                    .color(color::ACCENT),
                            )
                            .sense(egui::Sense::click()),
                        )
                    } else {
                        bae_ui::widgets::link(ui, target.as_ref())
                    }
                    .labeled_value(
                        egui::WidgetType::Link,
                        &name("Output To"),
                        &module.output,
                    );
                    // The path is the user's, not UI text to translate.
                    bae_ui::a11y::value_source(&file_link, bae_ui::a11y::FILE_NAME_VALUE);
                    if let Some(path) = place {
                        // (Its text is made while the pointer is on it.)
                        file_link.clone().on_hover_ui(|ui| {
                            ui.label(path.display().to_string());
                        });
                    }
                    if file_link.clicked() {
                        *open = Some((id, QueueLink::File(index)));
                    }
                });
            });
            if twirled {
                let mut text = format!(
                    "{} {}  ·  {} {}",
                    tr("Format:"),
                    tr(format_label(module.format)),
                    tr("Channels:"),
                    channels_label(module.channels)
                );
                if has_bit_rate(module.format) {
                    text += &format!(
                        "  ·  {} {} Mbps",
                        tr("Target Bitrate:"),
                        module.bit_rate_mbps
                    );
                    if module.holds_bit_rate() {
                        text += ", CBR";
                    }
                }
                details(ui, indent, &text);
            }
            if editable && let Some(path) = view.places[index].other_than(&module.output) {
                let text = tr("The file will be “{file}”.");
                details(
                    ui,
                    indent,
                    &text.replace("{file}", &path.display().to_string()),
                );
            }
            // AE: the format decides the extension.
            if let Some(extension) = follows {
                details(
                    ui,
                    indent,
                    &tr("The file will be saved as .{ext} to match the format.")
                        .replace("{ext}", extension),
                );
            }
        });
    }
    if view.links_end != links_end {
        view.links_end = links_end;
        ui.ctx().request_repaint();
    }
    if let Some(i) = remove_output {
        item.outputs.remove(i);
    }
}

/// Chinese strings of this module (keys are the English text, see
/// `bae_ui::i18n`).
pub(crate) const ZH: &[(&str, &str)] = &[
    (
        BARS_MISSING,
        "“{file}”的文件丢失，渲染成了彩条（图层 {layers}，第 {frames} 帧）",
    ),
    (
        BARS_UNREADABLE,
        "“{file}”读不出来，渲染成了彩条（图层 {layers}，第 {frames} 帧）：{why}",
    ),
    (
        NO_CONSTANT_BIT_RATE,
        "这台电脑的编码器没有固定码率，已按 VBR 导出",
    ),
    (
        FONT_MISSING,
        "这台电脑没有字体“{font}”，用别的字体画的（图层 {layers}）",
    ),
    ("Duplicate (Render Item)", "复制"),
    ("Duplicate With File Name", "与文件名一起复制"),
    ("Remove Output Module", "移除输出模块"),
    ("Plus Settings", "增加设置"),
    ("Plus Per Frame Info", "增加每帧信息"),
    ("Not yet specified", "未指定"),
    ("Output Movie To", "将影片输出到"),
    (
        "Output modules must use different files.",
        "每个输出模块需要使用不同的文件。",
    ),
    ("Video Codec", "视频编解码器"),
    ("Save Frame As File", "帧另存为文件"),
    // AE 26's Render Queue (渲染队列) terms.
    ("Needs Output", "需要输出"),
    ("Current Render", "当前渲染"),
    ("(-- of --)", "(--/--)"),
    ("({done} of {total})", "({done}/{total})"),
    ("Message:", "消息:"),
    ("Elapsed:", "已用时间:"),
    ("Remaining:", "剩余时间:"),
    ("{used}% used of {total} GB", "已使用 {total} GB 的 {used}%"),
    ("Renders Started:", "渲染已开始:"),
    ("Total Time Elapsed:", "已用总时间:"),
    ("Output To:", "输出到:"),
    ("Target Bitrate:", "目标比特率:"),
    ("Unqueued", "未加入队列"),
    ("Comp Name", "合成名称"),
    ("Estimated Time", "估计时间"),
    ("Started", "已启动"),
    ("Notify", "通知"),
    ("Status", "状态"),
    ("Render Time:", "渲染时间:"),
    ("Render Settings", "渲染设置"),
    ("Log", "日志"),
    ("Output Module", "输出模块"),
    ("Output Module {n}", "输出模块 {n}"),
    ("Output Module:", "输出模块:"),
    ("Render Settings:", "渲染设置:"),
    ("Best Settings", "最佳设置"),
    ("DV Settings", "DV 设置"),
    ("Draft Settings", "草图设置"),
    ("Multi-Machine Settings", "多机设置"),
    ("Render Settings Templates", "渲染设置模板"),
    ("Output Module Templates", "输出模块模板"),
    ("Make Template...", "创建模板..."),
    ("File Name and Location Templates", "文件名称和位置模板"),
    ("Comp and Output Module Name", "合成和输出模块名称"),
    ("Project and Comp Name", "项目和合成名称"),
    ("Comp Name and Dimensions", "合成名称和尺寸"),
    ("Comp and Frame Range", "合成和帧范围"),
    ("Comp Name and Date/Time", "合成名称和日期/时间"),
    ("Comp Folder and Name", "合成文件夹和名称"),
    ("Comp Name and Aspect Ratio", "合成名称和长宽比"),
    ("Render Next to Project File", "项目文件旁边的渲染"),
    ("Add Property...", "添加属性..."),
    ("Template:", "模板:"),
    ("Please wait.", "请稍候。"),
    ("AIFF 48kHz", "AIFF 48kHz"),
    ("Alpha Only", "仅 Alpha"),
    (
        "H.264 - Match Render Settings - 15 Mbps",
        "H.264 - 匹配渲染设置 - 15 Mbps",
    ),
    (
        "H.264 - Match Render Settings - 40 Mbps",
        "H.264 - 匹配渲染设置 - 40 Mbps",
    ),
    (
        "H.264 - Match Render Settings - 5 Mbps",
        "H.264 - 匹配渲染设置 - 5 Mbps",
    ),
    ("High Quality", "高品质"),
    ("High Quality with Alpha", "具有 Alpha 的高品质"),
    ("Lossless", "无损"),
    ("Lossless with Alpha", "使用 Alpha 无损耗"),
    ("Multi-Machine Sequence", "多机序列"),
    ("Photoshop", "Photoshop"),
    ("TIFF Sequence with Alpha", "带有 Alpha 的 TIFF 序列"),
    ("Log:", "日志:"),
    ("Errors Only", "仅错误"),
    // Render Queue (AE 简体中文界面用词)
    ("Window", "窗口"),
    ("Render Queue", "渲染队列"),
    ("Add to Render Queue", "添加到渲染队列"),
    ("Add Output Module", "添加输出模块"),
    ("Render", "渲染"),
    ("Rendering", "正在渲染"),
    ("Queued", "已加入队列"),
    ("Done", "完成"),
    ("Done (with Warnings)", "完成（有警告）"),
    (
        WITHOUT_OWN_BLUR,
        "效果“{effect}”没有画它自己的运动模糊（第 {frames} 帧）：插件画那层模糊时出错停了。图层移动的模糊照旧",
    ),
    (
        "Effect “{effect}” used {used} of the {asked} pictures its settings ask for (frames {frames}): GPU memory has no room for more",
        "效果“{effect}”需要 {asked} 幅画面，显存放不下，只用了 {used} 幅（第 {frames} 帧）",
    ),
    (
        "Layer “{layer}” has too many shapes to be drawn. It is missing in frames {frames}",
        "图层“{layer}”的图形太多，画不出来，第 {frames} 帧里没有它",
    ),
    (
        "Effect “{effect}” took {memory} of memory and was stopped before the computer ran out. Frames {frames} were rendered without it: try smaller settings",
        "效果“{effect}”占了 {memory} 内存，为了不拖垮电脑已被结束。第 {frames} 帧没有这个效果，请把参数改小再试",
    ),
    ("Failed", "失败"),
    ("Saved to:", "已保存到:"),
    ("Not written:", "没有写出:"),
    ("The file will be “{file}”.", "文件会写到“{file}”。"),
    (
        "“{file}” was not exported: {why}",
        "“{file}”没有导出：{why}",
    ),
    (" ({n} more failed)", "（另外还有 {n} 个失败）"),
    ("Exported to “{file}”.", "已导出到“{file}”。"),
    (
        "{n} exports are done. The last one is “{file}”.",
        "{n} 个都导出好了，最后一个是“{file}”。",
    ),
    (
        "Stopped ({done}/{total} frames)",
        "已停止（{done}/{total} 帧）",
    ),
    ("Stop", "停止"),
    ("Render Again", "重新渲染"),
    ("Format", "格式"),
    ("Output To", "输出到"),
    // Output module (AE 26 输出模块设置)
    ("PNG Sequence", "PNG 序列"),
    ("QuickTime (Animation)", "QuickTime (动画)"),
    ("TIFF Sequence", "TIFF 序列"),
    ("OpenEXR Sequence", "OpenEXR 序列"),
    ("Channels", "通道"),
    ("Target Bitrate", "目标比特率"),
    (
        "This format has no alpha channel.",
        "此格式没有 Alpha 通道。",
    ),
    (
        "BAE cannot yet decode H.264 4:2:2 10-bit on Windows. Convert the footage to ProRes or H.264 4:2:0 first.",
        "Windows 版 BAE 暂时无法解码 H.264 4:2:2 10 位素材。可以先转成 ProRes 或 H.264 4:2:0。",
    ),
    (
        "This H.265 (HEVC) video needs a decoder that this computer does not have.",
        "这台电脑没有 H.265（HEVC）的解码器。",
    ),
    (
        "A hardware HEVC encoder is required.",
        "导出 HEVC 需要硬件编码器。",
    ),
    (
        "The system H.264 encoder is unavailable.",
        "系统 H.264 编码器不可用。",
    ),
    ("Frames", "帧"),
    ("Show in Finder", "在访达中显示"),
    ("Show in Explorer", "在资源管理器中显示"),
    ("Show in Folder", "在文件夹中显示"),
    ("Rendering needs a GPU.", "渲染需要 GPU。"),
    (
        "Choose where to render: Output To is empty.",
        "请选择渲染输出位置：“输出到”为空。",
    ),
    (
        "The frames are outside the composition (0–{last}).",
        "帧范围超出了合成（0–{last}）。",
    ),
    ("The composition no longer exists.", "合成已不存在。"),
    (
        "There is not enough graphics memory for frame {frame}, so the render stopped there. Close other programs that use the graphics card, render at a lower resolution, or turn off Enable Multi-Frame Rendering in Preferences > Memory & CPU, then render again.",
        "第 {frame} 帧显存不够，渲染停在了那里。关掉其他占用显卡的程序，或者降低渲染的分辨率，或者在“首选项 > 内存和 CPU”里关掉“启用多帧渲染”，再渲染一次。",
    ),
    (
        "The GPU stopped drawing, so the frames would come out black. Save the project and restart BAE, then render again.",
        "GPU 已停止绘制，渲染出来的帧会是全黑的。请保存项目、重新启动 BAE 后再渲染。",
    ),
    (
        "The render stopped at frame {frame}: the footage “{file}” could not be read ({reason}). Check the file, or import it again, then render again.",
        "渲染停在了第 {frame} 帧：素材“{file}”读不出来（{reason}）。请检查这个文件，或者重新导入，然后再渲染。",
    ),
    // A render that failed (#302): writing the output, preparing the project.
    (
        "There is not enough disk space to write “{file}”. Free up some space or choose another output folder.",
        "磁盘空间不足，无法写入“{file}”。请清出一些空间，或者换一个输出文件夹。",
    ),
    (
        "You don't have permission to replace “{file}”. Choose another file name, or make the file writable.",
        "没有权限替换“{file}”。请换一个文件名，或者把这个文件改成可写。",
    ),
    (
        "You don't have permission to write to “{folder}”. Choose another output folder.",
        "没有权限写入“{folder}”。请换一个输出文件夹。",
    ),
    (
        "The folder “{folder}” does not exist. Choose another output folder.",
        "文件夹“{folder}”不存在。请换一个输出文件夹。",
    ),
    (
        "The file “{file}” cannot be overwritten because it is used in this render. Choose another file name.",
        "由于文件“{file}”将用于渲染，因此无法被覆盖。请换一个文件名。",
    ),
    (
        "The system's video encoder stopped answering. What was rendered is in “{file}”, but the end of the movie is missing. Restart BAE before you render again.",
        "系统的视频编码器没有反应了。已经渲染的部分在“{file}”里，但影片缺少结尾。请先重启 BAE，再重新渲染。",
    ),
    (
        "{codec} could not be encoded at {size}. Choose HEVC or ProRes, or a smaller size in the output module.",
        "无法用 {codec} 编码 {size} 的画面。请改用 HEVC 或 ProRes，或者在输出模块里把尺寸改小。",
    ),
    (
        "{codec} could not be encoded at {size}. Choose ProRes, or a smaller size in the output module.",
        "无法用 {codec} 编码 {size} 的画面。请改用 ProRes，或者在输出模块里把尺寸改小。",
    ),
    (
        "Another item of this render just wrote “{file}”. Choose another file name.",
        "这次渲染里的另一项刚写过“{file}”。请换一个文件名。",
    ),
    (
        "The file “{file}” already exists. Turn off Skip existing files, or choose another file name.",
        "文件“{file}”已存在。请关掉“跳过现有文件”，或者换一个文件名。",
    ),
    (
        "“{file}” is in use by another program. Close it there, then render again.",
        "“{file}”正被别的程序占用。请在那个程序里关掉它，再重新渲染。",
    ),
    (
        "The path “{file}” is too long. Choose a shorter output folder or file name.",
        "路径“{file}”太长。请换一个短一些的输出文件夹或文件名。",
    ),
    (
        "“{file}” could not be written. The render log has the details.",
        "无法写入“{file}”。详情见渲染日志。",
    ),
    (
        "The project could not be prepared for rendering.",
        "无法准备要渲染的项目。",
    ),
    (
        "The file will be saved as .{ext} to match the format.",
        "文件会按格式保存为 .{ext}。",
    ),
    (
        "Add a composition with Composition > Add to Render Queue.",
        "用“合成 > 添加到渲染队列”添加合成。",
    ),
];

/// Registers this module's Chinese strings and panel (`MotionUiModule::build`).
pub(crate) fn register(app: &mut bae_app::AppBuilder) {
    #[cfg(windows)]
    probe_movie_formats();
    bae_ui::i18n::register(ZH);
    templates::register(app);
    crate::register_panel(
        app,
        "render_queue",
        bae_ui::PanelKind::new("Render Queue", |spawn| {
            Box::new(RenderQueuePanel {
                columns: spawn
                    .state
                    .and_then(|s| serde_json::from_value(s.clone()).ok())
                    .unwrap_or_default(),
                ..Default::default()
            })
        }),
    );
}

#[cfg(test)]
mod motion_blur_test;

#[cfg(test)]
#[cfg(test)]
mod tests {
    use bae_model::{Project, TimeRange, Value};
    use bae_render::LayerSwitchUse;
    use std::sync::Mutex;
    use std::sync::atomic::Ordering;
    use std::time::Instant;

    use super::*;

    /// A layer that could not be drawn is named as the Timeline names it, with its frames; an
    /// effect that failed as before.
    #[test]
    fn a_layer_with_too_many_shapes_is_named() {
        let project = Project::new();
        let missing = |effect: &str, message: &str| bae_render::FailedEffect {
            effect: effect.into(),
            message: message.into(),
            frames: vec![0, 1, 2, 7],
        };
        let layer = missing("/comps/main/layers/Map", bae_render::TOO_MANY_SHAPES);
        assert_eq!(
            failed_effect(&project.stage, &layer),
            tr("Layer “{layer}” has too many shapes to be drawn. It is missing in frames {frames}")
                .replace("{layer}", "Map")
                .replace("{frames}", "0–2, 7")
        );
        let effect = missing("Swarm", "SMART_RENDER failed (515)");
        assert_eq!(failed_effect(&project.stage, &effect), effect.warning());
    }

    fn comp_info(path: &str, name: &str) -> CompInfo {
        CompInfo {
            path: PrimPath::new(path).unwrap(),
            name: name.into(),
            width: 40,
            height: 24,
            pixel_aspect: 1.0,
            frame_rate: FrameRate::FPS_30,
            duration: Time::ONE_SECOND,
            // Frames 3–8: the work area's end is exclusive.
            work_area: TimeRange::new(
                FrameRate::FPS_30.frame_to_time(3),
                FrameRate::FPS_30.frame_to_time(9),
            ),
            bg_color: [0.0, 0.0, 0.0, 1.0],
            display_start: Time::ZERO,
        }
    }

    #[test]
    fn output_names_expand_in_the_selected_module_and_keep_the_folder_stable() {
        let comp = comp_info("/comps/a", "Main: Shot");
        let mut queue = RenderQueue::default();
        let dir = Path::new("render-here");
        let id = queue.add_with_format(&comp, dir, ExportFormat::Png);
        queue.add_output(id);
        let item = queue.item_mut(id).unwrap();
        let first = item.outputs[0].output.clone();
        let module = &mut item.outputs[1];
        let mut ctx = filenames::Context {
            comp: &comp,
            start: 3,
            end: 8,
            project: None,
        };
        assert!(!ctx.apply(module, "[projectFolder]/[compName].[extension]"));
        // One of an older After Effects has a name before it has a file.
        ctx.project = Some(Path::new("Film (converted).aep"));
        assert!(!ctx.apply(module, "[projectFolder]/[compName].[extension]"));
        assert!(ctx.apply(module, "[projectName].[extension]"));
        assert!(
            module.output.contains("Film (converted)"),
            "{}",
            module.output
        );
        ctx.project = None;
        assert!(ctx.apply(module, "[compName]/[width]x[height].[extension]"));
        let named = module.output.clone();
        assert_eq!(
            Path::new(&named),
            dir.join("Main_ Shot").join("40x24_[####].png")
        );
        assert!(ctx.apply(module, "[compName]/[width]x[height].[extension]"));
        assert_eq!(module.output, named);
        let project = std::path::absolute("project/Test.bae").unwrap();
        ctx.project = Some(&project);
        assert!(ctx.apply(
            module,
            "[projectFolder]/[projectName]_[startFrame]-[endFrame].[extension]"
        ));
        assert_eq!(
            Path::new(&module.output),
            project.with_file_name("Test_3-8_[####].png")
        );
        assert_eq!(item.outputs[0].output, first);
    }

    /// CBR on an encoder without a constant bit rate: the item says under
    /// "Done (with Warnings)" that the movie is VBR, in the UI language.
    #[test]
    fn an_encoder_without_cbr_is_told_under_the_item() {
        let stage = Project::new().stage;
        let report = |no_constant_bit_rate| bae_render::ExportReport {
            no_constant_bit_rate,
            ..Default::default()
        };
        assert!(
            bae_render_queue::report_warnings(&stage, &report(false), render_callbacks())
                .is_empty()
        );
        assert_eq!(
            bae_render_queue::report_warnings(&stage, &report(true), render_callbacks()),
            [tr(NO_CONSTANT_BIT_RATE)]
        );
        let chinese = ZH.iter().find(|(en, _)| *en == NO_CONSTANT_BIT_RATE);
        assert_eq!(
            chinese.map(|(_, zh)| *zh),
            Some("这台电脑的编码器没有固定码率，已按 VBR 导出")
        );
    }

    /// Save Frame As ▸ File…: one PNG of the current frame named like AE's;
    /// an Output Module template sets the format, channels and bit rate.
    #[test]
    fn save_frame_as_and_output_module_templates() {
        let mut q = RenderQueue::default();
        let id = q.add_frame(&comp_info("/comps/a", "Main"), Path::new("/renders"), 45);
        let item = q.item_mut(id).unwrap();
        assert_eq!((item.start, item.end), (45, 45));
        assert_eq!(item.resolution, QueueResolution::Current);
        assert_eq!(item.motion_blur, SwitchUse::Current);
        assert_eq!(item.layers, LayerSwitchUse::CURRENT);
        assert!(
            item.outputs[0].output.ends_with("Main (0;00;01;15).png"),
            "{}",
            item.outputs[0].output
        );
        // AE's Lossless is QuickTime Animation, not a PNG.
        assert_eq!(om_template(&item.outputs[0]), None);
        item.outputs[0].set_format(ExportFormat::QuickTimeAnimation);
        assert_eq!(om_template(&item.outputs[0]), Some("Lossless"));
        item.outputs[0].set_format(ExportFormat::Tiff);
        item.outputs[0].channels = Channels::RgbAlpha;
        assert_eq!(
            om_template(&item.outputs[0]),
            Some("TIFF Sequence with Alpha")
        );
    }

    #[test]
    fn status_header_can_hide_and_restore_while_comp_name_stays_visible() {
        let status = COLUMNS.iter().find(|c| c.title == "Status").unwrap();
        let name = COLUMNS.iter().find(|c| c.title == "Comp Name").unwrap();
        let mut columns = Columns::default();
        columns.toggle(status);
        assert!(!columns.visible(status));
        columns.toggle(status);
        columns.toggle(name);
        assert!(columns.visible(status) && columns.visible(name));
        assert!(ZH.contains(&(status.title, "状态")));
        assert!(crate::project::ZH.contains(&("Rename This...", "重命名此项...")));
    }

    /// This module's Chinese, without switching the UI language under other
    /// tests.
    fn zh(en: &str) -> &str {
        ZH.iter()
            .chain(crate::dialogs::replace_files::ZH)
            .find(|(key, _)| *key == en)
            .map_or(en, |(_, zh)| zh)
    }

    /// #302: a render that could not write its output says why in the UI
    /// language, naming the file, without the system's or encoder's text.
    #[test]
    fn write_failures_are_explained_in_the_ui_language() {
        use std::io::{Error, ErrorKind};
        let dir = tempfile::tempdir().unwrap();
        let movie = dir.path().join("满 盘.mov");
        let file = movie.display().to_string();
        let folder = dir.path().display().to_string();
        let write = |source: Error| RenderError::Write {
            path: movie.clone(),
            source,
        };
        let disk_full = (
            format!(
                "There is not enough disk space to write “{file}”. Free up some space or choose another output folder."
            ),
            format!("磁盘空间不足，无法写入“{file}”。请清出一些空间，或者换一个输出文件夹。"),
        );
        let no_permission = (
            format!(
                "You don't have permission to write to “{folder}”. Choose another output folder."
            ),
            format!("没有权限写入“{folder}”。请换一个输出文件夹。"),
        );
        let in_use = (
            format!("“{file}” is in use by another program. Close it there, then render again."),
            format!("“{file}”正被别的程序占用。请在那个程序里关掉它，再重新渲染。"),
        );
        let too_long = (
            format!("The path “{file}” is too long. Choose a shorter output folder or file name."),
            format!("路径“{file}”太长。请换一个短一些的输出文件夹或文件名。"),
        );
        let mut cases = vec![
            // How bae-media reports AVAssetWriter's AVErrorDiskFull.
            (
                write(Error::new(
                    ErrorKind::StorageFull,
                    "AVAssetWriter: cannot append a frame: Disk Full",
                )),
                disk_full.clone(),
            ),
            (
                write(Error::from(ErrorKind::QuotaExceeded)),
                disk_full.clone(),
            ),
            (
                write(Error::from(ErrorKind::PermissionDenied)),
                no_permission.clone(),
            ),
            (
                write(Error::from(ErrorKind::ReadOnlyFilesystem)),
                no_permission.clone(),
            ),
            (
                write(Error::from(ErrorKind::NotFound)),
                (
                    format!("The folder “{folder}” does not exist. Choose another output folder."),
                    format!("文件夹“{folder}”不存在。请换一个输出文件夹。"),
                ),
            ),
            (write(Error::from(ErrorKind::ResourceBusy)), in_use.clone()),
            (
                write(Error::from(ErrorKind::IsADirectory)),
                (
                    format!("“{file}” could not be written. The render log has the details."),
                    format!("无法写入“{file}”。详情见渲染日志。"),
                ),
            ),
        ];
        // As Windows reports them, for image sequences and (through
        // bae-media) for the movies Media Foundation writes.
        #[cfg(windows)]
        cases.extend([
            (write(Error::from_raw_os_error(112)), disk_full.clone()),
            (write(Error::from_raw_os_error(5)), no_permission.clone()),
            (write(Error::from_raw_os_error(32)), in_use.clone()),
            (write(Error::from_raw_os_error(206)), too_long.clone()),
        ]);
        // ENAMETOOLONG.
        #[cfg(target_os = "macos")]
        cases.push((write(Error::from_raw_os_error(63)), too_long.clone()));
        #[cfg(target_os = "linux")]
        cases.push((write(Error::from_raw_os_error(36)), too_long.clone()));
        for (error, (en, zh_text)) in cases {
            assert_eq!(failure_message(&error, |s| s), en, "{error}");
            assert_eq!(failure_message(&error, zh), zh_text, "{error}");
        }
        // ENOSPC as the system reports it for image sequences.
        #[cfg(unix)]
        {
            let error = write(Error::from_raw_os_error(28));
            assert!(error.to_string().contains("os error 28"), "{error}");
            for message in [failure_message(&error, |s| s), failure_message(&error, zh)] {
                assert!(message.contains(&file), "{message}");
                for raw in ["os error", "No space left", "cannot write"] {
                    assert!(!message.contains(raw), "{raw:?} in {message}");
                }
            }
        }
        // A read-only file that is already there: replacing it is refused.
        std::fs::write(&movie, b"x").unwrap();
        let error = write(Error::from(ErrorKind::PermissionDenied));
        assert_eq!(
            failure_message(&error, zh),
            format!("没有权限替换“{file}”。请换一个文件名，或者把这个文件改成可写。")
        );
        // Footage of the render is never written over.
        let error = RenderError::OutputIsSource {
            path: movie.clone(),
        };
        assert_eq!(
            failure_message(&error, zh),
            format!("由于文件“{file}”将用于渲染，因此无法被覆盖。请换一个文件名。")
        );
        let error = RenderError::Unanswered {
            path: movie.clone(),
        };
        assert!(failure_message(&error, zh).contains(&format!("已经渲染的部分在“{file}”里")));
        let error = RenderError::EncodeSize {
            codec: "H.264",
            size: [9000, 9000],
        };
        assert_eq!(
            failure_message(&error, zh),
            "无法用 H.264 编码 9000 × 9000 的画面。请改用 HEVC 或 ProRes，或者在输出模块里把尺寸改小。"
        );
        let error = RenderError::UnreadableFootage {
            file: file.clone(),
            frame: 12,
            message: "damaged".into(),
        };
        assert_eq!(
            failure_message(&error, |s| s),
            format!(
                "The render stopped at frame 12: the footage “{file}” could not be read (damaged). Check the file, or import it again, then render again."
            )
        );
        assert_eq!(
            failure_message(&error, zh),
            format!(
                "渲染停在了第 12 帧：素材“{file}”读不出来（damaged）。请检查这个文件，或者重新导入，然后再渲染。"
            )
        );
        // Other errors keep their message (the queue's own are translated).
        let own = RenderError::Other("Output modules must use different files.".into());
        assert_eq!(
            failure_message(&own, zh),
            "Output modules must use different files."
        );
    }

    /// The end of a render says where the files are, or why there are none, with a way there.
    #[test]
    fn the_end_of_a_render_says_where_the_files_are() {
        let dir = Path::new("/r");
        let mut q = RenderQueue::default();
        let ids = ["A", "B", "C"].map(|n| q.add(&comp_info(&format!("/comps/{n}"), n), dir));
        let done = |file: &str| ItemStatus::Done {
            files: 1,
            first: file.into(),
            seconds: 1.,
            warnings: Vec::new(),
        };
        let said = |q: &RenderQueue, n: usize| over(&q.items().iter().take(n).collect::<Vec<_>>());
        let stopped = ItemStatus::Stopped {
            done: 0,
            total: 6,
            first: None,
        };
        q.item_mut(ids[0]).unwrap().status = stopped;
        assert_eq!(said(&q, 1), None, "stopped by hand");

        q.item_mut(ids[0]).unwrap().status = done("/r/a.mp4");
        let one = said(&q, 1).unwrap();
        assert!(one["text"].as_str().unwrap().contains("/r/a.mp4"), "{one}");
        assert_eq!(one["action"]["id"], bae_ui::action::ids::REVEAL_FILE);
        assert_eq!(one["action"]["params"]["path"], "/r/a.mp4");

        q.item_mut(ids[1]).unwrap().status = done("/r/b.mp4");
        let two = said(&q, 2).unwrap();
        let text = two["text"].as_str().unwrap();
        assert!(text.contains('2') && text.contains("/r/b.mp4"), "{two}");

        // One that failed goes first, with the whole path and the reason.
        let item = q.item_mut(ids[2]).unwrap();
        item.status = ItemStatus::Failed("the disk is full".to_owned());
        item.written = vec!["/r/c.mp4".into()];
        let failed = said(&q, 3).unwrap();
        let text = failed["text"].as_str().unwrap();
        assert!(
            text.contains("/r/c.mp4") && text.contains("the disk is full"),
            "{failed}"
        );
        assert_eq!(failed["action"]["id"], bae_ui::action::ids::SHOW_PANEL);
        assert_eq!(failed["action"]["params"]["panel"], "render_queue");
    }

    /// The queue is drawn at once whatever the disk does, also with outputs on a share that is
    /// gone, and asks it once for each output, not once for each frame.
    #[test]
    fn drawing_the_queue_does_not_wait_for_a_disk() {
        let mut q = RenderQueue::default();
        let ids: Vec<u64> = (0..10)
            .map(|n| {
                let id = q.add(&comp_info("/comps/a", "A"), Path::new("/r"));
                q.item_mut(id).unwrap().outputs[0].output = format!("/share/{n}.mp4");
                id
            })
            .collect();
        // It answers once it is let go, and says nothing until then.
        let gone = Arc::new(Mutex::new(()));
        let asked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let disk = Disk(Arc::new({
            let (gone, asked) = (gone.clone(), asked.clone());
            move |_| {
                asked.fetch_add(1, Ordering::SeqCst);
                drop(gone.lock());
                false
            }
        }));
        let ctx = egui::Context::default();
        bae_ui::theme::apply(&ctx);
        let columns: Vec<&Column> = COLUMNS.iter().collect();
        let mut views = std::collections::HashMap::<u64, ItemView>::new();
        let mut draw = |q: &mut RenderQueue| {
            for _ in 0..100 {
                let mut drawn = ctx.run_ui(egui::RawInput::default(), |ui| {
                    for (i, item) in q.items_mut().iter_mut().enumerate() {
                        let view = views.entry(item.id).or_default();
                        ui.push_id(item.id, |ui| {
                            item_ui(
                                ui,
                                i + 1,
                                item,
                                None,
                                &columns,
                                None,
                                None,
                                view,
                                &disk,
                                &mut None,
                                &mut None,
                                &mut None,
                            );
                        });
                    }
                });
                drawn.textures_delta.clear();
            }
        };
        let times = |n: usize| {
            let deadline = crate::tests::hang_deadline();
            while asked.load(Ordering::SeqCst) < n {
                assert!(Instant::now() < deadline, "asked {asked:?} times, not {n}");
                std::thread::yield_now();
            }
            assert_eq!(asked.load(Ordering::SeqCst), n);
        };
        let held = gone.lock();
        draw(&mut q);
        times(10);
        drop(held);
        draw(&mut q);
        times(10);
        // Another output is another question. What was rendered is none, nor what failed: that is
        // where the render wrote.
        q.item_mut(ids[0]).unwrap().outputs[0].output = "/share/other.mp4".to_owned();
        let item = q.item_mut(ids[1]).unwrap();
        item.written = vec!["/share/1.mp4".into()];
        item.status = ItemStatus::Done {
            files: 1,
            first: "/share/1.mp4".into(),
            seconds: 1.,
            warnings: Vec::new(),
        };
        draw(&mut q);
        times(11);
        assert!(over(&[&q.items()[1]]).is_some());
        times(11);
    }

    /// What was typed is told apart from where the file goes only when they differ. A folder that
    /// does not look like one is known once the disk has said so.
    #[test]
    fn another_place_than_the_one_given_is_told() {
        let mut q = RenderQueue::default();
        q.add(&comp_info("/comps/a", "A"), Path::new("/r"));
        let mut module = q.items()[0].outputs[0].clone();
        module.format = ExportFormat::H264;
        let disk = Disk(Arc::new(|path| path == Path::new("/r/films")));
        let (mut place, ctx) = (Place::default(), egui::Context::default());
        let state = std::mem::discriminant(&ItemStatus::Queued);
        let mut told = |output: &str| {
            module.output = output.to_owned();
            place.follow(&module, "A", state, &disk, &ctx);
            let at_once = place.other_than(output).map(Path::to_owned);
            let deadline = crate::tests::hang_deadline();
            while !place.answered {
                assert!(Instant::now() < deadline, "no answer for {output}");
                std::thread::yield_now();
                place.follow(&module, "A", state, &disk, &ctx);
            }
            (at_once, place.other_than(output).map(Path::to_owned))
        };
        let folder = Some(PathBuf::from("/r/out/A.mp4"));
        let videos = Some(default_output_dir().join("a.mp4"));
        assert_eq!(told("/r/a.mp4"), (None, None));
        assert_eq!(
            told("/r/a.mov"),
            (None, None),
            "the extension is told by itself"
        );
        assert_eq!(told("/r/out/"), (folder.clone(), folder));
        assert_eq!(told("a.mp4"), (videos.clone(), videos));
        assert_eq!(told(""), (None, None));
        assert_eq!(told("/r/films"), (None, Some("/r/films/A.mp4".into())));
    }

    /// Issue #110: an empty output is refused; a name without the format's
    /// extension gets it; one with an image or movie extension is kept.
    #[test]
    fn output_path_rules() {
        assert!(output_path(Path::new(""), ExportFormat::Png, "C").is_err());
        assert!(output_path(Path::new("  "), ExportFormat::Png, "C").is_err());
        let p = |s: &str, f| output_path(Path::new(s), f, "Comp 1").unwrap();
        assert_eq!(
            p("/r/noext_[####]", ExportFormat::Png),
            Path::new("/r/noext_[####].png")
        );
        assert_eq!(
            p("/r/v1.2_[####]", ExportFormat::Tiff),
            Path::new("/r/v1.2_[####].tif")
        );
        assert_eq!(
            p("/r/a_####.exr", ExportFormat::Exr),
            Path::new("/r/a_####.exr")
        );
        // The format decides the extension (AE).
        assert_eq!(
            p("/r/a_####.png", ExportFormat::Tiff),
            Path::new("/r/a_####.tif")
        );
        assert_eq!(
            p("/r/a_####.tiff", ExportFormat::Tiff),
            Path::new("/r/a_####.tiff")
        );
        // A folder: the comp's name inside it.
        assert_eq!(
            p("/r/out/", ExportFormat::Png),
            Path::new("/r/out/Comp 1_[####].png")
        );
        // Not a whole path: where outputs begin, not where the program runs.
        assert_eq!(
            p("films/a.mp4", ExportFormat::H264),
            default_output_dir().join("films/a.mp4")
        );
        assert_eq!(
            p("films/", ExportFormat::H264),
            default_output_dir().join("films/Comp 1.mp4")
        );
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            p(dir.path().to_str().unwrap(), ExportFormat::Exr),
            dir.path().join("Comp 1_[####].exr")
        );
        assert_eq!(
            extension_follows_format("/r/a.png", ExportFormat::Tiff),
            Some("tif")
        );
        assert_eq!(
            extension_follows_format("/r/a.tif", ExportFormat::Tiff),
            None
        );
        assert_eq!(extension_follows_format("/r/a", ExportFormat::Tiff), None);
    }

    /// The app's render queue renders on the app's `Arc<GpuContext>` resource and
    /// never creates a device of its own (one device per process, #154).
    #[test]
    fn start_renders_on_the_apps_gpu_context() {
        let Some(gpu) = gpu() else {
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let (stage, comp) = project();
        let info = bae_motion::query::comp_info(&stage, &comp).unwrap();
        let queue = SharedRenderQueue::default();
        let id = {
            let mut q = queue.lock();
            let id = q.add_with_format(&info, dir.path(), ExportFormat::Png);
            q.item_mut(id).unwrap().outputs[0].output =
                dir.path().join("f_####.png").to_string_lossy().into();
            id
        };
        let mut resources = Resources::new();
        resources.insert(gpu);
        let extra_before = GpuContext::extra_devices_created();
        start(&queue, &stage, &resources).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
        while queue.lock().is_running() {
            assert!(
                std::time::Instant::now() < deadline,
                "render queue timed out"
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let q = queue.lock();
        let item = q.items().iter().find(|i| i.id == id).unwrap();
        assert!(
            matches!(item.status, ItemStatus::Done { .. }),
            "{:?}",
            item.status
        );
        assert_eq!(GpuContext::extra_devices_created(), extra_before);
    }

    #[test]
    fn start_needs_a_gpu() {
        let queue = SharedRenderQueue::default();
        queue
            .lock()
            .add(&comp_info("/comps/main", "Main"), Path::new("/x"));
        let error = start(&queue, &Stage::new(), &Resources::new()).unwrap_err();
        assert!(error.contains("GPU"), "{error}");
        assert!(!queue.lock().is_running());
    }

    /// A small animated comp (the stage goes through a snapshot like the
    /// panel's).
    fn project() -> (Stage, PrimPath) {
        let mut b = bae_render::fixture::SceneBuilder::new();
        let comp = b
            .comp("main", 40, 24, FrameRate::FPS_30, Time::ONE_SECOND)
            .unwrap();
        let solid = b
            .solid_layer(&comp, "red", [1.0, 0.0, 0.0, 1.0], [10, 10], [0.0, 0.0])
            .unwrap();
        b.key(
            &solid,
            "transform:position",
            Time::ZERO,
            Value::Vec3([5.0, 5.0, 0.0]),
        )
        .unwrap();
        b.key(
            &solid,
            "transform:position",
            Time::ONE_SECOND,
            Value::Vec3([35.0, 19.0, 0.0]),
        )
        .unwrap();
        let stage = Project::from_stage(b.into_stage()).stage;
        (stage, comp)
    }

    fn gpu() -> Option<Arc<GpuContext>> {
        bae_gpu::testing::shared_context()
    }

    /// The worker renders every queued item in order (PNG and TIFF), with
    /// progress; stopped and failing items end canceled / failed without
    /// output, and the queue goes idle.
    /// Render asks about the files it would write over, but not about the
    /// one the save dialog asked about; one render never writes a file twice,
    /// while two parts of one sequence are fine.
    #[test]
    fn files_that_are_there_are_asked_about() {
        use crate::dialogs::replace_files::question;
        let dir = tempfile::tempdir().unwrap();
        let (stage, comp) = project();
        let info = bae_motion::query::comp_info(&stage, &comp).unwrap();
        let at = |name: &str| dir.path().join(name);
        for name in ["a.mov", "f_0002.png", "f_0003.png", "f_0040.png"] {
            std::fs::write(at(name), b"x").unwrap();
        }
        let mut q = RenderQueue::default();
        let movie = q.add_with_format(&info, dir.path(), ExportFormat::ProRes);
        let existing = |q: &RenderQueue| q.existing_files(&stage);
        assert_eq!(existing(&q), Vec::<PathBuf>::new(), "a new file");
        q.item_mut(movie).unwrap().outputs[0].output = at("a.mov").to_string_lossy().into();
        assert_eq!(existing(&q), [at("a.mov")]);
        let text = question(&existing(&q), zh);
        assert_eq!(
            text,
            format!("文件“{}”已存在。是否覆盖？", at("a.mov").display())
        );

        let sequence = q.add_with_format(&info, dir.path(), ExportFormat::Png);
        let item = q.item_mut(sequence).unwrap();
        item.outputs[0].output = at("f_[####].png").to_string_lossy().into();
        assert_eq!(
            existing(&q),
            [at("a.mov"), at("f_0002.png"), at("f_0003.png")]
        );
        assert!(question(&existing(&q), zh).ends_with("和另外 2 个文件已存在。是否覆盖？"));
        assert!(question(&existing(&q)[..2], zh).ends_with("和另外 1 个文件已存在。是否覆盖？"));
        // Unchecked items do not render.
        q.item_mut(sequence).unwrap().render = false;
        // Picked in the save dialog, which asked already; for this file only.
        q.item_mut(movie).unwrap().outputs[0].set_picked(&at("a.mov"));
        assert!(existing(&q).is_empty());
        std::fs::write(at("b.mov"), b"x").unwrap();
        q.item_mut(movie).unwrap().outputs[0].output = at("b.mov").to_string_lossy().into();
        assert_eq!(existing(&q), [at("b.mov")]);

        let writes = |id: u64, q: &mut RenderQueue, range| {
            let output = q.item_mut(id).unwrap().outputs[0].clone();
            let frames = Frames::of(info.frame_rate, None, range);
            Written::of(&output, "c", frames).unwrap()
        };
        let first = writes(sequence, &mut q, (0, 9));
        assert!(first.meets(&writes(sequence, &mut q, (9, 12))));
        assert!(!first.meets(&writes(sequence, &mut q, (10, 29))));
        let movies = [(0, 9), (10, 29)].map(|r| writes(movie, &mut q, r));
        assert!(movies[0].meets(&movies[1]) && !movies[0].meets(&first));
    }

    /// A sequence with a frame that cannot be read stops the render there
    /// and says which; one with a frame that is not there renders colour bars
    /// for it and is done with a warning (AE).
    #[test]
    fn unreadable_footage_stops_a_render_and_a_gap_does_not() {
        use bae_model::{AuthorId, CommandRegistry};
        use serde_json::json;
        let Some(gpu) = gpu() else {
            return;
        };
        for damaged in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let file = |i| dir.path().join(format!("in_{i:04}.png"));
            for i in 0..6 {
                bae_render::fixture::write_label_png(&file(i), 40, 24, 0.1 * f64::from(i)).unwrap();
            }
            let third = file(3);
            if damaged {
                let png = std::fs::read(&third).unwrap();
                std::fs::write(&third, &png[..png.len() / 2]).unwrap();
            } else {
                std::fs::remove_file(&third).unwrap();
            }
            let (mut stage, comp) = project();
            let mut registry = CommandRegistry::with_builtins();
            bae_motion::register_commands(&mut registry);
            let author = AuthorId::new("test:sequence").unwrap();
            let probed = crate::import::probe(
                std::slice::from_ref(&file(0)),
                &crate::import::ImportDefaults::default(),
            );
            let assets = PrimPath::new(bae_motion::query::ASSETS_FOLDER).unwrap();
            let before = stage.children(&assets);
            registry
                .execute(
                    &mut stage,
                    &author,
                    "item.import",
                    json!({"files": probed.files}),
                )
                .unwrap();
            let asset = stage
                .children(&assets)
                .into_iter()
                .find(|p| !before.contains(p))
                .unwrap();
            registry
                .execute(
                    &mut stage,
                    &author,
                    "layer.create",
                    json!({"comp": comp, "source": asset, "kind": "footage"}),
                )
                .unwrap();
            let info = bae_motion::query::comp_info(&stage, &comp).unwrap();
            let queue = SharedRenderQueue::default();
            {
                let mut q = queue.lock();
                let id = q.add_with_format(&info, dir.path(), ExportFormat::Png);
                let item = q.item_mut(id).unwrap();
                (item.start, item.end) = (0, 5);
                item.outputs[0].output = dir.path().join("out_[####].png").to_string_lossy().into();
                assert!(q.begin());
            }
            let snapshot = crate::preview_snapshot::PreviewSnapshot::take(&stage);
            let evaluator = AnimEvaluator::new(None);
            run_worker(&queue, &snapshot, gpu.clone(), &[], None, evaluator, None);
            let q = queue.lock();
            match &q.items()[0].status {
                ItemStatus::Failed(message) if damaged => {
                    assert!(message.contains("frame 3:"), "{message}");
                    assert!(message.contains("in_0003.png”"), "{message}");
                    assert!(!dir.path().join("out_0003.png").exists());
                }
                ItemStatus::Done {
                    files: 6, warnings, ..
                } if !damaged => {
                    let [warning] = &warnings[..] else {
                        panic!("{warnings:?}");
                    };
                    assert!(warning.contains("frames 3)"), "{warning}");
                    assert!(warning.contains("in_0003.png"), "{warning}");
                }
                status => panic!("damaged: {damaged}: {status:?}"),
            }
        }
    }

    #[test]
    fn movie_formats_channels_and_names() {
        for &f in FORMATS {
            #[cfg(windows)]
            if let Some(codec) = mf_codec(f) {
                assert_eq!(
                    format_available(f),
                    bae_media::media_foundation::encoder_available(codec)
                );
                assert_eq!(ui_format_available(f), format_available(f));
                continue;
            }
            assert_eq!(
                format_available(f),
                f == ExportFormat::Wav
                    || f == ExportFormat::QuickTimeAnimation
                    || f.is_prores()
                    || f.is_image()
                    || cfg!(target_os = "macos"),
                "{f:?}"
            );
        }
        assert!(!supports_alpha(ExportFormat::H264) && !supports_alpha(ExportFormat::ProRes));
        assert!(supports_alpha(ExportFormat::ProRes4444) && supports_alpha(ExportFormat::Png));
        // A sequence pattern becomes one movie file and back; the channels
        // follow the format's AE default.
        let mut q = RenderQueue::default();
        let id = q.add(&comp_info("/comps/main", "Main"), Path::new("/r"));
        let item = q.item_mut(id).unwrap();
        assert_eq!(item.outputs[0].bit_rate_mbps, DEFAULT_BIT_RATE_MBPS);
        let steps = [
            (ExportFormat::H264, "/r/Main/Main.mp4", Channels::Rgb),
            (
                ExportFormat::ProRes4444,
                "/r/Main/Main.mov",
                Channels::RgbAlpha,
            ),
            (ExportFormat::ProRes, "/r/Main/Main.mov", Channels::Rgb),
            (ExportFormat::Tiff, "/r/Main/Main_[####].tif", Channels::Rgb),
            (ExportFormat::Hevc, "/r/Main/Main.mp4", Channels::Rgb),
        ];
        for (format, output, channels) in steps {
            item.outputs[0].set_format(format);
            assert_eq!(
                PathBuf::from(&item.outputs[0].output),
                PathBuf::from(output),
                "{format:?}"
            );
            assert_eq!(item.outputs[0].channels, channels, "{format:?}");
        }
        assert_eq!(without_frame_run("shot_####_v2"), "shot__v2");
        assert_eq!(without_frame_run("f[###]"), "f");
        assert_eq!(without_frame_run("####"), "output");
        assert_eq!(
            output_path(Path::new("/r/out/"), ExportFormat::ProRes4444, "Comp 1").unwrap(),
            Path::new("/r/out/Comp 1.mov")
        );
    }
}
