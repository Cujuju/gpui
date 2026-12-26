use std::{
    any::Any,
    cell::Cell,
    os::windows::io::{AsHandle, FromRawHandle, OwnedHandle},
};

use anyhow::{Context, Result};
use gpui::{DevicePixels, PlatformSharedTexture, SharedTextureHandles, SharedTextureSync, Size};
use windows::{
    Win32::{
        Foundation::GENERIC_ALL,
        Graphics::{
            Direct3D11::{
                D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_FENCE_FLAG_SHARED,
                D3D11_RESOURCE_MISC_SHARED, D3D11_RESOURCE_MISC_SHARED_NTHANDLE,
                D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, ID3D11Device, ID3D11Device5,
                ID3D11Fence, ID3D11ShaderResourceView, ID3D11Texture2D,
            },
            Dxgi::{
                Common::{DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SAMPLE_DESC},
                DXGI_SHARED_RESOURCE_READ, DXGI_SHARED_RESOURCE_WRITE, IDXGIAdapter1,
                IDXGIResource1,
            },
        },
    },
    core::Interface,
};

pub(crate) struct D3D11SharedTexture {
    device: ID3D11Device,
    _texture: ID3D11Texture2D,
    view: Option<ID3D11ShaderResourceView>,
    fence: ID3D11Fence,
    texture_handle: OwnedHandle,
    fence_handle: OwnedHandle,
    size: Size<DevicePixels>,
    adapter_luid: i64,
    next_value: Cell<u64>,
    last_written: Cell<u64>,
    last_read: Cell<u64>,
}

impl D3D11SharedTexture {
    pub(crate) fn new(
        device: &ID3D11Device,
        adapter: &IDXGIAdapter1,
        size: Size<DevicePixels>,
    ) -> Result<Self> {
        anyhow::ensure!(
            size.width.0 > 0 && size.height.0 > 0,
            "shared texture size must be positive, got {size:?}"
        );
        let width = size.width.0 as u32;
        let height = size.height.0 as u32;

        // SAFETY: `adapter` is a live COM object.
        let adapter_desc = unsafe { adapter.GetDesc1() }.context("reading DXGI adapter desc")?;
        let luid = adapter_desc.AdapterLuid;
        let adapter_luid = ((luid.HighPart as i64) << 32) | (luid.LowPart as i64);

        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            CPUAccessFlags: 0,
            MiscFlags: (D3D11_RESOURCE_MISC_SHARED.0 | D3D11_RESOURCE_MISC_SHARED_NTHANDLE.0)
                as u32,
        };
        let mut texture = None;
        // SAFETY: `desc` is valid and `texture` receives the newly created COM object.
        unsafe { device.CreateTexture2D(&desc, None, Some(&mut texture)) }
            .context("creating shared D3D11 texture")?;
        let texture = texture.context("CreateTexture2D returned no texture")?;

        let mut view = None;
        // SAFETY: `texture` belongs to `device` and has `BIND_SHADER_RESOURCE`.
        unsafe { device.CreateShaderResourceView(&texture, None, Some(&mut view)) }
            .context("creating shared texture shader resource view")?;
        anyhow::ensure!(view.is_some(), "CreateShaderResourceView returned no view");

        let resource: IDXGIResource1 = texture
            .cast()
            .context("casting shared texture to IDXGIResource1")?;
        // SAFETY: `resource` was created with `MISC_SHARED_NTHANDLE`.
        let raw_texture_handle = unsafe {
            resource.CreateSharedHandle(
                None,
                DXGI_SHARED_RESOURCE_READ.0 | DXGI_SHARED_RESOURCE_WRITE.0,
                None,
            )
        }
        .context("creating shared NT handle for texture")?;
        // SAFETY: `CreateSharedHandle` returned a newly owned NT handle.
        let texture_handle = unsafe { OwnedHandle::from_raw_handle(raw_texture_handle.0) };

        let device5: ID3D11Device5 = device
            .cast()
            .context("casting D3D11 device to ID3D11Device5")?;
        let mut fence: Option<ID3D11Fence> = None;
        // SAFETY: `fence` receives the newly created shared fence on `device5`.
        unsafe { device5.CreateFence(0, D3D11_FENCE_FLAG_SHARED, &mut fence) }
            .context("creating shared D3D11 fence")?;
        let fence = fence.context("CreateFence returned no fence")?;

        // SAFETY: `fence` was created with `D3D11_FENCE_FLAG_SHARED`.
        let raw_fence_handle = unsafe { fence.CreateSharedHandle(None, GENERIC_ALL.0, None) }
            .context("creating shared NT handle for fence")?;
        // SAFETY: `CreateSharedHandle` returned a newly owned NT handle.
        let fence_handle = unsafe { OwnedHandle::from_raw_handle(raw_fence_handle.0) };

        Ok(Self {
            device: device.clone(),
            _texture: texture,
            view,
            fence,
            texture_handle,
            fence_handle,
            size,
            adapter_luid,
            next_value: Cell::new(1),
            last_written: Cell::new(0),
            last_read: Cell::new(0),
        })
    }

    pub(crate) fn is_usable(&self, current_device: &ID3D11Device) -> bool {
        self.device == *current_device && !self.is_lost() && self.last_written.get() > 0
    }

    pub(crate) fn fence(&self) -> &ID3D11Fence {
        &self.fence
    }

    pub(crate) fn shader_resource_view(&self) -> &Option<ID3D11ShaderResourceView> {
        &self.view
    }

    pub(crate) fn last_written(&self) -> u64 {
        self.last_written.get()
    }

    pub(crate) fn take_next_value(&self) -> u64 {
        let value = self.next_value.get();
        self.next_value.set(value + 1);
        value
    }

    pub(crate) fn set_last_read(&self, signal: u64) {
        self.last_read.set(signal);
    }
}

impl PlatformSharedTexture for D3D11SharedTexture {
    fn size(&self) -> Size<DevicePixels> {
        self.size
    }

    fn is_lost(&self) -> bool {
        // SAFETY: `device` and `fence` are live COM objects owned by `self`.
        unsafe {
            self.device.GetDeviceRemovedReason().is_err()
                || self.fence.GetCompletedValue() == u64::MAX
        }
    }

    fn handles(&self) -> SharedTextureHandles<'_> {
        SharedTextureHandles::Dxgi {
            texture: self.texture_handle.as_handle(),
            fence: self.fence_handle.as_handle(),
            adapter_luid: self.adapter_luid,
        }
    }

    fn begin_write(&self) -> SharedTextureSync {
        SharedTextureSync {
            wait_for: self.last_read.get(),
            signal: self.take_next_value(),
        }
    }

    fn finish_write(&self, signal: u64) {
        self.last_written.set(signal);
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

#[cfg(test)]
mod tests {
    use std::os::windows::io::AsRawHandle;

    use anyhow::{Context, Result, anyhow};
    use gpui::{
        BorderStyle, Bounds, ContentMask, Corners, DevicePixels, Edges, Hsla, PaintSurface,
        PlatformHeadlessRenderer, Point, Quad, ScaledPixels, Scene, SharedTexture,
        SharedTextureHandles, SharedTextureSync, Size,
    };
    use windows::{
        Win32::{
            Foundation::{HANDLE, HMODULE},
            Graphics::{
                Direct3D::{
                    D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1,
                },
                Direct3D11::{
                    D3D11_BIND_RENDER_TARGET, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION,
                    D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11CreateDevice, ID3D11Device,
                    ID3D11Device5, ID3D11DeviceContext, ID3D11DeviceContext4, ID3D11Fence,
                    ID3D11RenderTargetView, ID3D11Texture2D,
                },
                Dxgi::{
                    Common::{DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SAMPLE_DESC},
                    CreateDXGIFactory2, DXGI_CREATE_FACTORY_FLAGS, IDXGIAdapter1, IDXGIFactory6,
                },
            },
        },
        core::Interface,
    };

    use crate::D3D11HeadlessRenderer;

    struct SecondDevice {
        device: ID3D11Device,
        device5: ID3D11Device5,
        context: ID3D11DeviceContext,
        context4: ID3D11DeviceContext4,
    }

    impl SecondDevice {
        fn on_adapter(adapter_luid: i64) -> Result<Self> {
            // SAFETY: `CreateDXGIFactory2` has no preconditions.
            let factory: IDXGIFactory6 =
                unsafe { CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)) }?;
            let mut matched_adapter: Option<IDXGIAdapter1> = None;
            for index in 0.. {
                // SAFETY: enumerating adapters stops when `EnumAdapters1` returns `Err`.
                let Ok(adapter) = (unsafe { factory.EnumAdapters1(index) }) else {
                    break;
                };
                // SAFETY: `adapter` is a live COM object.
                let desc = unsafe { adapter.GetDesc1() }?;
                let luid =
                    ((desc.AdapterLuid.HighPart as i64) << 32) | (desc.AdapterLuid.LowPart as i64);
                if luid == adapter_luid {
                    matched_adapter = Some(adapter);
                    break;
                }
            }
            let adapter = matched_adapter.context("matching DXGI adapter not found")?;

            let mut device = None;
            let mut context = None;
            // SAFETY: `adapter` is valid and output pointers receive the created COM objects.
            unsafe {
                D3D11CreateDevice(
                    &adapter,
                    D3D_DRIVER_TYPE_UNKNOWN,
                    HMODULE::default(),
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                    Some(&[D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0]),
                    D3D11_SDK_VERSION,
                    Some(&mut device),
                    None,
                    Some(&mut context),
                )?;
            }
            let device = device.context("second D3D11 device missing")?;
            let context = context.context("second D3D11 context missing")?;
            let device5: ID3D11Device5 = device.cast()?;
            let context4: ID3D11DeviceContext4 = context.cast()?;
            Ok(Self {
                device,
                device5,
                context,
                context4,
            })
        }

        fn create_scratch_texture(&self, width: u32, height: u32) -> Result<ID3D11Texture2D> {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: width,
                Height: height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };
            let mut texture = None;
            // SAFETY: `desc` is valid and `texture` receives the created texture.
            unsafe { self.device.CreateTexture2D(&desc, None, Some(&mut texture)) }?;
            texture.context("creating scratch texture")
        }
    }

    struct OpenedSharedTexture {
        rtv: ID3D11RenderTargetView,
        fence: ID3D11Fence,
    }

    impl OpenedSharedTexture {
        fn open(writer: &SecondDevice, shared: &SharedTexture) -> Result<Self> {
            let SharedTextureHandles::Dxgi { texture, fence, .. } = shared.handles() else {
                anyhow::bail!("expected Dxgi handles");
            };
            let texture_handle = HANDLE(texture.as_raw_handle());
            let fence_handle = HANDLE(fence.as_raw_handle());
            // SAFETY: `texture_handle` is a valid shared NT handle owned by `shared`.
            let d3d_texture: ID3D11Texture2D =
                unsafe { writer.device5.OpenSharedResource1(texture_handle) }
                    .context("OpenSharedResource1")?;
            let mut rtv = None;
            // SAFETY: `d3d_texture` has `BIND_RENDER_TARGET` on `writer.device`.
            unsafe {
                writer
                    .device
                    .CreateRenderTargetView(&d3d_texture, None, Some(&mut rtv))
            }?;
            let rtv = rtv.context("creating RTV on opened shared texture")?;
            let mut d3d_fence: Option<ID3D11Fence> = None;
            // SAFETY: `fence_handle` is a valid shared NT fence handle owned by `shared`.
            unsafe { writer.device5.OpenSharedFence(fence_handle, &mut d3d_fence) }
                .context("OpenSharedFence")?;
            let fence = d3d_fence.context("OpenSharedFence returned no fence")?;
            Ok(Self { rtv, fence })
        }

        fn write_clear(
            &self,
            writer: &SecondDevice,
            shared: &SharedTexture,
            rgba: [f32; 4],
        ) -> Result<SharedTextureSync> {
            shared.write(|sync| {
                // SAFETY: `self.fence` and `self.rtv` belong to `writer`.
                unsafe {
                    if sync.wait_for > 0 {
                        writer.context4.Wait(&self.fence, sync.wait_for)?;
                    }
                    writer.context.ClearRenderTargetView(&self.rtv, &rgba);
                    writer.context4.Signal(&self.fence, sync.signal)?;
                    writer.context.Flush();
                }
                Ok(sync)
            })
        }

        fn write_slow_clear(
            &self,
            writer: &SecondDevice,
            shared: &SharedTexture,
            scratch_a: &ID3D11Texture2D,
            scratch_b: &ID3D11Texture2D,
            copies: usize,
            rgba: [f32; 4],
        ) -> Result<SharedTextureSync> {
            shared.write(|sync| {
                // SAFETY: all resources belong to `writer` and `scratch_a`/`scratch_b` match.
                unsafe {
                    if sync.wait_for > 0 {
                        writer.context4.Wait(&self.fence, sync.wait_for)?;
                    }
                    writer
                        .context
                        .ClearRenderTargetView(&self.rtv, &[0.0, 0.0, 0.0, 1.0]);
                    for _ in 0..copies {
                        writer.context.CopyResource(scratch_b, scratch_a);
                        writer.context.CopyResource(scratch_a, scratch_b);
                    }
                    writer.context.ClearRenderTargetView(&self.rtv, &rgba);
                    writer.context4.Signal(&self.fence, sync.signal)?;
                    writer.context.Flush();
                }
                Ok(sync)
            })
        }
    }

    fn device_size(width: i32, height: i32) -> Size<DevicePixels> {
        Size {
            width: DevicePixels(width),
            height: DevicePixels(height),
        }
    }

    fn scaled_bounds(x: f32, y: f32, width: f32, height: f32) -> Bounds<ScaledPixels> {
        Bounds {
            origin: Point {
                x: ScaledPixels(x),
                y: ScaledPixels(y),
            },
            size: Size {
                width: ScaledPixels(width),
                height: ScaledPixels(height),
            },
        }
    }

    fn solid_quad(bounds: Bounds<ScaledPixels>, color: Hsla) -> Quad {
        Quad {
            order: 0,
            border_style: BorderStyle::Solid,
            bounds,
            content_mask: ContentMask { bounds },
            background: color.into(),
            border_color: color,
            corner_radii: Corners::default(),
            border_widths: Edges::default(),
        }
    }

    fn surface_primitive(
        bounds: Bounds<ScaledPixels>,
        content_mask: Bounds<ScaledPixels>,
        opacity: f32,
        texture: &SharedTexture,
    ) -> PaintSurface {
        PaintSurface {
            order: 0,
            bounds,
            content_mask: ContentMask {
                bounds: content_mask,
            },
            opacity,
            source: texture.clone().into(),
        }
    }

    fn adapter_luid(texture: &SharedTexture) -> i64 {
        let SharedTextureHandles::Dxgi { adapter_luid, .. } = texture.handles() else {
            panic!("expected Dxgi handles");
        };
        adapter_luid
    }

    fn pixel_at(image: &gpui::BgraImage, x: usize, y: usize) -> [u8; 4] {
        let width = image.size().width.0 as usize;
        image.pixels()[y * width + x]
    }

    fn assert_bgra_near(actual: [u8; 4], expected: [u8; 4], tolerance: u8) {
        for channel in 0..4 {
            assert!(
                actual[channel].abs_diff(expected[channel]) <= tolerance,
                "BGRA mismatch: actual={actual:?}, expected={expected:?}, tolerance={tolerance}"
            );
        }
    }

    #[test]
    fn shared_texture_renders_at_bounds_and_respects_content_mask() -> Result<()> {
        let mut renderer = D3D11HeadlessRenderer::new()?;
        let texture = renderer.create_shared_texture(device_size(16, 16))?;
        let writer = SecondDevice::on_adapter(adapter_luid(&texture))?;
        let opened = OpenedSharedTexture::open(&writer, &texture)?;

        let rgba = [
            0x20 as f32 / 255.0,
            0x60 as f32 / 255.0,
            0xC0 as f32 / 255.0,
            1.0,
        ];
        opened.write_clear(&writer, &texture, rgba)?;

        let bounds = scaled_bounds(4.0, 6.0, 16.0, 16.0);
        let mask = scaled_bounds(8.0, 6.0, 8.0, 12.0);
        let mut scene = Scene::default();
        scene.insert_primitive(surface_primitive(bounds, mask, 1.0, &texture));
        scene.finish();

        let image = renderer.render_scene_to_image(&scene, device_size(32, 32))?;
        let expected_inside = [0xC0, 0x60, 0x20, 0xFF];
        let expected_outside = [0x00, 0x00, 0x00, 0xFF];
        for y in 0..32 {
            for x in 0..32 {
                let inside = (8..16).contains(&x) && (6..18).contains(&y);
                let expected = if inside {
                    expected_inside
                } else {
                    expected_outside
                };
                assert_eq!(
                    pixel_at(&image, x, y),
                    expected,
                    "pixel ({x}, {y}) mismatch"
                );
            }
        }
        Ok(())
    }

    #[test]
    fn shared_texture_blends_opacity_and_premultiplied_alpha() -> Result<()> {
        let mut renderer = D3D11HeadlessRenderer::new()?;
        let texture = renderer.create_shared_texture(device_size(16, 16))?;
        let writer = SecondDevice::on_adapter(adapter_luid(&texture))?;
        let opened = OpenedSharedTexture::open(&writer, &texture)?;

        let full = scaled_bounds(0.0, 0.0, 16.0, 16.0);
        let bg = Hsla::from(gpui::Rgba {
            r: 200.0 / 255.0,
            g: 100.0 / 255.0,
            b: 40.0 / 255.0,
            a: 1.0,
        });

        // Case 1: opaque texture with surface opacity 0.5.
        opened.write_clear(
            &writer,
            &texture,
            [40.0 / 255.0, 200.0 / 255.0, 120.0 / 255.0, 1.0],
        )?;
        let mut scene = Scene::default();
        scene.insert_primitive(solid_quad(full, bg));
        scene.insert_primitive(surface_primitive(full, full, 0.5, &texture));
        scene.finish();
        let image = renderer.render_scene_to_image(&scene, device_size(16, 16))?;
        assert_bgra_near(pixel_at(&image, 8, 8), [80, 150, 120, 255], 1);

        // Case 2: premultiplied half-transparent texture with surface opacity 1.0.
        opened.write_clear(
            &writer,
            &texture,
            [20.0 / 255.0, 100.0 / 255.0, 60.0 / 255.0, 0.5],
        )?;
        let mut scene = Scene::default();
        scene.insert_primitive(solid_quad(full, bg));
        scene.insert_primitive(surface_primitive(full, full, 1.0, &texture));
        scene.finish();
        let image = renderer.render_scene_to_image(&scene, device_size(16, 16))?;
        assert_bgra_near(pixel_at(&image, 8, 8), [80, 150, 120, 255], 1);
        Ok(())
    }

    #[test]
    fn shared_texture_respects_quad_z_order() -> Result<()> {
        let mut renderer = D3D11HeadlessRenderer::new()?;
        let texture = renderer.create_shared_texture(device_size(20, 20))?;
        let writer = SecondDevice::on_adapter(adapter_luid(&texture))?;
        let opened = OpenedSharedTexture::open(&writer, &texture)?;
        opened.write_clear(&writer, &texture, [0.0, 1.0, 0.0, 1.0])?;

        let mut scene = Scene::default();
        scene.insert_primitive(solid_quad(scaled_bounds(0.0, 0.0, 24.0, 24.0), gpui::red()));
        let surface_bounds = scaled_bounds(4.0, 4.0, 20.0, 20.0);
        scene.insert_primitive(surface_primitive(
            surface_bounds,
            surface_bounds,
            1.0,
            &texture,
        ));
        scene.insert_primitive(solid_quad(
            scaled_bounds(12.0, 12.0, 16.0, 16.0),
            gpui::blue(),
        ));
        scene.finish();

        let image = renderer.render_scene_to_image(&scene, device_size(32, 32))?;
        assert_eq!(pixel_at(&image, 2, 2), [0, 0, 255, 255]);
        assert_eq!(pixel_at(&image, 8, 8), [0, 255, 0, 255]);
        assert_eq!(pixel_at(&image, 16, 16), [255, 0, 0, 255]);
        Ok(())
    }

    #[test]
    fn unwritten_and_failed_write_shared_textures_are_skipped() -> Result<()> {
        let mut renderer = D3D11HeadlessRenderer::new()?;
        let never_written = renderer.create_shared_texture(device_size(16, 16))?;
        let failed_write = renderer.create_shared_texture(device_size(16, 16))?;

        let err = failed_write.write::<()>(|_sync| Err(anyhow!("simulated writer failure")));
        assert!(err.is_err());

        let full = scaled_bounds(0.0, 0.0, 16.0, 16.0);
        let mut scene = Scene::default();
        scene.insert_primitive(solid_quad(full, gpui::blue()));
        scene.insert_primitive(surface_primitive(full, full, 1.0, &never_written));
        scene.insert_primitive(surface_primitive(full, full, 1.0, &failed_write));
        scene.finish();

        let image = renderer.render_scene_to_image(&scene, device_size(16, 16))?;
        assert_eq!(pixel_at(&image, 8, 8), [255, 0, 0, 255]);

        // Neither skipped texture should have been waited on or signalled by GPUI.
        let mut never_written_wait = None;
        let _ = never_written.write::<()>(|sync| {
            never_written_wait = Some(sync.wait_for);
            Err(anyhow!("inspect only"))
        });
        assert_eq!(never_written_wait, Some(0));

        let mut failed_write_wait = None;
        let _ = failed_write.write::<()>(|sync| {
            failed_write_wait = Some(sync.wait_for);
            Err(anyhow!("inspect only"))
        });
        assert_eq!(failed_write_wait, Some(0));
        Ok(())
    }

    #[test]
    fn shared_texture_synchronizes_across_slow_writer_rounds() -> Result<()> {
        let mut renderer = D3D11HeadlessRenderer::new()?;
        let texture = renderer.create_shared_texture(device_size(256, 256))?;
        let writer = SecondDevice::on_adapter(adapter_luid(&texture))?;
        let opened = OpenedSharedTexture::open(&writer, &texture)?;
        let scratch_a = writer.create_scratch_texture(2048, 2048)?;
        let scratch_b = writer.create_scratch_texture(2048, 2048)?;

        let bounds = scaled_bounds(0.0, 0.0, 256.0, 256.0);
        let mut scene = Scene::default();
        scene.insert_primitive(surface_primitive(bounds, bounds, 1.0, &texture));
        scene.finish();

        for round in 1u8..=16 {
            let r = round.wrapping_mul(37).max(16);
            let g = round.wrapping_mul(91).max(16);
            let b = round.wrapping_mul(13).max(16);
            let rgba = [r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, 1.0];
            opened.write_slow_clear(&writer, &texture, &scratch_a, &scratch_b, 40, rgba)?;

            let image = renderer.render_scene_to_image(&scene, device_size(256, 256))?;
            assert_bgra_near(pixel_at(&image, 128, 128), [b, g, r, 255], 1);
        }
        Ok(())
    }

    #[test]
    fn shared_texture_after_device_lost_skips_old_and_draws_new() -> Result<()> {
        let mut renderer = D3D11HeadlessRenderer::new()?;
        let old_texture = renderer.create_shared_texture(device_size(16, 16))?;
        let writer = SecondDevice::on_adapter(adapter_luid(&old_texture))?;
        let opened_old = OpenedSharedTexture::open(&writer, &old_texture)?;
        opened_old.write_clear(&writer, &old_texture, [1.0, 0.0, 0.0, 1.0])?;

        let full = scaled_bounds(0.0, 0.0, 16.0, 16.0);
        let mut old_scene = Scene::default();
        old_scene.insert_primitive(solid_quad(full, gpui::blue()));
        old_scene.insert_primitive(surface_primitive(full, full, 1.0, &old_texture));
        old_scene.finish();

        let before = renderer.render_scene_to_image(&old_scene, device_size(16, 16))?;
        assert_eq!(pixel_at(&before, 8, 8), [0, 0, 255, 255]);

        renderer.handle_device_lost()?;

        let after_loss = renderer.render_scene_to_image(&old_scene, device_size(16, 16))?;
        assert_eq!(pixel_at(&after_loss, 8, 8), [255, 0, 0, 255]);

        let new_texture = renderer.create_shared_texture(device_size(16, 16))?;
        let new_writer = SecondDevice::on_adapter(adapter_luid(&new_texture))?;
        let opened_new = OpenedSharedTexture::open(&new_writer, &new_texture)?;
        opened_new.write_clear(&new_writer, &new_texture, [0.0, 1.0, 0.0, 1.0])?;

        let mut new_scene = Scene::default();
        new_scene.insert_primitive(solid_quad(full, gpui::blue()));
        new_scene.insert_primitive(surface_primitive(full, full, 1.0, &new_texture));
        new_scene.finish();

        let recovered = renderer.render_scene_to_image(&new_scene, device_size(16, 16))?;
        assert_eq!(pixel_at(&recovered, 8, 8), [0, 255, 0, 255]);
        Ok(())
    }

    #[test]
    fn shared_texture_fence_values_strictly_increase_across_writes_and_reads() -> Result<()> {
        let mut renderer = D3D11HeadlessRenderer::new()?;
        let texture = renderer.create_shared_texture(device_size(16, 16))?;
        let writer = SecondDevice::on_adapter(adapter_luid(&texture))?;
        let opened = OpenedSharedTexture::open(&writer, &texture)?;

        let bounds = scaled_bounds(0.0, 0.0, 16.0, 16.0);
        let mut scene = Scene::default();
        scene.insert_primitive(surface_primitive(bounds, bounds, 1.0, &texture));
        scene.finish();

        let s1 = opened.write_clear(&writer, &texture, [1.0, 0.0, 0.0, 1.0])?;
        assert_eq!(s1.wait_for, 0);
        assert_eq!(s1.signal, 1);

        renderer.render_scene_to_image(&scene, device_size(16, 16))?;

        let mut failed_sync = None;
        let _ = texture.write::<()>(|sync| {
            failed_sync = Some(sync);
            Err(anyhow!("abort write"))
        });
        let s2 = failed_sync.expect("closure should run");
        assert!(s2.wait_for > s1.signal);
        assert!(s2.signal > s2.wait_for);

        let s3 = opened.write_clear(&writer, &texture, [0.0, 1.0, 0.0, 1.0])?;
        assert_eq!(s3.wait_for, s2.wait_for);
        assert!(s3.signal > s2.signal);

        renderer.render_scene_to_image(&scene, device_size(16, 16))?;

        let s4 = opened.write_clear(&writer, &texture, [0.0, 0.0, 1.0, 1.0])?;
        assert!(s4.wait_for > s3.signal);
        assert!(s4.signal > s4.wait_for);
        Ok(())
    }
}
