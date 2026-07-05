-- AgentMesh run store — partitioned by tenant for horizontal scale.
-- Mirrors agentmesh_infra::pg::SCHEMA_DDL so migrations and the runtime
-- self-provisioning path stay in lock-step.

CREATE TABLE IF NOT EXISTS runs (
    id          UUID        NOT NULL,
    tenant_id   TEXT        NOT NULL,
    agent_id    UUID        NOT NULL,
    status      TEXT        NOT NULL,
    goal        TEXT        NOT NULL,
    document    JSONB       NOT NULL,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (id, tenant_id)
) PARTITION BY HASH (tenant_id);

CREATE TABLE IF NOT EXISTS runs_p0 PARTITION OF runs FOR VALUES WITH (MODULUS 4, REMAINDER 0);
CREATE TABLE IF NOT EXISTS runs_p1 PARTITION OF runs FOR VALUES WITH (MODULUS 4, REMAINDER 1);
CREATE TABLE IF NOT EXISTS runs_p2 PARTITION OF runs FOR VALUES WITH (MODULUS 4, REMAINDER 2);
CREATE TABLE IF NOT EXISTS runs_p3 PARTITION OF runs FOR VALUES WITH (MODULUS 4, REMAINDER 3);

CREATE INDEX IF NOT EXISTS runs_tenant_created_idx ON runs (tenant_id, created_at DESC);
CREATE INDEX IF NOT EXISTS runs_status_idx ON runs (status);
