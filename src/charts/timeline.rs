//! Timelines: periods down a line, and what happened in each beside it.

use super::{unique, widest, wrap, Chart, DotShape, Hold, Ink, Shape, Sheet};
use crate::layout::{Layout, Rect};
use crate::mermaid::{split_word, words};
use crate::spec::{Node, Spec, Stroke};
use anyhow::{bail, Result};

#[derive(Debug, Clone, Default)]
pub struct Timeline {
    rows: Vec<Row>,
}

/// One entry, in the order it is written.
#[derive(Debug, Clone)]
enum Row {
    Section(String),
    /// The node of a period.
    Period(usize),
    /// The node of something in the period before it.
    Event(usize),
}

#[derive(Default)]
pub struct Reader {
    chart: Timeline,
    nodes: Vec<Node>,
    title: Option<String>,
    section: Option<String>,
    period: Option<String>,
}

impl Reader {
    pub fn new(rest: &str) -> Result<Self> {
        // Mermaid takes a direction here; a terminal scrolls down either way.
        if !matches!(rest, "" | "LR" | "TD") {
            bail!("`timeline` stands alone in its line, and \"{rest}\" follows it");
        }
        Ok(Reader::default())
    }

    fn node(&mut self, label: String, kind: &str, detail: Vec<String>) -> usize {
        self.nodes.push(Node {
            id: unique(&self.nodes, label.clone()),
            label: Some(label),
            kind: Some(kind.to_string()),
            detail: Some(detail.join("\n")).filter(|detail| !detail.is_empty()),
            ..Node::default()
        });
        self.nodes.len() - 1
    }
}

/// The text up to a colon with a blank after it, as `10:30` has none, and the
/// text after that.
fn part(text: &str) -> (&str, Option<&str>) {
    let is_end = |at: usize| text[at + 1..].chars().next().is_none_or(char::is_whitespace);
    match text.match_indices(':').find(|&(at, _)| is_end(at)) {
        Some((at, _)) => (text[..at].trim(), Some(text[at + 1..].trim())),
        None => (text.trim(), None),
    }
}

impl super::Reader for Reader {
    fn line(&mut self, line: &str) -> Result<()> {
        let (word, after) = split_word(line);
        match word {
            "" | "accTitle:" | "accDescr:" => return Ok(()),
            "title" => {
                self.title = Some(words(after));
                return Ok(());
            }
            "section" => {
                let title = words(after);
                self.chart.rows.push(Row::Section(title.clone()));
                self.section = Some(title).filter(|title| !title.is_empty());
                return Ok(());
            }
            _ => {}
        }
        let (period, mut rest) = part(line);
        let section = self.section.iter().map(|section| format!("in {section}")).collect::<Vec<_>>();
        if !period.is_empty() {
            let label = words(period);
            self.period = Some(label.clone());
            let node = self.node(label, "period", section.clone());
            self.chart.rows.push(Row::Period(node));
        }
        // A line that begins with a colon goes on with the last period.
        let Some(period) = self.period.clone() else {
            bail!("\"{line}\" comes before any period");
        };
        while let Some(text) = rest {
            let (event, next) = part(text);
            if !event.is_empty() {
                let mut detail = vec![period.clone()];
                detail.extend(section.iter().cloned());
                let node = self.node(words(event), "event", detail);
                self.chart.rows.push(Row::Event(node));
            }
            rest = next;
        }
        Ok(())
    }

    fn finish(self: Box<Self>, spec: &mut Spec) -> Result<()> {
        spec.nodes = self.nodes;
        spec.title = self.title.or(spec.title.take());
        spec.chart = Some(Chart::Timeline(self.chart));
        Ok(())
    }
}

impl Timeline {
    pub fn layout(&self, spec: &Spec, width: Option<i32>) -> Layout {
        let width = width.unwrap_or(100) - 2;
        let period = |row: &Row| match row {
            Row::Period(node) => Some(wrap(&spec.nodes[*node].signed_label(), (width / 3).clamp(8, 24))),
            _ => None,
        };
        // The line stands after the periods, and the words after the line.
        let line = self.rows.iter().filter_map(period).map(|lines| widest(&lines)).max().unwrap_or(0) + 1;
        let text = line + 3;
        let room = (width - text).clamp(8, 60);

        let mut sheet = Sheet::new(spec.nodes.len());
        let mut ink = Ink::Series(0);
        let mut sections = 0;
        // The next row for the words, and the first one past the last period.
        let (mut y, mut end) = (0, 0);
        for (n, row) in self.rows.iter().enumerate() {
            match row {
                Row::Section(title) => {
                    ink = Ink::Series(sections);
                    sections += 1;
                    y = y.max(end) + (n > 0) as i32;
                    for title in wrap(title, room) {
                        sheet.entry((text, y), title, true, ink, None);
                        y += 1;
                    }
                    end = y;
                }
                Row::Period(node) => {
                    y = y.max(end);
                    let lines = period(row).unwrap_or_default();
                    let w = widest(&lines);
                    sheet.nodes[*node] = Rect { x: line - 1 - w, y, w: w + 2, h: lines.len().max(1) as i32 };
                    for (n, words) in lines.iter().enumerate() {
                        let x = line - 1 - widest(std::slice::from_ref(words));
                        let at = (x, y + n as i32);
                        let words = Shape::Text { at, text: words.clone(), is_bold: true, hold: Hold::End };
                        sheet.put(words, Ink::Plain, Some(*node));
                    }
                    sheet.put(Shape::Dot { at: (line, y), shape: DotShape::Round }, ink, Some(*node));
                    end = y + lines.len().max(1) as i32;
                }
                Row::Event(node) => {
                    // What goes on in the next line stands in a little.
                    let lines = wrap(&spec.nodes[*node].signed_label(), room - 2);
                    let w = widest(&lines) + if lines.len() > 1 { 2 } else { 0 };
                    sheet.nodes[*node] = Rect { x: text, y, w, h: lines.len().max(1) as i32 };
                    for (n, words) in lines.into_iter().enumerate() {
                        let x = text + if n > 0 { 2 } else { 0 };
                        sheet.entry((x, y), words, false, Ink::Plain, Some(*node));
                        y += 1;
                    }
                }
            }
        }
        let last = (y.max(end) - 1).max(0);
        let mut lines = Sheet::default();
        lines.line((line, 0), (line, last), Stroke::Solid, Ink::Frame, None);
        sheet.marks.splice(0..0, lines.marks);
        sheet.finish()
    }
}

#[cfg(test)]
mod tests {
    use crate::charts::tests::{drawn, read};
    use crate::spec::Spec;

    const TEXT: &str = "timeline\ntitle Phones\nsection Early\n2007 : iPhone\n     : Kindle\nsection Late\n2010 : iPad : Instagram\n10:30 : Now";

    #[test]
    fn events_stand_beside_their_period() {
        let lines = drawn(TEXT, 60);
        let lines: Vec<&str> = lines.iter().map(|line| line.trim()).collect();
        assert_eq!(
            lines,
            [
                "│  Early",
                "2007 ●  iPhone",
                "│  Kindle",
                "│",
                "│  Late",
                "2010 ●  iPad",
                "│  Instagram",
                "10:30 ●  Now"
            ]
        );
    }

    #[test]
    fn an_event_says_when_it_was_and_in_which_section() {
        let spec = read(TEXT);
        let event = &spec.nodes[spec.index_of("Kindle").unwrap()];
        assert_eq!(event.detail.as_deref(), Some("2007\nin Early"));
        assert_eq!(spec.title.as_deref(), Some("Phones"));
    }

    #[test]
    fn an_event_before_any_period_is_refused() {
        assert!(Spec::parse("timeline\n: lost").is_err());
        assert!(Spec::parse("timeline").is_err());
    }
}
