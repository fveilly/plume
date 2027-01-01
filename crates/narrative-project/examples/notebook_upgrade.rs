//! Uses what the notebook gained since 0.3.0 on a copy of a synthetic project, so that the version
//! before can be tried on it: `notebook_upgrade <project>`.

use narrative_project::{
    Project,
    notebook::{NoteDraft, ShelfChange},
};
use serde_json::json;
use uuid::Uuid;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = std::env::args().nth(1).ok_or("give a project")?;
    let project = Project::open(root.as_ref())?;
    let draft = |body: &str| serde_json::from_value::<NoteDraft>(json!({"body": body}));
    let folder = Uuid::new_v4();
    let mut made = Vec::new();
    for size in [64 * 1024 + 1, 200 * 1024, 512 * 1024] {
        made.push(project.create_note(Uuid::new_v4(), draft(&"é".repeat(size / 2))?)?);
    }
    let binned = project.create_note(Uuid::new_v4(), draft("BINNED_MARKER")?)?;
    project.bin_note(&binned.reference())?;
    let first = project.create_note(Uuid::new_v4(), draft(&"Une page. ".repeat(100))?)?;
    project.update_note(&first.reference(), draft("Une ligne.")?)?;
    project.arrange_notes(vec![
        ShelfChange::AddFolder {
            id: folder,
            name: "Intrigue".into(),
            parent: None,
        },
        ShelfChange::File {
            notes: made.iter().map(|note| note.note.id).collect(),
            folder: Some(folder),
        },
    ])?;
    println!(
        "{}",
        json!({"notes": project.notebook()?.notes.len(), "unreadable": project.notebook()?.unreadable})
    );
    Ok(())
}
