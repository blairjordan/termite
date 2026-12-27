//! A layered layout in character cells.
//!
//! Nodes are ranked by longest path, long edges get a dummy vertex per rank
//! they cross, ranks are ordered by barycentre sweeps, and positions along a
//! rank minimise the squared distance to the neighbours' centres. Both
//! renderers draw from the same cells, so keyboard navigation is one piece of
//! code.

use crate::spec::{Direction, Node, Spec};
use std::collections::{HashMap, VecDeque};
use unicode_width::UnicodeWidthStr;

const MAX_LABEL: usize = 40;
const MAX_ROW: usize = 46;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub fn center(&self) -> (f32, f32) {
        (
            self.x as f32 + self.w as f32 / 2.0,
            self.y as f32 + self.h as f32 / 2.0,
        )
    }
}

/// One end of a curve between two ranks, in cells.
#[derive(Debug, Clone, Copy)]
pub struct Port {
    pub x: f32,
    pub y: f32,
    /// False on a dummy vertex, which has no border to stop at.
    pub is_node: bool,
}

#[derive(Debug, Clone)]
pub struct Route {
    /// Index into `Spec::edges`.
    pub edge: usize,
    /// Corners of the right-angled path, cell by cell, from the lower rank up.
    pub corners: Vec<(i32, i32)>,
    /// The same path as one curve per gap between ranks.
    pub curves: Vec<(Port, Port)>,
    /// The cell of the arrowhead and the way it points.
    pub arrow: ((i32, i32), Heading),
    /// The first cell of the edge's label, when it has one.
    pub label_at: Option<(i32, i32)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Heading {
    Up,
    Down,
    Left,
    Right,
}

#[derive(Debug, Clone)]
pub struct Layout {
    pub direction: Direction,
    pub width: i32,
    pub height: i32,
    /// One per `Spec::nodes`, in the same order.
    pub nodes: Vec<Rect>,
    pub routes: Vec<Route>,
}

/// `text` cut to `max` columns, an ellipsis marking the cut.
pub fn clip(text: &str, max: usize) -> String {
    if text.width() <= max {
        return text.to_string();
    }
    let mut out = String::new();
    for ch in text.chars() {
        if out.width() + 1 >= max {
            break;
        }
        out.push(ch);
    }
    out.push('…');
    out
}

pub fn label_of(node: &Node) -> String {
    clip(node.label(), MAX_LABEL)
}

/// The label as the character renderer writes it: one line, or those of a
/// node drawn in less room.
pub fn label_lines(node: &Node) -> Vec<String> {
    if node.lines.is_empty() {
        vec![label_of(node)]
    } else {
        node.lines.clone()
    }
}

pub fn rows_of(node: &Node) -> Vec<String> {
    node.rows.iter().map(|row| clip(row, MAX_ROW)).collect()
}

pub fn kind_of(node: &Node) -> Option<String> {
    node.kind
        .as_deref()
        .filter(|kind| !kind.is_empty())
        .map(|kind| clip(kind, 16))
}

/// A node's box in cells: a border, the label, and its rows under a rule.
fn node_size(node: &Node) -> (i32, i32) {
    let rows = rows_of(node);
    let label = label_lines(node);
    let text = rows
        .iter()
        .chain(&label)
        .map(|line| line.width())
        .max()
        .unwrap_or(0);
    let kind = kind_of(node).map_or(0, |kind| kind.width() + 6);
    let width = (text + 4).max(kind).max(7);
    let height = 2 + label.len() + if rows.is_empty() { 0 } else { rows.len() + 1 };
    (width as i32, height as i32)
}

struct Vertex {
    rank: usize,
    is_node: bool,
    /// Extent along the rank (across the direction of flow).
    across: i32,
    /// Extent along the direction of flow.
    along: i32,
    center: f64,
    across_at: i32,
    along_at: i32,
}

impl Vertex {
    fn port(&self) -> i32 {
        self.across_at + self.across / 2
    }
    fn end(&self) -> i32 {
        self.along_at + self.along
    }
}

fn mark_back_edges(
    at: usize,
    out: &[Vec<(usize, usize)>],
    state: &mut [u8],
    is_reversed: &mut [bool],
) {
    state[at] = 1;
    for &(to, edge) in &out[at] {
        match state[to] {
            0 => mark_back_edges(to, out, state, is_reversed),
            1 => is_reversed[edge] = true,
            _ => {}
        }
    }
    state[at] = 2;
}

/// Centres that keep the order and the gaps of one rank while staying as
/// close as the weights allow to `wanted` (pool adjacent violators).
fn settle(wanted: &[f64], weight: &[f64], separation: &[f64]) -> Vec<f64> {
    let mut offset = vec![0.0; wanted.len()];
    for i in 1..wanted.len() {
        offset[i] = offset[i - 1] + separation[i];
    }
    // Each block: weighted sum, weight, members.
    let mut blocks: Vec<(f64, f64, usize)> = Vec::new();
    for i in 0..wanted.len() {
        blocks.push(((wanted[i] - offset[i]) * weight[i], weight[i], 1));
        while blocks.len() > 1 {
            let last = blocks[blocks.len() - 1];
            let before = blocks[blocks.len() - 2];
            if before.0 / before.1 <= last.0 / last.1 {
                break;
            }
            blocks.pop();
            blocks.pop();
            blocks.push((before.0 + last.0, before.1 + last.1, before.2 + last.2));
        }
    }
    let mut out = Vec::with_capacity(wanted.len());
    for (sum, total, members) in blocks {
        for _ in 0..members {
            out.push(sum / total + offset[out.len()]);
        }
    }
    out
}

fn mean(values: impl Iterator<Item = f64>) -> Option<f64> {
    let (sum, count) = values.fold((0.0, 0), |(sum, count), value| (sum + value, count + 1));
    (count > 0).then(|| sum / count as f64)
}

pub fn compute(spec: &Spec) -> Layout {
    let is_down = spec.direction == Direction::TopBottom;
    let count = spec.nodes.len();
    let index: HashMap<&str, usize> = spec
        .nodes
        .iter()
        .enumerate()
        .map(|(i, node)| (node.id.as_str(), i))
        .collect();

    // An edge from a node to itself has no route; the detail panel lists it.
    let ends: Vec<Option<(usize, usize)>> = spec
        .edges
        .iter()
        .map(|edge| {
            let (from, to) = (index[edge.from.as_str()], index[edge.to.as_str()]);
            (from != to).then_some((from, to))
        })
        .collect();

    // Reverse the edges that close a cycle, so the rest is a DAG.
    let mut out = vec![Vec::new(); count];
    for (edge, pair) in ends.iter().enumerate() {
        if let Some((from, to)) = *pair {
            out[from].push((to, edge));
        }
    }
    let mut is_reversed = vec![false; ends.len()];
    let mut state = vec![0u8; count];
    for start in 0..count {
        if state[start] == 0 {
            mark_back_edges(start, &out, &mut state, &mut is_reversed);
        }
    }

    // Edges between the same two nodes share one chain of vertices.
    let mut chain_of: HashMap<(usize, usize), usize> = HashMap::new();
    let mut links: Vec<(usize, usize)> = Vec::new();
    let mut edge_chain: Vec<Option<usize>> = vec![None; ends.len()];
    for (edge, pair) in ends.iter().enumerate() {
        if let Some((from, to)) = *pair {
            let key = if is_reversed[edge] { (to, from) } else { (from, to) };
            let chain = *chain_of.entry(key).or_insert_with(|| {
                links.push(key);
                links.len() - 1
            });
            edge_chain[edge] = Some(chain);
        }
    }

    // Rank by longest path, then pull each source down next to what it feeds.
    let mut below = vec![Vec::new(); count];
    let mut above = vec![Vec::new(); count];
    for &(from, to) in &links {
        below[from].push(to);
        above[to].push(from);
    }
    let mut waiting: Vec<usize> = above.iter().map(Vec::len).collect();
    let mut ready: VecDeque<usize> = (0..count).filter(|&v| waiting[v] == 0).collect();
    let mut rank = vec![0usize; count];
    while let Some(at) = ready.pop_front() {
        for &to in &below[at] {
            rank[to] = rank[to].max(rank[at] + 1);
            waiting[to] -= 1;
            if waiting[to] == 0 {
                ready.push_back(to);
            }
        }
    }
    for v in 0..count {
        if above[v].is_empty() {
            if let Some(nearest) = below[v].iter().map(|&to| rank[to]).min() {
                rank[v] = nearest - 1;
            }
        }
    }

    let mut vertices: Vec<Vertex> = spec
        .nodes
        .iter()
        .enumerate()
        .map(|(i, node)| {
            let (w, h) = node_size(node);
            Vertex {
                rank: rank[i],
                is_node: true,
                across: if is_down { w } else { h },
                along: if is_down { h } else { w },
                center: 0.0,
                across_at: 0,
                along_at: 0,
            }
        })
        .collect();

    // A dummy vertex for each rank a link crosses.
    let mut chains: Vec<Vec<usize>> = Vec::new();
    for &(from, to) in &links {
        let mut chain = vec![from];
        for between in rank[from] + 1..rank[to] {
            vertices.push(Vertex {
                rank: between,
                is_node: false,
                across: 1,
                along: 1,
                center: 0.0,
                across_at: 0,
                along_at: 0,
            });
            chain.push(vertices.len() - 1);
        }
        chain.push(to);
        chains.push(chain);
    }

    let rank_count = vertices.iter().map(|v| v.rank).max().unwrap_or(0) + 1;
    let mut ranks: Vec<Vec<usize>> = vec![Vec::new(); rank_count];
    for (v, vertex) in vertices.iter().enumerate() {
        ranks[vertex.rank].push(v);
    }
    let mut up = vec![Vec::new(); vertices.len()];
    let mut down = vec![Vec::new(); vertices.len()];
    for chain in &chains {
        for pair in chain.windows(2) {
            down[pair[0]].push(pair[1]);
            up[pair[1]].push(pair[0]);
        }
    }

    order_ranks(&mut ranks, &up, &down);

    // Positions across the flow.
    let gap = if is_down { 3.0 } else { 1.0 };
    let separation = |rank: &[usize], vertices: &[Vertex]| -> Vec<f64> {
        (0..rank.len())
            .map(|i| match i {
                0 => 0.0,
                _ => {
                    (vertices[rank[i - 1]].across + vertices[rank[i]].across) as f64 / 2.0 + gap
                }
            })
            .collect()
    };
    let weight = |rank: &[usize], vertices: &[Vertex]| -> Vec<f64> {
        rank.iter()
            .map(|&v| if vertices[v].is_node { 1.0 } else { 4.0 })
            .collect()
    };
    let place = |r: usize, vertices: &mut Vec<Vertex>, toward: &dyn Fn(usize) -> Vec<usize>| {
        let rank = &ranks[r];
        let wanted: Vec<f64> = rank
            .iter()
            .map(|&v| {
                mean(toward(v).iter().map(|&n| vertices[n].center)).unwrap_or(vertices[v].center)
            })
            .collect();
        let settled = settle(&wanted, &weight(rank, vertices), &separation(rank, vertices));
        for (&v, center) in rank.iter().zip(settled) {
            vertices[v].center = center;
        }
    };
    for r in 0..rank_count {
        place(r, &mut vertices, &|_| Vec::new());
    }
    for _ in 0..12 {
        for r in 1..rank_count {
            place(r, &mut vertices, &|v| up[v].clone());
        }
        for r in (0..rank_count.saturating_sub(1)).rev() {
            place(r, &mut vertices, &|v| down[v].clone());
        }
    }
    for r in 0..rank_count {
        place(r, &mut vertices, &|v| {
            up[v].iter().chain(&down[v]).copied().collect()
        });
    }

    // Whole cells, the order and the gaps kept.
    for rank in &ranks {
        let mut next_free = i32::MIN;
        for &v in rank {
            let vertex = &mut vertices[v];
            let at = (vertex.center - vertex.across as f64 / 2.0).round() as i32;
            vertex.across_at = at.max(next_free);
            next_free = vertex.across_at + vertex.across + gap as i32;
        }
    }
    let margin_across = 2;
    let leftmost = vertices.iter().map(|v| v.across_at).min().unwrap_or(0);
    for vertex in &mut vertices {
        vertex.across_at += margin_across - leftmost;
    }

    // Tracks: links leaving different vertices get different lanes in a gap
    // where their sideways runs would overlap.
    let mut track: HashMap<(usize, usize), i32> = HashMap::new();
    let mut track_count = vec![1i32; rank_count];
    for (r, rank) in ranks.iter().enumerate() {
        let mut spans: Vec<(i32, i32, usize)> = rank
            .iter()
            .filter_map(|&v| {
                let ports = down[v].iter().map(|&to| vertices[to].port());
                let low = ports.clone().min()?.min(vertices[v].port());
                let high = ports.max()?.max(vertices[v].port());
                (low != high).then_some((low, high, v))
            })
            .collect();
        spans.sort();
        let mut lane_end: Vec<i32> = Vec::new();
        for (low, high, v) in spans {
            let lane = lane_end
                .iter()
                .position(|&end| end + 1 < low)
                .unwrap_or_else(|| {
                    lane_end.push(i32::MIN);
                    lane_end.len() - 1
                });
            lane_end[lane] = high;
            for &to in &down[v] {
                track.insert((v, to), lane as i32);
            }
        }
        track_count[r] = (lane_end.len() as i32).max(1);
    }

    // Room for a label on the last stretch of an edge, left to right only:
    // top to bottom, a label sits beside or over its run.
    let mut label_room = vec![0i32; rank_count];
    if !is_down {
        for (edge, chain) in edge_chain.iter().enumerate() {
            let (Some(chain), Some(label)) = (chain, &spec.edges[edge].label) else {
                continue;
            };
            let chain = &chains[*chain];
            let gap_rank = vertices[chain[chain.len() - 2]].rank;
            let room = clip(label, MAX_LABEL).width() as i32 + 2;
            label_room[gap_rank] = label_room[gap_rank].max(room);
        }
    }

    // Positions along the flow.
    let mut gap_start = vec![0i32; rank_count];
    let mut at = 1;
    for (r, rank) in ranks.iter().enumerate() {
        let thickness = rank.iter().map(|&v| vertices[v].along).max().unwrap_or(1);
        for &v in rank {
            let vertex = &mut vertices[v];
            if vertex.is_node {
                vertex.along_at = at + (thickness - vertex.along) / 2;
            } else {
                vertex.along_at = at;
                vertex.along = thickness;
            }
        }
        at += thickness;
        gap_start[r] = at;
        at += track_count[r] + 2 + label_room[r];
    }

    let to_cell = |across: i32, along: i32| if is_down { (across, along) } else { (along, across) };
    let to_point = |across: f32, along: f32| if is_down { (across, along) } else { (along, across) };

    let mut routes = Vec::new();
    for (edge, chain) in edge_chain.iter().enumerate() {
        let Some(chain) = chain else { continue };
        let chain = &chains[*chain];
        let mut corners = Vec::new();
        let mut curves = Vec::new();
        for pair in chain.windows(2) {
            let (from, to) = (&vertices[pair[0]], &vertices[pair[1]]);
            let lane = gap_start[from.rank] + 1 + track.get(&(pair[0], pair[1])).copied().unwrap_or(0);
            corners.push(to_cell(from.port(), from.end()));
            corners.push(to_cell(from.port(), lane));
            corners.push(to_cell(to.port(), lane));
            corners.push(to_cell(to.port(), to.along_at - 1));
            let start = to_point(from.port() as f32 + 0.5, from.end() as f32);
            let end = to_point(to.port() as f32 + 0.5, to.along_at as f32);
            curves.push((
                Port { x: start.0, y: start.1, is_node: from.is_node },
                Port { x: end.0, y: end.1, is_node: to.is_node },
            ));
        }

        let arrow = if is_reversed[edge] {
            (corners[0], if is_down { Heading::Up } else { Heading::Left })
        } else {
            (
                corners[corners.len() - 1],
                if is_down { Heading::Down } else { Heading::Right },
            )
        };

        let label_at = spec.edges[edge].label.as_ref().map(|label| {
            let width = clip(label, MAX_LABEL).width() as i32;
            let from = &vertices[chain[chain.len() - 2]];
            let to = &vertices[chain[chain.len() - 1]];
            if is_down {
                let lane = corners[corners.len() - 2].1;
                let run = (from.port() - to.port()).abs() - 1;
                if run >= width + 2 {
                    ((from.port() + to.port()) / 2 - width / 2, lane)
                } else {
                    (to.port() + 2, to.along_at - 2)
                }
            } else {
                (to.along_at - 2 - width, to.port())
            }
        });

        routes.push(Route { edge, corners, curves, arrow, label_at });
    }

    let nodes: Vec<Rect> = vertices[..count]
        .iter()
        .map(|v| {
            let (x, y) = to_cell(v.across_at, v.along_at);
            let (w, h) = to_cell(v.across, v.along);
            Rect { x, y, w, h }
        })
        .collect();
    let across_end = vertices.iter().map(|v| v.across_at + v.across).max().unwrap_or(0);
    let along_end = vertices.iter().map(Vertex::end).max().unwrap_or(0);
    let label_end = routes
        .iter()
        .filter_map(|route| {
            let label = spec.edges[route.edge].label.as_ref()?;
            Some(route.label_at?.0 + clip(label, MAX_LABEL).width() as i32)
        })
        .max()
        .unwrap_or(0);
    let (width, height) = to_cell(across_end + margin_across, along_end + 1);

    Layout {
        direction: spec.direction,
        width: width.max(label_end + 1),
        height,
        nodes,
        routes,
    }
}

/// Orders each rank to cross as few links as the sweeps can find.
fn order_ranks(ranks: &mut [Vec<usize>], up: &[Vec<usize>], down: &[Vec<usize>]) {
    let position = |ranks: &[Vec<usize>]| -> HashMap<usize, usize> {
        ranks
            .iter()
            .flat_map(|rank| rank.iter().enumerate().map(|(i, &v)| (v, i)))
            .collect()
    };
    let crossings = |ranks: &[Vec<usize>]| -> usize {
        let at = position(ranks);
        let mut total = 0;
        for rank in ranks {
            let links: Vec<(usize, usize)> = rank
                .iter()
                .flat_map(|&v| down[v].iter().map(move |&to| (v, to)))
                .map(|(v, to)| (at[&v], at[&to]))
                .collect();
            for (i, a) in links.iter().enumerate() {
                for b in &links[i + 1..] {
                    if (a.0 < b.0 && a.1 > b.1) || (a.0 > b.0 && a.1 < b.1) {
                        total += 1;
                    }
                }
            }
        }
        total
    };

    let mut best = ranks.to_vec();
    let mut fewest = crossings(ranks);
    for sweep in 0..24 {
        let order: Vec<usize> = if sweep % 2 == 0 {
            (1..ranks.len()).collect()
        } else {
            (0..ranks.len().saturating_sub(1)).rev().collect()
        };
        for r in order {
            let at = position(ranks);
            let toward = if sweep % 2 == 0 { up } else { down };
            let mut keyed: Vec<(f64, usize)> = ranks[r]
                .iter()
                .map(|&v| {
                    let key = mean(toward[v].iter().map(|n| at[n] as f64)).unwrap_or(at[&v] as f64);
                    (key, v)
                })
                .collect();
            keyed.sort_by(|a, b| a.0.total_cmp(&b.0));
            ranks[r] = keyed.into_iter().map(|(_, v)| v).collect();
        }
        let now = crossings(ranks);
        if now < fewest {
            fewest = now;
            best = ranks.to_vec();
        }
        if fewest == 0 {
            break;
        }
    }
    ranks.clone_from_slice(&best);
}

/// The node the selection moves to from `from` when an arrow key is pressed.
pub fn neighbor(layout: &Layout, from: usize, heading: Heading) -> Option<usize> {
    // A cell is about twice as tall as it is wide.
    let point = |rect: &Rect| {
        let (x, y) = rect.center();
        (x, y * 2.0)
    };
    let (x, y) = point(&layout.nodes[from]);
    let mut best: Option<(f32, usize)> = None;
    for (i, rect) in layout.nodes.iter().enumerate() {
        if i == from {
            continue;
        }
        let (dx, dy) = (point(rect).0 - x, point(rect).1 - y);
        let (forward, sideways) = match heading {
            Heading::Left => (-dx, dy),
            Heading::Right => (dx, dy),
            Heading::Up => (-dy, dx),
            Heading::Down => (dy, dx),
        };
        if forward <= 0.5 {
            continue;
        }
        // Outside a wide cone ahead, a node is reached only if nothing else is.
        let is_ahead = sideways.abs() <= forward * 2.5;
        let score = forward + sideways.abs() * 2.0 + if is_ahead { 0.0 } else { 10_000.0 };
        if best.is_none_or(|(least, _)| score < least) {
            best = Some((score, i));
        }
    }
    best.map(|(_, i)| i)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(json: &str) -> Spec {
        Spec::parse(json).unwrap()
    }

    fn overlaps(a: &Rect, b: &Rect) -> bool {
        a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h
    }

    #[test]
    fn nodes_never_overlap_in_either_direction() {
        let text = include_str!("../examples/services.json");
        for direction in ["TB", "LR"] {
            let spec = spec(&text.replace("\"TB\"", &format!("\"{direction}\"")));
            let layout = compute(&spec);
            for (i, a) in layout.nodes.iter().enumerate() {
                assert!(a.x >= 0 && a.y >= 0 && a.x + a.w <= layout.width && a.y + a.h <= layout.height);
                for b in &layout.nodes[i + 1..] {
                    assert!(!overlaps(a, b), "{direction}: {a:?} overlaps {b:?}");
                }
            }
            assert_eq!(layout.routes.len(), spec.edges.len());
        }
    }

    #[test]
    fn a_cycle_and_a_self_edge_still_lay_out() {
        let spec = spec(
            r#"{"nodes":[{"id":"a"},{"id":"b"},{"id":"c"}],
                "edges":[{"from":"a","to":"b"},{"from":"b","to":"c"},
                         {"from":"c","to":"a"},{"from":"a","to":"a"}]}"#,
        );
        let layout = compute(&spec);
        // The self edge has no route; the edge closing the cycle points back up.
        assert_eq!(layout.routes.len(), 3);
        assert_eq!(layout.routes[2].arrow.1, Heading::Up);
    }

    #[test]
    fn arrow_keys_follow_the_picture() {
        let spec = spec(
            r#"{"nodes":[{"id":"top"},{"id":"left"},{"id":"right"}],
                "edges":[{"from":"top","to":"left"},{"from":"top","to":"right"}]}"#,
        );
        let layout = compute(&spec);
        assert_eq!(neighbor(&layout, 1, Heading::Right), Some(2));
        assert_eq!(neighbor(&layout, 2, Heading::Left), Some(1));
        assert_eq!(neighbor(&layout, 1, Heading::Up), Some(0));
        assert_eq!(neighbor(&layout, 0, Heading::Up), None);
        assert!(neighbor(&layout, 0, Heading::Down).is_some());
    }
}
