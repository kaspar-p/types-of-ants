use std::{env::args, sync::Arc};

use ant_library::sd::{reader::ServiceDiscovery, Role};
use ant_zookeeper::pipeline_engine::engine::PipelineEngine;
use ant_zookeeper_db::AntZooStorageClient;
use anyhow::Context;

#[tokio::main]
async fn main() -> Result<(), anyhow::Error> {
    // ant-zookeeper-db, in the laptop's own Consul, where `ah dev` registers it.
    let sd = ServiceDiscovery::new(
        dotenv::var("ANT_MATCHMAKER_HTTP_PORT")
            .context("ANT_MATCHMAKER_HTTP_PORT")?
            .parse()?,
        Role::from_env()?,
    );
    let db = AntZooStorageClient::connect_discovered(Arc::new(sd)).await?;

    let engine = PipelineEngine::new(db.pool()).await?;

    let mut args = args();
    args.next();

    let node_id = args.next().expect("first arg undefined");

    let reason = engine.why_blocked(&node_id).await?;

    println!("BLOCKED BECAUSE:");
    println!("{}", serde_json::to_string_pretty(&reason)?);

    Ok(())
}
