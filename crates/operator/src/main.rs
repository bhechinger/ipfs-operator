#![allow(unused_imports, unused_variables)]
use actix_web::{
    App, HttpRequest, HttpResponse, HttpServer, Responder, get, middleware, web::Data,
};
pub use controller::{self, State, telemetry};
use prometheus::{Encoder, TextEncoder};

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use controller::shutdown_requested;
use tokio::{
    signal::unix::{SignalKind, signal},
    sync::watch,
};

use kube_coordinate::{Config as ElectionConfig, LeaderElector};

#[get("/metrics")]
async fn metrics(c: Data<State>, _req: HttpRequest) -> impl Responder {
    let metrics = c.metrics();
    let encoder = TextEncoder::new();
    let mut buffer = vec![];
    encoder.encode(&metrics, &mut buffer).unwrap();
    HttpResponse::Ok().body(buffer)
}

#[get("/health")]
async fn health(is_leader: Data<AtomicBool>) -> impl Responder {
    if is_leader.load(Ordering::Relaxed) {
        HttpResponse::Ok().json("healthy")
    } else {
        HttpResponse::ServiceUnavailable().json("not leader")
    }
}

#[get("/")]
async fn index(c: Data<State>, _req: HttpRequest) -> impl Responder {
    let d = c.diagnostics().await;
    HttpResponse::Ok().json(&d)
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    telemetry::init().await;

    // Register handlers before starting either component.
    let mut sigterm = signal(SignalKind::terminate())?;
    let mut sigint = signal(SignalKind::interrupt())?;

    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let (leadership_tx, leadership_rx) = watch::channel(false);

    let is_leader = Arc::new(AtomicBool::new(false));
    let leader_data: Data<AtomicBool> = Data::from(is_leader.clone());

    // Initiatilize Kubernetes controller state
    let state = State::default();
    let controller_state = state.clone();

    // Start web server
    let server = HttpServer::new(move || {
        App::new()
            .app_data(Data::new(state.clone()))
            .app_data(leader_data.clone())
            .wrap(middleware::Logger::default().exclude("/health"))
            .service(index)
            .service(health)
            .service(metrics)
    })
    .bind("0.0.0.0:8080")?
    .shutdown_timeout(5)
    .shutdown_signal(shutdown_requested(shutdown_rx.clone()))
    .run();

    let client = kube::Client::try_default().await?;

    let config = ElectionConfig::default()
        .name("ipfs-operator-leader")
        .namespace(client.default_namespace())
        .identity(&format!("ipfs-operator-{:032x}", rand::random::<u128>()))
        .manager("ipfs-operator");

    let elector = LeaderElector::spawn(config, client)?;
    let mut election_state = elector.state();

    let election = async {
        let result: anyhow::Result<()> = async {
            let mut was_leader = false;

            loop {
                let leading = election_state.borrow_and_update().is_leader();
                leadership_tx.send_replace(leading);

                if was_leader && !leading {
                    anyhow::bail!("leadership lost");
                }
                was_leader = leading;

                tokio::select! {
                    biased;
                    _ = shutdown_requested(shutdown_rx.clone()) => {
                        return Ok(());
                    }
                    changed = election_state.changed() => {
                        // Also handles the elector unexpectedly stopping.
                        changed?;
                    }
                }
            }
        }
        .await;

        leadership_tx.send_replace(false);
        is_leader.store(false, Ordering::Relaxed);
        shutdown_tx.send_replace(true);

        result
    };

    let signals = async {
        tokio::select! {
            _ = sigterm.recv() => {}
            _ = sigint.recv() => {}
            // Also finish if a component requests shutdown.
            _ = shutdown_requested(shutdown_rx.clone()) => {}
        }

        is_leader.store(false, Ordering::Relaxed);
        shutdown_tx.send_replace(true);
    };

    let worker = async {
        let result = async {
            tokio::select! {
                biased;
                _ = shutdown_requested(shutdown_rx.clone()) => {
                    return Ok(());
                }
                result = wait_for_leadership(leadership_rx.clone()) => result?,
            };

            is_leader.store(true, Ordering::Relaxed);

            let result = controller::run(controller_state, shutdown_rx.clone()).await;

            is_leader.store(false, Ordering::Relaxed);
            result
            // Retain leadership until the controller has drained.
        }
        .await;

        // A controller error or unexpected completion stops the web server.
        shutdown_tx.send_replace(true);
        result
    };

    let web = async {
        let result = server.await;

        // A web-server error or completion also stops the worker.
        shutdown_tx.send_replace(true);
        result
    };

    // Both runtimes implements graceful shutdown, so poll until both are done
    let ((), controller_result, web_result, election_result) =
        tokio::join!(signals, worker, web, election);

    let elector_result = elector.shutdown().await;

    elector_result?;
    election_result?;
    controller_result?;
    web_result?;

    Ok(())
}

async fn wait_for_leadership(mut leadership: watch::Receiver<bool>) -> anyhow::Result<()> {
    let _ = leadership.wait_for(|is_leader| *is_leader).await?;
    Ok(())
}
