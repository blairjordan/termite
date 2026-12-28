//! C4 diagrams such as `C4Context`, read as nodes, links and groups. What each
//! one is for goes to the detail panel.

use crate::mermaid::{split_word, words};
use crate::spec::{Arrow, Edge, Group, Node, Spec};
use anyhow::{bail, Context, Result};

#[derive(Default)]
pub struct Reader {
    spec: Spec,
    /// The boundaries the reader is inside.
    open: Vec<String>,
    /// A statement with a quote that closes in a later line.
    pending: String,
    /// The steps so far, in a diagram that numbers them.
    steps: Option<usize>,
}

/// What is written in the brackets of a statement.
#[derive(Default)]
struct Arguments {
    placed: Vec<String>,
    /// Those written as `$name="value"`.
    named: Vec<(String, String)>,
}

impl Arguments {
    /// Reads them from after the `(`, and gives what follows the `)`.
    fn read(text: &str) -> Result<(Self, &str)> {
        let mut found = Arguments::default();
        let mut rest = text.trim_start();
        loop {
            let name = match rest.strip_prefix('$') {
                Some(named) => {
                    let (name, value) = named.split_once('=').context("a `$name` has no value")?;
                    rest = value.trim_start();
                    Some(name.trim().to_string())
                }
                None => None,
            };
            let value = match rest.strip_prefix('"') {
                Some(quoted) => {
                    let (value, after) = quoted.split_once('"').context("a quote is not closed")?;
                    rest = after;
                    value
                }
                None => {
                    let end = rest.find([',', ')']).context("a `(` is not closed")?;
                    let (value, after) = rest.split_at(end);
                    rest = after;
                    value
                }
            };
            match name {
                Some(name) => found.named.push((name, words(value))),
                None => found.placed.push(words(value)),
            }
            rest = rest.trim_start();
            if let Some(after) = rest.strip_prefix(')') {
                return Ok((found, after.trim()));
            }
            rest = rest.strip_prefix(',').unwrap_or(rest).trim_start();
        }
    }

    /// The argument with this name or in this place, if it says anything.
    fn get(&self, name: &str, place: usize) -> Option<String> {
        let named = self.named.iter().find(|(other, _)| other == name).map(|(_, value)| value);
        named.or(self.placed.get(place)).filter(|value| !value.is_empty()).cloned()
    }
}

/// The lines there are, one below the other.
pub(super) fn lines(lines: impl IntoIterator<Item = Option<String>>) -> Option<String> {
    let lines: Vec<String> = lines.into_iter().flatten().collect();
    (!lines.is_empty()).then(|| lines.join("\n"))
}

/// The kind that an element such as `ContainerDb_Ext` is, and whether it says
/// what it is built with.
fn kind_of(name: &str) -> Option<(String, bool)> {
    let (inner, is_external) = match name.strip_suffix("_Ext") {
        Some(inner) => (inner, true),
        None => (name, false),
    };
    let (level, form) = match (inner.strip_suffix("Db"), inner.strip_suffix("Queue")) {
        (Some(level), _) => (level, Some("database")),
        (_, Some(level)) => (level, Some("queue")),
        _ => (inner, None),
    };
    let level = match level {
        "Person" if form.is_none() => "person",
        "System" => "system",
        "Container" => "container",
        "Component" => "component",
        _ => return None,
    };
    let kind = form.unwrap_or(level);
    let kind = if is_external { format!("external {kind}") } else { kind.to_string() };
    Some((kind, matches!(level, "container" | "component")))
}

impl Reader {
    pub fn new(rest: &str, is_numbered: bool) -> Result<Self> {
        if !rest.is_empty() {
            bail!("the first line of a C4 diagram is its type alone, and \"{rest}\" follows it");
        }
        Ok(Reader { steps: is_numbered.then_some(0), ..Reader::default() })
    }

    fn element(&mut self, kind: String, has_technology: bool, given: &Arguments) -> Result<()> {
        let id = given.get("alias", 0).context("an element has no alias")?;
        let shift = has_technology as usize;
        let technology = given.get("techn", 2).filter(|_| has_technology);
        let detail = lines([given.get("descr", 2 + shift), given.get("link", 5 + shift)]);
        // One that is written again adds to the first.
        let at = self.spec.index_of(&id).unwrap_or_else(|| {
            let group = self.open.last().cloned();
            self.spec.nodes.push(Node { id, group, ..Node::default() });
            self.spec.nodes.len() - 1
        });
        let node = &mut self.spec.nodes[at];
        node.kind = Some(kind);
        node.label = given.get("label", 1).or(node.label.take());
        node.detail = detail.or(node.detail.take());
        if let Some(technology) = technology {
            node.rows = vec![technology];
        }
        Ok(())
    }

    fn boundary(&mut self, name: &str, given: &Arguments) -> Result<()> {
        let id = given.get("alias", 0).context("a boundary has no alias")?;
        // Only these say more than their name: a type, and what it is for.
        let is_node = !name.ends_with("Boundary");
        let detail = match name {
            _ if is_node => lines([given.get("type", 2), given.get("descr", 3)]),
            "Boundary" => given.get("type", 2),
            _ => None,
        };
        let parent = self.open.last().cloned();
        self.spec.groups.push(Group { id: id.clone(), label: given.get("label", 1), parent, detail });
        self.open.push(id);
        Ok(())
    }

    fn relation(&mut self, name: &str, given: &Arguments) -> Result<()> {
        // An index comes before the rest, and is not drawn.
        let first = (name == "RelIndex") as usize;
        let from = given.get("from", first).context("a relation goes from an alias to an alias")?;
        let to = given.get("to", first + 1).context("a relation goes from an alias to an alias")?;
        let mut label = given.get("label", first + 2);
        if let Some(steps) = &mut self.steps {
            *steps += 1;
            label = Some(format!("{steps}. {}", label.unwrap_or_default()).trim_end().to_string());
        }
        let arrow = match name {
            "BiRel" => Arrow::Both,
            "Rel_Back" => Arrow::Back,
            _ => Arrow::Forward,
        };
        self.spec.edges.push(Edge {
            from,
            to,
            label,
            detail: lines([given.get("techn", first + 3), given.get("descr", first + 4)])
                .map(|detail| detail.replace('\n', ", ")),
            arrow: Some(arrow),
            ..Edge::default()
        });
        Ok(())
    }
}

impl super::Reader for Reader {
    fn line(&mut self, line: &str) -> Result<()> {
        let line = if self.pending.is_empty() {
            line.to_string()
        } else {
            format!("{} {line}", std::mem::take(&mut self.pending))
        };
        let (word, rest) = split_word(&line);
        match word {
            "" | "{" | "accDescription" | "direction" if !line.contains('(') => {
                if word == "direction" && self.open.is_empty() {
                    self.spec.direction = crate::spec::Direction::named(rest)?;
                }
                return Ok(());
            }
            "title" => {
                self.spec.title = Some(words(rest)).filter(|title| !title.is_empty());
                return Ok(());
            }
            _ => {}
        }
        if let Some(rest) = line.strip_prefix('}') {
            self.open.pop().context("a `}` closes nothing")?;
            return self.line(rest.trim());
        }
        if line.matches('"').count() % 2 == 1 {
            self.pending = line;
            return Ok(());
        }
        let Some((name, inside)) = line.split_once('(') else {
            bail!("a C4 statement is such as `System(alias, \"Label\")`, and this one \"{line}\"");
        };
        let name = name.trim();
        let (given, rest) = Arguments::read(inside).with_context(|| format!("`{name}`"))?;
        if let Some((kind, has_technology)) = kind_of(name) {
            self.element(kind, has_technology, &given)?;
        } else {
            match name {
                "Boundary" | "Enterprise_Boundary" | "System_Boundary" | "Container_Boundary"
                | "Deployment_Node" | "Node" | "Node_L" | "Node_R" => self.boundary(name, &given)?,
                "Rel" | "BiRel" | "RelIndex" | "Rel_Back" | "Rel_U" | "Rel_Up" | "Rel_D" | "Rel_Down"
                | "Rel_L" | "Rel_Left" | "Rel_R" | "Rel_Right" => self.relation(name, &given)?,
                "UpdateElementStyle" | "UpdateRelStyle" | "UpdateLayoutConfig" => {}
                _ => bail!("C4 has no `{name}`"),
            }
        }
        match rest.strip_prefix('{').unwrap_or(rest).trim() {
            "" => Ok(()),
            rest => self.line(rest),
        }
    }

    fn finish(self: Box<Self>, spec: &mut Spec) -> Result<()> {
        if !self.pending.is_empty() {
            bail!("a quote is not closed in \"{}\"", self.pending);
        }
        if let Some(id) = self.open.last() {
            bail!("the boundary \"{id}\" is not closed with a `}}`");
        }
        let title = self.spec.title.or(spec.title.take());
        *spec = Spec { title, ..self.spec };
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::charts::tests::read;
    use crate::spec::{Arrow, Spec};

    #[test]
    fn an_element_has_its_kind_its_technology_and_what_it_is_for() {
        let spec = read(
            "C4Container\ntitle Bank\nPerson_Ext(c, \"Customer\", \"Has, or wants, an account (or two)\")\n\
             ContainerDb(db, \"Accounts\", \"Postgres\", \"Who has what\")\nContainer(api, API, $descr=\"Serves\", $techn=\"Go\")\n\
             SystemQueue(q, \"Events\", \"\")",
        );
        let parts: Vec<_> = spec
            .nodes
            .iter()
            .map(|node| (node.label(), node.kind.as_deref().unwrap(), node.detail.as_deref(), node.rows.join("")))
            .collect();
        assert_eq!(
            parts,
            [
                ("Customer", "external person", Some("Has, or wants, an account (or two)"), String::new()),
                ("Accounts", "database", Some("Who has what"), "Postgres".to_string()),
                ("API", "container", Some("Serves"), "Go".to_string()),
                ("Events", "queue", None, String::new()),
            ]
        );
        assert_eq!(spec.title.as_deref(), Some("Bank"));
    }

    #[test]
    fn boundaries_hold_what_is_in_their_braces() {
        let spec = read(
            "C4Deployment\nDeployment_Node(aws, \"AWS\", \"Region\", \"In Sydney\") {\n  Node(box, \"Server\")\n  {\n\
             System(a, \"A\")\n}\n}\nSystem(b, \"B\")\nRel(b, aws, \"Uses\")",
        );
        assert_eq!(spec.nodes[0].group.as_deref(), Some("box"));
        assert_eq!(spec.group("box").unwrap().parent.as_deref(), Some("aws"));
        assert_eq!(spec.group("aws").unwrap().detail.as_deref(), Some("Region\nIn Sydney"));
        assert_eq!(spec.nodes[1].group, None);
    }

    #[test]
    fn relations_say_which_way_and_with_what() {
        let text = "System(a, \"A\")\nSystem(b, \"B\")\nRel_Up(a, b, \"Asks\", \"HTTPS\")\nBiRel(a, b, \"Syncs\")\n\
                    Rel_Back(a, b, \"Tells\")\nRelIndex(9, b, a, \"Ends\")\nUpdateRelStyle(a, b, $offsetY=\"-40\")";
        let spec = read(&format!("C4Context\n{text}"));
        let arrows: Vec<Arrow> = spec.edges.iter().map(|edge| edge.arrow()).collect();
        assert_eq!(arrows, [Arrow::Forward, Arrow::Both, Arrow::Back, Arrow::Forward]);
        assert_eq!(spec.edges[0].detail.as_deref(), Some("HTTPS"));
        assert_eq!(spec.edges[3].from, "b");
        let numbered = read(&format!("C4Dynamic\n{text}"));
        assert_eq!(numbered.edges[3].label.as_deref(), Some("4. Ends"));
    }

    #[test]
    fn a_label_may_go_on_in_the_next_line() {
        assert_eq!(read("C4Context\nSystem(a, \"One\ntwo\")").nodes[0].label(), "One two");
    }

    #[test]
    fn what_cannot_be_read_is_refused() {
        for text in [
            "System(a, \"A",
            "System(a, \"A\"",
            "System()",
            "Sistem(a, \"A\")",
            "hello",
            "}",
            "Boundary(b, \"B\") {\nSystem(a, \"A\")",
            "System(a, \"A\")\nRel(a, z, \"Uses\")",
        ] {
            assert!(Spec::parse(&format!("C4Context\n{text}")).is_err(), "{text}");
        }
    }
}
