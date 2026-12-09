use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;

use aitools_cli::legacy_import::{import_legacy, inspect_legacy};
use aitools_cli::offline_migration::{
    apply_bundle, export_snapshot, export_ztools, init_sandbox, preview_bundle, rollback_sandbox,
};
use aitools_cli::relay_serve::{relay_serve, RelayServeConfig};
use aitools_cli::{
    analyze_logs_dir, audit_plugin, export_error_reports, export_logs, import_diag_to_ztrace,
    init_plugin, migrate_legacy_plugin, pack_plugin, replay_ztrace, serve_mcp_stdio,
    PluginTemplate,
};
use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(name = "aitools", version, about = "aitools developer CLI & harness")]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    Plugin {
        #[command(subcommand)]
        action: PluginCommands,
    },
    /// Offline, non-sensitive configuration/data migration rehearsal; never a live profile.
    Migration {
        #[command(subcommand)]
        action: MigrationCommands,
    },
    Logs {
        #[command(subcommand)]
        action: LogsCommands,
    },
    Mcp {
        #[command(subcommand)]
        action: McpCommands,
    },
    Harness {
        #[command(subcommand)]
        action: HarnessCommands,
    },
    /// Phone relay receiver (`SPEC-018-R5.8`).
    Relay {
        #[command(subcommand)]
        action: RelayCommands,
    },
    Doctor {
        #[arg(long)]
        log_dir: PathBuf,
        /// Export the opt-in error spool as an agent-consumable JSON package.
        #[arg(long)]
        export_errors: bool,
        /// Error export window, e.g. `30m`, `24h` or `7d`.
        #[arg(long, default_value = "24h")]
        since: String,
        /// Error spool directory; defaults to `<log-dir>/../error-reports`.
        #[arg(long)]
        errors_dir: Option<PathBuf>,
        /// Write the package here; without it the JSON is printed to stdout.
        #[arg(long)]
        out: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
enum PluginCommands {
    Init {
        name: String,
        #[arg(long, value_enum, default_value_t = PluginTemplate::NativeUi)]
        template: PluginTemplate,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    Audit {
        dir: PathBuf,
    },
    Pack {
        dir: PathBuf,
        #[arg(long)]
        out: PathBuf,
        #[arg(long)]
        sign: Option<PathBuf>,
    },
    Migrate {
        dir: PathBuf,
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Read-only JSON preflight of v1 directories, ASAR/sidecars, zTools ZPX/ZIP, aitools .atp packs or collections (no runtime parity claim).
    InspectLegacy {
        source: PathBuf,
    },
    /// Materialize one offline v1 directory, ASAR/sidecar, zTools ZPX/ZIP or aitools .atp pack; no registration/execution. Rescan after success.
    ImportLegacy {
        source: PathBuf,
        /// New destination directory; its parent must already exist.
        #[arg(long)]
        out: PathBuf,
    },
}

#[derive(Subcommand)]
enum MigrationCommands {
    /// Export a reviewed version-1 logical JSON snapshot, not a raw database or account profile.
    Export {
        source: PathBuf,
        /// New bundle file; never overwrites existing output.
        #[arg(long)]
        out: PathBuf,
    },
    /// Export explicitly selected zTools single-record JSON files; no live DB access or attachment bytes.
    ExportZtools {
        /// Version-1 selection manifest; raw exports must be adjacent regular files.
        selection: PathBuf,
        /// New R6 bundle file; review non-sensitive values before export.
        #[arg(long)]
        out: PathBuf,
    },
    /// Create a new isolated rehearsal workspace (existing directories are refused).
    InitSandbox {
        #[arg(long)]
        out: PathBuf,
    },
    /// Read-only changes/conflicts and fingerprint; does not open a live database.
    Preview {
        bundle: PathBuf,
        #[arg(long)]
        sandbox: PathBuf,
    },
    /// Apply only to a managed sandbox, retaining the previous generation as a backup.
    Apply {
        bundle: PathBuf,
        #[arg(long)]
        sandbox: PathBuf,
        /// Fingerprint from preview; stale or conflicting previews are refused.
        #[arg(long)]
        expect: String,
    },
    /// Restore the preceding verified generation without deleting backups.
    Rollback {
        #[arg(long)]
        sandbox: PathBuf,
        /// Current generation identifier; refuse if it or its contents changed.
        #[arg(long)]
        expect: String,
    },
}

#[derive(Subcommand)]
enum LogsCommands {
    Export {
        #[arg(long)]
        log_dir: PathBuf,
        #[arg(long)]
        out: PathBuf,
        #[arg(long)]
        zip: bool,
        #[arg(long)]
        trace_id: Option<String>,
    },
    Analyze {
        #[arg(long)]
        log_dir: PathBuf,
    },
}

#[derive(Subcommand)]
enum McpCommands {
    /// Serve MCP tools over newline-delimited JSON-RPC frames on stdin/stdout.
    Serve {
        /// Only `stdio` exists in this build; HTTP / Streamable HTTP is not implemented.
        #[arg(
            long,
            default_value = "stdio",
            value_parser = clap::builder::PossibleValuesParser::new(["stdio"]),
            help = "Transport to serve on. Only `stdio` is implemented; `http` is roadmap, \
                    so any other value is rejected here instead of starting a session."
        )]
        transport: String,
    },
}

#[derive(Subcommand)]
enum HarnessCommands {
    Replay {
        file: PathBuf,
        #[arg(long)]
        assert_no_anomalies: bool,
    },
    ImportDiag {
        zip: PathBuf,
        #[arg(long)]
        out: PathBuf,
        #[arg(long)]
        trace_id: Option<String>,
    },
}

#[derive(Subcommand)]
enum RelayCommands {
    /// Receive TBox items on a private address and print them as JSON lines.
    Serve {
        /// Private address to bind, e.g. 192.168.1.20:47815 (0.0.0.0 and public IPs are refused).
        #[arg(long)]
        bind: SocketAddr,
        /// Private host written into the QR instead (10.0.2.2 for the Android emulator).
        #[arg(long)]
        advertise_host: Option<IpAddr>,
        /// Directory for relayed images (default: the system temp dir + `aitools-relay`).
        #[arg(long)]
        scratch_dir: Option<PathBuf>,
        /// Keep the desktop key and pins in memory only (tests).
        #[arg(long)]
        ephemeral: bool,
        /// Exit after this many connections.
        #[arg(long)]
        max_sessions: Option<usize>,
        /// clipboard-history LMDB dir for opt-in clip sync (SPEC-018-R11); quit the app first.
        #[arg(long)]
        clip_db: Option<PathBuf>,
        /// Telemetry dir for cross-device activity records (SPEC-018-R2); no payloads are logged.
        #[arg(long)]
        activity_log: Option<PathBuf>,
    },
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cli = Cli::parse();
    match cli.command {
        Commands::Plugin { action } => match action {
            PluginCommands::Init {
                name,
                template,
                dir,
            } => {
                let target = dir.unwrap_or_else(|| PathBuf::from(&name));
                init_plugin(&target, &name, template)?;
                println!("Initialized plugin at {}", target.display());
            }
            PluginCommands::Audit { dir } => {
                let report = audit_plugin(&dir)?;
                println!("{}", serde_json::to_string_pretty(&report)?);
            }
            PluginCommands::Pack { dir, out, sign } => {
                let id = pack_plugin(&dir, &out, sign.as_deref())?;
                println!("Packed {id} -> {}", out.display());
            }
            PluginCommands::Migrate { dir, out } => {
                let report = migrate_legacy_plugin(&dir, out.as_deref())?;
                println!("{}", serde_json::to_string_pretty(&report)?);
            }
            PluginCommands::InspectLegacy { source } => {
                let report = inspect_legacy(&source)?;
                println!("{}", serde_json::to_string_pretty(&report)?);
            }
            PluginCommands::ImportLegacy { source, out } => {
                let report = import_legacy(&source, &out)?;
                println!("{}", serde_json::to_string_pretty(&report)?);
            }
        },
        Commands::Migration { action } => match action {
            MigrationCommands::Export { source, out } => {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&export_snapshot(&source, &out)?)?
                );
            }
            MigrationCommands::ExportZtools { selection, out } => {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&export_ztools(&selection, &out)?)?
                );
            }
            MigrationCommands::InitSandbox { out } => {
                println!("{}", serde_json::to_string_pretty(&init_sandbox(&out)?)?);
            }
            MigrationCommands::Preview { bundle, sandbox } => {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&preview_bundle(&bundle, &sandbox)?)?
                );
            }
            MigrationCommands::Apply {
                bundle,
                sandbox,
                expect,
            } => {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&apply_bundle(&bundle, &sandbox, &expect)?)?
                );
            }
            MigrationCommands::Rollback { sandbox, expect } => {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&rollback_sandbox(&sandbox, &expect)?)?
                );
            }
        },
        Commands::Logs { action } => match action {
            LogsCommands::Export {
                log_dir,
                out,
                zip,
                trace_id,
            } => {
                let summary = export_logs(log_dir, &out, zip, trace_id)?;
                println!("{}", serde_json::to_string_pretty(&summary)?);
            }
            LogsCommands::Analyze { log_dir } => {
                let report = analyze_logs_dir(log_dir)?;
                println!("{}", serde_json::to_string_pretty(&report)?);
            }
        },
        Commands::Mcp { action } => match action {
            // SPEC-009-R3d: `--transport` is validated while parsing, so the only value that
            // can reach this arm is `stdio`. An unusable name is a usage error (exit 2) with an
            // empty stdout, never a session that starts and then disappears.
            McpCommands::Serve { transport: _ } => {
                serve_mcp_stdio()?;
            }
        },
        Commands::Harness { action } => match action {
            HarnessCommands::Replay {
                file,
                assert_no_anomalies,
            } => {
                let report = replay_ztrace(&file, assert_no_anomalies)?;
                println!("{}", serde_json::to_string_pretty(&report)?);
            }
            HarnessCommands::ImportDiag { zip, out, trace_id } => {
                let count = import_diag_to_ztrace(&zip, &out, trace_id.as_deref())?;
                println!("Imported {count} trace records -> {}", out.display());
            }
        },
        Commands::Relay { action } => match action {
            RelayCommands::Serve {
                bind,
                advertise_host,
                scratch_dir,
                ephemeral,
                max_sessions,
                clip_db,
                activity_log,
            } => {
                let config = RelayServeConfig {
                    advertise_host,
                    scratch_dir: scratch_dir
                        .unwrap_or_else(|| std::env::temp_dir().join("aitools-relay")),
                    max_sessions,
                    clip_db,
                    activity_log,
                };
                relay_serve(bind, ephemeral, &config)?;
            }
        },
        Commands::Doctor {
            log_dir,
            export_errors,
            since,
            errors_dir,
            out,
        } => {
            if export_errors {
                let dir = errors_dir.unwrap_or_else(|| {
                    log_dir
                        .parent()
                        .map(|parent| parent.join("error-reports"))
                        .unwrap_or_else(|| log_dir.join("error-reports"))
                });
                let export = export_error_reports(dir, &since, out.as_deref())?;
                if out.is_none() {
                    println!("{}", serde_json::to_string_pretty(&export)?);
                }
            } else {
                let report = analyze_logs_dir(log_dir)?;
                println!("{}", serde_json::to_string_pretty(&report)?);
            }
        }
    }
    Ok(())
}
