fn join_widths(join: [f64; 3], profile: u32, antialiasing: bool) -> [f64; 3] {
    if antialiasing && profile != 2 {
        [f(join[0] * 1.35), f(join[1] * 1.35), join[2]]
    } else {
        join
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn closed_item_outline_matches_the_p872_seam() {
        let data: serde_json::Value = serde_json::from_str(include_str!(
            "../../tests/fixtures/classic-item-visuals.json"
        ))
        .unwrap();
        let fixture = &data["closedTriangle"];
        let points: Vec<[f64; 4]> = serde_json::from_value(fixture["points"].clone()).unwrap();
        let expected: Vec<[f64; 5]> =
            serde_json::from_value(fixture["nativeVertices"].clone()).unwrap();
        let strip: Vec<usize> = serde_json::from_value(fixture["nativeStrip"].clone()).unwrap();

        let mut wire = vec![points.len() as f64];
        wire.extend(points.iter().flat_map(|point| point[..3].iter().copied()));
        wire.extend([1., 0., 1., 2., 65535., 65535., 65535., 0., 1., 0., 1., 2.]);
        wire.extend([
            170. / 255.,
            0.,
            170. / 255.,
            1.,
            0.,
            0.,
            0.,
            127. / 255.,
            1.,
        ]);
        // The fixture starts after face classification. These are the straight
        // edge offsets for its three directions and a 15-pixel profile.
        let mut joins = [[0., 0., 0.]; 32 * 32];
        joins[0] = [0., 15., 1.];
        joins[10 * 32 + 10] = [-13.858193397521973, -5.740250587463379, 1.];
        joins[22 * 32 + 22] = [13.858192443847656, -5.740252494812012, 1.];
        wire.extend(joins.into_iter().flatten());
        let mut outline = Outline::read(&mut Reader { data: &wire, at: 0 }).unwrap();
        outline.projected = points;
        outline.classes.fill(0);
        let mut scratch = OutlineScratch::default();
        outline.emit_contours(&mut scratch).unwrap();
        let vertices = outline.vertices.clone();
        let indices = outline.indices.clone();
        // A hidden contour between views must leave no links or strip indices.
        outline.vertices.clear();
        outline.indices.clear();
        outline.classes.fill(3);
        outline.emit_contours(&mut scratch).unwrap();
        assert!(outline.vertices.is_empty() && outline.indices.is_empty());
        outline.classes.fill(0);
        outline.emit_contours(&mut scratch).unwrap();
        assert_eq!(outline.vertices, vertices);
        assert_eq!(outline.indices, indices);

        let vertex = |point: [f64; 5]| point.map(|v| (v * 10_000.).round() as i64);
        let expected: Vec<_> = expected.into_iter().map(vertex).collect();
        let actual: Vec<_> = outline
            .vertices
            .chunks_exact(9)
            .map(|value| {
                let byte = |index: usize| (value[index] * 255.).round() as u32;
                let argb = u32::from_be_bytes([
                    byte(8) as u8,
                    byte(5) as u8,
                    byte(6) as u8,
                    byte(7) as u8,
                ]);
                vertex([
                    value[0].into(),
                    value[1].into(),
                    value[2].into(),
                    value[3].into(),
                    argb.into(),
                ])
            })
            .collect();
        let triangle = |vertices: &[[i64; 5]], indices: [usize; 3]| {
            let mut points = indices.map(|index| vertices[index]);
            points.sort_unstable();
            points
        };
        let mut actual_triangles: Vec<_> = outline
            .indices
            .chunks_exact(3)
            .map(|ids| triangle(&actual, [ids[0] as usize, ids[1] as usize, ids[2] as usize]))
            .collect();
        let mut expected_triangles: Vec<_> = strip
            .windows(3)
            .filter(|ids| ids[0] != ids[1] && ids[0] != ids[2] && ids[1] != ids[2])
            .map(|ids| triangle(&expected, [ids[0], ids[1], ids[2]]))
            .collect();
        actual_triangles.sort_unstable();
        expected_triangles.sort_unstable();
        assert_eq!(actual.len(), expected.len());
        assert_eq!(actual_triangles, expected_triangles);
    }

    #[test]
    fn authored_positions_preserve_ieee_but_style_and_counts_remain_finite() {
        let mut wire = vec![
            1.,
            f64::NAN,
            f64::INFINITY,
            -0.,
            0.,
            0.,
            0.,
            0.,
            1.,
            0.,
            0.,
            0.,
            1.,
            1.,
        ];
        wire.extend((0..1024).flat_map(|_| [1.4, 0., 1.]));
        let outline = Outline::read(&mut Reader { data: &wire, at: 0 }).unwrap();
        assert!(outline.positions[0][0].is_nan());
        assert_eq!(outline.positions[0][1], f64::INFINITY);
        assert_eq!(outline.positions[0][2].to_bits(), (-0f64).to_bits());
        wire[5] = f64::NAN;
        assert!(Outline::read(&mut Reader { data: &wire, at: 0 }).is_err());
        wire[0] = f64::NAN;
        assert!(Outline::read(&mut Reader { data: &wire, at: 0 }).is_err());
    }
    #[test]
    fn antialiasing_keeps_the_authored_item_halo_widths() {
        assert_eq!(join_widths([15., 20., 1.], 2, true), [15., 20., 1.]);
        assert_eq!(join_widths([15., 20., 1.], 2, false), [15., 20., 1.]);
        assert_eq!(
            join_widths([1.4, 4., 1.], 0, true),
            [f(1.4 * 1.35), f(4. * 1.35), 1.]
        );
    }
    #[test]
    fn colors_restore_authored_values_and_aa_never_accumulates() {
        let mut wire = vec![0., 0., 0., 0., 0., 1., 0., 0., 0., 127. / 255., 1.];
        wire.extend((0..1024).flat_map(|_| [1.4, 0., 1.]));
        let mut outline = Outline::read(&mut Reader { data: &wire, at: 0 }).unwrap();
        let original_center = outline.center;
        let original_outer = outline.outer;
        let original_joins = outline.joins.clone();
        outline.override_style(Some(OutlineOverride {
            selector: 0,
            center: 0x54aa00aa,
            outer: Some(0x00aa00aa),
        }));
        assert_eq!(outline.center, [170. / 255., 0., 170. / 255., 84. / 255.]);
        assert_eq!(outline.outer, [170. / 255., 0., 170. / 255., 0.]);
        outline.antialiasing(true);
        let aa = outline.joins.clone();
        outline.antialiasing(true);
        assert_eq!(outline.joins, aa);
        outline.override_style(None);
        assert_eq!(outline.joins, aa);
        assert_eq!(outline.center, original_center);
        assert_eq!(outline.outer, original_outer);
        outline.antialiasing(false);
        assert_eq!(outline.joins, original_joins);
        let mut state = crate::presentation_state::NodePresentation::default();
        state.outline_visible = false;
        outline.presentation(state, crate::presentation_state::OutlineSettings::default());
        assert!(!outline.draw_visible);
        state.outline = Some(OutlineOverride {
            selector: 0,
            center: 0xffffdf56,
            outer: None,
        });
        outline.presentation(state, crate::presentation_state::OutlineSettings::default());
        assert!(
            outline.draw_visible,
            "explicit anchor profile bypasses node quality mask"
        );
        outline.presentation(
            state,
            crate::presentation_state::OutlineSettings {
                enabled: false,
                style: 0,
            },
        );
        assert!(
            !outline.draw_visible,
            "global outline disable wins over an item profile"
        );
    }
}
#[derive(Clone)]
pub struct Outline {
    base_joins: Vec<[f64; 3]>,
    antialiasing: bool,
    original_center: [f64; 4],
    original_outer: [f64; 4],
    profile: Option<OutlineOverride>,
    style: u32,
    draw_visible: bool,
    pub positions: Vec<[f64; 3]>,
    pub faces: Vec<[usize; 8]>,
    pub source_indices: std::sync::Arc<[u32]>,
    pub joins: Vec<[f64; 3]>,
    pub center: [f64; 4],
    pub outer: [f64; 4],
    pub enabled: bool,
    pub classes: Vec<u8>,
    pub projected: Vec<[f64; 4]>,
    pub vertices: Vec<f32>,
    pub indices: Vec<u32>,
}
// One workspace per pose collector. No projected result, camera or
// visibility is carried over from the previous edge or view.
#[derive(Clone, Default)]
pub(crate) struct OutlineScratch {
    invalid: Vec<bool>,
    links: Vec<[i32; 2]>,
    consumed: Vec<bool>,
    conflicts: Vec<(usize, usize)>,
    strip: Vec<u32>,
    section: Vec<usize>,
}

impl Outline {
    pub fn read(r: &mut Reader) -> Result<Self, &'static str> {
        let n = r.count(65535)?;
        let mut positions = vec![];
        for _ in 0..n {
            positions.push(r.authored_row()?);
        }
        let count = r.count(20000)?;
        let mut faces = vec![];
        for _ in 0..count {
            let p = [r.index(n)?, r.index(n)?, r.index(n)?];
            let adj = [r.count(65535)?, r.count(65535)?, r.count(65535)?];
            if adj.iter().any(|v| *v != 65535 && *v >= count) {
                return Err("Outline adjacency index");
            }
            faces.push([
                p[0],
                p[1],
                p[2],
                adj[0],
                adj[1],
                adj[2],
                r.count(1)?,
                r.count(255)?,
            ]);
        }
        let mut source_indices = vec![];
        for _ in 0..count * 3 {
            source_indices.push(r.count(1_000_000)? as u32);
        }
        let center = r.row()?;
        let outer = r.row()?;
        let enabled = r.take()? != 0.;
        let mut joins = vec![];
        for _ in 0..1024 {
            joins.push(r.row()?);
        }
        Ok(Self {
            positions,
            faces,
            source_indices: source_indices.into(),
            base_joins: joins.clone(),
            antialiasing: false,
            original_center: center,
            original_outer: outer,
            profile: None,
            style: 0,
            draw_visible: true,
            joins,
            center,
            outer,
            enabled,
            classes: vec![3; count],
            projected: vec![[0.; 4]; n],
            vertices: vec![],
            indices: vec![],
        })
    }
    pub fn antialiasing(&mut self, enabled: bool) {
        if enabled == self.antialiasing {
            return;
        }
        self.antialiasing = enabled;
        self.refresh_joins();
    }
    pub fn override_style(&mut self, profile: Option<OutlineOverride>) {
        if self.profile == profile {
            return;
        }
        let previous_selector = self.join_profile();
        self.profile = profile;
        let color = |argb: u32| {
            [
                ((argb >> 16) & 255) as f64 / 255.,
                ((argb >> 8) & 255) as f64 / 255.,
                (argb & 255) as f64 / 255.,
                (argb >> 24) as f64 / 255.,
            ]
        };
        self.center = profile.map_or(self.original_center, |p| color(p.center));
        self.outer = profile
            .and_then(|p| p.outer)
            .map_or(self.original_outer, color);
        if previous_selector != self.join_profile() {
            self.refresh_joins();
        }
    }
    fn join_profile(&self) -> u32 {
        self.profile.map_or(
            self.style,
            |profile| if profile.selector == 1 { 2 } else { 0 },
        )
    }
    pub fn presentation(
        &mut self,
        state: crate::presentation_state::NodePresentation,
        settings: crate::presentation_state::OutlineSettings,
    ) {
        self.draw_visible = settings.enabled && (state.outline.is_some() || state.outline_visible);
        let previous = self.join_profile();
        self.style = settings.style;
        if previous != self.join_profile() {
            self.refresh_joins();
        }
        self.override_style(state.outline);
    }
    fn refresh_joins(&mut self) {
        let profile = self.join_profile();
        let joins = match profile {
            2 => crate::actor_asset::enlarged_outline_joins(),
            1 => crate::actor_asset::alternate_outline_joins(),
            _ => &self.base_joins,
        };
        self.joins = joins
            .iter()
            .map(|&join| join_widths(join, profile, self.antialiasing))
            .collect();
    }
    pub fn frame(
        &mut self,
        world: [f64; 16],
        projection: [f64; 16],
        view: [f64; 16],
        width: f64,
        height: f64,
        body: &mut Vec<u32>,
    ) -> Result<(), &'static str> {
        self.frame_in_view(
            world,
            Self::view_transform(projection, view, width, height),
            body,
            &mut OutlineScratch::default(),
        )
    }
    pub(crate) fn view_transform(
        projection: [f64; 16],
        view: [f64; 16],
        width: f64,
        height: f64,
    ) -> [f64; 16] {
        let row = |v: [f64; 16]| std::array::from_fn(|i| f(v[(i % 4) * 4 + i / 4]));
        let mut viewport = [0.; 16];
        viewport[0] = f(f(width) * 0.5);
        viewport[3] = viewport[0];
        viewport[5] = -f(f(height) * 0.5);
        viewport[7] = -viewport[5];
        viewport[10] = 0.5;
        viewport[11] = 0.5;
        viewport[15] = 1.;
        multiply(viewport, multiply(row(projection), row(view)))
    }
    pub(crate) fn frame_in_view(
        &mut self,
        world: [f64; 16],
        camera: [f64; 16],
        body: &mut Vec<u32>,
        scratch: &mut OutlineScratch,
    ) -> Result<(), &'static str> {
        let combined = multiply(
            camera,
            std::array::from_fn(|i| f(world[(i % 4) * 4 + i / 4])),
        );
        let invalid = &mut scratch.invalid;
        invalid.resize(self.positions.len(), false);
        let columns = projection_columns(combined);
        for (i, p) in self.positions.iter().enumerate() {
            let o = project(&columns, *p);
            let rhw = f(1. / o[3]);
            let z = f(o[2] * rhw);
            self.projected[i] = [f(o[0] * rhw), f(o[1] * rhw), z, rhw];
            invalid[i] = !(rhw > 0.) || z.is_nan() || z < 0. || z > 1.;
        }
        body.clear();
        body.reserve(self.faces.len() * 3);
        for (i, face) in self.faces.iter().enumerate() {
            let a = self.projected[face[0]];
            let b = self.projected[face[1]];
            let c = self.projected[face[2]];
            let class = if invalid[face[0]] || invalid[face[1]] || invalid[face[2]] {
                3
            } else if f(f(b[0] - a[0]) * f(c[1] - b[1])) > f(f(b[1] - a[1]) * f(c[0] - b[0])) {
                if face[6] != 0 {
                    1
                } else {
                    2
                }
            } else {
                0
            };
            self.classes[i] = class;
            if class <= 1 {
                let tri = &self.source_indices[i * 3..i * 3 + 3];
                if class == 0 {
                    body.extend_from_slice(tri);
                } else {
                    body.extend_from_slice(&[tri[0], tri[2], tri[1]]);
                }
            }
        }
        self.vertices.clear();
        self.indices.clear();
        if !self.enabled || !self.draw_visible {
            return Ok(());
        }
        self.emit_contours(scratch)
    }

    fn emit_contours(&mut self, scratch: &mut OutlineScratch) -> Result<(), &'static str> {
        let n = self.positions.len();
        let OutlineScratch {
            links,
            conflicts,
            consumed,
            strip,
            section,
            ..
        } = scratch;
        links.clear();
        links.resize(n, [-1; 2]);
        conflicts.clear();
        consumed.clear();
        consumed.resize(n, false);
        strip.clear();
        for (i, face) in self.faces.iter().enumerate() {
            let c = self.classes[i];
            if c > 1 {
                continue;
            }
            for edge in 0..3 {
                let adj = face[3 + edge];
                let selected = if adj == 65535 {
                    face[7] != 0
                } else {
                    let other = self.classes[adj];
                    c == 0 && other == 1 || other == 2
                };
                if !selected {
                    continue;
                }
                let (a, b) = (face[edge], face[(edge + 1) % 3]);
                let (from, to) = if c == 0 { (a, b) } else { (b, a) };
                if links[from][1] == -1 && links[to][0] == -1 {
                    links[from][1] = to as i32;
                    links[to][0] = from as i32;
                } else {
                    conflicts.push((from, to));
                }
            }
        }
        for closed in [false, true] {
            for start in 0..n {
                if links[start][1] == -1 || consumed[start] || !closed && links[start][0] != -1 {
                    continue;
                }
                section.clear();
                let mut i = start as i32;
                while i != -1 && !consumed[i as usize] {
                    consumed[i as usize] = true;
                    section.push(i as usize);
                    i = links[i as usize][1];
                }
                self.section(section, closed && i == start as i32, strip)?;
            }
        }
        for &(from, to) in conflicts.iter() {
            let d = direction(self.projected[from], self.projected[to]);
            let join = self.joins[d * 32 + d];
            let first = self.vertices.len() / 9;
            self.emit(from, None, true)?;
            self.emit(from, Some(join), false)?;
            self.emit(to, None, true)?;
            self.emit(to, Some(join), false)?;
            bridge(strip, first as u32);
            strip.extend_from_slice(&[
                first as u32,
                first as u32 + 1,
                first as u32 + 2,
                first as u32 + 3,
            ]);
        }
        self.indices.reserve(strip.len().saturating_sub(2) * 3);
        for i in 2..strip.len() {
            let a = strip[if i % 2 == 0 { i - 2 } else { i - 1 }];
            let b = strip[if i % 2 == 0 { i - 1 } else { i - 2 }];
            let c = strip[i];
            if a != b && b != c && a != c {
                self.indices.extend_from_slice(&[a, b, c]);
            }
        }
        Ok(())
    }
    fn section(
        &mut self,
        section: &[usize],
        closed: bool,
        strip: &mut Vec<u32>,
    ) -> Result<(), &'static str> {
        if section.len() < 2 {
            return Ok(());
        }
        let first = self.vertices.len() / 9;
        let mut incoming = if closed {
            direction(
                self.projected[section[section.len() - 1]],
                self.projected[section[0]],
            )
        } else {
            direction(self.projected[section[0]], self.projected[section[1]])
        };
        let first_direction = incoming;
        for (i, v) in section.iter().enumerate() {
            let outgoing = if i == 0 && !closed {
                first_direction
            } else if i + 1 < section.len() {
                direction(self.projected[*v], self.projected[section[i + 1]])
            } else if closed {
                first_direction
            } else {
                incoming
            };
            let join = self.joins[incoming * 32 + outgoing];
            let start = (self.vertices.len() / 9) as u32;
            let connect = i == 0 && !strip.is_empty();
            if join[2] != 0. {
                self.emit(*v, None, true)?;
                self.emit(*v, Some(join), false)?;
                if connect {
                    bridge(strip, start);
                }
                strip.extend_from_slice(&[start, start + 1]);
            } else {
                self.emit(*v, Some(self.joins[incoming * 32 + incoming]), true)?;
                self.emit(*v, Some(self.joins[incoming * 32 + incoming]), false)?;
                self.emit(*v, Some(self.joins[outgoing * 32 + outgoing]), false)?;
                if connect {
                    bridge(strip, start);
                }
                strip.extend_from_slice(&[start, start + 1, start, start + 2]);
            }
            incoming = outgoing;
        }
        if closed {
            strip.extend_from_slice(&[first as u32, first as u32 + 1]);
        }
        Ok(())
    }
    #[inline]
    fn emit(
        &mut self,
        index: usize,
        join: Option<[f64; 3]>,
        center: bool,
    ) -> Result<(), &'static str> {
        if self.vertices.len() / 9 >= 65535 {
            return Err("Outline vertex budget");
        }
        let p = self.projected[index];
        let color = if center { self.center } else { self.outer };
        let offset = if center {
            [0., 0., 0.]
        } else {
            join.unwrap_or([0.; 3])
        };
        self.vertices.extend([
            f(p[0] + offset[0]) as f32,
            f(p[1] + offset[1]) as f32,
            p[2] as f32,
            p[3] as f32,
            0.,
            color[0] as f32,
            color[1] as f32,
            color[2] as f32,
            color[3] as f32,
        ]);
        Ok(())
    }
}
// multiply() has already rounded every element to f32. Keeping the four
// rows together lets LLVM evaluate the same rounded products and pairwise
// sums in parallel. The reciprocal still uses the original f64 division.
fn projection_columns(m: [f64; 16]) -> [[f32; 4]; 4] {
    std::array::from_fn(|c| std::array::from_fn(|r| m[r * 4 + c] as f32))
}

#[inline]
fn project(m: &[[f32; 4]; 4], p: [f64; 3]) -> [f64; 4] {
    let [x, y, z] = p.map(|v| v as f32);
    std::array::from_fn(|r| ((y * m[1][r] + x * m[0][r]) + (z * m[2][r] + m[3][r])) as f64)
}

#[test]
fn projection_matches_legacy_rounding() {
    let mut state = 42u32;
    let mut next = || {
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        (state as i32 as f64) / 1234567.
    };
    for i in 0..4096 {
        let m = std::array::from_fn(|_| f(next()));
        let p = [next(), next(), if i % 2 == 0 { -0. } else { next() }];
        let got = project(&projection_columns(m), p);
        let p = p.map(f);
        for (r, value) in got.iter().enumerate() {
            let a = r * 4;
            let expected =
                f(f(f(p[1] * m[a + 1]) + f(p[0] * m[a])) + f(f(p[2] * m[a + 2]) + m[a + 3]));
            assert_eq!(value.to_bits(), expected.to_bits());
        }
    }
}

fn multiply(a: [f64; 16], b: [f64; 16]) -> [f64; 16] {
    std::array::from_fn(|i| {
        let r = i / 4;
        let c = i % 4;
        f(
            f(f(f(a[r * 4] * b[c]) + f(a[r * 4 + 1] * b[4 + c])) + f(a[r * 4 + 2] * b[8 + c]))
                + f(a[r * 4 + 3] * b[12 + c]),
        )
    })
}
fn bridge(strip: &mut Vec<u32>, first: u32) {
    if let Some(last) = strip.last().copied() {
        strip.extend_from_slice(&[last, first]);
    }
}
fn direction(a: [f64; 4], b: [f64; 4]) -> usize {
    let dx = ((b[0] - a[0]) * 128.).round_ties_even();
    let dy = ((b[1] - a[1]) * 128.).round_ties_even();
    let d = if dx == 0. {
        8
    } else {
        let slope = (dy * 16. / dx).trunc().abs() as u32;
        if slope > 127 {
            8
        } else {
            (32 - slope.leading_zeros()) as i32
        }
    };
    let d = if dx < 0. {
        if dy >= 0. {
            16 - d
        } else {
            16 + d
        }
    } else if dy >= 0. {
        d
    } else {
        (-d) & 31
    };
    d as usize
}
// Optimization note (actor-outline-joins): the immutable 32x32 table is uploaded once
// from the existing V8 trig builder. Native libm gains NOT_MEASURED; validate
// all profiles, tie rounding, join geometry and GL/GPU image/performance A/B.
