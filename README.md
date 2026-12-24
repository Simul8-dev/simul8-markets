# Simul8:Markets

**Website: [simul8.sentin8.dev](https://simul8.sentin8.dev/)** - the product
pages, the per-service design of record, and the security model.

The market venue, FIX/OUCH order-entry and venue-feed outside world
(MKT-1..MKT-5).

## 1. Summary

Simul8:Markets serves the outside-world venue protocols the markets vertical
talks to without a live venue:

- the **market data venue feed**: the ITCH-style record stream (length-prefixed
  TCP, big-endian, 1e-4 price scale) served over a TCP listener
  (`SIMUL8_MARKETS_ITCH_ADDR`), with a deterministic scripted price path
  (`stable`, `shock`, `rally`);
- the **FIX 4.2 venue / broker session**: a Logon/Heartbeat/TestRequest
  session that answers NewOrderSingle with an ExecutionReport per the scene
  (`filled`, `partial`, `rejected`, `new`);
- the **OUCH 3.1 order-entry venue**: the little-endian binary EnterOrder /
  Replace / Cancel codec answering with Executed / Rejected / Accepted.

## 2. Motivation

`trade8:feed` carried an in-service market data simulator, `trade8:router`
dials a broker over FIX and OUCH, and `exchange8:vfeeds` reads venue data
feeds. None of those venues exists in a sandbox, and the simulator that stood
in for one of them lived inside `trade8:feed`. Simul8:Markets is that outside
world as its own service, reached by pointing a feed link or a FIX/OUCH
destination at the simulator.

## 3. Architecture & High-Level Design

```mermaid
graph TD
    FEED["trade8:feed (ITCH / IDC feed link)"] -->|"record stream / HTTP"| V["venue_feed"]
    VFEEDS["exchange8:vfeeds"] -->|"venue feed records"| V
    ROUTER["trade8:router (FIX 4.2 destination)"] -->|"FIX frames"| F["fix_venue"]
    GATEWAY["exchange8:gateway / exchange8:sor"] -->|"FIX order entry"| F
    ROUTER -->|"OUCH packets"| O["ouch_venue"]
    V --> RUN[("markets.runs")]
    F --> RUN
    O --> RUN
    OP["operator console / Dash"] --> MGMT["shared management surface"]
```

## 4. Key Traits and Data Structures

- **`PricePath`**: the base price at the 1e-4 scale and a list of steps in
  basis points; `price_at`/`book_at` compute the quote, the bid/ask spread is
  four basis points either side.
- **The ITCH record layout**: `tag | flag | symbol[8] | ts u32be | fields`,
  all big-endian; `'L'` BBO and `'P'` print builders.
- **`FixMessage`**: ordered `(tag, value)` fields; `encode_message` writes the
  `8=FIX.4.2|9=|35=|49=|56=|34=|...|10=` frame, `decode_message` reads it back.
- **`Scene`** (FIX): `filled`, `partial`, `rejected`, `new`, each mapping to a
  FIX ExecType/OrdStatus pair.
- **`Scene`** (OUCH): `filled`, `rejected`, `accepted`.

## 5. Rationale, Trade-offs, and Alternatives

- **Why one service for the venue family**: the FIX venue, the OUCH venue and
  the venue feed are the same outside party (a venue) and share the order
  answer and the price-path model.
- **Why the codecs are pure**: the same request must yield the same bytes, so a
  sandbox run is reproducible and a scripted scene is a real venue transcript.
- **Why the protocol surface is HTTP + JSON over the codec**: the operator and
  tests can exercise an encoded FIX/OUCH message and get the outbound frames
  back without a socket; a real socket listener is a deployment choice.

## 6. Internal Implementation & Invariants

- Every protocol function is pure: no I/O, no clock, no randomness.
- A malformed FIX frame is refused rather than repaired.
- The ITCH layout matches the `trade8::feed_adapters` parser byte for byte.
- The OUCH EnterOrder offsets match the `exchange8-gateway` codec.
- Every interaction is recorded in the run log and audit journal.

## 7. Unresolved Questions / Future Designs

- The full ITCH order-book (add/execute/replace/delete) beyond the BBO and
  print records is deferred until an exchange8 consumer needs it.
