//! What assistive tools are told is in the window: an open menu above
//! what it covers.
//!
//! egui hangs a popup (a menu, a list of choices) under the button that
//! opened it in the accessibility tree, and AccessKit, asked what's at a
//! point, looks through a node's children last to first. So a menu lost
//! to anything built after its button: at a point on a row of the
//! toolbar's Update menu, where it hangs over the dock, the answer was the
//! dock's tab underneath. VoiceOver following the pointer read the wrong
//! thing, and a tool that presses "what's here" pressed it. (A click of
//! the mouse was never wrong: egui finds that by layer, itself.)
//!
//! So each open popup, and everything it hangs from up to the window, goes
//! to the end of its parent's children, the bottom popup first: the top
//! one is found first. Nothing changes parents, only the order among
//! siblings, and only while a popup is open.

use eframe::egui::{self, accesskit};
use std::collections::HashMap;

/// Add with [`egui::Context::add_plugin`]: from then on the tree is put
/// in order as each frame's is handed over.
pub struct PopupsOnTop;

impl egui::plugin::Plugin for PopupsOnTop {
    fn debug_name(&self) -> &'static str {
        "popups-on-top"
    }

    fn output_hook(&mut self, ctx: &egui::Context, output: &mut egui::FullOutput) {
        // (There's a tree only while something is reading it.)
        let Some(update) = output.platform_output.accesskit_update.as_mut() else {
            return;
        };
        // Popups are the areas in the foreground, bottom first. (An
        // area's own node is named for its layer.)
        let open: Vec<accesskit::NodeId> = ctx.memory(|m| {
            let showing = m.areas().visible_layer_ids();
            m.layer_ids()
                .filter(|l| l.order == egui::Order::Foreground && showing.contains(l))
                .map(|l| l.id.accesskit_id())
                .collect()
        });
        if !open.is_empty() {
            raise(&mut update.nodes, &open);
        }
    }
}

/// Each of `top` that's in `nodes`, and each node it hangs from, to the
/// end of its parent's children: in the order given, so the last of `top`
/// ends up last of all.
fn raise(nodes: &mut [(accesskit::NodeId, accesskit::Node)], top: &[accesskit::NodeId]) {
    let at: HashMap<accesskit::NodeId, usize> =
        nodes.iter().enumerate().map(|(i, (id, _))| (*id, i)).collect();
    if !top.iter().any(|id| at.contains_key(id)) {
        return;
    }
    let mut parent = HashMap::new();
    for (id, node) in nodes.iter() {
        for child in node.children() {
            parent.insert(*child, *id);
        }
    }
    for id in top.iter().filter(|id| at.contains_key(id)) {
        let mut child = *id;
        // (As many steps as there are nodes: a tree has no loops, and one
        // that's broken mustn't hang the window.)
        for _ in 0..nodes.len() {
            let Some(node) = parent.get(&child).and_then(|p| at.get(p)).map(|i| &mut nodes[*i]) else {
                break;
            };
            if node.1.children().last() != Some(&child) {
                let mut children: Vec<accesskit::NodeId> =
                    node.1.children().iter().copied().filter(|c| *c != child).collect();
                children.push(child);
                node.1.set_children(children);
            }
            child = node.0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use accesskit::{Node, NodeId, Role};

    fn tree(shape: &[(u64, &[u64])]) -> Vec<(NodeId, Node)> {
        shape
            .iter()
            .map(|(id, children)| {
                let mut node = Node::new(Role::GenericContainer);
                node.set_children(children.iter().map(|c| NodeId(*c)).collect::<Vec<_>>());
                (NodeId(*id), node)
            })
            .collect()
    }

    fn children(nodes: &[(NodeId, Node)], of: u64) -> Vec<u64> {
        let node = &nodes.iter().find(|(id, _)| *id == NodeId(of)).unwrap().1;
        node.children().iter().map(|c| c.0).collect()
    }

    #[test]
    fn a_popup_and_what_it_hangs_from_go_last_among_their_siblings() {
        // The window (1) holds a toolbar (2), a canvas (3) and a dock (4).
        // The toolbar has two buttons (5, 6); a menu (7) hangs from the
        // first, with a row (8). The dock has a tab (9).
        let mut nodes = tree(&[
            (1, &[2, 3, 4]),
            (2, &[5, 6]),
            (3, &[]),
            (4, &[9]),
            (5, &[7]),
            (6, &[]),
            (7, &[8]),
            (8, &[]),
            (9, &[]),
        ]);
        raise(&mut nodes, &[NodeId(7)]);
        assert_eq!(children(&nodes, 1), [3, 4, 2], "the toolbar, after what its menu covers");
        assert_eq!(children(&nodes, 2), [6, 5], "and the menu's button after its neighbour");
        assert_eq!(children(&nodes, 5), [7]);
        assert_eq!(children(&nodes, 4), [9], "nothing else moves");
    }

    #[test]
    fn the_top_popup_ends_up_last_and_one_thats_gone_is_passed_over() {
        // Two menus: one from the toolbar (2 > 5), one from the dock (3 > 6).
        let mut nodes = tree(&[(1, &[2, 3, 4]), (2, &[5]), (3, &[6]), (4, &[]), (5, &[]), (6, &[])]);
        raise(&mut nodes, &[NodeId(99), NodeId(6), NodeId(5)]);
        assert_eq!(children(&nodes, 1), [4, 3, 2]);
        // (And nothing to do is nothing done.)
        let before = nodes.clone();
        raise(&mut nodes, &[NodeId(99)]);
        assert_eq!(nodes, before);
    }

    /// What AccessKit says is at `point`: of a node's children the last
    /// first, and the node itself only when none of them is there.
    fn at<'a>(
        node: egui_kittest::kittest::AccessKitNode<'a>,
        point: (f64, f64),
    ) -> Option<egui_kittest::kittest::AccessKitNode<'a>> {
        if let Some(hit) = node.children().rev().find_map(|child| at(child, point)) {
            return Some(hit);
        }
        let named = node.label().is_some_and(|l| !l.is_empty());
        let r = node.bounding_box()?;
        (named && r.x0 <= point.0 && point.0 < r.x1 && r.y0 <= point.1 && point.1 < r.y1).then_some(node)
    }

    #[test]
    fn whats_at_a_row_of_the_update_menu_is_the_row_not_the_dock_under_it() {
        use crate::app::Studio;
        use crate::update::{Asset, Release, Status};
        use egui_kittest::Harness;
        use egui_kittest::kittest::{NodeT, Queryable};
        let mut h = Harness::builder()
            .with_size(egui::Vec2::new(1400.0, 1000.0))
            .build_ui_state(|ui, s: &mut Studio| s.frame(ui), Studio::with_file(None, None));
        h.ctx.add_plugin(PopupsOnTop);
        h.state_mut().updater.show(Status::Ready {
            release: Release {
                version: [99, 0, 0],
                notes: String::new(),
                page: String::new(),
                asset: Some(Asset {
                    name: "ZigZag-99.0.0.dmg".into(),
                    url: String::new(),
                    size: 1000,
                }),
                sums: Some(String::new()),
            },
            stage: std::path::PathBuf::from("/nowhere"),
        });
        h.run_steps(3);
        h.get_by_label("Update menu").click();
        h.run_steps(4);
        // Every row of it, where it hangs over the panels on the right.
        for row in ["What's New in 99.0.0…", "Manual Download", "Skip This Version"] {
            let r = h.get_by_label(row).accesskit_node().bounding_box().unwrap();
            let middle = ((r.x0 + r.x1) / 2.0, (r.y0 + r.y1) / 2.0);
            let hit = at(h.root().accesskit_node(), middle).and_then(|n| n.label());
            assert_eq!(hit.as_deref(), Some(row));
        }
    }
}
