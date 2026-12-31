//! dotLottie archives (<https://dotlottie.io/spec/>, versions 1 and 2; planning.md M7.2, D43).

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use super::zip::{Archive, Entry};
use crate::error::Error;
use crate::model::{AssetKind, AssetSource, Composition, Container, Manifest, ManifestAnimation};
use crate::options::{Limit, LoadOptions};
use crate::report::{Feature, Warning, WarningKind};

/// Folders that hold animations: version 1, then version 2.
const ANIMATION_DIRS: [&str; 2] = ["animations/", "a/"];
/// Folders that hold images: version 1, then version 2.
const IMAGE_DIRS: [&str; 2] = ["images/", "i/"];

/// A dotLottie archive: its manifest, and the animations in it, each read on demand.
///
/// ```no_run
/// # fn main() -> Result<(), lottier_format::Error> {
/// let bytes = std::fs::read("anim.lottie").unwrap();
/// let archive = lottier_format::DotLottie::read(&bytes, &Default::default())?;
/// for a in &archive.manifest().animations {
///     let comp = archive.composition(&a.id)?;
///     println!("{}: {} frames", a.id, comp.frame_count());
/// }
/// # Ok(()) }
/// ```
#[derive(Clone, Debug)]
pub struct DotLottie<'a> {
    archive: Archive<'a>,
    manifest: Manifest,
    /// Warnings about the archive and its manifest, added to each composition's report.
    warnings: Vec<Warning>,
    options: LoadOptions,
}

impl<'a> DotLottie<'a> {
    /// Reads an archive's directory and its `manifest.json`. Animations are read by
    /// [`DotLottie::composition`]. An archive without a manifest lists the `.json` files in its
    /// animation folder instead, with a warning.
    pub fn read(input: &'a [u8], options: &LoadOptions) -> Result<Self, Error> {
        if input.len() > options.max_input_bytes {
            return Err(Error::LimitExceeded {
                limit: Limit::InputBytes,
                max: options.max_input_bytes as u64,
                offset: Some(options.max_input_bytes),
                path: String::new(),
            });
        }
        let archive = Archive::open(input, options)?;
        let mut warnings = Vec::new();
        let shifted = archive.shifted();
        let mut manifest = match archive.find("manifest.json") {
            Some(e) => {
                let mut budget = options.max_decompressed_bytes;
                let json = archive.read(e, &mut budget, options)?;
                let (m, w) = crate::parse::manifest::read_manifest(&json, options)
                    .map_err(|err| in_file("manifest.json", err))?;
                warnings = w;
                m
            }
            None => {
                push(&mut warnings, WarningKind::MissingManifest, String::new());
                Manifest::default()
            }
        };
        if shifted {
            push(&mut warnings, WarningKind::ShiftedArchive, String::new());
        }
        if manifest.animations.is_empty() {
            manifest.animations = listed_animations(&archive);
        }
        if manifest.animations.is_empty() {
            return Err(Error::Container {
                offset: 0,
                message: String::from("dotLottie archive has no animations"),
            });
        }
        if let Some(id) = &manifest.initial
            && !manifest.animations.iter().any(|a| &a.id == id)
        {
            let id = id.clone();
            push(&mut warnings, WarningKind::MissingInitialAnimation, id);
        }
        Ok(Self {
            archive,
            manifest,
            warnings,
            options: *options,
        })
    }

    /// The manifest (for an archive without one, its animations as found in the archive).
    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    /// The limits the archive was read with, which its compositions are read with too.
    pub fn options(&self) -> &LoadOptions {
        &self.options
    }

    /// The id of the animation to play first: the manifest's initial animation
    /// (`activeAnimationId` or `initial.animation`) if it names one, else the first listed.
    pub fn initial_id(&self) -> &str {
        let listed = |id: &str| self.manifest.animations.iter().any(|a| a.id == id);
        match &self.manifest.initial {
            Some(id) if listed(id) => id,
            _ => self
                .manifest
                .animations
                .first()
                .map_or("", |a| a.id.as_str()),
        }
    }

    /// Reads [`DotLottie::initial_id`]'s animation.
    pub fn initial(&self) -> Result<Composition, Error> {
        self.composition(self.initial_id())
    }

    /// Reads the animation `id`. Images it names in the archive become embedded images. Errors
    /// in its JSON have offsets into that JSON; everything read out of the archive for it counts
    /// against [`LoadOptions::max_decompressed_bytes`].
    pub fn composition(&self, id: &str) -> Result<Composition, Error> {
        let (name, entry) = self.animation_entry(id).ok_or_else(|| Error::Container {
            offset: 0,
            message: format!("animation `{id}` is not in the dotLottie archive"),
        })?;
        let mut budget = self.options.max_decompressed_bytes;
        let json = self.archive.read(entry, &mut budget, &self.options)?;
        let mut comp = crate::parse::parse_unbounded(&json, &self.options)
            .map_err(|err| in_file(&name, err))?;
        drop(json);
        comp.container = Container::DotLottie;
        for w in &self.warnings {
            for _ in 0..w.count {
                comp.report.warn(w.kind, || w.path.clone());
            }
        }
        self.resolve_images(&mut comp, &mut budget)?;
        Ok(comp)
    }

    /// The JSON of animation `id` as stored in the archive, decompressed (bounded by
    /// [`LoadOptions::max_decompressed_bytes`]), for tools that hand it to another player.
    pub fn animation_json(&self, id: &str) -> Result<Vec<u8>, Error> {
        let (_, entry) = self.animation_entry(id).ok_or_else(|| Error::Container {
            offset: 0,
            message: format!("animation `{id}` is not in the dotLottie archive"),
        })?;
        let mut budget = self.options.max_decompressed_bytes;
        self.archive.read(entry, &mut budget, &self.options)
    }

    /// The bytes of the archive file an image asset names (`u` and `p` as in the animation),
    /// found as [`DotLottie::composition`] finds it; `None` when the archive has no such file.
    pub fn image(&self, dir: &str, file: &str) -> Option<Result<Vec<u8>, Error>> {
        let entry = self.image_entry(dir, file)?;
        let mut budget = self.options.max_decompressed_bytes;
        Some(self.archive.read(entry, &mut budget, &self.options))
    }

    /// The archive entry of animation `id`, and its name.
    fn animation_entry(&self, id: &str) -> Option<(String, &Entry)> {
        let mut dirs = ANIMATION_DIRS;
        if self.manifest.major_version() == 2 {
            dirs.reverse();
        }
        dirs.iter().find_map(|dir| {
            let name = format!("{dir}{id}.json");
            self.archive.find(&name).map(|e| (name, e))
        })
    }

    /// Replaces every external image that names a file in the archive by its bytes.
    fn resolve_images(&self, comp: &mut Composition, budget: &mut usize) -> Result<(), Error> {
        let mut missing = None;
        let mut any_external = false;
        for (i, asset) in comp.assets.iter_mut().enumerate() {
            let AssetKind::Image { source, .. } = &mut asset.kind else {
                continue;
            };
            let AssetSource::External { dir, file } = source else {
                continue;
            };
            let Some(entry) = self.image_entry(dir, file) else {
                any_external = true;
                missing.get_or_insert(i);
                continue;
            };
            let mime = String::from(mime_of(file));
            let data = self.archive.read(entry, budget, &self.options)?;
            *source = AssetSource::Embedded { mime, data };
            comp.report.used.insert(Feature::EmbeddedImage);
        }
        if let Some(i) = missing {
            comp.report
                .warn(WarningKind::MissingArchiveImage, || format!("assets[{i}]"));
        }
        if !any_external {
            comp.report.used.remove(Feature::ExternalImage);
        }
        Ok(())
    }

    /// The archive entry an image asset names: `u` + `p` from the archive's root, else the
    /// file name in either image folder (lottie-web's `getAssetsPath` keeps only the name after
    /// `images/` when players give it an assets path, which dotLottie players do).
    fn image_entry(&self, dir: &str, file: &str) -> Option<&Entry> {
        let joined = format!("{dir}{file}");
        let joined = joined.trim_start_matches('/');
        let joined = joined.strip_prefix("./").unwrap_or(joined);
        let base = file.rsplit('/').next().unwrap_or(file);
        let candidates = [String::from(joined)]
            .into_iter()
            .chain(IMAGE_DIRS.iter().map(|d| format!("{d}{base}")));
        for name in candidates {
            if name.split('/').any(|part| part == "..") {
                continue;
            }
            if let Some(e) = self.archive.find(&name) {
                return Some(e);
            }
        }
        None
    }
}

/// The animations an archive without a usable manifest holds: the `.json` files directly in
/// its animation folders, in directory order.
fn listed_animations(archive: &Archive<'_>) -> Vec<ManifestAnimation> {
    let mut out: Vec<ManifestAnimation> = Vec::new();
    for e in archive.entries() {
        let Ok(name) = core::str::from_utf8(archive.name(e)) else {
            continue;
        };
        let id = ANIMATION_DIRS
            .iter()
            .find_map(|d| name.strip_prefix(d))
            .and_then(|rest| rest.strip_suffix(".json"))
            .filter(|id| !id.is_empty() && !id.contains('/'));
        if let Some(id) = id
            && !out.iter().any(|a| a.id == id)
        {
            out.push(ManifestAnimation {
                id: String::from(id),
                ..ManifestAnimation::default()
            });
        }
    }
    out
}

/// The media type for an image file name, from its extension.
fn mime_of(file: &str) -> &'static str {
    let ext = file.rsplit('.').next().unwrap_or("");
    match ext.to_ascii_lowercase().as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "svg" => "image/svg+xml",
        _ => "",
    }
}

fn push(warnings: &mut Vec<Warning>, kind: WarningKind, path: String) {
    match warnings.iter_mut().find(|w| w.kind == kind) {
        Some(w) => w.count = w.count.saturating_add(1),
        None => warnings.push(Warning {
            kind,
            path,
            count: 1,
        }),
    }
}

/// An error from a JSON file in the archive, with the file's name in front of its path.
fn in_file(name: &str, mut err: Error) -> Error {
    let prefix = |path: &mut String| {
        *path = if path.is_empty() {
            String::from(name)
        } else {
            format!("{name}: {path}")
        };
    };
    match &mut err {
        Error::Syntax { path, .. }
        | Error::Invalid { path, .. }
        | Error::LimitExceeded { path, .. } => prefix(path),
        _ => {}
    }
    err
}
