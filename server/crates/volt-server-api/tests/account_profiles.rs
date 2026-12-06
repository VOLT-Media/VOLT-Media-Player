use anyhow::Result;
use async_graphql::{Request, Variables};
use serde_json::json;
use std::sync::Arc;
use volt_model::identity::access::AssignableRole;
use volt_server_api::{build_schema, context::RequestActor};
use volt_server_core::{
    App, AppConfig,
    authz::model::ActorContext,
    identity::{
        model::{CreateUserCommand, DeviceRegistration, RefreshSessionCommand, SignInCommand},
        profile::{AgeGroup, PinChange, ProfileError},
    },
};

fn config(dir: &std::path::Path) -> AppConfig {
    let mut c = AppConfig::default();
    c.database_path = dir.join("test.sqlite3");
    c.search_data_dir = dir.join("search");
    c.playback_hls_root_dir = dir.join("hls");
    c.smg_base_url = None;
    c
}
fn command(name: &str, device: &str) -> SignInCommand {
    SignInCommand {
        username: name.into(),
        password: "test-password".into(),
        device: DeviceRegistration {
            client_device_id: device.into(),
            name: "Profile test".into(),
            platform: "web".into(),
        },
        request_is_remote: false,
    }
}
fn assert_code(error: anyhow::Error, code: &str) {
    assert_eq!(
        error.downcast_ref::<ProfileError>().map(|e| e.code()),
        Some(code),
        "{error:#}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn pin_unlock_switch_change_lockout_and_restart() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let c = config(dir.path());
    let app = App::new(c.clone())?;
    app.bootstrap_owner("owner", "Owner", "test-password")?;
    let user = app.create_user(CreateUserCommand {
        username: "child".into(),
        display_name: "Child".into(),
        password: "test-password".into(),
        role: AssignableRole::User,
    })?;
    let action = app.system_action_context();
    let admin = app.system_actor();
    assert_eq!(
        app.account_profile_settings(&admin, user.id)?.age_group,
        AgeGroup::Adult
    );
    assert!(!app.account_profile_settings(&admin, user.id)?.pin_enabled);
    for pin in ["", "123", "1234567", "abcd", "１２３４"] {
        assert_code(
            app.set_account_profile_with_action(
                &action,
                &admin,
                user.id,
                AgeGroup::Kid,
                PinChange::Set(pin.into()),
            )
            .unwrap_err(),
            "INVALID_PIN",
        );
    }
    app.set_account_profile_with_action(
        &action,
        &admin,
        user.id,
        AgeGroup::Kid,
        PinChange::Set("2468".into()),
    )?;
    let pool = app.datastore().sqlite_services().unwrap().pool().clone();
    let hash: String =
        sqlx::query_scalar("SELECT pin_hash FROM user_profile_settings WHERE user_id=?")
            .bind(user.id.to_string())
            .fetch_one(&pool)
            .await?;
    assert!(hash.starts_with("$argon2"));
    assert!(!hash.contains("2468"));
    assert_code(
        app.sign_in(command("child", "shared")).unwrap_err(),
        "PIN_REQUIRED",
    );
    assert_code(
        app.sign_in_with_pin_with_action(&action, command("child", "shared"), Some("0000"))
            .unwrap_err(),
        "INCORRECT_PIN",
    );
    let session =
        app.sign_in_with_pin_with_action(&action, command("child", "shared"), Some("2468"))?;
    let actor = app.authenticate_access_token(&session.access_token, false)?;
    assert!(
        app.set_account_profile_with_action(
            &action,
            &actor,
            user.id,
            AgeGroup::Adult,
            PinChange::Remove
        )
        .is_err()
    );
    let refreshed = app.refresh_session_with_pin_with_action(
        &action,
        RefreshSessionCommand {
            refresh_token: session.refresh_token,
            request_is_remote: false,
        },
        None,
    )?;
    app.lock_account_profile(&actor)?;
    assert_code(
        app.authenticate_access_token(&refreshed.access_token, false)
            .unwrap_err(),
        "PIN_REQUIRED",
    );
    assert_code(
        app.refresh_session_with_pin_with_action(
            &action,
            RefreshSessionCommand {
                refresh_token: refreshed.refresh_token.clone(),
                request_is_remote: false,
            },
            None,
        )
        .unwrap_err(),
        "PIN_REQUIRED",
    );
    let resumed = app.refresh_session_with_pin_with_action(
        &action,
        RefreshSessionCommand {
            refresh_token: refreshed.refresh_token,
            request_is_remote: false,
        },
        Some("2468"),
    )?;
    // Another account on this installation cannot leave the protected one unlocked.
    app.sign_in(command("owner", "shared"))?;
    assert_code(
        app.authenticate_access_token(&resumed.access_token, false)
            .unwrap_err(),
        "PIN_REQUIRED",
    );
    let other_device =
        app.sign_in_with_pin_with_action(&action, command("child", "private"), Some("2468"))?;
    app.set_account_profile_with_action(
        &action,
        &admin,
        user.id,
        AgeGroup::YoungerTeen,
        PinChange::Keep,
    )?;
    assert!(
        app.authenticate_access_token(&other_device.access_token, false)
            .is_ok()
    );
    app.set_account_profile_with_action(
        &action,
        &admin,
        user.id,
        AgeGroup::YoungerTeen,
        PinChange::Set("9753".into()),
    )?;
    assert_code(
        app.authenticate_access_token(&other_device.access_token, false)
            .unwrap_err(),
        "PIN_REQUIRED",
    );
    // Missing PINs don't consume attempts; wrong attempts survive a restart.
    for _ in 0..8 {
        assert_code(
            app.sign_in(command("child", "shared")).unwrap_err(),
            "PIN_REQUIRED",
        );
    }
    for _ in 0..4 {
        assert_code(
            app.sign_in_with_pin_with_action(&action, command("child", "shared"), Some("0000"))
                .unwrap_err(),
            "INCORRECT_PIN",
        );
    }
    drop(pool);
    drop(app);
    let app = App::new(c)?;
    assert_code(
        app.sign_in_with_pin_with_action(&action, command("child", "shared"), Some("0000"))
            .unwrap_err(),
        "PIN_LOCKED",
    );
    assert_code(
        app.sign_in_with_pin_with_action(&action, command("child", "shared"), Some("9753"))
            .unwrap_err(),
        "PIN_LOCKED",
    );
    let pool = app.datastore().sqlite_services().unwrap().pool().clone();
    sqlx::query("UPDATE user_profile_settings SET locked_until_ms=1 WHERE user_id=?")
        .bind(user.id.to_string())
        .execute(&pool)
        .await?;
    app.sign_in_with_pin_with_action(&action, command("child", "shared"), Some("9753"))?;
    app.set_account_profile_with_action(
        &action,
        &admin,
        user.id,
        AgeGroup::Kid,
        PinChange::Remove,
    )?;
    assert!(!app.account_profile_settings(&admin, user.id)?.pin_enabled);
    assert!(app.sign_in(command("child", "shared")).is_ok());
    assert!(
        app.set_user_role(&admin, user.id, AssignableRole::Admin)
            .is_err()
    );
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn profile_graphql_validates_permissions_and_keeps_secrets_private() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let app = Arc::new(App::new(config(dir.path()))?);
    let owner = app.bootstrap_owner("owner", "Owner", "test-password")?;
    let user = app.create_user(CreateUserCommand {
        username: "viewer".into(),
        display_name: "Viewer".into(),
        password: "test-password".into(),
        role: AssignableRole::User,
    })?;
    let signed = app.sign_in(command("owner", "admin"))?;
    let admin = app.authenticate_access_token(&signed.access_token, false)?;
    let viewer = app.sign_in(command("viewer", "viewer"))?;
    let viewer = app.authenticate_access_token(&viewer.access_token, false)?;
    let schema = build_schema(app.clone());
    let mutation = "mutation($input:SetAccountProfileInput!){setAccountProfile(input:$input){ageGroup pinEnabled}}";
    let request = |actor: ActorContext, input: serde_json::Value| {
        Request::new(mutation)
            .variables(Variables::from_json(json!({"input":input})))
            .data(RequestActor { actor })
    };
    let input = json!({"userId":user.id.to_string(),"ageGroup":"KID","newPin":"2468"});
    for actor in [ActorContext::anonymous(false), viewer.clone()] {
        assert!(
            !schema
                .execute(request(actor, input.clone()))
                .await
                .errors
                .is_empty()
        );
    }
    let result = schema.execute(request(admin.clone(), input)).await;
    assert!(result.errors.is_empty(), "{:?}", result.errors);
    assert_eq!(
        result.data.into_json()?["setAccountProfile"],
        json!({"ageGroup":"KID","pinEnabled":true})
    );
    for input in [
        json!({"userId":user.id.to_string(),"ageGroup":"KID","newPin":"1111","removePin":true}),
        json!({"userId":owner.id.to_string(),"ageGroup":"KID"}),
    ] {
        assert!(
            !schema
                .execute(request(admin.clone(), input))
                .await
                .errors
                .is_empty()
        );
    }
    let fields = schema
        .execute(
            Request::new("{ users { id profileSettings { ageGroup pinEnabled } } }")
                .data(RequestActor { actor: admin }),
        )
        .await;
    assert!(fields.errors.is_empty(), "{:?}", fields.errors);
    assert!(!schema.sdl().contains("pinHash"));
    let fail=schema.execute(Request::new("mutation { signIn(input:{username:\"viewer\",password:\"test-password\",device:{clientDeviceId:\"new\",name:\"Test\",platform:\"web\"}}) { accessToken } }")).await;
    assert_eq!(
        fail.errors[0]
            .extensions
            .as_ref()
            .and_then(|e| e.get("code"))
            .and_then(|v| match v {
                async_graphql::Value::String(s) => Some(s.as_str()),
                _ => None,
            }),
        Some("PIN_REQUIRED")
    );
    Ok(())
}

#[test]
fn viewing_thresholds_fail_closed() {
    let allowed = [
        ("U", [true, true, true]),
        ("PG", [true, true, true]),
        ("12A", [false, true, true]),
        ("PG-13", [false, false, true]),
        ("TV-14", [false, false, true]),
        ("15", [false, false, true]),
        ("16", [false, false, false]),
        ("R", [false, false, false]),
        ("TV-MA", [false, false, false]),
        ("NR", [false, false, false]),
        ("unknown", [false, false, false]),
    ];
    for (label, want) in allowed {
        for (index, age) in [AgeGroup::Kid, AgeGroup::YoungerTeen, AgeGroup::OlderTeen]
            .iter()
            .enumerate()
        {
            assert_eq!(age.allows(Some(label)), want[index], "{age:?}: {label}");
        }
        assert!(AgeGroup::Adult.allows(Some(label)));
    }
    assert!(AgeGroup::Adult.allows(None));
    for age in [AgeGroup::Kid, AgeGroup::YoungerTeen, AgeGroup::OlderTeen] {
        assert!(!age.allows(None));
        assert!(!age.allows(Some("")));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn age_limits_cover_catalog_search_recommendations_and_direct_access() -> Result<()> {
    use volt_server_core::{
        library::{commands::AddLibraryRoot, model::LibraryBrowsePage},
        recommendations::{
            home::DiscoveryKind, model::RecommendationInput, service::RecommendationService,
            store::RecommendationStore,
        },
    };
    let dir = tempfile::tempdir()?;
    let c = config(dir.path());
    let app = App::new(c.clone())?;
    app.bootstrap_owner("owner", "Owner", "test-password")?;
    let user = app.create_user(CreateUserCommand {
        username: "viewer".into(),
        display_name: "Viewer".into(),
        password: "test-password".into(),
        role: AssignableRole::User,
    })?;
    let signed = app.sign_in(command("viewer", "viewer"))?;
    let action = app.system_action_context();
    let admin = app.system_actor();
    let media = dir.path().join("media");
    std::fs::create_dir_all(&media)?;
    let root = app.add_library_root(
        &admin,
        AddLibraryRoot {
            name: "Movies".into(),
            path: media.display().to_string(),
            collection_type: Some("movies".into()),
        },
    )?;
    for permission in [
        volt_model::identity::access::LibraryAction::Browse,
        volt_model::identity::access::LibraryAction::Play,
        volt_model::identity::access::LibraryAction::Download,
    ] {
        app.grant_scoped_entitlement(
            volt_server_core::identity::model::GrantScopedEntitlementCommand {
                user_id: user.id,
                resource_kind: volt_model::identity::access::ScopedResourceKind::Library,
                resource_id: root.id.to_string(),
                entitlement: volt_server_core::identity::model::ScopedEntitlement::Library(
                    permission,
                ),
            },
        )?;
    }
    let actor = app.authenticate_access_token(&signed.access_token, false)?;
    let pool = app.datastore().sqlite_services().unwrap().pool().clone();
    let mut ids = Vec::new();
    let mut sources = Vec::new();
    // Restricted titles sort first and fill more than one page. Filtering after LIMIT would fail.
    for index in 0..80usize {
        let (rating, title) = match index {
            0..=49 => (Some("18"), format!("A Restricted {index:02}")),
            50..=59 => (Some("PG"), format!("B Family {index:02}")),
            60..=69 => (Some("12"), format!("C Teen {index:02}")),
            70..=74 => (Some("15"), format!("D Older {index:02}")),
            _ => (None, format!("E Unrated {index:02}")),
        };
        let id = uuid::Uuid::now_v7().to_string();
        let source = uuid::Uuid::now_v7().to_string();
        let key = format!("{index:064x}");
        let art = dir.path().join("artwork").join(&key);
        std::fs::create_dir_all(&art)?;
        std::fs::write(
            art.join("presentation.json"),
            serde_json::to_vec(
                &json!({"officialRating":rating,"genres":["Drama"],"combinedRating":8.5}),
            )?,
        )?;
        let poster = format!("/artwork/cache/{key}/poster.webp");
        sqlx::query("INSERT INTO movies(movie_id,library_root_id,title,poster_url,metadata_complete,created_at_ms,updated_at_ms) VALUES (?,?,?,?,1,1,1)")
            .bind(&id).bind(root.id.to_string()).bind(&title).bind(&poster).execute(&pool).await?;
        sqlx::query("INSERT INTO media_sources(media_source_id,library_root_id,owner_kind,owner_id,absolute_path,relative_path,display_name,file_size_bytes,modified_at_ms,availability_status,probe_status,audio_tracks_json,subtitle_tracks_json,created_at_ms,updated_at_ms,last_seen_at_ms) VALUES (?,?,'movie',?,?,?, ?,1,0,'available','ready','[]','[]',0,0,0)")
            .bind(&source).bind(root.id.to_string()).bind(&id).bind(media.join(format!("{index}.mp4")).display().to_string()).bind(format!("{index}.mp4")).bind(title).execute(&pool).await?;
        ids.push(id);
        sources.push(source);
    }
    let service = RecommendationService::new(
        RecommendationStore::new(app.datastore().sqlite_services().unwrap().datastore()),
        c,
        Arc::new(volt_server_core::event_bus::EventBus::default()),
    );
    service.maintain()?;
    for (age, expected) in [
        (AgeGroup::Kid, 10),
        (AgeGroup::YoungerTeen, 20),
        (AgeGroup::OlderTeen, 25),
        (AgeGroup::Adult, 80),
    ] {
        app.set_account_profile_with_action(&action, &admin, user.id, age, PinChange::Keep)?;
        let all = app.movies(&actor, LibraryBrowsePage::new(100, 0)?)?;
        assert_eq!(all.total_count, expected, "{age:?}");
        assert_eq!(all.nodes.len(), expected as usize);
        let page = app.movies(&actor, LibraryBrowsePage::new(5, 5)?)?;
        assert_eq!(page.nodes.len(), 5);
        assert_eq!(
            page.nodes.iter().map(|m| m.id).collect::<Vec<_>>(),
            all.nodes[5..10].iter().map(|m| m.id).collect::<Vec<_>>()
        );
        let catalogue = app.discovery_catalog(&actor, DiscoveryKind::All, 0)?;
        assert_eq!(
            catalogue["page"]["items"].as_array().unwrap().len(),
            (expected as usize).min(48)
        );
        let recommendations = app.recommendations(&actor, RecommendationInput::default())?;
        if age != AgeGroup::Adult {
            let home = format!("{:?}", app.player_home(&actor)?);
            let search = format!(
                "{:?}",
                app.player_search(&actor, "Restricted", LibraryBrowsePage::default())?
            );
            assert!(!home.contains("A Restricted"));
            assert!(!home.contains("E Unrated"));
            assert!(!search.contains("A Restricted"));
            assert!(
                recommendations
                    .items
                    .iter()
                    .all(|i| !i.title.starts_with("A Restricted")
                        && !i.title.starts_with("E Unrated"))
            );
            assert!(app.movie(&actor, ids[0].parse()?)?.is_none());
            assert!(app.file_media_source(&actor, &ids[0]).is_err());
            assert!(app.download_media_source(&actor, &ids[0]).is_err());
            assert!(
                app.playback_media_source(&actor, sources[0].parse()?)
                    .is_err()
            );
            assert!(
                app.user_item_data(&actor, &format!("movie:{}", ids[0]))
                    .is_err()
            );
            assert!(app.library_item_primary_artwork(&actor, &ids[0]).is_err());
        }
        assert!(app.movie(&actor, ids[50].parse()?)?.is_some());
        assert!(app.file_media_source(&actor, &ids[50])?.is_some());
    }
    // Episodes inherit their series certification, including direct episode URLs.
    let series = uuid::Uuid::now_v7().to_string();
    let season = uuid::Uuid::now_v7().to_string();
    let episode = uuid::Uuid::now_v7().to_string();
    let source = uuid::Uuid::now_v7().to_string();
    let key = format!("{:064x}", 900);
    let art = dir.path().join("artwork").join(&key);
    std::fs::create_dir_all(&art)?;
    std::fs::write(art.join("presentation.json"), br#"{"officialRating":"15"}"#)?;
    sqlx::query("INSERT INTO series(series_id,library_root_id,title,poster_url,metadata_complete,created_at_ms,updated_at_ms) VALUES (?,?,'Restricted Series',?,1,1,1)")
        .bind(&series).bind(root.id.to_string()).bind(format!("/artwork/cache/{key}/poster.webp")).execute(&pool).await?;
    sqlx::query("INSERT INTO seasons(season_id,series_id,season_number,title,created_at_ms,updated_at_ms) VALUES (?,?,1,'Season 1',1,1)").bind(&season).bind(&series).execute(&pool).await?;
    sqlx::query("INSERT INTO episodes(episode_id,series_id,season_id,title,episode_number,metadata_complete,created_at_ms,updated_at_ms) VALUES (?,?,?,'Episode one',1,1,1,1)").bind(&episode).bind(&series).bind(&season).execute(&pool).await?;
    sqlx::query("INSERT INTO media_sources(media_source_id,library_root_id,owner_kind,owner_id,absolute_path,relative_path,display_name,file_size_bytes,modified_at_ms,availability_status,probe_status,audio_tracks_json,subtitle_tracks_json,created_at_ms,updated_at_ms,last_seen_at_ms) VALUES (?,?,'episode',?,?,'episode.mp4','Episode one',1,0,'available','ready','[]','[]',0,0,0)").bind(&source).bind(root.id.to_string()).bind(&episode).bind(media.join("episode.mp4").display().to_string()).execute(&pool).await?;
    for (age, allowed) in [
        (AgeGroup::Kid, false),
        (AgeGroup::YoungerTeen, false),
        (AgeGroup::OlderTeen, true),
    ] {
        app.set_account_profile_with_action(&action, &admin, user.id, age, PinChange::Keep)?;
        assert_eq!(
            app.series_detail(&actor, series.parse()?)?.is_some(),
            allowed
        );
        assert_eq!(
            app.player_playable(&actor, &format!("episode:{episode}"))?
                .is_some(),
            allowed
        );
        assert_eq!(app.file_media_source(&actor, &episode).is_ok(), allowed);
        assert_eq!(
            app.playback_media_source(&actor, source.parse()?).is_ok(),
            allowed
        );
    }
    // Fresh presentation ratings override a stale recommendation index immediately.
    app.set_account_profile_with_action(&action, &admin, user.id, AgeGroup::Kid, PinChange::Keep)?;
    let key = format!("{:064x}", 50);
    std::fs::write(
        dir.path()
            .join("artwork")
            .join(key)
            .join("presentation.json"),
        br#"{"officialRating":"18"}"#,
    )?;
    assert!(
        app.recommendations(&actor, RecommendationInput::default())?
            .items
            .iter()
            .all(|i| i.item_ref != format!("movie:{}", ids[50]))
    );
    assert!(app.movie(&actor, ids[50].parse()?)?.is_none());
    Ok(())
}
