use ant_library::metrics::Counter;

ant_library::metrics! {
    pub struct Metrics {
        /// Scheduled tweets that failed. The database only records the ones that went out.
        tweets_failed: Counter,
    }
}
