use std::path::Path;

/// reqwest's default `system-proxy` asks macOS for its proxies when a client is built, and macOS
/// first lists the program's directory: for a test binary, target/debug/deps, whose millions of
/// files took 30 to 50 s a process. Nothing of ours goes through a proxy, so no crate turns it on,
/// and cargo builds every crate's reqwest without it.
#[test]
fn every_reqwest_dependency_leaves_out_the_system_proxy() {
    let projects = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut wrong = vec![];
    for entry in std::fs::read_dir(&projects).unwrap() {
        let manifest_path = entry.unwrap().path().join("Cargo.toml");
        let Ok(manifest) = std::fs::read_to_string(&manifest_path) else {
            continue;
        };
        let manifest: toml::Table = toml::from_str(&manifest).unwrap();
        for table in ["dependencies", "dev-dependencies", "build-dependencies"] {
            let Some(reqwest) = manifest
                .get(table)
                .and_then(|deps| deps.get("reqwest"))
            else {
                continue;
            };
            let features: Vec<&str> = reqwest
                .get("features")
                .and_then(|f| f.as_array())
                .map(|f| f.iter().filter_map(|f| f.as_str()).collect())
                .unwrap_or_default();
            let without_defaults =
                reqwest.get("default-features").and_then(|d| d.as_bool()) == Some(false);
            if !without_defaults || features.contains(&"system-proxy") {
                wrong.push(format!("{} [{table}]", manifest_path.display()));
            }
        }
    }

    assert!(
        wrong.is_empty(),
        "reqwest with its system proxy, give it default-features = false and \"charset\", \
         \"default-tls\", \"http2\": {wrong:#?}"
    );
}
