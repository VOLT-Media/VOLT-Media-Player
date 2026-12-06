use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::Result;
use tokio::sync::broadcast;
use volt_model::events::envelope::EventEnvelope;
use volt_model::events::topic::EventTopic;

#[derive(Debug)]
pub struct EventBus {
    sender: broadcast::Sender<EventEnvelope>,
    next_sequence: AtomicU64,
}

impl Default for EventBus {
    fn default() -> Self {
        Self::new(1)
    }
}

impl EventBus {
    pub fn new(next_sequence: u64) -> Self {
        let (sender, _) = broadcast::channel(256);
        Self {
            sender,
            next_sequence: AtomicU64::new(next_sequence.max(1)),
        }
    }

    pub fn publish(&self, topic: EventTopic, payload: serde_json::Value) -> Result<EventEnvelope> {
        let sequence = self.next_sequence.fetch_add(1, Ordering::SeqCst);
        let event = EventEnvelope::new(topic, sequence, payload);
        self.publish_committed(event.clone())?;
        Ok(event)
    }

    pub fn publish_committed(&self, event: EventEnvelope) -> Result<()> {
        self.next_sequence
            .fetch_max(event.sequence.saturating_add(1), Ordering::SeqCst);
        let _ = self.sender.send(event);
        Ok(())
    }

    pub fn subscribe(&self) -> broadcast::Receiver<EventEnvelope> {
        self.sender.subscribe()
    }

    pub fn next_sequence(&self) -> u64 {
        self.next_sequence.load(Ordering::SeqCst)
    }
}
