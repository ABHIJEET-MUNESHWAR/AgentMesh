//! A broadcast event bus implementing both the publish ([`EventSink`]) and
//! subscribe ([`RunEventStream`]) sides of the CQRS event channel.

use futures::stream::{BoxStream, StreamExt};
use tokio::sync::broadcast;
use tokio_stream::wrappers::BroadcastStream;

use agentmesh_core::{EventSink, RunEvent, RunEventStream};

/// An in-process fan-out bus backed by a Tokio broadcast channel.
#[derive(Clone)]
pub struct BroadcastEventBus {
    sender: broadcast::Sender<RunEvent>,
}

impl BroadcastEventBus {
    /// Creates a bus with the given per-subscriber buffer capacity.
    #[must_use]
    pub fn new(capacity: usize) -> Self {
        let (sender, _) = broadcast::channel(capacity.max(1));
        Self { sender }
    }

    /// Current number of active subscribers.
    #[must_use]
    pub fn subscriber_count(&self) -> usize {
        self.sender.receiver_count()
    }
}

impl Default for BroadcastEventBus {
    fn default() -> Self {
        Self::new(1024)
    }
}

impl EventSink for BroadcastEventBus {
    fn publish(&self, event: RunEvent) {
        // Ignore send errors: no subscribers is a valid state.
        let _ = self.sender.send(event);
    }
}

impl RunEventStream for BroadcastEventBus {
    fn subscribe(&self) -> BoxStream<'static, RunEvent> {
        BroadcastStream::new(self.sender.subscribe())
            .filter_map(|r| async move { r.ok() })
            .boxed()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use agentmesh_types::{RunId, TenantId};

    #[tokio::test]
    async fn delivers_events_to_subscribers() {
        let bus = BroadcastEventBus::new(16);
        let mut stream = bus.subscribe();
        assert_eq!(bus.subscriber_count(), 1);
        let run = RunId::new();
        bus.publish(RunEvent::RunStarted {
            run,
            tenant: TenantId::new("acme").unwrap(),
        });
        let got = stream.next().await.unwrap();
        assert_eq!(got.run(), run);
    }

    #[tokio::test]
    async fn publish_without_subscribers_is_ok() {
        let bus = BroadcastEventBus::new(4);
        bus.publish(RunEvent::RunFinished {
            run: RunId::new(),
            status: agentmesh_types::RunStatus::Completed,
        });
    }
}
