//! A row of controls in groups. The groups that do not fit go into the menu of
//! a » button after the last one that does, where they work as in the row.
//!
//! The contents are one closure that draws every group through [`Strip`]. It
//! is called for the row, and again for the open menu:
//!
//! ```
//! use bae_ui::strip;
//!
//! let ctx = bae_ui::testing::ctx_with_fonts();
//! let mut on = false;
//! let mut out = ctx.run_ui(Default::default(), |ui| {
//!     ui.horizontal(|ui| {
//!         let right = ui.max_rect().right();
//!         strip::show(ui, "options", right, &mut |ui, strip| {
//!             strip.group(ui, "snapping", |ui| {
//!                 ui.checkbox(&mut on, "Snapping");
//!             });
//!             strip.between(ui, |ui| {
//!                 ui.separator();
//!             });
//!             strip.group(ui, "fill", |ui| {
//!                 ui.label("Fill:");
//!             });
//!         });
//!     });
//! });
//! # out.textures_delta.clear();
//! ```
//!
//! While everything fits nothing is added: the groups are drawn straight into
//! the row's `Ui`, one after the other. How wide a group is is known from the
//! last time it was in the row; the first pass that finds the row too long is
//! done again.

use std::{fmt::Debug, hash::Hash};

use egui::{Id, Key, PopupKind, Ui};

use crate::a11y::Accessible as _;
use crate::i18n::tr;
use crate::icons::{self, Icon};

/// Side of the » button.
const MORE: f32 = 20.0;

/// The row being drawn, or its menu.
pub struct Strip {
    id: Id,
    /// The groups from this one on are in the menu.
    cut: usize,
    menu: bool,
    /// In the menu: groups are drawn side by side ([`Strip::row`]).
    side_by_side: bool,
    next: usize,
    found: Vec<Found>,
    /// The groups of each [`Strip::row`], in order.
    rows: Vec<std::ops::Range<usize>>,
    /// Something the row has no room for elsewhere ([`Strip::elsewhere`]).
    left_out: bool,
}

struct Found {
    width: f32,
    between: bool,
}

impl Strip {
    /// Controls that stay together. `key` names them within the row. Leave
    /// out what is only there to set them apart ([`Strip::between`]).
    pub fn group(&mut self, ui: &mut Ui, key: impl Hash + Debug, add: impl FnOnce(&mut Ui)) {
        let id = self.id.with(key);
        let mut add = Some(add);
        self.visit(ui, id, false, &mut |ui| {
            if let Some(add) = add.take() {
                add(ui);
            }
        });
    }

    /// A line or a gap between two groups: not in the menu, nor at the end
    /// of a row that is cut there.
    pub fn between(&mut self, ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
        let id = self.id.with(("between", self.next));
        let mut add = Some(add);
        self.visit(ui, id, true, &mut |ui| {
            if let Some(add) = add.take() {
                add(ui);
            }
        });
    }

    /// Groups that stand side by side in the menu too (tools); others have a
    /// line each there.
    pub fn row(&mut self, ui: &mut Ui, add: impl FnOnce(&mut Ui, &mut Self)) {
        let from = self.next;
        if !self.menu {
            add(ui, self);
            self.rows.push(from..self.next);
            return;
        }
        let end = self.rows.iter().find(|r| r.start == from).map(|r| r.end);
        match end.filter(|end| *end <= self.cut) {
            // All in the row above the menu.
            Some(end) => self.next = end,
            None => {
                self.side_by_side = true;
                ui.horizontal(|ui| add(ui, self));
                self.side_by_side = false;
            }
        }
    }

    /// Whether this is the menu, not the row.
    pub fn in_menu(&self) -> bool {
        self.menu
    }

    /// Controls that stand elsewhere in the bar while there is room there
    /// (`shown`), and in the menu otherwise.
    pub fn elsewhere(&mut self, ui: &mut Ui, shown: bool, add: impl FnOnce(&mut Ui)) {
        if shown {
            return;
        }
        self.left_out = true;
        if self.menu {
            ui.horizontal(add);
        }
    }

    fn visit(&mut self, ui: &mut Ui, id: Id, between: bool, add: &mut dyn FnMut(&mut Ui)) {
        let n = self.next;
        self.next += 1;
        if self.menu {
            if n >= self.cut && !between {
                match self.side_by_side {
                    true => add(ui),
                    false => {
                        ui.horizontal(|ui| add(ui));
                    }
                }
            }
            return;
        }
        let known: Option<f32> = ui.data(|d| d.get_temp(id));
        let width = match known {
            Some(width) if n >= self.cut => width,
            _ => {
                let from = ui.cursor().left();
                add(ui);
                let width = ui.cursor().left() - from;
                if known != Some(width) {
                    ui.data_mut(|d| d.insert_temp(id, width));
                }
                width
            }
        };
        self.found.push(Found { width, between });
    }
}

/// How many of the groups `found` fit in `room` (`usize::MAX`: all), the
/// spacing after the last one, `gap`, not counted.
fn cut(found: &[Found], room: f32, gap: f32) -> usize {
    let total: f32 = found.iter().map(|f| f.width).sum();
    if total - gap <= room + 0.5 {
        return usize::MAX;
    }
    let mut used = 0.0;
    let mut cut = found
        .iter()
        .take_while(|f| {
            used += f.width;
            used + MORE <= room
        })
        .count();
    while cut > 0 && found[cut - 1].between {
        cut -= 1;
    }
    cut
}

/// Draws `contents` as a row from `ui`'s cursor to `right`, `ui` laid out left
/// to right; what does not fit is in the » menu. A `ui` that wraps has lines
/// for all of them. Returns how wide everything in one row is.
pub fn show(
    ui: &mut Ui,
    id: impl Hash + Debug,
    right: f32,
    contents: &mut dyn FnMut(&mut Ui, &mut Strip),
) -> f32 {
    let id = ui.id().with(id);
    let right = match ui.layout().main_wrap {
        true => f32::INFINITY,
        false => right,
    };
    let shown: usize = ui.data(|d| d.get_temp(id)).unwrap_or(usize::MAX);
    let from = ui.cursor().left();
    let mut strip = Strip {
        id,
        cut: shown,
        menu: false,
        side_by_side: false,
        next: 0,
        found: Vec::new(),
        rows: Vec::new(),
        left_out: false,
    };
    contents(ui, &mut strip);
    let gap = ui.spacing().item_spacing.x;
    let fits = cut(&strip.found, right - from, gap);
    let whole = strip.found.iter().map(|f| f.width).sum::<f32>() - gap;
    if fits != shown {
        ui.data_mut(|d| d.insert_temp(id, fits));
        ui.ctx()
            .request_discard("a row of controls is cut elsewhere");
        ui.ctx().request_repaint();
    }
    if shown < strip.found.len() || strip.left_out {
        strip.menu = true;
        strip.next = 0;
        more(ui, id, &mut |ui| contents(ui, &mut strip));
    }
    whole
}

/// The » button and its menu. The menu is no popup of egui's: only one of
/// those is open at a time, and the controls in it open their own (a list, a
/// color picker). It closes on Esc, on a press outside it and on the button.
fn more(ui: &mut Ui, id: Id, contents: &mut dyn FnMut(&mut Ui)) {
    let ctx = ui.ctx().clone();
    let pass = ctx.cumulative_pass_nr();
    let open_id = id.with("open");
    // Not drawn meanwhile (another tab was in front): closed.
    let mut open = ui
        .data(|d| d.get_temp::<u64>(open_id))
        .is_some_and(|last| pass <= last + 3);
    let resp = icons::button(ui, Icon::ChevronDoubleRight, MORE, open)
        .labeled(egui::WidgetType::Button, tr("More Controls"))
        .on_hover_text(tr("More Controls"));
    if resp.clicked() {
        open = !open;
    }
    if open {
        // A list or a dialog of a control in the menu is open: Esc and presses
        // are its.
        let busy = egui::Popup::is_any_open(&ctx) || crate::panel::modal_open(&ctx);
        let menu = egui::Popup::from_response(&resp)
            .id(id.with("more"))
            .kind(PopupKind::Popup)
            .gap(4.0)
            .show(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
                contents(ui);
            });
        let (pressed, escape) = ctx.input(|i| {
            let at = i.pointer.any_pressed().then(|| i.pointer.interact_pos());
            (at.flatten(), i.key_pressed(Key::Escape))
        });
        let outside = pressed.is_some_and(|at| {
            let menu = menu.as_ref().map(|m| m.response.rect);
            !resp.rect.contains(at) && !menu.is_some_and(|r| r.contains(at))
        });
        if !busy && (escape || outside) {
            open = false;
        }
    }
    if open {
        ui.data_mut(|d| d.insert_temp(open_id, pass));
    } else {
        ui.data_mut(|d| d.remove::<u64>(open_id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Pos2, vec2};
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable as _;

    #[derive(Default)]
    struct State {
        width: f32,
        flags: [bool; 4],
        picked: usize,
        /// The cursor after the row, to compare with one without a strip.
        end: f32,
    }

    const NAMES: [&str; 4] = ["Alpha", "Beta", "Gamma", "Delta"];

    fn contents(ui: &mut Ui, strip: &mut Strip, s: &mut State) {
        for (i, name) in NAMES.iter().enumerate() {
            if i > 0 {
                strip.between(ui, |ui| ui.add_space(20.0));
            }
            strip.group(ui, name, |ui| {
                ui.checkbox(&mut s.flags[i], *name);
                if i == 3 {
                    let resp = ui.button("List");
                    egui::Popup::menu(&resp).show(|ui| {
                        for (n, line) in ["One", "Two"].iter().enumerate() {
                            if ui.button(*line).clicked() {
                                s.picked = n + 1;
                            }
                        }
                    });
                }
            });
        }
    }

    fn harness(width: f32) -> Harness<'static, State> {
        let state = State {
            width,
            ..State::default()
        };
        let mut h = Harness::builder()
            .with_size(vec2(900.0, 300.0))
            .build_ui_state(
                |ui, s: &mut State| {
                    if crate::testing::first_pass_installs_fonts(ui.ctx()) {
                        return;
                    }
                    ui.horizontal(|ui| {
                        let right = ui.cursor().left() + s.width;
                        show(ui, "row", right, &mut |ui, strip| contents(ui, strip, s));
                        s.end = ui.cursor().left();
                    });
                },
                state,
            );
        h.run();
        h
    }

    fn shown(h: &Harness<'_, State>) -> Vec<&'static str> {
        let on_screen = |n: &&str| h.query_by_label(n).is_some();
        NAMES.into_iter().filter(on_screen).collect()
    }

    #[test]
    fn a_row_with_room_is_as_without_a_strip() {
        let mut h = harness(800.0);
        assert_eq!(shown(&h), NAMES);
        assert!(h.query_by_label(tr("More Controls")).is_none());
        let end = h.state().end;
        let mut bare = Harness::builder()
            .with_size(vec2(900.0, 300.0))
            .build_ui_state(
                |ui, end: &mut f32| {
                    if crate::testing::first_pass_installs_fonts(ui.ctx()) {
                        return;
                    }
                    ui.horizontal(|ui| {
                        for (i, name) in NAMES.iter().enumerate() {
                            if i > 0 {
                                ui.add_space(20.0);
                            }
                            ui.checkbox(&mut false, *name);
                        }
                        let _ = ui.button("List");
                        *end = ui.cursor().left();
                    });
                },
                0.0,
            );
        bare.run();
        assert_eq!(end, *bare.state());
        // Exactly as much room as it takes is enough.
        h.state_mut().width = end - 8.0;
        h.run();
        assert_eq!(shown(&h), NAMES);
    }

    #[test]
    fn what_does_not_fit_is_in_the_menu_and_works_there() {
        let mut h = harness(200.0);
        let row = shown(&h);
        assert!(!row.is_empty() && row.len() < 4, "{row:?}");
        assert!(!row.contains(&"Delta"));
        h.get_by_label(tr("More Controls")).click();
        h.run();
        assert_eq!(shown(&h), NAMES);
        h.get_by_label("Delta").click();
        h.run();
        assert!(h.state().flags[3]);
        // A list opens from the menu, which stays, and a line can be chosen.
        h.get_by_label("List").click();
        h.run();
        h.get_by_label("Two").click();
        h.run();
        assert_eq!(h.state().picked, 2);
        assert_eq!(shown(&h), NAMES);
        // A press elsewhere closes it.
        let at = Pos2::new(880.0, 280.0);
        h.event(egui::Event::PointerMoved(at));
        for pressed in [true, false] {
            h.event(egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
        }
        h.run();
        assert_eq!(shown(&h), row);
        // With room again it is all in the row, and the button is gone.
        h.state_mut().width = 800.0;
        h.run();
        assert_eq!(shown(&h), NAMES);
        assert!(h.query_by_label(tr("More Controls")).is_none());
    }

    #[test]
    fn a_row_is_not_cut_after_a_gap() {
        let f = |width, between| Found { width, between };
        let row = [f(50.0, false), f(20.0, true), f(50.0, false)];
        assert_eq!(cut(&row, 120.0, 0.0), usize::MAX);
        assert_eq!(cut(&row, 119.0, 0.0), 1);
        assert_eq!(cut(&row, 69.0, 0.0), 0);
        // The spacing after the last group needs no room.
        assert_eq!(cut(&row, 114.0, 6.0), usize::MAX);
    }
}
