use super::{Frame, Release};
use metal::foreign_types::ForeignType;
use std::ffi::{c_char, c_void, CString};

extern "C" {
    fn ok_preview_open(name: *const c_char, dst: *mut u32, acks: *mut u32) -> bool;
    fn ok_preview_close(dst: u32, acks: u32);
    fn ok_preview_texture(
        device: *mut c_void,
        width: u32,
        height: u32,
        format: u32,
        out: *mut u32,
    ) -> *mut c_void;
    fn ok_preview_free(surface: u32);
    fn ok_preview_send(dst: u32, acks: u32, surface: u32, frame: *const Frame) -> bool;
    fn ok_preview_poll(acks: u32, release: *mut Release) -> i32;
}

pub struct Endpoint(u32, u32);
pub struct Export(u32);

impl Endpoint {
    pub fn open(name: &str) -> Option<Self> {
        let suffix = name.strip_prefix("org.openkart.preview.")?;
        if suffix.len() != 32 || !suffix.bytes().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        let name = CString::new(name).ok()?;
        let (mut dst, mut acks) = (0, 0);
        // SAFETY: the shim returns two owned Mach rights only on success.
        if unsafe { ok_preview_open(name.as_ptr(), &mut dst, &mut acks) } {
            Some(Self(dst, acks))
        } else {
            None
        }
    }
    pub fn poll(&self) -> Result<Option<Release>, ()> {
        let mut ack = Release::default();
        // SAFETY: self keeps the receive right alive. The C ABI checks the exact message size.
        match unsafe { ok_preview_poll(self.1, &mut ack) } {
            0 => Ok(None),
            1 => Ok(Some(ack)),
            _ => Err(()),
        }
    }
    pub fn send(&self, export: &Export, frame: Frame) -> bool {
        // SAFETY: all three rights remain owned throughout this nonblocking copy.
        unsafe { ok_preview_send(self.0, self.1, export.0, &frame) }
    }
}
impl Drop for Endpoint {
    fn drop(&mut self) {
        unsafe { ok_preview_close(self.0, self.1) }
    }
}
impl Drop for Export {
    fn drop(&mut self) {
        unsafe { ok_preview_free(self.0) }
    }
}

pub fn allocate(
    device: &wgpu::Device,
    desc: &wgpu::TextureDescriptor,
    format: u32,
) -> Option<(wgpu::Texture, Export)> {
    use wgpu::hal::{api::Metal, metal::Device};
    let mut surface = 0;
    // SAFETY: the retained Metal texture is created on this exact device,
    // matching the single-level, single-sample D2 descriptor. IOSurface is
    // zero initialized and the graph clears it before every publication.
    unsafe {
        let ptr = {
            let native = device.as_hal::<Metal>()?;
            let gpu = native.raw_device().lock();
            ok_preview_texture(
                gpu.as_ptr().cast(),
                desc.size.width,
                desc.size.height,
                format,
                &mut surface,
            )
        };
        if ptr.is_null() {
            return None;
        }
        let raw = metal::Texture::from_ptr(ptr.cast());
        let texture = Device::texture_from_raw(
            raw,
            desc.format,
            metal::MTLTextureType::D2,
            1,
            1,
            wgpu::hal::CopyExtent {
                width: desc.size.width,
                height: desc.size.height,
                depth: 1,
            },
        );
        Some((
            device.create_texture_from_hal::<Metal>(texture, desc),
            Export(surface),
        ))
    }
}
