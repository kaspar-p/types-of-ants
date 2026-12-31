//! The analytics_sync_schema step: every postgres database streams to ant-data-silo, its schema
//! following the database's migrations, see docs/design/2026-12-24-data-silo.md.
//!
//! On the source, a publication names every table, in any of its schemas, minus each column a
//! migration commented as `sensitive`, kept so by an event trigger after every DDL statement, which
//! refuses a table without a primary key. In the silo, a database named after the source holds its
//! mirror, which a subscription keeps, and its changelog, which a trigger on the mirror writes. The
//! silo's own database reads both through postgres_fdw, as the schemas `<source>` and
//! `<source>_changes`.
//!
//! The step runs only DDL. Every row reaches the silo through replication: a new table's copy, then
//! each change.

use std::net::IpAddr;

use ant_library::identity::{CERTIFICATE_FILE, KEY_FILE, ROOTS_FILE};
use anyhow::Context;
use tokio_postgres::Client;
use tracing::info;

use crate::{
    event_loop::migrate::{address, connect, databases, MigrationTarget},
    state::AntZookeeperState,
};

/// The project every other postgres database streams to.
pub const SILO_PROJECT: &str = "ant-data-silo";

/// The silo's role for /query, which ant-data-silo's first migration creates. It reads each
/// source's schemas.
pub const QUERY_ROLE: &str = "ant_data_silo_query";

/// What follows a source's name in the silo's schema of its changelog, `<source>_changes`.
pub const CHANGELOG_SCHEMA_SUFFIX: &str = "_changes";

/// On each source: the publication, and the role the silo's subscription logs in as with a
/// password, to a database without an identity, a test's or dev's. A fleet's silo logs in as its
/// identity's role.
const PUBLICATION: &str = "ant_data_silo";
const REPLICATION_ROLE: &str = "ant_data_silo";

/// A column whose comment starts so is never published.
const SENSITIVE: &str = "sensitive";

/// The schemas of a database's own tables, as a condition on `n`, a pg_namespace row: every one
/// but Postgres's. ant-data-farm's tables are in typesofants, ant-archive-db's in public.
const OWN_SCHEMAS: &str = r"n.nspname <> 'information_schema' and n.nspname not like 'pg\_%'";

/// The silo's schemas for each source's changelog, which a source's own schema can't share.
const CHANGELOG_SCHEMAS: [&str; 2] = ["changes", "changelog"];

/// The source's publication: every table in its own schemas, each with its columns but those
/// marked sensitive. The silo names a row by its table's primary key, so a table without one is
/// refused, as is a key marked sensitive. Naming rows by all their values instead would compare
/// whole rows on every update.
///
/// `ant_data_silo_publish` runs it after every DDL statement that can add a table or column or
/// mark one, inside the migration's transaction, so a row is never streamed with a column marked
/// in the same migration before the row was written.
fn source_functions() -> String {
    format!(
        r#"
create or replace function ant_data_silo_republish() returns void language plpgsql as $f$
declare
  spec text;
  t record;
begin
  for t in
    select n.nspname, c.relname from pg_class c
    join pg_namespace n on n.oid = c.relnamespace
    join pg_index i on i.indrelid = c.oid and i.indisprimary
    join pg_attribute a on a.attrelid = c.oid and a.attnum = any(i.indkey)
    where {OWN_SCHEMAS}
      and col_description(c.oid, a.attnum) like '{SENSITIVE}%'
  loop
    raise exception 'ANT-ERR-201: %.%''s primary key is marked {SENSITIVE}, but a key is how ant-data-silo names a row', t.nspname, t.relname;
  end loop;

  for t in
    select n.nspname, c.relname from pg_class c
    join pg_namespace n on n.oid = c.relnamespace
    where {OWN_SCHEMAS} and c.relkind in ('r', 'p')
      and not exists (select 1 from pg_index i where i.indrelid = c.oid and i.indisprimary)
  loop
    raise exception 'ANT-ERR-232: %.% has no primary key, but a key is how ant-data-silo names a row', t.nspname, t.relname;
  end loop;

  select string_agg(entry, ', ' order by entry) into spec from (
    select format('%I.%I', n.nspname, c.relname) || case when exists (
      select 1 from pg_attribute a
      where a.attrelid = c.oid and a.attnum > 0 and not a.attisdropped
        and col_description(c.oid, a.attnum) like '{SENSITIVE}%'
    ) then ' (' || (
      select string_agg(format('%I', a.attname), ', ' order by a.attnum) from pg_attribute a
      where a.attrelid = c.oid and a.attnum > 0 and not a.attisdropped and a.attgenerated = ''
        and coalesce(col_description(c.oid, a.attnum), '') not like '{SENSITIVE}%'
    ) || ')' else '' end as entry
    from pg_class c
    join pg_namespace n on n.oid = c.relnamespace
    where {OWN_SCHEMAS} and c.relkind in ('r', 'p')
  ) published;

  if spec is null then
    for t in select schemaname, tablename from pg_publication_tables where pubname = '{PUBLICATION}' loop
      execute format('alter publication {PUBLICATION} drop table %I.%I', t.schemaname, t.tablename);
    end loop;
  else
    execute format('alter publication {PUBLICATION} set table %s', spec);
  end if;
end
$f$;

-- A temporary table is never published, and a service making one, like ant-archive's vacuum,
-- doesn't own the publication, so a statement only about temporary relations leaves it alone.
create or replace function ant_data_silo_publish() returns event_trigger language plpgsql as $f$
begin
  if exists (
    select 1 from pg_event_trigger_ddl_commands() d
    where not (d.classid = 'pg_class'::regclass and exists (
      select 1 from pg_class c where c.oid = d.objid and c.relpersistence = 't'
    ))
  ) then
    perform ant_data_silo_republish();
  end if;
end
$f$;
"#
    )
}

/// How the silo's subscription logs in to a source.
enum Replication {
    /// As the silo's identity's role, `service.ant-data-silo.<role>`, with its certificate.
    Identity(String),
    /// As REPLICATION_ROLE, with this password, made again each sync.
    Password(String),
}

impl Replication {
    fn role(&self) -> &str {
        match self {
            Replication::Identity(name) => name,
            Replication::Password(_) => REPLICATION_ROLE,
        }
    }
}

/// Make the source streamable: its publication, the event trigger keeping it, and the role the
/// silo logs in as, if there's a silo. The role reads every table, as a new table's copy needs, in
/// a schema made later too; the publication is what decides which columns leave.
async fn prepare_source(
    source: &Client,
    replication: Option<&Replication>,
) -> Result<(), anyhow::Error> {
    let role = match replication {
        None => String::new(),
        Some(replication) => {
            let name = replication.role();
            let password = match replication {
                Replication::Identity(_) => String::new(),
                Replication::Password(password) => {
                    format!("alter role {} password {};", ident(name), literal(password))
                }
            };
            format!(
                "do $$ begin
                   if not exists (select 1 from pg_roles where rolname = {literal}) then
                     create role {role} login;
                   end if;
                 end $$;
                 alter role {role} replication;
                 {password}
                 grant pg_read_all_data to {role};",
                role = ident(name),
                literal = literal(name),
            )
        }
    };
    source
        .batch_execute(&format!(
            "do $$ begin
               if not exists (select 1 from pg_publication where pubname = '{PUBLICATION}') then
                 create publication {PUBLICATION};
               end if;
             end $$;
             {role}
             {functions}
             do $$ begin
               if not exists (select 1 from pg_event_trigger where evtname = 'ant_data_silo_publish') then
                 create event trigger ant_data_silo_publish on ddl_command_end
                   when tag in ('CREATE TABLE', 'CREATE TABLE AS', 'SELECT INTO', 'ALTER TABLE', 'COMMENT')
                   execute function ant_data_silo_publish();
               end if;
             end $$;
             select ant_data_silo_republish();",
            functions = source_functions(),
        ))
        .await
        .context("prepare the source's publication")
}

/// A published column, as the silo makes it.
#[derive(Debug)]
struct Column {
    name: String,
    /// The source's type, or text for one the silo doesn't have, like an enum: replication sends
    /// values as text, which text takes as they are.
    sql_type: String,
    key: bool,
}

#[derive(Debug)]
struct Table {
    /// The source's schema for it, which the mirror keeps: replication names a table by both.
    schema: String,
    name: String,
    columns: Vec<Column>,
}

impl Table {
    fn qualified(&self) -> String {
        format!("{}.{}", ident(&self.schema), ident(&self.name))
    }
}

/// The source's published tables and their published columns, in order.
async fn published(source: &Client) -> Result<Vec<Table>, anyhow::Error> {
    let rows = source
        .query(
            "select pt.schemaname::text, pt.tablename::text, a.attname::text,
                    case when t.typnamespace = 'pg_catalog'::regnamespace
                      then format_type(a.atttypid, a.atttypmod) else 'text' end,
                    coalesce(a.attnum = any(i.indkey), false)
             from pg_publication_tables pt
             join pg_class c on c.relname = pt.tablename
               and c.relnamespace = pt.schemaname::regnamespace
             join pg_attribute a on a.attrelid = c.oid and a.attname = any(pt.attnames)
             join pg_type t on t.oid = a.atttypid
             left join pg_index i on i.indrelid = c.oid and i.indisprimary
             where pt.pubname = $1
             order by pt.schemaname, pt.tablename, a.attnum",
            &[&PUBLICATION],
        )
        .await
        .context("read the source's publication")?;

    let mut tables: Vec<Table> = vec![];
    for row in rows {
        let (schema, table): (String, String) = (row.get(0), row.get(1));
        let column = Column {
            name: row.get(2),
            sql_type: row.get(3),
            key: row.get(4),
        };
        match tables.last_mut() {
            Some(last) if last.schema == schema && last.name == table => last.columns.push(column),
            _ => tables.push(Table {
                schema,
                name: table,
                columns: vec![column],
            }),
        }
    }
    Ok(tables)
}

/// Refuse tables the silo can't tell apart: it reads a source's tables by name alone, in one
/// schema, and keeps their changelogs in schemas of its own.
fn check_names(project: &str, tables: &[Table]) -> Result<(), anyhow::Error> {
    for (i, table) in tables.iter().enumerate() {
        if CHANGELOG_SCHEMAS.contains(&table.schema.as_str()) {
            anyhow::bail!(
                "{project}'s {} is in a schema named {}, which {SILO_PROJECT} keeps changelogs in",
                table.name,
                table.schema
            );
        }
        if let Some(other) = tables[..i].iter().find(|t| t.name == table.name) {
            anyhow::bail!(
                "{project} has {}.{} and {}.{}, which {SILO_PROJECT} would both read as {}",
                other.schema,
                other.name,
                table.schema,
                table.name,
                table.name
            );
        }
    }
    Ok(())
}

/// The changelog's own columns, ahead of the table's: the order the silo applied each change, which
/// is the order the source committed them, the change, and when it was applied.
const CHANGELOG_COLUMNS: &str =
    "_seq bigint not null, _op text not null, _applied_at timestamp with time zone not null";

/// The changelog's trigger function, run by each mirror table's triggers as the subscription
/// writes the mirror.
const CHANGELOG_FUNCTION: &str = r#"
create schema if not exists changes;
create schema if not exists changelog;
create sequence if not exists changes.seq;
create or replace function changes.record() returns trigger language plpgsql as $f$
declare
  change jsonb := jsonb_build_object(
    '_seq', nextval('changes.seq'), '_op', lower(tg_op), '_applied_at', now());
begin
  if tg_op = 'DELETE' then
    change := to_jsonb(old) || change;
  elsif tg_op in ('INSERT', 'UPDATE') then
    change := to_jsonb(new) || change;
  end if;
  execute format(
    'insert into changes.%I select * from jsonb_populate_record(null::changes.%I, $1)',
    tg_table_name, tg_table_name) using change;
  return null;
end
$f$;
"#;

/// The columns `schema.table` has in the silo, with their types.
async fn existing_columns(
    client: &Client,
    schema: &str,
    table: &str,
) -> Result<Vec<(String, String)>, anyhow::Error> {
    Ok(client
        .query(
            "select a.attname::text, format_type(a.atttypid, a.atttypmod)
             from pg_attribute a
             join pg_class c on c.oid = a.attrelid
             where c.relnamespace = $1::text::regnamespace and c.relname = $2
               and a.attnum > 0 and not a.attisdropped",
            &[&schema, &table],
        )
        .await?
        .into_iter()
        .map(|r| (r.get(0), r.get(1)))
        .collect())
}

/// Give `table` in `schema` every published column it doesn't have, and the source's type for each
/// whose type changed. A column is never dropped: one the source drops or renames stays, with the
/// values it had.
async fn add_columns(client: &Client, schema: &str, table: &Table) -> Result<(), anyhow::Error> {
    let existing = existing_columns(client, schema, &table.name).await?;
    let qualified = format!("{}.{}", ident(schema), ident(&table.name));
    for column in &table.columns {
        match existing.iter().find(|(name, _)| *name == column.name) {
            None => {
                client
                    .batch_execute(&format!(
                        "alter table {qualified} add column {} {}",
                        ident(&column.name),
                        column.sql_type
                    ))
                    .await
                    .with_context(|| format!("add {qualified}.{}", column.name))?;
            }
            Some((_, sql_type)) if *sql_type != column.sql_type => {
                client
                    .batch_execute(&format!(
                        "alter table {qualified} alter column {name} type {sql_type} using {name}::{sql_type}",
                        name = ident(&column.name),
                        sql_type = column.sql_type
                    ))
                    .await
                    .with_context(|| format!("change {qualified}.{}'s type", column.name))?;
            }
            Some(_) => {}
        }
    }
    Ok(())
}

/// The source's tables in its silo database: each mirror table, its changelog table, the triggers
/// that write one from the other, and the changelog's view with each change's commit time.
async fn prepare_mirror(silo: &Client, tables: &[Table]) -> Result<(), anyhow::Error> {
    silo.batch_execute(CHANGELOG_FUNCTION)
        .await
        .context("create the changelog's function")?;

    for table in tables {
        let name = ident(&table.name);
        let mirror = table.qualified();
        let keys: Vec<&Column> = table.columns.iter().filter(|c| c.key).collect();
        let key_columns = keys
            .iter()
            .map(|c| format!("{} {}", ident(&c.name), c.sql_type))
            .collect::<Vec<_>>()
            .join(", ");
        let primary_key = keys
            .iter()
            .map(|c| ident(&c.name))
            .collect::<Vec<_>>()
            .join(", ");
        silo.batch_execute(&format!(
            "create schema if not exists {schema};
             create table if not exists {mirror} ({key_columns}, primary key ({primary_key}));
             create table if not exists changes.{name} ({CHANGELOG_COLUMNS});",
            schema = ident(&table.schema),
        ))
        .await
        .with_context(|| format!("create {}", table.name))?;

        add_columns(silo, &table.schema, table).await?;
        add_columns(silo, "changes", table).await?;

        // The subscription's apply worker runs as a replica, so the triggers fire for it only if
        // they're ALWAYS. A table's copy fires them too, so its changelog starts with its rows.
        // Made only where they aren't, as making them waits on the table: on a copy into it,
        // hours for a large one, with the subscription's changes queued behind.
        let triggers = silo
            .query_one(
                "select count(*) from pg_trigger
                 where tgrelid = $1::text::regclass and tgname in ('record', 'record_truncate')
                   and tgenabled = 'A'",
                &[&mirror],
            )
            .await?
            .get::<_, i64>(0);
        if triggers < 2 {
            silo.batch_execute(&format!(
                "create or replace trigger record after insert or update or delete on {mirror}
                   for each row execute function changes.record();
                 create or replace trigger record_truncate after truncate on {mirror}
                   for each statement execute function changes.record();
                 alter table {mirror} enable always trigger record;
                 alter table {mirror} enable always trigger record_truncate;"
            ))
            .await
            .with_context(|| format!("create {}'s triggers", table.name))?;
        }
        silo.batch_execute(&format!(
            "drop view if exists changelog.{name};
             create view changelog.{name} as
               select pg_xact_commit_timestamp(xmin) as _committed_at, * from changes.{name};"
        ))
        .await
        .with_context(|| format!("create {}'s changelog", table.name))?;
    }
    Ok(())
}

/// Whether the silo's database already subscribes to its source.
async fn subscribed(silo: &Client, name: &str) -> Result<bool, anyhow::Error> {
    Ok(silo
        .query_opt(
            "select 1 from pg_subscription
             where subname = $1 and subdbid = (select oid from pg_database where datname = current_database())",
            &[&name],
        )
        .await?
        .is_some())
}

/// Give the silo's subscription, if there's one, where it reaches the source and how it logs in,
/// the password `prepare_source` just gave its role, if it has one, which the source now asks for.
async fn point(silo: &Client, name: &str, conninfo: &str) -> Result<(), anyhow::Error> {
    if subscribed(silo, name).await? {
        silo.batch_execute(&format!(
            "alter subscription {sub} connection {conninfo}",
            sub = ident(name),
            conninfo = literal(conninfo)
        ))
        .await
        .context("point the subscription at the source")?;
    }
    Ok(())
}

/// The silo's subscription to the source at `conninfo`: made, or, already pointed at the source
/// by `point`, refreshed for any table the source published since. A source made again, a new
/// database, has no slot for the subscription to stream from: it's subscribed to again, as a new
/// source is.
async fn subscribe(
    silo: &Client,
    source: &Client,
    name: &str,
    conninfo: &str,
    tables: &[Table],
) -> Result<(), anyhow::Error> {
    if subscribed(silo, name).await? {
        let slot = source
            .query_opt(
                "select 1 from pg_replication_slots where slot_name = $1",
                &[&name],
            )
            .await
            .context("find the subscription's slot")?
            .is_some();
        if slot {
            silo.batch_execute(&format!(
                "alter subscription {} refresh publication",
                ident(name)
            ))
            .await
            .context("refresh the subscription")?;
            return Ok(());
        }
        info!("{name}'s source has no slot for its subscription, made again: subscribing again");
        // Without its slot, which is gone with the source it was on.
        for statement in ["disable", "set (slot_name = none)"] {
            silo.batch_execute(&format!("alter subscription {} {statement}", ident(name)))
                .await
                .context("detach the subscription from its slot")?;
        }
        silo.batch_execute(&format!("drop subscription {}", ident(name)))
            .await
            .context("drop the subscription")?;
    }

    // A new subscription copies every table from a slot of its own. A slot left on the source by
    // a silo that's gone would refuse the new one's name, and mirror rows left from it would
    // collide with the copy: both go.
    source
        .query(
            "select pg_drop_replication_slot(slot_name) from pg_replication_slots
             where slot_name = $1 and not active",
            &[&name],
        )
        .await
        .context("drop the source's old slot")?;
    // Emptied only where there are rows, so the changelog's truncate marks a copy made again.
    let mut mirrored = vec![];
    for table in tables.iter().map(Table::qualified) {
        let rows: bool = silo
            .query_one(&format!("select exists (select 1 from {table})"), &[])
            .await?
            .get(0);
        if rows {
            mirrored.push(table);
        }
    }
    if !mirrored.is_empty() {
        info!("Copying {name} again: emptying its mirror");
        silo.batch_execute(&format!("truncate {}", mirrored.join(", ")))
            .await
            .context("empty the mirror")?;
    }
    silo.batch_execute(&format!(
        "create subscription {sub} connection {conninfo} publication {PUBLICATION}",
        sub = ident(name),
        conninfo = literal(conninfo)
    ))
    .await
    .context("subscribe to the source")
}

/// The silo's own database reading the source's: a foreign server for it, logged into as a role
/// that reads only it, and the schemas `<name>`, every mirror schema's tables imported into one,
/// and `<name>_changes`, its changelog, which only the query role may read. The schemas are made
/// again in one transaction, so a query sees either the old ones or the new.
///
/// The silo reaches itself through its unix socket, which lets anyone in without a password, as
/// ant-base-db's pg_hba.conf does: a mapping that doesn't require one, which only a superuser can
/// make, lets the query role, which isn't one, use it.
async fn expose(
    silo: &Client,
    silo_source: &Client,
    name: &str,
    tables: &[Table],
) -> Result<(), anyhow::Error> {
    let mut mirror_schemas: Vec<String> = tables.iter().map(|t| ident(&t.schema)).collect();
    mirror_schemas.sort();
    mirror_schemas.dedup();
    let read = mirror_schemas
        .iter()
        .map(String::as_str)
        .chain(["changelog"])
        .collect::<Vec<_>>()
        .join(", ");
    let reader = format!("{name}_reader");
    silo.batch_execute(&format!(
        "do $$ begin
           if not exists (select 1 from pg_roles where rolname = {reader_literal}) then
             create role {reader} login;
           end if;
         end $$;
         alter role {reader} password null;",
        reader = ident(&reader),
        reader_literal = literal(&reader),
    ))
    .await
    .context("create the source's reader")?;

    silo_source
        .batch_execute(&format!(
            "grant usage on schema {read} to {reader};
             grant select on all tables in schema {read} to {reader};",
            reader = ident(&reader)
        ))
        .await
        .context("let the reader read the mirror")?;

    let port: String = silo.query_one("show port", &[]).await?.get(0);
    let socket: String = silo
        .query_one(
            "select split_part(current_setting('unix_socket_directories'), ',', 1)",
            &[],
        )
        .await?
        .get(0);
    let changes = format!("{name}{CHANGELOG_SCHEMA_SUFFIX}");
    let imports = mirror_schemas
        .iter()
        .map(|mirror| {
            format!(
                "import foreign schema {mirror} from server {server} into {schema};",
                server = ident(name),
                schema = ident(name)
            )
        })
        .collect::<String>();
    silo.batch_execute(&format!(
        "create extension if not exists postgres_fdw;
         create server if not exists {server} foreign data wrapper postgres_fdw
           options (host {socket}, port {port}, dbname {dbname});
         alter server {server} options (set host {socket});
         begin;
         drop user mapping if exists for public server {server};
         create user mapping for public server {server}
           options (user {reader}, password_required 'false');
         drop schema if exists {schema} cascade;
         create schema {schema};
         {imports}
         drop schema if exists {changes} cascade;
         create schema {changes};
         import foreign schema changelog from server {server} into {changes};
         grant usage on schema {schema}, {changes} to {QUERY_ROLE};
         grant select on all tables in schema {schema}, {changes} to {QUERY_ROLE};
         commit;",
        server = ident(name),
        schema = ident(name),
        changes = ident(&changes),
        port = literal(&port),
        socket = literal(socket.trim()),
        dbname = literal(name),
        reader = literal(&reader),
    ))
    .await
    .context("import the source's schemas")
}

/// Make `project`'s database, `source`, stream to the silo, its silo schema following its
/// migrations. Without a silo in the environment the source is still made streamable, ready for
/// one.
pub async fn sync(
    project: &str,
    source: &MigrationTarget,
    silo: Option<&MigrationTarget>,
) -> Result<(), anyhow::Error> {
    let source_client = connect(source).await?;
    let Some(silo) = silo else {
        prepare_source(&source_client, None).await?;
        info!("No {SILO_PROJECT} here, {project} is ready to stream to one");
        return Ok(());
    };

    let name = database_name(project);
    let silo_client = connect(silo).await?;
    let exists = silo_client
        .query_opt("select 1 from pg_database where datname = $1", &[&name])
        .await?
        .is_some();
    if !exists {
        silo_client
            .batch_execute(&format!("create database {}", ident(&name)))
            .await
            .with_context(|| format!("create the silo's {name}"))?;
    }
    let silo_source = connect(&MigrationTarget {
        database: name.clone(),
        ..silo.clone()
    })
    .await?;

    // Where the silo reaches the source and how it logs in, made again each sync: a password only
    // the two ends ever hold, for a source without an identity. The subscription gets it straight
    // after the source does, before anything that waits or fails, like a mirror table a copy
    // holds: a sync failing between the two would leave the subscription unable to log in,
    // replication stopped.
    let (replication, conninfo) = match (&source.tls, &silo.tls) {
        (Some(source_tls), Some(silo_tls)) => (
            Replication::Identity(silo_tls.name.clone()),
            tls_conninfo(
                source,
                &source_tls.name,
                address(&source.host, source.port).await?,
                &silo_tls.name,
            ),
        ),
        (None, None) => {
            let password = password();
            let conninfo = password_conninfo(source, &password);
            (Replication::Password(password), conninfo)
        }
        _ => anyhow::bail!("{project} and {SILO_PROJECT} are either both reached over TLS or neither"),
    };
    prepare_source(&source_client, Some(&replication)).await?;
    point(&silo_source, &name, &conninfo).await?;

    let tables = published(&source_client).await?;
    check_names(project, &tables)?;
    prepare_mirror(&silo_source, &tables).await?;
    subscribe(&silo_source, &source_client, &name, &conninfo, &tables).await?;
    expose(&silo_client, &silo_source, &name, &tables).await?;
    if let Replication::Identity(_) = replication {
        // The role it logged in as with a password, before it had an identity.
        source_client
            .batch_execute(&format!("drop role if exists {}", ident(REPLICATION_ROLE)))
            .await
            .context("drop the source's password role")?;
    }

    info!(
        "{project} streams {} tables to {SILO_PROJECT}'s {name}",
        tables.len()
    );
    Ok(())
}

/// Where the silo's own copies of its identity are, in its database's container: the hand's, which
/// each database's docker-compose.yml mounts as ANT_DB_TLS_COPIES.
const SILO_TLS_COPIES: &str = "/run/ant-db-tls";

/// How the silo's subscription reaches `source`, named `name`, at `address`: checking it's the
/// source, and logging in as `silo`, the silo's identity, with its certificate.
fn tls_conninfo(source: &MigrationTarget, name: &str, address: IpAddr, silo: &str) -> String {
    format!(
        "host={name} hostaddr={address} port={} dbname={} user={silo} sslmode=verify-full \
         sslcert={SILO_TLS_COPIES}/{CERTIFICATE_FILE} sslkey={SILO_TLS_COPIES}/{KEY_FILE} \
         sslrootcert={SILO_TLS_COPIES}/{ROOTS_FILE}",
        source.port, source.database
    )
}

/// How the silo's subscription reaches `source` without an identity: as REPLICATION_ROLE, with
/// `password`.
fn password_conninfo(source: &MigrationTarget, password: &str) -> String {
    format!(
        "host={} port={} dbname={} user={REPLICATION_ROLE} password={password}",
        source.host, source.port, source.database
    )
}

/// The analytics_sync_schema step: `project`'s database streams to the environment's silo, which
/// has its schema as the migrations before it left it. The silo's own step syncs every database in
/// the environment, so a silo deployed after them has them all.
pub(crate) async fn sync_schema_step(
    state: &AntZookeeperState,
    project: &str,
    environment: &str,
) -> Result<(), anyhow::Error> {
    let databases = databases(state, environment).await?;
    let silo = databases
        .iter()
        .find(|(p, _)| p == SILO_PROJECT)
        .map(|(_, target)| target);

    if project == SILO_PROJECT {
        for (source_project, source) in databases.iter().filter(|(p, _)| p != SILO_PROJECT) {
            sync(source_project, source, silo).await?;
        }
        return Ok(());
    }

    let (_, source) = databases
        .iter()
        .find(|(p, _)| p == project)
        .with_context(|| {
            format!("{project} isn't a postgres database registered in Consul in {environment}")
        })?;
    sync(project, source, silo).await
}

/// The name of `project`'s database in the silo, its schemas, subscription and slot:
/// ant-data-farm's is ant_data_farm.
pub fn database_name(project: &str) -> String {
    project.replace('-', "_")
}

/// A password for a role only ant-zookeeper and the silo log in as: 32 random bytes, as hex.
fn password() -> String {
    let mut bytes = [0u8; 32];
    ant_library::rng::Rng::fill(&ant_library::rng::SystemRng, &mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// `name` as an SQL identifier.
fn ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// `value` as an SQL string literal.
fn literal(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

#[cfg(test)]
mod tests {
    use std::net::IpAddr;

    use ant_library::tls::Files;

    use super::{password_conninfo, tls_conninfo};
    use crate::event_loop::migrate::{MigrationTarget, TargetTls};

    fn source(tls: Option<TargetTls>) -> MigrationTarget {
        MigrationTarget {
            host: "192.168.1.5".to_string(),
            port: 7001,
            database: "typesofants".to_string(),
            tls,
        }
    }

    /// The silo logs in as its identity's role, with its certificate and no password.
    #[test]
    fn tls_conninfo_reaches_a_source_logging_in_as_the_silos_identity() {
        let tls = TargetTls {
            files: Files::new("/laptop/tls"),
            name: "service.ant-data-farm.prod".to_string(),
        };
        let address: IpAddr = "192.168.1.5".parse().unwrap();

        assert_eq!(
            tls_conninfo(
                &source(Some(tls)),
                "service.ant-data-farm.prod",
                address,
                "service.ant-data-silo.prod"
            ),
            "host=service.ant-data-farm.prod hostaddr=192.168.1.5 port=7001 dbname=typesofants \
             user=service.ant-data-silo.prod sslmode=verify-full \
             sslcert=/run/ant-db-tls/cert.pem sslkey=/run/ant-db-tls/key.pem \
             sslrootcert=/run/ant-db-tls/roots.pem"
        );
    }

    #[test]
    fn password_conninfo_reaches_a_source_without_an_identity_by_its_password() {
        assert_eq!(
            password_conninfo(&source(None), "pw"),
            "host=192.168.1.5 port=7001 dbname=typesofants user=ant_data_silo password=pw"
        );
    }
}
