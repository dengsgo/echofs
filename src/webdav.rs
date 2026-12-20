use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, Method, Response, StatusCode, Uri, header};
use chrono::{DateTime, Utc};
use std::sync::Arc;

use crate::directory;
use crate::error::AppError;
use crate::handlers::AppState;
use crate::mime_utils;

const DAV_HEADER: &str = "1, 2";
const ALLOW_METHODS: &str = "OPTIONS, GET, HEAD, PUT, DELETE, MKCOL, COPY, MOVE, PROPFIND, PROPPATCH, LOCK, UNLOCK";

const SUPPORTED_LOCK_XML: &str = "\
<D:supportedlock>\n\
<D:lockentry>\n\
<D:lockscope><D:exclusive/></D:lockscope>\n\
<D:locktype><D:write/></D:locktype>\n\
</D:lockentry>\n\
</D:supportedlock>\n";

// ---------------------------------------------------------------------------
// XmlWriter — lightweight builder for XML output
// ---------------------------------------------------------------------------

struct XmlWriter(String);

impl XmlWriter {
    fn new() -> Self {
        Self(String::with_capacity(512))
    }

    fn declaration(&mut self) -> &mut Self {
        self.0.push_str("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n");
        self
    }

    fn open(&mut self, tag: &str) -> &mut Self {
        self.0.push('<');
        self.0.push_str(tag);
        self.0.push_str(">\n");
        self
    }

    fn open_attr(&mut self, tag: &str, attrs: &str) -> &mut Self {
        self.0.push('<');
        self.0.push_str(tag);
        self.0.push(' ');
        self.0.push_str(attrs);
        self.0.push_str(">\n");
        self
    }

    fn close(&mut self, tag: &str) -> &mut Self {
        self.0.push_str("</");
        self.0.push_str(tag);
        self.0.push_str(">\n");
        self
    }

    fn tag(&mut self, tag: &str, text: &str) -> &mut Self {
        self.0.push('<');
        self.0.push_str(tag);
        self.0.push('>');
        self.0.push_str(&xml_escape(text));
        self.0.push_str("</");
        self.0.push_str(tag);
        self.0.push_str(">\n");
        self
    }

    fn tag_if(&mut self, tag: &str, text: &str) -> &mut Self {
        if !text.is_empty() {
            self.tag(tag, text);
        }
        self
    }

    fn empty(&mut self, tag: &str) -> &mut Self {
        self.0.push('<');
        self.0.push_str(tag);
        self.0.push_str("/>\n");
        self
    }

    fn raw(&mut self, s: &str) -> &mut Self {
        self.0.push_str(s);
        self
    }

    fn finish(self) -> String {
        self.0
    }
}

// ---------------------------------------------------------------------------
// DavResource — data carrier for a single WebDAV resource
// ---------------------------------------------------------------------------

struct DavResource {
    href: String,
    display_name: String,
    is_dir: bool,
    size: u64,
    content_type: String,
    creation_date: String,
    last_modified: String,
    etag: String,
}

impl DavResource {
    fn to_xml(&self) -> String {
        let mut w = XmlWriter::new();
        w.open("D:response")
            .tag("D:href", &self.href)
            .open("D:propstat")
            .open("D:prop")
            .tag("D:displayname", &self.display_name);
        if self.is_dir {
            w.raw("<D:resourcetype><D:collection/></D:resourcetype>\n");
        } else {
            w.empty("D:resourcetype")
                .tag("D:getcontentlength", &self.size.to_string());
        }
        w.tag_if("D:getcontenttype", &self.content_type)
            .tag_if("D:creationdate", &self.creation_date)
            .tag_if("D:getlastmodified", &self.last_modified)
            .tag_if("D:getetag", &self.etag)
            .raw(SUPPORTED_LOCK_XML)
            .close("D:prop")
            .tag("D:status", "HTTP/1.1 200 OK")
            .close("D:propstat")
            .close("D:response");
        w.finish()
    }
}

// ---------------------------------------------------------------------------
// Public handlers
// ---------------------------------------------------------------------------

/// Unified WebDAV handler for the root path `/`.
/// All WebDAV methods require auth when `--webdav-user` is configured.
pub async fn handle_webdav_root(
    method: Method,
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    body: Body,
) -> Response<Body> {
    if let Err(resp) = check_auth(&state, &headers) {
        return resp;
    }
    match method.as_str() {
        "PROPFIND" => handle_propfind_inner(&state, "", &headers).await,
        "OPTIONS" => handle_options(),
        "LOCK" => handle_lock(&headers),
        "UNLOCK" => handle_unlock(),
        "PUT" => handle_put(&state, "", &headers, body).await,
        "DELETE" => handle_delete(&state, "", &headers).await,
        "MKCOL" => handle_mkcol(&state, "", &headers).await,
        "COPY" => handle_copy(&state, "", &headers).await,
        "MOVE" => handle_move(&state, "", &headers).await,
        "PROPPATCH" => handle_proppatch(""),
        _ => method_not_allowed(),
    }
}

/// Unified WebDAV handler for `/{*path}`.
/// All WebDAV methods require auth when `--webdav-user` is configured.
pub async fn handle_webdav_path(
    method: Method,
    State(state): State<Arc<AppState>>,
    Path(path): Path<String>,
    headers: HeaderMap,
    body: Body,
) -> Response<Body> {
    if let Err(resp) = check_auth(&state, &headers) {
        return resp;
    }
    // `Path` already percent-decodes the captured segment; decoding again here
    // would break names containing a literal `%` (a file named `a%20b.txt` is
    // served as href `/a%2520b.txt`, which would decode twice into `a b.txt`).
    let rel_path = path;
    match method.as_str() {
        "PROPFIND" => handle_propfind_inner(&state, &rel_path, &headers).await,
        "OPTIONS" => handle_options(),
        "LOCK" => handle_lock(&headers),
        "UNLOCK" => handle_unlock(),
        "PUT" => handle_put(&state, &rel_path, &headers, body).await,
        "DELETE" => handle_delete(&state, &rel_path, &headers).await,
        "MKCOL" => handle_mkcol(&state, &rel_path, &headers).await,
        "COPY" => handle_copy(&state, &rel_path, &headers).await,
        "MOVE" => handle_move(&state, &rel_path, &headers).await,
        "PROPPATCH" => handle_proppatch(&rel_path),
        _ => method_not_allowed(),
    }
}

// ---------------------------------------------------------------------------
// Internal handlers
// ---------------------------------------------------------------------------

/// Build an OPTIONS response advertising WebDAV compliance level 1 and 2.
fn handle_options() -> Response<Body> {
    Response::builder()
        .status(StatusCode::OK)
        .header("DAV", DAV_HEADER)
        .header("Allow", ALLOW_METHODS)
        .header("MS-Author-Via", "DAV")
        .header(header::CONTENT_LENGTH, "0")
        .body(Body::empty())
        .expect("building OPTIONS response")
}

/// Handle LOCK requests with a fake lock token.
/// Finder requires LOCK to succeed during its connection handshake.
/// Since we're read-only, the lock is a no-op but returns a valid response.
fn handle_lock(headers: &HeaderMap) -> Response<Body> {
    let timeout = headers
        .get("Timeout")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("Second-3600");

    let lock_token = "opaquelocktoken:echofs-readonly-lock";

    let mut w = XmlWriter::new();
    w.declaration()
        .open("D:prop xmlns:D=\"DAV:\"")
        .open("D:lockdiscovery")
        .open("D:activelock")
        .raw("<D:locktype><D:write/></D:locktype>\n")
        .raw("<D:lockscope><D:exclusive/></D:lockscope>\n")
        .tag("D:depth", "infinity")
        .raw("<D:owner><D:href>anonymous</D:href></D:owner>\n")
        .tag("D:timeout", timeout)
        .raw(&format!(
            "<D:locktoken><D:href>{}</D:href></D:locktoken>\n",
            lock_token
        ))
        .raw("<D:lockroot><D:href>/</D:href></D:lockroot>\n")
        .close("D:activelock")
        .close("D:lockdiscovery")
        .close("D:prop");

    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "application/xml; charset=utf-8")
        .header("Lock-Token", format!("<{}>", lock_token))
        .header("DAV", DAV_HEADER)
        .body(Body::from(w.finish()))
        .expect("building LOCK response")
}

/// Handle UNLOCK requests — always succeeds (no-op for read-only server).
fn handle_unlock() -> Response<Body> {
    Response::builder()
        .status(StatusCode::NO_CONTENT)
        .header("DAV", DAV_HEADER)
        .body(Body::empty())
        .expect("building UNLOCK response")
}

/// Return 405 Method Not Allowed for unsupported methods.
fn method_not_allowed() -> Response<Body> {
    Response::builder()
        .status(StatusCode::METHOD_NOT_ALLOWED)
        .header(header::CONTENT_LENGTH, "0")
        .body(Body::empty())
        .expect("building 405 response")
}

// ---------------------------------------------------------------------------
// Authentication
// ---------------------------------------------------------------------------

/// Check Basic Auth credentials.
/// Returns Ok(()) if auth passes (or no auth configured), Err(response) with 401 otherwise.
///
/// A configured username is always required to match, including when no
/// password is configured: an empty password means the client must send an
/// empty password, *and* the right username. An empty configured username is
/// rejected outright rather than authenticating a bare `":"`.
#[allow(clippy::result_large_err)]
pub fn check_auth(state: &AppState, headers: &HeaderMap) -> Result<(), Response<Body>> {
    let expected_user = match &state.webdav_user {
        Some(u) if !u.is_empty() => u,
        // Fail closed: an empty username would let any client in with ":".
        Some(_) => return Err(unauthorized()),
        None => return Ok(()), // no auth configured
    };
    let expected_pass = state.webdav_pass.as_deref().unwrap_or("");

    let auth_header = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok());

    let authorized = match auth_header {
        Some(val) if val.starts_with("Basic ") => {
            // base64 decode — we use a simple manual decoder to avoid adding a dependency
            match base64_decode(&val[6..]) {
                Some(decoded) => {
                    if let Some((user, pass)) = decoded.split_once(':') {
                        // Constant-time compare of both halves, then a single
                        // decision: a plain `==` bails at the first differing
                        // byte, which lets an attacker recover the credential
                        // one character at a time from response timing.
                        let user_ok = timing_safe_eq(user, expected_user);
                        let pass_ok = timing_safe_eq(pass, expected_pass);
                        user_ok && pass_ok
                    } else {
                        false
                    }
                }
                None => false,
            }
        }
        _ => false,
    };

    if authorized { Ok(()) } else { Err(unauthorized()) }
}

/// The 401 challenge sent when credentials are missing or wrong.
fn unauthorized() -> Response<Body> {
    Response::builder()
        .status(StatusCode::UNAUTHORIZED)
        .header("WWW-Authenticate", "Basic realm=\"echofs\"")
        .header("DAV", DAV_HEADER)
        .header(header::CONTENT_LENGTH, "0")
        .body(Body::empty())
        .expect("building 401 response")
}

/// Compare two strings without leaking their contents through timing.
///
/// Walks the length of the *longer* input and never early-exits, so the time
/// taken does not depend on where (or whether) the values differ. Shorter
/// input is zero-padded for the comparison, so the length difference itself
/// is not revealed either.
fn timing_safe_eq(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let mut diff = a.len() ^ b.len();
    for i in 0..a.len().max(b.len()) {
        let x = a.get(i).copied().unwrap_or(0);
        let y = b.get(i).copied().unwrap_or(0);
        diff |= (x ^ y) as usize;
    }
    diff == 0
}

/// Minimal base64 decoder (standard alphabet, no padding required).
/// Returns None on invalid input.
fn base64_decode(input: &str) -> Option<String> {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut buf: u32 = 0;
    let mut bits: u32 = 0;
    let mut out = Vec::new();

    for &b in input.trim().as_bytes() {
        if b == b'=' {
            break;
        }
        let val = TABLE.iter().position(|&c| c == b)? as u32;
        buf = (buf << 6) | val;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
            buf &= (1 << bits) - 1;
        }
    }

    String::from_utf8(out).ok()
}

// ---------------------------------------------------------------------------
// Write operations
// ---------------------------------------------------------------------------

/// PUT — Upload or overwrite a file.
///
/// The body is streamed straight to a temp file sitting next to the target and
/// only then renamed into place:
///
/// - **Constant memory.** The old code collected the whole body before
///   writing, so a 4 GB upload cost 4 GB of RAM (and the browser UI uploads
///   4 files at once).
/// - **Atomic publish.** A failed or over-limit upload leaves the previous
///   file untouched instead of a truncated one; `rename` within the same
///   directory is atomic, so a concurrent reader never sees a partial file.
///   The replaced file's permissions are copied onto the temp file first, so
///   an overwrite keeps its mode (hard links to it are still broken — that is
///   inherent to publishing via rename).
/// - **Bounded.** `state.max_upload` caps the body, and the temp file is
///   removed on every failure path.
async fn handle_put(state: &AppState, rel_path: &str, _headers: &HeaderMap, body: Body) -> Response<Body> {
    let target = match directory::safe_resolve_parent(&state.root, rel_path, state.show_hidden, state.max_depth).await {
        Ok(p) => p,
        Err(e) => return error_to_webdav_response(e),
    };

    // Sibling of the target, so the rename below stays on one filesystem.
    let temp = temp_sibling(&target);
    // From here on, every exit path removes `temp` — see TempGuard.
    let _temp_guard = TempGuard { path: temp.clone() };

    let existed = target.exists();

    if let Err(e) = stream_to_file(body, &temp, state.max_upload).await {
        // Best-effort cleanup: without it, every aborted upload would leave
        // a stray `.echofs-upload-*.part` behind in the shared folder.
        let _ = tokio::fs::remove_file(&temp).await;
        return error_to_webdav_response(e);
    }

    // Publish atomically. On failure (e.g. the target is a directory) the
    // temp file must not survive either.
    let rename = tokio::task::spawn_blocking(move || {
        let result = publish_temp(&temp, &target);
        // Covers every failure below — including a `set_permissions` error,
        // which a guard on `rename` alone would leak.
        if result.is_err() {
            let _ = std::fs::remove_file(&temp);
        }
        result
    })
    .await;

    match rename {
        Ok(Ok(())) => {}
        Ok(Err(e)) => return error_to_webdav_response(AppError::from(e)),
        Err(e) => return error_to_webdav_response(AppError::Internal(format!("Task join error: {}", e))),
    }

    let status = if existed { StatusCode::NO_CONTENT } else { StatusCode::CREATED };
    Response::builder()
        .status(status)
        .header("DAV", DAV_HEADER)
        .header(header::CONTENT_LENGTH, "0")
        .body(Body::empty())
        .expect("building PUT response")
}

/// Move `temp` onto `target`, carrying over the mode of whatever is there now.
///
/// The previous `fs::write` wrote *through* the existing inode, so an overwrite
/// kept that file's mode; renaming a fresh file in would silently reset it to
/// the umask default — turning e.g. a private 0600 file into a world-readable
/// 0644 one. (On Windows `Permissions` carries the read-only flag.)
///
/// Metadata is re-read rather than trusting the caller's `existed` flag: the
/// target may have been deleted while the body was streaming, and a genuinely
/// new file should get the default mode. Note this follows symlinks, so a PUT
/// aimed at a link inside the root stamps the *link target's* mode onto the
/// replacement — the link itself is replaced either way, by `rename`.
fn publish_temp(temp: &std::path::Path, target: &std::path::Path) -> std::io::Result<()> {
    if let Ok(meta) = std::fs::metadata(target) {
        std::fs::set_permissions(temp, meta.permissions())?;
    }
    std::fs::rename(temp, target)
}

/// Deletes its file when dropped.
///
/// `handle_put` already removes the temp file explicitly on the expected
/// failure paths (over-limit, client disconnect, publish error) — those run on
/// a blocking thread and are the common case. This guard is the backstop for
/// exits they cannot cover: a panic unwinding out of the handler, or the
/// request task being cancelled (`ServerHandle::abort`, i.e. the GUI's Stop
/// button) mid-upload. Without it those leave a full-size
/// `.echofs-upload-*.part` in the shared folder — invisible in listings and,
/// because of the leading dot, not even deletable through WebDAV.
///
/// After a successful rename the temp path no longer exists, so the delete is
/// a no-op there.
///
/// The removal is synchronous: `Drop` cannot await, and this runs at most
/// once per upload on an abnormal path. A single `remove_file` is a
/// metadata-only op, and the high-frequency paths stay on `spawn_blocking`.
struct TempGuard {
    path: std::path::PathBuf,
}

impl Drop for TempGuard {
    fn drop(&mut self) {
        // Best effort — there is nowhere to report a failure from here.
        let _ = std::fs::remove_file(&self.path);
    }
}

/// A unique temp-file path in `target`'s own directory.
///
/// The leading dot keeps it out of directory listings (`--show-hidden` is not
/// required for it to exist). Uniqueness comes from pid + a process-wide
/// counter, so concurrent uploads to the same name never collide.
fn temp_sibling(target: &std::path::Path) -> std::path::PathBuf {
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let name = format!(".echofs-upload-{}-{}.part", std::process::id(), n);
    match target.parent() {
        Some(dir) => dir.join(name),
        None => std::path::PathBuf::from(name),
    }
}

/// Stream `body` into `path`, refusing to write more than `limit` bytes.
///
/// Each chunk is written as it arrives, so neither the request body nor the
/// file is ever held in memory. Exceeding the limit aborts mid-stream — the
/// rest of the body is deliberately not drained, so a client pushing
/// gigabytes it was told not to send stops wasting the connection.
async fn stream_to_file(body: Body, path: &std::path::Path, limit: Option<u64>) -> Result<u64, AppError> {
    use futures_util::StreamExt;
    use tokio::io::AsyncWriteExt;

    let mut stream = body.into_data_stream();
    let mut file = tokio::fs::File::create(path).await.map_err(AppError::from)?;
    let mut written: u64 = 0;

    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| AppError::Internal(format!("Failed to read request body: {}", e)))?;
        let next = written.saturating_add(chunk.len() as u64);
        if let Some(max) = limit
            && next > max
        {
            return Err(AppError::PayloadTooLarge(format!(
                "Upload exceeds the {} byte limit",
                max
            )));
        }
        file.write_all(&chunk).await.map_err(AppError::from)?;
        written = next;
    }

    // Flush (and surface a full disk) before the caller renames this into
    // place — otherwise the error would arrive after the old file was gone.
    file.flush().await.map_err(AppError::from)?;
    file.sync_all().await.map_err(AppError::from)?;
    Ok(written)
}

/// DELETE — Remove a file or directory.
async fn handle_delete(state: &AppState, rel_path: &str, _headers: &HeaderMap) -> Response<Body> {

    let resolved = match directory::safe_resolve(&state.root, rel_path, state.show_hidden, state.max_depth).await {
        Ok(p) => p,
        Err(e) => return error_to_webdav_response(e),
    };

    // The root itself is never deletable. `DELETE /` resolves to exactly the
    // canonical root (so does any spelling that lands there, e.g. `/sub/..`),
    // and `remove_dir_all` on it would wipe the entire served tree.
    let canonical_root = match std::fs::canonicalize(&state.root) {
        Ok(p) => p,
        Err(e) => return error_to_webdav_response(AppError::from(e)),
    };
    if resolved == canonical_root {
        return error_to_webdav_response(AppError::Forbidden(
            "The root directory cannot be deleted".into(),
        ));
    }

    let is_dir = resolved.is_dir();
    match tokio::task::spawn_blocking(move || {
        if is_dir {
            std::fs::remove_dir_all(&resolved)
        } else {
            std::fs::remove_file(&resolved)
        }
    }).await {
        Ok(Ok(())) => {}
        Ok(Err(e)) => return error_to_webdav_response(AppError::from(e)),
        Err(e) => return error_to_webdav_response(AppError::Internal(format!("Task join error: {}", e))),
    }

    Response::builder()
        .status(StatusCode::NO_CONTENT)
        .header("DAV", DAV_HEADER)
        .header(header::CONTENT_LENGTH, "0")
        .body(Body::empty())
        .expect("building DELETE response")
}

/// MKCOL — Create a directory.
async fn handle_mkcol(state: &AppState, rel_path: &str, _headers: &HeaderMap) -> Response<Body> {

    let target = match directory::safe_resolve_parent(&state.root, rel_path, state.show_hidden, state.max_depth).await {
        Ok(p) => p,
        Err(e) => return error_to_webdav_response(e),
    };

    if target.exists() {
        return error_to_webdav_response(AppError::Conflict("Resource already exists".into()));
    }

    match tokio::task::spawn_blocking(move || {
        std::fs::create_dir(&target)
    }).await {
        Ok(Ok(())) => {}
        Ok(Err(e)) => return error_to_webdav_response(AppError::from(e)),
        Err(e) => return error_to_webdav_response(AppError::Internal(format!("Task join error: {}", e))),
    }

    Response::builder()
        .status(StatusCode::CREATED)
        .header("DAV", DAV_HEADER)
        .header(header::CONTENT_LENGTH, "0")
        .body(Body::empty())
        .expect("building MKCOL response")
}

/// COPY — Copy a file or directory.
async fn handle_copy(state: &AppState, rel_path: &str, headers: &HeaderMap) -> Response<Body> {

    let dest_rel = match parse_destination(headers) {
        Ok(d) => d,
        Err(resp) => return resp,
    };
    let overwrite = parse_overwrite(headers);

    // Resolve source
    let source = match directory::safe_resolve(&state.root, rel_path, state.show_hidden, state.max_depth).await {
        Ok(p) => p,
        Err(e) => return error_to_webdav_response(e),
    };

    // Resolve destination (parent must exist)
    let dest = match directory::safe_resolve_parent(&state.root, &dest_rel, state.show_hidden, state.max_depth).await {
        Ok(p) => p,
        Err(e) => return error_to_webdav_response(e),
    };

    // Refuse destinations the overwrite handling would otherwise destroy
    // (see `is_destructive_destination` for the covered shapes). This runs
    // before every pre-delete below — including `COPY /`, whose destination
    // always lies inside the source.
    if is_destructive_destination(&source, &dest) {
        return error_to_webdav_response(AppError::Conflict(
            "Destination would overwrite the source or destroy an existing directory".into(),
        ));
    }

    let dest_existed = dest.exists();
    if dest_existed && !overwrite {
        return error_to_webdav_response(AppError::Conflict("Destination exists and Overwrite is F".into()));
    }

    let is_dir = source.is_dir();
    match tokio::task::spawn_blocking(move || {
        if is_dir {
            copy_dir_recursive(&source, &dest)
        } else {
            // If destination exists and is a directory, remove it first
            if dest_existed && dest.is_dir() {
                std::fs::remove_dir_all(&dest)?;
            }
            std::fs::copy(&source, &dest)?;
            Ok(())
        }
    }).await {
        Ok(Ok(())) => {}
        Ok(Err(e)) => return error_to_webdav_response(AppError::from(e)),
        Err(e) => return error_to_webdav_response(AppError::Internal(format!("Task join error: {}", e))),
    }

    let status = if dest_existed { StatusCode::NO_CONTENT } else { StatusCode::CREATED };
    Response::builder()
        .status(status)
        .header("DAV", DAV_HEADER)
        .header(header::CONTENT_LENGTH, "0")
        .body(Body::empty())
        .expect("building COPY response")
}

/// MOVE — Move/rename a file or directory.
async fn handle_move(state: &AppState, rel_path: &str, headers: &HeaderMap) -> Response<Body> {

    let dest_rel = match parse_destination(headers) {
        Ok(d) => d,
        Err(resp) => return resp,
    };
    let overwrite = parse_overwrite(headers);

    // Resolve source
    let source = match directory::safe_resolve(&state.root, rel_path, state.show_hidden, state.max_depth).await {
        Ok(p) => p,
        Err(e) => return error_to_webdav_response(e),
    };

    // Resolve destination parent
    let dest = match directory::safe_resolve_parent(&state.root, &dest_rel, state.show_hidden, state.max_depth).await {
        Ok(p) => p,
        Err(e) => return error_to_webdav_response(e),
    };

    let dest_existed = dest.exists();

    // A case-only rename on a case-insensitive filesystem (e.g. Windows
    // `file.txt` → `FILE.TXT`) lands on the same canonical file, so the
    // overwrite pre-delete below would delete the source before the rename
    // runs. Detect it so both the guard below and the pre-delete step
    // aside — the OS rename itself is atomic and safe.
    let same_resource_alias = dest_existed
        && dest != source
        && std::fs::canonicalize(&dest).map(|d| d == source).unwrap_or(false);

    // Refuse destinations the overwrite handling would otherwise destroy
    // (see `is_destructive_destination` for the covered shapes).
    if !same_resource_alias && is_destructive_destination(&source, &dest) {
        return error_to_webdav_response(AppError::Conflict(
            "Destination would overwrite the source or destroy an existing directory".into(),
        ));
    }

    if dest_existed && !overwrite {
        return error_to_webdav_response(AppError::Conflict("Destination exists and Overwrite is F".into()));
    }

    match tokio::task::spawn_blocking(move || {
        // Remove existing destination if overwriting — but never when dest
        // aliases the source (case-only rename): deleting it would delete
        // the source itself before the rename runs.
        if dest_existed && !same_resource_alias {
            if dest.is_dir() {
                std::fs::remove_dir_all(&dest)?;
            } else {
                std::fs::remove_file(&dest)?;
            }
        }
        std::fs::rename(&source, &dest)
    }).await {
        Ok(Ok(())) => {}
        Ok(Err(e)) => return error_to_webdav_response(AppError::from(e)),
        Err(e) => return error_to_webdav_response(AppError::Internal(format!("Task join error: {}", e))),
    }

    let status = if dest_existed { StatusCode::NO_CONTENT } else { StatusCode::CREATED };
    Response::builder()
        .status(status)
        .header("DAV", DAV_HEADER)
        .header(header::CONTENT_LENGTH, "0")
        .body(Body::empty())
        .expect("building MOVE response")
}

/// PROPPATCH — Stub that returns success (macOS Finder compatibility).
fn handle_proppatch(rel_path: &str) -> Response<Body> {
    let href = if rel_path.is_empty() {
        "/".to_string()
    } else {
        format!("/{}", rel_path.trim_start_matches('/'))
    };

    let mut w = XmlWriter::new();
    w.declaration()
        .open_attr("D:multistatus", "xmlns:D=\"DAV:\"")
        .open("D:response")
        .tag("D:href", &href)
        .open("D:propstat")
        .empty("D:prop")
        .tag("D:status", "HTTP/1.1 200 OK")
        .close("D:propstat")
        .close("D:response")
        .close("D:multistatus");

    Response::builder()
        .status(StatusCode::MULTI_STATUS)
        .header(header::CONTENT_TYPE, "application/xml; charset=utf-8")
        .header("DAV", DAV_HEADER)
        .body(Body::from(w.finish()))
        .expect("building PROPPATCH response")
}

// ---------------------------------------------------------------------------
// Write operation helpers
// ---------------------------------------------------------------------------

/// Parse the `Destination` header and extract the relative path.
#[allow(clippy::result_large_err)]
fn parse_destination(headers: &HeaderMap) -> Result<String, Response<Body>> {
    let dest_str = headers
        .get("Destination")
        .and_then(|v| v.to_str().ok())
        .ok_or_else(|| {
            error_to_webdav_response(AppError::BadRequest("Missing Destination header".into()))
        })?;

    // Parse as URI to extract just the path component
    let path = if let Ok(uri) = dest_str.parse::<Uri>() {
        uri.path().to_string()
    } else {
        // Try as plain path
        dest_str.to_string()
    };

    let decoded = percent_encoding::percent_decode_str(&path)
        .decode_utf8_lossy()
        .to_string();

    // Dot segments are the client's job to normalize (RFC 3986 §5.2.4), and
    // they are exactly the spellings that let a destination resolve outside
    // the lexical expectations of the destructive-destination guards (e.g.
    // an overwrite whose pre-delete lands on the root's parent). Refuse them.
    if decoded.split('/').any(|seg| seg == "." || seg == "..") {
        return Err(error_to_webdav_response(AppError::BadRequest(
            "Destination must not contain '.' or '..' path segments".into(),
        )));
    }

    Ok(decoded)
}

/// Parse the `Overwrite` header. Default is true (`T`).
fn parse_overwrite(headers: &HeaderMap) -> bool {
    headers
        .get("Overwrite")
        .and_then(|v| v.to_str().ok())
        .map(|v| v.trim() != "F")
        .unwrap_or(true)
}

/// Whether performing an overwrite-style COPY/MOVE to `dest` would destroy
/// data beyond what the request names, i.e. any of:
///   - `dest` is the source itself, under any spelling (case-variant names
///     on case-insensitive filesystems canonicalize alike)
///   - `dest` lies inside the source tree (the recursive copy/move would
///     descend into the very tree being written)
///   - `dest` is an ancestor of the source (the overwrite pre-delete would
///     remove the directory containing the source)
///   - `dest` is an existing directory while the source is a file (RFC 4918
///     §9.8.5: a collection is not replaced by a non-collection)
///
/// `dest` is canonicalized before comparing, so `..`-component spellings
/// that resolve onto the source or its ancestors are caught as well. A
/// `dest` that does not exist can be neither the source nor its ancestor,
/// so the non-existent case falls back to the lexical inside-the-tree check.
///
/// MOVE additionally allows a case-only alias through (see `handle_move`):
/// the caller skips the pre-delete for it and the rename itself is safe.
fn is_destructive_destination(source: &std::path::Path, dest: &std::path::Path) -> bool {
    if source.is_file() {
        if dest.is_dir() {
            return true;
        }
        return match std::fs::canonicalize(dest) {
            Ok(canonical_dest) => canonical_dest == source,
            Err(_) => false,
        };
    }
    match std::fs::canonicalize(dest) {
        Ok(canonical_dest) => {
            canonical_dest == source
                || canonical_dest.starts_with(source)
                || source.starts_with(&canonical_dest)
        }
        Err(_) => dest.starts_with(source),
    }
}

/// Recursively copy a directory.
fn copy_dir_recursive(src: &std::path::Path, dst: &std::path::Path) -> std::io::Result<()> {
    if dst.exists() {
        std::fs::remove_dir_all(dst)?;
    }
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let target = dst.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir_recursive(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// PROPFIND
// ---------------------------------------------------------------------------

/// PROPFIND implementation.
async fn handle_propfind_inner(
    state: &AppState,
    rel_path: &str,
    headers: &HeaderMap,
) -> Response<Body> {
    let depth = parse_depth(headers);

    // Normalize the relative path: strip leading/trailing slashes and collapse
    // runs of '/' so the self href and child hrefs are consistent and clean.
    // Without this, `PROPFIND /sub/` produced a self href of `/sub//` (and
    // `/sub//` produced `/sub///`). A WebDAV client then caches that
    // doubled-slash URL and, on reopen, treats it as a distinct resource —
    // the folder appears to show itself duplicated. `safe_resolve` already
    // canonicalizes against the filesystem, so this is purely cosmetic.
    let normalized_rel: String = rel_path
        .split('/')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("/");
    let rel_path = normalized_rel.as_str();

    let resolved = match directory::safe_resolve(&state.root, rel_path, state.show_hidden, state.max_depth).await {
        Ok(p) => p,
        Err(e) => return error_to_webdav_response(e),
    };

    let mut resources: Vec<DavResource> = Vec::new();

    if resolved.is_dir() {
        let dir_href = if rel_path.is_empty() {
            "/".to_string()
        } else {
            format!("/{}/", directory::encode_path_segments(rel_path))
        };
        match dir_resource_props(&resolved, &dir_href).await {
            Ok(res) => resources.push(res),
            Err(e) => return error_to_webdav_response(e),
        }

        if depth >= 1 {
            match directory::list_directory(&state.root, rel_path, state.show_hidden, state.max_depth).await {
                Ok(listing) => {
                    for entry in &listing.entries {
                        let child_href = if entry.is_dir {
                            format!("{}/", entry.href)
                        } else {
                            entry.href.clone()
                        };
                        resources.push(entry_to_resource(entry, &child_href));
                    }
                }
                Err(e) => return error_to_webdav_response(e),
            }
        }
    } else if resolved.is_file() {
        let file_href = if rel_path.is_empty() {
            "/".to_string()
        } else {
            format!("/{}", directory::encode_path_segments(rel_path.trim_start_matches('/')))
        };
        match file_resource_props(&resolved, &file_href).await {
            Ok(res) => resources.push(res),
            Err(e) => return error_to_webdav_response(e),
        }
    } else {
        return error_to_webdav_response(AppError::NotFound("Path not found".into()));
    }

    let mut w = XmlWriter::new();
    w.declaration()
        .open_attr("D:multistatus", "xmlns:D=\"DAV:\"");
    for res in &resources {
        w.raw(&res.to_xml());
    }
    w.close("D:multistatus");

    Response::builder()
        .status(StatusCode::MULTI_STATUS)
        .header(header::CONTENT_TYPE, "application/xml; charset=utf-8")
        .header("DAV", DAV_HEADER)
        .body(Body::from(w.finish()))
        .expect("building PROPFIND response")
}

/// Parse the `Depth` header. Returns 0 or 1; treats `infinity` and missing as 1.
fn parse_depth(headers: &HeaderMap) -> u32 {
    headers
        .get("Depth")
        .and_then(|v| v.to_str().ok())
        .map(|v| match v.trim() {
            "0" => 0,
            "1" => 1,
            _ => 1,
        })
        .unwrap_or(1)
}

// ---------------------------------------------------------------------------
// Metadata collectors → DavResource
// ---------------------------------------------------------------------------

/// Build a `DavResource` for a directory from filesystem metadata.
async fn dir_resource_props(path: &std::path::Path, href: &str) -> Result<DavResource, AppError> {
    let path = path.to_path_buf();
    let href = href.to_string();
    tokio::task::spawn_blocking(move || {
        let meta = std::fs::metadata(&path).map_err(AppError::from)?;

        let created = meta
            .created()
            .ok()
            .map(|t| {
                let dt: DateTime<Utc> = t.into();
                dt.format("%Y-%m-%dT%H:%M:%SZ").to_string()
            })
            .unwrap_or_default();

        let modified = meta
            .modified()
            .ok()
            .map(|t| {
                let dt: DateTime<Utc> = t.into();
                dt.format("%a, %d %b %Y %H:%M:%S GMT").to_string()
            })
            .unwrap_or_default();

        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "/".to_string());

        let etag = format!("\"dir-{}\"", simple_hash(&href));

        Ok(DavResource {
            href,
            display_name: name,
            is_dir: true,
            size: 0,
            content_type: String::new(),
            creation_date: created,
            last_modified: modified,
            etag,
        })
    })
    .await
    .map_err(|e| AppError::Internal(format!("Task join error: {}", e)))?
}

/// Build a `DavResource` for a file from filesystem metadata.
async fn file_resource_props(path: &std::path::Path, href: &str) -> Result<DavResource, AppError> {
    let path = path.to_path_buf();
    let href = href.to_string();
    tokio::task::spawn_blocking(move || {
        let meta = std::fs::metadata(&path).map_err(AppError::from)?;

        let created = meta
            .created()
            .ok()
            .map(|t| {
                let dt: DateTime<Utc> = t.into();
                dt.format("%Y-%m-%dT%H:%M:%SZ").to_string()
            })
            .unwrap_or_default();

        let modified = meta
            .modified()
            .ok()
            .map(|t| {
                let dt: DateTime<Utc> = t.into();
                dt.format("%a, %d %b %Y %H:%M:%S GMT").to_string()
            })
            .unwrap_or_default();

        let modified_ts = meta
            .modified()
            .ok()
            .map(|t| {
                let dt: DateTime<Utc> = t.into();
                dt.timestamp()
            })
            .unwrap_or(0);

        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();

        let mime = mime_utils::detect_mime(&path);
        let etag = format!("\"{:x}-{:x}\"", meta.len(), modified_ts);

        Ok(DavResource {
            href,
            display_name: name,
            is_dir: false,
            size: meta.len(),
            content_type: mime.to_string(),
            creation_date: created,
            last_modified: modified,
            etag,
        })
    })
    .await
    .map_err(|e| AppError::Internal(format!("Task join error: {}", e)))?
}

/// Build a `DavResource` from a `DirEntry` (used for directory children).
fn entry_to_resource(entry: &directory::DirEntry, href: &str) -> DavResource {
    let modified = if entry.modified_ts > 0 {
        DateTime::from_timestamp(entry.modified_ts, 0)
            .map(|dt| dt.format("%a, %d %b %Y %H:%M:%S GMT").to_string())
            .unwrap_or_default()
    } else {
        String::new()
    };

    let created = if entry.created_ts > 0 {
        DateTime::from_timestamp(entry.created_ts, 0)
            .map(|dt| dt.format("%Y-%m-%dT%H:%M:%SZ").to_string())
            .unwrap_or_default()
    } else {
        String::new()
    };

    let content_type = if entry.is_dir {
        String::new()
    } else {
        let guess = mime_guess::from_path(&entry.name);
        guess
            .first()
            .map(|m| m.to_string())
            .unwrap_or_else(|| "application/octet-stream".to_string())
    };

    let etag = if entry.is_dir {
        format!("\"dir-{}\"", simple_hash(href))
    } else {
        format!("\"{:x}-{:x}\"", entry.size, entry.modified_ts)
    };

    DavResource {
        href: href.to_string(),
        display_name: entry.name.clone(),
        is_dir: entry.is_dir,
        size: entry.size,
        content_type,
        creation_date: created,
        last_modified: modified,
        etag,
    }
}

// ---------------------------------------------------------------------------
// Error helper
// ---------------------------------------------------------------------------

/// Convert AppError to a WebDAV-appropriate HTTP response.
fn error_to_webdav_response(err: AppError) -> Response<Body> {
    let (status, message) = match &err {
        AppError::NotFound(msg) => (StatusCode::NOT_FOUND, msg.clone()),
        AppError::Forbidden(msg) => (StatusCode::FORBIDDEN, msg.clone()),
        AppError::BadRequest(msg) => (StatusCode::BAD_REQUEST, msg.clone()),
        AppError::Conflict(msg) => (StatusCode::CONFLICT, msg.clone()),
        AppError::PayloadTooLarge(msg) => (StatusCode::PAYLOAD_TOO_LARGE, msg.clone()),
        AppError::Internal(msg) => (StatusCode::INTERNAL_SERVER_ERROR, msg.clone()),
    };

    let mut w = XmlWriter::new();
    w.declaration()
        .open("D:error xmlns:D=\"DAV:\"")
        .tag("D:message", &message)
        .close("D:error");

    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "application/xml; charset=utf-8")
        .header("DAV", DAV_HEADER)
        .body(Body::from(w.finish()))
        .expect("building error response")
}

// ---------------------------------------------------------------------------
// Utilities
// ---------------------------------------------------------------------------

/// Simple hash function for generating etag values. Not cryptographic.
fn simple_hash(s: &str) -> u64 {
    let mut hash: u64 = 5381;
    for b in s.bytes() {
        hash = hash.wrapping_mul(33).wrapping_add(b as u64);
    }
    hash
}

/// Escape special XML characters.
fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    // ─── Helper: build DavResource with defaults ───

    fn make_resource(href: &str, name: &str, is_dir: bool) -> DavResource {
        DavResource {
            href: href.to_string(),
            display_name: name.to_string(),
            is_dir,
            size: 0,
            content_type: String::new(),
            creation_date: String::new(),
            last_modified: String::new(),
            etag: String::new(),
        }
    }

    fn make_dir_entry(name: &str, is_dir: bool, size: u64, created_ts: i64, modified_ts: i64) -> directory::DirEntry {
        directory::DirEntry {
            name: name.to_string(),
            is_dir,
            size,
            size_display: "-".to_string(),
            created: String::new(),
            modified: String::new(),
            created_ts,
            modified_ts,
            icon: String::new(),
            href: format!("/{}", name),
            media_type: if is_dir { "directory" } else { "other" }.to_string(),
        }
    }

    // ─── xml_escape ───

    #[test]
    fn xml_escape_cases() {
        let cases = [
            ("a&b",              "a&amp;b"),
            ("<tag>",            "&lt;tag&gt;"),
            ("he said \"hi\"",   "he said &quot;hi&quot;"),
            ("it's",             "it&apos;s"),
            ("hello world",      "hello world"),
        ];
        for (input, expected) in cases {
            assert_eq!(xml_escape(input), expected, "xml_escape({:?})", input);
        }
    }

    // ─── parse_depth ───

    #[test]
    fn parse_depth_cases() {
        // (header_value, expected) — None means missing header
        let cases: Vec<(Option<&str>, u32)> = vec![
            (Some("0"),        0),
            (Some("1"),        1),
            (Some("infinity"), 1),
            (None,             1),
        ];
        for (header_val, expected) in cases {
            let mut headers = HeaderMap::new();
            if let Some(v) = header_val {
                headers.insert("Depth", v.parse().unwrap());
            }
            assert_eq!(parse_depth(&headers), expected, "Depth: {:?}", header_val);
        }
    }

    // ─── XmlWriter ───

    #[test]
    fn xml_writer_methods() {
        // declaration
        let mut w = XmlWriter::new();
        w.declaration();
        assert_eq!(w.finish(), "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n");

        // tag with escaping
        let mut w = XmlWriter::new();
        w.tag("name", "a&b<c>");
        assert_eq!(w.finish(), "<name>a&amp;b&lt;c&gt;</name>\n");

        // tag_if: empty → skipped, non-empty → rendered
        let mut w = XmlWriter::new();
        w.tag_if("a", "").tag_if("b", "value");
        assert_eq!(w.finish(), "<b>value</b>\n");

        // open + close nesting
        let mut w = XmlWriter::new();
        w.open("parent").tag("child", "text").close("parent");
        assert_eq!(w.finish(), "<parent>\n<child>text</child>\n</parent>\n");

        // open_attr
        let mut w = XmlWriter::new();
        w.open_attr("root", "xmlns:D=\"DAV:\"");
        assert_eq!(w.finish(), "<root xmlns:D=\"DAV:\">\n");

        // empty
        let mut w = XmlWriter::new();
        w.empty("D:resourcetype");
        assert_eq!(w.finish(), "<D:resourcetype/>\n");

        // raw passthrough
        let mut w = XmlWriter::new();
        w.raw("<already>escaped</already>\n");
        assert_eq!(w.finish(), "<already>escaped</already>\n");
    }

    // ─── DavResource::to_xml ───

    #[test]
    fn dav_resource_directory_xml() {
        let mut res = make_resource("/test/", "test", true);
        res.creation_date = "2024-01-01T00:00:00Z".into();
        res.last_modified = "Mon, 01 Jan 2024 00:00:00 GMT".into();
        res.etag = "\"dir-123\"".into();

        let xml = res.to_xml();
        assert!(xml.contains("<D:collection/>"));
        assert!(xml.contains("<D:displayname>test</D:displayname>"));
        assert!(xml.contains("<D:href>/test/</D:href>"));
        assert!(!xml.contains("<D:getcontentlength>"));
        assert!(!xml.contains("<D:getcontenttype>"));
        assert!(xml.contains("<D:creationdate>"));
        assert!(xml.contains("<D:getetag>"));
        assert!(xml.contains("<D:supportedlock>"));
    }

    #[test]
    fn dav_resource_file_xml() {
        let mut res = make_resource("/file.txt", "file.txt", false);
        res.size = 1024;
        res.content_type = "text/plain".into();
        res.creation_date = "2024-01-01T00:00:00Z".into();
        res.last_modified = "Mon, 01 Jan 2024 00:00:00 GMT".into();
        res.etag = "\"abc\"".into();

        let xml = res.to_xml();
        assert!(xml.contains("<D:resourcetype/>\n"));
        assert!(xml.contains("<D:getcontentlength>1024</D:getcontentlength>"));
        assert!(xml.contains("<D:getcontenttype>text/plain</D:getcontenttype>"));
        assert!(xml.contains("<D:displayname>file.txt</D:displayname>"));
        assert!(xml.contains("<D:creationdate>"));
        assert!(xml.contains("<D:getetag>"));
    }

    #[test]
    fn dav_resource_escapes_special_chars() {
        let mut res = make_resource("/a&b.txt", "a&b.txt", false);
        res.size = 10;
        res.content_type = "text/plain".into();
        let xml = res.to_xml();
        assert!(xml.contains("<D:href>/a&amp;b.txt</D:href>"));
        assert!(xml.contains("<D:displayname>a&amp;b.txt</D:displayname>"));
    }

    #[test]
    fn dav_resource_skips_empty_optional_fields() {
        let xml = make_resource("/test", "test", false).to_xml();
        assert!(!xml.contains("<D:getcontenttype>"));
        assert!(!xml.contains("<D:creationdate>"));
        assert!(!xml.contains("<D:getlastmodified>"));
        assert!(!xml.contains("<D:getetag>"));
    }

    // ─── entry_to_resource ───

    #[test]
    fn entry_to_resource_dir() {
        let entry = make_dir_entry("photos", true, 0, 1704067200, 1704067200);
        let xml = entry_to_resource(&entry, "/photos/").to_xml();
        assert!(xml.contains("<D:collection/>"));
        assert!(xml.contains("<D:href>/photos/</D:href>"));
        assert!(xml.contains("<D:creationdate>"));
        assert!(xml.contains("<D:supportedlock>"));
    }

    #[test]
    fn entry_to_resource_file() {
        let entry = make_dir_entry("readme.txt", false, 256, 0, 1704067200);
        let xml = entry_to_resource(&entry, "/readme.txt").to_xml();
        assert!(xml.contains("<D:resourcetype/>"));
        assert!(xml.contains("<D:getcontentlength>256</D:getcontentlength>"));
        assert!(xml.contains("text/plain"));
        assert!(xml.contains("<D:getetag>"));
    }

    // ─── Utilities ───

    #[test]
    fn simple_hash_deterministic() {
        assert_eq!(simple_hash("/test/"), simple_hash("/test/"));
        assert_ne!(simple_hash("/a/"), simple_hash("/b/"));
    }

    // ─── Response handlers ───

    #[test]
    fn handle_options_response() {
        let resp = handle_options();
        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(resp.headers().get("DAV").unwrap(), DAV_HEADER);
        let allow = resp.headers().get("Allow").unwrap().to_str().unwrap();
        assert!(allow.contains("LOCK"));
        assert!(allow.contains("UNLOCK"));
    }

    #[test]
    fn handle_lock_response() {
        let resp = handle_lock(&HeaderMap::new());
        assert_eq!(resp.status(), StatusCode::OK);
        assert!(resp.headers().get("Lock-Token").is_some());
    }

    #[test]
    fn handle_unlock_response() {
        assert_eq!(handle_unlock().status(), StatusCode::NO_CONTENT);
    }

    #[test]
    fn base64_decode_valid() {
        // "admin:secret" -> "YWRtaW46c2VjcmV0"
        assert_eq!(base64_decode("YWRtaW46c2VjcmV0"), Some("admin:secret".to_string()));
        // "user:pass" -> "dXNlcjpwYXNz"
        assert_eq!(base64_decode("dXNlcjpwYXNz"), Some("user:pass".to_string()));
        // empty
        assert_eq!(base64_decode(""), Some("".to_string()));
    }

    #[test]
    fn temp_guard_removes_file_on_drop() {
        let tmp = tempfile::tempdir().expect("tmp");
        let path = tmp.path().join(".echofs-upload-1-0.part");
        std::fs::write(&path, b"partial").expect("write");

        {
            let _guard = TempGuard { path: path.clone() };
            assert!(path.exists());
        }
        assert!(!path.exists(), "guard must delete the temp file on drop");
    }

    /// The failure modes TempGuard exists for: a request task cancelled
    /// mid-upload (`ServerHandle::abort`, i.e. the GUI Stop button) or a panic
    /// unwinding out. Neither reaches the explicit cleanup calls, so without
    /// the guard a full-size temp file is stranded in the shared folder.
    #[tokio::test]
    async fn aborted_upload_leaves_no_temp_file() {
        use crate::handlers::AppState;
        use axum::body::Bytes;
        use futures_util::{StreamExt, stream};

        let tmp = tempfile::tempdir().expect("tmp");
        let root = tmp.path().canonicalize().expect("canonical");
        let state = AppState {
            root: root.clone(),
            show_hidden: false,
            max_depth: -1,
            speed_limit: None,
            webdav: true,
            webdav_user: None,
            webdav_pass: None,
            webui_auth: false,
            cors: false,
            max_upload: None,
        };

        // Yields one chunk, then hangs forever: the upload is still in flight
        // (temp file on disk) when we cancel.
        let chunks: Vec<Result<Bytes, std::io::Error>> =
            vec![Ok(Bytes::from_static(b"partial-data"))];
        let body = Body::from_stream(
            stream::iter(chunks).chain(stream::pending::<Result<Bytes, std::io::Error>>()),
        );

        let handle = tokio::spawn(async move {
            handle_put(&state, "partial.bin", &HeaderMap::new(), body).await;
        });

        // Wait for the temp file to appear rather than sleeping a fixed time.
        let mut temp_path = None;
        for _ in 0..1000 {
            if let Some(found) = std::fs::read_dir(&root).expect("read_dir").flatten().find(|e| {
                e.file_name().to_string_lossy().starts_with(".echofs-upload-")
            }) {
                temp_path = Some(found.path());
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        let temp_path = temp_path.expect("temp file should exist mid-upload");
        assert!(temp_path.exists());

        handle.abort();
        let _ = handle.await;

        assert!(
            !temp_path.exists(),
            "cancelled upload must not leave a temp file behind"
        );
        // And the partial file was never published.
        assert!(!root.join("partial.bin").exists());
    }

    /// Build an AppState with the given credentials (None = not configured).
    fn auth_state(user: Option<&str>, pass: Option<&str>) -> AppState {
        AppState {
            root: std::path::PathBuf::from("."),
            show_hidden: false,
            max_depth: -1,
            speed_limit: None,
            webdav: true,
            webdav_user: user.map(str::to_string),
            webdav_pass: pass.map(str::to_string),
            webui_auth: false,
            cors: false,
            max_upload: None,
        }
    }

    /// A Basic Authorization header for "user:pass".
    fn basic_header(user: &str, pass: &str) -> HeaderMap {
        const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let raw = format!("{user}:{pass}").into_bytes();
        let mut encoded = String::new();
        for chunk in raw.chunks(3) {
            let b = [
                chunk[0],
                *chunk.get(1).unwrap_or(&0),
                *chunk.get(2).unwrap_or(&0),
            ];
            let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
            encoded.push(TABLE[(n >> 18) as usize & 63] as char);
            encoded.push(TABLE[(n >> 12) as usize & 63] as char);
            encoded.push(if chunk.len() > 1 { TABLE[(n >> 6) as usize & 63] as char } else { '=' });
            encoded.push(if chunk.len() > 2 { TABLE[n as usize & 63] as char } else { '=' });
        }
        let mut headers = HeaderMap::new();
        headers.insert(
            header::AUTHORIZATION,
            format!("Basic {encoded}").parse().expect("valid header"),
        );
        headers
    }

    /// With a username and no password, the username must still match: only
    /// "user:" is accepted, never another user and never a wrong password.
    #[test]
    fn username_without_password_still_requires_the_username() {
        let state = auth_state(Some("alice"), None);

        assert!(check_auth(&state, &basic_header("alice", "")).is_ok());
        assert!(check_auth(&state, &basic_header("bob", "")).is_err());
        assert!(check_auth(&state, &basic_header("alice", "secret")).is_err());
        assert!(check_auth(&state, &basic_header("", "")).is_err());
        assert!(check_auth(&state, &HeaderMap::new()).is_err());
    }

    /// An empty configured username is not a credential: it must not let a
    /// bare ":" (or anything else) through.
    #[test]
    fn empty_configured_username_never_authorizes() {
        let state = auth_state(Some(""), None);
        assert!(check_auth(&state, &basic_header("", "")).is_err());
        assert!(check_auth(&state, &basic_header("alice", "")).is_err());
        assert!(check_auth(&state, &HeaderMap::new()).is_err());

        let state = auth_state(Some(""), Some("secret"));
        assert!(check_auth(&state, &basic_header("", "secret")).is_err());
    }

    #[test]
    fn no_credentials_configured_means_no_auth() {
        let state = auth_state(None, None);
        assert!(check_auth(&state, &HeaderMap::new()).is_ok());
    }

    #[test]
    fn both_credentials_must_match() {
        let state = auth_state(Some("alice"), Some("secret"));
        assert!(check_auth(&state, &basic_header("alice", "secret")).is_ok());
        assert!(check_auth(&state, &basic_header("alice", "wrong")).is_err());
        assert!(check_auth(&state, &basic_header("bob", "secret")).is_err());
    }

    #[test]
    fn timing_safe_eq_matches_equality_semantics() {
        let cases = [
            ("", "", true),
            ("a", "a", true),
            ("admin", "admin", true),
            ("admin", "Admin", false),   // case sensitive
            ("admin", "adm", false),     // shorter
            ("adm", "admin", false),     // longer
            ("admin", "admiN", false),   // last byte differs
            ("admin", "bdmin", false),   // first byte differs
            ("", "a", false),
        ];
        for (a, b, expected) in cases {
            assert_eq!(timing_safe_eq(a, b), expected, "timing_safe_eq({:?}, {:?})", a, b);
        }
    }

    #[test]
    fn parse_overwrite_header() {
        let mut headers = HeaderMap::new();
        assert!(parse_overwrite(&headers)); // missing → true

        headers.insert("Overwrite", "T".parse().unwrap());
        assert!(parse_overwrite(&headers));

        headers.insert("Overwrite", "F".parse().unwrap());
        assert!(!parse_overwrite(&headers));
    }
}
