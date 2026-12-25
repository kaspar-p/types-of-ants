use ant_library::metrics::{Counter, Family, Gauge};
use prometheus_client::encoding::EncodeLabelSet;

#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
pub struct DumpLabels {
    /// "complete", or "failed": before its first byte, a 500, or partway, a broken 200.
    pub result: String,
}

#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
pub struct CopyLabels {
    /// The database of the server the copy runs in, like ant-data-silo's ant_data_farm.
    pub database: String,
    /// The table, with its schema, like typesofants.web_action.
    pub table: String,
    /// "COPY FROM", into the table, like a subscription's first copy, or "COPY TO".
    pub command: String,
}

#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
pub struct TableLabels {
    /// The table, with its schema, like typesofants.web_action.
    pub table: String,
}

ant_library::metrics! {
    pub struct Metrics {
        /// Dumps asked for, by how they ended. A dump that fails partway was a 200 to the HTTP
        /// metrics.
        dumps: Family<DumpLabels, Counter>,
        /// Bytes of dumps sent, whole or not.
        dump_bytes: Counter,
        /// Rows each COPY running in the server has taken so far, like ant-data-silo's
        /// subscription copying a source's table: its deriv is the copy's rate.
        copy_rows: Family<CopyLabels, Gauge>,
        /// Bytes each COPY running in the server has taken so far.
        copy_bytes: Family<CopyLabels, Gauge>,
        /// Rows Postgres estimates each of the database's tables has, as of its last analyze:
        /// how many a copy of it takes.
        table_rows: Family<TableLabels, Gauge>,
    }
}
