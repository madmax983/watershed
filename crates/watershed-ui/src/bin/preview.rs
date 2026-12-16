//! The fixture preview: `cargo run -p watershed-ui --features preview --bin watershed-ui-preview`.
fn main() -> std::io::Result<()> {
    autumn_ui::preview::run(watershed_ui::catalogue())
}
