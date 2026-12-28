//! The diagram a caller hands in: nodes, edges and a direction.

use crate::charts::Chart;
use crate::mermaid;
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
pub enum Direction {
    /// Ranks run top to bottom.
    #[default]
    #[serde(rename = "TB", alias = "tb", alias = "down", alias = "TD")]
    TopBottom,
    /// Ranks run left to right.
    #[serde(rename = "LR", alias = "lr", alias = "right")]
    LeftRight,
    #[serde(rename = "BT", alias = "bt", alias = "up")]
    BottomTop,
    #[serde(rename = "RL", alias = "rl", alias = "left")]
    RightLeft,
}

impl Direction {
    /// Reads Mermaid's name for a direction.
    pub fn named(name: &str) -> Result<Self> {
        Ok(match name {
            "" | "TB" | "TD" | "v" => Direction::TopBottom,
            "BT" | "^" => Direction::BottomTop,
            "LR" | ">" => Direction::LeftRight,
            "RL" | "<" => Direction::RightLeft,
            _ => bail!("\"{name}\" is not a direction"),
        })
    }

    /// Whether a rank runs across the page, and the next is above or below.
    pub fn is_upright(self) -> bool {
        matches!(self, Direction::TopBottom | Direction::BottomTop)
    }

    /// Whether the first rank is at the bottom or on the right.
    pub fn is_backward(self) -> bool {
        matches!(self, Direction::BottomTop | Direction::RightLeft)
    }
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct Node {
    pub id: String,
    #[serde(default)]
    pub label: Option<String>,
    /// Free text such as `service`, `database` or `queue`; it picks the colour.
    #[serde(default)]
    pub kind: Option<String>,
    /// Longer text shown in the detail panel when the node is selected.
    #[serde(default)]
    pub detail: Option<String>,
    /// Lines listed inside the box, such as an entity's columns.
    #[serde(default, alias = "fields")]
    pub rows: Vec<String>,
    /// The id of the group the node is in.
    #[serde(default)]
    pub group: Option<String>,
    /// The label broken into lines, where it is drawn in less room.
    #[serde(skip)]
    pub lines: Vec<String>,
    /// The columns there are for the kind: a longer one is left out, as the
    /// colour shows it too.
    #[serde(skip)]
    pub kind_width: Option<usize>,
}

impl Node {
    pub fn label(&self) -> &str {
        self.label.as_deref().unwrap_or(&self.id)
    }
}

/// A box drawn round nodes, such as a Mermaid subgraph.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct Group {
    pub id: String,
    #[serde(default)]
    pub label: Option<String>,
    /// The id of the group this one is in.
    #[serde(default)]
    pub parent: Option<String>,
    /// Longer text shown in the detail panel of the nodes inside.
    #[serde(default)]
    pub detail: Option<String>,
}

impl Group {
    pub fn label(&self) -> &str {
        self.label.as_deref().unwrap_or(&self.id)
    }
}

/// Which ends of an edge have an arrowhead.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Arrow {
    Forward,
    Back,
    None,
    Both,
}

/// What an arrowhead looks like.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Head {
    #[default]
    Arrow,
    /// A class and the one it extends.
    Triangle,
    /// A whole and a part that is only its own.
    Diamond,
    /// A whole and a part that others may have too.
    OpenDiamond,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Stroke {
    #[default]
    Solid,
    Dotted,
    Thick,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct Edge {
    pub from: String,
    pub to: String,
    #[serde(default)]
    pub label: Option<String>,
    /// How many of `from` one `to` has, such as `1` or `0..*`.
    #[serde(default)]
    pub from_count: Option<String>,
    /// How many of `to` one `from` has.
    #[serde(default)]
    pub to_count: Option<String>,
    #[serde(default)]
    pub arrow: Option<Arrow>,
    #[serde(default)]
    pub head: Head,
    #[serde(default)]
    pub stroke: Stroke,
}

impl Edge {
    /// An edge that says how many has no arrowhead unless it asks for one.
    pub fn arrow(&self) -> Arrow {
        self.arrow.unwrap_or(if self.from_count.is_some() || self.to_count.is_some() {
            Arrow::None
        } else {
            Arrow::Forward
        })
    }

    /// Both counts in one line, for where the edge is written and not drawn.
    pub fn counts(&self) -> Option<String> {
        match (&self.from_count, &self.to_count) {
            (None, None) => None,
            (from, to) => Some(format!(
                "{} to {}",
                from.as_deref().unwrap_or("?"),
                to.as_deref().unwrap_or("?")
            )),
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct Spec {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub direction: Direction,
    pub nodes: Vec<Node>,
    #[serde(default)]
    pub edges: Vec<Edge>,
    /// A group that only a node names is added with its id as its label.
    #[serde(default)]
    pub groups: Vec<Group>,
    /// What is drawn instead of boxes and links. Only Mermaid has these.
    #[serde(skip)]
    pub chart: Option<Chart>,
}

impl Spec {
    /// Reads a diagram written as JSON or as Mermaid.
    pub fn parse(text: &str) -> Result<Self> {
        let text = text.trim_start_matches('\u{feff}');
        let mut spec: Spec = if text.trim_start().starts_with('{') {
            serde_json::from_str(text)?
        } else {
            mermaid::parse(text)?
        };
        spec.complete_groups()?;
        spec.validate()?;
        Ok(spec)
    }

    /// Adds the groups that are named and not listed, and takes out those with
    /// no node in them: one that an edge names becomes a node.
    pub(crate) fn complete_groups(&mut self) -> Result<()> {
        let mut named: Vec<String> = self.nodes.iter().filter_map(|node| node.group.clone()).collect();
        named.extend(self.groups.iter().filter_map(|group| group.parent.clone()));
        for id in named {
            if self.group(&id).is_none() {
                self.groups.push(Group { id, ..Group::default() });
            }
        }
        let mut filled = HashSet::new();
        for node in &self.nodes {
            let mut at = node.group.as_deref();
            while let Some(id) = at {
                if !filled.insert(id.to_string()) {
                    break;
                }
                at = self.group(id).and_then(|group| group.parent.as_deref());
            }
        }
        for group in &self.groups {
            let mut at = group.parent.as_deref();
            for _ in 0..self.groups.len() {
                at = at.and_then(|id| self.group(id)).and_then(|group| group.parent.as_deref());
            }
            if at.is_some() {
                bail!("the group \"{}\" is inside itself", group.id);
            }
        }
        let (groups, empty) =
            std::mem::take(&mut self.groups).into_iter().partition(|group| filled.contains(&group.id));
        self.groups = groups;
        for Group { id, label, parent, detail } in empty {
            if self.edges.iter().any(|edge| edge.from == id || edge.to == id) {
                self.nodes.push(Node {
                    id,
                    label,
                    kind: Some("group".to_string()),
                    detail,
                    group: parent.filter(|parent| filled.contains(parent)),
                    ..Node::default()
                });
            }
        }
        Ok(())
    }

    pub fn group(&self, id: &str) -> Option<&Group> {
        self.groups.iter().find(|group| group.id == id)
    }

    /// What the node or the group with this id is called.
    pub fn name_of<'a>(&'a self, id: &'a str) -> &'a str {
        let node = self.index_of(id).map(|at| self.nodes[at].label());
        node.or_else(|| self.group(id).map(Group::label)).unwrap_or(id)
    }

    /// Whether the node or the group `id` is `group` or somewhere inside it.
    pub(crate) fn is_within(&self, id: &str, group: &str) -> bool {
        let node = self.index_of(id).and_then(|at| self.nodes[at].group.as_deref());
        let start = if self.group(id).is_some() { Some(id) } else { node };
        std::iter::successors(start, |at| self.group(at).and_then(|g| g.parent.as_deref()))
            .any(|at| at == group)
    }

    fn validate(&self) -> Result<()> {
        if self.nodes.is_empty() {
            bail!("the diagram has no nodes");
        }
        let mut seen = HashSet::new();
        for node in &self.nodes {
            if node.id.is_empty() {
                bail!("a node has an empty id");
            }
            if !seen.insert(node.id.as_str()) {
                bail!("two nodes share the id \"{}\"", node.id);
            }
        }
        for group in &self.groups {
            if !seen.insert(group.id.as_str()) {
                bail!("two nodes or groups share the id \"{}\"", group.id);
            }
        }
        for edge in &self.edges {
            for (end, other, count) in
                [(&edge.from, &edge.to, &edge.from_count), (&edge.to, &edge.from, &edge.to_count)]
            {
                if self.group(end).is_some() {
                    if self.is_within(other, end) {
                        bail!("the edge {} -> {} joins a group to what is inside it", edge.from, edge.to);
                    }
                    if count.is_some() {
                        bail!("the edge {} -> {} has a count at a group: only a node can have one", edge.from, edge.to);
                    }
                }
                if !seen.contains(end.as_str()) {
                    bail!(
                        "the edge {} -> {} names \"{}\", which is not the id of a node or a group",
                        edge.from,
                        edge.to,
                        end
                    );
                }
            }
        }
        Ok(())
    }

    pub fn index_of(&self, id: &str) -> Option<usize> {
        self.nodes.iter().position(|node| node.id == id)
    }
}
