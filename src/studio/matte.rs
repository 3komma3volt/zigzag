//! Adapted from MJLHThomassen's contribution in PR #115.
//! A picture's subject found by a model run on this computer: the
//! picture isn't sent anywhere. There's a choice of models ([`MODELS`]),
//! as in papermini: each fetched once when it's first wanted, and run by
//! tract, in Rust. They differ in how fast they are, how well they find
//! a subject's edges, and their licences; so a model's run once a
//! picture, and what it finds kept.

#![cfg(feature = "catalog")]

use anyhow::Result;
use std::path::Path;

#[cfg(feature = "matte")]
#[path = "matte/run.rs"]
mod run;
#[cfg(feature = "matte")]
pub use run::{Matte, threads};

/// How a model's output becomes 0 (background) to 1 (subject).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Post {
    /// Logits: a sigmoid (BiRefNet).
    Sigmoid,
    /// Stretched so its least is 0 and its most 1 (U²-Net).
    MinMax,
}

/// A model that finds a picture's subject: what it is, where it's
/// fetched from, and how it's run.
#[derive(Debug, PartialEq)]
pub struct Model {
    /// What it's known by in the settings.
    pub id: &'static str,
    pub title: &'static str,
    /// How fast it is, and how good, in a few words.
    pub about: &'static str,
    /// (Each of them may be used for work that's sold.)
    pub licence: &'static str,
    /// Its home page, licence and all.
    pub page: &'static str,
    /// Where it's fetched from.
    pub url: &'static str,
    /// What it's kept as, and how big it is (bytes): a file of another
    /// size isn't it.
    pub file: &'static str,
    pub bytes: u64,
    pub sha256: &'static str,
    /// The size it sees a picture at, square.
    pub size: usize,
    /// Each channel (0–1) as it was trained on: less `mean`, over `std`.
    pub mean: [f32; 3],
    pub std: [f32; 3],
    pub post: Post,
}

/// ImageNet's mean and spread, per channel.
const IMAGENET_MEAN: [f32; 3] = [0.485, 0.456, 0.406];
const IMAGENET_STD: [f32; 3] = [0.229, 0.224, 0.225];

/// One of U²-Net's family (Apache 2.0), as rembg runs it: 320 pixels
/// square, ImageNet's colors, stretched.
const fn u2(
    id: &'static str,
    title: &'static str,
    about: &'static str,
    file: &'static str,
    url: &'static str,
    bytes: u64,
    sha256: &'static str,
) -> Model {
    Model {
        id,
        title,
        about,
        licence: "Apache 2.0",
        page: "https://github.com/xuebinqin/U-2-Net",
        url,
        file,
        bytes,
        sha256,
        size: 320,
        mean: IMAGENET_MEAN,
        std: IMAGENET_STD,
        post: Post::MinMax,
    }
}

/// U²-Netp: tiny and quick, rougher at the edges.
pub const U2NETP: Model = u2(
    "u2netp",
    "U²-Netp",
    "Tiny and fast; rougher edges.",
    "u2netp.onnx",
    concat!(
        "https://github.com/danielgatis/rembg/releases/download/v0.0.0/",
        "u2netp.onnx"
    ),
    4_574_861,
    "309c8469258dda742793dce0ebea8e6dd393174f89934733ecc8b14c76f4ddd8",
);

/// U²-Net, whole.
pub const U2NET: Model = u2(
    "u2net",
    "U²-Net",
    "The full U²-Net: smoother edges than U²-Netp.",
    "u2net.onnx",
    concat!(
        "https://github.com/danielgatis/rembg/releases/download/v0.0.0/",
        "u2net.onnx"
    ),
    175_997_641,
    "8d10d2f3bb75ae3b6d527c77944fc5e7dcd94b29809d47a739a7a728a912b491",
);

/// IS-Net (DIS, Apache 2.0): sharper than U²-Net, 1024 pixels square.
pub const ISNET: Model = Model {
    id: "isnet-general-use",
    title: "IS-Net",
    about: "Sharper edges than U²-Net; slower.",
    licence: "Apache 2.0",
    page: "https://github.com/xuebinqin/DIS",
    url: concat!(
        "https://github.com/danielgatis/rembg/releases/download/v0.0.0/",
        "isnet-general-use.onnx"
    ),
    file: "isnet-general-use.onnx",
    bytes: 178_648_008,
    sha256: "60920e99c45464f2ba57bee2ad08c919a52bbf852739e96947fbb4358c0d964a",
    size: 1024,
    mean: [0.5; 3],
    std: [1.0; 3],
    post: Post::MinMax,
};
/// BiRefNet lite (MIT): the best edges, hair and fine detail too; slow.
pub const BIREFNET_LITE: Model = Model {
    id: "birefnet-lite",
    title: "BiRefNet lite",
    about: "The sharpest edges and fine detail; the slowest.",
    licence: "MIT",
    page: "https://github.com/ZhengPeng7/BiRefNet",
    url: "https://github.com/ZhengPeng7/BiRefNet/releases/download/v1/BiRefNet-general-bb_swin_v1_tiny-epoch_232.onnx",
    file: "birefnet-lite.onnx",
    bytes: 224_005_088,
    sha256: "5600024376f572a557870a5eb0afb1e5961636bef4e1e22132025467d0f03333",
    size: 1024,
    mean: IMAGENET_MEAN,
    std: IMAGENET_STD,
    post: Post::Sigmoid,
};

/// The models to choose from, quickest first.
/// (Not Silueta, a U²-Net made a quarter the size: tract runs it ten times
/// as slowly as U²-Net, 11 s a picture to U²-Net's 1 s.)
pub const MODELS: [&Model; 4] = [&U2NETP, &U2NET, &ISNET, &BIREFNET_LITE];

/// The one chosen when none has been.
pub const DEFAULT: &Model = &U2NETP;

/// The model known as `id`.
pub fn model(id: &str) -> Option<&'static Model> {
    MODELS.iter().copied().find(|m| m.id == id)
}

impl Model {
    pub fn verify(&self, path: &Path) -> Result<()> {
        use sha2::{Digest, Sha256};
        let mut file = std::fs::File::open(path)?;
        anyhow::ensure!(
            file.metadata()?.len() == self.bytes,
            "Incomplete {} download",
            self.title
        );
        let mut hash = Sha256::new();
        std::io::copy(&mut file, &mut hash)?;
        anyhow::ensure!(
            format!("{:x}", hash.finalize()) == self.sha256,
            "Invalid {} checksum",
            self.title
        );
        Ok(())
    }
}

/// What `Matte::mask_unless` says when it's stopped.
pub const STOPPED: &str = "stopped";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_model_is_found_by_its_id_and_kept_in_a_file_of_its_own() {
        for m in MODELS {
            assert_eq!(model(m.id), Some(m));
        }
        let files: std::collections::HashSet<_> = MODELS.iter().map(|m| m.file).collect();
        assert_eq!(files.len(), MODELS.len());
        assert_eq!(model("nothing"), None);
    }
}
