//! Uploads and downloads of file items (E06-015, ADR-0037).
//!
//! ```text
//! POST /api/v1/runtime/apps/{slug}/files?path=/x&item=P10_ATTACHMENT&name=quote.pdf   the file's bytes
//! GET  /api/v1/runtime/apps/{slug}/files/{id}?expires=…&signature=…                   a signed link
//! ```
//!
//! **Upload.** A signed-in viewer who may change the file item sends the file's bytes. The
//! server reads at most its upload limit (`RUSTAPEX_UPLOAD_MAX_BYTES`) and the item's
//! `max_size_mb`; finds the type from the content, never from the name or the browser's
//! claim; refuses programs, HTML, SVG and XML whatever the item accepts, and anything the item
//! does not accept; scans it when a virus scanner is configured; stores it under a random id
//! and records the reference. Refusals answer `422 validation_failed` for the item. The
//! upload is not yet part of a record: submitting the page with the id as the item's value
//! stores it, and only the uploader may submit an id that is not already the record's.
//!
//! **Download.** The page state gives every file item a link signed by the server that
//! expires after `RUSTAPEX_FILE_LINK_TTL_SECONDS` (5 minutes by default). Whoever holds a
//! valid link gets the file, always as an attachment with its checked type, `nosniff` and a
//! sandboxing content security policy, so a browser never renders it as part of the site.

use axum::body::Body;
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json as JsonBody};
use rustapex_metadata::mime;
use rustapex_metadata::model::{Item, ItemType, Page};
use rustapex_storage::sniff::{Detected, sniff};
use rustapex_storage::{StorageError, Verdict};
use serde::Deserialize;
use serde_json::{Map, Value as Json, json};
use sha2::{Digest, Sha256};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use uuid::Uuid;

use super::form::{page_items, submittable};
use super::runtime::{load, open_page};
use crate::error::{ApiError, ApiResult, ItemError};
use crate::files::{self, NewFile, safe_name};
use crate::security::RequestContext;
use crate::state::AppState;

pub(super) fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        // The upload reads its own limit (the server's and the item's), not the 2 MiB default.
        .routes(routes!(upload))
        .layer(DefaultBodyLimit::disable())
        .routes(routes!(download))
}

#[derive(Debug, Deserialize)]
struct UploadQuery {
    path: String,
    /// Qualified item name, e.g. `P10_ATTACHMENT`.
    item: String,
    /// The file's name as uploaded (shown and offered on download; never used as a path).
    name: String,
}

#[utoipa::path(
    post,
    path = "/apps/{slug}/files",
    tag = "runtime",
    operation_id = "runtime_file_upload",
    summary = "Upload a file for a file item",
    params(
        ("path" = String, Query, description = "Page path"),
        ("item" = String, Query, description = "Qualified name of the file item, e.g. P10_ATTACHMENT"),
        ("name" = String, Query, description = "The file's name"),
    ),
    request_body(content = Vec<u8>, content_type = "application/octet-stream"),
    responses(
        (status = 201, description = "Stored; submit the page with `id` as the item's value", body = Object),
        (status = 413, description = "Larger than the server's upload limit"),
        (status = 422, description = "Refused: too large, a type the item does not accept, or malware"),
    ),
    security(("session" = [], "csrf" = [])),
)]
async fn upload(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    Query(q): Query<UploadQuery>,
    context: Option<Extension<RequestContext>>,
    headers: HeaderMap,
    body: Body,
) -> ApiResult<(StatusCode, JsonBody<Json>)> {
    let (record, viewer) = load(&state, &slug, &headers).await?;
    let Some(identity) = viewer.identity.clone() else {
        return Err(ApiError::AuthenticationRequired(
            "sign in to upload a file".to_owned(),
        ));
    };
    let def = &record.definition;
    let page = open_page(def, Some(&q.path), &viewer)?;
    let item = file_item(page, &q.item)?;
    let items = page_items(page, &viewer);
    if !submittable(page, &items).contains(item.name.as_str()) {
        return Err(ApiError::Forbidden(format!(
            "item `{}` cannot be changed on this page",
            q.item
        )));
    }

    let server_max = state.files().max_bytes();
    let limit = item
        .file
        .as_ref()
        .and_then(|f| f.max_size_mb)
        .map_or(server_max, |mb| server_max.min(mb as usize * 1024 * 1024));
    let refuse = |message: String| {
        ApiError::ValidationFailed(vec![ItemError {
            item: page.qualified_item_name(&item.name),
            validation: "file".to_owned(),
            message,
            row: None,
        }])
    };
    let bytes = axum::body::to_bytes(body, server_max)
        .await
        .map_err(|_| refuse(format!("The file is larger than {}.", size_text(limit))))?;
    if bytes.is_empty() {
        return Err(refuse("The file is empty.".to_owned()));
    }
    if bytes.len() > limit {
        return Err(refuse(format!(
            "The file is larger than {}.",
            size_text(limit)
        )));
    }
    let name = safe_name(&q.name);
    let content_type = match sniff(&bytes, &name) {
        Detected::Type(t) => t,
        Detected::Active(what) => {
            return Err(refuse(format!(
                "The file is {what}, which cannot be uploaded."
            )));
        }
        Detected::Unknown => {
            return Err(refuse(
                "The type of this file is not recognised.".to_owned(),
            ));
        }
    };
    let accept = item
        .file
        .as_ref()
        .map(|f| f.accept.clone())
        .unwrap_or_default();
    if !mime::accepted(&accept, content_type) {
        return Err(refuse(format!(
            "Files of type {content_type} are not accepted here."
        )));
    }
    let ctx = context.map(|Extension(c)| c).unwrap_or_default();
    match state.files().scanner().scan(&bytes).await {
        Ok(Verdict::Clean) => {}
        Ok(Verdict::Infected(signature)) => {
            tracing::warn!(
                app = %slug, user = %identity.username, %signature, request_id = ?ctx.request_id,
                "an upload was refused: the virus scanner found malware"
            );
            return Err(refuse(
                "The file contains malware and was not stored.".to_owned(),
            ));
        }
        Err(e) => {
            tracing::error!(error = %e, "the virus scanner is unavailable; uploads are refused");
            return Err(ApiError::DatasourceUnavailable(
                "files cannot be checked right now; try again later".to_owned(),
            ));
        }
    }

    let id = Uuid::new_v4();
    let size = bytes.len();
    let sha256 = hex::encode(Sha256::digest(&bytes));
    let storage = state.files().storage();
    storage
        .put(&id.to_string(), bytes.to_vec(), content_type)
        .await
        .map_err(storage_error)?;
    files::record(
        state.pool(),
        &NewFile {
            id,
            application_id: record.application_id,
            page_id: &page.id,
            item: &item.name,
            name: &name,
            content_type,
            size_bytes: i64::try_from(size).unwrap_or(i64::MAX),
            sha256: &sha256,
            storage: storage.kind(),
            uploaded_by: &identity.username,
            uploaded_by_id: identity.user_id,
        },
    )
    .await?;
    Ok((
        StatusCode::CREATED,
        JsonBody(json!({ "id": id, "name": name, "size": size, "content_type": content_type })),
    ))
}

#[derive(Debug, Deserialize)]
struct DownloadQuery {
    expires: i64,
    signature: String,
}

#[utoipa::path(
    get,
    path = "/apps/{slug}/files/{id}",
    tag = "runtime",
    operation_id = "runtime_file_download",
    summary = "Download a file with a signed link",
    params(
        ("id" = String, Path, description = "File id"),
        ("expires" = i64, Query, description = "Expiry of the link (Unix seconds)"),
        ("signature" = String, Query, description = "The server's signature of the link"),
    ),
    responses(
        (status = 200, description = "The file, as an attachment", content_type = "application/octet-stream"),
        (status = 403, description = "The link is not valid or has expired"),
    ),
    security(()),
)]
async fn download(
    State(state): State<AppState>,
    Path((slug, id)): Path<(String, String)>,
    Query(q): Query<DownloadQuery>,
) -> ApiResult<Response> {
    let id = Uuid::parse_str(&id).map_err(|_| ApiError::NotFound("file not found".to_owned()))?;
    let now = time::OffsetDateTime::now_utc();
    if !state
        .files()
        .signer()
        .verify(&id, q.expires, &q.signature, now)
    {
        return Err(ApiError::Forbidden(
            "the download link is not valid or has expired; open the page again".to_owned(),
        ));
    }
    let app = state
        .metadata_cache()
        .published(state.pool(), &slug)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application `{slug}` is not published")))?;
    let file = files::find(state.pool(), app.application_id, id)
        .await?
        .ok_or_else(|| ApiError::NotFound("file not found".to_owned()))?;
    let bytes = state
        .files()
        .storage()
        .get(&id.to_string())
        .await
        .map_err(storage_error)?;
    let mut res = Body::from(bytes).into_response();
    let h = res.headers_mut();
    if let Ok(v) = HeaderValue::from_str(&file.content_type) {
        h.insert(header::CONTENT_TYPE, v);
    }
    if let Ok(v) = HeaderValue::from_str(&disposition(&file.name)) {
        h.insert(header::CONTENT_DISPOSITION, v);
    }
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("sandbox; default-src 'none'"),
    );
    h.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store"),
    );
    Ok(res)
}

/// `attachment` with an ASCII fallback name and the real name in RFC 8187 form.
fn disposition(name: &str) -> String {
    let ascii: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_graphic() || c == ' ' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let encoded: String = name
        .bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"!#$&+-.^_`|~".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect();
    format!("attachment; filename=\"{ascii}\"; filename*=UTF-8''{encoded}")
}

fn size_text(bytes: usize) -> String {
    let mib = bytes as f64 / (1024.0 * 1024.0);
    if mib >= 1.0 {
        format!("{} MB", (mib * 10.0).round() / 10.0)
    } else {
        format!("{} KB", bytes.div_ceil(1024))
    }
}

fn storage_error(e: StorageError) -> ApiError {
    match e {
        StorageError::NotFound | StorageError::InvalidKey => {
            ApiError::NotFound("file not found".to_owned())
        }
        other => {
            tracing::error!(error = %other, "file storage failed");
            ApiError::DatasourceUnavailable("file storage is unavailable".to_owned())
        }
    }
}

/// The file item a qualified name (`P10_ATTACHMENT`) names on `page`.
fn file_item<'a>(page: &'a Page, qualified: &str) -> ApiResult<&'a Item> {
    page.all_items()
        .find(|i| {
            page.qualified_item_name(&i.name)
                .eq_ignore_ascii_case(qualified)
        })
        .filter(|i| i.kind == ItemType::File)
        .ok_or_else(|| {
            ApiError::BadRequest(format!("`{qualified}` is not a file item on this page"))
        })
}

/// Signed download links of the page's visible file items that hold a file, by qualified
/// name: `{id, name, size, content_type, url}`. The url is relative to the API root.
pub(super) async fn links(
    state: &AppState,
    slug: &str,
    application_id: Uuid,
    page: &Page,
    visible: impl Fn(&Item) -> bool,
    values: &std::collections::BTreeMap<String, Json>,
) -> ApiResult<Map<String, Json>> {
    let mut out = Map::new();
    let now = time::OffsetDateTime::now_utc();
    for item in page
        .all_items()
        .filter(|i| i.kind == ItemType::File && visible(i))
    {
        let Some(id) = values
            .get(&item.name)
            .and_then(Json::as_str)
            .and_then(|v| Uuid::parse_str(v).ok())
        else {
            continue;
        };
        let Some(file) = files::find(state.pool(), application_id, id).await? else {
            continue;
        };
        let link = state.files().signer().sign(&id, now);
        out.insert(
            page.qualified_item_name(&item.name),
            json!({
                "id": id,
                "name": file.name,
                "size": file.size_bytes,
                "content_type": file.content_type,
                "expires": link.expires,
                "signature": link.signature,
                "url": format!(
                    "/api/v1/runtime/apps/{slug}/files/{id}?expires={}&signature={}",
                    link.expires, link.signature
                ),
            }),
        );
    }
    Ok(out)
}

/// A submitted file item value must be a file uploaded for this application, page and item:
/// by this user, or already the record's value. Anything else is tampering (403).
pub(super) async fn check_submitted(
    state: &AppState,
    application_id: Uuid,
    page: &Page,
    item: &Item,
    user_id: Uuid,
    value: &Json,
    stored: Option<&Json>,
) -> ApiResult<()> {
    if value.is_null() || Some(value) == stored {
        return Ok(());
    }
    let refuse = || {
        ApiError::Forbidden(format!(
            "item `{}` must be a file uploaded for it",
            page.qualified_item_name(&item.name)
        ))
    };
    let id = value
        .as_str()
        .and_then(|v| Uuid::parse_str(v).ok())
        .ok_or_else(refuse)?;
    let file = files::find(state.pool(), application_id, id)
        .await?
        .ok_or_else(refuse)?;
    if file.page_id != page.id || file.item != item.name || file.uploaded_by_id != Some(user_id) {
        return Err(refuse());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disposition_is_always_an_attachment_with_a_safe_name() {
        assert_eq!(
            disposition("quote.pdf"),
            "attachment; filename=\"quote.pdf\"; filename*=UTF-8''quote.pdf"
        );
        assert_eq!(
            disposition("penawaran harga é.pdf"),
            "attachment; filename=\"penawaran harga _.pdf\"; filename*=UTF-8''penawaran%20harga%20%C3%A9.pdf"
        );
        assert_eq!(size_text(5 * 1024 * 1024), "5 MB");
        assert_eq!(size_text(1500), "2 KB");
    }
}
