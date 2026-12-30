use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

use anyhow::Context;

/// Reads the environment variables from a .env file into a HashMap.
pub fn env_vars_to_map(path: &Path) -> Result<HashMap<String, String>, anyhow::Error> {
    let mut variables = HashMap::<String, String>::new();
    let entries = match dotenvy::from_path_iter(path) {
        Err(dotenvy::Error::Io(io_err))
            if matches!(io_err.kind(), std::io::ErrorKind::NotFound) =>
        {
            Ok(vec![])
        }

        Err(e) => Err(e).context(format!("reading env: {}", path.display())),
        Ok(f) => Ok(f
            .into_iter()
            .filter_map(|e| e.ok())
            .collect::<Vec<(String, String)>>()),
    }?;

    for (k, v) in entries {
        variables.insert(k, v);
    }

    Ok(variables)
}

/// Loads the nearest .env above the working directory into the environment: on a host, the
/// installation's settings, which a deploy writes. A program without one, like `ah`, loads nothing,
/// and each setting it reads still says when it's missing.
pub fn load_dotenv() -> Result<Option<PathBuf>, dotenvy::Error> {
    missing_is_none(dotenvy::dotenv())
}

/// Copies of each piece a project puts on the storage nodes when its variable doesn't say.
pub const DEFAULT_REPLICATION_FACTOR: usize = 3;

/// Copies of each piece a project puts on the storage nodes, each on its own node: `var`, or
/// [`DEFAULT_REPLICATION_FACTOR`]. An environment with fewer nodes, like dev's or beta's one, sets
/// it lower, since a piece with fewer nodes than copies can't be put at all.
pub fn replication_factor(var: &str) -> usize {
    let factor = match dotenvy::var(var) {
        Ok(factor) => factor
            .parse()
            .unwrap_or_else(|_| panic!("{var} was not a number")),
        Err(_) => DEFAULT_REPLICATION_FACTOR,
    };
    assert!(factor >= 1, "{var} must be at least 1");
    factor
}

fn missing_is_none<T>(loaded: Result<T, dotenvy::Error>) -> Result<Option<T>, dotenvy::Error> {
    match loaded {
        Err(dotenvy::Error::Io(io_err)) if io_err.kind() == std::io::ErrorKind::NotFound => {
            Ok(None)
        }
        loaded => loaded.map(Some),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_env_file_loads_nothing() {
        let dir = tempfile::tempdir().unwrap();

        let loaded = missing_is_none(dotenvy::from_path(dir.path().join(".env")));

        assert!(matches!(loaded, Ok(None)), "{loaded:?}");
    }

    #[test]
    fn a_malformed_env_file_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(".env");
        std::fs::write(&path, "ANT_LIBRARY_TEST_MALFORMED='unterminated\n").unwrap();

        let loaded = missing_is_none(dotenvy::from_path(&path));

        assert!(
            matches!(loaded, Err(dotenvy::Error::LineParse(..))),
            "{loaded:?}"
        );
    }
}
