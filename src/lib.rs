//! zigzag: SVG → embroidery (the engine under ZigZag).
//!
//! Pipeline: [`svg`] import → [`design::plan`] (stitch generation + ordering)
//! → [`formats`] writers (PES, DST, PEN, preview) → optional upload to a
//! Brother Skitch over Bluetooth ([`machine`], `ble` feature).

// Keep the public API shared by the studio, examples and web builds.
pub use zigzag_core::*;

#[cfg(feature = "editor")]
pub use zigzag_editor::editor;

#[cfg(any(feature = "matte", feature = "gui-gl"))]
pub use zigzag_matte as matte;

#[cfg(all(test, feature = "matte"))]
#[test]
fn matte_feature_exposes_the_model_runner() {
    use matte::{MODELS, Matte, Model, model, threads};

    let _: [&Model; 4] = MODELS;
    let _: fn(&Matte, &trace::Image) -> anyhow::Result<Vec<u8>> = Matte::mask;
    assert_eq!(model(matte::DEFAULT.id), Some(matte::DEFAULT));
    assert!(threads() > 0);
}
