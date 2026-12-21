//! Stream small P872 buffers through the existing graph encoder.
//! Each DrawState owns one belt, so recovery never reuses a different device's chunks.
use wgpu::{Buffer, BufferSize, CommandEncoder, Device, Queue};

const CHUNK: u64 = 256 * 1024;

struct Copy {
    source: Buffer,
    offset: u64,
    target: Buffer,
    destination: u64,
    size: u64,
}

pub(crate) struct Uploads {
    belt: wgpu::util::StagingBelt,
    copies: Vec<Copy>,
}

impl Default for Uploads {
    fn default() -> Self {
        Self {
            belt: wgpu::util::StagingBelt::new(CHUNK),
            copies: Vec::new(),
        }
    }
}

impl Uploads {
    pub(crate) fn begin_prepare(&mut self) {
        // RenderApp runs synchronously. The previous graph has submitted, even
        // for a rejected view or a diagnostic update without a surface.
        assert!(
            self.copies.is_empty(),
            "Unencoded scene uploads from prior frame"
        );
        self.belt.recall();
    }

    pub(crate) fn encode(&mut self, encoder: &mut CommandEncoder) {
        self.belt.finish();
        for copy in self.copies.drain(..) {
            encoder.copy_buffer_to_buffer(
                &copy.source,
                copy.offset,
                &copy.target,
                copy.destination,
                copy.size,
            );
        }
    }
}

pub(crate) struct Writer<'a> {
    pub device: &'a Device,
    pub queue: &'a Queue,
    pub uploads: &'a mut Uploads,
}
impl Writer<'_> {
    pub(super) fn write_buffer(&mut self, target: &Buffer, destination: u64, bytes: &[u8]) {
        let size = bytes.len() as u64;
        // Queue writes run before graph copies, regardless of recording order.
        // Route by immutable buffer capacity so overlapping writes to one
        // target can never switch paths. Keep large buffers out of the belt.
        if size == 0
            || target.size() > CHUNK
            || destination % wgpu::COPY_BUFFER_ALIGNMENT != 0
            || size % wgpu::COPY_BUFFER_ALIGNMENT != 0
            || size > target.size().saturating_sub(destination)
        {
            self.queue.write_buffer(target, destination, bytes);
            return;
        }
        let slice = self.uploads.belt.allocate(
            BufferSize::new(size).unwrap(),
            BufferSize::new(wgpu::COPY_BUFFER_ALIGNMENT).unwrap(),
            self.device,
        );
        slice.get_mapped_range_mut().copy_from_slice(bytes);
        self.uploads.copies.push(Copy {
            source: slice.buffer().clone(),
            offset: slice.offset(),
            target: target.clone(),
            destination,
            size,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wgpu::BufferUsages as Usage;

    fn device() -> (Device, Queue) {
        let instance = wgpu::Instance::default();
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
        pollster::block_on(adapter.request_device(&Default::default())).unwrap()
    }

    fn buffer(device: &Device, size: u64, usage: Usage) -> Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size,
            usage,
            mapped_at_creation: false,
        })
    }

    fn read(device: &Device, readback: &Buffer) -> Vec<u8> {
        readback
            .slice(..)
            .map_async(wgpu::MapMode::Read, |r| r.unwrap());
        device.poll(wgpu::PollType::Wait).unwrap();
        readback.slice(..).get_mapped_range().to_vec()
    }

    #[test]
    fn prefix_and_partial_writes_survive_recall_and_an_empty_frame() {
        let (device, queue) = device();
        let target = buffer(&device, 16, Usage::COPY_DST | Usage::COPY_SRC);
        let readback = buffer(&device, 16, Usage::COPY_DST | Usage::MAP_READ);
        let mut uploads = Uploads::default();
        for (offset, data) in [
            (0, &[1; 16][..]),
            (0, &[2; 8][..]),
            (0, &[][..]),
            (12, &[3; 4][..]),
        ] {
            uploads.begin_prepare();
            let mut encoder = device.create_command_encoder(&Default::default());
            if !data.is_empty() {
                Writer {
                    device: &device,
                    queue: &queue,
                    uploads: &mut uploads,
                }
                .write_buffer(&target, offset, data);
            }
            uploads.encode(&mut encoder);
            encoder.copy_buffer_to_buffer(&target, 0, &readback, 0, 16);
            queue.submit([encoder.finish()]);
        }
        assert_eq!(
            read(&device, &readback),
            [2, 2, 2, 2, 2, 2, 2, 2, 1, 1, 1, 1, 3, 3, 3, 3]
        );
    }

    #[test]
    fn overlapping_small_large_small_writes_keep_recording_order() {
        let (device, queue) = device();
        let large = buffer(&device, CHUNK + 4, Usage::COPY_DST | Usage::COPY_SRC);
        let small = buffer(&device, 8, Usage::COPY_DST | Usage::COPY_SRC);
        let readback = buffer(&device, 16, Usage::COPY_DST | Usage::MAP_READ);
        let mut uploads = Uploads::default();
        let mut writer = Writer {
            device: &device,
            queue: &queue,
            uploads: &mut uploads,
        };
        writer.write_buffer(&large, 0, &[1; 8]);
        writer.write_buffer(&small, 0, &[4; 8]);
        writer.write_buffer(&large, 0, &vec![2; large.size() as usize]);
        writer.write_buffer(&large, 4, &[3; 4]);
        writer.write_buffer(&small, 4, &[5; 4]);
        assert_eq!(uploads.copies.len(), 2);
        let mut encoder = device.create_command_encoder(&Default::default());
        uploads.encode(&mut encoder);
        encoder.copy_buffer_to_buffer(&large, 0, &readback, 0, 8);
        encoder.copy_buffer_to_buffer(&small, 0, &readback, 8, 8);
        queue.submit([encoder.finish()]);
        assert_eq!(
            read(&device, &readback),
            [2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5]
        );
    }

    #[test]
    fn graph_drains_accepted_uploads_without_a_surface() {
        use crate::native_scene_graph::{NativeSceneNode, NativeScenePass};
        use bevy::render::{
            render_graph::{Node, RenderGraph, RenderGraphContext},
            renderer::RenderContext,
        };
        let (device, queue) = device();
        let target = buffer(&device, 8, Usage::COPY_DST | Usage::COPY_SRC);
        let readback = buffer(&device, 8, Usage::COPY_DST | Usage::MAP_READ);
        let mut state = crate::DrawState::default();
        let uploads = state.scene_assets.uploads.get_mut().unwrap();
        Writer {
            device: &device,
            queue: &queue,
            uploads,
        }
        .write_buffer(&target, 0, &[7; 8]);
        let mut world = bevy::prelude::World::new();
        world.insert_resource(state);
        let mut graph = RenderGraph::default();
        graph.add_node(NativeScenePass, NativeSceneNode);
        let node = graph.get_node_state(NativeScenePass).unwrap();
        let mut ctx = RenderGraphContext::new(&graph, node, &[], &mut []);
        let mut render = RenderContext::new(device.clone().into(), None);
        NativeSceneNode.run(&mut ctx, &mut render, &world).unwrap();
        render
            .command_encoder()
            .copy_buffer_to_buffer(&target, 0, &readback, 0, 8);
        bevy::tasks::ComputeTaskPool::get_or_init(Default::default);
        queue.submit(render.finish().0);
        let state = world.resource::<crate::DrawState>();
        assert!(state.scene_assets.uploads.lock().unwrap().copies.is_empty());
        assert_eq!(read(&device, &readback), [7; 8]);
    }
}
