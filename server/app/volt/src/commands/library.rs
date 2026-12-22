use anyhow::Result;
use clap::{Args, Subcommand};
use volt_model::identity::ids::LibraryId;
use volt_server_core::App;
use volt_server_core::library::commands::AddLibraryRoot;

#[derive(Debug, Clone, Args)]
pub struct LibraryArgs {
    #[command(subcommand)]
    pub command: Option<LibraryCommand>,
}

#[derive(Debug, Clone, Subcommand)]
pub enum LibraryCommand {
    /// List your libraries with their ids and folders.
    List,
    /// Add a folder as a new library.
    Add(AddLibraryArgs),
    /// List the files found in your libraries and how far each has got.
    Ingest(ListIngestArgs),
    /// Look through one library for new, changed, moved and missing files.
    Scan(ScanLibraryArgs),
    /// Read the length, video and audio details of files that are still waiting.
    Probe(ProbeLibraryArgs),
    /// Look up titles, descriptions and other details for files that are still waiting.
    ResolveMetadata(ResolveMetadataArgs),
}

#[derive(Debug, Clone, Args)]
pub struct AddLibraryArgs {
    /// The name to show for the library.
    #[arg(long)]
    pub name: String,
    /// The folder that holds the media files.
    #[arg(long)]
    pub path: String,
}

#[derive(Debug, Clone, Args)]
pub struct ListIngestArgs {
    /// Only list files in this library, by id. `volt library list` shows the ids.
    #[arg(long)]
    pub root_id: Option<String>,
}

#[derive(Debug, Clone, Args)]
pub struct ScanLibraryArgs {
    /// The id of the library to scan. `volt library list` shows the ids.
    #[arg(long)]
    pub root_id: String,
}

#[derive(Debug, Clone, Args)]
pub struct ProbeLibraryArgs {
    /// The most files to read in this run.
    #[arg(long, default_value_t = 32)]
    pub limit: u32,
}

#[derive(Debug, Clone, Args)]
pub struct ResolveMetadataArgs {
    /// The most files to look up in this run.
    #[arg(long, default_value_t = 64)]
    pub limit: u32,
}

pub fn run(app: &App, args: LibraryArgs) -> Result<()> {
    let actor = app.system_actor();
    let action_context = app.cli_action_context();
    match args.command.unwrap_or(LibraryCommand::List) {
        LibraryCommand::List => {
            for root in app.library_roots(&actor)? {
                println!("{} {} {}", root.id.0, root.name, root.path);
            }
        }
        LibraryCommand::Add(add) => {
            let root = app.add_library_root_with_action(
                &action_context,
                &actor,
                AddLibraryRoot {
                    name: add.name,
                    path: add.path,
                    collection_type: None,
                },
            )?;
            println!("{} {} {}", root.id.0, root.name, root.path);
        }
        LibraryCommand::Ingest(list) => {
            let root_id = list.root_id.as_deref().map(str::parse).transpose()?;
            for candidate in app.library_ingest_candidates(&actor, root_id)? {
                println!(
                    "{} {} {} {} {}",
                    candidate.id,
                    candidate.media_source.id,
                    candidate.ingest_status.as_str(),
                    candidate.metadata_status.as_str(),
                    candidate.media_source.path
                );
            }
        }
        LibraryCommand::Scan(scan) => {
            let root_id = scan.root_id.parse::<LibraryId>()?;
            let report = app.scan_library_root_with_action(&action_context, &actor, root_id)?;
            println!(
                "{} {} {} {} {} {} {}",
                report.root_id,
                report.discovered_sources,
                report.moved_sources,
                report.changed_sources,
                report.unavailable_sources,
                report.unchanged_sources,
                report.pending_probe_sources
            );
        }
        LibraryCommand::ResolveMetadata(resolve) => {
            let report = app.resolve_pending_library_metadata_with_action(
                &action_context,
                &actor,
                resolve.limit,
            )?;
            println!("{report:#?}");
        }
        LibraryCommand::Probe(probe) => {
            let report = app.probe_pending_library_sources_with_action(
                &action_context,
                &actor,
                probe.limit,
            )?;
            println!(
                "{} {} {} {}",
                report.attempted_sources,
                report.succeeded_sources,
                report.failed_sources,
                report
                    .last_probed_source_id
                    .map(|id| id.to_string())
                    .unwrap_or_else(|| "-".to_string())
            );
        }
    }

    Ok(())
}
