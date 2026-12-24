// SPDX-FileCopyrightText: Copyright Logically Magic Inc. <hello@logicallymagic.com>
// SPDX-FileCopyrightText: Copyright Hamid Jahanzad <Hamid@Jahanzad.com>
// SPDX-FileCopyrightText: Copyright Contributors to the Simul8:Markets
// SPDX-License-Identifier: Apache-2.0

//! The ITCH venue-feed TCP listener (MKT-1,
//! `../../../design/sentin8-simul8-simulators-design.md` §2.4).
//!
//! `trade8:feed`'s `itch` adapter dials the venue at `config.endpoint`
//! (host:port) and reads `u16be length | record` frames. This module is that
//! venue's listener: on accept it replays a scripted ITCH BBO path for the
//! first symbol the environment seeds, framed the way the adapter expects.
//!
//! The listener is best-effort: a bind failure is logged and does not stop the
//! HTTP service, so the management surface stays up even when the feed port is
//! taken.

use std::sync::Arc;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use crate::venue_feed::{build_itch_bbo, PricePath, Scene};

/// The default seeded symbol the listener quotes when the environment does not
/// name one.
pub const DEFAULT_SYMBOL: &str = "AAPL";
/// The default base price at the 1e-4 scale.
pub const DEFAULT_BASE_RAW: i128 = 1_000_000;
/// The default spread in basis points either side.
pub const DEFAULT_STEPS: usize = 8;

/// Build the framed ITCH stream for a symbol and a scripted path: each record
/// is `u16be length | record`.
#[must_use]
pub fn framed_records(symbol: &str, path: &PricePath) -> Vec<u8> {
    let mut out = Vec::new();
    for i in 0..path.steps_bps.len() {
        let (bid, ask) = path.book_at(i);
        let record = build_itch_bbo(symbol, bid, 100, ask, 100, 0);
        out.extend_from_slice(&(record.len() as u16).to_be_bytes());
        out.extend_from_slice(&record);
    }
    out
}

/// Spawn the ITCH feed listener on `addr` (for example `0.0.0.0:18584`).
///
/// The listener replays the scripted path once per connection and then keeps
/// the socket open, so an adapter that reconnects sees the path again.
pub async fn spawn_listener(addr: String, symbol: String) {
    let addr = addr.trim().to_string();
    if addr.is_empty() {
        return;
    }
    match TcpListener::bind(&addr).await {
        Ok(listener) => {
            tracing::info!(%addr, symbol = %symbol, "simul8-markets: ITCH feed listening");
            let symbol = Arc::new(symbol);
            tokio::spawn(async move {
                loop {
                    match listener.accept().await {
                        Ok((stream, peer)) => {
                            let symbol = symbol.clone();
                            tokio::spawn(async move {
                                if let Err(e) = serve(stream, &symbol).await {
                                    tracing::warn!(%peer, error = %e, "simul8-markets: ITCH session ended");
                                }
                            });
                        }
                        Err(e) => {
                            tracing::warn!(error = %e, "simul8-markets: ITCH accept error");
                        }
                    }
                }
            });
        }
        Err(e) => {
            tracing::warn!(%addr, error = %e, "simul8-markets: ITCH feed could not bind");
        }
    }
}

/// Serve one ITCH connection: replay the scripted path, then stay connected
/// draining any retransmission requests the adapter sends.
async fn serve(mut stream: TcpStream, symbol: &str) -> std::io::Result<()> {
    let path = PricePath::for_scene(Scene::Stable, DEFAULT_BASE_RAW, 0, DEFAULT_STEPS);
    let frame = framed_records(symbol, &path);
    stream.write_all(&frame).await?;
    stream.flush().await?;
    // Drain the socket so a retransmission request does not block the adapter.
    let mut buf = [0u8; 64];
    loop {
        match stream.read(&mut buf).await {
            Ok(0) => return Ok(()),
            Ok(_) => continue,
            Err(e) => return Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_framed_stream_carries_one_length_prefixed_record_per_point() {
        let path = PricePath::for_scene(Scene::Stable, DEFAULT_BASE_RAW, 0, 4);
        let framed = framed_records("AAPL", &path);
        // Each record: 2-byte prefix + 38-byte ITCH BBO record = 40 bytes.
        assert_eq!(framed.len(), 4 * (2 + 14 + 8 + 4 + 8 + 4));
        let len = u16::from_be_bytes([framed[0], framed[1]]) as usize;
        assert_eq!(len, 14 + 8 + 4 + 8 + 4);
        assert_eq!(framed[2], b'L');
        assert_eq!(&framed[4..12], b"AAPL    ");
    }
}
