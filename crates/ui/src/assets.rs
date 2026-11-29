use std::borrow::Cow;

use gpui_kit::{AssetSource, Result, SharedString};

/// Jnana's own icons layered over GPUI Kit's default icon set.
pub struct JnanaAssets;

const OWN: &[(&str, &[u8])] = &[
    ("icons/jnana-mark.svg", include_bytes!("../assets/icons/jnana-mark.svg")),
    ("icons/table.svg", include_bytes!("../assets/icons/table.svg")),
    ("icons/view.svg", include_bytes!("../assets/icons/eye-table.svg")),
    ("icons/key-round.svg", include_bytes!("../assets/icons/key-round.svg")),
];

impl AssetSource for JnanaAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some((_, bytes)) = OWN.iter().find(|(p, _)| *p == path) {
            return Ok(Some(Cow::Borrowed(bytes)));
        }
        gpui_kit::assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut all = gpui_kit::assets::Assets.list(path)?;
        all.extend(OWN.iter().filter(|(p, _)| p.starts_with(path)).map(|(p, _)| SharedString::from(*p)));
        Ok(all)
    }
}
