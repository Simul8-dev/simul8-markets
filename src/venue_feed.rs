// SPDX-FileCopyrightText: Copyright Logically Magic Inc. <hello@logicallymagic.com>
// SPDX-FileCopyrightText: Copyright Hamid Jahanzad <Hamid@Jahanzad.com>
// SPDX-FileCopyrightText: Copyright Contributors to the Simul8:Markets
// SPDX-License-Identifier: Apache-2.0

//! The market data venue feed simulator (MKT-1, MKT-5,
//! `../../../design/sentin8-simul8-simulators-design.md` §2.4).
//!
//! `trade8:feed` consumes a venue feed through its adapters: the ITCH-style
//! record stream over a length-prefixed TCP socket, and the IDC newline-delimited
//! line feed. This module serves the same wire, so a sandbox environment points
//! a `trade8_feed_link` at the simulator unchanged.
//!
//! The record layout is the one the feed's own normalizer reads:
//!
//!   `u8 record_tag | u8 flag | symbol[8] | venue_ts_ms u32be | fields…`
//!
//! Record tags: `'L'` BBO, `'D'` level, `'P'` print (all big-endian; prices at
//! the 1e-4 scale). The scripted path is pure and deterministic: a base price
//! and a list of steps, each a move in basis points of the base price.

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use serde_json::{json, Value};

use crate::handlers::{record_simulated, AppState};

/// The spread the scripted book quotes around each path price, in basis
/// points of the price.
pub const DEFAULT_SPREAD_BPS: i32 = 4;

/// One scripted scene: the price path the simulator follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scene {
    /// The price holds at its base with no move.
    Stable,
    /// A controlled shock: the price steps down by the shock and recovers.
    Shock,
    /// A steady move: each step moves by the shock's basis points (the
    /// trade8 convention: a positive shock_bps falls the price, a negative one
    /// climbs).
    Rally,
}

impl Scene {
    /// Parse a scene from the API's word.
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "stable" => Some(Self::Stable),
            "shock" => Some(Self::Shock),
            "rally" => Some(Self::Rally),
            _ => None,
        }
    }

    /// The scene's own word.
    #[must_use]
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Stable => "stable",
            Self::Shock => "shock",
            Self::Rally => "rally",
        }
    }
}

/// A scripted price path: the base price (in the symbol's scaled 1e-4 units),
/// the steps in basis points of that base, and the spread either side.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PricePath {
    /// The base price, scaled x10^4 (the feed's internal scale).
    pub base_raw: i128,
    /// Each step's move, in basis points of the base price.
    pub steps_bps: Vec<i32>,
    /// The spread either side of a price, in basis points.
    pub spread_bps: i32,
}

impl PricePath {
    /// Build the scripted path for a scene.
    ///
    /// `shock_bps` is the size of the move; a positive value falls the price (a
    /// shock is a decline), a negative value rises it. `steps` is the number of
    /// points the path carries (at least one).
    #[must_use]
    pub fn for_scene(scene: Scene, base_raw: i128, shock_bps: i32, steps: usize) -> Self {
        let steps = steps.max(1);
        let steps_bps: Vec<i32> = match scene {
            Scene::Stable => vec![0; steps],
            // The shock lands after the first point and the price recovers by
            // the last: the path shows the fall and the bounce.
            Scene::Shock => (0..steps)
                .map(|i| {
                    if steps == 1 {
                        -shock_bps
                    } else if i == 0 || i == steps - 1 {
                        0
                    } else {
                        -shock_bps
                    }
                })
                .collect(),
            // A steady climb: each step adds the move, never compounding.
            Scene::Rally => (0..steps).map(|i| -shock_bps * i as i32).collect(),
        };
        Self {
            base_raw,
            steps_bps,
            spread_bps: DEFAULT_SPREAD_BPS,
        }
    }

    /// The price at one point of the path: the base moved by that point's
    /// basis points, floored at one tick so the quote is well formed.
    #[must_use]
    pub fn price_at(&self, index: usize) -> i128 {
        let bps = self.steps_bps.get(index).copied().unwrap_or(0);
        let moved = self.base_raw * (10_000 + i128::from(bps)) / 10_000;
        moved.max(1)
    }

    /// The bid and ask at one point of the path: the price either side of the
    /// spread, the bid always below the ask.
    #[must_use]
    pub fn book_at(&self, index: usize) -> (i128, i128) {
        let mid = self.price_at(index);
        let half = (mid * i128::from(self.spread_bps) / 10_000).max(1);
        (mid - half, mid + half)
    }

    /// Every price of the path, in order.
    #[must_use]
    pub fn prices(&self) -> Vec<i128> {
        (0..self.steps_bps.len()).map(|i| self.price_at(i)).collect()
    }
}

/// Build one ITCH-style BBO record: `'L' | flag | symbol[8] | ts u32be |
/// bid i64be | bid_sz u32be | ask i64be | ask_sz u32be`.
#[must_use]
pub fn build_itch_bbo(
    symbol: &str,
    bid: i128,
    bid_sz: u32,
    ask: i128,
    ask_sz: u32,
    ts_ms: u32,
) -> Vec<u8> {
    let mut b = vec![b'L', 0];
    let mut sym = symbol.as_bytes().to_vec();
    sym.resize(8, b' ');
    b.extend_from_slice(&sym);
    b.extend_from_slice(&ts_ms.to_be_bytes());
    b.extend_from_slice(&(bid as i64).to_be_bytes());
    b.extend_from_slice(&bid_sz.to_be_bytes());
    b.extend_from_slice(&(ask as i64).to_be_bytes());
    b.extend_from_slice(&ask_sz.to_be_bytes());
    b
}

/// Build one ITCH-style print record: `'P' | flag | symbol[8] | ts u32be |
/// price i64be | qty u32be | seq u32be`.
#[must_use]
pub fn build_itch_print(
    symbol: &str,
    price: i128,
    qty: u32,
    seq: u32,
    ts_ms: u32,
) -> Vec<u8> {
    let mut b = vec![b'P', 0];
    let mut sym = symbol.as_bytes().to_vec();
    sym.resize(8, b' ');
    b.extend_from_slice(&sym);
    b.extend_from_slice(&ts_ms.to_be_bytes());
    b.extend_from_slice(&(price as i64).to_be_bytes());
    b.extend_from_slice(&qty.to_be_bytes());
    b.extend_from_slice(&seq.to_be_bytes());
    b
}

/// The ITCH BBO records for a path of one symbol.
#[must_use]
pub fn packets_for(symbol: &str, path: &PricePath) -> Vec<Vec<u8>> {
    (0..path.steps_bps.len())
        .map(|i| {
            let (bid, ask) = path.book_at(i);
            build_itch_bbo(symbol, bid, 100, ask, 100, 0)
        })
        .collect()
}

/// The price as a decimal string at the feed's 1e-4 scale.
#[must_use]
pub fn price_text(raw: i128) -> String {
    let sign = if raw < 0 { "-" } else { "" };
    let abs = raw.abs();
    format!("{sign}{}.{:04}", abs / 10_000, abs % 10_000)
}

/// Parse a decimal price string at the 1e-4 scale.
///
/// # Errors
/// A plain-words reason when the string is not a decimal price.
pub fn parse_price_raw(value: &str) -> Result<i128, String> {
    let trimmed = value.trim();
    let (sign, rest) = match trimmed.strip_prefix('-') {
        Some(r) => (-1i128, r),
        None => (1i128, trimmed),
    };
    let (whole, frac) = match rest.split_once('.') {
        Some((w, f)) => (w, f),
        None => (rest, ""),
    };
    let whole: i128 = whole
        .parse()
        .map_err(|_| format!("'{value}' is not a decimal price"))?;
    if frac.len() > 4 {
        return Err(format!("'{value}' has more than four decimal places"));
    }
    let mut frac_digits = frac.to_string();
    while frac_digits.len() < 4 {
        frac_digits.push('0');
    }
    let frac: i128 = if frac_digits.is_empty() {
        0
    } else {
        frac_digits
            .parse()
            .map_err(|_| format!("'{value}' is not a decimal price"))?
    };
    Ok(sign * (whole * 10_000 + frac))
}

/// `POST /v1/feed/script` - build one scripted ITCH BBO path for a symbol
/// (MKT-1).
///
/// # Errors
/// Returns 422 when the scene is unknown, the price is malformed or the step
/// count is out of range.
#[utoipa::path(post, path = "/v1/feed/script", tag = "feed",
    request_body = serde_json::Value,
    responses((status = 200, description = "The scripted ITCH records"),
              (status = 422, description = "Unknown scene or malformed price")))]
pub async fn script(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<Value>,
) -> Result<Json<Value>, (StatusCode, String)> {
    if let Err((status, msg)) =
        simul8::runtime::gate_protocol(&state.runtime, state.env_id, &headers, "venue-feed").await
    {
        return Err((status, msg));
    }
    let scene_word = req.get("scene").and_then(|v| v.as_str()).unwrap_or("stable");
    let scene = Scene::parse(scene_word)
        .ok_or((StatusCode::UNPROCESSABLE_ENTITY, format!("unknown scene '{scene_word}'")))?;
    let symbol = req.get("symbol").and_then(|v| v.as_str()).unwrap_or("AAPL");
    let base_price = req.get("base_price").and_then(|v| v.as_str()).unwrap_or("100.00");
    let shock_bps = req.get("shock_bps").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
    let steps = req.get("steps").and_then(|v| v.as_u64()).unwrap_or(4) as usize;
    if steps == 0 || steps > 256 {
        return Err((
            StatusCode::UNPROCESSABLE_ENTITY,
            "a scripted path carries 1 to 256 points".to_string(),
        ));
    }
    let base_raw = parse_price_raw(base_price)
        .map_err(|e| (StatusCode::UNPROCESSABLE_ENTITY, e))?;
    let path = PricePath::for_scene(scene, base_raw, shock_bps, steps);
    let packets = packets_for(symbol, &path);
    let prices: Vec<String> = path.prices().into_iter().map(price_text).collect();

    let response = json!({
        "simulator": "venue-feed",
        "symbol": symbol,
        "scene": scene.as_str(),
        "prices": prices,
        "packets": packets.len(),
        "simulated": true,
    });
    let run_id = record_simulated(&state, "venue-feed", req, response.clone(), scene.as_str()).await;
    let mut out = response;
    out["run_id"] = json!(run_id);
    Ok(Json(out))
}

/// `POST /v1/feed/itches` - build one ITCH BBO record from explicit values
/// (MKT-5).
#[utoipa::path(post, path = "/v1/feed/itches", tag = "feed",
    request_body = serde_json::Value,
    responses((status = 200, description = "The ITCH record hex")))]
pub async fn itches(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<Value>,
) -> Result<Json<Value>, (StatusCode, String)> {
    if let Err((status, msg)) =
        simul8::runtime::gate_protocol(&state.runtime, state.env_id, &headers, "venue-feed").await
    {
        return Err((status, msg));
    }
    let symbol = req
        .get("symbol")
        .and_then(|v| v.as_str())
        .unwrap_or("AAPL")
        .to_string();
    let bid = req.get("bid").and_then(|v| v.as_i64()).unwrap_or(10_000) as i128;
    let bid_sz = req.get("bid_size").and_then(|v| v.as_u64()).unwrap_or(100) as u32;
    let ask = req.get("ask").and_then(|v| v.as_i64()).unwrap_or(10_040) as i128;
    let ask_sz = req.get("ask_size").and_then(|v| v.as_u64()).unwrap_or(100) as u32;
    let bytes = build_itch_bbo(&symbol, bid, bid_sz, ask, ask_sz, 0);
    let hex = bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
    let run_id = record_simulated(
        &state,
        "venue-feed",
        req,
        json!({ "hex": hex, "bytes": bytes.len() }),
        "built",
    )
    .await;
    Ok(Json(json!({
        "simulator": "venue-feed",
        "symbol": symbol,
        "kind": "itch_bbo",
        "hex": hex,
        "bytes": bytes.len(),
        "simulated": true,
        "run_id": run_id,
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stable_path_holds_the_base_price() {
        let path = PricePath::for_scene(Scene::Stable, 1_000_000, 1500, 4);
        assert_eq!(path.prices().len(), 4);
        assert!(path.prices().iter().all(|p| *p == 1_000_000));
    }

    #[test]
    fn a_shock_path_falls_and_recovers() {
        let path = PricePath::for_scene(Scene::Shock, 1_000_000, 1500, 4);
        let prices = path.prices();
        assert_eq!(prices[0], 1_000_000);
        assert!(prices[1] < 1_000_000);
        assert_eq!(prices[3], 1_000_000);
    }

    #[test]
    fn a_rally_path_moves_by_the_scripted_basis_points() {
        // The trade8 convention: a positive shock_bps is a fall; a negative one
        // climbs. A rally of 50 bps over four points steps down by 50 bps each
        // point (the same numbers the trade8 feed simulator asserts).
        let path = PricePath::for_scene(Scene::Rally, 1_000_000, 50, 4);
        let prices = path.prices();
        assert_eq!(prices[0], 1_000_000);
        assert_eq!(prices[1], 995_000);
        assert_eq!(prices[2], 990_000);
        assert_eq!(prices[3], 985_000);
    }

    #[test]
    fn the_itch_bbo_layout_matches_the_feed_codec() {
        let rec = build_itch_bbo("AAPL", 1_000_000, 100, 1_004_000, 200, 12345);
        assert_eq!(rec.len(), 14 + 8 + 4 + 8 + 4);
        assert_eq!(rec[0], b'L');
        assert_eq!(&rec[2..10], b"AAPL    ");
        let ts = u32::from_be_bytes([rec[10], rec[11], rec[12], rec[13]]);
        assert_eq!(ts, 12345);
        let bid = i64::from_be_bytes(rec[14..22].try_into().unwrap());
        assert_eq!(bid, 1_000_000);
    }

    #[test]
    fn the_print_layout_matches() {
        let rec = build_itch_print("AAPL", 500_000, 10, 1, 7);
        assert_eq!(rec[0], b'P');
        // 'P' | flag | symbol[8] | ts u32be | price i64be | qty u32be | seq u32be
        let qty = u32::from_be_bytes(rec[22..26].try_into().unwrap());
        assert_eq!(qty, 10);
        let seq = u32::from_be_bytes(rec[26..30].try_into().unwrap());
        assert_eq!(seq, 1);
        let price = i64::from_be_bytes(rec[14..22].try_into().unwrap());
        assert_eq!(price, 500_000);
    }

    #[test]
    fn price_text_round_trips() {
        assert_eq!(price_text(1_000_000), "100.0000");
        assert_eq!(price_text(1_000_400), "100.0400");
        assert_eq!(parse_price_raw("100.00").unwrap(), 1_000_000);
        assert_eq!(parse_price_raw("100.0400").unwrap(), 1_000_400);
        assert!(parse_price_raw("abc").is_err());
        assert!(parse_price_raw("1.23456").is_err());
    }
}
