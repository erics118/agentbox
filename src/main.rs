use clap::{Parser, Subcommand};
use std::path::PathBuf;

mod agents;
mod sandbox;

#[derive(Parser)]
#[command(name = "agentbox", version)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Run a coding agent inside an isolated smolvm sandbox
    Run {
        /// Agent profile name from agents.toml (e.g. "claude")
        agent: String,
        /// Project directory to mount read-write at /workspace
        #[arg(long, default_value = ".")]
        project: PathBuf,
        /// Arguments passed verbatim to the agent binary (after `--`)
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    /// Open an interactive shell inside a project's sandbox machine
    Shell {
        /// Agent profile name from agents.toml (e.g. "claude")
        agent: String,
        /// Project directory mounted read-write at /workspace
        #[arg(long, default_value = ".")]
        project: PathBuf,
    },
    /// Stop a project's sandbox machine (the next run will be a quick restart)
    Stop {
        /// Agent profile name from agents.toml (e.g. "claude")
        agent: String,
        /// Project directory whose machine should be stopped
        #[arg(long, default_value = ".")]
        project: PathBuf,
    },
    /// Delete a project's sandbox machine and its persistent state
    Delete {
        /// Agent profile name from agents.toml (e.g. "claude")
        agent: String,
        /// Project directory whose machine should be deleted
        #[arg(long, default_value = ".")]
        project: PathBuf,
        /// Confirm deletion of the persistent machine overlay
        #[arg(long)]
        force: bool,
    },
    /// Delete and recreate a project's machine with the current policy
    Recreate {
        /// Agent profile name from agents.toml (e.g. "claude")
        agent: String,
        /// Project directory whose machine should be recreated
        #[arg(long, default_value = ".")]
        project: PathBuf,
        /// Confirm deletion of the persistent machine overlay
        #[arg(long)]
        force: bool,
    },
}

fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Command::Run {
            agent,
            project,
            args,
        } => sandbox::run_agent(&agent, &project, &args),
        Command::Shell { agent, project } => sandbox::shell(&agent, &project),
        Command::Stop { agent, project } => sandbox::stop(&agent, &project),
        Command::Delete {
            agent,
            project,
            force,
        } => sandbox::delete(&agent, &project, force),
        Command::Recreate {
            agent,
            project,
            force,
        } => sandbox::recreate(&agent, &project, force),
    }
}
