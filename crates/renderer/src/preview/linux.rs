//! One Unix seqpacket per frame. Only dedicated allocations cross the socket.
//! The wgpu attachment stays private so its tracker never sees foreign ownership.
use super::{Frame, Release};
use ash::{khr::external_memory_fd, vk};
use std::{
    io,
    mem::{size_of, size_of_val, zeroed},
    os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
    ptr,
    sync::atomic::{AtomicBool, Ordering},
};
use wgpu::hal::api::Vulkan;

pub struct Endpoint(OwnedFd);

#[repr(C)]
#[derive(Default)]
struct Packet {
    frame: Frame,
    device: [u8; 16],
    driver: [u8; 16],
    size: u64,
    memory_type: u32,
    reserved: u32,
}
const _: () = assert!(size_of::<Packet>() == 112);

impl Endpoint {
    pub fn open(name: &str) -> Option<Self> {
        let fd = name.parse::<RawFd>().ok().filter(|&fd| fd >= 3)?;
        // SAFETY: borrow the caller's descriptor, own only the duplicate. Both
        // directions use per-call DONTWAIT so aliases keep their original flags.
        unsafe {
            let dup = libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 3);
            if dup < 0 {
                return None;
            }
            let socket = OwnedFd::from_raw_fd(dup);
            for (key, expected) in [
                (libc::SO_DOMAIN, libc::AF_UNIX),
                (libc::SO_TYPE, libc::SOCK_SEQPACKET),
            ] {
                let mut value: i32 = 0;
                let mut len = size_of_val(&value) as libc::socklen_t;
                if libc::getsockopt(
                    dup,
                    libc::SOL_SOCKET,
                    key,
                    ptr::from_mut(&mut value).cast(),
                    &mut len,
                ) != 0
                    || value != expected
                {
                    return None;
                }
            }
            let mut addr: libc::sockaddr_storage = zeroed();
            let mut len = size_of_val(&addr) as libc::socklen_t;
            let mut own: libc::stat = zeroed();
            if libc::getpeername(dup, ptr::from_mut(&mut addr).cast(), &mut len) != 0
                || libc::fstat(dup, &mut own) != 0
            {
                return None;
            }
            for stream in 0..3 {
                let mut other: libc::stat = zeroed();
                if libc::fstat(stream, &mut other) == 0
                    && (own.st_dev, own.st_ino) == (other.st_dev, other.st_ino)
                {
                    return None;
                }
            }
            Some(Self(socket))
        }
    }

    pub fn poll(&self) -> Result<Option<Release>, ()> {
        let mut ack = Release::default();
        // SAFETY: fixed-size POD, MSG_TRUNC reports oversize packets. recv()
        // discards unsolicited ancillary data without installing descriptors.
        let n = unsafe {
            libc::recv(
                self.0.as_raw_fd(),
                ptr::from_mut(&mut ack).cast(),
                size_of::<Release>(),
                libc::MSG_DONTWAIT | libc::MSG_TRUNC,
            )
        };
        if n == size_of::<Release>() as isize {
            Ok(Some(ack))
        } else if n < 0 && io::Error::last_os_error().kind() == io::ErrorKind::WouldBlock {
            Ok(None)
        } else {
            Err(())
        }
    }

    pub fn send(&self, export: &Export, frame: Frame) -> bool {
        let packet = Packet {
            frame,
            device: export.device_id,
            driver: export.driver_id,
            size: export.size,
            memory_type: export.memory_type,
            reserved: 0,
        };
        self.send_fd(packet, export.fd.as_raw_fd())
    }

    fn send_fd(&self, mut packet: Packet, fd: RawFd) -> bool {
        // SAFETY: repr(C) payload without holes, aligned ancillary buffer, one
        // borrowed FD. The kernel takes a reference before sendmsg returns.
        unsafe {
            let mut control = [0usize; 8];
            let mut iov = libc::iovec {
                iov_base: ptr::from_mut(&mut packet).cast(),
                iov_len: size_of::<Packet>(),
            };
            let mut msg: libc::msghdr = zeroed();
            msg.msg_iov = &mut iov;
            msg.msg_iovlen = 1;
            msg.msg_control = control.as_mut_ptr().cast();
            let size = size_of::<RawFd>() as u32;
            msg.msg_controllen = libc::CMSG_SPACE(size) as _;
            assert!(msg.msg_controllen as usize <= size_of_val(&control));
            let hdr = libc::CMSG_FIRSTHDR(&msg);
            (*hdr).cmsg_level = libc::SOL_SOCKET;
            (*hdr).cmsg_type = libc::SCM_RIGHTS;
            (*hdr).cmsg_len = libc::CMSG_LEN(size) as _;
            libc::CMSG_DATA(hdr).cast::<RawFd>().write(fd);
            libc::sendmsg(
                self.0.as_raw_fd(),
                &msg,
                libc::MSG_DONTWAIT | libc::MSG_NOSIGNAL,
            ) == size_of::<Packet>() as isize
        }
    }
}

struct Allocation {
    raw: ash::Device,
    image: vk::Image,
    memory: vk::DeviceMemory,
    // ash::Device is only a dispatch table. Keep the parent alive through Drop.
    _owner: wgpu::Device,
}
impl Drop for Allocation {
    fn drop(&mut self) {
        // SAFETY: retained by the submitted-work callback until GPU completion.
        // Null memory is permitted on a partially constructed allocation.
        unsafe {
            self.raw.destroy_image(self.image, None);
            self.raw.free_memory(self.memory, None);
        }
    }
}

pub struct Export {
    allocation: Allocation,
    fd: OwnedFd,
    family: u32,
    device_id: [u8; 16],
    driver_id: [u8; 16],
    memory_type: u32,
    size: u64,
    shared: AtomicBool,
    encoded: AtomicBool,
}

const HANDLE: vk::ExternalMemoryHandleTypeFlags = vk::ExternalMemoryHandleTypeFlags::OPAQUE_FD;

pub fn allocate(
    device: &wgpu::Device,
    desc: &wgpu::TextureDescriptor<'_>,
    code: u32,
) -> Option<(wgpu::Texture, Export)> {
    let format = match code {
        1 => vk::Format::B8G8R8A8_UNORM,
        2 => vk::Format::R8G8B8A8_UNORM,
        _ => return None,
    };
    let usage = vk::ImageUsageFlags::TRANSFER_SRC
        | vk::ImageUsageFlags::TRANSFER_DST
        | vk::ImageUsageFlags::SAMPLED;
    // SAFETY: all handles come from this device. The dedicated allocation is
    // disjoint from wgpu's allocator and is never exposed before a full copy.
    let export = unsafe {
        let hal = device.as_hal::<Vulkan>()?;
        if !hal
            .enabled_device_extensions()
            .contains(&external_memory_fd::NAME)
        {
            return None;
        }
        let instance = hal.shared_instance().raw_instance();
        let physical = hal.raw_physical_device();
        let raw = hal.raw_device();
        if hal.shared_instance().instance_api_version() < vk::API_VERSION_1_1
            || instance
                .get_physical_device_properties(physical)
                .api_version
                < vk::API_VERSION_1_1
        {
            return None;
        }
        let mut id = vk::PhysicalDeviceIDProperties::default();
        let mut props = vk::PhysicalDeviceProperties2::default().push_next(&mut id);
        instance.get_physical_device_properties2(physical, &mut props);
        let mut ext = vk::PhysicalDeviceExternalImageFormatInfo::default().handle_type(HANDLE);
        let info = vk::PhysicalDeviceImageFormatInfo2::default()
            .format(format)
            .ty(vk::ImageType::TYPE_2D)
            .tiling(vk::ImageTiling::OPTIMAL)
            .usage(usage)
            .push_next(&mut ext);
        let mut external = vk::ExternalImageFormatProperties::default();
        let mut support = vk::ImageFormatProperties2::default().push_next(&mut external);
        instance
            .get_physical_device_image_format_properties2(physical, &info, &mut support)
            .ok()?;
        let needed =
            vk::ExternalMemoryFeatureFlags::EXPORTABLE | vk::ExternalMemoryFeatureFlags::IMPORTABLE;
        if !external
            .external_memory_properties
            .external_memory_features
            .contains(needed)
        {
            return None;
        }
        let mut external_image = vk::ExternalMemoryImageCreateInfo::default().handle_types(HANDLE);
        let create = vk::ImageCreateInfo::default()
            .push_next(&mut external_image)
            .image_type(vk::ImageType::TYPE_2D)
            .format(format)
            .extent(vk::Extent3D {
                width: desc.size.width,
                height: desc.size.height,
                depth: 1,
            })
            .mip_levels(1)
            .array_layers(1)
            .samples(vk::SampleCountFlags::TYPE_1)
            .tiling(vk::ImageTiling::OPTIMAL)
            .usage(usage)
            .sharing_mode(vk::SharingMode::EXCLUSIVE);
        let image = raw.create_image(&create, None).ok()?;
        let mut allocation = Allocation {
            raw: raw.clone(),
            image,
            memory: vk::DeviceMemory::null(),
            _owner: device.clone(),
        };
        let req = raw.get_image_memory_requirements(image);
        let types = instance.get_physical_device_memory_properties(physical);
        let memory_type = (0..types.memory_type_count).find(|&i| {
            req.memory_type_bits & (1 << i) != 0
                && types.memory_types[i as usize]
                    .property_flags
                    .contains(vk::MemoryPropertyFlags::DEVICE_LOCAL)
        })?;
        let mut dedicated = vk::MemoryDedicatedAllocateInfo::default().image(image);
        let mut output = vk::ExportMemoryAllocateInfo::default().handle_types(HANDLE);
        let alloc = vk::MemoryAllocateInfo::default()
            .allocation_size(req.size)
            .memory_type_index(memory_type)
            .push_next(&mut dedicated)
            .push_next(&mut output);
        allocation.memory = raw.allocate_memory(&alloc, None).ok()?;
        raw.bind_image_memory(image, allocation.memory, 0).ok()?;
        let get = vk::MemoryGetFdInfoKHR::default()
            .memory(allocation.memory)
            .handle_type(HANDLE);
        let fd = external_memory_fd::Device::new(instance, raw)
            .get_memory_fd(&get)
            .ok()?;
        Export {
            allocation,
            fd: OwnedFd::from_raw_fd(fd),
            family: hal.queue_family_index(),
            device_id: id.device_uuid,
            driver_id: id.driver_uuid,
            memory_type,
            size: req.size,
            shared: AtomicBool::new(false),
            encoded: AtomicBool::new(false),
        }
    };
    let mut private = desc.clone();
    private.usage |= wgpu::TextureUsages::COPY_SRC;
    Some((device.create_texture(&private), export))
}

impl Export {
    pub fn take_encoded(&self) -> bool {
        self.encoded.swap(false, Ordering::AcqRel)
    }

    pub fn copy_from(&self, encoder: &mut wgpu::CommandEncoder, texture: &wgpu::Texture) {
        encoder.transition_resources(
            std::iter::empty(),
            std::iter::once(wgpu::TextureTransition {
                texture,
                selector: None,
                state: wgpu::TextureUses::COPY_SRC,
            }),
        );
        // SAFETY: graph owns both images through submission. wgpu tracks the
        // source as TRANSFER_SRC_OPTIMAL throughout the raw commands. Foreign
        // ownership is transferred in GENERAL on both sides, after the matching
        // lease release and before advertising the next completed frame.
        unsafe {
            let Some(source) = texture.as_hal::<Vulkan>().map(|t| t.raw_handle()) else {
                return;
            };
            encoder.as_hal_mut::<Vulkan, _, _>(|hal| {
                let Some(hal) = hal else { return };
                let raw = &self.allocation.raw;
                let cmd = hal.raw_handle();
                let dst = self.allocation.image;
                let color = vk::ImageAspectFlags::COLOR;
                let base = vk::ImageMemoryBarrier::default()
                    .image(dst)
                    .subresource_range(
                        vk::ImageSubresourceRange::default()
                            .aspect_mask(color)
                            .level_count(1)
                            .layer_count(1),
                    )
                    .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                    .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED);
                let general = vk::ImageLayout::GENERAL;
                let transfer = vk::ImageLayout::TRANSFER_DST_OPTIMAL;
                let barrier = |b| {
                    raw.cmd_pipeline_barrier(
                        cmd,
                        vk::PipelineStageFlags::ALL_COMMANDS,
                        vk::PipelineStageFlags::ALL_COMMANDS,
                        vk::DependencyFlags::empty(),
                        &[],
                        &[],
                        &[b],
                    )
                };
                let old = if self.shared.swap(true, Ordering::AcqRel) {
                    barrier(
                        base.old_layout(general)
                            .new_layout(general)
                            .src_queue_family_index(vk::QUEUE_FAMILY_EXTERNAL)
                            .dst_queue_family_index(self.family)
                            .dst_access_mask(vk::AccessFlags::TRANSFER_WRITE),
                    );
                    general
                } else {
                    vk::ImageLayout::UNDEFINED
                };
                barrier(
                    base.old_layout(old)
                        .new_layout(transfer)
                        .dst_access_mask(vk::AccessFlags::TRANSFER_WRITE),
                );
                let layer = vk::ImageSubresourceLayers::default()
                    .aspect_mask(color)
                    .layer_count(1);
                let copy = vk::ImageCopy::default()
                    .src_subresource(layer)
                    .dst_subresource(layer)
                    .extent(vk::Extent3D {
                        width: texture.width(),
                        height: texture.height(),
                        depth: 1,
                    });
                raw.cmd_copy_image(
                    cmd,
                    source,
                    vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                    dst,
                    transfer,
                    &[copy],
                );
                barrier(
                    base.old_layout(transfer)
                        .new_layout(general)
                        .src_access_mask(vk::AccessFlags::TRANSFER_WRITE),
                );
                barrier(
                    base.old_layout(general)
                        .new_layout(general)
                        .src_queue_family_index(self.family)
                        .dst_queue_family_index(vk::QUEUE_FAMILY_EXTERNAL)
                        .src_access_mask(vk::AccessFlags::MEMORY_WRITE),
                );
                self.encoded.store(true, Ordering::Release);
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::{UnixDatagram, UnixStream};

    #[test]
    fn only_connected_unix_seqpackets_are_accepted() {
        let name = |fd: RawFd| fd.to_string();
        let (stream, _other) = UnixStream::pair().unwrap();
        let (datagram, _other) = UnixDatagram::pair().unwrap();
        for fd in [0, 1, 2, stream.as_raw_fd(), datagram.as_raw_fd()] {
            assert!(Endpoint::open(&name(fd)).is_none());
        }
        // SAFETY: immediately adopt the new, unconnected socket for this test.
        unsafe {
            let fd = libc::socket(libc::AF_UNIX, libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC, 0);
            assert!(fd >= 0);
            let socket = OwnedFd::from_raw_fd(fd);
            assert!(Endpoint::open(&name(socket.as_raw_fd())).is_none());
        }
    }

    #[test]
    fn packet_boundaries_nonblocking_and_disconnect() {
        let mut pair = [-1; 2];
        // SAFETY: adopt both endpoints. Use only fixed-size byte buffers.
        unsafe {
            assert_eq!(
                libc::socketpair(
                    libc::AF_UNIX,
                    libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC,
                    0,
                    pair.as_mut_ptr()
                ),
                0
            );
            let socket = OwnedFd::from_raw_fd(pair[0]);
            let peer = OwnedFd::from_raw_fd(pair[1]);
            let endpoint = Endpoint::open(&socket.as_raw_fd().to_string()).unwrap();
            assert_eq!(
                libc::fcntl(socket.as_raw_fd(), libc::F_GETFL) & libc::O_NONBLOCK,
                0
            );
            drop(socket);
            assert!(endpoint.poll().unwrap().is_none());
            let bytes = [1u8; 25];
            for n in [23, 24, 25] {
                assert_eq!(
                    libc::send(
                        peer.as_raw_fd(),
                        bytes.as_ptr().cast(),
                        n,
                        libc::MSG_NOSIGNAL
                    ),
                    n as isize
                );
                assert_eq!(endpoint.poll().is_ok(), n == 24);
            }
            drop(peer);
            assert!(endpoint.poll().is_err());
            assert!(!endpoint.send_fd(Packet::default(), endpoint.0.as_raw_fd()));
        }
    }
}
