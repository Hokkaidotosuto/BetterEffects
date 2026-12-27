//! What After Effects' preferences files say, as BAE's preferences ("Import from
//! After Effects"). Only reads; finding the files is `bae_host::ae_prefs`'s.
//! How AE writes each value is measured in `docs/interop/ae-settings.md`; its
//! keys are in the schema ([`Pref::ae`]).

use std::borrow::Cow;
use std::collections::HashMap;

use serde_json::Value;

use crate::{Kind, LABEL_NAMES, Pref, Preferences, format_color, i18n, keys, schema};

/// Pseudo section: the XML file AE shares with Premiere ([`Values::add_shared`]).
const SHARED: &str = "MC Prefs";
/// Pseudo section: where the media cache is, which AE keeps outside its files.
pub const MEDIA_CACHE: &str = "Media Cache";
/// The start of the sections with the colors of an expression editor theme.
const THEME: &str = "Expression Editor Theme (v9) - ";

/// The values in After Effects' preferences files, by section and key, as bytes.
/// Sections of plug-ins and scripts are not kept: licenses may be in them.
#[derive(Clone, Default)]
pub struct Values(HashMap<(String, String), Vec<u8>>);

impl Values {
    /// Adds what `file`, the contents of a preferences file, says.
    pub fn add(&mut self, file: &[u8]) {
        let lines = file.split(|b| matches!(b, b'\r' | b'\n'));
        let mut lines = lines.filter(|l| !l.is_empty());
        let mut section = None;
        while let Some(line) = lines.next() {
            // A long value goes on in the next line.
            let mut line = Cow::Borrowed(line);
            while line.last() == Some(&b'\\')
                && let Some(more) = lines.next()
            {
                let whole = line.to_mut();
                whole.pop();
                whole.extend(more.trim_ascii_start());
            }
            if let Some(name) = line.strip_prefix(b"[") {
                let name = String::from_utf8_lossy(&decode(name).0).into_owned();
                section = Some(name).filter(|n| is_ours(n));
            } else if let Some(section) = &section
                && let (key, rest) = decode(line.trim_ascii_start())
                && let Some(value) = rest.strip_prefix(b" = ")
            {
                let key = String::from_utf8_lossy(&key).into_owned();
                self.0.insert((section.clone(), key), decode(value).0);
            }
        }
    }

    /// Adds what `xml`, the contents of "Adobe After Effects … MC Prefs", says.
    pub fn add_shared(&mut self, xml: &str) {
        for pref in schema::all() {
            let Some((SHARED, name)) = pref.ae.split_once('/') else {
                continue;
            };
            let of = |text: &'static str| xml.contains(&format!("<{name}>{text}</{name}>"));
            if let Some(on) = [("true", 1), ("false", 0)].iter().find(|(t, _)| of(t)) {
                self.set(SHARED, name, vec![on.1]);
            }
        }
    }

    pub fn set(&mut self, section: &str, key: &str, value: impl Into<Vec<u8>>) {
        let at = (section.to_owned(), key.to_owned());
        self.0.insert(at, value.into());
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    fn bytes(&self, section: &str, key: &str) -> Option<&[u8]> {
        self.0
            .get(&(section.to_owned(), key.to_owned()))
            .map(Vec::as_slice)
    }

    pub fn text(&self, section: &str, key: &str) -> Option<&str> {
        std::str::from_utf8(self.bytes(section, key)?).ok()
    }

    /// A number: digits, `0x…`, or a byte (0 or 1).
    fn number(&self, section: &str, key: &str) -> Option<f64> {
        if let [byte @ 0..=1] = self.bytes(section, key)? {
            return Some(f64::from(*byte));
        }
        let text = self.text(section, key)?;
        match text.strip_prefix("0x") {
            Some(hex) => u32::from_str_radix(hex, 16).ok().map(f64::from),
            None => text.parse().ok().filter(|n: &f64| n.is_finite()),
        }
    }

    fn on(&self, section: &str, key: &str) -> Option<bool> {
        Some(self.number(section, key)? != 0.0)
    }

    /// A time, `150/30`: 5 seconds. Without a denominator it means something else.
    fn time(&self, section: &str, key: &str) -> Option<(i64, i64)> {
        let (n, of) = self.text(section, key)?.split_once('/')?;
        Some((n.parse().ok()?, of.parse().ok()?))
    }

    /// `#rrggbb` of `0xffrrggbb` or the four bytes of it.
    fn color(&self, section: &str, key: &str) -> Option<String> {
        let color = match self.bytes(section, key)? {
            [_, r, g, b] => [*r, *g, *b],
            _ => {
                let [_, r, g, b] = (self.number(section, key)? as u32).to_be_bytes();
                [r, g, b]
            }
        };
        Some(format_color(color))
    }
}

/// Whether a section has something for BAE.
fn is_ours(section: &str) -> bool {
    let more = [
        "Workspace Preference Section 4",
        "Most Recently Used (MRU) Search v2",
    ];
    let of = |p: &&Pref| p.ae.split_once('/').is_some_and(|(s, _)| s == section);
    more.contains(&section) || section.starts_with(THEME) || schema::all().iter().any(of)
}

/// Reads a name or value as AE writes it, text in quotes and other bytes in
/// hexadecimal, one after the other: `"After Effects "E7BB8F`. Also what follows it.
fn decode(mut text: &[u8]) -> (Vec<u8>, &[u8]) {
    let mut out = Vec::new();
    loop {
        match text {
            [b'"', rest @ ..] => {
                let end = rest.iter().position(|b| *b == b'"');
                out.extend(&rest[..end.unwrap_or(rest.len())]);
                text = end.map_or(&[], |end| &rest[end + 1..]);
            }
            [a, b, rest @ ..] if a.is_ascii_hexdigit() && b.is_ascii_hexdigit() => {
                let digit = |d: &u8| (*d as char).to_digit(16).unwrap_or(0) as u8;
                out.push(digit(a) << 4 | digit(b));
                text = rest;
            }
            _ => return (out, text),
        }
    }
}

/// `h:mm:ss:ff` at 30 frames a second, as the dialogs of both show a duration.
fn timecode(seconds: f64) -> String {
    let frames = (seconds.max(0.0) * 30.0).round() as u64;
    let (seconds, frames) = (frames / 30, frames % 30);
    let (minutes, seconds) = (seconds / 60, seconds % 60);
    let (hours, minutes) = (minutes / 60, minutes % 60);
    format!("{hours}:{minutes:02}:{seconds:02}:{frames:02}")
}

/// What AE has for BAE's preference `p`; `None`: nothing, or nothing to take over
/// (a name AE gave in its own language, a duration that is not used).
fn value_of(p: &Pref, v: &Values) -> Option<Value> {
    if let Some(color) = theme_color(p.key) {
        return own_theme(v).and_then(|theme| color.of(v, theme));
    }
    let (section, key) = p.ae.split_once('/')?;
    let number = || v.number(section, key);
    let text = || v.text(section, key).filter(|t| !t.is_empty());
    Some(match p.key {
        // AE has the opposite.
        "composition.pen_shortcut_toggles_mask_feather"
        | "appearance.use_system_color_picker"
        | "appearance.disable_thumbnails_in_project_panel"
        | "scripting_expressions.show_scripts_progress_dialog" => (!v.on(section, key)?).into(),
        // Negative: off. A count of files, and of KB.
        "export.segment_sequences_enabled" | "export.segment_video_only_movies_enabled" => {
            (number()? > 0.0).into()
        }
        "export.segment_sequences_files" => number()?.abs().into(),
        "export.segment_video_only_movies_mb" => (number()?.abs() / 1024.0).into(),
        // Milliseconds.
        "previews.idle_delay_before_caching" => (number()? / 1000.0).into(),
        // AE: the lowest resolution's denominator; the slider goes the other way.
        "previews.adaptive_resolution_priority" => (16.0 - number()?.clamp(1.0, 16.0)).into(),
        keys::COLOR_THEME => match number()? {
            dark if dark < 0.2 => "darkest",
            dark if dark < 0.6 => "dark",
            _ => "light",
        }
        .into(),
        keys::AUTO_SAVE_LOCATION => match v.on(section, key)? {
            true => keys::CUSTOM_LOCATION,
            false => "next_to_project",
        }
        .into(),
        keys::AUTO_SAVE_FOLDER => {
            let used = v.on(section, "Save To Custom Location");
            used.filter(|on| *on).and_then(|_| text())?.into()
        }
        "project.project_template" => v
            .on(section, "Enabled")
            .filter(|on| *on)
            .and_then(|_| text())?
            .into(),
        // The layer panel is AE's 1 and BAE's first; so with the others here.
        "composition.double_click_footage_layer"
        | "composition.double_click_comp_layer"
        | "import.indeterminate_media_ntsc"
        | "previews.magnification_type" => option(p, usize::from(!v.on(section, key)?))?,
        "composition.synthetic_layers_duration_mode" | "import.still_footage_duration_mode" => {
            let (_, of) = v.time(section, key)?;
            option(p, usize::from(of != 0))?
        }
        "composition.synthetic_layers_duration_timecode"
        | "import.still_footage_duration_timecode"
        | "audio.audio_block_duration" => match v.time(section, key)? {
            (_, 0) => return None,
            (n, of) => timecode(n as f64 / of as f64).into(),
        },
        // One pair of keys for all three: `0/0` none, `-1/0` all, `2/0` two keyframes
        // before (and after) this one, `15/2` 7.5 seconds before.
        keys::MOTION_PATH_MODE => match v.time(section, key)? {
            (0, 0) => "no_motion_path",
            (n, 0) if n < 0 => "all_keyframes",
            (_, 0) => "max_keyframes",
            _ => "time_window",
        }
        .into(),
        "appearance.motion_path_max_keyframes" | "appearance.motion_path_time_window" => {
            let after = v.time(section, "Pref_COMP_PATH_DISPLAY_POST");
            let count = p.key.ends_with("keyframes");
            match (v.time(section, key)?, after?) {
                ((before, 0), (after, 0)) if count && before > 0 => (before + after + 1).into(),
                ((n, of), (m, m_of)) if !count && of != 0 && m_of != 0 => {
                    timecode(n as f64 / of as f64 + m as f64 / m_of as f64).into()
                }
                _ => return None,
            }
        }
        // AE counts the menu's lines, those between the choices too.
        keys::TRANSPARENCY_PRESET => option(p, line(&[0, 2, 3, 4, 6, 7, 8, 9, 10], number()?)?)?,
        "import.interpret_unlabeled_alpha_as" => option(p, line(&[1, 3, 5, 6, 7, 8], number()?)?)?,
        "import.drag_import_multiple_items_as" => option(p, line(&[1, 2, 3], number()?)?)?,
        // They come with the choice above unless it is Custom.
        keys::TRANSPARENCY_FIRST | keys::TRANSPARENCY_SECOND => {
            let menu = "Pref_TRANSPARENCY_GRID_COLOR_POPUP_INDEX";
            let custom = v.number(section, menu).is_none_or(|line| line == 0.0);
            v.color(section, key).filter(|_| custom)?.into()
        }
        "import.auto_reload_mode" => {
            let sequences = || v.on(section, "Image Sequence Footage");
            match v.on(section, key)? {
                false => option(p, 2)?,
                true => option(p, usize::from(sequences() != Some(true)))?,
            }
        }
        "scripting_expressions.expr_folding" => match v.on(section, "Folding - Enable") {
            Some(false) => option(p, 0)?,
            _ => option(p, number()? as usize + 1)?,
        },
        keys::EXPR_THEME => theme(p, text()?).unwrap_or("custom").into(),
        // AE's own name for it, in its language: BAE has it in the user's.
        "project.new_project_solids_folder" => named(text()?, "Solids")?.into(),
        _ if p.key.starts_with("labels.label_name_") => {
            let index: usize = p.key.rsplit('_').next()?.parse().ok()?;
            named(text()?, LABEL_NAMES[index])?.into()
        }
        // What does not go from one program to the other.
        "audio.audio_device_class" | "audio.audio_map_left" | "audio.audio_map_right" => {
            return None;
        }
        _ => match p.kind {
            Kind::Bool => v.on(section, key)?.into(),
            Kind::Choice { .. } if p.key == "type.recent_fonts_count" => {
                format!("{}", number()?).into()
            }
            Kind::Choice { .. } => option(p, number()? as usize)?,
            Kind::Color => v.color(section, key)?.into(),
            Kind::Text | Kind::Path | Kind::Timecode | Kind::AudioOutput => text()?.into(),
            Kind::Label => (number()? as i64).into(),
            Kind::Int { .. } | Kind::Float { .. } | Kind::Slider { .. } => number()?.into(),
        },
    })
}

fn option(p: &Pref, index: usize) -> Option<Value> {
    let Kind::Choice { options, .. } = p.kind else {
        return None;
    };
    Some(options.get(index)?.value.into())
}

/// Which choice is on `at`, a line of AE's menu.
fn line(lines: &[u8], at: f64) -> Option<usize> {
    lines.iter().position(|l| f64::from(*l) == at)
}

/// `name`, unless it is what AE calls it itself (`english`).
fn named<'a>(name: &'a str, english: &str) -> Option<&'a str> {
    (name != english && i18n::zh(english) != Some(name)).then_some(name)
}

/// The built-in expression editor theme with this name, which AE writes in its language.
fn theme(p: &Pref, name: &str) -> Option<&'static str> {
    let Kind::Choice { options, .. } = p.kind else {
        return None;
    };
    let mut themes = options.iter();
    let theme = themes.find(|o| o.label == name || i18n::zh(o.label) == Some(name))?;
    Some(theme.value)
}

/// The section of the expression editor theme in use, if its colors are the user's.
fn own_theme(v: &Values) -> Option<String> {
    let p = schema::find(keys::EXPR_THEME)?;
    let (section, key) = p.ae.split_once('/')?;
    let name = v.text(section, key).filter(|n| !n.is_empty())?;
    let own = theme(p, name).is_none_or(|theme| theme == "custom");
    own.then(|| format!("{THEME}{name}"))
}

/// A color of a theme: AE's name for it, or the selection's opacity.
struct ThemeColor(&'static str, bool);

fn theme_color(key: &str) -> Option<ThemeColor> {
    let highlighting = |name| ThemeColor(name, false);
    if key == "scripting_expressions.expr_selection_alpha" {
        let name = "Syntax Highlighting - Color - Selection Back";
        return Some(ThemeColor(name, true));
    }
    let color = key.strip_prefix("scripting_expressions.expr_color_")?;
    Some(highlighting(match color {
        "default" => "Theme - Color - Default",
        "background" => "Theme - Color - Background",
        "line_numbers" => "Syntax Highlighting - Color - LineNumbers",
        "keywords" => "Syntax Highlighting - Color - Keyword",
        "identifiers" => "Syntax Highlighting - Color - Identifier",
        "comments" => "Syntax Highlighting - Color - Comment",
        "numbers" => "Syntax Highlighting - Color - Number",
        "strings" => "Syntax Highlighting - Color - String",
        "operators" => "Syntax Highlighting - Color - Operator",
        "indent_guides" => "Syntax Highlighting - Color - IndentGuide",
        "correct_braces" => "Syntax Highlighting - Color - BraceLight",
        "incorrect_braces" => "Syntax Highlighting - Color - BraceBad",
        "selection" => "Syntax Highlighting - Color - Selection Back",
        _ => return None,
    }))
}

impl ThemeColor {
    fn of(&self, v: &Values, section: String) -> Option<Value> {
        let part = |which: char| v.number(&section, &format!("{} {which}", self.0));
        if self.1 {
            return Some(part('A')?.into());
        }
        let byte = |which| Some((part(which)?.clamp(0.0, 1.0) * 255.0).round() as u8);
        Some(format_color([byte('R')?, byte('G')?, byte('B')?]).into())
    }
}

/// What AE 26 has for `p` until the user changes it: BAE's default except here
/// (a run of AE without these keys in its files, 2026-12-27).
fn ae_default(p: &Pref) -> Value {
    match p.key {
        "project.preserve_current_workspace_on_open" => false.into(),
        keys::AUTO_SAVE_INTERVAL => 20.into(),
        keys::AUTO_SAVE_MAX_VERSIONS => 5.into(),
        "appearance.show_coachmarks" => true.into(),
        keys::LEVELS_OF_UNDO => 99.into(),
        _ => p.default_value(),
    }
}

/// One of BAE's preferences that is not as in After Effects.
#[derive(Clone, Debug, PartialEq)]
pub struct Offer {
    pub pref: &'static Pref,
    /// AE's value.
    pub value: Value,
    /// Why it is not taken over unless the user says so.
    pub doubt: Option<Doubt>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Doubt {
    /// The user has not changed it in AE.
    AeDefault,
    /// It goes with the computer the settings are from.
    OtherComputer,
    /// The folder is not there.
    NoFolder,
}

/// What the files do not say of the After Effects they are of.
#[derive(Clone, Copy, Debug)]
pub struct Place {
    /// It is on this computer.
    pub here: bool,
    /// The size of the disk its disk cache is on, in bytes.
    pub cache_disk: Option<u64>,
}

/// How BAE's preferences differ from After Effects'.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Offers {
    /// In the order of the pages.
    pub offers: Vec<Offer>,
    /// How many are the same.
    pub same: usize,
}

impl Values {
    /// Where AE keeps its disk cache.
    pub fn disk_cache_folder(&self) -> Option<&str> {
        let p = schema::find("disk.disk_cache_folder")?;
        let (section, key) = p.ae.split_once('/')?;
        self.text(section, key).filter(|f| !f.is_empty())
    }

    /// AE's value of the preference `key`, whether the user changed it or not.
    pub fn preference(&self, key: &str) -> Option<Value> {
        value_of(schema::find(key)?, self)
    }

    /// What is to be offered to somebody with the preferences `current`.
    pub fn offers(&self, current: &Preferences, place: Place) -> Offers {
        let mut found = Offers::default();
        for pref in here() {
            let Some(value) = value_of(pref, self).filter(|_| !pref.unsupported) else {
                continue;
            };
            if is_ae_folder(pref.key, &value) {
                continue;
            }
            // (Set as the dialog would: out of its range it is brought into it.)
            let mut with = current.clone();
            with.set(pref.key, value);
            let Some(value) = with.get(pref.key).cloned() else {
                continue;
            };
            if current.get(pref.key) == Some(&value) {
                found.same += 1;
                continue;
            }
            let doubt = doubt(pref, &value, place);
            found.offers.push(Offer { pref, value, doubt });
        }
        found
    }
}

/// The preferences this platform's dialog has, and those without a place in it.
fn here() -> Vec<&'static Pref> {
    let mut all = Vec::new();
    for page in schema::PAGES {
        schema::visit_here(page.items, &mut |p| all.push(p));
    }
    all.extend(schema::HIDDEN);
    all
}

fn is_folder(key: &str) -> bool {
    matches!(
        key,
        "disk.disk_cache_folder"
            | "disk.media_cache_folder"
            | "disk.media_cache_database_folder"
            | "project.project_template"
            | keys::AUTO_SAVE_FOLDER
    )
}

/// Whether it is a folder AE chose itself: BAE has its own.
fn is_ae_folder(key: &str, value: &Value) -> bool {
    if !matches!(
        key,
        "disk.disk_cache_folder" | "disk.media_cache_folder" | "disk.media_cache_database_folder"
    ) {
        return false;
    }
    let folder = value.as_str().unwrap_or_default().replace('\\', "/");
    let folder = folder.trim_end_matches('/');
    let ends = [
        "/Library/Caches",
        "/AppData/Local/Temp",
        "/Adobe/Common",
        "/Adobe/Common/Media Cache",
        "/Adobe/Common/Media Cache Files",
    ];
    ends.iter().any(|end| folder.ends_with(end))
}

fn doubt(p: &Pref, value: &Value, place: Place) -> Option<Doubt> {
    if is_folder(p.key) {
        let there = std::path::Path::new(value.as_str()?).exists();
        return (!there).then_some(Doubt::NoFolder);
    }
    if p.key == keys::DISK_LIMIT_GB {
        if !place.here {
            return Some(Doubt::OtherComputer);
        }
        // AE takes a tenth of the disk.
        let own = place.cache_disk.map(|bytes| (bytes / 10) >> 30);
        let near = |own: u64| value.as_u64().is_some_and(|gb| gb.abs_diff(own) <= 1);
        return own.is_none_or(near).then_some(Doubt::AeDefault);
    }
    let same = match (value.as_f64(), ae_default(p).as_f64()) {
        (Some(value), Some(default)) => value == default,
        _ => *value == ae_default(p),
    };
    same.then_some(Doubt::AeDefault)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HERE: Place = Place {
        here: true,
        cache_disk: Some(228 << 30),
    };
    const MAIN: &str = "Main Pref Section v2";

    /// What a file with these lines says, in the notation of AE's files.
    fn values(sections: &[(&str, &[(&str, &str)])]) -> Values {
        let mut text = String::from("# Text File Version 1.1\r# After Effects Preferences\r");
        for (section, lines) in sections {
            text += &format!("\r[{section:?}]\r");
            for (key, value) in *lines {
                text += &format!("\t{key:?} = {value}\r");
            }
        }
        let mut values = Values::default();
        values.add(text.as_bytes());
        values
    }

    /// The preference `key` where AE has `raw` for it.
    fn read(key: &str, raw: &str) -> Option<Value> {
        let (section, ae) = schema::find(key).unwrap().ae.split_once('/').unwrap();
        values(&[(section, &[(ae, raw)])]).preference(key)
    }

    #[test]
    fn values_are_read_as_ae_writes_them() {
        let mut v = Values::default();
        v.add(
            "[\"General Section\"]\r\n\t\"Levels of Undo v2\" = \"99\"\r\n\t\"Shortcut File Location\" = \
             \"After Effects \"E9BB98\\\r\n\t\tE8AEA4E580BC\".txt\"\r\n\t\"Show Tip of the Day\" = 01\r\n\r\n\
             [\"Expression Editor Theme (v9) - \"E9BB91]\r\n\t\"a\" = \"D:\\Cache\\\"\r\n\
             [\"Settings_somebody\"]\r\n\t\"key\" = \"secret\"\r\n"
                .as_bytes(),
        );
        assert_eq!(v.number("General Section", "Levels of Undo v2"), Some(99.0));
        assert_eq!(v.on("General Section", "Show Tip of the Day"), Some(true));
        let shortcuts = v.text("General Section", "Shortcut File Location");
        assert_eq!(shortcuts, Some("After Effects 默认值.txt"));
        let theme = v.text("Expression Editor Theme (v9) - 黑", "a");
        assert_eq!(theme, Some(r"D:\Cache\"));
        // Scripts keep licenses there.
        assert!(!v.0.keys().any(|(s, _)| s.starts_with("Settings_")));
        assert_eq!(
            v.color("General Section", "Levels of Undo v2").as_deref(),
            Some("#000063")
        );
    }

    #[test]
    fn preferences_are_read() {
        for (key, raw, expected) in [
            // On and off, the other way round too.
            ("appearance.show_tool_tips", "00", Value::from(false)),
            ("appearance.show_tool_tips", "\"1\"", true.into()),
            ("appearance.use_system_color_picker", "\"1\"", false.into()),
            (
                "appearance.disable_thumbnails_in_project_panel",
                "\"0\"",
                true.into(),
            ),
            (
                "composition.pen_shortcut_toggles_mask_feather",
                "\"0\"",
                true.into(),
            ),
            (
                "scripting_expressions.show_scripts_progress_dialog",
                "01",
                false.into(),
            ),
            // Choices.
            (keys::GRID_STYLE, "\"2\"", "dots".into()),
            (
                "previews.cache_frames_order",
                "\"2\"",
                "from_start_of_range".into(),
            ),
            ("previews.magnification_type", "01", "legacy".into()),
            ("import.indeterminate_media_ntsc", "01", "drop_frame".into()),
            (
                "import.footage_interpretation_on_replace",
                "01",
                "remember".into(),
            ),
            (
                "composition.double_click_comp_layer",
                "\"0\"",
                "source_comp_panel".into(),
            ),
            (keys::TRANSPARENCY_PRESET, "\"0\"", "custom".into()),
            (keys::TRANSPARENCY_PRESET, "\"4\"", "dark".into()),
            (
                "import.interpret_unlabeled_alpha_as",
                "\"8\"",
                "premultiplied_white".into(),
            ),
            (
                "import.drag_import_multiple_items_as",
                "\"2\"",
                "composition".into(),
            ),
            ("type.recent_fonts_count", "\"14\"", "14".into()),
            (keys::COLOR_THEME, "\"0.079000\"", "darkest".into()),
            (keys::COLOR_THEME, "\"0.349000\"", "dark".into()),
            (keys::COLOR_THEME, "\"0.800000\"", "light".into()),
            (
                "scripting_expressions.expr_word_wrap",
                "\"2\"",
                "character".into(),
            ),
            (
                keys::EXPR_THEME,
                "\"After Effects \"E7BB8FE585B8E69A97E889B2",
                "ae_classic_dark".into(),
            ),
            (keys::EXPR_THEME, "\"Monakai\"", "monakai".into()),
            // Numbers.
            ("export.segment_sequences_enabled", "\"-700\"", false.into()),
            ("export.segment_sequences_files", "\"-700\"", 700.0.into()),
            (
                "export.segment_video_only_movies_mb",
                "\"2097152\"",
                2048.0.into(),
            ),
            ("previews.idle_delay_before_caching", "\"8000\"", 8.0.into()),
            (
                "previews.adaptive_resolution_priority",
                "\"6\"",
                10.0.into(),
            ),
            (keys::GRID_COLOR, "\"0xff008000\"", "#008000".into()),
            ("labels.label_color_1", "FFB5\"88\"", "#b53838".into()),
            ("labels.label_default_solid", "\"3\"", 3.into()),
            // Durations.
            (
                "import.still_footage_duration_mode",
                "\"0/0\"",
                "length_of_composition".into(),
            ),
            (
                "import.still_footage_duration_mode",
                "\"5/1\"",
                "fixed_duration".into(),
            ),
            (keys::STILL_DURATION, "\"150/30\"", "0:00:05:00".into()),
            (
                "composition.synthetic_layers_duration_timecode",
                "\"7201/2\"",
                "1:00:00:15".into(),
            ),
            ("labels.label_name_2", "\"Mine\"", "Mine".into()),
        ] {
            assert_eq!(read(key, raw), Some(expected), "{key} {raw}");
        }
        for (key, raw) in [
            (keys::STILL_DURATION, "\"0/0\""),
            // AE's own names.
            ("labels.label_name_1", "E7BAA2E889B2"),
            ("labels.label_name_1", "\"Red\""),
            ("project.new_project_solids_folder", "E7BAAFE889B2"),
            // Off, and lines of a menu that are no choices.
            (keys::AUTO_SAVE_FOLDER, "\"/somewhere\""),
            ("import.interpret_unlabeled_alpha_as", "\"2\""),
            ("audio.audio_device_class", "\"1835885856\""),
        ] {
            assert_eq!(read(key, raw), None, "{key} {raw}");
        }
    }

    #[test]
    fn preferences_that_need_two_keys_are_read() {
        let path = |raw: &str| {
            let v = values(&[(
                MAIN,
                &[
                    ("Pref_COMP_PATH_DISPLAY_PRE", raw),
                    ("Pref_COMP_PATH_DISPLAY_POST", raw),
                ],
            )]);
            let of = |key| v.preference(key);
            [
                of(keys::MOTION_PATH_MODE),
                of("appearance.motion_path_max_keyframes"),
                of("appearance.motion_path_time_window"),
            ]
        };
        let is = |mode: &str| Some(Value::from(mode));
        assert_eq!(path("\"0/0\""), [is("no_motion_path"), None, None]);
        assert_eq!(path("\"-1/0\""), [is("all_keyframes"), None, None]);
        assert_eq!(path("\"2/0\""), [is("max_keyframes"), Some(5.into()), None]);
        // (AE doubles both numbers each time the dialog is closed.)
        let window = [is("time_window"), None, is("0:00:15:00")];
        assert_eq!(path("\"15/2\""), window);
        assert_eq!(path("\"62914560/8388608\""), window);

        let reload = |on, sequences| {
            let keys = [("Enabled", on), ("Image Sequence Footage", sequences)];
            let section = "Auto Reload Footage On Application Focus";
            values(&[(section, &keys)]).preference("import.auto_reload_mode")
        };
        assert_eq!(reload("01", "01"), is("all_footage_types"));
        assert_eq!(reload("01", "00"), is("non_sequence_footage"));
        assert_eq!(reload("00", "00"), is("off"));

        let section = "Expression Editor Settings (v9)";
        let folding = schema::find("scripting_expressions.expr_folding").unwrap();
        let (_, preset) = folding.ae.split_once('/').unwrap();
        for (on, raw, expected) in [
            ("00", "\"3\"", "off"),
            ("01", "\"0\"", "arrows"),
            ("01", "\"3\"", "box_tree"),
        ] {
            let v = values(&[(section, &[("Folding - Enable", on), (preset, raw)])]);
            assert_eq!(v.preference(folding.key), is(expected));
        }

        // A theme of the user's own brings its colors, a built-in one does not.
        let colors = [
            ("Theme - Color - Default R", "\"1.000000\""),
            ("Theme - Color - Default G", "\"0.501961\""),
            ("Theme - Color - Default B", "\"0.000000\""),
            (
                "Syntax Highlighting - Color - Selection Back A",
                "\"0.600000\"",
            ),
        ];
        for (name, own) in [("\"Night\"", true), ("\"Monakai\"", false)] {
            let theme = format!("{THEME}{}", name.trim_matches('"'));
            let used = [("Current Expression Theme", name)];
            let v = values(&[(section, &used), (&theme, &colors)]);
            let color = v.preference("scripting_expressions.expr_color_default");
            assert_eq!(color, is("#ff8000").filter(|_| own));
            let alpha = v.preference("scripting_expressions.expr_selection_alpha");
            assert_eq!(alpha, Some(0.6.into()).filter(|_| own));
        }

        let mut v = Values::default();
        v.add_shared("<a>\n<Project.Prefs.EnablehHWAcceleratedDecode>false</Project.Prefs.EnablehHWAcceleratedDecode>\n</a>");
        let decoding = v.preference("import.enable_hardware_accelerated_decoding");
        assert_eq!(decoding, Some(false.into()));
    }

    /// What the user set in AE is chosen, what AE came with is not.
    #[test]
    fn what_is_different_is_offered() {
        let v = values(&[
            (
                "Auto Save",
                &[
                    ("Auto Save Interval", "\"20\""),
                    ("Auto Save Max Project Vers", "\"12\""),
                ],
            ),
            ("General Section", &[("Levels of Undo v2", "\"99\"")]),
            (
                "Disk Cache Controls",
                &[
                    ("Max Size 3", "\"22\""),
                    ("Folder 7", "\"/Users/me/Library/Caches\""),
                    ("Compressed", "01"),
                ],
            ),
            (MAIN, &[("Pref_TOOL_TIPS", "00")]),
        ]);
        let offers = |v: &Values, current: &Preferences, place| {
            let found = v.offers(current, place);
            let offers = found.offers.into_iter();
            let list = offers.map(|o| (o.pref.key, o.value, o.doubt));
            (list.collect::<Vec<_>>(), found.same)
        };
        let ae = Some(Doubt::AeDefault);
        let mut mine = Preferences::default();
        let expected = [
            (keys::AUTO_SAVE_INTERVAL, 20.into(), ae),
            (keys::AUTO_SAVE_MAX_VERSIONS, 12.into(), None),
            ("appearance.show_tool_tips", false.into(), None),
            (keys::DISK_LIMIT_GB, 22.into(), ae),
            (keys::LEVELS_OF_UNDO, 99.into(), ae),
        ];
        assert_eq!(offers(&v, &mine, HERE), (expected.to_vec(), 1));
        // Taken over, nothing is left to offer.
        for (key, value, _) in expected {
            mine.set(key, value);
        }
        assert_eq!(offers(&v, &mine, HERE), (Vec::new(), 6));

        // A size the user chose; and the settings of another computer.
        let v = values(&[("Disk Cache Controls", &[("Max Size 3", "\"150\"")])]);
        let size = |doubt| (vec![(keys::DISK_LIMIT_GB, 150.into(), doubt)], 0);
        let mine = Preferences::default();
        assert_eq!(offers(&v, &mine, HERE), size(None));
        let away = Place {
            here: false,
            cache_disk: None,
        };
        assert_eq!(offers(&v, &mine, away), size(Some(Doubt::OtherComputer)));

        // A folder has to be there.
        let folder = tempfile::tempdir().unwrap();
        let folder = folder.path().to_str().unwrap();
        for (path, doubt) in [(folder, None), ("/not/there", Some(Doubt::NoFolder))] {
            let raw = format!("\"{path}\"");
            let v = values(&[("Disk Cache Controls", &[("Folder 7", &raw)])]);
            let (found, _) = offers(&v, &mine, HERE);
            assert_eq!(found, [("disk.disk_cache_folder", path.into(), doubt)]);
        }
    }

    /// No preference with a key of AE's is forgotten: whatever its kind, a plain value is read.
    #[test]
    fn every_key_is_read() {
        let not_moved =
            |key: &str| key.starts_with("audio.audio_device") || key.starts_with("audio.audio_map");
        for p in schema::all().iter().filter(|p| !p.ae.is_empty()) {
            let (section, key) = p.ae.split_once('/').unwrap();
            // One of these is right for every kind.
            let plain = ["\"1\"", "\"1/2\"", "\"Text\"", "\"1/0\"", "\"0xff102030\""];
            let read = plain.iter().any(|raw| {
                let v = values(&[(
                    section,
                    &[
                        (key, raw),
                        ("Pref_COMP_PATH_DISPLAY_POST", raw),
                        ("Save To Custom Location", "\"1\""),
                        ("Enabled", "01"),
                    ],
                )]);
                let mut shared = Values::default();
                shared.set(section, key, "1");
                v.preference(p.key).is_some()
                    || matches!(section, SHARED | MEDIA_CACHE) && shared.preference(p.key).is_some()
            });
            assert!(read || not_moved(p.key), "{}: {}", p.key, p.ae);
        }
    }
}
