use ant_library::metrics::Gauge;

ant_library::metrics! {
    pub struct Metrics {
        /// Bytes on disk stored on this node since it started, from the blobs' metadata.
        bytes_stored: Gauge,
    }
}
