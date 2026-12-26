// A view can show all eight recorded racers plus the local challenger.
// This is a simultaneous presentation budget, independent of room capacity.
pub const MAX_VIEW_ACTORS: usize = 9;
pub fn validate_actor_admission(count: usize, sealed: bool) -> Result<(), &'static str> {
    if sealed {
        return Err("Actor owner sealed");
    }
    if count >= MAX_VIEW_ACTORS {
        return Err("Actor budget");
    }
    Ok(())
}
// Resident model graphs, character rigs, attachments and dynamic mesh owners.
pub(crate) mod collection;
pub(crate) mod kart_animation;
pub(crate) mod linked;
mod skin_outputs;
use crate::actor_animation_owner::{AnimationAccess, CharacterFrame};
use crate::{
    actor_animation::{SharedTransition, Transition},
    actor_math::{self as math, Reader, M},
    actor_outline::Outline,
    world_scene::{AssetAccess, Draw, ModelParts},
};
use openkart_simulation::app_runtime as core;
/// Disjoint mutable render outputs for actor preparation. Actors remain in their
/// resident dense array while rigs publish into these output columns.
pub(crate) struct ActorUpdateContext<'a> {
    pub geometries: &'a mut Vec<crate::world_scene::Geometry>,
    pub materials: &'a mut Vec<crate::world_scene::Material>,
    pub draws: &'a mut Vec<Draw>,
    pub pose_collector: &'a mut PoseCollector,
    pub animations: &'a mut dyn AnimationAccess,
    pub gpu_skin: bool,
    pub race_outline_aa: bool,
    pub outline_settings: crate::presentation_state::OutlineSettings,
    pub viewport: [f64; 2],
}
#[derive(bevy::prelude::Resource, Clone)]
pub(crate) struct PoseCollector {
    // World-global sparse scratch/history: disabled bones deliberately retain
    // previous rows across actors and the Pet second publication. Never clear
    // this per actor/view/frame or replace it with copied output snapshots.
    rows: Vec<M>,
    deformation: skin_outputs::Scratch,
}
impl Default for PoseCollector {
    fn default() -> Self {
        Self {
            rows: vec![[0.; 12]; 256],
            deformation: Default::default(),
        }
    }
}
fn node_enabled(nodes: &[Node], mut node: usize) -> bool {
    loop {
        if !nodes[node].enabled {
            return false;
        }
        let parent = nodes[node].parent;
        if parent < 0 {
            return true;
        }
        node = parent as usize;
    }
}
pub struct Node {
    parent: i32,
    enabled: bool,
    client: bool,
    bind: [f64; 16],
    local: [f64; 16],
}
struct Bone {
    parent: usize,
    enabled: bool,
    inverse: M,
    bind: M,
}
struct Skin {
    geometry: usize,
    bones: Vec<Bone>,
    vertices: Vec<[f64; 10]>,
    wedges: Vec<usize>,
    global: Vec<M>,
    palette: Vec<M>,
}
enum RigSequence {
    // The lease contains immutable identity only; all clocks live in ECS.
    Character(SharedTransition),
    Pet(crate::actor_asset::SharedPet),
}
enum RigFrame<'a> {
    Character(CharacterFrame<'a>),
    Pet(bevy::prelude::Mut<'a, crate::actor_asset::PetAnimation>),
}
impl RigSequence {
    fn read(r: &mut Reader, animations: &mut dyn AnimationAccess) -> Result<Self, &'static str> {
        if r.data.get(r.at) == Some(&-2.) {
            r.take()?;
            let handle = r.count(u32::MAX as usize)? as u32;
            let pet = crate::actor_asset::shared_pet(handle)?;
            if std::sync::Arc::strong_count(&pet) > 3 {
                return Err("Pet animation already has an actor owner");
            }
            Ok(Self::Pet(pet))
        } else {
            Ok(Self::Character(crate::actor_asset::read_shared_transition(
                r, animations,
            )?))
        }
    }
    fn character(&self) -> Result<&SharedTransition, &'static str> {
        match self {
            Self::Character(owner) => Ok(owner),
            Self::Pet(_) => Err("Character command cannot target a pet animation"),
        }
    }
    fn lock<'a>(
        &self,
        animations: &'a mut dyn AnimationAccess,
    ) -> Result<RigFrame<'a>, &'static str> {
        match self {
            Self::Character(owner) => owner
                .lock(animations)
                .map(RigFrame::Character)
                .map_err(|_| "Character transition poisoned"),
            Self::Pet(owner) => owner
                .lock(animations)
                .map(RigFrame::Pet)
                .map_err(|_| "Pet animation poisoned"),
        }
    }
    fn reset(&self, animations: &mut dyn AnimationAccess) -> Result<(), &'static str> {
        match self {
            Self::Character(owner) => owner
                .lock(animations)
                .map_err(|_| "Character transition poisoned")?
                .reset(),
            Self::Pet(owner) => owner
                .lock(animations)
                .map_err(|_| "Pet animation poisoned")?
                .reset(),
        }
    }
}
impl RigFrame<'_> {
    fn pose(&self) -> &[M] {
        match self {
            Self::Character(owner) => &owner.pose,
            Self::Pet(owner) => &owner.pose,
        }
    }
    fn is_pet(&self) -> bool {
        matches!(self, Self::Pet(_))
    }
    fn face(&self) -> f64 {
        match self {
            Self::Character(owner) => owner.face,
            Self::Pet(owner) => owner.face,
        }
    }
    fn control_state(&self) -> [f64; 3] {
        match self {
            Self::Character(owner) => [
                if owner.resource_collection_active() {
                    owner.resource_controller_state_value()
                } else {
                    owner.current
                } as f64,
                owner.root,
                owner.face,
            ],
            Self::Pet(owner) => [owner.slot as f64, 0., owner.face],
        }
    }
    fn collection_active(&self) -> bool {
        matches!(self,Self::Character(owner) if owner.resource_collection_active())
    }
    fn select_motion(&mut self, time: u32, input: &[f64]) -> Result<(), &'static str> {
        match self {
            Self::Character(owner) => owner.select_motion(time, input),
            Self::Pet(_) => Err("Pet has no character collection selector"),
        }
    }
    fn sample_controller(&mut self, time: u32) -> Result<(), &'static str> {
        match self {
            Self::Character(owner) => owner.sample_controller(time),
            Self::Pet(_) => Err("Pet has no character collection sampler"),
        }
    }
    fn drive(&mut self, time: u32, input: &[f64]) -> Result<(), &'static str> {
        match self {
            Self::Character(owner) => owner.drive(time, input),
            Self::Pet(owner) => owner.update(time),
        }
    }
}
struct Character {
    sequence: RigSequence,
    pet_root: Option<usize>,
    collection: Option<collection::Collection>,
    skins: Vec<Skin>,
    attachments: Vec<(usize, usize, bool)>,
    materials: Vec<usize>,
    faces: Vec<(f64, usize)>,
}
struct RacePetBinding {
    ground: usize,
    head: usize,
    rider: usize,
    character: usize,
    socket: usize,
    mount: usize,
    effect: Option<usize>,
    generation: u32,
}
#[derive(Clone)]
struct Edge {
    scope: usize,
    body: usize,
    geometry: Option<usize>,
    node: usize,
    outline: Outline,
}
struct Balloon {
    root: usize,
    swing: usize,
    geometry: usize,
    source: usize,
    owner: crate::process_fx::SharedBalloon,
    /// Item gear state: 0 shown, 1 hidden, 2 reborn from `phase_at`.
    item_state: u32,
    phase_at: f64,
    source_local: [f64; 16],
}
fn project_geometry(
    edges: &mut [Edge],
    presentation: &crate::presentation_state::PresentationTree,
    matrices: &[[f64; 16]],
    visible: &[bool],
    actor_draws: &[usize],
    model: &mut ActorUpdateContext<'_>,
    projection: [f64; 16],
    view: [f64; 16],
) -> Result<(), &'static str> {
    for edge in edges.iter_mut() {
        let state = presentation.resolve(edge.node);
        edge.outline.presentation(state, model.outline_settings);
        let geometry = &mut model.geometries[edge.body];
        if visible[edge.scope] {
            edge.outline.antialiasing(model.race_outline_aa);
            edge.outline.frame(
                matrices[edge.node],
                projection,
                view,
                model.viewport[0],
                model.viewport[1],
                &mut geometry.indices,
            )?;
        } else {
            edge.outline.vertices.clear();
            edge.outline.indices.clear();
        }
        if let Some(g) = edge.geometry {
            let g = &mut model.geometries[g];
            if visible[edge.scope] {
                std::ops::DerefMut::deref_mut(&mut g.vertices).clone_from(&edge.outline.vertices);
                std::ops::DerefMut::deref_mut(&mut g.indices).clone_from(&edge.outline.indices);
            } else {
                g.vertices.clear();
                g.indices.clear();
            }
        }
    }
    for draw in actor_draws {
        let d = &mut model.draws[*draw];
        d.count = model.geometries[d.geometry].indices.len() as u32;
    }
    Ok(())
}

fn fr(value: f64) -> f64 {
    value as f32 as f64
}
/// P872 GoItemBalloon::staticInit reborn scale keys (float key type 1, x87).
pub(crate) fn balloon_reborn_scale(elapsed: f64) -> f64 {
    const KEYS: [(f64, f64); 7] = [
        (0., 0.),
        (400., 0.30000001192092896),
        (600., 1.7999999523162842),
        (700., 0.800000011920929),
        (800., 1.399999976158142),
        (900., 0.8999999761581421),
        (1000., 1.),
    ];
    let time = elapsed.trunc().clamp(0., 1000.);
    let mut right = 1;
    while right < KEYS.len() && time > KEYS[right].0 {
        right += 1;
    }
    if right >= KEYS.len() {
        return KEYS[KEYS.len() - 1].1;
    }
    let (a, b) = (KEYS[right - 1], KEYS[right]);
    let span = b.0 - a.0;
    let t = if span == 0. {
        0.
    } else {
        fr(fr(time - a.0) / fr(span))
    };
    fr(a.1 * (1. - t) + b.1 * t)
}
#[derive(bevy::prelude::Component)]
pub struct Actor {
    balloons: Vec<Balloon>,
    attachment_overrides: Vec<Option<[f64; 16]>>,
    nodes: Vec<Node>,
    characters: Vec<Character>,
    race_pets: Vec<RacePetBinding>,
    flying_follower: Option<FlyingFollower>,
    edges: Vec<Edge>,
    pub(crate) presentation: crate::presentation_state::PresentationTree,
    pub matrices: Vec<[f64; 16]>,
    pub visible: Vec<bool>,
    pub draws: Vec<usize>,
    pub input: [f64; 64],
    wheels: Option<crate::actor_wheels::Wheels>,
    morphs: Vec<crate::actor_morph::Morph>,
    kart_animations: Vec<kart_animation::Animation>,
    kart_animations_prepared: Option<usize>,
    linked: Option<linked::Linked>,
    collection_pre: Vec<[f64; 16]>,
    collection_overrides: Vec<Option<[f64; 16]>>,
}

pub(crate) const FLYING_PET_START: [f64; 3] = [0.59, -0.75, 0.5];

#[derive(Default)]
struct FlyingFollower {
    node: usize,
    second: Option<usize>,
    effects: Option<FlyingEffects>,
    race: FlyingRace,
    motion: openkart_resources::parameters::FlyingPetMotion,
}

struct FlyingEffects {
    fired: usize,
    alive: usize,
    duration: u32,
}

#[derive(Default)]
struct FlyingRace {
    hits: Vec<u64>,
    generation: Option<u32>,
    previous: Option<u32>,
    fired: Option<u32>,
    enabled: Option<u32>,
    alive: Option<u32>,
    position: Option<[f32; 3]>,
    recovering: bool,
    ready: Option<u32>,
}

impl FlyingRace {
    // Each effect samples the rider-local control point when it starts.
    // Only the second model receives the spring displacement.
    fn effect_anchor(&self) -> [f64; 3] {
        if self.enabled.is_some() {
            openkart_resources::parameters::FLYING_PET_OFFSET.map(f64::from)
        } else {
            FLYING_PET_START
        }
    }

    fn update(&mut self, clock: openkart_resources::parameters::RacePetClock, time: u32) {
        let previous = self.previous.unwrap_or(time);
        if self.fired.is_none() && (clock.countdown_step >= 3 || matches!(clock.phase, 2..=4)) {
            self.fired = Some(previous);
        }
        if self.enabled.is_none()
            && self
                .fired
                .is_some_and(|start| time.saturating_sub(start) >= 400)
        {
            self.enabled = Some(previous);
        }
        self.previous = Some(time);
    }

    // Compare cast identities, not repeated presentation frames. A second
    // hit can replace the first without changing the number of active hits.
    fn switch_hits(&mut self, time: u32, hits: &[u64]) -> bool {
        let fire = hits.iter().any(|id| !self.hits.contains(id));
        if fire {
            self.recovering = false;
            self.ready = None;
            self.fired = Some(time);
            self.alive = None;
        }
        if !self.hits.is_empty() && hits.is_empty() {
            self.enabled = Some(time);
            self.recovering = true;
        }
        // Retain the first eligible simulation sample across skipped draws.
        if self.recovering
            && self
                .enabled
                .is_some_and(|start| time.saturating_sub(start) > 500)
        {
            self.ready.get_or_insert(time);
        }
        self.hits.clear();
        self.hits.extend_from_slice(hits);
        fire
    }

    fn follow(&mut self, time: u32, position: [f32; 3]) {
        // A stationary target holds the transition, even after a long countdown.
        let moved = self
            .position
            .replace(position)
            .is_some_and(|p| p != position);
        if !moved {
            if self.ready.take().is_some() {
                self.recovering = false;
            }
            return;
        }
        if self.hits.is_empty()
            && self.alive.is_none()
            && self
                .enabled
                .is_some_and(|start| time.saturating_sub(start) > 500)
        {
            self.alive = Some(self.ready.take().unwrap_or(time));
            self.recovering = false;
        }
    }
}
impl Actor {
    pub fn presentation_command(
        &mut self,
        node: usize,
        values: &[f64],
    ) -> Result<(), &'static str> {
        self.presentation.set(node, values)
    }
    pub fn presentation_state(&self, node: usize) -> crate::presentation_state::NodePresentation {
        self.presentation.resolve(node)
    }
    pub fn parent_presentation_state(
        &self,
        node: usize,
    ) -> crate::presentation_state::NodePresentation {
        let parent = self.nodes[node].parent;
        self.presentation.resolve(if parent < 0 {
            self.nodes.len()
        } else {
            parent as usize
        })
    }
    pub fn entering_transform(&self) -> bool {
        self.kart_animations
            .first()
            .is_some_and(|animation| animation.entering_transform())
    }
    pub(crate) fn suppresses_primary_port(&self, node: usize) -> bool {
        if self.kart_animations.is_empty() || node >= self.nodes.len() {
            return false;
        }
        let mut cur = node;
        for _ in 0..self.nodes.len() {
            if self
                .kart_animations
                .iter()
                .any(|animation| animation.suppresses_primary_port_node(cur))
            {
                return true;
            }
            let parent = self.nodes[cur].parent;
            if parent < 0 {
                break;
            }
            cur = parent as usize;
        }
        false
    }
    pub fn kart_animation_slot(&self) -> Option<usize> {
        self.kart_animations
            .first()
            .map(|animation| animation.slot())
    }
    pub fn kart_animation_count(&self) -> usize {
        self.kart_animations.len()
    }
    pub fn clear_prepared_kart_animations(&mut self) {
        self.kart_animations_prepared = None;
    }
    pub fn prepare_kart_animations(
        &mut self,
        time: u32,
        input: &[f64],
    ) -> Result<(), &'static str> {
        if input.len() != 64 {
            return Err("Actor input length");
        }
        self.kart_animations_prepared = None;
        let mut prepared = None;
        for animation in &mut self.kart_animations {
            let (previous, updates) = animation
                .frame(time, input)
                .map_err(|_| "Resident kart animation sampling")?;
            prepared = Some(previous);
            for &(node, matrix, visible) in updates {
                let target = self.nodes.get_mut(node).ok_or("Kart animated node index")?;
                target.local = matrix;
                target.enabled = visible;
            }
        }
        self.kart_animations_prepared = prepared;
        Ok(())
    }
    pub fn restore_kart_practice(
        &mut self,
        index: usize,
        values: &[f64],
    ) -> Result<(), &'static str> {
        self.kart_animations_prepared = None;
        let updates = self
            .kart_animations
            .get_mut(index)
            .ok_or("Actor kart animation index")?
            .restore_practice_state(values)?;
        for (node, matrix, visible) in updates {
            let target = self.nodes.get_mut(node).ok_or("Kart animated node index")?;
            target.local = matrix;
            target.enabled = visible;
        }
        Ok(())
    }

    pub fn read(
        model: &mut ModelParts<'_, impl AssetAccess>,
        r: &mut Reader,
        animations: &mut dyn AnimationAccess,
    ) -> Result<Self, &'static str> {
        let count = r.count(4096)?;
        if count == 0 {
            return Err("Empty actor graph");
        }
        let mut nodes = vec![];
        for i in 0..count {
            let parent = r.take()?;
            if parent < -1. || parent >= i as f64 || parent.fract() != 0. {
                return Err("Actor parent order");
            }
            let enabled = r.take()? != 0.;
            let client = r.take()? != 0.;
            let bind = r.row()?;
            nodes.push(Node {
                parent: parent as i32,
                enabled,
                client,
                local: bind,
                bind,
            });
        }
        let n = r.count(16)?;
        let mut characters = vec![];
        for _ in 0..n {
            let sequence = RigSequence::read(r, animations)?;
            let n = r.count(32)?;
            let mut skins = vec![];
            for _ in 0..n {
                let geometry = r.index(model.instance.geometries.len())?;
                let n = r.count(256)?;
                if n < 1 {
                    return Err("Empty skin palette");
                }
                let mut bones = vec![];
                for i in 0..n {
                    let parent = r.count(65535)?;
                    let enabled = r.take()? != 0.;
                    if i > 0 && enabled && parent >= i {
                        return Err("Skin parent order");
                    }
                    bones.push(Bone {
                        parent,
                        enabled,
                        inverse: r.row()?,
                        bind: r.row()?,
                    });
                }
                let n = r.count(200000)?;
                let mut vertices = vec![];
                for _ in 0..n {
                    let mut v = [0.; 10];
                    v[..6].copy_from_slice(&r.authored_row::<6>()?);
                    v[6..].copy_from_slice(&r.row::<4>()?);
                    for j in [6, 7] {
                        if v[j].fract() != 0. || v[j] < 0. || v[j] > 65535. {
                            return Err("Skin bone index");
                        }
                    }
                    if v[6] as usize >= bones.len() && v[8] != 0.
                        || v[7] != 65535. && v[7] as usize >= bones.len() && v[9] != 0.
                    {
                        return Err("Weighted skin bone out of range");
                    }
                    vertices.push(v);
                }
                let n = r.count(200000)?;
                if n * 9 != model.instance.geometries[geometry].vertices.len() {
                    return Err("Skin wedge geometry mismatch");
                }
                let mut wedges = vec![];
                for _ in 0..n {
                    wedges.push(r.index(vertices.len())?);
                }
                if model.instance.gpu_skin {
                    if bones.len() > 24 && !matches!(&sequence, RigSequence::Pet(_)) {
                        return Err("GPU skin palette budget");
                    }
                }
                if model.instance.gpu_skin && bones.len() <= 24 {
                    let mut rest = vec![];
                    for i in &wedges {
                        let v = vertices[*i];
                        rest.extend(v[..6].iter().map(|v| *v as f32));
                        rest.extend(v[6..].iter().map(|v| *v as f32));
                    }
                    model.instance.geometries[geometry].skin = Some(crate::world_scene::SkinGpu {
                        rest: rest.into(),
                        palette: vec![0.; 384].into(),
                    });
                }
                model.instance.geometries[geometry].dynamic = true;
                skins.push(Skin {
                    geometry,
                    global: vec![math::ID; bones.len()],
                    palette: vec![math::ID; bones.len()],
                    bones,
                    vertices,
                    wedges,
                });
            }
            if skins.is_empty() {
                return Err("Character lacks skin");
            }
            let n = r.count(256)?;
            let mut attachments = vec![];
            for _ in 0..n {
                attachments.push((
                    r.index(count)?,
                    r.index(skins[0].bones.len())?,
                    r.take()? != 0.,
                ));
            }
            let n = r.count(256)?;
            let mut materials = vec![];
            for _ in 0..n {
                materials.push(r.index(model.instance.materials.len())?);
            }
            let n = r.count(256)?;
            let mut faces = vec![];
            for _ in 0..n {
                faces.push((r.take()?, r.index(model.assets.textures.len())?));
            }
            characters.push(Character {
                sequence,
                pet_root: None,
                collection: None,
                skins,
                attachments,
                materials,
                faces,
            });
        }
        let n = r.count(512)?;
        let mut edges = vec![];
        for _ in 0..n {
            let body = r.index(model.instance.geometries.len())?;
            let g = r.take()?;
            let geometry = if g < 0. {
                None
            } else {
                if g.fract() != 0. || g as usize >= model.instance.geometries.len() {
                    return Err("Outline geometry");
                }
                Some(g as usize)
            };
            let node = r.index(count)?;
            let outline = Outline::read(r)?;
            if outline
                .source_indices
                .iter()
                .any(|i| *i as usize >= model.instance.geometries[body].vertices.len() / 9)
            {
                return Err("Outline body index");
            }
            let body_geometry = &mut model.instance.geometries[body];
            body_geometry.dynamic = true;
            body_geometry.unculled_indices = Some(outline.source_indices.clone());
            if let Some(g) = geometry {
                let geom = &mut model.instance.geometries[g];
                geom.dynamic = true;
                geom.vertex_capacity = (outline.faces.len() * 12).clamp(1, 65535);
                geom.index_capacity = (outline.faces.len() * 30).max(3);
            }
            edges.push(Edge {
                scope: node,
                body,
                geometry,
                node,
                outline,
            });
        }
        let n = r.count(1024)?;
        let mut draws = vec![];
        let source = crate::world_scene::DrawSource::Actor(model.instance.actors.len());
        for _ in 0..n {
            let node = r.index(count)?;
            let geometry = r.index(model.instance.geometries.len())?;
            let material = r.index(model.instance.materials.len())?;
            let bias = r.take()?;
            let transparent = r.take()? != 0.;
            let key_offset = r.take()? as f32;
            let sort_node = r.index(count)?;
            let count = model.instance.geometries[geometry].indices.len() as u32;
            draws.push(model.instance.draws.len());
            crate::scene_budget::draw_growth(model.instance.draws.len(), 1)?;
            model.instance.draws.push(Draw {
                source: source,
                node,
                geometry,
                material,
                first: 0,
                count,
                bias: bias as f32,
                key_offset,
                sort_node,
                transparent,
                phase: 0,
                display_space_effect: false,
                hud_marker: None,
            });
        }
        let wheels = if r.take()? != 0. {
            Some(crate::actor_wheels::Wheels::read(r, count)?)
        } else {
            None
        };
        let n = r.count(128)?;
        let mut morphs = vec![];
        for _ in 0..n {
            morphs.push(crate::actor_morph::Morph::read(
                r,
                &mut model.instance.geometries,
            )?);
        }
        Ok(Self {
            balloons: vec![],
            attachment_overrides: vec![],
            presentation: crate::presentation_state::PresentationTree::new(
                nodes.iter().map(|n| n.parent).collect(),
            ),
            nodes,
            characters,
            race_pets: vec![],
            flying_follower: None,
            edges,
            matrices: vec![[0.; 16]; count],
            visible: vec![false; count],
            draws,
            input: [0.; 64],
            wheels,
            morphs,
            kart_animations: Vec::new(),
            kart_animations_prepared: None,
            linked: None,
            collection_pre: Vec::new(),
            collection_overrides: Vec::new(),
        })
    }
    pub(crate) fn configure_aura_position(
        &mut self,
        node: usize,
        parent: usize,
        kart: usize,
    ) -> Result<(), &'static str> {
        if node >= self.nodes.len()
            || parent >= self.nodes.len()
            || kart >= self.nodes.len()
            || self.nodes[node].parent != parent as i32
        {
            return Err("Aura cold attachment identity");
        }
        for i in 0..self.nodes.len() {
            let n = &self.nodes[i];
            self.matrices[i] = if n.parent < 0 {
                n.local
            } else if n.client {
                math::wide(math::mul(
                    math::affine(self.matrices[n.parent as usize]),
                    math::affine(n.local),
                ))
            } else {
                core::matrix_multiply(self.matrices[n.parent as usize], n.local)
            };
        }
        let inverse = core::matrix_inverse(self.matrices[parent]);
        let p = self.matrices[kart];
        let (x, y, z) = (p[12], p[13], p[14]);
        let w = 1. / (inverse[3] * x + inverse[7] * y + inverse[11] * z + inverse[15]);
        for i in 0..3 {
            self.nodes[node].local[12 + i] =
                (inverse[i] * x + inverse[4 + i] * y + inverse[8 + i] * z + inverse[12 + i]) * w;
        }
        self.nodes[node].bind = self.nodes[node].local;
        Ok(())
    }
    pub(crate) fn configure_balloon(
        &mut self,
        root: usize,
        swing: usize,
        geometry: usize,
        source: Option<usize>,
        owner: crate::process_fx::SharedBalloon,
        model: &mut ModelParts<'_, impl AssetAccess>,
    ) -> Result<(), &'static str> {
        if root >= self.nodes.len()
            || swing >= self.nodes.len()
            || self.nodes[swing].parent != root as i32
            || self
                .balloons
                .iter()
                .any(|v| v.root == root || std::sync::Arc::ptr_eq(&v.owner, &owner))
        {
            return Err("Balloon actor hierarchy/owner");
        }
        let source = if let Some(source) = source {
            source
        } else {
            let children = self
                .nodes
                .iter()
                .enumerate()
                .filter(|(_, node)| node.parent == swing as i32)
                .map(|(i, _)| i)
                .collect::<Vec<_>>();
            if children.len() != 1 {
                return Err("Balloon opaque source identity missing");
            };
            children[0]
        };
        if source >= self.nodes.len() || self.nodes[source].parent != swing as i32 {
            return Err("Balloon opaque source parent");
        };
        self.attachment_overrides.resize(self.nodes.len(), None);
        let g = model
            .instance
            .geometries
            .get_mut(geometry)
            .ok_or("Balloon wire geometry missing")?;
        if g.vertices.len() != 270 || g.normals.len() != 90 {
            return Err("Balloon wire vertex shape");
        };
        g.dynamic = true;
        let source_local = self.nodes[source].local;
        self.balloons.push(Balloon {
            root,
            swing,
            geometry,
            source,
            owner,
            item_state: 0,
            phase_at: 0.,
            source_local,
        });
        Ok(())
    }
    /// Item gear (balloon) presentation: hide on state 1, reborn scale on 2.
    pub fn balloon_item(&mut self, state: u32, time: f64) -> Result<(), &'static str> {
        if state > 2 || !time.is_finite() {
            return Err("Balloon item state");
        }
        for balloon in &mut self.balloons {
            balloon.item_state = state;
            balloon.phase_at = time;
        }
        Ok(())
    }
    pub fn kart_command(
        &mut self,
        index: usize,
        op: u32,
        state: u32,
        time: u32,
        duration: u32,
    ) -> Result<bool, &'static str> {
        self.kart_animations_prepared = None;
        self.kart_animations
            .get_mut(index)
            .ok_or("Actor kart animation index")?
            .command(op, state, time, duration)
    }
    pub fn configure_linked(&mut self, config: &serde_json::Value) -> Result<(), String> {
        if self.linked.is_some() {
            return Err("Duplicate linked presentation owner".into());
        }
        self.linked = Some(linked::Linked::read(config, self.nodes.len())?);
        Ok(())
    }
    pub fn linked_shadow_enabled(&self) -> bool {
        self.linked
            .as_ref()
            .map(|linked| linked.shadow())
            .unwrap_or(true)
    }
    pub fn linked_command(&mut self, op: u32, mode: i32) -> Result<(), &'static str> {
        let linked = self
            .linked
            .as_mut()
            .ok_or("Actor has no linked presentation")?;
        linked.command(op, mode)?;
        if let Some(updates) = linked.updates() {
            for (node, visible) in updates {
                self.nodes[node].enabled = visible;
            }
        }
        Ok(())
    }
    pub fn configure_kart_animation(
        &mut self,
        graph: &crate::asset_resources::AssetGraph,
        assets: &[std::sync::Arc<crate::asset_resources::AssetGraph>],
        config: &serde_json::Value,
    ) -> Result<(), String> {
        if !self.kart_animations.is_empty() {
            return Err("Actor has multiple kart animation owners".into());
        }
        self.kart_animations.push(kart_animation::Animation::read(
            graph,
            assets,
            config,
            self.nodes.len(),
        )?);
        Ok(())
    }
    pub fn character_command(
        &mut self,
        index: usize,
        op: u32,
        state: u32,
        collector: &mut PoseCollector,
        animations: &mut dyn AnimationAccess,
    ) -> Result<(), &'static str> {
        self.characters
            .get_mut(index)
            .ok_or("Actor character command index")?
            .sequence
            .character()?
            .lock(animations)
            .map_err(|_| "Character transition poisoned")?
            .command(op, state)?;
        if op == 5 {
            self.refresh_collection_sockets(index, collector, animations)?;
        }
        Ok(())
    }
    pub fn configure_award(
        &mut self,
        index: usize,
        sequence: Transition,
        active: bool,
        animations: &mut dyn AnimationAccess,
    ) -> Result<(), &'static str> {
        let award = animations.create_transition(sequence)?;
        self.configure_shared_award(index, award, active, None, animations)
    }
    pub fn configure_character(
        &mut self,
        index: usize,
        kind: &str,
        always_linked: bool,
        bootstrap: Option<u32>,
        animations: &mut dyn AnimationAccess,
    ) -> Result<(), &'static str> {
        let character = self
            .characters
            .get_mut(index)
            .ok_or("Raw character control index")?;
        let mut sequence = character
            .sequence
            .character()?
            .lock(animations)
            .map_err(|_| "Character transition poisoned")?;
        sequence.control(kind, always_linked)?;
        if let Some(state) = bootstrap {
            let mut input = [0.; 12];
            input[11] = -1.;
            sequence.drive(0, &input)?;
            sequence.command(1, state)?;
            sequence.drive(0, &input)?;
        }
        Ok(())
    }
    pub fn configure_shared_award(
        &mut self,
        index: usize,
        award: SharedTransition,
        active: bool,
        last: Option<u32>,
        animations: &mut dyn AnimationAccess,
    ) -> Result<(), &'static str> {
        let character = self
            .characters
            .get_mut(index)
            .ok_or("Raw shared award index")?;
        if std::sync::Arc::ptr_eq(character.sequence.character()?, &award) {
            return Err("Character and award cannot share a transition");
        }
        let main = character.sequence.character()?;
        animations.bind_award(main, award, active)?;
        main.lock(animations)?.resource_award_last(last);
        Ok(())
    }
    pub fn configure_character_state(
        &mut self,
        index: usize,
        state: u32,
        animations: &mut dyn AnimationAccess,
    ) -> Result<(), &'static str> {
        self.characters
            .get_mut(index)
            .ok_or("Raw character selector index")?
            .sequence
            .character()?
            .lock(animations)
            .map_err(|_| "Character transition poisoned")?
            .resource_controller_state(state);
        Ok(())
    }
    pub fn configure_character_reverse(
        &mut self,
        index: usize,
        reverse: bool,
        animations: &mut dyn AnimationAccess,
    ) -> Result<(), &'static str> {
        self.characters
            .get_mut(index)
            .ok_or("Raw character reverse index")?
            .sequence
            .character()?
            .lock(animations)
            .map_err(|_| "Character transition poisoned")?
            .reverse = reverse;
        Ok(())
    }
    pub fn configure_pet_root(&mut self, index: usize, root: usize) -> Result<(), &'static str> {
        if root >= self.nodes.len() {
            return Err("Pet root node index");
        }
        let source = self.characters.get_mut(index).ok_or("Pet rig index")?;
        if !matches!(&source.sequence, RigSequence::Pet(_)) {
            return Err("Pet root requires a pet animation");
        }
        source.pet_root = Some(root);
        Ok(())
    }
    pub fn configure_race_pet(
        &mut self,
        rider: usize,
        ground: usize,
        head_handle: u32,
        character: usize,
        socket: usize,
        mount: usize,
        effect: Option<usize>,
    ) -> Result<(), &'static str> {
        if !self.race_pets.is_empty()
            || [character, socket, mount]
                .into_iter()
                .any(|node| node >= self.nodes.len())
            || effect.is_some_and(|node| node >= self.nodes.len())
        {
            return Err("Pet race binding budget/identity");
        }
        let head_owner = crate::actor_asset::shared_pet(head_handle)?;
        let head = self
            .characters
            .iter()
            .position(|character| {
                matches!(&character.sequence,
            RigSequence::Pet(owner) if std::sync::Arc::ptr_eq(owner, &head_owner))
            })
            .ok_or("Pet race head owner is outside this actor")?;
        if ground == head
            || rider >= ground.min(head)
            || !matches!(&self.characters[rider].sequence, RigSequence::Character(_))
        {
            return Err("Pet race requires a preceding rider owner");
        }
        let ground_root = self
            .characters
            .get(ground)
            .and_then(|character| character.pet_root)
            .ok_or("Pet race ground owner")?;
        let head_root = self.characters[head].pet_root.ok_or("Pet race head root")?;
        if self.nodes[ground_root].parent != character as i32
            || self.nodes[head_root].parent != socket as i32
        {
            return Err("Pet race attachment hierarchy");
        }
        self.race_pets.push(RacePetBinding {
            ground,
            head,
            rider,
            character,
            socket,
            mount,
            effect,
            generation: 0,
        });
        Ok(())
    }
    pub fn configure_flying_follower(&mut self, rig: usize) -> Result<(), &'static str> {
        let node = self
            .characters
            .get(rig)
            .and_then(|rig| rig.pet_root)
            .ok_or("Flying Pet rig root")?;
        if self.flying_follower.is_some() || self.nodes[node].parent < 0 {
            return Err("Flying Pet requires one attached follower");
        }
        self.flying_follower = Some(FlyingFollower {
            node,
            ..Default::default()
        });
        Ok(())
    }

    pub(crate) fn configure_flying_second(&mut self, second: usize) -> Result<(), &'static str> {
        let pet = self.flying_follower.as_mut().ok_or("Missing flying pet")?;
        if !self
            .characters
            .iter()
            .any(|rig| rig.pet_root == Some(second))
            || pet.node == second
            || self.nodes[second].parent != self.nodes[pet.node].parent
        {
            return Err("Invalid second flying pet rig");
        }
        pet.second = Some(second);
        self.nodes[second].enabled = false;
        Ok(())
    }

    pub(crate) fn bind_flying_pet_launch(&mut self, fired: usize, alive: usize, duration: u32) {
        if let Some(pet) = &mut self.flying_follower {
            pet.effects = Some(FlyingEffects {
                fired,
                alive,
                duration,
            });
        }
    }

    pub(crate) fn update_flying_pet(
        &mut self,
        clock: openkart_resources::parameters::RacePetClock,
        time: u32,
        hits: &[u64],
    ) {
        self.observe_flying_hits(clock.generation, time, hits);
        if let Some(pet) = &mut self.flying_follower {
            pet.race.update(clock, time);
        }
    }

    pub(crate) fn observe_flying_hits(&mut self, generation: u32, time: u32, hits: &[u64]) {
        if let Some(pet) = &mut self.flying_follower {
            if pet.race.generation != Some(generation)
                || pet.race.previous.is_some_and(|t| t > time)
            {
                pet.race = FlyingRace {
                    generation: Some(generation),
                    ..Default::default()
                };
                pet.motion.reset();
                if let Some(fx) = &pet.effects {
                    self.nodes[fx.fired].local[12..15].copy_from_slice(&FLYING_PET_START);
                }
            }
            if !hits.is_empty() || !pet.race.hits.is_empty() || pet.race.recovering {
                pet.race.previous = Some(time);
            }
            if let (Some(fx), Some(_)) = (&pet.effects, pet.second) {
                if pet.race.switch_hits(time, hits) {
                    self.nodes[fx.fired].local[12..15].copy_from_slice(&pet.race.effect_anchor());
                }
            }
        }
    }

    // Outer None denotes an unrelated socket. Inner None hides its scene.
    pub(crate) fn flying_pet_effect(&self, node: usize) -> Option<Option<u32>> {
        let pet = self.flying_follower.as_ref()?;
        let fx = pet.effects.as_ref()?;
        let race = &pet.race;
        if node == fx.fired {
            Some(race.fired.filter(|_| race.alive.is_none()))
        } else if node == fx.alive {
            Some(race.alive.filter(|&start| {
                race.previous.unwrap_or_default().saturating_sub(start) <= fx.duration
            }))
        } else {
            None
        }
    }

    pub(crate) fn reset_flying_follower(&mut self) {
        if let Some(follower) = &mut self.flying_follower {
            follower.race.position = None;
            follower.motion.reset();
        }
    }

    fn prepare_flying_follower(&mut self, time: u32) -> Result<(), &'static str> {
        let Some(follower) = &mut self.flying_follower else {
            return Ok(());
        };
        let mut node = follower.node;
        if let (Some(_), Some(second)) = (&follower.effects, follower.second) {
            self.nodes[node].enabled = follower.race.fired.is_none();
            self.nodes[node].local[12..15].copy_from_slice(&FLYING_PET_START);
            self.nodes[second].enabled = false;
            if follower.race.enabled.is_none() {
                return Ok(());
            }
            node = second;
        }
        let parent = self.nodes[node].parent as usize;
        for i in 0..=parent {
            let n = &self.nodes[i];
            self.matrices[i] = if n.parent < 0 {
                n.local
            } else if n.client {
                math::wide(math::mul(
                    math::affine(self.matrices[n.parent as usize]),
                    math::affine(n.local),
                ))
            } else {
                core::matrix_multiply(self.matrices[n.parent as usize], n.local)
            };
        }
        let pose = follower
            .motion
            .step(self.matrices[parent], time, false)
            .map_err(|_| "Invalid resident flying-pet frame")?;
        self.nodes[node].local[12..15].copy_from_slice(&pose.local);
        if let Some(fx) = &follower.effects {
            let now = follower.race.previous.unwrap_or(time);
            let was_alive = follower.race.alive.is_some();
            follower.race.follow(now, pose.position);
            if !was_alive && follower.race.alive.is_some() {
                self.nodes[fx.alive].local[12..15].copy_from_slice(&follower.race.effect_anchor());
            }
            self.nodes[node].enabled = follower
                .race
                .alive
                .is_some_and(|start| now.saturating_sub(start) > fx.duration.saturating_sub(600));
        }
        Ok(())
    }
    fn prepare_race_pets(
        &mut self,
        time: u32,
        animations: &mut dyn AnimationAccess,
    ) -> Result<(), &'static str> {
        for binding in &mut self.race_pets {
            let accepted = self.characters[binding.rider]
                .sequence
                .character()?
                .lock(animations)?
                .resource_accepted_motion();
            let ground_root = self.characters[binding.ground]
                .pet_root
                .ok_or("Pet ground root")?;
            let head_root = self.characters[binding.head]
                .pet_root
                .ok_or("Pet head root")?;
            let frame = {
                let RigFrame::Pet(mut owner) =
                    self.characters[binding.ground].sequence.lock(animations)?
                else {
                    return Err("Pet ground sequence type");
                };
                let frame = owner
                    .race_frame(time, Some(accepted))
                    .ok_or("Pet race policy unavailable")?;
                if binding.generation != frame.generation {
                    owner.reset()?;
                }
                if let Some(motion) = frame.ground {
                    owner.bind_motion(motion)?;
                }
                frame
            };
            {
                let RigFrame::Pet(mut owner) =
                    self.characters[binding.head].sequence.lock(animations)?
                else {
                    return Err("Pet head sequence type");
                };
                if binding.generation != frame.generation {
                    owner.reset()?;
                }
                if let Some(motion) = frame.head {
                    owner.bind_motion(motion)?;
                }
            }
            binding.generation = frame.generation;
            self.nodes[ground_root].enabled = frame.placement.phase != 2;
            self.nodes[head_root].enabled = frame.placement.phase == 2;
            if let Some(effect) = binding.effect {
                self.nodes[effect].enabled = frame.placement.phase == 1;
            }
            // All source transforms are the resident actor's accepted pose,
            // including the rider head socket just published in this same pass.
            for i in 0..self.nodes.len() {
                let node = &self.nodes[i];
                self.matrices[i] = if node.parent < 0 {
                    node.local
                } else if node.client {
                    math::wide(math::mul(
                        math::affine(self.matrices[node.parent as usize]),
                        math::affine(node.local),
                    ))
                } else {
                    core::matrix_multiply(self.matrices[node.parent as usize], node.local)
                };
            }
            let inverse = core::matrix_inverse(self.matrices[binding.character]);
            let head = self.matrices[binding.socket];
            let target = [head[12], head[13], head[14]];
            let w = 1.
                / (inverse[3] * target[0]
                    + inverse[7] * target[1]
                    + inverse[11] * target[2]
                    + inverse[15]);
            let origin = [-1., (-1.4_f32) as f64, -self.nodes[binding.mount].bind[14]];
            let mut local = self.nodes[ground_root].bind;
            for i in 0..3 {
                let head_local = (inverse[i] * target[0]
                    + inverse[4 + i] * target[1]
                    + inverse[8 + i] * target[2]
                    + inverse[12 + i])
                    * w;
                local[12 + i] = origin[i] + (head_local - origin[i]) * frame.placement.fraction;
            }
            self.nodes[ground_root].local = local;
        }
        Ok(())
    }
    pub fn configure_collection(
        &mut self,
        index: usize,
        value: &serde_json::Value,
        collector: &mut PoseCollector,
        animations: &mut dyn AnimationAccess,
    ) -> Result<(), &'static str> {
        let character = self
            .characters
            .get(index)
            .ok_or("Collection character index")?;
        if character.skins.len() != 1 {
            return Err("Collection requires one main skin");
        }
        let mut policy =
            collection::Collection::read(value, self.nodes.len(), character.skins[0].bones.len())?;
        let mut parent = self.nodes[policy.root].parent;
        while parent >= 0 {
            if self.characters.iter().any(|source| {
                source
                    .attachments
                    .iter()
                    .any(|(node, _, _)| *node == parent as usize)
            }) {
                return Err("Collection root cannot depend on another bone publication");
            };
            parent = self.nodes[parent as usize].parent;
        }
        if self.collection_pre.is_empty() {
            self.collection_pre.resize(self.nodes.len(), identity());
            self.collection_overrides.resize(self.nodes.len(), None);
        }
        for i in 0..self.nodes.len() {
            let node = &self.nodes[i];
            self.collection_pre[i] = if node.parent < 0 {
                node.local
            } else if node.client {
                math::wide(math::mul(
                    math::affine(self.collection_pre[node.parent as usize]),
                    math::affine(node.local),
                ))
            } else {
                core::matrix_multiply(self.collection_pre[node.parent as usize], node.local)
            };
        }
        for node in std::iter::once(policy.body).chain(policy.rigids.iter().copied()) {
            policy.frozen.insert(node, self.collection_pre[node]);
        }
        self.characters[index].collection = Some(policy);
        self.refresh_collection_sockets(index, collector, animations)?;
        Ok(())
    }
    fn refresh_collection_sockets(
        &mut self,
        index: usize,
        collector: &mut PoseCollector,
        animations: &mut dyn AnimationAccess,
    ) -> Result<(), &'static str> {
        let pending = {
            let character = self
                .characters
                .get(index)
                .ok_or("Collection socket character")?;
            let Some(policy) = &character.collection else {
                return Ok(());
            };
            let sequence = character.sequence.lock(animations)?;
            for (i, bone) in character.skins[0].bones.iter().enumerate() {
                if i == 0 || bone.enabled {
                    let pose = sequence
                        .pose()
                        .get(i)
                        .copied()
                        .ok_or("Collection initial socket pose")?;
                    collector.rows[i] = if i == 0 {
                        pose
                    } else {
                        math::mul(collector.rows[bone.parent], pose)
                    };
                }
            }
            policy
                .sockets
                .iter()
                .map(|(node, bone)| (*node, collection::socket_matrix(collector.rows[*bone])))
                .collect::<Vec<_>>()
        };
        self.characters[index]
            .collection
            .as_mut()
            .unwrap()
            .pending
            .extend(pending);
        Ok(())
    }
    pub fn update(
        &mut self,
        time: u32,
        model: &mut ActorUpdateContext<'_>,
        projection: [f64; 16],
        view: [f64; 16],
    ) -> Result<(), &'static str> {
        if self.input[40] != 0. {
            self.nodes[0].enabled = self.input[41] != 0.;
        }
        if self.input[39] != 0. {
            self.nodes[0].local.copy_from_slice(&self.input[12..28]);
        }
        // An explicit Balloon.reset publishes immediately in the shared owner.
        // Import that publication before the scene's pre-step hierarchy, exactly
        // as the original swing Object3D already contains it on scene.update.
        // Reading this matrix must not step Motion or reset its retained history.
        for balloon in &self.balloons {
            self.nodes[balloon.root].enabled = balloon.item_state != 1;
            let scale = if balloon.item_state == 2 {
                balloon_reborn_scale(time as f64 - balloon.phase_at)
            } else {
                1.
            };
            let mut local = balloon.source_local;
            for i in [0, 1, 2, 4, 5, 6, 8, 9, 10] {
                local[i] = fr(local[i] * scale);
            }
            self.nodes[balloon.source].local = local;
            self.nodes[balloon.swing].local = balloon
                .owner
                .lock()
                .map_err(|_| "Balloon owner poisoned")?
                .published_matrix();
        }
        for character in &mut self.characters {
            if character.collection.is_some()
                && character
                    .sequence
                    .lock(model.animations)?
                    .collection_active()
            {
                for (node, matrix) in
                    std::mem::take(&mut character.collection.as_mut().unwrap().pending)
                {
                    self.nodes[node].local = matrix;
                }
            }
        }
        if let Some(previous) = self.kart_animations_prepared.take() {
            self.input[37] = previous as f64;
        } else {
            for animation in &mut self.kart_animations {
                let (previous, updates) = animation
                    .frame(time, &self.input)
                    .map_err(|_| "Resident kart animation sampling")?;
                self.input[37] = previous as f64;
                for &(node, matrix, visible) in updates {
                    let target = self.nodes.get_mut(node).ok_or("Kart animated node index")?;
                    target.local = matrix;
                    target.enabled = visible;
                }
            }
        }
        if self.input[38] != 0. {
            if let Some(wheels) = &mut self.wheels {
                // Bindings may alias. Publish in authored order, including ghost rolls.
                wheels.frame(time, &self.input, |node, matrix| {
                    self.nodes[node].local = matrix;
                });
            }
        }
        for morph in &mut self.morphs {
            morph.frame(time, &mut model.geometries[morph.geometry])?;
        }
        if self.input[11] >= 0. {
            if let Some(linked) = &mut self.linked {
                self.input[11] = linked
                    .frame(
                        if self.input[46] != 0. {
                            self.input[43]
                        } else {
                            self.input[3]
                        } as u32,
                        time,
                    )
                    .map(|n| n as f64)
                    .unwrap_or(0.);
                if let Some(updates) = linked.updates() {
                    for (node, visible) in updates {
                        self.nodes[node].enabled = visible;
                    }
                }
            }
        }
        self.prepare_flying_follower(time)?;
        self.publish_rigs(time, model, projection, view, false)
    }
    pub(crate) fn has_pet(&self) -> bool {
        self.characters
            .iter()
            .any(|character| matches!(&character.sequence, RigSequence::Pet(_)))
    }
    pub(crate) fn publish_again(
        &mut self,
        time: u32,
        model: &mut ActorUpdateContext<'_>,
        projection: [f64; 16],
        view: [f64; 16],
    ) -> Result<(), &'static str> {
        self.publish_rigs(time, model, projection, view, true)
    }
    fn publish_rigs(
        &mut self,
        time: u32,
        model: &mut ActorUpdateContext<'_>,
        projection: [f64; 16],
        view: [f64; 16],
        repeat: bool,
    ) -> Result<(), &'static str> {
        if !self.collection_pre.is_empty() {
            self.collection_overrides.fill(None);
            for i in 0..self.nodes.len() {
                let node = &self.nodes[i];
                self.collection_pre[i] = if node.parent < 0 {
                    node.local
                } else if node.client {
                    math::wide(math::mul(
                        math::affine(self.collection_pre[node.parent as usize]),
                        math::affine(node.local),
                    ))
                } else {
                    core::matrix_multiply(self.collection_pre[node.parent as usize], node.local)
                };
            }
        }
        let mut race_pets_prepared = false;
        for character_index in 0..self.characters.len() {
            if !race_pets_prepared
                && matches!(
                    &self.characters[character_index].sequence,
                    RigSequence::Pet(_)
                )
            {
                self.prepare_race_pets(time, model.animations)?;
                race_pets_prepared = true;
            }
            let c = &mut self.characters[character_index];
            if matches!(&c.sequence, RigSequence::Pet(_)) {
                let mut node = c.pet_root.ok_or("Pet rig visibility root missing")? as i32;
                let mut visible = true;
                while node >= 0 {
                    let source = &self.nodes[node as usize];
                    if !source.enabled {
                        visible = false;
                        break;
                    }
                    node = source.parent;
                }
                if !visible {
                    continue;
                }
            }
            let mut sequence = c
                .sequence
                .lock(model.animations)
                .map_err(|_| "Character transition poisoned")?;
            let collection_active = c.collection.is_some() && sequence.collection_active();
            if collection_active {
                let policy = c.collection.as_ref().unwrap();
                if !repeat {
                    sequence.select_motion(time, &self.input[..12])?;
                }
                // Optimization note (collection-legacy-visibility): model callers use
                // CullingNode[]; the historical indexed culler sees no count
                // and performs no frustum collection. Preserve ancestor-visible
                // beforeDraw sampling. Adding frustum culling changes first-key
                // clock anchors; NOT_MEASURED, require visibility/clock/images.
                let mut current = policy.root as i32;
                let mut reached = true;
                while current >= 0 {
                    let node = &self.nodes[current as usize];
                    if !node.enabled {
                        reached = false;
                        break;
                    }
                    current = node.parent;
                }
                if !reached {
                    for (node, matrix) in &policy.frozen {
                        self.collection_overrides[*node] = Some(*matrix);
                    }
                    continue;
                }
                sequence.sample_controller(time)?;
            } else if !repeat || sequence.is_pet() {
                // Slot 49 carries the remote itemAiming motion bit (0 absent).
                let mut drive = [0.; 13];
                drive[..12].copy_from_slice(&self.input[..12]);
                drive[12] = self.input[49];
                sequence.drive(time, &drive)?;
            }
            for skin in &mut c.skins {
                let shared = sequence.is_pet() || collection_active;
                let visible = self.draws.iter().any(|draw| {
                    let draw = &model.draws[*draw];
                    draw.geometry == skin.geometry && node_enabled(&self.nodes, draw.node)
                });
                if shared || visible {
                    let collector = &mut *model.pose_collector;
                    for (i, bone) in skin.bones.iter().enumerate() {
                        if i == 0 || bone.enabled {
                            let pose = sequence
                                .pose()
                                .get(i)
                                .copied()
                                .ok_or("Pose collector missing bone pose")?;
                            collector.rows[i] = if i == 0 {
                                pose
                            } else {
                                math::mul(collector.rows[bone.parent], pose)
                            };
                        }
                    }
                    if shared {
                        skin.global
                            .clone_from_slice(&collector.rows[..skin.bones.len()]);
                    }
                }
                if !shared {
                    for (i, bone) in skin.bones.iter().enumerate() {
                        let pose = sequence.pose().get(i).copied().unwrap_or(bone.bind);
                        skin.global[i] = if i == 0 {
                            pose
                        } else if bone.enabled {
                            math::mul(skin.global[bone.parent], pose)
                        } else {
                            math::ID
                        };
                    }
                }
                for (i, bone) in skin.bones.iter().enumerate() {
                    skin.palette[i] = math::mul(skin.global[i], bone.inverse);
                }
                let gpu_skin = model.gpu_skin && model.geometries[skin.geometry].skin.is_some();
                skin_outputs::publish(
                    &mut model.pose_collector.deformation,
                    skin,
                    &mut model.geometries[skin.geometry],
                    gpu_skin,
                    &mut self.edges,
                )?;
            }
            let global = &c.skins[0].global;
            if collection_active {
                let policy = c.collection.as_mut().unwrap();
                let root = self.collection_pre[policy.root];
                self.collection_overrides[policy.body] = Some(root);
                policy.frozen.insert(policy.body, root);
                let bone_world = math::mul(math::affine(root), global[5]);
                for node in &policy.rigids {
                    let matrix =
                        math::wide(math::mul(bone_world, math::affine(self.nodes[*node].local)));
                    self.collection_overrides[*node] = Some(matrix);
                    policy.frozen.insert(*node, matrix);
                }
                for (node, bone) in &policy.sockets {
                    policy
                        .pending
                        .insert(*node, collection::socket_matrix(global[*bone]));
                }
            } else {
                for (node, bone, local) in &c.attachments {
                    let bone = math::wide(global[*bone]);
                    self.nodes[*node].local = if *local && sequence.is_pet() {
                        core::matrix_multiply(bone, self.nodes[*node].bind)
                    } else if *local {
                        math::wide(math::mul(
                            math::affine(bone),
                            math::affine(self.nodes[*node].bind),
                        ))
                    } else {
                        bone
                    };
                }
            }
            if let Some((_, texture)) = c.faces.iter().find(|(face, _)| *face == sequence.face()) {
                for material in &c.materials {
                    model.materials[*material].values[0] = *texture as f64;
                    if sequence.is_pet() {
                        model.materials[*material].values[14] = 0.;
                    }
                }
            } else if sequence.is_pet() {
                for material in &c.materials {
                    model.materials[*material].values[0] = -2.;
                }
            } else {
                return Err("Actor face texture unavailable");
            }
        }
        for i in 0..self.nodes.len() {
            let n = &self.nodes[i];
            let parent = if n.parent < 0 {
                identity()
            } else {
                self.matrices[n.parent as usize]
            };
            self.matrices[i] =
                if let Some(matrix) = self.collection_overrides.get(i).copied().flatten() {
                    matrix
                } else if n.parent < 0 {
                    n.local
                } else if n.client {
                    math::wide(math::mul(math::affine(parent), math::affine(n.local)))
                } else {
                    core::matrix_multiply(parent, n.local)
                };
            self.visible[i] = n.enabled && (n.parent < 0 || self.visible[n.parent as usize]);
        }
        if !repeat && !self.balloons.is_empty() {
            for balloon in &self.balloons {
                self.attachment_overrides[balloon.source] = Some(self.matrices[balloon.source]);
                let frame = balloon
                    .owner
                    .lock()
                    .map_err(|_| "Balloon owner poisoned")?
                    .frame(time as f64, self.matrices[balloon.root]);
                self.nodes[balloon.swing].local = frame.matrix;
                let geometry = &mut model.geometries[balloon.geometry];
                if frame.positions.len() != 90 || frame.normals.len() != 90 {
                    return Err("Balloon wire frame shape");
                };
                for i in 0..30 {
                    geometry.vertices[i * 9..i * 9 + 3]
                        .copy_from_slice(&frame.positions[i * 3..i * 3 + 3]);
                }
                geometry.normals.copy_from_slice(&frame.normals);
            }
            for i in 0..self.nodes.len() {
                let n = &self.nodes[i];
                self.matrices[i] =
                    if let Some(matrix) = self.collection_overrides.get(i).copied().flatten() {
                        matrix
                    } else if n.parent < 0 {
                        n.local
                    } else if n.client {
                        math::wide(math::mul(
                            math::affine(self.matrices[n.parent as usize]),
                            math::affine(n.local),
                        ))
                    } else {
                        core::matrix_multiply(self.matrices[n.parent as usize], n.local)
                    };
                self.visible[i] = n.enabled && (n.parent < 0 || self.visible[n.parent as usize]);
            }
        }
        project_geometry(
            &mut self.edges,
            &self.presentation,
            &self.matrices,
            &self.visible,
            &self.draws,
            model,
            projection,
            view,
        )
    }
    /// Publish only camera-dependent geometry from the accepted pose. No rig,
    /// wheel, transition, balloon or motion-history owner is sampled again.
    pub(crate) fn project(
        &self,
        model: &mut ActorUpdateContext<'_>,
        projection: [f64; 16],
        view: [f64; 16],
    ) -> Result<(), &'static str> {
        project_geometry(
            &mut self.edges.clone(),
            &self.presentation,
            &self.matrices,
            &self.visible,
            &self.draws,
            model,
            projection,
            view,
        )
    }

    pub fn command(
        &mut self,
        op: u32,
        time: u32,
        arg: f64,
        geometries: &mut [crate::world_scene::Geometry],
        collector: &mut PoseCollector,
        animations: &mut dyn AnimationAccess,
    ) -> Result<(), &'static str> {
        if op == 0 {
            return self.reset(time, collector, animations);
        }
        for m in &mut self.morphs {
            m.command(op, time, arg, &mut geometries[m.geometry])?;
        }
        Ok(())
    }
    pub fn reset(
        &mut self,
        time: u32,
        collector: &mut PoseCollector,
        animations: &mut dyn AnimationAccess,
    ) -> Result<(), &'static str> {
        self.reset_flying_follower();
        for balloon in &self.balloons {
            balloon
                .owner
                .lock()
                .map_err(|_| "Balloon owner poisoned")?
                .command(2, &[])
                .map_err(|_| "Balloon reset failed")?;
        }
        for n in &mut self.nodes {
            n.local = n.bind;
        }
        if let Some(pet) = &mut self.flying_follower {
            pet.race = FlyingRace::default();
            if let Some(second) = pet.second {
                self.nodes[pet.node].enabled = true;
                self.nodes[pet.node].local[12..15].copy_from_slice(&FLYING_PET_START);
                self.nodes[second].enabled = false;
            }
        }
        if let Some(linked) = &mut self.linked {
            linked.reset();
            if let Some(updates) = linked.updates() {
                for (node, visible) in updates {
                    self.nodes[node].enabled = visible;
                }
            }
        }
        self.kart_animations_prepared = None;
        for animation in &mut self.kart_animations {
            animation
                .reset()
                .map_err(|_| "Resident kart animation reset")?;
        }
        if let Some(w) = &mut self.wheels {
            w.reset();
        }
        for m in &mut self.morphs {
            m.reset(time)?;
        }
        for index in 0..self.characters.len() {
            self.characters[index].sequence.reset(animations)?;
            if self.characters[index].collection.is_some()
                && self.characters[index]
                    .sequence
                    .lock(animations)?
                    .collection_active()
            {
                self.characters[index]
                    .sequence
                    .character()?
                    .lock(animations)
                    .map_err(|_| "Character transition poisoned")?
                    .command(5, 20)?;
                self.refresh_collection_sockets(index, collector, animations)?;
            }
        }
        Ok(())
    }
    pub fn configure_outline_roots(&mut self, roots: &[usize]) -> Result<(), &'static str> {
        if roots.len() != self.edges.len() || roots.iter().any(|node| *node >= self.nodes.len()) {
            return Err("Actor outline culling scopes");
        };
        for (edge, root) in self.edges.iter_mut().zip(roots) {
            edge.scope = *root;
        }
        Ok(())
    }
    pub(crate) fn attachment_matrix(&self, node: usize) -> Result<[f64; 16], &'static str> {
        self.attachment_overrides
            .get(node)
            .copied()
            .flatten()
            .or_else(|| self.matrices.get(node).copied())
            .ok_or("Attachment matrix node missing")
    }
    pub(crate) fn attachment_parent_visible(&self, node: usize) -> Result<bool, &'static str> {
        let node = self.nodes.get(node).ok_or("Attachment node missing")?;
        Ok(if node.parent < 0 {
            true
        } else {
            *self
                .visible
                .get(node.parent as usize)
                .ok_or("Attachment parent missing")?
        })
    }
    pub fn state(
        &self,
        kind: u32,
        animations: &mut dyn AnimationAccess,
    ) -> Result<Vec<f64>, &'static str> {
        Ok(match kind {
            0 => self.matrices.iter().flatten().copied().collect(),
            1 => {
                let mut out = Vec::new();
                for c in &self.characters {
                    let sequence = c
                        .sequence
                        .lock(animations)
                        .map_err(|_| "Character transition poisoned")?;
                    out.extend(sequence.pose().iter().flatten().copied());
                }
                out
            }
            2 => self
                .characters
                .iter()
                .flat_map(|c| {
                    c.skins
                        .iter()
                        .flat_map(|s| s.palette.iter().flatten().copied())
                })
                .collect(),
            3 => self
                .edges
                .iter()
                .flat_map(|e| e.outline.classes.iter().map(|v| *v as f64))
                .collect(),
            4 => self
                .edges
                .iter()
                .flat_map(|e| e.outline.vertices.iter().map(|v| *v as f64))
                .collect(),
            5 => {
                let mut out = Vec::new();
                for c in &self.characters {
                    let sequence = c
                        .sequence
                        .lock(animations)
                        .map_err(|_| "Character transition poisoned")?;
                    out.extend(sequence.control_state());
                }
                out
            }
            // Diagnostic only: expose the already-computed inherited mask.
            // No selector, hierarchy or callback is evaluated by observation.
            7 => self
                .visible
                .iter()
                .map(|visible| if *visible { 1. } else { 0. })
                .collect(),
            11 => self
                .linked
                .as_ref()
                .map(|linked| linked.state())
                .unwrap_or_default(),
            10 => self
                .kart_animations
                .iter()
                .flat_map(|a| a.state())
                .collect(),
            12 => self
                .kart_animations
                .first()
                .map(|a| a.capture_practice_state(|node| self.nodes[node].enabled))
                .unwrap_or_default(),
            // Pack equipment diagnostic: [category, node, visible, world XYZ,
            // accepted face]. Ordinary pets have a ground and a seated row.
            13 => {
                let mut out = Vec::new();
                for (index, rig) in self.characters.iter().enumerate() {
                    let Some(node) = rig.pet_root else { continue };
                    let category = if self
                        .flying_follower
                        .as_ref()
                        .is_some_and(|pet| pet.node == node || pet.second == Some(node))
                    {
                        52.
                    } else if self
                        .race_pets
                        .iter()
                        .any(|pet| pet.ground == index || pet.head == index)
                    {
                        21.
                    } else {
                        continue;
                    };
                    let face = rig.sequence.lock(animations)?.face();
                    out.extend([category, node as f64, f64::from(self.visible[node])]);
                    out.extend(&self.matrices[node][12..15]);
                    out.push(face);
                }
                out
            }
            9 => self
                .characters
                .iter()
                .flat_map(|character| character.skins.iter().map(|skin| skin.geometry as f64))
                .collect(),
            8 => self
                .edges
                .iter()
                .flat_map(|e| e.outline.projected.iter().flatten().copied())
                .collect(),
            6 => self
                .wheels
                .as_ref()
                .map(|w| {
                    [
                        w.angle,
                        w.ext_angles[0],
                        w.ext_angles[1],
                        w.compression[0],
                        w.compression[1],
                        w.compression[2],
                        w.compression[3],
                    ]
                    .to_vec()
                })
                .unwrap_or_default(),
            _ => return Err("Actor snapshot kind"),
        })
    }
}
fn identity() -> [f64; 16] {
    [
        1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
    ]
}
// Optimization note (actor-owned-scratch): CPU skin and outline share exact original
// rounded positions. GPU skin skips CPU deformation only when no edge consumes
// it; even hidden/disabled outlines retain their original position history.
// Reusable scratch/GPU outline candidates have gain NOT_MEASURED; validate all poses, edges, attachments, cancellation,
// growth, image and whole-frame A/B before replacing the compatibility path.

// Optimization note (actor-outline-model-scope): original Kart/Character producers
// classify every part while the model culling wrapper is visible, including
// hidden animated parts; hiding the wrapper drops emitted outline geometry.
// Per-part visibility skipping changes cached classes/history. Candidate caching
// gains NOT_MEASURED; require hidden/revealed parts/root, reset, all Kart55 states,
// outline/pixel and whole-frame CPU/GPU A/B before changing publication scope.

// Optimization note (pet-rig-sink): retain a locked PetAnimation or Character bank
// through the shared palette/skin/outline sink, with distinct Pet Number local
// attachments and inherited missing faces. Copying/caching poses is NOT_MEASURED;
// require variable-channel/shared-PRS, hidden first draw, head sockets, missing
// face, exact matrices/palettes and image/CPU/GPU A/B before replacing this seam.

// Optimization note (shared-pose-collector-history): preserve the original process
// collector's ordered 256 rows in the same App, separately from normal skins'
// private ID-for-disabled palettes. Pet/Collection retain disabled previous rows;
// batching or clearing those rows changes cross-actor history. Gain NOT_MEASURED;
// require visible/hidden mixed rigs, disabled parents, initialize/reset, multiple
// views and independent palette/socket/pixel/CPU/GPU A/B before optimizing.

// Optimization note (collection-socket-publication): original CharacterSocket.write
// marks dirty during beforeDraw; updateWorldMatrix publishes at the next
// hierarchy access. Keep pending socket matrices distinct from current locals.
// Eager publication changes same-frame decorations/observations. Gain NOT_MEASURED;
// require initialize/reset/training/hidden frames, hierarchy access, sockets,
// skin/rigid matrices, actual P872 images and independent CPU/GPU A/B.

// Optimization note (pet-publication-passes): original complete preparation and final
// renderOrderedScene each invoke publication callbacks. When Pet shares the
// collector, replay only publication across all rigs, retaining the second
// Pet sample/skin/face/head result; driving selectors, Kart55 and wheels run once.
// Callback collapsing changes disabled collector history. Gain NOT_MEASURED;
// require mixed/hidden rigs, repeat/wrap clocks, geometry/palette/head/images and
// isolated CPU/full-frame GPU A/B before coalescing passes.

// Optimization note (balloon-scene-publication): original Balloon updates its authored
// scene before spring/wire publication. Keep this source-parent epoch separate
// from current Actor/wire matrices; fusing them changed actualP872 body pixels.
// Gain NOT_MEASURED; require exact client AND world matrices, current wire,
// reset/backward time, hidden source and original GPU/composition A/B first.

#[cfg(test)]
pub(crate) mod actor_component_tests {
    use super::*;
    use bevy::prelude::*;
    pub(crate) fn actor() -> Actor {
        Actor {
            balloons: vec![],
            attachment_overrides: vec![],
            nodes: vec![Node {
                parent: -1,
                enabled: true,
                client: false,
                local: identity(),
                bind: identity(),
            }],
            characters: vec![],
            race_pets: vec![],
            flying_follower: None,
            edges: vec![],
            presentation: crate::presentation_state::PresentationTree::new(vec![-1]),
            matrices: vec![identity()],
            visible: vec![true],
            draws: vec![],
            input: [0.; 64],
            wheels: None,
            morphs: vec![],
            kart_animations: vec![],
            kart_animations_prepared: None,
            linked: None,
            collection_pre: vec![],
            collection_overrides: vec![],
        }
    }
    #[test]
    fn flying_pet_waits_for_motion_revives_and_retries() {
        let mut actor = actor_with_animation(&[-1, 0, 0, 0, 0], None);
        actor.flying_follower = Some(FlyingFollower {
            node: 1,
            second: Some(3),
            ..Default::default()
        });
        actor.bind_flying_pet_launch(2, 4, 800);
        let mut sample = |generation, countdown_step, time, x| {
            actor.nodes[0].local[12] = x;
            actor.update_flying_pet(
                openkart_resources::parameters::RacePetClock {
                    generation,
                    phase: 1,
                    countdown_step,
                    countdown_start_ms: Some(100),
                },
                time,
                &[],
            );
            actor.prepare_flying_follower(time).unwrap();
            assert_eq!(actor.nodes[1].local[12..15], FLYING_PET_START);
            if actor.nodes[3].enabled {
                assert_eq!(actor.nodes[3].local[13], 0.75);
                // The damped spring can overshoot after a long frame.
                if time == 3317 {
                    assert!(actor.nodes[3].local[12] < FLYING_PET_START[0]);
                }
            }
            (
                actor.nodes[1].enabled,
                actor.flying_pet_effect(2).unwrap(),
                actor.flying_pet_effect(4).unwrap(),
                actor.nodes[3].enabled,
            )
        };
        let opening = (true, None, None, false);
        let fired = (false, Some(1090), None, false);
        assert_eq!(sample(1, 2, 1090, 0.), opening);
        assert_eq!(sample(1, 3, 1100, 0.), fired);
        assert_eq!(sample(1, 3, 1490, 0.), fired);
        assert_eq!(sample(1, 4, 3100, 0.), fired);
        let alive = (false, None, Some(3116), false);
        assert_eq!(sample(1, 4, 3116, 1.), alive);
        assert_eq!(sample(1, 4, 3316, 2.), alive);
        assert_eq!(sample(1, 4, 3317, 3.), (false, None, Some(3116), true));
        assert_eq!(sample(1, 4, 3917, 4.), (false, None, None, true));
        assert_eq!(sample(2, 0, 0, 0.), opening);
        assert_eq!(sample(2, 3, 1100, 0.), (false, Some(0), None, false));
        assert_eq!(sample(2, 4, 1700, 1.), (false, None, Some(1700), false));
        assert_eq!(sample(3, 0, 0, 0.), opening);
    }

    #[test]
    fn flying_pet_effects_use_fixed_rider_offsets_while_the_model_lags() {
        let mut actor = actor_with_animation(&[-1, 0, 0, 0, 0], None);
        actor.flying_follower = Some(FlyingFollower {
            node: 1,
            second: Some(3),
            ..Default::default()
        });
        actor.bind_flying_pet_launch(2, 4, 766);
        let clock = openkart_resources::parameters::RacePetClock {
            generation: 1,
            phase: 2,
            countdown_step: 4,
            countdown_start_ms: None,
        };
        let rear = openkart_resources::parameters::FLYING_PET_OFFSET.map(f64::from);
        for (time, x) in [(100, 0.), (500, 0.), (1100, 1.), (1300, 2.)] {
            actor.nodes[0].local[12] = x;
            actor.update_flying_pet(clock, time, &[]);
            actor.prepare_flying_follower(time).unwrap();
            assert_eq!(actor.nodes[2].local[12..15], FLYING_PET_START);
            if time >= 1100 {
                assert_eq!(actor.flying_pet_effect(4), Some(Some(1100)));
                assert!((actor.nodes[3].local[12] - rear[0]).abs() > 0.01);
                assert_eq!(actor.nodes[4].local[12..15], rear);
            }
        }
        assert!(actor.nodes[3].enabled);
        actor.observe_flying_hits(1, 1310, &[7]);
        assert_eq!(actor.flying_pet_effect(2), Some(Some(1310)));
        assert_eq!(actor.nodes[2].local[12..15], rear);
        actor.observe_flying_hits(2, 0, &[]);
        assert_eq!(actor.nodes[2].local[12..15], FLYING_PET_START);
    }

    #[test]
    fn flying_pet_retry_or_rewind_discards_pending_recovery_and_cast_identity() {
        for (generation, time) in [(2, 1500), (1, 100)] {
            let mut actor = actor_with_animation(&[-1, 0, 0, 0, 0], None);
            actor.flying_follower = Some(FlyingFollower {
                node: 1,
                second: Some(3),
                ..Default::default()
            });
            actor.bind_flying_pet_launch(2, 4, 800);
            actor.observe_flying_hits(1, 200, &[7]);
            actor.observe_flying_hits(1, 300, &[]);
            actor.observe_flying_hits(1, 812, &[]);
            assert_eq!(
                actor.flying_follower.as_ref().unwrap().race.ready,
                Some(812)
            );

            actor.observe_flying_hits(generation, time, &[]);
            let race = &actor.flying_follower.as_ref().unwrap().race;
            assert!(!race.recovering && race.ready.is_none() && race.enabled.is_none());
            assert_eq!(actor.flying_pet_effect(2), Some(None));
            assert_eq!(actor.flying_pet_effect(4), Some(None));
            actor.observe_flying_hits(generation, time + 10, &[7]);
            actor.observe_flying_hits(generation, time + 20, &[7]);
            assert_eq!(actor.flying_pet_effect(2), Some(Some(time + 10)));
        }
    }

    #[test]
    fn flying_pet_skipped_draws_preserve_release_but_stationary_frames_hold_it() {
        for stationary in [false, true] {
            let mut race = FlyingRace::default();
            race.follow(100, [1.; 3]);
            assert!(race.switch_hits(200, &[42]));
            assert!(!race.switch_hits(300, &[42]));
            assert!(!race.switch_hits(400, &[]));
            race.switch_hits(900, &[]);
            assert_eq!(race.ready, None);
            race.switch_hits(912, &[]);
            if stationary {
                race.follow(912, [1.; 3]);
                assert_eq!(race.alive, None);
            }
            race.switch_hits(928, &[]);
            race.switch_hits(1200, &[]);
            race.follow(1200, [2.; 3]);
            assert_eq!(race.alive, Some(if stationary { 1200 } else { 912 }));
            assert_eq!(race.fired, Some(200));
        }
    }

    #[test]
    fn flying_pet_overlapping_hits_restart_only_for_new_casts() {
        let mut race = FlyingRace {
            enabled: Some(1),
            alive: Some(800),
            ..Default::default()
        };
        assert!(race.switch_hits(1000, &[1]));
        assert_eq!(race.alive, None);
        assert!(!race.switch_hits(1010, &[1]));
        assert!(race.switch_hits(1100, &[1, 2]));
        assert!(!race.switch_hits(1200, &[2]));
        assert_eq!(race.fired, Some(1100));
        race.follow(2000, [1.; 3]);
        race.follow(2100, [2.; 3]);
        assert_eq!(race.alive, None);
        assert!(race.switch_hits(2200, &[3]));
        assert!(!race.switch_hits(2300, &[]));
        assert!(!race.switch_hits(2400, &[]));
        race.follow(2800, [3.; 3]);
        race.follow(2801, [3.; 3]);
        assert_eq!(race.alive, None);
        race.follow(2802, [4.; 3]);
        assert_eq!(race.alive, Some(2802));
    }

    #[test]
    fn flying_pet_moving_window_uses_previous_frame_and_strict_delay() {
        let mut race = FlyingRace::default();
        let clock = openkart_resources::parameters::RacePetClock {
            generation: 1,
            phase: 1,
            countdown_step: 3,
            countdown_start_ms: None,
        };
        for time in [100, 490, 500, 990, 991] {
            race.update(clock, time);
            if race.enabled.is_some() {
                race.follow(time, [time as f32, 0., 0.]);
            }
            assert_eq!(race.alive, (time > 990).then_some(991));
        }
    }

    pub(crate) fn actor_with_animation(
        parents: &[i32],
        animation: Option<kart_animation::Animation>,
    ) -> Actor {
        let count = parents.len();
        Actor {
            balloons: vec![],
            attachment_overrides: vec![],
            nodes: parents
                .iter()
                .map(|&parent| Node {
                    parent,
                    enabled: true,
                    client: false,
                    local: identity(),
                    bind: identity(),
                })
                .collect(),
            characters: vec![],
            race_pets: vec![],
            flying_follower: None,
            edges: vec![],
            presentation: crate::presentation_state::PresentationTree::new(parents.to_vec()),
            matrices: vec![identity(); count],
            visible: vec![true; count],
            draws: vec![],
            input: [0.; 64],
            wheels: None,
            morphs: vec![],
            kart_animations: animation.into_iter().collect(),
            kart_animations_prepared: None,
            linked: None,
            collection_pre: vec![],
            collection_overrides: vec![],
        }
    }
    #[test]
    fn actor_query_mutates_the_actual_owner_without_moving_dense_columns() {
        let mut world = World::new();
        let first = world.spawn(actor()).id();
        let second = world.spawn(actor()).id();
        let matrices = world.get::<Actor>(first).unwrap().matrices.as_ptr();
        let mut geometries = vec![];
        let mut materials = vec![];
        let mut draws = vec![];
        let mut collector = PoseCollector::default();
        use bevy::ecs::system::SystemState;
        let id = world.id();
        let mut access = SystemState::<(
            Query<&mut Actor>,
            Query<&mut crate::actor_animation_owner::TransitionState>,
            Query<&mut crate::actor_animation_owner::PetState>,
        )>::new(&mut world);
        {
            let (mut actors, mut transitions, mut pets) = access.get_mut(&mut world);
            let mut animations =
                crate::actor_animation_owner::QueryAnimations::new(id, &mut transitions, &mut pets);
            let mut outputs = ActorUpdateContext {
                geometries: &mut geometries,
                materials: &mut materials,
                draws: &mut draws,
                pose_collector: &mut collector,
                animations: &mut animations,
                gpu_skin: false,
                race_outline_aa: false,
                outline_settings: crate::presentation_state::OutlineSettings::default(),
                viewport: [256., 192.],
            };
            let mut owner = actors.get_mut(first).unwrap();
            owner.input[39] = 1.;
            owner.input[12..28].copy_from_slice(&identity());
            owner.input[24] = 7.;
            owner
                .update(17, &mut outputs, identity(), identity())
                .unwrap();
        }
        access.apply(&mut world);
        let mut query = world.query::<&Actor>();
        assert_eq!(world.get::<Actor>(first).unwrap().matrices[0][12], 7.);
        assert_eq!(
            world.get::<Actor>(first).unwrap().matrices.as_ptr(),
            matrices
        );
        assert_eq!(world.get::<Actor>(second).unwrap().matrices[0][12], 0.);
        assert_eq!(query.iter(&world).count(), 2);
    }
    #[test]
    fn world_pose_resource_is_one_actual_sparse_history_across_actor_phases() {
        use bevy::ecs::system::SystemState;
        let mut world = World::new();
        world.init_resource::<PoseCollector>();
        let first = world.spawn(actor()).id();
        let second = world.spawn(actor()).id();
        world.resource_mut::<PoseCollector>().rows[255][0] = -7.;
        let rows = world.resource::<PoseCollector>().rows.as_ptr();
        let id = world.id();
        let mut access = SystemState::<(
            Query<&mut Actor>,
            ResMut<PoseCollector>,
            Query<&mut crate::actor_animation_owner::TransitionState>,
            Query<&mut crate::actor_animation_owner::PetState>,
        )>::new(&mut world);
        for (index, entity) in [first, second].into_iter().enumerate() {
            let (mut actors, mut collector, mut transitions, mut pets) = access.get_mut(&mut world);
            let mut animations =
                crate::actor_animation_owner::QueryAnimations::new(id, &mut transitions, &mut pets);
            assert_eq!(collector.rows[255][0], -7.);
            collector.rows[5][0] = index as f64 + 1.;
            let mut owner = actors.get_mut(entity).unwrap();
            owner.input[39] = 1.;
            owner.input[12..28].copy_from_slice(&identity());
            let (mut geometries, mut materials, mut draws) = (vec![], vec![], vec![]);
            let mut outputs = ActorUpdateContext {
                geometries: &mut geometries,
                materials: &mut materials,
                draws: &mut draws,
                pose_collector: &mut collector,
                animations: &mut animations,
                gpu_skin: false,
                race_outline_aa: false,
                outline_settings: crate::presentation_state::OutlineSettings::default(),
                viewport: [256., 192.],
            };
            owner
                .update(17, &mut outputs, identity(), identity())
                .unwrap();
            owner
                .publish_again(17, &mut outputs, identity(), identity())
                .unwrap();
        }
        access.apply(&mut world);
        assert_eq!(world.resource::<PoseCollector>().rows.as_ptr(), rows);
        assert_eq!(world.resource::<PoseCollector>().rows[5][0], 2.);
        assert_eq!(world.resource::<PoseCollector>().rows[255][0], -7.);
        assert_eq!(
            world.entities().len(),
            2,
            "no invented per-actor collector entities"
        );
    }
}

#[cfg(test)]
mod balloon_reborn_tests {
    use super::balloon_reborn_scale;
    #[test]
    fn reborn_keys_match_the_p872_float_interpolator() {
        assert_eq!(balloon_reborn_scale(0.), 0.);
        assert_eq!(balloon_reborn_scale(-5.), 0.);
        assert_eq!(balloon_reborn_scale(400.), 0.30000001192092896);
        assert_eq!(balloon_reborn_scale(1000.), 1.);
        assert_eq!(balloon_reborn_scale(5000.), 1.);
        let mid = balloon_reborn_scale(500.);
        assert!((mid - 1.05).abs() < 1e-6, "{mid}");
    }
}
