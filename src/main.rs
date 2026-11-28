mod build;
mod config;
mod headers;
mod hyprland;
mod ipc;
mod paths;
mod plugin_paths;
mod process;
mod repository;
mod session;
mod state;
mod status;
mod terminal;

use anyhow::Result;
use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(version, about)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Build and publish the configured plugin set without loading it.
    Update,
    /// Apply the last successful snapshot to the current Hyprland session.
    Reload {
        /// Also send a desktop notification on success.
        #[arg(short = 'n', long)]
        notify: bool,
    },
    /// Check headers and show configured, built, and loaded plugin state.
    Status,
}

fn execute(cli: &Cli, runner: &process::Runner) -> Result<()> {
    let paths = paths::Paths::discover()?;
    match cli.command {
        Commands::Update => build::update(&paths, runner),
        Commands::Reload { notify } => {
            let count = session::reload(&paths, runner)?;
            let message = format!("hyprpm-ng: {count} plugin(s) ready");
            println!("{message}");
            if notify {
                hyprland::notify(runner, true, &message);
            }
            Ok(())
        }
        Commands::Status => status::show(&paths, runner),
    }
}

fn main() -> std::process::ExitCode {
    let cli = Cli::parse();
    let runner = match process::Runner::new() {
        Ok(runner) => runner,
        Err(error) => {
            eprintln!("Error: {error:#}");
            return std::process::ExitCode::FAILURE;
        }
    };
    match execute(&cli, &runner) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Error: {error:#}");
            if matches!(cli.command, Commands::Reload { .. }) {
                hyprland::notify(&runner, false, &format!("hyprpm-ng: {error:#}"));
            }
            std::process::ExitCode::FAILURE
        }
    }
}
