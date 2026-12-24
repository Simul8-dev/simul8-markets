// SPDX-FileCopyrightText: Copyright Logically Magic Inc. <hello@logicallymagic.com>
// SPDX-FileCopyrightText: Copyright Hamid Jahanzad <Hamid@Jahanzad.com>
// SPDX-FileCopyrightText: Copyright Contributors to the Simul8:Markets
// SPDX-License-Identifier: Apache-2.0

//! The FIX 4.2 venue / broker session simulator (MKT-2, MKT-3,
//! `../../../design/sentin8-simul8-simulators-design.md` §2.4).
//!
//! `trade8:router` dials a broker over FIX 4.2 and `exchange8:sor` / the
//! gateway speak the same wire. This module speaks the FIX 4.2 session and
//! answers order entry with deterministic ExecutionReports:
//!
//! - a FIX frame is `8=FIX.4.2<SOH>9=<len><SOH>35=<type><SOH>...10=<checksum><SOH>`
//! - the session accepts Logon(A), answers Heartbeat(0), TestRequest(1) with a
//!   Heartbeat echoing TestReqID(112), and a NewOrderSingle(D) with an
//!   ExecutionReport(8) per the active scene;
//! - the scene decides the answer: `filled` (a full fill), `partial` (a
//!   partial fill), `rejected` (a BusinessReject/ExecutionReport with a
//!   reject reason) and `new` (accepted, resting).
//!
//! The codec is pure and deterministic: the same request yields the same
//! bytes.

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use serde_json::{json, Value};

use crate::handlers::{record_simulated, AppState};

/// The FIX field separator (SOH, 0x01).
pub const SOH: u8 = 0x01;

/// The FIX version this simulator speaks.
pub const FIX_VERSION: &str = "FIX.4.2";

/// The scene the venue plays for an order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scene {
    /// The order fills in full.
    Filled,
    /// The order fills in part (half).
    Partial,
    /// The order is rejected.
    Rejected,
    /// The order is accepted and rests.
    New,
}

impl Scene {
    /// Parse a scene from the API's word.
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "filled" | "fill" => Some(Self::Filled),
            "partial" | "partially_filled" => Some(Self::Partial),
            "rejected" | "reject" => Some(Self::Rejected),
            "new" | "accepted" => Some(Self::New),
            _ => None,
        }
    }

    /// The scene's own word.
    #[must_use]
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Filled => "filled",
            Self::Partial => "partial",
            Self::Rejected => "rejected",
            Self::New => "new",
        }
    }

    /// The FIX ExecType / OrdStatus for the scene.
    #[must_use]
    pub fn exec_type(&self) -> (&'static str, &'static str) {
        match self {
            Self::Filled => ("2", "2"),
            Self::Partial => ("1", "1"),
            Self::Rejected => ("8", "8"),
            Self::New => ("0", "0"),
        }
    }
}

/// One decoded FIX message: the ordered `(tag, value)` field list.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FixMessage {
    /// Every field in wire order.
    pub fields: Vec<(u32, String)>,
}

impl FixMessage {
    /// Read one field's value by tag.
    #[must_use]
    pub fn get(&self, tag: u32) -> Option<&str> {
        self.fields
            .iter()
            .find(|(t, _)| *t == tag)
            .map(|(_, v)| v.as_str())
    }

    /// Append a field.
    pub fn set(&mut self, tag: u32, value: impl Into<String>) {
        self.fields.push((tag, value.into()));
    }

    /// The FIX message type (tag 35).
    #[must_use]
    pub fn msg_type(&self) -> Option<&str> {
        self.get(35)
    }
}

/// Compute the FIX checksum: the sum of the bytes modulo 256, as three digits.
#[must_use]
pub fn checksum(bytes: &[u8]) -> u8 {
    bytes.iter().map(|b| *b as u32).sum::<u32>() as u8
}

/// Encode a FIX message with the 8/9/35 header and the 10 checksum.
#[must_use]
pub fn encode_message(msg_type: &str, fields: &[(u32, String)], seq: u64, sender: &str, target: &str) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(format!("35={msg_type}{}", SOH as char).as_bytes());
    body.extend_from_slice(format!("49={sender}{}", SOH as char).as_bytes());
    body.extend_from_slice(format!("56={target}{}", SOH as char).as_bytes());
    body.extend_from_slice(format!("34={seq}{}", SOH as char).as_bytes());
    for (tag, value) in fields {
        body.extend_from_slice(format!("{tag}={value}{}", SOH as char).as_bytes());
    }
    // BodyLength includes the trailing "10=xxx"+SOH (7 bytes).
    let body_len = body.len() + 7;
    let mut frame = Vec::new();
    frame.extend_from_slice(
        format!("8={FIX_VERSION}{}9={body_len}{}", SOH as char, SOH as char).as_bytes(),
    );
    frame.extend_from_slice(&body);
    let ck = checksum(&frame);
    frame.extend_from_slice(format!("10={ck:03}{}", SOH as char).as_bytes());
    frame
}

/// Decode a FIX frame into its message fields.
///
/// # Errors
/// A plain-words reason when the frame is missing a token.
pub fn decode_message(bytes: &[u8]) -> Result<FixMessage, String> {
    let mut msg = FixMessage::default();
    for part in bytes.split(|b| *b == SOH) {
        if part.is_empty() {
            continue;
        }
        let Ok(text) = std::str::from_utf8(part) else {
            continue;
        };
        let Some((tag, value)) = text.split_once('=') else {
            continue;
        };
        let Ok(tag) = tag.parse::<u32>() else {
            continue;
        };
        msg.set(tag, value);
    }
    if msg.msg_type().is_none() {
        return Err("the frame carries no MsgType (35)".to_string());
    }
    Ok(msg)
}

/// Build the ExecutionReport the scene answers a new order with.
///
/// `cl_ord_id` and `qty` are echoed from the request; the leaves quantity
/// depends on the scene (0 on a fill, half on a partial, the full qty on a
/// resting new).
#[must_use]
pub fn build_execution_report(
    scene: Scene,
    cl_ord_id: &str,
    qty: u64,
    symbol: &str,
    seq: u64,
    sender: &str,
    target: &str,
) -> Vec<u8> {
    let (exec_type, ord_status) = scene.exec_type();
    let (last_qty, leaves) = match scene {
        Scene::Filled => (qty, 0),
        Scene::Partial => (qty / 2, qty - qty / 2),
        Scene::Rejected => (0, qty),
        Scene::New => (0, qty),
    };
    let mut fields = vec![
        (11u32, cl_ord_id.to_string()),
        (17u32, format!("EX-{seq}")),
        (37u32, format!("ORD-{seq}")),
        (39u32, ord_status.to_string()),
        (150u32, exec_type.to_string()),
        (55u32, symbol.to_string()),
        (32u32, last_qty.to_string()),
        (151u32, leaves.to_string()),
    ];
    if scene == Scene::Rejected {
        fields.push((103u32, "5".to_string()));
        fields.push((58u32, "simulated venue rejection".to_string()));
    }
    encode_message("8", &fields, seq, sender, target)
}

/// Apply one inbound FIX message to the venue session state.
///
/// Returns the outbound frames (empty for a session-level message that needs no
/// answer beyond the heartbeat), the sequence number advance, and the outcome.
/// `seq` is the venue's own outbound sequence counter.
pub fn answer(msg: &FixMessage, scene: Scene, seq: &mut u64, sender: &str, target: &str) -> Vec<Vec<u8>> {
    let Some(mt) = msg.msg_type() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    match mt {
        "A" => {
            // Logon accepted: answer with a Logon.
            *seq += 1;
            out.push(encode_message(
                "A",
                &[(98, "0".to_string()), (108, "30".to_string())],
                *seq,
                sender,
                target,
            ));
        }
        "1" => {
            // TestRequest answered with a Heartbeat carrying the TestReqID.
            let test_req = msg.get(112).unwrap_or("").to_string();
            *seq += 1;
            let mut fields = vec![(49, sender.to_string()), (56, target.to_string())];
            fields.push((112, test_req));
            out.push(encode_message("0", &fields, *seq, sender, target));
        }
        "0" | "5" => {
            // Heartbeat or Logout: no answer.
        }
        "D" => {
            // NewOrderSingle answered with an ExecutionReport per the scene.
            *seq += 1;
            let cl_ord_id = msg.get(11).unwrap_or("sim-cl-ord").to_string();
            let qty: u64 = msg.get(38).and_then(|v| v.parse().ok()).unwrap_or(0);
            let symbol = msg.get(55).unwrap_or("SYM").to_string();
            out.push(build_execution_report(
                scene, &cl_ord_id, qty, &symbol, *seq, sender, target,
            ));
        }
        "F" | "G" => {
            // Cancel / replace acknowledged with an ExecutionReport.
            *seq += 1;
            let cl_ord_id = msg.get(11).unwrap_or("sim-cl-ord").to_string();
            let symbol = msg.get(55).unwrap_or("SYM").to_string();
            out.push(build_execution_report(
                Scene::New,
                &cl_ord_id,
                0,
                &symbol,
                *seq,
                sender,
                target,
            ));
        }
        _ => {}
    }
    out
}

/// Hex-encode bytes.
#[must_use]
pub fn hex_encode(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// `POST /v1/fix/answer` - answer one FIX 4.2 inbound message with the venue's
/// outbound frames (MKT-2, MKT-3).
///
/// # Errors
/// Returns 422 when the inbound message cannot be decoded or the scene is
/// unknown.
#[utoipa::path(post, path = "/v1/fix/answer", tag = "fix",
    request_body = serde_json::Value,
    responses((status = 200, description = "The venue's outbound FIX frames"),
              (status = 422, description = "Malformed message or unknown scene")))]
pub async fn answer_messages(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<Value>,
) -> Result<Json<Value>, (StatusCode, String)> {
    if let Err((status, msg)) =
        simul8::runtime::gate_protocol(&state.runtime, state.env_id, &headers, "fix-venue").await
    {
        return Err((status, msg));
    }
    let scene_word = req.get("scene").and_then(|v| v.as_str()).unwrap_or("filled");
    let scene = Scene::parse(scene_word)
        .ok_or((StatusCode::UNPROCESSABLE_ENTITY, format!("unknown scene '{scene_word}'")))?;
    let inbound_hex = req
        .get("message_hex")
        .and_then(|v| v.as_str())
        .ok_or((StatusCode::UNPROCESSABLE_ENTITY, "message_hex is required".to_string()))?;
    let bytes = decode_hex(inbound_hex)
        .ok_or((StatusCode::UNPROCESSABLE_ENTITY, "message_hex is not hex".to_string()))?;
    let msg = decode_message(&bytes).map_err(|e| (StatusCode::UNPROCESSABLE_ENTITY, e))?;
    let sender = req.get("sender").and_then(|v| v.as_str()).unwrap_or("SIMVENUE");
    let target = req.get("target").and_then(|v| v.as_str()).unwrap_or("CLIENT");
    let mut seq = req.get("seq").and_then(|v| v.as_u64()).unwrap_or(0);
    let inbound_type = msg.msg_type().unwrap_or("").to_string();
    let out = answer(&msg, scene, &mut seq, sender, target);

    let outbound: Vec<Value> = out
        .iter()
        .map(|frame| {
            let decoded = decode_message(frame).ok();
            json!({
                "hex": hex_encode(frame),
                "msg_type": decoded.as_ref().and_then(|m| m.msg_type().map(str::to_string)),
                "seq": seq,
            })
        })
        .collect();
    let response = json!({
        "simulator": "fix-venue",
        "scene": scene.as_str(),
        "inbound_msg_type": inbound_type,
        "outbound": outbound,
        "seq": seq,
        "simulated": true,
    });
    let run_id = record_simulated(&state, "fix-venue", req, response.clone(), scene.as_str()).await;
    let mut out = response;
    out["run_id"] = json!(run_id);
    Ok(Json(out))
}

/// `POST /v1/fix/parse` - decode a FIX frame into its fields (MKT-2).
#[utoipa::path(post, path = "/v1/fix/parse", tag = "fix",
    request_body = serde_json::Value,
    responses((status = 200, description = "The decoded fields"),
              (status = 422, description = "Malformed frame")))]
pub async fn parse_frame(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<Value>,
) -> Result<Json<Value>, (StatusCode, String)> {
    if let Err((status, msg)) =
        simul8::runtime::gate_protocol(&state.runtime, state.env_id, &headers, "fix-venue").await
    {
        return Err((status, msg));
    }
    let hex = req
        .get("message_hex")
        .and_then(|v| v.as_str())
        .ok_or((StatusCode::UNPROCESSABLE_ENTITY, "message_hex is required".to_string()))?;
    let bytes = decode_hex(hex)
        .ok_or((StatusCode::UNPROCESSABLE_ENTITY, "message_hex is not hex".to_string()))?;
    let msg = decode_message(&bytes).map_err(|e| (StatusCode::UNPROCESSABLE_ENTITY, e))?;
    let fields: Vec<Value> = msg
        .fields
        .iter()
        .map(|(t, v)| json!({ "tag": t, "value": v }))
        .collect();
    let run_id = record_simulated(&state, "fix-venue", req, json!({ "fields": fields.len() }), "parsed").await;
    Ok(Json(json!({
        "simulator": "fix-venue",
        "msg_type": msg.msg_type(),
        "fields": fields,
        "simulated": true,
        "run_id": run_id,
    })))
}

/// Decode a hex string.
#[must_use]
pub fn decode_hex(value: &str) -> Option<Vec<u8>> {
    let chars: Vec<char> = value.chars().filter(|c| !c.is_whitespace()).collect();
    if chars.len() % 2 != 0 {
        return None;
    }
    let mut out = Vec::with_capacity(chars.len() / 2);
    for pair in chars.chunks(2) {
        let hi = pair[0].to_digit(16)?;
        let lo = pair[1].to_digit(16)?;
        out.push((hi * 16 + lo) as u8);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn new_order(symbol: &str, qty: &str) -> Vec<u8> {
        encode_message(
            "D",
            &[
                (11, "cl-1".into()),
                (55, symbol.into()),
                (38, qty.into()),
                (54, "1".into()),
                (40, "2".into()),
                (44, "10.05".into()),
            ],
            1,
            "CLIENT",
            "SIMVENUE",
        )
    }

    #[test]
    fn the_logon_answers_with_a_logon() {
        let logon = encode_message("A", &[(98, "0".into()), (108, "30".into())], 1, "CLIENT", "SIMVENUE");
        let msg = decode_message(&logon).unwrap();
        let mut seq = 0;
        let out = answer(&msg, Scene::Filled, &mut seq, "SIMVENUE", "CLIENT");
        assert_eq!(out.len(), 1);
        let reply = decode_message(&out[0]).unwrap();
        assert_eq!(reply.msg_type(), Some("A"));
    }

    #[test]
    fn a_test_request_is_answered_with_the_test_req_id() {
        let req = encode_message("1", &[(112, "probe-7".into())], 2, "CLIENT", "SIMVENUE");
        let msg = decode_message(&req).unwrap();
        let mut seq = 0;
        let out = answer(&msg, Scene::New, &mut seq, "SIMVENUE", "CLIENT");
        let reply = decode_message(&out[0]).unwrap();
        assert_eq!(reply.msg_type(), Some("0"));
        assert_eq!(reply.get(112), Some("probe-7"));
    }

    #[test]
    fn a_new_order_fills_and_the_report_echoes_it() {
        let msg = decode_message(&new_order("AAPL", "100")).unwrap();
        let mut seq = 0;
        let out = answer(&msg, Scene::Filled, &mut seq, "SIMVENUE", "CLIENT");
        let report = decode_message(&out[0]).unwrap();
        assert_eq!(report.msg_type(), Some("8"));
        assert_eq!(report.get(11), Some("cl-1"));
        assert_eq!(report.get(150), Some("2"));
        assert_eq!(report.get(151), Some("0"));
        assert_eq!(report.get(32), Some("100"));
    }

    #[test]
    fn a_partial_fill_reports_the_remainder() {
        let msg = decode_message(&new_order("AAPL", "100")).unwrap();
        let mut seq = 0;
        let out = answer(&msg, Scene::Partial, &mut seq, "SIMVENUE", "CLIENT");
        let report = decode_message(&out[0]).unwrap();
        assert_eq!(report.get(150), Some("1"));
        assert_eq!(report.get(32), Some("50"));
        assert_eq!(report.get(151), Some("50"));
    }

    #[test]
    fn a_rejected_order_carries_a_reason() {
        let msg = decode_message(&new_order("AAPL", "100")).unwrap();
        let mut seq = 0;
        let out = answer(&msg, Scene::Rejected, &mut seq, "SIMVENUE", "CLIENT");
        let report = decode_message(&out[0]).unwrap();
        assert_eq!(report.get(150), Some("8"));
        assert_eq!(report.get(103), Some("5"));
    }

    #[test]
    fn the_frame_ends_with_a_checksum() {
        let bytes = new_order("AAPL", "100");
        let text = String::from_utf8_lossy(&bytes).to_string();
        assert!(text.starts_with("8=FIX.4.2"));
        assert!(text.contains("9="));
        assert!(text.ends_with('\u{1}'));
    }
}
