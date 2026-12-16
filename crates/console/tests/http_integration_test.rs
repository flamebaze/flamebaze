use axum::{
    body::{to_bytes, Body},
    http::{header, Request, StatusCode},
};
use flamebaze_console::{
    admin_store::AdminStore,
    config::ConsoleConfig,
    http::{create_router, ratelimit::RateLimiter, AppState},
};
use std::sync::{Arc, Mutex};
use tempfile::tempdir;
use tower::ServiceExt;

fn setup_router() -> (axum::Router, AdminStore, tempfile::TempDir) {
    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("admin.db");
    let store = AdminStore::new(&db_path).expect("admin store");

    let cfg = ConsoleConfig {
        data_dir: dir.path().to_path_buf(),
        ..ConsoleConfig::default()
    };

    let state = AppState {
        config: cfg,
        store: store.clone(),
        rate_limiter: Arc::new(Mutex::new(RateLimiter::new())),
    };

    (create_router(state), store, dir)
}

async fn read_json(res: axum::response::Response) -> serde_json::Value {
    let bytes = to_bytes(res.into_body(), usize::MAX).await.unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

fn extract_session_cookie(res: &axum::response::Response) -> Option<String> {
    res.headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .find_map(|cookie| {
            cookie
                .split(';')
                .next()
                .filter(|kv| kv.starts_with("flamebaze_session="))
                .map(str::to_string)
        })
}

#[tokio::test]
async fn test_bootstrap_auth_and_rate_limit() {
    let (app, store, _dir) = setup_router();

    // Before admin exists: has_admin = false
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/config")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let cfg = read_json(res).await;
    assert_eq!(cfg["has_admin"], false);

    // Create admin
    store
        .create_admin("admin", "supersecurepass123", "superadmin")
        .unwrap();

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/config")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(read_json(res).await["has_admin"], true);

    // /api/me without cookie -> 401
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/me")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);

    // Rate-limit lockout after 5 failed attempts from a dedicated IP
    for _ in 0..5 {
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/login")
                    .header(header::CONTENT_TYPE, "application/json")
                    .header("x-forwarded-for", "10.0.0.99")
                    .body(Body::from(r#"{"username":"admin","password":"wrong"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }

    // 6th attempt from same IP -> 429 Too Many Requests
    let locked_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/login")
                .header(header::CONTENT_TYPE, "application/json")
                .header("x-forwarded-for", "10.0.0.99")
                .body(Body::from(
                    r#"{"username":"admin","password":"supersecurepass123"}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(locked_res.status(), StatusCode::TOO_MANY_REQUESTS);

    // Valid login from another IP
    let login_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/login")
                .header(header::CONTENT_TYPE, "application/json")
                .header("x-forwarded-for", "10.0.0.100")
                .body(Body::from(
                    r#"{"username":"admin","password":"supersecurepass123"}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(login_res.status(), StatusCode::OK);
    let cookie = extract_session_cookie(&login_res).expect("session cookie");

    // /api/me with cookie -> 200
    let me_res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/me")
                .header(header::COOKIE, &cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(me_res.status(), StatusCode::OK);
    assert_eq!(read_json(me_res).await["username"], "admin");

    // /api/logout invalidates session
    let logout_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/logout")
                .header(header::COOKIE, &cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(logout_res.status(), StatusCode::OK);

    let after_logout = app
        .oneshot(
            Request::builder()
                .uri("/api/me")
                .header(header::COOKIE, &cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(after_logout.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn test_apps_crud_and_auth_admin_endpoints() {
    let (app, store, _dir) = setup_router();
    store
        .create_admin("admin", "supersecurepass123", "superadmin")
        .unwrap();

    // Unauthenticated -> 401
    let unauth = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/apps")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

    // Login
    let login_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/login")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    r#"{"username":"admin","password":"supersecurepass123"}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let cookie = extract_session_cookie(&login_res).unwrap();

    // Create app
    let create_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/apps")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::COOKIE, &cookie)
                .body(Body::from(r#"{"name":"Demo","project_id":"demo"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(create_res.status(), StatusCode::CREATED);
    let created = read_json(create_res).await;
    assert_eq!(created["project_id"], "demo");

    // List, get, secrets
    let list_res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/apps")
                .header(header::COOKIE, &cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(list_res.status(), StatusCode::OK);
    assert_eq!(
        read_json(list_res).await["apps"].as_array().unwrap().len(),
        1
    );

    let get_res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/apps/demo")
                .header(header::COOKIE, &cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(get_res.status(), StatusCode::OK);

    let secrets_res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/apps/demo/secrets")
                .header(header::COOKIE, &cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(secrets_res.status(), StatusCode::OK);
    assert_eq!(read_json(secrets_res).await["projectId"], "demo");

    // Auth providers GET & PUT
    let prov_put = app
        .clone()
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri("/api/apps/demo/auth/providers")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::COOKIE, &cookie)
                .body(Body::from(
                    r#"{"email_password_enabled":true,"email_enumeration_protection":false,"google_enabled":true,"google_client_id":"cid","google_client_secret":"csec","phone_password_enabled":true,"phone_otp_enabled":false}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(prov_put.status(), StatusCode::OK);
    assert_eq!(read_json(prov_put).await["google_client_id"], "cid");

    let prov_get = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/apps/demo/auth/providers")
                .header(header::COOKIE, &cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(prov_get.status(), StatusCode::OK);
    assert_eq!(read_json(prov_get).await["email_password_enabled"], true);

    // Auth users POST, GET, PATCH, reset-password, DELETE
    let user_create = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/apps/demo/auth/users")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::COOKIE, &cookie)
                .body(Body::from(
                    r#"{"email":"u@example.com","password":"password123","display_name":"User"}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(user_create.status(), StatusCode::CREATED);
    let uid = read_json(user_create).await["uid"]
        .as_str()
        .unwrap()
        .to_string();

    let users_list = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/apps/demo/auth/users?q=u@example.com")
                .header(header::COOKIE, &cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(users_list.status(), StatusCode::OK);
    assert_eq!(read_json(users_list).await["total"], 1);

    let patch_user = app
        .clone()
        .oneshot(
            Request::builder()
                .method("PATCH")
                .uri(format!("/api/apps/demo/auth/users/{}", uid))
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::COOKIE, &cookie)
                .body(Body::from(r#"{"disabled":true}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(patch_user.status(), StatusCode::OK);
    assert_eq!(read_json(patch_user).await["disabled"], true);

    let reset_pw = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/apps/demo/auth/users/{}/reset-password", uid))
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::COOKIE, &cookie)
                .body(Body::from(r#"{"password":"newpassword123"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(reset_pw.status(), StatusCode::OK);

    let del_user = app
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri(format!("/api/apps/demo/auth/users/{}", uid))
                .header(header::COOKIE, &cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(del_user.status(), StatusCode::OK);
}

#[tokio::test]
async fn test_spa_fallback_and_healthz() {
    let (app, _, _dir) = setup_router();

    let health = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/healthz")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(health.status(), StatusCode::OK);

    let root = app
        .clone()
        .oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert!(matches!(
        root.status(),
        StatusCode::OK | StatusCode::NOT_FOUND
    ));

    let spa = app
        .oneshot(
            Request::builder()
                .uri("/apps/demo/auth")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    // 200 when Angular UI is built & embedded, or 404 placeholder in minimal CI without UI build
    assert!(matches!(
        spa.status(),
        StatusCode::OK | StatusCode::NOT_FOUND
    ));
}
