//! Git graphs: commits in order, a lane for each branch.

use super::{Chart, DotShape, Ink, Shape, Sheet};
use crate::layout::{clip, Layout, Rect};
use crate::mermaid::{split_word, words};
use crate::spec::{Edge, Node, Spec, Stroke};
use anyhow::{bail, Context, Result};
use std::collections::HashMap;
use unicode_width::UnicodeWidthStr;

#[derive(Debug, Clone, Default)]
pub struct Git {
    way: Way,
    commits: Vec<Commit>,
    /// The branches, each at its lane.
    lanes: Vec<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
enum Way {
    #[default]
    Right,
    Down,
    Up,
}

#[derive(Debug, Clone)]
struct Commit {
    lane: usize,
    /// The commit before it, and for a merge the one merged.
    parents: Vec<usize>,
    shape: DotShape,
    tags: Vec<String>,
}

struct Branch {
    name: String,
    order: Option<f64>,
    tip: Option<usize>,
}

pub struct Reader {
    chart: Git,
    nodes: Vec<Node>,
    branches: Vec<Branch>,
    current: usize,
    title: Option<String>,
}

/// The settings of a line, such as `id: "one" tag: "v1"`, by name.
fn settings(text: &str) -> Result<HashMap<String, Vec<String>>> {
    let mut found: HashMap<String, Vec<String>> = HashMap::new();
    let mut rest = text.trim();
    while !rest.is_empty() {
        // A message may stand alone, without its name.
        let (name, value) = match rest.strip_prefix('"') {
            Some(_) => ("msg", rest),
            None => {
                let (name, value) = rest
                    .split_once(':')
                    .with_context(|| format!("expected `name: value` and found \"{rest}\""))?;
                (name.trim(), value.trim_start())
            }
        };
        let (value, after) = match value.strip_prefix('"') {
            Some(quoted) => quoted.split_once('"').context("a quote is not closed")?,
            None => split_word(value),
        };
        found.entry(name.to_string()).or_default().push(value.to_string());
        rest = after.trim_start();
    }
    Ok(found)
}

/// A branch's name, with or without quotes, and what follows it.
fn name(text: &str) -> Result<(String, &str)> {
    let text = text.trim();
    let (name, rest) = match text.strip_prefix('"') {
        Some(quoted) => quoted.split_once('"').context("a quote is not closed")?,
        None => split_word(text),
    };
    if name.is_empty() {
        bail!("a branch has no name");
    }
    Ok((name.to_string(), rest))
}

impl Reader {
    pub fn new(rest: &str, directives: &str) -> Result<Self> {
        let way = match rest.trim().trim_end_matches(':').trim() {
            "" | "LR" => Way::Right,
            "TB" | "TD" => Way::Down,
            "BT" => Way::Up,
            other => bail!("\"{other}\" is not a direction"),
        };
        // `%%{init: { "gitGraph": { "mainBranchName": "trunk" } } }%%`
        let main = directives
            .split_once("mainBranchName")
            .and_then(|(_, rest)| rest.split_once(':'))
            .and_then(|(_, rest)| rest.trim_start().get(1..)?.split(['"', '\'']).next())
            .filter(|name| !name.is_empty())
            .unwrap_or("main");
        let trunk = Branch { name: main.to_string(), order: None, tip: None };
        Ok(Reader {
            chart: Git { way, ..Git::default() },
            nodes: Vec::new(),
            branches: vec![trunk],
            current: 0,
            title: None,
        })
    }

    fn branch(&self, name: &str) -> Result<usize> {
        let found = self.branches.iter().position(|branch| branch.name == name);
        found.with_context(|| format!("there is no branch \"{name}\""))
    }

    fn commit(&mut self, given: &HashMap<String, Vec<String>>, merged: Option<usize>, about: Option<String>) -> Result<()> {
        let first = |name: &str| given.get(name).and_then(|values| values.first());
        let at = self.nodes.len();
        let shape = match (first("type").map(String::as_str), merged) {
            (Some("REVERSE"), _) => DotShape::Cross,
            (Some("HIGHLIGHT"), _) => DotShape::Square,
            (Some("NORMAL") | None, None) => DotShape::Round,
            (Some("NORMAL") | None, Some(_)) => DotShape::Ring,
            (Some(other), _) => bail!("\"{other}\" is not a type of commit"),
        };
        let id = first("id").cloned().unwrap_or_else(|| format!("commit {}", at + 1));
        if self.nodes.iter().any(|node| node.id == id) {
            bail!("two commits share the id \"{id}\"");
        }
        let label = first("id").or(first("msg")).cloned().or_else(|| {
            merged.map(|from| format!("merge {}", self.branches[self.chart.commits[from].lane].name))
        });
        let branch = &mut self.branches[self.current];
        let mut detail = vec![format!("on {}", branch.name)];
        detail.extend(first("msg").cloned());
        detail.extend(about);
        let tags = given.get("tag").cloned().unwrap_or_default();
        detail.extend(tags.iter().map(|tag| format!("tag {tag}")));
        self.nodes.push(Node {
            id,
            label: Some(words(&label.unwrap_or_else(|| format!("#{}", at + 1)))),
            detail: Some(detail.join("\n")),
            ..Node::default()
        });
        let parents = branch.tip.into_iter().chain(merged).collect();
        branch.tip = Some(at);
        self.chart.commits.push(Commit { lane: self.current, parents, shape, tags });
        Ok(())
    }
}

impl super::Reader for Reader {
    fn line(&mut self, line: &str) -> Result<()> {
        let (word, rest) = split_word(line.trim_end_matches(';'));
        match word {
            "" | "accTitle:" | "accDescr:" => {}
            "title" => self.title = Some(words(rest)),
            "commit" => self.commit(&settings(rest)?, None, None)?,
            "branch" => {
                let (name, rest) = name(rest)?;
                if self.branches.iter().any(|branch| branch.name == name) {
                    bail!("there already is a branch \"{name}\"");
                }
                let order = settings(rest)?.get("order").and_then(|order| order[0].parse().ok());
                let tip = self.branches[self.current].tip;
                self.current = self.branches.len();
                self.branches.push(Branch { name, order, tip });
            }
            "checkout" | "switch" => self.current = self.branch(&name(rest)?.0)?,
            "merge" => {
                let (name, rest) = name(rest)?;
                let from = self.branch(&name)?;
                if from == self.current {
                    bail!("the branch \"{name}\" cannot be merged into itself");
                }
                let tip = self.branches[from].tip;
                let tip = tip.with_context(|| format!("the branch \"{name}\" has no commits"))?;
                self.commit(&settings(rest)?, Some(tip), Some(format!("merges {name}")))?;
            }
            "cherry-pick" => {
                let mut given = settings(rest)?;
                let id = given.remove("id").context("a `cherry-pick` needs an `id`")?.remove(0);
                if !self.nodes.iter().any(|node| node.id == id) {
                    bail!("there is no commit \"{id}\"");
                }
                given.entry("msg".to_string()).or_insert_with(|| vec![format!("pick {id}")]);
                self.commit(&given, None, Some(format!("cherry-picked from {id}")))?;
            }
            _ => bail!("a git graph has no `{word}`"),
        }
        Ok(())
    }

    fn finish(mut self: Box<Self>, spec: &mut Spec) -> Result<()> {
        // Lanes in the order asked for, and otherwise as the branches came.
        let mut order: Vec<usize> = (0..self.branches.len()).collect();
        order.sort_by(|&a, &b| {
            let of = |at: usize| match self.branches[at].order {
                None if at == 0 => 0.0,
                None => at as f64 / 1000.0,
                Some(order) => order,
            };
            of(a).total_cmp(&of(b))
        });
        // A branch with no commit of its own has no lane.
        order.retain(|&branch| self.chart.commits.iter().any(|commit| commit.lane == branch));
        for commit in &mut self.chart.commits {
            commit.lane = order.iter().position(|&branch| branch == commit.lane).unwrap_or(0);
        }
        self.chart.lanes = order.iter().map(|&branch| self.branches[branch].name.clone()).collect();
        for (at, commit) in self.chart.commits.iter().enumerate() {
            for &parent in &commit.parents {
                let (from, to) = (self.nodes[parent].id.clone(), self.nodes[at].id.clone());
                spec.edges.push(Edge { from, to, ..Edge::default() });
            }
        }
        spec.nodes = self.nodes;
        spec.title = self.title.or(spec.title.take());
        spec.chart = Some(Chart::Git(self.chart));
        Ok(())
    }
}

impl Git {
    pub fn layout(&self, spec: &Spec, width: Option<i32>) -> Layout {
        if self.way == Way::Right {
            let layout = self.across(spec);
            if width.is_none_or(|width| layout.width <= width) {
                return layout;
            }
        }
        self.down(spec, width)
    }

    /// Draws each commit's dot and the lines to it. `cell` turns a place along
    /// the lanes and one across them into a cell. A line turns between lanes
    /// `turn` cells after a commit, or before it.
    fn lines(
        &self,
        sheet: &mut Sheet,
        cell: &dyn Fn(i32, i32) -> (i32, i32),
        along: &dyn Fn(usize) -> i32,
        lane: &dyn Fn(usize) -> i32,
        turn: &dyn Fn(usize) -> i32,
    ) {
        for (at, commit) in self.commits.iter().enumerate() {
            for (n, &parent) in commit.parents.iter().enumerate() {
                let from = &self.commits[parent];
                let (start, end) = (along(parent), along(at));
                let (out, into) = (lane(from.lane), lane(commit.lane));
                let ink = Ink::Series(if n == 0 { commit.lane } else { from.lane });
                let mut line = |a, b| sheet.line(a, b, Stroke::Solid, ink, Some(at));
                if from.lane == commit.lane {
                    line(cell(start, out), cell(end, out));
                    continue;
                }
                // A new branch turns off right after the commit it is made
                // from, and a merge turns in right before the one it makes: in
                // both cases no other commit of the lane is passed.
                let turn = if n == 0 { start + turn(parent) } else { end - turn(at) };
                line(cell(start, out), cell(turn, out));
                line(cell(turn, out), cell(turn, into));
                line(cell(turn, into), cell(end, into));
            }
        }
        for (at, commit) in self.commits.iter().enumerate() {
            let shape = Shape::Dot { at: cell(along(at), lane(commit.lane)), shape: commit.shape };
            sheet.put(shape, Ink::Series(commit.lane), Some(at));
        }
    }

    fn across(&self, spec: &Spec) -> Layout {
        let mut sheet = Sheet::new(spec.nodes.len());
        let names = self.lanes.iter().map(|name| name.width()).max().unwrap_or(0) as i32;
        let labels: Vec<String> = spec.nodes.iter().map(|node| clip(node.label(), 20)).collect();
        let tag_of = |commit: &Commit| clip(&commit.tags.join(", "), 20);
        // The cells from a commit's dot to the first one clear of its words.
        let half: Vec<i32> = labels
            .iter()
            .zip(&self.commits)
            .map(|(label, commit)| {
                let tag = if commit.tags.is_empty() { 0 } else { tag_of(commit).width() + 2 };
                label.width().max(tag) as i32 / 2 + 1
            })
            .collect();
        let mut place = vec![names + 2 + half.first().copied().unwrap_or(0)];
        for pair in half.windows(2) {
            // Of two lines that turn between them, each has its own column.
            let last = place[place.len() - 1];
            place.push(last + pair[0] + pair[1] + 2);
        }
        let has_tags = self.commits.iter().any(|commit| !commit.tags.is_empty());
        let height = 3 + has_tags as i32;

        let along = |at: usize| place[at];
        let lane = |lane: usize| height * lane as i32;
        for (n, name) in self.lanes.iter().enumerate() {
            sheet.text((0, lane(n)), name.clone(), Ink::Series(n), None);
        }
        self.lines(&mut sheet, &|along, lane| (along, lane), &along, &lane, &|at| half[at]);
        for (at, commit) in self.commits.iter().enumerate() {
            let (x, y) = (along(at), lane(commit.lane));
            let middle = |text: &str| x - text.width() as i32 / 2;
            sheet.text((middle(&labels[at]), y + 1), labels[at].clone(), Ink::Plain, Some(at));
            if !commit.tags.is_empty() {
                let tag = format!("<{}>", tag_of(commit));
                sheet.text((middle(&tag), y + 2), tag, Ink::Muted, Some(at));
            }
            sheet.nodes[at] = Rect { x: x - half[at], y, w: 2 * half[at] + 1, h: height - 1 };
        }
        sheet.finish()
    }

    /// A commit a row, as `git log --graph` has it.
    fn down(&self, spec: &Spec, width: Option<i32>) -> Layout {
        let mut sheet = Sheet::new(spec.nodes.len());
        let count = self.commits.len() as i32;
        let is_up = self.way == Way::Up;
        // Room for a line to turn off after one commit and another to turn in
        // before the next.
        let step = 3;
        let along = |at: usize| step * at as i32;
        let row = |along: i32| if is_up { step * (count - 1) - along } else { along };
        let lane = |lane: usize| 3 * lane as i32;
        self.lines(&mut sheet, &|along, lane| (lane, row(along)), &along, &lane, &|_| 1);

        let left = lane(self.lanes.len());
        let room = (width.unwrap_or(i32::MAX) - left - 2).max(4);
        for (at, commit) in self.commits.iter().enumerate() {
            let y = row(along(at));
            let label = clip(spec.nodes[at].label(), room.min(60) as usize);
            let mut x = left + label.width() as i32;
            sheet.text((left, y), label, Ink::Plain, Some(at));
            // The last commit of a branch has its name.
            let is_tip = !self.commits[at + 1..].iter().any(|later| later.lane == commit.lane);
            let name = is_tip.then(|| (format!("[{}]", self.lanes[commit.lane]), Ink::Series(commit.lane)));
            let tags = commit.tags.iter().map(|tag| (format!("<{tag}>"), Ink::Muted));
            for (text, ink) in name.into_iter().chain(tags) {
                let left_over = left + room - x - 1;
                if left_over < 4 {
                    break;
                }
                let text = clip(&text, left_over as usize);
                let wide = text.width() as i32 + 1;
                sheet.text((x + 1, y), text, ink, Some(at));
                x += wide;
            }
            sheet.nodes[at] = Rect { x: 0, y, w: x, h: 1 };
        }
        sheet.finish()
    }
}

#[cfg(test)]
mod tests {
    use crate::charts::tests::read;
    use crate::charts::Chart;
    use crate::spec::Spec;

    fn links(spec: &Spec) -> Vec<(&str, &str)> {
        spec.edges.iter().map(|edge| (edge.from.as_str(), edge.to.as_str())).collect()
    }

    #[test]
    fn a_commit_follows_its_branch_and_a_merge_has_two_before_it() {
        let spec = read("gitGraph\ncommit id: \"a\"\nbranch dev\ncommit id: \"b\"\ncheckout main\ncommit id: \"c\"\nmerge dev id: \"d\" tag: \"v1\"");
        assert_eq!(links(&spec), [("a", "b"), ("a", "c"), ("c", "d"), ("b", "d")]);
        assert_eq!(spec.nodes[3].detail.as_deref(), Some("on main\nmerges dev\ntag v1"));
    }

    #[test]
    fn lanes_follow_the_order_asked_for_and_the_main_branch_may_be_renamed() {
        let spec = read("%%{init: {'gitGraph': {'mainBranchName': 'trunk'}}}%%\ngitGraph\ncommit\nbranch b order: 3\ncommit\ncheckout trunk\nbranch a order: 2\ncommit\nbranch empty");
        let Some(Chart::Git(git)) = &spec.chart else { panic!("not a git graph") };
        assert_eq!(git.lanes, ["trunk", "a", "b"]);
    }

    #[test]
    fn no_line_passes_through_a_commit_it_does_not_join() {
        use crate::charts::Shape;
        use crate::layout::{compute, path_cells};
        let text = include_str!("../../examples/release.mmd");
        for text in [text.to_string(), text.replace("gitGraph", "gitGraph TB:"), text.replace("gitGraph", "gitGraph BT:")] {
            let spec = read(&text);
            let layout = compute(&spec);
            let marks = layout.marks.unwrap();
            let dots: Vec<_> = marks
                .iter()
                .filter_map(|mark| match mark.shape {
                    Shape::Dot { at, .. } => Some((at, mark.node.unwrap())),
                    _ => None,
                })
                .collect();
            for mark in &marks {
                let Shape::Line { from, to, .. } = mark.shape else { continue };
                let child = &spec.nodes[mark.node.unwrap()].id;
                for (cell, _) in path_cells(&[from, to]) {
                    for (_, dot) in dots.iter().filter(|(at, _)| *at == cell) {
                        let id = &spec.nodes[*dot].id;
                        let is_parent = spec.edges.iter().any(|edge| edge.from == *id && edge.to == *child);
                        assert!(id == child || is_parent, "the line to {child} passes {id}");
                    }
                }
            }
        }
    }

    #[test]
    fn what_git_would_refuse_is_refused() {
        for text in [
            "gitGraph\ncheckout nowhere",
            "gitGraph\ncommit\nbranch main",
            "gitGraph\ncommit\nmerge main",
            "gitGraph\ncommit id: \"a\"\ncommit id: \"a\"",
            "gitGraph\ncommit\ncherry-pick id: \"x\"",
        ] {
            assert!(Spec::parse(text).is_err(), "{text}");
        }
    }
}
