//! The gauge house binary. It reads `autumn.toml` from its work directory.

#[autumn_web::main]
async fn main() {
    Box::pin(watershed_ridealong::gauge_house::app().run()).await;
}
