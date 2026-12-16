//! Watershed headwaters: the Act 1 app.
//!
//! It serves the station and reading pages with schema.org data, and the
//! story gallery of the `watershed-ui` catalogue at `/_stories` when
//! `[stories] enabled = true`.

pub mod pages;

use autumn_web::app::AppBuilder;
use autumn_web::stories::StoryGallery;

/// The gallery: every fixture of the catalogue, as `ui-<id>`.
#[must_use]
pub fn gallery() -> StoryGallery {
    StoryGallery::new().catalogue(watershed_ui::catalogue())
}

/// Build the app. Autumn reads its config at `run()`.
#[must_use]
pub fn app() -> AppBuilder {
    autumn_web::app()
        .with_story_gallery(gallery())
        .routes(pages::routes())
}
