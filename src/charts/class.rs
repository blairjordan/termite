//! Class diagrams, read as nodes with rows, links and groups.

use crate::mermaid::{split_word, words};
use crate::spec::{Arrow, Direction, Edge, Group, Head, Node, Spec, Stroke};
use anyhow::{bail, Context, Result};
use std::collections::HashMap;

#[derive(Default)]
pub struct Reader {
    spec: Spec,
    index: HashMap<String, usize>,
    /// The namespace, and the class, whose `{ }` the reader is inside.
    namespace: Option<String>,
    class: Option<usize>,
    notes: Vec<(String, String)>,
}

/// What a relation has at an end, as it is written on the left and the right.
const ENDS: [(&str, &str, Head); 5] = [
    ("<|", "|>", Head::Triangle),
    ("*", "*", Head::Diamond),
    ("o", "o", Head::OpenDiamond),
    ("<", ">", Head::Arrow),
    ("()", "()", Head::Arrow),
];

struct Relation {
    /// Where it stands in the line.
    start: usize,
    end: usize,
    left: Option<Head>,
    right: Option<Head>,
    stroke: Stroke,
}

/// The relation in a line, such as `<|--`, outside any quotes.
fn relation(line: &str) -> Option<Relation> {
    let mut is_quoted = false;
    let at = line.char_indices().find_map(|(at, c)| {
        is_quoted ^= c == '"';
        let is_line = line[at..].starts_with("--") || line[at..].starts_with("..");
        (!is_quoted && is_line).then_some(at)
    })?;
    let (before, after) = (&line[..at], &line[at + 2..]);
    let left = ENDS.iter().find(|(sign, _, _)| {
        // The letter `o` is an end only where it is not the end of a name.
        before.strip_suffix(sign).is_some_and(|rest| *sign != "o" || rest.is_empty() || rest.ends_with([' ', '"']))
    });
    let right = ENDS.iter().find(|(_, sign, _)| {
        after.strip_prefix(sign).is_some_and(|rest| *sign != "o" || rest.starts_with([' ', '"']))
    });
    Some(Relation {
        start: at - left.map_or(0, |end| end.0.len()),
        end: at + 2 + right.map_or(0, |end| end.1.len()),
        left: left.map(|end| end.2),
        right: right.map(|end| end.2),
        stroke: if line[at..].starts_with("..") { Stroke::Dotted } else { Stroke::Solid },
    })
}

/// `List~int~` as `List<int>`.
fn generic(text: &str) -> String {
    let mut out = String::new();
    let mut depth = 0;
    let mut rest = text.chars().peekable();
    while let Some(c) = rest.next() {
        if c != '~' {
            out.push(c);
            continue;
        }
        let is_opening = rest.peek().is_some_and(|next| next.is_alphanumeric())
            && (depth == 0 || out.ends_with(|c: char| c.is_alphanumeric()) && text.matches('~').count() > 2);
        // A tilde before the first name is a member's visibility.
        if out.is_empty() {
            out.push('~');
        } else if is_opening {
            depth += 1;
            out.push('<');
        } else {
            depth -= 1;
            out.push('>');
        }
    }
    out
}

impl Reader {
    pub fn new(rest: &str) -> Result<Self> {
        let mut reader = Reader::default();
        super::Reader::line(&mut reader, rest)?;
        Ok(reader)
    }

    /// The class named at the start of the text, and what follows it.
    fn class<'a>(&mut self, text: &'a str) -> Result<(usize, &'a str)> {
        let text = text.trim();
        let (id, rest) = match text.strip_prefix('`') {
            Some(quoted) => quoted.split_once('`').context("a backtick is not closed")?,
            None => {
                let is_part = |c: char| c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | '~');
                text.split_at(text.find(|c| !is_part(c)).unwrap_or(text.len()))
            }
        };
        // `List~int~` and `List` are one class.
        let (name, _) = id.split_once('~').unwrap_or((id, ""));
        if name.is_empty() {
            bail!("expected a class and found \"{text}\"");
        }
        let at = *self.index.entry(name.to_string()).or_insert_with(|| {
            self.spec.nodes.push(Node { id: name.to_string(), ..Node::default() });
            self.spec.nodes.len() - 1
        });
        let node = &mut self.spec.nodes[at];
        if id.contains('~') {
            node.label = Some(generic(id));
        }
        if let Some(group) = &self.namespace {
            node.group.get_or_insert_with(|| group.clone());
        }
        let mut rest = rest.trim_start();
        if let Some((label, after)) = rest.strip_prefix('[').and_then(|rest| rest.split_once(']')) {
            node.label = Some(words(label));
            rest = after.trim_start();
        }
        if let Some(after) = rest.strip_prefix(":::") {
            let (class, after) = split_word(after);
            node.kind = Some(class.trim_end_matches('{').to_string());
            rest = after;
        }
        Ok((at, rest))
    }

    /// A member of a class, or an annotation such as `<<interface>>`.
    fn member(&mut self, class: usize, text: &str) {
        let node = &mut self.spec.nodes[class];
        match text.strip_prefix("<<").and_then(|rest| rest.strip_suffix(">>")) {
            Some(kind) => node.kind = Some(kind.trim().to_lowercase()),
            None if text.is_empty() => {}
            // Mermaid marks what is static or abstract with a last `$` or `*`.
            None => node.rows.push(generic(text.trim_end_matches(['$', '*']).trim())),
        }
    }

    fn relate(&mut self, line: &str, found: Relation) -> Result<()> {
        // `"1"` beside a class says how many.
        let (left, from_count) = match line[..found.start].trim().strip_suffix('"') {
            Some(rest) => {
                let (name, count) = rest.rsplit_once('"').context("a quote is not closed")?;
                (name, Some(words(count)))
            }
            None => (&line[..found.start], None),
        };
        let right = line[found.end..].trim();
        let (right, to_count) = match right.strip_prefix('"') {
            Some(rest) => {
                let (count, name) = rest.split_once('"').context("a quote is not closed")?;
                (name, Some(words(count)))
            }
            None => (right, None),
        };
        let (from, rest) = self.class(left)?;
        if !rest.is_empty() {
            bail!("expected a relation and found \"{rest}\"");
        }
        let (to, rest) = self.class(right)?;
        let label = match rest.strip_prefix(':') {
            Some(label) => words(label),
            None if rest.is_empty() => String::new(),
            None => bail!("expected `: label` and found \"{rest}\""),
        };
        let arrow = match (found.left, found.right) {
            (None, None) => Arrow::None,
            (Some(_), None) => Arrow::Back,
            (None, Some(_)) => Arrow::Forward,
            (Some(_), Some(_)) => Arrow::Both,
        };
        self.spec.edges.push(Edge {
            from: self.spec.nodes[from].id.clone(),
            to: self.spec.nodes[to].id.clone(),
            label: Some(label).filter(|label| !label.is_empty()),
            from_count: from_count.filter(|count| !count.is_empty()),
            to_count: to_count.filter(|count| !count.is_empty()),
            arrow: Some(arrow),
            head: found.left.or(found.right).unwrap_or_default(),
            stroke: found.stroke,
        });
        Ok(())
    }
}

impl super::Reader for Reader {
    fn line(&mut self, line: &str) -> Result<()> {
        if let Some(class) = self.class {
            let (member, is_last) = match line.strip_suffix('}') {
                Some(member) => (member.trim(), true),
                None => (line, false),
            };
            self.member(class, member);
            if is_last {
                self.class = None;
            }
            return Ok(());
        }
        let line = line.trim_end_matches(';').trim_end();
        let (word, rest) = split_word(line);
        match word {
            "" | "classDef" | "style" | "click" | "link" | "callback" | "accTitle:" | "accDescr:" => {}
            "}" => {
                self.namespace.take().context("a `}` closes nothing")?;
            }
            "direction" => {
                self.spec.direction = match rest {
                    "LR" | "RL" => Direction::LeftRight,
                    "TB" | "TD" | "BT" => Direction::TopBottom,
                    _ => bail!("\"{rest}\" is not a direction"),
                };
            }
            "namespace" => {
                let id = rest.strip_suffix('{').context("a namespace opens with `{`")?.trim();
                if !self.spec.groups.iter().any(|group| group.id == id) {
                    self.spec.groups.push(Group { id: id.to_string(), ..Group::default() });
                }
                self.namespace = Some(id.to_string());
            }
            "note" => {
                // A note for no class has nowhere to be shown.
                if let Some(rest) = rest.strip_prefix("for ") {
                    let (id, text) = split_word(rest);
                    self.notes.push((id.to_string(), words(text)));
                }
            }
            "cssClass" => {
                let (ids, class) = split_word(rest);
                for id in ids.trim_matches('"').split(',') {
                    let (at, _) = self.class(id)?;
                    self.spec.nodes[at].kind = Some(class.to_string());
                }
            }
            "class" => {
                let (at, rest) = self.class(rest)?;
                if let Some(body) = rest.strip_prefix('{') {
                    match body.strip_suffix('}') {
                        Some(member) => self.member(at, member.trim()),
                        None => {
                            self.class = Some(at);
                            self.member(at, body.trim());
                        }
                    }
                }
            }
            _ if word.starts_with("<<") => {
                let (kind, id) = line.split_once(">>").context("a `<<` is not closed")?;
                let (at, _) = self.class(id)?;
                self.member(at, &format!("{kind}>>"));
            }
            _ => match relation(line.split(':').next().unwrap_or(line)) {
                Some(found) => self.relate(line, found)?,
                None => {
                    let (at, rest) = self.class(line)?;
                    let member = rest.strip_prefix(':').filter(|member| !member.trim().is_empty());
                    let member = member
                        .with_context(|| format!("\"{line}\" is not a line of a class diagram"))?;
                    self.member(at, member.trim());
                }
            },
        }
        Ok(())
    }

    fn finish(mut self: Box<Self>, spec: &mut Spec) -> Result<()> {
        if self.class.is_some() || self.namespace.is_some() {
            bail!("a `{{` is not closed");
        }
        for (id, text) in self.notes {
            let at = *self.index.get(&id).with_context(|| format!("a note is for \"{id}\", which is no class"))?;
            let detail = &mut self.spec.nodes[at].detail;
            *detail = Some(detail.take().map_or(text.clone(), |before| format!("{before}\n{text}")));
        }
        self.spec.title = spec.title.take();
        *spec = self.spec;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::generic;
    use crate::charts::tests::{drawn, read};
    use crate::spec::{Arrow, Head, Spec, Stroke};

    #[test]
    fn every_relation_has_its_ends_and_its_line() {
        let spec = read("classDiagram\nA <|-- B\nA *-- B\nA o-- B\nA --> B\nA -- B\nA ..> B\nA ..|> B\nFoo--o Bar\nA <--> B");
        let read: Vec<_> = spec.edges.iter().map(|edge| (edge.arrow(), edge.head, edge.stroke)).collect();
        let (solid, dotted) = (Stroke::Solid, Stroke::Dotted);
        assert_eq!(
            read,
            [
                (Arrow::Back, Head::Triangle, solid),
                (Arrow::Back, Head::Diamond, solid),
                (Arrow::Back, Head::OpenDiamond, solid),
                (Arrow::Forward, Head::Arrow, solid),
                (Arrow::None, Head::Arrow, solid),
                (Arrow::Forward, Head::Arrow, dotted),
                (Arrow::Forward, Head::Triangle, dotted),
                (Arrow::Forward, Head::OpenDiamond, solid),
                (Arrow::Both, Head::Arrow, solid),
            ]
        );
        assert_eq!(spec.nodes[2].id, "Foo");
    }

    #[test]
    fn members_counts_and_notes_are_read() {
        let spec = read("classDiagram\nclass Animal {\n<<interface>>\n+String name\n+eat(food) bool*\n}\nAnimal : -List~int~ ages\nAnimal \"1\" --> \"0..*\" Leg : stands on\nnote for Leg \"Four, mostly.\"\nnamespace Zoo {\nclass Cage[\"A cage\"]\n}");
        assert_eq!(spec.nodes[0].rows, ["+String name", "+eat(food) bool", "-List<int> ages"]);
        assert_eq!(spec.nodes[0].kind.as_deref(), Some("interface"));
        let edge = &spec.edges[0];
        assert_eq!((edge.counts().as_deref(), edge.label.as_deref()), (Some("1 to 0..*"), Some("stands on")));
        assert_eq!(spec.nodes[1].detail.as_deref(), Some("Four, mostly."));
        assert_eq!((spec.nodes[2].label(), spec.nodes[2].group.as_deref()), ("A cage", Some("Zoo")));
    }

    #[test]
    fn a_parent_stands_over_its_child_with_the_triangle_at_it() {
        let lines = drawn("classDiagram\nAnimal <|-- Dog", 60);
        let row = |text: &str| lines.iter().position(|line| line.contains(text)).unwrap();
        assert!(row("Animal") < row("△") && row("△") < row("Dog"));
    }

    #[test]
    fn generics_are_written_with_angle_brackets() {
        assert_eq!(generic("Map~K,V~"), "Map<K,V>");
        assert_eq!(generic("+List~int~ ids"), "+List<int> ids");
        assert_eq!(generic("~name"), "~name");
    }

    #[test]
    fn what_is_wrong_is_refused() {
        for text in ["classDiagram\nclass A {\n+x", "classDiagram\nhello", "classDiagram\nA -- ", "classDiagram\n}", "classDiagram\nnote for B \"x\""] {
            assert!(Spec::parse(text).is_err(), "{text}");
        }
    }
}
