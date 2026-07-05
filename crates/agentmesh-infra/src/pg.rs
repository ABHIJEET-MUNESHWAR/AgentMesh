//! A durable, hash-partitioned Postgres run store (feature `postgres`).
//!
//! The `runs` table is `PARTITION BY HASH (tenant_id)` so write and read load
//! for large tenants spreads across partitions. Queries are issued at runtime
//! (not via the compile-time `query!` macros) so the crate builds without a live
//! `DATABASE_URL`; the full aggregate is stored as JSONB alongside indexed
//! columns for recency listing.

use async_trait::async_trait;
use sqlx::postgres::PgPoolOptions;
use sqlx::{PgPool, Row};

use agentmesh_core::{PortError, RunStore};
use agentmesh_types::{RunId, RunRecord, RunSummary, TenantId};

/// Embedded schema. Idempotent; applied by [`PgRunStore::connect`].
pub const SCHEMA_DDL: &str = r#"
CREATE TABLE IF NOT EXISTS runs (
    id          UUID        NOT NULL,
    tenant_id   TEXT        NOT NULL,
    status      TEXT        NOT NULL,
    step_count  INT         NOT NULL,
    created_at  TIMESTAMPTZ NOT NULL,
    updated_at  TIMESTAMPTZ NOT NULL,
    document    JSONB       NOT NULL,
    PRIMARY KEY (id, tenant_id)
) PARTITION BY HASH (tenant_id);

CREATE TABLE IF NOT EXISTS runs_p0 PARTITION OF runs FOR VALUES WITH (MODULUS 4, REMAINDER 0);
CREATE TABLE IF NOT EXISTS runs_p1 PARTITION OF runs FOR VALUES WITH (MODULUS 4, REMAINDER 1);
CREATE TABLE IF NOT EXISTS runs_p2 PARTITION OF runs FOR VALUES WITH (MODULUS 4, REMAINDER 2);
CREATE TABLE IF NOT EXISTS runs_p3 PARTITION OF runs FOR VALUES WITH (MODULUS 4, REMAINDER 3);

CREATE INDEX IF NOT EXISTS runs_created_idx ON runs (created_at DESC);
CREATE INDEX IF NOT EXISTS runs_tenant_created_idx ON runs (tenant_id, created_at DESC);
"#;

/// A Postgres-backed [`RunStore`].
#[derive(Clone)]
pub struct PgRunStore {
    pool: PgPool,
}

impl PgRunStore {
    /// Connects, sizes the pool, and applies the schema.
    ///
    /// # Errors
    /// Returns [`PortError`] if the connection or migration fails.
    pub async fn connect(url: &str, max_connections: u32) -> Result<Self, PortError> {
        let pool = PgPoolOptions::new()
            .max_connections(max_connections.max(1))
            .connect(url)
            .await
            .map_err(|e| PortError::Unavailable(e.to_string()))?;
        sqlx::query(SCHEMA_DDL)
            .execute(&pool)
            .await
            .map_err(|e| PortError::Internal(e.to_string()))?;
        Ok(Self { pool })
    }

    /// Wraps an existing pool (schema assumed present).
    #[must_use]
    pub fn from_pool(pool: PgPool) -> Self {
        Self { pool }
    }
}

fn to_port(e: sqlx::Error) -> PortError {
    PortError::Unavailable(e.to_string())
}

#[async_trait]
impl RunStore for PgRunStore {
    async fn create(&self, record: &RunRecord) -> Result<(), PortError> {
        let doc = serde_json::to_value(record).map_err(|e| PortError::Internal(e.to_string()))?;
        sqlx::query(
            "INSERT INTO runs (id, tenant_id, status, step_count, created_at, updated_at, document) \
             VALUES ($1, $2, $3, $4, $5, $6, $7)",
        )
        .bind(record.id.as_uuid())
        .bind(record.tenant.as_str())
        .bind(record.status.as_str())
        .bind(record.steps.len() as i32)
        .bind(record.created_at)
        .bind(record.updated_at)
        .bind(doc)
        .execute(&self.pool)
        .await
        .map_err(to_port)?;
        Ok(())
    }

    async fn update(&self, record: &RunRecord) -> Result<(), PortError> {
        let doc = serde_json::to_value(record).map_err(|e| PortError::Internal(e.to_string()))?;
        let res = sqlx::query(
            "UPDATE runs SET status = $3, step_count = $4, updated_at = $5, document = $6 \
             WHERE id = $1 AND tenant_id = $2",
        )
        .bind(record.id.as_uuid())
        .bind(record.tenant.as_str())
        .bind(record.status.as_str())
        .bind(record.steps.len() as i32)
        .bind(record.updated_at)
        .bind(doc)
        .execute(&self.pool)
        .await
        .map_err(to_port)?;
        if res.rows_affected() == 0 {
            return Err(PortError::Internal("unknown run id".to_owned()));
        }
        Ok(())
    }

    async fn get(&self, id: RunId) -> Result<Option<RunRecord>, PortError> {
        let row = sqlx::query("SELECT document FROM runs WHERE id = $1")
            .bind(id.as_uuid())
            .fetch_optional(&self.pool)
            .await
            .map_err(to_port)?;
        match row {
            Some(row) => {
                let doc: serde_json::Value = row.try_get("document").map_err(to_port)?;
                let record =
                    serde_json::from_value(doc).map_err(|e| PortError::Internal(e.to_string()))?;
                Ok(Some(record))
            }
            None => Ok(None),
        }
    }

    async fn list_recent(
        &self,
        tenant: Option<TenantId>,
        limit: usize,
    ) -> Result<Vec<RunSummary>, PortError> {
        let limit = limit as i64;
        let rows = match tenant {
            Some(t) => sqlx::query(
                "SELECT document FROM runs WHERE tenant_id = $1 ORDER BY created_at DESC LIMIT $2",
            )
            .bind(t.as_str())
            .bind(limit)
            .fetch_all(&self.pool)
            .await
            .map_err(to_port)?,
            None => sqlx::query("SELECT document FROM runs ORDER BY created_at DESC LIMIT $1")
                .bind(limit)
                .fetch_all(&self.pool)
                .await
                .map_err(to_port)?,
        };
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let doc: serde_json::Value = row.try_get("document").map_err(to_port)?;
            let record: RunRecord =
                serde_json::from_value(doc).map_err(|e| PortError::Internal(e.to_string()))?;
            out.push(record.summary());
        }
        Ok(out)
    }
}
