# Simul8:Markets - Detailed Design Document

## 1. Scope & Context

Simul8:Markets owns the outside-world venue protocols the markets vertical
talks to (design of record
`../../../design/sentin8-simul8-simulators-design.md` §2.4 MKT-1..MKT-5). It
owns the venue feed, the FIX venue/broker session and the OUCH venue, and the
simulator records, scenario store, run log and audit journal in schema
`markets`.

It explicitly does NOT own:

| Concern | Owner |
|---|---|
| The feed normalizer and quote state | trade8:feed |
| Matching, routing, order state | trade8:desk, exchange8:me, exchange8:sor |
| The FIX session transport | trade8:router (the adapter dials the venue) |
| The feed link / destination configuration | the environment (Sentin8:Sys config) |

### System Context

```mermaid
graph TD
    ENV["environment config (feed link / FIX destination)"] -->|"endpoint / host:port"| C["Simul8:Markets"]
    FEED["trade8:feed"] -->|"ITCH record stream"| C
    VFEEDS["exchange8:vfeeds"] -->|"venue feed"| C
    ROUTER["trade8:router"] -->|"FIX 4.2 / OUCH"| C
    C --> DB[("PostgreSQL schema `markets`")]
```

## 2. Runtime Architecture

```mermaid
graph TD
    subgraph "simul8-markets"
        R["server::routes"] --> V["venue_feed"]
        R --> F["fix_venue"]
        R --> O["ouch_venue"]
        V --> H["handlers::record_simulated"]
        F --> H
        O --> H
        H --> RT["simul8::runtime"]
    end
    RT --> DB[("markets.* tables")]
```

### Request lifecycle - one FIX order

```mermaid
sequenceDiagram
    participant Router as trade8:router
    participant M as Simul8:Markets
    participant DB as markets schema
    Router->>M: POST /v1/fix/answer {message_hex, scene}
    M->>M: decode the FIX frame, answer per the scene
    M->>DB: INSERT markets.runs
    DB-->>M: run id
    M-->>Router: 200 { outbound: [{hex, msg_type}], run_id }
```

## 3. Data Model

```mermaid
erDiagram
    SIMULATORS {
        uuid id PK
        uuid env_id
        text simulator
    }
    SCENARIOS {
        uuid id PK
        uuid env_id
        text simulator
        jsonb script
    }
    RUNS {
        uuid id PK
        uuid env_id
        text simulator
        jsonb request
        jsonb response
    }
    SIMULATORS ||--o{ RUNS : "records"
```

## 4. API Surface

| Endpoint | Protocol | Auth |
|---|---|---|
| `SIMUL8_MARKETS_ITCH_ADDR` (TCP listener) | The framed ITCH record stream (MKT-1) | the venue endpoint |
| `POST /v1/feed/script` | ITCH scripted BBO path (MKT-1) | M2M / caller token |
| `POST /v1/feed/itches` | One ITCH BBO record (MKT-5) | M2M / caller token |
| `POST /v1/fix/answer` | FIX 4.2 venue answer (MKT-2/3) | M2M / caller token |
| `POST /v1/fix/parse` | Decode a FIX frame | M2M / caller token |
| `POST /v1/ouch/answer` | OUCH 3.1 venue answer (MKT-4) | M2M / caller token |
| `GET /v1/health` | Liveness | public |

## 5. Cross-Cutting Concerns

- **Tenant isolation**: RLS `ENABLE` + `FORCE` on every table.
- **Run recording**: every simulated interaction writes one `markets.runs` row.
- **Determinism**: pure codecs; no clock, no randomness.

## 6. Failure Modes & Recovery

- An unknown scene or a malformed frame is refused 422.
- A step count outside 1..256 is refused 422.

## 7. Concurrency & Performance Model

The codecs are pure and lock-free.

## 8. Invariants, Insecure-Defaults Rejected, Unsafe Rationale

1. Every codec answer is deterministic.
2. The ITCH layout matches the trade8 feed parser byte for byte.
3. The OUCH EnterOrder offsets match the exchange8 gateway codec.
4. No table has RLS without `FORCE`.

## 9. Testing Strategy

The unit tests cover the scripted price paths (stable, shock, rally), the ITCH
BBO/print byte layout, the FIX frame checksum and the logon/test-request/order
answers, and the OUCH EnterOrder decode and answers (17 tests).

## 10. Open Questions

- Whether an environment needs a real TCP listener for the ITCH feed or a FIX
  socket session beyond the HTTP codec surface.
