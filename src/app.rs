//! The interactive viewer: the diagram, a detail panel, and the keys.

use crate::fit::{self, Fitted};
use crate::layout::{self, Heading, Layout};
use crate::pixels::{Painter, View, DARK};
use crate::spec::Spec;
use crate::text;
use crate::theme::{kind_color, Rgb, ACCENT, MUTED};
use anyhow::Result;
use image::DynamicImage;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use ratatui::layout::{Constraint, Layout as Split, Rect, Size};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph, Wrap};
use ratatui::Frame;
use ratatui_image::picker::{Capability, Picker, ProtocolType};
use ratatui_image::protocol::Protocol;
use ratatui_image::{Image, Resize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Mode {
    /// Pixels where the terminal has a graphics protocol, characters elsewhere.
    Auto,
    Pixels,
    Text,
}

pub struct Outcome {
    /// `pick` when the person pressed Enter on a node, `close` otherwise.
    pub action: &'static str,
    pub selected: usize,
}

struct Pixels {
    picker: Picker,
    painter: Painter,
    background: Rgb,
    zoom: f32,
    /// The picture last drawn and what it was drawn from.
    drawn: Option<((usize, Rect, u32), Protocol)>,
}

struct App {
    spec: Spec,
    layout: Layout,
    /// The diagram as characters in fewer columns than `layout` needs, and the
    /// columns it was made for.
    narrow: Option<(u16, Option<Fitted>)>,
    selected: usize,
    /// What the terminal said it can draw; `None` when it was not asked.
    pixels: Option<Pixels>,
    /// Whether the diagram is drawn as pixels now: `m` switches.
    is_pixel: bool,
    trouble: Option<String>,
}

fn rgb((r, g, b): Rgb) -> Color {
    Color::Rgb(r, g, b)
}

impl App {
    /// The diagram as it is drawn now.
    fn shown(&self) -> (&Spec, &Layout) {
        match &self.narrow {
            Some((_, Some(fitted))) if !self.is_pixel => (&fitted.spec, &fitted.layout),
            _ => (&self.spec, &self.layout),
        }
    }

    fn step(&mut self, heading: Heading) {
        if let Some(next) = layout::neighbor(self.shown().1, self.selected, heading) {
            self.selected = next;
        }
    }

    fn cycle(&mut self, by: isize) {
        let count = self.spec.nodes.len() as isize;
        self.selected = (self.selected as isize + by).rem_euclid(count) as usize;
    }

    fn draw(&mut self, frame: &mut Frame) {
        let [header, body, footer] = Split::vertical([
            Constraint::Length(1),
            Constraint::Min(3),
            Constraint::Length(1),
        ])
        .areas(frame.area());

        let title = self.spec.title.as_deref().unwrap_or("Diagram");
        let place = format!("{} of {}", self.selected + 1, self.spec.nodes.len());
        frame.render_widget(
            Line::from(vec![
                Span::styled(" termite ", Style::new().fg(Color::Black).bg(rgb(ACCENT))),
                Span::styled(format!(" {title} "), Style::new().add_modifier(Modifier::BOLD)),
                Span::styled(place, Style::new().fg(rgb(MUTED))),
            ]),
            header,
        );

        let (diagram, panel, panel_edge) = if body.width >= 96 {
            let [diagram, panel] =
                Split::horizontal([Constraint::Min(30), Constraint::Length(40)]).areas(body);
            (diagram, panel, Borders::LEFT)
        } else {
            let [diagram, panel] =
                Split::vertical([Constraint::Min(3), Constraint::Length(8)]).areas(body);
            (diagram, panel, Borders::TOP)
        };

        self.draw_diagram(frame, diagram);
        self.draw_panel(frame, panel, panel_edge);

        let mut keys = " ←↑↓→ move   tab next   enter pick   q close".to_string();
        if self.pixels.is_some() {
            keys.push_str(if self.is_pixel { "   m characters   +/- zoom" } else { "   m pixels" });
        }
        let line = match &self.trouble {
            Some(trouble) => Line::styled(format!(" {trouble}"), Style::new().fg(Color::Red)),
            None => Line::styled(keys, Style::new().fg(rgb(MUTED))),
        };
        frame.render_widget(line, footer);
    }

    fn draw_diagram(&mut self, frame: &mut Frame, area: Rect) {
        if let Some(pixels) = self.pixels.as_mut().filter(|_| self.is_pixel) {
            let key = (self.selected, area, (pixels.zoom * 100.0) as u32);
            if pixels.drawn.as_ref().is_none_or(|(drawn, _)| *drawn != key) {
                let font = pixels.picker.font_size();
                let view = View {
                    width: area.width as u32 * font.width as u32,
                    height: area.height as u32 * font.height as u32,
                    cell: (font.width as f32, font.height as f32),
                    background: pixels.background,
                    zoom: pixels.zoom,
                };
                let painted = pixels
                    .painter
                    .paint(&self.spec, &self.layout, self.selected, &view)
                    .and_then(|picture| {
                        Ok(pixels.picker.new_protocol(
                            DynamicImage::ImageRgba8(picture),
                            Size::new(area.width, area.height),
                            Resize::Fit(None),
                        )?)
                    });
                match painted {
                    Ok(protocol) => pixels.drawn = Some((key, protocol)),
                    Err(error) => {
                        // Characters still work where the picture does not.
                        self.trouble = Some(format!("pixels failed ({error}); drawing characters"));
                        self.is_pixel = false;
                    }
                }
            }
        }
        let drawn = self.pixels.as_ref().filter(|_| self.is_pixel);
        if let Some((_, protocol)) = drawn.and_then(|p| p.drawn.as_ref()) {
            frame.render_widget(Image::new(protocol), area);
            return;
        }

        if self.narrow.as_ref().is_none_or(|(width, _)| *width != area.width) {
            let is_wide = self.layout.width > area.width as i32;
            let fitted = is_wide.then(|| fit::fit_width(&self.spec, area.width as usize)).flatten();
            self.narrow = Some((area.width, fitted));
        }
        let (spec, layout) = self.shown();
        let canvas = text::draw(spec, layout, Some(self.selected));
        let (cx, cy) = layout.nodes[self.selected].center();
        let offset = |room: i32, world: i32, focus: f32| {
            if world <= room {
                -(room - world) / 2
            } else {
                (focus as i32 - room / 2).clamp(0, world - room)
            }
        };
        canvas.blit(
            frame.buffer_mut(),
            area,
            offset(area.width as i32, canvas.width, cx),
            offset(area.height as i32, canvas.height, cy),
        );
    }

    fn draw_panel(&self, frame: &mut Frame, area: Rect, edge: Borders) {
        let node = &self.spec.nodes[self.selected];
        let tint = rgb(kind_color(node.kind.as_deref()));
        let quiet = Style::new().fg(rgb(MUTED));
        let mut lines = vec![Line::styled(
            node.label().to_string(),
            Style::new().add_modifier(Modifier::BOLD),
        )];
        let mut tag = vec![Span::styled(node.id.clone(), quiet)];
        if let Some(kind) = &node.kind {
            tag.push(Span::styled("  ", quiet));
            tag.push(Span::styled(kind.clone(), Style::new().fg(tint)));
        }
        lines.push(Line::from(tag));
        let group = node.group.as_deref().and_then(|id| self.spec.group(id));
        if let Some(group) = group {
            lines.push(Line::styled(format!("in {}", group.label()), quiet));
        }
        if let Some(detail) = &node.detail {
            lines.push(Line::default());
            lines.extend(detail.lines().map(|line| Line::raw(line.to_string())));
        }
        if !node.rows.is_empty() {
            lines.push(Line::default());
            lines.extend(node.rows.iter().map(|row| Line::styled(format!("  {row}"), quiet)));
        }

        if let Some((group, detail)) = group.and_then(|group| Some((group, group.detail.as_ref()?))) {
            lines.push(Line::default());
            lines.push(Line::styled(group.label(), Style::new().add_modifier(Modifier::BOLD)));
            lines.extend(detail.lines().map(Line::raw));
        }

        let mut links = Vec::new();
        for edge in &self.spec.edges {
            let (arrow, other) = if edge.from == node.id {
                ("→", &edge.to)
            } else if edge.to == node.id {
                ("←", &edge.from)
            } else {
                continue;
            };
            let mut spans = vec![
                Span::styled(format!("{arrow} "), Style::new().fg(rgb(ACCENT))),
                Span::raw(self.spec.name_of(other)),
            ];
            for words in edge.label.iter().cloned().chain(edge.counts()) {
                spans.push(Span::styled(format!("  {words}"), quiet));
            }
            links.push(Line::from(spans));
        }
        if !links.is_empty() {
            lines.push(Line::default());
            lines.extend(links);
        }

        let block = Block::new()
            .borders(edge)
            .border_style(quiet)
            .padding(ratatui::widgets::Padding::horizontal(1));
        frame.render_widget(
            Paragraph::new(lines).wrap(Wrap { trim: false }).block(block),
            area,
        );
    }
}

/// A terminal multiplexer that answers for the terminal outside it and then
/// keeps the picture to itself. tmux is not here: the picker wraps for it.
fn is_inside_multiplexer() -> bool {
    ["HERDR_ENV", "ZELLIJ", "STY"]
        .iter()
        .any(|name| std::env::var_os(name).is_some_and(|value| !value.is_empty()))
}

/// What the terminal can draw, and whether to start with pixels.
fn pixels_for(mode: Mode) -> (Option<Pixels>, bool) {
    if mode == Mode::Text {
        return (None, false);
    }
    // The picker asks the terminal what it can draw, before any key is read.
    let Ok(picker) = Picker::from_query_stdio() else {
        return (None, false);
    };
    let is_pixel = mode == Mode::Pixels
        || (picker.protocol_type() != ProtocolType::Halfblocks && !is_inside_multiplexer());
    let background = picker
        .capabilities()
        .iter()
        .find_map(|capability| match capability {
            Capability::Background(r, g, b) => Some((*r, *g, *b)),
            _ => None,
        })
        .unwrap_or(DARK);
    let pixels = Pixels { picker, painter: Painter::new(), background, zoom: 1.0, drawn: None };
    (Some(pixels), is_pixel)
}

pub fn run(spec: Spec, selected: usize, mode: Mode) -> Result<Outcome> {
    let layout = layout::compute(&spec);
    let mut terminal = ratatui::init();
    let (pixels, is_pixel) = pixels_for(mode);
    let mut app = App { spec, layout, narrow: None, selected, pixels, is_pixel, trouble: None };

    let outcome = loop {
        if let Err(error) = terminal.draw(|frame| app.draw(frame)) {
            ratatui::restore();
            return Err(error.into());
        }
        let key = match event::read() {
            Ok(Event::Key(key)) if key.kind == KeyEventKind::Press => key,
            Ok(_) => continue,
            Err(error) => {
                ratatui::restore();
                return Err(error.into());
            }
        };
        app.trouble = None;
        let is_ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Char('c') if is_ctrl => break "close",
            KeyCode::Char('q') | KeyCode::Esc => break "close",
            KeyCode::Enter => break "pick",
            KeyCode::Left | KeyCode::Char('h') => app.step(Heading::Left),
            KeyCode::Right | KeyCode::Char('l') => app.step(Heading::Right),
            KeyCode::Up | KeyCode::Char('k') => app.step(Heading::Up),
            KeyCode::Down | KeyCode::Char('j') => app.step(Heading::Down),
            KeyCode::Char('m') if app.pixels.is_some() => {
                app.is_pixel = !app.is_pixel;
                if let Some(pixels) = &mut app.pixels {
                    pixels.drawn = None;
                }
                // The picture is not text: only a full repaint takes it away.
                let _ = terminal.clear();
            }
            KeyCode::Tab | KeyCode::Char('n') => app.cycle(1),
            KeyCode::BackTab | KeyCode::Char('p') => app.cycle(-1),
            KeyCode::Char('+') | KeyCode::Char('=') => {
                if let Some(pixels) = app.pixels.as_mut().filter(|_| app.is_pixel) {
                    pixels.zoom = (pixels.zoom * 1.2).min(4.0);
                }
            }
            KeyCode::Char('-') => {
                if let Some(pixels) = app.pixels.as_mut().filter(|_| app.is_pixel) {
                    pixels.zoom = (pixels.zoom / 1.2).max(0.4);
                }
            }
            KeyCode::Char('0') => {
                if let Some(pixels) = app.pixels.as_mut().filter(|_| app.is_pixel) {
                    pixels.zoom = 1.0;
                }
            }
            _ => {}
        }
    };

    ratatui::restore();
    Ok(Outcome { action: outcome, selected: app.selected })
}
