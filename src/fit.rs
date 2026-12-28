//! A diagram drawn to fit a given room: whole where it fits, then with less in
//! each box, and as a list of links where no drawing fits.

use crate::layout::{self, clip, Layout, Room};
use crate::spec::{Direction, Spec};
use crate::text::{self, Run};
use crate::theme::{kind_color, ACCENT, EDGE, MUTED};
use unicode_width::UnicodeWidthStr;

/// How many lines a box's label may be broken into.
const LABEL_LINES: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Form {
    /// Everything the diagram holds, though it may run the other way.
    Full,
    /// Rows are left out, and labels are wrapped or cut.
    Compact,
    /// No boxes: each node, and the nodes it points to.
    List,
}

#[derive(Debug)]
pub struct Drawing {
    pub form: Form,
    pub lines: Vec<Vec<Run>>,
}

/// `text` broken at spaces into at most `LABEL_LINES` lines of `width`
/// columns, the last one cut where the text goes on.
fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        match lines.last_mut() {
            Some(line) if line.width() + 1 + word.width() <= width => {
                line.push(' ');
                line.push_str(word);
            }
            _ => lines.push(word.to_string()),
        }
    }
    if lines.len() > LABEL_LINES {
        let rest = lines.split_off(LABEL_LINES - 1).join(" ");
        lines.push(rest);
    }
    lines.iter().map(|line| clip(line, width)).collect()
}

/// The diagram with its labels in `width` columns, and its rows left out or
/// cut to the same width.
fn reduced(spec: &Spec, width: usize, has_rows: bool, edge_label: Option<usize>) -> Spec {
    let mut spec = spec.clone();
    for node in &mut spec.nodes {
        node.lines = wrap(node.label(), width);
        if !has_rows {
            node.rows.clear();
        }
        for row in &mut node.rows {
            *row = clip(row, width);
        }
        // The kind is on the border, and may not make the box wider.
        node.kind_width = Some(width.saturating_sub(2));
    }
    for edge in &mut spec.edges {
        edge.label = edge.label.take().and_then(|label| Some(clip(&label, edge_label?)));
        if edge_label.is_none() {
            // Without its counts an edge still has the ends it was drawn with.
            edge.arrow = Some(edge.arrow());
            edge.from_count = None;
            edge.to_count = None;
        }
    }
    spec
}

fn turned(spec: &Spec) -> Spec {
    let direction = match spec.direction {
        Direction::TopBottom => Direction::LeftRight,
        Direction::LeftRight => Direction::TopBottom,
        Direction::BottomTop => Direction::RightLeft,
        Direction::RightLeft => Direction::BottomTop,
    };
    Spec { direction, ..spec.clone() }
}

/// The nodes in their order, each with the nodes it points to beneath it. One
/// that only is pointed to is named there, and has no line of its own.
fn list(spec: &Spec, selected: Option<usize>, width: usize) -> Vec<Vec<Run>> {
    let run = |text: String, color, is_bold| Run { text, color, is_bold };
    let mut lines = Vec::new();
    for (i, node) in spec.nodes.iter().enumerate() {
        if spec.chart.is_some() {
            // A step or a value, with the first thing its panel says.
            let is_selected = selected == Some(i);
            let label = clip(node.label(), width.saturating_sub(2));
            let room = width.saturating_sub(label.width() + 4);
            let detail = node.detail.as_deref().and_then(|detail| detail.lines().next());
            let mut line = vec![
                run("● ".into(), Some(kind_color(node.kind.as_deref())), false),
                run(label, is_selected.then_some(ACCENT), true),
            ];
            if let Some(detail) = detail.filter(|_| room > 3) {
                line.push(run(format!("  {}", clip(detail, room)), Some(MUTED), false));
            }
            lines.push(line);
            continue;
        }
        let edges: Vec<_> = spec.edges.iter().filter(|edge| edge.from == node.id).collect();
        if edges.is_empty() && spec.edges.iter().any(|edge| edge.to == node.id) {
            continue;
        }
        let tint = kind_color(node.kind.as_deref());
        let is_selected = selected == Some(i);
        lines.push(vec![
            run("● ".into(), Some(tint), false),
            run(
                clip(node.label(), width.saturating_sub(2)),
                is_selected.then_some(ACCENT),
                true,
            ),
        ]);
        for (n, edge) in edges.iter().enumerate() {
            let branch = if n + 1 == edges.len() { "  ╰▶ " } else { "  ├▶ " };
            let target = clip(spec.name_of(&edge.to), width.saturating_sub(5));
            let room = width.saturating_sub(5 + target.width() + 2);
            let mut line = vec![run(branch.into(), Some(EDGE), false), run(target, None, false)];
            let words: Vec<String> = edge.label.iter().cloned().chain(edge.counts()).collect();
            if !words.is_empty() && room > 3 {
                line.push(run(format!("  {}", clip(&words.join("  "), room)), Some(MUTED), false));
            }
            lines.push(line);
        }
    }
    lines
}

/// A way to draw the diagram, and the layout that way gives it.
pub struct Fitted {
    pub form: Form,
    pub spec: Spec,
    pub layout: Layout,
}

/// The ways to draw a diagram in `width` columns, the fullest first.
fn ways(spec: &Spec, width: usize) -> impl Iterator<Item = Fitted> + '_ {
    let columns = i32::try_from(width).unwrap_or(i32::MAX / 4);
    let whole = |is_tight| Room { is_tight, ..Room::default() };
    // Wide ranks are broken over several: more of them the less there is room.
    let broken = move |share: i32| Room {
        is_tight: true,
        width: Some(columns / 4 * share),
        title: None,
    };
    let is_down = spec.direction.is_upright();
    // Only a diagram that runs down has ranks that can be broken.
    let down = move |spec: Spec| if is_down { spec } else { turned(&spec) };
    type Way<'a> = (Form, Box<dyn Fn() -> Spec + 'a>, Room);
    let mut ways: Vec<Way> = vec![
        (Form::Full, Box::new(|| spec.clone()), whole(false)),
        (Form::Full, Box::new(|| turned(spec)), whole(false)),
        (Form::Full, Box::new(|| spec.clone()), whole(true)),
        (Form::Full, Box::new(|| turned(spec)), whole(true)),
    ];
    if spec.chart.is_some() {
        // A chart finds its own way to fit.
        ways.truncate(1);
        let own = Room { width: Some(columns), ..Room::default() };
        ways.push((Form::Compact, Box::new(|| spec.clone()), own));
    }
    let is_chart = spec.chart.is_some();
    for share in [4, 3, 2].into_iter().filter(|_| !is_chart) {
        ways.push((Form::Full, Box::new(move || down(spec.clone())), broken(share)));
    }
    let smaller = [(24, true, Some(14)), (18, true, Some(12)), (14, false, Some(10)), (10, false, Some(8)), (8, false, None)];
    for (label, has_rows, edge_label) in smaller.into_iter().filter(|_| !is_chart) {
        let small = move || reduced(spec, label, has_rows, edge_label);
        let title = Some(label as i32);
        let tight = Room { title, ..whole(true) };
        ways.push((Form::Compact, Box::new(small), tight));
        ways.push((Form::Compact, Box::new(move || turned(&small())), tight));
        for share in [4, 3, 2, 0] {
            ways.push((Form::Compact, Box::new(move || down(small())), Room { title, ..broken(share) }));
        }
    }
    ways.into_iter().filter_map(move |(form, spec, room)| {
        let spec = spec();
        let layout = layout::compute_in(&spec, room);
        (layout.width as usize <= width).then_some(Fitted { form, spec, layout })
    })
}

/// The fullest drawing of the diagram within `width` columns and `height` rows.
///
/// `width` is never passed, as a line that is too long is broken up. `height`
/// may be, by half: a page scrolls, and a picture says more than a list.
pub fn fit(spec: &Spec, selected: Option<usize>, width: usize, height: usize) -> Drawing {
    let mut shortest: Option<Drawing> = None;
    for Fitted { form, spec, layout } in ways(spec, width) {
        let lines = text::draw(&spec, &layout, selected).to_runs();
        if lines.len() <= height {
            return Drawing { form, lines };
        }
        if shortest.as_ref().is_none_or(|least| lines.len() < least.lines.len()) {
            shortest = Some(Drawing { form, lines });
        }
    }
    shortest
        .filter(|drawing| drawing.lines.len() <= height.saturating_add(height / 2))
        .unwrap_or_else(|| Drawing { form: Form::List, lines: list(spec, selected, width) })
}

/// The fullest layout no wider than `width`, for a view that scrolls down.
pub fn fit_width(spec: &Spec, width: usize) -> Option<Fitted> {
    ways(spec, width).next()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn services() -> Spec {
        Spec::parse(include_str!("../examples/services.json")).unwrap()
    }

    fn chain(count: usize) -> Spec {
        let nodes: Vec<_> = (0..count)
            .map(|i| serde_json::json!({ "id": i.to_string(), "label": format!("Step number {i} of the chain") }))
            .collect();
        let edges: Vec<_> = (1..count)
            .map(|i| serde_json::json!({ "from": (i - 1).to_string(), "to": i.to_string() }))
            .collect();
        let spec = serde_json::json!({ "direction": "LR", "nodes": nodes, "edges": edges });
        Spec::parse(&spec.to_string()).unwrap()
    }

    fn words(drawing: &Drawing) -> Vec<String> {
        drawing
            .lines
            .iter()
            .map(|line| line.iter().map(|run| run.text.as_str()).collect())
            .collect()
    }

    #[test]
    fn no_line_is_wider_than_the_room() {
        for spec in [services(), chain(9)] {
            for width in [12, 20, 40, 60, 80, 120, 300] {
                for height in [5, 20, 200] {
                    for line in words(&fit(&spec, None, width, height)) {
                        assert!(line.width() <= width, "{width}: {line:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_diagram_with_room_is_drawn_whole() {
        let drawing = fit(&services(), None, 200, 200);
        assert_eq!(drawing.form, Form::Full);
        assert!(words(&drawing).join("\n").contains("total_cents int"));
    }

    #[test]
    fn a_wide_chain_turns_before_it_loses_anything() {
        let drawing = fit(&chain(5), None, 60, 200);
        assert_eq!(drawing.form, Form::Full);
        assert!(words(&drawing).join("\n").contains("Step number 4 of the chain"));
    }

    #[test]
    fn less_room_gives_a_compact_drawing_then_a_list() {
        let spec = services();
        let compact = fit(&spec, None, 60, 30);
        assert_eq!(compact.form, Form::Compact);
        assert!(!words(&compact).join("\n").contains("total_cents int"));

        let list = fit(&spec, None, 20, 30);
        assert_eq!(list.form, Form::List);
        assert!(words(&list).contains(&"● Web app".to_string()));
    }

    #[test]
    fn a_narrow_page_still_gets_a_picture() {
        let platform = Spec::parse(include_str!("../examples/platform.mmd")).unwrap();
        for (spec, width) in [(services(), 36), (platform, 40)] {
            let drawing = fit(&spec, None, width, 200);
            assert_ne!(drawing.form, Form::List, "{width}");
            let all = words(&drawing).join("\n");
            assert!(all.contains("API") && all.contains("gateway"));
        }
    }

    #[test]
    fn a_wide_rank_is_broken_over_several() {
        let ids = ["a", "b", "c", "d", "e", "f", "g", "h"];
        let text = format!("flowchart TD\nroot --> {}", ids.join(" & "));
        let drawing = fit(&Spec::parse(&text).unwrap(), None, 36, 200);
        assert_eq!(drawing.form, Form::Full);
        let all = words(&drawing).join("\n");
        assert!(ids.iter().all(|id| all.contains(&format!("│  {id}  │"))), "{all}");
    }

    #[test]
    fn a_long_label_wraps_and_is_cut_only_past_three_lines() {
        assert_eq!(wrap("Fix significance section", 14), ["Fix", "significance", "section"]);
        assert_eq!(wrap("one two three four five six", 5), ["one", "two", "thre…"]);
    }
}
