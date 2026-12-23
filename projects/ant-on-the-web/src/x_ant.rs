//! The names of released ants that responses' x-ant header is taken from, kept in memory so a
//! response never waits on the database for one.

use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};

use ant_data_farm::AntDataFarmClient;
use tracing::error;

/// How many names are read at once: one per response, read again once they run out.
pub const X_ANT_NAMES: usize = 500;

pub struct XAntNames {
    dao: Arc<AntDataFarmClient>,
    batch: usize,
    names: Mutex<Vec<String>>,
    /// Whether a batch is being read, so running out reads one batch, not one per response.
    reading: AtomicBool,
}

impl XAntNames {
    /// Reads the first `batch` names.
    pub async fn load(dao: Arc<AntDataFarmClient>, batch: usize) -> Result<Self, anyhow::Error> {
        let names = dao.ants.get_random_released_names(batch).await?;
        Ok(XAntNames {
            dao,
            batch,
            names: Mutex::new(names),
            reading: AtomicBool::new(false),
        })
    }

    /// A name, or none while the next batch is still being read. Taking the last one reads the
    /// next batch in the background.
    pub fn take(self: &Arc<Self>) -> Option<String> {
        let (name, empty) = {
            let mut names = self.names.lock().expect("x-ant names lock poisoned");
            let name = names.pop();
            (name, names.is_empty())
        };
        if empty && !self.reading.swap(true, Ordering::AcqRel) {
            let this = self.clone();
            tokio::spawn(async move {
                match this.dao.ants.get_random_released_names(this.batch).await {
                    Ok(names) => *this.names.lock().expect("x-ant names lock poisoned") = names,
                    Err(e) => error!("ANT-ERR-049: x-ant: failed to read released ants: {e:#}"),
                }
                this.reading.store(false, Ordering::Release);
            });
        }
        name
    }
}
