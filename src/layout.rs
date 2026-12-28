//! A layered layout in character cells.
//!
//! Nodes are ranked by longest path, long edges get a dummy vertex per rank
//! they cross, ranks are ordered by barycentre sweeps, and positions along a
//! rank minimise the squared distance to the neighbours' centres. Both
//! renderers draw from the same cells, so keyboard navigation is one piece of
//! code.
//!
//! Two edges share a line only where the picture still says which node leads
//! to which: edges out of one node share the way out, and edges into one node
//! share the way in when each comes from a line of its own. `tracks` keeps all
//! others apart, so that they meet only by crossing. `groups` keeps the
//! members of a group in a box of their own.

use crate::charts::{Mark, Shape};
use crate::groups::{Item, Rules, Tree};
use crate::spec::{Arrow, Direction, Edge, Head, Node, Spec, Stroke, OPENS};
use crate::tracks::{self, Net};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use unicode_width::UnicodeWidthStr;

pub const MAX_LABEL: usize = 40;
const MAX_ROW: usize = 46;
const MAX_COUNT: usize = 8;
/// How far apart two nodes are pushed to make room for an edge's label.
const MAX_LABEL_GAP: i32 = 24;

pub const UP: u8 = 1;
pub const DOWN: u8 = 2;
pub const LEFT: u8 = 4;
pub const RIGHT: u8 = 8;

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
    /// The cell of each arrowhead and the way it points.
    pub arrows: Vec<((i32, i32), Heading)>,
    /// How many there are at an end, and the first cell it is written in.
    pub counts: Vec<((i32, i32), String)>,
    /// The first cell of the edge's label, when it has one.
    pub label_at: Option<(i32, i32)>,
}

impl Route {
    /// The cells of the path in order, each with the neighbours it joins.
    pub fn cells(&self) -> Vec<((i32, i32), u8)> {
        path_cells(&self.corners)
    }
}

/// The cells of a path given by its corners, in order, each with the
/// neighbours it joins.
pub fn path_cells(corners: &[(i32, i32)]) -> Vec<((i32, i32), u8)> {
    let mut cells = vec![(corners[0], 0)];
    for pair in corners.windows(2) {
        let (mut at, to) = (pair[0], pair[1]);
        let step = ((to.0 - at.0).signum(), (to.1 - at.1).signum());
        let (ahead, behind) = match step {
            (1, _) => (RIGHT, LEFT),
            (-1, _) => (LEFT, RIGHT),
            (_, 1) => (DOWN, UP),
            _ => (UP, DOWN),
        };
        while at != to {
            if let Some(last) = cells.last_mut() {
                last.1 |= ahead;
            }
            at = (at.0 + step.0, at.1 + step.1);
            cells.push((at, behind));
        }
    }
    cells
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
    /// The boxes round groups, each before the ones inside it.
    pub frames: Vec<Frame>,
    /// What a chart draws; `None` where the nodes are boxes.
    pub marks: Option<Vec<Mark>>,
    /// Set where the drawing is a tree.
    pub family: Option<Family>,
}

/// The border round a group.
#[derive(Debug, Clone)]
pub struct Frame {
    pub rect: Rect,
    pub title: String,
    /// The first cell of the title, on the top border.
    pub title_at: (i32, i32),
}

impl Frame {
    fn has_inside(&self, (x, y): (i32, i32)) -> bool {
        let rect = &self.rect;
        x >= rect.x && x < rect.x + rect.w && y >= rect.y && y < rect.y + rect.h
    }

    fn border(&self) -> impl Iterator<Item = (i32, i32)> {
        let Rect { x, y, w, h } = self.rect;
        let level = (x..x + w).flat_map(move |x| [(x, y), (x, y + h - 1)]);
        level.chain((y..y + h).flat_map(move |y| [(x, y), (x + w - 1, y)]))
    }
}

/// What hangs from what in a drawing that is a tree, for the arrow keys.
#[derive(Debug, Clone)]
pub struct Family {
    pub parent: Vec<Option<usize>>,
    /// Whether those equally far from the root stand in a column of their own,
    /// and not every node in one row under the other.
    pub has_columns: bool,
}

impl Family {
    /// Left is toward the root and right away from it. Up and down stay in the
    /// column where there are columns.
    fn neighbor(&self, nodes: &[Rect], from: usize, heading: Heading) -> Option<usize> {
        let row = |node: usize| nodes[node].center().1;
        let apart = |node: usize| (row(node) - row(from)).abs();
        let is_next = |&node: &usize| match heading {
            Heading::Left => self.parent[from] == Some(node),
            Heading::Right => self.parent[node] == Some(from),
            Heading::Up | Heading::Down => {
                let is_that_way = if heading == Heading::Up { row(node) < row(from) } else { row(node) > row(from) };
                is_that_way && (!self.has_columns || nodes[node].x == nodes[from].x)
            }
        };
        (0..nodes.len()).filter(is_next).min_by(|&a, &b| apart(a).total_cmp(&apart(b)))
    }
}

/// How much room a layout may take.
#[derive(Debug, Clone, Copy, Default)]
pub struct Room {
    /// Boxes stand as close together as their lines allow.
    pub is_tight: bool,
    /// Top to bottom, a rank wider than this is broken over several, and
    /// groups stand under each other instead of side by side.
    pub width: Option<i32>,
    /// The columns a group is made wide enough for of its title, where the
    /// title may be cut.
    pub title: Option<i32>,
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
        .filter(|kind| node.kind_width.is_none_or(|width| kind.width() <= width))
        .map(|kind| clip(kind, 16))
}

/// What the bottom border says of the edges from a node to itself.
pub fn loop_of(spec: &Spec, node: usize) -> Option<String> {
    let id = &spec.nodes[node].id;
    let mut loops = spec.edges.iter().filter(|edge| edge.from == *id && edge.to == *id).peekable();
    loops.peek()?;
    let labels: Vec<&str> = loops.filter_map(|edge| edge.label.as_deref()).collect();
    Some(clip(format!("↺ {}", labels.join(", ")).trim_end(), MAX_LABEL))
}

/// The row of the box's first label line. A box made taller than its text, to
/// give each of its edges a row, has the text in its middle.
pub fn label_top(node: &Node, rect: &Rect) -> i32 {
    let spare = if node.rows.is_empty() { rect.h - 2 - label_lines(node).len() as i32 } else { 0 };
    rect.y + 1 + spare.max(0) / 2
}

fn count_width(count: &Option<String>) -> i32 {
    count.as_ref().map_or(0, |count| clip(count, MAX_COUNT).width() as i32)
}

/// A node's box in cells: a border, the label, and its rows under a rule.
fn node_size(spec: &Spec, at: usize) -> (i32, i32) {
    let node = &spec.nodes[at];
    let rows = rows_of(node);
    let label = label_lines(node);
    let text = rows
        .iter()
        .chain(&label)
        .map(|line| line.width())
        .max()
        .unwrap_or(0);
    let kind = kind_of(node).map_or(0, |kind| kind.width() + 6);
    let sign = node.inside.as_ref().map_or(0, |_| OPENS.len() + 1);
    let own = loop_of(spec, at).map_or(0, |text| text.width() + 6 + sign);
    let width = (text + 4).max(kind).max(own).max(7);
    let height = 2 + label.len() + if rows.is_empty() { 0 } else { rows.len() + 1 };
    (width as i32, height as i32)
}

/// An edge as the layout sees it: always from the lower rank to the higher.
#[derive(Debug, Clone, Copy)]
struct Link {
    edge: usize,
    from: usize,
    to: usize,
    /// Whether the edge itself runs the other way.
    is_reversed: bool,
    /// The groups the line stops at, where it does not go on to a node.
    from_group: Option<usize>,
    to_group: Option<usize>,
}

impl Link {
    fn label_width(&self, spec: &Spec) -> Option<i32> {
        let label = spec.edges[self.edge].label.as_ref()?;
        Some(clip(label, MAX_LABEL).width() as i32)
    }

    /// Whether the start and the end of the link have an arrowhead.
    fn heads(&self, edge: &Edge) -> (bool, bool) {
        match (edge.arrow(), self.is_reversed) {
            (Arrow::None, _) => (false, false),
            (Arrow::Both, _) => (true, true),
            (Arrow::Forward, false) | (Arrow::Back, true) => (false, true),
            (Arrow::Forward, true) | (Arrow::Back, false) => (true, false),
        }
    }

    /// How many there are at the start and at the end of the link.
    fn counts<'a>(&self, edge: &'a Edge) -> (&'a Option<String>, &'a Option<String>) {
        if self.is_reversed {
            (&edge.to_count, &edge.from_count)
        } else {
            (&edge.from_count, &edge.to_count)
        }
    }
}

/// One place on a node's side, and the links that share it.
struct Slot {
    links: Vec<usize>,
    /// Cells to the next place on the same side, top to bottom.
    step: i32,
}

/// The places each node's links leave from and arrive at.
struct Sides {
    out: Vec<Vec<Slot>>,
    into: Vec<Vec<Slot>>,
}

impl Sides {
    fn new(spec: &Spec, links: &[Link]) -> Self {
        let count = spec.nodes.len();
        // Links that look alike where they leave a node share the way out.
        type Leaving<'a> = (bool, bool, &'a Option<String>, (Stroke, Head), Option<usize>);
        let mut leaving: Vec<Vec<(Leaving, Vec<usize>)>> = vec![Vec::new(); count];
        for (at, link) in links.iter().enumerate() {
            let edge = &spec.edges[link.edge];
            let key = (link.is_reversed, link.heads(edge).0, link.counts(edge).0, (edge.stroke, edge.head), link.from_group);
            match leaving[link.from].iter_mut().find(|(other, _)| *other == key) {
                Some((_, members)) => members.push(at),
                None => leaving[link.from].push((key, vec![at])),
            }
        }
        // A link arrives alone if nothing shared its way out.
        let mut is_alone = vec![false; links.len()];
        for (_, members) in leaving.iter().flatten() {
            for &at in members {
                is_alone[at] = members.len() == 1;
            }
        }

        type Arriving = (bool, bool, (Stroke, Head), Option<usize>);
        let mut arriving: Vec<Vec<(Option<Arriving>, Vec<usize>)>> = vec![Vec::new(); count];
        for (at, link) in links.iter().enumerate() {
            let edge = &spec.edges[link.edge];
            let is_plain = edge.label.is_none() && link.counts(edge).1.is_none();
            // Without a key the link has the place to itself.
            let key = (is_plain && is_alone[at])
                .then_some((link.is_reversed, link.heads(edge).1, (edge.stroke, edge.head), link.to_group));
            let shared = arriving[link.to]
                .iter_mut()
                .find(|(other, _)| key.is_some() && *other == key);
            match shared {
                Some((_, members)) => members.push(at),
                None => arriving[link.to].push((key, vec![at])),
            }
        }

        let slot = |members: Vec<usize>, count: i32, label: i32| Slot {
            links: members,
            step: (count + 2).max(label),
        };
        Sides {
            out: leaving
                .into_iter()
                .map(|side| {
                    side.into_iter()
                        .map(|(key, members)| slot(members, count_width(key.2), 0))
                        .collect()
                })
                .collect(),
            into: arriving
                .into_iter()
                .map(|side| {
                    // Of two labels one is written on each side; with more,
                    // those between need room of their own.
                    let is_crowded = side
                        .iter()
                        .filter(|(_, members)| links[members[0]].label_width(spec).is_some())
                        .count()
                        > 2;
                    side.into_iter()
                        .map(|(_, members)| {
                            let link = &links[members[0]];
                            let count = count_width(link.counts(&spec.edges[link.edge]).1);
                            let label = link.label_width(spec).filter(|_| is_crowded);
                            slot(members, count, label.map_or(0, |w| (w + 3).min(MAX_LABEL_GAP)))
                        })
                        .collect()
                })
                .collect(),
        }
    }

    /// The size a node needs across the flow for a place per slot.
    fn room(&self, node: usize, is_down: bool) -> i32 {
        [&self.out[node], &self.into[node]]
            .into_iter()
            .map(|side| {
                let steps: i32 = side.iter().map(|slot| if is_down { slot.step } else { 1 }).sum();
                steps + 2
            })
            .max()
            .unwrap_or(0)
    }
}

/// Whole cells between `low` and `high`, in order and at least `steps` apart,
/// as near to `wanted` as that allows.
fn spread(wanted: &[f64], steps: &[i32], low: i32, high: i32) -> Vec<i32> {
    let apart: Vec<f64> = (0..wanted.len())
        .map(|i| if i == 0 { 0.0 } else { steps[i - 1] as f64 })
        .collect();
    let mut at: Vec<i32> = settle(wanted, &vec![1.0; wanted.len()], &apart)
        .into_iter()
        .map(|place| place.round() as i32)
        .collect();
    let mut least = low;
    for (place, step) in at.iter_mut().zip(steps) {
        *place = (*place).max(least);
        least = *place + step;
    }
    let mut most = high;
    for i in (0..at.len()).rev() {
        at[i] = at[i].min(most);
        if i > 0 {
            most = at[i] - steps[i - 1];
        }
    }
    at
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
    fn middle(&self) -> i32 {
        self.across_at + self.across / 2
    }
    fn end(&self) -> i32 {
        self.along_at + self.along
    }
    fn rect(&self, is_down: bool) -> Rect {
        if is_down {
            Rect { x: self.across_at, y: self.along_at, w: self.across, h: self.along }
        } else {
            Rect { x: self.along_at, y: self.across_at, w: self.along, h: self.across }
        }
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

/// The node inside a group that a line to it, or from it, is laid out to: one
/// no other member comes before, or after.
fn stand_in(spec: &Spec, members: &[usize], is_start: bool) -> usize {
    let ids: HashSet<&str> = members.iter().map(|&node| spec.nodes[node].id.as_str()).collect();
    let is_end = |node: usize| {
        !spec.edges.iter().any(|edge| {
            let (own, other) = if is_start { (&edge.from, &edge.to) } else { (&edge.to, &edge.from) };
            *own == spec.nodes[node].id && own != other && ids.contains(other.as_str())
        })
    };
    members.iter().copied().find(|&node| is_end(node)).unwrap_or(members[0])
}

/// The rank of every node: below all it is linked from, and next to what it
/// feeds.
fn rank_nodes(links: &[Link], tree: &Tree, sizes: &[i32], gap: i32, width: Option<i32>) -> Vec<usize> {
    let count = sizes.len();
    let mut below = vec![Vec::new(); count];
    for link in links {
        below[link.from].push(link.to);
    }
    // Puts all of one group above all of another, unless a line runs back.
    let put_above = |below: &mut Vec<Vec<usize>>, first: &[usize], second: &[usize]| {
        let mut seen = vec![false; count];
        let mut waiting = second.to_vec();
        while let Some(at) = waiting.pop() {
            if !std::mem::replace(&mut seen[at], true) {
                waiting.extend(&below[at]);
            }
        }
        if !first.iter().any(|&node| seen[node]) {
            for &node in first {
                below[node].extend(second);
            }
        }
    };
    for link in links {
        if link.from_group.is_some() || link.to_group.is_some() {
            let all = |node, group: Option<usize>| group.map_or(vec![node], |g| tree.members(g));
            put_above(&mut below, &all(link.from, link.from_group), &all(link.to, link.to_group));
        }
    }
    if width.is_some() {
        let rank = longest_paths(&below);
        for mut siblings in tree.siblings() {
            let middle = |group: usize| {
                mean(tree.members(group).into_iter().map(|node| rank[node] as f64)).unwrap_or(0.0)
            };
            siblings.sort_by(|&a, &b| middle(a).total_cmp(&middle(b)));
            for (i, &group) in siblings.iter().enumerate() {
                for &other in &siblings[i + 1..] {
                    put_above(&mut below, &tree.members(group), &tree.members(other));
                }
            }
        }
    }

    let mut rank = longest_paths(&below);
    let mut has_above = vec![false; count];
    below.iter().flatten().for_each(|&to| has_above[to] = true);
    for v in 0..count {
        if !has_above[v] {
            if let Some(nearest) = below[v].iter().map(|&to| rank[to]).min() {
                rank[v] = nearest - 1;
            }
        }
    }
    // A member with no link stands beside the others and not far above them.
    for group in tree.inside_out() {
        let (lone, linked): (Vec<usize>, Vec<usize>) =
            tree.members(group).into_iter().partition(|&v| !has_above[v] && below[v].is_empty());
        if let Some(first) = linked.iter().map(|&v| rank[v]).min() {
            lone.into_iter().for_each(|v| rank[v] = rank[v].max(first));
        }
    }

    let Some(width) = width else { return rank };
    // How far down the lines from a node go: those with most below go first.
    let mut height = vec![0usize; count];
    let mut order: Vec<usize> = (0..count).collect();
    order.sort_by_key(|&v| rank[v]);
    for &v in order.iter().rev() {
        height[v] = below[v].iter().map(|&to| height[to] + 1).max().unwrap_or(0);
    }
    let mut r = 0;
    while r <= rank.iter().copied().max().unwrap_or(0) {
        let passing = links.iter().filter(|link| rank[link.from] < r && rank[link.to] > r).count();
        let mut used = passing as i32 * (1 + gap);
        let mut here: Vec<usize> = (0..count).filter(|&v| rank[v] == r).collect();
        here.sort_by_key(|&v| std::cmp::Reverse(height[v]));
        let mut pushed: Vec<usize> = Vec::new();
        for (n, &v) in here.iter().enumerate() {
            let borders = 2 * (2 + gap) * tree.around(v).count() as i32;
            if n > 0 && used + sizes[v] + borders > width {
                rank[v] = r + 1;
                pushed.push(v);
            } else {
                used += sizes[v] + gap;
            }
        }
        while let Some(v) = pushed.pop() {
            for &to in &below[v] {
                if rank[to] <= rank[v] {
                    rank[to] = rank[v] + 1;
                    pushed.push(to);
                }
            }
        }
        r += 1;
    }
    rank
}

fn longest_paths(below: &[Vec<usize>]) -> Vec<usize> {
    let mut waiting = vec![0usize; below.len()];
    below.iter().flatten().for_each(|&to| waiting[to] += 1);
    let mut ready: VecDeque<usize> = (0..below.len()).filter(|&v| waiting[v] == 0).collect();
    let mut rank = vec![0usize; below.len()];
    while let Some(at) = ready.pop_front() {
        for &to in &below[at] {
            rank[to] = rank[to].max(rank[at] + 1);
            waiting[to] -= 1;
            if waiting[to] == 0 {
                ready.push_back(to);
            }
        }
    }
    rank
}

pub fn compute(spec: &Spec) -> Layout {
    compute_in(spec, Room::default())
}

pub fn compute_in(spec: &Spec, room: Room) -> Layout {
    compute_within(spec, room, i32::MAX).expect("no drawing is wider than that")
}

/// The layout, or nothing where it is wider than `most` columns: that is often
/// plain from the sizes of the boxes, long before they have their places.
pub fn compute_within(spec: &Spec, room: Room, most: i32) -> Option<Layout> {
    if let Some(chart) = &spec.chart {
        return Some(chart.layout(spec, room.width)).filter(|layout| layout.width <= most);
    }
    let is_down = spec.direction.is_upright();
    let mut tree = Tree::new(spec);
    let count = spec.nodes.len();
    let index: HashMap<&str, usize> = spec
        .nodes
        .iter()
        .enumerate()
        .map(|(i, node)| (node.id.as_str(), i))
        .collect();

    let group_at = |id: &str| spec.groups.iter().position(|group| group.id == id);
    let end = |id: &str, is_start: bool| match index.get(id) {
        Some(&node) => (node, None),
        None => {
            let group = group_at(id);
            let members = group.map_or(Vec::new(), |group| tree.members(group));
            (stand_in(spec, &members, is_start), group)
        }
    };

    // An edge from a node to itself has no route; the detail panel lists it.
    type End = (usize, Option<usize>);
    let ends: Vec<Option<(End, End)>> = spec
        .edges
        .iter()
        .map(|edge| (edge.from != edge.to).then(|| (end(&edge.from, true), end(&edge.to, false))))
        .collect();

    // Reverse the edges that close a cycle, so the rest is a DAG.
    let mut out = vec![Vec::new(); count];
    for (edge, pair) in ends.iter().enumerate() {
        if let Some(((from, _), (to, _))) = *pair {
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

    // Every edge is a link of its own, from the lower rank to the higher.
    let links: Vec<Link> = ends
        .iter()
        .enumerate()
        .filter_map(|(edge, pair)| {
            let (from, to) = (*pair)?;
            let is_reversed = is_reversed[edge];
            let ((from, from_group), (to, to_group)) =
                if is_reversed { (to, from) } else { (from, to) };
            Some(Link { edge, from, to, is_reversed, from_group, to_group })
        })
        .collect();

    let gap = match (is_down, room.is_tight) {
        (true, false) => 3,
        _ => 1,
    };
    let sides = Sides::new(spec, &links);
    let sizes: Vec<(i32, i32)> = (0..count)
        .map(|i| {
            let (w, h) = node_size(spec, i);
            let (across, along) = if is_down { (w, h) } else { (h, w) };
            (across.max(sides.room(i, is_down)), along)
        })
        .collect();
    let across: Vec<i32> = sizes.iter().map(|size| size.0).collect();
    let rank = rank_nodes(&links, &tree, &across, gap, room.width.filter(|_| is_down));
    // Boxes in one rank stand side by side, and each rank is after the last.
    let mut taken = vec![(0i32, 0i32); rank.iter().max().map_or(0, |last| last + 1)];
    for (&rank, &(across, along)) in rank.iter().zip(&sizes) {
        taken[rank] = (taken[rank].0 + across, taken[rank].1.max(along));
    }
    let least = if is_down {
        taken.iter().map(|rank| rank.0).max().unwrap_or(0)
    } else {
        taken.iter().map(|rank| rank.1).sum()
    };
    if least > most {
        return None;
    }
    tree.set_ranks(&rank);
    let mut vertices: Vec<Vertex> = (0..count)
        .map(|i| {
            let (across, along) = sizes[i];
            Vertex { rank: rank[i], is_node: true, across, along, center: 0.0, across_at: 0, along_at: 0 }
        })
        .collect();
    let dummy = |rank: usize| Vertex {
        rank,
        is_node: false,
        across: 1,
        along: 1,
        center: 0.0,
        across_at: 0,
        along_at: 0,
    };

    // A dummy vertex for each rank a link crosses.
    let mut chains: Vec<Vec<usize>> = Vec::new();
    for &Link { from, to, .. } in &links {
        let mut chain = vec![from];
        for between in rank[from] + 1..rank[to] {
            vertices.push(dummy(between));
            tree.add(tree.between(from, to, between));
            chain.push(vertices.len() - 1);
        }
        chain.push(to);
        chains.push(chain);
    }

    // And one in each rank a group spans with nothing in it.
    for group in tree.inside_out() {
        let (first, last) = tree.span[group];
        let members = tree.members(group);
        for r in first..=last {
            if !members.iter().any(|&v| vertices[v].rank == r) {
                vertices.push(dummy(r));
                tree.add(Some(group));
            }
        }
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

    order_ranks(&mut ranks, &up, &down, &tree);

    // Top to bottom, a label is written to the right of the way in.
    let mut label_gap = vec![0i32; vertices.len()];
    if is_down {
        for link in &links {
            let room = link.label_width(spec).map_or(0, |width| width + 4);
            label_gap[link.to] = label_gap[link.to].max(room.min(MAX_LABEL_GAP));
        }
    }
    // The columns each group has at least for its title.
    let titles: Vec<i32> = (0..tree.len())
        .map(|group| title_of(spec, group).width() as i32)
        .map(|width| room.title.map_or(width, |most| width.min(most)))
        .collect();
    let borders =
        place_across(spec, &links, &tree, &ranks, &up, &down, &label_gap, &mut vertices, &titles, (is_down, gap));
    let margin_across = 2;
    if is_down && vertices.iter().any(|v| v.across_at + v.across > most) {
        return None;
    }

    // Where each link leaves its node and arrives at the other, across the flow.
    let mut leaves = vec![0i32; links.len()];
    let mut arrives = vec![0i32; links.len()];
    let place_slots = |node: &Vertex, slots: &[Slot], toward: &dyn Fn(usize) -> f64, is_near: bool| {
        let middle = node.middle() as f64;
        let mut order: Vec<(f64, usize)> = slots
            .iter()
            .enumerate()
            .map(|(i, slot)| {
                (mean(slot.links.iter().map(|&link| toward(link))).unwrap_or(middle), i)
            })
            .collect();
        order.sort_by(|a, b| a.0.total_cmp(&b.0));
        // A line that is nearly straight is made straight.
        let wanted: Vec<f64> = order
            .iter()
            .map(|&(other, _)| if is_near && (other - middle).abs() <= 2.0 { other } else { middle })
            .collect();
        let steps: Vec<i32> =
            order.iter().map(|&(_, i)| if is_down { slots[i].step } else { 1 }).collect();
        let (low, high) = (node.across_at + 1, node.across_at + node.across - 2);
        let mut at = vec![0; slots.len()];
        for (&(_, i), place) in order.iter().zip(spread(&wanted, &steps, low, high)) {
            at[i] = place;
        }
        at
    };
    for (v, slots) in sides.out.iter().enumerate() {
        let toward = |link: usize| vertices[chains[link][1]].middle() as f64;
        for (slot, at) in slots.iter().zip(place_slots(&vertices[v], slots, &toward, false)) {
            for &link in &slot.links {
                leaves[link] = at;
            }
        }
    }
    for (v, slots) in sides.into.iter().enumerate() {
        let toward = |link: usize| {
            let before = chains[link][chains[link].len() - 2];
            if vertices[before].is_node { leaves[link] } else { vertices[before].middle() }.into()
        };
        for (slot, at) in slots.iter().zip(place_slots(&vertices[v], slots, &toward, true)) {
            for &link in &slot.links {
                arrives[link] = at;
            }
        }
    }

    // The links that cross each gap, as (link, column at the start, at the end).
    let mut crossing: Vec<Vec<(usize, i32, i32)>> = vec![Vec::new(); rank_count];
    for (link, chain) in chains.iter().enumerate() {
        for (n, pair) in chain.windows(2).enumerate() {
            let start = if n == 0 { leaves[link] } else { vertices[pair[0]].middle() };
            let end =
                if n + 2 == chain.len() { arrives[link] } else { vertices[pair[1]].middle() };
            crossing[vertices[pair[0]].rank].push((link, start, end));
        }
    }
    let gaps: Vec<tracks::Gap> = crossing
        .iter()
        .enumerate()
        .map(|(r, crossing)| {
            // Two links on one column at the same end are one line there.
            let mut nets: BTreeMap<i32, Net> = BTreeMap::new();
            for &(_, start, end) in crossing {
                let net = nets.entry(start).or_default();
                net.starts.insert(start);
                net.ends.insert(end);
            }
            let mut joined: Vec<Net> = Vec::new();
            for net in nets.into_values() {
                match joined.iter_mut().find(|other| !other.ends.is_disjoint(&net.ends)) {
                    Some(other) => {
                        other.starts.extend(net.starts);
                        other.ends.extend(net.ends);
                    }
                    None => joined.push(net),
                }
            }
            let is_beside = |group: &usize| tree.span[*group].0 <= r + 1 && tree.span[*group].1 >= r;
            let columns: Vec<i32> = (0..tree.len())
                .filter(is_beside)
                .flat_map(|group| [borders[group].0, borders[group].1])
                // A line that stops at a side has the cell beside it.
                .flat_map(|border| [border - 1, border, border + 1])
                .collect();
            tracks::assign(joined, &columns)
        })
        .collect();

    // Left to right, the counts and the label are written on the line itself.
    let mut start_room = vec![0i32; rank_count];
    let mut end_room = vec![0i32; rank_count];
    // Rows between the lines and the borders that begin after them.
    let mut slack = vec![0i32; rank_count];
    if !is_down {
        for link in &links {
            let edge = &spec.edges[link.edge];
            let (start, end) = link.counts(edge);
            let last = rank[link.to] - 1;
            start_room[rank[link.from]] = start_room[rank[link.from]].max(count_width(start));
            let label = link.label_width(spec).map_or(0, |width| width + 2);
            end_room[last] = end_room[last].max(label + count_width(end));
            if let Some(group) = link.to_group {
                let before = tree.span[group].0.saturating_sub(1);
                slack[before] = slack[before].max(label);
            }
        }
        // A group is as long as its title.
        for group in tree.inside_out() {
            let (first, last) = tree.span[group];
            let own: i32 = (first..=last)
                .map(|r| ranks[r].iter().map(|&v| vertices[v].along).max().unwrap_or(1))
                .sum();
            let short = titles[group] + 4 - own - 3 * (last - first) as i32 - 4;
            start_room[last] = start_room[last].max(short);
        }
    }
    // Between one border and the next a line has a cell to stop in.
    let depth = |group: usize, is_first: bool| 2 * tree.level(group, is_first) - 1;
    // Rows for the borders that end after a rank, and that begin before one.
    let mut closing = vec![0i32; rank_count];
    let mut opening = vec![0i32; rank_count + 1];
    for (group, &(first, last)) in tree.span.iter().enumerate() {
        closing[last] = closing[last].max(depth(group, false));
        opening[first] = opening[first].max(depth(group, true));
    }
    // And one for the end of a line that stops at a border there.
    let mut after_borders = vec![0i32; rank_count];
    let mut before_borders = vec![0i32; rank_count + 1];
    for link in &links {
        if let Some(group) = link.from_group {
            after_borders[tree.span[group].1] = 1;
        }
        if let Some(group) = link.to_group {
            before_borders[tree.span[group].0] = 1;
        }
    }

    // Lines are laid with as few rows as they need, and a gap grows by a row
    // while a label in it has no place.
    let mut routes = Vec::new();
    let mut frames = Vec::new();
    for attempt in 0..=LABEL_ATTEMPTS {
        let mut gap_start = vec![0i32; rank_count];
        let mut rank_ends = vec![(0i32, 0i32); rank_count];
        let mut at = 1 + if opening[0] > 0 { opening[0] + 1 } else { 0 };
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
            rank_ends[r] = (at, at + thickness);
            at += thickness;
            gap_start[r] = at + 1 + start_room[r] + closing[r] + after_borders[r];
            let lines = gaps[r].tracks.max(1) + slack[r] + before_borders[r + 1];
            at = gap_start[r] + lines + opening[r + 1] + end_room[r] + 1;
        }
        frames = (0..tree.len())
            .map(|group| {
                let (first, last) = tree.span[group];
                let start = rank_ends[first].0
                    - if first == 0 { 0 } else { end_room[first - 1] }
                    - 1
                    - depth(group, true);
                let end = rank_ends[last].1 + start_room[last] + depth(group, false);
                let (low, high) = borders[group];
                let (across, along) = (high - low + 1, end - start + 1);
                let rect = if is_down {
                    Rect { x: low, y: start, w: across, h: along }
                } else {
                    Rect { x: start, y: low, w: along, h: across }
                };
                let title = clip(&title_of(spec, group), (rect.w - 4).max(1) as usize);
                Frame { rect, title, title_at: (rect.x + 2, rect.y) }
            })
            .collect();

        routes = links
            .iter()
            .zip(&chains)
            .enumerate()
            .map(|(at, (link, chain))| {
                let columns = (leaves[at], arrives[at]);
                let mut path =
                    route(spec, link, chain, columns, &vertices, &gaps, &gap_start, is_down);
                stop_at_groups(&mut path, link, &frames);
                path
            })
            .collect();
        let boxes: Vec<Rect> = vertices[..count].iter().map(|v| v.rect(is_down)).collect();
        let homeless = place_labels(spec, &boxes, &frames, &mut routes, attempt == LABEL_ATTEMPTS);
        if homeless.is_empty() {
            break;
        }
        let crowded: HashSet<usize> = homeless
            .into_iter()
            .map(|at| {
                let link = &links[at];
                let first = link.to_group.map_or(rank[link.to], |group| tree.span[group].0);
                first.max(rank[link.from] + 1) - 1
            })
            .collect();
        for gap in crowded {
            slack[gap] += 1;
            if opening[gap + 1] > 0 {
                end_room[gap] += 1;
            }
        }
    }

    let nodes: Vec<Rect> = vertices[..count].iter().map(|v| v.rect(is_down)).collect();
    let closed = |&(_, high): &(i32, i32)| high + 1;
    let across_end = vertices.iter().map(|v| v.across_at + v.across).chain(borders.iter().map(closed));
    let across_end = across_end.max().unwrap_or(0);
    let frame_end = frames.iter().map(|frame| {
        if is_down { frame.rect.y + frame.rect.h } else { frame.rect.x + frame.rect.w }
    });
    let along_end = vertices.iter().map(Vertex::end).chain(frame_end).max().unwrap_or(0);
    let mut outside_in = tree.inside_out();
    outside_in.reverse();
    let frames = outside_in.into_iter().map(|group| frames[group].clone()).collect();
    let (mut width, height) = if is_down {
        (across_end + margin_across, along_end + 1)
    } else {
        (along_end + 1, across_end + margin_across)
    };
    for route in &routes {
        for (at, _) in route.cells() {
            width = width.max(at.0 + 2);
        }
        for (at, count) in &route.counts {
            width = width.max(at.0 + count.width() as i32 + 1);
        }
        if let (Some(at), Some(label)) = (route.label_at, &spec.edges[route.edge].label) {
            width = width.max(at.0 + clip(label, MAX_LABEL).width() as i32 + 1);
        }
    }

    let direction = spec.direction;
    let mut layout = Layout { direction, width, height, nodes, routes, frames, marks: None, family: None };
    if direction.is_backward() {
        layout.turn_back(spec);
    }
    place_titles(&mut layout.frames, &layout.routes);
    Some(layout).filter(|layout| layout.width <= most)
}

impl Layout {
    /// Mirrors a layout that was made to run down or right, so that it runs up
    /// or left. Words keep the way they read.
    fn turn_back(&mut self, spec: &Spec) {
        let is_down = self.direction.is_upright();
        let (width, height) = (self.width, self.height);
        // A cell, or the first of a word of `w` cells.
        let cell = |(x, y): (i32, i32), w: i32| {
            if is_down { (x, height - 1 - y) } else { (width - x - w, y) }
        };
        let rect = |rect: &mut Rect| {
            if is_down {
                rect.y = height - rect.y - rect.h;
            } else {
                rect.x = width - rect.x - rect.w;
            }
        };
        self.nodes.iter_mut().for_each(rect);
        self.frames.iter_mut().for_each(|frame| rect(&mut frame.rect));
        for route in &mut self.routes {
            route.corners.iter_mut().for_each(|at| *at = cell(*at, 1));
            for (at, heading) in &mut route.arrows {
                *at = cell(*at, 1);
                *heading = match *heading {
                    Heading::Up if is_down => Heading::Down,
                    Heading::Down if is_down => Heading::Up,
                    Heading::Left if !is_down => Heading::Right,
                    Heading::Right if !is_down => Heading::Left,
                    other => other,
                };
            }
            for (at, count) in &mut route.counts {
                *at = cell(*at, count.width() as i32);
            }
            if let (Some(at), Some(label)) = (&mut route.label_at, &spec.edges[route.edge].label) {
                *at = cell(*at, clip(label, MAX_LABEL).width() as i32);
            }
            for port in route.curves.iter_mut().flat_map(|(from, to)| [from, to]) {
                if is_down {
                    port.y = height as f32 - port.y;
                } else {
                    port.x = width as f32 - port.x;
                }
            }
        }
    }
}

fn title_of(spec: &Spec, group: usize) -> String {
    clip(spec.groups[group].label(), MAX_LABEL)
}

/// Gives every vertex its place across the flow, and returns the places of
/// each group's two borders.
#[allow(clippy::too_many_arguments)]
fn place_across(
    spec: &Spec,
    links: &[Link],
    tree: &Tree,
    ranks: &[Vec<usize>],
    up: &[Vec<usize>],
    down: &[Vec<usize>],
    label_gap: &[i32],
    vertices: &mut [Vertex],
    titles: &[i32],
    (is_down, gap): (bool, i32),
) -> Vec<(i32, i32)> {
    let count = vertices.len();
    let (open, close) = (|group: usize| count + 2 * group, |group: usize| count + 2 * group + 1);
    let place_of = |item: Item| match item {
        Item::Vertex(v) => v,
        Item::Open(group) => open(group),
        Item::Close(group) => close(group),
    };
    // Cells between two neighbours, and what they take up themselves.
    let inside = if is_down { gap.min(2) } else { 0 };
    let space = |a: Item, b: Item| match (a, b) {
        (Item::Vertex(_), Item::Vertex(_)) => gap,
        (Item::Open(_), Item::Vertex(_)) | (Item::Vertex(_), Item::Close(_)) => inside,
        _ => inside.max(1),
    };
    let size = |vertices: &[Vertex], item: Item| match item {
        Item::Vertex(v) => vertices[v].across,
        _ => 1,
    };
    let items: Vec<Vec<Item>> = ranks.iter().map(|rank| tree.items(rank)).collect();

    // How far apart the centres of each rank's vertices are at least.
    let apart: Vec<Vec<f64>> = items
        .iter()
        .map(|items| {
            let mut out = Vec::new();
            let mut last: Option<usize> = None;
            let mut between = 0;
            for (i, &item) in items.iter().enumerate() {
                if i > 0 {
                    between += space(items[i - 1], item);
                }
                let Item::Vertex(v) = item else {
                    between += 1;
                    continue;
                };
                out.push(last.map_or(0.0, |before| {
                    let boxes = (vertices[before].across + vertices[v].across) as f64 / 2.0;
                    (boxes + between as f64).max(label_gap[before] as f64)
                }));
                (last, between) = (Some(v), 0);
            }
            out
        })
        .collect();
    let place = |r: usize, vertices: &mut [Vertex], toward: &dyn Fn(usize) -> Vec<usize>| {
        let rank = &ranks[r];
        let wanted: Vec<f64> = rank
            .iter()
            .map(|&v| {
                mean(toward(v).iter().map(|&n| vertices[n].center)).unwrap_or(vertices[v].center)
            })
            .collect();
        let weight: Vec<f64> =
            rank.iter().map(|&v| if vertices[v].is_node { 1.0 } else { 4.0 }).collect();
        for (&v, center) in rank.iter().zip(settle(&wanted, &weight, &apart[r])) {
            vertices[v].center = center;
        }
    };
    for r in 0..ranks.len() {
        place(r, vertices, &|_| Vec::new());
    }
    for _ in 0..12 {
        for r in 1..ranks.len() {
            place(r, vertices, &|v| up[v].clone());
        }
        for r in (0..ranks.len().saturating_sub(1)).rev() {
            place(r, vertices, &|v| down[v].clone());
        }
    }
    let both = |v: usize| up[v].iter().chain(&down[v]).copied();
    for r in 0..ranks.len() {
        place(r, vertices, &|v| both(v).collect());
    }

    // Whole cells, with the order and the gaps kept in all ranks at once.
    let mut rules = Rules::new(count + 2 * tree.len());
    // Top to bottom, a count beside the last line of a box may stand out of it.
    let mut count_end = vec![0i32; count];
    for link in links.iter().filter(|_| is_down) {
        let (start, end) = link.counts(&spec.edges[link.edge]);
        for (node, count) in [(link.from, start), (link.to, end)] {
            count_end[node] = count_end[node].max(vertices[node].across - 1 + count_width(count));
        }
    }
    for items in &items {
        let mut last: Option<usize> = None;
        for (i, &item) in items.iter().enumerate() {
            if i > 0 {
                let before = items[i - 1];
                let mut by = size(vertices, before) + space(before, item);
                if let Item::Vertex(v) = before {
                    by = by.max(count_end[v]);
                }
                rules.add(place_of(before), place_of(item), by);
            }
            if let Item::Vertex(v) = item {
                if let Some(before) = last.filter(|&before| label_gap[before] > 0) {
                    let middles = vertices[before].across / 2 - vertices[v].across / 2;
                    rules.add(before, v, label_gap[before] + middles);
                }
                last = Some(v);
            }
        }
    }
    if is_down {
        for (group, title) in titles.iter().enumerate() {
            rules.add(open(group), close(group), title + 5);
        }
        // The label of a line that stays in a group is written in it.
        for link in links {
            let Some(width) = link.label_width(spec) else { continue };
            for group in tree.around(link.to) {
                if tree.is_in(link.from, group) {
                    rules.add(link.to, close(group), vertices[link.to].across / 2 + width + 4);
                }
            }
        }
    }
    let members: Vec<Vec<usize>> = (0..tree.len()).map(|group| tree.members(group)).collect();
    let mut wanted: Vec<i32> = vertices
        .iter()
        .map(|vertex| (vertex.center - vertex.across as f64 / 2.0).round() as i32)
        .collect();
    for members in &members {
        let low = members.iter().map(|&v| wanted[v]).min().unwrap_or(0);
        let high = members.iter().map(|&v| wanted[v] + vertices[v].across).max().unwrap_or(0);
        wanted.extend([low - 1 - inside, high + inside]);
    }
    let mut at = rules.settle(&wanted);

    // With borders in the way, each vertex then moves back toward its line.
    let inside_out = tree.inside_out();
    let rounds = if inside_out.is_empty() { 0 } else { 40 };
    for _ in 0..rounds {
        for &group in inside_out.iter().rev() {
            at[open(group)] = rules.moved(&at, open(group), at[open(group)] - 4);
            at[close(group)] = rules.moved(&at, close(group), at[close(group)] + 4);
        }
        for v in 0..count {
            let middle = |n: usize| (at[n] + vertices[n].across / 2) as f64;
            if let Some(target) = mean(both(v).map(middle)) {
                at[v] = rules.moved(&at, v, target.round() as i32 - vertices[v].across / 2);
            }
        }
        for &group in &inside_out {
            at[open(group)] = rules.moved(&at, open(group), i32::MAX / 2);
            at[close(group)] = rules.moved(&at, close(group), i32::MIN / 2);
        }
    }

    let margin = 2 - at.iter().min().copied().unwrap_or(0);
    for (vertex, &at) in vertices.iter_mut().zip(&at) {
        vertex.across_at = at + margin;
    }
    (0..tree.len()).map(|group| (at[open(group)] + margin, at[close(group)] + margin)).collect()
}

/// Cuts a line to or from a group where it meets the group's border.
fn stop_at_groups(route: &mut Route, link: &Link, frames: &[Frame]) {
    if link.from_group.is_none() && link.to_group.is_none() {
        return;
    }
    let cells: Vec<(i32, i32)> = route.cells().into_iter().map(|(cell, _)| cell).collect();
    let start = link.from_group.map_or(0, |group| {
        cells.iter().rposition(|&cell| frames[group].has_inside(cell)).map_or(0, |last| last + 1)
    });
    let end = link.to_group.map_or(cells.len(), |group| {
        let inside = cells[start..].iter().position(|&cell| frames[group].has_inside(cell));
        inside.map_or(cells.len(), |first| start + first)
    });
    // The curves run from rank to rank, so whole ones are cut off first.
    let left = cells[start.saturating_sub(1).min(cells.len() - 1)];
    let entered = cells[end.min(cells.len() - 1)];
    let kept = &cells[start.min(cells.len() - 1)..end.max(start + 1).min(cells.len())];
    let heading = |from: (i32, i32), to: (i32, i32)| match (to.0 - from.0, to.1 - from.1) {
        (1.., _) => Heading::Right,
        (..=-1, _) => Heading::Left,
        (_, ..=-1) => Heading::Up,
        _ => Heading::Down,
    };
    let (first, last) = (kept[0], kept[kept.len() - 1]);
    let old = (route.corners[0], route.corners[route.corners.len() - 1]);
    for (at, way) in &mut route.arrows {
        if *at == old.1 && link.to_group.is_some() {
            (*at, *way) = (last, heading(last, entered));
        } else if *at == old.0 && link.from_group.is_some() {
            (*at, *way) = (first, heading(first, left));
        }
    }

    let point = |(x, y): (i32, i32)| Port { x: x as f32 + 0.5, y: y as f32 + 0.5, is_node: false };
    // Whether a curve runs past a cell, and so is the one to cut there.
    let is_past = |(from, to): &(Port, Port), cell: Port| {
        let holds = |a: f32, b: f32, at: f32| a.min(b) <= at && at <= a.max(b);
        holds(from.x, to.x, cell.x) && holds(from.y, to.y, cell.y)
    };
    if link.from_group.is_some() {
        let cut = point(left);
        let far = route.curves.iter().rposition(|curve| is_past(curve, cut)).unwrap_or(0);
        route.curves.drain(..far);
        route.curves[0].0 = cut;
    }
    if link.to_group.is_some() {
        let cut = point(entered);
        let last = route.curves.len() - 1;
        let near = route.curves.iter().position(|curve| is_past(curve, cut)).unwrap_or(last);
        route.curves.truncate(near + 1);
        route.curves[near].1 = cut;
    }

    let mut corners = vec![first];
    for three in kept.windows(3) {
        let (a, b, c) = (three[0], three[1], three[2]);
        if (b.0 - a.0, b.1 - a.1) != (c.0 - b.0, c.1 - b.1) {
            corners.push(b);
        }
    }
    corners.push(last);
    route.corners = corners;
}

/// Moves each title along its border to where the fewest lines cross it.
fn place_titles(frames: &mut [Frame], routes: &[Route]) {
    let lines: HashSet<(i32, i32)> =
        routes.iter().flat_map(|route| route.cells().into_iter().map(|(cell, _)| cell)).collect();
    for frame in frames {
        let width = frame.title.width() as i32;
        let y = frame.rect.y;
        let last = (frame.rect.x + frame.rect.w - 2 - width).max(frame.rect.x + 2);
        // One cell more on each side, for the blank beside the title.
        let crossed = |x: &i32| (x - 1..=x + width).filter(|&x| lines.contains(&(x, y))).count();
        let x = (frame.rect.x + 2..=last).min_by_key(crossed).unwrap_or(frame.rect.x + 2);
        frame.title_at = (x, y);
    }
}

const LABEL_ATTEMPTS: usize = 4;

/// The path of one link through the gaps it crosses.
#[allow(clippy::too_many_arguments)]
fn route(
    spec: &Spec,
    link: &Link,
    chain: &[usize],
    (leaves, arrives): (i32, i32),
    vertices: &[Vertex],
    gaps: &[tracks::Gap],
    gap_start: &[i32],
    is_down: bool,
) -> Route {
    let to_cell = |across: i32, along: i32| if is_down { (across, along) } else { (along, across) };
    let to_point = |across: f32, along: f32| if is_down { (across, along) } else { (along, across) };
    let mut corners = Vec::new();
    let mut curves = Vec::new();
    for (n, pair) in chain.windows(2).enumerate() {
        let (from, to) = (&vertices[pair[0]], &vertices[pair[1]]);
        let start = if n == 0 { leaves } else { from.middle() };
        let end = if n + 2 == chain.len() { arrives } else { to.middle() };
        corners.push(to_cell(start, from.end()));
        let mut column = start;
        for (track, next) in gaps[from.rank].path(start, end) {
            let along = gap_start[from.rank] + track;
            corners.push(to_cell(column, along));
            corners.push(to_cell(next, along));
            column = next;
        }
        corners.push(to_cell(end, to.along_at - 1));
        let first = to_point(start as f32 + 0.5, from.end() as f32);
        let last = to_point(end as f32 + 0.5, to.along_at as f32);
        curves.push((
            Port { x: first.0, y: first.1, is_node: from.is_node },
            Port { x: last.0, y: last.1, is_node: to.is_node },
        ));
    }

    let edge = &spec.edges[link.edge];
    let (first, last) = (corners[0], corners[corners.len() - 1]);
    let (at_start, at_end) = link.heads(edge);
    let mut arrows = Vec::new();
    if at_start {
        arrows.push((first, if is_down { Heading::Up } else { Heading::Left }));
    }
    if at_end {
        arrows.push((last, if is_down { Heading::Down } else { Heading::Right }));
    }
    let mut counts = Vec::new();
    let (start, end) = link.counts(edge);
    if let Some(count) = start {
        let at = if is_down || at_start { (first.0 + 1, first.1) } else { first };
        counts.push((at, clip(count, MAX_COUNT)));
    }
    if let Some(count) = end {
        let count = clip(count, MAX_COUNT);
        let at = if is_down {
            (last.0 + 1, last.1)
        } else {
            (last.0 + 1 - count.width() as i32 - at_end as i32, last.1)
        };
        counts.push((at, count));
    }
    Route { edge: link.edge, corners, curves, arrows, counts, label_at: None }
}

/// Finds each label a place where it can only be read as its own edge's: on or
/// beside a stretch of line no other edge uses. Returns the routes whose label
/// has none; with `is_last` such a label is written over other lines instead.
fn place_labels(
    spec: &Spec,
    boxes: &[Rect],
    frames: &[Frame],
    routes: &mut [Route],
    is_last: bool,
) -> Vec<usize> {
    type Cell = (i32, i32);
    let paths: Vec<Vec<(Cell, u8)>> = routes.iter().map(Route::cells).collect();
    let mut users: HashMap<Cell, usize> = HashMap::new();
    for &(cell, _) in paths.iter().flatten() {
        *users.entry(cell).or_default() += 1;
    }
    let mut written: HashSet<Cell> = frames.iter().flat_map(Frame::border).collect();
    for route in routes.iter() {
        written.extend(route.arrows.iter().map(|&(cell, _)| cell));
        for ((x, y), count) in &route.counts {
            written.extend((0..count.width() as i32).map(|n| (x + n, *y)));
        }
    }
    let is_boxed = |(x, y): Cell| {
        boxes.iter().any(|b| x >= b.x && x < b.x + b.w && y >= b.y && y < b.y + b.h)
    };

    let mut homeless = Vec::new();
    for (at, route) in routes.iter_mut().enumerate() {
        let Some(label) = &spec.edges[route.edge].label else { continue };
        let width = clip(label, MAX_LABEL).width() as i32;
        let is_clear = |x: i32, y: i32| {
            x >= 0
                && !users.contains_key(&(x, y))
                && !written.contains(&(x, y))
                && !is_boxed((x, y))
        };
        // The cells of this edge alone, from its far end back.
        let own = |cell: Cell, joins: u8, wanted: u8| {
            joins == wanted && users[&cell] == 1 && !written.contains(&cell)
        };
        let upright: Vec<Cell> = paths[at]
            .iter()
            .rev()
            .filter(|&&(cell, joins)| own(cell, joins, UP | DOWN))
            .map(|&(cell, _)| cell)
            .collect();
        let level: HashSet<Cell> = paths[at]
            .iter()
            .filter(|&&(cell, joins)| own(cell, joins, LEFT | RIGHT))
            .map(|&(cell, _)| cell)
            .collect();

        let on_line = paths[at].iter().rev().find_map(|&((x, y), _)| {
            let is_start = level.contains(&(x, y)) && !level.contains(&(x - 1, y));
            let length = (x..).take_while(|&x| level.contains(&(x, y))).count() as i32;
            (is_start && length >= width + 2).then(|| (x + (length - width) / 2, y))
        });
        let beside = || {
            upright.iter().find_map(|&(x, y)| {
                if (x + 1..=x + 2 + width).all(|x| is_clear(x, y)) {
                    Some((x + 2, y))
                } else if (x - 2 - width..x).all(|x| is_clear(x, y)) {
                    Some((x - 1 - width, y))
                } else {
                    None
                }
            })
        };
        let across = || {
            upright.iter().find_map(|&(x, y)| {
                let left = x - width / 2;
                let has_ends = upright.contains(&(x, y - 1)) && upright.contains(&(x, y + 1));
                (has_ends && (left - 1..=left + width).all(|c| c == x || is_clear(c, y)))
                    .then_some((left, y))
            })
        };
        let mut place = on_line.or_else(beside).or_else(across);
        if place.is_none() && is_last {
            let is_free = |x: i32, y: i32| {
                x >= 0 && (x..x + width).all(|x| !written.contains(&(x, y)) && !is_boxed((x, y)))
            };
            place = paths[at].iter().rev().find_map(|&((x, y), _)| {
                [x + 2, x - 1 - width, x - width / 2]
                    .into_iter()
                    .find(|&x| is_free(x, y))
                    .map(|x| (x, y))
            });
        }
        match place {
            Some((x, y)) => written.extend((x..x + width).map(|x| (x, y))),
            None => homeless.push(at),
        }
        route.label_at = place;
    }
    if is_last {
        homeless.clear();
    }
    homeless
}

/// Orders each rank to cross as few links as the sweeps can find.
fn order_ranks(ranks: &mut [Vec<usize>], up: &[Vec<usize>], down: &[Vec<usize>], tree: &Tree) {
    let places = |ranks: &[Vec<usize>]| -> Vec<f64> {
        let mut at = vec![0.0; up.len()];
        for rank in ranks {
            rank.iter().enumerate().for_each(|(i, &v)| at[v] = i as f64);
        }
        at
    };
    let crossings = |ranks: &[Vec<usize>]| -> usize {
        let at = places(ranks);
        let mut total = 0;
        for rank in ranks {
            let links: Vec<(f64, f64)> = rank
                .iter()
                .flat_map(|&v| down[v].iter().map(move |&to| (v, to)))
                .map(|(v, to)| (at[v], at[to]))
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

    // Where each group stands among the others, as a share of the way across.
    let members: Vec<Vec<usize>> = (0..tree.len()).map(|group| tree.members(group)).collect();
    let group_keys = |ranks: &[Vec<usize>]| -> Vec<f64> {
        let mut share = vec![0.0; up.len()];
        for rank in ranks {
            for (i, &v) in rank.iter().enumerate() {
                share[v] = (i as f64 + 0.5) / rank.len() as f64;
            }
        }
        members.iter().map(|all| mean(all.iter().map(|&v| share[v])).unwrap_or(0.0)).collect()
    };
    let (keys, among) = (places(ranks), group_keys(ranks));
    for rank in ranks.iter_mut() {
        *rank = tree.arrange(rank, &keys, &among);
    }

    let mut best = ranks.to_vec();
    let mut fewest = crossings(ranks);
    for sweep in 0..24 {
        let among = group_keys(ranks);
        let is_downward = sweep % 2 == 0;
        for n in 0..ranks.len() {
            // The first rank only follows the order of the groups.
            let r = if is_downward { n } else { ranks.len() - 1 - n };
            let at = places(ranks);
            let toward = if is_downward { up } else { down };
            let mut keys = at.clone();
            for &v in ranks[r].iter().filter(|_| n > 0) {
                keys[v] = mean(toward[v].iter().map(|&other| at[other])).unwrap_or(at[v]);
            }
            ranks[r] = tree.arrange(&ranks[r], &keys, &among);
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

/// The tile over the border from this one, nearest to its middle, or else the
/// nearest thing that way.
fn tile_beside(nodes: &[Rect], from: usize, heading: Heading) -> Option<usize> {
    // Each as a start and an end along the way, and a start and an end across.
    let turned = |rect: &Rect| {
        let (across, down) = ((rect.x, rect.x + rect.w - 1), (2 * rect.y, 2 * (rect.y + rect.h - 1)));
        match heading {
            Heading::Right => (across, down),
            Heading::Left => ((-across.1, -across.0), down),
            Heading::Down => (down, across),
            Heading::Up => ((-down.1, -down.0), across),
        }
    };
    let (along, side) = turned(&nodes[from]);
    let others = nodes.iter().enumerate().filter(|&(at, _)| at != from);
    let ahead = others.filter_map(|(at, rect)| {
        let (to, other) = turned(rect);
        let gap = to.0 - along.1;
        let aside = (other.0 - side.1).max(side.0 - other.1).max(0);
        let off = (other.0 + other.1 - side.0 - side.1).abs();
        (gap >= 0).then_some((gap + 2 * aside, off, at))
    });
    ahead.min().map(|(_, _, at)| at)
}

/// The node the selection moves to from `from` when an arrow key is pressed.
pub fn neighbor(layout: &Layout, from: usize, heading: Heading) -> Option<usize> {
    if let Some(family) = &layout.family {
        return family.neighbor(&layout.nodes, from, heading);
    }
    if layout.marks.iter().flatten().any(|mark| matches!(mark.shape, Shape::Tile { .. })) {
        return tile_beside(&layout.nodes, from, heading);
    }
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
        if layout.marks.is_some() {
            // The parts of a chart are wide and flat, or side by side: one is
            // straight ahead if any of it is, and the next in line is nearest.
            let apart = |a: i32, a_size: i32, b: i32, b_size: i32| {
                (a - (b + b_size - 1)).max(b - (a + a_size - 1)).max(0) as f32
            };
            let own = &layout.nodes[from];
            let aside = match heading {
                Heading::Left | Heading::Right => 2.0 * apart(own.y, own.h, rect.y, rect.h),
                Heading::Up | Heading::Down => apart(own.x, own.w, rect.x, rect.w),
            };
            let score = forward + aside * 0.05;
            if best.is_none_or(|(least, _)| score < least) {
                best = Some((score, i));
            }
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
    use crate::spec::Group;

    fn spec(json: &str) -> Spec {
        Spec::parse(json).unwrap()
    }

    fn overlaps(a: &Rect, b: &Rect) -> bool {
        a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h
    }

    #[test]
    fn nodes_never_overlap_in_either_direction() {
        let text = include_str!("../examples/services.json");
        for direction in ["TB", "LR", "BT", "RL"] {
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
        assert_eq!(layout.routes[2].arrows[0].1, Heading::Up);
    }

    #[test]
    fn up_and_left_put_the_first_node_last() {
        for (direction, heading) in [("BT", Heading::Up), ("RL", Heading::Left)] {
            let spec = Spec::parse(&format!("flowchart {direction}\na -->|yes| b")).unwrap();
            let layout = compute(&spec);
            let (a, b) = (layout.nodes[0].center(), layout.nodes[1].center());
            assert!(if direction == "BT" { a.1 > b.1 } else { a.0 > b.0 });
            assert_eq!(layout.routes[0].arrows[0].1, heading);
        }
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

    /// Diagrams no one chose, the same on every run.
    fn random_specs(count: usize) -> Vec<Spec> {
        let mut state = 7u64;
        let mut pick = move |below: usize| {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (state >> 33) as usize % below
        };
        (0..count)
            .map(|n| {
                let nodes = 2 + pick(9);
                let mut spec = Spec {
                    direction: match (n % 2 == 0, n % 5 == 0) {
                        (true, false) => Direction::TopBottom,
                        (true, true) => Direction::BottomTop,
                        (false, false) => Direction::LeftRight,
                        (false, true) => Direction::RightLeft,
                    },
                    ..Spec::default()
                };
                for i in 0..nodes {
                    spec.nodes.push(Node {
                        id: format!("n{i}"),
                        label: Some("x".repeat(1 + pick(14))),
                        rows: vec!["id uuid".to_string(); pick(3)],
                        ..Node::default()
                    });
                }
                // Half of them have groups, some inside others.
                let groups = if n % 4 < 2 { 0 } else { 1 + pick(4) };
                for g in 0..groups {
                    spec.groups.push(Group {
                        id: format!("g{g}"),
                        label: Some("G".repeat(pick(16))),
                        parent: (g > 0 && pick(2) == 0).then(|| format!("g{}", pick(g))),
                        detail: None,
                    });
                }
                for node in &mut spec.nodes {
                    node.group = (groups > 0 && pick(4) > 0).then(|| format!("g{}", pick(groups)));
                }
                spec.complete_groups().unwrap();
                for _ in 0..pick(nodes * 2) {
                    let mut end = || match spec.groups.get(pick(groups * 3 + 1)) {
                        Some(group) => group.id.clone(),
                        None => format!("n{}", pick(nodes)),
                    };
                    let (from, to) = (end(), end());
                    let is_group = |id: &str| spec.group(id).is_some();
                    if (is_group(&from) && spec.is_within(&to, &from))
                        || (is_group(&to) && spec.is_within(&from, &to))
                    {
                        continue;
                    }
                    let ends = [is_group(&from), is_group(&to)];
                    let mut count = |at: usize| {
                        let count = ["1", "0..1", "0..*"].get(pick(9)).filter(|_| !ends[at]);
                        count.map(|count| count.to_string())
                    };
                    let (from_count, to_count) = (count(0), count(1));
                    spec.edges.push(Edge {
                        from,
                        to,
                        label: (pick(3) == 0).then(|| "y".repeat(1 + pick(9))),
                        from_count,
                        to_count,
                        arrow: [None, Some(Arrow::Both), Some(Arrow::None), Some(Arrow::Back)][pick(4)],
                        head: [Head::Arrow, Head::Triangle][pick(2)],
                        stroke: [Stroke::Solid, Stroke::Dotted, Stroke::Thick][pick(3)],
                        ..Edge::default()
                    });
                }
                spec
            })
            .collect()
    }

    /// The random diagrams, laid out with all the room there is and with less.
    fn random_layouts() -> impl Iterator<Item = (usize, Spec, Layout)> {
        random_specs(2000).into_iter().enumerate().map(|(n, spec)| {
            let room = [
                Room::default(),
                Room { is_tight: true, ..Room::default() },
                Room { is_tight: true, width: Some(40), title: Some(8) },
            ][n / 4 % 3];
            let layout = compute_in(&spec, room);
            (n, spec, layout)
        })
    }

    /// The groups of edges whose lines meet, by index into the routes.
    fn joined(layout: &Layout) -> Vec<Vec<usize>> {
        let mut at: HashMap<(i32, i32), Vec<(usize, u8)>> = HashMap::new();
        for (i, route) in layout.routes.iter().enumerate() {
            for (cell, joins) in route.cells() {
                at.entry(cell).or_default().push((i, joins));
            }
        }
        let mut group: Vec<usize> = (0..layout.routes.len()).collect();
        for users in at.values() {
            for &(a, a_joins) in users {
                for &(b, b_joins) in users {
                    let both = [a_joins, b_joins];
                    let is_crossing = both == [UP | DOWN, LEFT | RIGHT] || both == [LEFT | RIGHT, UP | DOWN];
                    if !is_crossing && group[a] != group[b] {
                        let (old, new) = (group[a], group[b]);
                        group.iter_mut().filter(|g| **g == old).for_each(|g| *g = new);
                    }
                }
            }
        }
        (0..group.len())
            .map(|g| (0..group.len()).filter(|&i| group[i] == g).collect::<Vec<_>>())
            .filter(|members| !members.is_empty())
            .collect()
    }

    #[test]
    fn lines_meet_only_where_every_edge_has_the_same_end() {
        for (n, spec, layout) in random_layouts() {
            for group in joined(&layout) {
                let edges: Vec<&Edge> =
                    group.iter().map(|&i| &spec.edges[layout.routes[i].edge]).collect();
                assert!(
                    edges.iter().all(|edge| edge.from == edges[0].from)
                        || edges.iter().all(|edge| edge.to == edges[0].to),
                    "diagram {n}: {edges:?} read as one"
                );
            }
        }
    }

    #[test]
    fn two_sources_of_one_node_do_not_seem_to_share_their_other_targets() {
        let spec = spec(
            r#"{"nodes":[{"id":"a"},{"id":"b"},{"id":"c"},{"id":"d"}],
                "edges":[{"from":"a","to":"c"},{"from":"b","to":"d"},{"from":"b","to":"c"}]}"#,
        );
        assert_eq!(joined(&compute(&spec)).len(), 2);
    }

    #[test]
    fn lines_and_words_stay_out_of_the_boxes_and_inside_the_drawing() {
        for (n, spec, layout) in random_layouts() {
            let check = |(x, y): (i32, i32)| {
                assert!(x >= 0 && y >= 0 && x < layout.width && y < layout.height, "diagram {n}");
                let is_boxed = layout
                    .nodes
                    .iter()
                    .any(|b| x >= b.x && x < b.x + b.w && y >= b.y && y < b.y + b.h);
                assert!(!is_boxed, "diagram {n}: ({x}, {y}) is in a box");
            };
            for route in &layout.routes {
                route.cells().into_iter().for_each(|(cell, _)| check(cell));
                let label = spec.edges[route.edge].label.as_deref().unwrap_or("");
                let words = route.counts.iter().map(|(at, text)| (*at, text.as_str()));
                for ((x, y), text) in words.chain(route.label_at.map(|at| (at, label))) {
                    (0..text.len() as i32).for_each(|i| check((x + i, y)));
                }
            }
        }
    }

    #[test]
    fn a_group_holds_its_members_and_nothing_else() {
        for (n, spec, layout) in random_layouts() {
            assert_eq!(layout.frames.len(), spec.groups.len());
            let covers = |a: &Rect, b: &Rect| {
                a.x < b.x && a.y < b.y && a.x + a.w > b.x + b.w && a.y + a.h > b.y + b.h
            };
            let mut tree = Tree::new(&spec).inside_out();
            tree.reverse();
            for (&group, frame) in tree.iter().zip(&layout.frames) {
                let id = &spec.groups[group].id;
                assert!(frame.rect.x >= 0 && frame.rect.y >= 0, "diagram {n}");
                assert!(frame.rect.x + frame.rect.w <= layout.width, "diagram {n}");
                assert!(frame.rect.y + frame.rect.h <= layout.height, "diagram {n}");
                let nodes = spec.nodes.iter().zip(&layout.nodes).map(|(node, rect)| (&node.id, rect));
                let others = tree.iter().zip(&layout.frames);
                let others = others.map(|(&other, frame)| (&spec.groups[other].id, &frame.rect));
                for (other, rect) in nodes.chain(others).filter(|(other, _)| *other != id) {
                    if spec.is_within(other, id) {
                        assert!(covers(&frame.rect, rect), "diagram {n}: {other} is not in {id}");
                    } else if !spec.is_within(id, other) {
                        assert!(!overlaps(&frame.rect, rect), "diagram {n}: {other} is in {id}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_line_crosses_a_border_and_never_runs_along_it() {
        for (n, _, layout) in random_layouts() {
            for frame in &layout.frames {
                let Rect { x, y, w, h } = frame.rect;
                for ((cx, cy), joins) in layout.routes.iter().flat_map(Route::cells) {
                    let is_side = (cx == x || cx == x + w - 1) && cy >= y && cy < y + h;
                    let is_level = (cy == y || cy == y + h - 1) && cx >= x && cx < x + w;
                    assert!(!is_side || joins == LEFT | RIGHT, "diagram {n}: along a side");
                    assert!(!is_level || joins == UP | DOWN, "diagram {n}: along a top or bottom");
                }
            }
        }
    }

    #[test]
    fn a_line_to_a_group_stops_at_its_border() {
        let spec = Spec::parse("flowchart TD\na --> two\nsubgraph two\nb --> c\nend\ntwo --> d").unwrap();
        let layout = compute(&spec);
        let frame = layout.frames[0].rect;
        let into = layout.routes.iter().find(|route| spec.edges[route.edge].to == "two").unwrap();
        assert_eq!(into.arrows[0].0 .1, frame.y - 1);
        let out = layout.routes.iter().find(|route| spec.edges[route.edge].from == "two").unwrap();
        assert_eq!(out.corners[0].1, frame.y + frame.h);
    }

    #[test]
    fn a_count_beside_a_short_box_stays_out_of_the_tall_one_next_to_it() {
        let spec = Spec::parse(
            r#"{"nodes":[{"id":"a"},{"id":"tall","rows":["1","2","3","4","5","6"]},{"id":"b"},{"id":"c"}],
                "edges":[{"from":"a","to":"b","from_count":"0..1234"},{"from":"tall","to":"c"}]}"#,
        )
        .unwrap();
        let layout = compute_in(&spec, Room { is_tight: true, ..Room::default() });
        let ((x, _), count) = &layout.routes[0].counts[0];
        assert!(x + count.len() as i32 <= layout.nodes[1].x);
    }

    #[test]
    fn every_label_and_count_is_legible() {
        for (n, spec, layout) in random_layouts() {
            let mut written: HashSet<_> = layout.frames.iter().flat_map(Frame::border).collect();
            // Edges that leave together share the count where they do.
            let mut seen = HashSet::new();
            for route in &layout.routes {
                let label = spec.edges[route.edge].label.as_deref().unwrap_or("");
                assert_eq!(route.label_at.is_some(), !label.is_empty(), "diagram {n}");
                let counts = route.counts.iter().filter(|count| seen.insert(*count));
                let words = counts.map(|(at, text)| (*at, text.as_str()));
                for ((x, y), text) in words.chain(route.label_at.map(|at| (at, label))) {
                    for i in 0..text.len() as i32 {
                        assert!(written.insert((x + i, y)), "diagram {n}: {text} is written over");
                    }
                }
            }
        }
    }
}
