//! "Import from After Effects" templates in the interface: the adapter over the
//! headless parser in `bae-render-templates`. Reading AE's values, the conversion
//! and the writes to the template store live there; adding to and taking away
//! from the app's resources stay here, where the existing entry points use them.

use std::ops::Deref;
use std::sync::Arc;

use bae_app::Resources;
use bae_prefs::ae::Values;

use super::templates::error_text;
use super::*;

pub use bae_render_templates::Added;

/// The user's templates of an After Effects.
#[derive(Clone, Debug, Default)]
pub struct AeTemplates(bae_render_templates::AeTemplates);

impl Deref for AeTemplates {
    type Target = bae_render_templates::AeTemplates;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl AeTemplates {
    /// The templates in `values` that are not AE's own.
    pub fn read(values: &Values) -> Self {
        Self(bae_render_templates::AeTemplates::read(values))
    }

    /// Adds them to the user's; one with a name that is taken gets another.
    pub fn add(&self, resources: &Resources) -> Result<Added, String> {
        let store = store(resources)?;
        self.0.add(&store).map_err(error_text)
    }
}

/// Takes the templates `added` away again.
pub fn take_away(added: &Added, resources: &Resources) -> Result<(), String> {
    let store = store(resources)?;
    bae_render_templates::take_away(added, &store).map_err(error_text)
}

fn store(resources: &Resources) -> Result<Arc<Store>, String> {
    let store = resources.get::<Arc<Store>>().cloned();
    let store = store.ok_or_else(|| tr("Please wait.").to_owned())?;
    store.load();
    Ok(store)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render_queue::templates::Render;
    use bae_render::LayerSwitchUse;

    fn draft() -> Render {
        Render {
            span: Span::WorkArea,
            resolution: QueueResolution::Half,
            proxy_use: ProxyUse::Current,
            motion_blur: SwitchUse::Off,
            frame_blending: SwitchUse::Off,
            layers: LayerSwitchUse::DRAFT,
            frame_rate: None,
            skip_existing: false,
        }
    }

    /// The interface entry point still adds to and takes away from the app's
    /// store resource through `Resources`, and names a taken template another
    /// name as before.
    #[test]
    fn resources_entry_adds_and_takes_away_templates() {
        let store = Arc::new(Store::new(None));
        let mut resources = Resources::default();
        resources.insert(store.clone());
        let mut inner = bae_render_templates::AeTemplates::default();
        inner.render.insert("Review".into(), draft());
        let all = AeTemplates(inner);
        let first = all.add(&resources).unwrap();
        let second = all.add(&resources).unwrap();
        assert_eq!(first.render, ["Review"]);
        assert_eq!(second.render, ["Review 2"]);
        take_away(&second, &resources).unwrap();
        let library = store.snapshot().unwrap();
        assert_eq!(library.render.keys().collect::<Vec<_>>(), ["Review"]);
        take_away(&first, &resources).unwrap();
        assert!(store.snapshot().unwrap().render.is_empty());
        // The old public paths (`left`, `names`, `is_empty`) still resolve.
        assert!(all.left.is_empty());
        assert!(!all.is_empty());
        assert_eq!(all.names(), [vec!["Review"], Vec::<&str>::new()]);
    }

    /// A missing store resource is still reported in the interface's words.
    #[test]
    fn missing_store_resource_is_told_in_the_interface_language() {
        let all = AeTemplates::default();
        let error = all.add(&Resources::default()).unwrap_err();
        assert_eq!(error, tr("Please wait."));
        assert_eq!(
            take_away(&Added::default(), &Resources::default()).unwrap_err(),
            tr("Please wait.")
        );
    }
}
