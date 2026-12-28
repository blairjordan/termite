//! Boxes drawn round groups of nodes.
//!
//! A group's border is one position on each side for every rank it spans, and
//! in each of those ranks its members stand together, in an order of groups
//! that is the same in all ranks. That makes every group a rectangle with only
//! its own members in it, and lines cross a border only at a right angle.

use crate::spec::Spec;
use std::collections::HashMap;

/// Which group each node or vertex is in, and which group each group is in.
#[derive(Debug, Clone, Default)]
pub struct Tree {
    parent: Vec<Option<usize>>,
    of: Vec<Option<usize>>,
    /// The first and the last rank a group has a member in.
    pub span: Vec<(usize, usize)>,
}

impl Tree {
    pub fn new(spec: &Spec) -> Self {
        let index: HashMap<&str, usize> =
            spec.groups.iter().enumerate().map(|(i, group)| (group.id.as_str(), i)).collect();
        let find = |id: &Option<String>| id.as_deref().and_then(|id| index.get(id).copied());
        Tree {
            parent: spec.groups.iter().map(|group| find(&group.parent)).collect(),
            of: spec.nodes.iter().map(|node| find(&node.group)).collect(),
            span: Vec::new(),
        }
    }

    pub fn len(&self) -> usize {
        self.parent.len()
    }

    /// The groups a vertex is in, the innermost first.
    pub fn around(&self, vertex: usize) -> Vec<usize> {
        std::iter::successors(self.of[vertex], |&group| self.parent[group]).collect()
    }

    pub fn is_in(&self, vertex: usize, group: usize) -> bool {
        self.around(vertex).contains(&group)
    }

    pub fn members(&self, group: usize) -> Vec<usize> {
        (0..self.of.len()).filter(|&vertex| self.is_in(vertex, group)).collect()
    }

    fn children(&self, parent: Option<usize>) -> Vec<usize> {
        (0..self.len()).filter(|&group| self.parent[group] == parent).collect()
    }

    /// Each set of groups directly inside the same group, or inside none.
    pub fn siblings(&self) -> Vec<Vec<usize>> {
        std::iter::once(None).chain((0..self.len()).map(Some)).map(|at| self.children(at)).collect()
    }

    /// All groups, each after the groups inside it.
    pub fn inside_out(&self) -> Vec<usize> {
        let depth =
            |group: usize| std::iter::successors(Some(group), |&at| self.parent[at]).count();
        let mut order: Vec<usize> = (0..self.len()).collect();
        order.sort_by_key(|&group| std::cmp::Reverse(depth(group)));
        order
    }

    pub fn set_ranks(&mut self, rank: &[usize]) {
        self.span = (0..self.len())
            .map(|group| {
                let ranks = || self.members(group).into_iter().map(|node| rank[node]);
                (ranks().min().unwrap_or(0), ranks().max().unwrap_or(0))
            })
            .collect();
    }

    pub fn add(&mut self, group: Option<usize>) {
        self.of.push(group);
    }

    /// The group a line from one node to another is in at a rank between them:
    /// it leaves the first node's groups where they end, and enters the
    /// other's where they begin.
    pub fn between(&self, from: usize, to: usize, rank: usize) -> Option<usize> {
        let (leaving, entering) = (self.around(from), self.around(to));
        let left = leaving
            .iter()
            .find(|group| !entering.contains(group) && self.span[**group].1 >= rank);
        let entered = entering
            .iter()
            .find(|group| !leaving.contains(group) && self.span[**group].0 <= rank);
        let shared = leaving.iter().find(|group| entering.contains(group));
        left.or(entered).or(shared).copied()
    }

    /// How many borders stand between a group's own and its first rank, or its
    /// last, its own counted.
    pub fn level(&self, group: usize, is_first: bool) -> i32 {
        let end = |at: usize| if is_first { self.span[at].0 } else { self.span[at].1 };
        self.children(Some(group))
            .into_iter()
            .filter(|&child| end(child) == end(group))
            .map(|child| self.level(child, is_first))
            .max()
            .unwrap_or(0)
            + 1
    }

    /// One rank in the order of `key`, with the members of a group together
    /// and groups in the order of `group_key`.
    pub fn arrange(&self, rank: &[usize], key: &[f64], group_key: &[f64]) -> Vec<usize> {
        let mut out = Vec::with_capacity(rank.len());
        self.arrange_in(None, rank, key, group_key, &mut out);
        out
    }

    fn arrange_in(
        &self,
        parent: Option<usize>,
        rank: &[usize],
        key: &[f64],
        group_key: &[f64],
        out: &mut Vec<usize>,
    ) {
        // A vertex on its own, or a group and its members in this rank.
        let mut items: Vec<(f64, Option<usize>, Vec<usize>)> = Vec::new();
        for &vertex in rank {
            let around = self.around(vertex);
            let child = match parent {
                None => around.last().copied(),
                Some(parent) => {
                    let depth = around.iter().position(|&group| group == parent).unwrap_or(0);
                    depth.checked_sub(1).map(|at| around[at])
                }
            };
            match items.iter_mut().find(|(_, group, _)| child.is_some() && *group == child) {
                Some((_, _, members)) => members.push(vertex),
                None => items.push((key[vertex], child, vec![vertex])),
            }
        }
        for (at, group, members) in &mut items {
            if group.is_some() {
                *at = members.iter().map(|&vertex| key[vertex]).sum::<f64>() / members.len() as f64;
            }
        }
        // The groups keep their own order over the places they would have.
        let mut places: Vec<f64> =
            items.iter().filter(|(_, group, _)| group.is_some()).map(|(at, _, _)| *at).collect();
        places.sort_by(f64::total_cmp);
        let mut order: Vec<usize> = (0..items.len()).filter(|&i| items[i].1.is_some()).collect();
        order.sort_by(|&a, &b| {
            let of = |i: usize| items[i].1.map_or(0.0, |group| group_key[group]);
            of(a).total_cmp(&of(b)).then(items[a].1.cmp(&items[b].1))
        });
        for (&i, &place) in order.iter().zip(&places) {
            items[i].0 = place;
        }
        let tie = |group: Option<usize>| (group, group.map_or(0.0, |group| group_key[group]));
        items.sort_by(|a, b| {
            let ((a_group, a_key), (b_group, b_key)) = (tie(a.1), tie(b.1));
            a.0.total_cmp(&b.0).then(a_key.total_cmp(&b_key)).then(a_group.cmp(&b_group))
        });
        for (_, group, members) in items {
            match group {
                Some(_) => self.arrange_in(group, &members, key, group_key, out),
                None => out.extend(members),
            }
        }
    }
}

/// One thing that has a place across the flow.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Item {
    Vertex(usize),
    /// The border a group begins with, and the one it ends with.
    Open(usize),
    Close(usize),
}

impl Tree {
    /// A rank's vertices with the borders between them, in order.
    pub fn items(&self, rank: &[usize]) -> Vec<Item> {
        let mut items = Vec::new();
        let mut open: Vec<usize> = Vec::new();
        for &vertex in rank {
            let mut around = self.around(vertex);
            around.reverse();
            while open.last().is_some_and(|group| !around.contains(group)) {
                items.extend(open.pop().map(Item::Close));
            }
            for &group in &around[open.len()..] {
                items.push(Item::Open(group));
            }
            open = around;
            items.push(Item::Vertex(vertex));
        }
        items.extend(open.into_iter().rev().map(Item::Close));
        items
    }
}

/// Places that each have to be some cells after others.
#[derive(Debug, Default)]
pub struct Rules {
    before: Vec<Vec<(usize, i32)>>,
    after: Vec<Vec<(usize, i32)>>,
}

impl Rules {
    pub fn new(count: usize) -> Self {
        Rules { before: vec![Vec::new(); count], after: vec![Vec::new(); count] }
    }

    /// Puts `second` at least `by` cells after `first`.
    pub fn add(&mut self, first: usize, second: usize, by: i32) {
        self.before[second].push((first, by));
        self.after[first].push((second, by));
    }

    fn low(&self, at: &[i32], place: usize) -> Option<i32> {
        self.before[place].iter().map(|&(other, by)| at[other] + by).max()
    }

    fn high(&self, at: &[i32], place: usize) -> Option<i32> {
        self.after[place].iter().map(|&(other, by)| at[other] - by).min()
    }

    /// As near to `target` as the places round it allow.
    pub fn moved(&self, at: &[i32], place: usize, target: i32) -> i32 {
        let target = self.high(at, place).map_or(target, |high| target.min(high));
        self.low(at, place).map_or(target, |low| target.max(low))
    }

    /// Places that keep every rule and are near to the ones wanted.
    ///
    /// Pushing everything one way keeps the rules, and so does pushing
    /// everything the other way; the middle of the two then does as well.
    pub fn settle(&self, wanted: &[i32]) -> Vec<i32> {
        let mut waiting: Vec<usize> = self.before.iter().map(Vec::len).collect();
        let mut order: Vec<usize> = (0..wanted.len()).filter(|&at| waiting[at] == 0).collect();
        let mut next = 0;
        while next < order.len() {
            for &(other, _) in &self.after[order[next]] {
                waiting[other] -= 1;
                if waiting[other] == 0 {
                    order.push(other);
                }
            }
            next += 1;
        }
        let (mut late, mut early) = (wanted.to_vec(), wanted.to_vec());
        for &at in &order {
            late[at] = self.low(&late, at).map_or(late[at], |low| late[at].max(low));
        }
        for &at in order.iter().rev() {
            early[at] = self.high(&early, at).map_or(early[at], |high| early[at].min(high));
        }
        late.iter().zip(&early).map(|(a, b)| (a + b).div_euclid(2)).collect()
    }
}
