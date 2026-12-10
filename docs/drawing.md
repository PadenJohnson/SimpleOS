# How Solon draws: coordinates, vector layouts, and shapes by distance

*Started 2026-12-10. Source: [`src/math/geom.rs`](../src/math/geom.rs) (the coordinate
systems), [`src/math/sdf.rs`](../src/math/sdf.rs) (shapes by distance), `gfx::Canvas::shape`,
`soft_shadow` and `gfx::Scaled` in [`src/gfx.rs`](../src/gfx.rs); checks: `tools/mathtest
shapes`, and `tools/edittest layout <folder>` for the pictures below.*

## One coordinate system

Solon draws in many spaces: the screen, a window's layout, a PDF page, a font's glyphs, the
3D world, Vulkan's clip space, textures, the physics' plane. Each had its conventions written
down where it was used, if at all, and its own copy of the arithmetic: 3D vectors were
added, dotted and crossed in six places (the 3D core, both physics engines, the cloth and
jelly solver, the laws of motion, the icons), and PDF and the fonts each kept their own 2D
transforms. Now one file says, for every space, where its origin is, which way each axis
points and what its unit is (`math::geom`), and holds the one copy of:

- **vectors** of any length in either precision (`f32` for graphics, `f64` for the physics
  and the sky): add, scale, dot, cross, length, normalize, lerp, perp, turn;
- **2D transforms** in PDF's order (`[a b c d e f]`): composed, applied, inverted, a line's
  width through them, moves, enlargements, turns;
- **boxes** (`Box2`): union, intersection, the box round a turned one, the whole pixels it
  touches;
- **4 × 4 matrices** with Vulkan's conventions (moved from the 3D core, which uses them as
  before), and the turn from the 3D Editor's Z-up world (Blender's) into the 3D core's Y-up;
- **units**: layout pixels to device pixels at Settings > Size's three sizes (edges map so
  that things laid out edge to edge still meet), points, millimetres and pixels on paper,
  and a page's points (y up) to a picture's pixels (y down).

The table at the top of `geom.rs` is the reference. Switching the copies over changed no
result: every number `tools/mathtest` prints for the physics engines (towers, pyramids,
dominoes, 150 shapes poured) is the same to the last digit, only the timings differ.

**How vectors are laid out in memory.** A single point is an array, three numbers side by
side, as model files and vertex buffers hold them. Work over many points (a row of pixels, a
mesh's corners, particles) is laid out four of each number together (`f4`: x0..x3, then
y0..y3), so each instruction does four points in the vector registers (NEON on the Pi, SSE2
on a PC). The new shape code works that way; `f4` gained division, square roots and rounding
down for it.

## Vector layouts

**What Solon does today.** A window's code places everything in whole pixels. At Settings >
Size's Large and Extra large, the desktop is drawn at its normal size and the finished
picture is enlarged on its way to the screen, by 1.5 or 2, with nearest-neighbour sampling.
At 1.5 times that doubles every other pixel: letters' strokes come out uneven, curves become
stairs, and every edge is as soft as it was at the small size, now twice as wide.

**A vector layout** keeps the window's layout exactly as it is (the same numbers in the
code) and draws it at the screen's own pixels: rectangles on whole device pixels, rounded
shapes and shadows from their geometry, words from their outlines at the size they'll show.
`gfx::Scaled` does that over any canvas: the same calls as `Canvas` (`fill_rect`,
`round_rect`, `outline_rect`, `circle`, `line`, `elevation`, `text`), in layout pixels.

![The same window: normal size; 1.5 times enlarged as today; 1.5 times drawn from its layout; 2 times enlarged; 2 times drawn](drawing-layout.png)

*The same window, laid out once: at normal size; at 1.5 times enlarged as the screen does it
now, and drawn from its layout; at 2 times, the same two ways.*

![A rounded corner and the word "Open" at 1.5 times, each pixel shown six times: enlarged, then drawn](drawing-zoom.png)

*At 1.5 times, each pixel shown six times wide: the card's corner and the button's word,
enlarged (left of each pair) and drawn (right).*

At normal size the layout drawn this way looks the same as the plain calls (the words are
identical; the shadow is a true Gaussian blur now, 6% lighter in all, as dark at its
darkest).

**What it would take for the whole desktop** (not done yet): the desktop's canvas at the
screen's own size; the shell (dock, title bars, menus, notices, the Applications menu)
drawn through `Scaled`; the pointer's place turned into layout pixels for everything that
asks where a click was (the layout doesn't change, so nothing else about input does). Apps
would take it up one at a time, by their program saying they can: about 40 files write
pixels straight into a picture (photos, the 3D views, Paint, the games' artwork) and need
those parts told the device size; an app that hasn't said so is drawn at layout size and
enlarged as now, so nothing breaks on the way.

## Shapes by distance: what comes after vectors

Vector graphics describe a shape by its outline and fill it by working out how much of each
pixel the outline covers (`raster.rs` does that exactly, for fonts and PDF). It's
resolution-independent, but everything beyond the fill is another pass over pixels: a
shadow is a blur, an outline is a second path, a glow another blur.

A **distance field** describes a shape by a function: for any point, how far it is from the
edge (negative inside). That one number gives:

- **the edge at any position, size or scale**: a pixel's share inside is ½ − d (exactly the
  area covered for an edge along its sides); nothing has to sit on whole pixels, so things
  can move smoothly by fractions of a pixel and be drawn at 1.5 times as sharp as at 1;
- **the outline**, any width, from |d| − w/2;
- **soft shadows worked out, not blurred**: for a rounded box, the Gaussian's integral across
  each row is exact (erf), summed down a few rows' worth (Evan Wallace's method, with the
  slices weighted by the Gaussian's own share and spaced by squares towards a round top or
  bottom, where the shape's width grows as a square root); a box smaller than its blur casts
  a fainter shadow, as a real blur does;
- **combinations**: union and intersection are min and max of the distances; rounding is
  subtracting a radius.

Every pixel is worked out on its own, so the work spreads over all the cores and runs four
pixels at a time; and these are exactly the formulas a graphics chip's pixel shader runs, so
the same shapes can move onto the render engine later. Only the edges are worked out: inside
a shape `solid` gives the whole pixels to fill, and a box's straight rows share one row's
edges.

Measured with `tools/mathtest shapes` on the Raspberry Pi 4 (one core):

| | |
|---|---|
| A pixel's share at an edge, against 256 points in it (121 shapes at fractions of a pixel) | within 0.066 where no curve is tighter than 2 px, 0.117 for hairlines and tighter curves, 0.0018 on average |
| A rounded box moved by quarter pixels | its area the same to 0.08%; a ring's to 0.03% |
| Soft shadows against the shape blurred by a true Gaussian | within 0.0041 (about one shade of 255); their darkness in all to 0.7% |
| erf | within 1.3e-6 (Abramowitz and Stegun 7.1.28, no exponentials) |
| An 800 × 600 window's rounded box, at a fraction of a pixel | 1.07 ms (its pixels simply filled: 0.51 ms) |
| Its soft shadow (sigma 14, 920 × 700 pixels) | 4.8 ms (worked out at every other pixel each way for blurs of sigma 10 and more, within a third of a shade) |

**Where distances stop.** A glyph or a PDF path has no cheap distance function, so text and
arbitrary outlines stay vector (exact coverage). The way forward for them is the same idea
precomputed: a glyph's distance field kept once (multi-channel, so corners stay sharp) and
drawn at any size without rasterizing again. In 3D, the counterparts are ray-marched
distance fields (smooth combinations of solids, for modelling) and Gaussian splats (scenes
captured from photos); the 3D core's path tracer already draws by rays.

**The recommendation**, and the order to do it in: layouts in layout pixels; boxes, circles,
lines, outlines, shadows and glows as distances; words and outlines as vectors; photos
resampled; all of it drawn at the screen's own pixels, in bands on every core, and on the
render engine where Solon has one. Then the desktop at native resolution as above, the shell
first, apps as they say they can.
