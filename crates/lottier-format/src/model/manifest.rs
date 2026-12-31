//! A dotLottie archive's `manifest.json` (<https://dotlottie.io/spec/>, versions 1 and 2).

use alloc::string::String;
use alloc::vec::Vec;

/// What `manifest.json` says. Only the parts that pick an animation or describe how to play it
/// are kept; themes and state machines (version 2) come after v1 (planning.md M9).
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct Manifest {
    /// `version`: `"1"` (also written `"1.0"`) or `"2"`; `None` if missing.
    pub version: Option<String>,
    /// `generator`.
    pub generator: Option<String>,
    /// `author` (version 1).
    pub author: Option<String>,
    /// `animations`, in manifest order.
    pub animations: Vec<ManifestAnimation>,
    /// The animation to play first: `activeAnimationId` (version 1) or `initial.animation`
    /// (version 2), as written; it may name no animation.
    pub initial: Option<String>,
}

impl Manifest {
    /// The archive's format version as a number: 2 for a version starting with `2`, else 1.
    pub fn major_version(&self) -> u32 {
        match self.version.as_deref() {
            Some(v) if v.trim_start().starts_with('2') => 2,
            _ => 1,
        }
    }
}

/// One entry of the manifest's `animations`. The playback fields are those of version 1;
/// Lottier keeps them for the caller but does not act on them.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct ManifestAnimation {
    /// `id`: the animation file is `animations/<id>.json` (version 1) or `a/<id>.json`
    /// (version 2).
    pub id: String,
    /// `speed`.
    pub speed: Option<f32>,
    /// `loop`.
    pub looping: Option<Loop>,
    /// `direction`: 1 forwards, -1 backwards.
    pub direction: Option<f32>,
    /// `autoplay`.
    pub autoplay: Option<bool>,
    /// `playMode`: `"normal"` or `"bounce"`.
    pub play_mode: Option<String>,
}

/// A manifest animation's `loop`: a boolean or a number of loops.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Loop {
    /// `false`: play once.
    Off,
    /// `true`: loop forever.
    Forever,
    /// A number: loop that many times.
    Times(u32),
}
