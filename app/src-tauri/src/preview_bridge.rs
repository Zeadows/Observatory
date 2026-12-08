//! The HTML preview's command (`preview_create`) and its URI scheme (`preview`, served as
//! `http://preview.localhost/<id>`): thin wrappers over [`crate::preview_service`]. The design
//! and why it is isolated from the app are in that module's docs.

use crate::applog;
use crate::preview_service::{Created, PreviewStore, SCHEME, serve};
use std::sync::Arc;
use tauri::http::{Request, Response};
use tauri::{Manager, Runtime, State, UriSchemeContext};

/// Managed state: the previews in memory, and the self-test's probe page (never in a normal run).
pub struct PreviewState {
    store: Arc<PreviewStore>,
    probe: Option<String>,
}

impl PreviewState {
    pub fn new(probe: Option<String>) -> Self {
        Self {
            store: Arc::new(PreviewStore::default()),
            probe,
        }
    }
}

/// Stores a sanitised page (checked again here) and returns `{ id, url }` for the frame.
#[tauri::command]
pub async fn preview_create(
    state: State<'_, PreviewState>,
    html: String,
) -> Result<Created, String> {
    let store = Arc::clone(&state.store);
    let result = tauri::async_runtime::spawn_blocking(move || store.create(&html))
        .await
        .map_err(|e| format!("The preview task failed: {e}"))
        .and_then(|r| r);
    applog::logged("preview_create", result)
}

/// The `preview` scheme's handler (see [`crate::preview_service::serve`]).
pub fn protocol<R: Runtime>(
    ctx: UriSchemeContext<'_, R>,
    request: Request<Vec<u8>>,
) -> Response<Vec<u8>> {
    let Some(state) = ctx.app_handle().try_state::<PreviewState>() else {
        return Response::builder()
            .status(503)
            .body(b"Starting".to_vec())
            .unwrap_or_default();
    };
    let dest = request
        .headers()
        .get("sec-fetch-dest")
        .and_then(|v| v.to_str().ok());
    let reply = serve(
        &state.store,
        request.method().as_str(),
        request.uri().path(),
        dest,
        state.probe.as_deref(),
    );
    let mut response = Response::builder().status(reply.status);
    for (name, value) in reply.headers {
        response = response.header(name, value);
    }
    response.body(reply.body).unwrap_or_default()
}

/// The scheme's name, for `Builder::register_uri_scheme_protocol`.
pub const fn scheme() -> &'static str {
    SCHEME
}
