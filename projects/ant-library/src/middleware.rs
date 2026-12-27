use axum::{body::Bytes, http::StatusCode, response::Response};
use http_body_util::Full;
use tracing::error;

#[derive(Clone)]
pub struct SkipOnRequest;

impl<B> tower_http::trace::OnRequest<B> for SkipOnRequest {
    fn on_request(&mut self, _: &http::Request<B>, _: &tracing::Span) {}
}

pub fn http_log_layer() -> tower_http::trace::TraceLayer<
    tower_http::classify::SharedClassifier<tower_http::classify::ServerErrorsAsFailures>,
    tower_http::trace::DefaultMakeSpan,
    SkipOnRequest,
> {
    tower_http::trace::TraceLayer::new_for_http()
        .make_span_with(tower_http::trace::DefaultMakeSpan::new().level(tracing::Level::INFO))
        .on_request(SkipOnRequest)
        .on_response(tower_http::trace::DefaultOnResponse::new().level(tracing::Level::INFO))
}

/// Axum middleware for translating a panicked handler into a 500 InternalServerError.
/// The thread that panics will die, but new threads and requests will succeed.
/// All webservers should use this layer.
pub fn catch_panic(err: Box<dyn std::any::Any + Send + 'static>) -> Response<Full<Bytes>> {
    // Try to downcast to a String and print its length and content
    if let Some(s) = err.downcast_ref::<String>() {
        error!("ANT-ERR-039: panic ({}): \"{}\"", s.len(), s);
    }
    // Otherwise, try to downcast to a type that implements Debug and print it
    else if let Some(debug_value) = err.downcast_ref::<&dyn std::fmt::Debug>() {
        error!("ANT-ERR-040: panic: {:?}", debug_value);
    }
    // If no specific handling, just indicate the type is unknown
    else {
        error!("ANT-ERR-041: panic: {:?}", err.type_id());
    }

    Response::builder()
        .status(StatusCode::INTERNAL_SERVER_ERROR)
        .body(Full::from(
            "Internal server error, please retry.".to_string(),
        ))
        .unwrap()
}
