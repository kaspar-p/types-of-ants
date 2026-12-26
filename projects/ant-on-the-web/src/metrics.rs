use ant_library::metrics::Counter;

ant_library::metrics! {
    pub struct Metrics {
        /// Requests whose auth cookie didn't verify, as a login or an API token: a key since
        /// replaced, a forged cookie, or a secret of another kind. No cookie at all isn't one,
        /// every logged-out page asks without it.
        invalid_auth_tokens: Counter,
    }
}
