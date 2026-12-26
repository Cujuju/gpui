use std::{any::Any, fmt, rc::Rc};

use anyhow::Result;

use crate::{DevicePixels, Size};

/// Synchronization values for one GPU write into a [`SharedTexture`].
///
/// The writer's GPU queue must wait until the shared fence reaches `wait_for`
/// before writing to the texture, and signal `signal` after writing completes.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct SharedTextureSync {
    /// Fence value GPUI will signal when it finishes reading the previous frame (0 if none).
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

    /// Whether the texture can no longer be used (device lost or writer device removed).
    fn is_lost(&self) -> bool;

    /// Platform handles for importing the texture and fence on another device.
    fn handles(&self) -> SharedTextureHandles<'_>;

    /// Claims the next fence value to signal and returns the value to wait on.
    fn begin_write(&self) -> SharedTextureSync;

    /// Publishes `signal` as the latest written frame after GPU submission succeeds.
    fn finish_write(&self, signal: u64);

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

    /// The device was lost, or the writer's device was removed. Create a new texture.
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
    /// signalling `sync.signal` on the GPU freezes the window.
    pub fn write<T>(&self, write: impl FnOnce(SharedTextureSync) -> Result<T>) -> Result<T> {
        let sync = self.0.begin_write();
        let result = write(sync)?;
        self.0.finish_write(sync.signal);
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
