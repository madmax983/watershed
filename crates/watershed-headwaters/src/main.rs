//! `watershed-headwaters`: the Act 1 pages and the story gallery.

#[autumn_web::main]
async fn main() {
    Box::pin(watershed_headwaters::app().run()).await;
}
