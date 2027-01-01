//! The author's documents from the command line. The desktop has no view of them yet.

use clap::Subcommand;
use narrative_context::passages::{passages, rank};
use narrative_editor::library;
use narrative_project::{Project, library::Document};
use std::{error::Error, path::PathBuf};
use uuid::Uuid;

/// The passages that a search shows.
const SHOWN: usize = 5;

#[derive(Subcommand)]
pub(super) enum LibraryCommand {
    /// Keep a copy of a Markdown, text, PDF or Word file beside the book.
    Add { file: PathBuf },
    /// List the documents.
    List,
    /// Show the text read from a document, by page and heading, and what the reader left out.
    Show { id: Uuid },
    /// Find the passages that share words with a question. No model is called.
    Find { query: String },
    /// Give a document its new version. The earlier ones stay, for what cites them.
    Renew { id: Uuid, file: PathBuf },
    /// Print where the kept copy of a document is.
    Locate { id: Uuid },
    /// Delete a document from the library, with every version kept. The file it came from stays.
    Remove {
        id: Uuid,
        #[arg(long, required = true)]
        accept: bool,
    },
}

fn line(document: &Document) -> String {
    format!(
        "{}  {}  {} bytes, {} earlier version(s)",
        document.id,
        document.title.escape_debug(),
        document.bytes,
        document.earlier.len()
    )
}

pub(super) fn run(project: &Project, command: LibraryCommand) -> Result<(), Box<dyn Error>> {
    match command {
        LibraryCommand::Add { file } => println!("{}", line(&library::add(project, &file)?)),
        LibraryCommand::List => {
            let library = project.library()?;
            for document in &library.documents {
                println!("{}", line(document));
            }
            for name in library.unreadable {
                eprintln!("{}: cannot be read, left as it is", name.escape_debug());
            }
        }
        LibraryCommand::Show { id } => {
            let document = project.document(id)?;
            super::print_json(&library::text(project, &document)?)?;
        }
        LibraryCommand::Find { query } => {
            let documents = project.library()?.documents;
            let mut read = Vec::with_capacity(documents.len());
            for document in &documents {
                let sections = library::text(project, document)?.sections;
                let cut = passages(&sections, library::CUT);
                read.push((sections, cut));
            }
            let all: Vec<_> = read
                .iter()
                .map(|(text, cut)| (&text[..], &cut[..]))
                .collect();
            for (at, passage) in rank(&all, &query).into_iter().take(SHOWN) {
                let section = &read[at].0[passage.section - 1];
                let page = section.page.map(|page| format!("page {page}"));
                let place: Vec<_> = section.headings.iter().cloned().chain(page).collect();
                println!(
                    "{}  {}\n  {}",
                    documents[at].title.escape_debug(),
                    place.join(" > ").escape_debug(),
                    passage.text.trim().escape_debug()
                );
            }
        }
        LibraryCommand::Renew { id, file } => {
            let known = project.document(id)?;
            let renewed = library::renew(project, id, &known.sha256, &file)?;
            println!("{}", line(&renewed));
        }
        LibraryCommand::Locate { id } => {
            let document = project.document(id)?;
            let path = project.document_original(id, &document.sha256)?;
            println!("{}", path.display());
        }
        LibraryCommand::Remove { id, .. } => {
            let document = project.document(id)?;
            project.remove_document(id, &document.sha256)?;
            println!("Removed {}", document.title.escape_debug());
        }
    }
    Ok(())
}
