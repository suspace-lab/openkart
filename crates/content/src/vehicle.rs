use super::*;

/// Frozen driving profiles, independent of changes to legacy stock defaults.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DrivingProfile {
    Standard1,
    Standard2,
}

/// The first 18 words are reserved for per-actor pose and velocity.
pub struct VehicleData {
    pub profile: DrivingProfile,
    pub values: [f64; 512],
    pub flags: [f64; 36],
    pub packet: [f64; 43],
    pub slots: usize,
}
impl VehicleData {
    pub(crate) fn standard(p: Physics) -> Result<Self> {
        check(
            p.half_length_m >= p.half_width_m,
            "invalid_vehicle",
            "Half length below half width",
        )
        .map_err(|e| e.at("#/halfLengthM"))?;
        let profile = match p.profile.as_str() {
            "standard/1" => DrivingProfile::Standard1,
            "standard/2" => DrivingProfile::Standard2,
            _ => return Err(err(DOC, "Unknown driving profile").at("#/profile")),
        };
        let slots = p.boost_slots.unwrap_or(2) as usize;
        let spring = p.mass_kg as f32 * 58.800003_f32 * 0.5;
        let damp = spring * 0.2;
        let mut v = [0.; 512];
        v[37] = -1.;
        v[48] = 4294967295.;
        v[71..77].copy_from_slice(&[1., p.forward_force_n, p.drag_factor, 1., 1., 1.]);
        v[88] = f64::from(p.mass_kg as f32 * 9.8);
        v[117] = -1.;
        v[118..122].fill(1.);
        v[141] = f64::from(-58.800003_f32);
        v[210..214].fill(0.5);
        v[240..240 + slots].fill(-1.);
        v[256..264].copy_from_slice(&[
            p.mass_kg,
            p.half_width_m,
            p.half_length_m,
            spring.into(),
            0.,
            damp.into(),
            3.,
            1.,
        ]);
        v[267] = p.forward_force_n;
        // The start and drift boost states also multiply propulsion by this factor.
        let (boost_accel_factor, steer_constraint) = match profile {
            DrivingProfile::Standard1 => (0., 22.25),
            DrivingProfile::Standard2 => (1.5, 24.2),
        };
        v[269] = boost_accel_factor;
        v[271] = 1.;
        v[274..281].copy_from_slice(&[
            1.1,
            1.25,
            200.,
            2600.,
            p.reverse_force_n.unwrap_or(1725.),
            p.brake_force_n.unwrap_or(2070.),
            1415.,
        ]);
        v[282..289].copy_from_slice(&[p.max_steer_deg, steer_constraint, 5., 5., 0.2, 0.2, 0.2]);
        v[291..293].copy_from_slice(&[0.18, 4300.]);
        v[302..304].fill(0.02);
        v[308] = slots as f64;
        v[309] = p.boost_ms.unwrap_or(3000).into();
        v[312] = 1000.;
        v[316..323].copy_from_slice(&[50., 0.2, 0., 200., 0., 200., 50.]);
        v[326..329].copy_from_slice(&[100., 40., 60.]);
        v[341] = 500.;
        v[351..355].fill(1.);
        let mut flags = [0.; 36];
        for i in [12, 15, 20] {
            flags[i] = 1.;
        }
        let mut packet = [0.; 43];
        packet[1] = -1.;
        packet[10..17].copy_from_slice(&[1., 1., 1., 0.8, v[259], 0., v[261]]);
        packet[22..25].fill(1.);
        packet[27..39].fill(1.);
        Ok(Self {
            profile,
            values: v,
            flags,
            packet,
            slots,
        })
    }
}
