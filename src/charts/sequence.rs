//! Sequence diagrams: who sends what to whom, in order.

use super::{widest, wrap, Chart, Ink, Shape, Sheet, Tip};
use crate::layout::{clip, Frame, Heading, Layout, Rect};
use crate::mermaid::{split_word, words};
use crate::spec::{Arrow, Edge, Node, Spec, Stroke};
use anyhow::{bail, Context, Result};
use std::collections::HashMap;
use unicode_width::UnicodeWidthStr;

#[derive(Debug, Clone, Default)]
pub struct Sequence {
    /// The first nodes of the `Spec` are the participants.
    actors: usize,
    steps: Vec<Step>,
    /// Participants drawn in one box, first to last, and its title.
    boxes: Vec<(usize, usize, String)>,
}

#[derive(Debug, Clone)]
enum Step {
    /// `node` is what is selected; its label is the text.
    Message { from: usize, to: usize, stroke: Stroke, tip: Option<Tip>, is_both: bool, node: usize },
    Note { side: Side, node: usize },
    Open { title: String },
    Else { title: String },
    Close,
    Activate(usize),
    Deactivate(usize),
}

#[derive(Debug, Clone, Copy)]
enum Side {
    Left(usize),
    Right(usize),
    Over(usize, usize),
}

/// Each arrow of Mermaid's: a longer one comes before one it begins with.
const ARROWS: [(&str, Stroke, Option<Tip>, bool); 10] = [
    ("<<-->>", Stroke::Dotted, Some(Tip::Arrow), true),
    ("<<->>", Stroke::Solid, Some(Tip::Arrow), true),
    ("-->>", Stroke::Dotted, Some(Tip::Arrow), false),
    ("->>", Stroke::Solid, Some(Tip::Arrow), false),
    ("--x", Stroke::Dotted, Some(Tip::Cross), false),
    ("--)", Stroke::Dotted, Some(Tip::Open), false),
    ("-->", Stroke::Dotted, None, false),
    ("-x", Stroke::Solid, Some(Tip::Cross), false),
    ("-)", Stroke::Solid, Some(Tip::Open), false),
    ("->", Stroke::Solid, None, false),
];

const BLOCKS: [&str; 7] = ["loop", "alt", "opt", "par", "critical", "break", "rect"];

#[derive(Default)]
pub struct Reader {
    chart: Sequence,
    actors: Vec<Node>,
    index: HashMap<String, usize>,
    /// Messages and notes, which follow the participants in the `Spec`.
    events: Vec<Node>,
    messages: usize,
    title: Option<String>,
    /// The blocks that are open; `None` is a `box` of participants.
    open: Vec<Option<String>>,
    /// The number of the next message, and the step to the one after it.
    numbers: Option<(i64, i64)>,
}

impl Reader {
    pub fn new(rest: &str) -> Result<Self> {
        let mut reader = Reader::default();
        if !rest.is_empty() {
            super::Reader::line(&mut reader, rest)?;
        }
        Ok(reader)
    }

    fn actor(&mut self, id: &str) -> Result<usize> {
        let id = id.trim();
        if id.is_empty() {
            bail!("a participant has no name");
        }
        if let Some(&at) = self.index.get(id) {
            return Ok(at);
        }
        self.index.insert(id.to_string(), self.actors.len());
        self.actors.push(Node { id: id.to_string(), ..Node::default() });
        if let (Some(None), Some(last)) = (self.open.last(), self.chart.boxes.last_mut()) {
            last.1 = self.actors.len();
        }
        Ok(self.actors.len() - 1)
    }

    /// `participant A as Alice`, with its settings in `@{ }` left out.
    fn declare(&mut self, text: &str, kind: Option<&str>) -> Result<()> {
        let (id, label) = match text.split_once(" as ") {
            Some((id, label)) => (id, Some(words(label))),
            None => (text, None),
        };
        let (id, settings) = id.split_once("@{").unwrap_or((id, ""));
        let at = self.actor(id)?;
        let kind = match kind {
            None if settings.contains("database") => Some("database"),
            None if settings.contains("queue") => Some("queue"),
            None if settings.contains("actor") => Some("actor"),
            kind => kind,
        };
        self.actors[at].kind = kind.map(str::to_string);
        if label.is_some() {
            self.actors[at].label = label;
        }
        Ok(())
    }

    /// Adds a node for a step, and says where it happens.
    fn event(&mut self, id: String, label: String, kind: &str, line: String) -> usize {
        let mut detail = vec![line];
        detail.extend(self.open.iter().flatten().filter(|t| !t.is_empty()).map(|t| format!("in {t}")));
        self.events.push(Node {
            id,
            label: Some(label),
            kind: Some(kind.to_string()),
            detail: Some(detail.join("\n")),
            ..Node::default()
        });
        self.events.len() - 1
    }

    fn message(&mut self, line: &str) -> Result<()> {
        let found = line.char_indices().find_map(|(at, _)| {
            let arrow = ARROWS.iter().find(|arrow| line[at..].starts_with(arrow.0))?;
            Some((at, arrow))
        });
        let (at, &(token, stroke, tip, is_both)) =
            found.with_context(|| format!("\"{line}\" is not a step of a sequence diagram"))?;
        let (to, text) = line[at + token.len()..].split_once(':').unwrap_or((&line[at + token.len()..], ""));
        let to = to.trim();
        let (mark, to) = match to.strip_prefix('+') {
            Some(to) => (Some(true), to),
            None => to.strip_prefix('-').map_or((None, to), |to| (Some(false), to)),
        };
        let (from, to) = (self.actor(&line[..at])?, self.actor(to)?);
        let mut label = words(text);
        if let Some((next, step)) = &mut self.numbers {
            label = format!("{next}. {label}");
            *next += *step;
        }
        self.messages += 1;
        let ends = format!("{} → {}", self.actors[from].label(), self.actors[to].label());
        let node = self.event(format!("message {}", self.messages), label, "message", ends);
        self.chart.steps.push(Step::Message { from, to, stroke, tip, is_both, node });
        match mark {
            Some(true) => self.chart.steps.push(Step::Activate(to)),
            Some(false) => self.chart.steps.push(Step::Deactivate(from)),
            None => {}
        }
        Ok(())
    }

    fn note(&mut self, text: &str) -> Result<()> {
        let (place, text) = text.split_once(':').context("a note is `Note over A: text`")?;
        let lower = place.trim_start().to_ascii_lowercase();
        let place = place.trim_start();
        let side = if lower.starts_with("left of ") {
            Side::Left(self.actor(&place["left of ".len()..])?)
        } else if lower.starts_with("right of ") {
            Side::Right(self.actor(&place["right of ".len()..])?)
        } else if lower.starts_with("over ") {
            let place = &place["over ".len()..];
            let (first, last) = place.split_once(',').unwrap_or((place, place));
            let (first, last) = (self.actor(first)?, self.actor(last)?);
            Side::Over(first.min(last), first.max(last))
        } else {
            bail!("a note stands `left of`, `right of` or `over`, and this one \"{place}\"");
        };
        let notes = self.events.len() - self.messages + 1;
        let node = self.event(format!("note {notes}"), words(text), "note", String::new());
        let detail = self.events[node].detail.take();
        self.events[node].detail =
            detail.map(|text| text.trim().to_string()).filter(|text| !text.is_empty());
        self.chart.steps.push(Step::Note { side, node });
        Ok(())
    }
}

impl super::Reader for Reader {
    fn line(&mut self, line: &str) -> Result<()> {
        let line = line.trim().trim_end_matches(';').trim_end();
        let (word, rest) = split_word(line);
        // A name may be any word, so an arrow in the line decides.
        let head = line.split(':').next().unwrap_or(line);
        let is_message = ARROWS.iter().any(|arrow| head.contains(arrow.0));
        if is_message && !matches!(word, "note" | "Note" | "participant" | "actor") {
            return self.message(line);
        }
        match word {
            "" => {}
            "participant" => self.declare(rest, None)?,
            "actor" => self.declare(rest, Some("actor"))?,
            "create" => {
                let (word, rest) = split_word(rest);
                self.declare(rest, (word == "actor").then_some("actor"))?;
            }
            "destroy" => {
                self.actor(rest)?;
            }
            "note" | "Note" => self.note(rest)?,
            "activate" => {
                let actor = self.actor(rest)?;
                self.chart.steps.push(Step::Activate(actor));
            }
            "deactivate" => {
                let actor = self.actor(rest)?;
                self.chart.steps.push(Step::Deactivate(actor));
            }
            "autonumber" => {
                let mut given = rest.split_whitespace().filter_map(|word| word.parse().ok());
                self.numbers = (rest != "off")
                    .then(|| (given.next().unwrap_or(1), given.next().unwrap_or(1)));
            }
            "title" | "title:" => self.title = Some(words(rest)),
            "box" => {
                // The colour before the title is Mermaid's own.
                let (first, title) = split_word(rest);
                let is_color = first == "transparent" || first.starts_with("rgb") || first.starts_with('#');
                let title = if is_color { title } else { rest };
                self.chart.boxes.push((self.actors.len(), self.actors.len(), words(title)));
                self.open.push(None);
            }
            "else" | "and" | "option" => {
                if !matches!(self.open.last(), Some(Some(_))) {
                    bail!("`{word}` is outside a block");
                }
                self.chart.steps.push(Step::Else { title: words(rest) });
            }
            "end" => match self.open.pop() {
                None => bail!("`end` closes nothing"),
                Some(None) => {}
                Some(Some(_)) => self.chart.steps.push(Step::Close),
            },
            _ if BLOCKS.contains(&word) => {
                // All a `rect` says is its colour.
                let title = if word == "rect" { String::new() } else { format!("{word} {}", words(rest)) };
                let title = title.trim_end().to_string();
                self.chart.steps.push(Step::Open { title: title.clone() });
                self.open.push(Some(title));
            }
            "links" | "link" | "properties" | "accTitle:" | "accDescr:" => {}
            _ => self.message(line)?,
        }
        Ok(())
    }

    fn finish(mut self: Box<Self>, spec: &mut Spec) -> Result<()> {
        if self.open.iter().any(Option::is_some) {
            bail!("a block is not closed with `end`");
        }
        let first = self.actors.len();
        self.chart.actors = first;
        self.chart.boxes.retain(|(from, to, _)| from < to);
        for step in &mut self.chart.steps {
            match step {
                Step::Message { node, .. } | Step::Note { node, .. } => *node += first,
                _ => {}
            }
        }
        spec.nodes = self.actors;
        spec.nodes.append(&mut self.events);
        // The participants' panels list what they send and receive.
        for step in &self.chart.steps {
            if let Step::Message { from, to, stroke, is_both, node, .. } = step {
                spec.edges.push(Edge {
                    from: spec.nodes[*from].id.clone(),
                    to: spec.nodes[*to].id.clone(),
                    label: spec.nodes[*node].label.clone().filter(|label| !label.is_empty()),
                    arrow: is_both.then_some(Arrow::Both),
                    stroke: *stroke,
                    ..Edge::default()
                });
            }
        }
        spec.title = self.title.or(spec.title.take());
        spec.chart = Some(Chart::Sequence(self.chart));
        Ok(())
    }
}

/// The columns text is broken at, the widest that fits being used.
const TEXT: [i32; 8] = [48, 36, 28, 22, 17, 13, 10, 7];

/// The blanks beside the words in a participant's box: none where text is
/// broken as short as this.
fn padding(text: i32) -> i32 {
    if text > 13 { 1 } else { 0 }
}

/// A block that is still open while the steps are laid out.
struct Block {
    top: i32,
    title: String,
    /// The row and the title of each `else` in it.
    parts: Vec<(i32, String)>,
    /// The columns its steps take up.
    span: Option<(i32, i32)>,
}

impl Sequence {
    pub fn layout(&self, spec: &Spec, width: Option<i32>) -> Layout {
        let mut layout = self.in_text(spec, TEXT[0]);
        for text in &TEXT[1..] {
            if width.is_none_or(|width| layout.width <= width) {
                break;
            }
            layout = self.in_text(spec, *text);
        }
        layout
    }

    /// The column of each participant's lifeline.
    fn columns(&self, spec: &Spec, cards: &[Vec<String>], text: i32) -> Vec<i32> {
        let half = |actor: usize| (widest(&cards[actor]) + 2 + 2 * padding(text) + 1) / 2 + padding(text);
        let label = |node: usize| widest(&wrap(spec.nodes[node].label(), text));
        // How far apart two participants have to be, by the later one.
        let mut needs: Vec<Vec<(usize, i32)>> = vec![Vec::new(); self.actors];
        let mut need = |a: usize, b: usize, room: i32| needs[b].push((a, room));
        for actor in 1..self.actors {
            let is_border = |at: &(usize, usize, String)| at.0 == actor || at.1 == actor;
            let borders = self.boxes.iter().filter(|at| is_border(at)).count() as i32;
            need(actor - 1, actor, half(actor - 1) + half(actor) + 1 + 3 * borders);
        }
        for step in &self.steps {
            match *step {
                Step::Message { from, to, node, .. } if from != to => {
                    need(from.min(to), from.max(to), (label(node) + 4).max(6));
                }
                Step::Message { from, node, .. } if from + 1 < self.actors => {
                    need(from, from + 1, label(node) + 8);
                }
                Step::Note { side: Side::Right(actor), node } if actor + 1 < self.actors => {
                    need(actor, actor + 1, label(node) + 8);
                }
                Step::Note { side: Side::Left(actor), node } if actor > 0 => {
                    need(actor - 1, actor, label(node) + 8);
                }
                Step::Note { side: Side::Over(first, last), node } if first != last => {
                    need(first, last, label(node) - 1);
                }
                Step::Note { side: Side::Over(actor, _), node } => {
                    let room = (label(node) + 4) / 2 + 2;
                    if actor > 0 {
                        need(actor - 1, actor, room);
                    }
                    if actor + 1 < self.actors {
                        need(actor, actor + 1, room);
                    }
                }
                _ => {}
            }
        }
        let mut at = vec![0i32; self.actors];
        for actor in 1..self.actors {
            at[actor] = needs[actor].iter().map(|&(other, room)| at[other] + room).max().unwrap_or(0);
        }
        at
    }

    fn in_text(&self, spec: &Spec, text: i32) -> Layout {
        let mut sheet = Sheet::new(spec.nodes.len());
        let cards: Vec<Vec<String>> = spec.nodes[..self.actors]
            .iter()
            .map(|node| wrap(node.label(), (text / 2).max(8)))
            .collect();
        let at = self.columns(spec, &cards, text);

        let head = cards.iter().map(Vec::len).max().unwrap_or(1) as i32 + 2;
        for (actor, lines) in cards.iter().enumerate() {
            let w = widest(lines) + 2 + 2 * padding(text);
            let h = lines.len() as i32 + 2;
            let rect = Rect { x: at[actor] - w / 2, y: head - h, w, h };
            sheet.nodes[actor] = rect;
            sheet.put(Shape::Card { rect, lines: lines.clone() }, Ink::Plain, Some(actor));
        }
        for (first, last, title) in &self.boxes {
            let (first, last) = (sheet.nodes[*first], sheet.nodes[*last - 1]);
            let x = first.x - 2;
            let w = (last.x + last.w + 2 - x).max(title.width() as i32 + 5);
            let rect = Rect { x, y: -1, w, h: head + 2 };
            sheet.frames.push(Frame { rect, title: title.clone(), title_at: (x + 2, -1) });
        }

        let mut y = head + !self.boxes.is_empty() as i32;
        let mut blocks: Vec<Block> = Vec::new();
        let mut active: Vec<Vec<i32>> = vec![Vec::new(); self.actors];
        let mut bars: Vec<(usize, i32, i32)> = Vec::new();
        let mut heard: Vec<i32> = vec![y; self.actors];
        let cover = |blocks: &mut Vec<Block>, from: i32, to: i32| {
            if let Some(block) = blocks.last_mut() {
                let (low, high) = block.span.unwrap_or((from, to));
                block.span = Some((low.min(from), high.max(to)));
            }
        };
        for step in &self.steps {
            match step {
                Step::Message { from, to, stroke, tip, is_both, node } => {
                    let lines = wrap(spec.nodes[*node].label(), text);
                    let (a, b) = (at[*from], at[*to]);
                    let ink = Ink::Edge;
                    let node = Some(*node);
                    let top = y;
                    let (left, right) = if a == b {
                        // Out to the right and back, with the words beside it.
                        sheet.line((a, y), (a + 3, y), *stroke, ink, node);
                        sheet.line((a + 3, y), (a + 3, y + 1), *stroke, ink, node);
                        sheet.line((a + 1, y + 1), (a + 3, y + 1), *stroke, ink, node);
                        if let Some(tip) = tip {
                            let head = Shape::Head { at: (a + 1, y + 1), way: Heading::Left, tip: *tip };
                            sheet.put(head, ink, node);
                        }
                        for (n, line) in lines.iter().enumerate() {
                            sheet.text((a + 5, y + n as i32), line.clone(), Ink::Plain, node);
                        }
                        y += 1.max(lines.len() as i32 - 1);
                        (a, a + 5 + widest(&lines))
                    } else {
                        let (left, right) = (a.min(b), a.max(b));
                        for line in &lines {
                            let x = left + (right - left + 1 - line.width() as i32) / 2;
                            sheet.text((x, y), line.clone(), Ink::Plain, node);
                            y += 1;
                        }
                        let toward = if a < b { 1 } else { -1 };
                        let end = if tip.is_some() { b - toward } else { b };
                        let start = if *is_both { a + toward } else { a };
                        sheet.line((start, y), (end, y), *stroke, ink, node);
                        let way = |is_right| if is_right { Heading::Right } else { Heading::Left };
                        if let Some(tip) = tip {
                            sheet.put(Shape::Head { at: (end, y), way: way(a < b), tip: *tip }, ink, node);
                            if *is_both {
                                let back = Shape::Head { at: (start, y), way: way(a > b), tip: *tip };
                                sheet.put(back, ink, node);
                            }
                        }
                        (left, right)
                    };
                    if let Some(node) = node {
                        sheet.nodes[node] = Rect { x: left, y: top, w: right - left + 1, h: y - top + 1 };
                    }
                    (heard[*from], heard[*to]) = (y, y);
                    cover(&mut blocks, left, right);
                    y += 1;
                }
                Step::Note { side, node } => {
                    let mut lines = wrap(spec.nodes[*node].label(), text);
                    if lines.is_empty() {
                        lines.push(String::new());
                    }
                    let w = widest(&lines) + 4;
                    let (x, w) = match *side {
                        Side::Left(actor) => (at[actor] - 2 - w, w),
                        Side::Right(actor) => (at[actor] + 3, w),
                        Side::Over(first, last) if first != last => {
                            let own = at[last] - at[first] + 5;
                            let w = w.max(own);
                            (at[first] - 2 - (w - own) / 2, w)
                        }
                        Side::Over(actor, _) => (at[actor] - w / 2, w),
                    };
                    let rect = Rect { x, y, w, h: lines.len() as i32 + 2 };
                    sheet.nodes[*node] = rect;
                    y += rect.h;
                    sheet.put(Shape::Card { rect, lines }, Ink::Plain, Some(*node));
                    cover(&mut blocks, x, x + w - 1);
                }
                Step::Open { title } => {
                    blocks.push(Block { top: y, title: title.clone(), parts: Vec::new(), span: None });
                    y += 1;
                }
                Step::Else { title } => {
                    if let Some(block) = blocks.last_mut() {
                        block.parts.push((y, title.clone()));
                    }
                    y += 1;
                }
                Step::Close => {
                    let Some(block) = blocks.pop() else { continue };
                    let last = at.last().copied().unwrap_or(0);
                    let (low, high) = block.span.unwrap_or((at[0], last));
                    let title = clip(&block.title, text.max(12) as usize);
                    let (left, mut right) = (low - 3, high + 3);
                    right = right.max(left + title.width() as i32 + 4);
                    for (row, title) in block.parts {
                        let title = clip(&title, text.max(12) as usize);
                        right = right.max(left + title.width() as i32 + 6);
                        sheet.line((left + 1, row), (right - 1, row), Stroke::Dotted, Ink::Frame, None);
                        if !title.is_empty() {
                            sheet.text((left + 2, row), format!(" {title} "), Ink::Muted, None);
                        }
                    }
                    let rect = Rect { x: left, y: block.top, w: right - left + 1, h: y - block.top + 1 };
                    sheet.frames.push(Frame { rect, title, title_at: (left + 2, block.top) });
                    cover(&mut blocks, left, right);
                    y += 1;
                }
                Step::Activate(actor) => active[*actor].push(heard[*actor]),
                Step::Deactivate(actor) => {
                    if let Some(start) = active[*actor].pop() {
                        bars.push((*actor, start, y - 1));
                    }
                }
            }
        }
        for (actor, starts) in active.into_iter().enumerate() {
            bars.extend(starts.into_iter().map(|start| (actor, start, y)));
        }
        // Lifelines go under all else, and the busy stretches over them.
        let mut lines = Sheet::default();
        for (actor, &x) in at.iter().enumerate() {
            lines.line((x, head), (x, y), Stroke::Solid, Ink::Frame, Some(actor));
        }
        for (actor, start, end) in bars {
            lines.line((at[actor], start), (at[actor], end), Stroke::Thick, Ink::Edge, Some(actor));
        }
        sheet.marks.splice(0..0, lines.marks);
        // An outer block closes after the ones in it, and is drawn first.
        sheet.frames.reverse();
        sheet.finish()
    }
}

#[cfg(test)]
mod tests {
    use crate::charts::tests::{drawn, read};
    use crate::spec::{Spec, Stroke};

    #[test]
    fn a_message_goes_from_its_sender_to_its_receiver() {
        let lines = drawn("sequenceDiagram\nparticipant A\nparticipant B\nA->>B: ask\nB-->>A: answer", 80);
        let arrow = |line: &str| line.trim().to_string();
        assert_eq!(arrow(&lines[4]), "├────────▶│");
        assert_eq!(arrow(&lines[6]), "│◀┄┄┄┄┄┄┄┄┤");
        assert!(lines[3].contains("ask") && lines[5].contains("answer"));
    }

    #[test]
    fn every_arrow_has_its_line() {
        let spec = read("sequenceDiagram\na->b: 1\na-->b: 2\na->>b: 3\na--xb: 4\na-)b: 5\na<<->>b: 6\na->>+b: 7\nb-->>-a: 8");
        assert_eq!(spec.nodes.iter().filter(|node| node.kind.as_deref() == Some("message")).count(), 8);
        let strokes: Vec<Stroke> = spec.edges.iter().map(|edge| edge.stroke).collect();
        let (solid, dotted) = (Stroke::Solid, Stroke::Dotted);
        assert_eq!(strokes, [solid, dotted, solid, dotted, solid, solid, solid, dotted]);
        assert_eq!((spec.nodes[0].id.as_str(), spec.nodes[1].id.as_str()), ("a", "b"));
    }

    #[test]
    fn names_may_have_blanks_dashes_and_the_words_of_the_language() {
        let spec = read("sequenceDiagram\nend user->>sign-in page: go\nsign-in page->>loop: on");
        let ids: Vec<&str> = spec.nodes.iter().take(3).map(|node| node.id.as_str()).collect();
        assert_eq!(ids, ["end user", "sign-in page", "loop"]);
    }

    #[test]
    fn a_step_says_who_it_is_between_and_which_blocks_it_is_in() {
        let spec = read("sequenceDiagram\nautonumber 10 5\nactor u as User\nloop each day\nopt idle\nu->>api: ping\nend\nend\nu->>api: bye\n%% detail message 2: The last one.");
        assert_eq!(spec.nodes[2].detail.as_deref(), Some("User → api\nin loop each day\nin opt idle"));
        assert_eq!((spec.nodes[2].label(), spec.nodes[3].label()), ("10. ping", "15. bye"));
        assert_eq!(spec.nodes[3].detail.as_deref(), Some("User → api\nThe last one."));
    }

    #[test]
    fn down_goes_from_each_step_to_the_next() {
        use crate::layout::{compute, neighbor, Heading};
        let layout = compute(&read(include_str!("../../examples/login.mmd")));
        let mut at = 0;
        for step in 4..layout.nodes.len() {
            at = neighbor(&layout, at, Heading::Down).unwrap();
            assert_eq!(at, step);
        }
        assert_eq!(neighbor(&layout, at, Heading::Down), None);
    }

    #[test]
    fn a_block_goes_round_its_steps() {
        let layout = crate::layout::compute(&read("sequenceDiagram\na->>b: 1\nalt x\nb->>c: 2\nelse y\nc->>b: 3\nend\na->>b: 4"));
        let frame = layout.frames[0].rect;
        let is_inside = |node: usize| {
            let rect = layout.nodes[node];
            rect.y > frame.y && rect.y + rect.h < frame.y + frame.h && rect.x > frame.x && rect.x + rect.w < frame.x + frame.w
        };
        let inside: Vec<bool> = (3..7).map(is_inside).collect();
        assert_eq!(inside, [false, true, true, false]);
    }

    #[test]
    fn what_is_wrong_is_refused_with_its_line() {
        for (text, words) in [
            ("sequenceDiagram\na->>b: x\nhello", "line 3"),
            ("sequenceDiagram\nend", "closes nothing"),
            ("sequenceDiagram\nloop x\na->>b: y", "not closed"),
            ("sequenceDiagram\nelse x", "outside a block"),
        ] {
            let error = format!("{:#}", Spec::parse(text).unwrap_err());
            assert!(error.contains(words), "{error}");
        }
    }
}
