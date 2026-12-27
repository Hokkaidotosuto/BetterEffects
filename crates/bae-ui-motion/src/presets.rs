//! Animation presets (AE: Animation ▸ Save / Apply Animation Preset, the
//! Effects & Presets panel's * Animation Presets): a preset holds effects with
//! their parameter values, saved as a `.baepreset` file (JSON) in the user
//! presets folder. AE's own presets (`.ffx`) are read too: their effects
//! (pseudo effects with their definitions), keys, expressions and the layer
//! properties BAE has, its layer styles and contents (masks, shape items,
//! text animators). Applying one adds its effects and contents to the
//! selected layers and sets its properties and styles in one undo step
//! (`effect.apply_preset`).

use bae_model::ColdSort as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bae_model::{Keyframe, PrimPath, Stage, Time};
use bae_motion::effect::PresetEffect;
use bae_motion::preset::PresetContent;
use bae_motion::query;
use bae_ui::files::{OpenRequest, SaveRequest, SharedFilePicker};
use bae_ui::{PanelContext, tr};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::session::SharedSession;
use crate::why;
pub(crate) mod builtins;

/// Extension of BAE's preset files.
pub const EXTENSION: &str = "baepreset";
/// Extension of AE's preset files.
pub const AE_EXTENSION: &str = "ffx";

/// A preset file.
#[derive(Debug, Serialize, Deserialize)]
pub struct Preset {
    /// `bae-animation-preset`.
    pub format: String,
    pub version: u32,
    #[serde(flatten)]
    pub content: PresetContent,
}

impl From<PresetContent> for Preset {
    fn from(content: PresetContent) -> Self {
        Self {
            format: "bae-animation-preset".into(),
            version: 1,
            content,
        }
    }
}

/// What applying a preset adds to a layer.
#[derive(Clone, Debug, Default)]
pub(crate) struct Parts {
    pub content: Arc<PresetContent>,
    /// What to tell when it is applied: that the file is no preset, what of
    /// an AE preset BAE leaves out, what it keeps but does not use.
    pub notes: Arc<[String]>,
}

impl Parts {
    fn alert(&self, cx: &PanelContext<'_>) {
        if !self.notes.is_empty() {
            crate::dialogs::alert(cx, tr("Apply Animation Preset"), self.notes.join("\n\n"));
        }
    }

    /// Whether effects are all it has.
    pub(crate) fn only_effects(&self) -> bool {
        let c = &self.content;
        c.properties.is_empty() && c.styles.is_empty() && c.contents.is_empty()
    }

    /// `effect.apply_preset`'s parameters for it at comp time `time`.
    fn params(&self, layers: &[PrimPath], time: Time) -> serde_json::Value {
        let mut params = serde_json::to_value(&*self.content).unwrap_or_default();
        params["layers"] = json!(layers);
        params["time"] = json!(time);
        params
    }
}

impl From<Vec<PresetEffect>> for Parts {
    fn from(effects: Vec<PresetEffect>) -> Self {
        PresetContent {
            effects,
            ..Default::default()
        }
        .into()
    }
}

impl From<PresetContent> for Parts {
    fn from(content: PresetContent) -> Self {
        let note = |what: &str, names: &[String]| {
            (!names.is_empty()).then(|| format!("{} {}", tr(what), names.join(", ")))
        };
        let notes = [
            note(SKIPPED, &content.skipped),
            note(UNUSED, &content.unused),
        ];
        Self {
            notes: notes.into_iter().flatten().collect(),
            content: content.into(),
        }
    }
}

/// Whether `path` names a preset file (BAE's or AE's).
pub(crate) fn is_preset_file(path: &Path) -> bool {
    path.extension()
        .is_some_and(|x| x.eq_ignore_ascii_case(EXTENSION) || x.eq_ignore_ascii_case(AE_EXTENSION))
}

/// The user presets folder (AE: User Presets), created on first use.
pub(crate) fn folder(resources: &bae_app::Resources) -> Option<PathBuf> {
    let dirs = resources.get::<bae_platform::AppDirs>()?;
    Some(dirs.data.join("Presets"))
}

/// The preset files in `folder` and the folders in it: each one's folder
/// below `folder` ("Text/Animate In", "" for `folder` itself), name (file name
/// without the extension) and path, in the panel's order. As AE, a folder
/// named in parentheses is left out.
pub(crate) fn list(folder: &Path) -> Vec<(String, String, PathBuf)> {
    fn walk(dir: &Path, below: &str, depth: usize, out: &mut Vec<(String, String, PathBuf)>) {
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if is_preset_file(&path) {
                if let Some(stem) = path.file_stem() {
                    let stem = stem.to_string_lossy().into_owned();
                    out.push((below.to_owned(), stem, path));
                }
            } else if depth < 8
                && !(name.starts_with('.') || name.starts_with('(') && name.ends_with(')'))
                && path.is_dir()
            {
                let below = match below {
                    "" => name,
                    below => format!("{below}/{name}"),
                };
                walk(&path, &below, depth + 1, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(folder, "", 0, &mut out);
    in_order(&mut out);
    out
}

/// By folder, name by name, so what is inside a folder stays together.
fn in_order(presets: &mut [(String, String, PathBuf)]) {
    presets.cold_sort_by_cached_key(|(folder, name, _)| {
        let folder: Vec<String> = folder.split('/').map(str::to_lowercase).collect();
        (folder, name.to_lowercase())
    });
}

/// The effect the preset at `path` is for: the one it has, and nothing else.
fn effect_of(path: &Path) -> Option<String> {
    if path.extension()?.eq_ignore_ascii_case(AE_EXTENSION) {
        // AE's say so at their start: thousands can be listed.
        let mut head = Vec::new();
        let file = std::fs::File::open(path).ok()?;
        std::io::Read::read_to_end(&mut std::io::Read::take(file, 4096), &mut head).ok()?;
        return bae_interop_ae::aep::ffx_effect(&head);
    }
    match read(path)?.effects.as_slice() {
        [only] => Some(only.match_name.clone()),
        _ => None,
    }
}

/// A preset file the panel lists. What it holds is read when it is used:
/// After Effects' own presets alone are hundreds of megabytes.
#[derive(Clone, Debug)]
pub(crate) struct IndexedPreset {
    /// The folder it is in, below the one listed.
    pub folder: String,
    pub name: String,
    pub path: Arc<Path>,
    /// The one effect it holds (a preset for that effect's own menu); not
    /// looked up for the presets that come with After Effects.
    pub effect: Option<String>,
    /// What a search finds it by, in small letters: its name and the folders it is in.
    pub find: String,
    stamp: Option<(std::time::SystemTime, u64)>,
}

impl IndexedPreset {
    fn found_by(folder: &str, name: &str) -> String {
        format!("{}\n{}", name.to_lowercase(), folder.to_lowercase())
    }

    pub(crate) fn source(&self) -> PresetSource {
        PresetSource::File(self.path.to_path_buf())
    }

    /// What applying it adds.
    pub(crate) fn parts(&self) -> Parts {
        self.source().parts()
    }
}

type PresetList = Arc<[IndexedPreset]>;

/// The presets that come with an After Effects, or those of a folder the user
/// added.
#[derive(Clone)]
pub(crate) struct AePresets {
    /// "After Effects 2026".
    pub app: String,
    pub entries: PresetList,
}

#[derive(Default)]
struct IndexState {
    entries: PresetList,
    /// The newest first; of an older one, what the newer do not have.
    ae: Arc<[AePresets]>,
    /// The user's own folders in After Effects' documents, of every version.
    own: Vec<PathBuf>,
    /// After Effects was looked for.
    looked: bool,
    scanned: Option<Instant>,
    /// How long the last listing took.
    took: Duration,
    busy: bool,
    refresh_again: bool,
}

/// Finds the folders After Effects has presets in, the newest first.
pub type FindAe = Box<dyn Fn() -> Vec<bae_aex::PresetFolder> + Send + Sync>;

/// The startup worker and all panels share one directory snapshot.
pub(crate) struct PresetIndex {
    folder: PathBuf,
    find_ae: FindAe,
    state: Mutex<IndexState>,
}

impl PresetIndex {
    pub(crate) fn new(folder: PathBuf, find_ae: FindAe) -> Self {
        Self {
            folder,
            find_ae,
            state: Mutex::default(),
        }
    }

    /// The user's presets: BAE's folder and After Effects' User Presets.
    pub(crate) fn entries(&self) -> PresetList {
        self.state.lock().unwrap().entries.clone()
    }

    /// The presets that come with every After Effects installed here.
    pub(crate) fn ae(&self) -> Arc<[AePresets]> {
        self.state.lock().unwrap().ae.clone()
    }

    fn begin(&self, force: bool) -> bool {
        let mut state = self.state.lock().unwrap();
        if force {
            // Refresh List looks for After Effects again too.
            state.looked = false;
        }
        if state.busy {
            state.refresh_again |= force;
            return false;
        }
        if !force
            && state
                .scanned
                .is_some_and(|t| t.elapsed() < Duration::from_secs(2).max(state.took * 20))
        {
            return false;
        }
        state.busy = true;
        true
    }

    /// Lists the folders again (on the caller's thread).
    pub(crate) fn scan(&self) {
        loop {
            let begun = Instant::now();
            self.scan_users();
            bae_gpu::warm_up::request_redraw();
            let looked = std::mem::replace(&mut self.state.lock().unwrap().looked, true);
            if !looked {
                // (A folder that was added may be on a server that is away.)
                let found = (self.find_ae)();
                let own = found.iter().filter(|f| f.own).map(|f| f.path.clone());
                self.state.lock().unwrap().own = own.collect();
                self.scan_users();
                bae_gpu::warm_up::request_redraw();
                // What comes with After Effects is only listed, never written
                // to, and once: it does not change while BAE runs.
                let mut seen = std::collections::HashSet::new();
                let mut ae = Vec::new();
                for folder in found.into_iter().filter(|f| !f.own) {
                    let mut presets = list(&folder.path);
                    presets.retain(|(folder, name, _)| seen.insert((folder.clone(), name.clone())));
                    let entries = presets
                        .into_iter()
                        .map(|(folder, name, path)| IndexedPreset {
                            find: IndexedPreset::found_by(&folder, &name),
                            folder,
                            name,
                            path: path.into(),
                            effect: None,
                            stamp: None,
                        });
                    let entries: PresetList = entries.collect();
                    if !entries.is_empty() {
                        let app = folder.app;
                        ae.push(AePresets { app, entries });
                    }
                }
                self.state.lock().unwrap().ae = ae.into();
            }
            let mut state = self.state.lock().unwrap();
            state.took = begun.elapsed();
            state.scanned = Some(Instant::now());
            if !std::mem::take(&mut state.refresh_again) {
                state.busy = false;
                break;
            }
        }
        bae_gpu::warm_up::request_redraw();
    }

    /// Lists the user's own presets again: BAE's folder, then After Effects'
    /// of every version. One that is in several (After Effects copies them to
    /// a newer version) is listed once.
    fn scan_users(&self) {
        let previous = self.entries();
        let own = self.state.lock().unwrap().own.clone();
        let mut presets = list(&self.folder);
        presets.extend(own.iter().flat_map(|folder| list(folder)));
        let mut seen = std::collections::HashSet::new();
        presets.retain(|(folder, name, path)| {
            let kind = path.extension().map(|x| x.to_ascii_lowercase());
            seen.insert((folder.clone(), name.clone(), kind))
        });
        in_order(&mut presets);
        let entries = presets.into_iter().map(|(folder, name, path)| {
            let stamp = std::fs::metadata(&path)
                .ok()
                .and_then(|m| Some((m.modified().ok()?, m.len())));
            if stamp.is_some()
                && let Some(entry) =
                    (previous.iter()).find(|e| *e.path == *path && e.stamp == stamp)
            {
                return entry.clone();
            }
            IndexedPreset {
                find: IndexedPreset::found_by(&folder, &name),
                folder,
                name,
                effect: effect_of(&path),
                path: path.into(),
                stamp,
            }
        });
        self.state.lock().unwrap().entries = entries.collect();
    }

    pub(crate) fn refresh(self: &Arc<Self>, force: bool) {
        if self.begin(force) {
            let index = self.clone();
            if std::thread::Builder::new()
                .name("bae-preset-index".into())
                .spawn(move || index.scan())
                .is_err()
            {
                self.state.lock().unwrap().busy = false;
            }
        }
    }
}

/// The first listing starts with the other start-up work, on a thread of its
/// own: nothing waits for it.
struct FirstListing(Arc<PresetIndex>);

impl bae_gpu::WarmUp for FirstListing {
    fn name(&self) -> &str {
        "animation preset directory"
    }
    fn run(&self, _: &Arc<bae_gpu::GpuContext>) -> Result<(), String> {
        self.0.refresh(false);
        Ok(())
    }
}

/// Registers the directory selected by the shell before the first GUI frame,
/// and how to find After Effects' presets.
pub fn register_preset_index(app: &mut bae_app::App, directory: PathBuf, find_ae: FindAe) {
    let index = Arc::new(PresetIndex::new(directory, find_ae));
    app.registry::<dyn bae_gpu::WarmUp>()
        .register_arc(
            bae_app::Owner::module("bae-ui-motion"),
            "bae.motion/preset-index",
            Arc::new(FirstListing(index.clone())),
        )
        .expect("unique preset warm-up");
    app.insert_resource(index);
}

/// The effects to save: the selected ones of the one selected layer (AE
/// 26.2 greys Save Animation Preset for a layer with nothing selected in it
/// and for a selection across layers).
pub(crate) fn effects_to_save(session: &SharedSession) -> Vec<PrimPath> {
    let s = session.lock();
    let [layer] = s.selected_layers.as_slice() else {
        return Vec::new();
    };
    s.selected_effects
        .iter()
        .filter(|e| bae_motion::effect::layer_of_effect(e).as_ref() == Some(layer))
        .cloned()
        .collect()
}

/// The preset of `effects`: each parameter's keyframes, else its value at
/// comp time `t`. AE applies a preset's earliest keyframe at the current
/// time and the others at their distance from it (AE 26.2), so the keys are
/// stored from the earliest one.
pub(crate) fn preset_of(stage: &Stage, effects: &[PrimPath], t: Time) -> Preset {
    let params = |e: &PrimPath| -> Vec<String> {
        stage.prim(e).map_or_else(Vec::new, |v| {
            v.attr_names()
                .into_iter()
                .filter(|a| a.starts_with("param:"))
                .map(str::to_owned)
                .collect()
        })
    };
    // Keyframes in comp time.
    let keys_of = |e: &PrimPath, a: &str| -> Vec<(Time, Keyframe)> {
        query::attr_spec(stage, e, a).map_or_else(Vec::new, |s| {
            s.keyframes
                .iter()
                .map(|(kt, k)| (query::to_comp_time(stage, e, *kt), k.clone()))
                .collect()
        })
    };
    let first = effects
        .iter()
        .flat_map(|e| params(e).into_iter().flat_map(move |a| keys_of(e, &a)))
        .map(|(t, _)| t)
        .min();
    let effects = effects
        .iter()
        .filter_map(|e| {
            let view = stage.prim(e)?;
            let match_name = query::static_value(&view, "match_name")
                .and_then(|v| v.as_str().map(str::to_owned))?;
            let mut preset = PresetEffect {
                match_name,
                disabled: query::static_value(&view, "enabled").and_then(|v| v.as_bool())
                    == Some(false),
                ..Default::default()
            };
            for a in params(e) {
                let keys = keys_of(e, &a);
                if let (Some(first), false) = (first, keys.is_empty()) {
                    let keys = keys.into_iter().map(|(t, k)| (t - first, k)).collect();
                    preset.keys.insert(a, keys);
                } else if let Some(v) =
                    query::sample_attr(stage, e, &a, query::to_key_time(stage, e, t))
                        .or_else(|| query::static_value(&view, &a))
                {
                    preset.values.insert(a, v);
                }
            }
            let state = bae_model::effect::STATE_ATTR;
            if let Some(v) = view.value(state) {
                preset.values.insert(state.to_owned(), v.clone());
            }
            Some(preset)
        })
        .collect();
    PresetContent {
        effects,
        ..Default::default()
    }
    .into()
}

/// Animation ▸ Save Animation Preset...: the save panel in the presets folder,
/// then the file.
pub(crate) fn save(cx: &PanelContext<'_>, session: &SharedSession) {
    let effects = effects_to_save(session);
    if effects.is_empty() {
        why::say(cx, crate::actions::ids::SAVE_PRESET, why::NO_EFFECTS);
        return;
    }
    let t = session.lock().active_time();
    let preset = preset_of(cx.stage, &effects, t);
    let dir = folder(cx.resources);
    if let Some(d) = &dir {
        let _ = std::fs::create_dir_all(d);
    }
    let name = effects
        .first()
        .map(|e| query::display_name_of(cx.stage, e))
        .unwrap_or_default();
    let request = SaveRequest {
        title: tr("Save Animation Preset As:").to_owned(),
        filters: vec![(
            tr("Animation Preset").to_owned(),
            vec![EXTENSION.to_owned()],
        )],
        directory: dir,
        file_name: format!("{name}.{EXTENSION}"),
    };
    let Some(path) = SharedFilePicker::save(cx.resources, &request) else {
        return;
    };
    if serde_json::to_vec_pretty(&preset)
        .map_err(std::io::Error::other)
        .and_then(|data| std::fs::write(&path, data))
        .is_err()
    {
        crate::dialogs::alert(
            cx,
            tr("Save Animation Preset"),
            tr("The preset could not be saved.").to_owned(),
        );
    } else if let Some(index) = cx.resources.get::<Arc<PresetIndex>>() {
        index.refresh(true);
    }
}

/// Browse Presets…: AE opens the presets in Bridge to browse and apply them;
/// here the Effects & Presets panel opens on * Animation Presets.
pub(crate) fn browse(cx: &mut PanelContext<'_>, session: &SharedSession) {
    session.lock().browse_presets = true;
    cx.open_panel("effects");
}

/// Reads a preset file (BAE's, or AE's `.ffx`).
pub(crate) fn read(path: &Path) -> Option<PresetContent> {
    let bytes = std::fs::read(path).ok()?;
    bae_motion::preset::read_preset(&bytes, &|m| crate::effects::definition(m)).ok()
}

/// Where an applied preset came from: its file, or BAE's built-in preset of
/// that name. Animation ▸ Recent Animation Presets applies it again (a file is
/// read again, as AE does).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PresetSource {
    File(PathBuf),
    Builtin(String),
}

impl PresetSource {
    /// Its menu name: the file's name without the extension (AE), a built-in
    /// preset's name in the UI language.
    pub fn name(&self) -> String {
        match self {
            Self::File(path) => path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default(),
            Self::Builtin(name) => tr(name).to_owned(),
        }
    }

    /// What applying it adds: nothing, and a note, for a file that is no
    /// preset.
    pub(crate) fn parts(&self) -> Parts {
        let parts = match self {
            Self::File(path) => read(path).map(Parts::from),
            Self::Builtin(name) => builtins::LIBRARY
                .iter()
                .find(|r| r.name == name)
                .map(|r| vec![r.build()].into()),
        };
        parts.unwrap_or_else(|| Parts {
            notes: Arc::new([tr("The file is not an animation preset.").to_owned()]),
            ..Parts::default()
        })
    }
}

/// How many presets Animation ▸ Recent Animation Presets lists (AE 26.2:
/// "Number of Favorite Menu Entries" = 20).
const RECENT_KEPT: usize = 20;

/// The presets applied last, newest first, kept across sessions as AE keeps
/// them in its preferences.
pub struct RecentPresets {
    file: PathBuf,
    list: Mutex<Vec<PresetSource>>,
    generation: AtomicU64,
}

impl RecentPresets {
    fn note(&self, source: &PresetSource) {
        let mut list = self.list.lock().unwrap();
        list.retain(|s| s != source);
        list.insert(0, source.clone());
        list.truncate(RECENT_KEPT);
        let written = self
            .file
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(&self.file, serde_json::to_vec(&*list)?));
        if let Err(error) = written {
            tracing::debug!("recent presets: {error}");
        }
        self.generation.fetch_add(1, Ordering::Relaxed);
    }

    fn get(&self, index: usize) -> Option<PresetSource> {
        self.list.lock().unwrap().get(index).cloned()
    }

    /// Bumped by every change (the menu bar refreshes the submenu then).
    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::Relaxed)
    }

    /// The submenu's items, newest first.
    pub fn names(&self) -> Vec<String> {
        self.list
            .lock()
            .unwrap()
            .iter()
            .map(PresetSource::name)
            .collect()
    }
}

impl RecentPresets {
    /// The list saved in `file` (leaving out files that are gone).
    pub(crate) fn load(file: PathBuf) -> Self {
        let list: Vec<PresetSource> = std::fs::read(&file)
            .ok()
            .and_then(|data| bae_model::read_json(&data).ok())
            .unwrap_or_default();
        let list = list
            .into_iter()
            .filter(|s| !matches!(s, PresetSource::File(path) if !path.exists()))
            .collect();
        Self {
            file,
            list: Mutex::new(list),
            generation: AtomicU64::new(0),
        }
    }
}

/// Loads the recent presets saved in `file` (shell start-up).
pub fn register_recent_presets(app: &mut bae_app::App, file: PathBuf) {
    app.insert_resource(Arc::new(RecentPresets::load(file)));
}

/// Animation ▸ Recent Animation Presets' item `index` (0, the newest, is
/// Cmd+Opt+Shift+F: Apply Recently Used Animation Preset) on `layers`.
pub(crate) fn apply_recent(cx: &mut PanelContext<'_>, layers: &[PrimPath], index: usize) {
    let Some(source) = cx
        .resources
        .get::<Arc<RecentPresets>>()
        .and_then(|r| r.get(index))
    else {
        return;
    };
    apply_to_selection(cx, layers, &source, &source.parts());
}

/// Applies the preset at `path` to the selected layers.
pub(crate) fn apply_file(cx: &mut PanelContext<'_>, session: &SharedSession, path: &Path) {
    let layers = session.lock().selected_layers.clone();
    let source = PresetSource::File(path.to_owned());
    apply_to_selection(cx, &layers, &source, &source.parts());
}

/// Applies a preset to the selected layers (AE: those that can take it), or to
/// a new layer when none is.
pub(crate) fn apply_to_selection(
    cx: &mut PanelContext<'_>,
    selected: &[PrimPath],
    source: &PresetSource,
    parts: &Parts,
) {
    if selected.is_empty() {
        return apply_to_new_layer(cx, source, parts);
    }
    // Lights and cameras take no effects, but settings of their own.
    if !parts.only_effects() {
        return apply_to_layers(cx, selected, source, parts);
    }
    let mut effects = parts.content.effects.iter();
    let audio = !parts.content.effects.is_empty()
        && effects.all(|e| crate::effects::is_audio(cx, &e.match_name));
    let (layers, refused) = crate::effects::applicable(cx, selected, audio);
    if layers.is_empty() && refused {
        crate::effects::refuse_lights_and_cameras(cx);
    } else {
        apply_to_layers(cx, &layers, source, parts);
    }
}

/// The alert listing what an AE preset brings that BAE cannot apply yet.
const SKIPPED: &str = "BAE cannot apply these parts of the preset yet, so they were left out:";
/// The alert listing what an AE preset sets that BAE keeps but does not use.
const UNUSED: &str = "BAE keeps these settings of the preset but does not use them yet:";

pub(crate) fn apply_to_layers(
    cx: &mut PanelContext<'_>,
    layers: &[PrimPath],
    source: &PresetSource,
    parts: &Parts,
) {
    if layers.is_empty() {
        return;
    }
    parts.alert(cx);
    if parts.content.is_empty() {
        return;
    }
    if let Some(recent) = cx.resources.get::<Arc<RecentPresets>>() {
        recent.note(source);
    }
    // AE selects the layers it goes on (a drop's target too).
    let time = {
        let session = crate::common::session(cx.resources);
        let mut s = session.lock();
        s.selected_layers = layers.to_vec();
        s.active_time()
    };
    cx.invoke_with("effect.apply_preset", parts.params(layers, time));
    crate::effects::open_controls(cx, &layers[0]);
}

/// A preset double-clicked with no layer selected (AE): a new layer in the
/// active comp (text for a preset with text properties, else a comp-size
/// solid), named after the preset, takes it in the same undo step and
/// becomes the selected layer.
pub(crate) fn apply_to_new_layer(cx: &mut PanelContext<'_>, source: &PresetSource, parts: &Parts) {
    let session = crate::common::session(cx.resources);
    let Some(info) = crate::common::active_comp(cx.stage, &session) else {
        return;
    };
    parts.alert(cx);
    if parts.content.is_empty() {
        return;
    }
    if let Some(recent) = cx.resources.get::<Arc<RecentPresets>>() {
        recent.note(source);
    }
    let time = {
        let mut s = session.lock();
        s.expect(crate::session::Pending::NewLayers {
            comp: info.path.clone(),
            before: query::comp_layers(cx.stage, &info.path),
        });
        s.active_time()
    };
    let mut params = parts.params(&[], time);
    params["new_layer"] = json!({"comp": info.path, "name": source.name()});
    cx.invoke_with("effect.apply_preset", params);
    cx.invoke_with(
        bae_ui::action::ids::OPEN_PANEL,
        json!({"id": "effect_controls"}),
    );
}

/// Animation ▸ Apply Animation Preset...: the open panel, then the preset.
pub(crate) fn apply(cx: &mut PanelContext<'_>, session: &SharedSession) {
    let request = OpenRequest {
        title: tr("Apply Animation Preset").to_owned(),
        filters: vec![(
            tr("Animation Preset").to_owned(),
            vec![EXTENSION.to_owned(), AE_EXTENSION.to_owned()],
        )],
        multiple: false,
        folders: false,
    };
    if let Some(path) = SharedFilePicker::open(cx.resources, &request).first() {
        apply_file(cx, session, path);
    }
}

/// Registers the Chinese strings (`MotionUiModule::build`).
pub(crate) fn register(_app: &mut bae_app::AppBuilder) {
    bae_ui::i18n::register(ZH);
    bae_ui::i18n::register(builtins::ZH);
}

/// Chinese for presets (AE 26).
pub(crate) const ZH: &[(&str, &str)] = &[
    ("Save Animation Preset As:", "动画预设另存为:"),
    ("Animation Preset", "动画预设"),
    ("Save Animation Preset", "保存动画预设"),
    ("Apply Animation Preset", "应用动画预设"),
    ("The preset could not be saved.", "无法保存预设。"),
    (
        "The file is not an animation preset.",
        "该文件不是动画预设。",
    ),
    ("* Animation Presets", "* 动画预设"),
    (SKIPPED, "此预设中有以下部分 BAE 还不能应用，已略过："),
    (UNUSED, "此预设中的以下设置 BAE 已保留，但暂时还不会用到："),
    ("Show Effects", "显示效果"),
    ("Show Animation Presets", "显示动画预设"),
    ("Refresh List", "刷新列表"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_round_trip_through_files() {
        let preset: Preset = PresetContent {
            effects: vec![PresetEffect {
                match_name: "ADBE Gaussian Blur 2".into(),
                values: [("param:1".to_owned(), bae_model::Value::Float(25.0))]
                    .into_iter()
                    .collect(),
                ..Default::default()
            }],
            ..Default::default()
        }
        .into();
        let dir = std::env::temp_dir().join(format!("bae-presets-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!("Blur.{EXTENSION}"));
        std::fs::write(&path, serde_json::to_string(&preset).unwrap()).unwrap();
        std::fs::write(dir.join("notes.txt"), "x").unwrap();
        let listed = list(&dir);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].1, "Blur");
        let back = read(&path).unwrap();
        assert_eq!(back.effects[0].match_name, "ADBE Gaussian Blur 2");
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[cfg(test)]
mod recent_tests {
    use super::*;

    /// AE 26.2: newest first, a preset applied again moves to the top, 20 kept.
    #[test]
    fn recent_presets_are_newest_first_once_each_twenty_at_most() {
        let dir = tempfile::tempdir().unwrap();
        let recent = RecentPresets::load(dir.path().join("recent.json"));
        let builtin = |n: usize| PresetSource::Builtin(format!("Preset {n}"));
        for n in 0..25 {
            recent.note(&builtin(n));
        }
        recent.note(&builtin(10));
        let names = recent.names();
        assert_eq!(names.len(), RECENT_KEPT);
        assert_eq!(names[..3], ["Preset 10", "Preset 24", "Preset 23"]);
        assert_eq!(names.iter().filter(|n| *n == "Preset 10").count(), 1);
    }
}
