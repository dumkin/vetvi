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
}
impl Graph {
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
        let color=(0..COLORS).map(|i|(color+i)%COLORS).find(|&c|{
     [slot.checked_sub(1),slot.checked_add(1)].into_iter().flatten().all(|i|
       // The current node stays visible even when its vertical span has
       // ended and its first parent already lives in another column.
       source.is_none_or(|node|node.slot!=i||node.color!=c) &&
       self.columns.get(i).and_then(|v|v.last()).is_none_or(|span|span.end!=usize::MAX||span.color!=c))
   }).unwrap_or(color);
        Lane { slot, color }
    }
    pub fn append(&mut self, oid: &str, parents: &[String]) {
        let row = self.nodes.len();
        self.positions.insert(oid.into(), row);
        let next = self.pending.remove(oid);
        let node = next.unwrap_or_else(|| self.allocate(None));
        if next.is_some() {
            self.columns[node.slot].last_mut().unwrap().end = row;
        }
        let mut lanes = Vec::with_capacity(parents.len());
        for (idx, parent) in parents.iter().enumerate() {
            self.children.entry(parent.clone()).or_default().push(row);
            let lane = if let Some(existing) = self.pending.get(parent) {
                *existing
            } else {
                let l = if idx == 0 {
                    node
                } else {
                    self.allocate(Some(node))
                };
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
