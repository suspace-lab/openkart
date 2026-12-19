//! Ordered navigation readback from the retained layout owner.
use bevy_ecs::world::World;

pub(super) fn run(
    world: &World,
    owner: u32,
    values: &[f64],
    input: &[u8],
) -> Result<Vec<u8>, String> {
    if values != [0.] || !input.is_empty() {
        return Err("Invalid UI navigation geometry request".into());
    }
    let tree = crate::tree::get(world, owner)?;
    let mut out = Vec::with_capacity(tree.layouts.len() * 6 * 8);
    for layout in &tree.layouts {
        // Preserve the scalar path's exact order: display, horizontal placement,
        // then clip intersection. ui_tree::hit deliberately uses a different
        // order; reusing its hit rectangle would change fractional rounding.
        let mut rect = layout
            .projection
            .map_or(layout.rect, |p| p.display(layout.rect));
        rect.x += layout.horizontal;
        if let Some(clip) = layout.clip {
            let mut clip = layout.projection.map_or(clip, |p| p.display(clip));
            clip.x += layout.horizontal;
            rect = rect.intersect(clip);
        }
        for value in [
            layout.node as f64,
            rect.x,
            rect.y,
            rect.w,
            rect.h,
            layout.projection.map_or(1., |p| p.sx),
        ] {
            out.extend_from_slice(&value.to_le_bytes());
        }
    }
    Ok(out)
}

// Read every layout row in its authored order and let the host resolve live
// callbacks and pager state. Caching target-only rows would require callback
// and pager invalidation, duplicate target kinds, missing or hidden nodes,
// mixed owners and signed-zero/fractional clip behavior to remain identical.
