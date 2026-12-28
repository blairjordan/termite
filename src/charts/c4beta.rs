//! C4 diagrams in the newer syntax, `c4-beta`, read as the older ones are.

use super::c4::lines;
use crate::mermaid::{split_word, words};
use crate::spec::{Arrow, Direction, Edge, Group, Node, Spec};
use anyhow::{bail, Context, Result};

#[derive(Default)]
pub struct Reader {
    spec: Spec,
    /// The elements whose `{ }` the reader is inside. Each has a group of its
    /// own, which gives way to the element where nothing is in it.
    open: Vec<Node>,
}

const KINDS: [(&str, &str); 7] = [
    ("person", "person"),
    ("softwareSystem", "system"),
    ("container", "container"),
    ("component", "component"),
    ("group", "group"),
    ("deploymentNode", "deployment node"),
    ("infrastructureNode", "infrastructure node"),
];

/// How a relation is written. One that another begins with comes after it.
const ARROWS: [(&str, Arrow); 4] =
    [("<-->", Arrow::Both), ("-->", Arrow::Forward), ("<--", Arrow::Back), ("---", Arrow::None)];

/// The text in quotes at the start, and what follows it.
fn quoted(text: &str) -> Result<Option<(String, &str)>> {
    let text = text.trim_start();
    let Some(quote) = text.chars().next().filter(|c| matches!(c, '"' | '\'')) else { return Ok(None) };
    let mut value = String::new();
    let mut is_escaped = false;
    for (at, c) in text.char_indices().skip(1) {
        match c {
            _ if is_escaped => {
                value.push(if c == 'n' { ' ' } else { c });
                is_escaped = false;
            }
            '\\' => is_escaped = true,
            _ if c == quote => return Ok(Some((words(&value), text[at + 1..].trim_start()))),
            _ => value.push(c),
        }
    }
    bail!("a quote is not closed in \"{text}\"")
}

/// The texts at the start that say anything, by their place.
fn texts(mut rest: &str) -> Result<(Vec<Option<String>>, &str)> {
    let mut texts = Vec::new();
    while let Some((text, after)) = quoted(rest)? {
        texts.push(Some(text).filter(|text| !text.is_empty()));
        rest = after;
    }
    texts.resize(texts.len().max(3), None);
    Ok((texts, rest.trim_start()))
}

/// The tags at the start, and what follows them.
fn tags(mut rest: &str) -> (Vec<&str>, &str) {
    let mut tags = Vec::new();
    while let Some(tag) = rest.strip_prefix(":::") {
        let end = tag.find(|c: char| !c.is_alphanumeric() && c != '_' && c != '-').unwrap_or(tag.len());
        tags.push(&tag[..end]);
        rest = tag[end..].trim_start();
    }
    (tags, rest)
}

impl Reader {
    pub fn new(rest: &str) -> Result<Self> {
        if !matches!(rest, "" | "context" | "container" | "component" | "dynamic" | "deployment") {
            bail!("\"{rest}\" is not a kind of C4 diagram");
        }
        Ok(Reader::default())
    }

    fn element(&mut self, id: &str, kind: &str, rest: &str) -> Result<()> {
        let (said, mut rest) = texts(rest)?;
        let mut rows: Vec<String> = said[2].iter().cloned().collect();
        if let Some(after) = rest.strip_prefix("instances") {
            let (count, after) = quoted(after)?.context("`instances` is followed by a number in quotes")?;
            rows.push(format!("{count} instances"));
            rest = after;
        }
        let (tags, rest) = tags(rest);
        // A tag may say more of it than its kind, as the older syntax has it.
        let kind = match tags.first() {
            Some(tag @ (&"database" | &"queue")) => tag.to_string(),
            Some(tag) => format!("{tag} {kind}"),
            None => kind.to_string(),
        };
        let node = Node {
            id: id.to_string(),
            label: said[0].clone(),
            kind: Some(kind),
            detail: said[1].clone(),
            rows,
            group: self.open.last().map(|node| node.id.clone()),
            ..Node::default()
        };
        match rest.replace(char::is_whitespace, "").as_str() {
            "" | "{}" => self.spec.nodes.push(node),
            "{" => {
                self.spec.groups.push(Group {
                    id: node.id.clone(),
                    label: node.label.clone(),
                    parent: node.group.clone(),
                    detail: lines(node.detail.iter().chain(&node.rows).cloned().map(Some)),
                });
                self.open.push(node);
            }
            _ => bail!("\"{rest}\" follows the element \"{id}\""),
        }
        Ok(())
    }

    fn close(&mut self) -> Result<()> {
        let node = self.open.pop().context("a `}` closes nothing")?;
        let is_in = |parent: &Option<String>| parent.as_ref() == Some(&node.id);
        let is_empty = !self.spec.nodes.iter().any(|other| is_in(&other.group))
            && !self.spec.groups.iter().any(|other| is_in(&other.parent));
        if is_empty {
            self.spec.groups.retain(|group| group.id != node.id);
            self.spec.nodes.push(node);
        }
        Ok(())
    }

    fn relation(&mut self, line: &str) -> Result<()> {
        // The step of a dynamic diagram comes first, as in `2: a --> b`.
        let step = line.split_once(':').filter(|(step, _)| {
            let step = step.trim();
            !step.is_empty() && step.chars().all(|c| c.is_ascii_digit())
        });
        let (step, line) = step.map_or((None, line), |(step, rest)| (Some(step.trim()), rest));
        let arrow = ARROWS.iter().filter_map(|&(sign, arrow)| Some((line.find(sign)?, sign, arrow)));
        let Some((at, sign, arrow)) = arrow.min_by_key(|&(at, _, _)| at) else {
            bail!("expected an element or a relation such as `a --> b`, and found \"{line}\"");
        };
        let (from, rest) = (line[..at].trim(), line[at + sign.len()..].trim_start());
        let end = rest.find(|c: char| c == ':' || c.is_whitespace()).unwrap_or(rest.len());
        let (to, rest) = (&rest[..end], rest[end..].trim_start());
        if from.is_empty() || to.is_empty() || from.contains(char::is_whitespace) {
            bail!("a relation goes from an id to an id, and this one is \"{line}\"");
        }
        let (said, rest) = match rest.strip_prefix(':').filter(|after| !after.starts_with(':')) {
            Some(after) => texts(after)?,
            None => (vec![None; 3], rest),
        };
        let (_, rest) = tags(rest);
        if !rest.is_empty() {
            bail!("\"{rest}\" follows the relation from \"{from}\" to \"{to}\"");
        }
        let label = match (step, &said[0]) {
            (Some(step), Some(label)) => Some(format!("{step}. {label}")),
            (Some(step), None) => Some(format!("{step}.")),
            (None, label) => label.clone(),
        };
        self.spec.edges.push(Edge {
            from: from.to_string(),
            to: to.to_string(),
            label,
            detail: said[1].clone(),
            arrow: Some(arrow),
            ..Edge::default()
        });
        Ok(())
    }
}

impl super::Reader for Reader {
    fn line(&mut self, line: &str) -> Result<()> {
        let (word, rest) = split_word(line);
        match word {
            "" | "legend" | "style" => return Ok(()),
            "}" if rest.is_empty() => return self.close(),
            "title" => {
                self.spec.title = Some(words(rest)).filter(|title| !title.is_empty());
                return Ok(());
            }
            "direction" => {
                self.spec.direction = Direction::named(rest)?;
                return Ok(());
            }
            _ => {}
        }
        // The word for a kind may be an id too, and then no name follows.
        let (id, after) = split_word(rest);
        match KINDS.iter().find(|(name, _)| *name == word) {
            Some((_, kind)) if after.starts_with(['"', '\'']) => self.element(id, kind, after),
            _ => self.relation(line),
        }
    }

    fn finish(self: Box<Self>, spec: &mut Spec) -> Result<()> {
        if let Some(node) = self.open.last() {
            bail!("\"{}\" is not closed with a `}}`", node.id);
        }
        let title = self.spec.title.or(spec.title.take());
        *spec = Spec { title, ..self.spec };
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::charts::tests::read;
    use crate::spec::{Arrow, Direction, Spec};

    #[test]
    fn an_element_holds_those_in_its_braces() {
        let spec = read(
            "c4-beta container\ntitle Shop\ndirection LR\nperson ann \"Ann\" 'Says \"hi\"'\n\
             softwareSystem shop \"Shop\" \"Sells things\" {\n  container api \"API\" \"Serves\" \"Go\" instances \"2..4\" :::team\n\
             container db \"Orders\" \"\" \"Postgres\" :::database {\n}\n}\ngroup g \"Later\" { }",
        );
        assert_eq!((spec.title.as_deref(), spec.direction), (Some("Shop"), Direction::LeftRight));
        let ids: Vec<&str> = spec.nodes.iter().map(|node| node.id.as_str()).collect();
        assert_eq!(ids, ["ann", "api", "db", "g"]);
        assert_eq!(spec.nodes[0].detail.as_deref(), Some("Says \"hi\""));
        assert_eq!(spec.nodes[1].rows, ["Go", "2..4 instances"]);
        assert_eq!(spec.nodes[1].kind.as_deref(), Some("team container"));
        assert_eq!((spec.nodes[2].group.as_deref(), spec.nodes[2].detail.as_deref()), (Some("shop"), None));
        assert_eq!(spec.group("shop").unwrap().detail.as_deref(), Some("Sells things"));
    }

    #[test]
    fn relations_have_steps_arrows_and_technologies() {
        let spec = read(
            "c4-beta dynamic\nperson a \"A\"\nperson container \"B\"\n2: a-->container : \"Reads\" \"SQL\" :::async\n\
             a <--> container\na <-- container:::late\ncontainer --- a : \"Knows\"",
        );
        let edges: Vec<_> = spec.edges.iter().map(|edge| (edge.from.as_str(), edge.arrow(), edge.label.as_deref())).collect();
        assert_eq!(
            edges,
            [
                ("a", Arrow::Forward, Some("2. Reads")),
                ("a", Arrow::Both, None),
                ("a", Arrow::Back, None),
                ("container", Arrow::None, Some("Knows")),
            ]
        );
        assert_eq!(spec.edges[0].detail.as_deref(), Some("SQL"));
    }

    #[test]
    fn what_cannot_be_read_is_refused() {
        for text in [
            "person a \"A",
            "person a",
            "person a \"A\" what",
            "person a \"A\" {",
            "}",
            "person a \"A\"\na --> z",
            "person a \"A\"\na --> a : Reads",
        ] {
            assert!(Spec::parse(&format!("c4-beta\n{text}")).is_err(), "{text}");
        }
        assert!(Spec::parse("c4-beta landscape\nperson a \"A\"").is_err());
    }
}
