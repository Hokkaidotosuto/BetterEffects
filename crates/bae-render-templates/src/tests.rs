use std::path::Path;
use std::sync::Arc;

use bae_model::{FrameRate, PrimPath, Time, TimeRange};
use bae_motion::query::CompInfo;
use bae_platform::SettingsFile;
use bae_platform::settings::LoadStatus;
use bae_render::{ExportFormat, LayerSwitchUse, ProxyUse, SwitchUse};
use bae_render_queue::{
    Channels, DEFAULT_BIT_RATE_MBPS, QueueResolution, RenderQueue, SharedRenderQueue, Span,
};

use super::*;

fn comp_info(path: &str, name: &str) -> CompInfo {
    CompInfo {
        path: PrimPath::new(path).unwrap(),
        name: name.into(),
        width: 40,
        height: 24,
        pixel_aspect: 1.0,
        frame_rate: FrameRate::FPS_30,
        duration: Time::ONE_SECOND,
        // Frames 3–8: the work area's end is exclusive.
        work_area: TimeRange::new(
            FrameRate::FPS_30.frame_to_time(3),
            FrameRate::FPS_30.frame_to_time(9),
        ),
        bg_color: [0.0, 0.0, 0.0, 1.0],
        display_start: Time::ZERO,
    }
}

/// Templates saved by the previous version are kept, not reset.
#[test]
fn version_1_templates_load() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("render-templates.json");
    std::fs::write(
        &file,
        r#"{"kind":"render-queue-templates","version":1,"data":{
            "render":{"Half":{"Custom":[0,352800000]}},
            "outputs":{"Mov":{"format":"prores","alpha":false,"mbps":20.0}},
            "names":{},"default_name":null}}"#,
    )
    .unwrap();
    let loaded = SettingsFile::<Library>::new(&file).load();
    assert_eq!(loaded.status, LoadStatus::Migrated { from: 1 });
    let render = &loaded.value.render["Half"];
    assert_eq!(render.span, Span::Custom(Time(0), Time(352_800_000)));
    assert_eq!(render.resolution, QueueResolution::Full);
    assert!(loaded.value.outputs["Mov"].pcm_audio);
}

/// Bitrate Encoding is part of an output module template; templates
/// saved before it are VBR, 1 pass.
#[test]
fn output_templates_keep_the_bitrate_encoding() {
    let module = |constant| {
        let mut module =
            QueueOutput::new(ExportFormat::H264, "/r/x.mp4".into(), Default::default());
        module.constant_bit_rate = constant;
        module
    };
    let saved = serde_json::to_string(&Output::capture(&module(true))).unwrap();
    let constant: Output = serde_json::from_str(&saved).unwrap();
    assert!(constant.matches(&module(true)) && !constant.matches(&module(false)));
    let mut applied = module(false);
    constant.apply(&mut applied);
    assert!(applied.constant_bit_rate);
    let old: Output =
        serde_json::from_str(r#"{"format":"h264","alpha":false,"mbps":15.0}"#).unwrap();
    assert!(old.matches(&module(false)) && !old.matches(&module(true)));
    old.apply(&mut applied);
    assert!(!applied.constant_bit_rate);
}

#[test]
fn user_templates_round_trip_and_apply_to_another_composition() {
    let source = comp_info("/comps/a", "A");
    let mut target = comp_info("/comps/b", "B");
    target.frame_rate = FrameRate::FPS_24;
    target.work_area = bae_model::TimeRange::new(Time::ZERO, Time::ONE_SECOND);
    let mut queue = RenderQueue::default();
    let id = queue.add(&source, Path::new("output"));
    let item = queue.item_mut(id).unwrap();
    assert_eq!(item.time_span().range(&target), (0, 23));
    item.start = 0;
    item.end = 14;
    item.resolution = QueueResolution::Third;
    let custom = Render::capture(item);
    item.outputs[0].set_format(ExportFormat::Tiff);
    item.outputs[0].channels = Channels::RgbAlpha;
    let mut lib = Library::default();
    lib.render.insert("半秒".into(), custom);
    lib.outputs
        .insert("带透明".into(), Output::capture(&item.outputs[0]));
    let restored: Library = serde_json::from_value(serde_json::to_value(lib).unwrap()).unwrap();
    item.resolution = QueueResolution::Full;
    restored.render["半秒"].apply(item, &target);
    assert_eq!((item.start, item.end), (0, 11));
    assert_eq!(item.resolution, QueueResolution::Third);
    assert_eq!(
        restored.outputs["带透明"].settings().unwrap(),
        (
            ExportFormat::Tiff,
            Channels::RgbAlpha,
            DEFAULT_BIT_RATE_MBPS
        )
    );
}

/// A file of something else is refused with a typed error, and left where it is.
#[test]
fn library_read_errors_are_typed() {
    let dir = tempfile::tempdir().unwrap();
    let other = dir.path().join("other.json");
    std::fs::write(&other, "{\"kind\": \"bae-preferences\"}").unwrap();
    assert_eq!(
        Library::read(&other).unwrap_err(),
        TemplateError::NotTemplates(other.display().to_string())
    );
    assert!(other.exists(), "it stays where it is");
    let missing = dir.path().join("missing.json");
    assert!(matches!(
        Library::read(&missing),
        Err(TemplateError::Settings(_))
    ));
    assert_eq!(
        TemplateError::NotReady.to_string(),
        "the render templates are not loaded yet"
    );
}

/// The store does not answer before it is loaded, then persists through a restart.
#[test]
fn store_persists_templates_defaults_and_file_name_templates() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("render-queue-templates.json");
    let store = Arc::new(Store::new(Some(file)));
    assert!(store.snapshot().is_none());
    assert_eq!(
        store
            .save("Mine", &Template::Filename("[compName]".into()))
            .unwrap_err(),
        TemplateError::NotReady
    );
    // Replacing the whole library does not need a load first.
    store.replace(Library::default()).unwrap();
    assert!(store.snapshot().is_some());

    let memory = Store::new(None);
    memory.load();
    memory
        .save("Mine", &Template::Filename("[compName].[extension]".into()))
        .unwrap();
    memory
        .save(
            "",
            &Template::DefaultFilename("[projectName].[extension]".into()),
        )
        .unwrap();
    let library = Library {
        render: [(
            "Mine".to_owned(),
            Render {
                span: Span::WorkArea,
                resolution: QueueResolution::Quarter,
                proxy_use: ProxyUse::None,
                motion_blur: SwitchUse::Off,
                frame_blending: SwitchUse::Off,
                layers: LayerSwitchUse::DRAFT,
                frame_rate: None,
                skip_existing: true,
            },
        )]
        .into_iter()
        .collect(),
        render_defaults: [(Purpose::Movie, "Mine".to_owned())].into_iter().collect(),
        output_defaults: [(Purpose::Movie, "Lossless".to_owned())]
            .into_iter()
            .collect(),
        names: [("Mine".to_owned(), "[compName].[extension]".to_owned())]
            .into_iter()
            .collect(),
        default_name: Some("[projectName].[extension]".into()),
        ..Library::default()
    };
    memory.replace(library.clone()).unwrap();
    let snapshot = memory.snapshot().unwrap();
    assert_eq!(snapshot.names["Mine"], "[compName].[extension]");
    assert_eq!(
        snapshot.default_name.as_deref(),
        Some("[projectName].[extension]")
    );
    memory
        .save("", &Template::DefaultFilename("[projectName].mov".into()))
        .unwrap();
    assert_eq!(
        memory.snapshot().unwrap().default_name.as_deref(),
        Some("[projectName].mov")
    );
    drop(memory);

    // Another start of the app reads the same library back.
    let saved = dir.path().join("saved.json");
    let writer = Store::new(Some(saved.clone()));
    writer.replace(library.clone()).unwrap();
    drop(writer);
    let reloaded = Arc::new(Store::new(Some(saved)));
    assert!(reloaded.snapshot().is_none());
    reloaded.load();
    let snapshot = reloaded.snapshot().unwrap();
    assert_eq!(snapshot.render.len(), 1);
    assert_eq!(snapshot.render_defaults[&Purpose::Movie], "Mine");
    assert_eq!(snapshot.output_defaults[&Purpose::Movie], "Lossless");
    assert_eq!(snapshot.names["Mine"], library.names["Mine"]);
    assert_eq!(snapshot.default_name, library.default_name);
}

/// The headless store is a `QueueTemplates`: chosen defaults reach new items.
#[test]
fn store_templates_drive_a_new_queue_item() {
    let store = Arc::new(Store::new(None));
    store
        .replace(Library {
            render: [(
                "Mine".to_owned(),
                Render {
                    span: Span::WorkArea,
                    resolution: QueueResolution::Quarter,
                    proxy_use: ProxyUse::None,
                    motion_blur: SwitchUse::Off,
                    frame_blending: SwitchUse::Off,
                    layers: LayerSwitchUse::DRAFT,
                    frame_rate: None,
                    skip_existing: true,
                },
            )]
            .into_iter()
            .collect(),
            render_defaults: [(Purpose::Movie, "Mine".to_owned())].into_iter().collect(),
            output_defaults: [(Purpose::Movie, "Lossless".to_owned())]
                .into_iter()
                .collect(),
            ..Library::default()
        })
        .unwrap();
    let comp = comp_info("/comps/a", "A");
    let queue = SharedRenderQueue::default();
    queue.use_templates(&store);
    let mut queue = queue.lock();
    assert_eq!(
        queue.format_for(Purpose::Movie),
        ExportFormat::QuickTimeAnimation
    );
    let id = queue.add(&comp, Path::new("output"));
    let item = queue.item_mut(id).unwrap();
    assert_eq!(item.resolution, QueueResolution::Quarter);
    assert_eq!(item.motion_blur, SwitchUse::Off);
    assert_eq!(item.layers, LayerSwitchUse::DRAFT);
    assert!(item.skip_existing);
    assert_eq!(item.render_template.as_deref(), Some("Mine"));
    assert_eq!(item.outputs[0].format, ExportFormat::QuickTimeAnimation);
}

/// Renaming and forgetting a user template keeps the defaults that named it.
#[test]
fn library_rename_and_forget_follow_defaults() {
    let mut library = Library::default();
    library.render.insert(
        "Old".into(),
        Render {
            span: Span::WorkArea,
            resolution: QueueResolution::Half,
            proxy_use: ProxyUse::None,
            motion_blur: SwitchUse::Off,
            frame_blending: SwitchUse::Off,
            layers: LayerSwitchUse::DRAFT,
            frame_rate: None,
            skip_existing: false,
        },
    );
    library.render_defaults.insert(Purpose::Movie, "Old".into());
    library
        .render_defaults
        .insert(Purpose::Frame, "Kept".into());
    library.names.insert("Pattern".into(), "[compName]".into());
    let all = library.clone();
    library.rename(false, "Old", "New");
    assert!(!library.render.contains_key("Old") && library.render.contains_key("New"));
    assert_eq!(library.render_defaults[&Purpose::Movie], "New");
    assert_eq!(library.render_defaults[&Purpose::Frame], "Kept");
    library.forget(false, "New");
    assert!(!library.render.contains_key("New"));
    assert!(!library.render_defaults.contains_key(&Purpose::Movie));
    assert_eq!(library.render_defaults[&Purpose::Frame], "Kept");
    // The other kind is untouched, and `only` splits them for Save All.
    let output_only = all.only(true);
    assert!(output_only.render.is_empty() && output_only.names.is_empty());
    let render_only = all.only(false);
    assert!(render_only.render.contains_key("Old"));
    assert_eq!(render_only.render_defaults[&Purpose::Movie], "Old");
    assert!(render_only.names.is_empty());
    let mut merged = Library::default();
    merged.take_in(all);
    assert!(merged.render.contains_key("Old"));
    assert_eq!(merged.render_defaults[&Purpose::Movie], "Old");
    // `take_in` takes the templates and their defaults, not file name templates.
    assert!(merged.names.is_empty());
}

/// Hidden templates that only scripts see are a PNG sequence with alpha.
#[test]
fn hidden_templates_are_png_with_their_bits_and_color() {
    let mut module = QueueOutput::new(ExportFormat::H264, "x".into(), Default::default());
    assert!(apply_output(&mut module, None, "_HIDDEN X-Factor 16"));
    assert_eq!(module.format, ExportFormat::Png);
    assert_eq!(
        (module.channels, module.bits, module.straight),
        (Channels::RgbAlpha, 16, true)
    );
    assert!(apply_output(&mut module, None, "_HIDDEN X-Factor 8 Premul"));
    assert_eq!((module.bits, module.straight), (8, false));
    assert!(!apply_output(&mut module, None, "_HIDDEN Nope"));
    let names = output_names(None, &|_| true, &|s| s);
    assert_eq!(names.iter().filter(|n| n.starts_with("_HIDDEN")).count(), 4);
}

/// Built-in templates are matched by their translated names too (AE names
/// its own in the interface language); display names come from the caller.
#[test]
fn built_in_templates_apply_by_translated_names() {
    bae_i18n::register(&[("Best Settings", "最佳设置"), ("Lossless", "无损")]);
    let _guard = Language(bae_i18n::lang());
    bae_i18n::set_lang(bae_i18n::Lang::Zh);
    let comp = comp_info("/comps/a", "A");
    let mut queue = RenderQueue::default();
    let id = queue.add(&comp, Path::new("output"));
    let item = queue.item_mut(id).unwrap();
    assert!(is_built_in("最佳设置", false));
    assert!(is_built_in("无损", true));
    assert!(apply_render(item, &comp, None, "最佳设置"));
    assert_eq!(item.resolution, QueueResolution::Full);
    assert!(apply_output(&mut item.outputs[0], None, "无损"));
    assert_eq!(item.outputs[0].format, ExportFormat::QuickTimeAnimation);
    assert_eq!(
        output_format(None, "无损"),
        Some(ExportFormat::QuickTimeAnimation)
    );
    // The display translator is the caller's: identity gives English names.
    let english = render_names(None, &|s| s);
    assert!(english.contains(&"Best Settings"));
    let translated = render_names(None, &|s| {
        if s == "Best Settings" {
            "最佳设置"
        } else {
            s
        }
    });
    assert!(translated.contains(&"最佳设置"));
    assert_eq!(
        render_name(item, &Render::capture(item), None, &|s| s),
        Some("Best Settings")
    );
}

struct Language(bae_i18n::Lang);

impl Drop for Language {
    fn drop(&mut self) {
        bae_i18n::set_lang(self.0);
    }
}
