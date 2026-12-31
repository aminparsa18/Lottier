//! Containers around Lottie JSON: gzip (`.tgs`) and zip (dotLottie). Our own readers over
//! `miniz_oxide`, so they work without std (planning.md D38).

#[cfg(any(feature = "gzip", feature = "dotlottie"))]
mod crc32;
#[cfg(feature = "dotlottie")]
pub(crate) mod dotlottie;
#[cfg(feature = "gzip")]
mod gzip;
#[cfg(any(feature = "gzip", feature = "dotlottie"))]
mod inflate;
#[cfg(feature = "dotlottie")]
mod zip;

use alloc::string::String;

use crate::error::Error;
use crate::model::{Composition, Container};
use crate::options::{Limit, LoadOptions};
#[cfg(feature = "gzip")]
use crate::report::WarningKind;

/// What the first bytes of `input` say it is.
fn detect(input: &[u8]) -> Container {
    if input.starts_with(&[0x1F, 0x8B]) {
        Container::Gzip
    } else if input.starts_with(b"PK\x03\x04") {
        Container::DotLottie
    } else {
        Container::Json
    }
}

/// Parses `input` as JSON, a `.tgs` file or a dotLottie archive, chosen from its first bytes.
pub(crate) fn parse(input: &[u8], options: &LoadOptions) -> Result<Composition, Error> {
    if input.len() > options.max_input_bytes {
        return Err(Error::LimitExceeded {
            limit: Limit::InputBytes,
            max: options.max_input_bytes as u64,
            offset: Some(options.max_input_bytes),
            path: String::new(),
        });
    }
    match detect(input) {
        Container::Json => crate::parse::parse_unbounded(input, options),
        Container::Gzip => parse_gzip(input, options),
        Container::DotLottie => parse_dotlottie(input, options),
    }
}

/// The JSON inside a `.tgs` file (its first gzip member), decompressed and checked, bounded
/// by [`LoadOptions::max_decompressed_bytes`].
#[cfg(feature = "gzip")]
pub(crate) fn gunzip(input: &[u8], options: &LoadOptions) -> Result<alloc::vec::Vec<u8>, Error> {
    gzip::gunzip(input, options).map(|g| g.data)
}

#[cfg(not(feature = "dotlottie"))]
fn parse_dotlottie(_input: &[u8], _options: &LoadOptions) -> Result<Composition, Error> {
    Err(Error::Container {
        offset: 0,
        message: String::from("dotLottie support is not built in (feature `dotlottie`)"),
    })
}

/// The archive's initial animation.
#[cfg(feature = "dotlottie")]
fn parse_dotlottie(input: &[u8], options: &LoadOptions) -> Result<Composition, Error> {
    dotlottie::DotLottie::read(input, options)?.initial()
}

#[cfg(not(feature = "gzip"))]
fn parse_gzip(_input: &[u8], _options: &LoadOptions) -> Result<Composition, Error> {
    Err(Error::Container {
        offset: 0,
        message: String::from("gzip (.tgs) support is not built in (feature `gzip`)"),
    })
}

#[cfg(feature = "gzip")]
fn parse_gzip(input: &[u8], options: &LoadOptions) -> Result<Composition, Error> {
    let unzipped = gzip::gunzip(input, options)?;
    let mut comp = crate::parse::parse_unbounded(&unzipped.data, options)?;
    comp.container = Container::Gzip;
    if unzipped.trailing {
        comp.report.warn(WarningKind::TrailingData, String::new);
    }
    sticker_profile(&mut comp, input.len());
    Ok(comp)
}

/// Telegram's limits for animated stickers: 512x512, 60 fps, at most 3 s, at most 64 KB
/// compressed. Not enforced (other players read `.tgs` files that break them); each broken rule
/// is a warning naming the field.
#[cfg(feature = "gzip")]
fn sticker_profile(comp: &mut Composition, compressed: usize) {
    const SIDE: u32 = 512;
    const FPS: f32 = 60.0;
    const SECONDS: f32 = 3.0;
    const BYTES: usize = 64 * 1024;
    let seconds = (comp.out_point - comp.in_point) / comp.frame_rate;
    let broken = [
        ("w", comp.width != SIDE),
        ("h", comp.height != SIDE),
        ("fr", comp.frame_rate != FPS),
        ("op", seconds > SECONDS),
        ("", compressed > BYTES),
    ];
    for (path, _) in broken.iter().filter(|(_, b)| *b) {
        comp.report
            .warn(WarningKind::NotStickerProfile, || String::from(*path));
    }
}

#[cfg(test)]
mod tests {
    use super::{Container, detect};

    #[test]
    fn detects_from_the_first_bytes() {
        assert_eq!(detect(b"\x1f\x8b\x08"), Container::Gzip);
        assert_eq!(detect(b"PK\x03\x04"), Container::DotLottie);
        assert_eq!(detect(b"{}"), Container::Json);
        assert_eq!(detect(b"\x1f"), Container::Json);
        assert_eq!(detect(b""), Container::Json);
    }

    #[cfg(not(feature = "gzip"))]
    #[test]
    fn gzip_needs_its_feature() {
        let e = super::parse(b"\x1f\x8b\x08", &crate::LoadOptions::default()).unwrap_err();
        assert!(e.to_string().contains("feature `gzip`"), "{e}");
    }
}
