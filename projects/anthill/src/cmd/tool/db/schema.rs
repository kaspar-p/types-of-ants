//! ant-data-silo's schema: the tables `ah tool db query` reads and their columns, from
//! information_schema, as the silo's query role sees them.

use ant_zookeeper::event_loop::analytics::CHANGELOG_SCHEMA_SUFFIX;

use super::query::{print, SiloArgs};

/// Print every table ant-data-silo's queries read and its columns, or one table's.
#[derive(clap::Args)]
pub struct SchemaCmd {
    /// One table, `<table>` or `<schema>.<table>`, like ant_data_farm.web_action.
    table: Option<String>,

    /// The changelogs too, `<source>_changes`, each a mirror table's columns after its own.
    #[arg(long)]
    all: bool,

    #[command(flatten)]
    silo: SiloArgs,
}

pub async fn schema(cmd: SchemaCmd) -> Result<(), anyhow::Error> {
    print(&cmd.silo, &sql(cmd.table.as_deref(), cmd.all)).await
}

/// information_schema's columns of every table the query role reads, or of `table`. Without
/// `all`, only the mirror's, unless `table` names a changelog's schema.
fn sql(table: Option<&str>, all: bool) -> String {
    let (schema, table) =
        match table.map(|t| t.split_once('.').map_or((None, t), |(s, t)| (Some(s), t))) {
            None => (None, None),
            Some((schema, table)) => (schema, Some(table)),
        };
    let mut filter = String::new();
    if let Some(schema) = schema {
        filter.push_str(&format!(" and table_schema = {}", literal(schema)));
    } else if !all {
        filter.push_str(&format!(
            " and right(table_schema, {}) <> {}",
            CHANGELOG_SCHEMA_SUFFIX.len(),
            literal(CHANGELOG_SCHEMA_SUFFIX)
        ));
    }
    if let Some(table) = table {
        filter.push_str(&format!(" and table_name = {}", literal(table)));
    }
    format!(
        "select table_schema, table_name, column_name, data_type, is_nullable
         from information_schema.columns
         where table_schema not in ('pg_catalog', 'information_schema'){filter}
         order by table_schema, table_name, ordinal_position"
    )
}

/// `value` as an SQL string literal.
fn literal(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

#[cfg(test)]
mod test {
    use super::sql;
    use crate::cmd::tool::db::query::{ask, test::silo_hand};

    async fn columns(table: Option<&str>, all: bool) -> Vec<Vec<Option<String>>> {
        let (_db, hand) = silo_hand().await;
        ask(&reqwest::Client::new(), &hand.base_url(), &sql(table, all))
            .await
            .unwrap()
            .rows
    }

    fn row(values: &[&str]) -> Vec<Option<String>> {
        values.iter().map(|v| Some(v.to_string())).collect()
    }

    #[tokio::test]
    async fn schema_lists_every_mirror_column_the_query_role_reads() {
        assert_eq!(
            columns(None, false).await,
            vec![
                row(&["ant_data_farm", "ant", "ant_id", "integer", "NO"]),
                row(&["ant_data_farm", "ant", "content", "text", "YES"]),
            ]
        );
    }

    #[tokio::test]
    async fn schema_all_lists_the_changelogs_too() {
        assert_eq!(
            columns(None, true).await,
            vec![
                row(&["ant_data_farm", "ant", "ant_id", "integer", "NO"]),
                row(&["ant_data_farm", "ant", "content", "text", "YES"]),
                row(&["ant_data_farm_changes", "ant", "_seq", "bigint", "YES"]),
                row(&["ant_data_farm_changes", "ant", "ant_id", "integer", "YES"]),
            ]
        );
    }

    #[tokio::test]
    async fn schema_of_a_table_lists_only_its_columns() {
        assert_eq!(columns(Some("ant_data_farm.ant"), false).await.len(), 2);
        assert_eq!(columns(Some("ant"), false).await.len(), 2);
        assert_eq!(columns(Some("ant"), true).await.len(), 4);
        assert!(columns(Some("ant_data_farm.missing"), false)
            .await
            .is_empty());
        assert!(columns(Some("other.ant"), false).await.is_empty());
    }

    /// A changelog named by its schema is what was asked for.
    #[tokio::test]
    async fn schema_of_a_changelog_lists_its_columns() {
        assert_eq!(
            columns(Some("ant_data_farm_changes.ant"), false).await,
            vec![
                row(&["ant_data_farm_changes", "ant", "_seq", "bigint", "YES"]),
                row(&["ant_data_farm_changes", "ant", "ant_id", "integer", "YES"]),
            ]
        );
    }

    /// A name is a value, never SQL.
    #[tokio::test]
    async fn schema_of_a_table_named_with_a_quote_finds_nothing() {
        assert!(columns(Some("ant' or 'a' = 'a"), true).await.is_empty());
    }
}
