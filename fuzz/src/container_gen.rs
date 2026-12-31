//! Containers around generated Lottie documents (planning.md M7.2): `.tgs` (gzip) and dotLottie
//! (zip) archives with a manifest of either version, or none, several animations, images, stored
//! and deflate entries, data descriptors; then sometimes damaged (one byte changed, or cut
//! short), so the container readers see both well-formed and broken structure.

use arbitrary::{Result, Unstructured};

use crate::lottie;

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

fn gzip(data: &[u8]) -> Vec<u8> {
    let mut out = vec![0x1F, 0x8B, 8, 0, 0, 0, 0, 0, 0, 3];
    out.extend(miniz_oxide::deflate::compress_to_vec(data, 1));
    out.extend_from_slice(&crc32(data).to_le_bytes());
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out
}

#[derive(Default)]
struct Zip {
    out: Vec<u8>,
    central: Vec<u8>,
    count: u16,
}

impl Zip {
    fn add(&mut self, name: &str, data: &[u8], deflate: bool, descriptor: bool) {
        let body = if deflate {
            miniz_oxide::deflate::compress_to_vec(data, 1)
        } else {
            data.to_vec()
        };
        let method: u16 = if deflate { 8 } else { 0 };
        let flags: u16 = if descriptor { 8 } else { 0 };
        let crc = crc32(data);
        let local = self.out.len() as u32;
        let header = |v: &mut Vec<u8>, central: bool, zero: bool| {
            v.extend_from_slice(
                &(if central { 0x0201_4B50u32 } else { 0x0403_4B50 }).to_le_bytes(),
            );
            if central {
                v.extend_from_slice(&20u16.to_le_bytes());
            }
            v.extend_from_slice(&20u16.to_le_bytes());
            v.extend_from_slice(&flags.to_le_bytes());
            v.extend_from_slice(&method.to_le_bytes());
            v.extend_from_slice(&[0; 4]);
            let (c, cs, us) = if zero {
                (0, 0, 0)
            } else {
                (crc, body.len() as u32, data.len() as u32)
            };
            v.extend_from_slice(&c.to_le_bytes());
            v.extend_from_slice(&cs.to_le_bytes());
            v.extend_from_slice(&us.to_le_bytes());
            v.extend_from_slice(&(name.len() as u16).to_le_bytes());
            v.extend_from_slice(&0u16.to_le_bytes());
        };
        header(&mut self.out, false, descriptor);
        self.out.extend_from_slice(name.as_bytes());
        self.out.extend_from_slice(&body);
        if descriptor {
            self.out.extend_from_slice(&0x0807_4B50u32.to_le_bytes());
            self.out.extend_from_slice(&crc.to_le_bytes());
            self.out
                .extend_from_slice(&(body.len() as u32).to_le_bytes());
            self.out
                .extend_from_slice(&(data.len() as u32).to_le_bytes());
        }
        header(&mut self.central, true, false);
        self.central.extend_from_slice(&[0; 10]);
        self.central.extend_from_slice(&local.to_le_bytes());
        self.central.extend_from_slice(name.as_bytes());
        self.count = self.count.wrapping_add(1);
    }

    fn finish(mut self) -> Vec<u8> {
        let cd = self.out.len() as u32;
        self.out.extend_from_slice(&self.central);
        self.out.extend_from_slice(&0x0605_4B50u32.to_le_bytes());
        self.out.extend_from_slice(&[0; 4]);
        self.out.extend_from_slice(&self.count.to_le_bytes());
        self.out.extend_from_slice(&self.count.to_le_bytes());
        self.out
            .extend_from_slice(&(self.central.len() as u32).to_le_bytes());
        self.out.extend_from_slice(&cd.to_le_bytes());
        self.out.extend_from_slice(&0u16.to_le_bytes());
        self.out
    }
}

const IDS: &[&str] = &["a", "b", "anim_1", "x y", "zz"];
const IMAGES: &[&str] = &[
    "images/img_0.png",
    "i/img_0.png",
    "images/x.webp",
    "img_0.png",
];

fn archive(u: &mut Unstructured<'_>) -> Result<Vec<u8>> {
    let v2 = u.arbitrary::<bool>()?;
    let dir = if v2 { "a/" } else { "animations/" };
    let n = u.int_in_range(1..=3)?;
    let ids: Vec<&str> = (0..n)
        .map(|_| u.choose(IDS).copied())
        .collect::<Result<_>>()?;
    let mut zip = Zip::default();
    let manifest = match u.int_in_range(0..=4)? {
        0 => None,
        1 => Some(format!(
            r#"{{"version":"{}","animations":[{}],"activeAnimationId":"{}"}}"#,
            if v2 { "2" } else { "1" },
            ids.iter()
                .map(|i| format!(r#"{{"id":"{i}","loop":true}}"#))
                .collect::<Vec<_>>()
                .join(","),
            u.choose(IDS)?
        )),
        2 => Some(format!(
            r#"{{"version":"2","animations":[{}],"themes":[{{"id":"t"}}],"initial":{{"animation":"{}"}}}}"#,
            ids.iter()
                .map(|i| format!(r#"{{"id":"{i}"}}"#))
                .collect::<Vec<_>>()
                .join(","),
            u.choose(IDS)?
        )),
        3 => Some(r#"{"animations":[{"loop":3}]}"#.to_owned()),
        _ => {
            let len = u.int_in_range(0..=40)?;
            Some(String::from_utf8_lossy(u.bytes(len)?).into_owned())
        }
    };
    if let Some(m) = manifest {
        zip.add(
            "manifest.json",
            m.as_bytes(),
            u.arbitrary()?,
            u.arbitrary()?,
        );
    }
    for id in &ids {
        let len = u.int_in_range(0..=u.len().min(2_000))?;
        let doc = lottie(u.bytes(len)?);
        zip.add(
            &format!("{dir}{id}.json"),
            &doc,
            u.arbitrary()?,
            u.arbitrary()?,
        );
    }
    for _ in 0..u.int_in_range(0..=2)? {
        let name = u.choose(IMAGES)?;
        let len = u.int_in_range(0..=64)?;
        let data = u.bytes(len)?.to_vec();
        zip.add(name, &data, u.arbitrary()?, u.arbitrary()?);
    }
    Ok(zip.finish())
}

/// A `.tgs` or dotLottie file from fuzzer bytes, sometimes damaged.
pub fn container(data: &[u8]) -> Vec<u8> {
    let mut u = Unstructured::new(data);
    let mut out = if u.arbitrary::<bool>().unwrap_or(false) {
        let len = u.len() / 2;
        let doc = u.bytes(len).map(lottie).unwrap_or_default();
        gzip(&doc)
    } else {
        archive(&mut u).unwrap_or_default()
    };
    match u.int_in_range(0..=3u8).unwrap_or(0) {
        1 if !out.is_empty() => {
            let at = u.int_in_range(0..=out.len() - 1).unwrap_or(0);
            out[at] = u.arbitrary().unwrap_or(0);
        }
        2 if !out.is_empty() => {
            let at = u.int_in_range(0..=out.len() - 1).unwrap_or(0);
            out.truncate(at);
        }
        _ => {}
    }
    out
}
