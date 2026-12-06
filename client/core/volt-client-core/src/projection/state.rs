use std::collections::{BTreeSet, VecDeque};

use volt_model::events::envelope::EventEnvelope;

use crate::projection::event::ClientInvalidationSnapshot;
use crate::runtime::{InvalidationScope, RuntimeCore};

const DEFAULT_RETAINED_EVENT_LIMIT: usize = 256;

#[derive(Debug)]
pub struct ProjectionState {
    events: VecDeque<EventEnvelope>,
    retained_event_limit: usize,
    latest_sequence: Option<u64>,
}

impl Default for ProjectionState {
    fn default() -> Self {
        Self::new()
    }
}

impl ProjectionState {
    pub fn new() -> Self {
        Self::with_retained_event_limit(DEFAULT_RETAINED_EVENT_LIMIT)
    }

    pub fn with_retained_event_limit(retained_event_limit: usize) -> Self {
        Self {
            events: VecDeque::new(),
            retained_event_limit,
            latest_sequence: None,
        }
    }

    pub fn apply(&mut self, event: EventEnvelope) {
        self.observe_sequence(event.sequence);
        if self.retained_event_limit == 0 {
            return;
        }
        while self.events.len() >= self.retained_event_limit {
            self.events.pop_front();
        }
        self.events.push_back(event);
    }

    pub fn apply_to_runtime(
        &mut self,
        event: EventEnvelope,
        runtime: &mut RuntimeCore,
    ) -> Vec<InvalidationScope> {
        let scopes = runtime.invalidate_for_event_topic(&event.topic.0);
        self.apply(event);
        scopes
    }

    pub fn apply_all_to_runtime<I>(
        &mut self,
        events: I,
        runtime: &mut RuntimeCore,
    ) -> Vec<InvalidationScope>
    where
        I: IntoIterator<Item = EventEnvelope>,
    {
        let mut scopes = BTreeSet::new();
        for event in events {
            scopes.extend(runtime.invalidate_for_event_topic(&event.topic.0));
            self.apply(event);
        }
        scopes.into_iter().collect()
    }

    pub fn apply_client_invalidations_to_runtime<I>(
        &mut self,
        invalidations: I,
        runtime: &mut RuntimeCore,
    ) -> Vec<InvalidationScope>
    where
        I: IntoIterator<Item = ClientInvalidationSnapshot>,
    {
        let mut scopes = BTreeSet::new();
        for invalidation in invalidations {
            self.observe_sequence(invalidation.sequence);
            for scope in invalidation.scopes() {
                runtime.invalidate(scope);
                scopes.insert(scope);
            }
        }
        scopes.into_iter().collect()
    }

    pub fn apply_client_invalidation_to_runtime(
        &mut self,
        invalidation: ClientInvalidationSnapshot,
        runtime: &mut RuntimeCore,
    ) -> Vec<InvalidationScope> {
        self.apply_client_invalidations_to_runtime([invalidation], runtime)
    }

    pub fn len(&self) -> usize {
        self.events.len()
    }

    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }

    pub fn events(&self) -> impl Iterator<Item = &EventEnvelope> {
        self.events.iter()
    }

    pub fn latest_sequence(&self) -> Option<u64> {
        self.latest_sequence
    }

    fn observe_sequence(&mut self, sequence: u64) {
        self.latest_sequence = Some(
            self.latest_sequence
                .map_or(sequence, |latest| latest.max(sequence)),
        );
    }
}
