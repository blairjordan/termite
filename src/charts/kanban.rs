//! Kanban boards: columns of cards, side by side or, where it is narrow, below
//! each other.

use super::{shape, unique, widest, wrap, Chart, Ink, Shape, Sheet};
use crate::layout::{Layout, Rect};
use crate::mermaid::{fields, words};
use crate::spec::{Node, Spec, Stroke};
use crate::theme::priority_series;
use anyhow::{bail, Context, Result};
use unicode_width::UnicodeWidthStr;

#[derive(Debug, Clone, Default)]
pub struct Kanban {
    columns: Vec<Column>,
}

#[derive(Debug, Clone)]
struct Column {
    node: usize,
    cards: Vec<Card>,
}

#[derive(Debug, Clone)]
struct Card {
    node: usize,
    /// What stands under its words: a ticket, and who has it.
    note: String,
    /// What is given with it, such as its `priority`.
    given: Vec<(String, String)>,
}

impl Card {
    fn given(&self, name: &str) -> Option<&str> {
        let found = self.given.iter().rev().find(|(other, value)| other == name && !value.is_empty());
        found.map(|(_, value)| value.as_str())
    }
}

#[derive(Default)]
pub struct Reader {
    chart: Kanban,
    nodes: Vec<Node>,
    /// The blanks before a column, and before the last item.
    level: Option<usize>,
    last: usize,
    /// An item that goes on in the next line, and the blanks before it.
    open: Option<(usize, String)>,
}

impl Reader {
    pub fn new(rest: &str) -> Result<Self> {
        if !rest.is_empty() {
            bail!("`kanban` stands alone in its line, and \"{rest}\" follows it");
        }
        Ok(Reader::default())
    }

    fn item(&mut self, blanks: usize, text: &str) -> Result<()> {
        let (text, given) = match text.split_once("@{") {
            Some((text, inside)) => (text.trim(), fields(inside).context("a `@{` is not closed")?.0),
            None => (text, Vec::new()),
        };
        let level = *self.level.get_or_insert(blanks);
        if blanks < level {
            bail!("\"{text}\" is further left than the first column");
        }
        // A line such as `ticket: 7` below a card is a card of its own to
        // Mermaid, and yet nobody who writes one means that.
        let card = self.chart.columns.last_mut().and_then(|column| column.cards.last_mut());
        if let (Some(card), Some((name, value))) = (card, text.split_once(':')) {
            if blanks > self.last && GIVEN.contains(&name.trim()) {
                card.given.push((name.trim().to_string(), words(value)));
                return Ok(());
            }
        }
        self.last = blanks;
        let (id, label) = shape(text);
        let label = words(label);
        let id = unique(&self.nodes, if id.is_empty() { label.clone() } else { id.to_string() });
        let node = self.nodes.len();
        self.nodes.push(Node { id, label: Some(label), ..Node::default() });
        if blanks == level {
            self.chart.columns.push(Column { node, cards: Vec::new() });
        } else {
            let column = self.chart.columns.last_mut().context("a card comes before any column")?;
            column.cards.push(Card { node, note: String::new(), given });
        }
        Ok(())
    }
}

/// What a card may be given in lines of its own.
const GIVEN: [&str; 4] = ["id", "ticket", "assigned", "priority"];

/// Whether an item goes on in the next line: in quotes, or in its `@{ }`.
fn is_open(text: &str) -> bool {
    text.matches('"').count() % 2 == 1
        || text.split_once("@{").is_some_and(|(_, inside)| fields(inside).is_none())
}

impl super::Reader for Reader {
    fn line(&mut self, line: &str) -> Result<()> {
        self.indented(0, line)
    }

    fn indented(&mut self, blanks: usize, line: &str) -> Result<()> {
        let (blanks, line) = match self.open.take() {
            Some((blanks, before)) => (blanks, format!("{before}\n{line}")),
            None => (blanks, line.to_string()),
        };
        if is_open(&line) {
            self.open = Some((blanks, line));
            return Ok(());
        }
        // An icon or a class belongs to the item above it.
        if line.is_empty() || line.starts_with(":::") || line.starts_with("::icon") {
            return Ok(());
        }
        self.item(blanks, &line)
    }

    fn finish(mut self: Box<Self>, spec: &mut Spec) -> Result<()> {
        if let Some((_, text)) = self.open {
            bail!("\"{text}\" is not closed");
        }
        for column in &mut self.chart.columns {
            let count = column.cards.len();
            let cards = if count == 1 { "card" } else { "cards" };
            let head = &mut self.nodes[column.node];
            head.kind = Some("column".to_string());
            head.detail = Some(format!("{count} {cards}"));
            let place = format!("in {}", head.label());
            for card in &mut column.cards {
                let (ticket, person) = (card.given("ticket"), card.given("assigned"));
                let mut detail = vec![place.clone()];
                detail.extend(ticket.map(|ticket| format!("ticket {ticket}")));
                detail.extend(person.map(|person| format!("assigned to {person}")));
                let note = ticket.into_iter().chain(person).collect::<Vec<_>>().join(" · ");
                if let Some(id) = card.given("id") {
                    let id = unique(&self.nodes, id.to_string());
                    self.nodes[card.node].id = id;
                }
                let node = &mut self.nodes[card.node];
                node.detail = Some(detail.join("\n"));
                node.kind = card.given("priority").map(|priority| format!("{} priority", priority.to_lowercase()));
                if let Some(label) = card.given("label") {
                    node.label = Some(label.to_string());
                }
                card.note = note;
            }
        }
        spec.nodes = self.nodes;
        spec.chart = Some(Chart::Kanban(self.chart));
        Ok(())
    }
}

/// The cells between two columns.
const GAP: i32 = 3;
/// The widest and the narrowest a column is.
const MOST: i32 = 30;
const LEAST: i32 = 14;

impl Kanban {
    pub fn layout(&self, spec: &Spec, width: Option<i32>) -> Layout {
        let count = self.columns.len() as i32;
        let room = width.map_or(i32::MAX / 2, |width| width - 2);
        let label = |node: usize| spec.nodes[node].signed_label();
        let title = |column: &Column| format!("{}  {}", label(column.node), column.cards.len());
        let natural = self.columns.iter().flat_map(|column| {
            let cards = column.cards.iter().map(|card| label(card.node).width().max(card.note.width()) + 2);
            cards.chain([title(column).width()])
        });
        let natural = (natural.max().unwrap_or(0) as i32).clamp(LEAST, MOST);
        // As many beside each other as there is room for, and then as wide.
        let beside = ((room + GAP) / (LEAST + GAP)).clamp(1, count.max(1));
        let wide = natural.min((room + GAP) / beside - GAP);

        let mut sheet = Sheet::new(spec.nodes.len());
        let mut top = 0;
        for (row, columns) in self.columns.chunks(beside as usize).enumerate() {
            let titles: Vec<Vec<String>> = columns.iter().map(|column| wrap(&title(column), wide)).collect();
            let head = titles.iter().map(Vec::len).max().unwrap_or(0) as i32;
            let mut end = top + head + 1;
            for (n, column) in columns.iter().enumerate() {
                let x = n as i32 * (wide + GAP);
                let ink = Ink::Series(row * beside as usize + n);
                // A short title stands on the line, as the long ones do.
                let first = top + head - titles[n].len() as i32;
                for (line, words) in titles[n].iter().enumerate() {
                    sheet.entry((x, first + line as i32), words.as_str(), true, ink, Some(column.node));
                }
                let line = top + head;
                sheet.line((x, line), (x + wide - 1, line), Stroke::Thick, ink, None);
                sheet.nodes[column.node] = Rect { x, y: top, w: wide, h: head };
                let mut y = line + 1;
                for card in &column.cards {
                    let priority = spec.nodes[card.node].kind.as_deref().and_then(priority_series);
                    let bar = priority.map_or(Ink::Edge, Ink::Series);
                    let words = wrap(&label(card.node), wide - 2);
                    let note = wrap(&card.note, wide - 2);
                    let rows = (words.len() + note.len()).max(1) as i32;
                    let w = widest(&words).max(widest(&note)) + 2;
                    sheet.nodes[card.node] = Rect { x, y, w, h: rows };
                    for row in y..y + rows {
                        sheet.put(Shape::Bar { x, y: row, length: 0.5 }, bar, Some(card.node));
                    }
                    let inks = words.iter().map(|_| Ink::Plain).chain(note.iter().map(|_| Ink::Muted));
                    for (words, ink) in words.iter().chain(&note).zip(inks) {
                        sheet.entry((x + 2, y), words.as_str(), false, ink, Some(card.node));
                        y += 1;
                    }
                    end = end.max(y);
                    y += 1;
                }
            }
            top = end + 1;
        }
        sheet.finish()
    }
}

#[cfg(test)]
mod tests {
    use crate::charts::tests::{drawn, read};
    use crate::spec::Spec;

    const BOARD: &str = "kanban\n  Todo\n    [Write the docs]\n    fix[Fix it]@{ ticket: MC-1, assigned: 'Ann, Bo', priority: 'Very High' }\n  id2[In progress]\n      deep[Deep]\n  Done";

    #[test]
    fn an_item_as_far_left_as_the_first_is_a_column() {
        let spec = read(BOARD);
        let ids: Vec<&str> = spec.nodes.iter().map(|node| node.id.as_str()).collect();
        assert_eq!(ids, ["Todo", "Write the docs", "fix", "id2", "deep", "Done"]);
        assert_eq!(spec.nodes[2].detail.as_deref(), Some("in Todo\nticket MC-1\nassigned to Ann, Bo"));
        assert_eq!(spec.nodes[2].kind.as_deref(), Some("very high priority"));
        assert_eq!(spec.nodes[5].detail.as_deref(), Some("0 cards"));
    }

    #[test]
    fn columns_go_below_each_other_where_it_is_narrow() {
        let wide = drawn(BOARD, 80);
        assert!(wide[0].contains("Todo") && wide[0].contains("In progress") && wide[0].contains("Done"), "{wide:?}");
        let narrow = drawn(BOARD, 20).join("\n");
        assert!(narrow.find("Todo") < narrow.find("MC-1") && narrow.find("MC-1") < narrow.find("In progress"));
    }

    #[test]
    fn what_a_card_has_may_be_over_several_lines() {
        let spec = read("kanban\n  a\n    b[Say it's done]@{\n      ticket: 7\n      assigned: \"Ann\"\n    }\n    c");
        assert_eq!(spec.nodes[1].detail.as_deref(), Some("in a\nticket 7\nassigned to Ann"));
        assert_eq!(spec.nodes[2].label(), "c");
    }

    #[test]
    fn what_is_given_below_a_card_is_the_cards() {
        let spec = read("kanban\n  a\n    b[Fix it]\n      id: b1\n      ticket: 7\n      priority: High\n    ticket: 8");
        let ids: Vec<&str> = spec.nodes.iter().map(|node| node.id.as_str()).collect();
        assert_eq!(ids, ["a", "b1", "ticket: 8"]);
        assert_eq!(spec.nodes[1].kind.as_deref(), Some("high priority"));
        assert_eq!(spec.nodes[1].detail.as_deref(), Some("in a\nticket 7"));
    }

    #[test]
    fn what_cannot_be_read_is_refused() {
        for text in ["", "    a\n  b", "  a\n    b@{ ticket: 1", "  a[\"b"] {
            assert!(Spec::parse(&format!("kanban\n{text}")).is_err(), "{text}");
        }
    }
}
