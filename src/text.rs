//! The diagram drawn in box-drawing characters, for any terminal.

use crate::layout::{
    clip, kind_of, label_lines, label_top, loop_of, rows_of, Heading, Layout, Rect, Route, DOWN,
    LEFT, MAX_LABEL, RIGHT, UP,
};
use crate::spec::{Spec, Stroke};
use crate::theme::{hex, kind_color, Rgb, ACCENT, EDGE, FRAME, MUTED};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect as Area;
use ratatui::style::{Color, Modifier, Style};
use unicode_width::UnicodeWidthChar;

#[derive(Clone, Copy)]
struct Cell {
    ch: char,
    /// `None` is the terminal's own text colour.
    color: Option<Rgb>,
    is_bold: bool,
    /// Which neighbours an edge joins this cell to.
    joins: u8,
    /// Whether an edge turns or ends here: where none does, lines both ways
    /// are edges that cross and not edges that meet.
    is_joint: bool,
    stroke: Stroke,
}

/// Text of one colour.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Run {
    pub text: String,
    /// `None` is the terminal's own text colour.
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "as_hex")]
    pub color: Option<Rgb>,
    #[serde(rename = "bold", skip_serializing_if = "std::ops::Not::not")]
    pub is_bold: bool,
}

fn as_hex<S: serde::Serializer>(color: &Option<Rgb>, serializer: S) -> Result<S::Ok, S::Error> {
    match color {
        Some(color) => serializer.serialize_str(&hex(*color)),
        None => serializer.serialize_none(),
    }
}

pub struct Canvas {
    pub width: i32,
    pub height: i32,
    cells: Vec<Cell>,
}

fn line_char(joins: u8, stroke: Stroke) -> char {
    let shape = match joins {
        0 => return ' ',
        j if j & (LEFT | RIGHT) == 0 => 0,
        j if j & (UP | DOWN) == 0 => 1,
        j if j == DOWN | RIGHT => 2,
        j if j == DOWN | LEFT => 3,
        j if j == UP | RIGHT => 4,
        j if j == UP | LEFT => 5,
        j if j == UP | DOWN | RIGHT => 6,
        j if j == UP | DOWN | LEFT => 7,
        j if j == LEFT | RIGHT | DOWN => 8,
        j if j == LEFT | RIGHT | UP => 9,
        _ => 10,
    };
    match stroke {
        Stroke::Solid => ['│', '─', '╭', '╮', '╰', '╯', '├', '┤', '┬', '┴', '┼'][shape],
        Stroke::Dotted => ['┆', '┄', '╭', '╮', '╰', '╯', '├', '┤', '┬', '┴', '┼'][shape],
        Stroke::Thick => ['┃', '━', '┏', '┓', '┗', '┛', '┣', '┫', '┳', '┻', '╋'][shape],
    }
}

impl Canvas {
    fn new(width: i32, height: i32) -> Self {
        let blank = Cell {
            ch: ' ',
            color: None,
            is_bold: false,
            joins: 0,
            is_joint: false,
            stroke: Stroke::Solid,
        };
        Canvas {
            width,
            height,
            cells: vec![blank; (width.max(0) * height.max(0)) as usize],
        }
    }

    fn cell(&mut self, x: i32, y: i32) -> Option<&mut Cell> {
        (x >= 0 && y >= 0 && x < self.width && y < self.height)
            .then(|| &mut self.cells[(y * self.width + x) as usize])
    }

    fn put(&mut self, x: i32, y: i32, ch: char, color: Option<Rgb>, is_bold: bool) {
        if let Some(cell) = self.cell(x, y) {
            *cell = Cell { ch, color, is_bold, joins: 0, is_joint: false, stroke: Stroke::Solid };
        }
    }

    fn write(&mut self, x: i32, y: i32, text: &str, color: Option<Rgb>, is_bold: bool) {
        let mut at = x;
        for ch in text.chars() {
            self.put(at, y, ch, color, is_bold);
            at += ch.width().unwrap_or(1) as i32;
        }
    }

    /// Joins the cells along an edge's path.
    fn trace(&mut self, route: &Route, stroke: Stroke, color: Rgb) {
        for ((x, y), joins) in route.cells() {
            let Some(cell) = self.cell(x, y) else { continue };
            let is_level = joins == LEFT | RIGHT;
            let is_joint = !is_level && joins != UP | DOWN;
            // Where two edges cross, the upright one is drawn whole.
            let is_under = is_level && !cell.is_joint && cell.joins & (UP | DOWN) != 0;
            if !is_under {
                cell.color = Some(color);
                cell.stroke = stroke;
            }
            cell.joins |= joins;
            cell.is_joint |= is_joint;
        }
    }

    fn settle_lines(&mut self) {
        for cell in &mut self.cells {
            if cell.joins != 0 {
                let is_crossing = !cell.is_joint && cell.joins == UP | DOWN | LEFT | RIGHT;
                let joins = if is_crossing { UP | DOWN } else { cell.joins };
                cell.ch = line_char(joins, cell.stroke);
            }
        }
    }

    /// Copies the part of the canvas at `(left, top)` into `area`.
    pub fn blit(&self, buffer: &mut Buffer, area: Area, left: i32, top: i32) {
        for row in 0..area.height as i32 {
            for column in 0..area.width as i32 {
                let (x, y) = (left + column, top + row);
                if x < 0 || y < 0 || x >= self.width || y >= self.height {
                    continue;
                }
                let cell = self.cells[(y * self.width + x) as usize];
                if cell.ch == ' ' {
                    continue;
                }
                let mut style = Style::default();
                if let Some((r, g, b)) = cell.color {
                    style = style.fg(Color::Rgb(r, g, b));
                }
                if cell.is_bold {
                    style = style.add_modifier(Modifier::BOLD);
                }
                let at = (area.x + column as u16, area.y + row as u16);
                if let Some(target) = buffer.cell_mut(at) {
                    target.set_char(cell.ch).set_style(style);
                }
            }
        }
    }

    /// The canvas as lines of coloured runs, blank ends and edges left out.
    pub fn to_runs(&self) -> Vec<Vec<Run>> {
        let mut lines: Vec<Vec<Run>> = (0..self.height)
            .map(|y| {
                let row = &self.cells[(y * self.width) as usize..((y + 1) * self.width) as usize];
                let end = row.iter().rposition(|cell| cell.ch != ' ').map_or(0, |last| last + 1);
                let mut line: Vec<Run> = Vec::new();
                let mut skip = 0;
                for cell in &row[..end] {
                    if skip > 0 {
                        skip -= 1;
                        continue;
                    }
                    skip = cell.ch.width().unwrap_or(1).saturating_sub(1);
                    match line.last_mut() {
                        // A space shows no colour, so it joins any run.
                        Some(run)
                            if cell.ch == ' '
                                || (run.color == cell.color && run.is_bold == cell.is_bold) =>
                        {
                            run.text.push(cell.ch);
                        }
                        _ => line.push(Run {
                            text: cell.ch.to_string(),
                            color: cell.color,
                            is_bold: cell.is_bold,
                        }),
                    }
                }
                line
            })
            .collect();
        while lines.last().is_some_and(Vec::is_empty) {
            lines.pop();
        }
        let blank = lines.iter().take_while(|line| line.is_empty()).count();
        lines.drain(..blank);
        lines
    }
}

/// Whether an edge touches the selected node.
pub fn is_incident(spec: &Spec, edge: usize, selected: usize) -> bool {
    let id = &spec.nodes[selected].id;
    spec.edges[edge].from == *id || spec.edges[edge].to == *id
}

/// Draws the diagram, with no node marked where `selected` is `None`.
pub fn draw(spec: &Spec, layout: &Layout, selected: Option<usize>) -> Canvas {
    let is_incident =
        |edge: usize| selected.is_some_and(|selected| is_incident(spec, edge, selected));
    let mut canvas = Canvas::new(layout.width, layout.height);

    // Borders of groups go first: a line that crosses one is drawn whole.
    for frame in &layout.frames {
        let Rect { x, y, w, h } = frame.rect;
        let (right, bottom) = (x + w - 1, y + h - 1);
        for column in x..=right {
            canvas.put(column, y, '─', Some(FRAME), false);
            canvas.put(column, bottom, '─', Some(FRAME), false);
        }
        for row in y..=bottom {
            canvas.put(x, row, '│', Some(FRAME), false);
            canvas.put(right, row, '│', Some(FRAME), false);
        }
        let corners = [((x, y), '┌'), ((right, y), '┐'), ((x, bottom), '└'), ((right, bottom), '┘')];
        for ((column, row), corner) in corners {
            canvas.put(column, row, corner, Some(FRAME), false);
        }
    }

    // Edges of the selected node go last, so their colour wins shared cells.
    for is_lit in [false, true] {
        for route in &layout.routes {
            if is_incident(route.edge) == is_lit {
                let stroke = spec.edges[route.edge].stroke;
                canvas.trace(route, stroke, if is_lit { ACCENT } else { EDGE });
            }
        }
    }
    canvas.settle_lines();
    for frame in layout.frames.iter().filter(|frame| !frame.title.is_empty()) {
        let (x, y) = frame.title_at;
        canvas.write(x - 1, y, &format!(" {} ", frame.title), Some(MUTED), true);
    }

    for is_lit in [false, true] {
        for route in &layout.routes {
            if is_incident(route.edge) != is_lit {
                continue;
            }
            let color = Some(if is_lit { ACCENT } else { EDGE });
            for &((x, y), heading) in &route.arrows {
                let head = match heading {
                    Heading::Up => '▲',
                    Heading::Down => '▼',
                    Heading::Left => '◀',
                    Heading::Right => '▶',
                };
                canvas.put(x, y, head, color, false);
            }
            let color = Some(if is_lit { ACCENT } else { MUTED });
            for ((x, y), count) in &route.counts {
                canvas.write(*x, *y, count, color, false);
            }
            if let (Some((x, y)), Some(label)) = (route.label_at, &spec.edges[route.edge].label) {
                canvas.write(x, y, &clip(label, MAX_LABEL), color, false);
            }
        }
    }

    for (i, node) in spec.nodes.iter().enumerate() {
        let rect = layout.nodes[i];
        let is_selected = Some(i) == selected;
        let tint = kind_color(node.kind.as_deref());
        let border = Some(if is_selected { ACCENT } else { tint });
        let [corner_a, corner_b, corner_c, corner_d, flat, side, tee_a, tee_b] = if is_selected {
            ['┏', '┓', '┗', '┛', '━', '┃', '┣', '┫']
        } else {
            ['╭', '╮', '╰', '╯', '─', '│', '├', '┤']
        };
        let (left, right) = (rect.x, rect.x + rect.w - 1);
        let (top, bottom) = (rect.y, rect.y + rect.h - 1);

        for y in top..=bottom {
            for x in left..=right {
                canvas.put(x, y, ' ', None, false);
            }
            canvas.put(left, y, side, border, is_selected);
            canvas.put(right, y, side, border, is_selected);
        }
        for x in left + 1..right {
            canvas.put(x, top, flat, border, is_selected);
            canvas.put(x, bottom, flat, border, is_selected);
        }
        canvas.put(left, top, corner_a, border, is_selected);
        canvas.put(right, top, corner_b, border, is_selected);
        canvas.put(left, bottom, corner_c, border, is_selected);
        canvas.put(right, bottom, corner_d, border, is_selected);

        if let Some(kind) = kind_of(node) {
            canvas.write(left + 2, top, &format!(" {kind} "), Some(tint), false);
        }

        if let Some(own) = loop_of(spec, i) {
            canvas.write(left + 2, bottom, &format!(" {own} "), Some(MUTED), false);
        }

        let label = label_lines(node);
        let label_at = label_top(node, &rect);
        for (n, line) in label.iter().enumerate() {
            let width = unicode_width::UnicodeWidthStr::width(line.as_str()) as i32;
            canvas.write(
                left + (rect.w - width) / 2,
                label_at + n as i32,
                line,
                is_selected.then_some(ACCENT),
                true,
            );
        }
        let rule = label_at + label.len() as i32;

        let rows = rows_of(node);
        if !rows.is_empty() {
            for x in left + 1..right {
                canvas.put(x, rule, flat, border, is_selected);
            }
            canvas.put(left, rule, tee_a, border, is_selected);
            canvas.put(right, rule, tee_b, border, is_selected);
            for (n, row) in rows.iter().enumerate() {
                canvas.write(left + 2, rule + 1 + n as i32, row, Some(MUTED), false);
            }
        }
    }

    canvas
}
