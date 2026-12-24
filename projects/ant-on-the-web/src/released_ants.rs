//! The released ants as the site shows them, how many there are and the latest release's, kept
//! in memory: they change only with a release, and reading them takes ~80ms on the hosts, where
//! answering from memory takes none.
//!
//! A write this service makes that changes them, a release or a renamed user, forgets them, so
//! the next request reads them again. A write made elsewhere shows once they're older than
//! [`FRESH_FOR`]: the request that finds them so still gets them at once, and they're read again
//! in the background for the next.

use std::{
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

use ant_data_farm::{ants::AntStatus, AntDataFarmClient};
use axum::body::Bytes;
use tracing::error;

use crate::{
    ants::{LatestAntsResponse, ReleasedAnt, ReleasedAntsResponse, TotalResponse},
    routes::lib::response::AntOnTheWebResponse,
};

/// How long what's in memory is answered without being read again in the background.
const FRESH_FOR: Duration = Duration::from_secs(10);

/// What was read at once, and each response an anonymous visitor gets, already JSON.
pub struct Answers {
    read_at: Instant,
    /// Every released ant, favorited by nobody.
    pub ants: Vec<ReleasedAnt>,
    pub released: Bytes,
    pub total: Bytes,
    /// None without a release.
    pub latest: Option<Bytes>,
}

pub struct ReleasedAnts {
    dao: Arc<AntDataFarmClient>,
    known: Mutex<Option<(u64, Arc<Answers>)>>,
    /// Counts the writes that forgot what's known, so a read that began before one isn't kept.
    generation: AtomicU64,
    /// Whether a read is going on in the background, so only one is.
    refreshing: AtomicBool,
    /// Held by the request that reads what isn't known, so the ones waiting with it don't too.
    reading: tokio::sync::Mutex<()>,
}

impl ReleasedAnts {
    pub fn new(dao: Arc<AntDataFarmClient>) -> Self {
        ReleasedAnts {
            dao,
            known: Mutex::new(None),
            generation: AtomicU64::new(0),
            refreshing: AtomicBool::new(false),
            reading: tokio::sync::Mutex::new(()),
        }
    }

    /// What's known, read first if nothing is.
    pub async fn get(self: &Arc<Self>) -> Result<Arc<Answers>, anyhow::Error> {
        if let Some(answers) = self.current() {
            if answers.read_at.elapsed() > FRESH_FOR
                && !self.refreshing.swap(true, Ordering::AcqRel)
            {
                let this = self.clone();
                tokio::spawn(async move {
                    let generation = this.generation.load(Ordering::Acquire);
                    match this.read().await {
                        Ok(answers) => this.keep(generation, Arc::new(answers)),
                        Err(e) => error!("ANT-ERR-200: reading released ants again: {e:#}"),
                    }
                    this.refreshing.store(false, Ordering::Release);
                });
            }
            return Ok(answers);
        }

        let _reading = self.reading.lock().await;
        if let Some(answers) = self.current() {
            return Ok(answers);
        }
        let generation = self.generation.load(Ordering::Acquire);
        let answers = Arc::new(self.read().await?);
        self.keep(generation, answers.clone());
        Ok(answers)
    }

    /// Forgets what's known, after a write that changes it.
    pub fn forget(&self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
    }

    /// What's known since the last write that changed it, if anything is.
    fn current(&self) -> Option<Arc<Answers>> {
        let generation = self.generation.load(Ordering::Acquire);
        match &*self.known.lock().expect("released ants lock poisoned") {
            Some((known, answers)) if *known == generation => Some(answers.clone()),
            _ => None,
        }
    }

    /// Keeps what a read that began at `generation` found, unless a write has changed it since.
    fn keep(&self, generation: u64, answers: Arc<Answers>) {
        let mut known = self.known.lock().expect("released ants lock poisoned");
        if self.generation.load(Ordering::Acquire) == generation {
            *known = Some((generation, answers));
        }
    }

    async fn read(&self) -> Result<Answers, anyhow::Error> {
        let (ants, total, latest) = tokio::try_join!(
            self.dao.ants.get_released(None),
            self.dao.ants.get_num_released(),
            self.dao.ants.get_latest_released(),
        )?;
        let ants: Vec<ReleasedAnt> = ants
            .into_iter()
            .filter_map(|ant| match ant.status {
                AntStatus::Released(release) => Some(ReleasedAnt {
                    ant_id: ant.ant_id,
                    ant_name: ant.ant_name,
                    created_at: ant.created_at,
                    created_by: ant.created_by,
                    created_by_username: ant.created_by_username,
                    hash: ant.hash,
                    release,
                    favorited_at: ant.favorited_at,
                }),
                _ => None,
            })
            .collect();
        let released = json(&AntOnTheWebResponse::ReleasedAntsResponse(
            ReleasedAntsResponse {
                ants: ants.clone(),
                has_next_page: false,
            },
        ))?;
        let total = json(&AntOnTheWebResponse::TotalResponse(TotalResponse { total }))?;
        let latest = match latest {
            None => None,
            Some((release, ants)) => Some(json(&AntOnTheWebResponse::LatestAntsResponse(
                LatestAntsResponse {
                    date: release.created_at,
                    release: release.release_number,
                    ants,
                },
            ))?),
        };
        Ok(Answers {
            read_at: Instant::now(),
            ants,
            released,
            total,
            latest,
        })
    }
}

fn json(response: &AntOnTheWebResponse) -> Result<Bytes, anyhow::Error> {
    Ok(Bytes::from(serde_json::to_vec(response)?))
}
