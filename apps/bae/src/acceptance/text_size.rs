//! Preferences ▸ Appearance ▸ UI Text Size: at every size, in both languages,
//! in a window of 1280 × 720, every text of the workspaces and the dialogs
//! can be read. No text lies on another and none is cut off in the middle of
//! a letter ([`bae_ui::testing::text_problems`]); a new panel is looked at as
//! soon as it is in a workspace.

use bae_ui::dock::panel_areas;
use bae_ui::testing::{TextProblem, TextTrouble, text_problems};
use egui_kittest::kittest::NodeT as _;

use super::*;

/// The window, in the pixels of a display at 100 %.
const WINDOW: egui::Vec2 = egui::vec2(1280.0, 720.0);

/// The choices of the preference and their scale.
fn sizes() -> Vec<(&'static str, f32)> {
    let mut prefs = bae_prefs::Preferences::default();
    let key = bae_prefs::keys::UI_TEXT_SIZE;
    let pref = bae_prefs::schema::find(key).expect("the preference");
    let bae_prefs::schema::Kind::Choice { options, .. } = pref.kind else {
        panic!("not a choice");
    };
    let scale = |o: &bae_prefs::schema::Opt| {
        prefs.set(key, o.value);
        (o.value, prefs.ui_scale())
    };
    options.iter().map(scale).collect()
}

/// Whether a text may be cut where it is: a list or a time axis that runs on.
fn runs_on(panel: Option<&str>, text: &str) -> bool {
    // The time ruler's labels at its two ends, as in AE.
    let time = text
        .chars()
        .all(|c| c.is_ascii_digit() || ":;+sf".contains(c));
    matches!(panel, Some(p) if p.starts_with("timeline")) && time
}

/// Whether `panel` has a scroll bar along its width now.
fn scrolls_sideways(h: &Ui, panel: &str) -> bool {
    let root = h.root();
    let Some(pane) = layout::find_pane(root.accesskit_node(), panel) else {
        return false;
    };
    let mut nodes = Vec::new();
    layout::widgets(pane, &mut nodes);
    let ppp = h.ctx.pixels_per_point();
    nodes.iter().any(|n| {
        let r = layout::rect_of(n, ppp);
        n.role() == egui::accesskit::Role::ScrollBar && r.width() > r.height()
    })
}

/// The problems of the frame last drawn, each with the panel it is in.
/// `under`: a dialog or a floating window may cover part of the panels.
fn look(h: &mut Ui, place: &str, under: bool, out: &mut Vec<String>) {
    settle(h);
    let areas = panel_areas(&h.ctx);
    for problem in text_problems(&h.output().shapes) {
        let TextProblem { text, rect, what } = &problem;
        let area = areas.iter().find(|a| a.rect.contains(rect.left_center()));
        let panel = area.map(|a| a.panel.as_str());
        match what {
            TextTrouble::Covered { .. } if under => continue,
            // A panel wider than its frame scrolls.
            TextTrouble::Cut { .. } | TextTrouble::Covered { .. } => {
                let wide = area.is_some_and(|a| a.content.x > a.rect.width() + 0.5);
                let scrolls = wide || panel.is_some_and(|p| scrolls_sideways(h, p));
                if scrolls || runs_on(panel, text) {
                    continue;
                }
            }
            TextTrouble::Over { .. } => {}
        }
        let line = format!("{place}, {}: {problem}", panel.unwrap_or("window"));
        if !out.contains(&line) {
            out.push(line);
        }
    }
}

fn demo(scale: f32) -> Ui {
    let mut h = gui_scaled(Gui::new(), WINDOW / scale, scale);
    for inv in bae_ui_motion::demo::steps() {
        h.state_mut().dispatch(inv);
    }
    let gui = h.state();
    bae_ui_motion::demo::open(gui.app.resources(), gui.stage());
    settle(&mut h);
    h
}

fn read_everything() {
    let mut problems = Vec::new();
    for (name, scale) in sizes() {
        let mut h = demo(scale);
        let workspaces = h.state().workspace.workspaces();
        for (id, _) in &workspaces {
            h.state_mut().invoke(Invocation::with_params(
                ids::SWITCH_WORKSPACE,
                serde_json::json!({ "id": id }),
            ));
            let floats = id == "ae_undocked_panels";
            look(
                &mut h,
                &format!("{name}, workspace {id}"),
                floats,
                &mut problems,
            );
        }
        for page in bae_prefs::PAGES {
            h.state_mut().workspace.show_settings(Some(page.id));
            look(
                &mut h,
                &format!("{name}, Preferences {}", page.id),
                true,
                &mut problems,
            );
            key(&mut h, egui::Modifiers::NONE, egui::Key::Escape);
        }
        for dialog in DIALOGS {
            h.state_mut().invoke(Invocation::new(*dialog));
            look(&mut h, &format!("{name}, {dialog}"), true, &mut problems);
            key(&mut h, egui::Modifiers::NONE, egui::Key::Escape);
        }
    }
    // `BAE_TEXT_REPORT=<folder>`: the list as a file, one for each language.
    if let Some(folder) = std::env::var_os("BAE_TEXT_REPORT") {
        let name = format!("text-{:?}.txt", bae_ui::i18n::lang());
        std::fs::write(Path::new(&folder).join(name), problems.join("\n")).unwrap();
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

/// Dialogs that open on the demo project.
const DIALOGS: &[&str] = &[
    "motion.comp.composition_settings",
    "motion.file.project_settings",
    "motion.layer.layer_settings",
    "motion.layer.time_stretch",
    "motion.layer.auto_trace",
    "motion.view.go_to_time",
    "motion.edit.templates_render_settings",
    "motion.edit.templates_output_module",
    ids::KEYBOARD_SHORTCUTS,
    ids::ABOUT,
];

#[test]
fn every_text_can_be_read_at_every_size() {
    if !in_child(
        "acceptance::text_size::every_text_can_be_read_at_every_size",
        &[("BAE_LANG", "en")],
    ) {
        return;
    }
    crate::i18n::init_from_env();
    read_everything();
}

#[test]
fn every_text_can_be_read_at_every_size_in_chinese() {
    if !in_child(
        "acceptance::text_size::every_text_can_be_read_at_every_size_in_chinese",
        &[("BAE_LANG", "zh")],
    ) {
        return;
    }
    crate::i18n::init_from_env();
    read_everything();
}
