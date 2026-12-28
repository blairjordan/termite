//! XY charts: bars and lines over the same categories.

use super::{number, widest, Chart, Ink, Shape, Sheet};
use crate::layout::{clip, Layout, Rect};
use crate::mermaid::{split_word, words};
use crate::spec::{Node, Spec, Stroke};
use anyhow::{bail, Context, Result};
use unicode_width::UnicodeWidthStr;

#[derive(Debug, Clone, Default)]
pub struct Xy {
    is_level: bool,
    x_title: String,
    y_title: String,
    /// The lowest and the highest value the chart is drawn for.
    range: (f64, f64),
    series: Vec<Series>,
}

#[derive(Debug, Clone)]
struct Series {
    name: Option<String>,
    is_line: bool,
    values: Vec<f64>,
}

#[derive(Default)]
pub struct Reader {
    chart: Xy,
    categories: Vec<String>,
    x_range: Option<(f64, f64)>,
    y_range: Option<(f64, f64)>,
    title: Option<String>,
}

/// The items of `[a, "b, c", d]`.
fn items(text: &str) -> Result<Vec<String>> {
    let inside = text
        .trim()
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .with_context(|| format!("expected a list such as `[1, 2]` and found \"{}\"", text.trim()))?;
    let mut parts = vec![String::new()];
    let mut is_quoted = false;
    for c in inside.chars() {
        is_quoted ^= c == '"';
        match parts.last_mut() {
            Some(last) if c != ',' || is_quoted => last.push(c),
            _ => parts.push(String::new()),
        }
    }
    Ok(parts.iter().map(|part| words(part)).filter(|part| !part.is_empty()).collect())
}

/// A title in quotes or in one word, and what follows it.
fn titled(text: &str) -> (String, &str) {
    let text = text.trim();
    if let Some((title, rest)) = text.strip_prefix('"').and_then(|rest| rest.split_once('"')) {
        return (words(title), rest.trim());
    }
    let is_title = !text.starts_with('[') && text.split("-->").next().is_some_and(|word| word.trim().parse::<f64>().is_err());
    if !is_title {
        return (String::new(), text);
    }
    let end = text.find('[').unwrap_or_else(|| split_word(text).0.len());
    (words(&text[..end]), text[end..].trim())
}

fn range(text: &str) -> Result<Option<(f64, f64)>> {
    if text.is_empty() {
        return Ok(None);
    }
    let ends = text.split_once("-->").and_then(|(low, high)| {
        Some((low.trim().parse::<f64>().ok()?, high.trim().parse::<f64>().ok()?))
    });
    match ends {
        Some((low, high)) if low.is_finite() && high.is_finite() && low < high => Ok(Some((low, high))),
        _ => bail!("an axis runs `lowest --> highest`, and this one \"{text}\""),
    }
}

impl Reader {
    pub fn new(rest: &str) -> Result<Self> {
        let chart = Xy { is_level: rest.trim() == "horizontal", ..Xy::default() };
        Ok(Reader { chart, ..Reader::default() })
    }
}

impl super::Reader for Reader {
    fn line(&mut self, line: &str) -> Result<()> {
        let (word, rest) = split_word(line.trim_end_matches(';'));
        match word {
            "" | "accTitle:" | "accDescr:" => {}
            "title" => self.title = Some(words(rest)),
            "x-axis" => {
                let (title, rest) = titled(rest);
                self.chart.x_title = title;
                if rest.starts_with('[') {
                    self.categories = items(rest)?;
                } else {
                    self.x_range = range(rest)?;
                }
            }
            "y-axis" => {
                let (title, rest) = titled(rest);
                self.chart.y_title = title;
                self.y_range = range(rest)?;
            }
            "bar" | "line" => {
                let (name, rest) = titled(rest);
                let values = items(rest)?
                    .iter()
                    .map(|item| match item.parse::<f64>() {
                        Ok(value) if value.is_finite() => Ok(value),
                        _ => bail!("\"{item}\" is not a number"),
                    })
                    .collect::<Result<Vec<f64>>>()?;
                let name = Some(name).filter(|name| !name.is_empty());
                self.chart.series.push(Series { name, is_line: word == "line", values });
            }
            _ => bail!("an XY chart has no `{word}`"),
        }
        Ok(())
    }

    fn finish(mut self: Box<Self>, spec: &mut Spec) -> Result<()> {
        let chart = &mut self.chart;
        let count = chart.series.iter().map(|series| series.values.len()).max().unwrap_or(0);
        if count == 0 {
            bail!("the chart has no `bar` and no `line`");
        }
        if self.categories.is_empty() {
            let (low, high) = self.x_range.unwrap_or((1.0, count as f64));
            let step = (high - low) / (count.max(2) - 1) as f64;
            self.categories = (0..count).map(|i| number(low + step * i as f64)).collect();
        }
        for at in self.categories.len()..count {
            self.categories.push((at + 1).to_string());
        }

        let values = || chart.series.iter().flat_map(|series| series.values.iter().copied());
        let (low, high) = (values().fold(0.0, f64::min), values().fold(0.0, f64::max));
        chart.range = self.y_range.unwrap_or_else(|| {
            let step = step_of(high - low);
            ((low / step).floor() * step, (high / step).ceil() * step)
        });
        if chart.range.0 == chart.range.1 {
            chart.range.1 += 1.0;
        }

        for (at, category) in self.categories.iter().enumerate() {
            let lines: Vec<String> = chart
                .series
                .iter()
                .enumerate()
                .filter_map(|(n, series)| Some(format!("{}: {}", series.name(n), number(*series.values.get(at)?))))
                .collect();
            // Two categories may have one name, and an id may not.
            let is_new = !spec.nodes.iter().any(|node| node.id == *category);
            let id = if is_new { category.clone() } else { format!("{category} ({})", at + 1) };
            let detail = Some(lines.join("\n"));
            spec.nodes.push(Node { id, label: Some(category.clone()), detail, ..Node::default() });
        }
        spec.title = self.title.or(spec.title.take());
        spec.chart = Some(Chart::Xy(self.chart));
        Ok(())
    }
}

impl Series {
    fn name(&self, at: usize) -> String {
        let kind = if self.is_line { "line" } else { "bar" };
        self.name.clone().unwrap_or_else(|| format!("{kind} {}", at + 1))
    }
}

/// The round number that divides a range in about five.
fn step_of(range: f64) -> f64 {
    if range <= 0.0 {
        return 1.0;
    }
    let size = 10f64.powf((range / 5.0).log10().floor());
    [1.0, 2.0, 2.5, 5.0, 10.0].into_iter().map(|by| by * size).find(|step| range / step <= 5.0).unwrap_or(range)
}

/// The rows of the plot when it stands.
const HEIGHT: i32 = 14;

impl Xy {
    pub fn layout(&self, spec: &Spec, width: Option<i32>) -> Layout {
        let mut sheet = Sheet::new(spec.nodes.len());
        if self.is_level {
            self.lie(spec, width, &mut sheet);
        } else {
            self.stand(spec, width, &mut sheet);
        }
        sheet.finish()
    }

    fn bars(&self) -> Vec<usize> {
        (0..self.series.len()).filter(|&at| !self.series[at].is_line).collect()
    }

    fn ticks(&self) -> Vec<f64> {
        let (low, high) = self.range;
        let step = step_of(high - low);
        let first = (low / step - 1e-9).ceil() as i64;
        let last = (high / step + 1e-9).floor() as i64;
        (first..=last).map(|n| n as f64 * step).collect()
    }

    /// Which colour is which, over as many rows as `width` makes it.
    fn legend(&self, x: i32, y: i32, width: i32, sheet: &mut Sheet) {
        if self.series.len() < 2 && self.series.iter().all(|series| series.name.is_none()) {
            return;
        }
        let (mut at, mut row) = (x, y);
        for (n, series) in self.series.iter().enumerate() {
            let name = series.name(n);
            let room = name.width() as i32 + 4;
            if at > x && at + room > x + width {
                (at, row) = (x, row + 1);
            }
            let sign = if series.is_line { "●" } else { "■" };
            sheet.text((at, row), sign, Ink::Series(n), None);
            sheet.text((at + 2, row), clip(&name, width.max(6) as usize - 2), Ink::Muted, None);
            at += room;
        }
    }

    fn stand(&self, spec: &Spec, width: Option<i32>, sheet: &mut Sheet) {
        let count = spec.nodes.len() as i32;
        let labels: Vec<String> = spec.nodes.iter().map(|node| clip(node.label(), 16)).collect();
        let ticks = self.ticks();
        let numbers: Vec<String> = ticks.iter().map(|&tick| number(tick)).collect();
        let axis = widest(&numbers) + 1;
        let bars = self.bars();
        let bar_count = bars.len().max(1) as i32;

        // A category takes what its label and its bars need, or what there is.
        let wanted = (widest(&labels) + 2).max(bar_count * 3 + 1).max(5);
        let room = width.map_or(wanted, |width| (width - axis - 3) / count);
        let column = wanted.min(room).max(bar_count);
        let gap = if column > bar_count { 1 } else { 0 };
        let bar = ((column - gap) / bar_count).clamp(1, 6);
        let left = axis + 1;

        let (low, high) = self.range;
        let row = |value: f64| ((high - value.clamp(low, high)) / (high - low) * HEIGHT as f64) as f32;
        // Bars begin at nought, or at the end of the axis nearest to it.
        let base = row(0.0).round() as i32;

        if !self.y_title.is_empty() {
            sheet.text((0, -1), clip(&self.y_title, (left + column * count).max(6) as usize), Ink::Muted, None);
        }
        sheet.line((axis, 0), (axis, HEIGHT), Stroke::Solid, Ink::Frame, None);
        sheet.line((axis, HEIGHT), (axis + column * count, HEIGHT), Stroke::Solid, Ink::Frame, None);
        let mut above = None;
        for (tick, text) in ticks.iter().zip(&numbers).rev() {
            let y = row(*tick).round() as i32;
            if above != Some(y) {
                sheet.text((axis - 1 - text.width() as i32, y), text.clone(), Ink::Muted, None);
            }
            above = Some(y);
        }

        let middle = |at: i32| left + column * at + (column - gap) / 2;
        for (n, &series) in bars.iter().enumerate() {
            for (at, &value) in self.series[series].values.iter().enumerate() {
                let group = bar * bar_count;
                let start = left + column * at as i32 + (column - gap - group) / 2;
                let shape = Shape::Column { x: start + bar * n as i32, width: bar, base, tip: row(value) };
                sheet.put(shape, Ink::Series(series), Some(at));
            }
        }
        for (n, series) in self.series.iter().enumerate().filter(|(_, series)| series.is_line) {
            let points = series.values.iter().enumerate();
            // A point on the axis itself is drawn just above it.
            let top = (HEIGHT - 1) as f32;
            let points = points.map(|(at, &value)| (middle(at as i32), row(value).min(top))).collect();
            sheet.put(Shape::Plot { points }, Ink::Series(n), None);
        }

        // Where the names do not all fit, some stand for those between.
        let every = (widest(&labels) + column) / column;
        for (at, label) in labels.iter().enumerate() {
            let x = middle(at as i32) - label.width() as i32 / 2;
            if at as i32 % every == 0 {
                sheet.text((x.max(axis), HEIGHT + 1), label.clone(), Ink::Plain, Some(at));
            }
            sheet.nodes[at] =
                Rect { x: left + column * at as i32, y: 0, w: (column - gap).max(1), h: HEIGHT };
        }
        let wide = column * count;
        let mut y = HEIGHT + 2;
        if !self.x_title.is_empty() {
            let title = clip(&self.x_title, wide.max(6) as usize);
            let x = left + (wide - title.width() as i32).max(0) / 2;
            sheet.text((x, y), title, Ink::Muted, None);
            y += 1;
        }
        self.legend(left, y + 1, wide, sheet);
    }

    /// The chart with its bars to the right, a category a row.
    fn lie(&self, spec: &Spec, width: Option<i32>, sheet: &mut Sheet) {
        let ticks = self.ticks();
        let last = ticks.last().map_or(0, |&tick| number(tick).width() as i32);
        let labels: Vec<String> = spec.nodes.iter().map(|node| clip(node.label(), 24)).collect();
        let room = width.unwrap_or(i32::MAX) - 4 - last;
        let label = widest(&labels).min((room / 2).max(4));
        let plot = (room - label).clamp(6, 50);
        let axis = label + 1;
        let left = axis + 1;

        let (low, high) = self.range;
        let along = |value: f64| ((value.clamp(low, high) - low) / (high - low) * plot as f64) as f32;
        let base = along(0.0);
        let bars = self.bars();
        let rows = bars.len().max(1) as i32;
        let gap = if rows > 1 { 1 } else { 0 };
        let count = spec.nodes.len() as i32;
        let height = count * (rows + gap);

        if !self.x_title.is_empty() {
            sheet.text((0, -1), clip(&self.x_title, (left + plot) as usize), Ink::Muted, None);
        }
        sheet.line((axis, 0), (axis, height), Stroke::Solid, Ink::Frame, None);
        sheet.line((axis, height), (axis + plot, height), Stroke::Solid, Ink::Frame, None);
        for (at, text) in labels.iter().enumerate() {
            let y = at as i32 * (rows + gap);
            let text = clip(text, label as usize);
            sheet.text((label - text.width() as i32, y + (rows - 1) / 2), text, Ink::Plain, Some(at));
            sheet.nodes[at] = Rect { x: 0, y, w: left + plot, h: rows };
        }
        for (n, &series) in bars.iter().enumerate() {
            for (at, &value) in self.series[series].values.iter().enumerate() {
                let (from, to) = (along(value).min(base), along(value).max(base));
                let x = from.round();
                let y = at as i32 * (rows + gap) + n as i32;
                let shape = Shape::Bar { x: left + x as i32, y, length: to - x };
                sheet.put(shape, Ink::Series(series), Some(at));
            }
        }
        for (n, series) in self.series.iter().enumerate().filter(|(_, series)| series.is_line) {
            for (at, &value) in series.values.iter().enumerate() {
                let x = left + (along(value) as i32).min(plot - 1);
                let y = at as i32 * (rows + gap) + (rows - 1) / 2;
                let shape = Shape::Dot { at: (x, y), shape: super::DotShape::Round };
                sheet.put(shape, Ink::Series(n), Some(at));
            }
        }
        let mut free = i32::MIN;
        for &tick in &ticks {
            let text = number(tick);
            let x = left + along(tick) as i32 - text.width() as i32 / 2;
            if x > free {
                free = x + text.width() as i32;
                sheet.text((x, height + 1), text, Ink::Muted, None);
            }
        }
        let mut y = height + 2;
        if !self.y_title.is_empty() {
            let title = clip(&self.y_title, plot as usize);
            let x = left + (plot - title.width() as i32) / 2;
            sheet.text((x, y), title, Ink::Muted, None);
            y += 1;
        }
        self.legend(left, y + 1, plot, sheet);
    }
}

#[cfg(test)]
mod tests {
    use super::step_of;
    use crate::charts::tests::{drawn, read};
    use crate::spec::Spec;

    /// The rows a column of the drawing is filled in.
    fn heights(lines: &[String], text: &str) -> usize {
        let at = lines.iter().find_map(|line| line.split_once(text).map(|(before, _)| before.chars().count()));
        lines.iter().filter(|line| line.chars().nth(at.unwrap()) == Some('█')).count()
    }

    #[test]
    fn a_bar_is_as_high_as_its_value() {
        let lines = drawn("xychart-beta\nx-axis [aaa, bbb]\ny-axis 0 --> 14\nbar [7, 14]", 60);
        assert_eq!((heights(&lines, "aaa"), heights(&lines, "bbb")), (7, 14));
    }

    #[test]
    fn a_category_holds_the_values_of_every_series() {
        let spec = read("xychart-beta\nx-axis Month [Jan, \"Feb, late\"]\nbar \"Sold\" [1, 2.5]\nline [3]");
        assert_eq!(spec.nodes[0].detail.as_deref(), Some("Sold: 1\nline 2: 3"));
        assert_eq!((spec.nodes[1].label(), spec.nodes[1].detail.as_deref()), ("Feb, late", Some("Sold: 2.5")));
    }

    #[test]
    fn a_range_names_the_points_and_a_value_below_nought_goes_down() {
        let spec = read("xychart-beta\nx-axis 10 --> 30\nline [1, 2, 3]");
        assert_eq!(spec.nodes.iter().map(|node| node.label()).collect::<Vec<_>>(), ["10", "20", "30"]);
        let lines = drawn("xychart-beta\nx-axis [up, down]\ny-axis -7 --> 7\nbar [7, -7]", 60);
        assert_eq!((heights(&lines, "up"), heights(&lines, "down")), (7, 7));
    }

    #[test]
    fn steps_are_round_numbers() {
        assert_eq!([step_of(100.0), step_of(7.0), step_of(0.4)], [20.0, 2.0, 0.1]);
    }

    #[test]
    fn a_chart_without_numbers_is_refused() {
        for text in ["xychart-beta", "xychart-beta\nbar [a]", "xychart-beta\nbar 1, 2", "xychart-beta\ny-axis 9 --> 1\nbar [1]"] {
            assert!(Spec::parse(text).is_err(), "{text}");
        }
    }
}
