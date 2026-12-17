//! The fixture preview: `cargo run -p watershed-ui`. `autumn dev --ui` runs it.
#[cfg(not(target_arch = "wasm32"))]
fn main() -> std::io::Result<()> {
    autumn_ui::preview::run(watershed_ui::catalogue())
}

/// The preview needs `std::net`, so a wasm build has no preview.
#[cfg(target_arch = "wasm32")]
fn main() {}
