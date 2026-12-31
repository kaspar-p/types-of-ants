//! Errors as logs need them: with their causes, which `{e}` leaves out. A reqwest error prints
//! "error sending request for url (...)", its cause says whether the connection was refused,
//! reset or timed out.

use std::error::Error;
use std::fmt::Display;

/// `e` and each error that caused it, joined by ": ". A cause whose message is already in the text,
/// like one wrapped with thiserror's `#[error("...: {0}")]`, isn't repeated. For an
/// `anyhow::Error`, `{e:#}` does the same.
pub fn chain(e: &dyn Error) -> String {
    // Each error alone, as Display, is what this joins.
    let mut text = (e as &dyn Display).to_string();
    let mut cause = e.source();
    while let Some(c) = cause {
        let message = (c as &dyn Display).to_string();
        if !text.contains(&message) {
            text = format!("{text}: {message}");
        }
        cause = c.source();
    }
    text
}

#[cfg(test)]
mod test {
    use std::fmt;

    use super::chain;

    #[derive(Debug)]
    struct Cause;
    impl fmt::Display for Cause {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            write!(f, "connection reset by peer")
        }
    }
    impl std::error::Error for Cause {}

    #[derive(Debug)]
    struct Wrapper {
        cause: Cause,
        shows_cause: bool,
    }
    impl fmt::Display for Wrapper {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            if self.shows_cause {
                write!(
                    f,
                    "error sending request: {}",
                    &self.cause as &dyn fmt::Display
                )
            } else {
                write!(f, "error sending request")
            }
        }
    }
    impl std::error::Error for Wrapper {
        fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
            Some(&self.cause)
        }
    }

    #[test]
    fn chain_adds_each_cause() {
        let e = Wrapper {
            cause: Cause,
            shows_cause: false,
        };
        assert_eq!(chain(&e), "error sending request: connection reset by peer");
    }

    #[test]
    fn chain_skips_a_cause_already_in_the_message() {
        let e = Wrapper {
            cause: Cause,
            shows_cause: true,
        };
        assert_eq!(chain(&e), "error sending request: connection reset by peer");
    }

    #[test]
    fn chain_of_an_error_without_causes_is_its_message() {
        assert_eq!(chain(&Cause), "connection reset by peer");
    }
}
