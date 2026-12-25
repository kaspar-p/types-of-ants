//! ant-data-silo, every database's mirror and changelog, read-only: SQL against it, and the tables
//! and columns it has. See docs/design/2026-12-24-data-silo.md.

pub mod query;
pub mod schema;

#[derive(clap::Args)]
pub struct DbCmd {
    #[command(subcommand)]
    command: Command,
}

#[derive(clap::Subcommand)]
enum Command {
    Query(query::QueryCmd),
    Schema(schema::SchemaCmd),
}

pub async fn db(cmd: DbCmd) -> Result<(), anyhow::Error> {
    match cmd.command {
        Command::Query(cmd) => query::query(cmd).await,
        Command::Schema(cmd) => schema::schema(cmd).await,
    }
}
