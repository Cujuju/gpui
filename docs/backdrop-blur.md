# Backdrop blur: design note

A design for blurring what is painted behind an element, like CSS
`backdrop-filter: blur()`. Nothing here is implemented. It is based on the
renderers at `9b5c8f97`.

GPUI can already blur what is behind a whole window with
`WindowBackgroundAppearance::Blurred`. That blur is made by the operating
system and can't see the window's own content.

## Prior work

Two open pull requests implement this feature on all three renderers:

- [#999](https://github.com/zed-industries/gpui/pull/999) adds `backdrop_blur`
  and a primitive that splits the frame where a blur is painted.
- [#1020](https://github.com/zed-industries/gpui/pull/1020) adds
  `backdrop_blur`, `backdrop_saturate` and a filter list, and draws the scene
  off screen when it has a filter.

Both say that blurs don't work properly in windows with a transparent
background. Neither reports a benchmark. This note is based on their
descriptions, not a review of their code.

## Why it isn't a small change

Each renderer draws a frame in one render pass that writes to the window's
texture. A shader can't read the texture its pass writes to, so a blur must
end the pass, copy what is behind it, filter the copy and start another pass.
Three things depend on there being one pass:

- **Opaque quads.** Before anything else, each renderer draws the opaque quads
  of the whole scene, front to back, using depth to skip hidden pixels. A quad
  painted above the blur would then already be in the copy. Each segment
  between blurs must draw only its own opaque quads.
- **Depth.** wgpu discards the depth buffer when the pass ends, and Metal keeps
  it in tile memory on Apple GPUs. Each segment should clear depth and start
  again instead of storing it.
- **Batching.** Primitives that share a draw order are sorted by kind. A blur
  must get a draw order above everything it overlaps, and what is painted over
  it must come later, or content ends up on the wrong side of it.

## Changes per renderer

| | Direct3D 11 | Metal | wgpu (Linux, web) |
|---|---|---|---|
| Reading the backdrop | `CopySubresourceRegion` from the back buffer. No usage change needed. | The layer's drawables can't be read until `framebufferOnly` is off. | The surface is configured only as a render attachment. Copying from it is optional, so draw off screen and copy to the surface. |
| Splitting the frame | Unbind the target, filter, bind it again with cleared depth. | End the encoder and begin one that loads color and clears depth. | End the pass and begin one that loads color and clears depth. |
| Filter targets | Textures usable as render target and shader resource | Private textures usable as render target and shader read | Textures usable as render attachment and binding |
| Main risk | Restoring all state the filter passes change, and recreating the textures after device loss | Turning `framebufferOnly` off can cost bandwidth, so do it only once a blur is used | WebGL2 has no storage buffers, and each extra pass is costly on mobile GPUs |

The logic that splits a scene into segments belongs in `scene.rs`, so the
renderers can't disagree about it.

## Filter

Use dual Kawase: shrink the copy by half a few times, then enlarge it again,
with a few bilinear reads per pixel. The number of steps grows with the
logarithm of the radius, so large blurs stay affordable. A separable Gaussian
is simpler and exact, but its cost grows with the radius unless it also runs
on a shrunken copy.

- Copy the element's visible bounds plus the blur's reach, clamped to the
  window. Repeat the edge pixels beyond it.
- Filter premultiplied colors. Otherwise transparent pixels tint the edges.
- Keep the temporary textures between frames, and free them when no blur has
  been painted for a while.

## Cost

These are calculations, not measurements:

- A frame without a blur costs nothing extra, as long as it keeps the single
  pass and the readable drawables are only enabled on first use.
- Copying a full 3840×2160 window moves 33 MB per blur. The first shrunken
  level is a quarter of that, and all levels together a third.
- Stacked blurs each need their own copy, since each one sees the one below.
  Blurs that don't overlap can share a segment.
- Content that changes behind a blur makes the blur run again on every frame.

Benchmark a frame with no blur, one full-window blur and ten small ones on an
integrated GPU before merging an implementation.

## Recommended API

```rust
div()
    .rounded(px(12.))
    .backdrop_blur(px(24.))
    .bg(rgba(0xffffff40))
```

- `Styled::backdrop_blur(radius: impl Into<Pixels>)`, where the radius is the
  Gaussian standard deviation, as in CSS.
- `Window::paint_backdrop_blur(bounds, corner_radii, radius)` for custom
  elements.
- The blur is painted after the element's shadow and before its background. It
  follows the element's corners, content mask and opacity.
- Start with blur only. A filter list can be added later, with
  `backdrop_blur` as its shorthand.

## Cases to decide and test

- **Transparent windows.** The blurred area must keep the backdrop's alpha.
  Drawing it opaque hides the desktop behind the window.
- **Blending the result.** The filtered backdrop replaces what it covers. If it
  is blended over the sharp original, the original shows through wherever
  alpha is below one.
- **Native views.** They are composited by the system, so a blur can't read
  them. Document this.
- **Cached views.** A cached view that contains a blur can be reused, because
  the filter runs when the frame is drawn, not when it is painted.
- **Subpixel text.** Text painted over a blur needs grayscale antialiasing if
  the blurred area isn't opaque.
- **Device loss.** The temporary textures must be recreated with the device.
- **Tests.** Shared renderer tests for a blurred edge, rounded clipping,
  stacked blurs, and content painted before and after a blur, plus a visual
  scene.

## Recommendation

Don't write a third implementation. Help one of the open pull requests land,
starting with the smaller scope of #999, and offer the transparent window case
and the benchmark as the missing pieces.
