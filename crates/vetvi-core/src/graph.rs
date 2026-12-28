//! Append-only lane layout. Each slot stores disjoint vertical spans, never a
//! cell for every row. Lookup for a viewport costs O(visible lanes * log spans).
use std::collections::{BTreeSet, HashMap};
pub const COLORS: usize = 12;
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Lane {
    pub slot: usize,
    pub color: usize,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    pub lane: Lane,
    pub incoming: bool,
    pub parents: Vec<Lane>,
}
struct Span {
    start: usize,
    end: usize,
    color: usize,
}
#[derive(Default)]
pub struct Graph {
    pub nodes: Vec<Node>,
    pub positions: HashMap<String, usize>,
    pub children: HashMap<String, Vec<usize>>,
    columns: Vec<Vec<Span>>,
    free: BTreeSet<usize>,
    pending: HashMap<String, Lane>,
    working: Option<WorkingLane>,
}

// A visual edge from the checkout above row zero. Never add a fake commit,
// parent or child to the history used by search, ranges and comparisons.
struct WorkingLane {
    base: String,
    join: usize,
}
impl Graph {
    pub fn with_working_base(base: &str) -> Self {
        Self {
            columns: vec![Vec::new()],
            working: Some(WorkingLane {
                base: base.to_owned(),
                join: usize::MAX,
            }),
            ..Self::default()
        }
    }

    pub fn working_base(&self) -> Option<&str> {
        self.working.as_ref().map(|edge| edge.base.as_str())
    }

    /// The dotted segment ends at HEAD or at the first real edge entering
    /// HEAD. From that junction down the line represents actual ancestry.
    pub fn working_join(&self) -> Option<usize> {
        self.working.as_ref().map(|edge| edge.join)
    }

    fn claim_working_lane(&mut self, id: &str, row: usize) -> Option<Lane> {
        let edge = self.working.as_mut()?;
        if edge.join != usize::MAX || edge.base != id {
            return None;
        }
        edge.join = row;
        Some(Lane { slot: 0, color: 0 })
    }

    pub fn width(&self) -> usize {
        self.columns.len()
    }
    fn allocate(&mut self, source: Option<Lane>) -> Lane {
        let near = source.map_or(0, |node| node.slot + 1);
        let slot = match (
            self.free.range(..near).next_back(),
            self.free.range(near..).next(),
        ) {
            (Some(&a), Some(&b)) if near - a <= b - near => a,
            (_, Some(&b)) => b,
            (Some(&a), _) => a,
            _ => {
                self.columns.push(Vec::new());
                self.columns.len() - 1
            }
        };
        self.free.remove(&slot);
        // The lane color follows its first-parent chain, including through merges.
        let color = (slot + (self.columns[slot].len() * 5)) % COLORS;
        let occupied = |i: usize, c| {
            // A node can still be visible after its incoming span ends.
            source.is_some_and(|node| node.slot == i && node.color == c)
                || i == 0 && c == 0 && self.working_join() == Some(usize::MAX)
                || self
                    .columns
                    .get(i)
                    .and_then(|v| v.last())
                    .is_some_and(|span| span.end == usize::MAX && span.color == c)
        };
        let color = (0..COLORS)
            .map(|i| (color + i) % COLORS)
            .find(|&c| !(slot > 0 && occupied(slot - 1, c) || occupied(slot + 1, c)))
            .unwrap_or(color);
        Lane { slot, color }
    }
    pub fn append(&mut self, oid: &str, parents: &[String]) {
        let row = self.nodes.len();
        self.positions.insert(oid.into(), row);
        let next = self.pending.remove(oid);
        let node = next
            .or_else(|| self.claim_working_lane(oid, row))
            .unwrap_or_else(|| self.allocate(None));
        if next.is_some() {
            self.columns[node.slot].last_mut().unwrap().end = row;
        }
        let mut lanes = Vec::with_capacity(parents.len());
        for (idx, parent) in parents.iter().enumerate() {
            self.children.entry(parent.clone()).or_default().push(row);
            let lane = if let Some(existing) = self.pending.get(parent) {
                *existing
            } else {
                let l = self.claim_working_lane(parent, row).unwrap_or_else(|| {
                    if idx == 0 {
                        node
                    } else {
                        self.allocate(Some(node))
                    }
                });
                self.columns[l.slot].push(Span {
                    start: row,
                    end: usize::MAX,
                    color: l.color,
                });
                self.pending.insert(parent.clone(), l);
                l
            };
            lanes.push(lane);
        }
        if !lanes.contains(&node) {
            self.free.insert(node.slot);
        }
        self.nodes.push(Node {
            lane: node,
            incoming: next.is_some(),
            parents: lanes,
        });
    }
    /// Full-height vertical lines passing this row, excluding its own node.
    pub fn passing(&self, row: usize, start: usize, count: usize) -> Vec<Lane> {
        let mut result = vec![];
        for (slot, spans) in self.columns.iter().enumerate().skip(start).take(count) {
            let i = spans.partition_point(|s| s.start < row);
            if i > 0 && spans[i - 1].end > row {
                result.push(Lane {
                    slot,
                    color: spans[i - 1].color,
                });
            }
        }
        result
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn generate(rows: &[&str]) -> Graph {
        let mut g = Graph::default();
        for r in rows {
            g.append(
                &r[..1],
                &r[1..].chars().map(|v| v.to_string()).collect::<Vec<_>>(),
            );
        }
        g
    }
    #[test]
    fn work_connects_to_an_older_tip_across_pages_without_a_synthetic_commit() {
        let mut graph = Graph::with_working_base("local");
        graph.append("remote", &["remote-2".into()]);
        graph.append("remote-2", &["base".into()]);
        assert_eq!(graph.working_join(), Some(usize::MAX));
        let first_page = graph.nodes.clone();
        graph.append("local", &["parent".into()]);
        graph.append("parent", &["base".into()]);
        graph.append("base", &[]);
        assert_eq!(graph.working_join(), Some(2));
        assert_eq!(graph.nodes[..2], first_page);
        assert_eq!(graph.nodes[0].lane.slot, 1);
        assert_eq!(graph.nodes[2].lane.slot, 0);
        assert_eq!(graph.nodes[2].lane, graph.nodes[3].lane);
        assert_eq!(graph.passing(2, 0, 2), [graph.nodes[0].lane]);
        assert!(!graph.children.contains_key("local"));
        assert_eq!(graph.positions["local"], 2);
        assert_eq!(graph.width(), 2);
    }
    #[test]
    fn a_real_child_of_head_joins_the_working_lane_only_once() {
        let mut graph = Graph::with_working_base("head");
        graph.append("child", &["head".into()]);
        graph.append("parallel", &["head".into()]);
        graph.append("head", &["root".into()]);
        graph.append("root", &[]);
        assert_eq!(graph.working_join(), Some(0));
        assert_eq!(graph.children["head"], [0, 1]);
        let head = graph.nodes[2].lane;
        assert_eq!(head.slot, 0);
        assert_eq!(graph.nodes[0].parents, [head]);
        assert_eq!(graph.nodes[1].parents, [head]);
        assert_eq!(graph.passing(1, 0, 2), [head]);
        assert_eq!(graph.nodes[3].lane, head);
    }
    #[test]
    fn merging_and_slot_reuse() {
        let g = generate(&["abc", "bd", "cd", "d", "e"]);
        assert_eq!(g.width(), 2);
        assert_eq!(g.passing(1, 0, 9), vec![g.nodes[2].lane]);
        assert_eq!(g.passing(2, 0, 9), vec![g.nodes[3].lane]);
        assert_eq!(g.nodes[2].parents[0], g.nodes[3].lane);
        assert_eq!(g.children["d"], [1, 2]);
        assert!(g.passing(4, 0, 9).is_empty());
    }
    #[test]
    fn octopus_and_page_boundaries() {
        let input = ["abcde", "bfg", "cgf", "dh", "eh", "fi", "gi", "hi", "i"];
        let g = generate(&input);
        for cut in 1..=input.len() {
            let h = generate(&input[..cut]);
            assert_eq!(h.nodes, g.nodes[..cut]);
            for (i, r) in input[..cut].iter().enumerate() {
                assert_eq!(h.passing(i, 0, 9), g.passing(i, 0, 9));
                for (p, c) in r[1..].chars().enumerate() {
                    let dest = g.positions[&c.to_string()];
                    assert_eq!(g.nodes[i].parents[p], g.nodes[dest].lane);
                }
            }
        }
    }
    #[test]
    fn very_wide_history() {
        let mut g = Graph::default();
        let roots: Vec<_> = (0..521).map(|v| v.to_string()).collect();
        g.append("merge", &roots);
        for root in &roots {
            g.append(root, &[]);
        }
        assert_eq!(g.width(), 521);
        assert_eq!(g.passing(1, 300, 6).len(), 6);
        assert_eq!(g.nodes[521].lane.slot, 520);
        assert_eq!(g.columns.iter().map(Vec::len).sum::<usize>(), 521);
    }
}
