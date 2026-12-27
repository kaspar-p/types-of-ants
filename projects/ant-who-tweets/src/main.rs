use ant_data_farm::AntDataFarmClient;
use ant_library::{
    sd::{reader::ServiceDiscovery, Role},
    set_global_logs,
};
use ant_who_tweets::{cron_tweet, get_config, metrics::Metrics, scheduled_tweet};
use anyhow::Context;
use chrono::Timelike;
use std::{sync::Arc, time::Duration};
use tokio_cron_scheduler::{Job, JobScheduler};
use tracing::info;

#[tokio::main]
async fn main() -> Result<(), anyhow::Error> {
    set_global_logs("ant-who-tweets");

    let mut telemetry = ant_library::metrics::Telemetry::new("ant-who-tweets");
    let metrics = telemetry.register(Metrics::register);
    telemetry.serve().await?;

    let scheduler = JobScheduler::new().await?;

    // Midnight UTC is 8pm EST is 6pm MST
    let utc_hour_to_tweet = 0;

    info!(
        "Starting up! Local hour: {}, hour to tweet: {}",
        chrono::offset::Local::now().hour(),
        utc_hour_to_tweet
    );

    let config = get_config().expect("Getting environment variables failed!");
    info!("Tweeting on behalf of @{}", config.twitter.handle);

    // ant-data-farm, found in Consul like ant-on-the-web finds it.
    let sd = ServiceDiscovery::new(
        dotenv::var("ANT_MATCHMAKER_HTTP_PORT")
            .context("ANT_MATCHMAKER_HTTP_PORT")?
            .parse()?,
        Role::from_env()?,
    );
    let client = Arc::new(AntDataFarmClient::connect_discovered(Arc::new(sd), vec![]).await?);

    scheduler
        .add(
            // 6pm MST is midnight UTC
            Job::new_async(
                format!("0 0 {} * * *", utc_hour_to_tweet).as_str(),
                move |_, __| {
                    let (metrics, client) = (metrics.clone(), client.clone());
                    Box::pin(async move {
                        info!("Entering cron_tweet()...");
                        scheduled_tweet(&metrics, async {
                            cron_tweet(get_config()?, &client).await
                        })
                        .await;
                    })
                },
            )?,
        )
        .await?;

    // Start the scheduler
    scheduler.start().await?;

    loop {
        info!("Sleeping 1800 seconds...");
        tokio::time::sleep(Duration::from_secs(1800)).await;
    }
}
