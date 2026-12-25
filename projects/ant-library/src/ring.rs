//! A consistent-hash ring of nodes: where an id, like a chunk's or a backup's key, is placed. Each
//! node is a point on the ring at the hash of its id, and an id is placed on the nodes that follow
//! its own hash, so a node joining or leaving moves only the ids next to it.

use std::{
    fmt::Debug,
    hash::{Hash, Hasher},
};

use hashring::HashRing;

/// A node on the ring, at the hash of its `ring_id`.
pub trait RingNode: Clone + Debug {
    fn ring_id(&self) -> &str;
}

/// A node's point on the ring: the hash of its id, never of the rest of it.
#[derive(Clone, Debug)]
struct Point<N>(N);

impl<N: RingNode> Hash for Point<N> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.ring_id().hash(state);
    }
}

pub struct Ring<N: RingNode> {
    ring: HashRing<Point<N>>,
    nodes: Vec<N>,
}

impl<N: RingNode> Clone for Ring<N> {
    fn clone(&self) -> Self {
        Ring::new(self.nodes.clone())
    }
}

impl<N: RingNode> Ring<N> {
    pub fn new(nodes: impl IntoIterator<Item = N>) -> Self {
        let nodes: Vec<N> = nodes.into_iter().collect();
        let mut ring = HashRing::new();
        ring.batch_add(nodes.iter().cloned().map(Point).collect());
        Ring { ring, nodes }
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    pub fn nodes(&self) -> &[N] {
        &self.nodes
    }

    /// The node whose id is `ring_id`, if it's on the ring.
    pub fn node(&self, ring_id: &str) -> Option<&N> {
        self.nodes.iter().find(|n| n.ring_id() == ring_id)
    }

    /// Every node, in the order `id` is placed on them: the first is its first placement.
    pub fn order(&self, id: &str) -> Vec<N> {
        let mut order: Vec<N> = vec![];
        for Point(node) in self
            .ring
            .get_with_replicas(&id, self.len().saturating_sub(1))
            .unwrap_or_default()
        {
            if !order.iter().any(|n| n.ring_id() == node.ring_id()) {
                order.push(node);
            }
        }
        order
    }

    /// The first `n` nodes `id` is placed on, or None if the ring has fewer.
    pub fn place(&self, id: &str, n: usize) -> Option<Vec<N>> {
        let order = self.order(id);
        (order.len() >= n).then(|| order.into_iter().take(n).collect())
    }
}

#[cfg(test)]
mod test {
    use std::hash::{Hash, Hasher};

    use hashring::HashRing;

    use super::{Ring, RingNode};

    #[derive(Clone, Debug, PartialEq)]
    struct Node(String);

    impl RingNode for Node {
        fn ring_id(&self) -> &str {
            &self.0
        }
    }

    fn ring(ids: &[&str]) -> Ring<Node> {
        Ring::new(ids.iter().map(|id| Node(id.to_string())))
    }

    /// ant-archive placed every chunk with a `hashring::HashRing` of nodes hashed by their id as a
    /// String: the ring places ids where it did, so no stored chunk moves.
    #[test]
    fn ids_are_placed_where_a_ring_of_string_ids_placed_them() {
        #[derive(Clone, Debug)]
        struct Before(String);
        impl Hash for Before {
            fn hash<H: Hasher>(&self, state: &mut H) {
                self.0.hash(state);
            }
        }
        let ids = ["node-a", "node-b", "node-c", "node-d", "node-e"];
        let mut before = HashRing::new();
        for id in ids {
            before.add(Before(id.to_string()));
        }
        let after = ring(&ids);

        for chunk in ["chunk-1", "chunk-2", "some/backup/key", ""] {
            let expected: Vec<String> = before
                .get_with_replicas(&chunk, ids.len() - 1)
                .unwrap()
                .into_iter()
                .map(|n| n.0)
                .collect();
            let order: Vec<String> = after.order(chunk).into_iter().map(|n| n.0).collect();
            assert_eq!(order, expected, "{chunk}");
        }
    }

    #[test]
    fn an_id_is_placed_on_distinct_nodes() {
        let ring = ring(&["a", "b", "c", "d"]);

        let placed = ring.place("key", 3).unwrap();

        assert_eq!(placed.len(), 3);
        for node in &placed {
            assert_eq!(placed.iter().filter(|n| *n == node).count(), 1);
        }
        assert_eq!(placed, ring.order("key")[..3]);
    }

    #[test]
    fn placing_on_more_nodes_than_the_ring_has_places_nowhere() {
        assert_eq!(ring(&["a", "b"]).place("key", 3), None);
        assert_eq!(ring(&[]).place("key", 1), None);
    }

    /// A node leaving moves only the ids placed on it.
    #[test]
    fn a_node_leaving_keeps_the_others_placements_in_order() {
        let all = ring(&["a", "b", "c", "d"]);
        let without_b = ring(&["a", "c", "d"]);

        for id in ["1", "2", "3", "4", "5"] {
            let kept: Vec<Node> = all.order(id).into_iter().filter(|n| n.0 != "b").collect();
            assert_eq!(without_b.order(id), kept, "{id}");
        }
    }

    #[test]
    fn a_node_is_found_by_its_id_only() {
        let ring = ring(&["a", "b"]);

        assert_eq!(ring.node("b"), Some(&Node("b".to_string())));
        assert_eq!(ring.node("c"), None);
    }
}
