use crate::print_json;
use narrative_context::specialist::{Spec, compile};
use narrative_core::ContentHash;
use narrative_project::{
    Project,
    specialist::{Grants, Permission, Permissions},
};
use narrative_workflows::specialist::{self, AuthorDecision, Disposition};
use std::{error::Error, path::PathBuf};
use uuid::Uuid;

#[derive(clap::Args)]
pub(super) struct Args {
    #[command(flatten)]
    scope: ScopeArgs,
    #[arg(long, required = true)]
    dry_run: bool,
}

#[derive(clap::Args)]
pub(super) struct ScopeArgs {
    /// Built-in role ID or a definition from specialists/<role>.json in this project.
    #[arg(long)]
    pub(super) role: String,
    /// Exact scene and author selections as JSON.
    #[arg(long)]
    spec: PathBuf,
    /// Allow the role to use the exact approved decisions selected in this preview.
    #[arg(long)]
    allow_intent: bool,
    /// Allow the role to read the project style guide in an author preview.
    #[arg(long)]
    allow_style: bool,
    /// Allow only eligible neighboring prose and explicitly selected voice examples.
    #[arg(long)]
    allow_prose_context: bool,
}

pub(super) fn preview(project: &Project, args: Args) -> Result<(), Box<dyn Error>> {
    let args = args.scope;
    let spec = args.read_spec(project)?;
    let role = project.load_specialist(&args.role)?;
    let (host, author) = args.permissions();
    let grants = Grants {
        host: &host,
        project: &host,
        author: &author,
    };
    print_json(&compile(project, &role, &spec, grants)?)
}

impl ScopeArgs {
    pub(super) fn read_spec(&self, project: &Project) -> Result<Spec, Box<dyn Error>> {
        Ok(serde_json::from_str(&project.read_local_text(&self.spec)?)?)
    }

    pub(super) fn permissions(&self) -> (Permissions, Permissions) {
        let host = Permissions::from([
            Permission::ReadAuthorizedScope,
            Permission::ReportFinding,
            Permission::ReadStyle,
            Permission::ReadApprovedIntent,
            Permission::ReadAuthorizedProseContext,
        ]);
        let mut author =
            Permissions::from([Permission::ReadAuthorizedScope, Permission::ReportFinding]);
        for (allowed, permission) in [
            (self.allow_intent, Permission::ReadApprovedIntent),
            (self.allow_style, Permission::ReadStyle),
            (
                self.allow_prose_context,
                Permission::ReadAuthorizedProseContext,
            ),
        ] {
            if allowed {
                author.insert(permission);
            }
        }
        // The local preview operates under the default project capability policy.
        // Record-level visibility still applies inside compilation.
        (host, author)
    }
}

#[derive(clap::Subcommand)]
pub(super) enum Command {
    /// List built-in and project-local specialist definitions.
    Catalog,
    /// Stage findings from a bounded local fixture after reviewing the exact request.
    RunMock {
        #[command(flatten)]
        scope: ScopeArgs,
        #[arg(long)]
        approve_request: ContentHash,
        #[arg(long)]
        reply: PathBuf,
    },
    /// List saved specialist runs.
    List,
    /// Inspect evidence, decisions and proposals, including historical records.
    Show { run: Uuid },
    /// Record the author's decision on an exact finding.
    Decide {
        run: Uuid,
        #[arg(long)]
        finding: ContentHash,
        #[arg(long, value_enum)]
        disposition: DecisionArg,
        #[arg(long, default_value = "author")]
        actor: String,
        #[arg(long)]
        reason: Option<String>,
    },
    /// Stage an author-supplied replacement for the exact accepted evidence span.
    ProposeRepair {
        run: Uuid,
        #[arg(long)]
        finding: ContentHash,
        #[arg(long)]
        decision: ContentHash,
        #[arg(long)]
        from: PathBuf,
    },
    /// Apply a reviewed repair to its exact source revision.
    ApplyRepair {
        run: Uuid,
        #[arg(long)]
        repair: ContentHash,
        #[arg(long)]
        result: ContentHash,
        #[arg(long, required = true)]
        accept: bool,
    },
}

#[derive(Clone, Copy, clap::ValueEnum)]
pub(super) enum DecisionArg {
    Accept,
    Intentional,
    Dismiss,
    Defer,
}

pub(super) fn run(project: &Project, command: Command) -> Result<(), Box<dyn Error>> {
    match command {
        Command::Catalog => print_json(&project.specialist_catalog()?),
        Command::RunMock {
            scope,
            approve_request,
            reply,
        } => {
            let (host, author) = scope.permissions();
            let grants = Grants {
                host: &host,
                project: &host,
                author: &author,
            };
            print_json(&specialist::run_mock(
                project,
                &scope.role,
                scope.read_spec(project)?,
                grants,
                &approve_request,
                &project.read_local_text(&reply)?,
            )?)
        }
        Command::List => print_json(&specialist::list(project)?),
        Command::Show { run } => print_json(&specialist::show(project, run)?),
        Command::Decide {
            run,
            finding,
            disposition,
            actor,
            reason,
        } => {
            let disposition = match disposition {
                DecisionArg::Accept => Disposition::Accept,
                DecisionArg::Intentional => Disposition::Intentional,
                DecisionArg::Dismiss => Disposition::Dismiss,
                DecisionArg::Defer => Disposition::Defer,
            };
            print_json(&specialist::decide(
                project,
                run,
                AuthorDecision {
                    finding,
                    disposition,
                    actor,
                    reason,
                },
            )?)
        }
        Command::ProposeRepair {
            run,
            finding,
            decision,
            from,
        } => print_json(&specialist::propose_repair(
            project,
            run,
            &finding,
            &decision,
            project.read_local_text(&from)?,
        )?),
        Command::ApplyRepair {
            run,
            repair,
            result,
            ..
        } => print_json(&specialist::apply_repair(project, run, &repair, &result)?),
    }
}
