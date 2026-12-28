//! Treemaps: an area shared out by size. A section opens into a map of its
//! own, where what was too small to draw has more room.

use super::{number, share_of, unique, widest, wrap, Chart, Hold, Ink, Shape, Sheet};
use crate::layout::{clip, Layout, Rect};
use crate::mermaid::{split_word, words};
use crate::spec::{Inside, Node, Spec};
use anyhow::{bail, Context, Result};
use unicode_width::UnicodeWidthStr;

#[derive(Debug, Clone, Default)]
pub struct Treemap {
    /// The section each node is in: one that comes before it.
    parent: Vec<Option<usize>>,
    /// The size of each node; that of a section is the sum of what is in it.
    size: Vec<f64>,
}

#[derive(Default)]
pub struct Reader {
    chart: Treemap,
    nodes: Vec<Node>,
    /// The blanks before each node, and whether it is a section.
    rows: Vec<(usize, bool)>,
    title: Option<String>,
}

impl Reader {
    pub fn new(rest: &str) -> Result<Self> {
        if !rest.is_empty() {
            bail!("`treemap-beta` stands alone in its line, and \"{rest}\" follows it");
        }
        Ok(Reader::default())
    }
}

impl super::Reader for Reader {
    fn line(&mut self, line: &str) -> Result<()> {
        self.indented(0, line)
    }

    fn indented(&mut self, blanks: usize, line: &str) -> Result<()> {
        let (word, after) = split_word(line);
        match word {
            "" | "classDef" => return Ok(()),
            "title" => {
                self.title = Some(words(after));
                return Ok(());
            }
            _ => {}
        }
        let read = || {
            let quote = line.chars().next().filter(|c| matches!(c, '"' | '\''))?;
            line[1..].split_once(quote)
        };
        let (name, rest) =
            read().with_context(|| format!("a row is `\"name\"` or `\"name\": 10`, and this one \"{line}\""))?;
        // A class may follow the name or the size.
        let value = rest.split_once(":::").map_or(rest, |(value, _)| value).trim();
        let size = match value.strip_prefix([':', ',']) {
            Some(value) => {
                let value = value.trim().replace(',', "");
                let size: f64 = value.parse().with_context(|| format!("\"{value}\" is not a number"))?;
                if !size.is_finite() || size < 0.0 {
                    bail!("the size of \"{name}\" cannot be {value}");
                }
                Some(size)
            }
            None if value.is_empty() => None,
            None => bail!("\"{value}\" follows \"{name}\""),
        };
        let parent = (0..self.rows.len()).rev().find(|&at| self.rows[at].1 && self.rows[at].0 < blanks);
        let label = words(name);
        self.nodes.push(Node { id: unique(&self.nodes, label.clone()), label: Some(label), ..Node::default() });
        self.rows.push((blanks, size.is_none()));
        self.chart.parent.push(parent);
        self.chart.size.push(size.unwrap_or(0.0));
        Ok(())
    }

    fn finish(mut self: Box<Self>, spec: &mut Spec) -> Result<()> {
        let chart = &mut self.chart;
        for at in (0..chart.size.len()).rev() {
            if let Some(parent) = chart.parent[at] {
                chart.size[parent] += chart.size[at];
                self.nodes[parent].inside = Some(Inside::Part);
            }
        }
        let total = chart.total();
        if !self.nodes.is_empty() && total <= 0.0 {
            bail!("the sizes in the treemap add up to nothing");
        }
        for at in 0..self.nodes.len() {
            let size = chart.size[at];
            let mut detail = vec![number(size), format!("{} of the whole", share_of(size, total))];
            if let Some(parent) = chart.parent[at].filter(|&parent| chart.size[parent] > 0.0) {
                let share = share_of(size, chart.size[parent]);
                detail.push(format!("{share} of {}", self.nodes[parent].label()));
            }
            self.nodes[at].detail = Some(detail.join("\n"));
        }
        spec.nodes = self.nodes;
        spec.title = self.title.or(spec.title.take());
        spec.chart = Some(Chart::Treemap(self.chart));
        Ok(())
    }
}

/// The columns and rows of the smallest tile, its borders included.
const WIDE: i32 = 9;
const TALL: i32 = 3;

/// How many columns a row counts for. A cell is twice as tall as it is wide,
/// and words are easier to fit in a tile that is wide.
const ROW: f64 = 3.0;

/// The rectangle shared out by size, from the largest, in tiles that are as
/// near to square as can be. Tiles share their borders.
fn share_out(sizes: &[f64], mut free: Rect) -> Vec<Rect> {
    let mut tiles = Vec::new();
    let mut rest = sizes;
    while !rest.is_empty() {
        let total: f64 = rest.iter().sum();
        let (wide, tall) = ((free.w - 1) as f64, (free.h - 1) as f64 * ROW);
        let area = wide * tall / total;
        // The next tiles stand along the shorter side.
        let is_upright = wide >= tall;
        let side = if is_upright { tall } else { wide };
        let worst = |count: usize| {
            let sum: f64 = rest[..count].iter().sum::<f64>() * area;
            let ratio = |size: f64| (side * side * size / (sum * sum)).max(sum * sum / (side * side * size));
            ratio(rest[0] * area).max(ratio(rest[count - 1] * area))
        };
        let mut count = 1;
        while count < rest.len() && worst(count + 1) <= worst(count) {
            count += 1;
        }
        let sum: f64 = rest[..count].iter().sum();
        let part = |share: f64, length: i32| (share * length as f64).round() as i32;
        let strip = if is_upright {
            Rect { w: part(sum / total, free.w - 1) + 1, ..free }
        } else {
            Rect { h: part(sum / total, free.h - 1) + 1, ..free }
        };
        let mut before = 0.0;
        for size in &rest[..count] {
            let (from, to) = (before / sum, (before + size) / sum);
            before += size;
            tiles.push(if is_upright {
                let (top, bottom) = (part(from, strip.h - 1), part(to, strip.h - 1));
                Rect { y: strip.y + top, h: bottom - top + 1, ..strip }
            } else {
                let (left, right) = (part(from, strip.w - 1), part(to, strip.w - 1));
                Rect { x: strip.x + left, w: right - left + 1, ..strip }
            });
        }
        if is_upright {
            (free.x, free.w) = (free.x + strip.w - 1, free.w - strip.w + 1);
        } else {
            (free.y, free.h) = (free.y + strip.h - 1, free.h - strip.h + 1);
        }
        rest = &rest[count..];
    }
    tiles
}

impl Treemap {
    fn total(&self) -> f64 {
        self.members(None).iter().map(|&at| self.size[at]).sum()
    }

    /// What is in a section and in no smaller one, or in none at all.
    fn members(&self, section: Option<usize>) -> Vec<usize> {
        (0..self.parent.len()).filter(|&at| self.parent[at] == section).collect()
    }

    /// The map of what is in a section.
    pub fn part(&self, spec: &Spec, section: usize) -> Option<Spec> {
        let first = section + 1;
        // What a section holds comes right after it.
        let is_in = |&at: &usize| self.parent[at].is_some_and(|parent| parent >= section);
        let end = (first..self.parent.len()).take_while(is_in).last()? + 1;
        let shifted = |parent: &Option<usize>| parent.and_then(|parent| parent.checked_sub(first));
        let chart = Treemap {
            parent: self.parent[first..end].iter().map(shifted).collect(),
            size: self.size[first..end].to_vec(),
        };
        (chart.total() > 0.0).then(|| Spec {
            nodes: spec.nodes[first..end].to_vec(),
            chart: Some(Chart::Treemap(chart)),
            ..Spec::default()
        })
    }

    /// Puts tiles for as many of the nodes as there is room for, the largest,
    /// each before those inside it.
    fn fill(&self, mut nodes: Vec<usize>, room: Rect, tiles: &mut Vec<(usize, Rect)>) {
        nodes.retain(|&at| self.size[at] > 0.0);
        nodes.sort_by(|&a, &b| self.size[b].total_cmp(&self.size[a]));
        // No more than this many of the smallest tile fit.
        nodes.truncate(((room.w - 1) / (WIDE - 1) * ((room.h - 1) / (TALL - 1))).max(0) as usize);
        let placed = loop {
            if nodes.is_empty() {
                return;
            }
            let sizes: Vec<f64> = nodes.iter().map(|&at| self.size[at]).collect();
            let placed = share_out(&sizes, room);
            if placed.iter().all(|tile| tile.w >= WIDE && tile.h >= TALL) {
                break placed;
            }
            nodes.pop();
        };
        for (at, tile) in nodes.into_iter().zip(placed) {
            tiles.push((at, tile));
            // Under the name of the section.
            let inner = Rect { y: tile.y + 2, h: tile.h - 2, ..tile };
            self.fill(self.members(Some(at)), inner, tiles);
        }
    }

    /// The colour of each node: that of the first section it is in which has
    /// others beside it.
    fn inks(&self) -> Vec<Ink> {
        let roots = self.members(None);
        let shared = if let [root] = roots[..] { Some(root) } else { None };
        let mut inks: Vec<Ink> = Vec::new();
        let mut count = 0;
        for (at, parent) in self.parent.iter().enumerate() {
            let is_first = *parent == shared && Some(at) != shared;
            inks.push(match parent {
                _ if is_first => {
                    count += 1;
                    Ink::Series(count - 1)
                }
                Some(parent) => inks[*parent],
                None => Ink::Plain,
            });
        }
        inks
    }

    pub fn layout(&self, spec: &Spec, width: Option<i32>) -> Layout {
        let w = width.map_or(96, |width| width - 2).max(WIDE);
        let leaves = self.size.len() as i32;
        let h = (w * 3 / 10).clamp(14, 24).max((leaves / 3).min(40));
        let mut tiles = Vec::new();
        self.fill(self.members(None), Rect { x: 0, y: 0, w, h }, &mut tiles);

        let total = self.total();
        let inks = self.inks();
        let share = |at: usize| share_of(self.size[at], total);
        let mut sheet = Sheet::new(spec.nodes.len());
        let mut is_drawn = vec![false; spec.nodes.len()];
        for (n, &(at, rect)) in tiles.iter().enumerate() {
            is_drawn[at] = true;
            let is_open = tiles.get(n + 1).is_some_and(|next| self.parent[next.0] == Some(at));
            let room = rect.w - 4;
            let rows = if is_open { 1 } else { rect.h - 2 };
            let label = spec.nodes[at].signed_label();
            let whole = wrap(&label, room);
            let is_whole = widest(&whole) <= room && (whole.len() as i32) < rows;
            let mut lines = if is_whole { whole } else { vec![clip(&label, room as usize)] };
            let share = share(at);
            if (lines.len() as i32) < rows {
                let both = format!("{}  {share}", number(self.size[at]));
                lines.push(if both.width() as i32 <= room { both } else { clip(&share, room as usize) });
            } else if (lines[0].width() + 2 + share.width()) as i32 <= room {
                lines[0] = format!("{}  {share}", lines[0]);
            }
            // The arrow keys go from the name of a section to what is in it.
            sheet.nodes[at] = if is_open { Rect { h: 2, ..rect } } else { rect };
            sheet.put(Shape::Tile { rect, lines }, inks[at], Some(at));
        }

        // Nothing is left out: what is too small is named below.
        let small: Vec<usize> = (0..is_drawn.len()).filter(|&at| !is_drawn[at]).collect();
        if !small.is_empty() {
            let mut y = if tiles.is_empty() { 0 } else { h };
            for line in wrap("Too small to draw here:", w) {
                sheet.entry((0, y), line, false, Ink::Muted, None);
                y += 1;
            }
            let mut x = 0;
            for at in small {
                let share = share(at);
                let node = &spec.nodes[at];
                // Two files of one name are told apart by their folders.
                let is_shared = spec.nodes.iter().filter(|other| other.label() == node.label()).count() > 1;
                let section = self.parent[at].filter(|_| is_shared).map(|parent| spec.nodes[parent].label());
                let label = section.map_or(String::new(), |section| format!("{section} › ")) + &node.signed_label();
                let label = clip(&label, (w - share.width() as i32 - 1).max(4) as usize);
                let (name, wide) = (label.width() as i32, (label.width() + 1 + share.width()) as i32);
                if x > 0 && x + wide > w {
                    (x, y) = (0, y + 1);
                }
                sheet.nodes[at] = Rect { x, y, w: wide, h: 1 };
                // Next to its share, also where letters are narrower than cells.
                let name_mark = Shape::Text { at: (x, y), text: label, is_bold: false, hold: Hold::End };
                sheet.put(name_mark, inks[at], Some(at));
                sheet.entry((x + name + 1, y), share, false, Ink::Muted, Some(at));
                x += wide + 3;
            }
        }
        sheet.finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::charts::tests::{drawn, read};
    use std::path::Path;

    const MAP: &str = "treemap-beta\n\"src\"\n    \"app\": 1,200\n    \"charts\"\n        \"pie\", 300:::hot\n        \"xy\": 500\n\"docs\": 2000\nclassDef hot fill:#f00;";

    #[test]
    fn a_section_is_as_large_as_what_is_in_it() {
        let spec = read(MAP);
        let details: Vec<String> = spec.nodes.iter().map(|node| node.detail.clone().unwrap()).collect();
        assert_eq!(details[0], "2000\n50.0% of the whole");
        assert_eq!(details[2], "800\n20.0% of the whole\n40.0% of src");
        assert_eq!(details[3], "300\n7.5% of the whole\n37.5% of charts");
    }

    #[test]
    fn a_section_opens_into_a_map_of_what_is_in_it() {
        let spec = Spec::parse(&format!("{MAP}\n%% detail xy: Said of it.")).unwrap();
        let (src, _) = spec.open(0, Path::new("")).unwrap().unwrap();
        let ids = |spec: &Spec| spec.nodes.iter().map(|node| node.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(&src), ["app", "charts", "pie", "xy"]);
        let (charts, _) = src.open(1, Path::new("")).unwrap().unwrap();
        assert_eq!(ids(&charts), ["pie", "xy"]);
        assert!(charts.nodes[1].detail.as_deref().unwrap().ends_with("Said of it."));
        assert!(charts.open(0, Path::new("")).is_none());
    }

    #[test]
    fn tiles_fill_the_room_and_keep_to_their_sizes() {
        let sizes = [50.0, 25.0, 15.0, 10.0];
        let tiles = share_out(&sizes, Rect { x: 0, y: 0, w: 101, h: 41 });
        let areas: Vec<i32> = tiles.iter().map(|tile| (tile.w - 1) * (tile.h - 1)).collect();
        assert_eq!(areas.iter().sum::<i32>(), 4000);
        for (area, size) in areas.iter().zip(sizes) {
            assert!((*area as f64 / 40.0 - size).abs() < 1.5, "{areas:?}");
        }
    }

    #[test]
    fn arrow_keys_reach_every_tile_and_name_in_any_width() {
        use crate::layout::{neighbor, Heading};
        let spec = read(include_str!("../../examples/disk.mmd"));
        let Some(Chart::Treemap(chart)) = &spec.chart else { panic!("not a treemap") };
        for width in 20..120 {
            let layout = chart.layout(&spec, Some(width));
            let mut seen = vec![false; layout.nodes.len()];
            let mut waiting = vec![0];
            while let Some(at) = waiting.pop() {
                if !std::mem::replace(&mut seen[at], true) {
                    let ways = [Heading::Up, Heading::Down, Heading::Left, Heading::Right];
                    waiting.extend(ways.into_iter().filter_map(|way| neighbor(&layout, at, way)));
                }
            }
            assert!(seen.iter().all(|seen| *seen), "{width}: {seen:?}");
        }
    }

    #[test]
    fn what_is_too_small_is_named_below() {
        let small: String = (0..40).map(|n| format!("\n\"tiny {n:02}\": 1")).collect();
        let text = format!("treemap\n\"vast\": 100000{small}\n\"none\": 0");
        for width in [30, 80] {
            let all = drawn(&text, width).join("\n");
            assert!((0..40).all(|n| all.contains(&format!("tiny {n:02}"))) && all.contains("none"), "{all}");
        }
    }

    #[test]
    fn what_cannot_be_read_is_refused() {
        for text in ["", "a: 1", "\"a\": many", "\"a\": -1", "\"a\" 1", "\"a\": 0", "\"a"] {
            assert!(Spec::parse(&format!("treemap\n{text}")).is_err(), "{text}");
        }
    }
}
