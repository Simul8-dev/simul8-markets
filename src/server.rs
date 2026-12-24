// SPDX-FileCopyrightText: Copyright Logically Magic Inc. <hello@logicallymagic.com>
// SPDX-FileCopyrightText: Copyright Hamid Jahanzad <Hamid@Jahanzad.com>
// SPDX-FileCopyrightText: Copyright Contributors to the Simul8:Markets
// SPDX-License-Identifier: Apache-2.0

//! Axum state and router for Simul8:Markets (`simul8/DESIGN.md` §2.1).

use std::collections::HashMap;
use std::sync::Arc;

use axum::routing::{get, post};
use uuid::Uuid;

use crate::handlers::AppState;

/// The simulator ids this family owns.
pub const SIMULATORS: &[&str] = &["venue-feed", "fix-venue", "ouch-venue"];

/// The schema this family owns.
pub const SCHEMA: &str = "markets";

/// Build the service state.
///
/// # Errors
///
/// Returns the error from any boot step the shell surfaces.
pub async fn build_state(core: sentin8::shell::ServiceCore) -> anyhow::Result<AppState> {
    let workload_registry =
        match sentin8::auth::workload_registry::WorkloadMap::boot_load("simul8:markets").await {
            Ok(map) => map,
            Err(e) => {
                tracing::warn!(error = %e, "simul8-markets: workload registry unavailable at boot");
                sentin8::auth::workload_registry::WorkloadMap::boot_load_empty("simul8:markets")
            }
        };

    let runtime = simul8::runtime::SimulatorState {
        config: Arc::new(simul8::runtime::SimulatorConfig::new(
            "simul8:markets",
            simul8::contracts::SimulatorFamily::Markets,
            SIMULATORS,
            SCHEMA,
        )
        .declaring(simul8::contracts::ProviderConfigDeclaration {
            provider_kind: "venue-feed".to_string(),
            config_keys: vec!["endpoint".to_string(), "kind".to_string()],
            target: "trade8.feed.links.endpoint".to_string(),
            description: "A trade8_feed_link row whose endpoint is the simulator's ITCH/IDC feed"
                .to_string(),
        })
        .declaring(simul8::contracts::ProviderConfigDeclaration {
            provider_kind: "fix-venue".to_string(),
            config_keys: vec!["host".to_string(), "port".to_string()],
            target: "trade8.desk.destination.fix_fields".to_string(),
            description: "A FIX 4.2 destination whose session target is the simulator".to_string(),
        })),
        pool: core.pool.clone(),
        shell_config: core.config.clone(),
        workload_registry,
        policy: core.admin.policy.clone(),
        admin: core.admin.clone(),
        scenarios: Arc::new(tokio::sync::RwLock::new(HashMap::new())),
        opt_ins: Arc::new(tokio::sync::RwLock::new(HashMap::new())),
    };

    let env_id = std::env::var("SIMUL8_MARKETS_ENV_ID")
        .ok()
        .and_then(|v| Uuid::parse_str(v.trim()).ok());

    // The ITCH venue-feed TCP listener (MKT-1): trade8:feed's `itch` adapter
    // dials it as the venue's endpoint. Best-effort: a taken port is logged.
    let feed_addr = std::env::var("SIMUL8_MARKETS_ITCH_ADDR").unwrap_or_default();
    if !feed_addr.trim().is_empty() {
        let symbol = std::env::var("SIMUL8_MARKETS_FEED_SYMBOL")
            .unwrap_or_else(|_| crate::feed_listener::DEFAULT_SYMBOL.to_string());
        crate::feed_listener::spawn_listener(feed_addr, symbol).await;
    }

    // Load this environment's opt-in at boot (best effort; the
    // enabled rows below remain the gate authority).
    simul8::runtime::boot_load_opt_in(&runtime, env_id).await;

    Ok(AppState { runtime, env_id })
}

/// Add this service's routes onto the shell-provided router.
pub fn routes(router: axum::Router<AppState>) -> axum::Router<AppState> {
    router
        .route("/v1/health", get(crate::handlers::health))
        // MKT-1, MKT-5: the venue data feed.
        .route("/v1/feed/script", post(crate::venue_feed::script))
        .route("/v1/feed/itches", post(crate::venue_feed::itches))
        // MKT-2, MKT-3: the FIX 4.2 venue/broker session.
        .route("/v1/fix/answer", post(crate::fix_venue::answer_messages))
        .route("/v1/fix/parse", post(crate::fix_venue::parse_frame))
        // MKT-4: the OUCH 3.1 order-entry venue.
        .route("/v1/ouch/answer", post(crate::ouch_venue::answer_packet))
        .merge(simul8::runtime::management_routes(axum::Router::new()))
        .route(
            "/v1/admin/policy-sets",
            get(sentin8::shield::admin::list_policy_sets::<AppState>),
        )
        .route(
            "/v1/admin/policy-sets/{name}",
            get(sentin8::shield::admin::get_policy_set::<AppState>)
                .put(sentin8::shield::admin::put_policy_set::<AppState>)
                .delete(sentin8::shield::admin::delete_policy_set::<AppState>),
        )
        .route(
            "/v1/admin/policy-sets/{name}/test",
            post(sentin8::shield::admin::test_policy_set::<AppState>),
        )
}
