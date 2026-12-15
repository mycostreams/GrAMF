//! Hand-annotated hyperedges: one hypha-level unit each (a "way"), a chain of edges that one
//! hypha follows straight through junctions. Each edge belongs to at most one of them; a
//! branch starts on its parent and records it.

use super::Annotations;
use std::collections::{BTreeMap, HashMap};

/// Hand-annotated hyperedges get ids from here up, per annotation file.
pub const MANUAL_HYPEREDGE_ID_START: i64 = 1;

/// One hand-annotated hyperedge, ordered from its base to its tip.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ManualHyperedge {
    pub name: String,
    /// Node ids along the hypha, base first; `nodes.len() == edges.len() + 1` once it has an edge.
    pub nodes: Vec<i64>,
    /// The edge between `nodes[i]` and `nodes[i + 1]`: a pipeline `edge_id`, or an added edge's id.
    pub edges: Vec<i64>,
    /// The hyperedge this one branches off, and the node where it does.
    pub parent: Option<i64>,
    pub branch_node: Option<i64>,
}

impl ManualHyperedge {
    pub fn starting_at(node: i64) -> Self {
        Self { nodes: vec![node], ..Default::default() }
    }

    pub fn base(&self) -> Option<i64> {
        self.nodes.first().copied()
    }

    pub fn tip(&self) -> Option<i64> {
        self.nodes.last().copied()
    }

    /// `nodes` strictly between base and tip.
    pub fn interior(&self) -> &[i64] {
        match self.nodes.len() {
            0..=2 => &[],
            n => &self.nodes[1..n - 1],
        }
    }

    /// Appends a routed piece that starts at the tip: `nodes` (first = tip) and its edges.
    pub fn extended(&self, nodes: &[i64], edges: &[i64]) -> Self {
        let mut h = self.clone();
        h.nodes.extend(nodes.iter().skip(1));
        h.edges.extend(edges);
        h
    }

    /// Without its last edge (a single node stays).
    pub fn without_last_step(&self) -> Self {
        let mut h = self.clone();
        if h.edges.pop().is_some() {
            h.nodes.pop();
        }
        h
    }

    /// Base and tip swapped.
    pub fn reversed(&self) -> Self {
        let mut h = self.clone();
        h.nodes.reverse();
        h.edges.reverse();
        h
    }

    /// Split at interior node `node`: (base .. node, node .. tip); `None` when `node` is not interior.
    pub fn split_at(&self, node: i64) -> Option<(Self, Self)> {
        let i = self.interior().iter().position(|&n| n == node)? + 1;
        let first = Self { nodes: self.nodes[..=i].to_vec(), edges: self.edges[..i].to_vec(), ..self.clone() };
        let second = Self { name: String::new(), nodes: self.nodes[i..].to_vec(), edges: self.edges[i..].to_vec(), parent: None, branch_node: None };
        Some((first, second))
    }

    /// `other` appended at this one's tip, turned around when its tip is the meeting node;
    /// `None` when neither of its ends is this tip.
    pub fn joined(&self, other: &Self) -> Option<Self> {
        let tip = self.tip()?;
        let other = if other.base() == Some(tip) {
            other.clone()
        } else if other.tip() == Some(tip) {
            other.reversed()
        } else {
            return None;
        };
        Some(self.extended(&other.nodes, &other.edges))
    }
}

impl Annotations {
    pub fn next_hyperedge_id(&self) -> i64 {
        self.hyperedges.keys().map(|id| id + 1).max().unwrap_or(MANUAL_HYPEREDGE_ID_START)
    }

    /// Edge id (pipeline or added) -> the hand-annotated hyperedge it belongs to.
    pub fn hyperedge_owner(&self) -> HashMap<i64, i64> {
        self.hyperedges.iter().flat_map(|(&h, x)| x.edges.iter().map(move |&e| (e, h))).collect()
    }

    /// The hyperedge that passes through `node` (not at an end), the parent for a branch
    /// started there.
    pub fn hyperedge_through(&self, node: i64) -> Option<i64> {
        self.hyperedges.iter().find(|(_, h)| h.interior().contains(&node)).map(|(&id, _)| id)
    }
}

/// The changes that split hyperedge `id` at `node` into `id` (base part) and a new one (tip
/// part); branches whose branch node lies on the tip part move to the new one.
pub fn split_changes(hyperedges: &BTreeMap<i64, ManualHyperedge>, id: i64, node: i64, new_id: i64) -> Option<Vec<(i64, Option<ManualHyperedge>)>> {
    let (first, second) = hyperedges.get(&id)?.split_at(node)?;
    let on_second: Vec<i64> = second.nodes[1..].to_vec();
    let mut out = vec![(id, Some(first)), (new_id, Some(second))];
    for (&c, child) in hyperedges.iter().filter(|(_, c)| c.parent == Some(id)) {
        if child.branch_node.is_some_and(|b| on_second.contains(&b)) {
            out.push((c, Some(ManualHyperedge { parent: Some(new_id), ..child.clone() })));
        }
    }
    Some(out)
}

/// The changes that append hyperedge `other` to `id`'s tip and remove `other`; its branches
/// move to `id`.
pub fn join_changes(hyperedges: &BTreeMap<i64, ManualHyperedge>, id: i64, other: i64) -> Option<Vec<(i64, Option<ManualHyperedge>)>> {
    if id == other {
        return None;
    }
    let mut joined = hyperedges.get(&id)?.joined(hyperedges.get(&other)?)?;
    if joined.parent == Some(other) {
        (joined.parent, joined.branch_node) = (None, None);
    }
    let mut out = vec![(id, Some(joined)), (other, None)];
    for (&c, child) in hyperedges.iter().filter(|(c, x)| **c != id && x.parent == Some(other)) {
        out.push((c, Some(ManualHyperedge { parent: Some(id), ..child.clone() })));
    }
    Some(out)
}

/// The changes that delete hyperedge `id`; its branches lose their parent.
pub fn delete_changes(hyperedges: &BTreeMap<i64, ManualHyperedge>, id: i64) -> Vec<(i64, Option<ManualHyperedge>)> {
    let mut out = vec![(id, None)];
    for (&c, child) in hyperedges.iter().filter(|(_, c)| c.parent == Some(id)) {
        out.push((c, Some(ManualHyperedge { parent: None, branch_node: None, ..child.clone() })));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(nodes: &[i64], edges: &[i64]) -> ManualHyperedge {
        ManualHyperedge { nodes: nodes.to_vec(), edges: edges.to_vec(), ..Default::default() }
    }

    #[test]
    fn extend_trim_reverse() {
        let a = ManualHyperedge::starting_at(1).extended(&[1, 2, 3], &[10, 11]);
        assert_eq!(a, h(&[1, 2, 3], &[10, 11]));
        assert_eq!(a.interior(), [2]);
        assert_eq!(a.without_last_step(), h(&[1, 2], &[10]));
        assert_eq!(h(&[1], &[]).without_last_step(), h(&[1], &[]));
        assert_eq!(a.reversed(), h(&[3, 2, 1], &[11, 10]));
    }

    #[test]
    fn split_and_join_keep_branches_attached() {
        let mut all = BTreeMap::new();
        all.insert(1, h(&[1, 2, 3, 4], &[10, 11, 12]));
        all.insert(2, ManualHyperedge { parent: Some(1), branch_node: Some(3), ..h(&[3, 7], &[20]) });
        all.insert(3, ManualHyperedge { parent: Some(1), branch_node: Some(2), ..h(&[2, 8], &[21]) });
        let changes = split_changes(&all, 1, 3, 9).unwrap();
        assert_eq!(changes[0], (1, Some(h(&[1, 2, 3], &[10, 11]))));
        assert_eq!(changes[1], (9, Some(h(&[3, 4], &[12]))));
        // the branch at node 3 is on both parts' shared node: it stays with the base part
        assert_eq!(changes.len(), 2);
        assert!(split_changes(&all, 1, 1, 9).is_none(), "an end is not a split point");

        for (id, x) in changes {
            match x {
                Some(x) => all.insert(id, x),
                None => all.remove(&id),
            };
        }
        // tip-to-tip joins turn the other one around
        let joined = join_changes(&all, 1, 9).unwrap();
        assert_eq!(joined[0], (1, Some(h(&[1, 2, 3, 4], &[10, 11, 12]))));
        assert_eq!(joined[1], (9, None));
        let back = h(&[4, 3], &[12]);
        assert_eq!(h(&[1, 2, 3], &[10, 11]).joined(&back).unwrap().nodes, [1, 2, 3, 4]);
        assert_eq!(h(&[1, 2, 4], &[10, 11]).joined(&back).unwrap().nodes, [1, 2, 4, 3]);
        assert!(h(&[1, 2], &[10]).joined(&back).is_none());

        // joining a branch onto its own parent does not leave it pointing at itself
        let mut fam = BTreeMap::new();
        fam.insert(1, h(&[1, 2, 3], &[10, 11]));
        fam.insert(2, ManualHyperedge { parent: Some(1), branch_node: Some(3), ..h(&[5, 3], &[20]) });
        let changes = join_changes(&fam, 2, 1).unwrap();
        assert_eq!(changes.len(), 2);
        assert_eq!(changes[0].1.as_ref().unwrap().parent, None);

        let del = delete_changes(&all, 1);
        assert_eq!(del.len(), 3);
        assert!(del[1..].iter().all(|(_, c)| c.as_ref().unwrap().parent.is_none()));
    }

    #[test]
    fn owner_and_parent_lookup() {
        let mut a = Annotations::new("simon", "fp");
        a.hyperedges.insert(1, h(&[1, 2, 3], &[10, 1_000_000]));
        assert_eq!(a.hyperedge_owner()[&1_000_000], 1);
        assert_eq!(a.hyperedge_through(2), Some(1));
        assert_eq!(a.hyperedge_through(3), None);
        assert_eq!(a.next_hyperedge_id(), 2);
    }
}
