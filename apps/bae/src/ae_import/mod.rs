//! "Import from After Effects": what of After Effects' settings is made BAE's, and how it
//! is put back. Each import is written down in `<state>/ae-import.json`.

mod window;
pub(crate) mod workspaces;

use std::collections::BTreeMap;
use std::io;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use bae_app::Resources;
use bae_host::ae_prefs::AfterEffects;
use bae_platform::{AppDirs, SettingsFile, VersionedSettings};
use bae_prefs::PrefsStore;
use bae_prefs::ae::{Place, Shortcut, Values};
use bae_ui::keymap::KeymapOverrides;
use bae_ui::presets::AE_KEYMAP;
use bae_ui::workbench::{ShortcutsInUse, Workbench};
use bae_ui_motion::catalog::shortcuts as ae_shortcuts;
use bae_ui_motion::render_queue::ae_templates::{self, AeTemplates};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::i18n::tr;
pub use window::{Answer, CHOOSE_FOLDER, Window};
use workspaces::{AeWorkspace, ScriptPanel, Whose};

/// What an After Effects has for BAE.
#[derive(Default)]
pub struct Contents {
    /// What its preferences files say, and what they do not say of it.
    pub values: Values,
    pub place: Place,
    pub workspaces: Vec<(AeWorkspace, Whose)>,
    /// The panels of scripts in the workspace in use.
    pub panels: Vec<ScriptPanel>,
    /// The name of its keyboard shortcuts and what the user changed in them; `None`: they
    /// are AE's own.
    pub shortcuts: Option<(String, Vec<Shortcut>)>,
    /// The user's Render Settings and Output Module templates.
    pub templates: AeTemplates,
    /// The projects opened last that are still there, and when that was.
    pub recent: Vec<(PathBuf, u64)>,
    /// Files that could not be read, and why.
    pub unread: Vec<(PathBuf, String)>,
    /// How many plug-ins and scripts BAE finds in After Effects' own folders.
    pub plug_ins: usize,
    pub scripts: usize,
    /// The folders with its animation presets, and how many are in each.
    pub presets: Vec<(bae_aex::PresetFolder, usize)>,
    /// It is open: its files say what it last saved.
    pub open: bool,
}

/// Reads what `ae` has. Takes a while with many plug-ins: not on the UI thread.
pub fn contents(ae: &AfterEffects) -> Contents {
    let (values, unread) = ae.read();
    let in_use = AfterEffects::workspace_in_use(&values);
    let workspaces = workspaces::all_in(&ae.folder, in_use);
    let used = workspaces.iter().find(|(_, whose)| *whose == Whose::InUse);
    let panels = used.map(|(w, _)| w.script_panels()).unwrap_or_default();
    let place = ae.place(&values);
    let unread = unread.into_iter().map(|(f, e)| (f, e.to_string()));
    let mut unread: Vec<_> = unread.collect();
    let shortcuts = ae.shortcuts(&values).unwrap_or_else(|error| {
        unread.push((ae.folder.join("aeks"), error.to_string()));
        None
    });
    let mut contents = Contents {
        place,
        panels,
        workspaces,
        shortcuts: shortcuts.filter(|(_, changed)| !changed.is_empty()),
        unread,
        ..Contents::default()
    };
    contents.templates = AeTemplates::read(&values);
    let recent = values.recent_projects().into_iter();
    let recent = recent.map(|(path, at)| (PathBuf::from(path), at));
    contents.recent = recent.filter(|(path, _)| path.is_file()).collect();
    contents.values = values;
    if ae.here {
        contents.open = bae_aex::ae_is_open();
        contents.plug_ins = bae_aex::ae_plugin_count();
        let scripts = bae_aex::ae_script_folders();
        let count = scripts
            .iter()
            .map(|f| bae_ui_motion::scripts::count_scripts(f));
        contents.scripts = count.sum();
        let presets = bae_aex::preset_folders(&bae_aex::added_folders()).into_iter();
        let presets = presets.map(|(_, folder)| (count_presets(&folder.path, 0), folder));
        let presets = presets.filter(|(count, _)| *count > 0);
        contents.presets = presets.map(|(count, folder)| (folder, count)).collect();
    }
    contents
}

/// How many `.ffx` are in `folder` and those in it.
fn count_presets(folder: &std::path::Path, depth: usize) -> usize {
    let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
    let count = entries.map(|entry| {
        let path = entry.path();
        let preset = path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("ffx"));
        match entry.file_type() {
            Ok(kind) if kind.is_dir() && depth < 20 => count_presets(&path, depth + 1),
            _ => usize::from(preset),
        }
    });
    count.sum()
}

/// What an import did, in the user's words.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Done {
    /// What was made of each kind of thing.
    pub moved: Vec<(Kind, String)>,
    /// What was not, and why.
    pub left: Vec<(String, String)>,
}

/// The kinds of things an After Effects has for BAE.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Preferences,
    Shortcuts,
    Workspaces,
    ScriptPanels,
    Templates,
    Recent,
    PlugIns,
    Scripts,
    Presets,
}

/// Imports what is chosen in `window` from its After Effects.
pub fn run(
    window: &Window,
    workbench: &mut Workbench,
    store: &PrefsStore,
    resources: &Resources,
    records: Option<&Records>,
) -> Done {
    let mut done = Done::default();
    let (Some(ae), Some(contents)) = (window.after_effects(), window.contents()) else {
        return done;
    };
    let mut import = Import {
        from: ae.name.clone(),
        at: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs()),
        ..Import::default()
    };
    let preferences: Vec<_> = window.chosen_preferences().collect();
    if !preferences.is_empty() {
        let said = tr("{n} changed").replace("{n}", &preferences.len().to_string());
        match take_preferences(store, preferences, &mut import) {
            Ok(()) => {
                done.moved.push((Kind::Preferences, said));
                left_out(&contents.values, &mut done);
            }
            Err(error) => done
                .left
                .push((tr("Preferences").to_owned(), error.to_string())),
        }
    }
    let chosen: Vec<_> = window.chosen_workspaces().collect();
    let uses = chosen.iter().any(|(_, whose)| *whose == Whose::InUse);
    if !chosen.is_empty() {
        take_workspaces(&chosen, &ae.name, workbench, &mut import, &mut done);
    }
    if window.is_chosen(Kind::ScriptPanels) {
        take_script_panels(&contents.panels, uses, workbench, &mut import, &mut done);
    }
    if let Some((name, changed)) = &contents.shortcuts
        && window.is_chosen(Kind::Shortcuts)
    {
        take_shortcuts(name, changed, workbench, &mut import, &mut done);
    }
    if window.is_chosen(Kind::Templates) {
        take_templates(&contents.templates, resources, &mut import, &mut done);
    }
    if window.is_chosen(Kind::Recent)
        && let Some(dirs) = resources.get::<AppDirs>()
    {
        match crate::recent::add(dirs, &contents.recent) {
            Ok(added) => {
                let said = tr("{n} added").replace("{n}", &added.len().to_string());
                done.moved.push((Kind::Recent, said));
                import.recent = added;
            }
            Err(error) => {
                let what = tr("Recent Projects").to_owned();
                done.left.push((what, error.to_string()));
            }
        }
    }
    let something = import
        != Import {
            from: ae.name.clone(),
            at: import.at,
            ..Import::default()
        };
    if something && let Some(Err(error)) = records.map(|r| r.add(import)) {
        tracing::warn!("the import is not written down: {error}");
        let what = tr("The way back to before the import").to_owned();
        done.left.push((what, error.to_string()));
    }
    workbench.save_soon();
    done
}

/// What of AE's preferences BAE does not take over.
fn left_out(values: &Values, done: &mut Done) {
    let mut left = |what: &str, why: &str| {
        done.left.push((tr(what).to_owned(), tr(why).to_owned()));
    };
    let fonts = values.text("General Section", "Font Panel Favorites");
    if fonts.is_some_and(|f| !f.is_empty()) {
        left("Favorite fonts", "BAE's font menu has no favorites yet.");
    }
    left(
        "What scripts and plug-ins keep for themselves",
        "Licenses can be in it, so it is not read.",
    );
}

/// Makes `chosen` workspaces of the user's and goes to the one in use in AE, or the first.
fn take_workspaces(
    chosen: &[&(AeWorkspace, Whose)],
    from: &str,
    workbench: &mut Workbench,
    import: &mut Import,
    done: &mut Done,
) {
    let before = workbench.active_workspace().to_owned();
    let (mut made, mut names, mut left_out) = (Vec::new(), Vec::new(), Vec::new());
    let mut front = 0;
    let size = Some(workbench.panels_size()).filter(|s| s.min_elem() > 0.0);
    for (at, (workspace, whose)) in chosen.iter().enumerate() {
        let known = |id: &str| workbench.has_panel(id);
        let layout = workspace.layout(&known, &mut left_out, size.map(Into::into));
        let taken = |title: &str| {
            let mut there = workbench.workspaces();
            there.any(|(_, w)| w.title == title || tr(&w.title) == title)
        };
        let named = if taken(&workspace.name) {
            format!("{} ({from})", workspace.name)
        } else {
            workspace.name.clone()
        };
        let mut title = named.clone();
        let mut n = 2;
        while taken(&title) {
            title = format!("{named} {n}");
            n += 1;
        }
        made.push(workbench.add_workspace(&title, AE_KEYMAP.to_owned(), layout));
        names.push(title);
        if *whose == Whose::InUse {
            front = at;
        }
    }
    workbench.switch_workspace(&made[front]);
    let said = tr("{n}; “{name}” is in front").replace("{n}", &made.len().to_string());
    done.moved
        .push((Kind::Workspaces, said.replace("{name}", &names[front])));
    let why = tr("BAE does not have this panel; its place went to the others.");
    for panel in left_out {
        let what = tr("Workspaces: the panel “{panel}”").replace("{panel}", &panel);
        done.left.push((what, why.to_owned()));
    }
    import.workspaces = Some(Workspaces { before, made });
}

/// Adds AE's templates to the user's.
fn take_templates(
    templates: &AeTemplates,
    resources: &Resources,
    import: &mut Import,
    done: &mut Done,
) {
    match templates.add(resources) {
        Ok(added) => {
            let names = added.render.iter().chain(&added.outputs);
            let names: Vec<_> = names.map(String::as_str).collect();
            done.moved.push((Kind::Templates, names.join(", ")));
            import.templates = added;
        }
        Err(error) => done.left.push((tr("Render Templates").to_owned(), error)),
    }
    for (name, why) in &templates.left {
        let what = tr("The render template “{name}”").replace("{name}", name);
        done.left.push((what, tr(why).to_owned()));
    }
}

/// AE's shortcuts `changed` as changes of BAE's, and what is left out.
pub fn shortcut_changes(
    changed: &[Shortcut],
    workbench: &Workbench,
) -> (KeymapOverrides, usize, Vec<ae_shortcuts::NotMoved>) {
    let keymap = workbench.extended_keymap(AE_KEYMAP);
    ae_shortcuts::changes(changed, &keymap, &|key| key.status.works())
}

/// Makes AE's shortcuts called `name` a preset, and uses it.
fn take_shortcuts(
    name: &str,
    changed: &[Shortcut],
    workbench: &mut Workbench,
    import: &mut Import,
    done: &mut Done,
) {
    let (changes, moved, left) = shortcut_changes(changed, workbench);
    for not_moved in left {
        let (command, why) = said(&not_moved, workbench);
        let what = tr("Shortcut: {command}").replace("{command}", &command);
        done.left.push((what, why.to_owned()));
    }
    if changes.is_empty() {
        return;
    }
    let before = workbench.shortcuts_in_use(AE_KEYMAP);
    // (AE calls the first one it makes "Custom", as BAE does.)
    let name = tr("{name} (After Effects)").replace("{name}", name);
    match workbench.add_shortcuts(AE_KEYMAP, &name, changes) {
        Ok(file) => {
            let after = workbench.shortcuts_in_use(AE_KEYMAP);
            import.shortcuts = Some(Shortcuts { before, after });
            let said = tr("{n} commands, as “{name}”").replace("{n}", &moved.to_string());
            let name = file.strip_suffix(".txt").unwrap_or(&file);
            done.moved
                .push((Kind::Shortcuts, said.replace("{name}", name)));
        }
        Err(error) => {
            let what = tr("Keyboard Shortcuts").to_owned();
            done.left.push((what, error.to_string()));
        }
    }
}

/// A shortcut that is left out: its command and keys, and why.
pub fn said(left: &ae_shortcuts::NotMoved, workbench: &Workbench) -> (String, &'static str) {
    let (command, why) = match &left.action {
        Some((action, params)) => (
            workbench.command_title(action, params),
            tr("BAE cannot have this key as a shortcut."),
        ),
        // (AE's own name of it: BAE has none.)
        None => (left.command.clone(), tr("BAE does not have this command.")),
    };
    match left.keys.is_empty() {
        true => (command, why),
        false => (format!("{command}  {}", left.keys), why),
    }
}

/// Puts the shortcuts back, unless the user has changed them since: then they stay.
fn put_back_shortcuts(workbench: &mut Workbench, import: &Import) -> io::Result<bool> {
    let Some(shortcuts) = &import.shortcuts else {
        return Ok(true);
    };
    let now = workbench.shortcuts_in_use(AE_KEYMAP);
    if now != shortcuts.after {
        return Ok(now == shortcuts.before);
    }
    workbench.use_shortcuts(AE_KEYMAP, shortcuts.before.clone());
    if let Some(made) = &shortcuts.after.preset {
        workbench.delete_shortcuts(AE_KEYMAP, made)?;
    }
    Ok(true)
}

/// Opens the panels of scripts AE had open beside the same panels; `there`: the workspace
/// they are in is BAE's now, with them.
fn take_script_panels(
    panels: &[ScriptPanel],
    there: bool,
    workbench: &mut Workbench,
    import: &mut Import,
    done: &mut Done,
) {
    let mut placed = Vec::new();
    for panel in panels {
        if !workbench.has_panel(&panel.panel) {
            let what = tr("The script panel “{panel}”").replace("{panel}", &panel.script);
            let why = tr("BAE does not find this script.").to_owned();
            // (The workspace has said so of a panel.)
            done.left.retain(|(said, _)| !said.contains(&panel.script));
            done.left.push((what, why));
            continue;
        }
        let id = bae_ui::PanelId::new(&*panel.panel);
        let beside = panel.beside.iter().map(|b| bae_ui::PanelId::new(&**b));
        let beside: Vec<_> = beside.collect();
        if !there && workbench.open_panel_beside(id, &beside) {
            import.panels.push(panel.panel.clone());
            import.panels_in = workbench.active_workspace().to_owned();
        }
        placed.push(&*panel.script);
    }
    if !placed.is_empty() {
        let said = tr("{panels}: where they were").replace("{panels}", &placed.join(", "));
        done.moved.push((Kind::ScriptPanels, said));
    }
}

/// Puts everything back as it was before the last import. What stays, because the user has
/// changed it since.
pub fn put_back(
    workbench: &mut Workbench,
    store: &PrefsStore,
    resources: &Resources,
    records: &Records,
) -> io::Result<Vec<String>> {
    let mut stays = Vec::new();
    let Some(import) = records.last() else {
        return Ok(stays);
    };
    for key in put_back_preferences(store, &import)? {
        let name = bae_prefs::schema::find(&key).map(window::name_of);
        stays.extend(name);
    }
    if !put_back_shortcuts(workbench, &import)? {
        stays.push(tr("Keyboard Shortcuts").to_owned());
    }
    if !import.templates.is_empty() {
        ae_templates::take_away(&import.templates, resources).map_err(io::Error::other)?;
    }
    if !import.recent.is_empty()
        && let Some(dirs) = resources.get::<AppDirs>()
    {
        crate::recent::remove(dirs, &import.recent)?;
    }
    let now = workbench.active_workspace().to_owned();
    if !import.panels.is_empty() && workbench.switch_workspace(&import.panels_in) {
        for panel in &import.panels {
            workbench.take_out_panel(&bae_ui::PanelId::new(&**panel));
        }
        workbench.switch_workspace(&now);
    }
    put_back_workspaces(workbench, &import);
    records.remove_last()?;
    Ok(stays)
}

/// What one import changed.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Import {
    /// `After Effects 2026 (26.2)`.
    pub from: String,
    /// Seconds since 1970.
    pub at: u64,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub preferences: BTreeMap<String, Changed>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shortcuts: Option<Shortcuts>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspaces: Option<Workspaces>,
    #[serde(default, skip_serializing_if = "ae_templates::Added::is_empty")]
    pub templates: ae_templates::Added,
    /// Projects added to the recent ones.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recent: Vec<PathBuf>,
    /// Panels that were opened, and the workspace they were opened in.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub panels: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub panels_in: String,
}

/// A preference before and after.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Changed {
    /// `null`: BAE chose it itself.
    pub before: Value,
    pub after: Value,
}

/// The keyboard shortcuts before and after.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Shortcuts {
    pub before: ShortcutsInUse,
    pub after: ShortcutsInUse,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Workspaces {
    /// The one that was in front.
    pub before: String,
    /// Those made.
    pub made: Vec<String>,
}

/// Every import that has not been put back, the last one last.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
struct Imports(Vec<Import>);

impl VersionedSettings for Imports {
    const KIND: &'static str = "bae-ae-import";
    const VERSION: u32 = 1;
}

/// Where the imports are written down.
#[derive(Clone, Debug)]
pub struct Records(SettingsFile<Imports>);

impl Records {
    pub fn new(dirs: &AppDirs) -> Self {
        Records(SettingsFile::new(dirs.state_file("ae-import.json")))
    }

    /// The last import, which is the one to be put back.
    pub fn last(&self) -> Option<Import> {
        self.0.load().value.0.pop()
    }

    pub fn add(&self, import: Import) -> io::Result<()> {
        let mut all = self.0.load().value;
        all.0.push(import);
        self.0.save(&all)
    }

    /// Takes the last one away: it has been put back.
    pub fn remove_last(&self) -> io::Result<()> {
        let mut all = self.0.load().value;
        all.0.pop();
        self.0.save(&all)
    }
}

/// Changes the preferences `values`, by key; what that changed is put into `import`.
pub fn take_preferences(
    store: &PrefsStore,
    values: impl IntoIterator<Item = (&'static str, Value)>,
    import: &mut Import,
) -> io::Result<()> {
    let before = store.current();
    let mut prefs = (*before).clone();
    for (key, value) in values {
        prefs.set(key, value);
    }
    // (One can change others: the grid's colors, an expression editor theme.)
    let (old, new) = (before.to_json(), prefs.to_json());
    for (key, after) in &new {
        if old.get(key) != Some(after) {
            let before = old.get(key).cloned().unwrap_or(Value::Null);
            let after = after.clone();
            let changed = Changed { before, after };
            import.preferences.insert(key.clone(), changed);
        }
    }
    store.set(prefs)
}

/// Puts the preferences back; the keys of those the user has changed since, which stay.
pub fn put_back_preferences(store: &PrefsStore, import: &Import) -> io::Result<Vec<String>> {
    let mut values = store.current().to_json();
    let mut kept = Vec::new();
    for (key, changed) in &import.preferences {
        let now = values.get(key).unwrap_or(&Value::Null);
        if *now == changed.before {
            // (Putting it back did not come to its end before.)
        } else if *now != changed.after {
            kept.push(key.clone());
        } else if changed.before.is_null() {
            values.remove(key);
        } else {
            values.insert(key.clone(), changed.before.clone());
        }
    }
    store.set(store.current().with_values(&values))?;
    Ok(kept)
}

/// What is said before the last import is put back, if that takes away something the user has
/// made since: the workspaces imported and changed after it.
pub fn lost_by_put_back(workbench: &Workbench, records: &Records) -> Option<String> {
    let made = records.last()?.workspaces?.made;
    let there = workbench.workspaces();
    let there: Vec<_> = there
        .filter(|(id, _)| made.iter().any(|m| m == id))
        .collect();
    let changed = there
        .iter()
        .filter(|(id, _)| workbench.is_workspace_changed(id));
    let changed: Vec<_> = changed.map(|(_, w)| &*w.title).collect();
    if changed.is_empty() {
        return None;
    }
    let said = tr(
        "Put Back deletes the {n} workspaces that were imported, also what you changed in them since: {names}.",
    );
    let said = said.replace("{n}", &there.len().to_string());
    Some(said.replace("{names}", &changed.join(tr(", "))))
}

/// Takes the workspaces made away again and goes back to the one that was in front.
pub fn put_back_workspaces(workbench: &mut Workbench, import: &Import) {
    let Some(workspaces) = &import.workspaces else {
        return;
    };
    let made = |id: &str| workspaces.made.iter().any(|m| m == id);
    if made(workbench.active_workspace()) && !workbench.switch_workspace(&workspaces.before) {
        let all: Vec<_> = workbench
            .workspaces()
            .map(|(id, _)| id.to_owned())
            .collect();
        if let Some(other) = all.into_iter().find(|id| !made(id)) {
            workbench.switch_workspace(&other);
        }
    }
    for id in &workspaces.made {
        workbench.delete_workspace(id);
    }
    workbench.save_soon();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preferences_are_taken_and_put_back() {
        let store = PrefsStore::default();
        let mut mine = (*store.current()).clone();
        mine.set("previews.idle_delay_before_caching", 3);
        store.set(mine.clone()).unwrap();
        let mut import = Import::default();
        let values = [
            ("project.auto_save_interval_minutes", Value::from(20)),
            ("previews.idle_delay_before_caching", 8.into()),
            // (Its two colors come with it.)
            (
                "grids_guides.transparency_grid_colors_preset",
                "dark".into(),
            ),
            // The computer's own until now.
            ("disk.max_disk_cache_size_gb", 22.into()),
            ("appearance.show_tool_tips", true.into()),
        ];
        take_preferences(&store, values, &mut import).unwrap();
        let now = store.current();
        assert_eq!(now.int("project.auto_save_interval_minutes"), 20);
        assert_eq!(now.str("grids_guides.transparency_grid_color_1"), "#333333");
        assert_eq!(now.explicit_disk_limit_gb(), Some(22));
        assert!(!import.preferences.contains_key("appearance.show_tool_tips"));
        assert_eq!(import.preferences.len(), 6);

        // It is the same after BAE was closed.
        let text = serde_json::to_string(&import).unwrap();
        let import: Import = serde_json::from_str(&text).unwrap();
        // What the user has changed since stays.
        let mut since = (*store.current()).clone();
        since.set("project.auto_save_interval_minutes", 10);
        store.set(since).unwrap();
        let kept = put_back_preferences(&store, &import).unwrap();
        assert_eq!(kept, ["project.auto_save_interval_minutes"]);
        mine.set("project.auto_save_interval_minutes", 10);
        assert_eq!(store.current().to_json(), mine.to_json());
        assert_eq!(store.current().explicit_disk_limit_gb(), None);
        // Once more, as after an error on the way: only that one is the user's.
        let kept = put_back_preferences(&store, &import).unwrap();
        assert_eq!(kept, ["project.auto_save_interval_minutes"]);
        assert_eq!(store.current().to_json(), mine.to_json());
    }

    #[test]
    fn presets_are_counted_in_every_folder() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join("Text/Animate In")).unwrap();
        for file in [
            "a.ffx",
            "Text/b.FFX",
            "Text/Animate In/c.ffx",
            "read me.txt",
        ] {
            std::fs::write(root.path().join(file), "").unwrap();
        }
        assert_eq!(count_presets(root.path(), 0), 3);
        assert_eq!(count_presets(&root.path().join("none"), 0), 0);
    }

    #[test]
    fn imports_are_written_down_one_after_the_other() {
        let root = tempfile::tempdir().unwrap();
        let records = Records::new(&AppDirs::under_root(root.path().to_owned()));
        assert_eq!(records.last(), None);
        let import = |from: &str| Import {
            from: from.into(),
            ..Import::default()
        };
        records.add(import("one")).unwrap();
        records.add(import("two")).unwrap();
        assert_eq!(records.last(), Some(import("two")));
        records.remove_last().unwrap();
        assert_eq!(records.last(), Some(import("one")));
        records.remove_last().unwrap();
        assert_eq!(records.last(), None);
    }
}
