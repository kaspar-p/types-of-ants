//! The fleet's hosts themselves, rather than what runs on them.

pub mod probe;

#[derive(clap::Args)]
pub struct SystemCmd {
    #[command(subcommand)]
    action: Action,
}

#[derive(clap::Subcommand)]
enum Action {
    Probe(probe::ProbeCmd),
}

pub async fn system(cmd: SystemCmd) -> Result<(), anyhow::Error> {
    match cmd.action {
        Action::Probe(cmd) => probe::probe(cmd).await,
    }
}
