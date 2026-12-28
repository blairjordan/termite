//! Gantt charts: tasks as bars over a line of dates.

use super::dates::{self, Time, DAY, HOUR, MINUTE};
use super::{unique, widest, Chart, DotShape, Ink, Shape, Sheet};
use crate::layout::{clip, Layout, Rect};
use crate::mermaid::{split_word, words};
use crate::spec::{Edge, Node, Spec, Stroke};
use anyhow::{bail, Context, Result};
use std::collections::HashMap;
use unicode_width::UnicodeWidthStr;

#[derive(Debug, Clone, Default)]
pub struct Gantt {
    rows: Vec<Row>,
    /// How dates are written under the axis, where the diagram says.
    axis: Option<String>,
}

#[derive(Debug, Clone)]
enum Row {
    Section(String),
    /// The tasks are the nodes of the `Spec`, in their order.
    Task { start: Time, end: Time, look: Look, section: usize },
}

#[derive(Debug, Clone, Copy, Default)]
struct Look {
    is_done: bool,
    is_active: bool,
    is_critical: bool,
    is_milestone: bool,
}

/// Where a task starts or ends, as it is written.
enum When {
    /// Where the task before it ends.
    Next,
    At(Time),
    /// After the end of all of these tasks.
    After(Vec<String>),
    /// At the start of the first of these tasks.
    Until(Vec<String>),
    Lasts(f64, String),
}

struct Task {
    id: Option<String>,
    label: String,
    start: When,
    end: When,
    look: Look,
    section: usize,
    line: String,
}

pub struct Reader {
    title: Option<String>,
    format: String,
    axis: Option<String>,
    is_inclusive: bool,
    excludes: Excludes,
    sections: Vec<String>,
    tasks: Vec<Task>,
}

/// The days on which no work is done, which make a task longer.
#[derive(Default)]
struct Excludes {
    /// Sunday first.
    weekdays: [bool; 7],
    dates: Vec<Time>,
}

const WEEKDAYS: [&str; 7] =
    ["sunday", "monday", "tuesday", "wednesday", "thursday", "friday", "saturday"];

impl Excludes {
    fn has(&self, day: Time) -> bool {
        self.weekdays[dates::weekday(day)] || self.dates.contains(&day.div_euclid(DAY))
    }

    /// The end of a task drawn, and the end the next one starts from. A day
    /// off inside the task puts its end off by a day.
    fn stretch(&self, start: Time, end: Time) -> Result<(Time, Time)> {
        if !self.weekdays.contains(&true) && self.dates.is_empty() {
            return Ok((end, end));
        }
        let (mut drawn, mut end) = (end, end);
        let mut day = start + DAY;
        let mut is_off = false;
        for _ in 0..100_000 {
            if day > end {
                return Ok((drawn, end));
            }
            if !is_off {
                drawn = end;
            }
            is_off = self.has(day);
            if is_off {
                end += DAY;
            }
            day += DAY;
        }
        bail!("no days are left to work on")
    }
}

impl Reader {
    pub fn new(rest: &str) -> Result<Self> {
        if !rest.is_empty() {
            bail!("`gantt` stands alone in its line, and \"{rest}\" follows it");
        }
        Ok(Reader {
            title: None,
            format: "YYYY-MM-DD".to_string(),
            axis: None,
            is_inclusive: false,
            excludes: Excludes::default(),
            sections: Vec::new(),
            tasks: Vec::new(),
        })
    }

    fn exclude(&mut self, text: &str) -> Result<()> {
        for word in text.split([',', ' ']).filter(|word| !word.is_empty()) {
            let word = word.to_lowercase();
            if word == "weekends" {
                (self.excludes.weekdays[0], self.excludes.weekdays[6]) = (true, true);
            } else if let Some(at) = WEEKDAYS.iter().position(|day| *day == word) {
                self.excludes.weekdays[at] = true;
            } else {
                let date = dates::parse(&word, &self.format)
                    .or_else(|| dates::parse(&word, "YYYY-MM-DD"))
                    .with_context(|| format!("\"{word}\" is not a day to exclude"))?;
                self.excludes.dates.push(date.div_euclid(DAY));
            }
        }
        Ok(())
    }

    fn when(&self, text: &str, is_start: bool) -> Result<When> {
        let (word, rest) = split_word(text);
        let ids = || rest.split_whitespace().map(str::to_string).collect();
        if word == "after" && is_start {
            return Ok(When::After(ids()));
        }
        if word == "until" && !is_start {
            return Ok(When::Until(ids()));
        }
        if let Some(time) = dates::parse(text, &self.format) {
            // A last day that counts is over when the next one begins.
            let is_whole = !is_start && self.is_inclusive;
            return Ok(When::At(if is_whole { time + DAY } else { time }));
        }
        let digits = text.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(text.len());
        let (number, unit) = text.split_at(digits);
        match number.parse::<f64>() {
            Ok(number) if !is_start && ["ms", "s", "m", "h", "d", "w", "M", "y"].contains(&unit) => {
                Ok(When::Lasts(number, unit.to_string()))
            }
            _ if is_start => bail!("\"{text}\" is neither a date as {} nor `after` a task", self.format),
            _ => bail!("\"{text}\" is neither a date as {} nor a time such as `3d`", self.format),
        }
    }

    fn task(&mut self, line: &str) -> Result<()> {
        let (label, data) =
            line.split_once(':').with_context(|| format!("a task is `name :start, end`, and this one \"{line}\""))?;
        let mut parts: Vec<&str> = data.split(',').map(str::trim).filter(|part| !part.is_empty()).collect();
        let mut look = Look::default();
        while let Some(tag) = parts.first() {
            match *tag {
                "done" => look.is_done = true,
                "active" => look.is_active = true,
                "crit" => look.is_critical = true,
                "milestone" | "vert" => look.is_milestone = true,
                _ => break,
            }
            parts.remove(0);
        }
        let (id, start, end) = match parts[..] {
            [end] => (None, When::Next, end),
            [start, end] => (None, self.when(start, true)?, end),
            [id, start, end] => (Some(id.to_string()), self.when(start, true)?, end),
            _ => bail!("\"{}\" has no end, or more than an id, a start and an end", label.trim()),
        };
        let end = self.when(end, false)?;
        self.tasks.push(Task {
            id,
            label: words(label),
            start,
            end,
            look,
            section: self.sections.len(),
            line: line.to_string(),
        });
        Ok(())
    }

    /// The start of every task, the end that is drawn, and the end that others
    /// start from. A task may name one that comes later.
    fn times(&self) -> Result<Vec<(Time, Time, Time)>> {
        let index: HashMap<&str, usize> =
            self.tasks.iter().enumerate().filter_map(|(at, task)| Some((task.id.as_deref()?, at))).collect();
        for task in &self.tasks {
            for when in [&task.start, &task.end] {
                let (When::After(ids) | When::Until(ids)) = when else { continue };
                if ids.is_empty() {
                    bail!("\"{}\" names no task", task.line);
                }
                if let Some(id) = ids.iter().find(|id| !index.contains_key(id.as_str())) {
                    bail!("\"{}\" names \"{id}\", which is not the id of a task", task.line);
                }
            }
        }
        let mut times: Vec<Option<(Time, Time, Time)>> = vec![None; self.tasks.len()];
        loop {
            let mut is_done = true;
            let mut has_moved = false;
            for (at, task) in self.tasks.iter().enumerate() {
                if times[at].is_some() {
                    continue;
                }
                let of = |ids: &[String]| -> Option<Vec<(Time, Time, Time)>> {
                    ids.iter().map(|id| times[index[id.as_str()]]).collect()
                };
                let start = match &task.start {
                    When::At(time) => Some(*time),
                    When::After(ids) => of(ids).and_then(|all| all.iter().map(|time| time.2).max()),
                    _ if at == 0 => bail!("the first task, \"{}\", has no start", task.label),
                    _ => times[at - 1].map(|time| time.2),
                };
                let found = match (start, &task.end) {
                    (None, _) => None,
                    (Some(start), When::Lasts(number, unit)) => {
                        let end = dates::add(start, *number, unit);
                        let (drawn, end) = self.excludes.stretch(start, end)?;
                        Some((start, drawn, end))
                    }
                    (Some(start), When::Until(ids)) => of(ids)
                        .and_then(|all| all.iter().map(|time| time.0).min())
                        .map(|end| (start, end, end)),
                    (Some(start), When::At(end)) => Some((start, *end, *end)),
                    _ => None,
                };
                match found {
                    Some((start, end, _)) if end < start => bail!("\"{}\" ends before it starts", task.label),
                    Some(found) => {
                        times[at] = Some(found);
                        has_moved = true;
                    }
                    None => is_done = false,
                }
            }
            if is_done {
                return Ok(times.into_iter().flatten().collect());
            }
            if !has_moved {
                let task = self.tasks.iter().zip(&times).find(|(_, time)| time.is_none());
                bail!("\"{}\" waits for itself", task.map_or("", |(task, _)| &task.label));
            }
        }
    }
}

impl super::Reader for Reader {
    fn line(&mut self, line: &str) -> Result<()> {
        let (word, rest) = split_word(line);
        match word {
            "title" => self.title = Some(words(rest)),
            "dateFormat" => self.format = rest.to_string(),
            "axisFormat" => self.axis = Some(rest.to_string()),
            "inclusiveEndDates" => self.is_inclusive = true,
            "excludes" => self.exclude(rest)?,
            "section" => self.sections.push(words(rest)),
            "" | "accTitle:" | "accDescr:" | "todayMarker" | "tickInterval" | "topAxis" | "weekday"
            | "weekend" | "includes" | "displayMode" | "click" => {}
            _ => self.task(line)?,
        }
        Ok(())
    }

    fn finish(self: Box<Self>, spec: &mut Spec) -> Result<()> {
        let times = self.times()?;
        let has_hours = times.iter().any(|time| time.0 % DAY != 0 || time.1 % DAY != 0);
        let format = if has_hours { "%e %b %Y %H:%M" } else { "%e %b %Y" };
        let mut rows = Vec::new();
        let mut section = 0;
        for (task, (start, end, _)) in self.tasks.iter().zip(times) {
            while section < task.section {
                rows.push(Row::Section(self.sections[section].clone()));
                section += 1;
            }
            rows.push(Row::Task { start, end, look: task.look, section: task.section });

            let mut detail = Vec::new();
            if task.look.is_milestone {
                detail.push(dates::write(start + (end - start) / 2, format));
            } else {
                detail.push(format!("{} to {}", dates::write(start, format), dates::write(end, format)));
                detail.push(dates::span(end - start));
            }
            if let Some(section) = task.section.checked_sub(1).map(|at| &self.sections[at]) {
                detail.push(format!("in {section}"));
            }
            let kind = match task.look {
                Look { is_milestone: true, .. } => "milestone",
                Look { is_done: true, .. } => "done",
                Look { is_critical: true, .. } => "critical",
                Look { is_active: true, .. } => "active",
                _ => "task",
            };
            let id = task.id.clone().unwrap_or_else(|| unique(&spec.nodes, task.label.clone()));
            spec.nodes.push(Node {
                id,
                label: Some(task.label.clone()),
                kind: Some(kind.to_string()),
                detail: Some(detail.join("\n")),
                ..Node::default()
            });
        }
        // The panel of a task lists what it waits for, and what waits for it.
        for (at, task) in self.tasks.iter().enumerate() {
            if let When::After(ids) = &task.start {
                for from in ids {
                    let to = spec.nodes[at].id.clone();
                    spec.edges.push(Edge { from: from.clone(), to, ..Edge::default() });
                }
            }
        }
        spec.title = self.title.or(spec.title.take());
        spec.chart = Some(Chart::Gantt(Gantt { rows, axis: self.axis }));
        Ok(())
    }
}

/// The columns of the bars, where there is room for as many.
const BARS: i32 = 72;
/// The fewest columns the bars can be told apart in.
const LEAST: i32 = 14;

impl Gantt {
    pub fn layout(&self, spec: &Spec, width: Option<i32>) -> Layout {
        let room = width.map_or(i32::MAX, |width| width - 2);
        // The tasks of a section stand in a little under its title.
        let indent = if self.rows.iter().any(|row| matches!(row, Row::Section(_))) { 2 } else { 0 };
        let names: Vec<i32> =
            spec.nodes.iter().map(|node| node.signed_label().width() as i32 + indent).collect();
        // The names give way first, and then the bars.
        let widest_name = names.into_iter().max().unwrap_or(0).min(32);
        let name = widest_name.min((room - 2 - BARS).max((room / 3).max(10)));
        let bars = (room - name - 2).clamp(LEAST, BARS);
        let left = name + 2;

        let tasks = || {
            self.rows.iter().filter_map(|row| match row {
                Row::Task { start, end, .. } => Some((*start, *end)),
                Row::Section(_) => None,
            })
        };
        let first = tasks().map(|task| task.0).min().unwrap_or(0);
        let last = tasks().map(|task| task.1).max().unwrap_or(0).max(first + 1);
        let place = |time: Time| left as f32 + ((time - first) as f64 / (last - first) as f64 * bars as f64) as f32;

        let mut sheet = Sheet::new(spec.nodes.len());
        let mut y = 1;
        let mut node = 0;
        for row in &self.rows {
            match row {
                Row::Section(title) => {
                    let ink = Ink::Muted;
                    let text = clip(title, (name + bars) as usize);
                    sheet.entry((0, y), text, true, ink, None);
                }
                Row::Task { start, end, look, section } => {
                    let label = clip(&spec.nodes[node].signed_label(), (name - indent) as usize);
                    sheet.entry((indent, y), label, false, Ink::Plain, Some(node));
                    let ink = match look {
                        Look { is_done: true, .. } => Ink::Edge,
                        // The colour of the warmest slice, for what must not slip.
                        Look { is_critical: true, .. } => Ink::Series(4),
                        _ => Ink::Series(section % 4),
                    };
                    let (from, to) = (place(*start), place(*end));
                    if look.is_milestone {
                        let x = (((from + to) / 2.0) as i32).min(left + bars - 1);
                        sheet.put(Shape::Dot { at: (x, y), shape: DotShape::Diamond }, ink, Some(node));
                    } else {
                        // Even a short task can be seen.
                        let x = (from as i32).min(left + bars - 1);
                        sheet.put(Shape::Bar { x, y, length: (to - x as f32).max(0.5) }, ink, Some(node));
                    }
                    sheet.nodes[node] = Rect { x: 0, y, w: left + bars, h: 1 };
                    node += 1;
                }
            }
            y += 1;
        }

        let mut axis = Sheet::default();
        for (time, label) in self.ticks(first, last, bars) {
            let x = place(time) as i32;
            axis.line((x, 1), (x, y - 1), Stroke::Dotted, Ink::Frame, None);
            let w = widest(std::slice::from_ref(&label));
            axis.text((x.min(left + bars - w), 0), label, Ink::Muted, None);
        }
        sheet.marks.splice(0..0, axis.marks);
        sheet.finish()
    }

    /// The dates under the axis: as many as can be read in its columns.
    fn ticks(&self, first: Time, last: Time, columns: i32) -> Vec<(Time, String)> {
        let format = self.axis.as_deref().unwrap_or(match last - first {
            span if span <= 2 * DAY => "%H:%M",
            span if span <= 250 * DAY => "%e %b",
            span if span <= 6 * 366 * DAY => "%b %Y",
            _ => "%Y",
        });
        let fixed = [MINUTE, 5 * MINUTE, 15 * MINUTE, 30 * MINUTE, HOUR, 3 * HOUR, 6 * HOUR, 12 * HOUR, DAY, 2 * DAY, 7 * DAY, 14 * DAY];
        let months = [1, 3, 6, 12, 24, 60, 120, 600, 1200];
        let every = |step: Time| {
            // Weeks begin on a Monday, four days after the first of 1970.
            let offset = if step % (7 * DAY) == 0 { 4 * DAY } else { 0 };
            let start = (first - offset + step - 1).div_euclid(step) * step + offset;
            // More than there are columns can never be read.
            (0..columns as Time).map(move |n| start + n * step).take_while(|&time| time < last).collect::<Vec<_>>()
        };
        let every_month = |step: Time| {
            let start = (dates::month_of(first) + step - 1).div_euclid(step) * step;
            (0..=columns as Time)
                .map(|n| dates::first_of_month(start + n * step))
                .filter(|&time| time >= first)
                .take_while(|&time| time < last)
                .collect::<Vec<_>>()
        };
        let is_clear = |ticks: &[Time]| {
            let widest = ticks.iter().map(|&time| dates::write(time, format).width()).max().unwrap_or(0);
            let room = (widest + 2) as f64 * (last - first) as f64 / columns as f64;
            ticks.windows(2).all(|pair| (pair[1] - pair[0]) as f64 >= room)
        };
        let mut found = Vec::new();
        for ticks in fixed.into_iter().map(every).chain(months.into_iter().map(every_month)) {
            if !ticks.is_empty() && ticks.len() < columns as usize && is_clear(&ticks) {
                found = ticks;
                break;
            }
        }
        if found.is_empty() {
            found.push(first);
        }
        found.into_iter().map(|time| (time, dates::write(time, format))).collect()
    }
}

#[cfg(test)]
mod tests {
    use crate::charts::tests::{drawn, read};
    use crate::spec::Spec;

    fn detail(spec: &Spec, id: &str) -> String {
        spec.nodes[spec.index_of(id).unwrap()].detail.clone().unwrap()
    }

    #[test]
    fn a_task_starts_where_it_is_told_to() {
        let spec = read(
            "gantt\nsection A\none :a, 2026-01-01, 3d\nnext :2d\nlater :c, after a d, 1w\n\
             section B\nahead :d, 2026-01-01, 2026-01-10\nshort :e, 2026-01-02, until c",
        );
        assert_eq!(detail(&spec, "a"), "1 Jan 2026 to 4 Jan 2026\n3 days\nin A");
        assert!(detail(&spec, "next").starts_with("4 Jan 2026 to 6 Jan 2026"));
        assert!(detail(&spec, "c").starts_with("10 Jan 2026 to 17 Jan 2026"));
        assert!(detail(&spec, "e").starts_with("2 Jan 2026 to 10 Jan 2026"));
        assert_eq!(spec.edges.len(), 2);
    }

    #[test]
    fn days_off_put_the_end_of_a_task_off() {
        // The first of January 2026 is a Thursday.
        let spec = read("gantt\nexcludes weekends 2026-01-06\na :a, 2026-01-01, 4d\nb :b, after a, 1d");
        assert!(detail(&spec, "a").starts_with("1 Jan 2026 to 8 Jan 2026"));
        assert!(detail(&spec, "b").starts_with("8 Jan 2026 to 9 Jan 2026"));
        // A task that ends with the week is drawn to there, and the next one
        // starts after the weekend.
        let spec = read("gantt\nexcludes weekends\na :a, 2026-01-05, 5d\nb :b, after a, 1d");
        assert!(detail(&spec, "a").starts_with("5 Jan 2026 to 10 Jan 2026"));
        assert!(detail(&spec, "b").starts_with("12 Jan 2026 to 13 Jan 2026"));
    }

    #[test]
    fn bars_are_as_long_as_their_tasks() {
        let lines = drawn("gantt\na :2026-01-01, 10d\nb :20d\nc :milestone, 0d", 90);
        let bar = |line: &str| line.matches('█').count();
        assert_eq!((bar(&lines[1]), bar(&lines[2])), (24, 48));
        assert!(lines[3].contains('◆') && lines[0].contains("Jan"));
    }

    #[test]
    fn hours_have_an_axis_of_hours() {
        let lines = drawn("gantt\ndateFormat HH:mm\na :09:00, 45m\nb :1.5h", 70);
        assert!(lines[0].contains("09:00") && lines[0].contains("11:00"), "{}", lines[0]);
    }

    #[test]
    fn what_is_wrong_is_refused() {
        for (text, words) in [
            ("gantt\na :3d", "has no start"),
            ("gantt\na :x, after y, 3d", "not the id of a task"),
            ("gantt\na :x, after y, 3d\nb :y, after x, 1d", "waits for itself"),
            ("gantt\na :2026-01-05, 2026-01-01", "ends before it starts"),
            ("gantt\na :2026-13-05, 1d", "neither a date"),
            ("gantt\na :2026-01-05, soon", "neither a date"),
            ("gantt\nexcludes monday tuesday wednesday thursday friday saturday sunday\na :2026-01-05, 1d", "no days"),
            ("gantt\nexcludes someday\na :2026-01-05, 1d", "not a day"),
            ("gantt\nhello", "a task is"),
        ] {
            let error = format!("{:#}", Spec::parse(text).unwrap_err());
            assert!(error.contains(words), "{text}: {error}");
        }
    }
}
