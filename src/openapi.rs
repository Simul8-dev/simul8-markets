// SPDX-FileCopyrightText: Copyright Logically Magic Inc. <hello@logicallymagic.com>
// SPDX-FileCopyrightText: Copyright Hamid Jahanzad <Hamid@Jahanzad.com>
// SPDX-FileCopyrightText: Copyright Contributors to the Simul8:Markets
// SPDX-License-Identifier: Apache-2.0

//! OpenAPI spec assembly for Simul8:Markets.

use utoipa::OpenApi;

/// The OpenAPI document for this service.
#[derive(OpenApi)]
#[openapi(
    info(title = "Simul8:Markets", version = "1.0.0"),
    paths(crate::handlers::health, crate::venue_feed::script, crate::venue_feed::itches,
        crate::fix_venue::answer_messages, crate::fix_venue::parse_frame,
        crate::ouch_venue::answer_packet)
)]
pub struct MarketsOpenApi;

/// Dump the OpenAPI document as JSON (for the registration printer).
#[must_use]
pub fn dump() -> serde_json::Value {
    serde_json::to_value(MarketsOpenApi::openapi()).unwrap_or(serde_json::Value::Null)
}
