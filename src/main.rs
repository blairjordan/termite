//! termite: keyboard-navigable diagrams in the terminal.

mod app;
mod charts;
mod fit;
mod groups;
mod layout;
mod mermaid;
mod pixels;
mod spec;
mod text;
mod theme;
mod tracks;

use anyhow::{anyhow, Context, Result};
use clap::{Parser, Subcommand};
use spec::Spec;
use std::io::{Read, Write};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// The allocator of musl, which the Linux releases are built with, takes twice
/// as long to fit a diagram.
#[cfg(target_env = "musl")]
#[global_allocator]
static ALLOCATOR: dlmalloc::GlobalDlmalloc = dlmalloc::GlobalDlmalloc;

#[derive(Parser)]
#[command(version, about)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Open the diagram and move between its nodes with the arrow keys.
    View {
        /// A diagram as JSON or Mermaid, or `-` for standard input.
        spec: String,
        /// The id of the node selected at the start.
        #[arg(long)]
        select: Option<String>,
        /// Where to write `{ action, selected, label, path }` when the viewer
        /// closes; `path` names the nodes opened on the way.
        #[arg(long)]
        result: Option<PathBuf>,
        #[arg(long, value_enum, default_value = "auto")]
        mode: app::Mode,
    },
    /// Say whether the diagram is one the viewer can draw.
    Check { spec: String },
    /// Print the diagram as characters.
    Print {
        spec: String,
        #[arg(long)]
        select: Option<String>,
        /// The columns to fit in: a diagram that is wider is turned, then drawn
        /// with less in it, then listed.
        #[arg(long)]
        width: Option<usize>,
        /// The rows to fit in, where a drawing that is short enough exists.
        #[arg(long)]
        height: Option<usize>,
        /// Print `{ form, title, lines }`, each line a list of `{ text, color, bold }`.
        #[arg(long)]
        json: bool,
    },
    /// Write the diagram as a PNG.
    Render {
        spec: String,
        #[arg(long)]
        out: PathBuf,
        #[arg(long)]
        select: Option<String>,
        /// One cell in pixels, as WIDTHxHEIGHT.
        #[arg(long, default_value = "10x20")]
        cell: String,
    },
}

fn read_spec(path: &str) -> Result<Spec> {
    Ok(read_with_folder(path)?.0)
}

/// The diagram, and the folder that the files it names are in.
fn read_with_folder(path: &str) -> Result<(Spec, PathBuf)> {
    if path != "-" {
        return Spec::read(Path::new(path));
    }
    let mut text = String::new();
    std::io::stdin().read_to_string(&mut text)?;
    Ok((Spec::parse(&text)?, PathBuf::new()))
}

fn selection(spec: &Spec, select: Option<&str>) -> Result<usize> {
    match select {
        None => Ok(0),
        Some(id) => spec
            .index_of(id)
            .ok_or_else(|| anyhow!("--select names \"{id}\", which is not a node id")),
    }
}

fn main() -> Result<()> {
    match Cli::parse().command {
        Command::View { spec, select, result, mode } => {
            let (spec, folder) = read_with_folder(&spec)?;
            let selected = selection(&spec, select.as_deref())?;
            let outcome = app::run(spec, folder, selected, mode)?;
            if let Some(path) = result {
                let answer = serde_json::json!({
                    "action": outcome.action,
                    "selected": outcome.id,
                    "label": outcome.label,
                    "path": outcome.path,
                });
                std::fs::write(&path, answer.to_string())
                    .with_context(|| format!("cannot write {}", path.display()))?;
            }
        }
        Command::Check { spec } => {
            let (spec, folder) = read_with_folder(&spec)?;
            spec.check_files(&folder, &mut HashSet::new())?;
            println!("ok: {} nodes, {} edges", spec.nodes.len(), spec.edges.len());
        }
        Command::Print { spec, select, width, height, json } => {
            let spec = read_spec(&spec)?;
            let selected = match select {
                Some(id) => Some(selection(&spec, Some(&id))?),
                None => None,
            };
            let drawing = fit::fit(
                &spec,
                selected,
                width.unwrap_or(usize::MAX),
                height.unwrap_or(usize::MAX),
            );
            let text = if json {
                serde_json::json!({ "form": drawing.form, "title": spec.title, "lines": drawing.lines }).to_string()
            } else {
                let lines = drawing.lines.iter();
                let lines = lines.map(|line| line.iter().map(|run| run.text.as_str()).collect::<String>());
                lines.collect::<Vec<_>>().join("\n")
            };
            match writeln!(std::io::stdout(), "{text}") {
                // Whoever reads this, such as `head`, may stop before the end.
                Err(error) if error.kind() == std::io::ErrorKind::BrokenPipe => {}
                written => written?,
            }
        }
        Command::Render { spec, out, select, cell } => {
            let spec = read_spec(&spec)?;
            let selected = selection(&spec, select.as_deref())?;
            let (width, height) = cell
                .split_once('x')
                .and_then(|(w, h)| Some((w.parse::<f32>().ok()?, h.parse::<f32>().ok()?)))
                .ok_or_else(|| anyhow!("--cell is WIDTHxHEIGHT, such as 10x20"))?;
            let layout = layout::compute(&spec);
            let view = pixels::View {
                width: (layout.width as f32 * width) as u32,
                height: (layout.height as f32 * height) as u32,
                cell: (width, height),
                background: pixels::DARK,
                zoom: 1.0,
            };
            pixels::Painter::new()
                .paint(&spec, &layout, selected, &view)?
                .save(&out)
                .with_context(|| format!("cannot write {}", out.display()))?;
        }
    }
    Ok(())
}
