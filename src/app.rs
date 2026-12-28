//! The interactive viewer: the diagram, a detail panel, and the keys.

use crate::fit::{self, Fitted};
use crate::layout::{self, Heading, Layout};
use crate::pixels::{Painter, View, DARK};
use crate::spec::{Inside, Spec};
use crate::text;
use crate::theme::{kind_color, Rgb, ACCENT, MUTED};
use anyhow::Result;
use image::DynamicImage;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::layout::{Constraint, Layout as Split, Rect, Size};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph, Wrap};
use ratatui::Frame;
use ratatui_image::picker::cap_parser::QueryStdioOptions;
use ratatui_image::picker::{Capability, Picker, ProtocolType};
use ratatui_image::protocol::Protocol;
use ratatui_image::{Image, Resize};
use std::path::PathBuf;
use unicode_width::UnicodeWidthStr;

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Mode {
    /// Pixels where the terminal has a graphics protocol, characters elsewhere.
    Auto,
    Pixels,
    Text,
}

pub struct Outcome {
    /// `pick` when the person picked a node, `close` otherwise.
    pub action: &'static str,
    pub id: String,
    pub label: String,
    /// The labels of the nodes opened on the way to this one.
    pub path: Vec<String>,
}

struct Pixels {
    picker: Picker,
    painter: Painter,
    background: Rgb,
    zoom: f32,
    /// The picture last drawn and what it was drawn from.
    drawn: Option<((usize, Rect, u32), Protocol)>,
}

/// One diagram: the first, or the one that a node opened into.
struct Level {
    spec: Spec,
    /// Where the files it names are.
    folder: PathBuf,
    layout: Layout,
    /// The diagram as characters in fewer columns than `layout` needs, and the
    /// columns it was made for.
    narrow: Option<(u16, Option<Fitted>)>,
    selected: usize,
}

struct App {
    /// The first diagram, and each that was opened from the one before it.
    above: Vec<Level>,
    /// The diagram that is shown.
    now: Level,
    /// What the terminal said it can draw; `None` when it was not asked.
    pixels: Option<Pixels>,
    /// Whether the diagram is drawn as pixels now: `m` switches.
    is_pixel: bool,
    trouble: Option<String>,
}

fn rgb((r, g, b): Rgb) -> Color {
    Color::Rgb(r, g, b)
}

impl Level {
    fn new(spec: Spec, folder: PathBuf, selected: usize) -> Self {
        Level { layout: layout::compute(&spec), spec, folder, narrow: None, selected }
    }

    /// The diagram as it is drawn now.
    fn shown(&self, is_pixel: bool) -> (&Spec, &Layout) {
        match &self.narrow {
            Some((_, Some(fitted))) if !is_pixel => (&fitted.spec, &fitted.layout),
            _ => (&self.spec, &self.layout),
        }
    }

    fn label(&self) -> &str {
        self.spec.nodes[self.selected].label()
    }

    fn inside(&self) -> Option<&Inside> {
        self.spec.nodes[self.selected].inside.as_ref()
    }
}

impl App {
    fn new(level: Level, pixels: Option<Pixels>, is_pixel: bool) -> Self {
        App { above: Vec::new(), now: level, pixels, is_pixel, trouble: None }
    }

    fn step(&mut self, heading: Heading) {
        let layout = self.now.shown(self.is_pixel).1;
        if let Some(next) = layout::neighbor(layout, self.now.selected, heading) {
            self.now.selected = next;
        }
    }

    fn cycle(&mut self, by: isize) {
        let count = self.now.spec.nodes.len() as isize;
        self.now.selected = (self.now.selected as isize + by).rem_euclid(count) as usize;
    }

    fn redraw(&mut self) {
        if let Some(pixels) = &mut self.pixels {
            pixels.drawn = None;
        }
    }

    /// Opens the diagram of the selected node; `false` where it has none.
    fn open(&mut self) -> bool {
        let Some(inside) = self.now.inside() else { return false };
        match inside.read(&self.now.folder) {
            Ok((mut spec, folder)) => {
                spec.title.get_or_insert_with(|| self.now.label().to_string());
                let level = Level::new(spec, folder, 0);
                self.above.push(std::mem::replace(&mut self.now, level));
                self.redraw();
            }
            Err(error) => self.trouble = Some(format!("{error:#}")),
        }
        true
    }

    /// Goes back to the diagram this one was opened from, if it was.
    fn back(&mut self) -> bool {
        let Some(level) = self.above.pop() else { return false };
        self.now = level;
        self.redraw();
        true
    }

    fn zoom(&mut self, to: impl Fn(f32) -> f32) {
        if let Some(pixels) = self.pixels.as_mut().filter(|_| self.is_pixel) {
            pixels.zoom = to(pixels.zoom).clamp(0.4, 4.0);
        }
    }

    /// Does what a key says, and gives the action the viewer closes with.
    fn press(&mut self, key: KeyEvent) -> Option<&'static str> {
        self.trouble = None;
        match key.code {
            KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => return Some("close"),
            KeyCode::Char('q') => return Some("close"),
            KeyCode::Esc if !self.back() => return Some("close"),
            KeyCode::Backspace => {
                self.back();
            }
            KeyCode::Enter if !self.open() => return Some("pick"),
            KeyCode::Char(' ') => return Some("pick"),
            KeyCode::Left | KeyCode::Char('h') => self.step(Heading::Left),
            KeyCode::Right | KeyCode::Char('l') => self.step(Heading::Right),
            KeyCode::Up | KeyCode::Char('k') => self.step(Heading::Up),
            KeyCode::Down | KeyCode::Char('j') => self.step(Heading::Down),
            KeyCode::Char('m') if self.pixels.is_some() => {
                self.is_pixel = !self.is_pixel;
                self.redraw();
            }
            KeyCode::Tab | KeyCode::Char('n') => self.cycle(1),
            KeyCode::BackTab | KeyCode::Char('p') => self.cycle(-1),
            KeyCode::Char('+') | KeyCode::Char('=') => self.zoom(|zoom| zoom * 1.2),
            KeyCode::Char('-') => self.zoom(|zoom| zoom / 1.2),
            KeyCode::Char('0') => self.zoom(|_| 1.0),
            _ => {}
        }
        None
    }

    /// The titles from the first diagram to this one, in `room` columns: the
    /// first ones go where they do not all fit.
    fn trail(&self, room: usize) -> String {
        let levels = self.above.iter().chain([&self.now]);
        let titles: Vec<&str> =
            levels.map(|level| level.spec.title.as_deref().unwrap_or("Diagram")).collect();
        let whole = titles.join(" › ");
        let shorter = (1..titles.len()).map(|from| format!("… › {}", titles[from..].join(" › ")));
        let mut all = std::iter::once(whole).chain(shorter).peekable();
        while let Some(trail) = all.next() {
            if trail.width() <= room || all.peek().is_none() {
                return trail;
            }
        }
        String::new()
    }

    fn keys(&self) -> String {
        let mut keys = " ←↑↓→ move   tab next".to_string();
        keys.push_str(match self.now.inside() {
            Some(_) => "   enter open   space pick",
            None => "   enter pick",
        });
        keys.push_str(if self.above.is_empty() { "   q close" } else { "   esc back   q close" });
        if self.pixels.is_some() {
            keys.push_str(if self.is_pixel { "   m characters   +/- zoom" } else { "   m pixels" });
        }
        keys
    }

    fn draw(&mut self, frame: &mut Frame) {
        let [header, body, footer] = Split::vertical([
            Constraint::Length(1),
            Constraint::Min(3),
            Constraint::Length(1),
        ])
        .areas(frame.area());

        let place = format!("{} of {}", self.now.selected + 1, self.now.spec.nodes.len());
        let title = self.trail((header.width as usize).saturating_sub(place.len() + 12));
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

        let line = match &self.trouble {
            Some(trouble) => Line::styled(format!(" {trouble}"), Style::new().fg(Color::Red)),
            None => Line::styled(self.keys(), Style::new().fg(rgb(MUTED))),
        };
        frame.render_widget(line, footer);
    }

    fn draw_diagram(&mut self, frame: &mut Frame, area: Rect) {
        if let Some(pixels) = self.pixels.as_mut().filter(|_| self.is_pixel) {
            let key = (self.now.selected, area, (pixels.zoom * 100.0) as u32);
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
                    .paint(&self.now.spec, &self.now.layout, self.now.selected, &view)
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

        let level = &mut self.now;
        if level.narrow.as_ref().is_none_or(|(width, _)| *width != area.width) {
            let is_wide = level.layout.width > area.width as i32;
            let fitted = is_wide.then(|| fit::fit_width(&level.spec, area.width as usize)).flatten();
            level.narrow = Some((area.width, fitted));
        }
        let (spec, layout) = level.shown(false);
        let canvas = text::draw(spec, layout, Some(level.selected));
        let (cx, cy) = layout.nodes[level.selected].center();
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
        let spec = &self.now.spec;
        let node = &spec.nodes[self.now.selected];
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
        let group = node.group.as_deref().and_then(|id| spec.group(id));
        if let Some(group) = group {
            lines.push(Line::styled(format!("in {}", group.label()), quiet));
        }
        if node.inside.is_some() {
            lines.push(Line::styled("enter opens its diagram", Style::new().fg(rgb(ACCENT))));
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
        for edge in &spec.edges {
            let (arrow, other) = if edge.from == node.id {
                ("→", &edge.to)
            } else if edge.to == node.id {
                ("←", &edge.from)
            } else {
                continue;
            };
            let mut spans = vec![
                Span::styled(format!("{arrow} "), Style::new().fg(rgb(ACCENT))),
                Span::raw(spec.name_of(other)),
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

/// The milliseconds to wait for a terminal to say what it can draw. One that
/// answers does so at once, also over a slow line.
const ANSWER: i32 = 500;

/// What the terminal can draw, and whether to start with pixels.
fn pixels_for(mode: Mode) -> (Option<Pixels>, bool) {
    if mode == Mode::Text {
        return (None, false);
    }
    // The picker asks the terminal what it can draw, before any key is read.
    let options = QueryStdioOptions {
        timeout_ms: ANSWER,
        terminal_background_color_osc: true,
        ..QueryStdioOptions::default()
    };
    let Ok(picker) = Picker::from_query_stdio_with_options(options) else {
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

pub fn run(spec: Spec, folder: PathBuf, selected: usize, mode: Mode) -> Result<Outcome> {
    let level = Level::new(spec, folder, selected);
    let mut terminal = ratatui::init();
    let (pixels, is_pixel) = pixels_for(mode);
    let mut app = App::new(level, pixels, is_pixel);
    let closed = walk(&mut terminal, &mut app);
    ratatui::restore();
    let action = closed?;
    Ok(Outcome {
        action,
        id: app.now.spec.nodes[app.now.selected].id.clone(),
        label: app.now.label().to_string(),
        path: app.above.iter().map(|level| level.label().to_string()).collect(),
    })
}

/// Draws and reads keys until one closes the viewer.
fn walk(terminal: &mut ratatui::DefaultTerminal, app: &mut App) -> Result<&'static str> {
    loop {
        terminal.draw(|frame| app.draw(frame))?;
        let Event::Key(key) = event::read()? else { continue };
        if key.kind != KeyEventKind::Press {
            continue;
        }
        let was_pixel = app.is_pixel;
        if let Some(action) = app.press(key) {
            return Ok(action);
        }
        if app.is_pixel != was_pixel {
            // The picture is not text: only a full repaint takes it away.
            terminal.clear()?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    const SHOP: &str = "---\ntitle: Shop\n---\nflowchart TD\nweb --> api[API] --> db\n\
        %% inside api\n\
        %%   sequenceDiagram\n\
        %%   web->>tokens: look up\n\
        %%   %% inside tokens\n\
        %%   %% pie\n\
        %%   %% \"warm\" : 3\n\
        %%   %% end inside\n\
        %% end inside\n\
        %% inside db: no-such-file.mmd";

    fn app() -> App {
        App::new(Level::new(Spec::parse(SHOP).unwrap(), PathBuf::new(), 0), None, false)
    }

    fn press(app: &mut App, code: KeyCode) -> Option<&'static str> {
        app.press(KeyEvent::from(code))
    }

    /// What is on a screen of this width.
    fn screen(app: &mut App, width: u16) -> String {
        let mut terminal = Terminal::new(TestBackend::new(width, 30)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        let cells = terminal.backend().buffer().content().chunks(width as usize);
        let line = |row: &[ratatui::buffer::Cell]| row.iter().map(|cell| cell.symbol()).collect::<String>();
        cells.map(line).collect::<Vec<_>>().join("\n")
    }

    #[test]
    fn enter_opens_a_node_and_escape_goes_back_to_it() {
        let mut app = app();
        press(&mut app, KeyCode::Down);
        let outside = screen(&mut app, 120);
        assert!(outside.contains("[+]") && outside.contains("enter opens its diagram"), "{outside}");

        assert_eq!(press(&mut app, KeyCode::Enter), None);
        let inside = screen(&mut app, 120);
        assert!(inside.contains("Shop › API") && inside.contains("look up"), "{inside}");

        press(&mut app, KeyCode::Tab);
        assert_eq!(press(&mut app, KeyCode::Enter), None);
        let deeper = screen(&mut app, 120);
        assert!(deeper.contains("Shop › API › tokens") && deeper.contains("100.0%"), "{deeper}");
        assert!(screen(&mut app, 34).contains("… › API › tokens"));

        assert_eq!(press(&mut app, KeyCode::Esc), None);
        assert_eq!(app.now.label(), "tokens");
        assert_eq!(press(&mut app, KeyCode::Backspace), None);
        assert_eq!(app.now.label(), "API");
        assert_eq!(press(&mut app, KeyCode::Esc), Some("close"));
    }

    #[test]
    fn enter_picks_what_does_not_open_and_space_picks_anything() {
        let mut app = app();
        assert_eq!(press(&mut app, KeyCode::Enter), Some("pick"));
        press(&mut app, KeyCode::Down);
        assert_eq!(press(&mut app, KeyCode::Char(' ')), Some("pick"));
        assert_eq!(app.now.label(), "API");
    }

    #[test]
    fn a_diagram_that_cannot_be_read_says_so_and_stays_put() {
        let mut app = app();
        app.now.selected = 2;
        assert_eq!(press(&mut app, KeyCode::Enter), None);
        assert!(screen(&mut app, 100).contains("cannot read no-such-file.mmd"));
        assert!(app.above.is_empty());
    }
}
