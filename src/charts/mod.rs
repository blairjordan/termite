//! The kinds of Mermaid diagram that have a reader of their own.
//!
//! State, class and C4 diagrams are read as nodes and links, and `layout` places
//! them. The others are a `Chart`: each lays itself out as marks, which both
//! renderers draw.
//!
//! What a person can select is still a node of the `Spec`, so the keys, the
//! detail panel and `%%` comments work the same in all of them.

mod c4;
mod c4beta;
mod class;
mod dates;
mod gantt;
mod git;
mod kanban;
mod mindmap;
mod pie;
mod quadrant;
mod sequence;
mod state;
mod timeline;
mod treemap;
mod xy;

use crate::layout::{Frame, Heading, Layout, Rect};
use crate::spec::{Direction, Node, Spec, Stroke};
use anyhow::Result;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

#[derive(Debug, Clone)]
pub enum Chart {
    Sequence(sequence::Sequence),
    Pie(pie::Pie),
    Xy(xy::Xy),
    Git(git::Git),
    Mindmap(mindmap::Mindmap),
    Timeline(timeline::Timeline),
    Gantt(gantt::Gantt),
    Kanban(kanban::Kanban),
    Quadrant(quadrant::Quadrant),
    Treemap(treemap::Treemap),
}

impl Chart {
    /// The chart in `width` columns, or as near to that as it can be made.
    pub fn layout(&self, spec: &Spec, width: Option<i32>) -> Layout {
        match self {
            Chart::Sequence(chart) => chart.layout(spec, width),
            Chart::Pie(chart) => chart.layout(spec, width),
            Chart::Xy(chart) => chart.layout(spec, width),
            Chart::Git(chart) => chart.layout(spec, width),
            Chart::Mindmap(chart) => chart.layout(spec, width),
            Chart::Timeline(chart) => chart.layout(spec, width),
            Chart::Gantt(chart) => chart.layout(spec, width),
            Chart::Kanban(chart) => chart.layout(spec, width),
            Chart::Quadrant(chart) => chart.layout(spec, width),
            Chart::Treemap(chart) => chart.layout(spec, width),
        }
    }

    /// What the chart has inside a node, for `Inside::Part`.
    pub fn part(&self, spec: &Spec, node: usize) -> Option<Spec> {
        match self {
            Chart::Treemap(chart) => chart.part(spec, node),
            _ => None,
        }
    }
}

/// Reads one kind of diagram, a line at a time.
pub trait Reader {
    fn line(&mut self, line: &str) -> Result<()>;

    /// Reads a line that began with this many blanks, for those that count.
    fn indented(&mut self, _blanks: usize, line: &str) -> Result<()> {
        self.line(line)
    }

    /// Puts what was read into the diagram.
    fn finish(self: Box<Self>, spec: &mut Spec) -> Result<()>;
}

/// The reader for a diagram that starts with `name`, given the rest of that
/// line and the text of the directives before it.
pub fn reader(name: &str, rest: &str, directives: &str) -> Option<Result<Box<dyn Reader>>> {
    fn boxed<R: Reader + 'static>(reader: Result<R>) -> Result<Box<dyn Reader>> {
        reader.map(|reader| Box::new(reader) as Box<dyn Reader>)
    }
    Some(match name.trim_end_matches(':') {
        "sequenceDiagram" => boxed(sequence::Reader::new(rest)),
        "stateDiagram" | "stateDiagram-v2" => boxed(state::Reader::new(rest)),
        "classDiagram" | "classDiagram-v2" => boxed(class::Reader::new(rest)),
        "pie" => boxed(pie::Reader::new(rest)),
        "xychart-beta" | "xychart" => boxed(xy::Reader::new(rest)),
        "mindmap" => boxed(mindmap::Reader::new(rest)),
        "timeline" => boxed(timeline::Reader::new(rest)),
        "gantt" => boxed(gantt::Reader::new(rest)),
        "kanban" => boxed(kanban::Reader::new(rest)),
        "quadrantChart" => boxed(quadrant::Reader::new(rest)),
        "treemap" | "treemap-beta" => boxed(treemap::Reader::new(rest)),
        "C4Context" | "C4Container" | "C4Component" | "C4Deployment" => boxed(c4::Reader::new(rest, false)),
        "C4Dynamic" => boxed(c4::Reader::new(rest, true)),
        "c4-beta" => boxed(c4beta::Reader::new(rest)),
        "gitGraph" => boxed(git::Reader::new(rest, directives)),
        _ => return None,
    })
}

/// The colour of a mark, unless its node is the selected one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Ink {
    /// The terminal's own text colour.
    Plain,
    Muted,
    Edge,
    /// The faintest, for axes and lifelines.
    Frame,
    /// One of a set, such as a slice or a branch.
    Series(usize),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Tip {
    Arrow,
    /// A message that is not waited for.
    Open,
    Cross,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DotShape {
    Round,
    Ring,
    Square,
    Diamond,
    Cross,
}

/// Which part of a text keeps its place where letters are narrower than cells.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Hold {
    Start,
    Middle,
    End,
}

#[derive(Debug, Clone)]
pub enum Shape {
    Text { at: (i32, i32), text: String, is_bold: bool, hold: Hold },
    /// A level or an upright line, its ends included.
    Line { from: (i32, i32), to: (i32, i32), stroke: Stroke },
    Head { at: (i32, i32), way: Heading, tip: Tip },
    /// A node's own box around lines of text.
    Card { rect: Rect, lines: Vec<String> },
    /// A part of an area, which shares its borders with those beside it. The
    /// first line is its name.
    Tile { rect: Rect, lines: Vec<String> },
    /// A bar to the right from `x`, one row high.
    Bar { x: i32, y: i32, length: f32 },
    /// A bar between two heights, `width` columns wide. Heights are rows from
    /// the top, and `base` is a whole one.
    Column { x: i32, width: i32, base: i32, tip: f32 },
    /// Points joined in order.
    Plot { points: Vec<(i32, f32)> },
    Dot { at: (i32, i32), shape: DotShape },
}

#[derive(Debug, Clone)]
pub struct Mark {
    pub shape: Shape,
    pub ink: Ink,
    /// The node that lights this mark when it is selected.
    pub node: Option<usize>,
}

/// What a chart draws on.
#[derive(Default)]
struct Sheet {
    marks: Vec<Mark>,
    frames: Vec<Frame>,
    nodes: Vec<Rect>,
}

impl Sheet {
    /// A sheet for this many nodes, each still to be given its place.
    fn new(nodes: usize) -> Self {
        Sheet { nodes: vec![Rect { x: 0, y: 0, w: 1, h: 1 }; nodes], ..Sheet::default() }
    }

    fn put(&mut self, shape: Shape, ink: Ink, node: Option<usize>) {
        self.marks.push(Mark { shape, ink, node });
    }

    fn text(&mut self, at: (i32, i32), text: impl Into<String>, ink: Ink, node: Option<usize>) {
        self.put(Shape::Text { at, text: text.into(), is_bold: false, hold: Hold::Middle }, ink, node);
    }

    /// Words that begin in the same column as those above and below them.
    fn entry(&mut self, at: (i32, i32), text: impl Into<String>, is_bold: bool, ink: Ink, node: Option<usize>) {
        self.put(Shape::Text { at, text: text.into(), is_bold, hold: Hold::Start }, ink, node);
    }

    fn line(&mut self, from: (i32, i32), to: (i32, i32), stroke: Stroke, ink: Ink, node: Option<usize>) {
        self.put(Shape::Line { from, to, stroke }, ink, node);
    }

    /// Everything moved to begin one cell from the top and the left.
    fn finish(mut self) -> Layout {
        let mut bounds: Option<(i32, i32, i32, i32)> = None;
        let mut cover = |rect: Rect| {
            let (x, y, right, bottom) =
                bounds.unwrap_or((rect.x, rect.y, rect.x + rect.w, rect.y + rect.h));
            bounds = Some((
                x.min(rect.x),
                y.min(rect.y),
                right.max(rect.x + rect.w),
                bottom.max(rect.y + rect.h),
            ));
        };
        self.nodes.iter().copied().for_each(&mut cover);
        self.frames.iter().map(|frame| frame.rect).for_each(&mut cover);
        self.marks.iter().map(|mark| mark.shape.bounds()).for_each(&mut cover);
        let (left, top, right, bottom) = bounds.unwrap_or_default();
        let (dx, dy) = (1 - left, 1 - top);
        for rect in &mut self.nodes {
            (rect.x, rect.y) = (rect.x + dx, rect.y + dy);
        }
        for frame in &mut self.frames {
            (frame.rect.x, frame.rect.y) = (frame.rect.x + dx, frame.rect.y + dy);
            frame.title_at = (frame.title_at.0 + dx, frame.title_at.1 + dy);
        }
        for mark in &mut self.marks {
            mark.shape.shift(dx, dy);
        }
        Layout {
            direction: Direction::TopBottom,
            width: right + dx + 1,
            height: bottom + dy + 1,
            nodes: self.nodes,
            routes: Vec::new(),
            frames: self.frames,
            marks: Some(self.marks),
            family: None,
        }
    }
}

impl Shape {
    fn bounds(&self) -> Rect {
        match self {
            Shape::Text { at, text, .. } => Rect { x: at.0, y: at.1, w: text.width() as i32, h: 1 },
            Shape::Line { from, to, .. } => Rect {
                x: from.0.min(to.0),
                y: from.1.min(to.1),
                w: (from.0 - to.0).abs() + 1,
                h: (from.1 - to.1).abs() + 1,
            },
            Shape::Head { at, .. } | Shape::Dot { at, .. } => Rect { x: at.0, y: at.1, w: 1, h: 1 },
            Shape::Card { rect, .. } | Shape::Tile { rect, .. } => *rect,
            Shape::Bar { x, y, length } => Rect { x: *x, y: *y, w: length.ceil() as i32, h: 1 },
            Shape::Column { x, width, base, tip } => {
                let (top, bottom) = (tip.floor().min(*base as f32), tip.ceil().max(*base as f32));
                Rect { x: *x, y: top as i32, w: *width, h: (bottom - top) as i32 }
            }
            Shape::Plot { points } => {
                let xs = || points.iter().map(|point| point.0);
                let ys = || points.iter().map(|point| point.1.floor() as i32);
                let (x, y) = (xs().min().unwrap_or(0), ys().min().unwrap_or(0));
                Rect { x, y, w: xs().max().unwrap_or(0) - x + 1, h: ys().max().unwrap_or(0) - y + 1 }
            }
        }
    }

    fn shift(&mut self, dx: i32, dy: i32) {
        match self {
            Shape::Text { at, .. } | Shape::Head { at, .. } | Shape::Dot { at, .. } => {
                *at = (at.0 + dx, at.1 + dy);
            }
            Shape::Line { from, to, .. } => {
                *from = (from.0 + dx, from.1 + dy);
                *to = (to.0 + dx, to.1 + dy);
            }
            Shape::Card { rect, .. } | Shape::Tile { rect, .. } => (rect.x, rect.y) = (rect.x + dx, rect.y + dy),
            Shape::Bar { x, y, .. } => (*x, *y) = (*x + dx, *y + dy),
            Shape::Column { x, base, tip, .. } => {
                (*x, *base, *tip) = (*x + dx, *base + dy, *tip + dy as f32);
            }
            Shape::Plot { points } => {
                points.iter_mut().for_each(|point| *point = (point.0 + dx, point.1 + dy as f32));
            }
        }
    }
}

/// The id of a node and the label in its shape, such as `id((label))`.
fn shape(text: &str) -> (&str, &str) {
    const SHAPES: [(&str, &str); 8] =
        [("(-", "-)"), ("-)", "(-"), ("((", "))"), ("))", "(("), ("{{", "}}"), ("(", ")"), (")", "("), ("[", "]")];
    let Some(at) = text.find(['(', ')', '[', '{']) else { return (text, text) };
    let (id, rest) = text.split_at(at);
    let inside = |&(open, close): &(&str, &str)| rest.strip_prefix(open)?.strip_suffix(close);
    SHAPES.iter().find_map(inside).map_or((text, text), |label| (id.trim(), label))
}

/// The longest word a line is made wider for.
const WORD: usize = 12;

/// `text` in lines of `width` columns, nothing left out: a long word makes the
/// lines wider, and a very long one goes on in the next.
fn wrap(text: &str, width: i32) -> Vec<String> {
    let word = text.split_whitespace().map(UnicodeWidthStr::width).max().unwrap_or(0);
    let width = (width.max(2) as usize).max(word.min(WORD));
    let mut lines: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        if let Some(line) = lines.last_mut() {
            if line.width() + 1 + word.width() <= width {
                line.push(' ');
                line.push_str(word);
                continue;
            }
        }
        let mut part = String::new();
        for ch in word.chars() {
            if part.width() + ch.width().unwrap_or(0) > width {
                lines.push(std::mem::take(&mut part));
            }
            part.push(ch);
        }
        lines.push(part);
    }
    lines
}

fn widest(lines: &[String]) -> i32 {
    lines.iter().map(|line| line.width()).max().unwrap_or(0) as i32
}

/// `id`, or with a number after it where a node has it already: a mind map may
/// say the same thing twice.
fn unique(nodes: &[Node], id: String) -> String {
    let is_taken = |id: &str| nodes.iter().any(|node| node.id == id);
    if !is_taken(&id) {
        return id;
    }
    (2..).map(|n| format!("{id} {n}")).find(|id| !is_taken(id)).unwrap_or(id)
}

fn share_of(value: f64, total: f64) -> String {
    format!("{:.1}%", value / total * 100.0)
}

/// A number with no more digits than it needs.
fn number(value: f64) -> String {
    let text = format!("{value:.2}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" { "0".to_string() } else { text.to_string() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fit::{fit, Form};
    use crate::layout::neighbor;

    pub fn read(text: &str) -> Spec {
        Spec::parse(text).unwrap()
    }

    /// The drawing as lines of text.
    pub fn drawn(text: &str, width: usize) -> Vec<String> {
        let drawing = fit(&read(text), None, width, usize::MAX);
        let line = |runs: &Vec<crate::text::Run>| runs.iter().map(|run| run.text.as_str()).collect();
        drawing.lines.iter().map(line).collect()
    }

    const EXAMPLES: [(&str, &str); 10] = [
        ("sequence", include_str!("../../examples/login.mmd")),
        ("git", include_str!("../../examples/release.mmd")),
        ("pie", include_str!("../../examples/languages.mmd")),
        ("xy", include_str!("../../examples/revenue.mmd")),
        ("mindmap", include_str!("../../examples/launch.mmd")),
        ("timeline", include_str!("../../examples/terminals.mmd")),
        ("gantt", include_str!("../../examples/plan.mmd")),
        ("kanban", include_str!("../../examples/board.mmd")),
        ("quadrant", include_str!("../../examples/priorities.mmd")),
        ("treemap", include_str!("../../examples/disk.mmd")),
    ];

    #[test]
    fn every_chart_keeps_to_the_columns_it_is_given() {
        for (name, text) in EXAMPLES {
            for width in 12..160 {
                for line in drawn(text, width) {
                    assert!(line.width() <= width, "{name} at {width}: {line}");
                }
            }
        }
    }

    #[test]
    fn every_chart_is_a_picture_at_sixty_columns() {
        for (name, text) in EXAMPLES {
            assert_ne!(fit(&read(text), None, 60, usize::MAX).form, Form::List, "{name}");
        }
    }

    #[test]
    fn arrow_keys_reach_every_node_of_every_chart() {
        for (name, text) in EXAMPLES {
            let layout = crate::layout::compute(&read(text));
            let mut seen = vec![false; layout.nodes.len()];
            let mut waiting = vec![0];
            while let Some(at) = waiting.pop() {
                if !std::mem::replace(&mut seen[at], true) {
                    let ways = [Heading::Up, Heading::Down, Heading::Left, Heading::Right];
                    waiting.extend(ways.into_iter().filter_map(|way| neighbor(&layout, at, way)));
                }
            }
            let missed: Vec<usize> = (0..seen.len()).filter(|&at| !seen[at]).collect();
            assert!(missed.is_empty(), "{name}: {missed:?}");
        }
    }

    #[test]
    fn long_words_are_kept_whole_where_a_line_can_stretch() {
        assert_eq!(wrap("Enters a password", 6), ["Enters a", "password"]);
        assert_eq!(wrap("abcdefghijklmnopq", 6), ["abcdefghijkl", "mnopq"]);
    }

    #[test]
    fn numbers_have_no_more_digits_than_they_need() {
        assert_eq!([number(3.0), number(2.5), number(0.126), number(-0.001)], ["3", "2.5", "0.13", "0"]);
    }
}
