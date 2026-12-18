use std::{path::PathBuf, str::FromStr, sync::Arc};

use ant_archive_client::AntArchiveClient;
use ant_backing_it_up::{
    backup_file::{self, Encoding},
    backup_key_prefix, crypto,
    storage_client::{AntBackingItUpStorageClient, DatabaseParams},
    BACKUP_BUCKET,
};
use ant_fs_client::AntFsClient;
use ant_library::sd::reader::ServiceDiscovery;
use clap::Parser;
use tracing::info;

#[derive(Parser, Debug)]
#[command(about, long_about = None)]
struct Args {
    project: String,

    #[clap(long, default_value_t = Source::AntFs)]
    source: Source,
}

#[derive(Debug, Clone)]
enum Source {
    AntFs,
    AntArchive,
}

impl FromStr for Source {
    type Err = &'static str;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "ant-fs" => Ok(Self::AntFs),
            "ant-archive" => Ok(Self::AntArchive),
            _ => Err("failed to map string"),
        }
    }
}

impl std::fmt::Display for Source {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::AntArchive => "ant-archive",
            Self::AntFs => "ant-fs",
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
        Source::AntFs => fetch_from_ant_fs(&args.project).await,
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
        ant_library::secret::load_secret("ant_archive_token").expect("no ant_archive_token"),
    );

    let newest = ant_archive
        .list_objects(BACKUP_BUCKET, &backup_key_prefix(project))
        .await
        .expect("list backups")
        .objects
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

/// Restores `project`'s newest backup from before ant-archive: zipped and encrypted, on ant-fs.
async fn fetch_from_ant_fs(project: &str) {
    let db = AntBackingItUpStorageClient::connect(&DatabaseParams {
        db_name: ant_library::secret::load_secret("ant_backing_it_up_db_db").unwrap(),
        username: ant_library::secret::load_secret("ant_backing_it_up_db_user").unwrap(),
        password: ant_library::secret::load_secret("ant_backing_it_up_db_password").unwrap(),
        host: dotenv::var("ANT_BACKING_IT_UP_DB_HOST")
            .expect("No ANT_BACKING_IT_UP_DB_HOST variable."),
        port: dotenv::var("ANT_BACKING_IT_UP_DB_PORT")
            .expect("No ANT_BACKING_IT_UP_DB_PORT variable.")
            .parse::<u16>()
            .expect("port was not u16"),
    })
    .await
    .expect("db param");

    let ant_fs_creds = ant_library::secret::load_secret("ant_fs_client_creds").unwrap();
    let ant_fs_creds = ant_fs_creds
        .split("\n")
        .collect::<Vec<&str>>()
        .first()
        .unwrap()
        .split(":")
        .collect::<Vec<&str>>();
    let username = ant_fs_creds[0];
    let password = ant_fs_creds[1];

    let backup = db
        .get_latest_backup_for_project(project)
        .await
        .expect("list backups")
        .unwrap_or_else(|| panic!("Project has never had a backup!"));

    info!(
        "Retrieving backup {} @ {} on [{}:{}/{}]",
        backup.project,
        backup.created_at,
        backup.destination_host,
        backup.destination_port,
        backup.destination_filepath
    );

    let ant_fs = AntFsClient::new(
        &backup.destination_host,
        backup.destination_port,
        username.to_string(),
        password.to_string(),
        false,
    );

    let ciphertext_bytes = ant_fs
        .get_file(&backup.destination_filepath)
        .await
        .expect("GET")
        .unwrap();

    info!(
        "Decrypting with nonce {}...",
        hex::encode(&backup.encryption_nonce)
    );

    let plaintext = crypto::decrypt_backup(&backup.encryption_nonce, &ciphertext_bytes);

    let sql_filepath = backup
        .destination_filepath
        .split(".zip.enc")
        .collect::<Vec<&str>>();
    let sql_filepath = sql_filepath.first().unwrap();
    let local_filepath = PathBuf::from(".")
        .join("restore")
        .join(dotenv::var("TYPESOFANTS_ENV").unwrap())
        .join(sql_filepath);
    std::fs::create_dir_all(local_filepath.parent().unwrap()).unwrap();

    info!("Retrieving backup to {}", local_filepath.display());

    let mut reader = zip::ZipArchive::new(std::io::Cursor::new(plaintext)).unwrap();
    let mut zip_file = reader.by_name(sql_filepath).unwrap();

    let mut output = std::fs::File::create(local_filepath).unwrap();

    std::io::copy(&mut zip_file, &mut output).unwrap();
}
