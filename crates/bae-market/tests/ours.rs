//! What we put into the market ourselves (`plugins/market`): complete, in both languages, and
//! listed as it is.

use std::path::{Path, PathBuf};

use bae_market::{Level, Store};
use bae_platform::AppDirs;

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn our_own_plug_ins_are_complete() {
    let root = tempfile::tempdir().unwrap();
    let store = Store::new(&AppDirs::under_root(root.path()));
    let folder = repository().join("plugins/market");
    let mut names = std::collections::BTreeSet::new();
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if !path.is_dir() {
            continue;
        }
        let shown = path.file_name().unwrap().to_string_lossy().into_owned();
        let staged = store.stage(&path);
        let staged = staged.unwrap_or_else(|e| panic!("{shown}: {}", e.sentence()));
        staged
            .fits()
            .unwrap_or_else(|e| panic!("{shown}: {}", e.sentence()));
        let (manifest, zh) = (staged.manifest(), &staged.package.locale);
        assert_eq!(manifest.plugin.id, format!("org.bae.{shown}"));
        assert!(staged.level() != Level::Native);
        assert!(
            staged.package.warnings.is_empty(),
            "{shown}: {:?}",
            staged.package.warnings
        );
        let market = manifest.market.as_ref().expect(&shown);
        for (text, path) in [
            (&manifest.plugin.name, ["plugin", "name"]),
            (&manifest.plugin.description, ["plugin", "description"]),
            (&market.about, ["market", "about"]),
            (&market.changes, ["market", "changes"]),
        ] {
            assert!(!text.is_empty(), "{shown}: {path:?}");
            assert!(
                zh.get(&path).is_some_and(|zh| zh != text),
                "{shown}: {path:?} in Chinese"
            );
        }
        assert!(
            market.cover.is_some() && !zh.list(&["market", "tags"]).is_empty(),
            "{shown}"
        );
        // Every name the interface shows, too.
        let words = zh.words(manifest);
        let named = |en: &str| words.iter().any(|(e, _)| e == en);
        let effects = manifest.effects.iter().flat_map(|e| {
            let choices = e.params.iter().flat_map(|p| p.choices.iter().flatten());
            let params = e.params.iter().map(|p| &p.name);
            std::iter::once(&e.name).chain(params).chain(choices)
        });
        let files = manifest
            .presets
            .iter()
            .chain(&manifest.templates)
            .map(|f| &f.name);
        for name in effects.chain(files) {
            assert!(named(name), "{shown}: “{name}” has no Chinese");
        }
        for command in &manifest.commands {
            assert!(
                zh.get(&["command", &command.id, "name"]).is_some(),
                "{shown}: {}",
                command.id
            );
        }
        assert!(
            names.insert(manifest.plugin.name.clone()),
            "{shown}: its name is taken"
        );
    }
    assert!(names.len() >= 10);
}
