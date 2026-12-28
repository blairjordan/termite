//! State diagrams, read as nodes, links and groups.

use crate::mermaid::{split_word, words};
use crate::spec::{Direction, Edge, Group, Node, Spec};
use anyhow::{bail, Context, Result};
use std::collections::HashMap;

#[derive(Default)]
pub struct Reader {
    spec: Spec,
    index: HashMap<String, usize>,
    /// The composite states the reader is inside.
    open: Vec<String>,
    /// The state a note of several lines is about, and its text.
    note: Option<(String, Vec<String>)>,
    /// What notes say, which are shown in the detail panel.
    notes: Vec<(String, String)>,
}

impl Reader {
    pub fn new(rest: &str) -> Result<Self> {
        let mut reader = Reader::default();
        super::Reader::line(&mut reader, rest)?;
        Ok(reader)
    }

    fn state(&mut self, id: &str) -> usize {
        let at = *self.index.entry(id.to_string()).or_insert_with(|| {
            self.spec.nodes.push(Node { id: id.to_string(), ..Node::default() });
            self.spec.nodes.len() - 1
        });
        if let Some(group) = self.open.last() {
            self.spec.nodes[at].group.get_or_insert_with(|| group.clone());
        }
        at
    }

    /// One end of a transition. `[*]` is a start or an end of its own in each
    /// composite state.
    fn end(&mut self, text: &str, is_from: bool) -> Result<String> {
        let (id, class) = text.trim().split_once(":::").unwrap_or((text.trim(), ""));
        if id.is_empty() {
            bail!("a transition goes from a state to a state");
        }
        if id == "[*]" {
            let (name, sign) = if is_from { ("start", "●") } else { ("end", "◉") };
            let id = self.open.last().map_or(name.to_string(), |group| format!("{name} of {group}"));
            let at = self.state(&id);
            self.spec.nodes[at].label = Some(sign.to_string());
            return Ok(id);
        }
        let at = self.state(id);
        if !class.is_empty() {
            self.spec.nodes[at].kind = Some(class.to_string());
        }
        Ok(id.to_string())
    }

    fn declare(&mut self, text: &str) -> Result<()> {
        let (text, is_open) = match text.strip_suffix('{') {
            Some(text) => (text.trim(), true),
            None => (text, false),
        };
        // `"A long name" as id`, `id <<choice>>`, or an id alone.
        let (id, label) = match text.strip_prefix('"').and_then(|rest| rest.split_once('"')) {
            Some((label, rest)) => {
                let id = rest.trim().strip_prefix("as ").context("a state is `state \"name\" as id`")?;
                (id.trim(), Some(words(label)))
            }
            None => (text, None),
        };
        let (id, sort) = split_word(id);
        if id.is_empty() {
            bail!("a state has no id");
        }
        if is_open {
            if !self.spec.groups.iter().any(|group| group.id == id) {
                let parent = self.open.last().cloned();
                self.spec.groups.push(Group { id: id.to_string(), label, parent, detail: None });
            }
            self.open.push(id.to_string());
            return Ok(());
        }
        let at = self.state(id);
        let node = &mut self.spec.nodes[at];
        node.label = label.or(node.label.take());
        match sort.trim_start_matches("<<").trim_end_matches(">>") {
            "choice" => {
                node.kind = Some("decision".to_string());
                node.label.get_or_insert_with(|| "?".to_string());
            }
            sort @ ("fork" | "join") => {
                node.kind = Some(sort.to_string());
                node.label.get_or_insert_with(|| "━━━━━".to_string());
            }
            _ => {}
        }
        Ok(())
    }
}

impl super::Reader for Reader {
    fn line(&mut self, line: &str) -> Result<()> {
        if let Some((id, mut text)) = self.note.take() {
            if line == "end note" {
                self.notes.push((id, text.join(" ")));
            } else {
                text.push(words(line));
                self.note = Some((id, text));
            }
            return Ok(());
        }
        let line = line.trim_end_matches(';');
        if let Some((from, rest)) = line.split_once("-->") {
            // A class is three colons, and a label comes after one.
            let to_end = rest.replace(":::", "\u{1}\u{1}\u{1}").find(':').unwrap_or(rest.len());
            let (to, label) = rest.split_at(to_end);
            let (from, to) = (self.end(from, true)?, self.end(to, false)?);
            let label = Some(words(label.trim_start_matches(':'))).filter(|label| !label.is_empty());
            self.spec.edges.push(Edge { from, to, label, ..Edge::default() });
            return Ok(());
        }
        let (word, rest) = split_word(line);
        match word {
            // Two dashes part what runs at once, and the group holds both.
            "" | "--" | "classDef" | "style" | "hide" | "scale" | "accTitle:" | "accDescr:" => {}
            "}" => {
                self.open.pop().context("a `}` closes nothing")?;
            }
            "state" => self.declare(rest)?,
            "direction" => {
                let direction = match rest {
                    "LR" | "RL" => Direction::LeftRight,
                    "TB" | "TD" | "BT" => Direction::TopBottom,
                    _ => bail!("\"{rest}\" is not a direction"),
                };
                if self.open.is_empty() {
                    self.spec.direction = direction;
                }
            }
            "note" => {
                let (_, rest) = rest.split_once(" of ").context("a note is `note right of state`")?;
                match rest.split_once(':') {
                    Some((id, text)) => self.notes.push((id.trim().to_string(), words(text))),
                    None => self.note = Some((rest.trim().to_string(), Vec::new())),
                }
            }
            "class" => {
                let (ids, class) = split_word(rest);
                for id in ids.split(',') {
                    let at = self.state(id.trim());
                    self.spec.nodes[at].kind = Some(class.trim().to_string());
                }
            }
            _ => match line.split_once(':').filter(|(_, rest)| !rest.starts_with("::")) {
                Some((id, text)) => {
                    // The first description is the name, and more are its rows.
                    let at = self.state(id.trim());
                    let node = &mut self.spec.nodes[at];
                    match node.label {
                        None => node.label = Some(words(text)),
                        Some(_) => node.rows.push(words(text)),
                    }
                }
                None if rest.is_empty() => {
                    self.end(word, true)?;
                }
                None => bail!("\"{line}\" is not a line of a state diagram"),
            },
        }
        Ok(())
    }

    fn finish(mut self: Box<Self>, spec: &mut Spec) -> Result<()> {
        if let Some(group) = self.open.last() {
            bail!("the state \"{group}\" is not closed with `}}`");
        }
        for (id, text) in self.notes {
            let node = self.index.get(&id).map(|&at| &mut self.spec.nodes[at].detail);
            let group = self.spec.groups.iter_mut().find(|group| group.id == id);
            let detail = group.map(|group| &mut group.detail).or(node);
            let detail = detail.with_context(|| format!("a note is about \"{id}\", which is no state"))?;
            *detail = Some(detail.take().map_or(text.clone(), |before| format!("{before}\n{text}")));
        }
        self.spec.title = spec.title.take();
        *spec = self.spec;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::charts::tests::read;
    use crate::spec::Spec;

    #[test]
    fn each_composite_state_has_a_start_of_its_own() {
        let spec = read("stateDiagram-v2\n[*] --> Idle\nIdle --> Work : begin\nstate Work {\n[*] --> Read\nRead --> [*]\n}\nWork --> [*]");
        let ids: Vec<&str> = spec.nodes.iter().map(|node| node.id.as_str()).collect();
        assert_eq!(ids, ["start", "Idle", "start of Work", "Read", "end of Work", "end"]);
        assert_eq!(spec.nodes[3].group.as_deref(), Some("Work"));
        assert_eq!((spec.edges[1].to.as_str(), spec.edges[1].label.as_deref()), ("Work", Some("begin")));
    }

    #[test]
    fn names_choices_and_notes_are_read() {
        let spec = read("stateDiagram-v2\nstate \"Waiting for work\" as w\nstate c <<choice>>\nw --> c\nc --> done:::good : if ready\ndone : All done\nnote right of w : Up to an hour.\nnote left of c\nLooks at\nthe queue\nend note");
        assert_eq!((spec.nodes[0].label(), spec.nodes[0].detail.as_deref()), ("Waiting for work", Some("Up to an hour.")));
        assert_eq!((spec.nodes[1].kind.as_deref(), spec.nodes[1].detail.as_deref()), (Some("decision"), Some("Looks at the queue")));
        assert_eq!((spec.nodes[2].label(), spec.nodes[2].kind.as_deref()), ("All done", Some("good")));
        assert_eq!(spec.edges[1].label.as_deref(), Some("if ready"));
    }

    #[test]
    fn what_is_wrong_is_refused() {
        for text in ["stateDiagram-v2\nstate A {\nB", "stateDiagram-v2\n}", "stateDiagram-v2\na -->", "stateDiagram-v2\na\nnote right of b : x", "stateDiagram-v2\nwhat is this"] {
            assert!(Spec::parse(text).is_err(), "{text}");
        }
    }
}
