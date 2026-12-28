use std::{any::Any, fmt, rc::Rc};

use anyhow::Result;

use crate::{DevicePixels, Size};

/// Synchronization values for one GPU write into a [`SharedTexture`].
///
/// The writer's GPU queue must wait until the shared fence reaches `wait_for`
/// before writing to the texture, and signal `signal` after writing completes.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct SharedTextureSync {
    /// Fence value signalled by the last read or write before this one (0 if none).
    pub wait_for: u64,
    /// Fence value the writer must signal on the GPU once the new frame is complete.
    pub signal: u64,
}

/// Platform-specific handles for importing a [`SharedTexture`] into another GPU API.
#[non_exhaustive]
#[derive(Copy, Clone, Debug)]
pub enum SharedTextureHandles<'a> {
    /// Windows DXGI shared NT handles, valid while the [`SharedTexture`] lives.
    #[cfg(target_os = "windows")]
    Dxgi {
        /// Shared NT handle to the underlying `ID3D11Texture2D`.
        texture: std::os::windows::io::BorrowedHandle<'a>,
        /// Shared NT handle to the synchronizing `ID3D11Fence`.
        fence: std::os::windows::io::BorrowedHandle<'a>,
        /// LUID of the DXGI adapter that owns the texture.
        adapter_luid: i64,
    },
    #[cfg(not(target_os = "windows"))]
    #[doc(hidden)]
    Unsupported(std::marker::PhantomData<&'a ()>, std::convert::Infallible),
}

/// Backend implementation backing a [`SharedTexture`].
pub trait PlatformSharedTexture {
    /// Size of the texture in device pixels.
    fn size(&self) -> Size<DevicePixels>;

    /// Whether the texture can no longer be used. See [`SharedTexture::is_lost`].
    fn is_lost(&self) -> bool;

    /// Platform handles for importing the texture and fence on another device.
    fn handles(&self) -> SharedTextureHandles<'_>;

    /// Starts a write. The texture is lost until `finish_write`, as the writer's GPU work
    /// may be only partly submitted.
    fn begin_write(&self) -> SharedTextureSync;

    /// Publishes the frame of the write in progress after its GPU submission succeeds.
    fn finish_write(&self);

    /// Downcast hook for the owning renderer.
    fn as_any(&self) -> &dyn Any;
}

/// A GPU texture owned by GPUI that another device on the same adapter can render into.
///
/// Contents are sRGB-encoded RGBA8 with premultiplied alpha, top row first.
/// The writer must be on the adapter reported by [`Self::handles`].
/// Clone is a cheap handle to the same texture. Main thread only (`Rc`).
#[derive(Clone)]
pub struct SharedTexture(Rc<dyn PlatformSharedTexture>);

impl SharedTexture {
    /// Wraps a platform implementation. Intended for platform and renderer crates.
    pub fn new(texture: Rc<dyn PlatformSharedTexture>) -> Self {
        Self(texture)
    }

    /// Size of the texture in device pixels.
    pub fn size(&self) -> Size<DevicePixels> {
        self.0.size()
    }

    /// Whether the texture is no longer drawn, so that a new one must be created: GPUI
    /// replaced its device, the writer's device was removed, or a [`Self::write`] failed.
    pub fn is_lost(&self) -> bool {
        self.0.is_lost()
    }

    /// Platform handles for importing the texture and fence into another GPU API.
    ///
    /// The writer device must run on the adapter identified in the returned handles.
    pub fn handles(&self) -> SharedTextureHandles<'_> {
        self.0.handles()
    }

    /// Runs `write`, which must submit GPU work that waits for `sync.wait_for` before
    /// touching the texture and signals `sync.signal` after.
    ///
    /// Publishes the frame only when `write` returns `Ok`. Returning `Ok` without
    /// signalling `sync.signal` on the GPU freezes the window. If `write` fails or
    /// panics, the texture is lost, because GPUI cannot tell what was submitted.
    ///
    /// Removing a D3D12 device completes its fences. A writer on another API that loses its
    /// device must signal `sync.signal` itself, or the window freezes. It must do so only if
    /// the fence is still below that value, and then create a new texture.
    ///
    /// This does not schedule a redraw. Refresh the window if it is not already drawing.
    pub fn write<T>(&self, write: impl FnOnce(SharedTextureSync) -> Result<T>) -> Result<T> {
        anyhow::ensure!(!self.is_lost(), "shared texture is lost");
        let result = write(self.0.begin_write())?;
        self.0.finish_write();
        Ok(result)
    }

    /// Returns the underlying platform implementation for downcasting in renderer crates.
    pub fn as_any(&self) -> &dyn Any {
        self.0.as_any()
    }
}

impl fmt::Debug for SharedTexture {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SharedTexture")
            .field("size", &self.size())
            .field("is_lost", &self.is_lost())
            .finish()
    }
}

impl PartialEq for SharedTexture {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::addr_eq(
            Rc::as_ptr(&self.0).cast::<()>(),
            Rc::as_ptr(&other.0).cast::<()>(),
        )
    }
}

impl Eq for SharedTexture {}
