gpui: Draw raster images at half their pixel size or smaller from averaged
mip levels, so they no longer look jagged or shimmer. Only the levels in use
are uploaded, which also saves GPU memory. Code that builds `PolychromeSprite`s
itself must replace `pad: 0` with `coarser_weight: 0.` and
`coarser_bounds: Bounds::default()`.
