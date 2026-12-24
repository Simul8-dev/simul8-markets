# Simul8:Markets - the venue feed, FIX and OUCH order entry

The outside-world venue protocols the markets vertical talks to without a live
venue.

## What it stands in for

- **The market data venue feed** - the ITCH-style record stream (length-prefixed
  TCP, big-endian, 1e-4 price scale) on a TCP listener, with a deterministic
  scripted price path (`stable`, `shock`, `rally`)
- **The FIX 4.2 venue / broker session** - a Logon/Heartbeat/TestRequest
  session answering NewOrderSingle with an ExecutionReport per scene (`filled`,
  `partial`, `rejected`, `new`)
- **The OUCH 3.1 order-entry venue** - the little-endian binary EnterOrder /
  Replace / Cancel codec answering with Executed / Rejected / Accepted

## How an environment adopts it

A feed link, a FIX/OUCH destination, or a gateway order-entry counterparty
points at the simulator. The trading and exchange services are unchanged.

## What it guarantees

The price path is a named script, not a random walk: a symbol quotes at the
same 1e-4-scaled price every run (the bid/ask spread is four basis points
either side), so a strategy test sees the same market twice.

## Full documentation

- [Architecture (DDD)](design)
- [Business rules (BRD)](business)
- [Security](security)
- [Overview (repo README)](/docs/reference/markets/)
