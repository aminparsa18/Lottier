//! Assets: precompositions, images, sounds and data sources.

use alloc::string::String;
use alloc::vec::Vec;

use super::{LayerRange, Name};

/// An entry of `assets`.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Asset {
    /// `id`: what layers' `refId` refers to.
    pub id: String,
    /// `nm`.
    pub name: Option<Name>,
    /// What the asset is.
    pub kind: AssetKind,
}

/// The kinds of asset.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum AssetKind {
    /// An asset with `layers`: a composition that precomp layers draw.
    Precomp {
        /// The layers, in file order (top first).
        layers: LayerRange,
        /// `fr`: frame rate, if it differs from the root.
        frame_rate: Option<f32>,
    },
    /// An image.
    Image {
        /// `w`.
        width: f32,
        /// `h`.
        height: f32,
        /// Where the bytes are.
        source: AssetSource,
        /// `pr`: how the image fits `width` x `height`, as SVG's `preserveAspectRatio`
        /// (`xMidYMid meet` when missing).
        fit: Option<String>,
    },
    /// A sound, used by audio layers.
    Sound {
        /// Where the bytes are.
        source: AssetSource,
    },
    /// A data source (`t: 3`), used by data layers.
    DataSource {
        /// Where the data is.
        source: AssetSource,
    },
}

/// Where an asset's bytes come from. External files are recorded, never loaded.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum AssetSource {
    /// A `data:` URL in `p`, decoded.
    Embedded {
        /// The media type, such as `image/png` (may be empty).
        mime: String,
        /// The decoded bytes.
        data: Vec<u8>,
    },
    /// A file outside the animation: `u` is the directory, `p` the file name.
    External {
        /// `u`.
        dir: String,
        /// `p`.
        file: String,
    },
    /// The asset has no usable source (a warning says why).
    Missing,
}
