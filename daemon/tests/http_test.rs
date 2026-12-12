//! In-process HTTP API and SSE tests (Task 8).
//!
//! No test binds a socket or starts the daemon, audio processes, or a real session.

// Production-only listener constants/functions are unused when this module is compiled in-process.
#![allow(dead_code)]

#[path = "../src/config.rs"]
mod config;
#[path = "../src/foreground.rs"]
mod foreground;
#[path = "../src/http/mod.rs"]
mod http;
#[path = "../src/state.rs"]
mod state;

#[path = "../src/visual.rs"]
mod visual;
#[path = "../src/viz.rs"]
mod viz;

use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{header, Request, StatusCode};
use axum::response::Response;
use axum::Router;
use config::Config;
use foreground::ForegroundCache;
use futures_util::StreamExt;
use http::{router, serve, HttpState, PinStore};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use state::{AppState, PlaybackState, SharedAppState, ThemeColors};
use syncspin_client::{ArtworkImage, ImageFormat};
use tokio::sync::mpsc::UnboundedReceiver;
use tower::ServiceExt;
use visual::{AudioVisual, SharedAudioVisual, VisualLevels};

const TEST_PIN: &str = "1234";

/// Two tests can start within the same nanosecond, and a shared directory would let one test's
/// cleanup delete the other's files mid-run ("failed to persist default config").
static TEMP_DIR_SEQUENCE: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock before Unix epoch")
            .as_nanos();
        let sequence = TEMP_DIR_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "takt-http-{label}-{}-{nanos}-{sequence}",
            std::process::id()
        ));
        fs::create_dir_all(&path).expect("create temp dir");
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct Fixture {
    router: Router,
    shared_state: SharedAppState,
    visual: SharedAudioVisual,
    viz: viz::SharedViz,
    output_delay: Arc<AtomicU64>,
    commands: UnboundedReceiver<String>,
    config_path: PathBuf,
    _temp_dir: TempDir,
}

fn fixture() -> Fixture {
    fixture_with_foreground(None)
}

fn fixture_with_foreground(foreground: Option<ForegroundCache>) -> Fixture {
    let temp_dir = TempDir::new("routes");
    let config_path = temp_dir.path().join("config.json");
    let config = Config::load(&config_path).expect("load test config");
    let shared_state = Arc::new(RwLock::new(AppState::new(&config)));
    {
        let mut state = shared_state.write().expect("state lock");
        state.state = PlaybackState::Playing;
        state.title = Some("Test Track".to_owned());
        state.artist = Some("Test Artist".to_owned());
        state.album = Some("Test Album".to_owned());
        state.progress_ms = Some(12_000);
        state.duration_ms = Some(300_000);
        state.playback_speed = Some(1000);
        state.metadata_revision = 3;
        state.volume = Some(42);
        state.muted = true;
    }
    let (command_sender, commands) = tokio::sync::mpsc::unbounded_channel();
    let visual: SharedAudioVisual = Arc::new(RwLock::new(AudioVisual::default()));
    let viz: viz::SharedViz = Arc::new(RwLock::new(viz::VizQueue::new(viz::CAPACITY)));
    let output_delay = Arc::new(AtomicU64::new(u64::from(config.output_delay_ms)));
    let mut http_state = HttpState::new(
        Arc::clone(&shared_state),
        &config_path,
        PinStore::new(TEST_PIN),
        command_sender,
    )
    .with_visual(Arc::clone(&visual))
    .with_viz(Arc::clone(&viz))
    .with_output_delay(Arc::clone(&output_delay));
    if let Some(foreground) = foreground {
        http_state = http_state.with_foreground(foreground);
    }

    Fixture {
        router: router(http_state),
        shared_state,
        visual,
        viz,
        output_delay,
        commands,
        config_path,
        _temp_dir: temp_dir,
    }
}

fn request(method: &str, uri: &str, body: Option<Value>) -> Request<Body> {
    let builder = Request::builder().method(method).uri(uri);
    match body {
        Some(body) => builder
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string())),
        None => builder.body(Body::empty()),
    }
    .expect("build request")
}

async fn send(router: &Router, request: Request<Body>) -> Response {
    router
        .clone()
        .oneshot(request)
        .await
        .expect("in-process HTTP response")
}

async fn json_body(response: Response) -> Value {
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("collect response body")
        .to_bytes();
    serde_json::from_slice(&bytes).expect("JSON response body")
}

#[tokio::test]
async fn ping_answers_with_a_png_for_the_channel_wrapper() {
    let fixture = fixture();

    let response = send(&fixture.router, request("GET", "/ping.png", None)).await;

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()["content-type"], "image/png");
    let body = response
        .into_body()
        .collect()
        .await
        .expect("collect ping body")
        .to_bytes();
    assert!(
        body.starts_with(&[0x89, b'P', b'N', b'G']),
        "the probe must be a real PNG"
    );
}

#[tokio::test]
async fn status_returns_playback_fields_from_shared_state() {
    let fixture = fixture();
    {
        let mut state = fixture.shared_state.write().expect("state lock");
        state.output_delay_ms = 130;
        state.artwork_revision = 2;
        state.color = Some(ThemeColors {
            primary: Some([1, 2, 3]),
            ..Default::default()
        });
    }

    let response = send(&fixture.router, request("GET", "/api/status", None)).await;

    assert_eq!(response.status(), StatusCode::OK);
    let body = json_body(response).await;
    assert_eq!(body["state"], "playing");
    assert_eq!(body["title"], "Test Track");
    assert_eq!(body["artist"], "Test Artist");
    assert_eq!(body["album"], "Test Album");
    assert_eq!(body["progress_ms"], 12_000);
    assert_eq!(body["duration_ms"], 300_000);
    assert_eq!(body["playback_speed"], 1000);
    assert_eq!(body["metadata_revision"], 3);
    assert_eq!(body["volume"], 42);
    assert_eq!(body["muted"], true);
    assert_eq!(body["output_delay_ms"], 130);
    assert_eq!(body["artwork_revision"], 2);
    assert_eq!(body["color"]["primary"], json!([1, 2, 3]));
    assert!(
        body.get("artwork").is_none(),
        "image bytes never enter the status JSON"
    );
    assert!(body.get("server").is_some());
    assert!(body.get("player_name").is_some());
    assert!(body.get("pin").is_none());
    assert!(body.get("client_id").is_none());
}

#[tokio::test]
async fn artwork_is_not_found_until_one_arrives() {
    let fixture = fixture();
    let response = send(&fixture.router, request("GET", "/api/artwork", None)).await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    assert_eq!(response.headers()[header::CONTENT_TYPE], "application/json");
    assert_eq!(json_body(response).await, json!({"error": "no artwork"}));
}

#[tokio::test]
async fn artwork_is_served_with_its_type_revision_and_no_store() {
    let fixture = fixture();
    let bytes = vec![0xff, 0xd8, 0xff, 0xe0, 0x01];
    {
        let mut state = fixture.shared_state.write().expect("state lock");
        state.artwork = Some(Arc::new(ArtworkImage {
            format: ImageFormat::Jpeg,
            data: bytes.clone(),
        }));
        state.artwork_revision = 7;
    }

    let response = send(&fixture.router, request("GET", "/api/artwork", None)).await;

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CONTENT_TYPE], "image/jpeg");
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(response.headers()[header::ETAG], "\"7\"");
    let body = response
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes();
    assert_eq!(body.as_ref(), bytes.as_slice());
}

#[tokio::test]
async fn the_artist_image_is_its_own_endpoint_with_its_own_revision() {
    let fixture = fixture();
    let response = send(&fixture.router, request("GET", "/api/artwork/artist", None)).await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    {
        let mut state = fixture.shared_state.write().expect("state lock");
        state.artwork = Some(Arc::new(ArtworkImage {
            format: ImageFormat::Jpeg,
            data: vec![1],
        }));
        state.artwork_revision = 7;
        state.artist_artwork = Some(Arc::new(ArtworkImage {
            format: ImageFormat::Jpeg,
            data: vec![0xff, 0xd8, 0x0b],
        }));
        state.artist_artwork_revision = 3;
    }
    let response = send(&fixture.router, request("GET", "/api/artwork/artist", None)).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CONTENT_TYPE], "image/jpeg");
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(response.headers()[header::ETAG], "\"3\"");
    let body = response
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes();
    assert_eq!(body.as_ref(), [0xff, 0xd8, 0x0b]);

    let album = send(&fixture.router, request("GET", "/api/artwork", None)).await;
    assert_eq!(album.headers()[header::ETAG], "\"7\"");

    let status = json_body(send(&fixture.router, request("GET", "/api/status", None)).await).await;
    assert_eq!(status["artist_artwork_revision"], 3);
    assert!(
        status.get("artist_artwork").is_none(),
        "no image bytes in the status"
    );
}

#[tokio::test]
async fn artwork_content_type_follows_the_format() {
    let fixture = fixture();
    {
        let mut state = fixture.shared_state.write().expect("state lock");
        state.artwork = Some(Arc::new(ArtworkImage {
            format: ImageFormat::Png,
            data: vec![0x89, b'P', b'N', b'G'],
        }));
        state.artwork_revision = 1;
    }

    let response = send(&fixture.router, request("GET", "/api/artwork", None)).await;

    assert_eq!(response.headers()[header::CONTENT_TYPE], "image/png");
}

#[tokio::test]
async fn a_replacement_is_visible_with_its_new_revision() {
    let fixture = fixture();
    let first = vec![0xff, 0xd8, 0x01];
    let second = vec![0xff, 0xd8, 0x02];
    {
        let mut state = fixture.shared_state.write().expect("state lock");
        state.artwork = Some(Arc::new(ArtworkImage {
            format: ImageFormat::Jpeg,
            data: first.clone(),
        }));
        state.artwork_revision = 7;
    }
    let response = send(&fixture.router, request("GET", "/api/artwork", None)).await;
    assert_eq!(response.headers()[header::ETAG], "\"7\"");
    let body = response
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes();
    assert_eq!(body.as_ref(), first.as_slice());

    {
        let mut state = fixture.shared_state.write().expect("state lock");
        state.artwork = Some(Arc::new(ArtworkImage {
            format: ImageFormat::Jpeg,
            data: second.clone(),
        }));
        state.artwork_revision = 8;
    }
    let response = send(&fixture.router, request("GET", "/api/artwork", None)).await;
    assert_eq!(response.headers()[header::ETAG], "\"8\"");
    let body = response
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes();
    assert_eq!(body.as_ref(), second.as_slice());
}

#[tokio::test]
async fn transport_without_pin_is_forbidden_and_dispatches_nothing() {
    let mut fixture = fixture();

    let response = send(
        &fixture.router,
        request("POST", "/api/transport", Some(json!({"cmd": "play"}))),
    )
    .await;

    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert!(fixture.commands.try_recv().is_err());
}

#[tokio::test]
async fn sixth_pin_attempt_is_rate_limited_even_when_pin_is_correct() {
    let mut fixture = fixture();

    for _ in 0..5 {
        let response = send(
            &fixture.router,
            request(
                "POST",
                "/api/transport",
                Some(json!({"pin": "0000", "cmd": "play"})),
            ),
        )
        .await;
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
    }

    let response = send(
        &fixture.router,
        request(
            "POST",
            "/api/transport",
            Some(json!({"pin": TEST_PIN, "cmd": "play"})),
        ),
    )
    .await;

    assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
    assert!(fixture.commands.try_recv().is_err());
}

#[tokio::test]
async fn unknown_command_with_valid_pin_is_bad_request() {
    let mut fixture = fixture();

    let response = send(
        &fixture.router,
        request(
            "POST",
            "/api/transport",
            Some(json!({"pin": TEST_PIN, "cmd": "rewind"})),
        ),
    )
    .await;

    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert!(fixture.commands.try_recv().is_err());
}

#[tokio::test]
async fn repeated_valid_commands_never_exhaust_the_pin_limiter() {
    let mut fixture = fixture();

    // The remote sends the PIN with every command, and holding a seek key is a dozen calls in a
    // couple of seconds: successful calls must not count against the guessing limit.
    for _ in 0..20 {
        let response = send(
            &fixture.router,
            request(
                "POST",
                "/api/transport",
                Some(json!({"pin": TEST_PIN, "cmd": "next"})),
            ),
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
    }
    for _ in 0..20 {
        assert_eq!(fixture.commands.recv().await.as_deref(), Some("next"));
    }
}

#[tokio::test]
async fn wrong_pins_still_hit_the_guessing_limit() {
    let fixture = fixture();

    for attempt in 0..5 {
        let response = send(
            &fixture.router,
            request(
                "POST",
                "/api/transport",
                Some(json!({"pin": "0000", "cmd": "next"})),
            ),
        )
        .await;
        assert_eq!(
            response.status(),
            StatusCode::FORBIDDEN,
            "attempt {attempt}"
        );
    }
    let blocked = send(
        &fixture.router,
        request(
            "POST",
            "/api/transport",
            Some(json!({"pin": "0000", "cmd": "next"})),
        ),
    )
    .await;
    assert_eq!(blocked.status(), StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test]
async fn valid_play_and_prev_dispatch_play_and_previous() {
    let mut fixture = fixture();

    for command in ["play", "prev"] {
        let response = send(
            &fixture.router,
            request(
                "POST",
                "/api/transport",
                Some(json!({"pin": TEST_PIN, "cmd": command})),
            ),
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
    }

    assert_eq!(fixture.commands.recv().await.as_deref(), Some("play"));
    assert_eq!(fixture.commands.recv().await.as_deref(), Some("previous"));
}

#[tokio::test]
async fn foreground_reports_the_app_and_whether_it_is_a_departure() {
    for (app, leaving) in [
        ("com.github.acuntex.takt", false),
        ("com.webos.app.home", false),
        ("com.webos.app.launcher", false),
        ("com.webos.app.livetv", true),
        ("com.netflix.nic90", true),
        ("", false),
    ] {
        let fixture = fixture_with_foreground(Some(ForegroundCache::with_ttl(
            move || Ok(Some(app.to_owned())),
            Duration::from_secs(60),
        )));

        let response = send(&fixture.router, request("GET", "/api/foreground", None)).await;

        assert_eq!(response.status(), StatusCode::OK, "app {app:?}");
        let body = json_body(response).await;
        assert_eq!(body["app_id"], app);
        assert_eq!(body["leaving"], leaving, "app {app:?}");
    }
}

#[tokio::test]
async fn foreground_query_failure_is_unavailable() {
    let fixture = fixture_with_foreground(Some(ForegroundCache::with_ttl(
        || -> anyhow::Result<Option<String>> { anyhow::bail!("luna is gone") },
        Duration::from_secs(60),
    )));

    let response = send(&fixture.router, request("GET", "/api/foreground", None)).await;

    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let body = json_body(response).await;
    assert!(
        body.get("app_id").is_none(),
        "a failed query has no app id: {body}"
    );
}

#[tokio::test]
async fn foreground_without_luna_is_unavailable() {
    let fixture = fixture();

    let response = send(&fixture.router, request("GET", "/api/foreground", None)).await;

    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
}

#[tokio::test]
async fn foreground_answers_are_cached_within_the_ttl() {
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&calls);
    let fixture = fixture_with_foreground(Some(ForegroundCache::with_ttl(
        move || {
            counter.fetch_add(1, Ordering::SeqCst);
            Ok(Some("com.webos.app.home".to_owned()))
        },
        Duration::from_secs(60),
    )));

    for _ in 0..2 {
        let response = send(&fixture.router, request("GET", "/api/foreground", None)).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(json_body(response).await["app_id"], "com.webos.app.home");
    }
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn malformed_transport_json_is_bad_request() {
    let fixture = fixture();
    let malformed = Request::builder()
        .method("POST")
        .uri("/api/transport")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(r#"{"pin":"1234","cmd":"#))
        .expect("build malformed request");

    let response = send(&fixture.router, malformed).await;

    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn closed_command_receiver_returns_service_unavailable() {
    let fixture = fixture();
    drop(fixture.commands);

    let response = send(
        &fixture.router,
        request(
            "POST",
            "/api/transport",
            Some(json!({"pin": TEST_PIN, "cmd": "play"})),
        ),
    )
    .await;

    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
}

#[tokio::test]
async fn config_missing_pin_is_forbidden_before_other_field_validation() {
    let fixture = fixture();

    let response = send(
        &fixture.router,
        request("POST", "/api/config", Some(json!({}))),
    )
    .await;

    assert_eq!(response.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn config_requires_pin_persists_updates_and_hides_secrets() {
    let fixture = fixture();
    let original = Config::load(&fixture.config_path).expect("load original config");
    let update = json!({
        "server": "music.example:8927",
        "player_name": "Living Room TV"
    });

    let forbidden = send(
        &fixture.router,
        request("POST", "/api/config", Some(update.clone())),
    )
    .await;
    assert_eq!(forbidden.status(), StatusCode::FORBIDDEN);
    let unchanged = Config::load(&fixture.config_path).expect("reload unchanged config");
    assert_eq!(unchanged, original);

    let response = send(
        &fixture.router,
        request(
            "POST",
            "/api/config",
            Some(json!({
                "pin": TEST_PIN,
                "server": "music.example:8927",
                "player_name": "Living Room TV"
            })),
        ),
    )
    .await;

    assert_eq!(response.status(), StatusCode::OK);
    let body = json_body(response).await;
    assert_eq!(body["server"], "music.example:8927");
    assert_eq!(body["player_name"], "Living Room TV");
    assert_eq!(body["restart_required"], true);
    assert!(body.get("pin").is_none());
    assert!(body.get("client_id").is_none());
    assert_eq!(
        body.to_string().find(&original.client_id),
        None,
        "response leaked client_id"
    );

    let persisted = Config::load(&fixture.config_path).expect("reload updated config");
    assert_eq!(persisted.server, "music.example:8927");
    assert_eq!(persisted.player_name, "Living Room TV");
    assert_eq!(persisted.client_id, original.client_id);
    let state = fixture.shared_state.read().expect("state lock");
    assert_eq!(state.server, "music.example:8927");
    assert_eq!(state.player_name, "Living Room TV");
}

#[tokio::test]
async fn output_delay_update_is_pin_gated_persists_and_applies_live() {
    let fixture = fixture();

    let forbidden = send(
        &fixture.router,
        request(
            "POST",
            "/api/config",
            Some(json!({"pin": "0000", "output_delay_ms": 120})),
        ),
    )
    .await;
    assert_eq!(forbidden.status(), StatusCode::FORBIDDEN);
    assert_eq!(fixture.output_delay.load(Ordering::Relaxed), 0);
    assert_eq!(
        Config::load(&fixture.config_path)
            .expect("load unchanged config")
            .output_delay_ms,
        0
    );

    let response = send(
        &fixture.router,
        request(
            "POST",
            "/api/config",
            Some(json!({"pin": TEST_PIN, "output_delay_ms": 120})),
        ),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let body = json_body(response).await;
    assert_eq!(body["output_delay_ms"], 120);
    assert_eq!(
        body["restart_required"], false,
        "a delay change needs no restart"
    );

    // The write applies to the live value the sink polls and to the persisted config at once;
    // a delay-only payload must not disturb the player name.
    assert_eq!(fixture.output_delay.load(Ordering::Relaxed), 120);
    let persisted = Config::load(&fixture.config_path).expect("load updated config");
    assert_eq!(persisted.output_delay_ms, 120);
    assert_eq!(persisted.player_name, "Takt");
    assert_eq!(
        fixture
            .shared_state
            .read()
            .expect("state lock")
            .output_delay_ms,
        120
    );

    let response = send(&fixture.router, request("GET", "/api/status", None)).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(json_body(response).await["output_delay_ms"], 120);

    // The API accepts the protocol's 0..=5000 and clamps beyond it; an empty payload is still a
    // bad request.
    for (requested, applied) in [(5_001_u64, 5_000_u64), (10_000, 5_000), (0, 0)] {
        let response = send(
            &fixture.router,
            request(
                "POST",
                "/api/config",
                Some(json!({"pin": TEST_PIN, "output_delay_ms": requested})),
            ),
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK, "requested {requested}");
        let body = json_body(response).await;
        assert_eq!(body["output_delay_ms"], applied, "requested {requested}");
        assert_eq!(
            fixture.output_delay.load(Ordering::Relaxed),
            applied,
            "requested {requested}"
        );
        assert_eq!(
            u64::from(
                Config::load(&fixture.config_path)
                    .expect("load clamped config")
                    .output_delay_ms
            ),
            applied,
            "requested {requested}"
        );
    }

    let response = send(
        &fixture.router,
        request("POST", "/api/config", Some(json!({"pin": TEST_PIN}))),
    )
    .await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn pin_is_available_only_to_loopback_clients() {
    let fixture = fixture();
    let loopback = Request::builder()
        .method("GET")
        .uri("/api/pin")
        .extension(ConnectInfo(
            "127.0.0.1:3927"
                .parse::<SocketAddr>()
                .expect("loopback address"),
        ))
        .body(Body::empty())
        .expect("build loopback request");

    let response = send(&fixture.router, loopback).await;

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(json_body(response).await, json!({"pin": TEST_PIN}));

    let remote = Request::builder()
        .method("GET")
        .uri("/api/pin")
        .extension(ConnectInfo(
            "192.0.2.10:3927"
                .parse::<SocketAddr>()
                .expect("remote address"),
        ))
        .body(Body::empty())
        .expect("build remote request");
    let response = send(&fixture.router, remote).await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn index_serves_embedded_html() {
    let fixture = fixture();

    let response = send(&fixture.router, request("GET", "/", None)).await;

    assert_eq!(response.status(), StatusCode::OK);
    assert!(response.headers()[header::CONTENT_TYPE]
        .to_str()
        .expect("HTML content type")
        .starts_with("text/html"));
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("collect HTML")
        .to_bytes();
    let html = String::from_utf8(bytes.to_vec()).expect("UTF-8 HTML");
    assert!(html.to_ascii_lowercase().contains("<!doctype html>"));
    assert!(html.contains("Takt"));
    assert!(html.contains("/app.js"));
    assert!(html.contains("/progress.js"));
    assert!(html.contains("/style.css"));
}

#[tokio::test]
async fn app_js_and_style_css_are_served_with_the_expected_content_types() {
    let fixture = fixture();

    let response = send(&fixture.router, request("GET", "/app.js", None)).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers()[header::CONTENT_TYPE],
        "application/javascript; charset=utf-8"
    );
    let body = response
        .into_body()
        .collect()
        .await
        .expect("collect app.js")
        .to_bytes();
    let app_js = String::from_utf8(body.to_vec()).expect("UTF-8 app.js");
    assert!(app_js.contains("XMLHttpRequest"));
    assert!(app_js.contains("SendspinProgress"));
    assert!(!app_js.contains("const "));
    assert!(!app_js.contains("=>"));

    let response = send(&fixture.router, request("GET", "/progress.js", None)).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers()[header::CONTENT_TYPE],
        "application/javascript; charset=utf-8"
    );
    let body = response
        .into_body()
        .collect()
        .await
        .expect("collect progress.js")
        .to_bytes();
    let progress_js = String::from_utf8(body.to_vec()).expect("UTF-8 progress.js");
    assert!(progress_js.contains("function update"));
    assert!(!progress_js.contains("const "));
    assert!(!progress_js.contains("=>"));

    let response = send(&fixture.router, request("GET", "/style.css", None)).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers()[header::CONTENT_TYPE],
        "text/css; charset=utf-8"
    );
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let body = response
        .into_body()
        .collect()
        .await
        .expect("collect style.css")
        .to_bytes();
    let style_css = String::from_utf8(body.to_vec()).expect("UTF-8 style.css");
    assert!(style_css.contains("body"));

    let response = send(&fixture.router, request("GET", "/fonts/anton.ttf", None)).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CONTENT_TYPE], "font/ttf");
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let body = response
        .into_body()
        .collect()
        .await
        .expect("collect the font")
        .to_bytes();
    assert_eq!(&body[0..4], b"\x00\x01\x00\x00");
    assert!(body.len() > 100_000);

    let response = send(&fixture.router, request("GET", "/visual.js", None)).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers()[header::CONTENT_TYPE],
        "application/javascript; charset=utf-8"
    );
    let body = response
        .into_body()
        .collect()
        .await
        .expect("collect visual.js")
        .to_bytes();
    let visual_js = String::from_utf8(body.to_vec()).expect("UTF-8 visual.js");
    assert!(visual_js.contains("SendspinVisual"));
}

#[tokio::test]
async fn events_is_sse_and_emits_a_status_event_immediately() {
    let fixture = fixture();
    {
        let mut state = fixture.shared_state.write().expect("state lock");
        state.artwork_revision = 2;
        state.color = Some(ThemeColors {
            primary: Some([1, 2, 3]),
            ..Default::default()
        });
    }

    let response = send(&fixture.router, request("GET", "/events", None)).await;

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers()[header::CONTENT_TYPE],
        "text/event-stream"
    );
    let mut body = response.into_body().into_data_stream();
    let frame = tokio::time::timeout(Duration::from_secs(2), body.next())
        .await
        .expect("first SSE frame timed out")
        .expect("SSE stream ended")
        .expect("SSE frame error");
    let event = String::from_utf8(frame.to_vec()).expect("UTF-8 SSE event");
    let data = event
        .lines()
        .find_map(|line| line.strip_prefix("data:"))
        .expect("SSE status data");
    let status: Value = serde_json::from_str(data.trim()).expect("SSE status JSON");
    assert_eq!(status["state"], "playing");
    assert_eq!(status["title"], "Test Track");
    assert_eq!(status["volume"], 42);
    assert_eq!(status["artwork_revision"], 2);
    assert_eq!(status["color"]["primary"], json!([1, 2, 3]));
    assert!(
        status.get("artwork").is_none(),
        "image bytes never enter the SSE status frame"
    );
}

#[tokio::test]
async fn events_emit_audio_levels_after_the_status_frame() {
    let fixture = fixture();
    fixture
        .visual
        .write()
        .expect("visual lock")
        .update(VisualLevels {
            level: 0.75,
            bass: 0.6,
            mid: 0.4,
            treble: 0.2,
        });

    let response = send(&fixture.router, request("GET", "/events", None)).await;
    assert_eq!(response.status(), StatusCode::OK);
    let mut body = response.into_body().into_data_stream();

    let first = tokio::time::timeout(Duration::from_secs(2), body.next())
        .await
        .expect("first SSE frame timed out")
        .expect("SSE stream ended")
        .expect("SSE frame error");
    let first = String::from_utf8(first.to_vec()).expect("UTF-8 first SSE frame");
    assert!(!first.contains("event: audio"), "{first}");

    let second = tokio::time::timeout(Duration::from_secs(2), body.next())
        .await
        .expect("audio SSE frame timed out")
        .expect("SSE stream ended")
        .expect("SSE frame error");
    let second = String::from_utf8(second.to_vec()).expect("UTF-8 audio SSE frame");
    assert!(second.contains("event: audio"), "{second}");
    let data = second
        .lines()
        .find_map(|line| line.strip_prefix("data:"))
        .expect("audio SSE data");
    let audio: Value = serde_json::from_str(data.trim()).expect("audio JSON");
    assert!((audio["level"].as_f64().expect("level") - 0.75).abs() < 0.01);
    assert!((audio["bass"].as_f64().expect("bass") - 0.6).abs() < 0.01);
    assert!((audio["mid"].as_f64().expect("mid") - 0.4).abs() < 0.01);
    assert!((audio["treble"].as_f64().expect("treble") - 0.2).abs() < 0.01);
}

#[tokio::test]
async fn events_carry_dated_beats_and_loudness_as_viz_events() {
    let fixture = fixture();
    {
        let now = std::time::Instant::now();
        let mut queue = fixture.viz.write().expect("viz lock");
        queue.set_stream(Some(viz::StreamInfo {
            beat: true,
            loudness: true,
            f_peak: true,
            peak: true,
            spectrum: 3,
            ..viz::StreamInfo::default()
        }));
        queue.ingest(
            now + Duration::from_millis(1500),
            viz::Data::Beat { downbeat: false },
        );
        queue.ingest(now + Duration::from_millis(1200), viz::Data::Loudness(4242));
        queue.ingest(
            now + Duration::from_millis(1300),
            viz::Data::FPeak { hz: 440, amp: 9000 },
        );
        queue.ingest(
            now + Duration::from_millis(1310),
            viz::Data::Spectrum(vec![1, 2, 3]),
        );
        queue.ingest(now + Duration::from_millis(1320), viz::Data::Peak(77));
    }

    let response = send(&fixture.router, request("GET", "/events", None)).await;
    let mut body = response.into_body().into_data_stream();
    let mut seen = String::new();
    let mut viz_frame = None;
    for _ in 0..4 {
        let frame = tokio::time::timeout(Duration::from_secs(2), body.next())
            .await
            .expect("SSE frame timed out")
            .expect("SSE stream ended")
            .expect("SSE frame error");
        let frame = String::from_utf8(frame.to_vec()).expect("UTF-8 SSE frame");
        seen.push_str(&frame);
        if frame.contains("event: viz") {
            viz_frame = Some(frame);
            break;
        }
    }
    let frame = viz_frame.unwrap_or_else(|| panic!("no viz event in {seen}"));
    let data = frame
        .lines()
        .find_map(|line| line.strip_prefix("data:"))
        .expect("viz SSE data");
    let value: Value = serde_json::from_str(data.trim()).expect("viz JSON");
    assert_eq!(value["stream"]["beat"], true);
    let in_ms = value["beats"][0]["in_ms"].as_i64().expect("beat in_ms");
    assert!((1000..=1500).contains(&in_ms), "{in_ms}");
    assert_eq!(value["loudness"][0]["level"], 4242);
    assert_eq!(value["f_peak"][0]["hz"], 440);
    assert_eq!(value["spectrum"][0]["bins"], serde_json::json!([1, 2, 3]));
    assert_eq!(value["peaks"][0]["strength"], 77);
    assert_eq!(value["stream"]["spectrum"], 3);

    // Nothing new: the stream goes on with the usual frames and no second viz event.
    let next = tokio::time::timeout(Duration::from_secs(2), body.next())
        .await
        .expect("SSE frame timed out")
        .expect("SSE stream ended")
        .expect("SSE frame error");
    assert!(!String::from_utf8_lossy(&next).contains("event: viz"));
}

#[cfg(unix)]
#[test]
fn generated_pin_is_four_digits_and_persisted_with_owner_only_permissions() {
    use std::os::unix::fs::PermissionsExt;

    let temp_dir = TempDir::new("pin");
    let path = temp_dir.path().join("takt.pin");

    let _pin = PinStore::generate(&path).expect("generate and persist PIN");

    let persisted = fs::read_to_string(&path).expect("read persisted PIN");
    assert_eq!(persisted.len(), 4);
    assert!(persisted.bytes().all(|byte| byte.is_ascii_digit()));
    assert_eq!(
        fs::metadata(&path)
            .expect("PIN metadata")
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
}

async fn post_transport(fixture: &Fixture, body: Value) -> Response {
    send(
        &fixture.router,
        request("POST", "/api/transport", Some(body)),
    )
    .await
}

#[tokio::test]
async fn pause_and_both_seeks_reach_the_playback_task_with_their_target() {
    let mut fixture = fixture();
    for body in [
        json!({"pin": TEST_PIN, "cmd": "pause"}),
        json!({"pin": TEST_PIN, "cmd": "next"}),
        json!({"pin": TEST_PIN, "cmd": "seek", "position_ms": 90_500}),
        json!({"pin": TEST_PIN, "cmd": "seek_relative", "offset_ms": -15_000}),
        json!({"pin": TEST_PIN, "cmd": "seek_relative", "offset_ms": 30_000}),
    ] {
        assert_eq!(
            post_transport(&fixture, body).await.status(),
            StatusCode::OK
        );
    }
    for expected in [
        "pause",
        "next",
        "seek:90500",
        "seek_rel:-15000",
        "seek_rel:30000",
    ] {
        let got = tokio::time::timeout(Duration::from_secs(2), fixture.commands.recv())
            .await
            .expect("the command reached the playback task");
        assert_eq!(got.as_deref(), Some(expected));
    }
}

#[tokio::test]
async fn a_seek_without_its_target_is_a_bad_request_and_sends_nothing() {
    let mut fixture = fixture();
    for body in [
        json!({"pin": TEST_PIN, "cmd": "seek"}),
        json!({"pin": TEST_PIN, "cmd": "seek", "offset_ms": 5}),
        json!({"pin": TEST_PIN, "cmd": "seek_relative"}),
        json!({"pin": TEST_PIN, "cmd": "seek_relative", "position_ms": 5}),
    ] {
        let response = post_transport(&fixture, body.clone()).await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{body}");
    }
    assert!(
        fixture.commands.try_recv().is_err(),
        "nothing was dispatched"
    );
}

#[tokio::test]
async fn only_a_server_or_a_name_change_asks_for_a_restart() {
    let fixture = fixture();
    for (body, restart) in [
        (json!({"server": "music.example:8927"}), true),
        (json!({"player_name": "Kitchen"}), true),
        (json!({"output_delay_ms": 120}), false),
        (
            json!({"server": "music.example:8927", "player_name": "Kitchen"}),
            true,
        ),
    ] {
        let mut body = body;
        body["pin"] = json!(TEST_PIN);
        let response = send(
            &fixture.router,
            request("POST", "/api/config", Some(body.clone())),
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK, "{body}");
        assert_eq!(
            json_body(response).await["restart_required"],
            restart,
            "{body}"
        );
    }
}

#[tokio::test]
async fn the_status_comes_again_every_twenty_ticks() {
    let fixture = fixture();
    let response = send(&fixture.router, request("GET", "/events", None)).await;
    let mut body = response.into_body().into_data_stream();
    let mut statuses = 0;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(4);
    while statuses < 2 {
        let frame = tokio::time::timeout_at(deadline, body.next())
            .await
            .expect("a second status frame within 4 s (20 ticks of 50 ms are 1 s)")
            .expect("SSE stream ended")
            .expect("SSE frame error");
        let frame = String::from_utf8(frame.to_vec()).expect("UTF-8 SSE frame");
        if frame.contains("\"state\"") {
            statuses += 1;
        }
    }
}

#[tokio::test]
async fn serve_answers_requests_on_the_listener_it_was_given() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let temp_dir = TempDir::new("serve");
    let config_path = temp_dir.path().join("config.json");
    let config = Config::load(&config_path).expect("load test config");
    let shared_state = Arc::new(RwLock::new(AppState::new(&config)));
    let (command_sender, _commands) = tokio::sync::mpsc::unbounded_channel();
    let state = HttpState::new(
        shared_state,
        &config_path,
        PinStore::new(TEST_PIN),
        command_sender,
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let address = listener.local_addr().expect("address");
    let server = tokio::spawn(serve(listener, state));

    let mut stream = tokio::net::TcpStream::connect(address)
        .await
        .expect("connect");
    stream
        .write_all(b"GET /api/status HTTP/1.1\r\nHost: test\r\nConnection: close\r\n\r\n")
        .await
        .expect("send");
    let mut reply = String::new();
    tokio::time::timeout(Duration::from_secs(5), stream.read_to_string(&mut reply))
        .await
        .expect("reply in time")
        .expect("read");
    assert!(reply.starts_with("HTTP/1.1 200"), "{reply}");
    assert!(reply.contains("\"state\""), "{reply}");
    assert!(!server.is_finished(), "the server keeps running");
    server.abort();
}

#[tokio::test]
async fn the_beat_reaction_is_pin_gated_validated_persisted_and_reported() {
    let fixture = fixture();
    let post = |body: serde_json::Value| request("POST", "/api/config", Some(body));

    let forbidden = send(
        &fixture.router,
        post(json!({"pin": "0000", "beat_reaction": "lively"})),
    )
    .await;
    assert_eq!(forbidden.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        Config::load(&fixture.config_path)
            .expect("load")
            .beat_reaction,
        config::BeatReaction::Subtle
    );

    let wrong = send(
        &fixture.router,
        post(json!({"pin": TEST_PIN, "beat_reaction": "loud"})),
    )
    .await;
    assert_eq!(wrong.status(), StatusCode::BAD_REQUEST);
    let number = send(
        &fixture.router,
        post(json!({"pin": TEST_PIN, "beat_reaction": 2})),
    )
    .await;
    assert_eq!(number.status(), StatusCode::BAD_REQUEST);
    let null = send(
        &fixture.router,
        post(json!({"pin": TEST_PIN, "output_delay_ms": 10, "beat_reaction": null})),
    )
    .await;
    assert_eq!(null.status(), StatusCode::BAD_REQUEST, "null is no value");
    assert_eq!(
        Config::load(&fixture.config_path)
            .expect("load")
            .output_delay_ms,
        0,
        "a rejected request writes nothing"
    );
    assert_eq!(
        Config::load(&fixture.config_path)
            .expect("load")
            .beat_reaction,
        config::BeatReaction::Subtle,
        "the rejected values left the reaction alone"
    );
    assert_eq!(
        fixture
            .shared_state
            .read()
            .expect("state lock")
            .beat_reaction,
        config::BeatReaction::Subtle
    );

    let response = send(
        &fixture.router,
        post(json!({"pin": TEST_PIN, "beat_reaction": "lively"})),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let body = json_body(response).await;
    assert_eq!(body["beat_reaction"], "lively");
    assert_eq!(body["restart_required"], false, "the reaction is live");
    let persisted = Config::load(&fixture.config_path).expect("load");
    assert_eq!(persisted.beat_reaction, config::BeatReaction::Lively);
    assert_eq!(persisted.player_name, "Takt", "only the reaction changed");
    assert_eq!(
        fixture
            .shared_state
            .read()
            .expect("state lock")
            .beat_reaction,
        config::BeatReaction::Lively
    );

    let status = send(&fixture.router, request("GET", "/api/status", None)).await;
    assert_eq!(json_body(status).await["beat_reaction"], "lively");

    // A payload without the field leaves it alone.
    let other = send(
        &fixture.router,
        post(json!({"pin": TEST_PIN, "output_delay_ms": 10})),
    )
    .await;
    assert_eq!(json_body(other).await["beat_reaction"], "lively");
}
