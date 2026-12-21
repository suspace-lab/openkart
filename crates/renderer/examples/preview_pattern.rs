//! Asset-free producer for exercising the standalone viewers on a native GPU.
//! Launch via openkart-preview, exactly as you would the desktop executable.
#[cfg(target_os = "macos")]
extern crate openkart_renderer; // Link the same Objective-C shim as the game.
#[cfg(any(target_os = "macos", target_os = "linux", windows))]
#[path = "../../race-engine/src/preview/native.rs"]
mod native;

#[cfg(any(target_os = "macos", target_os = "linux", windows))]
fn main() {
    use native::{platform, Frame};
    use std::time::{Duration, Instant};
    let mut args = std::env::args().skip(1);
    assert_eq!(args.next().as_deref(), Some("session"));
    assert_eq!(args.next().as_deref(), Some("--preview-v1"));
    let endpoint = std::sync::Arc::new(
        platform::Endpoint::open(&args.next().unwrap()).expect("preview endpoint"),
    );
    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
        backends: if cfg!(windows) {
            wgpu::Backends::DX12
        } else if cfg!(target_os = "macos") {
            wgpu::Backends::METAL
        } else {
            wgpu::Backends::VULKAN
        },
        ..Default::default()
    });
    let adapter =
        pollster::block_on(instance.request_adapter(&Default::default())).expect("adapter");
    eprintln!("Preview adapter: {:?}", adapter.get_info().backend);
    let (device, queue) =
        pollster::block_on(adapter.request_device(&Default::default())).expect("device");
    let mut sequence = 0;
    for generation in 1..=2 {
        let width = if generation == 1 { 320 } else { 480 };
        let height = 240;
        let rgba = generation == 2 && !cfg!(target_os = "macos");
        let desc = wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: if rgba {
                wgpu::TextureFormat::Rgba8Unorm
            } else {
                wgpu::TextureFormat::Bgra8Unorm
            },
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        };
        let format = if rgba { 2 } else { 1 };
        let target = native::Target::allocate(&device, &desc, format).expect("shared texture");
        let view = target.texture.create_view(&Default::default());
        for color in [wgpu::Color::RED, wgpu::Color::GREEN, wgpu::Color::BLUE] {
            let mut encoder = device.create_command_encoder(&Default::default());
            drop(encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(color),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            }));
            target.finish(&mut encoder);
            #[cfg(target_os = "linux")]
            assert!(target.export.take_encoded());
            queue.submit([encoder.finish()]);
            sequence += 1;
            let frame = Frame {
                magic: *b"OKP1",
                generation,
                sequence,
                width,
                height,
                format,
                pid: std::process::id(),
                ..Default::default()
            };
            let sender = endpoint.clone();
            let export = target.export.clone();
            queue.on_submitted_work_done(move || assert!(sender.send(&export, frame)));
            device.poll(wgpu::PollType::Wait).unwrap();
            let start = Instant::now();
            loop {
                if let Some(ack) = endpoint.poll().expect("viewer disconnected") {
                    assert!(frame.accepts(ack));
                    break;
                }
                assert!(start.elapsed() < Duration::from_secs(10), "release timeout");
                std::thread::sleep(Duration::from_millis(2));
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }
    eprintln!("Preview releases: {sequence}");
}

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
fn main() {}
