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
const TEXT: [i32; 6] = [48, 36, 28, 22, 17, 13];

/// The blanks beside the words in a participant's box: none where text is
/// broken as short as this.
fn padding(text: i32) -> i32 {
    if text > 13 { 1 } else { 0 }
}

/// Columns from one lifeline to the next where the words stand beside them.
const LANE: i32 = 3;

/// When each participant is busy.
struct Busy {
    /// The row of the last message each sent or received.
    heard: Vec<i32>,
    active: Vec<Vec<i32>>,
    /// A participant, and the rows from and to.
    bars: Vec<(usize, i32, i32)>,
}

impl Busy {
    fn new(actors: usize, y: i32) -> Self {
        Busy { heard: vec![y; actors], active: vec![Vec::new(); actors], bars: Vec::new() }
    }

    fn start(&mut self, actor: usize) {
        self.active[actor].push(self.heard[actor]);
    }

    fn stop(&mut self, actor: usize, y: i32) {
        if let Some(start) = self.active[actor].pop() {
            self.bars.push((actor, start, y));
        }
    }

    /// Lifelines go under all else, and the busy stretches over them.
    fn draw(mut self, sheet: &mut Sheet, at: &[i32], tops: &[i32], y: i32) {
        for (actor, starts) in self.active.into_iter().enumerate() {
            self.bars.extend(starts.into_iter().map(|start| (actor, start, y)));
        }
        let mut lines = Sheet::default();
        for (actor, (&x, &top)) in at.iter().zip(tops).enumerate() {
            lines.line((x, top), (x, y), Stroke::Solid, Ink::Frame, Some(actor));
        }
        for (actor, start, end) in self.bars {
            lines.line((at[actor], start), (at[actor], end), Stroke::Thick, Ink::Edge, Some(actor));
        }
        sheet.marks.splice(0..0, lines.marks);
    }
}

/// A message from one lifeline to another.
fn send(
    sheet: &mut Sheet,
    (a, b): (i32, i32),
    y: i32,
    (stroke, tip, is_both): (Stroke, Option<Tip>, bool),
    node: usize,
) {
    let toward = if a < b { 1 } else { -1 };
    let end = if tip.is_some() { b - toward } else { b };
    let start = if is_both { a + toward } else { a };
    sheet.line((start, y), (end, y), stroke, Ink::Edge, Some(node));
    let way = |is_right| if is_right { Heading::Right } else { Heading::Left };
    if let Some(tip) = tip {
        sheet.put(Shape::Head { at: (end, y), way: way(a < b), tip }, Ink::Edge, Some(node));
        if is_both {
            sheet.put(Shape::Head { at: (start, y), way: way(a > b), tip }, Ink::Edge, Some(node));
        }
    }
}

/// A message out to the right by some columns, and back in the row below.
fn send_to_self(
    sheet: &mut Sheet,
    (x, y): (i32, i32),
    out: i32,
    (stroke, tip): (Stroke, Option<Tip>),
    node: usize,
) {
    sheet.line((x, y), (x + out, y), stroke, Ink::Edge, Some(node));
    sheet.line((x + out, y), (x + out, y + 1), stroke, Ink::Edge, Some(node));
    sheet.line((x + 1, y + 1), (x + out, y + 1), stroke, Ink::Edge, Some(node));
    if let Some(tip) = tip {
        let head = Shape::Head { at: (x + 1, y + 1), way: Heading::Left, tip };
        sheet.put(head, Ink::Edge, Some(node));
    }
}

impl Sheet {
    /// The line above a later part of a block, with its title.
    fn part(&mut self, (left, right): (i32, i32), row: i32, title: &str) {
        self.line((left + 1, row), (right - 1, row), Stroke::Dotted, Ink::Frame, None);
        if !title.is_empty() {
            self.text((left + 2, row), format!(" {title} "), Ink::Muted, None);
        }
    }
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
        let Some(width) = width else { return self.in_text(spec, TEXT[0]) };
        TEXT.iter()
            .map(|&text| self.in_text(spec, text))
            .find(|layout| layout.width <= width)
            .unwrap_or_else(|| self.beside(spec, width))
    }

    /// The lifelines close together, and the words of each step beside them.
    fn beside(&self, spec: &Spec, width: i32) -> Layout {
        let mut deepest = 0;
        let mut depth = 0;
        for step in &self.steps {
            match step {
                Step::Open { .. } => depth += 1,
                Step::Close => depth -= 1,
                _ => {}
            }
            deepest = deepest.max(depth);
        }
        // A block has its border two columns outside that of a block in it.
        let inset = 2 * deepest;
        let at: Vec<i32> = (0..self.actors as i32).map(|actor| inset + LANE * actor).collect();
        let words = at.last().copied().unwrap_or(0) + LANE + 1;
        let room = (width - 2 - words - inset).clamp(8, 60);
        let broken = |node: usize| wrap(&spec.nodes[node].signed_label(), room);
        let widths = self.steps.iter().map(|step| match step {
            Step::Message { node, .. } => widest(&broken(*node)),
            Step::Note { node, .. } => widest(&wrap(&spec.nodes[*node].signed_label(), room - 4)) + 4,
            _ => 0,
        });
        let end = words + widths.max().unwrap_or(0);

        let mut sheet = Sheet::new(spec.nodes.len());
        for (actor, node) in spec.nodes[..self.actors].iter().enumerate() {
            let (x, y) = (at[actor], actor as i32);
            let label = clip(&node.signed_label(), (width - 2 - x).max(1) as usize);
            sheet.nodes[actor] = Rect { x, y, w: label.width() as i32, h: 1 };
            sheet.entry((x, y), label, true, Ink::Plain, Some(actor));
        }
        let tops: Vec<i32> = (1..=self.actors as i32).collect();
        let mut y = self.actors as i32;
        let mut busy = Busy::new(self.actors, y);
        // The first row of each open block, its title, and the parts in it.
        type Open<'a> = (i32, &'a str, Vec<(i32, &'a str)>);
        let mut blocks: Vec<Open> = Vec::new();
        for step in &self.steps {
            match step {
                Step::Message { from, to, stroke, tip, is_both, node } => {
                    let lines = broken(*node);
                    let (a, b) = (at[*from], at[*to]);
                    for (n, line) in lines.iter().enumerate() {
                        sheet.entry((words, y + n as i32), line.clone(), false, Ink::Plain, Some(*node));
                    }
                    let rows = if a == b { 2 } else { 1 };
                    if a == b {
                        send_to_self(&mut sheet, (a, y), 2, (*stroke, *tip), *node);
                    } else {
                        send(&mut sheet, (a, b), y, (*stroke, *tip, *is_both), *node);
                    }
                    let h = rows.max(lines.len() as i32);
                    let x = a.min(b);
                    sheet.nodes[*node] = Rect { x, y, w: words + widest(&lines) - x, h };
                    (busy.heard[*from], busy.heard[*to]) = (y, y + rows - 1);
                    y += h;
                }
                Step::Note { side, node } => {
                    let (Side::Left(actor) | Side::Right(actor) | Side::Over(actor, _)) = *side;
                    let mut lines = wrap(&spec.nodes[*node].signed_label(), room - 4);
                    if lines.is_empty() {
                        lines.push(String::new());
                    }
                    let rect = Rect { x: words, y, w: widest(&lines) + 4, h: lines.len() as i32 + 2 };
                    let ink = Ink::Edge;
                    sheet.line((at[actor], y + 1), (words - 1, y + 1), Stroke::Dotted, ink, Some(*node));
                    sheet.nodes[*node] = rect;
                    sheet.put(Shape::Card { rect, lines }, Ink::Plain, Some(*node));
                    y += rect.h;
                }
                Step::Open { title } => {
                    blocks.push((y, title, Vec::new()));
                    y += 1;
                }
                Step::Else { title } => {
                    if let Some((_, _, parts)) = blocks.last_mut() {
                        parts.push((y, title));
                    }
                    y += 1;
                }
                Step::Close => {
                    let Some((top, title, parts)) = blocks.pop() else { continue };
                    let level = 2 * blocks.len() as i32;
                    let (left, right) = (level, end + inset - 1 - level);
                    let title_room = (right - left - 4).max(1) as usize;
                    for (row, title) in parts {
                        sheet.part((left, right), row, &clip(title, title_room));
                    }
                    let rect = Rect { x: left, y: top, w: right - left + 1, h: y - top + 1 };
                    let title = clip(title, title_room);
                    sheet.frames.push(Frame { rect, title, title_at: (left + 2, top) });
                    y += 1;
                }
                Step::Activate(actor) => busy.start(*actor),
                Step::Deactivate(actor) => busy.stop(*actor, y - 1),
            }
        }
        busy.draw(&mut sheet, &at, &tops, y);
        // An outer block closes after the ones in it, and is drawn first.
        sheet.frames.reverse();
        sheet.finish()
    }

    /// The column of each participant's lifeline.
    fn columns(&self, spec: &Spec, cards: &[Vec<String>], text: i32) -> Vec<i32> {
        let half = |actor: usize| (widest(&cards[actor]) + 2 + 2 * padding(text) + 1) / 2 + padding(text);
        let label = |node: usize| widest(&wrap(&spec.nodes[node].signed_label(), text));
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
            .map(|node| wrap(&node.signed_label(), (text / 2).max(8)))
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
        let mut busy = Busy::new(self.actors, y);
        let cover = |blocks: &mut Vec<Block>, from: i32, to: i32| {
            if let Some(block) = blocks.last_mut() {
                let (low, high) = block.span.unwrap_or((from, to));
                block.span = Some((low.min(from), high.max(to)));
            }
        };
        for step in &self.steps {
            match step {
                Step::Message { from, to, stroke, tip, is_both, node } => {
                    let lines = wrap(&spec.nodes[*node].signed_label(), text);
                    let (a, b) = (at[*from], at[*to]);
                    let top = y;
                    let (left, right) = if a == b {
                        send_to_self(&mut sheet, (a, y), 3, (*stroke, *tip), *node);
                        for (n, line) in lines.iter().enumerate() {
                            sheet.text((a + 5, y + n as i32), line.clone(), Ink::Plain, Some(*node));
                        }
                        y += 1.max(lines.len() as i32 - 1);
                        (a, a + 5 + widest(&lines))
                    } else {
                        let (left, right) = (a.min(b), a.max(b));
                        for line in &lines {
                            let x = left + (right - left + 1 - line.width() as i32) / 2;
                            sheet.text((x, y), line.clone(), Ink::Plain, Some(*node));
                            y += 1;
                        }
                        send(&mut sheet, (a, b), y, (*stroke, *tip, *is_both), *node);
                        (left, right)
                    };
                    sheet.nodes[*node] = Rect { x: left, y: top, w: right - left + 1, h: y - top + 1 };
                    (busy.heard[*from], busy.heard[*to]) = (y, y);
                    cover(&mut blocks, left, right);
                    y += 1;
                }
                Step::Note { side, node } => {
                    let mut lines = wrap(&spec.nodes[*node].signed_label(), text);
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
                        sheet.part((left, right), row, &title);
                    }
                    let rect = Rect { x: left, y: block.top, w: right - left + 1, h: y - block.top + 1 };
                    sheet.frames.push(Frame { rect, title, title_at: (left + 2, block.top) });
                    cover(&mut blocks, left, right);
                    y += 1;
                }
                Step::Activate(actor) => busy.start(*actor),
                Step::Deactivate(actor) => busy.stop(*actor, y - 1),
            }
        }
        busy.draw(&mut sheet, &at, &vec![head; self.actors], y);
        // An outer block closes after the ones in it, and is drawn first.
        sheet.frames.reverse();
        sheet.finish()
    }
}

#[cfg(test)]
mod tests {
    use crate::charts::tests::{drawn, read};
    use crate::charts::Chart;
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
    fn in_a_narrow_terminal_the_words_stand_beside_the_lines() {
        let text = include_str!("../../examples/login.mmd");
        for width in [32, 36, 44] {
            let lines = drawn(text, width);
            let all = lines.join("\n");
            let has = |words: &str| all.contains(words);
            assert!(has("├─▶") && has("dashboard") && has("cookie") && has("alt"), "{width}:\n{all}");
        }
    }

    #[test]
    fn a_block_goes_round_its_steps() {
        let spec = read("sequenceDiagram\na->>b: 1\nalt x\nb->>c: 2\nelse y\nc->>c: 3\nend\na->>b: 4");
        let Some(Chart::Sequence(chart)) = &spec.chart else { panic!() };
        for layout in [chart.layout(&spec, None), chart.beside(&spec, 40)] {
            let frame = layout.frames[0].rect;
            let is_inside = |node: usize| {
                let rect = layout.nodes[node];
                rect.y > frame.y && rect.y + rect.h < frame.y + frame.h && rect.x > frame.x && rect.x + rect.w < frame.x + frame.w
            };
            let inside: Vec<bool> = (3..7).map(is_inside).collect();
            assert_eq!(inside, [false, true, true, false]);
        }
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
