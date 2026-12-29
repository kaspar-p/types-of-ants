use ant_data_farm::AntDataFarmClient;
use ant_library::routes::Routes;
use ant_library::sd::reader::ServiceDiscovery;
use ant_library::{clock::Clock, rng::Rng};
use axum::{
    extract::{FromRef, State},
    Router,
};
use std::{path::PathBuf, sync::Arc};

use crate::clients::github::GitHubStats;
use crate::{
    clients::{email::EmailSender, sms::SmsSender},
    metrics::Metrics,
    released_ants::ReleasedAnts,
    x_ant::XAntNames,
};

#[derive(Clone, FromRef)]
pub struct InnerApiState {
    /// Where static assets (JS, CSS) are stored.
    pub static_dir: PathBuf,

    /// What /api/version answers, the deployed commit's number, read once at startup.
    pub version: String,

    pub sd: Arc<ServiceDiscovery>,
    pub dao: Arc<AntDataFarmClient>,
    /// Where each response's x-ant header comes from.
    pub x_ant: Arc<XAntNames>,
    /// The released ants, their count and the latest release's, from memory.
    pub released: Arc<ReleasedAnts>,
    pub sms: Arc<dyn SmsSender>,
    pub email: Arc<dyn EmailSender>,
    pub github: Arc<dyn GitHubStats>,

    pub rng: Arc<dyn Rng>,
    pub clock: Arc<dyn Clock>,

    pub metrics: Metrics,
}

pub type ApiState = State<InnerApiState>;
pub type ApiRouter = Router<InnerApiState>;
pub type ApiRoutes = Routes<InnerApiState>;
