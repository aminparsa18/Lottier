//! `manifest.json` of a dotLottie archive (planning.md M7.2). Lenient as the rest of the
//! parser: unknown keys are skipped (exporters add their own, such as `themeColor`), numbers
//! are accepted for strings; only an animation without an `id` is an error.

use alloc::string::String;
use alloc::vec::Vec;

use super::reader::{Kind, Num, Reader, Result};
use super::{Ctx, Read, expect_object, fields, read, skip_rest};
use crate::model::{Loop, Manifest, ManifestAnimation};
use crate::report::WarningKind;

impl Read for Manifest {
    fn read(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Self> {
        expect_object(r, "expected a dotLottie manifest object")?;
        let mut m = Self::default();
        let mut active = None;
        let mut initial = None;
        fields(cx, r, |cx, r, key| {
            match key {
                "version" => m.version = read(cx, r)?,
                "generator" => m.generator = read(cx, r)?,
                "author" => m.author = read(cx, r)?,
                "animations" => m.animations = read(cx, r)?,
                "activeAnimationId" => active = read::<Option<String>>(cx, r)?,
                "initial" => initial = read::<Option<Initial>>(cx, r)?.and_then(|i| i.0),
                "themes" | "stateMachines" => {
                    if read::<Option<Ignored>>(cx, r)?.is_some_and(|i| i.0) {
                        cx.warn(WarningKind::DotLottieExtras);
                    }
                }
                _ => r.skip()?,
            }
            Ok(())
        })?;
        m.initial = initial.or(active);
        Ok(m)
    }
}

/// Version 2's `initial`: `{"animation": id, "stateMachine": id}`.
struct Initial(Option<String>);

impl Read for Initial {
    fn read(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Self> {
        expect_object(r, "expected an object")?;
        let mut animation = None;
        fields(cx, r, |cx, r, key| {
            match key {
                "animation" => animation = read(cx, r)?,
                "stateMachine" => {
                    r.skip()?;
                    cx.warn(WarningKind::DotLottieExtras);
                }
                _ => r.skip()?,
            }
            Ok(())
        })?;
        Ok(Self(animation))
    }
}

/// A themes or state machines list, skipped: whether it has entries.
struct Ignored(bool);

impl Read for Ignored {
    fn read(_cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Self> {
        let used = match r.kind()? {
            Kind::Array => {
                r.begin_array()?;
                let mut first = true;
                let any = r.next_element(&mut first)?;
                if any {
                    r.skip()?;
                    skip_rest(r, first)?;
                }
                any
            }
            Kind::Null => r.null().map(|()| false)?,
            _ => {
                r.skip()?;
                true
            }
        };
        Ok(Self(used))
    }
}

impl Read for ManifestAnimation {
    fn read(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Self> {
        expect_object(r, "expected a manifest animation object")?;
        let mut a = Self::default();
        let mut id = None;
        fields(cx, r, |cx, r, key| {
            match key {
                "id" => id = read(cx, r)?,
                "speed" => a.speed = read(cx, r)?,
                "loop" => a.looping = read(cx, r)?,
                "direction" => a.direction = read(cx, r)?,
                "autoplay" => a.autoplay = read(cx, r)?,
                "playMode" => a.play_mode = read(cx, r)?,
                _ => r.skip()?,
            }
            Ok(())
        })?;
        match id {
            Some(id) => {
                a.id = id;
                Ok(a)
            }
            None => Err(cx.invalid("manifest animation has no `id`")),
        }
    }
}

impl Read for Loop {
    fn read(_cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Self> {
        match r.kind()? {
            Kind::Bool => Ok(if r.bool()? { Self::Forever } else { Self::Off }),
            Kind::Number => {
                let n = match r.number()? {
                    Num::Int(v) => v.clamp(0, i64::from(u32::MAX)) as u32,
                    Num::UInt(v) => v.min(u64::from(u32::MAX)) as u32,
                    // `as` saturates and maps NaN to 0.
                    Num::Float(v) => v as u32,
                };
                Ok(Self::Times(n))
            }
            _ => Err(r.wrong_type("expected a boolean or a number of loops")),
        }
    }
}

/// Reads `manifest.json`, returning it with the warnings it raised.
pub(crate) fn read_manifest(
    input: &[u8],
    options: &crate::LoadOptions,
) -> core::result::Result<(Manifest, Vec<crate::Warning>), crate::Error> {
    super::read_document::<Manifest, _>(input, options, |cx, m| Ok((m, cx.report.warnings)))
}
