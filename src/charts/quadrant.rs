//! Quadrant charts: points on two scales, and a name for each quarter.

use super::{number, wrap, Chart, DotShape, Hold, Ink, Shape, Sheet};
use crate::layout::{clip, Layout, Rect};
use crate::mermaid::{split_word, words};
use crate::spec::{Node, Spec, Stroke};
use anyhow::{bail, Context, Result};
use std::collections::HashSet;
use unicode_width::UnicodeWidthStr;

#[derive(Debug, Clone, Default)]
pub struct Quadrant {
    /// Each point, from 0 to 1 to the right and up.
    points: Vec<(f64, f64)>,
    x: Axis,
    y: Axis,
    /// The names of the quarters, from the top right and round to the left.
    names: [Option<String>; 4],
}

/// The words at the low and the high end.
#[derive(Debug, Clone, Default)]
struct Axis {
    low: Option<String>,
    high: Option<String>,
}

#[derive(Default)]
pub struct Reader {
    chart: Quadrant,
    nodes: Vec<Node>,
    title: Option<String>,
}

/// The quarter a point is in: 0 is the top right, 1 the top left, 2 the bottom
/// left and 3 the bottom right.
fn quarter((x, y): (f64, f64)) -> usize {
    match (x >= 0.5, y >= 0.5) {
        (true, true) => 0,
        (false, true) => 1,
        (false, false) => 2,
        (true, false) => 3,
    }
}

impl Reader {
    pub fn new(rest: &str) -> Result<Self> {
        if !rest.is_empty() {
            bail!("`quadrantChart` stands alone in its line, and \"{rest}\" follows it");
        }
        Ok(Reader::default())
    }

    fn point(&mut self, line: &str) -> Result<()> {
        let read = || {
            let (name, place) = line.rsplit_once('[')?;
            let (x, y) = place.split_once(']')?.0.split_once(',')?;
            let name = name.trim_end().strip_suffix(':')?;
            // A class may follow the name.
            let name = name.split_once(":::").map_or(name, |(name, _)| name);
            Some((words(name), x.trim().parse::<f64>().ok()?, y.trim().parse::<f64>().ok()?))
        };
        let (name, x, y) = read()
            .with_context(|| format!("a point is `name: [0.3, 0.6]`, and this one \"{line}\""))?;
        if !(0.0..=1.0).contains(&x) || !(0.0..=1.0).contains(&y) {
            bail!("\"{name}\" is not between 0 and 1");
        }
        self.chart.points.push((x, y));
        let id = super::unique(&self.nodes, name.clone());
        self.nodes.push(Node { id, label: Some(name), ..Node::default() });
        Ok(())
    }
}

/// The words of an axis, such as `Low --> High`. One alone is what it measures.
fn axis(text: &str) -> Axis {
    let given = |text: &str| Some(words(text)).filter(|text| !text.is_empty());
    match text.split_once("-->") {
        Some((low, high)) if !high.trim().is_empty() => {
            Axis { low: given(low.trim_end_matches('-')), high: given(high) }
        }
        Some((only, _)) => Axis { low: None, high: given(only.trim_end_matches('-')) },
        None => Axis { low: None, high: given(text) },
    }
}

impl super::Reader for Reader {
    fn line(&mut self, line: &str) -> Result<()> {
        let line = line.trim_end_matches(';').trim_end();
        let (word, rest) = split_word(line);
        match word.to_lowercase().as_str() {
            "" | "classdef" => {}
            "title" => self.title = Some(words(rest)),
            "x-axis" => self.chart.x = axis(rest),
            "y-axis" => self.chart.y = axis(rest),
            "quadrant-1" => self.chart.names[0] = Some(words(rest)),
            "quadrant-2" => self.chart.names[1] = Some(words(rest)),
            "quadrant-3" => self.chart.names[2] = Some(words(rest)),
            "quadrant-4" => self.chart.names[3] = Some(words(rest)),
            _ => self.point(line)?,
        }
        Ok(())
    }

    fn finish(mut self: Box<Self>, spec: &mut Spec) -> Result<()> {
        if self.nodes.is_empty() {
            bail!("a quadrant chart has no points: one is `name: [0.3, 0.6]`");
        }
        let scale = |axis: &Axis, letter: &str, value: f64| match axis {
            Axis { low: None, high: Some(name) } => format!("{name}: {}", number(value)),
            Axis { low: Some(low), high: Some(high) } => format!("{low} to {high}: {}", number(value)),
            _ => format!("{letter}: {}", number(value)),
        };
        for (node, &point) in self.nodes.iter_mut().zip(&self.chart.points) {
            let mut detail: Vec<String> = self.chart.names[quarter(point)].iter().cloned().collect();
            detail.push(scale(&self.chart.x, "x", point.0));
            detail.push(scale(&self.chart.y, "y", point.1));
            node.detail = Some(detail.join("\n"));
        }
        spec.nodes = self.nodes;
        spec.title = self.title.or(spec.title.take());
        spec.chart = Some(Chart::Quadrant(self.chart));
        Ok(())
    }
}

/// The cells that have something in them.
#[derive(Default)]
struct Taken(HashSet<(i32, i32)>);

impl Taken {
    fn is_free(&self, (x, y): (i32, i32), width: i32) -> bool {
        (x..x + width).all(|x| !self.0.contains(&(x, y)))
    }

    fn take(&mut self, (x, y): (i32, i32), width: i32) {
        self.0.extend((x..x + width).map(|x| (x, y)));
    }
}

/// The columns the chart is drawn in, at least and at most.
const LEAST: i32 = 20;
const MOST: i32 = 76;

/// The words at one end of a scale, after an arrow that points to that end. A
/// font may lack the arrow, so it is a text of its own.
fn scale_end(sheet: &mut Sheet, at: (i32, i32), arrow: char, words: &str, width: i32) {
    sheet.text(at, arrow, Ink::Muted, None);
    sheet.entry((at.0 + 2, at.1), clip(words, width as usize - 2), false, Ink::Muted, None);
}

impl Quadrant {
    pub fn layout(&self, spec: &Spec, width: Option<i32>) -> Layout {
        // An odd number, so that the quarters are of one size.
        let w = (width.map_or(MOST, |width| width - 2).clamp(LEAST, MOST) - 1) / 2 * 2 + 1;
        let h = (w * 3 / 10).clamp(11, 21) / 2 * 2 + 1;
        let (middle, half) = (w / 2, h / 2);
        let mut sheet = Sheet::new(spec.nodes.len());

        let solid = Stroke::Solid;
        for y in [0, h - 1] {
            sheet.line((0, y), (w - 1, y), solid, Ink::Edge, None);
        }
        for x in [0, w - 1] {
            sheet.line((x, 0), (x, h - 1), solid, Ink::Edge, None);
        }
        // In halves, so that they join where they meet.
        for (from, to) in [((0, half), (middle, half)), ((middle, half), (w - 1, half))] {
            sheet.line(from, to, solid, Ink::Frame, None);
        }
        sheet.line((middle, 0), (middle, h - 1), solid, Ink::Frame, None);
        let mut taken = Taken::default();
        for x in 0..w {
            [0, half, h - 1].into_iter().for_each(|y| taken.take((x, y), 1));
        }
        for y in 0..h {
            [0, middle, w - 1].into_iter().for_each(|x| taken.take((x, y), 1));
        }

        // The first column and row inside each quarter.
        let corner = |quarter: usize| {
            (if matches!(quarter, 0 | 3) { middle + 1 } else { 1 }, if quarter < 2 { 1 } else { half + 1 })
        };
        let (across, down) = (middle - 1, half - 1);
        for (n, name) in self.names.iter().enumerate() {
            let (left, top) = corner(n);
            let lines = wrap(name.as_deref().unwrap_or(""), across - 2);
            for (row, line) in lines.iter().take(2).enumerate() {
                let line = clip(line, across as usize);
                let at = (left + (across - line.width() as i32) / 2, top + row as i32);
                taken.take((at.0 - 1, at.1), line.width() as i32 + 2);
                sheet.text(at, line, Ink::Muted, None);
            }
        }

        // Each point in the nearest free cells of its quarter.
        let place = |taken: &mut Taken, point: (f64, f64), wide: i32| {
            let (left, top) = corner(quarter(point));
            let x = 1 + (point.0 * (w - 3) as f64).round() as i32;
            let y = 1 + ((1.0 - point.1) * (h - 3) as f64).round() as i32;
            let cells = (top..top + down).flat_map(|y| (left..=left + across - wide).map(move |x| (x, y)));
            let free = cells.filter(|&at| taken.is_free(at, wide));
            let at = free
                .min_by_key(|at| (at.0 - x).pow(2) + (2 * (at.1 - y)).pow(2))
                .unwrap_or((x.clamp(left, left + across - wide), y.clamp(top, top + down - 1)));
            taken.take(at, wide);
            at
        };
        let labels: Vec<String> = spec.nodes.iter().map(|node| node.signed_label().into_owned()).collect();
        let mut with_names = Taken(taken.0.clone());
        let dots: Vec<_> = self.points.iter().map(|&point| place(&mut with_names, point, 1)).collect();
        let beside: Option<Vec<_>> = labels
            .iter()
            .zip(&dots)
            .map(|(label, &(x, y))| {
                let wide = label.width() as i32;
                let spots = [(x + 2, y), (x - 1 - wide, y), (x - wide / 2, y - 1), (x - wide / 2, y + 1)];
                let is_clear = |&(x, y): &(i32, i32)| x > 0 && x + wide < w && with_names.is_free((x, y), wide);
                let spot = spots.into_iter().find(is_clear)?;
                // A cell at each end parts it from the next.
                with_names.take((spot.0 - 1, spot.1), wide + 2);
                Some(spot)
            })
            .collect();

        let ink = |n: usize| Ink::Series(quarter(self.points[n]));
        let mut end = h;
        if let Some(high) = &self.y.high {
            scale_end(&mut sheet, (0, -1), '↑', high, w);
        }
        if let Some(low) = &self.y.low {
            scale_end(&mut sheet, (0, end), '↓', low, w);
            end += 1;
        }
        let wide = |words: &Option<String>| words.as_ref().map_or(0, |words| words.width() as i32 + 3);
        if let Some(low) = &self.x.low {
            scale_end(&mut sheet, (0, end), '←', low, w);
            // Both ends in one row, where they have room.
            end += (self.x.high.is_none() || wide(&self.x.low) + wide(&self.x.high) > w) as i32;
        }
        if let Some(high) = &self.x.high {
            let high = clip(high, w as usize - 2);
            let at = (w - 2 - high.width() as i32, end);
            sheet.put(Shape::Text { at, text: high, is_bold: false, hold: Hold::End }, Ink::Muted, None);
            sheet.text((w - 1, end), "→", Ink::Muted, None);
            end += 1;
        }

        match beside {
            Some(spots) => {
                for (n, (dot, spot)) in dots.into_iter().zip(spots).enumerate() {
                    let wide = labels[n].width() as i32;
                    sheet.put(Shape::Dot { at: dot, shape: DotShape::Round }, ink(n), Some(n));
                    sheet.text(spot, labels[n].as_str(), Ink::Plain, Some(n));
                    let (left, top) = (dot.0.min(spot.0), dot.1.min(spot.1));
                    let right = (dot.0 + 1).max(spot.0 + wide);
                    sheet.nodes[n] = Rect { x: left, y: top, w: right - left, h: (dot.1 - spot.1).abs() + 1 };
                }
            }
            // Where the names have no room, each point is a number, and the
            // names are below.
            None => {
                let digits = labels.len().to_string().len() as i32;
                end += 1;
                for (n, label) in labels.iter().enumerate() {
                    let sign = (n + 1).to_string();
                    let at = place(&mut taken, self.points[n], sign.len() as i32);
                    sheet.nodes[n] = Rect { x: at.0, y: at.1, w: sign.len() as i32, h: 1 };
                    let bold = |at| Shape::Text { at, text: sign.clone(), is_bold: true, hold: Hold::Middle };
                    sheet.put(bold(at), ink(n), Some(n));
                    sheet.put(bold((digits - sign.len() as i32, end)), ink(n), Some(n));
                    for line in wrap(label, w - digits - 1) {
                        sheet.entry((digits + 1, end), line, false, Ink::Plain, Some(n));
                        end += 1;
                    }
                }
            }
        }
        sheet.finish()
    }
}

#[cfg(test)]
mod tests {
    use crate::charts::tests::{drawn, read};
    use crate::spec::Spec;

    const CHART: &str = "quadrantChart\ntitle Work\nx-axis Easy --> Hard\ny-axis \"Low value\" ---> \"High value\"\n\
        quadrant-1 Plan\nquadrant-2 Do now\nquadrant-3 Maybe\nquadrant-4 Drop\n\
        Login: [0.2, 0.9]\nReports:::big: [0.8, 0.7] radius: 12\n\"Old: api\": [0.7, 0.1]";

    #[test]
    fn a_point_says_which_quarter_it_is_in_and_where() {
        let spec = read(CHART);
        assert_eq!(spec.nodes[0].detail.as_deref(), Some("Do now\nEasy to Hard: 0.2\nLow value to High value: 0.9"));
        assert!(spec.nodes[1].detail.as_deref().unwrap().starts_with("Plan"));
        assert_eq!(spec.nodes[2].label(), "Old: api");
        assert_eq!(spec.title.as_deref(), Some("Work"));
    }

    #[test]
    fn points_stand_where_their_values_are() {
        let lines = drawn(CHART, 60);
        let find = |word: &str| lines.iter().enumerate().find_map(|(y, line)| Some((line.find(word)?, y))).unwrap();
        assert!(find("Login").1 < find("Reports").1 && find("Reports").1 < find("Old: api").1);
        assert!(lines.iter().any(|line| line.contains("← Easy") && line.contains("Hard →")));
    }

    #[test]
    fn names_with_no_room_are_below_and_all_there() {
        let names: Vec<String> = (0..30).map(|n| format!("Point number {n:02}")).collect();
        let points: String = names.iter().map(|name| format!("\n{name}: [0.5, 0.5]")).collect();
        let lines = drawn(&format!("quadrantChart{points}"), 40);
        for (n, name) in names.iter().enumerate() {
            assert!(lines.iter().any(|line| line.contains(&format!("{} {name}", n + 1))), "{name}");
        }
    }

    #[test]
    fn what_cannot_be_read_is_refused() {
        for text in ["", "a: [2, 0]", "a: [0.1]", "a [0.1, 0.2]", "a: [x, y]", "hello"] {
            assert!(Spec::parse(&format!("quadrantChart\n{text}")).is_err(), "{text}");
        }
    }
}
