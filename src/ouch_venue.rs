// SPDX-FileCopyrightText: Copyright Logically Magic Inc. <hello@logicallymagic.com>
// SPDX-FileCopyrightText: Copyright Hamid Jahanzad <Hamid@Jahanzad.com>
// SPDX-FileCopyrightText: Copyright Contributors to the Simul8:Markets
// SPDX-License-Identifier: Apache-2.0

//! The OUCH 3.1 order-entry venue simulator (MKT-4,
//! `../../../design/sentin8-simul8-simulators-design.md` §2.4).
//!
//! `trade8:router` can dial an OUCH venue as an alternative to FIX. OUCH is
//! Nasdaq's low-latency binary order-entry protocol: fixed layout, no
//! delimiters, little-endian, alpha fields left-justified and blank padded.
//! This module speaks the exchange8 subset: EnterOrder(U), ReplaceOrder(X) and
//! CancelOrder(Y) in, and Ordered(A)/Accepted(A)/Rejected(J)/Canceled(C)/
//! Executed(E) out, with the same deterministic scene answer as the FIX venue.

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use serde_json::{json, Value};

use crate::fix_venue::{decode_hex, hex_encode};
use crate::handlers::{record_simulated, AppState};

/// OUCH inbound message types (first byte of each packet).
pub const MSG_ENTER_ORDER: u8 = b'U';
/// Replace a resting order.
pub const MSG_REPLACE_ORDER: u8 = b'X';
/// Cancel a resting order.
pub const MSG_CANCEL_ORDER: u8 = b'Y';

/// OUCH outbound message types.
pub const MSG_ORDERED: u8 = b'A';
/// Order accepted (resting).
pub const MSG_ACCEPTED: u8 = b'A';
/// Order rejected.
pub const MSG_REJECTED: u8 = b'J';
/// Order canceled.
pub const MSG_CANCELED: u8 = b'C';
/// Order executed (a fill).
pub const MSG_EXECUTED: u8 = b'E';

/// The scene the OUCH venue plays for an order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scene {
    /// The order fills in full.
    Filled,
    /// The order is rejected.
    Rejected,
    /// The order is accepted and rests.
    Accepted,
}

impl Scene {
    /// Parse a scene from the API's word.
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "filled" | "fill" => Some(Self::Filled),
            "rejected" | "reject" => Some(Self::Rejected),
            "accepted" | "new" => Some(Self::Accepted),
            _ => None,
        }
    }

    /// The scene's own word.
    #[must_use]
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Filled => "filled",
            Self::Rejected => "rejected",
            Self::Accepted => "accepted",
        }
    }
}

/// Decode one inbound OUCH EnterOrder, returning `(cl_ord_id, quantity,
/// price)`.
///
/// Layout of the whole packet: type u8 | side/display u8 | quantity u32 |
/// book u32 | price u32 | tif u8 | firm[4] | capacity u8 | account[10] |
/// is_inverse u8 | price_flag u8 | cl_ord_id[20] | min_qty u32 |
/// customer[10]. All integers are little-endian; alpha fields are
/// blank-padded on the right.
#[must_use]
pub fn decode_enter_order(body: &[u8]) -> Option<(String, u32, u32)> {
    const NEED: usize = 1 + 1 + 4 + 4 + 4 + 1 + 4 + 1 + 10 + 1 + 1 + 20 + 4 + 10;
    if body.len() < NEED {
        return None;
    }
    let quantity = u32::from_le_bytes([body[2], body[3], body[4], body[5]]);
    let price = u32::from_le_bytes([body[10], body[11], body[12], body[13]]);
    let cl = &body[32..52];
    let cl_ord_id = String::from_utf8_lossy(cl)
        .trim_end()
        .trim_end_matches('\0')
        .to_string();
    Some((cl_ord_id, quantity, price))
}

/// Build one outbound OUCH Executed message (`E` + timestamp u64le +
/// cl_ord_id[20] + order_id u64le + trade_id u64le + qty u32le + price u32le +
/// leaves u32le).
#[must_use]
pub fn build_executed(cl_ord_id: &str, order_id: u64, qty: u32, price: u32, leaves: u32) -> Vec<u8> {
    let mut b = vec![MSG_EXECUTED];
    b.extend_from_slice(&0u64.to_le_bytes());
    let mut alpha = [b' '; 20];
    let bytes = cl_ord_id.as_bytes();
    let n = bytes.len().min(20);
    alpha[..n].copy_from_slice(&bytes[..n]);
    b.extend_from_slice(&alpha);
    b.extend_from_slice(&order_id.to_le_bytes());
    b.extend_from_slice(&1u64.to_le_bytes()); // trade_id
    b.extend_from_slice(&qty.to_le_bytes());
    b.extend_from_slice(&price.to_le_bytes());
    b.extend_from_slice(&leaves.to_le_bytes());
    b
}

/// Build one outbound OUCH Rejected message (`J` + timestamp u64le +
/// cl_ord_id[20] + order_id u64le + reason u8).
#[must_use]
pub fn build_rejected(cl_ord_id: &str, order_id: u64, reason: u8) -> Vec<u8> {
    let mut b = vec![MSG_REJECTED];
    b.extend_from_slice(&0u64.to_le_bytes());
    let mut alpha = [b' '; 20];
    let bytes = cl_ord_id.as_bytes();
    let n = bytes.len().min(20);
    alpha[..n].copy_from_slice(&bytes[..n]);
    b.extend_from_slice(&alpha);
    b.extend_from_slice(&order_id.to_le_bytes());
    b.push(reason);
    b
}

/// Build one outbound OUCH Accepted message (`A` + timestamp u64le +
/// cl_ord_id[20] + order_id u64le).
#[must_use]
pub fn build_accepted(cl_ord_id: &str, order_id: u64) -> Vec<u8> {
    let mut b = vec![MSG_ACCEPTED];
    b.extend_from_slice(&0u64.to_le_bytes());
    let mut alpha = [b' '; 20];
    let bytes = cl_ord_id.as_bytes();
    let n = bytes.len().min(20);
    alpha[..n].copy_from_slice(&bytes[..n]);
    b.extend_from_slice(&alpha);
    b.extend_from_slice(&order_id.to_le_bytes());
    b
}

/// Answer one inbound OUCH packet with the outbound packet for the scene.
#[must_use]
pub fn answer(body: &[u8], scene: Scene, order_id: u64) -> Vec<u8> {
    let ty = body.first().copied().unwrap_or(0);
    match ty {
        MSG_ENTER_ORDER => match decode_enter_order(body) {
            Some((cl, qty, price)) => match scene {
                Scene::Filled => build_executed(&cl, order_id, qty, price, 0),
                Scene::Rejected => build_rejected(&cl, order_id, 1),
                Scene::Accepted => build_accepted(&cl, order_id),
            },
            None => build_rejected("UNKNOWN", order_id, 4),
        },
        MSG_REPLACE_ORDER | MSG_CANCEL_ORDER => build_accepted("REPLACED", order_id),
        _ => build_rejected("UNKNOWN", order_id, 4),
    }
}

/// `POST /v1/ouch/answer` - answer one OUCH 3.1 inbound packet with the venue's
/// outbound packet (MKT-4).
///
/// # Errors
/// Returns 422 when the packet is not hex or the scene is unknown.
#[utoipa::path(post, path = "/v1/ouch/answer", tag = "ouch",
    request_body = serde_json::Value,
    responses((status = 200, description = "The venue's outbound OUCH packet"),
              (status = 422, description = "Malformed packet or unknown scene")))]
pub async fn answer_packet(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<Value>,
) -> Result<Json<Value>, (StatusCode, String)> {
    if let Err((status, msg)) =
        simul8::runtime::gate_protocol(&state.runtime, state.env_id, &headers, "ouch-venue").await
    {
        return Err((status, msg));
    }
    let scene_word = req.get("scene").and_then(|v| v.as_str()).unwrap_or("filled");
    let scene = Scene::parse(scene_word)
        .ok_or((StatusCode::UNPROCESSABLE_ENTITY, format!("unknown scene '{scene_word}'")))?;
    let packet_hex = req
        .get("packet_hex")
        .and_then(|v| v.as_str())
        .ok_or((StatusCode::UNPROCESSABLE_ENTITY, "packet_hex is required".to_string()))?;
    let bytes = decode_hex(packet_hex)
        .ok_or((StatusCode::UNPROCESSABLE_ENTITY, "packet_hex is not hex".to_string()))?;
    let order_id = req.get("order_id").and_then(|v| v.as_u64()).unwrap_or(1);
    let out = answer(&bytes, scene, order_id);
    let response = json!({
        "simulator": "ouch-venue",
        "scene": scene.as_str(),
        "inbound_type": bytes.first().map(|b| *b as char).unwrap_or(' '),
        "outbound_hex": hex_encode(&out),
        "order_id": order_id,
        "simulated": true,
    });
    let run_id = record_simulated(&state, "ouch-venue", req, response.clone(), scene.as_str()).await;
    let mut out_json = response;
    out_json["run_id"] = json!(run_id);
    Ok(Json(out_json))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enter_order(cl: &str, qty: u32, price: u32) -> Vec<u8> {
        let mut b = vec![MSG_ENTER_ORDER];
        b.push(0); // side_display
        b.extend_from_slice(&qty.to_le_bytes());
        b.extend_from_slice(&0u32.to_le_bytes()); // book
        b.extend_from_slice(&price.to_le_bytes());
        b.push(b'0'); // tif
        b.extend_from_slice(b"FIRM"); // firm[4]
        b.push(b'1'); // capacity
        b.extend_from_slice(&[b' '; 10]); // account[10]
        b.push(0); // is_inverse
        b.push(0); // price_flag
        let mut alpha = [b' '; 20];
        let bytes = cl.as_bytes();
        let n = bytes.len().min(20);
        alpha[..n].copy_from_slice(&bytes[..n]);
        b.extend_from_slice(&alpha);
        b.extend_from_slice(&0u32.to_le_bytes()); // min_qty
        b.extend_from_slice(&[b' '; 10]); // customer[10]
        b
    }

    #[test]
    fn an_enter_order_decodes_its_reference_qty_and_price() {
        let body = enter_order("cl-7", 100, 10_050);
        let (cl, qty, price) = decode_enter_order(&body).unwrap();
        assert_eq!(cl, "cl-7");
        assert_eq!(qty, 100);
        assert_eq!(price, 10_050);
    }

    #[test]
    fn a_filled_scene_answers_with_an_executed_packet() {
        let body = enter_order("cl-7", 100, 10_050);
        let out = answer(&body, Scene::Filled, 1);
        assert_eq!(out.first(), Some(&MSG_EXECUTED));
    }

    #[test]
    fn a_rejected_scene_answers_with_a_rejected_packet() {
        let body = enter_order("cl-7", 100, 10_050);
        let out = answer(&body, Scene::Rejected, 1);
        assert_eq!(out.first(), Some(&MSG_REJECTED));
    }

    #[test]
    fn an_accepted_scene_answers_with_accepted() {
        let body = enter_order("cl-7", 100, 10_050);
        let out = answer(&body, Scene::Accepted, 1);
        assert_eq!(out.first(), Some(&MSG_ACCEPTED));
    }

    #[test]
    fn a_short_body_is_refused() {
        assert!(decode_enter_order(&[MSG_ENTER_ORDER]).is_none());
    }
}
