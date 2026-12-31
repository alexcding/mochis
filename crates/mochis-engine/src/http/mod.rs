//! The API the app reads. Each route takes its request apart, asks the host, and puts the answer together.
mod apps;
mod transfer;
mod bots;
mod chats;
mod browser;
mod events;
mod groups;
mod routines;
mod session;
mod settings;
mod sides;

use crate::{Error, Host, tools};
use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::middleware::from_fn_with_state;

pub fn router(host: Host) -> Router {
    let private = Router::new()
        .merge(bots::router())
        .merge(chats::router())
        .merge(settings::router())
        .merge(routines::router())
        .merge(browser::router())
        .merge(groups::router())
        .merge(sides::router())
        .merge(apps::router())
        .merge(transfer::router())
        .merge(session::me())
        .fallback(async |method: axum::http::Method, uri: axum::http::Uri| {
            tracing::warn!("Not done yet: {method} {}", uri.path());
            Error::NotYet
        })
        .route_layer(from_fn_with_state(host.clone(), session::check))
        // The fallback isn't a route, so an unknown path tells anyone the same.
        .layer(DefaultBodyLimit::max(8 << 20));
    private.merge(session::router()).merge(events::router()).merge(browser::sockets()).merge(apps::returns()).merge(tools::router()).with_state(host)
}
