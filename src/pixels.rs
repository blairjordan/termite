//! The diagram drawn as pixels: an SVG built from the layout, rasterised by
//! resvg, for terminals with a graphics protocol.

use crate::charts::{DotShape, Hold, Mark, Shape, Tip};
use crate::layout::{
    clip, kind_of, label_of, label_top, loop_of, rows_of, Heading, Layout, Port, Rect, MAX_LABEL,
};
use crate::spec::{Head, Spec, Stroke, OPENS};
use crate::text::{ink_color, is_incident};
use crate::theme::{hex, kind_color, mix, Rgb, ACCENT, EDGE, FRAME};
use anyhow::{anyhow, Result};
use image::RgbaImage;
use resvg::{tiny_skia, usvg};
use std::fmt::Write;
use unicode_width::UnicodeWidthStr;

const SANS: &str = "Inter, Noto Sans, DejaVu Sans, Liberation Sans, Arial, sans-serif";
const MONO: &str = "JetBrains Mono, DejaVu Sans Mono, Liberation Mono, monospace";

pub const DARK: Rgb = (17, 19, 25);

/// Where and how large the picture is drawn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    /// The picture's size in pixels.
    pub width: u32,
    pub height: u32,
    /// One terminal cell in pixels.
    pub cell: (f32, f32),
    pub background: Rgb,
    /// The person's own zoom, 1 being the fitted size.
    pub zoom: f32,
}

pub struct Painter {
    fonts: usvg::FontdbResolver,
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn is_dark(color: Rgb) -> bool {
    0.299 * color.0 as f32 + 0.587 * color.1 as f32 + 0.114 * (color.2 as f32) < 128.0
}

/// The whole diagram as an SVG, one cell of the layout being `cell` pixels.
pub fn svg(spec: &Spec, layout: &Layout, selected: usize, cell: (f32, f32), background: Rgb) -> String {
    let (cw, ch) = cell;
    let is_down = layout.direction.is_upright();
    let (inset_x, inset_y) = (cw * 0.5, ch * 0.3);
    let ink: Rgb = if is_dark(background) { (233, 237, 245) } else { (22, 26, 34) };
    let quiet = mix(ink, background, 0.38);
    let mut out = String::new();
    let _ = write!(
        out,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{}" height="{}">"#,
        layout.width as f32 * cw,
        layout.height as f32 * ch
    );

    for frame in &layout.frames {
        let rect = frame.rect;
        let _ = write!(
            out,
            r#"<rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="{:.1}" fill="{}" fill-opacity="0.05" stroke="{}" stroke-width="{:.2}"/>"#,
            (rect.x as f32 + 0.5) * cw,
            (rect.y as f32 + 0.1) * ch,
            (rect.w as f32 - 1.0) * cw,
            (rect.h as f32 - 0.4) * ch,
            ch * 0.4,
            hex(ink),
            hex(FRAME),
            ch * 0.06,
        );
    }
    let titles: String = layout
        .frames
        .iter()
        .map(|frame| {
            format!(
                r#"<text x="{:.1}" y="{:.1}" font-family="{SANS}" font-size="{:.1}" font-weight="bold" fill="{}" stroke="{}" stroke-width="{:.1}" paint-order="stroke">{}</text>"#,
                frame.title_at.0 as f32 * cw,
                (frame.title_at.1 as f32 + 0.85) * ch,
                ch * 0.6,
                hex(quiet),
                hex(background),
                ch * 0.2,
                escape(&frame.title),
            )
        })
        .collect();

    // A port sits on the cell boundary; a node's border is drawn inside it.
    let place = |port: Port, is_start: bool| -> (f32, f32) {
        let (mut x, mut y) = (port.x * cw, port.y * ch);
        if port.is_node {
            let toward = if is_start != layout.direction.is_backward() { -1.0 } else { 1.0 };
            if is_down {
                y += toward * inset_y;
            } else {
                x += toward * inset_x;
            }
        }
        (x, y)
    };

    for is_lit in [false, true] {
        for route in &layout.routes {
            if is_incident(spec, route.edge, selected) != is_lit {
                continue;
            }
            let color = hex(if is_lit { ACCENT } else { mix(EDGE, background, 0.15) });
            let line = spec.edges[route.edge].stroke;
            let weight = if line == Stroke::Thick { 2.0 } else { 1.0 };
            let stroke = weight * if is_lit { ch * 0.13 } else { ch * 0.08 };
            let dashes = match line {
                Stroke::Dotted => format!(r#" stroke-dasharray="{:.1} {:.1}""#, ch * 0.15, ch * 0.3),
                _ => String::new(),
            };
            let mut path = String::new();
            for (n, &(from, to)) in route.curves.iter().enumerate() {
                let (sx, sy) = place(from, true);
                let (ex, ey) = place(to, false);
                let _ = write!(path, "{}{sx:.1} {sy:.1} ", if n == 0 { "M" } else { "L" });
                let _ = if is_down {
                    let mid = (sy + ey) / 2.0;
                    write!(path, "C{sx:.1} {mid:.1} {ex:.1} {mid:.1} {ex:.1} {ey:.1} ")
                } else {
                    let mid = (sx + ex) / 2.0;
                    write!(path, "C{mid:.1} {sy:.1} {mid:.1} {ey:.1} {ex:.1} {ey:.1} ")
                };
            }
            let _ = write!(
                out,
                r#"<path d="{path}" fill="none" stroke="{color}" stroke-width="{stroke:.2}" stroke-linecap="round"{dashes}/>"#
            );

            let first = route.curves[0].0;
            let last = route.curves[route.curves.len() - 1].1;
            let size = ch * 0.42;
            for (_, heading) in &route.arrows {
                let (along, across) = match heading {
                    Heading::Down => ((0.0, -1.0), (1.0, 0.0)),
                    Heading::Right => ((-1.0, 0.0), (0.0, 1.0)),
                    Heading::Up => ((0.0, 1.0), (1.0, 0.0)),
                    Heading::Left => ((1.0, 0.0), (0.0, 1.0)),
                };
                // The path runs from the lower rank to the higher.
                let is_ahead = matches!(heading, Heading::Down | Heading::Right);
                let is_at_end = is_ahead != layout.direction.is_backward();
                let tip = if is_at_end { place(last, false) } else { place(first, true) };
                let base = (tip.0 + along.0 * size, tip.1 + along.1 * size);
                let half = size * 0.55;
                let head = spec.edges[route.edge].head;
                let mut points = vec![
                    tip,
                    (base.0 + across.0 * half, base.1 + across.1 * half),
                    (base.0 - across.0 * half, base.1 - across.1 * half),
                ];
                if matches!(head, Head::Diamond | Head::OpenDiamond) {
                    points.insert(2, (base.0 + along.0 * size, base.1 + along.1 * size));
                }
                let points: Vec<String> =
                    points.iter().map(|(x, y)| format!("{x:.1},{y:.1}")).collect();
                let is_open = matches!(head, Head::Triangle | Head::OpenDiamond);
                let _ = write!(
                    out,
                    r#"<polygon points="{}" fill="{}" stroke="{color}" stroke-width="{:.2}"/>"#,
                    points.join(" "),
                    if is_open { hex(background) } else { color.clone() },
                    if is_open { ch * 0.07 } else { 0.0 },
                );
            }
        }
    }

    for route in &layout.routes {
        let is_lit = is_incident(spec, route.edge, selected);
        for ((x, y), count) in &route.counts {
            // Left to right the line runs through the count's row: write above.
            let raise = if is_down { 0.0 } else { ch * 0.45 };
            let _ = write!(
                out,
                r#"<text x="{:.1}" y="{:.1}" font-family="{SANS}" font-size="{:.1}" fill="{}">{}</text>"#,
                *x as f32 * cw + cw * 0.2,
                (*y as f32 + 0.7) * ch - raise,
                ch * 0.6,
                hex(if is_lit { ACCENT } else { quiet }),
                escape(count),
            );
        }
    }

    for route in &layout.routes {
        let Some(label) = &spec.edges[route.edge].label else { continue };
        let label = clip(label, MAX_LABEL);
        let (from, to) = route.curves[route.curves.len() - 1];
        let (start, end) = (place(from, true), place(to, false));
        let (x, y) = ((start.0 + end.0) / 2.0, (start.1 + end.1) / 2.0);
        let size = ch * 0.6;
        let width = label.chars().count() as f32 * size * 0.56 + size;
        let is_lit = is_incident(spec, route.edge, selected);
        let _ = write!(
            out,
            r#"<rect x="{:.1}" y="{:.1}" width="{width:.1}" height="{:.1}" rx="{:.1}" fill="{}" fill-opacity="0.9"/><text x="{x:.1}" y="{:.1}" font-family="{SANS}" font-size="{size:.1}" text-anchor="middle" fill="{}">{}</text>"#,
            x - width / 2.0,
            y - size * 0.75,
            size * 1.5,
            size * 0.4,
            hex(background),
            y + size * 0.35,
            hex(if is_lit { ACCENT } else { quiet }),
            escape(&label),
        );
    }

    if let Some(marks) = &layout.marks {
        for mark in marks {
            draw_mark(&mut out, spec, mark, selected, cell, background, ink);
        }
        // Those inside a tile are drawn over its border.
        for mark in marks.iter().filter(|mark| mark.node == Some(selected)) {
            if let Shape::Tile { rect, .. } = &mark.shape {
                out.push_str(&tile(rect, cell, "none", &hex(ACCENT), ch * 0.12));
            }
        }
        out.push_str(&titles);
        out.push_str("</svg>");
        return out;
    }
    out.push_str(&titles);
    for (i, node) in spec.nodes.iter().enumerate() {
        let rect = layout.nodes[i];
        let is_selected = i == selected;
        let tint = kind_color(node.kind.as_deref());
        let (x, y) = (rect.x as f32 * cw + inset_x, rect.y as f32 * ch + inset_y);
        let (w, h) = (rect.w as f32 * cw - 2.0 * inset_x, rect.h as f32 * ch - 2.0 * inset_y);
        let radius = ch * 0.4;
        if is_selected {
            let _ = write!(
                out,
                r#"<rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="{:.1}" fill="none" stroke="{}" stroke-opacity="0.28" stroke-width="{:.1}"/>"#,
                x,
                y,
                w,
                h,
                radius,
                hex(ACCENT),
                ch * 0.45,
            );
        }
        let _ = write!(
            out,
            r#"<rect x="{x:.1}" y="{y:.1}" width="{w:.1}" height="{h:.1}" rx="{radius:.1}" fill="{}" stroke="{}" stroke-width="{:.2}"/>"#,
            hex(mix(background, tint, if is_selected { 0.26 } else { 0.15 })),
            hex(if is_selected { ACCENT } else { tint }),
            if is_selected { ch * 0.12 } else { ch * 0.07 },
        );
        if let Some(kind) = kind_of(node) {
            let _ = write!(
                out,
                r#"<text x="{:.1}" y="{:.1}" font-family="{SANS}" font-size="{:.1}" font-weight="bold" letter-spacing="{:.2}" fill="{}">{}</text>"#,
                x + cw * 0.9,
                rect.y as f32 * ch + ch * 0.93,
                ch * 0.46,
                ch * 0.04,
                hex(tint),
                escape(&kind.to_uppercase()),
            );
        }
        if let Some(own) = loop_of(spec, i) {
            let _ = write!(
                out,
                r#"<text x="{:.1}" y="{:.1}" font-family="{SANS}" font-size="{:.1}" fill="{}">{}</text>"#,
                x + cw * 0.9,
                y + h - ch * 0.15,
                ch * 0.46,
                hex(quiet),
                escape(&own),
            );
        }
        if node.inside.is_some() {
            let _ = write!(
                out,
                r#"<text x="{:.1}" y="{:.1}" font-family="{MONO}" font-size="{:.1}" font-weight="bold" text-anchor="end" fill="{}">{OPENS}</text>"#,
                x + w - cw * 0.5,
                y + h - ch * 0.15,
                ch * 0.5,
                hex(ACCENT),
            );
        }
        let size = ch * 0.78;
        let _ = write!(
            out,
            r#"<text x="{:.1}" y="{:.1}" font-family="{SANS}" font-size="{size:.1}" font-weight="bold" text-anchor="middle" fill="{}">{}</text>"#,
            (rect.x as f32 + rect.w as f32 / 2.0) * cw,
            (label_top(node, &rect) as f32 + 0.5) * ch + size * 0.36,
            hex(ink),
            escape(&label_of(node)),
        );
        let rows = rows_of(node);
        if !rows.is_empty() {
            let rule = (rect.y as f32 + 2.5) * ch;
            let _ = write!(
                out,
                r#"<line x1="{x:.1}" y1="{rule:.1}" x2="{:.1}" y2="{rule:.1}" stroke="{}" stroke-opacity="0.5" stroke-width="1"/>"#,
                x + w,
                hex(tint),
            );
            for (n, row) in rows.iter().enumerate() {
                let _ = write!(
                    out,
                    r#"<text x="{:.1}" y="{:.1}" font-family="{MONO}" font-size="{:.1}" fill="{}">{}</text>"#,
                    (rect.x as f32 + 2.0) * cw,
                    (rect.y as f32 + 3.0 + n as f32) * ch + ch * 0.68,
                    ch * 0.68,
                    hex(quiet),
                    escape(row),
                );
            }
        }
    }

    out.push_str("</svg>");
    out
}

/// A tile inside the borders that it shares with the tiles beside it.
fn tile(rect: &Rect, (cw, ch): (f32, f32), fill: &str, stroke: &str, weight: f32) -> String {
    let gap = ch * 0.05;
    format!(
        r#"<rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="{:.1}" fill="{fill}" stroke="{stroke}" stroke-width="{weight:.2}"/>"#,
        (rect.x as f32 + 0.5) * cw + gap,
        (rect.y as f32 + 0.5) * ch + gap,
        (rect.w as f32 - 1.0) * cw - 2.0 * gap,
        (rect.h as f32 - 1.0) * ch - 2.0 * gap,
        ch * 0.15,
    )
}

/// One mark of a chart, as the character renderer places it.
fn draw_mark(
    out: &mut String,
    spec: &Spec,
    mark: &Mark,
    selected: usize,
    (cw, ch): (f32, f32),
    background: Rgb,
    ink: Rgb,
) {
    let is_selected = mark.node == Some(selected);
    let color = hex(match ink_color(mark, Some(selected)) {
        None => ink,
        Some(color) if is_dark(background) => color,
        Some(color) => mix(color, ink, 0.25),
    });
    // The middle of a cell.
    let point = |(x, y): (i32, i32)| ((x as f32 + 0.5) * cw, (y as f32 + 0.5) * ch);
    let thin = ch * if is_selected { 0.12 } else { 0.07 };
    // Words on a line of the drawing hide it; those in a box have no need to.
    let text = |out: &mut String, x: f32, y: f32, hold: Hold, back: Rgb, is_bold: bool, words: &str| {
        let anchor = match hold {
            Hold::Start => "start",
            Hold::Middle => "middle",
            Hold::End => "end",
        };
        let weight = if is_bold { "bold" } else { "normal" };
        let _ = write!(
            out,
            r#"<text x="{x:.1}" y="{:.1}" font-family="{SANS}" font-size="{:.1}" font-weight="{weight}" text-anchor="{anchor}" fill="{color}" stroke="{}" stroke-width="{:.1}" paint-order="stroke">{}</text>"#,
            y + ch * 0.24,
            ch * 0.68,
            hex(back),
            if back == background { ch * 0.25 } else { 0.0 },
            escape(words),
        );
    };
    let _ = match &mark.shape {
        Shape::Text { at, text: words, is_bold, hold } => {
            // Letters here are narrower than a cell.
            let share = match hold {
                Hold::Start => 0.0,
                Hold::Middle => 0.5,
                Hold::End => 1.0,
            };
            let x = (at.0 as f32 + words.width() as f32 * share) * cw;
            text(out, x, (at.1 as f32 + 0.5) * ch, *hold, background, *is_bold || is_selected, words.trim());
            Ok(())
        }
        Shape::Line { from, to, stroke } => {
            let ((x1, y1), (x2, y2)) = (point(*from), point(*to));
            let dashes = match stroke {
                Stroke::Dotted => format!(r#" stroke-dasharray="{:.1} {:.1}""#, ch * 0.2, ch * 0.2),
                _ => String::new(),
            };
            let weight = if *stroke == Stroke::Thick { thin * 4.0 } else { thin };
            write!(
                out,
                r#"<line x1="{x1:.1}" y1="{y1:.1}" x2="{x2:.1}" y2="{y2:.1}" stroke="{color}" stroke-width="{weight:.2}" stroke-linecap="round"{dashes}/>"#
            )
        }
        Shape::Head { at, way, tip } => {
            let (x, y) = point(*at);
            let (dx, dy) = match way {
                Heading::Left => (-1.0, 0.0),
                Heading::Right => (1.0, 0.0),
                Heading::Up => (0.0, -1.0),
                Heading::Down => (0.0, 1.0),
            };
            let size = ch * 0.25;
            // The tip touches the line in the next cell, and the wings trail.
            let (tx, ty) = (x + dx * cw * 0.8, y + dy * ch * 0.5);
            let (bx, by) = (tx - dx * size * 1.6, ty - dy * size * 1.6);
            let wings = [(bx + dy * size, by + dx * size), (bx - dy * size, by - dx * size)];
            match tip {
                Tip::Cross => write!(
                    out,
                    r#"<path d="M{:.1} {:.1}L{:.1} {:.1}M{:.1} {:.1}L{:.1} {:.1}" stroke="{color}" stroke-width="{:.2}"/>"#,
                    x - size, y - size, x + size, y + size, x - size, y + size, x + size, y - size, thin * 1.5,
                ),
                Tip::Open => write!(
                    out,
                    r#"<path d="M{:.1} {:.1}L{tx:.1} {ty:.1}L{:.1} {:.1}" fill="none" stroke="{color}" stroke-width="{:.2}"/>"#,
                    wings[0].0, wings[0].1, wings[1].0, wings[1].1, thin * 1.3,
                ),
                Tip::Arrow => write!(
                    out,
                    r#"<polygon points="{tx:.1},{ty:.1} {:.1},{:.1} {:.1},{:.1}" fill="{color}"/>"#,
                    wings[0].0, wings[0].1, wings[1].0, wings[1].1,
                ),
            }
        }
        Shape::Card { rect, lines } => {
            let tint = kind_color(mark.node.and_then(|node| spec.nodes[node].kind.as_deref()));
            let _ = write!(
                out,
                r#"<rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="{:.1}" fill="{}" stroke="{}" stroke-width="{thin:.2}"/>"#,
                (rect.x as f32 + 0.5) * cw,
                (rect.y as f32 + 0.3) * ch,
                (rect.w as f32 - 1.0) * cw,
                (rect.h as f32 - 0.6) * ch,
                ch * 0.4,
                hex(mix(background, tint, if is_selected { 0.26 } else { 0.15 })),
                hex(if is_selected { ACCENT } else { tint }),
            );
            let fill = mix(background, tint, 0.15);
            for (n, line) in lines.iter().enumerate() {
                let x = (rect.x as f32 + rect.w as f32 / 2.0) * cw;
                text(out, x, (rect.y as f32 + 1.5 + n as f32) * ch, Hold::Middle, fill, true, line);
            }
            Ok(())
        }
        Shape::Tile { rect, lines } => {
            let tint = ink_color(mark, Some(selected)).unwrap_or(ink);
            let fill = mix(background, tint, if is_selected { 0.3 } else { 0.18 });
            out.push_str(&tile(rect, (cw, ch), &hex(fill), &hex(mix(background, tint, 0.55)), ch * 0.05));
            for (n, line) in lines.iter().enumerate() {
                let y = (rect.y as f32 + 1.5 + n as f32) * ch;
                text(out, (rect.x as f32 + 1.6) * cw, y, Hold::Start, fill, n == 0, line);
            }
            Ok(())
        }
        Shape::Bar { x, y, length } => write!(
            out,
            r#"<rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="{:.1}" fill="{color}"/>"#,
            *x as f32 * cw,
            (*y as f32 + 0.12) * ch,
            length.max(0.1) * cw,
            ch * 0.76,
            ch * 0.1,
        ),
        // The axis runs through the middle of the row below the base.
        Shape::Column { x, width, base, tip } => write!(
            out,
            r#"<rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" fill="{color}"/>"#,
            (*x as f32 + 0.08) * cw,
            tip.min(*base as f32) * ch,
            (*width as f32 - 0.16) * cw,
            ((*base as f32 - tip).abs() + if *tip < *base as f32 { 0.5 } else { 0.0 }) * ch,
        ),
        Shape::Plot { points } => {
            let place = |&(x, y): &(i32, f32)| ((x as f32 + 0.5) * cw, y * ch);
            let path: Vec<String> =
                points.iter().map(place).map(|(x, y)| format!("{x:.1},{y:.1}")).collect();
            let _ = write!(
                out,
                r#"<polyline points="{}" fill="none" stroke="{color}" stroke-width="{:.2}" stroke-linejoin="round"/>"#,
                path.join(" "),
                ch * 0.13,
            );
            for (x, y) in points.iter().map(place) {
                let _ = write!(out, r#"<circle cx="{x:.1}" cy="{y:.1}" r="{:.1}" fill="{color}"/>"#, ch * 0.2);
            }
            Ok(())
        }
        Shape::Dot { at, shape } => {
            let ((x, y), size) = (point(*at), ch * 0.32);
            match shape {
                DotShape::Round => {
                    write!(out, r#"<circle cx="{x:.1}" cy="{y:.1}" r="{size:.1}" fill="{color}"/>"#)
                }
                DotShape::Ring => write!(
                    out,
                    r#"<circle cx="{x:.1}" cy="{y:.1}" r="{size:.1}" fill="{}" stroke="{color}" stroke-width="{:.1}"/>"#,
                    hex(background),
                    size * 0.6,
                ),
                DotShape::Square => write!(
                    out,
                    r#"<rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" fill="{color}"/>"#,
                    x - size,
                    y - size,
                    size * 2.0,
                    size * 2.0,
                ),
                DotShape::Diamond => write!(
                    out,
                    r#"<path d="M{:.1} {y:.1}L{x:.1} {:.1}L{:.1} {y:.1}L{x:.1} {:.1}Z" fill="{color}"/>"#,
                    x - size * 1.2, y - size * 1.2, x + size * 1.2, y + size * 1.2,
                ),
                DotShape::Cross => write!(
                    out,
                    r#"<path d="M{:.1} {:.1}L{:.1} {:.1}M{:.1} {:.1}L{:.1} {:.1}" stroke="{color}" stroke-width="{:.1}"/>"#,
                    x - size, y - size, x + size, y + size, x - size, y + size, x + size, y - size, size * 0.6,
                ),
            }
        }
    };
}

/// The scale and offset that fit the diagram in the view, the selected node
/// kept in sight when the diagram is larger than the view.
fn frame(layout: &Layout, selected: usize, view: &View) -> (f32, f32, f32) {
    let (world_w, world_h) = (
        layout.width as f32 * view.cell.0,
        layout.height as f32 * view.cell.1,
    );
    let fit = (view.width as f32 / world_w).min(view.height as f32 / world_h);
    let scale = fit.clamp(0.6, 1.3) * view.zoom;
    let (cx, cy) = layout.nodes[selected].center();
    let offset = |room: f32, world: f32, focus: f32| {
        if world * scale <= room {
            (room - world * scale) / 2.0
        } else {
            (room / 2.0 - focus * scale).clamp(room - world * scale, 0.0)
        }
    };
    (
        scale,
        offset(view.width as f32, world_w, cx * view.cell.0),
        offset(view.height as f32, world_h, cy * view.cell.1),
    )
}

impl Painter {
    pub fn new() -> Self {
        Painter { fonts: usvg::FontdbResolver::system() }
    }

    pub fn paint(&self, spec: &Spec, layout: &Layout, selected: usize, view: &View) -> Result<RgbaImage> {
        let source = svg(spec, layout, selected, view.cell, view.background);
        let resolvers = usvg::Resolvers { font: &self.fonts, ..usvg::Resolvers::default() };
        let tree = usvg::Tree::from_str(&source, &usvg::Options::default(), &resolvers)?;
        let mut pixmap = tiny_skia::Pixmap::new(view.width.max(1), view.height.max(1))
            .ok_or_else(|| anyhow!("the picture has no size"))?;
        let (r, g, b) = view.background;
        pixmap.fill(tiny_skia::Color::from_rgba8(r, g, b, 255));
        let (scale, left, top) = frame(layout, selected, view);
        let transform = tiny_skia::Transform::from_scale(scale, scale).post_translate(left, top);
        resvg::render(&tree, transform, &mut pixmap.as_mut());
        // The background is opaque, so premultiplied and straight alpha agree.
        RgbaImage::from_raw(pixmap.width(), pixmap.height(), pixmap.take())
            .ok_or_else(|| anyhow!("the picture's pixels do not match its size"))
    }
}
