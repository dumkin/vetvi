//! GR-05 / GR-09. Inputs use row numbers as independent commit identities.
//! The oracle tracks pending OIDs and ordered edges, never the layout's spans.
use gitik_core::graph::{COLORS, Graph, Lane};
use std::collections::{BTreeMap, BTreeSet, HashMap};

type Dag = Vec<Vec<usize>>;

fn id(row: usize) -> String {
    format!("{:040x}", row + 1)
}

fn append(graph: &mut Graph, parents: &[usize]) {
    graph.append(
        &id(graph.nodes.len()),
        &parents.iter().map(|&p| id(p)).collect::<Vec<_>>(),
    );
}

fn ordered(pending: &BTreeMap<usize, Lane>) -> Vec<Lane> {
    let mut result: Vec<_> = pending.values().copied().collect();
    result.sort_unstable_by_key(|lane| lane.slot);
    result
}

fn verify_window(graph: &Graph, row: usize, expected: &[Lane]) {
    assert_eq!(graph.passing(row, 0, graph.width()), expected, "row {row}");
    let left = (row * 17 + 3) % (graph.width() + 2);
    let count = row % 13;
    let visible: Vec<_> = expected
        .iter()
        .copied()
        .filter(|lane| (left..left + count).contains(&lane.slot))
        .collect();
    assert_eq!(
        graph.passing(row, left, count),
        visible,
        "row {row}, left {left}"
    );
    assert!(graph.passing(row, graph.width(), 20).is_empty());
}

fn verify(dag: &Dag) -> Graph {
    let mut graph = Graph::default();
    let mut pending = BTreeMap::<usize, Lane>::new();
    let mut children = HashMap::<String, Vec<usize>>::new();
    let mut crossings = Vec::new();
    let mut peak = 0;
    for (row, parents) in dag.iter().enumerate() {
        let incoming = pending.remove(&row);
        let through = ordered(&pending);
        append(&mut graph, parents);
        let node = &graph.nodes[row];
        assert_eq!(graph.positions[&id(row)], row);
        assert_eq!(node.incoming, incoming.is_some());
        assert_eq!(node.parents.len(), parents.len());
        assert!(node.lane.color < COLORS);
        if let Some(reserved) = incoming {
            assert_eq!(node.lane, reserved, "slot or color moved at row {row}");
        }
        verify_window(&graph, row, &through);
        let mut occupied: BTreeSet<_> = through.iter().map(|lane| lane.slot).collect();
        assert_eq!(occupied.len(), through.len());
        assert!(
            occupied.insert(node.lane.slot),
            "node overlaps a passing lane at {row}"
        );
        for (ordinal, &parent) in parents.iter().enumerate() {
            assert!(parent > row);
            children.entry(id(parent)).or_default().push(row);
            let edge = node.parents[ordinal];
            assert!(edge.color < COLORS);
            if let Some(&reserved) = pending.get(&parent) {
                assert_eq!(edge, reserved, "duplicate reservation for parent {parent}");
            } else {
                if ordinal == 0 {
                    assert_eq!(edge, node.lane, "lost first-parent continuity at {row}");
                } else {
                    assert!(occupied.insert(edge.slot), "slot reused too early at {row}");
                }
                pending.insert(parent, edge);
            }
        }
        peak = peak.max(occupied.len());
        assert_eq!(graph.width(), peak, "unnecessary extra slot at row {row}");
        let mut on_row = ordered(&pending);
        if !on_row.contains(&node.lane) {
            on_row.push(node.lane);
            on_row.sort_unstable_by_key(|lane| lane.slot);
        }
        for pair in on_row.windows(2) {
            assert_ne!(pair[0].slot, pair[1].slot);
            if pair[0].slot + 1 == pair[1].slot {
                assert_ne!(
                    pair[0].color, pair[1].color,
                    "adjacent active colors at {row}"
                );
            }
        }
        crossings.push(through);
    }
    assert!(pending.is_empty());
    assert_eq!(graph.children, children);
    assert_eq!(graph.positions.len(), dag.len());
    // Every earlier cut must still have exactly its original crossing lines,
    // including after its then-unresolved parents have arrived and slots reused.
    for (row, parents) in dag.iter().enumerate() {
        verify_window(&graph, row, &crossings[row]);
        for (ordinal, &parent) in parents.iter().enumerate() {
            assert_eq!(graph.nodes[row].parents[ordinal], graph.nodes[parent].lane);
        }
    }
    graph
}

fn check_cuts(dag: &Dag, expected: &Graph, steps: &[usize]) {
    let mut replay = Graph::default();
    for &step in steps.iter().cycle() {
        let start = replay.nodes.len();
        let cut = (start + step).min(dag.len());
        for parents in &dag[start..cut] {
            append(&mut replay, parents);
        }
        assert_eq!(replay.nodes, expected.nodes[..cut]);
        for row in start.saturating_sub(1)..cut {
            assert_eq!(
                replay.passing(row, 0, replay.width()),
                expected.passing(row, 0, expected.width())
            );
        }
        if cut == dag.len() {
            break;
        }
    }
    assert_eq!(replay.positions, expected.positions);
    assert_eq!(replay.children, expected.children);
}

#[test]
fn secondary_parent_avoids_color_of_ending_node() {
    // Row 8 joins its first parent on the right. The middle lane has
    // just ended after seven spans and is available for a fresh parent.
    let mut input = vec![vec![8, 1, 9]];
    input.extend((2..=7).map(|next| vec![next]));
    input.extend([vec![], vec![9, 10], vec![], vec![]]);
    let graph = verify(&input);
    let merge = &graph.nodes[8];
    assert_eq!(merge.lane.slot, 0);
    assert_eq!(merge.parents[0].slot, 2);
    assert_eq!(merge.parents[1].slot, 1);
    assert_ne!(merge.parents[1].color, merge.lane.color);
}

#[test]
fn criss_cross_reversed_parent_order_and_disconnected_roots() {
    let dag = vec![
        vec![3, 2, 6, 5],
        vec![4],
        vec![7, 8],
        vec![8, 7],
        vec![9],
        vec![7, 10],
        vec![11, 8],
        vec![12],
        vec![12],
        vec![],
        vec![11],
        vec![12],
        vec![],
        vec![],
    ];
    let graph = verify(&dag);
    for split in 1..=dag.len() {
        check_cuts(&dag, &graph, &[split, dag.len()]);
    }
}

// Fixed xorshift sequence makes a failed input replayable without a dependency.
struct Rng(u64);
impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
}

fn dag(rng: &mut Rng, rows: usize) -> Dag {
    (0..rows)
        .map(|row| {
            let remaining = rows - row - 1;
            let degree = match rng.below(16) {
                0 | 1 => 0,
                2..=9 => 1,
                10..=13 => 2,
                _ => 3 + rng.below(9),
            }
            .min(remaining);
            let mut parents = Vec::new();
            if degree > 0 && rng.below(2) == 0 {
                parents.push(row + 1);
            }
            while parents.len() < degree {
                let parent = row + 1 + rng.below(remaining);
                if !parents.contains(&parent) {
                    parents.push(parent);
                }
            }
            parents
        })
        .collect()
}

#[test]
fn generated_dags_have_exact_edges_and_stable_placement() {
    for seed in 1..=40 {
        let mut rng = Rng(seed);
        let count = 80 + rng.below(96);
        let input = dag(&mut rng, count);
        let graph = verify(&input);
        let page_sizes: Vec<_> = (0..12).map(|_| 1 + rng.below(25)).collect();
        check_cuts(&input, &graph, &page_sizes);
        check_cuts(&input, &graph, &[1]);
    }
}

#[test]
fn wide_frontier_narrow_horizontal_windows_and_slot_reuse() {
    // Join 521 paths to a common ancestor, then reuse the slots for a second
    // independent octopus. No vanished path should leak into the second half.
    let width = 521;
    let mut dag = Vec::new();
    for _ in 0..2 {
        let base = dag.len();
        dag.push((base + 1..=base + width).rev().collect());
        dag.extend((0..width).map(|_| vec![base + width + 1]));
        dag.push(vec![]);
    }
    let graph = verify(&dag);
    assert_eq!(graph.width(), width);
    check_cuts(&dag, &graph, &[1, 100, 256, 17, 512]);
    assert_eq!(graph.passing(1, width - 4, 12).len(), 3);
    assert!(graph.passing(width + 2, 0, width).is_empty());
}
