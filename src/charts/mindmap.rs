//! Mind maps: a tree that grows to the right, or down the page where it is
//! narrow.

use super::{unique, widest, wrap, Chart, Ink, Shape, Sheet};
use crate::layout::{Family, Layout, Rect};
use crate::mermaid::words;
use crate::spec::{Arrow, Edge, Node, Spec, Stroke};
use anyhow::{bail, Result};

#[derive(Debug, Clone, Default)]
pub struct Mindmap {
    /// The node each one hangs from: one that comes before it.
    parent: Vec<Option<usize>>,
}

#[derive(Default)]
pub struct Reader {
    chart: Mindmap,
    nodes: Vec<Node>,
    /// The blanks before each node.
    blanks: Vec<usize>,
    /// A node whose quoted label goes on in the next line.
    open: Option<(usize, String)>,
}

impl Reader {
    pub fn new(rest: &str) -> Result<Self> {
        if !rest.is_empty() {
            bail!("`mindmap` stands alone in its line, and \"{rest}\" follows it");
        }
        Ok(Reader::default())
    }

    fn node(&mut self, blanks: usize, text: &str) -> Result<()> {
        let at = self.nodes.len();
        let parent = (0..at).rev().find(|&other| self.blanks[other] < blanks);
        if at > 0 && parent.is_none() {
            bail!("a mind map has one root, and \"{text}\" is as far left as it");
        }
        let (id, label) = shape(text);
        let label = words(label);
        let id = if id.is_empty() { label.clone() } else { id.to_string() };
        let id = unique(&self.nodes, id);
        self.nodes.push(Node { id, label: Some(label), ..Node::default() });
        self.blanks.push(blanks);
        self.chart.parent.push(parent);
        Ok(())
    }
}

/// The id of a node and the label in its shape, such as `id((label))`.
fn shape(text: &str) -> (&str, &str) {
    const SHAPES: [(&str, &str); 6] =
        [("((", "))"), ("))", "(("), ("{{", "}}"), ("(", ")"), (")", "("), ("[", "]")];
    let Some(at) = text.find(['(', ')', '[', '{']) else { return (text, text) };
    let (id, rest) = text.split_at(at);
    let inside = |&(open, close): &(&str, &str)| rest.strip_prefix(open)?.strip_suffix(close);
    SHAPES.iter().find_map(inside).map_or((text, text), |label| (id.trim(), label))
}

impl super::Reader for Reader {
    fn line(&mut self, line: &str) -> Result<()> {
        self.indented(0, line)
    }

    fn indented(&mut self, blanks: usize, line: &str) -> Result<()> {
        let (blanks, line) = match self.open.take() {
            Some((blanks, before)) => (blanks, format!("{before} {line}")),
            None => (blanks, line.to_string()),
        };
        if line.matches('"').count() % 2 == 1 {
            self.open = Some((blanks, line));
            return Ok(());
        }
        // An icon or a class belongs to the node above it.
        if line.is_empty() || line.starts_with(":::") || line.starts_with("::icon") {
            return Ok(());
        }
        self.node(blanks, &line)
    }

    fn finish(self: Box<Self>, spec: &mut Spec) -> Result<()> {
        if let Some((_, text)) = self.open {
            bail!("a quote is not closed in \"{text}\"");
        }
        for (at, parent) in self.chart.parent.iter().enumerate() {
            if let Some(parent) = parent {
                spec.edges.push(Edge {
                    from: self.nodes[*parent].id.clone(),
                    to: self.nodes[at].id.clone(),
                    arrow: Some(Arrow::None),
                    ..Edge::default()
                });
            }
        }
        spec.nodes = self.nodes;
        spec.chart = Some(Chart::Mindmap(self.chart));
        Ok(())
    }
}

/// The columns labels are broken at, the widest that fits being used.
const TEXT: [i32; 4] = [40, 28, 20, 14];

/// Cells from a label to the labels that hang from it: the line, where it
/// parts, and the line on.
const STEM: i32 = 5;

impl Mindmap {
    pub fn layout(&self, spec: &Spec, width: Option<i32>) -> Layout {
        let mut ways = TEXT.iter().map(|&text| self.across(spec, text));
        ways.find(|layout| width.is_none_or(|width| layout.width <= width))
            .unwrap_or_else(|| self.down(spec, width.unwrap_or(i32::MAX)))
    }

    fn children(&self) -> Vec<Vec<usize>> {
        let mut children = vec![Vec::new(); self.parent.len()];
        for (at, parent) in self.parent.iter().enumerate() {
            if let Some(parent) = parent {
                children[*parent].push(at);
            }
        }
        children
    }

    fn depths(&self) -> Vec<usize> {
        let mut depths: Vec<usize> = Vec::new();
        for parent in &self.parent {
            depths.push(parent.map_or(0, |parent| depths[parent] + 1));
        }
        depths
    }

    /// The branch off the root each node is on, which gives its colour.
    fn inks(&self) -> Vec<Ink> {
        let mut inks: Vec<Ink> = Vec::new();
        let mut branches = 0;
        for parent in &self.parent {
            inks.push(match parent {
                None => Ink::Plain,
                Some(0) => {
                    branches += 1;
                    Ink::Series(branches - 1)
                }
                Some(parent) => inks[*parent],
            });
        }
        inks
    }

    fn across(&self, spec: &Spec, text: i32) -> Layout {
        let count = self.parent.len();
        let (children, depths, inks) = (self.children(), self.depths(), self.inks());
        let labels: Vec<Vec<String>> =
            spec.nodes.iter().map(|node| wrap(&node.signed_label(), text)).collect();
        // The root is in a box.
        let frame = |at: usize| if at == 0 { 1 } else { 0 };
        let wide = |at: usize| widest(&labels[at]) + 4 * frame(at);
        let tall = |at: usize| (labels[at].len() as i32).max(1) + 2 * frame(at);

        let mut column = vec![0i32; depths.iter().max().map_or(1, |most| most + 2)];
        for depth in 0..column.len() - 1 {
            let widths = (0..count).filter(|&at| depths[at] == depth).map(wide);
            column[depth + 1] = column[depth] + widths.max().unwrap_or(0) + STEM;
        }

        // The rows each node takes with all that hangs from it. A branch with
        // more than its own label stands clear of the next.
        let gap = |at: usize| (at == 0) as i32;
        let gaps = |at: usize| {
            children[at].windows(2).filter(|pair| pair.iter().any(|&c| !children[c].is_empty())).count() as i32
                * gap(at)
        };
        let mut rows = vec![0i32; count];
        let below = |rows: &[i32], at: usize| children[at].iter().map(|&c| rows[c]).sum::<i32>() + gaps(at);
        for at in (0..count).rev() {
            rows[at] = tall(at).max(below(&rows, at));
        }
        let mut top = vec![0i32; count];
        for at in 0..count {
            let mut y = top[at] + (rows[at] - below(&rows, at)) / 2;
            for (n, &child) in children[at].iter().enumerate() {
                let is_apart = |other: usize| !children[other].is_empty() || !children[child].is_empty();
                if n > 0 && is_apart(children[at][n - 1]) {
                    y += gap(at);
                }
                top[child] = y;
                y += rows[child];
            }
        }
        // Each label stands at the middle of the first and the last it leads to.
        let mut middle = vec![0i32; count];
        for at in (0..count).rev() {
            let own = match (children[at].first(), children[at].last()) {
                (Some(&first), Some(&last)) => (middle[first] + middle[last]) / 2,
                _ => top[at] + (rows[at] - 1) / 2,
            };
            let above = (tall(at) - 1) / 2;
            middle[at] = own.clamp(top[at] + above, top[at] + rows[at] - tall(at) + above);
        }

        let mut sheet = Sheet::new(count);
        for at in 0..count {
            let x = column[depths[at]];
            let y = middle[at] - (tall(at) - 1) / 2;
            let rect = Rect { x, y, w: wide(at).max(1), h: tall(at) };
            sheet.nodes[at] = rect;
            if at == 0 {
                sheet.put(Shape::Card { rect, lines: labels[at].clone() }, Ink::Plain, Some(at));
            } else {
                for (n, line) in labels[at].iter().enumerate() {
                    label(&mut sheet, (x, y + n as i32), line, depths[at], inks[at], at);
                }
            }
            let (Some(&first), Some(&last)) = (children[at].first(), children[at].last()) else { continue };
            // The line leaves the label where it ends, and parts by its children.
            let next = column[depths[at] + 1];
            let part = next - 3;
            let start = rect.x + rect.w + 1 - 2 * frame(at);
            sheet.line((start, middle[at]), (part, middle[at]), Stroke::Solid, inks[first], None);
            let (low, high) = (middle[first].min(middle[at]), middle[last].max(middle[at]));
            if low < high {
                sheet.line((part, low), (part, high), Stroke::Solid, inks[at], None);
            }
            for &child in &children[at] {
                sheet.line((part, middle[child]), (next - 2, middle[child]), Stroke::Solid, inks[child], None);
            }
        }
        Layout { family: Some(self.family(true)), ..sheet.finish() }
    }

    fn family(&self, has_columns: bool) -> Family {
        Family { parent: self.parent.clone(), has_columns }
    }

    /// Every node in a row of its own, under the one it hangs from.
    fn down(&self, spec: &Spec, width: i32) -> Layout {
        const STEP: i32 = 3;
        let (children, depths, inks) = (self.children(), self.depths(), self.inks());
        let mut sheet = Sheet::new(self.parent.len());
        let mut row = vec![0i32; self.parent.len()];
        let mut y = 0;
        for (at, node) in spec.nodes.iter().enumerate() {
            let x = STEP * depths[at] as i32;
            let lines = wrap(&node.signed_label(), (width - 2 - x).max(8));
            row[at] = y;
            sheet.nodes[at] = Rect { x, y, w: widest(&lines).max(1), h: (lines.len() as i32).max(1) };
            for (n, line) in lines.iter().enumerate() {
                label(&mut sheet, (x, y + n as i32), line, depths[at], inks[at], at);
            }
            y += (lines.len() as i32).max(1);
        }
        for (at, children) in children.iter().enumerate() {
            let x = STEP * depths[at] as i32;
            // From the last row of its own label, which hides the start.
            let mut from = row[at] + sheet.nodes[at].h - 1;
            for &child in children {
                sheet.line((x, from), (x, row[child]), Stroke::Solid, inks[child], None);
                sheet.line((x, row[child]), (x + 1, row[child]), Stroke::Solid, inks[child], None);
                from = row[child];
            }
        }
        Layout { family: Some(self.family(false)), ..sheet.finish() }
    }
}

/// A line of a label: the root and its branches stand out.
fn label(sheet: &mut Sheet, at: (i32, i32), line: &str, depth: usize, ink: Ink, node: usize) {
    let ink = if depth == 1 { ink } else { Ink::Plain };
    sheet.entry(at, line, depth < 2, ink, Some(node));
}

#[cfg(test)]
mod tests {
    use crate::charts::tests::{drawn, read};
    use crate::spec::Spec;

    const MAP: &str = "mindmap\n  root((Trip))\n    Travel\n      Train\n      id1[Night bus]\n    Food\n      ::icon(fa fa-food)\n      Train";

    #[test]
    fn blanks_say_what_hangs_from_what() {
        let spec = read(MAP);
        let links: Vec<(&str, &str)> =
            spec.edges.iter().map(|edge| (edge.from.as_str(), edge.to.as_str())).collect();
        assert_eq!(
            links,
            [("root", "Travel"), ("Travel", "Train"), ("Travel", "id1"), ("root", "Food"), ("Food", "Train 2")]
        );
        assert_eq!((spec.nodes[0].label(), spec.nodes[3].label()), ("Trip", "Night bus"));
    }

    #[test]
    fn a_map_grows_to_the_right_and_then_down() {
        let trim = |width| {
            let lines = drawn(MAP, width);
            lines.iter().map(|line| line.trim().to_string()).collect::<Vec<_>>()
        };
        assert_eq!(
            trim(80),
            [
                "╭──────╮  ╭─ Travel ─┬─ Train",
                "│ Trip │──┤          ╰─ Night bus",
                "╰──────╯  │",
                "╰─ Food ───── Train",
            ]
            .map(str::to_string)
        );
        assert_eq!(
            trim(20),
            ["Trip", "├─ Travel", "│  ├─ Train", "│  ╰─ Night bus", "╰─ Food", "╰─ Train"].map(str::to_string)
        );
    }

    #[test]
    fn arrow_keys_follow_the_tree() {
        use crate::fit::fit_width;
        use crate::layout::{neighbor, Heading};
        let spec = read(MAP);
        for width in [80, 20] {
            let layout = fit_width(&spec, width).unwrap().layout;
            let go = |from: &str, way| {
                neighbor(&layout, spec.index_of(from).unwrap(), way).map(|to| spec.nodes[to].id.as_str())
            };
            assert_eq!(go("id1", Heading::Left), Some("Travel"));
            assert_eq!(go("Food", Heading::Right), Some("Train 2"));
            let below = if width == 80 { "Food" } else { "Train" };
            assert_eq!(go("Travel", Heading::Down), Some(below));
        }
    }

    #[test]
    fn a_label_may_go_on_in_the_next_line() {
        let spec = read("mindmap\n  a[\"`**Root** with\n  a second line`\"]\n    b");
        assert_eq!(spec.nodes[0].label(), "Root with a second line");
        assert_eq!(spec.nodes.len(), 2);
    }

    #[test]
    fn what_is_wrong_is_refused() {
        for text in ["mindmap", "mindmap\n  a\n  b", "mindmap\n  a[\"b"] {
            assert!(Spec::parse(text).is_err(), "{text}");
        }
    }
}
