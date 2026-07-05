//! An in-memory, thread-safe run store. Suitable for tests, demos, and single
//! node deployments; the Postgres adapter is the durable counterpart.

use async_trait::async_trait;
use parking_lot::RwLock;

use agentmesh_core::{PortError, RunStore};
use agentmesh_types::{RunId, RunRecord, RunSummary, TenantId};

/// A run store backed by an in-memory map with insertion-ordered recency.
#[derive(Default)]
pub struct MemoryRunStore {
    inner: RwLock<Inner>,
}

#[derive(Default)]
struct Inner {
    records: std::collections::HashMap<RunId, RunRecord>,
    order: Vec<RunId>,
}

impl MemoryRunStore {
    /// Creates an empty store.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of stored runs.
    #[must_use]
    pub fn len(&self) -> usize {
        self.inner.read().order.len()
    }

    /// Whether the store is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[async_trait]
impl RunStore for MemoryRunStore {
    async fn create(&self, record: &RunRecord) -> Result<(), PortError> {
        let mut inner = self.inner.write();
        if inner.records.contains_key(&record.id) {
            return Err(PortError::Internal("duplicate run id".to_owned()));
        }
        inner.order.push(record.id);
        inner.records.insert(record.id, record.clone());
        Ok(())
    }

    async fn update(&self, record: &RunRecord) -> Result<(), PortError> {
        let mut inner = self.inner.write();
        if !inner.records.contains_key(&record.id) {
            return Err(PortError::Internal("unknown run id".to_owned()));
        }
        inner.records.insert(record.id, record.clone());
        Ok(())
    }

    async fn get(&self, id: RunId) -> Result<Option<RunRecord>, PortError> {
        Ok(self.inner.read().records.get(&id).cloned())
    }

    async fn list_recent(
        &self,
        tenant: Option<TenantId>,
        limit: usize,
    ) -> Result<Vec<RunSummary>, PortError> {
        let inner = self.inner.read();
        let out = inner
            .order
            .iter()
            .rev()
            .filter_map(|id| inner.records.get(id))
            .filter(|r| tenant.as_ref().is_none_or(|t| &r.tenant == t))
            .take(limit)
            .map(RunRecord::summary)
            .collect();
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use agentmesh_types::{AgentId, Goal, RunStatus};
    use chrono::Utc;

    fn record(tenant: &str) -> RunRecord {
        let now = Utc::now();
        RunRecord {
            id: RunId::new(),
            agent: AgentId::new(),
            tenant: TenantId::new(tenant).unwrap(),
            goal: Goal::new("do it").unwrap(),
            status: RunStatus::Running,
            steps: vec![],
            answer: None,
            error: None,
            created_at: now,
            updated_at: now,
        }
    }

    #[tokio::test]
    async fn create_get_update_roundtrip() {
        let store = MemoryRunStore::new();
        let mut r = record("acme");
        store.create(&r).await.unwrap();
        assert_eq!(store.len(), 1);
        assert!(store.get(r.id).await.unwrap().is_some());
        r.status = RunStatus::Completed;
        store.update(&r).await.unwrap();
        let got = store.get(r.id).await.unwrap().unwrap();
        assert_eq!(got.status, RunStatus::Completed);
    }

    #[tokio::test]
    async fn duplicate_create_and_unknown_update_error() {
        let store = MemoryRunStore::new();
        let r = record("acme");
        store.create(&r).await.unwrap();
        assert!(store.create(&r).await.is_err());
        let other = record("acme");
        assert!(store.update(&other).await.is_err());
    }

    #[tokio::test]
    async fn list_recent_filters_by_tenant_and_orders_newest_first() {
        let store = MemoryRunStore::new();
        let a1 = record("acme");
        let b1 = record("beta");
        let a2 = record("acme");
        store.create(&a1).await.unwrap();
        store.create(&b1).await.unwrap();
        store.create(&a2).await.unwrap();
        let acme = store
            .list_recent(Some(TenantId::new("acme").unwrap()), 10)
            .await
            .unwrap();
        assert_eq!(acme.len(), 2);
        assert_eq!(acme[0].id, a2.id); // newest first
        let all = store.list_recent(None, 10).await.unwrap();
        assert_eq!(all.len(), 3);
    }
}
