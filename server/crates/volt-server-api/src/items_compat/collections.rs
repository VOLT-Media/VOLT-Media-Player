use std::collections::BTreeMap;
use std::net::SocketAddr;

use axum::Json;
use axum::extract::{ConnectInfo, Path as AxumPath, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use tracing::warn;
use volt_model::identity::ids::UserId;
use volt_server_core::collections::model::Collection;

use crate::schema::ApiState;

use crate::base_item_dto::BaseItemDtoDefaultFields;

use super::{
    ItemResponse, ItemsQuery, ItemsResponse, authenticated_actor, default_user_data,
    ensure_item_visible, include_user_data, installation_id, requested_user_id,
};

pub(crate) async fn item_collections_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(item_id): AxumPath<String>,
    Query(query): Query<ItemsQuery>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let user_id = match requested_user_id(&actor, query.user_id.as_deref()) {
        Ok(user_id) => user_id,
        Err(response) => return response,
    };
    if let Err(response) = ensure_item_visible(&state, &actor, user_id, item_id.as_str()) {
        return response;
    }
    let server_id = match installation_id(&state, "item collections") {
        Ok(server_id) => server_id,
        Err(response) => return response,
    };
    let collections = match state
        .app
        .collections_containing_item(&actor, item_id.as_str())
    {
        Ok(collections) => collections,
        Err(error) => {
            warn!(%error, item_id, "failed to list jellyfin-compatible item collections");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };
    let start_index = query.start_index.unwrap_or(0);
    let limit = query.limit.unwrap_or(u32::MAX);
    let total_record_count = collections.len() as u64;
    let include_user_data = include_user_data(&query);
    let items = collections
        .into_iter()
        .skip(start_index as usize)
        .take(limit as usize)
        .map(|collection| {
            collection_item_response(
                collection,
                server_id.clone(),
                include_user_data.then_some(user_id),
            )
        })
        .collect();

    (
        StatusCode::OK,
        Json(ItemsResponse {
            items,
            total_record_count,
            start_index,
        }),
    )
        .into_response()
}

fn collection_item_response(
    collection: Collection,
    server_id: String,
    user_id: Option<UserId>,
) -> ItemResponse {
    let child_count = u32::try_from(collection.item_ids.len()).unwrap_or(u32::MAX);
    ItemResponse {
        name: collection.name.clone(),
        server_id,
        id: collection.id.to_string(),
        item_type: "BoxSet",
        is_folder: true,
        parent_id: collection.parent_id,
        path: None,
        media_type: None,
        collection_type: Some("boxsets"),
        overview: None,
        sort_name: collection.name,
        production_year: None,
        premiere_date: None,
        series_id: None,
        series_name: None,
        season_id: None,
        index_number: None,
        parent_index_number: None,
        run_time_ticks: None,
        image_tags: BTreeMap::new(),
        backdrop_image_tags: Vec::new(),
        provider_ids: BTreeMap::new(),
        child_count: Some(child_count),
        recursive_item_count: Some(child_count),
        user_data: user_id.is_some().then(default_user_data),
        defaults: BaseItemDtoDefaultFields::default(),
    }
}
