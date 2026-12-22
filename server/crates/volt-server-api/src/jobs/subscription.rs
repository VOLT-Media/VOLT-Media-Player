use async_graphql::{Context, Subscription};
use serde::de::DeserializeOwned;
use tokio::sync::broadcast;
use tokio_stream::StreamExt;
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::wrappers::errors::BroadcastStreamRecvError;
use tracing::warn;
use volt_model::events::envelope::EventEnvelope;
use volt_model::jobs::{
    JOB_REGISTERED_TOPIC, JOB_RUN_CANCELLED_TOPIC, JOB_RUN_COMPLETED_TOPIC, JOB_RUN_FAILED_TOPIC,
    JOB_RUN_PROGRESS_TOPIC, JOB_RUN_QUEUED_TOPIC, JOB_RUN_STARTED_TOPIC, JOB_UPDATED_TOPIC,
    JobRegistered, JobRunCancelled, JobRunCompleted, JobRunFailed, JobRunProgressed, JobRunQueued,
    JobRunStarted, JobUpdated,
};

use crate::context::{app_context, request_actor};
use crate::jobs::types::{JobEventFilterInput, JobEventKindType, JobEventType};
use crate::long::Long;
use volt_server_core::jobs::model::JobEventFilter;

#[derive(Default)]
pub struct JobsSubscription;

#[Subscription]
impl JobsSubscription {
    async fn job_events(
        &self,
        ctx: &Context<'_>,
        filter: Option<JobEventFilterInput>,
    ) -> async_graphql::Result<impl tokio_stream::Stream<Item = JobEventType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let filter = filter.map(Into::into).unwrap_or_default();
        api.app
            .ensure_job_event_access(actor, &filter)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;

        Ok(job_event_stream(api.app.event_bus().subscribe(), filter))
    }
}

fn job_event_stream(
    receiver: broadcast::Receiver<EventEnvelope>,
    filter: JobEventFilter,
) -> impl tokio_stream::Stream<Item = JobEventType> {
    BroadcastStream::new(receiver).filter_map(move |result| {
        let event = match result {
            Ok(event) => event,
            Err(BroadcastStreamRecvError::Lagged(missed)) => {
                warn!(
                    missed_event_count = missed,
                    "job event subscription lagged and dropped events"
                );
                return None;
            }
        };
        let job_event = job_event_from_envelope(event)?;
        if !job_event_matches_filter(&job_event, &filter) {
            return None;
        }
        Some(job_event)
    })
}

pub(super) fn job_event_from_envelope(event: EventEnvelope) -> Option<JobEventType> {
    match event.topic.0.as_str() {
        JOB_REGISTERED_TOPIC => {
            let payload: JobRegistered = parse_job_payload(&event)?;
            Some(JobEventType {
                kind: JobEventKindType::JobRegistered,
                job: payload.job.into(),
                run: None,
                sequence: Long(event.sequence),
                occurred_at_ms: Long(event.occurred_at.0),
            })
        }
        JOB_UPDATED_TOPIC => {
            let payload: JobUpdated = parse_job_payload(&event)?;
            Some(JobEventType {
                kind: JobEventKindType::JobUpdated,
                job: payload.job.into(),
                run: None,
                sequence: Long(event.sequence),
                occurred_at_ms: Long(event.occurred_at.0),
            })
        }
        JOB_RUN_QUEUED_TOPIC => {
            let payload: JobRunQueued = parse_job_payload(&event)?;
            Some(JobEventType {
                kind: JobEventKindType::JobRunQueued,
                job: payload.job.into(),
                run: Some(payload.run.into()),
                sequence: Long(event.sequence),
                occurred_at_ms: Long(event.occurred_at.0),
            })
        }
        JOB_RUN_STARTED_TOPIC => {
            let payload: JobRunStarted = parse_job_payload(&event)?;
            Some(JobEventType {
                kind: JobEventKindType::JobRunStarted,
                job: payload.job.into(),
                run: Some(payload.run.into()),
                sequence: Long(event.sequence),
                occurred_at_ms: Long(event.occurred_at.0),
            })
        }
        JOB_RUN_PROGRESS_TOPIC => {
            let payload: JobRunProgressed = parse_job_payload(&event)?;
            Some(JobEventType {
                kind: JobEventKindType::JobRunProgressed,
                job: payload.job.into(),
                run: Some(payload.run.into()),
                sequence: Long(event.sequence),
                occurred_at_ms: Long(event.occurred_at.0),
            })
        }
        JOB_RUN_COMPLETED_TOPIC => {
            let payload: JobRunCompleted = parse_job_payload(&event)?;
            Some(JobEventType {
                kind: JobEventKindType::JobRunCompleted,
                job: payload.job.into(),
                run: Some(payload.run.into()),
                sequence: Long(event.sequence),
                occurred_at_ms: Long(event.occurred_at.0),
            })
        }
        JOB_RUN_FAILED_TOPIC => {
            let payload: JobRunFailed = parse_job_payload(&event)?;
            Some(JobEventType {
                kind: JobEventKindType::JobRunFailed,
                job: payload.job.into(),
                run: Some(payload.run.into()),
                sequence: Long(event.sequence),
                occurred_at_ms: Long(event.occurred_at.0),
            })
        }
        JOB_RUN_CANCELLED_TOPIC => {
            let payload: JobRunCancelled = parse_job_payload(&event)?;
            Some(JobEventType {
                kind: JobEventKindType::JobRunCancelled,
                job: payload.job.into(),
                run: Some(payload.run.into()),
                sequence: Long(event.sequence),
                occurred_at_ms: Long(event.occurred_at.0),
            })
        }
        _ => None,
    }
}

pub(super) fn job_event_matches_filter(job_event: &JobEventType, filter: &JobEventFilter) -> bool {
    if filter
        .job_id
        .as_ref()
        .is_some_and(|job_id| job_event.job.id != *job_id)
    {
        return false;
    }
    if filter.job_run_id.as_ref().is_some_and(|job_run_id| {
        job_event
            .run
            .as_ref()
            .is_none_or(|run| run.id != *job_run_id)
    }) {
        return false;
    }
    true
}

fn parse_job_payload<T>(event: &EventEnvelope) -> Option<T>
where
    T: DeserializeOwned,
{
    match serde_json::from_value(event.payload.clone()) {
        Ok(payload) => Some(payload),
        Err(error) => {
            warn!(
                event_id = %event.id,
                topic = %event.topic.0,
                sequence = event.sequence,
                "failed to deserialize job subscription event payload: {error}"
            );
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use anyhow::Result;
    use serde_json::json;
    use tokio_stream::StreamExt;
    use tracing_subscriber::fmt::MakeWriter;
    use volt_model::events::topic::EventTopic;
    use volt_model::identity::access::Role;
    use volt_model::jobs::{
        JOB_RUN_QUEUED_TOPIC, JOB_UPDATED_TOPIC, JobConcurrencyPolicy, JobDefinition, JobOwner,
        JobOwnerKind, JobRegistrationState, JobRun, JobRunQueued, JobRunState, JobSchedule,
        JobTriggerKind,
    };
    use volt_server_core::event_bus::EventBus;
    use volt_server_core::jobs::model::JobEventFilter;

    use super::job_event_stream;

    #[tokio::test]
    async fn job_event_stream_logs_malformed_payloads_and_continues() -> Result<()> {
        let log_writer = TestLogWriter::default();
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_writer(log_writer.clone())
            .finish();
        let _guard = tracing::subscriber::set_default(subscriber);

        let event_bus = Arc::new(EventBus::default());
        let mut stream = Box::pin(job_event_stream(
            event_bus.subscribe(),
            JobEventFilter {
                job_id: None,
                job_run_id: None,
            },
        ));
        event_bus.publish(EventTopic::new(JOB_UPDATED_TOPIC), json!("bad payload"))?;
        event_bus.publish(
            EventTopic::new(JOB_RUN_QUEUED_TOPIC),
            serde_json::to_value(JobRunQueued {
                job: sample_job(),
                run: sample_run(),
            })?,
        )?;

        let event = tokio::time::timeout(Duration::from_secs(2), stream.next())
            .await?
            .expect("stream should continue after malformed payload");
        assert_eq!(
            event.kind,
            crate::jobs::types::JobEventKindType::JobRunQueued
        );

        let logs = log_writer.contents();
        assert!(logs.contains("failed to deserialize job subscription event payload"));
        Ok(())
    }

    fn sample_job() -> JobDefinition {
        JobDefinition {
            id: "operations.event_log_prune".to_string(),
            display_name: "Event Log Prune".to_string(),
            description: Some("Prunes old events".to_string()),
            owner: JobOwner {
                kind: JobOwnerKind::FirstParty,
                owner_id: "volt-core".to_string(),
                family_key: "operations.event_log_prune".to_string(),
            },
            schedule: JobSchedule::Manual,
            enabled: true,
            deferred_until_ms: None,
            next_run_at_ms: None,
            last_run_id: None,
            last_run_state: None,
            last_run_started_at_ms: None,
            last_run_finished_at_ms: None,
            last_run_error_code: None,
            timeout_secs: Some(300),
            supports_cancellation: false,
            concurrency_policy: JobConcurrencyPolicy::Singleton,
            registration_state: JobRegistrationState::Registered,
        }
    }

    fn sample_run() -> JobRun {
        JobRun {
            id: "job-run-1".to_string(),
            job_id: "operations.event_log_prune".to_string(),
            trigger_kind: JobTriggerKind::Manual,
            requester: Some(volt_model::jobs::JobRequester {
                user_id: None,
                session_id: None,
                device_id: None,
                role: Role::Admin,
                is_system: true,
            }),
            state: JobRunState::Queued,
            queued_at_ms: 1_000,
            started_at_ms: None,
            finished_at_ms: None,
            progress_percent: None,
            progress_message: None,
            progress_detail_json: None,
            heartbeat_at_ms: None,
            supports_cancellation: false,
            timeout_at_ms: None,
            input_json: None,
            result_summary_json: None,
            error_code: None,
            error_message: None,
        }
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
