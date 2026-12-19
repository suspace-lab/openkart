//! Typed, borrowed views of authored geometry. Word layout lives here for the
//! legacy upload protocol and remains contiguous in shared course storage.
use super::{Geometry, V};

pub(super) const SECTION_WORDS: usize = 8;
pub(super) const FRAME_WORDS: usize = 9;
pub(super) const GATE_WORDS: usize = 22;
pub(super) const EDGE_WORDS: usize = 2;

#[derive(Clone, Copy)]
pub(super) struct Section<'a>(&'a [f64; SECTION_WORDS]);

impl Section<'_> {
    pub fn length(self) -> f64 {
        self.0[0]
    }
    pub fn frame_start(self) -> usize {
        self.0[1] as usize
    }
    pub fn frame_count(self) -> usize {
        self.0[2] as usize
    }
    pub fn outgoing_start(self) -> usize {
        self.0[3] as usize
    }
    pub fn outgoing_count(self) -> usize {
        self.0[4] as usize
    }
    pub fn incoming_start(self) -> usize {
        self.0[5] as usize
    }
    pub fn incoming_count(self) -> usize {
        self.0[6] as usize
    }
    pub fn encoded_surface(self) -> f64 {
        self.0[7]
    }
    pub fn raw_frame_count(self) -> f64 {
        self.0[2]
    }
    pub fn raw_outgoing_count(self) -> f64 {
        self.0[4]
    }
    pub fn raw_incoming_count(self) -> f64 {
        self.0[6]
    }
    pub fn encoded_outgoing(self) -> std::ops::Range<usize> {
        self.outgoing_start()..(self.0[3] + self.0[4]) as usize
    }
    pub fn outgoing(self) -> std::ops::Range<usize> {
        self.outgoing_start()..self.outgoing_start() + self.outgoing_count()
    }
    pub fn incoming(self) -> std::ops::Range<usize> {
        self.incoming_start()..self.incoming_start() + self.incoming_count()
    }
}

#[derive(Clone, Copy)]
pub(super) struct Frame<'a>(&'a [f64; FRAME_WORDS]);

impl Frame<'_> {
    pub fn position(self) -> V {
        super::v(self.0, 0)
    }
    pub fn forward(self) -> V {
        super::v(self.0, 3)
    }
    pub fn up(self) -> V {
        super::v(self.0, 6)
    }
    pub fn axes(self) -> [V; 3] {
        [self.position(), self.forward(), self.up()]
    }
    #[cfg(feature = "app-world")]
    pub fn wire(self) -> [f64; FRAME_WORDS] {
        *self.0
    }
}

#[derive(Clone, Copy)]
pub(super) struct Gate<'a>(&'a [f64; GATE_WORDS]);

impl Gate<'_> {
    pub fn forward(self) -> V {
        super::v(self.0, 18)
    }
    pub fn lap_trigger(self) -> f64 {
        self.0[21]
    }
}

impl<'a> Gate<'a> {
    pub fn triangles(self) -> [&'a [f64]; 2] {
        [&self.0[..9], &self.0[9..18]]
    }
    #[cfg(feature = "app-world")]
    pub fn vertices(self) -> impl Iterator<Item = &'a [f64]> {
        self.0[..18].chunks_exact(3)
    }
}

#[derive(Clone, Copy)]
pub(super) struct Edge<'a>(&'a [u32; EDGE_WORDS]);

impl Edge<'_> {
    pub fn destination(self) -> usize {
        self.0[0] as usize
    }
    pub fn gate(self) -> usize {
        self.0[1] as usize
    }
}

impl Geometry {
    pub(super) fn sections(&self) -> impl Iterator<Item = Section<'_>> {
        self.sections
            .as_chunks::<SECTION_WORDS>()
            .0
            .iter()
            .map(Section)
    }
    pub(super) fn section_count(&self) -> usize {
        self.sections.len() / SECTION_WORDS
    }
    pub(super) fn get_section(&self, id: usize) -> Option<Section<'_>> {
        self.sections
            .as_chunks::<SECTION_WORDS>()
            .0
            .get(id)
            .map(Section)
    }
    pub(super) fn section(&self, id: usize) -> Section<'_> {
        Section(&self.sections.as_chunks::<SECTION_WORDS>().0[id])
    }
    pub(super) fn frame(&self, id: usize) -> Frame<'_> {
        Frame(&self.frames.as_chunks::<FRAME_WORDS>().0[id])
    }
    #[cfg(feature = "app-world")]
    pub(super) fn get_frame(&self, id: usize) -> Option<Frame<'_>> {
        self.frames.as_chunks::<FRAME_WORDS>().0.get(id).map(Frame)
    }
    pub(super) fn gate_count(&self) -> usize {
        self.gates.len() / GATE_WORDS
    }
    pub(super) fn gate(&self, id: usize) -> Gate<'_> {
        Gate(&self.gates.as_chunks::<GATE_WORDS>().0[id])
    }
    #[cfg(feature = "app-world")]
    pub(super) fn get_gate(&self, id: usize) -> Option<Gate<'_>> {
        self.gates.as_chunks::<GATE_WORDS>().0.get(id).map(Gate)
    }
    pub(super) fn edge(&self, id: usize) -> Edge<'_> {
        Edge(&self.edges.as_chunks::<EDGE_WORDS>().0[id])
    }
    #[cfg(feature = "app-world")]
    pub(super) fn get_edge(&self, id: usize) -> Option<Edge<'_>> {
        self.edges.as_chunks::<EDGE_WORDS>().0.get(id).map(Edge)
    }
}
