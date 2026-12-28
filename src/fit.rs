//! A diagram drawn to fit a given room: whole where it fits, then with less in
//! each box, and as a list of links where no drawing fits.

use crate::layout::{self, clip};
use crate::spec::{Direction, Spec};
use crate::text::{self, Run};
use crate::theme::{kind_color, ACCENT, EDGE, MUTED};
use unicode_width::UnicodeWidthStr;

/// How many lines a box's label may be broken into.
const LABEL_LINES: usize = 3;
const EDGE_LABEL: usize = 14;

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

/// The diagram with its rows left out and its labels in `width` columns.
fn reduced(spec: &Spec, width: usize, has_edge_labels: bool) -> Spec {
    let mut spec = spec.clone();
    for node in &mut spec.nodes {
        node.lines = wrap(node.label(), width);
        node.rows.clear();
    }
    for edge in &mut spec.edges {
        edge.label = edge
            .label
            .take()
            .filter(|_| has_edge_labels)
            .map(|label| clip(&label, EDGE_LABEL));
        if !has_edge_labels {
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
    };
    Spec { direction, ..spec.clone() }
}

/// The nodes in their order, each with the nodes it points to beneath it. One
/// that only is pointed to is named there, and has no line of its own.
fn list(spec: &Spec, selected: Option<usize>, width: usize) -> Vec<Vec<Run>> {
    let run = |text: String, color, is_bold| Run { text, color, is_bold };
    let mut lines = Vec::new();
    for (i, node) in spec.nodes.iter().enumerate() {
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
            let target = spec
                .index_of(&edge.to)
                .map_or(edge.to.as_str(), |to| spec.nodes[to].label());
            let target = clip(target, width.saturating_sub(5));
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

/// The fullest drawing of the diagram within `width` columns and `height` rows.
///
/// `width` is never passed, as a line that is too long is broken up. `height`
/// may be, by half: a page scrolls, and a picture says more than a list.
pub fn fit(spec: &Spec, selected: Option<usize>, width: usize, height: usize) -> Drawing {
    let candidates = [
        (Form::Full, spec.clone()),
        (Form::Full, turned(spec)),
        (Form::Compact, reduced(spec, 24, true)),
        (Form::Compact, turned(&reduced(spec, 24, true))),
        (Form::Compact, reduced(spec, 14, false)),
        (Form::Compact, turned(&reduced(spec, 14, false))),
    ];
    let mut shortest: Option<Drawing> = None;
    for (form, spec) in candidates {
        let layout = layout::compute(&spec);
        if layout.width as usize > width {
            continue;
        }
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
    fn a_long_label_wraps_and_is_cut_only_past_three_lines() {
        assert_eq!(wrap("Fix significance section", 14), ["Fix", "significance", "section"]);
        assert_eq!(wrap("one two three four five six", 5), ["one", "two", "thre…"]);
    }
}
