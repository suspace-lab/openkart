//! Skin output demand after the original ordered pose/palette calculation.
//! Bones, collector history, sockets and clocks stay with the resident rig.
use super::{math, Edge, Skin};
use crate::world_scene::Geometry;

#[derive(Clone, Copy)]
enum OutputDemand {
    CpuMesh,
    GpuPalette { cpu_outline: bool },
}
impl OutputDemand {
    fn positions(self) -> bool {
        matches!(self, Self::CpuMesh | Self::GpuPalette { cpu_outline: true })
    }
    fn normals(self) -> bool {
        matches!(self, Self::CpuMesh)
    }
}

// One pair of buffers for the world's serial rig pass. The accepted mesh
// and each outline own their results. A checkpoint only needs pose history.
#[derive(Default)]
pub(super) struct Scratch {
    positions: Vec<[f64; 3]>,
    normals: Vec<[f64; 3]>,
}
impl Clone for Scratch {
    fn clone(&self) -> Self {
        Self::default()
    }
}

pub(super) fn publish(
    scratch: &mut Scratch,
    skin: &Skin,
    geometry: &mut Geometry,
    gpu_skin: bool,
    edges: &mut [Edge],
) -> Result<(), &'static str> {
    let demand = if gpu_skin {
        OutputDemand::GpuPalette {
            // An edge without an emitted geometry still owns classes/projection
            // history. Visibility and outline.enabled never remove that reader.
            cpu_outline: edges.iter().any(|edge| edge.body == skin.geometry),
        }
    } else {
        OutputDemand::CpuMesh
    };
    let Scratch { positions, normals } = scratch;
    positions.clear();
    normals.clear();
    if demand.positions() {
        positions.reserve(skin.vertices.len());
        if demand.normals() {
            normals.reserve(skin.vertices.len());
        }
        for v in &skin.vertices {
            let deform = |point: bool| {
                let at = if point { 0 } else { 3 };
                let a = skin.palette.get(v[6] as usize).copied().unwrap_or(math::ID);
                let p = [v[at], v[at + 1], v[at + 2]];
                let mut out = math::direction(a, p, point);
                if v[7] != 65535. {
                    let b = skin.palette.get(v[7] as usize).copied().unwrap_or(math::ID);
                    let second = math::direction(b, p, point);
                    for k in 0..3 {
                        out[k] = math::f(math::f(out[k] * v[8]) + math::f(second[k] * v[9]));
                    }
                }
                out
            };
            positions.push(deform(true));
            if demand.normals() {
                normals.push(deform(false));
            }
        }
    }
    // Keep the original metadata error after pure deformation and before any
    // geometry/outline publication. A later skin failure does not roll back an
    // already-published earlier skin or the rig's already-computed palette.
    if gpu_skin {
        let data = geometry.skin.as_mut().ok_or("GPU skin metadata missing")?;
        if !skin.palette.is_empty() {
            let palette = data.palette.as_mut_slice();
            for (i, m) in skin.palette.iter().enumerate() {
                let m = math::wide(*m);
                for k in 0..16 {
                    palette[i * 16 + k] = m[k] as f32;
                }
            }
        }
    } else {
        geometry.normals.resize(skin.wedges.len() * 3, 0.);
        // Acquire each writable column once. No consumer observes a partial
        // component, so a single COW check and revision per column suffice.
        if !skin.wedges.is_empty() {
            let dst = geometry.vertices.as_mut_slice();
            let normal_dst = geometry.normals.as_mut_slice();
            for (i, vertex) in skin.wedges.iter().enumerate() {
                for k in 0..3 {
                    dst[i * 9 + k] = positions[*vertex][k] as f32;
                    normal_dst[i * 3 + k] = normals[*vertex][k] as f32;
                }
            }
        }
    }
    for edge in edges {
        if edge.body == skin.geometry {
            edge.outline.positions.clone_from(positions);
        }
    }
    Ok(())
}

// Optimization note (skin-output-demand): GPU palette rendering without a CPU outline
// no longer computes unused CPU positions. CPU mesh and every outline reader
// keep the legacy f32 rounding sites, including hidden readers. Device skin is
// still opt-in: hardware/FPS gains NOT_MEASURED; default admission needs real
// rig/outline/attachment images, partial failures, rewind and recovery first.
// A GPU outline remains a separate candidate.

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actor_math::Reader;
    use crate::actor_outline::Outline;
    use crate::world_scene::SkinGpu;

    fn skin() -> Skin {
        let mut a = math::ID;
        a[3] = 2.;
        a[7] = -1.;
        a[11] = 0.5;
        let mut b = math::ID;
        b[0] = 0.5;
        b[5] = 2.;
        b[3] = 1.;
        b[7] = -3.;
        b[11] = 2.;
        Skin {
            geometry: 0,
            bones: vec![],
            vertices: vec![
                [1., 2., 3., 0., 1., 0., 0., 1., 0.25, 0.75],
                [-2., 0.5, -1., 1., 0., 0., 0., 65535., 1., 0.],
                [-0., 0., 1.25, -0., 0., 1., 11., 65535., 0., 0.],
            ],
            wedges: vec![2, 0, 1, 0],
            global: vec![],
            palette: vec![a, b],
        }
    }
    fn geometry(gpu: bool) -> Geometry {
        Geometry {
            unculled_indices: None,
            skin: gpu.then(|| SkinGpu {
                rest: vec![17., 19.].into(),
                palette: vec![-7.; 384].into(),
            }),
            normals: vec![-9.; 12].into(),
            vertices: vec![23.; 36].into(),
            indices: vec![0, 1, 2].into(),
            dynamic: true,
            vertex_capacity: 4,
            index_capacity: 3,
        }
    }
    fn outline(body: usize, enabled: bool) -> Edge {
        // A genuine nonempty original outline packet, with no emitted geometry.
        let mut packet = vec![3., 9., 9., 9., 8., 8., 8., 7., 7., 7., 1.];
        packet.extend([0., 1., 2., 65535., 65535., 65535., 1., 0.]);
        packet.extend([0., 1., 2.]);
        packet.extend([
            0.,
            0.,
            0.,
            0.,
            0.,
            0.,
            0.,
            0.,
            if enabled { 1. } else { 0. },
        ]);
        packet.resize(packet.len() + 1024 * 3, 0.);
        let mut reader = Reader {
            data: &packet,
            at: 0,
        };
        let outline = Outline::read(&mut reader).unwrap();
        assert_eq!(reader.at, packet.len());
        Edge {
            scope: 99,
            body,
            geometry: None,
            node: 99,
            outline,
        }
    }
    fn position_bits(values: &[[f64; 3]]) -> Vec<[u64; 3]> {
        values.iter().map(|row| row.map(f64::to_bits)).collect()
    }
    fn f32_bits(values: &[f32]) -> Vec<u32> {
        values.iter().map(|x| x.to_bits()).collect()
    }

    #[test]
    fn a_shorter_skin_reuses_space_without_changing_the_previous_outline() {
        let mut scratch = Scratch::default();
        let mut first = [outline(0, true)];
        let mut second = [outline(0, true)];
        let mut mesh = geometry(false);
        publish(&mut scratch, &skin(), &mut mesh, false, &mut first).unwrap();
        let saved = first[0].outline.positions.clone();
        let storage = scratch.positions.as_ptr();
        let mut shorter = skin();
        shorter.vertices.truncate(1);
        shorter.wedges.fill(0);
        publish(&mut scratch, &shorter, &mut mesh, false, &mut second).unwrap();
        assert_eq!(scratch.positions.as_ptr(), storage);
        assert_eq!(scratch.normals.len(), 1);
        assert_eq!(first[0].outline.positions, saved);
        assert_eq!(second[0].outline.positions, saved[..1]);
        assert_eq!(scratch.clone().positions.capacity(), 0);
    }

    #[test]
    fn cpu_mesh_and_nonempty_gpu_outline_keep_exact_legacy_outputs() {
        let skin = skin();
        let expected_positions = [[1.875, 1., 4.625], [0., -0.5, -0.5], [0., 0., 1.25]];
        let expected_normals = [[0., 1.75, 0.], [1., 0., 0.], [0., 0., 1.]];
        let mut cpu = geometry(false);
        let mut cpu_edges = [outline(0, true)];
        publish(
            &mut Scratch::default(),
            &skin,
            &mut cpu,
            false,
            &mut cpu_edges,
        )
        .unwrap();
        assert_eq!(
            position_bits(&cpu_edges[0].outline.positions),
            position_bits(&expected_positions)
        );
        for (i, vertex) in skin.wedges.iter().enumerate() {
            assert_eq!(
                f32_bits(&cpu.vertices[i * 9..i * 9 + 3]),
                expected_positions[*vertex].map(|x| (x as f32).to_bits())
            );
            assert_eq!(
                f32_bits(&cpu.normals[i * 3..i * 3 + 3]),
                expected_normals[*vertex].map(|x| (x as f32).to_bits())
            );
            assert_eq!(&cpu.vertices[i * 9 + 3..i * 9 + 9], &[23.; 6]);
        }
        let mut gpu = geometry(true);
        let mut gpu_edges = [outline(0, true)];
        publish(
            &mut Scratch::default(),
            &skin,
            &mut gpu,
            true,
            &mut gpu_edges,
        )
        .unwrap();
        assert_eq!(
            position_bits(&gpu_edges[0].outline.positions),
            position_bits(&cpu_edges[0].outline.positions)
        );
        assert_eq!(&*gpu.vertices, &[23.; 36]);
        assert_eq!(&*gpu.normals, &[-9.; 12]);
        assert_eq!(gpu.skin.as_ref().unwrap().rest.as_slice(), &[17., 19.]);
        assert_eq!(gpu.skin.as_ref().unwrap().palette[32..], [-7.; 352]);
    }

    #[test]
    fn gpu_palette_only_keeps_cpu_mesh_and_unrelated_outline_untouched() {
        let skin = skin();
        let mut gpu = geometry(true);
        let mut edges = [outline(1, true)];
        let before = position_bits(&edges[0].outline.positions);
        publish(&mut Scratch::default(), &skin, &mut gpu, true, &mut edges).unwrap();
        assert_eq!(&*gpu.vertices, &[23.; 36]);
        assert_eq!(&*gpu.normals, &[-9.; 12]);
        assert_eq!(position_bits(&edges[0].outline.positions), before);
        let palette = &gpu.skin.as_ref().unwrap().palette;
        assert_eq!(palette[12], 2.);
        assert_eq!(palette[13], -1.);
        assert_eq!(palette[14], 0.5);
        assert_eq!(palette[28], 1.);
        assert_eq!(palette[29], -3.);
        assert_eq!(palette[30], 2.);
    }

    #[test]
    fn hidden_outline_reader_and_rewind_still_refresh_original_position_history() {
        let mut skin = skin();
        let mut gpu = geometry(true);
        let mut edges = [outline(0, false)];
        publish(&mut Scratch::default(), &skin, &mut gpu, true, &mut edges).unwrap();
        let original = position_bits(&edges[0].outline.positions);
        skin.palette[0][3] = 4.;
        publish(&mut Scratch::default(), &skin, &mut gpu, true, &mut edges).unwrap();
        assert_ne!(position_bits(&edges[0].outline.positions), original);
        skin.palette[0][3] = 2.;
        publish(&mut Scratch::default(), &skin, &mut gpu, true, &mut edges).unwrap();
        assert_eq!(position_bits(&edges[0].outline.positions), original);
        assert!(!edges[0].outline.enabled);
        assert_eq!(edges[0].outline.classes, [3]);
    }

    #[test]
    fn missing_gpu_metadata_preserves_failed_skin_and_earlier_publications() {
        let skin = skin();
        let mut accepted = geometry(true);
        let mut accepted_edges = [outline(0, true)];
        publish(
            &mut Scratch::default(),
            &skin,
            &mut accepted,
            true,
            &mut accepted_edges,
        )
        .unwrap();
        let palette = accepted.skin.as_ref().unwrap().palette.to_vec();
        let positions = position_bits(&accepted_edges[0].outline.positions);
        let mut failed = geometry(false);
        let mut failed_edges = [outline(0, true)];
        let old_failed = position_bits(&failed_edges[0].outline.positions);
        assert_eq!(
            publish(
                &mut Scratch::default(),
                &skin,
                &mut failed,
                true,
                &mut failed_edges
            ),
            Err("GPU skin metadata missing")
        );
        assert_eq!(
            position_bits(&failed_edges[0].outline.positions),
            old_failed
        );
        assert_eq!(&*failed.vertices, &[23.; 36]);
        assert_eq!(&*failed.normals, &[-9.; 12]);
        assert_eq!(accepted.skin.as_ref().unwrap().palette.as_slice(), &palette);
        assert_eq!(
            position_bits(&accepted_edges[0].outline.positions),
            positions
        );
    }
}
