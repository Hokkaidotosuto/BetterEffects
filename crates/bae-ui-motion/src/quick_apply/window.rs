//! The window of Quick Apply, laid out as AE 26.2's: the search field, the list with what Enter
//! does on the chosen row, and the keys below.

use bae_ui::theme::{self, color};
use bae_ui::{Accessible as _, Icon, PanelContext, dialog, icons, tr, widgets};
use egui::{
    Align2, Color32, Event, FontId, Id, Key, Modifiers, Painter, Rect, Sense, Stroke, StrokeKind,
    Ui, Vec2, pos2, vec2,
};

use super::{Entry, Kept, Kind, Open, To, What};
use crate::why;

const WIDTH: f32 = 520.0;
const MARGIN: f32 = 10.0;
const FIELD_H: f32 = 26.0;
const ROW_H: f32 = 26.0;
/// Rows in sight.
const ROWS: usize = 10;
const LIST_H: f32 = ROW_H * ROWS as f32;
const HINT_H: f32 = 20.0;
const HINTS: usize = 3;
const FONT: f32 = 12.5;

pub(super) enum Done {
    Closed,
    /// The chosen entry is used.
    Run(To),
}

fn id() -> Id {
    Id::new("bae-ui-motion.quick-apply")
}

/// What the keys of this pass ask for. They are taken before the search field sees them, and done
/// after it has taken the letters typed before them.
#[derive(Default)]
struct Keys {
    steps: i32,
    run: Option<To>,
    close: bool,
}

/// `held`: the Enter that opened the window is still down.
fn keys(ui: &Ui, held: &mut bool) -> Keys {
    let mut keys = Keys::default();
    ui.input_mut(|i| {
        *held &= i.key_down(Key::Enter);
        i.events.retain(|event| {
            let Event::Key {
                key,
                pressed: true,
                repeat,
                modifiers,
                ..
            } = event
            else {
                return true;
            };
            let page = ROWS as i32 - 1;
            match key {
                Key::ArrowDown => keys.steps += 1,
                Key::ArrowUp => keys.steps -= 1,
                Key::Tab if modifiers.shift => keys.steps -= 1,
                Key::Tab => keys.steps += 1,
                Key::PageDown => keys.steps += page,
                Key::PageUp => keys.steps -= page,
                Key::Escape => keys.close = true,
                Key::Enter if *repeat || *held => {}
                Key::Enter => keys.run = Some(target(*modifiers)),
                _ => return true,
            }
            false
        });
    });
    keys
}

/// Where what is applied goes with `modifiers` held (AE).
fn target(modifiers: Modifiers) -> To {
    match (modifiers.command, modifiers.alt) {
        (true, true) => To::Adjustment,
        (true, false) => To::NewLayer,
        _ => To::Selected,
    }
}

/// Draws the window; `Some` when it is done.
pub(super) fn show(
    ctx: &egui::Context,
    cx: &PanelContext<'_>,
    open: &mut Open,
    kept: &mut Kept,
) -> Option<Done> {
    let window = id();
    if !std::mem::replace(&mut open.drawn, true) {
        let at = match ctx.input(|i| i.pointer.latest_pos()) {
            // The search field comes under the pointer.
            Some(at) if kept.at_pointer => Some(at + vec2(WIDTH * 0.3, LIST_H * 0.5)),
            _ => kept.center.map(egui::Pos2::from),
        };
        if let Some(at) = at {
            dialog::place(ctx, window, at);
        }
    }
    let mut done = None;
    let mut area = Rect::NOTHING;
    let inset = egui::Margin::same(MARGIN as i8);
    let shown = dialog::window_inset(ctx, window, tr("Quick Apply"), inset, |ui| {
        ui.set_width(WIDTH);
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        done = contents(ui, cx, open, kept);
        area = ui.min_rect().expand(MARGIN);
        area.min.y -= dialog::TITLE_BAR_H;
    });
    if !kept.at_pointer {
        kept.center = dialog::center(ctx, window).map(Into::into);
    }
    // A click beside it closes it.
    let beside = ctx.input(|i| {
        i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !area.contains(p))
    });
    if shown.is_none() || (beside && !egui::Popup::is_any_open(ctx)) {
        return Some(Done::Closed);
    }
    done
}

fn contents(ui: &mut Ui, cx: &PanelContext<'_>, open: &mut Open, kept: &mut Kept) -> Option<Done> {
    let mut keys = match egui::Popup::is_any_open(ui.ctx()) {
        true => Keys::default(),
        false => keys(ui, &mut open.held),
    };
    let (line, _) = ui.allocate_exact_size(vec2(WIDTH, FIELD_H), Sense::hover());
    let settings = Rect::from_min_size(line.min, Vec2::splat(FIELD_H));
    let before = [kept.effects, kept.presets, kept.commands];
    settings_menu(ui, settings, kept);
    let field = Rect::from_min_max(pos2(settings.right() + 6.0, line.top()), line.max);
    let typed = search_field(ui, field, &mut open.text);
    if typed || before != [kept.effects, kept.presets, kept.commands] {
        open.find(kept);
    }
    if keys.steps != 0 {
        open.step(keys.steps);
    }
    ui.add_space(8.0);
    let (list, _) = ui.allocate_exact_size(vec2(WIDTH, LIST_H + 2.0), Sense::hover());
    if let Some(to) = rows(ui, list, open) {
        keys.run = Some(to);
    }
    ui.add_space(8.0);
    let hints = vec2(WIDTH, HINT_H * HINTS as f32);
    let (hints, _) = ui.allocate_exact_size(hints, Sense::hover());
    hint_rows(ui, cx, hints, open);

    if keys.close {
        return Some(Done::Closed);
    }
    // Without a composition an effect has nowhere to go: the window says so and stays.
    let entry = open.chosen()?;
    let can = open.comp || entry.kind() == Kind::Command;
    keys.run.filter(|_| can).map(Done::Run)
}

/// The field that has the keyboard all the time; whether its text changed.
fn search_field(ui: &mut Ui, rect: Rect, text: &mut String) -> bool {
    let p = ui.painter();
    p.rect_filled(rect, 4.0, Color32::BLACK);
    let border = Stroke::new(1.5, color::FOCUS);
    p.rect_stroke(rect, 4.0, border, StrokeKind::Inside);
    let glass = Rect::from_center_size(pos2(rect.left() + 15.0, rect.center().y), vec2(14.0, 14.0));
    icons::paint(p, glass, Icon::Search, color::ICON);

    let field = id().with("search");
    let menu = egui::Popup::is_any_open(ui.ctx());
    if !menu {
        ui.memory_mut(|m| m.request_focus(field));
    }
    let clear =
        Rect::from_center_size(pos2(rect.right() - 13.0, rect.center().y), vec2(16.0, 16.0));
    let inner = Rect::from_min_max(
        pos2(rect.left() + 28.0, rect.top()),
        pos2(clear.left() - 4.0, rect.bottom()),
    );
    let hint = tr("Names, English or pinyin (e: effects, p: presets, m: menus)");
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner));
    // (Compared: what an input method shows while it composes is looked for as well.)
    let before = text.clone();
    let edit = egui::TextEdit::singleline(text)
        .id(field)
        .font(theme::font(FONT + 0.5))
        .hint_text(egui::RichText::new(hint).color(color::TEXT_DISABLED))
        .frame(egui::Frame::NONE)
        .desired_width(inner.width())
        .vertical_align(egui::Align::Center)
        .min_size(vec2(0.0, rect.height()))
        .text_color(color::TEXT_STRONG);
    let response = child.add(edit);
    let mut changed = *text != before;
    let _ = response.labeled_value(egui::WidgetType::TextEdit, tr("Quick Apply"), text);
    // The arrows, Tab and Esc are this window's, not egui's way from widget to widget.
    let filter = egui::EventFilter {
        tab: true,
        horizontal_arrows: true,
        vertical_arrows: true,
        escape: true,
    };
    ui.memory_mut(|m| m.set_focus_lock_filter(field, filter));
    if !text.is_empty() {
        let cross = ui
            .interact(clear, field.with("clear"), Sense::click())
            .labeled(egui::WidgetType::Button, tr("Clear"));
        let ink = match cross.hovered() {
            true => color::TEXT_STRONG,
            false => color::ICON,
        };
        widgets::paint_cross(ui.painter(), clear.shrink(3.0), ink);
        if cross.clicked() {
            text.clear();
            changed = true;
        }
    }
    changed
}

/// AE's wrench: what is looked for, and where the window opens.
fn settings_menu(ui: &Ui, rect: Rect, kept: &mut Kept) {
    let button = ui
        .interact(rect, id().with("settings"), Sense::click())
        .labeled(egui::WidgetType::Button, tr("Settings"));
    let p = ui.painter();
    let fill = match button.hovered() {
        true => color::FIELD_HOVER,
        false => color::FIELD,
    };
    p.rect_filled(rect, 4.0, fill);
    p.rect_stroke(
        rect,
        4.0,
        Stroke::new(1.0, color::FIELD_BORDER),
        StrokeKind::Inside,
    );
    icons::paint(p, rect.shrink(6.0), Icon::Settings, color::ICON);
    egui::Popup::menu(&button)
        .id(id().with("settings menu"))
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            for (on, label) in [
                (&mut kept.effects, "Effects"),
                (&mut kept.presets, "Animation Presets"),
                (&mut kept.commands, "Menu Commands"),
            ] {
                ui.checkbox(on, tr(label));
            }
            ui.separator();
            ui.checkbox(&mut kept.at_pointer, tr("Show Dialog at Pointer Location"));
        });
}

/// The list; `Some` when a row is used with the mouse.
fn rows(ui: &mut Ui, list: Rect, open: &mut Open) -> Option<To> {
    let p = ui.painter().clone();
    p.rect_filled(list, 4.0, color::FIELD);
    p.rect_stroke(
        list,
        4.0,
        Stroke::new(1.0, color::FIELD_BORDER),
        StrokeKind::Inside,
    );
    if open.hits.is_empty() {
        let text = tr("No results found");
        let font = theme::font(FONT);
        p.text(
            list.center(),
            Align2::CENTER_CENTER,
            text,
            font,
            color::TEXT_DIM,
        );
        return None;
    }
    let inner = list.shrink(1.0);
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner));
    child.set_clip_rect(inner.intersect(ui.clip_rect()));
    child.spacing_mut().item_spacing = Vec2::ZERO;
    let mut scroll = egui::ScrollArea::vertical()
        .id_salt("quick apply")
        .auto_shrink([false, false]);
    let top = open.chosen as f32 * ROW_H;
    if std::mem::take(&mut open.reveal) {
        let least = top + ROW_H - inner.height();
        open.offset = open.offset.clamp(least.min(top), top);
        scroll = scroll.vertical_scroll_offset(open.offset);
    } else if open.offset == 0.0 && open.chosen == 0 {
        // Another list than the last one: from its beginning.
        scroll = scroll.vertical_scroll_offset(0.0);
    }
    let mut run = None;
    let mut chosen = open.chosen;
    let english = open.text.is_ascii() && !open.text.trim().is_empty();
    let out = scroll.show_rows(&mut child, ROW_H, open.hits.len(), |ui, range| {
        for i in range {
            let entry = &open.entries[open.hits[i]];
            let (rect, _) =
                ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::hover());
            let on = i == open.chosen;
            let row = ui
                .interact(rect, id().with(("row", i)), Sense::click())
                .labeled_toggle(egui::WidgetType::SelectableLabel, &entry.title, on);
            let pill = on.then(|| action(entry, open.layers, open.comp)).flatten();
            let label = match pill {
                None if i < open.recent && !on => Some(tr("Recently Used")),
                _ => None,
            };
            let pill = paint_row(
                ui.painter(),
                rect,
                entry,
                on,
                row.hovered(),
                english,
                pill,
                label,
            );
            if row.clicked() {
                chosen = i;
                let on_pill = pill.is_some_and(|pill| {
                    row.interact_pointer_pos()
                        .is_some_and(|at| pill.contains(at))
                });
                if on_pill || bae_ui::clicks::double_clicked(&row) {
                    run = Some(target(ui.input(|i| i.modifiers)));
                }
            }
        }
    });
    open.offset = out.state.offset.y;
    open.chosen = chosen;
    run
}

/// What Enter does with `entry`, in the words of the chosen row.
fn action(entry: &Entry, layers: bool, comp: bool) -> Option<&'static str> {
    Some(match &entry.what {
        What::Command(_) => tr("Run"),
        _ if !comp => return None,
        _ if layers => tr("Apply to Selected Layer(s)"),
        What::Effect(_) => tr("Apply to New Solid Layer"),
        What::Preset(_) => tr("Apply to New Layer"),
    })
}

/// Paints a row; where its button is.
#[allow(clippy::too_many_arguments)]
fn paint_row(
    p: &Painter,
    rect: Rect,
    entry: &Entry,
    on: bool,
    hovered: bool,
    english: bool,
    button: Option<&str>,
    note: Option<&str>,
) -> Option<Rect> {
    let (ink, dim) = match on {
        true => (color::ON_ACCENT, color::ON_ACCENT.gamma_multiply(0.75)),
        false => (color::TEXT_STRONG, color::TEXT_DIM),
    };
    if on || hovered {
        let fill = if on {
            color::TOOL_SELECTED
        } else {
            color::HOVER
        };
        p.rect_filled(rect, 0.0, fill);
    }
    let icon = match entry.kind() {
        Kind::Effect => Icon::Fx,
        Kind::Preset => Icon::Star,
        Kind::Command => Icon::Menu,
    };
    let y = rect.center().y;
    let glyph = Rect::from_center_size(pos2(rect.left() + 16.0, y), Vec2::splat(14.0));
    icons::paint(p, glyph, icon, if on { ink } else { color::ICON });

    let mut right = rect.right() - 10.0;
    let mut place = None;
    if let Some(text) = button {
        let font = theme::font(theme::metrics::FONT_SIZE);
        let galley = p.layout_no_wrap(text.to_owned(), font, ink);
        let size = vec2(galley.size().x + 20.0, 18.0);
        let at = Rect::from_center_size(pos2(right + 4.0 - size.x / 2.0, y), size);
        p.rect_filled(at, 9.0, Color32::from_black_alpha(0x50));
        p.galley(at.center() - galley.size() / 2.0, galley, ink);
        right = at.left() - 10.0;
        place = Some(at);
    } else if let Some(text) = note {
        let font = theme::font(theme::metrics::SMALL_FONT_SIZE);
        let at = p.text(pos2(right, y), Align2::RIGHT_CENTER, text, font, dim);
        right = at.left() - 10.0;
    }
    let font = theme::font(FONT);
    let mut x = rect.left() + 32.0;
    let mut write = |text: &str, font: FontId, ink: Color32| {
        if right - x > 12.0 && !text.is_empty() {
            let at = widgets::clipped_name(p, pos2(x, y), text, font, ink, right - x);
            x = at.right() + 12.0;
        }
    };
    write(&entry.title, font, ink);
    let small = theme::font(FONT - 1.0);
    if let Some(other) = entry.other.as_deref().filter(|_| english) {
        write(other, small.clone(), dim);
    }
    write(&entry.group, small, dim);
    place
}

/// The keys and what they do with the chosen entry, as AE has them below the list.
fn hint_rows(ui: &Ui, cx: &PanelContext<'_>, rect: Rect, open: &Open) {
    let Some(entry) = open.chosen() else {
        return;
    };
    let p = ui.painter();
    if !open.comp && entry.kind() != Kind::Command {
        let at = rect.center_top() + vec2(0.0, HINT_H / 2.0);
        let font = theme::body();
        p.text(
            at,
            Align2::CENTER_CENTER,
            tr(why::NO_COMP),
            font,
            color::TEXT,
        );
        return;
    }
    let mac = cfg!(target_os = "macos");
    let enter = if mac { tr("Return") } else { "Enter" };
    let command = if mac { "⌘ Cmd" } else { "Ctrl" };
    let alt = if mac { "⌥ Opt" } else { "Alt" };
    let on_new = match entry.kind() {
        Kind::Effect => "Apply to New Solid Layer",
        _ => "Apply to New Layer",
    };
    let chord;
    let mut lines: Vec<(&str, Vec<&str>)> = Vec::new();
    match &entry.what {
        What::Command(inv) => {
            lines.push((tr("Run Command"), vec![enter]));
            let bound = cx.keymap.and_then(|k| k.chord_for_invocation(inv));
            chord = bound.map(bae_ui::Chord::display);
            let shown = chord.as_deref().unwrap_or(tr("Unassigned"));
            lines.push((tr("Keyboard Shortcut"), vec![shown]));
        }
        _ => {
            if open.layers {
                lines.push((tr("Apply to Selected Layer(s)"), vec![enter]));
                lines.push((tr(on_new), vec![command, enter]));
            } else {
                lines.push((tr(on_new), vec![enter]));
            }
            let adjustment = tr("Apply to New Adjustment Layer");
            lines.push((adjustment, vec![command, alt, enter]));
        }
    }
    let middle = rect.center().x - 20.0;
    for (i, (label, caps)) in lines.into_iter().enumerate() {
        let y = rect.top() + (i as f32 + 0.5) * HINT_H;
        let font = theme::body();
        p.text(
            pos2(middle - 6.0, y),
            Align2::RIGHT_CENTER,
            label,
            font,
            color::TEXT,
        );
        let mut x = middle + 6.0;
        for (n, cap) in caps.into_iter().enumerate() {
            if n > 0 {
                let plus = p.text(
                    pos2(x, y),
                    Align2::LEFT_CENTER,
                    "+",
                    theme::body(),
                    color::TEXT_DIM,
                );
                x = plus.right() + 4.0;
            }
            x = key_cap(p, x, y, cap) + 4.0;
        }
    }
}

/// Paints a key from `x` on; where it ends.
fn key_cap(p: &Painter, x: f32, y: f32, text: &str) -> f32 {
    let font = theme::font(theme::metrics::SMALL_FONT_SIZE);
    let galley = p.layout_no_wrap(text.to_owned(), font, color::TEXT_STRONG);
    let size = vec2(galley.size().x + 12.0, 16.0);
    let rect = Rect::from_min_size(pos2(x, y - size.y / 2.0), size);
    p.rect_filled(rect, 3.0, color::BUTTON_ON);
    p.galley(
        rect.center() - galley.size() / 2.0,
        galley,
        color::TEXT_STRONG,
    );
    rect.right()
}
