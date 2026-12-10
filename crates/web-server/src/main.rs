mod library;
mod qingyu;

use anyhow::{Context, Result, ensure};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Request, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::get,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use fdl_core::web_library::{QINGYU, QingYuCommand as Command, SNAPSHOT, Save, WRITE_HEADER};
use library::{Error, Library};
use qingyu::QingYu;
use sha2::{Digest, Sha256};
use std::{env, net::SocketAddr, path::PathBuf, sync::{Arc, Mutex}, time::Duration};
use subtle::ConstantTimeEq;
use tower_http::services::ServeDir;

struct Host {
    library: Mutex<Library>,
    qingyu: Mutex<QingYu>,
}

type Shared = Arc<Host>;

#[tokio::main]
async fn main() -> Result<()> {
    let directory = PathBuf::from(env::var_os("QUIET_WEB_LIBRARY").context("set QUIET_WEB_LIBRARY to the server's notes directory")?);
    let assets = PathBuf::from(env::var_os("QUIET_WEB_ASSETS").context("set QUIET_WEB_ASSETS to the built self-hosted Web directory")?);
    ensure!(assets.join("index.html").is_file() && assets.join("quiet_md_bg.wasm").is_file(), "build the self-hosted Web assets first");
    let password = env::var("QUIET_WEB_PASSWORD").context("set QUIET_WEB_PASSWORD (at least 12 characters)")?;
    ensure!(password.chars().count() >= 12, "QUIET_WEB_PASSWORD must have at least 12 characters");
    let addr: SocketAddr = env::var("QUIET_WEB_LISTEN").unwrap_or_else(|_| "127.0.0.1:8787".into()).parse()?;
    let credential: [u8; 32] = Sha256::digest(format!("quiet:{password}")).into();
    let library = Library::open(&directory)?;
    let root = library.root().to_path_buf();
    let assets = assets.canonicalize()?;
    ensure!(!root.starts_with(&assets) && !assets.starts_with(&root), "the notes directory and Web assets must be separate");
    let qingyu = QingYu::open(library.state_dir());
    let shared = Arc::new(Host { library: Mutex::new(library), qingyu: Mutex::new(qingyu) });
    let app = Router::new()
        .route(SNAPSHOT, get(snapshot).post(save))
        .route(QINGYU, get(qingyu_status).post(qingyu_command).layer(DefaultBodyLimit::max(16 * 1024)))
        .fallback_service(ServeDir::new(assets))
        .layer(DefaultBodyLimit::max(256 * 1024 * 1024))
        .layer(middleware::from_fn_with_state(credential, authorize))
        .with_state(shared.clone());
    let socket = tokio::net::TcpListener::bind(addr).await?;
    tokio::spawn(sync_periodically(shared));
    eprintln!("QingYu Web listening at http://{}", socket.local_addr()?);
    axum::serve(socket, app).await?;
    Ok(())
}

async fn authorize(State(credential): State<[u8; 32]>, request: Request, next: Next) -> Response {
    let supplied = request.headers().get(header::AUTHORIZATION).and_then(|h| h.to_str().ok())
        .and_then(|h| h.split_once(' ')).filter(|(scheme, _)| scheme.eq_ignore_ascii_case("basic"))
        .and_then(|(_, value)| STANDARD.decode(value).ok());
    if !supplied.is_some_and(|value| bool::from(Sha256::digest(value).as_slice().ct_eq(&credential))) {
        return (StatusCode::UNAUTHORIZED, [(header::WWW_AUTHENTICATE, "Basic realm=\"Quiet Web\", charset=\"UTF-8\"")]).into_response();
    }
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    response
}

async fn on_disk<T: Send + 'static>(shared: Shared, job: impl FnOnce(&mut Library) -> Result<T, Error> + Send + 'static) -> Result<T, Error> {
    tokio::task::spawn_blocking(move || {
        let mut library = shared.library.lock().map_err(|_| anyhow::anyhow!("library lock poisoned"))?;
        job(&mut library)
    }).await.map_err(anyhow::Error::from)?
}

async fn snapshot(State(shared): State<Shared>) -> Result<impl IntoResponse, Error> {
    Ok(Json(on_disk(shared, Library::snapshot).await?))
}

async fn save(State(shared): State<Shared>, headers: HeaderMap, Json(save): Json<Save>) -> Result<impl IntoResponse, Error> {
    // A cross-origin page cannot attach this header without a successful CORS preflight.
    if !headers.get(WRITE_HEADER).is_some_and(|value| value == "1") { return Err(Error::Forbidden) }
    Ok(Json(on_disk(shared, move |lib| lib.save(save)).await?))
}

async fn qingyu_status(State(shared): State<Shared>) -> Response {
    tokio::task::spawn_blocking(move || {
        let Ok(sync) = shared.qingyu.try_lock() else { return StatusCode::LOCKED.into_response() };
        let mut status = sync.status();
        drop(sync);
        status.revision = shared.library.try_lock().ok().and_then(|l| l.revision().ok());
        Json(status).into_response()
    }).await.unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

async fn qingyu_command(State(shared): State<Shared>, headers: HeaderMap, Json(command): Json<Command>) -> Response {
    if !headers.get(WRITE_HEADER).is_some_and(|value| value == "1") { return StatusCode::FORBIDDEN.into_response() }
    tokio::task::spawn_blocking(move || {
        let Ok(mut sync) = shared.qingyu.try_lock() else { return StatusCode::LOCKED.into_response() };
        let result = match command {
            Command::Sync => match shared.library.lock() {
                Ok(mut library) => sync.sync(&mut library),
                Err(_) => Err("无法读取服务器笔记库。"),
            },
            other => sync.command(other),
        };
        match result {
            Ok(()) => Json(sync.status()).into_response(),
            Err(message) => (StatusCode::BAD_REQUEST, message).into_response(),
        }
    }).await.unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

async fn sync_periodically(shared: Shared) {
    let mut clock = tokio::time::interval(Duration::from_secs(10));
    loop {
        clock.tick().await;
        let shared = shared.clone();
        let _ = tokio::task::spawn_blocking(move || {
            let Ok(mut sync) = shared.qingyu.try_lock() else { return };
            if sync.due() && let Ok(mut library) = shared.library.try_lock() { let _ = sync.sync(&mut library); }
        }).await;
    }
}
