use async_graphql::{Context, Subscription};
use tokio::sync::broadcast;
use tokio_stream::StreamExt;
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::wrappers::errors::BroadcastStreamRecvError;
use tracing::warn;
use volt_model::events::envelope::EventEnvelope;

use crate::context::{ApiContext, request_actor};
use crate::events::types::{ClientInvalidationType, EventEnvelopeType};

#[derive(Default)]
pub struct EventsSubscription;

#[Subscription]
impl EventsSubscription {
    async fn events(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<impl tokio_stream::Stream<Item = EventEnvelopeType>> {
        let api = ctx.data_unchecked::<ApiContext>();
        let actor = request_actor(ctx);

        if !actor.is_system && !(actor.is_authenticated() && actor.is_admin()) {
            return Err(async_graphql::Error::new(
                "event subscriptions require an authenticated admin session",
            ));
        }

        Ok(event_stream(api.app.event_bus().subscribe()))
    }

    async fn client_invalidations(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<impl tokio_stream::Stream<Item = ClientInvalidationType>> {
        let api = ctx.data_unchecked::<ApiContext>();
        let actor = request_actor(ctx);
        api.app
            .ensure_client_invalidation_access(actor)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        let include_operations = actor.is_admin()
            || actor.has_global(volt_model::identity::access::GlobalEntitlement::OperationsRead);

        Ok(client_invalidation_stream(
            api.app.event_bus().subscribe(),
            include_operations,
        ))
    }
}

fn event_stream(
    receiver: broadcast::Receiver<EventEnvelope>,
) -> impl tokio_stream::Stream<Item = EventEnvelopeType> {
    BroadcastStream::new(receiver).filter_map(|result| match result {
        Ok(event) => Some(EventEnvelopeType::from(event)),
        Err(BroadcastStreamRecvError::Lagged(missed)) => {
            warn!(
                missed_event_count = missed,
                "event subscription lagged and dropped events"
            );
            None
        }
    })
}

fn client_invalidation_stream(
    receiver: broadcast::Receiver<EventEnvelope>,
    include_operations: bool,
) -> impl tokio_stream::Stream<Item = ClientInvalidationType> {
    BroadcastStream::new(receiver).filter_map(move |result| match result {
        Ok(event) => ClientInvalidationType::from_event_with_operations(event, include_operations),
        Err(BroadcastStreamRecvError::Lagged(missed)) => {
            warn!(
                missed_event_count = missed,
                "client invalidation subscription lagged and dropped events"
            );
            None
        }
    })
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use serde_json::json;
    use tokio_stream::StreamExt;
    use tracing_subscriber::fmt::MakeWriter;
    use volt_model::events::topic::EventTopic;
    use volt_server_core::event_bus::EventBus;

    use super::event_stream;

    #[tokio::test]
    async fn event_stream_logs_lagged_broadcast_items_and_continues() -> anyhow::Result<()> {
        let log_writer = TestLogWriter::default();
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_writer(log_writer.clone())
            .finish();
        let _guard = tracing::subscriber::set_default(subscriber);

        let event_bus = Arc::new(EventBus::default());
        let mut stream = Box::pin(event_stream(event_bus.subscribe()));
        for index in 0..300 {
            event_bus.publish(
                EventTopic::new(format!("test.events.{index}")),
                json!({ "n": index }),
            )?;
        }

        let event = tokio::time::timeout(Duration::from_secs(2), stream.next())
            .await?
            .expect("lagged event should still yield a later item");
        assert!(event.topic.starts_with("test.events."));

        let logs = log_writer.contents();
        assert!(logs.contains("event subscription lagged and dropped events"));
        Ok(())
    }

    #[derive(Clone, Default)]
    struct TestLogWriter(Arc<Mutex<Vec<u8>>>);

    impl TestLogWriter {
        fn contents(&self) -> String {
            String::from_utf8(self.0.lock().expect("log buffer").clone()).unwrap_or_default()
        }
    }

    impl<'a> MakeWriter<'a> for TestLogWriter {
        type Writer = TestLogGuard;

        fn make_writer(&'a self) -> Self::Writer {
            TestLogGuard(Arc::clone(&self.0))
        }
    }

    struct TestLogGuard(Arc<Mutex<Vec<u8>>>);

    impl Write for TestLogGuard {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().expect("log buffer").extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
}
