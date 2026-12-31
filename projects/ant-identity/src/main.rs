//! `ant-identity <issued> <tls>`, the hook spiffe-helper runs once it has written a service's
//! files into `<issued>`: publishes them into `<tls>`, the service's TYPESOFANTS_TLS_DIR, as one
//! generation, so no reader mixes a new certificate with an old key. spiffe-helper starts it again
//! at each renewal. ant-host-agent writes its config, and ships it beside ant-bouncer.

use std::process::ExitCode;

use tokio::signal::unix::{SignalKind, signal};

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    ant_library::set_global_logs("ant-identity");

    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let [issued, tls] = args.as_slice() else {
        tracing::error!("ANT-ERR-236: usage: ant-identity <issued> <tls>");
        return ExitCode::FAILURE;
    };
    // spiffe-helper signals a renewal that comes while this still runs, rather than starting it.
    let mut renewed = match signal(SignalKind::user_defined1()) {
        Ok(renewed) => renewed,
        Err(e) => {
            tracing::error!(
                "ANT-ERR-236: can't take SIGUSR1: {}",
                ant_library::errors::chain(&e)
            );
            return ExitCode::FAILURE;
        }
    };
    loop {
        match ant_library::tls::publish(issued.as_ref(), tls.as_ref()) {
            Ok(true) => tracing::info!("Published a new certificate"),
            Ok(false) => tracing::info!("The certificate is already published"),
            Err(e) => {
                tracing::error!("ANT-ERR-236: can't publish the certificate: {e:#}");
                return ExitCode::FAILURE;
            }
        }
        tokio::select! {
            biased;
            _ = renewed.recv() => {}
            () = std::future::ready(()) => return ExitCode::SUCCESS,
        }
    }
}
