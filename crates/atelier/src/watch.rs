//! A private loopback viewer. The client never chooses a document or a file path.
use atelier_studio::Studio;
use axum::{
    Router,
    extract::State,
    http::{HeaderMap, StatusCode, header},
    response::{Html, IntoResponse, Response},
    routing::get,
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::json;
use std::sync::Arc;

struct Viewer {
    studio: Studio,
    id: String,
    address: String,
    gate: tokio::sync::Mutex<()>,
}

fn snapshot(v: &Viewer, previous: Option<&str>) -> Result<Response, String> {
    let _lock = v.studio.lock_store_shared()?;
    let rev = v.studio.document_revision(&v.id)?;
    let tag = format!("\"{rev}\"");
    if previous == Some(tag.as_str()) {
        return Ok(StatusCode::NOT_MODIFIED.into_response());
    }
    let info = v.studio.doc_info(&v.id)?;
    let frames = v
        .studio
        .preview_frames(&v.id)?
        .into_iter()
        .map(|png| STANDARD.encode(png))
        .collect::<Vec<_>>();
    let history = v
        .studio
        .journal(&v.id)?
        .into_iter()
        .rev()
        .take(6)
        .map(|entry| entry.tool.to_string())
        .collect::<Vec<_>>();
    let data = json!({"revision":rev,"name":info["name"],"w":info["w"],"h":info["h"],"layers":info["layers"],"frames":info["frames"],"palette":info["palette"],"history":history,"images":frames});
    Ok(([(header::ETAG, tag)], axum::Json(data)).into_response())
}

async fn changes(State(v): State<Arc<Viewer>>, headers: HeaderMap) -> Response {
    let prior = headers
        .get(header::IF_NONE_MATCH)
        .and_then(|h| h.to_str().ok())
        .map(str::to_owned);
    let Ok(permit) = v.gate.try_lock() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let live = v.clone();
    let result = tokio::task::spawn_blocking(move || snapshot(&live, prior.as_deref())).await;
    drop(permit);
    match result {
        Ok(Ok(response)) => response,
        Ok(Err(e)) => (StatusCode::UNPROCESSABLE_ENTITY, e).into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

async fn local_only(
    State(v): State<Arc<Viewer>>,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    if request
        .headers()
        .get(header::HOST)
        .and_then(|h| h.to_str().ok())
        != Some(&v.address)
        || request
            .headers()
            .get(header::ORIGIN)
            .is_some_and(|h| h != format!("http://{}", v.address).as_str())
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, "private, no-store".parse().unwrap());
    headers.insert(header::REFERRER_POLICY, "no-referrer".parse().unwrap());
    headers.insert(header::CONTENT_SECURITY_POLICY,"default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data:; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'".parse().unwrap());
    response
}

pub async fn serve(studio: Studio, id: String) -> Result<(), String> {
    {
        let _guard = studio.lock_store_shared()?;
        studio.doc_info(&id)?;
    }
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|e| e.to_string())?;
    let address = listener
        .local_addr()
        .map_err(|e| e.to_string())?
        .to_string();
    let path = format!("/{}/", uuid::Uuid::new_v4());
    let viewer = Arc::new(Viewer {
        studio,
        id,
        address: address.clone(),
        gate: tokio::sync::Mutex::new(()),
    });
    let app = Router::new()
        .route(&path, get(|| async { Html(include_str!("watch.html")) }))
        .route(&format!("{path}state"), get(changes))
        .layer(axum::middleware::from_fn_with_state(
            viewer.clone(),
            local_only,
        ))
        .with_state(viewer);
    println!("http://{address}{path}");
    eprintln!("Read-only preview. Keep this URL private. Press Ctrl+C to stop.");
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await
        .map_err(|e| e.to_string())
}
