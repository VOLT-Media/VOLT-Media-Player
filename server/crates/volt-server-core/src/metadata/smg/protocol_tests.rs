use super::*;
use aws_lc_rs::signature::UnparsedPublicKey;
use aws_lc_rs::unstable::signature::ML_DSA_65;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};

struct WireRequest {
    path: String,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

fn receive(listener: &TcpListener) -> Result<(TcpStream, WireRequest)> {
    let deadline = Instant::now() + Duration::from_secs(20);
    let stream = loop {
        match listener.accept() {
            Ok((stream, _)) => break stream,
            Err(error)
                if error.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < deadline =>
            {
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(error) => return Err(error.into()),
        }
    };
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut reader = BufReader::new(stream);
    let mut first = String::new();
    reader.read_line(&mut first)?;
    let mut headers = HashMap::new();
    loop {
        let mut line = String::new();
        reader.read_line(&mut line)?;
        if line == "\r\n" || line.is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            headers.insert(name.to_ascii_lowercase(), value.trim().to_string());
        }
    }
    let length: usize = headers
        .get("content-length")
        .context("content length")?
        .parse()?;
    let mut body = vec![0; length];
    reader.read_exact(&mut body)?;
    let path = first
        .split_whitespace()
        .nth(1)
        .context("HTTP path")?
        .to_string();
    Ok((
        reader.into_inner(),
        WireRequest {
            path,
            headers,
            body,
        },
    ))
}

fn reply(mut stream: TcpStream, status: &str, value: Value, extra_headers: &str) -> Result<()> {
    let body = serde_json::to_vec(&value)?;
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n{extra_headers}\r\n",
        body.len()
    )?;
    stream.write_all(&body)?;
    Ok(())
}

#[test]
fn enrollment_and_restart_send_verified_v2_requests_without_reregistering() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let mut config = AppConfig::default();
    config.database_path = temp.path().join("volt.sqlite3");
    config.search_data_dir = temp.path().join("search");
    config.smg_base_url = None;
    let app = crate::App::new(config.clone())?;
    let store = app.datastore().smg_enrollment_store();
    let instance = store.ensure_instance_id()?;
    let expected_instance = instance.clone();
    let listener = TcpListener::bind("127.0.0.1:0")?;
    listener.set_nonblocking(true)?;
    let endpoint = format!("http://{}", listener.local_addr()?);
    config.smg_base_url = Some(endpoint);
    let secret = "synthetic-local-test-secret";

    let server = std::thread::Builder::new().stack_size(16 * 1024 * 1024).spawn(move || -> Result<()> {
        let (stream, request) = receive(&listener)?;
        assert_eq!(request.path, "/api/register-challenge");
        let challenge_request: Value = serde_json::from_slice(&request.body)?;
        assert_eq!(challenge_request["instance_id"], expected_instance);
        assert_eq!(challenge_request["client_family"], CLIENT_FAMILY);
        assert_eq!(challenge_request["version"], env!("CARGO_PKG_VERSION"));
        assert!(challenge_request.get("registration_secret").is_none());
        reply(stream, "200 OK", json!({
            "challenge_id": "test-challenge", "challenge_type": "bootstrap",
            "instance_id": expected_instance, "client_family": CLIENT_FAMILY,
            "nonce": "AP8Q", "expires_at": (chrono::Utc::now() + chrono::Duration::minutes(5)).to_rfc3339(),
            "enrollment_generation": 1,
        }), "")?;
        let (stream, request) = receive(&listener)?;
        assert_eq!(request.path, "/api/register-key");
        let registered: Value = serde_json::from_slice(&request.body)?;
        let public_b64 = registered["public_key"].as_str().context("public key")?;
        let public = STANDARD.decode(public_b64)?;
        let key_id = auth::hex_digest(&public);
        assert_eq!(registered["key_id"], key_id);
        assert_eq!(registered["instance_id"], expected_instance);
        assert_eq!(registered["client_family"], CLIENT_FAMILY);
        assert!(registered.get("csr").is_none());
        assert!(registered.get("registration_secret").is_none());
        let proof = format!("smg-pq-bootstrap-v1\ntest-challenge\n00ff10\nvolt-stable\n{expected_instance}\n{key_id}\n{public_b64}");
        UnparsedPublicKey::new(&ML_DSA_65, &public)
            .verify(proof.as_bytes(), &STANDARD.decode(registered["proof_signature"].as_str().context("proof")?)?)
            .map_err(|_| anyhow!("bootstrap proof did not verify"))?;
        assert_eq!(registered["bootstrap_mac"], bootstrap_mac(secret, proof.as_bytes()));
        reply(stream, "200 OK", json!({"status":"registered", "key_id":key_id,
            "instance_id":expected_instance, "client_family":CLIENT_FAMILY, "enrollment_generation":1}), "")?;
        let mut previous_nonce = String::new();
        for _ in 0..2 {
            let (stream, request) = receive(&listener)?;
            assert_eq!(request.path, "/graphql");
            assert!(!request.headers.contains_key("x-volt-cert"));
            assert!(!request.headers.keys().any(|name| name.starts_with("x-scryer-")));
            assert_eq!(request.headers["x-volt-auth-version"], "pqsig-v2");
            assert_eq!(request.headers["x-volt-key-id"], key_id);
            let nonce = &request.headers["x-volt-nonce"];
            assert_ne!(nonce, &previous_nonce);
            previous_nonce = nonce.clone();
            let canonical = format!("POST\n{}\n/graphql\n{}\n{}\n{}",
                request.headers["host"], request.headers["x-volt-timestamp"], nonce, auth::hex_digest(&request.body));
            UnparsedPublicKey::new(&ML_DSA_65, &public)
                .verify(canonical.as_bytes(), &STANDARD.decode(&request.headers["x-volt-signature"])?)
                .map_err(|_| anyhow!("request signature did not verify"))?;
            reply(stream, "200 OK", json!({"data":{"verified":true}}), "")?;
        }
        Ok(())
    })?;

    let mut first =
        SmgMetadataProvider::from_config(&config, store.clone())?.context("provider")?;
    first.registration_secret = Some(secret.into());
    let result = first.post_graphql_value(&json!({"query":"query { verified }"}))?;
    assert_eq!(result["verified"], true);
    let enrolled = store
        .load_enrollment(&first.config.endpoint)?
        .context("persisted key")?;
    assert_eq!(enrolled.instance_id, instance);
    drop(first);
    let mut restarted =
        SmgMetadataProvider::from_config(&config, store.clone())?.context("restart")?;
    restarted.registration_secret = None;
    assert_eq!(
        restarted.post_graphql_value(&json!({"query":"query { verified }"}))?["verified"],
        true
    );
    server
        .join()
        .map_err(|_| anyhow!("mock gateway panicked"))??;

    // A failed replacement must leave the last enrolled key and identity intact.
    assert!(restarted.invalidate_enrollment()?);
    assert!(restarted.get_http_client().is_err());
    let retained = store
        .load_enrollment(&restarted.config.endpoint)?
        .context("retained key")?;
    assert_eq!(retained.instance_id, instance);
    assert_eq!(retained.key.key_id, enrolled.key.key_id);
    assert!(
        store
            .load_enrollment("https://another-instance.test/graphql")?
            .is_none()
    );
    Ok(())
}

#[test]
fn rate_limit_prevents_an_immediate_second_enrollment_attempt() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let mut config = AppConfig::default();
    config.database_path = temp.path().join("volt.sqlite3");
    config.search_data_dir = temp.path().join("search");
    config.smg_base_url = None;
    let app = crate::App::new(config.clone())?;
    let store = app.datastore().smg_enrollment_store();
    let listener = TcpListener::bind("127.0.0.1:0")?;
    listener.set_nonblocking(true)?;
    config.smg_base_url = Some(format!("http://{}", listener.local_addr()?));
    let server = std::thread::spawn(move || -> Result<()> {
        let (stream, _) = receive(&listener)?;
        reply(
            stream,
            "429 Too Many Requests",
            json!({"error":"rate_limited"}),
            "Retry-After: 120\r\n",
        )
    });
    let mut provider = SmgMetadataProvider::from_config(&config, store)?.context("provider")?;
    provider.registration_secret = Some("synthetic-secret".into());
    assert!(provider.get_http_client().is_err());
    assert!(
        provider
            .get_http_client()
            .err()
            .context("backoff")?
            .to_string()
            .contains("backoff")
    );
    match &*provider.state.read() {
        SmgClientAuthState::Failed {
            retry_after,
            attempts,
        } => {
            assert_eq!(*attempts, 1);
            assert!(retry_after.duration_since(Instant::now()) > Duration::from_secs(100));
        }
        _ => bail!("expected registration backoff"),
    }
    server
        .join()
        .map_err(|_| anyhow!("mock gateway panicked"))??;
    Ok(())
}

#[test]
fn series_details_use_the_gateways_string_identifier_contract() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let mut config = AppConfig::default();
    config.database_path = temp.path().join("volt.sqlite3");
    config.search_data_dir = temp.path().join("search");
    config.smg_base_url = None;
    let app = crate::App::new(config.clone())?;
    let listener = TcpListener::bind("127.0.0.1:0")?;
    listener.set_nonblocking(true)?;
    config.smg_base_url = Some(format!("http://{}", listener.local_addr()?));
    let server = std::thread::spawn(move || -> Result<()> {
        let (stream, request) = receive(&listener)?;
        let payload: Value = serde_json::from_slice(&request.body)?;
        let query = payload["query"].as_str().context("query")?;
        assert!(query.contains(r#"series(id: "273181","#), "SMG's series id is String!, not Int");
        reply(stream, "200 OK", json!({"data":{"s0":{"series":{
            "tvdb_id":273181,"name":"Better Call Saul","sort_name":"Better Call Saul",
            "status":"Ended","year":2015,"first_aired":"2015-02-08","overview":"A lawyer's story",
            "network":"AMC","runtime_minutes":47,"poster_url":"","artworks":[],
            "country":"USA","tagged_aliases":[],"episodes":[]
        }}}}), "")
    });
    let provider = SmgMetadataProvider::from_config(&config, app.datastore().smg_enrollment_store())?
        .context("provider")?;
    *provider.state.write() = SmgClientAuthState::Enrolled { auth: PqKey::generate()? };
    let (details, requests) = provider.fetch_series_details(&[273181])?;
    assert_eq!(requests, 1);
    assert_eq!(details[&273181].name, "Better Call Saul");
    server.join().map_err(|_| anyhow!("mock gateway panicked"))??;
    Ok(())
}

#[test]
fn provider_status_reports_unconfigured_missing_secret_and_enrolled_states() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let mut config = AppConfig::default();
    config.database_path = temp.path().join("volt.sqlite3");
    config.search_data_dir = temp.path().join("search");
    config.smg_base_url = None;
    let app = crate::App::new(config.clone())?;
    let store = app.datastore().smg_enrollment_store();

    let status = provider_status_with(&config, &store, true)?;
    assert_eq!(status.state, MetadataProviderState::Unconfigured);
    assert!(status.message.contains("local titles and video thumbnails"));
    assert!(!status.state.is_healthy());
    assert!(status.message.contains("VOLT_SMG_BASE_URL"));

    // Base URL set, never enrolled, build without a secret: the request fails and the
    // reason is persisted (without any secret) for operators.
    config.smg_base_url = Some("http://127.0.0.1:9".into());
    let mut provider =
        SmgMetadataProvider::from_config(&config, store.clone())?.context("provider")?;
    provider.registration_secret = None;
    let error = provider.get_http_client().err().context("missing secret")?;
    assert!(error.to_string().contains("not embedded"));
    let status = provider_status_with(&config, &store, false)?;
    assert_eq!(status.state, MetadataProviderState::RegistrationSecretMissing);
    assert!(!status.enrolled);
    assert_eq!(
        status.last_registration_error_code.as_deref(),
        Some(REGISTRATION_SECRET_MISSING_CODE)
    );
    assert!(status.message.contains("VOLT_SMG_REGISTRATION_SECRET"));
    // A later build that embeds a secret is not reported as a failed enrollment.
    assert_eq!(
        provider_status_with(&config, &store, true)?.state,
        MetadataProviderState::NotEnrolled
    );

    let endpoint = normalize_graphql_endpoint(config.smg_base_url.as_deref().context("url")?);
    store.save_enrollment(&SmgEnrollmentState {
        instance_id: store.ensure_instance_id()?,
        endpoint,
        client_family: CLIENT_FAMILY.into(),
        enrollment_generation: 1,
        key: PqKey::generate()?,
    })?;
    let status = provider_status_with(&config, &store, false)?;
    assert_eq!(status.state, MetadataProviderState::Enrolled);
    assert!(status.enrolled && status.state.is_healthy());
    assert!(status.last_registration_error_code.is_none());
    Ok(())
}
