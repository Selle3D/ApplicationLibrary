use std::collections::HashMap;
use std::path::Path;

use applib_icons::Format;
use applib_types::relpath::relative_path_problem;
use applib_types::{App, Hit, Media, Role};
use base64::Engine;

use crate::{Program, Result};

/// A picture as an address a page can show.
fn address(bytes: &[u8]) -> Option<String> {
    let mime = Format::of(bytes)?.mime();
    let data = base64::engine::general_purpose::STANDARD.encode(bytes);
    Some(format!("data:{mime};base64,{data}"))
}

/// The picture of something a search found, as [`Program::icons`] gives it.
pub fn hit_icon(hit: &Hit) -> Option<String> {
    let sources = crate::sources();
    let bytes = crate::pick(&sources, hit.source).ok()?.hit_icon(hit)?;
    address(&applib_icons::tidy(bytes)?)
}

impl Program {
    /// Keeps a picture of the application: the one its source publishes, or else the one in
    /// its installer. `dir` holds the files of `media`. Without one it is still an
    /// application, so nothing here fails.
    pub(crate) fn find_icon(&self, app: &App, media: &Media, dir: &Path) {
        let published = self
            .source(app.source)
            .ok()
            .and_then(|s| s.icon(dir))
            .and_then(applib_icons::tidy);
        let icon = published.or_else(|| {
            media
                .files
                .iter()
                .filter(|f| f.role == Role::Installer && relative_path_problem(&f.path).is_none())
                .find_map(|f| applib_icons::read(&dir.join(&f.path), &media.name))
        });
        let _ = self.library.put_icon(app, &icon.unwrap_or_default());
    }

    /// Looks for the icon of an application kept since before there were icons.
    pub(crate) fn missing_icon(&self, app: &App) {
        if self.library.icon(app).is_none()
            && let Ok((versions, _)) = self.library.media(app)
            && let Some((dir, media)) = versions.first()
        {
            self.find_icon(app, media, dir);
        }
    }

    /// The icons, by [`App::key`], as addresses a page can show; not those in `known`.
    pub fn icons(&self, known: &[String]) -> Result<HashMap<String, String>> {
        let (apps, _) = self.library.apps()?;
        Ok(apps
            .iter()
            .filter(|a| !known.contains(&a.key()))
            .filter_map(|a| Some((a.key(), address(&self.library.icon(a)?)?)))
            .collect())
    }
}
