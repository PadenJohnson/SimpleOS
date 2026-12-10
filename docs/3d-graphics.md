# 3D graphics: Solon's own core, shaped like Vulkan

*Started 2026-12-03. Source: [`src/g3d`](../src/g3d); tests: [`tools/g3dtest`](../tools/g3dtest);
used by the 3D Viewer and the 3D Editor, which run separately on the app engine
([`apps/models`](../apps/models)).*

## The question, and the answer

The question was whether Solon should get a graphics language of its own that can be turned
into the common ones: Vulkan, DirectX, Proton.

A language of Solon's own would be the wrong thing to build: nothing is written for it, and
every program, shader and tool would need translating both ways for ever. The other way
round is what works, and it is how the rest of the world already fits together:

- **Vulkan** is the open standard. Its model (a vertex stage, clipping, rasterizing, a
  fragment stage, depth and blending, shaders as SPIR-V) is also Direct3D 12's, Metal's and
  WebGPU's, give or take names.
- **DirectX** runs on Vulkan today through open-source translators: DXVK (Direct3D 8 to 11)
  and VKD3D-Proton (Direct3D 12). DirectX's shader language, HLSL, compiles to SPIR-V.
- **Proton** is Wine (an open-source rewrite of the Windows system that games call) plus
  those translators. It needs a Vulkan underneath, and a system that can load and run
  Windows programs.

So the best option is for Solon's graphics core to *be* Vulkan's model, rule for rule.
Then everything above translates onto it with tools that exist, and nothing has to be
invented twice. That is what `g3d` is.

What it honestly isn't, and what stands between Solon and a Windows game:

1. **Programs.** Everything in Solon is one program today; nothing is loaded and run from
   a file. Vulkan applications, let alone Wine, need that first.
2. **A graphics chip doing the work.** `g3d` draws with the processor. It works on every
   PC, driver or none, and it is fast enough for models and simple scenes, not for games.
   A chip's 3D side needs a driver per family, and on NVIDIA's newer chips NVIDIA's signed
   firmware as well (see [graphics.md](graphics.md)).
3. **For Proton, Windows itself**, as Wine rebuilds it: thousands of functions on top of
   an ordinary operating system's files, threads and memory.

Each is years of work for a team. The core comes first in any order, which is why it's here.

## What there is (stage 1)

| Vulkan | In `g3d` |
|---|---|
| Graphics pipeline state (`VkPipeline...CreateInfo`) | `Pipeline`: triangle list or strip, which side is culled, which winding is the front, depth test, write and comparison, blending (replace, alpha, add) |
| Render pass attachments | `Target`: rows of X8R8G8B8 colour, and 32-bit float depth |
| `VkViewport` | `Viewport`, with the specification's transform |
| Vertex and index buffers | A slice of the shader's `Vertex` type; a slice of `u32` |
| Vertex and fragment shader modules, uniforms | A type implementing `Shader`: `vertex()` returns the clip-space position and up to four interpolated vectors (the `Location` outputs), `fragment()` a colour or nothing (`discard`); its fields are the uniforms |
| Sampled image and sampler | `Texture` and `Sampler` (nearest or linear, repeat or clamp) |
| `vkCmdDraw`, `vkCmdDrawIndexed` | `draw()` |

The rules that decide which pixels come out are Vulkan's, exactly:

- clip space with **y down** and depth **0 (near) to 1 (far)**; clipping to all six sides
  of the view volume before the divide by w;
- a pixel is covered when its centre is inside; a centre exactly on an edge goes to the
  triangle whose **top or left** edge it is. Corners are snapped to 1/16 pixel and the test
  is done in whole numbers, so two triangles sharing an edge never both draw a pixel and
  never leave one out;
- facing from the sign of the area in framebuffer coordinates, by the specification's
  formula (its tutorial's triangle is clockwise here too);
- interpolated values are **perspective-correct**; depth is linear in screen space.

Shaders are Rust for now, compiled into Solon like everything else. `Lit` is the one that
comes with it: a far-away light, some light from everywhere, a highlight, an optional
texture.

**All the cores.** Vertices are shaded in chunks, a chunk a core. The picture is then cut
into horizontal bands; each core rasterizes whole bands, every triangle in the order it was
drawn, so the picture is the same bit for bit however many cores take part (the tests
compare one against four).

**Models.** `mesh.rs` makes a cube, a ball and a ring, and reads the two formats nearly
every 3D program writes: STL (text and binary; what 3D printers take) and Wavefront OBJ
(points, normals, texture coordinates, faces of any number of corners, negative indices).
Models without normals get them, smoothed where the surface curves and kept sharp at edges.

## Stage 2: what an editor needs, and the 3D Editor (2026-12-04)

**In the core:**
- **Lines and points** (`Topology::LineList`, `LineStrip`, `PointList`): clipped in clip
  space like triangles (as a range of the line's parameter), then one pixel per column, or
  per row if steeper, along the longer direction, as Bresenham lines are; the far end is left
  out, so a strip's segments meet without drawing a pixel twice. Width in whole pixels.
  Points are squares of `point_size` pixels. Depth and varyings are interpolated as for
  triangles (perspective-correct), and the fragment stage, depth test and blending are the
  same. They run on the core that asks: there are few of them.
- **Depth bias**: a constant added to each fragment's depth before the test, so edges and
  points drawn on their own faces aren't hidden by them (a simpler form of Vulkan's
  `depthBiasConstantFactor`, in depth units; the editor works out a pixel and a half's
  worth for its camera).
- **Orthographic projection**, a view matrix from its directions, Euler angles to a
  matrix and back, turning about any axis.
- `Lit` takes a normal matrix of its own, right for things stretched unevenly.

**Editable meshes** (`g3d/poly.rs`): points shared between faces of any number of corners,
as Blender keeps them. Plane, cube, ball (32 x 16), cylinder, cone and ring at Blender's
sizes; drawn flat or smooth (a corner's normal averages the faces round it that bend less
than about 40 degrees, so a cylinder keeps its rims). Operations on the chosen points:
**extrude** (the whole faces chosen are pulled out as one block: their points copied, the
faces moved to the copies, the block's rim joined by new side faces), **subdivide** (each
face cut through its edges' middles; the neighbours get the middle points too, so no gap
opens), **merge** at the middle, **delete** (points and the faces using them), **flip**.
Files: OBJ with an object per "o", faces kept as they are, the colour as the material's
name (`colour_rrggbb`) and smooth shading as `s 1`, turned from OBJ's y-up to the editor's
z-up and back as Blender does; binary STL for printing.

**The 3D Editor** (`editor3d.rs`) works the way Blender does, so what people learn in one
works in the other: Object and Edit mode (Tab); click to choose (Shift adds), B for a box,
A for all; the Move, Rotate and Scale tools with handles to drag, and G, R, S with X, Y or
Z for one direction, a typed number for an exact amount, Enter or a click to finish, Esc or
the right button to go back; Shift+D copies, X deletes, E extrudes, H hides; the number
pad's views and 5 for orthographic; the middle button turns the view and the wheel zooms.
Because many people have no middle button (laptops), dragging empty space also turns the
view and Shift+drag moves it, and everything has a button too. Choosing is exact: a ray
through the pixel against every triangle in the thing's own space (Möller and Trumbore),
and in Edit mode the nearest point whose depth isn't behind what was drawn there. The
outline of a chosen thing is its silhouette, worked out each picture: the edges between a
face turned to the viewer and one turned away. The picture is only drawn again when
something changed. Undo keeps 48 steps.

Checked in QEMU by driving it: adding a ball, moving it with G, choosing the cube's top
face and extruding it with E, saving (the OBJ and STL were read back on the Pi: the right
points and faces, y up, and the STL closed, every edge used once each way), opening that
file into a fresh scene, the top view from the axis balls, R Z 45 typed, undo and redo,
dragging the X handle, S Z 2, Shift+D, typing -2.5 into a field, hiding, A and S on the
points, subdividing, deleting and undoing, and the 3D Viewer's Edit button handing the vase
over.

## Stage 3: ray tracing, real materials and light, a rendered view (2026-12-05)

![The 3D Editor's Rendered view: a red cube, a gold ball mirroring it, a blue glass ring and a lamp lighting the floor](screenshots/editor3d.jpg)

*The 3D Editor's Rendered view after twelve samples: plastic, gold that mirrors the cube
beside it, glass, and a lamp lighting the floor and the cube's side. (Taken in the emulator
the screenshots are made in, hence the rays a second in its corner; see the figures below.)*

The rasterizer answers "which pixels does this triangle cover". Everything that makes a
picture look real is the other question, "what does this ray hit": shadows (is the sun
visible from here), reflections, light bouncing from one thing onto the next, the view
through glass. Graphics chips have answered it in hardware since 2018 (what "RTX" means),
through Vulkan's ray tracing extensions and Direct3D's DXR, which map onto each other one
for one. `g3d` now has that model too, carried out by the processor like the rest.

| Vulkan | In `g3d` |
|---|---|
| Bottom-level acceleration structure (`VK_KHR_acceleration_structure`) | `rt::Blas`: a mesh's triangles under a tree of boxes, built by the surface-area heuristic |
| Top-level structure, `VkAccelerationStructureInstanceKHR` | `rt::Tlas` of `rt::Instance`s: a mesh, its matrix, the application's own number, an 8-bit mask. Moving a thing rebuilds only this level |
| Ray queries (`VK_KHR_ray_query`), ray flags, hit attributes | `Tlas::trace`: nearest hit or any hit, back or front faces left out; gives the distance, instance, triangle, the two weights and which side |
| The ray tracing pipeline's stages (`VK_KHR_ray_tracing_pipeline`): ray generation, closest hit, miss | `path`: a path tracer with those stages filled in |
| A floating-point colour attachment | `Target::hdr`: light with no upper limit, developed afterwards |
| Mip levels, `maxAnisotropy`, `textureGrad`, `dFdx`/`dFdy` | `Texture::with_mips`, `Sampler::anisotropy`, `Texture::sample_grad`, `Shader::fragment_d` |

**Rays that don't leak.** The triangle test is the watertight one (Woop, Benthin and
Wald): a ray exactly through an edge two triangles share hits one of them, never neither,
because both work the edge out from the same numbers. It's the ray tracer's counterpart of
the top-left rule, and for the same reason: a closed thing must have no pinholes.

**Materials** (`pbr`) are glTF's metallic-roughness ones, which Blender's Principled BSDF,
the game engines and the files they exchange all share: base colour, metallic, roughness,
light given off, and clear glass with an index of refraction. The surface is the usual
microfacet model (GGX, Smith's shadowing, Schlick's Fresnel) over a matt layer. Light is
kept linear and without limit; the picture is developed at the end by a film curve (ACES)
and turned to sRGB.

**The sky** is a dome shading from horizon to zenith, the ground's colour below, and a sun
with an angular size (which is what makes shadows soft-edged).

**The path tracer** follows each pixel's light backwards: from the eye through a random
place in the pixel (edges come out smooth by themselves), to the first surface; from there
one ray to somewhere on the sun's disc (lit, or in shadow; clear glass in the way tints
it), and one onward, reflected, scattered or bent through glass as the material makes
likely, up to five turns (eight with glass). One such path a pixel is a sample; samples
are averaged. Nothing is faked: soft shadows, reflections of reflections, coloured light
thrown by a red wall, a lamp lighting its surroundings and the view through a glass ball
are all the same few rules. Every pixel's random numbers depend only on where it is and
which sample it is, so the picture is the same to the last bit on one core or sixteen.
A lens (an aperture and a distance in focus) blurs what's nearer or further.

**Usable while it works.** A picture of one sample is grainy, and hundreds take seconds
to minutes on a processor. So (`path::Progressive`): any change is answered at once with
one sample at a third of the size, its grain filtered out; then the full picture is traced
a few rows at a time, each time the window is drawn, and shown again after 1, 2, 4, 8 and
16 samples (with less and less filtering) and every sixteen after that, up to 256. The
size traced at follows the memory that's free.

**The grain filter** (`post::denoise`) is the wavelet filter real-time ray tracing uses
(à-trous, the idea behind SVGF): five passes of a small blur with its taps 1, 2, 4, 8 and 16
pixels apart, stopped at edges by what the film recorded of each pixel's first surface (its
colour, which way it faces, how far it is). The surface's colour is divided out before and
multiplied back after, so textures stay sharp. It does a pass at a time (`post::Grain`), as
many as fit the time there is between two drawings of the window, so the window never
waits for all five. What's the same for every tap is worked out once a pixel (the
reciprocals of each pixel's tolerances, so a tap multiplies where it divided twice), each
kind of value is kept in a list of its own, and where all of a pixel's taps are inside the
picture four pixels go at once in the processor's vector registers (NEON on ARM, SSE2 on a
PC; `f4` in post.rs, checked against one at a time by `g3dtest` on ARM and the kernel's
`selftest=grain` on a PC). `post` also has the glow round very bright
light (`bloom`) and `Gather`: the rasterizer's pictures drawn a fraction of a pixel aside
from each other and averaged, for edges as smooth as the path tracer's.

**The rasterizer** gained what the same materials need there: a floating-point attachment,
textures with smaller copies of themselves (averaged in linear light) sampled trilinearly
and anisotropically, exact rates of change for the fragment stage (worked out from the
triangle, not from neighbouring pixels), and `Pbr`, a shader with the path tracer's surface
model and sky, which can ask the acceleration structure whether the sun is hidden: a ray
query from a fragment shader, the hybrid way games draw.

**In the apps.** The 3D Viewer has **Ray traced**: the model on a floor under the sky, as
plastic, metal, glass or something matt. The 3D Editor has a third way of showing the
scene beside Solid and Wireframe, **Rendered**, as Blender has (there it's Cycles): every
thing is made of what its panel says (matt, plastic, metal, mirror, glass, or a lamp), and
all the editing works as before while the picture refines. What a thing is made of is
saved in the OBJ file's material name (`colour_rrggbb_metal`), and Save picture writes the
Rendered view into Photos as a PNG. The computer doesn't go to sleep on a picture that's
still being refined. In the ordinary views of both, a picture left alone is drawn again a
part of a pixel aside (sixteen times in the Viewer, eight in the Editor) and the average
shown, so edges and the Editor's lines come out smooth.

## How it's checked

`tools/g3dtest` runs the same source on another computer: 115 checks. Among them: the whole
view as two triangles covers every pixel once, along either diagonal; a fan of 37 clipped
slivers round a point off the pixel grid covers every pixel once; a square on pixel
boundaries lights exactly its pixels; corners on pixel centres include the top and left
edges and not the others; all four combinations of winding and culling; the nearer of two
triangles shows whichever is drawn first, and crossing ones each show where they're nearer;
triangles through the near plane, behind the eye and beyond the far plane; the perspective
formula at the middle of a receding strip; alpha blending to the exact byte; each built-in
solid shows its near side at the depth the projection predicts; several cores draw the same
picture as one; the three model formats give the same tetrahedron with normals pointing out.
Since stage 2: a level line lights exactly its pixels with its far end left out, a steep one
one pixel a row, a strip round a square draws its corners once, a wide line, a line cut at
the view's edge, a line just behind a surface hidden until a depth bias brings it onto it,
points as squares; the orthographic projection, Euler angles there and back, turning about
(1,1,1); every built-in solid closed, facing outward and holding the right volume; a smooth
ball's normals pointing straight out and a cylinder keeping its rims; extruding the cube's
top (10 faces, 12 points, still closed, holding 12 when moved up by one), two touching faces
extruded as one block, subdividing one face and all six, merging the top into a pyramid,
deleting a corner, flipping; an OBJ of two things written and read back with names, colours,
shading, four-sided faces and places; an STL of 12 triangles read back as 12.
Since stage 3. Rays: 4,000 through a ring find the nearest triangle that trying all 4,096
finds, a shadow ray stops exactly when there's something, and the hit's weights give the
place the ray reached; a ball's front at its distance less its radius, and backs or fronts
left out on request; a ray along a ball's own seam hits it (the watertight test: the first
one written, Möller and Trumbore's, went through there); instances moved, stretched and
turned, their masks, and 300 instances under the top level against each alone. Materials:
no surface returns more light than arrives; the directions the path tracer chooses carry
what the formula adds up to over the half sphere; GGX's spread adds up to one; glass bends
by Snell's law, lets 96% straight through head on, and keeps a shallow ray inside. Paths,
against what can be worked out by hand: a matt floor under an even sky shows the sky's
light times its colour; in the sun alone, the sun's light times the cosine of its height
over pi, to one percent; the middle of a ball's shadow gets none of it; a mirror floor
shows the sky where the light bounces to; rays from all over a lens meet at the distance
in focus; and three samples of the showcase scene are the same to the last bit on one core
in pieces of seven rows as on four at once. Developing: the table follows the film curve to
within a step; grain on two flat areas goes (a twelfth of the spread) while their
brightness and the edge between them stay; glow fades with distance and leaves a dim
picture alone. The rasterizer's new parts: light above white kept and added in a
floating-point attachment; rates of change exact on a flat ramp and, in perspective,
what neighbouring pixels differ by; mip levels averaged as light; a distant checkerboard
running together instead of flickering; stripes squeezed one way kept by anisotropic
filtering; the physically based shader giving a sunlit floor what the path tracer gives
it, and a ball's shadow on it when it may ask the scene's rays; sixty-four pictures drawn a
part of a pixel aside from each other averaging to an edge of the right area. A picture
refined a step at a time: a first look at once, shown again after 1, 2 and 4 samples,
started again when anything changes.

Measured on the Raspberry Pi the tools run on (`g3dtest picture.ppm`): a ring of 25,600
triangles at 1280 x 720 takes 42 ms a picture on one core and 22 ms on four.
`g3dtest traced` path traces a floor with a matt ball, a gold ring, a glass ball, a mirror
box and a lamp on it (18,400 triangles; their trees of boxes take 23 ms to build): at
640 x 360 a sample takes 158 ms on the Pi's four cores, 4.3 million rays a second.

In Solon the 3D Viewer shows under its picture how long each one took, and the log has a
line a model (`3d: ... ms a picture on N core(s)`). QEMU on the Pi emulates the PC's
processor some forty times slower than a real one; its figures (about half a second a
picture) say nothing about a PC.

Ray tracing in Solon itself was tried at full speed with the ARM build, which runs under
KVM on the same Raspberry Pi (four cores): the 3D Viewer's ring reaches 256 samples at
589 x 510 in about two minutes, and the 3D Editor's Rendered view of four things (a red
plastic cube, a gold ball that mirrors it, a blue glass ring and a lamp; 3,084 triangles)
at 734 x 585 traces 4.2 million rays a second, shows its first look at once and four
samples after four seconds. The emulated PC (one core, emulated in software) is well
over a hundred times slower at this, a minute and more a sample, so its pictures show the
way it works, not the speed.

On a real PC, the Dell Latitude E6530 (a quad-core Ivy Bridge, 8 threads; its log of
2026-12-06): the 3D Viewer drew a 9,216-triangle model at 1324 x 779 in 7.5 ms a picture
on 8 cores, and ray traced a 12-triangle one at the same size, 4 samples, 14,090,933 rays
in 4,777 ms: "2.9 million rays a second".

That figure wasn't the tracing's. It was the rays over all the time the picture took,
filtering included, and with a cube on a floor (3.3 rays a pixel) the filter, run at 1, 2
and 4 samples, was most of it. `g3dtest viewer` does on the Pi exactly what the Viewer did
there: 2.2 million rays a second the same way, under the PC's figure, while the 4 samples
alone took 1,470 ms, 9.1 million rays a second, and each filtering 1,417 ms on four cores.
So the PC wasn't slow; the filter was. It's now 2.2 times faster on the Pi's four cores
(615 ms at 1324 x 779; on one core 5.1 s became 1.7 s), and a PC's SSE gains more, its
vector registers doing all four lanes at once where the Pi's do two. The log gives tracing
and filtering apart from now on ("N rays in T ms of tracing (S) and F ms taking the grain
out"), and the Viewer's speed is the tracing's.

The same laptop's next log (2026-12-06 later, build 5e86a29) gives them apart: the cube at
1324 x 779, 4 samples: 14.1 million rays in 948 ms of tracing, 14.9 million rays a second,
and 526 ms taking the grain out (the three filterings together, where each took over a
second on the Pi before); matt and metal views of it 15.6 and 19.4 million rays a second;
the 9,216-triangle ball 9.6 million. Dragged round while ray traced, 91% of the last picture
moved along with the model.

## Mathematics that does more with less (2026-12-05)

**Numbers that spread out.** The path tracer's choices (where in the pixel, which way a
bounce goes, where on the sun) used to come from a hash, merely random. They now come from
an Owen-scrambled Sobol sequence (Burley 2020, `pbr::Rng`): a pixel's first 4 samples put
one pair in each quarter of the square, its first 16 one in each sixteenth, and so on, for
every pair of dimensions, each pair with its own scramble and its own shuffle of the
samples; each bounce starts at the same dimensions however the bounces before it went.
Measured with `g3dtest sampling` (the showcase scene at 96 x 54, against 2,048 samples), as
the eye sees it (light squeezed as a screen shows it): 1.25 times less error at 4 samples,
1.34 at 16, 1.47 at 64, 1.55 at 256. Sobol at 64 samples matches plain random numbers at
about 140, at 256 about 630: the same picture with 2 to 2.5 times fewer samples. Making the
numbers costs: about a fifth more time a sample (the scramble is a chain of multiplications).
Measured as a plain root mean square the 64-sample figure is worse, because a rare path
off glass straight into the sun's disc dominates it; multiple importance sampling (below) is
what tames those.

**Four boxes at once.** The tree of boxes is built as before (binary, the cheapest of 15
cuts by surface area) and then made four-wide, as Embree does: under each node its four
biggest descendants, their boxes kept axis by axis so one test in the processor's vector
registers (`f4`: NEON or SSE2) asks a ray about all four; children are visited nearest
first and those entered beyond the nearest hit found are passed over. Checked against trying
every triangle (`g3dtest`, and `selftest=rays` with a PC's SSE). The showcase scene (18,400
triangles, 640 x 360, the Pi's four cores): 3.88 million rays a second before, 4.77 with the
wider tree (23% faster), 4.32 with the Sobol numbers as well. A scene of a few triangles
(the Viewer's cube) gains nothing from the tree; there the rays are mostly shading.

**Noted for later** then: simplifying big models, reusing the last picture, multiple
importance sampling, the sky light in nine numbers, cheaper sines and cosines, blue noise
across pixels. Four of those were done next (below).

## Lamps aimed at, light weighed two ways, big models made light (2026-12-06)

**Lamps aimed at.** Anything made of Lamp (in the Editor) or glowing (`emission`) used to
light the rest only when a bounced ray happened on it, so a small lamp lit the room with
grain that took thousands of samples to settle. The scene now keeps its glowing triangles
(`path::Lamps`, gathered from the acceleration structure's instances), each chosen by how
much light it gives (brightness times size), and at every surface one ray goes towards a
light: the sun or a point on a lamp, picked by about how much light each brings to that
place (the lamps' light times the area they show, over the distance squared: Cauchy's
theorem gives a solid's average shown area as a quarter of its surface), never less than a
tenth for either. Checked against adding a lamp's light up point by point over it
(`g3dtest`: 0.06344 traced, 0.06345 added up); a floor under a small lamp at 16 samples is
right to within 0.0001 aimed at, and off by 0.37 (the answer is 0.064) when found only by
bouncing.

**Two ways to the same light, weighed** (multiple importance sampling, Veach's power
heuristic). A lamp or the sun can be found by aiming at it or by a bounced ray landing on
it; each way now counts by how likely it was to make that path, against the other, layer by
layer of the surface (the shine and the matt layer are chosen apart, so each is weighed
apart: `pbr::lobes` gives both and how likely `bounce` is to choose a direction through
each). Aiming wins on matt surfaces and for small lights, bouncing on shiny ones and for
big lights, and the hard switch the tracer had (surfaces smoother than 0.1 left the sun to
the bounce alone) is gone. Checked: the sun's glint on shiny metal, aimed at and bounced
into, adds up to the sun's light through the surface worked out over its disc (`g3dtest`).
Glass in between is taken as straight through by both (the light aimed through a pane is
tinted, as before), which ends the double counting that the speckles off glass in the sun
came from. The speck cut (light over 12 after a bounce) now applies only after a rough
bounce: the sun in a mirror or through a window is no longer cut down to 12.

Measured on the showcase scene (sun, a small glowing ball, glass, metal; 96 x 54 against
2,048 samples), grain as seen: 0.00903, 0.00435, 0.00226 at 16, 64 and 256 samples where it
was 0.00963, 0.00496, 0.00239: 5 to 12% less, for 9% more time a sample (640 x 360 on the
Raspberry Pi's four cores: 180 ms a sample, was 165); at 4 samples it's grainier (0.0220
against 0.0175: choosing between the sun and the lamp costs at first). Without lamps (the
Viewer's model in daylight) a sample costs what it did (1,888 ms for 4 samples, was 1,869).
The plain root mean square got larger: the sun's glints that were cut to 12 are now as
bright as they are, and a few such pixels decide that measure.

**The sky's light in nine numbers.** The rasterizer lit matt surfaces with a blend of the
sky's and the ground's colours, off by up to 105% (facing straight down it gave 0.213 where
adding the sky up direction by direction gives 0.123). The sky depends only on the height
above the horizon, so its spherical harmonics are three numbers a colour, worked out
exactly from its formula (`Sky::ambient`, `math::sh::zonal_ambient`), and what a matt surface
gathers from them is within 5% everywhere (`tools/mathtest`, against the sky added up
over 160,000 directions); the nine-number form for any light from all round is
`math::sh::Sh9`.

**Cheaper sines and cosines.** Sampling turns random numbers into angles all the time. A
quarter turn is exact (the sine and cosine swapped, signs changed, without a branch), so the
turn is cut to the nearest quarter and the eighth either side is a short polynomial
(Cephes's): within 2e-7, 6.7 ns against libm's 43 for a sine and a cosine, 6.4 times
quicker (`math::trig::sincos_turns`). And Sobol's second dimension, worked out a bit at a
time through all 32 bits of the scrambled index, is now four look-ups in tables made when
Solon is built: the numbers went from 12% of the tracer's time to 4%.

**Big models made light** (quadric error metrics, Garland and Heckbert, `g3d/simplify.rs`).
Each corner keeps the planes of its triangles as one 4 x 4 matrix; joining an edge's ends
costs the squared distance of the new point from both ends' planes, and the cheapest point
is a 3 x 3 system. Joins go cheapest first, in passes as meshoptimizer does (every edge's
join worked out on every core and sorted, then joined in order, each point once a pass,
the costs capped at four times the pass's cheapest quarter); a join that would turn a
triangle over or glue two sheets that only touch is refused, and an open surface's border
stays put. Checked (`g3dtest`): a ball in an eighth of its triangles stays within 0.3% of
round, closed, every triangle facing out; a flat sheet stays flat with its border and area;
the Editor's ring in half its triangles keeps its volume within 1%. A ball of a million
triangles goes to 100,000 in 4.5 seconds on the Raspberry Pi. The 3D Viewer makes a copy in
50,000 for a model of over 100,000 and draws it while the model turns or is dragged round,
the whole of it when it stands still (tried in QEMU's ARM machine with a copy of 100,000
of a 399,000-triangle model: made in 3.5 s, then 146 ms a picture on four cores); the 3D Editor's Simplify halves the chosen things' triangles (Undo goes back).

## The last picture reused, lamps chosen by place, blue noise tried (2026-12-06, later)

**The last picture moved along** (`path::Progressive`, `reproject`). When only the view or
things' places change (the Viewer's model turned or dragged round, the Editor's view
orbited or a thing moved), each pixel's first surface is found with one ray, taken back by
its thing's own matrices to where it was, and found in the last picture: where the same thing
showed at the same place (within three pixels' size), its light is carried over, the quick
first look filling only what's newly in view. What's carried over is kept within the range
of the new picture's pixels round it (a little wider), as temporal anti-aliasing does, so a
highlight or shadow that moved with the turn isn't kept; it's worth half as much each time
it's carried over (a long drag hands over to new samples soon) and at most 16 samples'
worth, and as new samples come it gives way to them by worth. A change of colour, material
or shape (the application's `look`) starts from nothing. Checked (`g3dtest`, the showcase's
things turned on a turntable after 64 samples, against 256 samples of the new view): turned
3 degrees, the first picture is 0.0092 off where starting afresh is 0.0267 (99% carried
over); turned 15 degrees, 0.0189 against 0.0277. In QEMU's ARM machine, dragging the
Viewer's ray traced ring round carried 98% of the picture along.

**Lamps chosen by place** (a light tree one level deep). The glowing triangles are grouped
by thing; at each surface a thing is chosen by about how much light it brings there (its
light over the distance squared, nothing if all of it is behind the surface), then one of
its triangles by brightness. Two lamp panels alike, one over the floor seen and one 30 away
(`g3dtest`): at 16 samples 0.398 off the 1,024-sample picture, against 0.496 chosen by
brightness alone (which spends half its rays on the far one): 1.25 times less; the same
average (6.159 and 6.161). More than 64 glowing things are taken as one group.

**Blue noise across pixels, tried and left out.** Ahmed and Wonka's z-ordering
(`seq::tile_sample`): the pixels of 64 x 64 tiles share one scrambled sequence in Z order,
samples in doubling stages so each pixel's own spread evenly. Measured (`g3dtest
bluenoise`, the showcase at 128 x 72, 1 to 16 samples): each pixel's own grain 2 to 23%
worse (doubling stages spread less evenly than a pixel's own sequence), the same within 3%
after the grain filter, and better only blurred a little at 1 sample (11%). It broke a
pixel's first 16 samples filling 16 cells, too. So each pixel keeps its own sequence;
`Rng::blue` stays, to compare against.

**Still noted for later**: a deeper light tree for scenes with hundreds of lamps;
reprojection of the grain filter's own state (what it learnt) as well as the light.

## What comes next

1. **SPIR-V shaders**: the same `Shader` slots filled by an interpreter (later a compiler)
   for SPIR-V modules, so shaders written in GLSL or HLSL for other systems run unchanged.
2. The rest of a first Vulkan profile: multisampling as Vulkan has it (the averaged
   pictures do its job for a still view), stencil, several colour attachments, the scissor.
3. Ray tracing further: textures and bumps on ray traced things, the noise filter
   keeping what it learnt from the picture before while things move, a sun and sky that can
   be set, a lens to focus in the Editor; and the mathematics noted above.
4. For the editor: a 3D cursor, snapping, loop cuts, bevels, modifiers (mirror,
   subdivision surface), materials with textures.
5. Speed: four pixels at a time with SSE2/AVX2, whole tiles accepted or rejected at once.
6. A chip behind it, where a driver is possible (Intel's is the open one to start from).
7. Programs loaded from files; only then Vulkan's own entry points for them to call.
