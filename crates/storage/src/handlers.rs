use crate::backend::{validate_object_key, validate_segment, StorageBackend};
use crate::config::StorageConfig;
use crate::error::StorageError;
use crate::store::{BucketRecord, MetadataPatch, StorageStore};
use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use flamebaze_common::{QuotaError, QuotaEvent, QuotaPolicy};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Clone)]
pub struct AppState {
    pub config: StorageConfig,
    pub store: StorageStore,
    pub backend: Arc<dyn StorageBackend>,
    pub quota: Arc<dyn QuotaPolicy>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListBucketsQuery {
    pub project_id: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ListBucketsResponse {
    pub items: Vec<BucketRecord>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateBucketRequest {
    pub name: String,
    pub project_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListObjectsQuery {
    pub prefix: Option<String>,
    pub delimiter: Option<String>,
    pub max_results: Option<usize>,
    pub page_token: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UploadQuery {
    pub upload_type: Option<String>,
    pub name: Option<String>,
    #[serde(rename = "upload_id", alias = "uploadId")]
    pub upload_id: Option<String>,
}

#[derive(Deserialize)]
pub struct ObjectQuery {
    pub alt: Option<String>,
    pub token: Option<String>,
}

pub async fn list_buckets(
    State(state): State<AppState>,
    Query(q): Query<ListBucketsQuery>,
) -> Result<Json<ListBucketsResponse>, StorageError> {
    let items = state.store.list_buckets(q.project_id.as_deref())?;
    Ok(Json(ListBucketsResponse { items }))
}

pub async fn create_bucket(
    State(state): State<AppState>,
    Json(req): Json<CreateBucketRequest>,
) -> Result<(StatusCode, Json<BucketRecord>), StorageError> {
    validate_segment(&req.name, "bucket")?;
    let bucket = state.store.create_bucket(&req.name, &req.project_id)?;
    Ok((StatusCode::CREATED, Json(bucket)))
}

pub async fn list_objects(
    State(state): State<AppState>,
    Path(bucket): Path<String>,
    Query(q): Query<ListObjectsQuery>,
) -> Result<Json<crate::store::ListObjectsResult>, StorageError> {
    validate_segment(&bucket, "bucket")?;
    state.store.ensure_bucket(&bucket)?;
    let result = state.store.list_objects(
        &bucket,
        q.prefix.as_deref().unwrap_or(""),
        q.delimiter.as_deref(),
        q.max_results.unwrap_or(1000),
        q.page_token.as_deref(),
    )?;
    Ok(Json(result))
}

pub async fn upload_object(
    State(state): State<AppState>,
    Path(bucket): Path<String>,
    Query(q): Query<UploadQuery>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, StorageError> {
    validate_segment(&bucket, "bucket")?;
    let bucket_rec = state.store.ensure_bucket(&bucket)?;

    let upload_type = q.upload_type.as_deref().unwrap_or("media");
    if upload_type == "resumable" {
        return start_resumable_upload(
            &state,
            &bucket,
            &bucket_rec.project_id,
            &q,
            &headers,
            &body,
        )
        .await;
    }

    let (object_name, mut patch, payload) = match upload_type {
        "media" => {
            let name = q.name.ok_or_else(|| {
                StorageError::BadRequest("Query parameter 'name' is required".to_string())
            })?;
            let content_type = headers
                .get(header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .map(ToString::to_string);
            let patch = MetadataPatch {
                content_type,
                ..Default::default()
            };
            (name, patch, body)
        }
        "multipart" => {
            let ct = headers
                .get(header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| {
                    StorageError::BadRequest(
                        "Content-Type header required for multipart upload".to_string(),
                    )
                })?;
            let (meta_patch, name_from_meta, media_bytes) = parse_multipart_related(ct, &body)?;
            let name = q.name.or(name_from_meta).ok_or_else(|| {
                StorageError::BadRequest(
                    "Object name required in query or multipart metadata".to_string(),
                )
            })?;
            (name, meta_patch, Bytes::from(media_bytes))
        }
        other => {
            return Err(StorageError::BadRequest(format!(
                "Unsupported uploadType '{other}'"
            )));
        }
    };

    validate_object_key(&object_name)?;
    if patch.content_type.is_none() {
        patch.content_type = Some(
            mime_guess::from_path(&object_name)
                .first_or_octet_stream()
                .essence_str()
                .to_string(),
        );
    }

    enforce_quota(
        &state,
        &bucket_rec.project_id,
        &bucket,
        &object_name,
        payload.len() as u64,
    )
    .await?;

    state
        .backend
        .put_object(&bucket, &object_name, &payload)
        .await?;
    let meta = state
        .store
        .put_object_metadata(&bucket, &object_name, &payload, patch)?;

    Ok(Json(meta).into_response())
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct ResumableStartBody {
    name: Option<String>,
    content_type: Option<String>,
    cache_control: Option<String>,
    content_disposition: Option<String>,
    content_encoding: Option<String>,
    content_language: Option<String>,
    metadata: Option<std::collections::BTreeMap<String, String>>,
}

fn resumable_part_path(data_dir: &str, upload_id: &str) -> std::path::PathBuf {
    std::path::Path::new(data_dir)
        .join("storage")
        .join("resumable")
        .join(format!("{upload_id}.part"))
}

async fn start_resumable_upload(
    state: &AppState,
    bucket: &str,
    project_id: &str,
    q: &UploadQuery,
    headers: &HeaderMap,
    body: &Bytes,
) -> Result<Response, StorageError> {
    let parsed_body: ResumableStartBody = if body.is_empty() {
        ResumableStartBody::default()
    } else {
        serde_json::from_slice(body).map_err(|e| {
            StorageError::BadRequest(format!("Invalid resumable metadata JSON: {e}"))
        })?
    };

    let object_name = q
        .name
        .clone()
        .or(parsed_body.name)
        .ok_or_else(|| StorageError::BadRequest("Object name is required".to_string()))?;
    validate_object_key(&object_name)?;

    let content_type = parsed_body
        .content_type
        .or_else(|| {
            headers
                .get("x-upload-content-type")
                .and_then(|v| v.to_str().ok())
                .map(ToString::to_string)
        })
        .unwrap_or_else(|| {
            mime_guess::from_path(&object_name)
                .first_or_octet_stream()
                .essence_str()
                .to_string()
        });

    if let Some(declared_len) = headers
        .get("x-upload-content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<u64>().ok())
    {
        enforce_quota(state, project_id, bucket, &object_name, declared_len).await?;
    }

    let patch = MetadataPatch {
        content_type: Some(content_type.clone()),
        cache_control: parsed_body.cache_control,
        content_disposition: parsed_body.content_disposition,
        content_encoding: parsed_body.content_encoding,
        content_language: parsed_body.content_language,
        download_tokens: None,
        metadata: parsed_body.metadata,
    };

    let session =
        state
            .store
            .create_resumable_session(bucket, &object_name, &content_type, &patch)?;

    let part_path = resumable_part_path(&state.config.data_dir, &session.upload_id);
    if let Some(parent) = part_path.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    tokio::fs::File::create(&part_path).await?;

    let upload_url = if let Some(host) = headers.get(header::HOST).and_then(|v| v.to_str().ok()) {
        format!(
            "http://{}/v0/b/{}/o?uploadType=resumable&upload_id={}",
            host, bucket, session.upload_id
        )
    } else {
        format!(
            "/v0/b/{}/o?uploadType=resumable&upload_id={}",
            bucket, session.upload_id
        )
    };

    let mut resp = Response::new(axum::body::Body::empty());
    *resp.status_mut() = StatusCode::OK;
    if let Ok(val) = HeaderValue::from_str(&upload_url) {
        resp.headers_mut().insert("x-goog-upload-url", val);
    }
    resp.headers_mut()
        .insert("x-goog-upload-status", HeaderValue::from_static("active"));
    resp.headers_mut().insert(
        "x-goog-upload-chunk-granularity",
        HeaderValue::from_static("262144"),
    );
    Ok(resp)
}

pub async fn resumable_put(
    State(state): State<AppState>,
    Path(bucket): Path<String>,
    Query(q): Query<UploadQuery>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, StorageError> {
    validate_segment(&bucket, "bucket")?;
    let bucket_rec = state.store.ensure_bucket(&bucket)?;

    if q.upload_type.as_deref() != Some("resumable") {
        return Err(StorageError::BadRequest(
            "Query parameter uploadType=resumable is required".to_string(),
        ));
    }
    let upload_id = q
        .upload_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            StorageError::BadRequest("Query parameter 'upload_id' is required".to_string())
        })?;

    let session = state.store.get_resumable_session(&bucket, upload_id)?;
    let cmd = headers
        .get("x-goog-upload-command")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_ascii_lowercase())
        .unwrap_or_else(|| "upload, finalize".to_string());

    if cmd == "query" {
        let mut resp = Response::new(axum::body::Body::empty());
        *resp.status_mut() = StatusCode::OK;
        resp.headers_mut().insert(
            "x-goog-upload-size-received",
            HeaderValue::from_str(&session.bytes_received.to_string())
                .unwrap_or_else(|_| HeaderValue::from_static("0")),
        );
        resp.headers_mut().insert(
            "x-goog-upload-status",
            HeaderValue::from_str(&session.status)
                .unwrap_or_else(|_| HeaderValue::from_static("active")),
        );
        return Ok(resp);
    }

    if cmd == "cancel" {
        let part_path = resumable_part_path(&state.config.data_dir, upload_id);
        let _ = tokio::fs::remove_file(&part_path).await;
        state.store.delete_resumable_session(&bucket, upload_id)?;
        let mut resp = Response::new(axum::body::Body::empty());
        *resp.status_mut() = StatusCode::OK;
        resp.headers_mut().insert(
            "x-goog-upload-status",
            HeaderValue::from_static("cancelled"),
        );
        return Ok(resp);
    }

    if session.status != "active" {
        return Err(StorageError::BadRequest(format!(
            "Resumable upload session is '{}', not active",
            session.status
        )));
    }

    if let Some(offset_hdr) = headers
        .get("x-goog-upload-offset")
        .and_then(|v| v.to_str().ok())
    {
        let offset: u64 = offset_hdr.trim().parse().map_err(|_| {
            StorageError::BadRequest("Invalid X-Goog-Upload-Offset header".to_string())
        })?;
        if offset != session.bytes_received {
            return Err(StorageError::BadRequest(format!(
                "Upload offset mismatch: expected {}, got {}",
                session.bytes_received, offset
            )));
        }
    }

    let do_upload = cmd.contains("upload");
    let do_finalize = cmd.contains("finalize");
    if !do_upload && !do_finalize {
        return Err(StorageError::BadRequest(format!(
            "Unsupported X-Goog-Upload-Command '{cmd}'"
        )));
    }

    let new_total =
        session
            .bytes_received
            .saturating_add(if do_upload { body.len() as u64 } else { 0 });

    enforce_quota(
        &state,
        &bucket_rec.project_id,
        &bucket,
        &session.object_name,
        new_total,
    )
    .await?;

    let part_path = resumable_part_path(&state.config.data_dir, upload_id);
    if do_upload && !body.is_empty() {
        use tokio::io::AsyncWriteExt;
        if let Some(parent) = part_path.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }
        let mut file = tokio::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&part_path)
            .await?;
        file.write_all(&body).await?;
        file.flush().await?;
    }

    if !do_finalize {
        state
            .store
            .update_resumable_progress(upload_id, new_total, "active")?;
        let mut resp = Response::new(axum::body::Body::empty());
        *resp.status_mut() = StatusCode::OK;
        resp.headers_mut()
            .insert("x-goog-upload-status", HeaderValue::from_static("active"));
        resp.headers_mut().insert(
            "x-goog-upload-size-received",
            HeaderValue::from_str(&new_total.to_string())
                .unwrap_or_else(|_| HeaderValue::from_static("0")),
        );
        return Ok(resp);
    }

    let full_bytes = match tokio::fs::read(&part_path).await {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(e.into()),
    };

    state
        .backend
        .put_object(&bucket, &session.object_name, &full_bytes)
        .await?;
    let meta = state.store.put_object_metadata(
        &bucket,
        &session.object_name,
        &full_bytes,
        session.metadata_patch,
    )?;

    let _ = tokio::fs::remove_file(&part_path).await;
    state
        .store
        .update_resumable_progress(upload_id, full_bytes.len() as u64, "final")?;

    let mut resp = Json(meta).into_response();
    resp.headers_mut()
        .insert("x-goog-upload-status", HeaderValue::from_static("final"));
    Ok(resp)
}

pub async fn resumable_delete(
    State(state): State<AppState>,
    Path(bucket): Path<String>,
    Query(q): Query<UploadQuery>,
) -> Result<Response, StorageError> {
    validate_segment(&bucket, "bucket")?;
    state.store.ensure_bucket(&bucket)?;

    let upload_id = q
        .upload_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            StorageError::BadRequest("Query parameter 'upload_id' is required".to_string())
        })?;

    let part_path = resumable_part_path(&state.config.data_dir, upload_id);
    let _ = tokio::fs::remove_file(&part_path).await;
    let deleted = state.store.delete_resumable_session(&bucket, upload_id)?;
    if !deleted {
        return Err(StorageError::NotFound(format!(
            "Resumable upload '{upload_id}' not found"
        )));
    }

    let mut resp = Response::new(axum::body::Body::empty());
    *resp.status_mut() = StatusCode::OK;
    resp.headers_mut().insert(
        "x-goog-upload-status",
        HeaderValue::from_static("cancelled"),
    );
    Ok(resp)
}

pub async fn get_object(
    State(state): State<AppState>,
    Path((bucket, raw_object)): Path<(String, String)>,
    Query(q): Query<ObjectQuery>,
    headers: HeaderMap,
) -> Result<Response, StorageError> {
    validate_segment(&bucket, "bucket")?;
    state.store.ensure_bucket(&bucket)?;
    let object_name = decode_object_path(&raw_object);
    validate_object_key(&object_name)?;

    let meta = state.store.get_object_metadata(&bucket, &object_name)?;
    if q.alt.as_deref() != Some("media") {
        return Ok(Json(meta).into_response());
    }

    if let Some(req_token) = q.token.as_deref() {
        let valid = meta
            .download_tokens
            .as_deref()
            .map(|tokens| tokens.split(',').any(|t| t.trim() == req_token))
            .unwrap_or(false);
        if !valid {
            return Err(StorageError::Forbidden(
                "Invalid download token".to_string(),
            ));
        }
    }

    let total_size: u64 = meta.size.parse().unwrap_or(0);
    let content_type = meta.content_type.clone();
    let etag = meta.etag.clone();
    let cache_control = meta.cache_control.clone();

    if let Some(range_hdr) = headers.get(header::RANGE).and_then(|v| v.to_str().ok()) {
        let (start, end) = parse_byte_range(range_hdr, total_size)?;
        let slice = state
            .backend
            .get_range(&bucket, &object_name, start, end)
            .await?;

        let mut resp = (StatusCode::PARTIAL_CONTENT, slice).into_response();
        let h = resp.headers_mut();
        if let Ok(v) = HeaderValue::from_str(&content_type) {
            h.insert(header::CONTENT_TYPE, v);
        }
        h.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
        if let Ok(v) = HeaderValue::from_str(&format!("bytes {start}-{end}/{total_size}")) {
            h.insert(header::CONTENT_RANGE, v);
        }
        if let Ok(v) = HeaderValue::from_str(&etag) {
            h.insert(header::ETAG, v);
        }
        return Ok(resp);
    }

    let bytes = state.backend.get_object(&bucket, &object_name).await?;
    let mut resp = (StatusCode::OK, bytes).into_response();
    let h = resp.headers_mut();
    if let Ok(v) = HeaderValue::from_str(&content_type) {
        h.insert(header::CONTENT_TYPE, v);
    }
    h.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    if let Ok(v) = HeaderValue::from_str(&etag) {
        h.insert(header::ETAG, v);
    }
    if let Some(cc) = cache_control {
        if let Ok(v) = HeaderValue::from_str(&cc) {
            h.insert(header::CACHE_CONTROL, v);
        }
    }
    Ok(resp)
}

pub async fn patch_object_metadata(
    State(state): State<AppState>,
    Path((bucket, raw_object)): Path<(String, String)>,
    Json(patch): Json<MetadataPatch>,
) -> Result<Json<crate::store::ObjectMetadata>, StorageError> {
    validate_segment(&bucket, "bucket")?;
    state.store.ensure_bucket(&bucket)?;
    let object_name = decode_object_path(&raw_object);
    validate_object_key(&object_name)?;

    let updated = state
        .store
        .update_object_metadata(&bucket, &object_name, patch, false)?;
    Ok(Json(updated))
}

pub async fn put_object_metadata(
    State(state): State<AppState>,
    Path((bucket, raw_object)): Path<(String, String)>,
    Json(patch): Json<MetadataPatch>,
) -> Result<Json<crate::store::ObjectMetadata>, StorageError> {
    validate_segment(&bucket, "bucket")?;
    state.store.ensure_bucket(&bucket)?;
    let object_name = decode_object_path(&raw_object);
    validate_object_key(&object_name)?;

    let updated = state
        .store
        .update_object_metadata(&bucket, &object_name, patch, true)?;
    Ok(Json(updated))
}

pub async fn delete_object(
    State(state): State<AppState>,
    Path((bucket, raw_object)): Path<(String, String)>,
) -> Result<StatusCode, StorageError> {
    validate_segment(&bucket, "bucket")?;
    state.store.ensure_bucket(&bucket)?;
    let object_name = decode_object_path(&raw_object);
    validate_object_key(&object_name)?;

    state.store.delete_object_metadata(&bucket, &object_name)?;
    state.backend.delete_object(&bucket, &object_name).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn enforce_quota(
    state: &AppState,
    project_id: &str,
    bucket: &str,
    object_name: &str,
    new_size: u64,
) -> Result<(), StorageError> {
    if new_size > state.config.max_file_size_bytes {
        return Err(StorageError::PayloadTooLarge(format!(
            "Object size ({new_size} bytes) exceeds max_file_size_bytes ({})",
            state.config.max_file_size_bytes
        )));
    }

    let current_total = state.store.total_bytes_used()?;
    let old_size = state
        .store
        .get_object_size(bucket, object_name)?
        .unwrap_or(0);
    let projected_total = current_total
        .saturating_sub(old_size)
        .saturating_add(new_size);
    let net_add = new_size.saturating_sub(old_size);

    if projected_total > state.config.max_storage_bytes {
        return Err(StorageError::InsufficientStorage(format!(
            "Local storage cap exceeded: {projected_total} > {} bytes",
            state.config.max_storage_bytes
        )));
    }

    if let Some(avail) = state.backend.available_disk_bytes().await {
        let required_free = state.config.min_free_disk_bytes.saturating_add(net_add);
        if avail < required_free {
            return Err(StorageError::InsufficientStorage(format!(
                "Host disk free space ({avail} bytes) is below safety floor ({required_free} bytes)"
            )));
        }
    }

    state
        .quota
        .check(
            project_id,
            QuotaEvent::StoreBytes {
                current: current_total,
                adding: net_add,
            },
        )
        .map_err(|e| match e {
            QuotaError::Exceeded { reason, .. } => StorageError::InsufficientStorage(reason),
            QuotaError::FeatureDisabled(_) => {
                StorageError::Forbidden("Storage feature disabled by quota policy".to_string())
            }
            QuotaError::Internal(msg) => StorageError::Internal(msg),
        })?;

    Ok(())
}

fn decode_object_path(raw: &str) -> String {
    let trimmed = raw.strip_prefix('/').unwrap_or(raw);
    percent_decode(trimmed)
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((h << 4) | l);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn parse_byte_range(header_val: &str, total_size: u64) -> Result<(u64, u64), StorageError> {
    if total_size == 0 {
        return Err(StorageError::RangeNotSatisfiable(
            "Cannot satisfy range on empty object".to_string(),
        ));
    }
    let spec = header_val
        .strip_prefix("bytes=")
        .ok_or_else(|| StorageError::RangeNotSatisfiable("Invalid Range header".to_string()))?;
    let (start_s, end_s) = spec
        .split_once('-')
        .ok_or_else(|| StorageError::RangeNotSatisfiable("Invalid Range format".to_string()))?;

    let start: u64 = if start_s.is_empty() {
        let suffix: u64 = end_s
            .parse()
            .map_err(|_| StorageError::RangeNotSatisfiable("Invalid suffix range".to_string()))?;
        total_size.saturating_sub(suffix)
    } else {
        start_s
            .parse()
            .map_err(|_| StorageError::RangeNotSatisfiable("Invalid range start".to_string()))?
    };

    let end: u64 = if start_s.is_empty() || end_s.is_empty() {
        total_size - 1
    } else {
        end_s
            .parse::<u64>()
            .map_err(|_| StorageError::RangeNotSatisfiable("Invalid range end".to_string()))?
            .min(total_size - 1)
    };

    if start >= total_size || end < start {
        return Err(StorageError::RangeNotSatisfiable(
            "Requested range not satisfiable".to_string(),
        ));
    }
    Ok((start, end))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MultipartMetaJson {
    name: Option<String>,
    content_type: Option<String>,
    cache_control: Option<String>,
    content_disposition: Option<String>,
    content_encoding: Option<String>,
    content_language: Option<String>,
    metadata: Option<std::collections::BTreeMap<String, String>>,
}

fn parse_multipart_related(
    content_type: &str,
    body: &[u8],
) -> Result<(MetadataPatch, Option<String>, Vec<u8>), StorageError> {
    let boundary = content_type
        .split(';')
        .find_map(|part| {
            let trimmed = part.trim();
            trimmed
                .strip_prefix("boundary=")
                .map(|b| b.trim_matches('"').to_string())
        })
        .ok_or_else(|| StorageError::BadRequest("Missing multipart boundary".to_string()))?;

    let delim = format!("--{boundary}");
    let delim_bytes = delim.as_bytes();

    let mut positions = Vec::new();
    let mut idx = 0;
    while let Some(pos) = find_subslice(&body[idx..], delim_bytes) {
        positions.push(idx + pos);
        idx += pos + delim_bytes.len();
    }

    if positions.len() < 3 {
        return Err(StorageError::BadRequest(
            "Multipart payload must contain metadata and media parts".to_string(),
        ));
    }

    let part1 = extract_part(&body[positions[0] + delim_bytes.len()..positions[1]])?;
    let part2 = extract_part(&body[positions[1] + delim_bytes.len()..positions[2]])?;

    let meta_json: MultipartMetaJson = serde_json::from_slice(part1.body)
        .map_err(|e| StorageError::BadRequest(format!("Invalid multipart metadata JSON: {e}")))?;

    let media_ct = meta_json.content_type.or(part2.content_type);
    let patch = MetadataPatch {
        content_type: media_ct,
        cache_control: meta_json.cache_control,
        content_disposition: meta_json.content_disposition,
        content_encoding: meta_json.content_encoding,
        content_language: meta_json.content_language,
        download_tokens: None,
        metadata: meta_json.metadata,
    };

    Ok((patch, meta_json.name, part2.body.to_vec()))
}

struct ParsedPart<'a> {
    content_type: Option<String>,
    body: &'a [u8],
}

fn extract_part(raw: &[u8]) -> Result<ParsedPart<'_>, StorageError> {
    let raw = raw
        .strip_prefix(b"\r\n")
        .or_else(|| raw.strip_prefix(b"\n"))
        .unwrap_or(raw);
    let (hdr_bytes, rest) = if let Some(p) = find_subslice(raw, b"\r\n\r\n") {
        (&raw[..p], &raw[p + 4..])
    } else if let Some(p) = find_subslice(raw, b"\n\n") {
        (&raw[..p], &raw[p + 2..])
    } else {
        return Err(StorageError::BadRequest(
            "Malformed multipart part headers".to_string(),
        ));
    };

    let body = rest
        .strip_suffix(b"\r\n")
        .or_else(|| rest.strip_suffix(b"\n"))
        .unwrap_or(rest);

    let hdr_str = String::from_utf8_lossy(hdr_bytes);
    let mut content_type = None;
    for line in hdr_str.lines() {
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("content-type") {
                content_type = Some(v.trim().to_string());
            }
        }
    }

    Ok(ParsedPart { content_type, body })
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}
