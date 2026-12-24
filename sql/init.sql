-- Simul8:Markets schema - the market venue, FIX/OUCH and venue-feed outside world
-- (design reference: design/sentin8-simul8-simulators-design.md 2.4 MKT-1..MKT-5;
-- this file is the SQL truth for it).
--
-- Schema `markets`, database `simul8`, role `simul8_markets_service`
-- (bypass_rls: false). Every tenant table carries ENABLE + FORCE ROW LEVEL
-- SECURITY with the platform tenant predicate.

CREATE SCHEMA IF NOT EXISTS markets;

CREATE TABLE IF NOT EXISTS markets.simulators (
    id              uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    env_id          uuid NOT NULL,
    family          text NOT NULL DEFAULT 'markets',
    simulator       text NOT NULL,
    enabled         boolean NOT NULL DEFAULT false,
    active_scenario text,
    created_at      timestamptz NOT NULL DEFAULT now(),
    updated_at      timestamptz NOT NULL DEFAULT now(),
    UNIQUE (env_id, simulator)
);

CREATE TABLE IF NOT EXISTS markets.scenarios (
    id              uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    env_id          uuid NOT NULL,
    family          text NOT NULL DEFAULT 'markets',
    simulator       text NOT NULL,
    name            text NOT NULL,
    description     text NOT NULL DEFAULT '',
    script          jsonb NOT NULL DEFAULT '{}',
    active          boolean NOT NULL DEFAULT false,
    activated_at    timestamptz,
    created_at      timestamptz NOT NULL DEFAULT now(),
    UNIQUE (env_id, simulator, name)
);

CREATE TABLE IF NOT EXISTS markets.runs (
    id              uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    env_id          uuid NOT NULL,
    simulator       text NOT NULL,
    scenario        text,
    request         jsonb NOT NULL DEFAULT '{}',
    response        jsonb NOT NULL DEFAULT '{}',
    outcome         text NOT NULL,
    created_at      timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS idx_markets_runs_env_created
    ON markets.runs (env_id, created_at DESC);

CREATE TABLE IF NOT EXISTS markets.seeds (
    id              uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    env_id          uuid NOT NULL,
    kind            text NOT NULL,
    row             jsonb NOT NULL DEFAULT '{}',
    created_at      timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS idx_markets_seeds_env_kind
    ON markets.seeds (env_id, kind);

CREATE TABLE IF NOT EXISTS markets.outbox (
    id                  uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    env_id              uuid NOT NULL,
    event_type          text NOT NULL,
    stream_family       text NOT NULL,
    payload             jsonb NOT NULL,
    publisher_id_token  text,
    publisher_subject   text,
    relayed             boolean NOT NULL DEFAULT false,
    relayed_at          timestamptz,
    relay_attempts      int NOT NULL DEFAULT 0,
    next_retry_at       timestamptz,
    created_at          timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS idx_markets_outbox_unrelayed
    ON markets.outbox (created_at) WHERE relayed = false;

CREATE TABLE IF NOT EXISTS markets.audit_journal (
    id                   uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    env_id               uuid NOT NULL,
    action               text NOT NULL,
    target_resource_type text,
    target_resource_id   text,
    actor_user_id        text,
    actor_subject_type   text,
    severity             text NOT NULL DEFAULT 'info',
    correlation_id       text,
    before_state         jsonb,
    after_state          jsonb,
    details              jsonb,
    pushed               boolean NOT NULL DEFAULT false,
    pushed_at            timestamptz,
    created_at           timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS idx_markets_audit_journal_unpushed
    ON markets.audit_journal (created_at) WHERE pushed = false;

DO $$
DECLARE t text;
BEGIN
    FOREACH t IN ARRAY ARRAY['simulators', 'scenarios', 'runs', 'seeds'] LOOP
        EXECUTE format('ALTER TABLE markets.%I ENABLE ROW LEVEL SECURITY', t);
        EXECUTE format('ALTER TABLE markets.%I FORCE ROW LEVEL SECURITY', t);
        EXECUTE format('DROP POLICY IF EXISTS %I_dml ON markets.%I', t, t);
        EXECUTE format(
            'CREATE POLICY %I_dml ON markets.%I '
            'USING (sentin8_context_initialized() AND env_id = sentin8_current_env_id()) '
            'WITH CHECK (sentin8_context_initialized() AND env_id = sentin8_current_env_id())',
            t, t);
    END LOOP;
END $$;

ALTER TABLE markets.outbox ENABLE ROW LEVEL SECURITY;
ALTER TABLE markets.outbox FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS outbox_select ON markets.outbox;
CREATE POLICY outbox_select ON markets.outbox FOR SELECT
    USING (sentin8_context_initialized() AND env_id = sentin8_current_env_id());
DROP POLICY IF EXISTS outbox_insert ON markets.outbox;
CREATE POLICY outbox_insert ON markets.outbox FOR INSERT
    WITH CHECK (sentin8_context_initialized() AND env_id = sentin8_current_env_id());
DROP POLICY IF EXISTS outbox_update ON markets.outbox;
CREATE POLICY outbox_update ON markets.outbox FOR UPDATE
    USING (sentin8_context_initialized() AND env_id = sentin8_current_env_id())
    WITH CHECK (sentin8_context_initialized() AND env_id = sentin8_current_env_id());

ALTER TABLE markets.audit_journal ENABLE ROW LEVEL SECURITY;
ALTER TABLE markets.audit_journal FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS audit_journal_dml ON markets.audit_journal;
CREATE POLICY audit_journal_dml ON markets.audit_journal
    USING (sentin8_context_initialized() AND env_id = sentin8_current_env_id())
    WITH CHECK (sentin8_context_initialized() AND env_id = sentin8_current_env_id());

CREATE OR REPLACE FUNCTION markets.markets_notify_outbox() RETURNS TRIGGER
LANGUAGE plpgsql AS $fn$
BEGIN
    PERFORM pg_notify('markets_outbox_changed', NEW.id::text);
    RETURN NEW;
END;
$fn$;

DROP TRIGGER IF EXISTS markets_outbox_notify ON markets.outbox;
CREATE TRIGGER markets_outbox_notify AFTER INSERT ON markets.outbox
    FOR EACH ROW EXECUTE FUNCTION markets.markets_notify_outbox();

DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'simul8_markets_service') THEN
        EXECUTE 'ALTER ROLE simul8_markets_service SET search_path = markets, simul8, public';
        EXECUTE 'GRANT USAGE ON SCHEMA markets TO simul8_markets_service';
        EXECUTE 'GRANT SELECT, INSERT, UPDATE, DELETE ON '
             || 'markets.simulators, markets.scenarios, markets.runs, markets.seeds, markets.outbox '
             || 'TO simul8_markets_service';
        EXECUTE 'GRANT USAGE, SELECT ON ALL SEQUENCES IN SCHEMA markets TO simul8_markets_service';
        EXECUTE 'GRANT SELECT, INSERT ON markets.audit_journal TO simul8_markets_service';
        EXECUTE 'GRANT UPDATE (pushed, pushed_at) ON markets.audit_journal TO simul8_markets_service';
    END IF;
END $$;
