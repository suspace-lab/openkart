//! Standalone DX12 launcher. No engine, asset or Rust workspace dependency.
use std::{
    env,
    fs::File,
    io::{self, Read, Write},
    mem::ManuallyDrop,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    process::{Child, Command, Stdio},
    ptr::{null, null_mut},
    thread,
    time::{Duration, Instant},
};
use windows::{
    core::{w, Interface},
    Win32::{
        Foundation::{HANDLE, HWND},
        Graphics::{
            Direct3D::D3D_FEATURE_LEVEL_11_0,
            Direct3D12::*,
            Dxgi::{Common::*, *},
        },
        System::Com::CoCreateGuid,
        UI::WindowsAndMessaging::*,
    },
};
use windows_sys::Win32::{
    Foundation::{
        DuplicateHandle, DUPLICATE_SAME_ACCESS, ERROR_BROKEN_PIPE, GENERIC_READ, GENERIC_WRITE,
        INVALID_HANDLE_VALUE,
    },
    Security::SECURITY_ATTRIBUTES,
    Storage::FileSystem::{
        CreateFileW, FILE_FLAG_FIRST_PIPE_INSTANCE, OPEN_EXISTING, PIPE_ACCESS_DUPLEX,
    },
    System::{Pipes::*, Threading::GetCurrentProcess},
};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn launch() -> Result<(Child, File)> {
    let mut args = env::args_os().skip(1);
    let binary = args
        .next()
        .ok_or("Usage: openkart-preview OPENKART [run flags...]")?;
    // Only the client end is inheritable in this single-threaded launcher.
    unsafe {
        let name: Vec<_> = format!(r"\\.\pipe\openkart-{:?}", CoCreateGuid()?)
            .encode_utf16()
            .chain([0])
            .collect();
        let server = CreateNamedPipeW(
            name.as_ptr(),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            4096,
            4096,
            0,
            null(),
        );
        if server == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error().into());
        }
        let server = File::from_raw_handle(server);
        let security = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: null_mut(),
            bInheritHandle: 1,
        };
        let client = CreateFileW(
            name.as_ptr(),
            GENERIC_READ | GENERIC_WRITE,
            0,
            &security,
            OPEN_EXISTING,
            0,
            null_mut(),
        );
        if client == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error().into());
        }
        let client = OwnedHandle::from_raw_handle(client);
        let child = Command::new(binary)
            .args(["session", "--preview-v1"])
            .arg((client.as_raw_handle() as usize).to_string())
            .args(args)
            .stdin(Stdio::null())
            .spawn()?;
        Ok((child, server))
    }
}

#[derive(Clone, Copy)]
struct Extent(u32, u32, DXGI_FORMAT);

impl Extent {
    fn verify(self, info: D3D12_RESOURCE_DESC) -> Result<()> {
        if info.Width != u64::from(self.0)
            || info.Height != self.1
            || info.Format != self.2
            || info.Dimension != D3D12_RESOURCE_DIMENSION_TEXTURE2D
            || info.SampleDesc.Count != 1
            || info.MipLevels != 1
            || info.DepthOrArraySize != 1
        {
            return Err("invalid preview texture".into());
        }
        Ok(())
    }
}

struct View {
    device: ID3D12Device,
    queue: ID3D12CommandQueue,
    swap: IDXGISwapChain3,
    generation: u64,
    fence: ID3D12Fence,
}

impl View {
    unsafe fn open(hwnd: HWND, handle: HANDLE, generation: u64, extent: Extent) -> Result<Self> {
        let factory: IDXGIFactory4 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0))?;
        for index in 0.. {
            let Ok(adapter) = factory.EnumAdapters1(index) else {
                break;
            };
            let mut device = None;
            if D3D12CreateDevice(&adapter, D3D_FEATURE_LEVEL_11_0, &mut device).is_err() {
                continue;
            }
            let device: ID3D12Device = device.ok_or("missing device")?;
            let mut source: Option<ID3D12Resource> = None;
            if device.OpenSharedHandle(handle, &mut source).is_err() {
                continue;
            }
            let info = source.ok_or("missing preview")?.GetDesc();
            extent.verify(info)?;
            let queue: ID3D12CommandQueue =
                device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC::default())?;
            let swap = factory
                .CreateSwapChainForHwnd(
                    &queue,
                    hwnd,
                    &DXGI_SWAP_CHAIN_DESC1 {
                        Width: info.Width as u32,
                        Height: info.Height,
                        Format: info.Format,
                        SampleDesc: info.SampleDesc,
                        BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                        BufferCount: 2,
                        SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
                        ..Default::default()
                    },
                    None,
                    None,
                )?
                .cast()?;
            let fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE)?;
            return Ok(Self {
                device,
                queue,
                swap,
                generation,
                fence,
            });
        }
        Err("No compatible DX12 adapter".into())
    }

    unsafe fn display(&self, handle: HANDLE, sequence: u64, extent: Extent) -> Result<()> {
        let mut source = None;
        self.device.OpenSharedHandle(handle, &mut source)?;
        let source: ID3D12Resource = source.ok_or("missing preview texture")?;
        let destination: ID3D12Resource =
            self.swap.GetBuffer(self.swap.GetCurrentBackBufferIndex())?;
        extent.verify(source.GetDesc())?;
        extent.verify(destination.GetDesc())?;
        let alloc: ID3D12CommandAllocator = self
            .device
            .CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)?;
        let list: ID3D12GraphicsCommandList =
            self.device
                .CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &alloc, None)?;
        transition(
            &list,
            &destination,
            D3D12_RESOURCE_STATE_PRESENT,
            D3D12_RESOURCE_STATE_COPY_DEST,
        );
        transition(
            &list,
            &source,
            D3D12_RESOURCE_STATE_COMMON,
            D3D12_RESOURCE_STATE_COPY_SOURCE,
        );
        list.CopyResource(&destination, &source);
        transition(
            &list,
            &source,
            D3D12_RESOURCE_STATE_COPY_SOURCE,
            D3D12_RESOURCE_STATE_COMMON,
        );
        transition(
            &list,
            &destination,
            D3D12_RESOURCE_STATE_COPY_DEST,
            D3D12_RESOURCE_STATE_PRESENT,
        );
        list.Close()?;
        self.queue.ExecuteCommandLists(&[Some(list.cast()?)]);
        self.queue.Signal(&self.fence, sequence)?;
        self.swap.Present(1, DXGI_PRESENT(0)).ok()?;
        // Only the viewer waits. Never release a slot while this GPU is reading it.
        let start = Instant::now();
        loop {
            match self.fence.GetCompletedValue() {
                u64::MAX => return Err("preview device lost".into()),
                value if value >= sequence => return Ok(()),
                _ if start.elapsed() > Duration::from_secs(3) => {
                    return Err("preview fence timeout".into())
                }
                _ => thread::sleep(Duration::from_millis(1)),
            }
        }
    }
}

unsafe fn transition(
    list: &ID3D12GraphicsCommandList,
    resource: &ID3D12Resource,
    before: D3D12_RESOURCE_STATES,
    after: D3D12_RESOURCE_STATES,
) {
    let mut barrier = D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            Transition: ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                pResource: ManuallyDrop::new(Some(resource.clone())),
                Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                StateBefore: before,
                StateAfter: after,
            }),
        },
    };
    list.ResourceBarrier(std::slice::from_ref(&barrier));
    ManuallyDrop::drop(&mut (*barrier.Anonymous.Transition).pResource);
}

fn preview_eof(error: &io::Error, last: u64) -> bool {
    last != 0 && error.raw_os_error() == Some(ERROR_BROKEN_PIPE as i32)
}

#[test]
fn only_a_broken_pipe_after_a_frame_is_normal_eof() {
    let eof = io::Error::from_raw_os_error(ERROR_BROKEN_PIPE as i32);
    assert!(preview_eof(&eof, 6));
    assert!(!preview_eof(&eof, 0));
    let invalid =
        io::Error::from_raw_os_error(windows_sys::Win32::Foundation::ERROR_INVALID_HANDLE as i32);
    assert!(!preview_eof(&invalid, 6));
}

fn main() -> Result<()> {
    let (mut child, mut pipe) = launch()?;
    unsafe {
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("STATIC"),
            w!("OpenKart preview"),
            WS_VISIBLE | WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            800,
            600,
            None,
            None,
            None,
            None,
        )?;
        let mut view: Option<View> = None;
        let mut last = 0;
        while IsWindow(hwnd).as_bool() {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            if let Some(status) = child.try_wait()? {
                if !status.success() || last == 0 {
                    return Err("child exited without a successful preview".into());
                }
                break;
            }
            let mut count = 0;
            if PeekNamedPipe(
                pipe.as_raw_handle(),
                null_mut(),
                0,
                null_mut(),
                &mut count,
                null_mut(),
            ) == 0
            {
                // The producer can close the pipe before try_wait observes its exit.
                let error = io::Error::last_os_error();
                if preview_eof(&error, last) {
                    break;
                }
                return Err(format!("PeekNamedPipe failed: {error}").into());
            }
            if count == 0 {
                thread::sleep(Duration::from_millis(2));
                continue;
            }
            let mut frame = [0u8; 64];
            if pipe.read(&mut frame)? != 64
                || &frame[..4] != b"OKP1"
                || u32::from_le_bytes(frame[52..56].try_into()?) != child.id()
            {
                return Err("invalid preview message".into());
            }
            let generation = u64::from_le_bytes(frame[8..16].try_into()?);
            let sequence = u64::from_le_bytes(frame[16..24].try_into()?);
            let slot = u32::from_le_bytes(frame[4..8].try_into()?);
            let width = u32::from_le_bytes(frame[40..44].try_into()?);
            let height = u32::from_le_bytes(frame[44..48].try_into()?);
            let format = match u32::from_le_bytes(frame[48..52].try_into()?) {
                1 => DXGI_FORMAT_B8G8R8A8_UNORM,
                2 => DXGI_FORMAT_R8G8B8A8_UNORM,
                _ => return Err("unknown preview format".into()),
            };
            if slot >= 3
                || generation == 0
                || sequence == 0
                || !(1..=4096).contains(&width)
                || !(1..=4096).contains(&height)
            {
                return Err("invalid preview descriptor".into());
            }
            let extent = Extent(width, height, format);
            let raw = u64::from_le_bytes(frame[56..64].try_into()?) as usize;
            let mut copy = null_mut();
            if DuplicateHandle(
                child.as_raw_handle(),
                raw as *mut _,
                GetCurrentProcess(),
                &mut copy,
                0,
                0,
                DUPLICATE_SAME_ACCESS,
            ) == 0
            {
                return Err(io::Error::last_os_error().into());
            }
            let owned = OwnedHandle::from_raw_handle(copy);
            let handle = HANDLE(owned.as_raw_handle());
            if sequence > last {
                if view.as_ref().is_none_or(|v| v.generation != generation) {
                    drop(view.take());
                    view = Some(View::open(hwnd, handle, generation, extent)?);
                }
                view.as_ref().unwrap().display(handle, sequence, extent)?;
                last = sequence;
            }
            drop(owned);
            frame[..4].copy_from_slice(b"OKA1");
            pipe.write_all(&frame[..24])?;
        }
    }
    Ok(())
}
