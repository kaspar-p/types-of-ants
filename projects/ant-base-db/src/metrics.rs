use ant_library::metrics::{Counter, Family};
use prometheus_client::encoding::EncodeLabelSet;

#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
pub struct DumpLabels {
    /// "complete", or "failed": before its first byte, a 500, or partway, a broken 200.
    pub result: String,
}

ant_library::metrics! {
    pub struct Metrics {
        /// Dumps asked for, by how they ended. A dump that fails partway was a 200 to the HTTP
        /// metrics.
        dumps: Family<DumpLabels, Counter>,
        /// Bytes of dumps sent, whole or not.
        dump_bytes: Counter,
    }
}
