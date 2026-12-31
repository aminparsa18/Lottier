//! The render program: a composition's layers compiled once into draw order with their parent
//! chains resolved, and the per-frame evaluation of which layers draw, where and how opaque.
//! Each precomposition asset is compiled once into its own [`CompProgram`], however many
//! layers draw it (planning.md M5.3).

use alloc::vec;
use alloc::vec::Vec;

use lottier_format::Composition;
use lottier_format::model::{
    AssetKind, BlendMode, Color, LayerId, LayerKind, LayerRange, MatteMode, ShapeRange,
};
use lottier_geom::{Affine, Point, Rect};

use super::transform;
use crate::images::Images;

/// What a layer of the program draws.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum NodeKind {
    /// A shape layer's top-level shape items.
    Shape(ShapeRange),
    /// A solid layer: a `width` x `height` rectangle at the origin in `color`.
    Solid {
        /// `sc`.
        color: Color,
        /// `sw`.
        width: f32,
        /// `sh`.
        height: f32,
    },
    /// A precomposition layer: draws [`Program::comps`]`[comp]` clipped to `width` x
    /// `height` in its own space.
    Precomp {
        /// Index in [`Program::comps`].
        comp: u32,
        /// `w`.
        width: f32,
        /// `h`.
        height: f32,
    },
    /// An image layer: the decoded image of asset `asset` placed by `placement` (image pixels
    /// to layer space), drawn where it lies inside its asset's `w` x `h` box: `rect`.
    Image {
        /// Index of the asset (and of its decoded image).
        asset: u32,
        /// What is drawn, in layer space: the box and the placed image, intersected.
        rect: Rect,
        /// Image pixels to layer space: the `pr` fit.
        placement: Affine,
        /// The part of the image inside `rect`, in image pixels: what may be sampled.
        source: Rect,
    },
    /// Draws nothing, but its transform can be a parent's: null layers, hidden layers and
    /// matte sources no layer uses, precomposition layers without a usable asset, and the
    /// kinds not drawn yet (images in M7, text in M9; audio, cameras and data layers never
    /// draw).
    None,
}

/// The node of an image layer drawing asset `asset`, or [`NodeKind::None`] when it is not an
/// image, was not decoded, or has no area.
fn image_node(comp: &Composition, images: &Images, asset: u32) -> NodeKind {
    let Some(AssetKind::Image {
        width, height, fit, ..
    }) = comp.assets.get(asset as usize).map(|a| &a.kind)
    else {
        return NodeKind::None;
    };
    let Some(image) = images.get(asset) else {
        return NodeKind::None;
    };
    let (iw, ih) = (image.width as f32, image.height as f32);
    let Some(placement) = fit_image(iw, ih, *width, *height, fit.as_deref()) else {
        return NodeKind::None;
    };
    // SVG's `<image>` draws the picture inside its box only: a `slice` fit is cut to the box,
    // and a `meet` fit leaves the rest of the box empty (the paint's edge clamp must not fill
    // it).
    let (p0, p1) = (
        placement.apply(Point::new(0.0, 0.0)),
        placement.apply(Point::new(iw, ih)),
    );
    let rect = Rect::new(
        p0.x.max(0.0),
        p0.y.max(0.0),
        p1.x.min(*width),
        p1.y.min(*height),
    );
    let source = placement.invert().map(|inv| {
        let (a, b) = (
            inv.apply(Point::new(rect.x0, rect.y0)),
            inv.apply(Point::new(rect.x1, rect.y1)),
        );
        Rect::new(a.x, a.y, b.x, b.y)
    });
    if let Some(source) = source
        && rect.x1 > rect.x0
        && rect.y1 > rect.y0
    {
        NodeKind::Image {
            asset,
            rect,
            placement,
            source,
        }
    } else {
        NodeKind::None
    }
}

/// Where an `iw` x `ih` image goes in a `w` x `h` box under SVG's `preserveAspectRatio`
/// `fit`. lottie-web sets the asset's `pr` on its `<image>`, or its renderer's default
/// `xMidYMid slice` when there is none (`SVGRenderer.js`). `none` stretches the image to the
/// box; otherwise it is scaled evenly to fit inside (`meet`) or to cover (`slice`, cut to the
/// box by the fill), and aligned by `xMin`/`xMid`/`xMax` and `YMin`/`YMid`/`YMax`. A value
/// the browser cannot read is ignored there, leaving SVG's own default, `xMidYMid meet`.
/// `None` for an empty box or image.
pub(crate) fn fit_image(iw: f32, ih: f32, w: f32, h: f32, fit: Option<&str>) -> Option<Affine> {
    let positive = |v: f32| v > 0.0 && v.is_finite();
    if !(positive(iw) && positive(ih) && positive(w) && positive(h)) {
        return None;
    }
    let (sx, sy) = (w / iw, h / ih);
    let (ax, ay, slice) = match fit.map(parse_fit) {
        None => (0.5, 0.5, true),
        Some(Some(Fit::None)) => return Some(Affine::scale(sx, sy)),
        Some(Some(Fit::Align { x, y, slice })) => (x, y, slice),
        Some(None) => (0.5, 0.5, false),
    };
    let s = if slice { sx.max(sy) } else { sx.min(sy) };
    let dx = (w - iw * s) * ax;
    let dy = (h - ih * s) * ay;
    Some(Affine::new(s, 0.0, 0.0, s, dx, dy))
}

/// A `preserveAspectRatio` value.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Fit {
    /// `none`.
    None,
    /// Where the image sits in the box along each axis (0 start, 0.5 middle, 1 end), and
    /// whether it covers the box.
    Align { x: f32, y: f32, slice: bool },
}

/// Reads `<align> [meet|slice]` as SVG does; `None` if it is not valid.
fn parse_fit(v: &str) -> Option<Fit> {
    let mut words = v.split_ascii_whitespace();
    let align = words.next()?;
    let slice = match words.next() {
        None | Some("meet") => false,
        Some("slice") => true,
        Some(_) => return None,
    };
    if words.next().is_some() {
        return None;
    }
    if align == "none" {
        return Some(Fit::None);
    }
    let pos = |a: &str| match a {
        "Min" => Some(0.0),
        "Mid" => Some(0.5),
        "Max" => Some(1.0),
        _ => None,
    };
    let x = align
        .strip_prefix('x')
        .and_then(|r| r.get(..3))
        .and_then(pos)?;
    let y = align
        .get(4..)
        .and_then(|r| r.strip_prefix('Y'))
        .and_then(pos)?;
    Some(Fit::Align { x, y, slice })
}

/// A layer's track matte (planning.md D20, D32).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NodeMatte {
    /// `tt`.
    pub(crate) mode: MatteMode,
    /// The matte source's index in [`CompProgram::nodes`].
    pub(crate) source: u32,
}

/// One layer of the program's composition.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Node {
    /// The layer in the composition.
    pub(crate) layer: LayerId,
    /// The parent's index in [`CompProgram::nodes`].
    pub(crate) parent: Option<u32>,
    /// What it draws, by itself or as a matte source.
    pub(crate) kind: NodeKind,
    /// Whether it draws by itself: not hidden and not a matte source (`td`). Either kind
    /// still draws as a matte source (D32).
    pub(crate) drawn: bool,
    /// Its track matte.
    pub(crate) matte: Option<NodeMatte>,
    /// `ip`: first composition frame the layer draws.
    pub(crate) in_point: f32,
    /// `op`: composition frame where it stops drawing.
    pub(crate) out_point: f32,
    /// `bm`.
    pub(crate) blend_mode: BlendMode,
}

impl Node {
    /// Whether the layer draws at composition frame `frame`: `ip <= frame < op`.
    ///
    /// lottie-web tests `ip - st <= f - st < op - st` with `f - st` the layer's local frame
    /// (`RenderableElement.checkLayerLimits`), which is the same; the time stretch does not
    /// enter.
    pub(crate) fn visible_at(&self, frame: f32) -> bool {
        self.in_point <= frame && frame < self.out_point
    }
}

/// A layer to draw at one frame, bottom first.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct LayerInstance {
    /// Index in [`CompProgram::nodes`].
    pub(crate) node: u32,
    /// Layer coordinates to surface pixels: the layer's transform, its parents', then the
    /// viewport's.
    pub(crate) matrix: Affine,
    /// The layer's own opacity, in (0, 1]; parents' opacity is not inherited.
    pub(crate) opacity: f32,
}

/// Every composition of a file compiled for rendering: the root first, then each
/// precomposition asset that a drawn layer uses, once. Built once per file; holds no
/// per-playback state.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Program {
    /// The root at 0, then precompositions.
    pub(crate) comps: Vec<CompProgram>,
}

impl Program {
    /// Compiles the root composition of `comp` and every precomposition it draws.
    ///
    /// Precomposition cycles are broken at load (planning.md D9), so this ends; each asset is
    /// compiled once, so its cost is linear in the file.
    #[cfg(test)]
    pub(crate) fn compile(comp: &Composition) -> Self {
        Self::compile_with(comp, &Images::default())
    }

    /// [`Program::compile`], with the composition's decoded images (image layers whose image
    /// was not decoded draw nothing).
    pub(crate) fn compile_with(comp: &Composition, images: &Images) -> Self {
        let mut asset_comp: Vec<Option<u32>> = vec![None; comp.assets.len()];
        let mut queue = vec![comp.root];
        let mut comps = Vec::new();
        let mut next = 0;
        while let Some(&range) = queue.get(next) {
            comps.push(CompProgram::compile(
                comp,
                images,
                range,
                &mut asset_comp,
                &mut queue,
            ));
            next += 1;
        }
        Self { comps }
    }

    /// The root composition's program.
    pub(crate) fn root(&self) -> Option<&CompProgram> {
        self.comps.first()
    }

    /// Composition `i`.
    pub(crate) fn comp(&self, i: u32) -> Option<&CompProgram> {
        self.comps.get(i as usize)
    }
}

/// One layer list (the root's or a precomposition's) compiled for rendering.
///
/// Read from lottie-web's SVG renderer: layers are drawn from the last in the list to the
/// first (`SVGRendererBase.renderFrame`, `appendElementInPos`); a hidden layer (`hd`) and a matte
/// source (`td`, built into `<defs>` by `SVGBaseElement.createContainerElements`) are not drawn
/// but stay usable as parents; a layer's matrix is its own transform followed by each parent's
/// up the chain (`TransformElement.renderTransform`), while its opacity is its own only (set on
/// its own `<g>`).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct CompProgram {
    /// One per layer, in file order (top first).
    pub(crate) nodes: Vec<Node>,
    /// Nodes whose matrix a frame needs (drawn ones, matte sources and their parents),
    /// parents first.
    eval_order: Vec<u32>,
    /// Nodes that draw, bottom first.
    draw_order: Vec<u32>,
}

impl CompProgram {
    /// Compiles the layer list `root`. A precomposition layer's asset gets the next index in
    /// `queue` (its layer list is appended there) unless `asset_comp` already has one.
    fn compile(
        comp: &Composition,
        images: &Images,
        root: LayerRange,
        asset_comp: &mut [Option<u32>],
        queue: &mut Vec<LayerRange>,
    ) -> Self {
        let layers = comp.layer_slice(root);
        let len = layers.len();
        // The model pairs a matte with a layer of the same list, never the layer itself.
        let matte_of = |layer: &lottier_format::model::Layer, me: usize| {
            let m = layer.matte?;
            let source = m.source.0.checked_sub(root.start)?;
            ((source as usize) < len && source as usize != me).then_some(NodeMatte {
                mode: m.mode,
                source,
            })
        };
        let mut is_source = vec![false; len];
        for (i, layer) in layers.iter().enumerate() {
            if let Some(slot) =
                matte_of(layer, i).and_then(|m| is_source.get_mut(m.source as usize))
            {
                *slot = true;
            }
        }
        let nodes: Vec<Node> = layers
            .iter()
            .zip(root.ids())
            .enumerate()
            .map(|(i, (layer, id))| {
                // The model resolves parents within the same layer list; anything else is
                // dropped (it cannot happen, but the program never indexes out of range).
                let parent = layer
                    .parent
                    .and_then(|p| p.0.checked_sub(root.start))
                    .filter(|&p| (p as usize) < len);
                let drawn = !layer.hidden && !layer.is_matte_source;
                // A hidden layer or a `td` layer still draws as a matte source (D32).
                let used = drawn || is_source.get(i).copied().unwrap_or(false);
                let kind = match &layer.kind {
                    LayerKind::Shape { shapes } if used => NodeKind::Shape(*shapes),
                    LayerKind::Solid {
                        color,
                        width,
                        height,
                    } if used => NodeKind::Solid {
                        color: *color,
                        width: *width,
                        height: *height,
                    },
                    LayerKind::Precomp {
                        asset: Some(a),
                        width,
                        height,
                    } if used => match precomp_index(comp, *a, asset_comp, queue) {
                        Some(i) => NodeKind::Precomp {
                            comp: i,
                            width: *width,
                            height: *height,
                        },
                        None => NodeKind::None,
                    },
                    LayerKind::Image { asset: Some(a) } if used => image_node(comp, images, a.0),
                    _ => NodeKind::None,
                };
                Node {
                    layer: id,
                    parent,
                    kind,
                    drawn,
                    matte: matte_of(layer, i),
                    in_point: layer.in_point,
                    out_point: layer.out_point,
                    blend_mode: layer.blend_mode,
                }
            })
            .collect();

        let draw_order: Vec<u32> = (0..len as u32)
            .rev()
            .filter(|&i| {
                nodes
                    .get(i as usize)
                    .is_some_and(|n| n.drawn && n.kind != NodeKind::None)
            })
            .collect();
        // Matte sources need their matrices too.
        let needed: Vec<u32> = draw_order
            .iter()
            .copied()
            .chain((0..len as u32).filter(|&i| is_source.get(i as usize).copied().unwrap_or(false)))
            .collect();
        let eval_order = eval_order(&nodes, &needed);
        Self {
            nodes,
            eval_order,
            draw_order,
        }
    }

    /// Appends the layers drawn at `frame` (in this composition's time), bottom first, to
    /// `out`, their matrices followed by `outer` (the precomposition layer's matrix, or the
    /// viewport's for the root). `world` is scratch space for every node's matrix: this
    /// composition's take the entries from its length on, and are left there, so a caller
    /// drawing nested compositions keeps one stack. Both are kept by the caller, so a steady
    /// state allocates nothing.
    pub(crate) fn evaluate(
        &self,
        comp: &Composition,
        frame: f32,
        outer: Affine,
        world: &mut Vec<Affine>,
        out: &mut Vec<LayerInstance>,
    ) {
        let base = world.len();
        world.resize(base + self.nodes.len(), Affine::IDENTITY);
        let Some(world) = world.get_mut(base..) else {
            return;
        };
        for &i in &self.eval_order {
            let Some(node) = self.nodes.get(i as usize) else {
                continue;
            };
            let Some(layer) = comp.layer(node.layer) else {
                continue;
            };
            let local = transform::oriented_matrix(&layer.transform, layer.auto_orient, frame);
            let m = match node.parent.and_then(|p| world.get(p as usize)) {
                Some(&parent) => local.then(parent),
                None => local,
            };
            if let Some(w) = world.get_mut(i as usize) {
                *w = m;
            }
        }
        for &i in &self.draw_order {
            if let Some(inst) = self.instance(comp, i, frame, outer, world) {
                out.push(inst);
            }
        }
    }

    /// Node `i` as drawn at `frame`, its matrix read from `world` (this composition's
    /// matrices, as [`CompProgram::evaluate`] leaves them) then `outer`; `None` when it draws
    /// nothing then: out of its range, or fully transparent (lottie-web hides it too, with its
    /// default `hideOnTransparent`). A matte source's instance, too.
    pub(crate) fn instance(
        &self,
        comp: &Composition,
        i: u32,
        frame: f32,
        outer: Affine,
        world: &[Affine],
    ) -> Option<LayerInstance> {
        let node = self.nodes.get(i as usize)?;
        if !node.visible_at(frame) {
            return None;
        }
        let layer = comp.layer(node.layer)?;
        let opacity = transform::opacity(&layer.transform, frame);
        if opacity <= 0.0 {
            return None;
        }
        let &m = world.get(i as usize)?;
        Some(LayerInstance {
            node: i,
            matrix: m.then(outer),
            opacity,
        })
    }
}

/// The program index of precomposition asset `a`, queueing its layers the first time; `None`
/// when it is not a precomposition (the model resolves `refId` only to precompositions, so
/// this is a guard).
fn precomp_index(
    comp: &Composition,
    a: lottier_format::model::AssetId,
    asset_comp: &mut [Option<u32>],
    queue: &mut Vec<LayerRange>,
) -> Option<u32> {
    let slot = asset_comp.get_mut(a.0 as usize)?;
    if let Some(i) = *slot {
        return Some(i);
    }
    let AssetKind::Precomp { layers, .. } = comp.asset(a)?.kind else {
        return None;
    };
    let i = u32::try_from(queue.len()).ok()?;
    queue.push(layers);
    *slot = Some(i);
    Some(i)
}

/// The nodes `draw_order` needs a matrix for, each after its parent.
///
/// Parent links have no cycles (the model breaks them at load, planning.md D9); a walk still
/// stops after `nodes.len()` steps, so a cycle could not loop forever.
fn eval_order(nodes: &[Node], draw_order: &[u32]) -> Vec<u32> {
    let mut queued = alloc::vec![false; nodes.len()];
    let mut order = Vec::new();
    let mut chain = Vec::new();
    for &start in draw_order {
        // Walk up to the first queued ancestor (or the root), then queue the chain top down.
        chain.clear();
        let mut at = Some(start);
        while let Some(i) = at {
            if queued.get(i as usize).copied().unwrap_or(true) || chain.len() >= nodes.len() {
                break;
            }
            chain.push(i);
            at = nodes.get(i as usize).and_then(|n| n.parent);
        }
        for &i in chain.iter().rev() {
            if let Some(q) = queued.get_mut(i as usize) {
                *q = true;
            }
            order.push(i);
        }
    }
    order
}

#[cfg(test)]
mod tests {

    #[test]
    fn image_fits() {
        use super::fit_image;
        let f = |fit| fit_image(16.0, 12.0, 40.0, 40.0, fit).unwrap();
        // Missing: lottie-web's `xMidYMid slice` (covers: scale 40/12, centred across).
        let s = 40.0 / 12.0;
        assert_eq!(
            f(None),
            Affine::new(s, 0.0, 0.0, s, (40.0 - 16.0 * s) / 2.0, 0.0)
        );
        assert_eq!(
            f(Some("xMidYMid meet")),
            Affine::new(2.5, 0.0, 0.0, 2.5, 0.0, 5.0)
        );
        assert_eq!(
            f(Some("xMaxYMin meet")),
            Affine::new(2.5, 0.0, 0.0, 2.5, 0.0, 0.0)
        );
        assert_eq!(
            f(Some("xMaxYMax")),
            Affine::new(2.5, 0.0, 0.0, 2.5, 0.0, 10.0)
        );
        assert_eq!(
            f(Some("xMinYMax slice")),
            Affine::new(s, 0.0, 0.0, s, 0.0, 0.0)
        );
        assert_eq!(
            f(Some("xMaxYMid slice")),
            Affine::new(s, 0.0, 0.0, s, 40.0 - 16.0 * s, 0.0)
        );
        assert_eq!(f(Some("none")), Affine::scale(2.5, 40.0 / 12.0));
        // Unreadable: SVG's own default, `xMidYMid meet`.
        for bad in [
            "",
            "middle",
            "xMidYMid cover",
            "xMidYMid meet x",
            "xMidyMid",
        ] {
            assert_eq!(
                f(Some(bad)),
                Affine::new(2.5, 0.0, 0.0, 2.5, 0.0, 5.0),
                "{bad:?}"
            );
        }
        assert!(fit_image(0.0, 12.0, 40.0, 40.0, None).is_none());
        assert!(fit_image(16.0, 12.0, 40.0, f32::NAN, None).is_none());
    }

    use super::*;
    use alloc::format;
    use alloc::string::String;
    use lottier_format::LoadOptions;
    use lottier_geom::Point;

    /// A layer as JSON: `ty`, `ind`, extra keys (each starting with a comma).
    fn layer(ty: u32, ind: u32, extra: &str) -> String {
        let body = match ty {
            1 => r##","sc":"#ff0000","sw":10,"sh":20"##,
            4 => r#","shapes":[]"#,
            _ => "",
        };
        format!(r#"{{"ty":{ty},"ind":{ind},"ip":0,"op":10,"st":0,"ks":{{}}{body}{extra}}}"#)
    }

    fn comp(layers: &[String]) -> Composition {
        let json = format!(
            r#"{{"v":"5.7.4","fr":30,"ip":0,"op":10,"w":100,"h":100,"layers":[{}]}}"#,
            layers.join(",")
        );
        lottier_format::parse_json(json.as_bytes(), &LoadOptions::default()).unwrap()
    }

    fn drawn(c: &Composition, frame: f32) -> Vec<LayerInstance> {
        let p = Program::compile(c);
        let (mut world, mut out) = (Vec::new(), Vec::new());
        p.root()
            .unwrap()
            .evaluate(c, frame, Affine::IDENTITY, &mut world, &mut out);
        out
    }

    fn inds(c: &Composition, frame: f32) -> Vec<i64> {
        let p = Program::compile(c);
        drawn(c, frame)
            .iter()
            .map(|l| {
                let node = &p.root().unwrap().nodes[l.node as usize];
                c.layer(node.layer).unwrap().index.unwrap()
            })
            .collect()
    }

    #[test]
    fn draws_last_layer_first_and_skips_what_does_not_draw() {
        let c = comp(&[
            layer(4, 1, ""),
            layer(1, 2, ""),
            layer(3, 3, ""),                // null
            layer(4, 4, r#","hd":true"#),   // hidden
            layer(4, 5, r#","td":1"#),      // matte source
            layer(4, 6, r#","tt":1"#),      // matted by 5: drawn (mattes are M5)
            layer(0, 7, r#","refId":"x""#), // precomposition without its asset
            layer(2, 8, ""),                // image: M7
            layer(5, 9, ""),                // text: M9
            layer(6, 10, ""),               // audio
            layer(13, 11, ""),              // camera
            layer(99, 12, ""),              // unknown
        ]);
        assert_eq!(inds(&c, 0.0), [6, 2, 1]);
    }

    #[test]
    fn visibility_range() {
        let c = comp(&[
            layer(4, 1, r#","ip":5,"op":8"#),
            // `st` shifts local time, not the range.
            layer(4, 2, r#","ip":2,"op":4,"st":3"#),
        ]);
        for (frame, want) in [
            (0.0, &[][..]),
            (1.9, &[]),
            (2.0, &[2][..]),
            (3.9, &[2]),
            (4.0, &[]),
            (5.0, &[1]),
            (7.999, &[1]),
            (8.0, &[]),
        ] {
            assert_eq!(inds(&c, frame), want, "frame {frame}");
        }
    }

    #[test]
    fn parents_compose_matrices_not_opacity() {
        // 3 is a child of 2, a child of 1 (a null); 1 comes after its children in the file.
        let c = comp(&[
            layer(4, 3, r#","parent":2,"ks":{"p":{"k":[1,0]},"o":{"k":50}}"#),
            layer(4, 2, r#","parent":1,"ks":{"r":{"k":90},"o":{"k":20}}"#),
            layer(3, 1, r#","ks":{"p":{"k":[10,20]},"s":{"k":[200,200]}}"#),
        ]);
        let out = drawn(&c, 0.0);
        assert_eq!(out.len(), 2);
        // Bottom first: layer 2, then layer 3.
        let (l2, l3) = (out[0], out[1]);
        assert_eq!((l2.opacity, l3.opacity), (0.2, 0.5));
        // Layer 3's origin: translate (1, 0), rotate 90° → (0, 1), scale 2 → (0, 2),
        // translate (10, 20) → (10, 22).
        let p = l3.matrix.apply(Point::new(0.0, 0.0));
        assert!(
            (p.x - 10.0).abs() < 1e-5 && (p.y - 22.0).abs() < 1e-5,
            "{p:?}"
        );
        let p = l2.matrix.apply(Point::new(1.0, 0.0));
        assert!(
            (p.x - 10.0).abs() < 1e-5 && (p.y - 22.0).abs() < 1e-5,
            "{p:?}"
        );
    }

    #[test]
    fn hidden_and_matte_layers_still_parent() {
        let c = comp(&[
            layer(4, 1, r#","parent":2"#),
            layer(4, 2, r#","hd":true,"ks":{"p":{"k":[5,6]}}"#),
        ]);
        let out = drawn(&c, 0.0);
        assert_eq!(out.len(), 1);
        assert_eq!(
            out[0].matrix.apply(Point::new(0.0, 0.0)),
            Point::new(5.0, 6.0)
        );
    }

    #[test]
    fn transparent_layers_are_skipped() {
        let c = comp(&[
            layer(4, 1, r#","ks":{"o":{"k":0}}"#),
            layer(4, 2, r#","ks":{"o":{"k":-5}}"#),
            layer(4, 3, r#","ks":{"o":{"k":0.5}}"#),
        ]);
        assert_eq!(inds(&c, 0.0), [3]);
    }

    #[test]
    fn viewport_comes_last() {
        let c = comp(&[layer(4, 1, r#","ks":{"p":{"k":[10,0]}}"#)]);
        let p = Program::compile(&c);
        let (mut world, mut out) = (Vec::new(), Vec::new());
        p.root()
            .unwrap()
            .evaluate(&c, 0.0, Affine::scale(2.0, 2.0), &mut world, &mut out);
        assert_eq!(
            out[0].matrix.apply(Point::new(1.0, 0.0)),
            Point::new(22.0, 0.0)
        );
    }

    #[test]
    fn eval_order_has_parents_first_and_only_what_is_needed() {
        // 1 -> 2 -> 3 (parents); 4 is an unused null; 5 draws with no parent.
        let c = comp(&[
            layer(4, 1, r#","parent":2"#),
            layer(3, 2, r#","parent":3"#),
            layer(3, 3, ""),
            layer(3, 4, ""),
            layer(4, 5, ""),
        ]);
        let p = Program::compile(&c);
        let p = p.root().unwrap();
        assert_eq!(p.draw_order, [4, 0]);
        assert_eq!(p.eval_order, [4, 2, 1, 0]);
    }

    #[test]
    fn steady_state_keeps_buffers() {
        let c = comp(&[layer(4, 1, ""), layer(4, 2, "")]);
        let p = Program::compile(&c);
        let p = p.root().unwrap();
        let (mut world, mut out) = (Vec::new(), Vec::new());
        p.evaluate(&c, 0.0, Affine::IDENTITY, &mut world, &mut out);
        let (wp, op) = (world.as_ptr(), out.as_ptr());
        world.clear();
        out.clear();
        p.evaluate(&c, 1.0, Affine::IDENTITY, &mut world, &mut out);
        assert_eq!((world.as_ptr(), out.as_ptr()), (wp, op));
    }
}
