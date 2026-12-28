//! Mermaid, read into a `Spec`: flowcharts and entity relationship diagrams
//! here, and the others by `charts`.
//!
//! Mermaid has no place for the text of the detail panel, so termite reads it
//! from comments, which every other Mermaid program skips:
//!
//! ```text
//! %% detail api: Checks the token, then routes the call.
//! %% kind api: service
//! ```
//!
//! A node's own diagram is in comments too, or in another file:
//!
//! ```text
//! %% inside api
//! %%   sequenceDiagram
//! %%   api->>tokens: look up
//! %% end inside
//! %% inside orders: orders.mmd
//! ```

use crate::charts;
use crate::spec::{Arrow, Direction, Edge, Group, Inside, Node, Spec, Stroke};
use anyhow::{anyhow, bail, Context, Result};
use std::collections::HashMap;

pub fn parse(text: &str) -> Result<Spec> {
    let (title, start) = front_matter(text);
    let mut reader = Reader { spec: Spec { title, ..Spec::default() }, ..Reader::default() };
    let mut kind = None;
    // A line that opens a `{`, a quote or a directive may close it lines later.
    let mut lines = text.lines().enumerate().skip(start);
    while let Some((at, line)) = lines.next() {
        let blanks = line.len() - line.trim_start().len();
        let mut line = line.trim().to_string();
        if line.starts_with("%%{") {
            while !line.contains("}%%") {
                let Some((_, more)) = lines.next() else { break };
                line.push_str(more);
            }
            reader.directives.push_str(&line);
            continue;
        }
        if let Some(comment) = line.strip_prefix("%%") {
            if let ("inside", rest) = split_word(comment) {
                let (id, file) = id_and_text(rest);
                let inside = match file {
                    Some(file) => Inside::File(file.to_string()),
                    None => {
                        let text = inner_text(&mut lines)
                            .with_context(|| format!("line {}: `%% inside {id}`", at + 1))?;
                        let spec = Spec::parse(&text).with_context(|| format!("inside \"{id}\""))?;
                        Inside::Diagram(Box::new(spec))
                    }
                };
                reader.insides.push((id.to_string(), inside));
                continue;
            }
            reader.note(comment);
            continue;
        }
        let read = match &mut kind {
            None if line.is_empty() => Ok(()),
            None => reader.header(&line).map(|found| kind = Some(found)),
            Some(Kind::Flowchart) => {
                while is_open(&line) {
                    let Some((_, more)) = lines.next() else { break };
                    line = format!("{line}\n{}", more.trim());
                }
                reader.flowchart(&line)
            }
            Some(Kind::Entities) => reader.entities(&line),
            Some(Kind::Chart(_)) if reader.is_description(&line) => Ok(()),
            Some(Kind::Chart(chart)) => {
                // A comment may follow a step on its line.
                chart.indented(blanks, line.split(" %%").next().unwrap_or("").trim())
            }
        };
        read.with_context(|| format!("line {}", at + 1))?;
    }
    match kind {
        None => bail!("the text is neither JSON nor Mermaid: it has no line such as `flowchart TD`"),
        Some(Kind::Chart(chart)) => chart.finish(&mut reader.spec)?,
        _ => {}
    }
    reader.finish()
}

/// The id a comment names, in quotes or not, and what follows its colon.
fn id_and_text(rest: &str) -> (&str, Option<&str>) {
    let (id, text) = match rest.strip_prefix('"').and_then(|quoted| quoted.split_once('"')) {
        Some((id, rest)) => (id, rest.trim_start().strip_prefix(':')),
        None => match rest.split_once(':') {
            Some((id, text)) => (id, Some(text)),
            None => (rest, None),
        },
    };
    (id.trim(), text.map(str::trim))
}

/// The diagram written in the comments up to `%% end inside`.
fn inner_text<'a>(lines: &mut impl Iterator<Item = (usize, &'a str)>) -> Result<String> {
    let mut text = String::new();
    for (_, line) in lines {
        let line = line.trim();
        let Some(inner) = line.strip_prefix("%%") else {
            if line.is_empty() {
                text.push('\n');
                continue;
            }
            break;
        };
        if inner.split_whitespace().eq(["end", "inside"]) {
            return Ok(text);
        }
        text.push_str(inner);
        text.push('\n');
    }
    bail!("the diagram is not closed with `%% end inside`")
}

/// The title in the YAML block at the top, and the line after that block.
fn front_matter(text: &str) -> (Option<String>, usize) {
    let mut lines = text.lines().enumerate().skip_while(|(_, line)| line.trim().is_empty());
    if lines.next().is_none_or(|(_, line)| line.trim() != "---") {
        return (None, 0);
    }
    let mut title = None;
    for (at, line) in lines {
        if line.trim() == "---" {
            return (title, at + 1);
        }
        if let Some(value) = line.strip_prefix("title:") {
            title = Some(words(value));
        }
    }
    (None, 0)
}

/// Whether a quote is still open at the end of the text, so that a label goes
/// on over the next line.
fn is_open(text: &str) -> bool {
    text.matches('"').count() % 2 == 1
}

/// A label as it reads: quotes, tags and Markdown marks taken off.
pub fn words(text: &str) -> String {
    let mut text = text.trim();
    for quote in ["\"", "'", "`"] {
        if text.len() >= 2 {
            let inside = text.strip_prefix(quote).and_then(|rest| rest.strip_suffix(quote));
            text = inside.unwrap_or(text).trim();
        }
    }
    let mut plain = String::new();
    let mut rest = text;
    while let Some(at) = rest.find(['<', '#', '&']) {
        plain.push_str(&rest[..at]);
        rest = &rest[at..];
        let (read, length) = tag(rest).or_else(|| entity(rest)).unwrap_or_else(|| {
            let first = &rest[..1];
            (first.to_string(), 1)
        });
        plain.push_str(&read);
        rest = &rest[length..];
    }
    plain.push_str(rest);
    let plain = plain.replace("\\n", " ").replace("**", "").replace("__", "");
    plain.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// An HTML tag at the start of the text, read as a space, and its length.
fn tag(text: &str) -> Option<(String, usize)> {
    let name = text.strip_prefix('<')?.trim_start_matches('/');
    if !name.starts_with(|c: char| c.is_ascii_alphabetic()) {
        return None;
    }
    let is_break = name.to_ascii_lowercase().starts_with("br");
    Some((if is_break { " " } else { "" }.to_string(), text.find('>')? + 1))
}

/// An entity such as `#quot;`, `&amp;` or `#35;`, and its length.
fn entity(text: &str) -> Option<(String, usize)> {
    let end = text.find(';')?;
    let name = text[1..end].trim_start_matches('#');
    let read = match name {
        "quot" => '"',
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "apos" => '\'',
        "nbsp" => ' ',
        "lpar" => '(',
        "rpar" => ')',
        _ => char::from_u32(name.parse().ok()?)?,
    };
    Some((read.to_string(), end + 1))
}

enum Kind {
    Flowchart,
    Entities,
    Chart(Box<dyn charts::Reader>),
}

#[derive(Default)]
struct Reader {
    spec: Spec,
    index: HashMap<String, usize>,
    /// The ids of the subgraphs the reader is inside.
    groups: Vec<String>,
    /// The text of the `%%{ }%%` blocks.
    directives: String,
    /// What comments and `click` lines say of a node, which may come first.
    details: Vec<(String, String)>,
    tooltips: Vec<(String, String)>,
    kinds: Vec<(String, String)>,
    classes: Vec<(String, String)>,
    /// The diagrams that nodes open into.
    insides: Vec<(String, Inside)>,
    /// The entity whose attributes are being read.
    entity: Option<usize>,
    /// Whether the reader is inside an `accDescr { }` block.
    is_in_description: bool,
}

/// A node's shape in Mermaid: how it opens, how it closes, and what it means.
/// Longer openings come first, as `(` begins them all.
const SHAPES: [(&str, &[&str], Option<&str>); 12] = [
    ("(((", &[")))"], None),
    ("((", &["))"], None),
    ("([", &["])"], None),
    ("[(", &[")]"], Some("database")),
    ("[[", &["]]"], None),
    ("[/", &["/]", "\\]"], None),
    ("[\\", &["\\]", "/]"], None),
    ("{{", &["}}"], None),
    ("(", &[")"], None),
    ("[", &["]"], None),
    ("{", &["}"], Some("decision")),
    (">", &["]"], None),
];

/// A shape named with `@{ shape: … }` that says what the node is.
fn kind_of_shape(shape: &str) -> Option<&'static str> {
    match shape {
        "cyl" | "cylinder" | "database" | "db" | "datastore" | "data-store" | "disk"
        | "lin-cyl" | "lined-cylinder" => Some("database"),
        "diam" | "diamond" | "decision" | "question" => Some("decision"),
        "das" | "h-cyl" | "horizontal-cylinder" | "queue" => Some("queue"),
        _ => None,
    }
}

impl Reader {
    fn header(&mut self, line: &str) -> Result<Kind> {
        let (first, rest) = split_word(line.trim_end_matches(';'));
        match first {
            "flowchart" | "graph" | "flowchart-elk" => {
                // The rest of the chart may follow on the same line.
                let (direction, rest) = rest.split_once(';').unwrap_or((rest, ""));
                self.direction(direction.trim())?;
                self.flowchart(rest)?;
                Ok(Kind::Flowchart)
            }
            "erDiagram" => {
                self.entities(rest)?;
                Ok(Kind::Entities)
            }
            _ => match charts::reader(first, rest, &self.directives) {
                Some(chart) => Ok(Kind::Chart(chart?)),
                None => bail!(
                    "termite draws `flowchart`, `erDiagram`, `sequenceDiagram`, `stateDiagram-v2`, `classDiagram`, `gitGraph`, `pie`, `xychart-beta`, `mindmap`, `timeline`, `gantt`, `kanban`, `treemap`, `quadrantChart`, `C4Context` and its kin, and `c4-beta`, and this diagram starts with `{first}`"
                ),
            },
        }
    }

    fn direction(&mut self, name: &str) -> Result<()> {
        self.spec.direction = Direction::named(name)?;
        Ok(())
    }

    /// Reads a comment, if it is one of termite's.
    fn note(&mut self, comment: &str) {
        let (word, rest) = split_word(comment);
        let into = match word {
            "detail" => &mut self.details,
            "kind" => &mut self.kinds,
            _ => return,
        };
        if let (id, Some(text)) = id_and_text(rest) {
            into.push((id.to_string(), text.to_string()));
        }
    }

    fn node(&mut self, id: &str) -> usize {
        if let Some(&at) = self.index.get(id) {
            return at;
        }
        let at = self.spec.nodes.len();
        self.index.insert(id.to_string(), at);
        self.spec.nodes.push(Node { id: id.to_string(), ..Node::default() });
        at
    }

    fn finish(mut self) -> Result<Spec> {
        // An edge that names a subgraph has made a node of it.
        let groups: HashMap<String, usize> =
            self.spec.groups.iter().enumerate().map(|(at, g)| (g.id.clone(), at)).collect();
        self.spec.nodes.retain(|node| !groups.contains_key(&node.id));
        self.index =
            self.spec.nodes.iter().enumerate().map(|(at, node)| (node.id.clone(), at)).collect();
        for (id, kind) in self.classes.iter().chain(&self.kinds) {
            if let Some(&at) = self.index.get(id) {
                self.spec.nodes[at].kind = Some(kind.clone());
            }
        }
        for (id, _) in self.details.iter().chain(&self.kinds) {
            if !self.index.contains_key(id) && !groups.contains_key(id) {
                bail!("a `%%` comment names \"{id}\", which is not the id of a node or a subgraph");
            }
        }
        for (id, inside) in std::mem::take(&mut self.insides) {
            let Some(&at) = self.index.get(&id) else {
                bail!("`%% inside` names \"{id}\", which is not the id of a node");
            };
            self.spec.nodes[at].inside = Some(inside);
        }
        for (id, detail) in &self.details {
            let detail_of = match self.index.get(id) {
                Some(&at) => &mut self.spec.nodes[at].detail,
                None => &mut self.spec.groups[groups[id]].detail,
            };
            match detail_of {
                Some(before) => *before = format!("{before}\n{detail}"),
                None => *detail_of = Some(detail.clone()),
            }
        }
        for (id, tooltip) in self.tooltips {
            if let Some(&at) = self.index.get(&id) {
                self.spec.nodes[at].detail.get_or_insert(tooltip);
            }
        }
        Ok(self.spec)
    }

    /// Skips the accessible title and description, which may be a block.
    fn is_description(&mut self, line: &str) -> bool {
        if self.is_in_description {
            self.is_in_description = !line.contains('}');
            return true;
        }
        let is_block = line
            .strip_prefix("accDescr")
            .is_some_and(|rest| rest.trim_start().starts_with('{'));
        self.is_in_description = is_block && !line.contains('}');
        is_block
            || ["accTitle", "accDescr"].iter().any(|word| {
                line.strip_prefix(word).is_some_and(|rest| rest.trim_start().starts_with(':'))
            })
    }

    fn flowchart(&mut self, line: &str) -> Result<()> {
        if self.is_description(line) {
            return Ok(());
        }
        let mut cursor = Cursor { rest: line };
        while !cursor.at_end() {
            self.statement(&mut cursor)?;
        }
        Ok(())
    }

    fn statement(&mut self, cursor: &mut Cursor) -> Result<()> {
        let (word, _) = split_word(cursor.rest);
        let word = word.trim_end_matches(';');
        // A keyword only where it is not the id of a node with a link.
        match word {
            "subgraph" => {
                let title = cursor.until_end().split_once("subgraph").map_or("", |(_, rest)| rest);
                self.open_group(title.trim());
                return Ok(());
            }
            "end" => {
                cursor.rest = cursor.rest["end".len()..].trim_start();
                self.groups.pop();
                return Ok(());
            }
            "direction" => {
                // One subgraph's own direction: boxes are ranked as one chart.
                let line = cursor.until_end();
                if self.groups.is_empty() {
                    self.direction(split_word(line).1.trim())?;
                }
                return Ok(());
            }
            "classDef" | "style" | "linkStyle" => {
                cursor.until_end();
                return Ok(());
            }
            "class" => {
                let (names, class) = split_word(split_word(cursor.until_end()).1);
                for id in names.split(',') {
                    self.classes.push((id.trim().to_string(), class.trim().to_string()));
                }
                return Ok(());
            }
            "click" => {
                let (id, rest) = split_word(split_word(cursor.until_end()).1);
                // The tooltip follows the link or the name of the function.
                let quoted: Vec<&str> = rest.split('"').skip(1).step_by(2).collect();
                let is_link = rest.trim_start().starts_with("href") || rest.starts_with('"');
                if let Some(tooltip) = quoted.get(is_link as usize) {
                    self.tooltips.push((id.to_string(), words(tooltip)));
                }
                return Ok(());
            }
            _ => {}
        }

        let mut from = self.nodes(cursor)?;
        while !cursor.at_statement_end() {
            let link = cursor.link()?;
            let to = self.nodes(cursor)?;
            if let Some(link) = link {
                for &a in &from {
                    for &b in &to {
                        self.spec.edges.push(Edge {
                            from: self.spec.nodes[a].id.clone(),
                            to: self.spec.nodes[b].id.clone(),
                            ..link.clone()
                        });
                    }
                }
            }
            from = to;
        }
        Ok(())
    }

    fn open_group(&mut self, title: &str) {
        let (id, title) = match title.split_once('[') {
            Some((id, label)) if !title.starts_with('"') => {
                (id.trim().to_string(), words(label.trim_end().trim_end_matches(']')))
            }
            _ => (words(title), words(title)),
        };
        // One without a name still needs an id.
        let id = if id.is_empty() { format!("subgraph {}", self.spec.groups.len() + 1) } else { id };
        if !self.spec.groups.iter().any(|group| group.id == id) {
            let parent = self.groups.last().cloned();
            self.spec.groups.push(Group { id: id.clone(), label: Some(title), parent, detail: None });
        }
        self.groups.push(id);
    }

    /// Nodes joined with `&`, each with its shape and its class.
    fn nodes(&mut self, cursor: &mut Cursor) -> Result<Vec<usize>> {
        let mut found = Vec::new();
        loop {
            let id = cursor.id()?;
            let at = self.node(&id);
            if let Some(group) = self.groups.last() {
                self.spec.nodes[at].group.get_or_insert_with(|| group.clone());
            }
            if let Some((label, kind)) = cursor.shape()? {
                self.spec.nodes[at].label = Some(label).filter(|label| !label.is_empty());
                if let Some(kind) = kind {
                    self.spec.nodes[at].kind = Some(kind.to_string());
                }
            }
            if let Some(fields) = cursor.fields()? {
                for (name, value) in fields {
                    match name.as_str() {
                        "label" => self.spec.nodes[at].label = Some(value),
                        "shape" => {
                            if let Some(kind) = kind_of_shape(&value) {
                                self.spec.nodes[at].kind = Some(kind.to_string());
                            }
                        }
                        _ => {}
                    }
                }
            }
            if let Some(rest) = cursor.rest.strip_prefix(":::") {
                cursor.rest = rest;
                let class = cursor.id()?;
                self.classes.push((id, class));
            }
            found.push(at);
            let rest = cursor.rest.trim_start_matches([' ', '\t']);
            let Some(rest) = rest.strip_prefix('&') else { return Ok(found) };
            cursor.rest = rest;
        }
    }

    fn entities(&mut self, line: &str) -> Result<()> {
        if self.is_description(line) {
            return Ok(());
        }
        let line = line.trim();
        if let Some(at) = self.entity {
            let (attribute, is_last) = match line.strip_suffix('}') {
                Some(attribute) => (attribute.trim(), true),
                None => (line, false),
            };
            if !attribute.is_empty() {
                self.attribute(at, attribute)?;
            }
            if is_last {
                self.entity = None;
            }
            return Ok(());
        }
        if line.is_empty() {
            return Ok(());
        }
        let (word, rest) = split_word(line);
        match word {
            "direction" => return self.direction(rest.trim()),
            "classDef" | "style" => return Ok(()),
            "class" => {
                let (names, class) = split_word(rest);
                for id in names.split(',') {
                    self.classes.push((id.trim().to_string(), class.trim().to_string()));
                }
                return Ok(());
            }
            "title" => {
                self.spec.title = Some(words(rest));
                return Ok(());
            }
            _ => {}
        }

        let mut cursor = Cursor { rest: line };
        let from = self.entity_name(&mut cursor)?;
        cursor.skip_blanks();
        if let Some(body) = cursor.rest.strip_prefix('{') {
            let body = body.trim();
            match body.strip_suffix('}') {
                Some("") => {}
                Some(attribute) => self.attribute(from, attribute.trim())?,
                None => {
                    self.entity = Some(from);
                    if !body.is_empty() {
                        self.attribute(from, body)?;
                    }
                }
            }
            return Ok(());
        }
        if cursor.rest.is_empty() {
            return Ok(());
        }
        let (relation, rest) = split_word(cursor.rest);
        let (from_count, stroke, to_count) = relationship(relation)?;
        cursor.rest = rest;
        let to = self.entity_name(&mut cursor)?;
        cursor.skip_blanks();
        let label = match cursor.rest.strip_prefix(':') {
            Some(label) => words(label),
            None if cursor.rest.is_empty() => String::new(),
            None => bail!("expected `: label` and found \"{}\"", cursor.rest),
        };
        self.spec.edges.push(Edge {
            from: self.spec.nodes[from].id.clone(),
            to: self.spec.nodes[to].id.clone(),
            label: Some(label).filter(|label| !label.is_empty()),
            from_count: Some(from_count.to_string()),
            to_count: Some(to_count.to_string()),
            arrow: Some(Arrow::None),
            stroke,
            ..Edge::default()
        });
        Ok(())
    }

    /// An entity's name, with an alias or a class where it has one.
    fn entity_name(&mut self, cursor: &mut Cursor) -> Result<usize> {
        cursor.skip_blanks();
        let name = match cursor.rest.strip_prefix('"') {
            Some(quoted) => {
                let (name, rest) = quoted.split_once('"').context("a quote is not closed")?;
                cursor.rest = rest;
                name.to_string()
            }
            None => cursor.id()?,
        };
        let at = self.node(&name);
        self.spec.nodes[at].kind.get_or_insert_with(|| "table".to_string());
        if let Some(rest) = cursor.rest.strip_prefix('[') {
            let (alias, rest) = rest.split_once(']').context("a `[` is not closed")?;
            self.spec.nodes[at].label = Some(words(alias));
            cursor.rest = rest;
        }
        if let Some(rest) = cursor.rest.strip_prefix(":::") {
            cursor.rest = rest;
            let class = cursor.id()?;
            self.classes.push((name, class));
        }
        Ok(at)
    }

    /// `type name PK, FK "comment"`: the box lists the name first, and the
    /// comment goes in the detail panel.
    fn attribute(&mut self, entity: usize, line: &str) -> Result<()> {
        let (line, comment) = match line.split_once('"') {
            Some((line, comment)) => (line.trim(), Some(comment.trim_end().trim_end_matches('"'))),
            None => (line, None),
        };
        let (kind, rest) = split_word(line);
        let (name, keys) = split_word(rest);
        if name.is_empty() {
            bail!("an attribute is `type name`, and this one is \"{line}\"");
        }
        let keys = keys.replace(',', " ");
        let row: Vec<&str> = [name, kind].into_iter().chain(keys.split_whitespace()).collect();
        self.spec.nodes[entity].rows.push(row.join(" "));
        if let Some(comment) = comment.filter(|comment| !comment.is_empty()) {
            let id = self.spec.nodes[entity].id.clone();
            self.details.push((id, format!("{name}: {comment}")));
        }
        Ok(())
    }
}

/// How many each side of `||--o{` stands for, and how its line is drawn.
fn relationship(text: &str) -> Result<(&'static str, Stroke, &'static str)> {
    let known = || {
        let (left, right, stroke) = match (text.split_once("--"), text.split_once("..")) {
            (Some((left, right)), _) => (left, right, Stroke::Solid),
            (None, Some((left, right))) => (left, right, Stroke::Dotted),
            (None, None) => return None,
        };
        let left = match left {
            "||" => "1",
            "|o" => "0..1",
            "}o" => "0..*",
            "}|" => "1..*",
            _ => return None,
        };
        let right = match right {
            "||" => "1",
            "o|" => "0..1",
            "o{" => "0..*",
            "|{" => "1..*",
            _ => return None,
        };
        Some((left, stroke, right))
    };
    known().ok_or_else(|| {
        anyhow!("\"{text}\" is not a relationship termite reads: write one such as `||--o{{`")
    })
}

/// The first word and what follows the blanks after it.
pub fn split_word(text: &str) -> (&str, &str) {
    let text = text.trim_start();
    match text.find(char::is_whitespace) {
        Some(at) => (&text[..at], text[at..].trim_start()),
        None => (text, ""),
    }
}

/// The fields up to a `}`, and what follows it; `None` where there is none.
pub fn fields(inside: &str) -> Option<(Vec<(String, String)>, &str)> {
    let mut quote = None;
    let mut start = 0;
    let mut parts = Vec::new();
    for (at, c) in inside.char_indices() {
        if quote.is_some() {
            if quote == Some(c) {
                quote = None;
            }
            continue;
        }
        match c {
            // A `'` inside a word is not a quote.
            '"' => quote = Some(c),
            '\'' if inside[start..at].trim_end().ends_with(':') => quote = Some(c),
            ',' | '}' | '\n' => {
                if let Some((name, value)) = inside[start..at].split_once(':') {
                    parts.push((name.trim().to_string(), words(value)));
                }
                start = at + 1;
                if c == '}' {
                    return Some((parts, &inside[start..]));
                }
            }
            _ => {}
        }
    }
    None
}

/// What is left of a flowchart line.
struct Cursor<'a> {
    rest: &'a str,
}

impl<'a> Cursor<'a> {
    fn skip_blanks(&mut self) {
        self.rest = self.rest.trim_start();
    }

    /// Whether nothing but separators is left, and skips those.
    fn at_end(&mut self) -> bool {
        self.rest = self.rest.trim_start_matches(|c: char| c.is_whitespace() || c == ';');
        self.rest.is_empty()
    }

    fn at_statement_end(&mut self) -> bool {
        self.rest = self.rest.trim_start_matches([' ', '\t']);
        self.rest.is_empty() || self.rest.starts_with([';', '\n'])
    }

    /// The rest of the statement: a `;` inside quotes does not end it.
    fn until_end(&mut self) -> &'a str {
        let mut is_quoted = false;
        let end = self
            .rest
            .find(|c: char| {
                is_quoted ^= c == '"';
                !is_quoted && (c == ';' || c == '\n')
            })
            .unwrap_or(self.rest.len());
        let (statement, rest) = self.rest.split_at(end);
        self.rest = rest;
        statement.trim()
    }

    fn id(&mut self) -> Result<String> {
        self.skip_blanks();
        let mut end = 0;
        let mut chars = self.rest.char_indices().peekable();
        while let Some((at, c)) = chars.next() {
            let next = chars.peek().map(|&(_, next)| next);
            // A dash or a dot is in an id only with more of the id after it.
            let is_inside = c.is_alphanumeric()
                || c == '_'
                || (matches!(c, '-' | '.' | '/')
                    && end > 0
                    && next.is_some_and(|next| next.is_alphanumeric() || next == '_'));
            if !is_inside {
                break;
            }
            end = at + c.len_utf8();
        }
        if end == 0 {
            bail!("expected a node and found \"{}\"", self.rest);
        }
        let (id, rest) = self.rest.split_at(end);
        self.rest = rest;
        Ok(id.to_string())
    }

    /// The label in a node's brackets, and what the brackets say it is.
    fn shape(&mut self) -> Result<Option<(String, Option<&'static str>)>> {
        for (open, closes, kind) in SHAPES {
            let Some(inside) = self.rest.strip_prefix(open) else {
                continue;
            };
            let mut is_quoted = false;
            let end = inside
                .char_indices()
                .find_map(|(at, c)| {
                    is_quoted ^= c == '"';
                    let close = closes.iter().find(|close| inside[at..].starts_with(**close))?;
                    (!is_quoted).then_some((at, at + close.len()))
                })
                .with_context(|| format!("a `{open}` is not closed"))?;
            self.rest = &inside[end.1..];
            return Ok(Some((words(&inside[..end.0]), kind)));
        }
        Ok(None)
    }

    /// The fields of `@{ shape: cyl, label: "Orders" }`.
    fn fields(&mut self) -> Result<Option<Vec<(String, String)>>> {
        let Some(inside) = self.rest.strip_prefix("@{") else { return Ok(None) };
        let (parts, rest) = fields(inside).context("a `@{` is not closed")?;
        self.rest = rest;
        Ok(Some(parts))
    }

    /// The link before the next node; `None` is one that is not drawn.
    fn link(&mut self) -> Result<Option<Edge>> {
        self.skip_blanks();
        // A link may have an id of its own, as in `a e1@--> b`.
        if let Some((id, rest)) = self.rest.split_once('@') {
            if id.chars().all(|c| c.is_alphanumeric() || c == '_') {
                self.rest = rest;
            }
        }
        if self.rest.starts_with("~~~") {
            self.rest = self.rest.trim_start_matches('~');
            return Ok(None);
        }
        let unknown = format!("expected a link and found \"{}\"", self.rest);
        let line = self.rest.strip_prefix(['<', 'x', 'o']).unwrap_or(self.rest);
        let has_start = self.rest.starts_with('<');
        let (stroke, body, marks) = if line.starts_with("--") {
            (Stroke::Solid, "--", "-")
        } else if line.starts_with("==") {
            (Stroke::Thick, "==", "=")
        } else if line.starts_with("-.") {
            (Stroke::Dotted, "-.", ".")
        } else {
            bail!(unknown)
        };

        let after = &line[body.len()..];
        let (mut label, rest) = match end_of_link(after, stroke) {
            Some(rest) => (String::new(), rest),
            None => {
                // Text in the middle of the link, up to where the line goes on.
                let more = if stroke == Stroke::Dotted { ".-" } else { body };
                let mut is_quoted = false;
                let end = after
                    .char_indices()
                    .find_map(|(at, c)| {
                        is_quoted ^= c == '"';
                        (!is_quoted && after[at..].starts_with(more)).then_some(at)
                    })
                    .with_context(|| unknown.clone())?;
                let rest = &after[end..];
                let rest = if stroke == Stroke::Dotted {
                    rest
                } else {
                    &rest[marks.len()..]
                };
                (words(&after[..end]), end_of_link(rest, stroke).with_context(|| unknown.clone())?)
            }
        };
        let (has_end, rest) = rest;
        self.rest = rest;
        self.skip_blanks();
        if let Some(inside) = self.rest.strip_prefix('|') {
            let (text, rest) = inside.split_once('|').context("a `|` is not closed")?;
            label = words(text);
            self.rest = rest;
        }
        Ok(Some(Edge {
            label: Some(label).filter(|label| !label.is_empty()),
            arrow: Some(match (has_start, has_end) {
                (true, true) => Arrow::Both,
                (_, true) => Arrow::Forward,
                (_, false) => Arrow::None,
            }),
            stroke,
            ..Edge::default()
        }))
    }
}

/// Reads the end of a link's line: whether it has an arrowhead, and what
/// follows. `None` where the line does not end here but holds a label.
fn end_of_link(text: &str, stroke: Stroke) -> Option<(bool, &str)> {
    let rest = match stroke {
        Stroke::Solid => text.trim_start_matches('-'),
        Stroke::Thick => text.trim_start_matches('='),
        Stroke::Dotted => text.trim_start_matches('.').strip_prefix('-')?,
    };
    if let Some(rest) = rest.strip_prefix('>') {
        return Some((true, rest));
    }
    if let Some(rest) = rest.strip_prefix(['x', 'o']) {
        // A circle or a cross ends the line, and termite draws neither.
        return Some((false, rest));
    }
    (rest.len() < text.len()).then_some((false, rest))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Spec {
        Spec::parse(text).unwrap_or_else(|error| panic!("{error:#}\n{text}"))
    }

    fn refusal(text: &str) -> String {
        format!("{:#}", Spec::parse(text).unwrap_err())
    }

    /// Each edge as `from label to`.
    fn edges(spec: &Spec) -> Vec<String> {
        spec.edges
            .iter()
            .map(|e| format!("{} {} {}", e.from, e.label.as_deref().unwrap_or("-"), e.to))
            .collect()
    }

    #[test]
    fn a_flowchart_has_its_nodes_labels_and_kinds() {
        let spec = read(
            "---\ntitle: Orders\n---\nflowchart LR\n  a[Web app] --> b{Valid?}\n  b -->|yes| c[(Orders DB)]\n  b -- no --> a\n",
        );
        assert_eq!(spec.title.as_deref(), Some("Orders"));
        assert_eq!(spec.direction, Direction::LeftRight);
        let nodes: Vec<_> = spec.nodes.iter().map(|n| (n.label(), n.kind.as_deref())).collect();
        assert_eq!(
            nodes,
            [("Web app", None), ("Valid?", Some("decision")), ("Orders DB", Some("database"))]
        );
        assert_eq!(edges(&spec), ["a - b", "b yes c", "b no a"]);
    }

    #[test]
    fn every_link_has_its_line_and_its_ends() {
        use {Arrow::{Both, Forward}, Stroke::*};
        for (link, arrow, stroke, label) in [
            ("-->", Forward, Solid, None),
            ("---", Arrow::None, Solid, None),
            ("---->", Forward, Solid, None),
            ("<-->", Both, Solid, None),
            ("-.->", Forward, Dotted, None),
            ("-.-", Arrow::None, Dotted, None),
            ("-..->", Forward, Dotted, None),
            ("==>", Forward, Thick, None),
            ("===", Arrow::None, Thick, None),
            ("--o", Arrow::None, Solid, None),
            ("--x", Arrow::None, Solid, None),
            ("-- a word -->", Forward, Solid, Some("a word")),
            ("-- a word ---", Arrow::None, Solid, Some("a word")),
            ("-. a word .->", Forward, Dotted, Some("a word")),
            ("== a word ==>", Forward, Thick, Some("a word")),
            ("-->|a word|", Forward, Solid, Some("a word")),
            ("-->|\"a (word)\"|", Forward, Solid, Some("a (word)")),
            ("e1@-->", Forward, Solid, None),
        ] {
            let spec = read(&format!("graph TD\na {link} b"));
            let edge = &spec.edges[0];
            assert_eq!((edge.arrow(), edge.stroke), (arrow, stroke), "{link}");
            assert_eq!(edge.label.as_deref(), label, "{link}");
            assert_eq!((edge.from.as_str(), edge.to.as_str()), ("a", "b"), "{link}");
        }
    }

    #[test]
    fn chains_lists_and_separators_make_every_edge() {
        let spec = read("graph TD; a-->b-->c; a & b --> d & e\nmy-node-->f.g;\n");
        assert_eq!(
            edges(&spec),
            ["a - b", "b - c", "a - d", "a - e", "b - d", "b - e", "my-node - f.g"]
        );
        assert!(read("graph TD\na ~~~ b").edges.is_empty());
    }

    #[test]
    fn labels_lose_their_marks_and_keep_their_words() {
        let spec = read(
            "graph TD\na[\"Load; then<br/>#quot;go#quot; [now]\"]\nb[\"`**Bold** move`\"]\nc[[Sub]]\nd([Stadium])\ne((Round))\nf{{Hex}}\ng[/Lean/]\nh>Flag]\ni[\"two\nlines\"]\nj[x < 3 & y]",
        );
        let labels: Vec<_> = spec.nodes.iter().map(Node::label).collect();
        assert_eq!(
            labels,
            [
                "Load; then \"go\" [now]", "Bold move", "Sub", "Stadium", "Round", "Hex", "Lean",
                "Flag", "two lines", "x < 3 & y"
            ]
        );
    }

    #[test]
    fn comments_carry_what_the_detail_panel_shows() {
        let spec = read(
            "graph TD\n%% detail api: Checks the token: first.\n%% detail api: Then routes.\n%% kind api: service\n%% an ordinary comment: skipped\napi --> db\nclick db \"https://example.com\" \"Holds orders\"\nclick api call go() \"Not this\"",
        );
        assert_eq!(spec.nodes[0].detail.as_deref(), Some("Checks the token: first.\nThen routes."));
        assert_eq!(spec.nodes[0].kind.as_deref(), Some("service"));
        assert_eq!(spec.nodes[1].detail.as_deref(), Some("Holds orders"));
        assert!(refusal("graph TD\na-->b\n%% detail c: x").contains("\"c\""));
    }

    #[test]
    fn classes_and_named_shapes_give_the_kind() {
        let spec = read(
            "graph TD\nclassDef queue fill:#f00,stroke:#333\na:::queue --> b@{ shape: cyl, label: \"Orders, all\" }\nc --> d\nclass c,d external\nstyle a fill:#fff\nlinkStyle 0 stroke:red",
        );
        let kinds: Vec<_> = spec.nodes.iter().map(|n| n.kind.as_deref().unwrap_or("")).collect();
        assert_eq!(kinds, ["queue", "database", "external", "external"]);
        assert_eq!(spec.nodes[1].label(), "Orders, all");
    }

    #[test]
    fn subgraphs_name_the_group_of_their_nodes() {
        let spec = read(
            "graph LR\nsubgraph one [Back end]\n direction TB\n a --> b\n subgraph Inner\n  c\n end\nend\nd --> one",
        );
        let groups: Vec<_> = spec.nodes.iter().map(|n| n.group.as_deref()).collect();
        assert_eq!(groups, [Some("one"), Some("one"), Some("Inner"), None]);
        assert_eq!(spec.direction, Direction::LeftRight);
        assert_eq!(spec.group("one").map(Group::label), Some("Back end"));
        assert_eq!(spec.group("Inner").and_then(|group| group.parent.as_deref()), Some("one"));
        assert_eq!((spec.edges[1].to.as_str(), spec.name_of("one")), ("one", "Back end"));
    }

    #[test]
    fn a_subgraph_with_nothing_in_it_is_a_node_only_where_an_edge_names_it() {
        let spec = read("graph TD\nsubgraph one\nend\nsubgraph two\nend\na --> two");
        let ids: Vec<_> = spec.nodes.iter().map(|node| node.id.as_str()).collect();
        assert_eq!((ids, spec.groups.len()), (vec!["a", "two"], 0));
    }

    #[test]
    fn an_entity_diagram_has_rows_and_counts() {
        let spec = read(
            "%%{init: {\"theme\": \"dark\"}}%%\nerDiagram\n  %% detail ORDER: One checkout.\n  CUSTOMER ||--o{ ORDER : places\n  ORDER ||..|{ \"LINE ITEM\" : \"is made of\"\n  p[Person] |o--o| ORDER : \"\"\n  CUSTOMER {\n    uuid id PK\n    text email UK \"lower case\"\n    uuid team_id PK, FK\n  }\n  EMPTY { }",
        );
        assert_eq!(spec.nodes[0].rows, ["id uuid PK", "email text UK", "team_id uuid PK FK"]);
        assert_eq!(spec.nodes[0].detail.as_deref(), Some("email: lower case"));
        assert_eq!(spec.nodes[1].detail.as_deref(), Some("One checkout."));
        let labels: Vec<_> = spec.nodes.iter().map(Node::label).collect();
        assert_eq!(labels, ["CUSTOMER", "ORDER", "LINE ITEM", "Person", "EMPTY"]);
        let counts: Vec<_> = spec.edges.iter().map(|e| e.counts().unwrap()).collect();
        assert_eq!(counts, ["1 to 0..*", "1 to 1..*", "0..1 to 0..1"]);
        assert_eq!(spec.edges[1].stroke, Stroke::Dotted);
        assert_eq!(edges(&spec)[1..], ["ORDER is made of LINE ITEM", "p - ORDER"]);
    }

    #[test]
    fn what_termite_cannot_read_is_refused_with_its_line() {
        assert!(refusal("journey\nA->>B: hi").contains("sequenceDiagram"));
        assert!(refusal("graph TD\na-->b\nb-->").starts_with("line 3"));
        assert!(refusal("graph TD\na[open").contains("not closed"));
        assert!(refusal("erDiagram\nA one to many B : x").contains("line 2"));
        assert!(refusal("").contains("neither JSON nor Mermaid"));
    }

    #[test]
    fn a_node_has_its_own_diagram_in_comments_or_in_a_file() {
        let spec = Spec::parse(
            "graph TD\n  api --> db\n  %% inside api\n  %%   mindmap\n  %%     root\n\n  %%       leaf\n  %% end inside\n  %% inside db: db.mmd",
        )
        .unwrap();
        let Some(Inside::Diagram(inner)) = &spec.nodes[0].inside else { panic!("{:?}", spec.nodes[0]) };
        assert_eq!((inner.nodes.len(), inner.edges.len()), (2, 1));
        assert!(matches!(&spec.nodes[1].inside, Some(Inside::File(name)) if name == "db.mmd"));
    }

    #[test]
    fn what_is_wrong_with_an_inner_diagram_is_said() {
        assert!(refusal("graph TD\na\n%% inside a\n%% pie\nb").contains("end inside"));
        assert!(refusal("graph TD\na\n%% inside a\n%% graph TD\n%% x[\n%% end inside").contains("inside \"a\": line 2"));
        assert!(refusal("graph TD\na\n%% inside z: z.mmd").contains("not the id of a node"));
    }

    #[test]
    fn broken_text_is_refused_and_never_panics() {
        let whole = "graph TD\na[\"é <b>x\"] -- né --> b{y}\nb -.->|z| c@{ shape: cyl }\nsubgraph s [T]\nd:::k & e\nend\nclick a \"u\" \"t\"";
        let er = "erDiagram\nA ||--o{ \"B é\" : \"x\"\nA {\n uuid id PK \"né\"\n}";
        let sequence = "sequenceDiagram\nautonumber\nactor é as \"Né\"\nbox #fff T\nparticipant b\nend\né->>+b: hé<br/>y\nalt x\nb--)-é: z\nelse\nNote over é,b: n\nend";
        let git = "gitGraph TB:\ncommit id: \"é\" tag: \"v1\"\nbranch \"b é\" order: 2\ncommit\ncheckout main\nmerge \"b é\" type: REVERSE\ncherry-pick id: \"é\"";
        let pie = "pie showData title Né\n\"a: é\" : 3.5\n\"b\" : 0";
        let xy = "xychart-beta horizontal\nx-axis \"é\" [a, \"b, é\"]\ny-axis y -5 --> 9\nbar \"é\" [1, -2]\nline [3, 4]";
        let state = "stateDiagram-v2\n[*] --> é : né\nstate \"B é\" as b {\n[*] --> c:::k\n}\nstate d <<choice>>\nnote right of é : x\nb --> d";
        let class = "classDiagram\nclass é~T~ {\n<<x>>\n+né() int\n}\né \"1\" <|-- \"né\" B : z\nnamespace N {\nclass C\n}";
        let mindmap = "mindmap\n  é((né))\n    a[\"`b\n    c`\"]\n      )d(\n    {{e}}";
        let timeline = "timeline\ntitle é\nsection né\n2001 é : a : é b\n : c\n10:30 : d";
        let gantt = "gantt\ndateFormat DD MMM YY\nexcludes weekends\nsection é\na é :crit, x, 01 Feb 26, 3d\nb :y, after x, 1.5M\nc :milestone, 0h\nd :z, after y x, until x";
        let inside = "graph TD\na --> b\n%% inside a\n%% mindmap\n%%   é\n%% end inside\n%% inside \"b\": é.mmd";
        for text in [whole, er, sequence, git, pie, xy, state, class, mindmap, timeline, gantt, inside] {
            for (at, _) in text.char_indices() {
                let _ = Spec::parse(&text[at..]);
                let kinds = ["graph TD", "erDiagram", "stateDiagram", "classDiagram", "sequenceDiagram", "gitGraph", "pie", "xychart-beta", "mindmap", "timeline", "gantt"];
                let texts = kinds.map(|kind| format!("{kind}\n{}", &text[at..]));
                for text in texts.iter().map(String::as_str).chain([&text[..at]]) {
                    // What can be read can be drawn, whatever it says.
                    if let Ok(spec) = Spec::parse(text) {
                        crate::fit::fit(&spec, Some(0), 40, 100);
                    }
                }
            }
        }
    }
}
