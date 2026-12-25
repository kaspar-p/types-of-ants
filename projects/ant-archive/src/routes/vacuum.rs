//! Frees space on storage nodes. Deleting a key only marks its object deletable, so this purges
//! the shards of objects that no key points to, and blobs that no placement points to (left by
//! failed uploads).
//!
//! It's a reconciliation loop: each pass moves the nodes towards what the database says should
//! be on them, and anything it can't do (a node is offline, data is still inside the grace
//! period) is picked up by a later pass.

use std::collections::{HashMap, HashSet};

use axum::{Json, Router, extract::State, routing::post};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tower::ServiceBuilder;
use tower_http::catch_panic::CatchPanicLayer;
use tracing::{info, warn};

use crate::{
    AntArchiveError, AntArchiveState,
    auth::BearerClaims,
    placement::{HashRingNode, resolve_storage_node_clients},
};

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct VacuumReport {
    /// Another instance holds the vacuum lease.
    pub already_running: bool,
    /// Nothing changed since the last vacuum, and it left nothing to retry.
    pub skipped: bool,
    pub placements_purged: usize,
    pub orphans_deleted: usize,
    /// ant-archive-db's rows of what's purged: placements, shards, chunks, objects and keys.
    pub rows_deleted: u64,
    /// Unreferenced placements and blobs still inside the grace period.
    pub deferred: usize,
    /// Deletes that failed. The next vacuum retries them.
    pub failures: Vec<String>,
    /// Placements and orphans not tried, their node having failed 3 deletes in a row. The next
    /// vacuum tries them again.
    pub skipped_unreachable: usize,
}

const LIST_PAGE_SIZE: usize = 1000;

/// Failed requests in a row after which a node is skipped for the rest of the pass: a node that's
/// down would otherwise fail every one of its deletes, each waiting out its request.
const FAILURES_UNTIL_SKIPPED: usize = 3;

/// Each node's failed requests in a row this pass. A success resets it, so a blip doesn't skip a
/// node that's up.
#[derive(Default)]
struct FailuresInARow(HashMap<String, usize>);

impl FailuresInARow {
    fn skipped(&self, node: &HashRingNode) -> bool {
        self.0.get(&node.node_id).copied().unwrap_or(0) >= FAILURES_UNTIL_SKIPPED
    }

    fn succeeded(&mut self, node: &HashRingNode) {
        self.0.remove(&node.node_id);
    }

    fn failed(&mut self, node: &HashRingNode) {
        *self.0.entry(node.node_id.clone()).or_default() += 1;
    }
}

const JOB_ID: &str = "vacuum";

/// Long enough for a pass to finish. If an instance dies mid-pass, another takes over after
/// this.
const LEASE_SECONDS: i64 = 60 * 60;

pub async fn vacuum(state: &AntArchiveState) -> Result<VacuumReport, AntArchiveError> {
    let Some(lease) = state
        .db
        .acquire_job_lease(JOB_ID, &state.instance_id, LEASE_SECONDS)
        .await?
    else {
        return Ok(VacuumReport {
            already_running: true,
            ..Default::default()
        });
    };

    // Read before doing anything, so activity during this pass makes the next one run.
    let activity = state.db.last_activity().await?;
    if lease.last_run_clean && lease.last_activity == activity {
        state
            .db
            .release_job_lease(JOB_ID, &state.instance_id, activity, true)
            .await?;
        return Ok(VacuumReport {
            skipped: true,
            ..Default::default()
        });
    }

    let result = run_pass(state).await;

    // The pass deletes rows, which can take the newest timestamp with them, and a client only
    // ever adds newer ones: lower than before is the pass's own doing, and is what the next pass
    // reads if nothing happens. Higher is a client's, during the pass, so the next one runs.
    let activity = activity.min(state.db.last_activity().await?);

    // A pass that errored part-way isn't clean, so the next one doesn't skip.
    let clean = matches!(&result, Ok(r) if r.deferred == 0 && r.failures.is_empty());
    state
        .db
        .release_job_lease(JOB_ID, &state.instance_id, activity, clean)
        .await?;

    result
}

async fn run_pass(state: &AntArchiveState) -> Result<VacuumReport, AntArchiveError> {
    let mut report = VacuumReport::default();
    let nodes: HashMap<String, HashRingNode> = resolve_storage_node_clients(state)
        .await?
        .into_iter()
        .map(|n| (n.node_id.clone(), n))
        .collect();

    let mut failures = FailuresInARow::default();
    purge_unreferenced_placements(state, &nodes, &mut failures, &mut report).await?;
    for node in nodes.values() {
        delete_orphans(state, node, &mut failures, &mut report).await?;
    }
    report.rows_deleted = state
        .db
        .delete_purged_rows(state.vacuum_grace.num_seconds())
        .await?;

    info!(
        "Vacuum purged {} placements and {} orphans, deleted {} rows, deferred {}, {} failures, {} skipped on unreachable nodes",
        report.placements_purged,
        report.orphans_deleted,
        report.rows_deleted,
        report.deferred,
        report.failures.len(),
        report.skipped_unreachable
    );

    Ok(report)
}

async fn purge_unreferenced_placements(
    state: &AntArchiveState,
    nodes: &HashMap<String, HashRingNode>,
    failures: &mut FailuresInARow,
    report: &mut VacuumReport,
) -> Result<(), AntArchiveError> {
    let placements = state
        .db
        .list_unreferenced_placements(state.vacuum_grace.num_seconds())
        .await?;

    for placement in placements {
        if !placement.due {
            report.deferred += 1;
            continue;
        }

        let Some(node) = nodes.get(&placement.storage_node_id) else {
            let failure = format!(
                "ANT-ERR-145: node {} for placement {} is not in service discovery",
                placement.storage_node_id, placement.placement_id
            );
            warn!("{failure}");
            report.failures.push(failure);
            continue;
        };

        if failures.skipped(node) {
            report.skipped_unreachable += 1;
            continue;
        }

        // Already gone (Ok(false)) is as good as deleted.
        match node.client.delete(&placement.storage_key).await {
            Ok(_) => {
                failures.succeeded(node);
                state.db.delete_placement(&placement.placement_id).await?;
                report.placements_purged += 1;
            }
            Err(e) => {
                let failure = format!(
                    "ANT-ERR-146: deleting {} from {}: {e}",
                    placement.storage_key, node
                );
                warn!("{failure}");
                report.failures.push(failure);
                failures.failed(node);
            }
        }
    }

    Ok(())
}

async fn delete_orphans(
    state: &AntArchiveState,
    node: &HashRingNode,
    failures: &mut FailuresInARow,
    report: &mut VacuumReport,
) -> Result<(), AntArchiveError> {
    if failures.skipped(node) {
        return Ok(());
    }

    // Fetched before listing, so a blob placed during the listing is newer than the grace
    // period rather than missing from this set.
    let placed: HashSet<String> = state
        .db
        .list_storage_keys_on_node(&node.node_id)
        .await?
        .iter()
        .map(|key| base16ct::lower::encode_string(&Sha256::digest(key.as_bytes())))
        .collect();
    let cutoff = Utc::now() - state.vacuum_grace;

    let mut after: Option<String> = None;
    loop {
        let page = match node
            .client
            .list_blobs(after.as_deref(), LIST_PAGE_SIZE, None)
            .await
        {
            Ok(page) => page,
            Err(e) => {
                let failure = format!("ANT-ERR-147: listing {}: {e}", node);
                warn!("{failure}");
                report.failures.push(failure);
                failures.failed(node);
                return Ok(());
            }
        };

        for blob in page.blobs {
            if placed.contains(&blob.hash) {
                continue;
            }
            // An upload writes its blob before recording the placement.
            if blob.modified >= cutoff {
                report.deferred += 1;
                continue;
            }
            if failures.skipped(node) {
                report.skipped_unreachable += 1;
                continue;
            }

            match node.client.delete_blob_by_hash(&blob.hash).await {
                Ok(_) => {
                    failures.succeeded(node);
                    report.orphans_deleted += 1;
                }
                Err(e) => {
                    let failure = format!(
                        "ANT-ERR-148: deleting orphan {} from {}: {e}",
                        blob.hash, node
                    );
                    warn!("{failure}");
                    report.failures.push(failure);
                    failures.failed(node);
                }
            }
        }

        match page.next {
            Some(next) => after = Some(next),
            None => return Ok(()),
        }
    }
}

async fn post_vacuum(
    State(state): State<AntArchiveState>,
    _auth: BearerClaims,
) -> Result<Json<VacuumReport>, AntArchiveError> {
    Ok(Json(vacuum(&state).await?))
}

pub fn make_routes(state: AntArchiveState) -> Router {
    use ant_library::routes::Routes;

    Routes::new()
        .post("/", post(post_vacuum))
        .build()
        .with_state(state)
        .layer(
            ServiceBuilder::new()
                .layer(ant_library::middleware::http_log_layer())
                .layer(CatchPanicLayer::custom(
                    ant_library::middleware::catch_panic,
                ))
                .layer(ServiceBuilder::new().layer(axum::middleware::from_fn(
                    ant_library::middleware::print_request_response,
                ))),
        )
}
