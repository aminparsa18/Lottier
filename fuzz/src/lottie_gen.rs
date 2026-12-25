//! A structured generator for Lottie files (planning-parser.md, B3): turns fuzzer bytes into a
//! Lottie document that follows the format (layer types with their keys, transforms, every
//! shape type, static and keyframed properties of the right kind, text, fonts, glyphs, assets,
//! masks, effects, markers, slots), then perturbs it and writes it out with varied spelling.
//!
//! Random byte mutations mostly stop at the JSON syntax or the required fields; this reaches
//! the code behind them. To keep finding what the reader gets wrong, the output is not always
//! valid: now and then a value has the wrong type, a key is dropped, repeated or unknown, `ty`
//! comes last, a number is spelled oddly or out of range, and sometimes one byte is deleted or
//! inserted so syntax errors also happen deep inside valid structure.

use arbitrary::{Result, Unstructured};

/// A JSON value as it will be written: object keys keep their order and may repeat.
enum J {
    Null,
    Bool(bool),
    Int(i64),
    Num(f64),
    /// A number written exactly as given (`1e400`, `-0`, `30e-1`).
    Raw(&'static str),
    Str(String),
    Arr(Vec<J>),
    Obj(Vec<(String, J)>),
}

fn obj(fields: Vec<(&str, J)>) -> J {
    J::Obj(fields.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
}

fn s(v: &str) -> J {
    J::Str(v.to_owned())
}

/// Builds the document; `budget` bounds its size so inputs stay small and fast.
struct Gen<'a, 'b> {
    u: &'b mut Unstructured<'a>,
    budget: u32,
    /// Ids of precomposition and image assets, for `refId`.
    precomps: Vec<String>,
    images: Vec<String>,
}

const NAMES: &[&str] = &[
    "",
    "a",
    "Layer 1",
    "Shape \u{e9}",
    "nm\"q",
    "\u{1F600}",
    "x/y",
];
const UNKNOWN_KEYS: &[&str] = &["zz", "extra", "_meta", "ty2", "k "];

/// `num` in `den`, and never once the fuzzer's bytes are used up (`Unstructured::ratio` says
/// yes then, which would apply every perturbation at once).
fn chance(u: &mut Unstructured<'_>, num: u8, den: u8) -> Result<bool> {
    if u.is_empty() {
        return Ok(false);
    }
    u.ratio(num, den)
}

impl<'a> Gen<'a, '_> {
    fn chance(&mut self, num: u8, den: u8) -> Result<bool> {
        chance(self.u, num, den)
    }

    fn spend(&mut self, n: u32) -> bool {
        if self.budget < n {
            return false;
        }
        self.budget -= n;
        true
    }

    fn count(&mut self, max: usize) -> Result<usize> {
        let n = self.u.int_in_range(0..=max)?;
        Ok(if self.spend(n as u32) { n } else { 0 })
    }

    fn num(&mut self) -> Result<J> {
        // Odd spellings are rare per number: a document has hundreds of numbers.
        Ok(match self.u.int_in_range(0..=199)? {
            0..=79 => J::Int(self.u.int_in_range(-5..=200)?),
            80..=189 => J::Num(f64::from(self.u.int_in_range(-20_000..=20_000)?) / 100.0),
            190..=197 => J::Num(f64::from(self.u.arbitrary::<f32>()?)),
            _ => J::Raw(self.u.choose(&[
                "1e400",
                "-1e400",
                "-0",
                "30e-1",
                "1E+2",
                "0.000001",
                "1e-400",
                "4294967296",
                "18446744073709551616",
                "-9223372036854775809",
                "1.5e38",
                "3.5e38",
            ])?),
        })
    }

    fn unit(&mut self) -> Result<J> {
        Ok(J::Num(f64::from(self.u.int_in_range(0..=100)?) / 100.0))
    }

    fn name(&mut self) -> Result<J> {
        Ok(s(self.u.choose(NAMES)?))
    }

    /// Any JSON value, for wrong-type perturbations and unknown keys.
    fn any(&mut self, depth: u32) -> Result<J> {
        let pick = if depth > 3 || !self.spend(1) {
            self.u.int_in_range(0..=4)?
        } else {
            self.u.int_in_range(0..=6)?
        };
        Ok(match pick {
            0 => J::Null,
            1 => J::Bool(self.u.arbitrary()?),
            2 => self.num()?,
            3 => s(self.u.choose(&["", "x", "#ff0000", "gr", "data:,x"])?),
            4 => J::Arr(Vec::new()),
            5 => {
                let n = self.count(3)?;
                J::Arr((0..n).map(|_| self.any(depth + 1)).collect::<Result<_>>()?)
            }
            _ => {
                let n = self.count(3)?;
                let mut f = Vec::new();
                for _ in 0..n {
                    f.push((
                        (*self.u.choose(&["k", "a", "s", "v", "x"])?).to_owned(),
                        self.any(depth + 1)?,
                    ));
                }
                J::Obj(f)
            }
        })
    }

    /// Applies the perturbations to an object about to be written.
    fn perturb(&mut self, mut fields: Vec<(String, J)>) -> Result<J> {
        // Rare per object, as a document has many objects.
        if fields.is_empty() || !self.chance(1, 40)? {
            return Ok(J::Obj(fields));
        }
        let i = self.u.choose_index(fields.len())?;
        match self.u.int_in_range(0..=5)? {
            0 => {
                fields.remove(i);
            }
            1 => {
                let v = self.any(1)?;
                if let Some(f) = fields.get_mut(i) {
                    f.1 = v;
                }
            }
            2 => {
                let key = fields.get(i).map(|f| f.0.clone()).unwrap_or_default();
                let v = self.any(1)?;
                fields.push((key, v));
            }
            3 => {
                let key = (*self.u.choose(UNKNOWN_KEYS)?).to_owned();
                let v = self.any(0)?;
                fields.insert(i, (key, v));
            }
            4 => {
                // `ty` (or whatever is first) moved to the end.
                let f = fields.remove(0);
                fields.push(f);
            }
            _ => {
                let f = fields.remove(i);
                fields.insert(0, f);
            }
        }
        Ok(J::Obj(fields))
    }

    fn o(&mut self, fields: Vec<(&str, J)>) -> Result<J> {
        let fields = fields.into_iter().map(|(k, v)| (k.to_owned(), v)).collect();
        self.perturb(fields)
    }

    // ---------------------------------------------------------------- property values

    fn value(&mut self, kind: Kind) -> Result<J> {
        Ok(match kind {
            Kind::Scalar => {
                if self.chance(1, 8)? {
                    J::Arr(vec![self.num()?])
                } else {
                    self.num()?
                }
            }
            Kind::Vec2 => {
                let n = *self.u.choose(&[2, 2, 2, 3, 1])?;
                J::Arr((0..n).map(|_| self.num()).collect::<Result<_>>()?)
            }
            Kind::Color => match self.u.int_in_range(0..=5)? {
                0 => s(self.u.choose(&["#ff0080", "#fff", "#12345678", "#zz"])?),
                1 => J::Arr(
                    (0..3)
                        .map(|_| Ok(J::Int(self.u.int_in_range(0..=255)?)))
                        .collect::<Result<_>>()?,
                ),
                _ => {
                    let n = *self.u.choose(&[3, 4, 4])?;
                    J::Arr((0..n).map(|_| self.unit()).collect::<Result<_>>()?)
                }
            },
            Kind::Bezier => self.bezier()?,
            Kind::Gradient => {
                let n = self.count(6)?.max(1) * 4;
                J::Arr((0..n).map(|_| self.unit()).collect::<Result<_>>()?)
            }
        })
    }

    fn points(&mut self, n: usize) -> Result<J> {
        Ok(J::Arr(
            (0..n)
                .map(|_| Ok(J::Arr(vec![self.num()?, self.num()?])))
                .collect::<Result<_>>()?,
        ))
    }

    fn bezier(&mut self) -> Result<J> {
        let n = self.count(6)?;
        let short = usize::from(self.chance(1, 10)?);
        let v = self.points(n)?;
        let i = self.points(n.saturating_sub(short))?;
        let o = self.points(n)?;
        let c = J::Bool(self.u.arbitrary()?);
        self.o(vec![("c", c), ("v", v), ("i", i), ("o", o)])
    }

    fn ease(&mut self) -> Result<J> {
        let one = |g: &mut Self| -> Result<J> {
            Ok(if g.u.arbitrary()? {
                g.unit()?
            } else {
                J::Arr(vec![g.unit()?, g.unit()?])
            })
        };
        let x = one(self)?;
        let y = one(self)?;
        self.o(vec![("x", x), ("y", y)])
    }

    fn keyframe(&mut self, kind: Kind, t: i64, last: bool) -> Result<J> {
        let mut f = vec![("t", J::Int(t))];
        if !last || self.u.arbitrary()? {
            let v = self.value(kind)?;
            // Values inside keyframes are usually arrays, beziers wrapped in one.
            let bare = !matches!(v, J::Arr(_));
            let v =
                if kind == Kind::Bezier || (kind == Kind::Scalar && bare && self.u.arbitrary()?) {
                    J::Arr(vec![v])
                } else {
                    v
                };
            f.push(("s", v));
            if self.chance(1, 4)? {
                let e = self.value(kind)?;
                f.push((
                    "e",
                    if kind == Kind::Bezier {
                        J::Arr(vec![e])
                    } else {
                        e
                    },
                ));
            }
            f.push(("o", self.ease()?));
            f.push(("i", self.ease()?));
        }
        if self.chance(1, 8)? {
            f.push(("h", J::Int(1)));
        }
        if kind == Kind::Vec2 && self.chance(1, 3)? {
            f.push(("to", self.value(Kind::Vec2)?));
            f.push(("ti", self.value(Kind::Vec2)?));
        }
        self.o(f)
    }

    fn prop(&mut self, kind: Kind) -> Result<J> {
        if !self.spend(1) {
            return Ok(obj(vec![("a", J::Int(0)), ("k", J::Int(0))]));
        }
        let animated = self.chance(1, 3)?;
        let k = if animated {
            let n = self.count(4)?.max(1);
            let mut t = 0;
            let mut kfs = Vec::new();
            for i in 0..n {
                t += self.u.int_in_range(-2..=20)?;
                kfs.push(self.keyframe(kind, t, i + 1 == n)?);
            }
            J::Arr(kfs)
        } else {
            self.value(kind)?
        };
        if self.chance(1, 12)? {
            return Ok(k); // a bare value standing for a static property
        }
        let mut f = vec![("a", J::Int(i64::from(animated))), ("k", k)];
        if self.chance(1, 12)? {
            f.push(("x", s(self.u.choose(&["", "wiggle(1,2)", " "])?)));
        }
        if self.chance(1, 16)? {
            f.push(("sid", s(self.u.choose(&["s0", "s1", ""])?)));
        }
        self.o(f)
    }

    fn position(&mut self) -> Result<J> {
        if self.chance(1, 5)? {
            let x = self.prop(Kind::Scalar)?;
            let y = self.prop(Kind::Scalar)?;
            return self.o(vec![("s", J::Bool(true)), ("x", x), ("y", y)]);
        }
        self.prop(Kind::Vec2)
    }

    fn transform(&mut self) -> Result<J> {
        let mut f = vec![
            ("a", self.prop(Kind::Vec2)?),
            ("p", self.position()?),
            ("s", self.prop(Kind::Vec2)?),
            ("r", self.prop(Kind::Scalar)?),
            ("o", self.prop(Kind::Scalar)?),
        ];
        if self.chance(1, 4)? {
            f.push(("sk", self.prop(Kind::Scalar)?));
            f.push(("sa", self.prop(Kind::Scalar)?));
        }
        if self.chance(1, 10)? {
            f.push(("rx", self.prop(Kind::Scalar)?));
            f.push(("or", self.prop(Kind::Vec2)?));
        }
        self.o(f)
    }

    // ---------------------------------------------------------------- shapes

    fn shapes(&mut self, depth: u32) -> Result<J> {
        let n = self.count(if depth > 3 { 1 } else { 4 })?;
        Ok(J::Arr(
            (0..n).map(|_| self.shape(depth)).collect::<Result<_>>()?,
        ))
    }

    fn shape(&mut self, depth: u32) -> Result<J> {
        let ty = *self.u.choose(&[
            "gr", "sh", "rc", "el", "sr", "fl", "st", "gf", "gs", "tr", "tm", "rd", "rp", "mm",
            "op", "pb", "tw", "zz",
        ])?;
        let mut f = vec![("ty", s(ty)), ("nm", self.name()?)];
        if self.chance(1, 8)? {
            f.push(("hd", J::Bool(true)));
        }
        match ty {
            "gr" => {
                let mut items = match self.shapes(depth + 1)? {
                    J::Arr(v) => v,
                    _ => Vec::new(),
                };
                if self.u.arbitrary()? {
                    items.push(self.transform()?);
                }
                f.push(("it", J::Arr(items)));
            }
            "sh" => f.push(("ks", self.prop(Kind::Bezier)?)),
            "rc" => {
                f.push(("p", self.prop(Kind::Vec2)?));
                f.push(("s", self.prop(Kind::Vec2)?));
                f.push(("r", self.prop(Kind::Scalar)?));
            }
            "el" => {
                f.push(("p", self.prop(Kind::Vec2)?));
                f.push(("s", self.prop(Kind::Vec2)?));
            }
            "sr" => {
                f.push(("sy", J::Int(self.u.int_in_range(0..=3)?)));
                f.push(("p", self.prop(Kind::Vec2)?));
                f.push(("pt", self.prop(Kind::Scalar)?));
                f.push(("or", self.prop(Kind::Scalar)?));
                f.push(("ir", self.prop(Kind::Scalar)?));
                f.push(("r", self.prop(Kind::Scalar)?));
            }
            "fl" | "st" => {
                f.push(("c", self.prop(Kind::Color)?));
                f.push(("o", self.prop(Kind::Scalar)?));
                if ty == "st" {
                    f.push(("w", self.prop(Kind::Scalar)?));
                    f.push(("lc", J::Int(self.u.int_in_range(0..=4)?)));
                    f.push(("lj", J::Int(self.u.int_in_range(0..=4)?)));
                    f.push(("ml", self.num()?));
                    if self.chance(1, 3)? {
                        let n = self.count(4)?;
                        let mut d = Vec::new();
                        for _ in 0..n {
                            let kind = s(self.u.choose(&["d", "g", "o", "q"])?);
                            let v = self.prop(Kind::Scalar)?;
                            d.push(self.o(vec![("n", kind), ("v", v)])?);
                        }
                        f.push(("d", J::Arr(d)));
                    }
                } else {
                    f.push(("r", J::Int(self.u.int_in_range(0..=3)?)));
                }
            }
            "gf" | "gs" => {
                let p = J::Int(self.u.int_in_range(-1..=6)?);
                let k = self.prop(Kind::Gradient)?;
                f.push(("g", self.o(vec![("p", p), ("k", k)])?));
                f.push(("s", self.prop(Kind::Vec2)?));
                f.push(("e", self.prop(Kind::Vec2)?));
                f.push(("t", J::Int(self.u.int_in_range(1..=2)?)));
                f.push(("o", self.prop(Kind::Scalar)?));
                if ty == "gs" {
                    f.push(("w", self.prop(Kind::Scalar)?));
                }
            }
            "tr" => return self.transform(),
            "tm" => {
                f.push(("s", self.prop(Kind::Scalar)?));
                f.push(("e", self.prop(Kind::Scalar)?));
                f.push(("o", self.prop(Kind::Scalar)?));
                f.push(("m", J::Int(self.u.int_in_range(0..=3)?)));
            }
            "rd" => f.push(("r", self.prop(Kind::Scalar)?)),
            "rp" => {
                f.push(("c", self.prop(Kind::Scalar)?));
                f.push(("o", self.prop(Kind::Scalar)?));
                f.push(("tr", self.transform()?));
            }
            "mm" => f.push(("mm", J::Int(self.u.int_in_range(0..=6)?))),
            _ => {
                if self.u.arbitrary()? {
                    f.push(("a", self.prop(Kind::Scalar)?));
                }
            }
        }
        self.o(f)
    }

    // ---------------------------------------------------------------- layers

    fn layers(&mut self, depth: u32) -> Result<J> {
        let n = self.count(if depth > 1 { 2 } else { 4 })?;
        let mut v = Vec::new();
        for i in 0..n {
            v.push(self.layer(i as i64 + 1, n as i64, depth)?);
        }
        Ok(J::Arr(v))
    }

    fn layer(&mut self, ind: i64, n: i64, depth: u32) -> Result<J> {
        let ty = *self.u.choose(&[0, 1, 2, 3, 4, 4, 4, 5, 5, 6, 13, 99])?;
        let mut f = vec![
            ("ty", J::Int(ty)),
            ("ind", J::Int(ind)),
            ("nm", self.name()?),
            ("ip", J::Int(self.u.int_in_range(-5..=10)?)),
            ("op", J::Int(self.u.int_in_range(0..=90)?)),
            ("st", J::Int(0)),
            ("ks", self.transform()?),
        ];
        if self.chance(1, 4)? {
            f.push(("parent", J::Int(self.u.int_in_range(0..=n + 1)?)));
        }
        if self.chance(1, 8)? {
            f.push(("tt", J::Int(self.u.int_in_range(0..=4)?)));
        }
        if self.chance(1, 8)? {
            f.push(("td", J::Int(1)));
        }
        if self.chance(1, 8)? {
            f.push(("sr", self.num()?));
        }
        if self.chance(1, 6)? {
            let n = self.count(2)?;
            let mut m = Vec::new();
            for _ in 0..n {
                let mode = s(self.u.choose(&["a", "s", "i", "n", "f", "q"])?);
                let pt = self.prop(Kind::Bezier)?;
                let o = self.prop(Kind::Scalar)?;
                let x = self.prop(Kind::Scalar)?;
                m.push(self.o(vec![
                    ("mode", mode),
                    ("pt", pt),
                    ("o", o),
                    ("x", x),
                    ("inv", J::Bool(false)),
                ])?);
            }
            f.push(("masksProperties", J::Arr(m)));
        }
        if self.chance(1, 6)? {
            let n = self.count(2)?;
            let mut e = Vec::new();
            for _ in 0..n {
                let k = self.count(3)?;
                let mut vals = Vec::new();
                for _ in 0..k {
                    let ty = J::Int(self.u.int_in_range(0..=10)?);
                    let v = self.prop(Kind::Scalar)?;
                    vals.push(self.o(vec![("ty", ty), ("v", v)])?);
                }
                let ty = J::Int(self.u.int_in_range(0..=30)?);
                e.push(self.o(vec![("ty", ty), ("ef", J::Arr(vals))])?);
            }
            f.push(("ef", J::Arr(e)));
        }
        match ty {
            0 => {
                let id = if self.precomps.is_empty() || self.chance(1, 6)? {
                    "missing".to_owned()
                } else {
                    self.u.choose(&self.precomps)?.clone()
                };
                f.push(("refId", J::Str(id)));
                f.push(("w", J::Int(64)));
                f.push(("h", J::Int(64)));
                if self.chance(1, 5)? {
                    f.push(("tm", self.prop(Kind::Scalar)?));
                }
            }
            1 => {
                f.push(("sc", s(self.u.choose(&["#ff0000", "#00ff0080", "red"])?)));
                f.push(("sw", J::Int(10)));
                f.push(("sh", J::Int(10)));
            }
            2 => {
                let id = if self.images.is_empty() {
                    "missing".to_owned()
                } else {
                    self.u.choose(&self.images)?.clone()
                };
                f.push(("refId", J::Str(id)));
            }
            4 => f.push(("shapes", self.shapes(0)?)),
            5 => f.push(("t", self.text()?)),
            _ => {}
        }
        let _ = depth;
        self.o(f)
    }

    // ---------------------------------------------------------------- text

    fn document(&mut self) -> Result<J> {
        let t = s(self
            .u
            .choose(&["Hi", "", "a\nb", "\u{e9}\u{1F600}", "tab\there"])?);
        let mut f = vec![
            ("t", t),
            ("f", s(self.u.choose(&["Arial", "", "Missing"])?)),
            ("s", self.num()?),
            ("fc", self.value(Kind::Color)?),
            ("j", J::Int(self.u.int_in_range(0..=6)?)),
            ("lh", self.num()?),
        ];
        if self.chance(1, 3)? {
            f.push(("sc", self.value(Kind::Color)?));
            f.push(("sw", self.num()?));
            f.push(("of", J::Bool(self.u.arbitrary()?)));
        }
        if self.chance(1, 4)? {
            f.push(("sz", self.value(Kind::Vec2)?));
            f.push(("ps", self.value(Kind::Vec2)?));
        }
        if self.chance(1, 6)? {
            f.push(("tr", self.num()?));
            f.push(("ls", self.num()?));
            f.push(("ca", J::Int(self.u.int_in_range(0..=2)?)));
        }
        self.o(f)
    }

    fn text(&mut self) -> Result<J> {
        let d = if self.chance(1, 5)? {
            // Legacy: the document itself, with keys Lottier does not read mixed in.
            match self.document()? {
                J::Obj(mut f) => {
                    if self.u.arbitrary()? {
                        f.push(("jx".into(), self.any(0)?));
                    }
                    J::Obj(f)
                }
                other => other,
            }
        } else {
            let n = self.count(3)?.max(1);
            let mut k = Vec::new();
            for i in 0..n {
                let doc = self.document()?;
                k.push(self.o(vec![("s", doc), ("t", J::Int(i as i64 * 10))])?);
            }
            self.o(vec![("k", J::Arr(k))])?
        };
        let mut f = vec![("d", d)];
        if self.chance(1, 4)? {
            let m = J::Int(self.u.int_in_range(0..=2)?);
            let fm = self.prop(Kind::Scalar)?;
            f.push(("p", self.o(vec![("m", m), ("f", fm)])?));
        }
        if self.chance(1, 3)? {
            let a = self.prop(Kind::Vec2)?;
            f.push(("m", self.o(vec![("a", a), ("g", J::Int(1))])?));
        }
        if self.chance(1, 2)? {
            let n = self.count(2)?;
            let mut anims = Vec::new();
            for _ in 0..n {
                let sel = {
                    let st = self.prop(Kind::Scalar)?;
                    let e = self.prop(Kind::Scalar)?;
                    let o = self.prop(Kind::Scalar)?;
                    let b = J::Int(self.u.int_in_range(1..=3)?);
                    let sh = J::Int(self.u.int_in_range(1..=6)?);
                    self.o(vec![("s", st), ("e", e), ("o", o), ("b", b), ("sh", sh)])?
                };
                let sel = if self.u.arbitrary()? {
                    J::Arr(vec![sel])
                } else {
                    sel
                };
                let style = {
                    let o = self.prop(Kind::Scalar)?;
                    let p = self.prop(Kind::Vec2)?;
                    let fc = self.prop(Kind::Color)?;
                    let t = self.prop(Kind::Scalar)?;
                    self.o(vec![("o", o), ("p", p), ("fc", fc), ("t", t)])?
                };
                anims.push(self.o(vec![("nm", s("A")), ("s", sel), ("a", style)])?);
            }
            f.push(("a", J::Arr(anims)));
        }
        self.o(f)
    }

    // ---------------------------------------------------------------- root

    fn root(&mut self) -> Result<J> {
        let mut assets = Vec::new();
        for i in 0..self.count(2)? {
            let id = format!("comp_{i}");
            self.precomps.push(id.clone());
        }
        for i in 0..self.count(2)? {
            self.images.push(format!("image_{i}"));
        }
        let precomps = self.precomps.clone();
        for id in precomps {
            let layers = self.layers(2)?;
            assets.push(self.o(vec![("id", J::Str(id)), ("layers", layers)])?);
        }
        let images = self.images.clone();
        for id in images {
            let p = s(self.u.choose(&[
                "data:image/png;base64,iVBORw0KGgoAAAANSUhEUg==",
                "data:image/png;base64,iVBORw0K=Ggo",
                "img.png",
                "data:,x",
            ])?);
            assets.push(self.o(vec![
                ("id", J::Str(id)),
                ("w", J::Int(8)),
                ("h", J::Int(8)),
                ("u", s("")),
                ("p", p),
                ("e", J::Int(1)),
            ])?);
        }
        let mut f = vec![
            (
                "v",
                s(self.u.choose(&["5.7.4", "4.0.0", "5.12.1", "4.1.9"])?),
            ),
            ("fr", J::Int(*self.u.choose(&[30, 60, 24])?)),
            ("ip", J::Int(0)),
            ("op", J::Int(60)),
            ("w", J::Int(64)),
            ("h", J::Int(64)),
            ("assets", J::Arr(assets)),
            ("layers", self.layers(0)?),
        ];
        if self.chance(1, 4)? {
            let n = self.count(2)?;
            let mut list = Vec::new();
            for _ in 0..n {
                list.push(self.o(vec![
                    ("fName", s("Arial")),
                    ("fFamily", s("Arial")),
                    ("fStyle", s("Bold")),
                    ("ascent", J::Num(72.5)),
                ])?);
            }
            f.push(("fonts", self.o(vec![("list", J::Arr(list))])?));
        }
        if self.chance(1, 5)? {
            let n = self.count(2)?;
            let mut chars = Vec::new();
            for _ in 0..n {
                let shapes = self.shapes(1)?;
                let data = self.o(vec![("shapes", shapes)])?;
                chars.push(self.o(vec![
                    ("ch", s("A")),
                    ("fFamily", s("Arial")),
                    ("size", J::Int(100)),
                    ("w", J::Num(60.5)),
                    ("data", data),
                ])?);
            }
            f.push(("chars", J::Arr(chars)));
        }
        if self.chance(1, 6)? {
            let n = self.count(2)?;
            let mut m = Vec::new();
            for _ in 0..n {
                let tm = self.num()?;
                m.push(self.o(vec![("cm", s("intro")), ("tm", tm), ("dr", J::Int(10))])?);
            }
            f.push(("markers", J::Arr(m)));
        }
        if self.chance(1, 6)? {
            let p = self.prop(Kind::Color)?;
            let q = self.any(0)?;
            f.push((
                "slots",
                obj(vec![
                    ("s0", obj(vec![("p", p)])),
                    ("s\u{e9}", obj(vec![("p", q)])),
                ]),
            ));
        }
        if self.chance(1, 8)? {
            f.push(("meta", obj(vec![("g", s("gen")), ("a", J::Int(3))])));
        }
        self.o(f)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Scalar,
    Vec2,
    Color,
    Bezier,
    Gradient,
}

// -------------------------------------------------------------------- writing

struct Writer<'a, 'b> {
    u: &'b mut Unstructured<'a>,
    out: String,
}

impl Writer<'_, '_> {
    fn ws(&mut self) -> Result<()> {
        if chance(self.u, 1, 8)? {
            let w = *self.u.choose(&[" ", "\n", "\t", "\r\n", "  "])?;
            self.out.push_str(w);
        }
        Ok(())
    }

    fn string(&mut self, v: &str) -> Result<()> {
        self.out.push('"');
        let escape_all = chance(self.u, 1, 10)?;
        for c in v.chars() {
            match c {
                '"' => self.out.push_str("\\\""),
                '\\' => self.out.push_str("\\\\"),
                '\n' => self.out.push_str("\\n"),
                '\t' => self.out.push_str("\\t"),
                '\r' => self.out.push_str("\\r"),
                '/' if escape_all => self.out.push_str("\\/"),
                c if (c as u32) < 0x20 || (escape_all && !c.is_ascii_alphanumeric()) => {
                    let mut buf = [0u16; 2];
                    for unit in c.encode_utf16(&mut buf) {
                        self.out.push_str(&format!("\\u{unit:04x}"));
                    }
                }
                c => self.out.push(c),
            }
        }
        self.out.push('"');
        Ok(())
    }

    fn value(&mut self, v: &J) -> Result<()> {
        self.ws()?;
        match v {
            J::Null => self.out.push_str("null"),
            J::Bool(b) => self.out.push_str(if *b { "true" } else { "false" }),
            J::Int(i) => match self.u.int_in_range(0..=9)? {
                0 => self.out.push_str(&format!("{i}.0")),
                1 => self.out.push_str(&format!("{i}e0")),
                _ => self.out.push_str(&i.to_string()),
            },
            J::Num(f) if f.is_finite() => {
                if chance(self.u, 1, 6)? {
                    self.out.push_str(&format!("{f:e}"));
                } else {
                    self.out.push_str(&format!("{f}"));
                }
            }
            J::Num(_) => self.out.push('0'),
            J::Raw(r) => self.out.push_str(r),
            J::Str(s) => self.string(s)?,
            J::Arr(items) => {
                self.out.push('[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        self.out.push(',');
                    }
                    self.value(item)?;
                }
                self.ws()?;
                self.out.push(']');
            }
            J::Obj(fields) => {
                self.out.push('{');
                for (i, (k, item)) in fields.iter().enumerate() {
                    if i > 0 {
                        self.out.push(',');
                    }
                    self.ws()?;
                    self.string(k)?;
                    self.ws()?;
                    self.out.push(':');
                    self.value(item)?;
                }
                self.ws()?;
                self.out.push('}');
            }
        }
        self.ws()
    }
}

/// A Lottie document from the fuzzer's bytes: mostly well-formed, sometimes not (see the
/// module documentation).
pub fn lottie(data: &[u8]) -> Vec<u8> {
    let mut u = Unstructured::new(data);
    let mut g = Gen {
        u: &mut u,
        budget: 400,
        precomps: Vec::new(),
        images: Vec::new(),
    };
    let doc = g.root().unwrap_or(J::Obj(Vec::new()));
    let mut w = Writer {
        u: &mut u,
        out: String::new(),
    };
    if w.value(&doc).is_err() {
        // Out of fuzzer bytes while writing: what was written so far is the input.
    }
    let mut bytes = w.out.into_bytes();
    // Sometimes one byte deleted or inserted, so syntax errors also happen deep inside.
    if !bytes.is_empty() && chance(&mut u, 1, 6).unwrap_or(false) {
        let at = u.choose_index(bytes.len()).unwrap_or(0);
        if u.arbitrary().unwrap_or(false) {
            bytes.remove(at);
        } else {
            let b = *u.choose(b",:[]{}\"\\0x.-e \x01").unwrap_or(&b',');
            bytes.insert(at, b);
        }
    }
    bytes
}
