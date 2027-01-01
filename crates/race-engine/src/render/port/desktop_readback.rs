use super::*;

impl Port {
    /// Read back the composed color attachment in the exact presented top-down
    /// orientation (matching `PRESENT` and `surface_region::Presenter`).
    pub(crate) fn read_rgba(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        id: u32,
    ) -> Result<([u32; 2], Vec<u8>), String> {
        let image = self.target(id)?;
        let [width, height] = image.size;
        let row = width * 4;
        let alignment = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let padded = row.div_ceil(alignment) * alignment;
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Screenshot readback"),
            size: u64::from(padded) * u64::from(height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        encoder.copy_texture_to_buffer(
            image.texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: None,
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        let submission = queue.submit([encoder.finish()]);
        let slice = buffer.slice(..);
        let (sender, receiver) = std::sync::mpsc::sync_channel(1);
        slice.map_async(wgpu::MapMode::Read, move |result| {
            let _ = sender.send(result);
        });
        device
            .poll(wgpu::PollType::wait_for(submission))
            .map_err(|err| err.to_string())?;
        receiver
            .recv()
            .map_err(|err| err.to_string())?
            .map_err(|err| err.to_string())?;
        let mapped = slice.get_mapped_range();
        Ok((
            [width, height],
            unpack_presented_rgba(&mapped, width as usize, padded as usize),
        ))
    }
}

/// Port render targets store rows bottom-up (row 0 = bottom of screen), and
/// `PRESENT` / `surface_region::Presenter` flip Y when presenting to the native
/// swapchain. Reversing rows here guarantees CPU readback matches the live
/// presented window pixel-for-pixel.
fn unpack_presented_rgba(mapped: &[u8], width: usize, padded_bytes_per_row: usize) -> Vec<u8> {
    let row_bytes = width * 4;
    let rows = mapped.chunks_exact(padded_bytes_per_row);
    let mut pixels = Vec::with_capacity(rows.len() * row_bytes);
    for line in rows.rev() {
        pixels.extend_from_slice(&line[..row_bytes]);
    }
    pixels
}

#[cfg(test)]
mod readback_tests {
    use super::unpack_presented_rgba;

    #[test]
    fn presented_readback_flips_bottom_up_port_target_to_top_down_pixels() {
        // Row 0 in Port target is bottom (road = green); row 1 is top (sky = blue).
        // Padded to 256 bytes per row (wgpu COPY_BYTES_PER_ROW_ALIGNMENT).
        let mut mapped = vec![0u8; 512];
        mapped[0..4].copy_from_slice(&[0, 255, 0, 255]); // bottom-left
        mapped[4..8].copy_from_slice(&[10, 200, 0, 255]); // bottom-right
        mapped[256..260].copy_from_slice(&[0, 128, 255, 255]); // top-left
        mapped[260..264].copy_from_slice(&[20, 140, 255, 255]); // top-right
        let pixels = unpack_presented_rgba(&mapped, 2, 256);
        assert_eq!(
            pixels,
            vec![
                0, 128, 255, 255, 20, 140, 255, 255, // presented top row (sky)
                0, 255, 0, 255, 10, 200, 0, 255, // presented bottom row (road)
            ]
        );
    }
}
