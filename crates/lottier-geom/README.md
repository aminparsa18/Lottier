# lottier-geom

The `f32` geometry of [Lottier](https://github.com/aminparsa18/Lottier): points, affine
transforms, paths of lines and cubic beziers, flattening, path measuring, trim paths, dashing,
stroke outlines (caps, joins, miter limit), round corners, and Lottie's rectangle, ellipse and
polystar shapes with lottie-web's point placement.

Nothing allocates per call once its buffers have grown. `no_std` with `alloc` (float functions
from `libm` without the default `std` feature). MIT licence.
