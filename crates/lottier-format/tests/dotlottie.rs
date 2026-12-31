//! dotLottie archives (planning.md M7.2, D38, D43): the zip reader, both manifest versions,
//! picking animations, images taken from the archive, and every structure error at its offset.

#![cfg(feature = "dotlottie")]
#![allow(
    clippy::panic,
    clippy::indexing_slicing,
    clippy::unwrap_used,
    clippy::expect_used
)]

use lottier_format::__test_support::check_offsets;
use lottier_format::model::{AssetKind, AssetSource, Container, Loop};
use lottier_format::{DotLottie, Error, Feature, Limit, LoadOptions, WarningKind};

fn crc32(data: &[u8]) -> u32 {
    let mut c = !0u32;
    for &b in data {
        c ^= u32::from(b);
        for _ in 0..8 {
            c = if c & 1 != 0 {
                0xEDB8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
        }
    }
    !c
}

/// A zip archive being built, with where each record went, so tests can damage them.
#[derive(Default)]
struct Zip {
    bytes: Vec<u8>,
    central: Vec<u8>,
    count: u16,
    /// Offsets of each entry's local header, and of its central entry within `central`.
    locals: Vec<usize>,
    centrals: Vec<usize>,
}

impl Zip {
    fn add_with(&mut self, name: &str, data: &[u8], deflate: bool, flags: u16) -> &mut Self {
        let body = if deflate {
            miniz_oxide::deflate::compress_to_vec(data, 6)
        } else {
            data.to_vec()
        };
        let method: u16 = if deflate { 8 } else { 0 };
        let crc = crc32(data);
        let local = self.bytes.len();
        // With a data descriptor (flag 8) the local header's CRC and sizes are zero.
        let (lcrc, lc, lu) = if flags & 8 != 0 {
            (0, 0, 0)
        } else {
            (crc, body.len() as u32, data.len() as u32)
        };
        let b = &mut self.bytes;
        b.extend_from_slice(&0x0403_4B50u32.to_le_bytes());
        b.extend_from_slice(&20u16.to_le_bytes());
        b.extend_from_slice(&flags.to_le_bytes());
        b.extend_from_slice(&method.to_le_bytes());
        b.extend_from_slice(&[0; 4]);
        b.extend_from_slice(&lcrc.to_le_bytes());
        b.extend_from_slice(&lc.to_le_bytes());
        b.extend_from_slice(&lu.to_le_bytes());
        b.extend_from_slice(&(name.len() as u16).to_le_bytes());
        b.extend_from_slice(&0u16.to_le_bytes());
        b.extend_from_slice(name.as_bytes());
        b.extend_from_slice(&body);
        if flags & 8 != 0 {
            b.extend_from_slice(&0x0807_4B50u32.to_le_bytes());
            b.extend_from_slice(&crc.to_le_bytes());
            b.extend_from_slice(&(body.len() as u32).to_le_bytes());
            b.extend_from_slice(&(data.len() as u32).to_le_bytes());
        }
        self.centrals.push(self.central.len());
        let c = &mut self.central;
        c.extend_from_slice(&0x0201_4B50u32.to_le_bytes());
        c.extend_from_slice(&20u16.to_le_bytes());
        c.extend_from_slice(&20u16.to_le_bytes());
        c.extend_from_slice(&flags.to_le_bytes());
        c.extend_from_slice(&method.to_le_bytes());
        c.extend_from_slice(&[0; 4]);
        c.extend_from_slice(&crc.to_le_bytes());
        c.extend_from_slice(&(body.len() as u32).to_le_bytes());
        c.extend_from_slice(&(data.len() as u32).to_le_bytes());
        c.extend_from_slice(&(name.len() as u16).to_le_bytes());
        c.extend_from_slice(&[0; 12]);
        c.extend_from_slice(&(local as u32).to_le_bytes());
        c.extend_from_slice(name.as_bytes());
        self.locals.push(local);
        self.count += 1;
        self
    }

    fn add(&mut self, name: &str, data: &[u8]) -> &mut Self {
        self.add_with(name, data, true, 0)
    }

    /// The archive, with the central directory's offset (to find its entries).
    fn finish_at(&self) -> (Vec<u8>, usize) {
        let mut b = self.bytes.clone();
        let cd = b.len();
        b.extend_from_slice(&self.central);
        b.extend_from_slice(&0x0605_4B50u32.to_le_bytes());
        b.extend_from_slice(&[0; 4]);
        b.extend_from_slice(&self.count.to_le_bytes());
        b.extend_from_slice(&self.count.to_le_bytes());
        b.extend_from_slice(&(self.central.len() as u32).to_le_bytes());
        b.extend_from_slice(&(cd as u32).to_le_bytes());
        b.extend_from_slice(&0u16.to_le_bytes());
        (b, cd)
    }

    fn finish(&self) -> Vec<u8> {
        self.finish_at().0
    }
}

fn anim(name: &str, assets: &str) -> String {
    format!(
        r#"{{"v":"5.7.4","nm":"{name}","fr":30,"ip":0,"op":60,"w":100,"h":100,"assets":[{assets}],"layers":[]}}"#
    )
}

fn image(u: &str, p: &str) -> String {
    format!(r#"{{"id":"img","w":10,"h":10,"u":"{u}","p":"{p}","e":0}}"#)
}

const PNG: &[u8] = b"\x89PNG\r\n\x1a\nnot really";

fn read(bytes: &[u8]) -> Result<DotLottie<'_>, Error> {
    DotLottie::read(bytes, &LoadOptions::default())
}

fn expect_damaged<T: std::fmt::Debug>(result: Result<T, Error>, offset: usize, message: &str) {
    match result {
        Err(Error::Container {
            offset: o,
            message: m,
        }) => {
            assert!(m.contains(message), "{m:?} lacks {message:?}");
            assert_eq!(o, offset, "{m}");
        }
        other => panic!("expected a container error ({message}), got {other:?}"),
    }
}

/// Expects a container error inside `range`: errors found while inflating point at where
/// reading stopped.
fn expect_damaged_in<T: std::fmt::Debug>(
    result: Result<T, Error>,
    range: std::ops::Range<usize>,
    message: &str,
) {
    match result {
        Err(Error::Container { offset, message: m }) => {
            assert!(m.contains(message), "{m:?} lacks {message:?}");
            assert!(range.contains(&offset), "{offset} not in {range:?}: {m}");
        }
        other => panic!("expected a container error ({message}), got {other:?}"),
    }
}

fn embedded(comp: &lottier_format::Composition) -> Option<(&str, &[u8])> {
    comp.assets.iter().find_map(|a| match &a.kind {
        AssetKind::Image {
            source: AssetSource::Embedded { mime, data },
            ..
        } => Some((mime.as_str(), data.as_slice())),
        _ => None,
    })
}

#[test]
fn version_1_with_an_image() {
    let manifest = r##"{"version":"1.0","generator":"test","author":"me","themeColor":"#fff",
        "animations":[{"id":"first","loop":true,"speed":1.5,"direction":-1,"autoplay":true,
        "playMode":"bounce","themeColor":"#ffcc00"},{"id":"second","loop":3}]}"##;
    let bytes = Zip::default()
        .add("manifest.json", manifest.as_bytes())
        .add(
            "animations/first.json",
            anim("one", &image("/images/", "img.png")).as_bytes(),
        )
        .add_with(
            "animations/second.json",
            anim("two", "").as_bytes(),
            false,
            0,
        )
        .add_with("images/img.png", PNG, false, 0)
        .finish();
    let archive = read(&bytes).unwrap();
    let m = archive.manifest();
    assert_eq!((m.version.as_deref(), m.major_version()), (Some("1.0"), 1));
    assert_eq!(m.author.as_deref(), Some("me"));
    let first = &m.animations[0];
    assert_eq!(first.id, "first");
    assert_eq!(first.looping, Some(Loop::Forever));
    assert_eq!((first.speed, first.direction), (Some(1.5), Some(-1.0)));
    assert_eq!(first.play_mode.as_deref(), Some("bounce"));
    assert_eq!(m.animations[1].looping, Some(Loop::Times(3)));
    assert_eq!(archive.initial_id(), "first");

    let comp = archive.initial().unwrap();
    assert_eq!(comp.container, Container::DotLottie);
    assert_eq!(comp.name.as_deref(), Some("one"));
    assert_eq!(embedded(&comp), Some(("image/png", PNG)));
    assert!(comp.report.uses(Feature::EmbeddedImage));
    assert!(!comp.report.uses(Feature::ExternalImage));
    assert!(
        comp.report.warnings.is_empty(),
        "{:?}",
        comp.report.warnings
    );

    let second = archive.composition("second").unwrap();
    assert_eq!(second.name.as_deref(), Some("two"));
    // `parse` gives the initial animation.
    let parsed = lottier_format::parse(&bytes, &LoadOptions::default()).unwrap();
    assert_eq!(parsed.name.as_deref(), Some("one"));
    expect_damaged(archive.composition("third"), 0, "`third` is not in");
}

#[test]
fn image_paths() {
    // `p` from the root, a leading slash, `./`, and only the file name in the other folder.
    for (u, p) in [
        ("", "images/img.png"),
        ("/", "images/img.png"),
        ("./images/", "img.png"),
        ("somewhere/else/", "img.png"),
        ("", "i/img.png"),
    ] {
        let bytes = Zip::default()
            .add("manifest.json", br#"{"animations":[{"id":"a"}]}"#)
            .add("animations/a.json", anim("a", &image(u, p)).as_bytes())
            .add("images/img.png", PNG)
            .finish();
        let comp = read(&bytes).unwrap().initial().unwrap();
        assert_eq!(embedded(&comp), Some(("image/png", PNG)), "{u}{p}");
    }
    // `..` never resolves, and a missing image stays external with a warning.
    for (u, p) in [
        ("images/../", "images/img.png"),
        ("/images/", "missing.png"),
    ] {
        let bytes = Zip::default()
            .add("manifest.json", br#"{"animations":[{"id":"a"}]}"#)
            .add("animations/a.json", anim("a", &image(u, p)).as_bytes())
            .add("x/images/img.png", PNG)
            .finish();
        let comp = read(&bytes).unwrap().initial().unwrap();
        assert_eq!(embedded(&comp), None);
        let w = comp
            .report
            .warning(WarningKind::MissingArchiveImage)
            .unwrap();
        assert_eq!(w.path, "assets[0]");
        assert!(comp.report.uses(Feature::ExternalImage));
    }
}

#[test]
fn version_2() {
    let manifest = r#"{"version":"2","generator":"x",
        "animations":[{"id":"a","background":4294967295},{"id":"b","themes":["dark"]}],
        "themes":[{"id":"dark"}],"initial":{"animation":"b"}}"#;
    let bytes = Zip::default()
        .add("manifest.json", manifest.as_bytes())
        .add("a/a.json", anim("a", "").as_bytes())
        .add("a/b.json", anim("b", &image("/i/", "pic.webp")).as_bytes())
        .add("i/pic.webp", b"RIFF....WEBP")
        .add("t/dark.json", b"{}")
        .finish();
    let archive = read(&bytes).unwrap();
    assert_eq!(archive.manifest().major_version(), 2);
    assert_eq!(archive.initial_id(), "b");
    let comp = archive.initial().unwrap();
    assert_eq!(comp.name.as_deref(), Some("b"));
    assert_eq!(embedded(&comp).map(|e| e.0), Some("image/webp"));
    assert!(comp.report.warning(WarningKind::DotLottieExtras).is_some());
    // An empty themes list says nothing.
    let bytes = Zip::default()
        .add(
            "manifest.json",
            br#"{"version":"2","animations":[{"id":"a"}],"themes":[]}"#,
        )
        .add("a/a.json", anim("a", "").as_bytes())
        .finish();
    assert!(
        read(&bytes)
            .unwrap()
            .initial()
            .unwrap()
            .report
            .warnings
            .is_empty()
    );
}

#[test]
fn initial_animation() {
    let with = |manifest: &str| {
        Zip::default()
            .add("manifest.json", manifest.as_bytes())
            .add("animations/a.json", anim("a", "").as_bytes())
            .add("animations/b.json", anim("b", "").as_bytes())
            .finish()
    };
    let bytes = with(r#"{"activeAnimationId":"b","animations":[{"id":"a"},{"id":"b"}]}"#);
    assert_eq!(read(&bytes).unwrap().initial_id(), "b");
    let bytes = with(r#"{"activeAnimationId":"zz","animations":[{"id":"a"},{"id":"b"}]}"#);
    let archive = read(&bytes).unwrap();
    assert_eq!(archive.initial_id(), "a");
    let comp = archive.initial().unwrap();
    let w = comp
        .report
        .warning(WarningKind::MissingInitialAnimation)
        .unwrap();
    assert_eq!(w.path, "zz");
}

#[test]
fn without_a_manifest() {
    let bytes = Zip::default()
        .add("animations/one.json", anim("one", "").as_bytes())
        .add("animations/deep/no.json", b"{}")
        .add("animations/two.json", anim("two", "").as_bytes())
        .add("animations/readme.txt", b"hi")
        .finish();
    let archive = read(&bytes).unwrap();
    let ids: Vec<_> = archive
        .manifest()
        .animations
        .iter()
        .map(|a| a.id.as_str())
        .collect();
    assert_eq!(ids, ["one", "two"]);
    let comp = archive.initial().unwrap();
    assert!(comp.report.warning(WarningKind::MissingManifest).is_some());
    // A manifest listing nothing falls back the same way; an archive with no animation fails.
    let bytes = Zip::default()
        .add("manifest.json", br#"{"version":"1","animations":[]}"#)
        .add("a/x.json", anim("x", "").as_bytes())
        .finish();
    assert_eq!(read(&bytes).unwrap().initial_id(), "x");
    let bytes = Zip::default().add("readme.txt", b"hi").finish();
    expect_damaged(read(&bytes), 0, "no animations");
}

#[test]
fn manifest_and_animation_errors_name_their_file() {
    let manifest = r#"{"animations":[{"loop":true}]}"#;
    let bytes = Zip::default()
        .add("manifest.json", manifest.as_bytes())
        .finish();
    let err = read(&bytes).unwrap_err();
    assert_eq!(err.path(), "manifest.json: animations[0]");
    assert_eq!(err.offset(), Some(manifest.find("{\"loop").unwrap()));

    let broken = r#"{"fr":30,"ip":0,"op":60,"w":100,"h":-1,"layers":[]}"#;
    let bytes = Zip::default()
        .add("manifest.json", br#"{"animations":[{"id":"a"}]}"#)
        .add("animations/a.json", broken.as_bytes())
        .finish();
    let err = read(&bytes).unwrap().initial().unwrap_err();
    let path = err
        .path()
        .strip_prefix("animations/a.json: ")
        .unwrap()
        .to_owned();
    // The same error, offset and path as the JSON on its own.
    let plain = lottier_format::parse_json(broken.as_bytes(), &LoadOptions::default());
    check_offsets(broken.as_bytes(), &plain).unwrap();
    let plain = plain.unwrap_err();
    assert_eq!(
        (err.offset(), path.as_str()),
        (plain.offset(), plain.path())
    );
}

#[test]
fn data_descriptors_and_stored_entries() {
    let bytes = Zip::default()
        .add_with("manifest.json", br#"{"animations":[{"id":"a"}]}"#, true, 8)
        .add_with("animations/a.json", anim("a", "").as_bytes(), false, 8)
        .finish();
    assert_eq!(
        read(&bytes).unwrap().initial().unwrap().name.as_deref(),
        Some("a")
    );
}

/// An archive of one animation, the offsets of its local header, its central entry and the
/// end record.
fn one() -> (Vec<u8>, usize, usize, usize) {
    let mut z = Zip::default();
    z.add_with("animations/a.json", anim("a", "").as_bytes(), true, 0);
    let (bytes, cd) = z.finish_at();
    let end = bytes.len() - 22;
    (bytes, z.locals[0], cd + z.centrals[0], end)
}

#[test]
fn directory_errors() {
    expect_damaged(
        read(b"PK\x03\x04 not an archive"),
        19,
        "end of central directory",
    );
    let (bytes, _, central, end) = one();
    let set16 = |at: usize, v: u16| {
        let mut b = bytes.clone();
        b[at..at + 2].copy_from_slice(&v.to_le_bytes());
        b
    };
    let set32 = |at: usize, v: u32| {
        let mut b = bytes.clone();
        b[at..at + 4].copy_from_slice(&v.to_le_bytes());
        b
    };
    expect_damaged(read(&set16(end + 4, 1)), end + 4, "multi-disk");
    expect_damaged(read(&set16(end + 10, 0xFFFF)), end, "zip64");
    expect_damaged(read(&set32(end + 16, 0xFFFF_FFFF)), end, "zip64");
    expect_damaged(read(&set32(end + 12, 1000)), end + 12, "does not end at");
    expect_damaged(read(&set32(central, 0)), central, "central directory entry");
    expect_damaged(read(&set16(end + 10, 2)), central + 46 + 17, "ends early");
    // A comment after the end record is fine; one longer than the file hides the record.
    let mut commented = set16(end + 20, 3);
    commented.extend_from_slice(b"abc");
    assert!(read(&commented).is_ok());
    expect_damaged(
        read(&set16(end + 20, 4)),
        bytes.len(),
        "end of central directory",
    );
}

#[test]
fn entry_errors() {
    let (bytes, local, central, _) = one();
    let open = |b: Vec<u8>| -> Result<(), Error> {
        let archive = read(&b)?;
        archive.initial().map(|_| ())
    };
    let patched = |at: usize, v: &[u8]| {
        let mut b = bytes.clone();
        b[at..at + v.len()].copy_from_slice(v);
        b
    };
    let data = local + 30 + "animations/a.json".len();
    expect_damaged(
        open(patched(local, b"PK\x05\x06")),
        local,
        "local header expected",
    );
    expect_damaged(
        open(patched(local + 30, b"b")),
        local + 30,
        "does not match",
    );
    expect_damaged(
        open(patched(central + 8, &[1, 0])),
        central + 8,
        "encrypted",
    );
    expect_damaged(
        open(patched(central + 10, &[12, 0])),
        central + 10,
        "method 12",
    );
    let outside = patched(central + 42, &[0, 0, 1, 0]);
    expect_damaged(open(outside), central + 42, "outside the archive");
    expect_damaged(open(patched(central + 16, &[0, 0, 0, 0])), data, "CRC-32");
    let body = data..central;
    expect_damaged_in(
        open(patched(central + 24, &[1, 0, 0, 0])),
        body.clone(),
        "larger",
    );
    expect_damaged(
        open(patched(central + 24, &[0xFF, 0xFF, 0, 0])),
        data,
        "smaller",
    );
    expect_damaged(
        open(patched(central + 20, &[0xFF, 0xFF, 0, 0])),
        data,
        "ends early",
    );
    let far = patched(central + 20, &[0xFF, 0xFF, 0xFF, 0]);
    expect_damaged(open(far), data, "ends early");
    expect_damaged_in(open(patched(data, &[0xFF; 4])), body, "invalid deflate");
    let mut stored = Zip::default();
    stored.add_with("animations/a.json", b"{}", false, 0);
    let (sb, cd) = stored.finish_at();
    let mut sb2 = sb.clone();
    sb2[cd + 24..cd + 28].copy_from_slice(&3u32.to_le_bytes());
    expect_damaged(open(sb2), 30 + 17, "sizes differ");
}

#[test]
fn limits() {
    let mut z = Zip::default();
    for i in 0..5 {
        z.add(&format!("animations/{i}.json"), anim("x", "").as_bytes());
    }
    let bytes = z.finish();
    let mut o = LoadOptions::default();
    o.max_archive_entries = 4;
    assert!(matches!(
        DotLottie::read(&bytes, &o),
        Err(Error::LimitExceeded {
            limit: Limit::ArchiveEntries,
            max: 4,
            ..
        })
    ));
    o.max_archive_entries = 5;
    assert!(DotLottie::read(&bytes, &o).is_ok());

    // The animation and its images share one budget.
    let json = anim("a", &image("/images/", "big.png"));
    let big = vec![0u8; 100_000];
    let bytes = Zip::default()
        .add("animations/a.json", json.as_bytes())
        .add("images/big.png", &big)
        .finish();
    let mut o = LoadOptions::default();
    o.max_decompressed_bytes = json.len() + big.len();
    assert!(DotLottie::read(&bytes, &o).unwrap().initial().is_ok());
    o.max_decompressed_bytes -= 1;
    assert!(matches!(
        DotLottie::read(&bytes, &o).unwrap().initial(),
        Err(Error::LimitExceeded {
            limit: Limit::DecompressedBytes,
            ..
        })
    ));
    let mut o = LoadOptions::default();
    o.max_input_bytes = bytes.len() - 1;
    assert!(matches!(
        lottier_format::parse(&bytes, &o),
        Err(Error::LimitExceeded {
            limit: Limit::InputBytes,
            ..
        })
    ));
}

#[test]
fn a_misplaced_directory_is_found_before_its_end_record() {
    let (bytes, _, _, end) = one();
    // Only the directory's offset is wrong (dotlottie-web's `multi.lottie` states it 16 bytes
    // too far): the entries' own offsets are right.
    let mut misstated = bytes.clone();
    let cd = u32::from_le_bytes(bytes[end + 16..end + 20].try_into().unwrap());
    misstated[end + 16..end + 20].copy_from_slice(&(cd + 16).to_le_bytes());
    // Data added in front: every offset is off by the same amount.
    let mut prefixed = b"0123456789".to_vec();
    prefixed.extend_from_slice(&bytes);
    for (name, archive) in [("misstated", misstated), ("prefixed", prefixed)] {
        let dl = read(&archive).unwrap_or_else(|e| panic!("{name}: {e}"));
        let comp = dl.initial().unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(comp.name.as_deref(), Some("a"), "{name}");
        assert!(
            comp.report.warning(WarningKind::ShiftedArchive).is_some(),
            "{name}"
        );
    }
    // A sound archive gets no warning.
    let comp = read(&bytes).unwrap().initial().unwrap();
    assert!(
        comp.report
            .warnings
            .iter()
            .all(|w| w.kind != WarningKind::ShiftedArchive)
    );
}

#[test]
fn raw_json_and_images_for_other_players() {
    let json = anim("a", &image("/images/", "img.png"));
    let bytes = Zip::default()
        .add("animations/a.json", json.as_bytes())
        .add("images/img.png", PNG)
        .finish();
    let dl = read(&bytes).unwrap();
    assert_eq!(dl.animation_json("a").unwrap(), json.as_bytes());
    assert!(dl.animation_json("b").is_err());
    assert_eq!(dl.image("/images/", "img.png").unwrap().unwrap(), PNG);
    assert_eq!(dl.image("", "img.png").unwrap().unwrap(), PNG);
    assert!(dl.image("", "nope.png").is_none());
}
