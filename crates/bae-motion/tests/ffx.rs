//! Animation presets After Effects saved (`bae-interop-ae/tests/ffx`), applied:
//! what a layer gets is what AE 26.2.1 gives it from the same file.

use std::sync::Arc;

use bae_model::effect::{EffectParamDef, ParamKind};
use bae_model::{AuthorId, CommandRegistry, EffectDef, PrimPath, Stage, Time, Value};
use bae_motion::query;
use serde_json::{Value as Json, json};

struct Fx {
    stage: Stage,
    reg: CommandRegistry,
    author: AuthorId,
    comp: PrimPath,
}

fn p(s: &str) -> PrimPath {
    PrimPath::new(s).unwrap()
}

/// Some effects as the app defines them.
fn definitions() -> Vec<EffectDef> {
    let def = |match_name: &str, name: &str| EffectDef {
        match_name: match_name.into(),
        name: name.into(),
        category: String::new(),
        plugin: None,
        params: vec![EffectParamDef {
            id: 1,
            name: "Amount".into(),
            match_name: None,
            kind: ParamKind::Angle,
            default: Some(Value::Float(0.0)),
            flags: Default::default(),
        }],
        thread_safe: true,
        gpu: false,
    };
    vec![
        def("ADBE Slider Control", "Slider Control"),
        def("ADBE Gaussian Blur 2", "Gaussian Blur"),
        def("ADBE Paint", "Paint"),
    ]
}

impl Fx {
    fn new() -> Self {
        let mut reg = CommandRegistry::with_builtins();
        bae_motion::register_commands(&mut reg);
        let defs = Arc::new(bae_app::Registry::<EffectDef>::new());
        for (i, def) in definitions().into_iter().enumerate() {
            let owner = bae_app::Owner::plugin("test");
            defs.register(owner, format!("effect-{i}"), def).unwrap();
        }
        bae_motion::effect::register_effect_commands(&mut reg, defs);
        let mut fx = Fx {
            stage: Stage::new(),
            reg,
            author: AuthorId::new("user:test").unwrap(),
            comp: p("/"),
        };
        let out = fx.run(
            "comp.create",
            json!({"width": 1920, "height": 1080, "fps": 25}),
        );
        fx.comp = p(out["path"].as_str().unwrap());
        fx
    }

    fn run(&mut self, id: &str, params: Json) -> Json {
        let out = self.reg.execute(&mut self.stage, &self.author, id, params);
        out.unwrap_or_else(|e| panic!("{id}: {e}")).output
    }

    fn layer(&mut self, kind: &str, extra: Json) -> PrimPath {
        let mut params = json!({"comp": self.comp, "kind": kind});
        if let Json::Object(m) = extra {
            params.as_object_mut().unwrap().extend(m);
        }
        p(self.run("layer.create", params)["path"].as_str().unwrap())
    }

    /// A 640 × 480 solid.
    fn solid(&mut self) -> PrimPath {
        self.layer("solid", json!({"size": [640, 480]}))
    }

    /// Applies the preset `name` to `layers` with the playhead at 2 s.
    fn apply(&mut self, name: &str, layers: &[&PrimPath]) -> Json {
        let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/../bae-interop-ae/tests/ffx");
        let bytes = std::fs::read(format!("{folder}/{name}.ffx")).unwrap();
        let defs = |m: &str| {
            let mut all = definitions().into_iter();
            all.find(|d| d.match_name == m).map(Arc::new)
        };
        let preset = bae_motion::preset::read_preset(&bytes, &defs).unwrap();
        assert!(preset.skipped.is_empty(), "{name}: {:?}", preset.skipped);
        let mut params = serde_json::to_value(&preset).unwrap();
        params["layers"] = json!(layers);
        params["time"] = json!(Time::from_seconds(2.0));
        if layers.is_empty() {
            params["new_layer"] = json!({"comp": self.comp});
        }
        self.run("effect.apply_preset", params)
    }

    fn value(&self, path: &PrimPath, attr: &str) -> Option<Value> {
        query::static_value(&self.stage.prim(path)?, attr)
    }

    /// Key times in seconds and what they hold.
    fn keys(&self, path: &PrimPath, attr: &str) -> Vec<(f64, Value)> {
        let spec = query::attr_spec(&self.stage, path, attr);
        let keys = spec.into_iter().flat_map(|s| &s.keyframes);
        keys.map(|(t, k)| (t.as_seconds(), k.value.clone()))
            .collect()
    }

    fn expression(&self, path: &PrimPath, attr: &str) -> Option<String> {
        let spec = query::attr_spec(&self.stage, path, attr)?;
        Some(spec.expression.as_ref()?.source.clone())
    }

    /// The names of what is in the layer's `folder`, in order.
    fn names(&self, layer: &PrimPath, folder: &str) -> Vec<String> {
        let all = self.stage.children(&layer.child(folder).unwrap());
        let name = |c| query::display_name_of(&self.stage, c);
        all.iter().map(name).collect()
    }
}

/// The anchor point is in the file as a part of the layer's size, and comes in
/// the pixels it had there, on a layer of any size.
#[test]
fn an_anchor_point_comes_in_pixels_and_with_its_group_in_the_picture() {
    let mut fx = Fx::new();
    let solid = fx.solid();
    fx.apply("transform", &[&solid]);
    // The middle of 1920 × 1080 is the middle of 640 × 480.
    let anchor = fx.value(&solid, "transform:anchor_point");
    assert_eq!(anchor, Some(Value::Vec3([320.0, 240.0, 0.0])));
    let positions = [
        (2.0, Value::Vec3([100.0, 200.0, 0.0])),
        (3.0, Value::Vec3([700.0, 500.0, 0.0])),
    ];
    assert_eq!(fx.keys(&solid, "transform:position"), positions);
    let opacity = fx.value(&solid, "transform:opacity");
    assert_eq!(opacity, Some(Value::Float(70.0)));
    // Its dimensions are not separated: X Position in it is hidden.
    let separate = fx.value(&solid, "transform:separate_dimensions");
    assert_ne!(separate, Some(Value::Bool(true)));
    // Saved alone it is 480, 270 on any layer.
    fx.apply("anchor", &[&solid]);
    let anchor = fx.value(&solid, "transform:anchor_point");
    assert_eq!(anchor, Some(Value::Vec3([480.0, 270.0, 0.0])));
}

/// A paint stroke keeps its path in pixels and its place around the middle of
/// the layer: this one is of a layer of 100 × 50, its anchor point at 50, 25
/// and its position at 50, 15.
#[test]
fn paint_strokes_stay_around_the_middle() {
    let mut fx = Fx::new();
    let solid = fx.solid();
    let out = fx.apply("paint", &[&solid]);
    let paint = p(out["effects"][0].as_str().unwrap());
    let [stroke] = &fx.stage.children(&paint)[..] else {
        panic!("one stroke")
    };
    let path = match fx.value(stroke, "path") {
        Some(Value::Bezier(path)) => path.vertices.clone(),
        other => panic!("{other:?}"),
    };
    assert_eq!(path, [[10.0, 25.0], [90.0, 25.0]]);
    let position = fx.value(stroke, "transform:position");
    assert_eq!(position, Some(Value::Vec2([320.0, 230.0])));
}

/// With no layer a preset of a text animator makes a text layer without text.
#[test]
fn a_text_animator_alone_makes_an_empty_text_layer() {
    let mut fx = Fx::new();
    let property = json!({"attr": "text:reverse_path", "value": Value::Bool(true)});
    let new = json!({"comp": fx.comp});
    let params = json!({"layers": [], "properties": [property], "new_layer": new});
    let out = fx.run("effect.apply_preset", params);
    let layer = p(out["layers"][0].as_str().unwrap());
    let Some(Value::TextDocument(text)) = fx.value(&layer, "text:source") else {
        panic!("no text")
    };
    assert_eq!(text.text, "");
}

/// A property with keys gets one more, at the playhead; one with an expression
/// keeps it; separated dimensions are joined again by a whole Position.
#[test]
fn values_go_to_the_playhead_of_an_animated_property() {
    let mut fx = Fx::new();
    let solid = fx.solid();
    for (t, v) in [(0.0, 0.0), (5.0, 100.0)] {
        let time = Time::from_seconds(t);
        let value = Value::Float(v);
        let params = json!({"path": solid, "attr": "transform:opacity", "time": time, "value": value, "auto_key": true});
        fx.run("attr.set_at", params);
    }
    fx.run(
        "transform.separate_dimensions",
        json!({"layers": [solid], "separated": true}),
    );
    fx.apply("transform", &[&solid]);
    let opacity = [
        (0.0, Value::Float(0.0)),
        (2.0, Value::Float(70.0)),
        (5.0, Value::Float(100.0)),
    ];
    assert_eq!(fx.keys(&solid, "transform:opacity"), opacity);
    let separate = fx.value(&solid, "transform:separate_dimensions");
    assert_eq!(separate, Some(Value::Bool(false)));
}

/// X Position alone separates the dimensions; Y stays where the layer is.
#[test]
fn x_position_alone_leaves_the_layer_at_its_height() {
    let mut fx = Fx::new();
    let solid = fx.solid();
    fx.apply("x-position", &[&solid]);
    let separate = fx.value(&solid, "transform:separate_dimensions");
    assert_eq!(separate, Some(Value::Bool(true)));
    let x = [(2.0, Value::Float(5.0)), (3.0, Value::Float(50.0))];
    assert_eq!(fx.keys(&solid, "transform:position_x"), x);
    let y = fx.value(&solid, "transform:position_y");
    assert_eq!(y, Some(Value::Float(540.0)));
}

/// Material Options go on 3D layers alone, their color too.
#[test]
fn material_options_are_for_3d_layers() {
    let mut fx = Fx::new();
    let (flat, deep) = (fx.solid(), fx.solid());
    fx.run(
        "layer.set_attr",
        json!({"layers": [deep], "attr": "three_d", "value": Value::Bool(true)}),
    );
    fx.apply("material", &[&flat, &deep]);
    let transmission = |l| fx.value(l, "material:light_transmission");
    assert_eq!(transmission(&deep), Some(Value::Float(40.0)));
    assert_ne!(transmission(&flat), Some(Value::Float(40.0)));
    let color = fx.value(&deep, "material:shadow_color");
    assert!(matches!(color, Some(Value::Color(_))), "{color:?}");
}

/// Masks come after the layer's own with their keys from the playhead on; a
/// mask's properties saved without it come in a new one around the layer.
#[test]
fn masks_and_parts_of_them_come_in_new_ones() {
    let mut fx = Fx::new();
    let solid = fx.solid();
    fx.apply("two-masks", &[&solid]);
    let masks = fx.stage.children(&solid.child("masks").unwrap());
    assert_eq!(fx.names(&solid, "masks")[0], "First");
    let times = |keys: Vec<(f64, Value)>| keys.into_iter().map(|k| k.0).collect::<Vec<_>>();
    assert_eq!(times(fx.keys(&masks[0], "path")), [2.0, 3.0]);
    assert_eq!(times(fx.keys(&masks[1], "opacity")), [2.0, 4.0]);

    let other = fx.solid();
    fx.apply("mask-opacity", &[&other]);
    let [mask] = &fx.stage.children(&other.child("masks").unwrap())[..] else {
        panic!("{:?}", fx.names(&other, "masks"));
    };
    let opacity = [(2.0, Value::Float(20.0)), (4.0, Value::Float(90.0))];
    assert_eq!(fx.keys(mask, "opacity"), opacity);
    assert_eq!(
        fx.expression(mask, "expansion").as_deref(),
        Some("time * 3")
    );
    let Some(Value::Bezier(path)) = fx.value(mask, "path") else {
        panic!("no path")
    };
    assert_eq!(path.vertices[2], [640.0, 480.0]);
}

/// A shape's property comes in new shapes and a new group, after the layer's;
/// the whole Contents take the place of the layer's, in their order. With no
/// layer selected they make a shape layer.
#[test]
fn shape_parts_make_their_group_and_whole_contents_replace() {
    let mut fx = Fx::new();
    fx.apply("trim-end", &[]);
    let layer = query::comp_layers(&fx.stage, &fx.comp)[0].clone();
    let kind = query::layer_kind(&fx.stage, &layer);
    assert_eq!(kind.as_deref(), Some("shape"));
    assert_eq!(fx.names(&layer, "contents"), ["Group 1"]);
    let group = fx.stage.children(&layer.child("contents").unwrap())[0].clone();
    assert_eq!(fx.names(&group, "contents"), ["Trim Paths 1"]);
    let trim = fx.stage.children(&group.child("contents").unwrap())[0].clone();
    let end = [(2.0, Value::Float(0.0)), (3.0, Value::Float(100.0))];
    assert_eq!(fx.keys(&trim, "trim:end"), end);

    fx.apply("trim-end", &[&layer]);
    assert_eq!(fx.names(&layer, "contents"), ["Group 1", "Group 2"]);
    fx.apply("contents", &[&layer]);
    let kinds = |stage: &Stage| -> Vec<String> {
        let all = stage.children(&layer.child("contents").unwrap());
        let kind = |c| stage.prim(c)?.prim_type().map(|t| t.as_str().to_owned());
        all.iter().filter_map(kind).collect()
    };
    let reads = kinds(&fx.stage);
    assert_eq!(reads, ["ShapeGroup", "Rect"]);
}

/// The whole Effects group takes the place of the layer's effects. Effects
/// nobody renamed are named as the app names new ones; cameras take none.
#[test]
fn a_whole_effects_group_replaces_the_layers_effects() {
    let mut fx = Fx::new();
    let solid = fx.solid();
    let camera = fx.layer("camera", json!({}));
    fx.run(
        "effect.apply",
        json!({"layers": [solid], "match_name": "ADBE Gaussian Blur 2"}),
    );
    let out = fx.apply("effects", &[&solid, &camera]);
    assert_eq!(fx.names(&solid, "effects"), ["Amount", "Gaussian Blur"]);
    assert_eq!(out["effects"].as_array().unwrap().len(), 2);
    let blur = &fx.stage.children(&solid.child("effects").unwrap())[1];
    let expression = fx.expression(blur, "param:0001");
    assert_eq!(expression.as_deref(), Some("effect(\"Amount\")(1) * 2"));
}

/// A layer style with keys, an expression and a color.
#[test]
fn layer_styles_come_with_keys_and_expressions() {
    let mut fx = Fx::new();
    let solid = fx.solid();
    fx.apply("style", &[&solid]);
    let styles = solid.child(bae_model::layer_styles::PRIM).unwrap();
    let stroke = bae_model::layer_styles::group("frameFX").unwrap();
    let attr = |mn: &str| {
        let field = stroke.fields.iter().find(|f| f.match_name == mn).unwrap();
        bae_model::effect::param_attr(field.id)
    };
    let size = [(2.0, Value::Float(3.0)), (3.0, Value::Float(10.0))];
    assert_eq!(fx.keys(&styles, &attr("frameFX/size")), size);
    let opacity = fx.expression(&styles, &attr("frameFX/opacity"));
    assert_eq!(opacity.as_deref(), Some("50 + 50 * Math.sin(time)"));
    let Some(Value::Color([r, g, b, a])) = fx.value(&styles, &attr("frameFX/color")) else {
        panic!("no color")
    };
    assert!(r == 0.0 && (g - 0.6).abs() < 1e-6 && (b - 0.3).abs() < 1e-6 && a == 1.0);
}
