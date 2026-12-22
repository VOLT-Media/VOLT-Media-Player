use anyhow::Result;
use std::{fs, sync::Arc};
use volt_server_core::{
    App, AppConfig,
    identity::model::{DeviceRegistration, SignInCommand},
    library::commands::{AddLibraryRoot, UpdateLibraryRootCollectionType},
};

/// Games libraries were removed with the emulator. A server that already has
/// one must keep working: the library stays listed for the owner to change or
/// delete, its files are never scanned or touched, and players don't show it.
#[test]
fn existing_games_library_is_kept_but_never_scanned_or_shown() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let base = temp.path();
    let app = Arc::new(App::new(AppConfig {
        database_path: base.join("db.sqlite"),
        search_enabled: false,
        smg_base_url: None,
        search_data_dir: base.join("search"),
        playback_hls_root_dir: base.join("hls"),
        ..Default::default()
    })?);
    app.bootstrap_owner("owner", "Owner", "test-password")?;
    let token = app.sign_in(SignInCommand {
        username: "owner".into(),
        password: "test-password".into(),
        device: DeviceRegistration {
            client_device_id: "test".into(),
            name: "Test".into(),
            platform: "web".into(),
        },
        request_is_remote: false,
    })?;
    let actor = app.authenticate_access_token(&token.access_token, false)?;
    let root = base.join("Games");
    fs::create_dir_all(root.join("PlayStation"))?;
    // A disc image that the video scanner could otherwise pick up.
    fs::write(root.join("PlayStation").join("Racer.iso"), b"disc")?;
    fs::write(root.join("Quest.nes"), b"NES\x1a")?;
    let library = app.add_library_root(
        &actor,
        AddLibraryRoot {
            name: "Games".into(),
            path: root.to_string_lossy().into(),
            collection_type: Some("games".into()),
        },
    )?;

    let report = app.scan_library_root(&actor, library.id)?;
    assert_eq!(report.discovered_sources, 0);
    assert!(
        app.library_roots(&actor)?
            .iter()
            .any(|r| r.id == library.id && r.collection_type.as_deref() == Some("games"))
    );
    assert!(
        app.player_libraries(&actor)?
            .iter()
            .all(|l| l.id != library.id)
    );
    assert!(root.join("PlayStation").join("Racer.iso").is_file());
    assert!(root.join("Quest.nes").is_file());

    app.update_library_root_collection_type(
        &actor,
        UpdateLibraryRootCollectionType {
            root_id: library.id,
            collection_type: Some("other".into()),
        },
    )?;
    assert!(
        app.player_libraries(&actor)?
            .iter()
            .any(|l| l.id == library.id)
    );
    assert!(app.remove_library_root_by_id(&app.system_action_context(), &actor, library.id)?);
    assert!(
        app.library_roots(&actor)?
            .iter()
            .all(|r| r.id != library.id)
    );
    Ok(())
}
