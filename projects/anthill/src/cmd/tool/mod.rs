//! Tools for operating the typesofants fleet, like reading and writing prod's dashboards.

pub mod ant_monitor;

#[derive(clap::Args)]
pub struct ToolCmd {
    #[command(subcommand)]
    tool: Tool,
}

#[derive(clap::Subcommand)]
enum Tool {
    AntMonitor(ant_monitor::AntMonitorCmd),
}

pub async fn tool(cmd: ToolCmd) -> Result<(), anyhow::Error> {
    match cmd.tool {
        Tool::AntMonitor(cmd) => ant_monitor::ant_monitor(cmd).await,
    }
}
