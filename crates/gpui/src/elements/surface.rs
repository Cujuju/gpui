use crate::{
    App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId, LayoutId, ObjectFit,
    Pixels, SharedTexture, Style, StyleRefinement, Styled, Window,
};
#[cfg(any(target_os = "macos", target_os = "ios"))]
use objc2_core_foundation::CFRetained;
#[cfg(any(target_os = "macos", target_os = "ios"))]
use objc2_core_video::{CVPixelBuffer, CVPixelBufferGetHeight, CVPixelBufferGetWidth};
use refineable::Refineable;

/// A source of a surface's content.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SurfaceSource {
    /// A CoreVideo image buffer
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    Surface(CFRetained<CVPixelBuffer>),
    /// A GPU texture shared from another device on the same adapter.
    SharedTexture(SharedTexture),
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
impl From<CFRetained<CVPixelBuffer>> for SurfaceSource {
    fn from(value: CFRetained<CVPixelBuffer>) -> Self {
        SurfaceSource::Surface(value)
    }
}

impl From<SharedTexture> for SurfaceSource {
    fn from(value: SharedTexture) -> Self {
        SurfaceSource::SharedTexture(value)
    }
}

/// A surface element.
pub struct Surface {
    source: SurfaceSource,
    object_fit: ObjectFit,
    style: StyleRefinement,
}

/// Create a new surface element.
pub fn surface(source: impl Into<SurfaceSource>) -> Surface {
    Surface {
        source: source.into(),
        object_fit: ObjectFit::Contain,
        style: Default::default(),
    }
}

impl Surface {
    /// Set the object fit for the image.
    pub fn object_fit(mut self, object_fit: ObjectFit) -> Self {
        self.object_fit = object_fit;
        self
    }
}

impl Element for Surface {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _global_id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.refine(&self.style);
        let layout_id = window.request_layout(style, [], cx);
        (layout_id, ())
    }

    fn prepaint(
        &mut self,
        _global_id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Self::PrepaintState {
    }

    fn paint(
        &mut self,
        _global_id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        _: &mut Self::PrepaintState,
        window: &mut Window,
        _: &mut App,
    ) {
        match &self.source {
            #[cfg(any(target_os = "macos", target_os = "ios"))]
            SurfaceSource::Surface(surface) => {
                let size = crate::size(
                    CVPixelBufferGetWidth(surface).into(),
                    CVPixelBufferGetHeight(surface).into(),
                );
                let new_bounds = self.object_fit.get_bounds(bounds, size);
                // TODO: Add support for corner_radii
                window.paint_surface(new_bounds, surface.clone());
            }
            SurfaceSource::SharedTexture(texture) => {
                // An unscaled texture covers exactly its own size in device pixels.
                let size = texture.size().to_pixels(window.scale_factor());
                let new_bounds = self.object_fit.fit(bounds, size);
                window.paint_surface(new_bounds, texture.clone());
            }
        }
    }
}

impl Styled for Surface {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

#[cfg(test)]
mod tests {
    use std::{any::Any, rc::Rc};

    use super::*;
    use crate::{
        DevicePixels, IntoElement as _, PlatformSharedTexture, ScaledPixels, SharedTextureHandles,
        SharedTextureSync, Size, TestAppContext, point, px, size,
    };

    struct UnwrittenTexture(Size<DevicePixels>);

    impl PlatformSharedTexture for UnwrittenTexture {
        fn size(&self) -> Size<DevicePixels> {
            self.0
        }

        fn is_lost(&self) -> bool {
            false
        }

        fn handles(&self) -> SharedTextureHandles<'_> {
            unimplemented!("painting does not use the handles")
        }

        fn begin_write(&self) -> SharedTextureSync {
            unimplemented!("the texture is never written")
        }

        fn finish_write(&self) {}

        fn as_any(&self) -> &dyn Any {
            self
        }
    }

    #[gpui::test]
    fn unscaled_shared_texture_covers_its_own_device_pixels(cx: &mut TestAppContext) {
        let texture_size = size(DevicePixels(60), DevicePixels(40));
        let texture = SharedTexture::new(Rc::new(UnwrittenTexture(texture_size)));
        for object_fit in [ObjectFit::None, ObjectFit::ScaleDown] {
            let mut cx = cx.add_empty_window();
            cx.draw(point(px(0.), px(0.)), size(px(100.), px(100.)), |_, _| {
                surface(texture.clone())
                    .object_fit(object_fit)
                    .size_full()
                    .into_any_element()
            });
            cx.update(|window, _| {
                assert_ne!(window.scale_factor(), 1.0);
                let painted = window.rendered_frame.scene.surfaces[0].bounds.size;
                assert_eq!(painted, size(ScaledPixels(60.), ScaledPixels(40.)));
            });
        }
    }
}
