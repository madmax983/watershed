//! `estuary-origin`: the smallest origin for the edge routes.
//!
//! `autumn build` runs it once to read the asset map that the capsule bakes
//! in. The confluence is the real origin. This binary has an empty edge
//! store, so each station page shows the empty state.

#[cfg(not(target_arch = "wasm32"))]
#[autumn_web::main]
async fn main() {
    use std::sync::Arc;

    use autumn_web::edge::{EdgeKv, EmptyEdgeKv};
    use autumn_web::routes;
    use watershed_estuary::pages;

    let kv: Arc<dyn EdgeKv> = Arc::new(EmptyEdgeKv);
    Box::pin(
        autumn_web::app()
            .routes(routes![pages::station_page, pages::me_stations])
            .with_edge_kv(kv)
            .run(),
    )
    .await;
}

/// The capsule target builds the library only. This keeps the target whole.
#[cfg(target_arch = "wasm32")]
fn main() {}
