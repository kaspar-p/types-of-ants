use ant_library::routes::Routes;
use axum::{Json, extract::State, http::StatusCode, response::IntoResponse, routing::post};
use base64ct::{Base64, Encoding};
use chrono::{DateTime, Utc};
use escpos::{
    printer::Printer,
    utils::{DebugMode, JustifyMode, Protocol, RealTimeStatusRequest, RealTimeStatusResponse},
};
use serde::{Deserialize, Serialize};
use tracing::info;

use escpos::driver::Driver;

use crate::{err::AntPrintingPressError, roll::Opened, state::AntPrintingPressState};

const LINE_WIDTH: usize = 32;

/// The printer, ready for a receipt, refusing when it reports its paper ran out.
fn get_printer(state: &AntPrintingPressState) -> Result<Printer<Opened>, AntPrintingPressError> {
    let driver = state.roll.open()?;
    let mut printer = Printer::new(driver.clone(), Protocol::default(), None);

    printer.init()?;
    printer
        .debug_mode(Some(DebugMode::Dec))
        .real_time_status(RealTimeStatusRequest::Printer)?
        .real_time_status(RealTimeStatusRequest::RollPaperSensor)?
        .send_status()?;

    let mut buf = [0; 32];
    let n = driver.read(&mut buf)?;

    let status = RealTimeStatusResponse::parse(RealTimeStatusRequest::Printer, buf[0])?;
    info!("initial printer status: {status:?}");

    // A printer that answers only the first request leaves the paper unknown, and prints.
    if n >= 2 {
        let paper = RealTimeStatusResponse::parse(RealTimeStatusRequest::RollPaperSensor, buf[1])?;
        info!("roll paper status: {paper:?}");
        if paper.get(&RealTimeStatusResponse::RollPaperEndSensorPaperPresent) == Some(&false) {
            return Err(AntPrintingPressError::NoPaper);
        }
    }

    Ok(printer)
}

/// Which secret a receipt holds.
#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PrintedSecret {
    /// One of secrets-db's secrets.
    Stored {
        environment: String,
        name: String,
        /// The host a host-specific secret is for.
        host: Option<String>,
        /// What the value holds, as anthill.json's secrets name it, when anthill.json says.
        format: Option<String>,
        /// When the value was written.
        created: DateTime<Utc>,
    },
    /// secrets-db's identity, which every stored secret is encrypted to.
    Identity,
}

#[derive(Serialize, Deserialize)]
pub struct PrintSecretRequest {
    pub secret: PrintedSecret,
    /// The public key the value is encrypted to, or the identity makes, as a short fingerprint,
    /// so receipts show which identity they go with.
    pub key: String,
    /// The value, base64, as JSON carries no raw bytes.
    pub value: String,
}

/// `label` and `value` on lines of LINE_WIDTH, the value's lines continuing under the first.
fn field(label: &str, value: &str) -> Vec<String> {
    let label = format!("{label:<9}");
    let indent = " ".repeat(label.len());
    wrap(value, LINE_WIDTH - label.len())
        .into_iter()
        .enumerate()
        .map(|(i, line)| format!("{}{line}", if i == 0 { &label } else { &indent }))
        .collect()
}

/// `text` cut into lines of at most `width` characters.
fn wrap(text: &str, width: usize) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() {
        return vec![String::new()];
    }
    chars.chunks(width).map(|c| c.iter().collect()).collect()
}

/// Whether a printer prints `value` as it is: printable ASCII, tabs and newlines.
fn printable(value: &[u8]) -> bool {
    value
        .iter()
        .all(|b| matches!(b, b' '..=b'~' | b'\t' | b'\n'))
}

/// The receipt's lines between its header and its value, and the value's lines.
fn receipt(req: &PrintSecretRequest, value: &[u8]) -> (Vec<String>, Vec<String>) {
    let mut fields = vec![];
    match &req.secret {
        PrintedSecret::Stored {
            environment,
            name,
            host,
            format,
            created,
        } => {
            fields.extend(field("env:", environment));
            fields.extend(field("name:", name));
            fields.extend(field("host:", host.as_deref().unwrap_or("-")));
            fields.extend(field("format:", format.as_deref().unwrap_or("-")));
            fields.extend(field(
                "created:",
                &created.format("%Y-%m-%d %H:%M UTC").to_string(),
            ));
        }
        PrintedSecret::Identity => fields.extend(field("name:", "secrets-db identity")),
    }
    fields.extend(field("key:", &req.key));

    let (encoding, text) = if printable(value) {
        ("text", String::from_utf8_lossy(value).into_owned())
    } else {
        ("base64", Base64::encode_string(value))
    };
    // The identity is always text, so its receipt doesn't say.
    if matches!(req.secret, PrintedSecret::Stored { .. }) {
        fields.push(format!("encoding: {encoding}"));
    }
    let lines = text.lines().flat_map(|line| wrap(line, LINE_WIDTH)).collect();
    (fields, lines)
}

async fn print_secret(
    State(state): State<AntPrintingPressState>,
    Json(req): Json<PrintSecretRequest>,
) -> Result<impl IntoResponse, AntPrintingPressError> {
    let value = Base64::decode_vec(&req.value).map_err(|_| {
        AntPrintingPressError::ValidationMessage("the value isn't base64".to_string())
    })?;
    let (fields, lines) = receipt(&req, &value);

    let mut printer = get_printer(&state)?;

    printer
        .feed()?
        .bold(true)?
        .writeln(&"=".repeat(LINE_WIDTH))?
        .justify(JustifyMode::CENTER)?
        .writeln("++ typesofants.org secret ++")?
        .justify(JustifyMode::LEFT)?
        .bold(false)?;
    for line in &fields {
        printer.writeln(line)?;
    }
    printer.feed()?;
    for line in &lines {
        printer.writeln(line)?;
    }
    printer
        .bold(true)?
        .writeln(&"=".repeat(LINE_WIDTH))?
        .feeds(2)?
        .print_cut()?;

    return Ok(StatusCode::OK);
}

async fn print_wrapped_message(
    State(state): State<AntPrintingPressState>,
    body: String,
) -> Result<impl IntoResponse, AntPrintingPressError> {
    let mut printer = get_printer(&state)?;

    printer
        .feed()?
        .writeln(&"=".repeat(LINE_WIDTH))?
        .writeln(&body)?
        .writeln(&"=".repeat(LINE_WIDTH))?
        .feeds(2)?
        .print_cut()?;

    return Ok(StatusCode::OK);
}

async fn print_raw_message(
    State(state): State<AntPrintingPressState>,
    body: String,
) -> Result<impl IntoResponse, AntPrintingPressError> {
    let mut printer = get_printer(&state)?;

    printer.writeln(&body)?.print_cut()?;

    return Ok(StatusCode::OK);
}

pub fn routes() -> Routes<AntPrintingPressState> {
    Routes::new()
        .post("/secret", post(print_secret))
        .post("/msg", post(print_wrapped_message))
        .post("/raw-msg", post(print_raw_message))
}
