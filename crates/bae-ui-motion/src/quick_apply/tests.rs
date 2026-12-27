//! Quick Apply over the real effects, presets and menus, used with the keys.

use bae_app::{App, AppBuilder};
use bae_model::{AuthorId, CommandRegistry, PrimPath, Stage};
use bae_ui::{PanelId, PanelRequests};
use egui::{Event, Key, Modifiers, Pos2, RawInput, Rect, vec2};
use serde_json::json;

use super::*;
use crate::session::SharedSession;

struct Fx {
    app: App,
    reg: CommandRegistry,
    stage: Stage,
    author: AuthorId,
    ctx: egui::Context,
    comp: PrimPath,
}

impl Fx {
    /// BAE with its effects, and a composition with two solids and a camera, `selected` of them
    /// (from the top) selected.
    fn new(selected: &[usize]) -> Self {
        let mut app = AppBuilder::new();
        app.add_module(bae_ui::UiModule)
            .add_module(bae_effects::EffectsModule)
            .add_module(crate::MotionUiModule);
        let mut app = app.build();
        let mut reg = CommandRegistry::with_builtins();
        bae_motion::register_commands(&mut reg);
        let defs = app.registry::<bae_model::EffectDef>();
        bae_motion::effect::register_effect_commands(&mut reg, defs);
        let mut fx = Fx {
            app,
            reg,
            stage: Stage::new(),
            author: AuthorId::new("user:test").unwrap(),
            ctx: bae_ui::testing::ctx_with_fonts(),
            comp: PrimPath::new("/none").unwrap(),
        };
        let comp = fx.run(
            "comp.create",
            json!({"width": 640, "height": 360, "fps": 30}),
        );
        fx.comp = PrimPath::new(comp["path"].as_str().unwrap()).unwrap();
        for kind in ["camera", "solid", "solid"] {
            fx.run("layer.create", json!({"comp": fx.comp, "kind": kind}));
        }
        let layers = fx.layers();
        let session = fx.session();
        let mut s = session.lock();
        s.active_comp = Some(fx.comp.clone());
        s.selected_layers = selected.iter().map(|i| layers[*i].clone()).collect();
        drop(s);
        fx
    }

    fn session(&self) -> SharedSession {
        self.app.resource::<SharedSession>().unwrap().clone()
    }

    fn quick(&self) -> Arc<QuickApply> {
        self.app.resource::<Arc<QuickApply>>().unwrap().clone()
    }

    fn run(&mut self, id: &str, params: serde_json::Value) -> serde_json::Value {
        self.reg
            .execute(&mut self.stage, &self.author, id, params)
            .unwrap_or_else(|e| panic!("{id}: {e}"))
            .output
    }

    fn layers(&self) -> Vec<PrimPath> {
        bae_motion::query::comp_layers(&self.stage, &self.comp)
    }

    /// The match names of the effects on the `i`th layer.
    fn effects(&self, i: usize) -> Vec<String> {
        let effects = bae_motion::effect::effects_of(&self.stage, &self.layers()[i]);
        let name = |e: &PrimPath| {
            let prim = self.stage.prim(e).unwrap();
            let name = bae_motion::query::static_value(&prim, "match_name").unwrap();
            name.as_str().unwrap().to_owned()
        };
        effects.iter().map(name).collect()
    }

    fn with<R>(&self, f: impl FnOnce(&mut PanelContext<'_>) -> R) -> (R, Vec<Invocation>) {
        let mut requests = PanelRequests::default();
        let id = PanelId::new("timeline");
        let mut cx = PanelContext::new(
            &id,
            "Timeline",
            &self.stage,
            &self.author,
            self.app.resources(),
            &mut requests,
        );
        let out = f(&mut cx);
        (out, requests.invocations)
    }

    fn open(&self) {
        let quick = self.quick();
        self.with(|cx| assert!(quick.handle(&Invocation::new(OPEN), cx)));
        self.frame(vec![]);
        self.frame(vec![]);
    }

    fn is_open(&self) -> bool {
        self.quick().is_open(self.app.resources())
    }

    /// One pass with `events`; what was asked to run.
    fn frame(&self, mut events: Vec<Event>) -> Vec<Invocation> {
        let modifiers = events.iter().rev().find_map(|e| match e {
            Event::Key { modifiers, .. } => Some(*modifiers),
            _ => None,
        });
        let modifiers = modifiers.unwrap_or_default();
        events.insert(0, Event::ModifiersChanged(modifiers));
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1200.0, 800.0))),
            events,
            ..Default::default()
        };
        let quick = self.quick();
        let mut asked = Vec::new();
        let mut out = self.ctx.run_ui(raw, |ui| {
            asked.extend(self.with(|cx| quick.ui(ui.ctx(), cx)).1);
        });
        out.textures_delta.clear();
        asked
    }

    fn write(&self, text: &str) {
        self.frame(vec![Event::Text(text.to_owned())]);
    }

    fn press(&self, key: Key, modifiers: Modifiers) -> Vec<Invocation> {
        let event = |pressed| Event::Key {
            key,
            physical_key: Some(key),
            pressed,
            repeat: false,
            modifiers,
        };
        self.frame(vec![event(true), event(false)])
    }

    /// Presses Enter with `modifiers` and runs what it asks of the model as the shell does; how
    /// many commands (undo steps) that were.
    fn enter(&mut self, modifiers: Modifiers) -> usize {
        let asked = self.press(Key::Enter, modifiers);
        let commands = asked.into_iter().filter(|i| self.reg.get(&i.id).is_some());
        let commands: Vec<Invocation> = commands.collect();
        for inv in &commands {
            self.run(&inv.id, inv.params.clone());
        }
        commands.len()
    }

    /// The titles found, the likeliest first.
    fn titles(&self) -> Vec<String> {
        let quick = self.quick();
        let open = quick.open.lock().unwrap();
        let open = open.as_ref().expect("it is open");
        let hits = open.hits.iter().map(|i| open.entries[*i].title.clone());
        hits.collect()
    }

    fn chosen(&self) -> String {
        let quick = self.quick();
        let open = quick.open.lock().unwrap();
        open.as_ref().unwrap().chosen().unwrap().title.clone()
    }
}

const BLUR: &str = "ADBE Gaussian Blur 2";

#[test]
fn enter_puts_an_effect_on_every_selected_layer_as_one_step() {
    let mut fx = Fx::new(&[0, 1]);
    fx.open();
    fx.write("gaussian blur");
    assert_eq!(fx.chosen(), "Gaussian Blur");
    assert_eq!(fx.enter(Modifiers::NONE), 1);
    assert!(!fx.is_open());
    assert_eq!(
        (fx.effects(0), fx.effects(1)),
        (vec![BLUR.into()], vec![BLUR.into()])
    );
    assert_eq!(fx.layers().len(), 3);
    // Used last: first the next time, with nothing typed and among what fits as well.
    fx.open();
    assert_eq!(fx.chosen(), "Gaussian Blur");
    fx.write("blur");
    assert_eq!(fx.chosen(), "Gaussian Blur");
}

#[test]
fn with_nothing_selected_it_goes_on_a_new_solid() {
    let mut fx = Fx::new(&[]);
    fx.open();
    fx.write("gaussian blur");
    assert_eq!(fx.enter(Modifiers::NONE), 1);
    assert_eq!(fx.layers().len(), 4);
    assert_eq!(fx.effects(0), [BLUR]);
    let kind = bae_motion::query::layer_kind(&fx.stage, &fx.layers()[0]);
    assert_eq!(kind.as_deref(), Some("solid"));
    let name = bae_motion::query::display_name_of(&fx.stage, &fx.layers()[0]);
    assert_eq!(name, "Gaussian Blur");
}

/// AE 26.2: Cmd/Ctrl+Enter a new solid at the top; with Alt an adjustment layer right above the
/// selected ones.
#[test]
fn with_modifiers_it_goes_on_a_new_layer_although_some_are_selected() {
    let mut fx = Fx::new(&[1]);
    fx.open();
    fx.write("gaussian blur");
    assert_eq!(fx.enter(Modifiers::COMMAND), 1);
    assert_eq!(
        (fx.layers().len(), fx.effects(0)),
        (4, vec![BLUR.to_owned()])
    );
    // (The selected one is the third now.)
    fx.open();
    fx.write("gaussian blur");
    assert_eq!(fx.enter(Modifiers::COMMAND | Modifiers::ALT), 1);
    assert_eq!(
        (fx.layers().len(), fx.effects(2)),
        (5, vec![BLUR.to_owned()])
    );
    let made = &fx.layers()[2];
    let kind = bae_motion::query::layer_kind(&fx.stage, made);
    assert_eq!(kind.as_deref(), Some("adjustment"));
    let name = bae_motion::query::display_name_of(&fx.stage, made);
    assert_eq!(name, "Gaussian Blur Adjustment");
}

#[test]
fn a_preset_and_a_command_are_used_the_same_way() {
    let mut fx = Fx::new(&[0]);
    fx.open();
    fx.write("p:fine grain");
    assert_eq!(fx.titles(), ["Fine Grain"]);
    assert_eq!(fx.enter(Modifiers::NONE), 1);
    assert_eq!(fx.effects(0), ["ADBE Noise2"]);
    fx.open();
    fx.write("new adjustment");
    assert_eq!(fx.chosen(), "Adjustment Layer");
    let asked = fx.press(Key::Enter, Modifiers::NONE);
    let ids: Vec<&str> = asked.iter().map(|i| i.id.as_str()).collect();
    assert_eq!(ids, [crate::actions::ids::NEW_LAYER]);
    assert_eq!(asked[0].params["kind"], "adjustment");
}

/// What there is: effects, presets and the commands that can be clicked, panels and scripts among
/// them, each once.
#[test]
fn effects_presets_and_the_menus_are_found() {
    let fx = Fx::new(&[0]);
    fx.open();
    let all = fx.titles();
    for title in [
        "Gaussian Blur",
        "Fine Grain",
        "Solid...",
        "Null Object",
        "Adjustment Layer",
        "Composition Settings...",
        "Character",
        "Run Script File...",
        "Pre-compose...",
        "Multiply",
    ] {
        assert!(all.iter().any(|t| t == title), "{title} is not there");
    }
    // Not what is greyed (nothing is on the clipboard), nor itself; an effect is no command too.
    for title in ["Paste", "Quick Apply..."] {
        assert!(!all.iter().any(|t| t == title), "{title} is there");
    }
    assert_eq!(all.iter().filter(|t| *t == "Gaussian Blur").count(), 1);
    fx.write("m:blur");
    assert!(!fx.titles().iter().any(|t| t == "Gaussian Blur"));
}

#[test]
fn the_keys_move_the_choice_and_escape_closes() {
    let fx = Fx::new(&[0]);
    fx.open();
    fx.write("blur");
    let titles = fx.titles();
    assert!(titles.len() > 3, "{titles:?}");
    fx.press(Key::ArrowDown, Modifiers::NONE);
    fx.press(Key::Tab, Modifiers::NONE);
    assert_eq!(fx.chosen(), titles[2]);
    fx.press(Key::ArrowUp, Modifiers::NONE);
    assert_eq!(fx.chosen(), titles[1]);
    // From the first on to the last, and typing goes on in the field.
    fx.press(Key::ArrowUp, Modifiers::NONE);
    fx.press(Key::ArrowUp, Modifiers::NONE);
    assert_eq!(fx.chosen(), titles[titles.len() - 1]);
    fx.write(" gauss");
    assert_eq!(fx.chosen(), "Gaussian Blur");
    assert!(fx.press(Key::Escape, Modifiers::NONE).is_empty());
    assert!(!fx.is_open());
}

/// The letters and the Enter can come in one pass: what is typed is found first. The Enter that
/// opened it, still held, uses nothing.
#[test]
fn enter_waits_for_what_was_typed_and_for_its_own_release() {
    let fx = Fx::new(&[0]);
    let enter = |pressed, repeat| Event::Key {
        key: Key::Enter,
        physical_key: Some(Key::Enter),
        pressed,
        repeat,
        modifiers: Modifiers::COMMAND,
    };
    let quick = fx.quick();
    fx.with(|cx| quick.handle(&Invocation::new(OPEN), cx));
    fx.frame(vec![enter(true, false)]);
    fx.frame(vec![enter(true, true)]);
    assert!(fx.is_open());
    fx.frame(vec![enter(false, false)]);
    let asked = fx.frame(vec![
        Event::Text("invert".into()),
        Event::Key {
            key: Key::Enter,
            physical_key: Some(Key::Enter),
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        },
    ]);
    assert_eq!(asked[0].params["match_name"], "ADBE Invert");
}

/// Without a composition effects have nowhere to go: it stays open; commands run.
#[test]
fn without_a_composition_only_commands_run() {
    let fx = Fx::new(&[]);
    fx.session().lock().active_comp = None;
    fx.open();
    fx.write("gaussian blur");
    assert!(fx.press(Key::Enter, Modifiers::NONE).is_empty() && fx.is_open());
    fx.frame(vec![Event::Key {
        key: Key::A,
        physical_key: Some(Key::A),
        pressed: true,
        repeat: false,
        modifiers: Modifiers::COMMAND,
    }]);
    fx.write("new composition");
    assert_eq!(fx.chosen(), "New Composition...");
    assert_eq!(fx.press(Key::Enter, Modifiers::NONE).len(), 1);
}

#[test]
fn what_is_kept_comes_back() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("state/quick-apply.json");
    let mut fx = Fx::new(&[0]);
    register_quick_apply(&mut fx.app, file.clone());
    fx.open();
    fx.write("gaussian blur");
    fx.enter(Modifiers::NONE);
    let mut next = Fx::new(&[0]);
    register_quick_apply(&mut next.app, file);
    next.open();
    assert_eq!(next.chosen(), "Gaussian Blur");
}

#[test]
fn a_letter_and_a_colon_ask_for_one_kind() {
    assert_eq!(only(" E: blur"), (Some(Kind::Effect), " blur"));
    assert_eq!(only("p：淡"), (Some(Kind::Preset), "淡"));
    assert_eq!(only("m:"), (Some(Kind::Command), ""));
    assert_eq!(only("emboss"), (None, "emboss"));
}

/// Every string of the window has its Chinese.
#[test]
fn chinese_for_quick_apply() {
    let _ = Fx::new(&[]);
    for text in [
        "Quick Apply...",
        "Settings",
        "Clear",
        "Return",
        "Animation Presets",
        "Effects",
    ] {
        assert!(i18n::has_translation(text), "{text}");
    }
}

/// With 1500 plug-in effects it opens and finds in little time. (The limits are for a program
/// that is not optimized, on a slow computer.)
#[test]
fn many_plug_ins_do_not_make_it_slow() {
    let mut fx = Fx::new(&[0]);
    let defs = fx.app.registry::<bae_model::EffectDef>();
    let owner = bae_app::Owner::plugin("vendor");
    defs.batch(|tx| {
        for i in 0..1500 {
            let name = format!("Vendor{} Effect {i}", i % 30);
            let def = bae_model::EffectDef {
                match_name: name.clone(),
                name: name.clone(),
                category: format!("Vendor {}", i % 30),
                plugin: Some(bae_model::PluginRef {
                    id: "vendor".into(),
                    version: "1".into(),
                }),
                params: Vec::new(),
                thread_safe: true,
                gpu: false,
            };
            let id = bae_render::effect::registry_id(&name).into_owned();
            let _ = tx.register(owner.clone(), id, def);
        }
    });
    let start = std::time::Instant::now();
    fx.open();
    let opened = start.elapsed();
    let start = std::time::Instant::now();
    for letter in ["v", "e", "n", "d", "o", "r", "2", " ", "4"] {
        fx.write(letter);
    }
    let typed = start.elapsed() / 9;
    let count = fx
        .quick()
        .open
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .entries
        .len();
    println!("quick apply: {count} entries, open {opened:?}, a letter {typed:?}");
    assert!(count > 2000);
    assert!(
        opened.as_millis() < 2000 && typed.as_millis() < 500,
        "{opened:?} {typed:?}"
    );
}
