use ant_library::metrics::Gauge;

ant_library::metrics! {
    pub struct Metrics {
        /// Logical bytes stored on this node since it started, as ant-archive sent them.
        bytes_stored: Gauge,
    }
}
