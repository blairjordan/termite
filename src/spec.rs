//! The diagram a caller hands in: nodes, edges and a direction.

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
    /// The name of the subgraph the node was written in.
    #[serde(default)]
    pub group: Option<String>,
    /// The label broken into lines, where it is drawn in less room.
    #[serde(skip)]
    pub lines: Vec<String>,
}

impl Node {
    pub fn label(&self) -> &str {
        self.label.as_deref().unwrap_or(&self.id)
    }
}

/// Which ends of an edge have an arrowhead.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Arrow {
    Forward,
    None,
    Both,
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
}

impl Spec {
    /// Reads a diagram written as JSON or as Mermaid.
    pub fn parse(text: &str) -> Result<Self> {
        let text = text.trim_start_matches('\u{feff}');
        let spec: Spec = if text.trim_start().starts_with('{') {
            serde_json::from_str(text)?
        } else {
            mermaid::parse(text)?
        };
        spec.validate()?;
        Ok(spec)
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
        for edge in &self.edges {
            for end in [&edge.from, &edge.to] {
                if !seen.contains(end.as_str()) {
                    bail!(
                        "the edge {} -> {} names \"{}\", which is not a node id",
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
