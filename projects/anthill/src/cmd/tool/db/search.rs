//! ant-data-silo's schema: the tables `ah tool db query` reads and their columns, from
//! information_schema, as the silo's query role sees them.

use super::query::{print, SiloArgs};

/// Print every table ant-data-silo's queries read and its columns, or one table's.
#[derive(clap::Args)]
pub struct SearchCmd {
    /// One table, `<table>` or `<schema>.<table>`, like ant_data_farm.web_action.
    table: Option<String>,

    #[command(flatten)]
    silo: SiloArgs,
}

pub async fn search(cmd: SearchCmd) -> Result<(), anyhow::Error> {
    print(&cmd.silo, &sql(cmd.table.as_deref())).await
}

/// information_schema's columns of every table the query role reads, or of `table`.
fn sql(table: Option<&str>) -> String {
    let filter = match table.map(|t| t.split_once('.').map_or((None, t), |(s, t)| (Some(s), t))) {
        None => String::new(),
        Some((None, table)) => format!(" and table_name = {}", literal(table)),
        Some((Some(schema), table)) => format!(
            " and table_schema = {} and table_name = {}",
            literal(schema),
            literal(table)
        ),
    };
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

    async fn columns(table: Option<&str>) -> Vec<Vec<Option<String>>> {
        let (_db, hand) = silo_hand().await;
        ask(&hand.base_url(), "ah-token", &sql(table))
            .await
            .unwrap()
            .rows
    }

    fn row(values: &[&str]) -> Vec<Option<String>> {
        values.iter().map(|v| Some(v.to_string())).collect()
    }

    #[tokio::test]
    async fn search_lists_every_column_the_query_role_reads() {
        assert_eq!(
            columns(None).await,
            vec![
                row(&["ant_data_farm", "ant", "ant_id", "integer", "NO"]),
                row(&["ant_data_farm", "ant", "content", "text", "YES"]),
            ]
        );
    }

    #[tokio::test]
    async fn search_of_a_table_lists_only_its_columns() {
        assert_eq!(columns(Some("ant_data_farm.ant")).await.len(), 2);
        assert_eq!(columns(Some("ant")).await.len(), 2);
        assert!(columns(Some("ant_data_farm.missing")).await.is_empty());
        assert!(columns(Some("other.ant")).await.is_empty());
    }

    /// A name is a value, never SQL.
    #[tokio::test]
    async fn search_of_a_table_named_with_a_quote_finds_nothing() {
        assert!(columns(Some("ant' or 'a' = 'a")).await.is_empty());
    }
}
