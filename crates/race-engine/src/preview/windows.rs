use super::{Frame, Release};
use std::{
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr::{null, null_mut},
};
use windows::Win32::Graphics::{Direct3D12::*, Dxgi::Common::*};
use windows_sys::Win32::{
    Foundation::{
        CompareObjectHandles, DuplicateHandle, GetLastError, DUPLICATE_SAME_ACCESS, ERROR_NO_DATA,
    },
    Storage::FileSystem::{GetFileType, ReadFile, WriteFile, FILE_TYPE_PIPE},
    System::{
        Console::{GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE},
        Pipes::{
            GetNamedPipeInfo, SetNamedPipeHandleState, PIPE_NOWAIT, PIPE_READMODE_MESSAGE,
            PIPE_SERVER_END, PIPE_TYPE_MESSAGE,
        },
        Threading::GetCurrentProcess,
    },
};

pub struct Endpoint(OwnedHandle);
pub struct Export(OwnedHandle);

impl Endpoint {
    pub fn open(name: &str) -> Option<Self> {
        let raw = name.parse::<usize>().ok()?;
        let handle = raw as *mut _;
        // SAFETY: validate the inherited client endpoint. The duplicate is
        // non-inheritable and owned here. Only dedicated message pipes qualify.
        unsafe {
            if raw < 3
                || GetFileType(handle) != FILE_TYPE_PIPE
                || [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE]
                    .into_iter()
                    .any(|id| {
                        let stream = GetStdHandle(id);
                        !stream.is_null() && CompareObjectHandles(stream, handle) != 0
                    })
            {
                return None;
            }
            let mut mode = 0;
            if GetNamedPipeInfo(handle, &mut mode, null_mut(), null_mut(), null_mut()) == 0
                || mode & (PIPE_TYPE_MESSAGE | PIPE_SERVER_END) != PIPE_TYPE_MESSAGE
            {
                return None;
            }
            let mut copy = null_mut();
            let process = GetCurrentProcess();
            if DuplicateHandle(
                process,
                handle,
                process,
                &mut copy,
                0,
                0,
                DUPLICATE_SAME_ACCESS,
            ) == 0
            {
                return None;
            }
            let owned = OwnedHandle::from_raw_handle(copy);
            let mode = PIPE_READMODE_MESSAGE | PIPE_NOWAIT;
            if SetNamedPipeHandleState(copy, &mode, null(), null()) == 0 {
                return None;
            }
            Some(Self(owned))
        }
    }
    pub fn poll(&self) -> Result<Option<Release>, ()> {
        let mut ack = Release::default();
        let mut n = 0;
        // SAFETY: fixed-size POD with no padding. This synchronous endpoint
        // uses PIPE_NOWAIT and cannot wait for new data.
        unsafe {
            if ReadFile(
                self.0.as_raw_handle(),
                (&mut ack as *mut Release).cast(),
                24,
                &mut n,
                null_mut(),
            ) == 0
            {
                return if GetLastError() == ERROR_NO_DATA {
                    Ok(None)
                } else {
                    Err(())
                };
            }
        }
        if n == 24 {
            Ok(Some(ack))
        } else {
            Err(())
        }
    }
    pub fn send(&self, export: &Export, mut frame: Frame) -> bool {
        frame.handle = export.0.as_raw_handle() as u64;
        let mut n = 0;
        // SAFETY: the receiver duplicates the resource from its own child
        // process. No access to the parent's handle table is requested.
        unsafe {
            WriteFile(
                self.0.as_raw_handle(),
                (&frame as *const Frame).cast(),
                64,
                &mut n,
                null_mut(),
            ) != 0
                && n == 64
        }
    }
}

pub fn allocate(
    device: &wgpu::Device,
    desc: &wgpu::TextureDescriptor,
    format: u32,
) -> Option<(wgpu::Texture, Export)> {
    use wgpu::hal::{api::Dx12, dx12::Device};
    let heap = D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_DEFAULT,
        CreationNodeMask: 1,
        VisibleNodeMask: 1,
        ..Default::default()
    };
    let info = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: desc.size.width.into(),
        Height: desc.size.height,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: if format == 1 {
            DXGI_FORMAT_B8G8R8A8_UNORM
        } else {
            DXGI_FORMAT_R8G8B8A8_UNORM
        },
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Layout: D3D12_TEXTURE_LAYOUT_UNKNOWN,
        Flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
        ..Default::default()
    };
    // SAFETY: the default heap is zero initialized. Use the renderer's
    // device and matching single-level attachment descriptor. The graph
    // transitions the export to COMMON after each fully cleared render pass.
    unsafe {
        let (resource, handle) = {
            let native = device.as_hal::<Dx12>()?;
            let gpu = native.raw_device();
            let mut resource: Option<ID3D12Resource> = None;
            gpu.CreateCommittedResource(
                &heap,
                D3D12_HEAP_FLAG_SHARED,
                &info,
                D3D12_RESOURCE_STATE_COMMON,
                None,
                &mut resource,
            )
            .ok()?;
            let resource = resource?;
            let handle = gpu
                .CreateSharedHandle(&resource, None, 0x10000000, windows::core::PCWSTR::null())
                .ok()?;
            (resource, OwnedHandle::from_raw_handle(handle.0))
        };
        let raw = Device::texture_from_raw(resource, desc.format, desc.dimension, desc.size, 1, 1);
        Some((
            device.create_texture_from_hal::<Dx12>(raw, desc),
            Export(handle),
        ))
    }
}
