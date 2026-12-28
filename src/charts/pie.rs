//! Pie charts. A round pie is hard to read in characters, so each slice is a
//! bar beside its share.

use super::{number, widest, Chart, Ink, Shape, Sheet};
use crate::layout::{clip, Layout, Rect};
use crate::mermaid::{split_word, words};
use crate::spec::{Node, Spec};
use anyhow::{bail, Context, Result};
use unicode_width::UnicodeWidthStr;

#[derive(Debug, Clone, Default)]
pub struct Pie {
    values: Vec<f64>,
    /// Whether the values are written as well as the shares.
    has_values: bool,
}

#[derive(Default)]
pub struct Reader {
    chart: Pie,
    slices: Vec<Node>,
    title: Option<String>,
}

impl Reader {
    pub fn new(rest: &str) -> Result<Self> {
        let mut reader = Reader::default();
        super::Reader::line(&mut reader, rest)?;
        Ok(reader)
    }
}

impl super::Reader for Reader {
    fn line(&mut self, line: &str) -> Result<()> {
        let (word, rest) = split_word(line);
        match word {
            "" | "accTitle:" | "accDescr:" => {}
            "showData" => {
                self.chart.has_values = true;
                self.line(rest)?;
            }
            "title" => self.title = Some(words(rest)),
            _ => {
                let (label, value) = line
                    .rsplit_once(':')
                    .with_context(|| format!("a slice is `\"label\" : value`, and this one \"{line}\""))?;
                let value: f64 = value
                    .trim()
                    .parse()
                    .with_context(|| format!("\"{}\" is not a number", value.trim()))?;
                if !value.is_finite() || value < 0.0 {
                    bail!("a slice cannot be {value}");
                }
                self.chart.values.push(value);
                self.slices.push(Node { id: words(label), ..Node::default() });
            }
        }
        Ok(())
    }

    fn finish(mut self: Box<Self>, spec: &mut Spec) -> Result<()> {
        let total: f64 = self.chart.values.iter().sum();
        if !self.slices.is_empty() && total <= 0.0 {
            bail!("the slices of the pie add up to nothing");
        }
        for (node, value) in self.slices.iter_mut().zip(&self.chart.values) {
            let share = share_of(*value, total);
            node.detail = Some(format!("{share} of {}\n{}", number(total), number(*value)));
        }
        spec.nodes = self.slices;
        spec.title = self.title.or(spec.title.take());
        spec.chart = Some(Chart::Pie(self.chart));
        Ok(())
    }
}

fn share_of(value: f64, total: f64) -> String {
    format!("{:.1}%", value / total * 100.0)
}

const BAR: i32 = 40;

impl Pie {
    pub fn layout(&self, spec: &Spec, width: Option<i32>) -> Layout {
        let total: f64 = self.values.iter().sum();
        let most = self.values.iter().copied().fold(0.0, f64::max);
        let shares: Vec<String> = self
            .values
            .iter()
            .map(|&value| {
                let share = share_of(value, total);
                if self.has_values { format!("{share:>6}  {}", number(value)) } else { format!("{share:>6}") }
            })
            .collect();
        let labels: Vec<String> = spec.nodes.iter().map(|node| clip(node.label(), 30)).collect();
        // A cell on each side, and one between the parts.
        let room = width.unwrap_or(i32::MAX) - 4 - widest(&shares);
        let label = widest(&labels).min((room / 2).max(6));
        let bar = (room - label).clamp(3, BAR);

        let mut sheet = Sheet::new(spec.nodes.len());
        for (i, value) in self.values.iter().enumerate() {
            let y = i as i32;
            let text = clip(&labels[i], label as usize);
            let x = label - text.width() as i32;
            sheet.text((x, y), text, Ink::Plain, Some(i));
            let length = (value / most * bar as f64) as f32;
            sheet.put(Shape::Bar { x: label + 1, y, length }, Ink::Series(i), Some(i));
            // The share stands at the end of its bar.
            let end = label + 1 + (length.ceil() as i32) + 1;
            sheet.text((end, y), shares[i].trim_start(), Ink::Muted, Some(i));
            sheet.nodes[i] = Rect { x: 0, y, w: end + shares[i].width() as i32, h: 1 };
        }
        sheet.finish()
    }
}

#[cfg(test)]
mod tests {
    use crate::charts::tests::{drawn, read};
    use crate::spec::Spec;

    #[test]
    fn shares_are_of_the_whole_and_bars_of_the_largest() {
        let lines = drawn("pie showData\ntitle Pets\n\"Dogs\" : 30\n\"Cats: all\" : 10", 60);
        assert!(lines[0].contains("75.0%  30") && lines[1].contains("25.0%  10"));
        let bar = |line: &str| line.matches('█').count();
        assert_eq!(bar(&lines[0]) / bar(&lines[1]), 3);
        assert_eq!(read("pie title Pets\n\"a\": 1").title.as_deref(), Some("Pets"));
    }

    #[test]
    fn a_pie_of_nothing_is_refused() {
        for text in ["pie", "pie\n\"a\" : 0", "pie\n\"a\" : -1", "pie\n\"a\" : many", "pie\nhello"] {
            assert!(Spec::parse(text).is_err(), "{text}");
        }
    }
}
