//! The edge capsule: `autumn build` compiles it for `wasm32-wasip1`.

fn main() {
    autumn_edge::serve(watershed_estuary::edge_routes());
}
