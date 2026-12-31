mod dao;

pub use crate::dao::dao_trait::DaoTrait;
pub use crate::dao::daos::ant_texts;
pub use crate::dao::daos::ants;
use crate::dao::daos::api_tokens::ApiTokensDao;
use crate::dao::daos::github_stats::GitHubStatsDao;
pub use crate::dao::daos::hosts;
pub use crate::dao::daos::newsletter;
pub use crate::dao::daos::phone_number_campaigns;
pub use crate::dao::daos::releases;
pub use crate::dao::daos::tweets;
pub use crate::dao::daos::twilio_webhooks;
pub use crate::dao::daos::users;
pub use crate::dao::daos::verifications;
pub use crate::dao::daos::web_actions;

use crate::dao::daos::{
    ant_texts::AntTextsDao, ants::AntsDao, hosts::HostsDao, newsletter::NewsletterDao,
    phone_number_campaigns::PhoneNumberCampaignsDao, releases::ReleasesDao, tweets::TweetsDao,
    twilio_webhooks::TwilioWebhooksDao, users::UsersDao, verifications::VerificationsDao,
    web_actions::WebActionsDao,
};
use ant_library::db::{
    database_connection, database_connection_discovered, ConnectionPool, DatabaseConfig,
    TypesOfAntsDatabase,
};
use ant_library::sd::reader::ServiceDiscovery;
use std::path::PathBuf;
use std::sync::Arc;
use tracing::info;

pub struct AntDataFarmClient {
    /// The pool every DAO queries through, for its metrics, see Telemetry::register_pool.
    pub pool: Arc<ConnectionPool>,
    pub ants: AntsDao,
    pub ant_texts: AntTextsDao,
    pub releases: ReleasesDao,
    pub users: UsersDao,
    pub api_tokens: ApiTokensDao,
    pub verifications: VerificationsDao,
    pub tweets: TweetsDao,
    pub hosts: HostsDao,
    pub web_actions: WebActionsDao,
    pub twilio_webhooks: TwilioWebhooksDao,
    pub newsletter: NewsletterDao,
    pub phone_number_campaigns: PhoneNumberCampaignsDao,
    pub github_stats: GitHubStatsDao,
    // pub deployments: DeploymentsDao,
    // pub metrics: MetricsDao,
    // pub tests: TestsDao,
}

#[async_trait::async_trait]
impl TypesOfAntsDatabase for AntDataFarmClient {
    async fn connect(config: &DatabaseConfig) -> Result<Self, anyhow::Error> {
        let pool = database_connection(config).await?;
        Self::build_from_pool(pool).await
    }
}

impl AntDataFarmClient {
    /// Connect via Consul service discovery. The pool re-resolves "ant-data-farm" on every
    /// new connection and recycles connections automatically when the endpoint changes.
    pub async fn connect_discovered(
        sd: Arc<ServiceDiscovery>,
        migration_dirs: Vec<PathBuf>,
    ) -> Result<AntDataFarmClient, anyhow::Error> {
        let pool = database_connection_discovered(sd, "ant-data-farm", migration_dirs).await?;
        Self::build_from_pool(pool).await
    }

    async fn build_from_pool(pool: ConnectionPool) -> Result<AntDataFarmClient, anyhow::Error> {
        info!("Initializing data access layer...");
        let pool: Arc<ConnectionPool> = Arc::new(pool);

        Ok(AntDataFarmClient {
            pool: pool.clone(),
            ants: AntsDao::new(pool.clone()).await?,
            ant_texts: AntTextsDao::new(pool.clone()).await?,
            api_tokens: ApiTokensDao::new(pool.clone()).await?,
            releases: ReleasesDao::new(pool.clone()).await,
            tweets: TweetsDao::new(pool.clone()),
            users: UsersDao::new(pool.clone()).await?,
            verifications: VerificationsDao::new(pool.clone()),
            hosts: HostsDao::new(pool.clone()).await?,
            web_actions: WebActionsDao::new(pool.clone()).await?,
            twilio_webhooks: TwilioWebhooksDao::new(pool.clone()).await?,
            newsletter: NewsletterDao::new(pool.clone()).await?,
            phone_number_campaigns: PhoneNumberCampaignsDao::new(pool.clone()).await?,
            github_stats: GitHubStatsDao::new(pool.clone()).await?,
        })
    }
}
