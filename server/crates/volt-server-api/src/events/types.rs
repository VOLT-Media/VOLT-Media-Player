use async_graphql::{Enum, SimpleObject};
use volt_model::events::envelope::EventEnvelope;
use volt_model::identity::access::GlobalEntitlement;
use volt_model::library::{
    LIBRARY_SEEK_ARTIFACTS_DERIVED_TOPIC, LIBRARY_SUBTITLE_ARTIFACT_DELETED_TOPIC,
    LIBRARY_SUBTITLE_ARTIFACT_UPLOADED_TOPIC, LIBRARY_SUBTITLE_ARTIFACTS_DERIVED_TOPIC,
    LIBRARY_TRICKPLAY_ARTIFACTS_DERIVED_TOPIC,
};
use volt_server_core::authz::model::ActorContext;

use crate::long::Long;

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase")]
pub struct EventEnvelopeType {
    pub id: String,
    pub topic: String,
    pub sequence: Long,
    pub occurred_at_ms: Long,
    pub correlation_id: Option<String>,
    pub payload_json: String,
}

impl From<volt_model::events::envelope::EventEnvelope> for EventEnvelopeType {
    fn from(value: volt_model::events::envelope::EventEnvelope) -> Self {
        Self {
            id: value.id.to_string(),
            topic: value.topic.0,
            sequence: Long(value.sequence),
            occurred_at_ms: Long(value.occurred_at.0),
            correlation_id: value.correlation_id.map(|id| id.to_string()),
            payload_json: value.payload.to_string(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Enum)]
pub enum ClientInvalidationScopeType {
    Identity,
    Sessions,
    Devices,
    Library,
    LibraryRoots,
    Playback,
    Personalization,
    Collections,
    Playlists,
    Artifacts,
    Artwork,
    Jobs,
    Audit,
    Operations,
    Search,
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase")]
pub struct ClientInvalidationType {
    pub sequence: Long,
    pub occurred_at_ms: Long,
    pub scopes: Vec<ClientInvalidationScopeType>,
}

impl ClientInvalidationType {
    pub fn from_event(event: EventEnvelope, actor: &ActorContext) -> Option<Self> {
        let include_operations =
            actor.is_admin() || actor.has_global(GlobalEntitlement::OperationsRead);
        Self::from_event_with_operations(event, include_operations)
    }

    pub fn from_event_with_operations(
        event: EventEnvelope,
        include_operations: bool,
    ) -> Option<Self> {
        let scopes = client_invalidation_scopes(&event.topic.0, include_operations);
        if scopes.is_empty() {
            return None;
        }

        Some(Self {
            sequence: Long(event.sequence),
            occurred_at_ms: Long(event.occurred_at.0),
            scopes,
        })
    }
}

pub fn client_invalidation_scopes(
    topic: &str,
    include_operations: bool,
) -> Vec<ClientInvalidationScopeType> {
    let mut scopes: Vec<ClientInvalidationScopeType> = if topic == "identity.profile_settings_updated" {
        vec![ClientInvalidationScopeType::Identity, ClientInvalidationScopeType::Sessions,
          ClientInvalidationScopeType::Library, ClientInvalidationScopeType::Personalization, ClientInvalidationScopeType::Playback]
    } else if topic.starts_with("identity.") {
        vec![
            ClientInvalidationScopeType::Identity,
            ClientInvalidationScopeType::Sessions,
        ]
    } else if topic.starts_with("device.") {
        vec![
            ClientInvalidationScopeType::Devices,
            ClientInvalidationScopeType::Sessions,
        ]
    } else if is_artifact_event_topic(topic) {
        vec![
            ClientInvalidationScopeType::Library,
            ClientInvalidationScopeType::Artifacts,
        ]
    } else if topic.starts_with("library.") {
        vec![
            ClientInvalidationScopeType::Library,
            ClientInvalidationScopeType::LibraryRoots,
        ]
    } else if topic == volt_model::playback::PLAYBACK_BOOKMARK_UPDATED_TOPIC {
        vec![
            ClientInvalidationScopeType::Playback,
            ClientInvalidationScopeType::Personalization,
        ]
    } else if topic.starts_with("playback.") {
        vec![ClientInvalidationScopeType::Playback]
    } else if topic.starts_with("personalization.") {
        vec![ClientInvalidationScopeType::Personalization]
    } else if topic.starts_with("collections.") {
        vec![
            ClientInvalidationScopeType::Collections,
            ClientInvalidationScopeType::Library,
        ]
    } else if topic.starts_with("playlists.") {
        vec![
            ClientInvalidationScopeType::Playlists,
            ClientInvalidationScopeType::Library,
        ]
    } else if topic.starts_with("artwork.") {
        vec![
            ClientInvalidationScopeType::Artwork,
            ClientInvalidationScopeType::Library,
        ]
    } else if topic.starts_with("search.") {
        vec![ClientInvalidationScopeType::Search]
    } else {
        Vec::new()
    };

    if include_operations {
        if topic.starts_with("jobs.") {
            scopes.extend([
                ClientInvalidationScopeType::Jobs,
                ClientInvalidationScopeType::Operations,
            ]);
        } else if topic.starts_with("operations.") {
            scopes.push(ClientInvalidationScopeType::Operations);
        }

        if topic.starts_with("security.")
            || topic.starts_with("identity.")
            || topic.starts_with("device.")
            || topic.starts_with("library.")
            || topic.starts_with("playback.")
            || topic.starts_with("personalization.")
            || topic.starts_with("collections.")
            || topic.starts_with("playlists.")
            || topic.starts_with("artwork.")
            || topic.starts_with("jobs.")
            || topic.starts_with("operations.")
        {
            scopes.push(ClientInvalidationScopeType::Audit);
        }
    }

    scopes.sort_unstable_by_key(|scope| *scope as u8);
    scopes.dedup();
    scopes
}

fn is_artifact_event_topic(topic: &str) -> bool {
    matches!(
        topic,
        LIBRARY_SUBTITLE_ARTIFACTS_DERIVED_TOPIC
            | LIBRARY_SUBTITLE_ARTIFACT_UPLOADED_TOPIC
            | LIBRARY_SUBTITLE_ARTIFACT_DELETED_TOPIC
            | LIBRARY_SEEK_ARTIFACTS_DERIVED_TOPIC
            | LIBRARY_TRICKPLAY_ARTIFACTS_DERIVED_TOPIC
    )
}
