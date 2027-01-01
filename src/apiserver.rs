// apiserver.rs

//! Web page and REST API.

use std::sync::atomic::Ordering::Relaxed;

use anyhow::Context;
use axum::{
    Json, Router,
    body::{Body, Bytes, to_bytes},
    extract::{Query, Request, State},
    http::{HeaderMap, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use esp_idf_sys as sys;
use http_body_util::BodyExt;
use hyper::server::conn::http1;
use hyper_util::{
    rt::{TokioIo, TokioTimer},
    service::TowerToHyperService,
};
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};
use tokio::{net::TcpListener, sync::Semaphore, time::timeout};

use crate::*;

const JSON_BODY_LIMIT: usize = 8 * 1024;
const MAX_FIRMWARE_URL_BYTES: usize = 512;
const MAX_CA_PEM_BYTES: usize = 4096;
const MAX_CONNECTIONS: usize = 4;
const HEADER_TIMEOUT: Duration = Duration::from_secs(10);
const BODY_TIMEOUT: Duration = Duration::from_secs(20);
/// Long enough for a firmware upload.
const CONNECTION_TIMEOUT: Duration = Duration::from_secs(240);
const REBOOT_DELAY: Duration = Duration::from_secs(2);
/// New firmware has to bring up the network and this server in this time.
const CONFIRM_TIMEOUT: Duration = Duration::from_secs(90);
static CONNECTIONS: Semaphore = Semaphore::const_new(MAX_CONNECTIONS);

type SharedState = Arc<Pin<Box<MyState>>>;
type Reply = Result<Response, ApiError>;

struct ApiError(StatusCode, String);

impl ApiError {
    fn invalid(error: impl fmt::Display) -> Self {
        Self(StatusCode::UNPROCESSABLE_ENTITY, format!("{error:#}"))
    }
}

impl From<anyhow::Error> for ApiError {
    fn from(error: anyhow::Error) -> Self {
        error!("HTTP handler failed: {error:#}");
        Self(StatusCode::INTERNAL_SERVER_ERROR, "Internal server error".into())
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, no_store(json!({ "error": self.1 }))).into_response()
    }
}

fn no_store(value: Value) -> impl IntoResponse {
    ([(header::CACHE_CONTROL, "no-store")], Json(value))
}

fn ok(value: Value) -> Reply {
    Ok(no_store(value).into_response())
}

macro_rules! asset {
    ($name:literal, $content_type:literal) => {
        get(|| async {
            (
                [
                    (header::CONTENT_TYPE, $content_type),
                    (header::CONTENT_ENCODING, "gzip"),
                    (header::CACHE_CONTROL, "no-cache"),
                    (
                        header::CONTENT_SECURITY_POLICY,
                        "default-src 'self'; frame-ancestors 'none'; base-uri 'none'",
                    ),
                ],
                Bytes::from_static(include_bytes!(concat!(env!("OUT_DIR"), "/", $name, ".gz"))),
            )
        })
    };
}

pub async fn run_api_server(state: SharedState) -> anyhow::Result<()> {
    let network_up = async {
        while !*state.wifi_up.read().await {
            sleep(Duration::from_millis(250)).await;
        }
    };
    if state.unconfirmed.load(Relaxed) {
        // Ending this task restarts the device, and the bootloader then returns to the previous firmware.
        Box::pin(timeout(CONFIRM_TIMEOUT, network_up))
            .await
            .context("The new firmware did not get a network connection")?;
    } else {
        network_up.await;
    }

    let app = Router::new()
        .route("/", asset!("index.html", "text/html; charset=utf-8"))
        .route("/settings", asset!("index.html", "text/html; charset=utf-8"))
        .route("/manage", asset!("index.html", "text/html; charset=utf-8"))
        .route("/logo.svg", asset!("logo.svg", "image/svg+xml"))
        // For browsers that ask for it without reading the page.
        .route("/favicon.ico", asset!("logo.svg", "image/svg+xml"))
        .route("/form.js", asset!("form.js", "text/javascript; charset=utf-8"))
        .route("/zones.js", asset!("zones.js", "text/javascript; charset=utf-8"))
        .route("/index.css", asset!("index.css", "text/css; charset=utf-8"))
        .route("/api/v1/status", get(status))
        .route("/api/v1/settings", get(settings).patch(change_settings))
        .route("/api/v1/settings/secrets", get(secrets))
        .route("/api/v1/message", post(message))
        .route("/api/v1/firmware", post(firmware))
        .route("/api/v1/firmware/url", post(firmware_from_url))
        .route("/api/v1/restart", post(restart))
        .route("/api/v1/factory-reset", post(factory_reset))
        .fallback(|| async { ApiError(StatusCode::NOT_FOUND, "No such resource".into()) })
        .method_not_allowed_fallback(|| async {
            ApiError(StatusCode::METHOD_NOT_ALLOWED, "This resource has other methods".into())
        })
        .layer(middleware::from_fn_with_state(state.clone(), during_update))
        .with_state(state.clone());

    let listener = TcpListener::bind((Ipv4Addr::UNSPECIFIED, state.config.port)).await?;
    info!("HTTP server listening on port {}", state.config.port);
    // This firmware can be replaced over the network, so it can stay.
    ota::confirm_running(&state);

    let mut http = http1::Builder::new();
    http.timer(TokioTimer::new())
        .header_read_timeout(HEADER_TIMEOUT)
        .max_buf_size(8192)
        .keep_alive(false);
    loop {
        let permit = CONNECTIONS.acquire().await?;
        let stream = match listener.accept().await {
            Ok((stream, _)) => stream,
            Err(error) => {
                warn!("HTTP accept failed: {error}");
                sleep(Duration::from_secs(1)).await;
                continue;
            }
        };
        let (http, app) = (http.clone(), app.clone());
        tokio::spawn(async move {
            let _permit = permit;
            let connection = http.serve_connection(TokioIo::new(stream), TowerToHyperService::new(app));
            let _ = Box::pin(timeout(CONNECTION_TIMEOUT, connection)).await;
        });
    }
}

/// An update needs the memory, and settings must not change under it.
async fn during_update(State(state): State<SharedState>, request: Request, next: Next) -> Response {
    let cnt = state.api_cnt.fetch_add(1, Relaxed);
    let path = request.uri().path();
    // An open web page polls the status, so only requests that may change something are logged by default.
    if request.method().is_safe() {
        debug!("#{cnt} {} {path}", request.method());
    } else {
        info!("#{cnt} {} {path}", request.method());
    }
    if state.updating.load(Relaxed) && path != "/api/v1/status" {
        return ApiError(StatusCode::SERVICE_UNAVAILABLE, "The firmware is being updated".into()).into_response();
    }
    Box::pin(next.run(request)).await
}

fn bearer_token(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(header::AUTHORIZATION)?
        .to_str()
        .ok()?
        .strip_prefix("Bearer ")
}

/// Without an admin token the API is open to the local network.
fn is_admin(state: &MyState, headers: &HeaderMap) -> bool {
    state
        .admin_token
        .as_ref()
        .is_none_or(|expected| bearer_token(headers).is_some_and(|token| token_hash(token) == *expected))
}

fn admin(state: &MyState, headers: &HeaderMap) -> Result<(), ApiError> {
    if is_admin(state, headers) {
        return Ok(());
    }
    let message = if bearer_token(headers).is_some() {
        "The admin token is not valid"
    } else {
        "The admin token is required"
    };
    Err(ApiError(StatusCode::UNAUTHORIZED, message.into()))
}

/// Another web site cannot make a browser send these content types without asking first, which this server never allows.
fn content_type(headers: &HeaderMap, expected: &str) -> Result<(), ApiError> {
    let matches = headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok()?.split(';').next())
        .is_some_and(|value| value.trim().eq_ignore_ascii_case(expected));
    if matches {
        Ok(())
    } else {
        Err(ApiError(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            format!("Send Content-Type: {expected}"),
        ))
    }
}

/// Every request that changes something passes through here or `firmware`.
async fn admin_json<T: DeserializeOwned>(state: &MyState, request: Request) -> Result<T, ApiError> {
    admin(state, request.headers())?;
    content_type(request.headers(), "application/json")?;
    match Box::pin(timeout(BODY_TIMEOUT, to_bytes(request.into_body(), JSON_BODY_LIMIT))).await {
        Ok(Ok(body)) => {
            serde_json::from_slice(&body).map_err(|error| ApiError::invalid(format!("Invalid JSON: {error}")))
        }
        Ok(Err(_)) => Err(ApiError(
            StatusCode::PAYLOAD_TOO_LARGE,
            "The request is too large or was interrupted".into(),
        )),
        Err(_) => Err(ApiError(
            StatusCode::REQUEST_TIMEOUT,
            "The request did not arrive in time".into(),
        )),
    }
}

fn restart_soon(state: SharedState) {
    tokio::spawn(async move {
        sleep(REBOOT_DELAY).await;
        *state.reset.write().await = true;
    });
}

async fn status(State(state): State<SharedState>, headers: HeaderMap) -> Reply {
    let now = utc_now().as_second();
    let mqtt_enabled = state.config.mqtt_enable && !state.ap_mode;
    let sensor_enabled = state.config.sensor_enable && !state.ap_mode;
    let received_at = *state.temp_t.read().await;
    let outdoor = *state.temp.read().await;
    let sensor = *state.meas.read().await;
    let outdoor = (mqtt_enabled
        && outdoor.is_finite()
        && outdoor > NO_TEMP
        && received_at > 0
        && now.saturating_sub(received_at) <= 3600)
        .then_some(outdoor);
    let sensor = (sensor_enabled && sensor.is_finite() && sensor > NO_TEMP).then_some(sensor);
    let updating = state.updating.load(Relaxed);
    let (free, lowest, largest) = unsafe {
        (
            sys::esp_get_free_heap_size(),
            sys::esp_get_minimum_free_heap_size(),
            sys::heap_caps_get_largest_free_block(sys::MALLOC_CAP_8BIT),
        )
    };
    ok(json!({
        "device": *state.myid.read().await,
        "firmware": FW_VERSION,
        "display": DISPLAY_BACKEND,
        "slot": state.ota_slot,
        "rollback": state.rollback,
        "updating": updating,
        "ota_progress": updating.then(|| json!({
            "written": state.ota_written.load(Relaxed),
            "total": state.ota_total.load(Relaxed),
        })),
        "uptime_s": state.boot_instant.elapsed().as_secs(),
        "utc": now,
        "utc_offset_s": clock_is_set().then(|| state.tz.offset_s(now)),
        "address": *state.ip_addr.read().await,
        "network_up": *state.wifi_up.read().await,
        "setup": state.ap_mode,
        "admin": is_admin(&state, &headers),
        "admin_token_set": state.admin_token.is_some(),
        "display_enabled": *state.display_enabled.read().await,
        "mqtt_enabled": mqtt_enabled,
        "sensor_enabled": sensor_enabled,
        "outdoor_temperature_c": outdoor,
        "sensor_temperature_c": sensor,
        "memory": { "free": free, "lowest_free": lowest, "largest_block": largest },
    }))
}

async fn settings(State(state): State<SharedState>, headers: HeaderMap) -> Reply {
    admin(&state, &headers)?;
    ok(state.config.public()?)
}

/// The web page asks for these only when the user wants to see a saved password.
async fn secrets(State(state): State<SharedState>, headers: HeaderMap) -> Reply {
    admin(&state, &headers)?;
    // Everyone on the network is an admin of an open clock, but should not get the WiFi password.
    if state.admin_token.is_none() {
        return Err(ApiError(
            StatusCode::FORBIDDEN,
            "Saved passwords can be shown only after an admin token has been set".into(),
        ));
    }
    ok(state.config.secrets()?)
}

async fn change_settings(State(state): State<SharedState>, request: Request) -> Reply {
    let mut changes: Map<String, Value> = Box::pin(admin_json(&state, request)).await?;
    let admin_token = match changes.remove("admin_token") {
        None => state.admin_token,
        Some(Value::String(token)) if token.is_empty() => None,
        Some(Value::String(token))
            if (8..=128).contains(&token.len()) && token.bytes().all(|b| b.is_ascii_graphic()) =>
        {
            Some(token_hash(&token))
        }
        Some(_) => {
            return Err(ApiError::invalid(
                "The admin token must have 8 to 128 printable ASCII characters without spaces",
            ));
        }
    };
    let config = state.config.changed(changes).map_err(ApiError::invalid)?;
    let settings = config.public()?;
    Stored { config, admin_token }
        .to_nvs(&mut *state.nvs.write().await)
        .map_err(ApiError::invalid)?;
    restart_soon(state);
    ok(json!({ "restarting": true, "settings": settings }))
}

async fn message(State(state): State<SharedState>, request: Request) -> Reply {
    let message: MyMessage = Box::pin(admin_json(&state, request)).await?;
    info!("Got msg: {}", message.msg);
    *state.msg.write().await = Some(message.msg);
    ok(json!({}))
}

#[derive(Deserialize)]
struct Force {
    #[serde(default)]
    force: bool,
}

/// Takes the image as the raw request body.
async fn firmware(State(state): State<SharedState>, Query(query): Query<Force>, request: Request) -> Reply {
    admin(&state, request.headers())?;
    content_type(request.headers(), "application/octet-stream")?;
    let size = request
        .headers()
        .get(header::CONTENT_LENGTH)
        .and_then(|size| size.to_str().ok()?.parse().ok());
    let (writer, outcome) = ota::upload(state, size, query.force).map_err(conflict)?;
    let mut body = request.into_body();
    loop {
        match Box::pin(timeout(BODY_TIMEOUT, body.frame())).await {
            Ok(Some(Ok(frame))) => {
                if let Ok(bytes) = frame.into_data()
                    // A copy, since each piece would keep the whole read buffer it is part of.
                    && writer.send(Some(Bytes::copy_from_slice(&bytes))).await.is_err()
                {
                    // Refused. The outcome says why, once the rest has been read: closing early would lose the reply.
                    Box::pin(discard(body)).await;
                    break;
                }
            }
            Ok(None) => {
                let _ = writer.send(None).await;
                break;
            }
            Ok(Some(Err(_))) | Err(_) => break,
        }
    }
    drop(writer);
    Box::pin(updated(outcome)).await
}

async fn discard(mut body: Body) {
    while let Ok(Some(Ok(_))) = Box::pin(timeout(BODY_TIMEOUT, body.frame())).await {}
}

async fn firmware_from_url(State(state): State<SharedState>, request: Request) -> Reply {
    let mut source: UpdateFirmware = Box::pin(admin_json(&state, request)).await?;
    source.url = source.url.trim().to_owned();
    source.ca_pem = source.ca_pem.trim().to_owned();
    let https = source.url.starts_with("https://");
    if !(https || source.url.starts_with("http://")) || source.url.len() > MAX_FIRMWARE_URL_BYTES {
        return Err(ApiError::invalid(
            "The firmware URL must start with http:// or https:// and have at most 512 characters",
        ));
    }
    if !source.ca_pem.is_empty() {
        if !https {
            return Err(ApiError::invalid("A CA certificate needs an https:// URL"));
        }
        if source.insecure {
            return Err(ApiError::invalid(
                "Give a CA certificate or skip the certificate check, not both",
            ));
        }
        if source.ca_pem.len() > MAX_CA_PEM_BYTES
            || !source.ca_pem.starts_with("-----BEGIN CERTIFICATE-----")
            || !source.ca_pem.ends_with("-----END CERTIFICATE-----")
        {
            return Err(ApiError::invalid(
                "The CA certificate must be in PEM format and have at most 4096 characters",
            ));
        }
    }
    let outcome = ota::download(state, source).map_err(conflict)?;
    Box::pin(updated(outcome)).await
}

fn conflict(error: anyhow::Error) -> ApiError {
    ApiError(StatusCode::CONFLICT, format!("{error:#}"))
}

async fn updated(outcome: ota::Outcome) -> Reply {
    let version = outcome
        .await
        .context("The update thread did not report a result")?
        .map_err(ApiError::invalid)?;
    ok(json!({ "restarting": true, "version": version }))
}

async fn restart(State(state): State<SharedState>, request: Request) -> Reply {
    let _: Map<String, Value> = Box::pin(admin_json(&state, request)).await?;
    restart_soon(state);
    ok(json!({ "restarting": true }))
}

async fn factory_reset(State(state): State<SharedState>, request: Request) -> Reply {
    let _: Map<String, Value> = Box::pin(admin_json(&state, request)).await?;
    Stored::factory_reset(&mut *state.nvs.write().await)?;
    restart_soon(state);
    ok(json!({ "restarting": true }))
}
// EOF
