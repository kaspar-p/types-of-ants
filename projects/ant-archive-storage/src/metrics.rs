use ant_library::metrics::{Family, Gauge, Histogram};
use prometheus_client::{encoding::EncodeLabelSet, metrics::histogram::exponential_buckets};

#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
pub struct PhaseLabels {
    /// receive, check, copy, fsync or rename.
    pub phase: String,
}

fn phase_buckets() -> Histogram {
    // 1ms to about 30s: a fast disk's rename to a slow link's receive.
    Histogram::new(exponential_buckets(0.001, 2.0, 16))
}

ant_library::metrics! {
    pub struct Metrics {
        /// Bytes of blobs on this node's disk, from their metadata: summed at the start, then kept
        /// by each PUT and DELETE.
        bytes_stored: Gauge,
        /// Seconds a blob PUT spent in each phase: receiving the body, checking it decrypts,
        /// copying it to disk, fsyncing it, and renaming it into place.
        blob_put_phase_seconds: Family<PhaseLabels, Histogram, fn() -> Histogram> =
            Family::new_with_constructor(phase_buckets),
    }
}
