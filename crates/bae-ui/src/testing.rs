//! Helpers for tests that run the UI headless, in this crate and in the crates built
//! on it.
//!
//! egui's bundled fonts are off (see [`theme::system_ui_fonts`]), so an
//! `egui::Context::default()` has no fonts: text lays out empty, and a text edit's
//! selection collapses to nothing. Tests take their context from [`ctx_with_fonts`]
//! instead, which gets the fonts the app's window gets.

use crate::theme;

/// An egui context with the UI's system fonts installed, as the app installs them
/// before its first frame ([`theme::install_fonts`]).
///
/// The fonts load on the calling thread (once per process, cached), not on the
/// background thread the app starts with [`theme::prefetch_system_ui_fonts`], so
/// the first pass run on the returned context already has them.
pub fn ctx_with_fonts() -> egui::Context {
    let ctx = egui::Context::default();
    theme::install_fonts(&ctx);
    ctx
}

/// For a harness that creates its own context and runs the first pass at once
/// (egui_kittest's `Harness::builder().build_ui_state(..)`), where
/// [`ctx_with_fonts`] cannot be used. Call it first in the harness's UI closure:
/// on the context's first pass it installs the UI fonts, which take effect from the
/// next pass, and discards this pass, so egui runs it again with the fonts; the
/// caller draws nothing and returns when it gets `true`. kittest's first pass has
/// no input, so the discarded pass loses no events.
pub fn first_pass_installs_fonts(ctx: &egui::Context) -> bool {
    let installed = egui::Id::new("bae_ui::testing::fonts_installed");
    if ctx.data(|d| d.get_temp::<bool>(installed)).is_some() {
        return false;
    }
    ctx.data_mut(|d| d.insert_temp(installed, true));
    theme::install_fonts(ctx);
    ctx.request_discard("bae_ui::testing: UI fonts installed");
    true
}

/// The lines `draw` puts in a menu, as screen readers get them: each
/// button, checkbox or radio line's title (a submenu's arrow left out),
/// whether it can be chosen and its check mark, top to bottom. Separators
/// are not lines. For checking a menu's system-menu lines
/// ([`crate::native_menu::top_lines`]) against the drawn ones.
pub fn drawn_menu_lines(
    ctx: &egui::Context,
    mut draw: impl FnMut(&mut egui::Ui),
) -> Vec<crate::native_menu::MenuLine> {
    use egui::accesskit::{Role, Toggled};
    ctx.enable_accesskit();
    let input = || egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1600.0, 2000.0),
        )),
        ..Default::default()
    };
    // The second pass: a first one may be a sizing pass, where nothing can
    // be clicked (all lines would read greyed).
    let mut update = None;
    for _ in 0..2 {
        let mut output = ctx.run_ui(input(), |ui| draw(ui));
        output.textures_delta.clear();
        update = output.platform_output.accesskit_update;
    }
    let Some(update) = update else {
        return Vec::new();
    };
    let mut lines: Vec<(f64, f64, crate::native_menu::MenuLine)> = update
        .nodes
        .iter()
        .filter(|(_, n)| {
            matches!(
                n.role(),
                Role::Button | Role::CheckBox | Role::RadioButton | Role::MenuItem
            )
        })
        .map(|(_, n)| {
            let (y, x) = n.bounds().map_or((0.0, 0.0), |b| (b.y0, b.x0));
            let label = n.label().unwrap_or_default();
            let label = label.trim_end_matches(crate::widgets::SUBMENU_ARROW).trim();
            let line = crate::native_menu::MenuLine {
                label: label.to_owned(),
                enabled: !n.is_disabled(),
                checked: n.toggled().map(|t| t == Toggled::True),
            };
            (y, x, line)
        })
        .collect();
    lines.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    lines.into_iter().map(|(_, _, l)| l).collect()
}

#[cfg(test)]
mod tests {
    fn first_pass_text_width(ctx: &egui::Context) -> f32 {
        let mut width = 0.0;
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            width = ui.label("Ag 中").rect.width();
        });
        out.textures_delta.clear();
        width
    }

    #[test]
    fn the_first_pass_lays_text_out_with_the_ui_fonts() {
        let width = first_pass_text_width(&super::ctx_with_fonts());
        assert!(width > 10.0, "text laid out {width} wide");
    }

    /// What the helper is for: without it a test's text has no width.
    #[test]
    fn a_default_context_lays_text_out_empty() {
        let width = first_pass_text_width(&egui::Context::default());
        assert_eq!(width, 0.0);
    }

    /// The first pass that draws, in the run that installed the fonts, has them;
    /// later runs draw at once.
    #[test]
    fn the_first_drawn_pass_has_fonts_when_installed_on_the_first_pass() {
        let ctx = egui::Context::default();
        let mut widths = Vec::new();
        for _ in 0..2 {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                if super::first_pass_installs_fonts(ui.ctx()) {
                    return;
                }
                widths.push(ui.label("Ag 中").rect.width());
            });
            out.textures_delta.clear();
        }
        assert_eq!(widths.len(), 2, "one drawn pass per run: {widths:?}");
        assert!(widths.iter().all(|w| *w > 10.0), "{widths:?}");
    }
}

/// A text of a frame that cannot be read whole ([`text_problems`]).
#[derive(Clone, Debug, PartialEq)]
pub struct TextProblem {
    pub text: String,
    /// Where it is, in points.
    pub rect: egui::Rect,
    pub what: TextTrouble,
}

/// What is wrong with a text.
#[derive(Clone, Debug, PartialEq)]
pub enum TextTrouble {
    /// It is cut off at its left or right, in the middle of a letter: this
    /// much is seen of it. (Text without room ends in "…", or its place
    /// scrolls.)
    Cut { seen: f32, of: f32 },
    /// Something opaque painted later covers its left or right: in one panel
    /// a mistake, under a dialog or a floating window not.
    Covered { seen: f32, of: f32 },
    /// Another text is painted over it, or it over that one.
    Over { other: String, by: egui::Vec2 },
}

impl std::fmt::Display for TextProblem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let at = self.rect.min;
        write!(f, "{:?} at {:.0},{:.0} ", self.text, at.x, at.y)?;
        match &self.what {
            TextTrouble::Cut { seen, of } => write!(f, "is cut: {seen:.0} of {of:.0} pt seen"),
            TextTrouble::Covered { seen, of } => {
                write!(f, "is half covered: {seen:.0} of {of:.0} pt seen")
            }
            TextTrouble::Over { other, by } => {
                write!(f, "and {other:?} overlap by {:.0}×{:.0} pt", by.x, by.y)
            }
        }
    }
}

/// Edges are antialiased, letters may touch.
const TOUCH: f32 = 1.0;

/// A line of text as painted, and what is still seen of it.
struct Line {
    text: String,
    ink: egui::Rect,
    /// What its own place let through, and what later paint left of that.
    painted: egui::Rect,
    seen: egui::Rect,
}

/// The texts of a frame (`FullOutput::shapes`) that overlap or are cut off,
/// line by line. What something opaque was painted over later (a menu over a
/// panel) does not count, nor what is scrolled out of sight.
pub fn text_problems(shapes: &[egui::epaint::ClippedShape]) -> Vec<TextProblem> {
    let mut lines: Vec<Line> = Vec::new();
    for shape in shapes {
        paint(&shape.shape, shape.clip_rect, &mut lines);
    }
    lines.retain(|l| l.seen.width() > TOUCH && l.seen.height() > TOUCH);
    let mut out = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let (seen, of) = (line.seen.width(), line.ink.width());
        if seen < of - TOUCH {
            out.push(TextProblem {
                text: line.text.clone(),
                rect: line.ink,
                what: match line.painted.width() < of - TOUCH {
                    true => TextTrouble::Cut { seen, of },
                    false => TextTrouble::Covered { seen, of },
                },
            });
        }
        for other in &lines[..i] {
            let both = line.seen.intersect(other.seen);
            // The same words twice in one place are bold or have a shadow.
            let twice = line.text == other.text
                && (line.ink.min - other.ink.min).length() < 2.0 * TOUCH + 0.5;
            if both.width() > TOUCH && both.height() > TOUCH && !twice {
                out.push(TextProblem {
                    text: other.text.clone(),
                    rect: other.ink,
                    what: TextTrouble::Over {
                        other: line.text.clone(),
                        by: both.size(),
                    },
                });
            }
        }
    }
    out
}

fn paint(shape: &egui::Shape, clip: egui::Rect, lines: &mut Vec<Line>) {
    match shape {
        egui::Shape::Vec(all) => {
            for shape in all {
                paint(shape, clip, lines);
            }
        }
        egui::Shape::Rect(r) if r.fill.a() == u8::MAX && r.blur_width == 0.0 => {
            let cover = r.rect.intersect(clip);
            for line in lines {
                line.seen = uncovered(line.seen, cover);
            }
        }
        egui::Shape::Text(t) if t.angle == 0.0 && t.opacity_factor > 0.0 => {
            let color = t.override_text_color.unwrap_or(t.fallback_color);
            if color == egui::Color32::TRANSPARENT {
                return;
            }
            for placed in &t.galley.rows {
                let text = placed.row.text();
                let ink = placed.row.visuals.mesh_bounds;
                if text.trim().is_empty() || !ink.is_positive() {
                    continue;
                }
                let ink = ink.translate(t.pos.to_vec2() + placed.pos.to_vec2());
                lines.push(Line {
                    text: text.trim().to_owned(),
                    ink,
                    painted: ink.intersect(clip),
                    seen: ink.intersect(clip),
                });
            }
        }
        _ => {}
    }
}

/// What is left of `seen` under `cover`: a side of it, all or nothing. (A
/// letter's edge may stand out of the text's own rectangle by a pixel.)
fn uncovered(mut seen: egui::Rect, cover: egui::Rect) -> egui::Rect {
    if !seen.is_positive() || !seen.intersects(cover) {
        return seen;
    }
    let [left, right] = [cover.left() - TOUCH, cover.right() + TOUCH];
    let [top, bottom] = [cover.top() - TOUCH, cover.bottom() + TOUCH];
    let across = top <= seen.top() && bottom >= seen.bottom();
    let along = left <= seen.left() && right >= seen.right();
    if across && along {
        return egui::Rect::NOTHING;
    }
    if across && left <= seen.left() {
        seen.min.x = cover.right();
    } else if across && right >= seen.right() {
        seen.max.x = cover.left();
    } else if along && top <= seen.top() {
        seen.min.y = cover.bottom();
    } else if along && bottom >= seen.bottom() {
        seen.max.y = cover.top();
    }
    seen
}

#[cfg(test)]
mod text_tests {
    use super::*;
    use egui::{Align2, Color32, Rect, pos2, vec2};

    fn problems(draw: impl Fn(&egui::Painter)) -> Vec<String> {
        let ctx = ctx_with_fonts();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| draw(ui.painter()));
        out.textures_delta.clear();
        let found = text_problems(&out.shapes);
        found.iter().map(ToString::to_string).collect()
    }

    fn text(p: &egui::Painter, x: f32, y: f32, words: &str) -> Rect {
        let white = Color32::WHITE;
        p.text(pos2(x, y), Align2::LEFT_TOP, words, theme::body(), white)
    }

    #[test]
    fn texts_that_overlap_or_are_cut_off_are_found() {
        // Side by side, and one under the other: nothing.
        let fine = problems(|p| {
            let first = text(p, 10.0, 10.0, "Position");
            text(p, first.right() + 2.0, 10.0, "960.0, 540.0");
            text(p, 10.0, first.bottom() + 2.0, "Scale");
        });
        assert!(fine.is_empty(), "{fine:?}");
        let over = problems(|p| {
            let first = text(p, 10.0, 10.0, "Position of a layer");
            text(p, first.right() - 20.0, 10.0, "960.0");
        });
        assert_eq!(over.len(), 1, "{over:?}");
        assert!(over[0].contains("Position of a layer") && over[0].contains("960.0"));
        let cut = problems(|p| {
            let place = Rect::from_min_size(pos2(10.0, 10.0), vec2(30.0, 20.0));
            text(&p.with_clip_rect(place), 10.0, 10.0, "Source Name");
        });
        assert_eq!(cut.len(), 1, "{cut:?}");
        assert!(cut[0].contains("Source Name") && cut[0].contains("is cut"));
    }

    #[test]
    fn what_is_covered_or_scrolled_away_is_not_counted() {
        let fine = problems(|p| {
            // A menu over a panel's text, with a line of its own.
            let under = text(p, 10.0, 10.0, "Under the menu");
            p.rect_filled(under.expand(4.0), 2.0, Color32::BLACK);
            text(p, 12.0, 10.0, "Copy");
            // A label twice, for bold.
            text(p, 10.0, 60.0, "Bold");
            text(p, 10.5, 60.0, "Bold");
            // A row scrolled out of its list.
            let list = Rect::from_min_size(pos2(200.0, 100.0), vec2(200.0, 50.0));
            text(&p.with_clip_rect(list), 200.0, 180.0, "Row 9");
        });
        assert!(fine.is_empty(), "{fine:?}");
        // Covered in part, it is cut.
        let half = problems(|p| {
            let under = text(p, 10.0, 10.0, "Under the menu");
            let right = under.with_min_x(under.center().x);
            p.rect_filled(right.expand2(vec2(0.0, 4.0)), 0.0, Color32::BLACK);
        });
        assert_eq!(half.len(), 1, "{half:?}");
        assert!(half[0].contains("half covered"), "{half:?}");
    }
}
