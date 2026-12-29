use std::{path::PathBuf, str::FromStr, sync::Arc};

use ant_archive_client::AntArchiveClient;
use ant_backing_it_up::{
    backup_file::{self, Encoding},
    backup_key_prefix, BACKUP_BUCKET,
};
use ant_library::sd::reader::ServiceDiscovery;
use ant_library::secret::{format::Text, load_secret};
use clap::Parser;
use tracing::info;

#[derive(Parser, Debug)]
#[command(about, long_about = None)]
struct Args {
    project: String,

    #[clap(long, default_value_t = Source::AntArchive)]
    source: Source,
}

#[derive(Debug, Clone)]
enum Source {
    AntArchive,
}

impl FromStr for Source {
    type Err = &'static str;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "ant-archive" => Ok(Self::AntArchive),
            _ => Err("failed to map string"),
        }
    }
}

impl std::fmt::Display for Source {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::AntArchive => "ant-archive",
        })
    }
}

#[tokio::main]
async fn main() {
    let args = Args::parse();

    ant_library::set_global_logs("fetch-backup");

    dotenv::from_path(
        PathBuf::from(
            dotenv::var("TYPESOFANTS_SECRET_DIR").expect("No TYPESOFANTS_SECRET_DIR variable"),
        )
        .join("build.cfg"),
    )
    .unwrap();

    match args.source {
        Source::AntArchive => fetch_from_ant_archive(&args.project).await,
    }

    info!("Retrieved!");
}

/// Restores `project`'s newest backup in ant-archive. Keys ending `.bak.sql.zip` are plain SQL
/// whatever the name says, `.bak.sql.zst` zstd.
async fn fetch_from_ant_archive(project: &str) {
    let sd = Arc::new(ServiceDiscovery::new(
        dotenv::var("ANT_MATCHMAKER_HTTP_PORT")
            .expect("No ANT_MATCHMAKER_HTTP_PORT variable.")
            .parse::<u16>()
            .expect("port was not u16"),
        ant_library::sd::Role::from_env().expect("role from TYPESOFANTS_ENV"),
    ));
    let ant_archive = AntArchiveClient::new(
        sd,
        load_secret("ant_archive_token")
            .expect("no ant_archive_token")
            .parse::<Text>()
            .expect("no ant_archive_token")
            .0,
        ant_library::tls::Files::from_env(),
    );

    let newest = ant_archive
        .list_objects(BACKUP_BUCKET, &backup_key_prefix(project))
        .await
        .expect("list backups")
        .into_iter()
        .max_by_key(|o| o.created_at)
        .unwrap_or_else(|| panic!("Project has never had a backup!"));
    let encoding =
        Encoding::of(&newest.key).unwrap_or_else(|| panic!("unknown backup {}", newest.key));

    info!(
        "Retrieving backup {} @ {} ({:?})",
        newest.key, newest.created_at, encoding
    );
    let stored = ant_archive
        .get_object(BACKUP_BUCKET, &newest.key)
        .await
        .expect("GET")
        .unwrap_or_else(|| panic!("backup {} is gone", newest.key));

    let name = newest.key.rsplit('/').next().unwrap();
    let sql_filename = name
        .strip_suffix(".zip")
        .or_else(|| name.strip_suffix(".zst"))
        .unwrap();
    let local_filepath = PathBuf::from(".")
        .join("restore")
        .join(dotenv::var("TYPESOFANTS_ENV").unwrap())
        .join(sql_filename);
    std::fs::create_dir_all(local_filepath.parent().unwrap()).unwrap();

    info!("Retrieving backup to {}", local_filepath.display());
    let output = std::fs::File::create(&local_filepath).unwrap();
    backup_file::restore(&encoding, stored.as_slice(), output).unwrap();
}
