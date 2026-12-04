# 3D graphics: Solon's own core, shaped like Vulkan

*Started 2026-12-03. Source: [`src/g3d`](../src/g3d); tests: [`tools/g3dtest`](../tools/g3dtest);
used by the 3D Viewer and the 3D Editor.*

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

## How it's checked

`tools/g3dtest` runs the same source on another computer: 68 checks. Among them: the whole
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

Measured on the Raspberry Pi the tools run on (`g3dtest picture.ppm`): a ring of 25,600
triangles at 1280 x 720 takes 42 ms a picture on one core and 22 ms on four.

In Solon the 3D Viewer shows under its picture how long each one took, and the log has a
line a model (`3d: ... ms a picture on N core(s)`). QEMU on the Pi emulates the PC's
processor some forty times slower than a real one; its figures (about half a second a
picture) say nothing about a PC.

## What comes next

1. **SPIR-V shaders**: the same `Shader` slots filled by an interpreter (later a compiler)
   for SPIR-V modules, so shaders written in GLSL or HLSL for other systems run unchanged.
2. The rest of a first Vulkan profile: mipmaps, multisampling, stencil, several colour
   attachments, the scissor.
3. For the editor: a 3D cursor, snapping, loop cuts, bevels, modifiers (mirror,
   subdivision surface), materials with textures.
4. Speed: four pixels at a time with SSE2/AVX2, whole tiles accepted or rejected at once.
5. A chip behind it, where a driver is possible (Intel's is the open one to start from).
6. Programs loaded from files; only then Vulkan's own entry points for them to call.
