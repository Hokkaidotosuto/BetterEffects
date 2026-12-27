//! Edit ▸ Quick Apply… (AE 26.2, Cmd/Ctrl+Return): everything that has a name is found by typing
//! some of it and used with Enter, without the mouse: effects, animation presets, and the menus'
//! commands (new layers, panels, scripts and settings are among them).
//!
//! It has no list of its own: the effects are those of Effects & Presets ([`browser::listed`]),
//! the presets its index of files, the commands the registered menu items, with the menus' own
//! check of what can be clicked. What finds a name is [`bae_ui::find`].
//!
//! As in AE 26.2: an effect or a preset goes on all selected layers as one undo step, on a new
//! layer when none is selected; Cmd/Ctrl+Enter makes a new layer anyway, with Alt an adjustment
//! layer. `e:`, `p:` and `m:` look among one kind only. A greyed command is not listed. Beyond AE:
//! parts of Chinese names, pinyin and English names find things in Chinese too, and what was used
//! last comes first.
//!
//! [`browser::listed`]: crate::effects::browser::listed

mod window;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use bae_app::Resources;
use bae_model::ColdSort as _;
use bae_ui::find::{LOOSE, Names, Query, STEP};
use bae_ui::i18n::{self, Lang};
use bae_ui::{ActionHandler, ActionInfo, DialogHost, Invocation, PanelContext, tr};
use serde::{Deserialize, Serialize};

use crate::presets::{PresetIndex, PresetSource, builtins};
use crate::script_services::Menus;
use crate::{common, effects, presets};

/// Opens it.
pub const OPEN: &str = bae_catalog::QUICK_APPLY;

/// How many of the things used last are remembered.
const USED_KEPT: usize = 100;
/// How many of them the list begins with while nothing is typed (AE 26: up to 10).
const USED_SHOWN: u32 = 10;

/// What is kept from one time to the next.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    effects: bool,
    presets: bool,
    commands: bool,
    /// It opens at the pointer, not where it was.
    at_pointer: bool,
    /// Where its middle was.
    center: Option<[f32; 2]>,
    /// [`Entry::key`]s, the last used first.
    used: Vec<String>,
}

impl Default for Kept {
    fn default() -> Self {
        Kept {
            effects: true,
            presets: true,
            commands: true,
            at_pointer: false,
            center: None,
            used: Vec::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Effect,
    Preset,
    Command,
}

/// What Enter does with an entry.
enum What {
    /// An effect, by its match name.
    Effect(String),
    Preset(PresetSource),
    Command(Invocation),
}

struct Entry {
    what: What,
    title: String,
    /// Its name in the other language, when that is another one.
    other: Option<String>,
    /// The category, folder or menu it is in, as shown.
    group: String,
    names: Arc<Names>,
    /// What it is remembered by.
    key: String,
    /// How many things were used after it was; `None`: it was not used lately.
    used: Option<u32>,
}

impl Entry {
    fn kind(&self) -> Kind {
        match self.what {
            What::Effect(_) => Kind::Effect,
            What::Preset(_) => Kind::Preset,
            What::Command(_) => Kind::Command,
        }
    }
}

/// Where an effect or a preset goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum To {
    Selected,
    NewLayer,
    Adjustment,
}

/// It is open.
struct Open {
    text: String,
    entries: Vec<Entry>,
    /// What `text` finds, as indices of `entries`, the likeliest first.
    hits: Vec<usize>,
    /// The chosen one of `hits`.
    chosen: usize,
    /// How many of `hits` are there because they were used last.
    recent: usize,
    /// How far the list is scrolled, and whether the chosen one is to be seen.
    offset: f32,
    reveal: bool,
    /// The composition an effect would go in is open, and layers of it are selected.
    comp: bool,
    layers: bool,
    /// Enter, held since the key that opened this, does nothing until it is let go.
    held: bool,
    drawn: bool,
}

/// The dialog and the action that opens it.
pub struct QuickApply {
    menus: Menus,
    file: Mutex<Option<PathBuf>>,
    kept: Mutex<Kept>,
    open: Mutex<Option<Open>>,
}

/// Which kind of thing alone `text` asks for (`e:`, `p:`, `m:`, as in AE), and the rest.
fn only(text: &str) -> (Option<Kind>, &str) {
    let text = text.trim_start();
    let mut letters = text.chars();
    let kind = match letters.next().map(|c| c.to_ascii_lowercase()) {
        Some('e') => Kind::Effect,
        Some('p') => Kind::Preset,
        Some('m') => Kind::Command,
        _ => return (None, text),
    };
    match letters.next() {
        // (A Chinese input method types the wide one.)
        Some(':' | '：') => (Some(kind), letters.as_str()),
        _ => (None, text),
    }
}

/// The other language's name beside the shown one, when it is another.
pub(crate) fn other(shown: &str, en: &str, zh: &str) -> Option<String> {
    let other = if shown == en { zh } else { en };
    let other = other.trim_end_matches(['.', '…']);
    (!other.is_empty() && !shown.starts_with(other)).then(|| other.to_owned())
}

/// The Chinese of `en`, else itself.
fn zh(en: &str) -> &str {
    i18n::translation(en).unwrap_or(en)
}

/// Everything there is to find, in the order of the names. `front`: the kind of the panel in front.
fn entries(menus: &Menus, cx: &PanelContext<'_>, front: Option<&str>) -> Vec<Entry> {
    let mut out = Vec::new();
    let registries = effects::registries(cx.resources);
    let known = |m: &str| registries.as_ref().is_some_and(|r| r.def(m).is_some());
    let listed = effects::browser::listed(cx.resources);
    out.extend(
        listed
            .iter()
            .filter(|r| known(&r.match_name))
            .map(|r| Entry {
                what: What::Effect(r.match_name.clone()),
                title: r.name.clone(),
                other: r.other.clone(),
                group: tr(&r.category).to_owned(),
                names: r.names.clone(),
                key: format!("e:{}", r.match_name),
                used: None,
            }),
    );
    out.extend(preset_entries(cx.resources));
    let commands: Option<Vec<Entry>> = menus.look(cx, front, |items, mcx| {
        let clickable = |spec: &bae_ui::MenuItemSpec| {
            // (An effect is found as one; the application menu is macOS' alone.)
            spec.action != effects::APPLY
                && spec.action != OPEN
                && (cfg!(target_os = "macos") || spec.path.first().is_none_or(|m| m != "App"))
                && spec.is_enabled(mcx)
        };
        let items = items.iter().filter(|e| clickable(e.item()));
        items.map(|e| command(e.id(), e.item(), mcx)).collect()
    });
    out.extend(commands.unwrap_or_default());
    out.cold_sort_by_cached_key(|e| effects::menu_sort_key(&e.title));
    out
}

fn command(id: &str, spec: &bae_ui::MenuItemSpec, mcx: &bae_ui::MenuContext<'_>) -> Entry {
    let title = spec
        .label(mcx)
        .unwrap_or_else(|| spec.display_title().to_owned());
    let chinese = spec.title_zh.as_deref().unwrap_or_else(|| zh(&spec.title));
    let path = |tr: &dyn Fn(&str) -> String| {
        let names = spec.path.iter().map(|p| match p.as_str() {
            "App" => bae_platform::APP_NAME.to_owned(),
            p => tr(p),
        });
        names.collect::<Vec<_>>().join(" > ")
    };
    let group = path(&|p| tr(p).to_owned());
    let (en, cn) = (path(&str::to_owned), path(&|p| zh(p).to_owned()));
    let mut names = [
        (title.as_str(), group.as_str()),
        (chinese, cn.as_str()),
        (spec.title.as_str(), en.as_str()),
    ];
    if i18n::lang() == Lang::En {
        names.swap(1, 2);
    }
    Entry {
        what: What::Command(spec.invocation()),
        other: other(&title, &spec.title, chinese),
        names: Arc::new(Names::new(names)),
        key: format!("m:{id}"),
        used: None,
        title,
        group,
    }
}

/// The preset files (the user's and After Effects') and BAE's own presets.
fn preset_entries(resources: &Resources) -> Vec<Entry> {
    let own = builtins::LIBRARY.iter().map(|r| {
        let group = r.folder.replace('/', " > ");
        let source = PresetSource::Builtin(r.name.into());
        let title = tr(r.name).to_owned();
        Entry {
            names: Arc::new(Names::new([(title.as_str(), group.as_str()), (r.name, "")])),
            other: other(&title, r.name, zh(r.name)),
            key: preset_key(&source),
            used: None,
            what: What::Preset(source),
            title,
            group,
        }
    });
    let Some(index) = resources.get::<Arc<PresetIndex>>() else {
        return own.collect();
    };
    index.refresh(false);
    let entry = |e: &presets::IndexedPreset, top: &str| {
        let folders = std::iter::once(top).chain(e.folder.split('/'));
        let folders: Vec<&str> = folders.filter(|f| !f.is_empty()).collect();
        let group = folders.join(" > ");
        let source = e.source();
        Entry {
            title: e.name.clone(),
            other: None,
            names: Arc::new(Names::new([(e.name.as_str(), group.as_str())])),
            key: preset_key(&source),
            used: None,
            what: What::Preset(source),
            group,
        }
    };
    let user = tr("User Presets");
    let users = index.entries();
    let ae = index.ae();
    let ae = ae.iter().flat_map(|ae| ae.entries.iter());
    own.chain(users.iter().map(|e| entry(e, user)))
        .chain(ae.map(|e| entry(e, "")))
        .collect()
}

fn preset_key(source: &PresetSource) -> String {
    match source {
        PresetSource::File(path) => format!("p:{}", path.display()),
        PresetSource::Builtin(name) => format!("b:{name}"),
    }
}

impl Open {
    fn new(mut entries: Vec<Entry>, comp: bool, layers: bool, kept: &Kept) -> Self {
        let used: HashMap<&str, u32> = kept.used.iter().map(String::as_str).zip(0..).collect();
        for e in &mut entries {
            e.used = used.get(e.key.as_str()).copied();
        }
        let mut open = Open {
            text: String::new(),
            entries,
            hits: Vec::new(),
            chosen: 0,
            recent: 0,
            offset: 0.0,
            reveal: false,
            comp,
            layers,
            held: true,
            drawn: false,
        };
        open.find(kept);
        open
    }

    /// Looks for `text`.
    fn find(&mut self, kept: &Kept) {
        let (only, text) = only(&self.text);
        let query = Query::new(text);
        let wanted = |e: &Entry| match only {
            Some(kind) => e.kind() == kind,
            None => match e.kind() {
                Kind::Effect => kept.effects,
                Kind::Preset => kept.presets,
                Kind::Command => kept.commands,
            },
        };
        let mut hits: Vec<(u32, usize)> = Vec::new();
        for (i, e) in self.entries.iter().enumerate().filter(|(_, e)| wanted(e)) {
            let Some(fits) = query.score(&e.names) else {
                continue;
            };
            // What was used goes before what fits a little better, the last used first.
            let fits = match e.used {
                Some(at) if query.is_empty() && at >= USED_SHOWN => 0,
                Some(at) if fits >= LOOSE || query.is_empty() => fits + (30 - at.min(25)) * STEP,
                _ if query.is_empty() => 0,
                _ => fits,
            };
            hits.push((fits, i));
        }
        self.recent = match query.is_empty() {
            true => hits.iter().filter(|(fits, _)| *fits > 0).count(),
            false => 0,
        };
        // Letters scattered over a name count only when nothing fits better.
        if hits.iter().any(|(fits, _)| *fits >= LOOSE) && !query.is_empty() {
            hits.retain(|(fits, _)| *fits >= LOOSE);
        }
        hits.cold_sort_by_key(|(fits, i)| (std::cmp::Reverse(*fits), *i));
        self.hits = hits.into_iter().map(|(_, i)| i).collect();
        (self.chosen, self.offset, self.reveal) = (0, 0.0, false);
    }

    fn chosen(&self) -> Option<&Entry> {
        self.hits.get(self.chosen).map(|i| &self.entries[*i])
    }

    /// Chooses the one `by` rows further on; from an end on to the other one with a single step.
    fn step(&mut self, by: i32) {
        let last = self.hits.len() as i32 - 1;
        if last < 0 {
            return;
        }
        let to = self.chosen as i32 + by;
        let to = match by.abs() == 1 && !(0..=last).contains(&to) {
            true => to.rem_euclid(last + 1),
            false => to.clamp(0, last),
        };
        self.chosen = to as usize;
        self.reveal = true;
    }
}

impl QuickApply {
    fn new(menus: Menus) -> Self {
        QuickApply {
            menus,
            file: Mutex::default(),
            kept: Mutex::default(),
            open: Mutex::default(),
        }
    }

    /// Opens it, with everything there is now.
    fn begin(&self, cx: &PanelContext<'_>) {
        let start = std::time::Instant::now();
        let session = common::session(cx.resources);
        let comp = common::active_comp(cx.stage, &session).is_some();
        let layers = !effects::selected_layers(cx).is_empty();
        let entries = entries(&self.menus, cx, Some(cx.panel.kind()));
        let open = Open::new(entries, comp, layers, &self.kept.lock().unwrap());
        let (count, took) = (open.entries.len(), start.elapsed());
        tracing::debug!("quick apply: {count} things to find, ready in {took:?}");
        *self.open.lock().unwrap() = Some(open);
    }

    /// Keeps `kept` for the next time.
    fn save(&self, kept: &Kept) {
        let Some(file) = self.file.lock().unwrap().clone() else {
            return;
        };
        let folder = file.parent().map_or(Ok(()), std::fs::create_dir_all);
        let written = folder.and_then(|()| std::fs::write(&file, serde_json::to_vec(kept)?));
        if let Err(error) = written {
            tracing::debug!("quick apply: {error}");
        }
    }

    /// Uses `entry`.
    fn run(&self, cx: &mut PanelContext<'_>, entry: &Entry, to: To) {
        {
            let mut kept = self.kept.lock().unwrap();
            kept.used.retain(|k| *k != entry.key);
            kept.used.insert(0, entry.key.clone());
            kept.used.truncate(USED_KEPT);
        }
        let selected = effects::selected_layers(cx);
        let new = to != To::Selected || selected.is_empty();
        let adjustment = to == To::Adjustment;
        match &entry.what {
            What::Command(inv) => cx.invoke_with(&inv.id, inv.params.clone()),
            What::Effect(m) if new => effects::apply_to_new_layer(cx, m, adjustment),
            What::Effect(m) => effects::apply(cx, &selected, m),
            What::Preset(p) if new => presets::apply_to_new_layer(cx, p, &p.parts(), adjustment),
            What::Preset(p) => presets::apply_to_selection(cx, &selected, p, &p.parts()),
        }
    }
}

impl ActionHandler for QuickApply {
    fn actions(&self) -> Vec<String> {
        vec![OPEN.to_owned()]
    }

    fn workspace(&self) -> Option<&str> {
        Some(crate::menus::WORKSPACE)
    }

    fn handle(&self, _: &Invocation, cx: &mut PanelContext<'_>) -> bool {
        self.begin(cx);
        true
    }
}

impl DialogHost for QuickApply {
    fn is_open(&self, _: &Resources) -> bool {
        self.open.lock().unwrap().is_some()
    }

    fn ui(&self, ctx: &egui::Context, cx: &mut PanelContext<'_>) {
        let Some(mut open) = self.open.lock().unwrap().take() else {
            return;
        };
        let mut kept = self.kept.lock().unwrap().clone();
        let done = window::show(ctx, cx, &mut open, &mut kept);
        let before = std::mem::replace(&mut *self.kept.lock().unwrap(), kept.clone());
        // (Where it is dragged to is kept when it closes.)
        let changed = before
            != Kept {
                center: before.center,
                ..kept.clone()
            };
        match done {
            None => {
                if changed {
                    self.save(&kept);
                }
                *self.open.lock().unwrap() = Some(open);
            }
            Some(window::Done::Closed) => self.save(&kept),
            Some(window::Done::Run(to)) => {
                if let Some(entry) = open.chosen() {
                    self.run(cx, entry, to);
                }
                let kept = self.kept.lock().unwrap().clone();
                self.save(&kept);
            }
        }
    }
}

/// Keeps what is kept in `file` (the shell, at start-up).
pub fn register_quick_apply(app: &mut bae_app::App, file: PathBuf) {
    let Some(quick) = app.resource::<Arc<QuickApply>>() else {
        return;
    };
    let kept = std::fs::read(&file).ok();
    if let Some(kept) = kept.and_then(|data| bae_model::read_json(&data).ok()) {
        *quick.kept.lock().unwrap() = kept;
    }
    *quick.file.lock().unwrap() = Some(file);
}

pub(crate) fn register(app: &mut bae_app::AppBuilder) {
    i18n::register(ZH);
    let quick = Arc::new(QuickApply::new(Menus::of(app)));
    app.insert_resource(quick.clone());
    let _ = app.register(OPEN, ActionInfo::new("Quick Apply..."));
    let _ = app.register_arc::<dyn ActionHandler>("bae-ui-motion.quick-apply", quick.clone());
    let _ = app.register_arc::<dyn DialogHost>("bae-ui-motion.quick-apply", quick);
}

/// Chinese (AE 26.2's own words where it has them).
pub(crate) const ZH: &[(&str, &str)] = &[
    ("Quick Apply", "快速应用"),
    ("Menu Commands", "菜单命令"),
    ("Show Dialog at Pointer Location", "在光标位置显示对话框"),
    ("Apply to Selected Layer(s)", "应用到选定图层"),
    ("Apply to New Solid Layer", "应用到新纯色图层"),
    ("Apply to New Layer", "应用到新图层"),
    ("Apply to New Adjustment Layer", "应用到新调整图层"),
    ("Run", "运行"),
    ("Run Command", "运行命令"),
    ("Keyboard Shortcut", "键盘快捷键"),
    ("Unassigned", "未分配"),
    ("No results found", "未找到结果"),
    ("Recently Used", "最近使用"),
    (
        "Names, English or pinyin (e: effects, p: presets, m: menus)",
        "名称、英文或拼音首字母（e: 效果，p: 预设，m: 菜单）",
    ),
];

#[cfg(test)]
mod tests;
