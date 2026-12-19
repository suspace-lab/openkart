//! Explicit producer notifications and per-consumer GPU acceptance. A prepared
//! upload is not a successful frame acknowledgement or an ECS change tick.
use std::collections::BTreeMap;

/// GPU-visible semantic outputs, rather than ECS access/change ticks. A writer
/// with incomplete coverage must publish ALL before it borrows mutable state.
// Optimization note (publication-writer-coverage): the explicit compatibility mutation
// port retains ALL. Native phases declare every possible registered output class
// and cover their previous published shape; they do not skip callback execution.
// Narrowing individual outputs inside a shared class needs per-writer contracts;
// inferring dirtiness from equal clocks or a Bevy Changed tick is unsafe for
// hidden callbacks, nonmonotonic playback and partial failures. Further coverage
// and any performance gain are NOT_MEASURED; require writer/reader auditing,
// original state/pixel checks and final isolated CPU/GPU validation first.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Domains(u8);
impl Domains {
    pub const NONE: Self = Self(0);
    pub const TRANSFORM: Self = Self(1 << 0);
    pub const GEOMETRY: Self = Self(1 << 1);
    pub const PALETTE: Self = Self(1 << 2);
    pub const MATERIAL: Self = Self(1 << 3);
    pub const TEXTURE: Self = Self(1 << 4);
    pub const ORDER: Self = Self(1 << 5);
    pub const UNIFORMS: Self = Self(Self::TRANSFORM.0 | Self::MATERIAL.0 | Self::ORDER.0);
    pub const ALL: Self = Self((1 << 6) - 1);

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }
    pub fn intersects(self, other: Self) -> bool {
        self.0 & other.0 != 0
    }
    pub fn intersection(self, other: Self) -> Self {
        Self(self.0 & other.0)
    }
    fn contains_index(self, index: usize) -> bool {
        self.0 & (1 << index) != 0
    }
}
impl std::ops::BitOr for Domains {
    type Output = Self;
    fn bitor(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}
impl std::ops::BitOrAssign for Domains {
    fn bitor_assign(&mut self, other: Self) {
        self.0 |= other.0;
    }
}

/// Complete classes the original GPU consumer can read from one producer.
/// This declares possible writes, never infers unchanged contents or skips
/// controller callbacks. The previous published shape covers class removals.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OutputShape {
    pub geometry: bool,
    pub palette: bool,
    pub texture: bool,
}
impl OutputShape {
    pub fn domains(self) -> Domains {
        let mut domains = Domains::UNIFORMS;
        if self.geometry {
            domains |= Domains::GEOMETRY;
        }
        if self.palette {
            domains |= Domains::PALETTE;
        }
        if self.texture {
            domains |= Domains::TEXTURE;
        }
        domains
    }
    pub fn covering(self, previous: Self) -> Domains {
        self.domains() | previous.domains()
    }
}

/// One immutable extraction ticket. Versions are local producer notifications,
/// not simulation time, GPU completion or evidence that bytes changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Publication {
    pub serial: u64,
    pub domains: Domains,
    pub versions: [u64; 6],
}
#[derive(Default)]
struct Producer {
    serial: u64,
    pending: Domains,
    versions: [u64; 6],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Token {
    pub revision: u64,
    pub resource_generation: u64,
}
pub struct Journal<K: Ord> {
    serial: u64,
    producers: BTreeMap<K, Producer>,
    acknowledged: u64,
    stale: u64,
}
impl<K: Ord> Default for Journal<K> {
    fn default() -> Self {
        Self {
            serial: 0,
            producers: BTreeMap::new(),
            acknowledged: 0,
            stale: 0,
        }
    }
}
impl<K: Ord> Journal<K> {
    #[cfg(test)]
    pub fn mark(&mut self, key: K) {
        self.mark_domains(key, Domains::ALL);
    }
    pub fn mark_domains(&mut self, key: K, domains: Domains) {
        if domains.is_empty() {
            return;
        }
        // These are internal ownership notifications, never public race clocks.
        self.serial = self
            .serial
            .checked_add(1)
            .expect("GPU producer serial exhausted");
        let producer = self.producers.entry(key).or_default();
        producer.serial = self.serial;
        producer.pending |= domains;
        for index in 0..6 {
            if domains.contains_index(index) {
                producer.versions[index] = self.serial;
            }
        }
    }
    #[cfg(test)]
    pub fn pending(&self, key: &K) -> Option<u64> {
        self.pending_publication(key).map(|p| p.serial)
    }
    pub fn pending_publication(&self, key: &K) -> Option<Publication> {
        let producer = self.producers.get(key)?;
        (!producer.pending.is_empty()).then_some(Publication {
            serial: producer.serial,
            domains: producer.pending,
            versions: producer.versions,
        })
    }
    #[cfg(test)]
    fn acknowledge(&mut self, key: &K, serial: u64) -> bool {
        if self.pending(key) != Some(serial) {
            self.stale += 1;
            return false;
        }
        let publication = self.pending_publication(key).unwrap();
        self.acknowledge_publication(key, publication, publication.domains)
    }
    /// Clear only outputs actually included in this successful receipt. A newer
    /// write to another domain is independent; a newer write to the same domain
    /// survives. This also permits multiple consumers to acknowledge subsets.
    pub fn acknowledge_publication(
        &mut self,
        key: &K,
        publication: Publication,
        accepted: Domains,
    ) -> bool {
        let Some(producer) = self.producers.get_mut(key) else {
            self.stale += 1;
            return false;
        };
        let requested = publication.domains.intersection(accepted);
        let mut cleared = false;
        let mut stale = requested.is_empty() || publication.serial > producer.serial;
        if !stale {
            for index in 0..6 {
                if !requested.contains_index(index) {
                    continue;
                }
                if producer.pending.contains_index(index)
                    && producer.versions[index] == publication.versions[index]
                {
                    producer.pending.0 &= !(1 << index);
                    cleared = true;
                } else {
                    stale = true;
                }
            }
        }
        if stale {
            self.stale += 1;
        }
        if cleared {
            self.acknowledged += 1;
        }
        cleared
    }
    pub fn remove(&mut self, key: &K) {
        self.producers.remove(key);
    }
    pub fn tracked_producers(&self) -> usize {
        self.producers.len()
    }
    pub fn stats(&self) -> [u64; 4] {
        [
            self.serial,
            self.producers
                .values()
                .filter(|p| !p.pending.is_empty())
                .count() as u64,
            self.acknowledged,
            self.stale,
        ]
    }
    pub(crate) fn baseline(&self, key: &K) -> DomainBaseline {
        match self.producers.get(key) {
            Some(producer) => DomainBaseline {
                versions: producer.versions,
                pending: producer.pending,
                existed: true,
            },
            None => DomainBaseline {
                versions: [0; 6],
                pending: Domains::NONE,
                existed: false,
            },
        }
    }
    /// Put unchanged content domains back to the versions captured before this
    /// frame's first producer edge. A domain that was already pending keeps that
    /// bit, so an unacknowledged GPU publication stays required. Domains that
    /// this frame introduced are cleared only when their sealed content matches
    /// the baseline. Transform, material and order are not passed here.
    pub(crate) fn retain_unchanged(
        &mut self,
        key: &K,
        baseline: DomainBaseline,
        unchanged: Domains,
    ) {
        if !baseline.existed || unchanged.is_empty() {
            return;
        }
        let Some(producer) = self.producers.get_mut(key) else {
            return;
        };
        for index in 0..6 {
            if !unchanged.contains_index(index) {
                continue;
            }
            producer.versions[index] = baseline.versions[index];
            if !baseline.pending.contains_index(index) {
                producer.pending.0 &= !(1 << index);
            }
        }
    }
}
#[derive(Clone, Copy)]
pub(crate) struct DomainBaseline {
    versions: [u64; 6],
    pending: Domains,
    existed: bool,
}

/// Per-view, per-GPU-generation preparation cursor. Successful upload preparation
/// may be reused after presentation fails; only ConsumerCursor tracks submission.
/// The source versions remain in the producer journal after acknowledgement, so
/// an unchanged output is never mistaken for the initial version after cleanup.
#[derive(Default)]
pub struct DomainCursor {
    prepared: Option<(u64, Token, [u64; 6])>,
}
impl DomainCursor {
    pub fn matches(
        &self,
        gpu_generation: u64,
        token: Token,
        publication: Option<Publication>,
    ) -> bool {
        self.prepared
            .is_some_and(|(generation, previous, versions)| {
                generation == gpu_generation
                    && previous == token
                    && publication.is_none_or(|publication| versions == publication.versions)
            })
    }
    pub fn required(
        &self,
        gpu_generation: u64,
        token: Token,
        publication: Option<Publication>,
    ) -> Domains {
        let Some((generation, previous, versions)) = self.prepared else {
            return Domains::ALL;
        };
        if generation != gpu_generation || previous.resource_generation != token.resource_generation
        {
            return Domains::ALL;
        }
        let Some(publication) = publication else {
            return if previous == token {
                Domains::NONE
            } else {
                Domains::ALL
            };
        };
        let mut required = Domains::NONE;
        for index in 0..6 {
            if versions[index] != publication.versions[index] {
                required.0 |= 1 << index;
            }
        }
        // A revision with no producer edge cannot establish fine-grained
        // coverage; retain full preparation instead of guessing a dependency.
        if required.is_empty() && previous != token {
            Domains::ALL
        } else {
            required
        }
    }
    /// Called after all required output preparation returned successfully. A
    /// partial failure never advances this cursor, even if some queue writes
    /// were already accepted by the existing per-buffer prefix cache.
    pub fn prepared(
        &mut self,
        gpu_generation: u64,
        token: Token,
        publication: Option<Publication>,
    ) {
        self.prepared = Some((
            gpu_generation,
            token,
            publication.map_or([0; 6], |p| p.versions),
        ));
    }
}
#[derive(Default)]
pub struct ConsumerCursor {
    prepared: Option<(u64, Token)>,
    submitted: Option<(u64, Token)>,
}
impl ConsumerCursor {
    pub fn prepared_token(&self, gpu_generation: u64) -> Option<Token> {
        self.prepared
            .filter(|(generation, _)| *generation == gpu_generation)
            .map(|(_, token)| token)
    }
    pub fn needs_submission(&self) -> bool {
        self.prepared != self.submitted
    }
    pub fn needs_prepare(&self, gpu_generation: u64, token: Token) -> bool {
        self.prepared != Some((gpu_generation, token))
    }
    pub fn prepared(&mut self, gpu_generation: u64, token: Token) {
        self.prepared = Some((gpu_generation, token));
    }
    pub fn submitted(&mut self, gpu_generation: u64, token: Token) -> bool {
        if self.prepared != Some((gpu_generation, token)) {
            return false;
        }
        self.submitted = self.prepared;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn token(revision: u64) -> Token {
        Token {
            revision,
            resource_generation: 3,
        }
    }
    #[test]
    fn a_later_producer_cannot_be_cleared_by_an_old_frame() {
        let mut queue = Journal::default();
        queue.mark(7);
        let old = queue.pending(&7).unwrap();
        queue.mark(7);
        assert!(!queue.acknowledge(&7, old));
        assert!(queue.acknowledge(&7, queue.pending(&7).unwrap()));
    }
    #[test]
    fn failed_frame_keeps_dirty_and_reuses_only_its_prepared_gpu_generation() {
        let mut queue = Journal::default();
        queue.mark(7);
        let mut cursor = ConsumerCursor::default();
        assert!(cursor.needs_prepare(1, token(4)));
        cursor.prepared(1, token(4));
        assert!(queue.pending(&7).is_some());
        assert!(!cursor.needs_prepare(1, token(4)));
        assert!(cursor.needs_prepare(2, token(4)));
        assert!(!cursor.submitted(2, token(4)));
    }
    #[test]
    fn consumer_and_view_cursors_are_independent() {
        let mut a = ConsumerCursor::default();
        let b = ConsumerCursor::default();
        a.prepared(2, token(8));
        assert!(!a.needs_prepare(2, token(8)));
        assert!(b.needs_prepare(2, token(8)));
        assert!(a.needs_prepare(2, token(9)));
        assert!(a.needs_prepare(
            2,
            Token {
                revision: 8,
                resource_generation: 4
            }
        ));
        assert!(a.submitted(2, token(8)));
    }
    #[test]
    fn independent_domain_receipts_never_clear_a_later_write() {
        let mut queue = Journal::default();
        queue.mark_domains(7, Domains::GEOMETRY | Domains::PALETTE);
        let old = queue.pending_publication(&7).unwrap();
        queue.mark_domains(7, Domains::PALETTE | Domains::TEXTURE);
        assert!(queue.acknowledge_publication(&7, old, Domains::GEOMETRY | Domains::PALETTE));
        let remaining = queue.pending_publication(&7).unwrap();
        assert_eq!(remaining.domains, Domains::PALETTE | Domains::TEXTURE);
        assert!(queue.acknowledge_publication(&7, remaining, Domains::TEXTURE));
        assert_eq!(
            queue.pending_publication(&7).unwrap().domains,
            Domains::PALETTE
        );
        assert!(!queue.acknowledge_publication(&7, old, Domains::PALETTE));
        let last = queue.pending_publication(&7).unwrap();
        assert!(queue.acknowledge_publication(&7, last, Domains::PALETTE));
        assert_eq!(queue.pending(&7), None);
        assert_eq!(queue.stats(), [2, 0, 3, 2]);
    }
    #[test]
    fn only_covered_outputs_can_be_acknowledged_and_empty_writes_are_noops() {
        let mut queue = Journal::default();
        queue.mark_domains(7, Domains::NONE);
        assert_eq!(queue.stats(), [0; 4]);
        queue.mark_domains(7, Domains::TRANSFORM);
        let ticket = queue.pending_publication(&7).unwrap();
        assert!(!queue.acknowledge_publication(&7, ticket, Domains::TEXTURE));
        assert_eq!(queue.pending_publication(&7), Some(ticket));
        assert!(queue.acknowledge_publication(&7, ticket, Domains::ALL));
        queue.mark_domains(7, Domains::MATERIAL);
        let next = queue.pending_publication(&7).unwrap();
        assert_eq!(next.versions[0], ticket.versions[0]);
        assert_ne!(next.versions[3], ticket.versions[3]);
    }
    #[test]
    fn domain_preparation_is_local_to_the_exact_view_resource_and_gpu() {
        let mut queue = Journal::default();
        queue.mark(7);
        let first = queue.pending_publication(&7).unwrap();
        let mut cursor = DomainCursor::default();
        assert_eq!(cursor.required(1, token(1), Some(first)), Domains::ALL);
        cursor.prepared(1, token(1), Some(first));
        assert_eq!(cursor.required(1, token(1), Some(first)), Domains::NONE);
        assert!(queue.pending(&7).is_some()); // preparation is not a receipt
        queue.acknowledge_publication(&7, first, Domains::ALL);
        queue.mark_domains(7, Domains::TRANSFORM);
        let camera = queue.pending_publication(&7).unwrap();
        assert_eq!(
            cursor.required(1, token(2), Some(camera)),
            Domains::TRANSFORM
        );
        // A failed preparation did not advance cursor. Repeating remains exact.
        assert_eq!(
            cursor.required(1, token(2), Some(camera)),
            Domains::TRANSFORM
        );
        cursor.prepared(1, token(2), Some(camera));
        assert_eq!(cursor.required(1, token(2), Some(camera)), Domains::NONE);
        assert_eq!(cursor.required(2, token(2), Some(camera)), Domains::ALL);
        assert_eq!(
            cursor.required(
                1,
                Token {
                    revision: 2,
                    resource_generation: 4
                },
                Some(camera)
            ),
            Domains::ALL
        );
        assert_eq!(
            DomainCursor::default().required(1, token(2), Some(camera)),
            Domains::ALL
        );
        // A compatibility writer without coverage requires full preparation.
        assert_eq!(cursor.required(1, token(3), None), Domains::ALL);
        assert_eq!(cursor.required(1, token(3), Some(camera)), Domains::ALL);
    }
    #[test]
    fn retirement_cannot_revive_old_publications() {
        let mut queue = Journal::default();
        queue.mark(7);
        let old = queue.pending_publication(&7).unwrap();
        queue.remove(&7);
        queue.mark_domains(7, Domains::GEOMETRY);
        let current = queue.pending_publication(&7).unwrap();
        assert!(!queue.acknowledge_publication(&7, old, Domains::ALL));
        assert_eq!(queue.pending_publication(&7), Some(current));
        assert!(queue.acknowledge_publication(&7, current, Domains::GEOMETRY));
        assert_eq!(queue.tracked_producers(), 1);
        queue.remove(&7);
        assert_eq!(queue.tracked_producers(), 0);
    }
    #[test]
    fn every_output_domain_has_an_independent_preparation_version() {
        let mut queue = Journal::default();
        let mut cursor = DomainCursor::default();
        queue.mark(7);
        let initial = queue.pending_publication(&7).unwrap();
        cursor.prepared(1, token(1), Some(initial));
        queue.acknowledge_publication(&7, initial, Domains::ALL);
        for (index, domain) in [
            Domains::TRANSFORM,
            Domains::GEOMETRY,
            Domains::PALETTE,
            Domains::MATERIAL,
            Domains::TEXTURE,
            Domains::ORDER,
        ]
        .into_iter()
        .enumerate()
        {
            queue.mark_domains(7, domain);
            let ticket = queue.pending_publication(&7).unwrap();
            let revision = token(index as u64 + 2);
            assert_eq!(cursor.required(1, revision, Some(ticket)), domain);
            cursor.prepared(1, revision, Some(ticket));
            assert!(queue.acknowledge_publication(&7, ticket, domain));
        }
    }
    #[test]
    fn a_new_writer_notification_does_not_publish_or_ack_partial_state() {
        let mut queue = Journal::default();
        let mut domain = DomainCursor::default();
        let mut consumer = ConsumerCursor::default();
        queue.mark(7);
        let first = queue.pending_publication(&7).unwrap();
        domain.prepared(1, token(1), Some(first));
        consumer.prepared(1, token(1));
        assert!(consumer.submitted(1, token(1)));
        queue.acknowledge_publication(&7, first, Domains::ALL);

        // The next callback has started writing, but has not successfully
        // published a new view Token. The old GPU packet remains renderable.
        queue.mark_domains(7, Domains::GEOMETRY);
        let pending = queue.pending_publication(&7).unwrap();
        assert!(!consumer.needs_prepare(1, token(1)));
        assert!(!domain.matches(1, token(1), Some(pending)));
        assert_eq!(queue.pending_publication(&7), Some(pending));

        // Only the explicit successful view publication permits a new prepare.
        assert!(consumer.needs_prepare(1, token(2)));
        assert_eq!(
            domain.required(1, token(2), Some(pending)),
            Domains::GEOMETRY
        );
        domain.prepared(1, token(2), Some(pending));
        consumer.prepared(1, token(2));
        assert!(domain.matches(1, token(2), Some(pending)));
        assert!(consumer.submitted(1, token(2)));
        assert!(queue.acknowledge_publication(&7, pending, Domains::ALL));
    }
    #[test]
    fn output_shapes_cover_growth_removal_and_each_possible_consumer_class() {
        let empty = OutputShape::default();
        assert_eq!(empty.covering(empty), Domains::UNIFORMS);
        for shape in [
            OutputShape {
                geometry: true,
                ..empty
            },
            OutputShape {
                palette: true,
                ..empty
            },
            OutputShape {
                texture: true,
                ..empty
            },
            OutputShape {
                geometry: true,
                palette: true,
                texture: true,
            },
        ] {
            assert_eq!(shape.covering(empty), shape.domains());
            assert_eq!(empty.covering(shape), shape.domains());
        }
        let mesh = OutputShape {
            geometry: true,
            ..empty
        };
        let paint = OutputShape {
            texture: true,
            ..empty
        };
        assert_eq!(
            paint.covering(mesh),
            Domains::UNIFORMS | Domains::GEOMETRY | Domains::TEXTURE
        );
        assert_eq!(paint.covering(paint), Domains::UNIFORMS | Domains::TEXTURE);
    }
    #[test]
    fn unchanged_content_domains_rewind_without_clearing_an_older_pending_write() {
        let mut queue = Journal::default();
        queue.mark(7);
        let initial = queue.pending_publication(&7).unwrap();
        let mut cursor = DomainCursor::default();
        cursor.prepared(1, token(1), Some(initial));
        queue.acknowledge_publication(&7, initial, Domains::ALL);
        let baseline = queue.baseline(&7);
        queue.mark(7);
        queue.retain_unchanged(
            &7,
            baseline,
            Domains::GEOMETRY | Domains::PALETTE | Domains::TEXTURE,
        );
        let ticket = queue.pending_publication(&7).unwrap();
        assert_eq!(ticket.domains, Domains::UNIFORMS);
        assert_eq!(
            cursor.required(1, token(2), Some(ticket)),
            Domains::UNIFORMS
        );
        cursor.prepared(1, token(2), Some(ticket));
        assert_eq!(cursor.required(1, token(3), Some(ticket)), Domains::ALL);

        queue.mark_domains(7, Domains::GEOMETRY);
        let pending = queue.baseline(&7);
        queue.mark(7);
        queue.retain_unchanged(&7, pending, Domains::GEOMETRY);
        let kept = queue.pending_publication(&7).unwrap();
        assert!(kept.domains.intersects(Domains::GEOMETRY));
        assert_eq!(kept.versions[1], pending.versions[1]);

        let mut fresh = Journal::default();
        let missing = fresh.baseline(&7);
        fresh.mark_domains(7, Domains::GEOMETRY);
        fresh.retain_unchanged(&7, missing, Domains::GEOMETRY);
        assert_eq!(
            fresh.pending_publication(&7).unwrap().domains,
            Domains::GEOMETRY
        );
    }
}
