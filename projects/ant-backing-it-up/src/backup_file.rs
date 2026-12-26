//! A backup's file: compressed before it's uploaded, restored by its key's ending, and only the
//! newest kept on the host.

use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
};

use chrono::{DateTime, Datelike, Timelike, Utc};

/// What a backup's key ends in, after its time.
pub const EXTENSION: &str = ".bak.sql.zst";

/// The time in a backup's file name and key. Backups named before 2026-12-26 aren't padded,
/// like `2026-9-5.8-7-6`: nothing reads a backup's time from its name, so they're read the same.
pub fn time_name(time: DateTime<Utc>) -> String {
    format!(
        "{}-{}-{}.{}-{}-{}",
        time.year(),
        time.month(),
        time.day(),
        time.hour(),
        time.minute(),
        time.second()
    )
}

/// How a stored backup's bytes are written, told by its key's ending.
#[derive(Debug, PartialEq, Eq)]
pub enum Encoding {
    /// The dump's SQL as-is. Keys ending `.bak.sql.zip` were never zipped: the name is all.
    Plain,
    /// The dump's SQL, compressed with zstd.
    Zstd,
}

impl Encoding {
    pub fn of(key: &str) -> Option<Encoding> {
        if key.ends_with(".bak.sql.zip") {
            Some(Encoding::Plain)
        } else if key.ends_with(EXTENSION) {
            Some(Encoding::Zstd)
        } else {
            None
        }
    }
}

/// Compresses the dump at `sql` into a file next to it, read and written a piece at a time, and
/// removes the dump. Returns the compressed file and its size. Leaves neither file if it fails.
pub fn compress(sql: &Path) -> std::io::Result<(PathBuf, u64)> {
    let mut compressed = sql.as_os_str().to_owned();
    compressed.push(".zst");
    let compressed = PathBuf::from(compressed);

    let written = std::fs::File::open(sql).and_then(|dump| {
        let out = std::fs::File::create(&compressed)?;
        zstd::stream::copy_encode(dump, &out, zstd::DEFAULT_COMPRESSION_LEVEL)?;
        out.sync_all()?;
        out.metadata().map(|m| m.len())
    });
    // Either way the dump goes: compressed, or a failed backup's, which is never uploaded.
    let removed = std::fs::remove_file(sql);
    match written {
        Ok(size) => removed.map(|()| (compressed, size)),
        Err(e) => {
            // Gone already if it was never created.
            let _ = std::fs::remove_file(&compressed);
            Err(e)
        }
    }
}

/// Writes the SQL of a backup stored as `encoding` from `stored` to `out`, a piece at a time.
pub fn restore(
    encoding: &Encoding,
    mut stored: impl Read,
    mut out: impl Write,
) -> std::io::Result<u64> {
    match encoding {
        Encoding::Plain => std::io::copy(&mut stored, &mut out),
        Encoding::Zstd => std::io::copy(&mut zstd::stream::Decoder::new(stored)?, &mut out),
    }
}

/// Deletes `source_project`'s backup files in `dir` but `newest`: a failed upload leaves one
/// backup behind, never one an hour.
pub fn keep_only(dir: &Path, source_project: &str, newest: &Path) -> std::io::Result<()> {
    // The dot ends the project's name, so another project starting with it isn't matched.
    let prefix = format!("{source_project}.");
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let backup = name.ends_with(".bak.sql") || name.ends_with(EXTENSION);
        if backup && name.starts_with(&prefix) && path != newest {
            std::fs::remove_file(&path)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod test {
    use std::path::Path;

    use chrono::{TimeZone, Utc};
    use pretty_assertions::assert_eq;

    use super::{compress, keep_only, restore, time_name, Encoding};

    const SQL: &[u8] = b"CREATE TABLE ant (name text);\nINSERT INTO ant VALUES ('fire ant');\n";

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    /// Listed by name, like a storage node's directory, backups are in the order they were taken.
    #[test]
    fn time_names_sort_in_time_order() {
        let times = [
            Utc.with_ymd_and_hms(2026, 9, 30, 23, 59, 59).unwrap(),
            Utc.with_ymd_and_hms(2026, 10, 1, 0, 0, 0).unwrap(),
            Utc.with_ymd_and_hms(2026, 10, 1, 9, 5, 7).unwrap(),
            Utc.with_ymd_and_hms(2026, 10, 1, 10, 0, 0).unwrap(),
            Utc.with_ymd_and_hms(2026, 10, 10, 0, 0, 0).unwrap(),
        ];
        let names: Vec<String> = times.into_iter().map(time_name).collect();

        let mut sorted = names.clone();
        sorted.sort();

        assert_eq!(sorted, names);
    }

    #[test]
    fn keys_ending_zip_are_plain_sql_and_zst_are_zstd() {
        let prefix = "ant-backing-it-up/backups/ant-data-farm/pgdumpbackup.2026-12-16.8-11-10";

        assert_eq!(
            Encoding::of(&format!("{prefix}.bak.sql.zip")),
            Some(Encoding::Plain)
        );
        assert_eq!(
            Encoding::of(&format!("{prefix}.bak.sql.zst")),
            Some(Encoding::Zstd)
        );
        assert_eq!(Encoding::of(&format!("{prefix}.bak.sql")), None);
    }

    #[test]
    fn compressed_dumps_restore_to_the_dump_and_replace_it() {
        let dir = tempfile::tempdir().unwrap();
        let sql = dir.path().join("ant-data-farm.2026-12-16.8-11-10.bak.sql");
        std::fs::write(&sql, SQL.repeat(1000)).unwrap();

        let (compressed, size) = compress(&sql).unwrap();

        assert_eq!(
            names(dir.path()),
            vec!["ant-data-farm.2026-12-16.8-11-10.bak.sql.zst"]
        );
        assert_eq!(size, std::fs::metadata(&compressed).unwrap().len());
        assert!(size < SQL.len() as u64 * 1000 / 10, "{size} bytes");
        let mut restored = vec![];
        restore(
            &Encoding::Zstd,
            std::fs::File::open(&compressed).unwrap(),
            &mut restored,
        )
        .unwrap();
        assert_eq!(restored, SQL.repeat(1000));
    }

    #[test]
    fn plain_backups_restore_as_they_are() {
        let mut restored = vec![];

        let size = restore(&Encoding::Plain, SQL, &mut restored).unwrap();

        assert_eq!(restored, SQL);
        assert_eq!(size, SQL.len() as u64);
    }

    #[test]
    fn a_dump_that_cant_be_compressed_leaves_no_file() {
        let dir = tempfile::tempdir().unwrap();

        compress(&dir.path().join("ant-data-farm.2026-12-16.8-11-10.bak.sql")).unwrap_err();

        assert_eq!(names(dir.path()), Vec::<String>::new());
    }

    /// Before compression, failed uploads left a gigabyte dump on the host every hour.
    #[test]
    fn only_the_newest_backup_of_a_project_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        for name in [
            "ant-data-farm.2026-12-16.8-11-10.bak.sql",
            "ant-data-farm.2026-12-16.9-13-2.bak.sql",
            "ant-data-farm.2026-12-16.10-15-0.bak.sql.zst",
            "ant-data-farm.2026-12-16.11-17-5.bak.sql.zst",
            "ant-data-farm-two.2026-12-16.8-11-10.bak.sql.zst",
            "notes.txt",
        ] {
            std::fs::write(dir.path().join(name), SQL).unwrap();
        }

        keep_only(
            dir.path(),
            "ant-data-farm",
            &dir.path()
                .join("ant-data-farm.2026-12-16.11-17-5.bak.sql.zst"),
        )
        .unwrap();

        assert_eq!(
            names(dir.path()),
            vec![
                "ant-data-farm-two.2026-12-16.8-11-10.bak.sql.zst",
                "ant-data-farm.2026-12-16.11-17-5.bak.sql.zst",
                "notes.txt",
            ]
        );
    }
}
