use ant_library::metrics::{Counter, Family, Histogram};
use prometheus_client::{encoding::EncodeLabelSet, metrics::histogram::exponential_buckets};

#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
pub struct NodeLabels {
    /// The storage node's host, like antworker003.
    pub node: String,
}

fn shard_put_buckets() -> Histogram {
    // 10ms to about 80s: a LAN node's small shard to a slow off-site node's 4MB one.
    Histogram::new(exponential_buckets(0.01, 2.0, 14))
}

ant_library::metrics! {
    pub struct Metrics {
        /// Seconds a storage node took to take a shard, from sending it to its 201, by node.
        shard_put_seconds: Family<NodeLabels, Histogram, fn() -> Histogram> =
            Family::new_with_constructor(shard_put_buckets),
        /// Bytes of shards a storage node took, by node. Over shard_put_seconds, its throughput.
        shard_put_bytes: Family<NodeLabels, Counter>,
        /// Shard PUTs a storage node failed, by node. Each is placed on another node instead.
        shard_put_failures: Family<NodeLabels, Counter>,
    }
}
