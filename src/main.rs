// SPDX-FileCopyrightText: Copyright Logically Magic Inc. <hello@logicallymagic.com>
// SPDX-FileCopyrightText: Copyright Hamid Jahanzad <Hamid@Jahanzad.com>
// SPDX-FileCopyrightText: Copyright Contributors to the Simul8:Markets
// SPDX-License-Identifier: Apache-2.0

//! Simul8:Markets - the market venue and order-entry outside world.
//!
//! Design: DESIGN.md; design of record: design/sentin8-simul8-simulators-design.md.

use utoipa::OpenApi;

#[allow(dead_code)]
mod feed_listener;
#[allow(dead_code)]
mod fix_venue;
mod handlers;
mod openapi;
#[allow(dead_code)]
mod ouch_venue;
mod registration;
mod server;
#[allow(dead_code)]
mod venue_feed;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    sentin8::shell::serve(
        sentin8::shell::Sentin8Shell::new("simul8:markets", "SIMUL8_MARKETS")
            .with_registration(registration::print)
            .with_state(server::build_state)
            .with_own_health()
            .with_router(|router, _state| server::routes(router))
            .with_openapi(openapi::MarketsOpenApi::openapi()),
    )
    .await
}
