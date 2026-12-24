# Simul8:Markets - Business Requirements & Functionality

> Audience: product owners, business analysts, and anyone evaluating what
> Simul8:Markets **does for the business**. For architecture read `README.md`;
> for wire-level detail read `DESIGN.md`.

## 1. Business Purpose

- Quote a market through a simulated venue feed without a live venue.
- Answer order entry through a simulated FIX or OUCH venue deterministically.
- Exercise a scripted price move or a fill/partial/reject answer.

## 2. Business Scope (What the Service Provides)

| Capability | What it does |
|---|---|
| Venue feed | Builds scripted ITCH BBO/print records from a price path |
| FIX venue | Answers a FIX 4.2 session and order entry per the scene |
| OUCH venue | Answers an OUCH 3.1 EnterOrder per the scene |

### What the service does NOT own

| Concern | Owner |
|---|---|
| The feed normalizer and quote state | trade8:feed |
| Matching, routing, order state | exchange8:me, exchange8:sor |
| The transport | the counterparty adapter dials the venue |

## 3. Business Capabilities

| Area | Business rule |
|---|---|
| Scripted path | A scene is a deterministic price path per symbol |
| Venue fidelity | The ITCH layout is the one the feed parser reads |
| Order answers | Filled, partial, rejected or new, per the scene |

## 4. Business Events (Outbound)

| Event | When it fires |
|---|---|
| `simul8:markets:quote:scripted` | A scripted quote path is built |
| `simul8:markets:order:answered` | An order is answered by a venue |

## 5. Business Rules & Invariants

1. Every codec answer is deterministic.
2. A malformed frame is refused.
3. The wire layouts match the counterparty's own codecs.

## 6. Target-User Roles & Use Cases

| Persona | Use case |
|---|---|
| Markets developer | Prove the feed ingest path end to end |
| QA engineer | Reproduce a fill, part-fill or reject |
| Operator | Script a price shock for a test environment |

## 7. KPIs / Success Criteria

- A quote path is ingested with no live venue.
- An order answer is reproducible byte for byte.

## 8. Dependencies & Reliance on Other Services

| Reliance | Service |
|---|---|
| Store, RLS, outbox | PostgreSQL schema `markets` |
| Management surface | simul8::runtime |

## 9. Acceptance Criteria

1. The venue feed produces the ITCH records the trade8 parser reads.
2. The FIX venue answers a logon, a test request and an order per the scene.
3. The OUCH venue answers an EnterOrder per the scene.

## 10. Open Business Questions

- Which venue data feeds (MoldUDP64, SoupBinTCP, STAMP) an environment needs
  beyond the ITCH/IDC record shape.
