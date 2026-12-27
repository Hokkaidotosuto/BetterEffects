//! A narrow window: the tool options and the controls under the composition
//! that have no room are in the menu of a » button (`bae_ui::strip`), where
//! they work as in their row.

use bae_model::{PrimPath, Value};
use egui::{Modifiers, Rect, vec2};
use egui_kittest::kittest::{NodeT as _, Queryable as _};

use super::*;

/// The Composition viewer's image area.
fn canvas(h: &Ui) -> Rect {
    h.root()
        .query_all_by_label("Composition")
        .map(|n| n.rect())
        .max_by(|a, b| a.area().total_cmp(&b.area()))
        .expect("composition viewer")
}

/// The toolbar button (or flyout row) named `label`, topmost first.
fn button(h: &Ui, label: &str) -> Rect {
    h.root()
        .query_all_by_label(label)
        .map(|n| n.rect())
        .min_by(|a, b| a.top().total_cmp(&b.top()))
        .unwrap_or_else(|| panic!("no “{label}”"))
}

/// The » buttons, from the toolbar's down.
fn more(h: &Ui) -> Vec<Rect> {
    let mut all: Vec<Rect> = h
        .root()
        .query_all_by_label("More Controls")
        .map(|n| n.rect())
        .collect();
    all.sort_by(|a, b| a.top().total_cmp(&b.top()));
    all
}

/// A window too narrow for the options of the tool: the workspace bar gives
/// way (as in AE 26.2.1), and what still does not fit works in the » menu.
#[test]
fn tool_options_without_room_work_in_a_menu() {
    let mut h = gui_sized(Gui::new(), vec2(1000.0, 720.0));
    comp_with(&mut h, &["shape:rect"]);
    let layer = h.state().selected_layers()[0].clone();
    h.state_mut().dispatch(bae_ui::Invocation::with_params(
        "shape.add_item",
        serde_json::json!({"targets": [layer], "item": "stroke", "width": 3.0}),
    ));
    settle(&mut h);
    let shown = |h: &Ui, label: &str| h.root().query_all_by_label(label).next().is_some();
    assert!(shown(&h, "Snapping"));
    assert!(!shown(&h, "Stroke Width"), "no room for it");
    assert!(shown(&h, "Default") && !shown(&h, "Review"));
    let at = more(&h)[0].center();
    click_at(&mut h, at);
    settle(&mut h);
    for label in [
        "Fill Color",
        "Stroke Color",
        "Stroke Width",
        "Auto-Open Panel",
    ] {
        assert!(shown(&h, label), "{label} in the menu");
    }
    let items = |h: &Ui, t: bae_model::PrimType| -> Vec<PrimPath> {
        let stage = h.state().stage();
        let is = |p: &PrimPath| stage.prim(p).and_then(|v| v.prim_type().cloned());
        let all = stage.traverse().into_iter();
        all.filter(|p| is(p) == Some(t.clone())).collect()
    };
    let field = button(&h, "Stroke Width").center();
    drag(&mut h, field, field + vec2(40.0, 0.0), Modifiers::NONE);
    let stroke = items(&h, bae_model::PrimType::STROKE)[0].clone();
    let width = h.state().stage().prim(&stroke);
    let width = width.and_then(|v| v.value("width").cloned());
    assert!(
        matches!(width, Some(Value::Float(w)) if w > 3.0),
        "{width:?}"
    );
    // A list opened from the menu: the menu stays.
    let fills = items(&h, bae_model::PrimType::FILL).len();
    let at = button(&h, "Add").center();
    click_at(&mut h, at);
    settle(&mut h);
    let at = button(&h, "Gradient Stroke").center();
    assert_eq!(items(&h, bae_model::PrimType::FILL).len(), fills);
    let before = h.state().stage().traverse().len();
    click_at(&mut h, at);
    settle(&mut h);
    assert!(h.state().stage().traverse().len() > before, "an item added");
    assert!(shown(&h, "Stroke Width"));
    // A press elsewhere closes it.
    let at = canvas(&h).center();
    click_at(&mut h, at);
    settle(&mut h);
    assert!(!shown(&h, "Stroke Width"));
}

/// The same under the composition: its buttons are in the menu of a ».
#[test]
fn view_controls_without_room_work_in_a_menu() {
    let mut h = gui_sized(Gui::new(), vec2(760.0, 700.0));
    comp_with(&mut h, &["motion.layer.new.solid"]);
    let grid = "Toggle Transparency Grid";
    let on = |h: &Ui| h.get_by_label(grid).accesskit_node().toggled();
    assert!(h.root().query_by_label(grid).is_none());
    let at = more(&h).last().expect("a » under the composition").center();
    click_at(&mut h, at);
    settle(&mut h);
    assert!(h.root().query_by_label("Take Snapshot").is_some());
    let before = on(&h);
    let at = button(&h, grid).center();
    click_at(&mut h, at);
    settle(&mut h);
    assert_ne!(on(&h), before);
}
