//! Runs the last ant-host-agent that started again, when the agent's unit has failed. systemd runs
//! it, as the agent's `OnFailure=`, from that version's installation.

use std::{path::PathBuf, process::ExitCode};

use ant_host_agent::{
    installation::{roll_back, RollBack},
    systemd::DbusSystemd,
};
use tracing::error;

#[tokio::main]
async fn main() -> ExitCode {
    ant_library::set_global_logs("ant-host-agent-rollback");

    let Ok(install_root) = dotenv::var("ANT_HOST_AGENT_INSTALL_ROOT_DIR") else {
        error!("ANT-ERR-179: no ANT_HOST_AGENT_INSTALL_ROOT_DIR, nothing to roll back");
        return ExitCode::FAILURE;
    };

    match roll_back(&DbusSystemd, &PathBuf::from(install_root)).await {
        Ok(RollBack::Running) => ExitCode::SUCCESS,
        Ok(RollBack::NothingStarted) => ExitCode::FAILURE,
        Err(e) => {
            error!("ANT-ERR-180: rolling back failed: {e:#}");
            ExitCode::FAILURE
        }
    }
}
