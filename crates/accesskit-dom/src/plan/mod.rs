//! Planning: deciding what each AccessKit node becomes, before any DOM is touched.
//!
//! Everything here is pure, so role mapping, name resolution, label borrowing and region
//! demotion are unit-tested on the host.
//! The wasm-only `adapter` module then diffs each plan's signatures against what is mounted.

mod labels;
mod proxy;
mod signature;
#[cfg(test)]
mod tests;

use accesskit::{Node, NodeId, Point, TreeUpdate};
use rustc_hash::{FxHashMap, FxHashSet};

pub(crate) use self::proxy::Proxy;
use crate::Options;

/// AccessKit nodes keyed by their raw id, for walking the tree an update describes.
type NodesById<'a> = FxHashMap<u64, &'a Node>;

/// Where the canvas sits on the page and how many CSS pixels one tree coordinate covers.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Viewport {
    pub left_css_px: f64,
    pub top_css_px: f64,
    pub width_css_px: f64,
    pub height_css_px: f64,
    /// The canvas backing store's width, which tracks the device pixel ratio.
    pub backing_width_device_px: u32,
    pub backing_height_device_px: u32,
    /// CSS pixels per tree coordinate (an egui "point").
    pub css_px_per_point: f64,
}

/// One node's place in the projected tree.
pub(crate) struct Plan<'a> {
    pub node_id: u64,
    /// Nearest projected ancestor; `None` means the overlay itself.
    pub projected_parent: Option<u64>,
    /// Where the projected parent's box starts, in tree coordinates; `None` for the overlay.
    ///
    /// A container is placed relative to it.
    pub parent_origin: Option<Point>,
    /// Position of the node's painted layer among the layers present, 0 below them all.
    pub layer_rank: u32,
    pub node: &'a Node,
    pub proxy: Proxy<'a>,
}

/// What a node inherits from its ancestors: where it mounts, and the layer it is painted in.
#[derive(Clone, Copy)]
struct Ancestry {
    projected_parent: Option<u64>,
    parent_origin: Option<Point>,
    layer_rank: u32,
}

/// The [`Options`] the walk needs, resolved once per pass.
pub(crate) struct Policy {
    /// Rank of each node that roots a painted layer, counting from 1 at the back.
    pub layer_ranks: FxHashMap<u64, u32>,
    /// Area (in tree coordinates) at which a clickable node becomes a region.
    pub region_area_points: f64,
    /// Whether a control proxy is the browser's hit target; see [`Options::pointer_proxies`].
    pub pointer_proxies: bool,
}

/// Walks the tree the toolkit sent, deciding what each node becomes.
///
/// `layers` lists the nodes rooting each painted layer, back to front; see
/// [`crate::Adapter::update`].
/// The plans come out depth-first, in the toolkit's own child order.
pub(crate) fn plan_tree<'a>(
    update: &'a TreeUpdate,
    layers: &[NodeId],
    canvas_area_points: f64,
    options: &Options,
) -> Vec<Plan<'a>> {
    let nodes_by_id: NodesById<'a> = update.nodes.iter().map(|(id, node)| (id.0, node)).collect();
    let Some(root_id) = update.tree.as_ref().map(|tree| tree.root.0) else {
        return Vec::new();
    };
    let Some(root_node) = nodes_by_id.get(&root_id).copied() else {
        return Vec::new();
    };

    // Ranks count only the layers in this tree, so ones egui still remembers but no longer
    // shows take up no room.
    let layer_ranks = layers
        .iter()
        .filter(|layer| nodes_by_id.contains_key(&layer.0))
        .zip(1..)
        .map(|(layer, rank)| (layer.0, rank))
        .collect();
    let policy = Policy {
        layer_ranks,
        region_area_points: canvas_area_points * options.region_area_fraction,
        pointer_proxies: options.pointer_proxies,
    };
    let mut plans = Vec::with_capacity(update.nodes.len());
    let mut visited = FxHashSet::default();
    visited.insert(root_id);

    // The root stands for the overlay itself, so its children start at the top.
    let top = Ancestry {
        projected_parent: None,
        parent_origin: None,
        layer_rank: 0,
    };
    walk_children(
        root_node,
        top,
        &nodes_by_id,
        &mut visited,
        &policy,
        &mut plans,
    );

    labels::link_explicit_labels(&mut plans);
    labels::borrow_adjacent_labels(&mut plans, options.label_gap_points);
    plans
}

/// Plans every not-yet-visited child of `parent_node`, depth-first.
fn walk_children<'a>(
    parent_node: &'a Node,
    ancestry: Ancestry,
    nodes_by_id: &NodesById<'a>,
    visited: &mut FxHashSet<u64>,
    policy: &Policy,
    plans: &mut Vec<Plan<'a>>,
) {
    for child_id in parent_node.children() {
        let node_id = child_id.0;
        if !visited.insert(node_id) {
            continue;
        }
        let Some(node) = nodes_by_id.get(&node_id).copied() else {
            continue;
        };
        // The layer follows the toolkit's tree, wherever the proxies mount.
        let layer_rank = policy
            .layer_ranks
            .get(&node_id)
            .copied()
            .unwrap_or(ancestry.layer_rank);
        let mut children_ancestry = Ancestry {
            layer_rank,
            ..ancestry
        };
        if let Some(proxy) = Proxy::for_node(node, nodes_by_id, policy) {
            // Only a container holds its children; a popup the toolkit parents under the
            // button that opened it mounts beside that button instead of inside it.
            if proxy.is_container() {
                children_ancestry.projected_parent = Some(node_id);
                if let Some(bounds) = node.bounds() {
                    children_ancestry.parent_origin = Some(bounds.origin());
                }
            }
            plans.push(Plan {
                node_id,
                projected_parent: ancestry.projected_parent,
                parent_origin: ancestry.parent_origin,
                layer_rank,
                node,
                proxy,
            });
        }
        // An unprojected node's children are hoisted to the nearest projected ancestor.
        walk_children(node, children_ancestry, nodes_by_id, visited, policy, plans);
    }
}
