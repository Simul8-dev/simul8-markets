// SPDX-FileCopyrightText: Copyright Logically Magic Inc. <hello@logicallymagic.com>
// SPDX-FileCopyrightText: Copyright Hamid Jahanzad <Hamid@Jahanzad.com>
// SPDX-FileCopyrightText: Copyright Contributors to the Simul8:Markets
// SPDX-License-Identifier: Apache-2.0

//! # Simul8:Markets - the market venue and order-entry outside world
//!
//! Owns the venue side of the outside world the markets vertical talks to
//! (design of record §2.4):
//!
//! - **MKT-1, MKT-5**: the venue data feed - the ITCH-style record stream
//!   (`trade8:feed`) and the venue data feeds (`exchange8:vfeeds`).
//! - **MKT-2, MKT-3**: the FIX 4.2 venue / broker session - a venue answering
//!   order entry with ExecutionReports (`trade8:router`, `exchange8:sor`,
//!   `exchange8:gateway`).
//! - **MKT-4**: the OUCH 3.1 order-entry venue (`trade8:router`).
//!
//! Design reference: `simul8/DESIGN.md` and
//! `../../../design/sentin8-simul8-simulators-design.md` §2.4.

#![deny(missing_docs)]
#![forbid(unsafe_code)]

/// The ITCH venue-feed TCP listener (MKT-1).
pub mod feed_listener;
/// The FIX 4.2 venue / broker session simulator (MKT-2, MKT-3).
pub mod fix_venue;
/// HTTP handlers: state, run recorder and health.
pub mod handlers;
/// OpenAPI spec assembly.
pub mod openapi;
/// The OUCH 3.1 order-entry venue simulator (MKT-4).
pub mod ouch_venue;
/// Service self-registration declarations.
pub mod registration;
/// Axum state construction and the router.
pub mod server;
/// The market data venue feed simulator (MKT-1, MKT-5).
pub mod venue_feed;
