use axum::{
    body::Body,
    http::{header, Request, StatusCode},
    Router,
};
use flamebaze_common::Unlimited;
use flamebaze_storage::{
    backend::LocalBackend, config::StorageConfig, create_router_with_state, handlers::AppState,
    store::StorageStore,
};
use serde_json::Value;
use std::sync::Arc;
use tempfile::TempDir;
use tower::ServiceExt;

fn test_app(max_storage_bytes: u64, max_file_size_bytes: u64) -> (Router, TempDir) {
    let dir = TempDir::new().unwrap();
    let cfg = StorageConfig {
        data_dir: dir.path().to_string_lossy().to_string(),
        max_storage_bytes,
        max_file_size_bytes,
        min_free_disk_bytes: 0,
        ..Default::default()
    };
    let store = StorageStore::open(dir.path().join("storage.db")).unwrap();
    let backend = Arc::new(LocalBackend::new(dir.path().join("blobs")).unwrap());
    let state = AppState {
        config: cfg,
        store,
        backend,
        quota: Arc::new(Unlimited),
    };
    (create_router_with_state(state), dir)
}

async fn body_bytes(resp: axum::response::Response) -> Vec<u8> {
    axum::body::to_bytes(resp.into_body(), 1024 * 1024)
        .await
        .unwrap()
        .to_vec()
}

#[tokio::test]
async fn test_lazy_default_bucket_upload_download_range_metadata_list_delete() {
    let (app, _dir) = test_app(1024 * 1024, 512 * 1024);

    // 1. Upload via uploadType=media (lazily provisions demo-app.appspot.com)
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v0/b/demo-app.appspot.com/o?uploadType=media&name=images%2Fhello.txt")
                .header(header::CONTENT_TYPE, "text/plain")
                .body(Body::from("Hello Flamebaze Storage!"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let meta: Value = serde_json::from_slice(&body_bytes(resp).await).unwrap();
    assert_eq!(meta["name"], "images/hello.txt");
    assert_eq!(meta["bucket"], "demo-app.appspot.com");
    assert_eq!(meta["size"], "24");
    let token = meta["downloadTokens"].as_str().unwrap().to_string();
    assert!(!token.is_empty());

    // 2. GET metadata
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/v0/b/demo-app.appspot.com/o/images%2Fhello.txt")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let meta2: Value = serde_json::from_slice(&body_bytes(resp).await).unwrap();
    assert_eq!(meta2["downloadTokens"], token);

    // 3. GET media with valid token
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!(
                    "/v0/b/demo-app.appspot.com/o/images%2Fhello.txt?alt=media&token={token}"
                ))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(body_bytes(resp).await, b"Hello Flamebaze Storage!");

    // 4. GET media with invalid token -> 403
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/v0/b/demo-app.appspot.com/o/images%2Fhello.txt?alt=media&token=wrong")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);

    // 5. GET media with Range -> 206 Partial Content
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!(
                    "/v0/b/demo-app.appspot.com/o/images%2Fhello.txt?alt=media&token={token}"
                ))
                .header(header::RANGE, "bytes=0-4")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(
        resp.headers().get(header::CONTENT_RANGE).unwrap(),
        "bytes 0-4/24"
    );
    assert_eq!(body_bytes(resp).await, b"Hello");

    // 6. PATCH metadata
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("PATCH")
                .uri("/v0/b/demo-app.appspot.com/o/images%2Fhello.txt")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    r#"{"cacheControl":"public, max-age=3600","metadata":{"author":"saikat"}}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let patched: Value = serde_json::from_slice(&body_bytes(resp).await).unwrap();
    assert_eq!(patched["cacheControl"], "public, max-age=3600");
    assert_eq!(patched["metadata"]["author"], "saikat");

    // 7. List with delimiter=/
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/v0/b/demo-app.appspot.com/o?delimiter=%2F")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let listed: Value = serde_json::from_slice(&body_bytes(resp).await).unwrap();
    assert_eq!(listed["prefixes"][0], "images/");
    assert_eq!(listed["items"].as_array().unwrap().len(), 0);

    // 8. DELETE object
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri("/v0/b/demo-app.appspot.com/o/images%2Fhello.txt")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn test_multipart_upload_and_local_quota_enforcement() {
    // Cap storage at 20 bytes
    let (app, _dir) = test_app(20, 15);

    let boundary = "flamebaze_boundary_123";
    let payload = format!(
        "--{boundary}\r\nContent-Type: application/json\r\n\r\n{{\"name\":\"docs/a.txt\",\"contentType\":\"text/plain\",\"metadata\":{{\"env\":\"test\"}}}}\r\n--{boundary}\r\nContent-Type: text/plain\r\n\r\n1234567890\r\n--{boundary}--\r\n"
    );

    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v0/b/myproj.appspot.com/o?uploadType=multipart")
                .header(
                    header::CONTENT_TYPE,
                    format!("multipart/related; boundary={boundary}"),
                )
                .body(Body::from(payload))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let meta: Value = serde_json::from_slice(&body_bytes(resp).await).unwrap();
    assert_eq!(meta["name"], "docs/a.txt");
    assert_eq!(meta["size"], "10");
    assert_eq!(meta["metadata"]["env"], "test");

    // Exceed max_storage_bytes (10 + 12 = 22 > 20) -> 507
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v0/b/myproj.appspot.com/o?uploadType=media&name=docs/b.txt")
                .body(Body::from("123456789012"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::INSUFFICIENT_STORAGE);

    // Exceed max_file_size_bytes (16 > 15) -> 413
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v0/b/myproj.appspot.com/o?uploadType=media&name=docs/c.txt")
                .body(Body::from("1234567890123456"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::PAYLOAD_TOO_LARGE);
}

#[tokio::test]
async fn test_path_traversal_rejected() {
    let (app, _dir) = test_app(1024, 1024);
    let resp = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v0/b/myproj.appspot.com/o?uploadType=media&name=..%2Fsecret.txt")
                .body(Body::from("nope"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
}
