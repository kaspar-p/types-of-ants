//! The fleet's hosts themselves, rather than what runs on them.

pub mod apply_boot_unit;
pub mod apply_grub_file;
pub(crate) mod images;
pub mod probe;
pub(crate) mod remote;

#[derive(clap::Args)]
pub struct SystemCmd {
    #[command(subcommand)]
    action: Action,
}

#[derive(clap::Subcommand)]
enum Action {
    Probe(probe::ProbeCmd),
    ApplyBootUnit(apply_boot_unit::ApplyBootUnitCmd),
    ApplyGrubFile(apply_grub_file::ApplyGrubFileCmd),
}

pub async fn system(cmd: SystemCmd) -> Result<(), anyhow::Error> {
    match cmd.action {
        Action::Probe(cmd) => probe::probe(cmd).await,
        Action::ApplyBootUnit(cmd) => apply_boot_unit::apply_boot_unit(cmd).await,
        Action::ApplyGrubFile(cmd) => apply_grub_file::apply_grub_file(cmd).await,
    }
}
