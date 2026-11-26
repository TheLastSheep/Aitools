use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;

use aitools_cli::relay_serve::{relay_serve, RelayServeConfig};
use aitools_cli::{
    analyze_logs_dir, audit_plugin, export_logs, import_diag_to_ztrace, init_plugin,
    migrate_legacy_plugin, pack_plugin, replay_ztrace, serve_mcp_stdio, PluginTemplate,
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
    Serve {
        #[arg(long, default_value = "stdio")]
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
            McpCommands::Serve { transport } => {
                if transport != "stdio" {
                    return Err(format!("unsupported transport '{transport}'; use stdio").into());
                }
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
        Commands::Doctor { log_dir } => {
            let report = analyze_logs_dir(log_dir)?;
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
    }
    Ok(())
}
