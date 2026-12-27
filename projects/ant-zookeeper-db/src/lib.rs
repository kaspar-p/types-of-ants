use std::{
    path::{Path, PathBuf},
    str::FromStr,
    sync::Arc,
};
use stdext::function_name;

use ant_library::db::{
    ConnectionPool, DatabaseConfig, TypesOfAntsDatabase, database_connection,
    database_connection_discovered,
};
use ant_library::sd::reader::ServiceDiscovery;
use anyhow::Context;
use async_trait::async_trait;
use chrono::{DateTime, Utc};

use ant_library::host_architecture::HostArchitecture;
use tokio_postgres::Row;

#[derive(Clone)]
pub struct AntZooStorageClient {
    db: ConnectionPool,
}

#[async_trait]
impl TypesOfAntsDatabase for AntZooStorageClient {
    async fn connect(config: &DatabaseConfig) -> Result<Self, anyhow::Error> {
        let database = database_connection(&config).await?;

        Ok(AntZooStorageClient { db: database })
    }
}

impl AntZooStorageClient {
    /// ant-zookeeper-db, found in Consul as `ah dev` registers it.
    pub async fn connect_discovered(sd: Arc<ServiceDiscovery>) -> Result<Self, anyhow::Error> {
        let db = database_connection_discovered(sd, "ant-zookeeper-db", vec![]).await?;
        Ok(AntZooStorageClient { db })
    }

    pub fn pool(&self) -> ConnectionPool {
        self.db.clone()
    }

    pub async fn register_project(
        &self,
        project: &str,
        is_owned: bool,
    ) -> Result<(), anyhow::Error> {
        let con = self.db.get().await?;

        con.execute(
            "
            insert into project
                (project_id, owned)
            values
                ($1, $2)
            ",
            &[&project, &is_owned],
        )
        .await?;

        Ok(())
    }

    pub async fn get_project(&self, project: &str) -> Result<bool, anyhow::Error> {
        let con = self.db.get().await?;

        let row = con
            .query_opt(
                "
            select
                (project_id, owned)
            from project
            where
                project_id = $1
            ",
                &[&project],
            )
            .await?;

        Ok(row.is_some())
    }

    /// Returns revision_id
    pub async fn create_revision(&self, project: &str) -> Result<String, anyhow::Error> {
        let con = self.db.get().await?;

        let revision_id: String = con
            .query_one(
                "
                    insert into revision
                        (project_id)
                    values
                        ($1)
                    returning revision_id
                    ",
                &[&project],
            )
            .await
            .with_context(|| format!("{}: {}", function_name!(), project))?
            .get("revision_id");

        Ok(revision_id)
    }

    /// Returns (artifact id, version, local path)
    pub async fn get_artifact_by_revision(
        &self,
        revision_id: &str,
        project: &str,
        arch: Option<&HostArchitecture>,
    ) -> Result<Option<(String, String, PathBuf)>, anyhow::Error> {
        let con = self.db.get().await?;

        let artifact = con
            .query_opt(
                "
            select artifact.artifact_id, artifact.build_version, artifact.local_path
            from artifact
                join revision on artifact.revision_id = revision.revision_id
            where
                artifact.revision_id = $1 and
                artifact.project_id = $2 and
                artifact.architecture_id = $3
            ",
                &[&revision_id, &project, &arch.map(|a| a.as_str())],
            )
            .await
            .with_context(|| {
                format!(
                    "{}: {} {} {:?}",
                    function_name!(),
                    revision_id,
                    project,
                    arch,
                )
            })?
            .map(|row| -> Result<_, anyhow::Error> {
                Ok((
                    row.get("artifact_id"),
                    row.get("build_version"),
                    PathBuf::from_str(row.get("local_path"))?,
                ))
            })
            .transpose()?;

        Ok(artifact)
    }

    /// Returns vec of (artifact_id, project, architecture, version)
    pub async fn list_artifacts_for_revision_id(
        &self,
        revision_id: &str,
    ) -> Result<Vec<(String, String, HostArchitecture, String, i64, String)>, anyhow::Error> {
        let mut con = self.db.get().await?;
        let tx = con.transaction().await?;

        let rows = tx
            .query(
                "
            select artifact_id, project_id, architecture_id, build_version, size_bytes, fingerprint
            from artifact
            where
                artifact.revision_id = $1
            ",
                &[&revision_id],
            )
            .await
            .with_context(|| format!("{}: {}", function_name!(), revision_id))?;

        let artifacts = rows
            .into_iter()
            .map(|row| -> Result<_, anyhow::Error> {
                Ok((
                    row.get("artifact_id"),
                    row.get("project_id"),
                    HostArchitecture::from_str(row.get("architecture_id"))?,
                    row.get("build_version"),
                    row.get("size_bytes"),
                    row.get("fingerprint"),
                ))
            })
            .collect::<Result<Vec<_>, _>>()?;

        Ok(artifacts)
    }

    pub async fn registered_architectures_for_revision(
        &self,
        revision_id: &str,
    ) -> Result<Vec<HostArchitecture>, anyhow::Error> {
        let artifacts = self.list_artifacts_for_revision_id(&revision_id).await?;
        Ok(artifacts.into_iter().map(|(_, _, a, _, _, _)| a).collect())
    }

    pub async fn missing_architectures_for_revision(
        &self,
        revision_id: &str,
    ) -> Result<Vec<HostArchitecture>, anyhow::Error> {
        let architectures = self.list_architectures().await?;
        let artifacts = self.list_artifacts_for_revision_id(&revision_id).await?;

        let missing_architectures = architectures
            .into_iter()
            .filter(|arch| {
                artifacts
                    .iter()
                    .find(|(_, _, artifact_arch, _, _, _)| arch == artifact_arch)
                    .is_none()
            })
            .collect::<Vec<_>>();

        Ok(missing_architectures)
    }

    pub async fn list_architectures(&self) -> Result<Vec<HostArchitecture>, anyhow::Error> {
        let architectures = self
            .db
            .get()
            .await?
            .query("select architecture_id from architecture", &[])
            .await
            .with_context(|| format!("{}", function_name!()))?
            .iter()
            .map(|row| HostArchitecture::from_str(row.get("architecture_id")))
            .collect::<Result<Vec<HostArchitecture>, anyhow::Error>>()?;

        Ok(architectures)
    }

    pub async fn register_artifact(
        &self,
        revision_id: &str,
        project: &str,
        arch: Option<&HostArchitecture>,
        version: &str,
        path: &Path,
        size_bytes: i64,
        fingerprint: &str,
    ) -> Result<String, anyhow::Error> {
        let mut con = self.db.get().await?;

        let tx = con.transaction().await?;

        let artifact_id = tx
            .query_one(
                "
            insert into artifact
                (revision_id, project_id, architecture_id, build_version, local_path, size_bytes, fingerprint)
            values
                ($1, $2, $3, $4, $5, $6, $7)
            returning artifact_id
            ",
                &[
                    &revision_id,
                    &project,
                    &arch.map(|a| a.as_str()),
                    &version,
                    &path
                        .as_os_str()
                        .to_str()
                        .expect(&format!("bad artifact path: {}", path.display())),
                    &size_bytes,
                    &fingerprint,
                ],
            )
            .await
            .with_context(|| {
                format!(
                    "{}: {} {} {:?} {} {}",
                    function_name!(),
                    revision_id,
                    project,
                    arch,
                    version,
                    path.display()
                )
            })?
            .get("artifact_id");

        tx.commit().await?;

        Ok(artifact_id)
    }

    pub async fn update_artifact(
        &self,
        artifact_id: &str,
        version: &str,
        path: &Path,
    ) -> Result<(), anyhow::Error> {
        let con = self.db.get().await?;

        con.execute(
            "
            update artifact
            set
                build_version = $2,
                local_path = $3,
                updated_at = now()
            where
                artifact_id = $1
            ",
            &[
                &artifact_id,
                &version,
                &path
                    .as_os_str()
                    .to_str()
                    .expect(&format!("bad artifact path: {}", path.display())),
            ],
        )
        .await?;

        Ok(())
    }

    /// Every artifact no deployment can need again, as (artifact id, local path). Each project
    /// keeps its revision still collecting artifacts, its `kept_per_project` newest activated ones,
    /// those whose deployment can still run, fail or be retried, and on each resource, what
    /// finished there last and what an unwind of a deployment still going would put back: the
    /// newest revision older than it that finished there, as `build_unwind_dispatches` finds it.
    pub async fn artifacts_past_retention(
        &self,
        kept_per_project: i64,
    ) -> Result<Vec<(String, PathBuf)>, anyhow::Error> {
        let con = self.db.get().await?;

        let rows = con
            .query(
                "
                with going as (
                    select p.pipeline_id, p.revision_id, r.revision_seq
                    from pipeline_engine_pipeline p
                        join revision r on p.revision_id = r.revision_id
                    where
                        p.state in ('building', 'active', 'failed', 'unwinding')
                        or exists (
                            select 1 from pipeline_engine_node n
                            where n.pipeline_id = p.pipeline_id and (
                                n.state in ('pending', 'executable', 'in_progress')
                                or (p.state <> 'superseded' and n.state = 'unwind_failed')
                            )
                        )
                ),
                finished as (
                    select n.resource_key, p.revision_id, r.revision_seq
                    from pipeline_engine_node n
                        join pipeline_engine_pipeline p on n.pipeline_id = p.pipeline_id
                        join revision r on p.revision_id = r.revision_id
                    where n.resource_key is not null and n.state = 'finished'
                ),
                kept as (
                    select revision_id from revision where activated_at is null
                    union
                    select revision_id from (
                        select
                            revision_id,
                            row_number() over (
                                partition by project_id order by revision_seq desc
                            ) as newest
                        from revision
                        where activated_at is not null
                    ) activated
                    where newest <= $1
                    union
                    select revision_id from going
                    union
                    (
                        select distinct on (resource_key) revision_id
                        from finished
                        order by resource_key, revision_seq desc
                    )
                    union
                    select restored.revision_id
                    from going
                        join pipeline_engine_node n on n.pipeline_id = going.pipeline_id
                        cross join lateral (
                            select f.revision_id
                            from finished f
                            where f.resource_key = n.resource_key
                                and f.revision_seq < going.revision_seq
                            order by f.revision_seq desc
                            limit 1
                        ) restored
                    where n.resource_key is not null
                )
                select artifact_id, local_path
                from artifact
                where revision_id not in (select revision_id from kept)
                ",
                &[&kept_per_project],
            )
            .await
            .with_context(|| format!("{}: {kept_per_project}", function_name!()))?;

        rows.iter()
            .map(|row| -> Result<_, anyhow::Error> {
                Ok((
                    row.get("artifact_id"),
                    PathBuf::from_str(row.get("local_path"))?,
                ))
            })
            .collect()
    }

    /// Every artifact's local path, relative to where artifacts are stored.
    pub async fn artifact_paths(&self) -> Result<Vec<PathBuf>, anyhow::Error> {
        let con = self.db.get().await?;

        let rows = con
            .query("select local_path from artifact", &[])
            .await
            .with_context(|| function_name!().to_string())?;

        rows.iter()
            .map(|row| Ok(PathBuf::from_str(row.get("local_path"))?))
            .collect()
    }

    pub async fn delete_artifact(&self, artifact_id: &str) -> Result<(), anyhow::Error> {
        let con = self.db.get().await?;

        con.execute(
            "delete from artifact where artifact_id = $1",
            &[&artifact_id],
        )
        .await
        .with_context(|| format!("{}: {artifact_id}", function_name!()))?;

        Ok(())
    }

    pub async fn register_new_secret_version(
        &self,
        secret_name: &str,
        secret_environment: &str,
        valid_for: chrono::Duration,
        secret_value: &[u8],
    ) -> Result<String, anyhow::Error> {
        let existing_version: Option<i32> = self
            .db
            .get()
            .await?
            .query_opt(
                "
        select secret_version
        where
            secret_name = $1 and
            secret_environment = $2 and
            deleted_at is null
        order by created_at desc
        ",
                &[&secret_name, &secret_environment],
            )
            .await?
            .map(|row| row.get("secret_version"));

        let row = self
            .db
            .get()
            .await?
            .query_one(
                "
        insert into secret(
            secret_name,
            secret_environment,
            secret_version,
            valid_for_seconds,
            secret_value
        )
        values
            ($1, $2, $3, $4, $5)
        returning secret_id
        ",
                &[
                    &secret_name,
                    &secret_environment,
                    &existing_version.unwrap_or(1),
                    &valid_for.num_seconds(),
                    &secret_value,
                ],
            )
            .await?;

        let secret_id: String = row.get("secret_id");
        Ok(secret_id)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Revision {
    pub id: String,
    pub seq: i32,
    pub activated_at: Option<DateTime<Utc>>,
}

impl AntZooStorageClient {
    fn row_to_revision(&self, row: &Row) -> Revision {
        Revision {
            id: row.get("revision_id"),
            seq: row.get("revision_seq"),
            activated_at: row.get("activated_at"),
        }
    }

    pub async fn get_latest_revision(
        &self,
        project: &str,
    ) -> Result<Option<(String, Option<DateTime<Utc>>)>, anyhow::Error> {
        let row = self
            .db
            .get()
            .await?
            .query_opt(
                "
            select revision_id, activated_at
            from revision
            where
                project_id = $1
            order by revision_seq desc
            limit 1
            ",
                &[&project],
            )
            .await
            .context(format!("{}: {}", function_name!(), project))?
            .map(|r| (r.get("revision_id"), r.get("activated_at")));

        Ok(row)
    }

    /// The newest revision of `project` whose builds are all in, the one deploying or deployed;
    /// none if no revision of it ever was.
    pub async fn get_latest_activated_revision(
        &self,
        project: &str,
    ) -> Result<Option<String>, anyhow::Error> {
        let row = self
            .db
            .get()
            .await?
            .query_opt(
                "
            select revision_id
            from revision
            where
                project_id = $1
                and activated_at is not null
            order by revision_seq desc
            limit 1
            ",
                &[&project],
            )
            .await
            .context(format!("{}: {}", function_name!(), project))?
            .map(|r| r.get("revision_id"));

        Ok(row)
    }

    pub async fn get_revision(&self, revision_id: &str) -> Result<Option<Revision>, anyhow::Error> {
        let row = self
            .db
            .get()
            .await?
            .query_opt(
                "
            select revision_id, activated_at, revision_seq
            from revision
            where revision_id = $1
            ",
                &[&revision_id],
            )
            .await
            .context(format!("{}: {}", function_name!(), revision_id))?;

        Ok(row.map(|row| self.row_to_revision(&row)))
    }

    /// Once we've determined that all required artifacts for a revision are registered, mark it activated
    /// and it is now immutable. Architectures' uploads finish at once and can each find the revision
    /// complete, so only the one that activates it gets true and goes on to deploy it.
    pub async fn activate_revision(&self, revision_id: &str) -> Result<bool, anyhow::Error> {
        let con = self.db.get().await?;

        let activated = con
            .execute(
                "
                update revision
                set
                    activated_at = now(),
                    updated_at = now()
                where
                    revision_id = $1 and activated_at is null
                ",
                &[&revision_id],
            )
            .await?;

        Ok(activated == 1)
    }

    pub async fn get_host(
        &self,
        host_id: &str,
    ) -> Result<Option<(String, HostArchitecture)>, anyhow::Error> {
        let host = self
            .db
            .get()
            .await?
            .query_opt(
                "
                select host_id, architecture_id
                from host
                where host_id = $1",
                &[&host_id],
            )
            .await
            .with_context(|| format!("{}: {}", function_name!(), host_id))?
            .map(|row| -> Result<(String, HostArchitecture), anyhow::Error> {
                Ok((
                    row.get("host_id"),
                    HostArchitecture::from_str(row.get("architecture_id"))?,
                ))
            })
            .transpose()?;

        Ok(host)
    }

    pub async fn list_hosts(&self) -> Result<Vec<String>, anyhow::Error> {
        let hosts = self
            .db
            .get()
            .await?
            .query("select host_id from host", &[])
            .await
            .with_context(|| format!("{}", function_name!()))?
            .into_iter()
            .map(|row| -> String { row.get("host_id") })
            .collect();

        Ok(hosts)
    }
}
