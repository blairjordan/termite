//! The diagram a caller hands in: nodes, edges and a direction.

use crate::charts::Chart;
use crate::mermaid;
use anyhow::{bail, Context, Result};
use serde::{de::Error, Deserialize, Deserializer, Serialize};
use std::borrow::Cow;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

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
    /// The diagram the viewer opens from this node.
    #[serde(default, deserialize_with = "read_inside", skip_serializing)]
    pub inside: Option<Inside>,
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

    /// The label, with a sign where the node opens into a diagram: for where
    /// it is written and has no border to put the sign on.
    pub fn signed_label(&self) -> Cow<'_, str> {
        match self.inside {
            Some(_) => format!("{} {OPENS}", self.label()).into(),
            None => self.label().into(),
        }
    }
}

/// The sign on a node that opens into a diagram of its own.
pub const OPENS: &str = "[+]";

#[derive(Debug, Clone)]
pub enum Inside {
    Diagram(Box<Spec>),
    /// The name of a file, from the folder of the diagram that names it.
    File(String),
    /// What the chart itself has in the node, drawn with all the room.
    Part,
}

/// A diagram as an object, as Mermaid, or as the name of a file.
fn read_inside<'de, D: Deserializer<'de>>(from: D) -> std::result::Result<Option<Inside>, D::Error> {
    Ok(match serde_json::Value::deserialize(from)? {
        serde_json::Value::Null => None,
        serde_json::Value::String(text) if text.contains('\n') => {
            let spec = Spec::parse(&text).map_err(|error| D::Error::custom(format!("{error:#}")))?;
            Some(Inside::Diagram(Box::new(spec)))
        }
        serde_json::Value::String(name) => Some(Inside::File(name)),
        value => {
            let spec = Spec::from_json(value).map_err(|error| D::Error::custom(format!("{error:#}")))?;
            Some(Inside::Diagram(Box::new(spec)))
        }
    })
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
    /// More about the link, shown in the detail panel of the nodes it joins.
    #[serde(default)]
    pub detail: Option<String>,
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
        if text.trim_start().starts_with('{') {
            serde_json::from_str::<Spec>(text)?.checked()
        } else {
            mermaid::parse(text)?.checked()
        }
    }

    fn from_json(value: serde_json::Value) -> Result<Self> {
        serde_json::from_value::<Spec>(value)?.checked()
    }

    /// Reads a diagram from a file, and says which folder it is in.
    pub fn read(path: &Path) -> Result<(Self, PathBuf)> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("cannot read {}", path.display()))?;
        let spec = Spec::parse(&text).with_context(|| path.display().to_string())?;
        Ok((spec, path.parent().unwrap_or(Path::new("")).to_path_buf()))
    }

    /// The diagram a node opens into, and the folder that the files it names
    /// are in; `None` where the node does not open.
    pub fn open(&self, at: usize, folder: &Path) -> Option<Result<(Spec, PathBuf)>> {
        Some(match self.nodes[at].inside.as_ref()? {
            Inside::Diagram(spec) => Ok((Spec::clone(spec), folder.to_path_buf())),
            Inside::File(name) => Spec::read(&folder.join(name)),
            Inside::Part => Ok((self.chart.as_ref()?.part(self, at)?, folder.to_path_buf())),
        })
    }

    fn checked(mut self) -> Result<Self> {
        self.complete_groups()?;
        self.validate()?;
        Ok(self)
    }

    /// Reads every file the diagram opens into, and those they open into.
    pub fn check_files(&self, folder: &Path, seen: &mut HashSet<PathBuf>) -> Result<()> {
        for (at, node) in self.nodes.iter().enumerate() {
            match &node.inside {
                Some(Inside::File(name)) => {
                    // Two diagrams may open into each other.
                    let path = folder.join(name);
                    if !seen.insert(path.canonicalize().unwrap_or(path)) {
                        continue;
                    }
                }
                // The nodes of a part are in this diagram too.
                Some(Inside::Part) => continue,
                _ => {}
            }
            let Some(opened) = self.open(at, folder) else { continue };
            let (spec, folder) = opened.with_context(|| format!("inside \"{}\"", node.id))?;
            spec.check_files(&folder, seen)?;
        }
        Ok(())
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_has_a_diagram_in_a_node_as_an_object_as_mermaid_or_as_a_file() {
        let spec = Spec::parse(
            r#"{"nodes":[
                {"id":"a","inside":{"nodes":[{"id":"x","inside":"pie\n\"y\" : 1"}]}},
                {"id":"b","inside":"b.mmd"}, {"id":"c"}]}"#,
        )
        .unwrap();
        let (inner, _) = spec.open(0, Path::new("")).unwrap().unwrap();
        assert!(matches!(&inner.nodes[0].inside, Some(Inside::Diagram(pie)) if pie.chart.is_some()));
        assert!(matches!(&spec.nodes[1].inside, Some(Inside::File(_))));
        assert!(spec.nodes[2].inside.is_none());

        let wrong = r#"{"nodes":[{"id":"a","inside":{"nodes":[],"edges":[]}}]}"#;
        assert!(format!("{:#}", Spec::parse(wrong).unwrap_err()).contains("no nodes"));
    }

    #[test]
    fn files_are_found_from_the_diagram_that_names_them_and_may_go_round() {
        let folder = std::env::temp_dir().join(format!("termite-test-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("more")).unwrap();
        std::fs::write(folder.join("top.mmd"), "graph TD\na\n%% inside a: more/deep.mmd").unwrap();
        std::fs::write(folder.join("more/deep.mmd"), "graph TD\nb\n%% inside b: ../top.mmd").unwrap();
        let (spec, at) = Spec::read(&folder.join("top.mmd")).unwrap();
        let sound = spec.check_files(&at, &mut HashSet::new());
        std::fs::remove_file(folder.join("top.mmd")).unwrap();
        let missing = spec.check_files(&at.join("more"), &mut HashSet::new());
        std::fs::remove_dir_all(&folder).unwrap();
        assert!(sound.is_ok(), "{sound:?}");
        assert!(format!("{:#}", missing.unwrap_err()).contains("inside \"a\": cannot read"));
    }
}
