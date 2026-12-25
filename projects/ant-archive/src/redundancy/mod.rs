use crate::{
    AntArchiveError, AntArchiveState,
    redundancy::{replication::Replication, scheme::RedundancyScheme},
};

pub mod replication;
pub mod scheme;

pub fn from_id(
    state: &AntArchiveState,
    redundancy_strategy: &str,
) -> Result<Box<dyn RedundancyScheme>, AntArchiveError> {
    let redundancy: Box<dyn RedundancyScheme> = match redundancy_strategy {
        // Reading takes any one copy, whatever factor the object was written with.
        "replication" => Box::new(Replication::new(state.replication_factor)),
        other => {
            return Err(AntArchiveError::InternalServerError(
                "ANT-ERR-136",
                Some(anyhow::anyhow!("Invalid redundancy strategy: {other}")),
            ));
        }
    };

    Ok(redundancy)
}
