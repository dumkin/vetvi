//! Optional read-only GR-08 check against a trusted Linux kernel checkout.
//! The printed sample contains only public identifiers and graph metrics.
use anyhow::{Context, Result, ensure};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    time::Instant,
};
use vetvi_core::graph::Graph;
use vetvi_git::read::{self, History, Review};

const TIP: &str = "a79543c10b2022bbe6bc557a4c2f945f3b959e9e";
const TARGET: &str = "8fa466bde07776ed453b55150ba82fd032a0a6bd";
const PARENT: &str = "049fafded746";
const FILE: &str = "drivers/pci/controller/dwc/pcie-dw-rockchip.c";

fn main() -> Result<()> {
    let path = PathBuf::from(
        std::env::args_os()
            .nth(1)
            .context("Provide the trusted checkout for GR-08")?,
    );
    let root = read::locate(&path)?.root;
    for (topo, row, width, maxrow, at_target) in
        [(false, 152, 521, 6137, 106), (true, 1246, 124, 20380, 20)]
    {
        let start = Instant::now();
        let mut walk = History::from_oids(&root, topo, [TIP])?;
        let mut graph = Graph::default();
        let mut frontier = HashMap::new();
        let mut peak = (0, 0);
        let mut found = None;
        let mut pages = 0;
        let mut sampled = 0;
        while graph.nodes.len() < 30_000 {
            let batch =
                walk.page((30_000 - graph.nodes.len()).min(if pages == 0 { 300 } else { 2048 }))?;
            ensure!(!batch.is_empty(), "Incomplete history");
            let begin = graph.nodes.len();
            let last = graph.nodes.last().cloned();
            pages += 1;
            for c in batch {
                let i = graph.nodes.len();
                graph.append(&c.oid, &c.parents);
                let node = &graph.nodes[i];
                let lane = frontier.remove(&c.oid);
                ensure!(
                    i == 0 || lane == Some(node.lane),
                    "Incoming path changed on row {}",
                    i + 1
                );
                if i % 97 == 0 || i == begin || i + 1 == row || i + 1 == maxrow {
                    let through = graph.passing(i, 0, graph.width());
                    let slots = through
                        .iter()
                        .map(|l| (l.slot, l.color))
                        .collect::<HashSet<_>>();
                    ensure!(
                        slots.len() == frontier.len()
                            && frontier
                                .values()
                                .all(|l| slots.contains(&(l.slot, l.color))),
                        "Discontinuous lanes on row {}",
                        i + 1
                    );
                    sampled += 1;
                }
                ensure!(node.parents.len() == c.parents.len(), "Parent count");
                for (p, lane) in c.parents.iter().zip(&node.parents) {
                    if let Some(previous) = frontier.insert(p.clone(), *lane) {
                        ensure!(previous == *lane, "Parent moved");
                    }
                }
                if c.oid == TARGET {
                    ensure!(
                        c.parents.first().is_some_and(|p| p.starts_with(PARENT)),
                        "Unexpected first parent"
                    );
                    found = Some((i + 1, frontier.len()));
                }
                if frontier.len() > peak.0 {
                    peak = (frontier.len(), i + 1);
                }
            }
            if let Some(last) = last {
                ensure!(
                    last == graph.nodes[begin - 1],
                    "A page moved an earlier node"
                );
            }
        }
        ensure!(
            found == Some((row, at_target)) && peak == (width, maxrow),
            "GR-08 reference mismatch, got {found:?} {peak:?}"
        );
        println!(
            "topo={topo} rows=30000 pages={pages} sampled_rows={sampled} target_row={row} frontier_at_target={at_target} frontier_peak={width} peak_row={maxrow} renderer_slots={} total_ms={}",
            graph.width(),
            start.elapsed().as_millis()
        );
    }
    let review = read::review(
        &root,
        &Review::Commit {
            oid: TARGET.into(),
            parent: 0,
        },
    )?;
    let [change] = review.files.as_slice() else {
        anyhow::bail!("Expected a single file")
    };
    ensure!(change.path == FILE, "Unexpected path");
    let patch = read::patch(&root, &review, change, false)?;
    ensure!(
        !patch.truncated && !patch.binary && patch.additions == 9 && patch.deletions == 12,
        "Patch mismatch"
    );
    println!("target={TARGET} parent={PARENT} path={FILE} +9 -12");
    Ok(())
}
