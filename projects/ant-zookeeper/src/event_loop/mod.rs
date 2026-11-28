use std::collections::{HashSet, VecDeque};

use ant_zookeeper_db::{AntZooStorageClient, Revision};
use tracing::info;

use crate::event_loop::transition::{
    after, is_deployment_complete, is_doable, transition, DeploymentEvent, Event, Node,
};

pub(crate) mod deploy;
pub(crate) mod migrate_db;
pub mod perform;
pub(crate) mod replicate;
pub(crate) mod route_dns;
pub(crate) mod routes;
pub mod transition;

pub async fn drive_revisions(
    db: &AntZooStorageClient,
    _iterations: i32,
) -> Result<(), anyhow::Error> {
    let revisions = db.list_revisions().await?;

    for (deployment_pipeline_id, _) in db.list_deployment_pipelines().await? {
        drive_pipeline(db, &deployment_pipeline_id, &revisions).await?;
    }

    Ok(())
}

/// The set of actions currently "ready to go" for the given revision in the pipeline.
///
/// Formally, they are the steps `a` such that `next(s) = a`, where `s` is a completed event for that revision.
async fn revision_frontier(
    db: &AntZooStorageClient,
    deployment_pipeline_id: &str,
    revision: &str,
) -> Result<Vec<DeploymentEvent>, anyhow::Error> {
    let event = DeploymentEvent(
        revision.to_string(),
        Event::PipelineStarted {
            pipeline_id: deployment_pipeline_id.to_string(),
        },
    );

    // If the pipeline hasn't even started yet, there is no frontier. This allows "speculative"
    // calling of this function for (pipeline, revision) combos that don't (or may never) exist.
    if !is_deployment_complete(db, &event).await? {
        return Ok(vec![]);
    }

    let mut frontier: Vec<DeploymentEvent> = Vec::new();

    let mut seen: HashSet<DeploymentEvent> = HashSet::new();
    let mut queue: VecDeque<DeploymentEvent> = VecDeque::new();
    seen.insert(event.clone());
    queue.push_back(event.clone());

    loop {
        if let Some(event) = queue.pop_front() {
            for next_event in transition(&db, &event).await?.next {
                if is_deployment_complete(db, &next_event).await? {
                    if !seen.contains(&next_event) {
                        queue.push_back(next_event.clone());
                        seen.insert(next_event.clone());
                    }
                } else {
                    frontier.push(next_event);
                }
            }
        } else {
            break;
        }
    }

    return Ok(frontier);
}

/// The set of events that are "ready to go" for the pipeline, for all revisions.
///
/// Formally, the events `a` such that `next(s) = a` where `s` is a completed event.
///
/// Returns a set like [(r1, "pipe-1", "pipeline-finished"), (r2, "pipe-1", "pipeline-started")]
/// meaning that there's an older revision (r1) that's nearly done, only the "pipeline-finished" event
/// is remaining for it. There's also a newer revision (r2) that just started, and gets its first event.
///
/// There may be multiple frontier events for a single revision, since single events can "fan out" to others.
/// For example, a single "host-group-started" fans out to many different "host-started" events, one for each
/// host in the host group.
///
/// * revisions: The revisions in this pipeline, finished and in progress.
///              Index 0 is the NEWEST revision, so earlier in vec == more modern
async fn frontier(
    db: &AntZooStorageClient,
    deployment_pipeline_id: &str,
    pipeline_revisions: &Vec<Revision>,
) -> Result<HashSet<DeploymentEvent>, anyhow::Error> {
    let frontiers = {
        let mut frontiers: Vec<(&Revision, Vec<DeploymentEvent>)> = vec![]; // (revision_id, events)
        for revision in pipeline_revisions {
            frontiers.push((
                &revision,
                revision_frontier(db, deployment_pipeline_id, &revision.id).await?,
            ));
        }
        frontiers
    };

    let mut filtered_frontiers: HashSet<DeploymentEvent> = HashSet::new();

    // If any events from AFTER(a) were completed by newer revisions, then a should be removed from the
    // frontier, it's been surpassed.

    for (rev_a, frontier_a) in frontiers.iter().rev() {
        let mut new_frontier_a = vec![];

        for event_a in frontier_a {
            let mut on_frontier = true;

            let after_events = after(db, &event_a).await?;
            for after_event_a in after_events {
                for rev_b in pipeline_revisions {
                    if rev_a.seq >= rev_b.seq {
                        continue;
                    }

                    let after_event_b = after_event_a.for_other_revision(rev_b.id.to_string());
                    if is_deployment_complete(db, &after_event_b).await? {
                        // Some event that comes after this "frontier" event for revision A has already been
                        // completed, so this "frontier" event has been surpassed.
                        // For example, rev A, event_a could be "host-artifact-replicated" and might have failed
                        // but then rev B fixes the bug and gets to "pipeline-finished" all the way.
                        on_frontier = false;
                        break;
                    }
                }

                if !on_frontier {
                    break;
                }
            }

            if on_frontier {
                new_frontier_a.push(event_a.clone());
            }
        }

        for node in new_frontier_a {
            filtered_frontiers.insert(node);
        }
    }

    Ok(filtered_frontiers)
}

async fn drive_pipeline(
    db: &AntZooStorageClient,
    deployment_pipeline_id: &str,
    revisions: &Vec<Revision>,
) -> Result<(), anyhow::Error> {
    let mut frontier = frontier(&db, &deployment_pipeline_id, &revisions).await?;

    loop {
        let mut new_frontier = HashSet::new();

        for event in &frontier {
            let node = transition(db, &event).await?;

            // The deployment may already have been completed by another thread, we want to handle that
            // gracefully since the frontier we have is just in-memory.
            if is_deployment_complete(db, event).await? {
                for next in node.next {
                    new_frontier.insert(next);
                }
            } else {
                drive_iteration(db, deployment_pipeline_id, frontier.iter(), &node, &event).await?;
            }
        }

        if new_frontier.len() == 0 {
            break;
        } else {
            frontier = new_frontier;
        }
    }

    Ok(())
}

/// Given the current `event`, this function either does nothing, or schedules a task to be performed
/// if the current event is DOABLE.
async fn drive_iteration<'a, T: Iterator<Item = &'a DeploymentEvent>>(
    db: &AntZooStorageClient,
    deployment_pipeline_id: &str,
    frontier: T,
    node: &Node,
    event: &DeploymentEvent,
) -> Result<(), anyhow::Error> {
    if !is_doable(&db, frontier, &event).await? {
        return Ok(());
    }

    match node.perform {
        None => {
            // Nothing to perform, register the success by emitting the deployment logs and continue
            info!(
                "[p={deployment_pipeline_id}, v={}] Deployment completed with no work: {}",
                event.0,
                event.1.to_string()
            );
            db.create_deployment(&event.0, &event.1.to_string()).await?;
            return Ok(());
        }
        Some(_) => {
            // Index 0 is newest attempt at the job
            let previous_jobs = db
                .list_deployment_jobs(&event.0, event.1.to_string().as_str())
                .await?;

            let successful = previous_jobs.iter().find(|(_, _, is_success)| *is_success);
            if let Some(successful) = successful {
                panic!(
                    "[p={deployment_pipeline_id} v={}] Previous job {} succeeded, this shouldn't \
                     {}",
                    "happen!", event.0, successful.0
                );
            }

            let retryable = previous_jobs
                .iter()
                .find(|(_, is_retryable, is_success)| !*is_success && *is_retryable);

            if previous_jobs.len() > 0 && retryable.is_none() {
                // All previous jobs failed and aren't retryable, skip!
                return Ok(());
            }

            if let Some(prev) = retryable {
                info!(
                    "[p={deployment_pipeline_id} v={}] Prev. job {} failed but is retryable, {}",
                    "creating retry and marking previous non-retryable.", event.0, prev.0
                );

                // Set the previous job to non-retryable since we're about to kickoff a retry!
                db.set_deployment_job_retryable(&prev.0, false).await?;
            }

            // Schedule the deployment job to actually happen. A different process/thread/api is always looking for jobs to perform!
            let (job_id, is_new) = db
                .create_deployment_job_idempotently(&event.0, &event.1.to_string())
                .await?;

            if is_new {
                info!(
                    "[p={deployment_pipeline_id} v={}] Scheduled job {job_id} for event {event:?}",
                    event.0
                );
            }

            return Ok(());
        }
    }
}
