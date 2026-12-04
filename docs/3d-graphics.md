# 3D graphics: Solon's own core, shaped like Vulkan

*Started 2026-12-03. Source: [`src/g3d`](../src/g3d); tests: [`tools/g3dtest`](../tools/g3dtest);
first user: the 3D Viewer app.*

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

## How it's checked

`tools/g3dtest` runs the same source on another computer: 37 checks. Among them: the whole
view as two triangles covers every pixel once, along either diagonal; a fan of 37 clipped
slivers round a point off the pixel grid covers every pixel once; a square on pixel
boundaries lights exactly its pixels; corners on pixel centres include the top and left
edges and not the others; all four combinations of winding and culling; the nearer of two
triangles shows whichever is drawn first, and crossing ones each show where they're nearer;
triangles through the near plane, behind the eye and beyond the far plane; the perspective
formula at the middle of a receding strip; alpha blending to the exact byte; each built-in
solid shows its near side at the depth the projection predicts; several cores draw the same
picture as one; the three model formats give the same tetrahedron with normals pointing out.

Measured on the Raspberry Pi the tools run on (`g3dtest picture.ppm`): a ring of 25,600
triangles at 1280 x 720 takes 42 ms a picture on one core and 22 ms on four.

In Solon the 3D Viewer shows under its picture how long each one took, and the log has a
line a model (`3d: ... ms a picture on N core(s)`). QEMU on the Pi emulates the PC's
processor some forty times slower than a real one; its figures (about half a second a
picture) say nothing about a PC.

## What comes next

1. **SPIR-V shaders**: the same `Shader` slots filled by an interpreter (later a compiler)
   for SPIR-V modules, so shaders written in GLSL or HLSL for other systems run unchanged.
2. The rest of a first Vulkan profile: lines and points, mipmaps, multisampling, stencil,
   several colour attachments, the scissor.
3. Speed: four pixels at a time with SSE2/AVX2, whole tiles accepted or rejected at once.
4. A chip behind it, where a driver is possible (Intel's is the open one to start from).
5. Programs loaded from files; only then Vulkan's own entry points for them to call.
