use flamebaze_console::admin_store::{
    AdminStore, CreateAppUserInput, UpdateAppUserInput, UpdateAuthProvidersInput,
    UpdateStorageSettingsInput,
};
use tempfile::tempdir;

#[test]
fn test_admin_store_crud_and_auth() -> anyhow::Result<()> {
    let dir = tempdir()?;
    let db_path = dir.path().join("flamebaze.db");
    let store = AdminStore::new(&db_path)?;

    assert_eq!(store.count_admins()?, 0);

    let admin = store.create_admin("superadmin", "securepassword123", "superadmin")?;
    assert_eq!(admin.username, "superadmin");
    assert_eq!(store.count_admins()?, 1);

    let auth_ok = store.authenticate("superadmin", "securepassword123")?;
    assert!(auth_ok.is_some());

    let auth_fail = store.authenticate("superadmin", "wrongpassword")?;
    assert!(auth_fail.is_none());

    let session_token = store.create_session(&admin.id, Some("127.0.0.1"), None, 3600)?;
    let verified = store.verify_session(&session_token)?;
    assert!(verified.is_some());
    assert_eq!(verified.unwrap().username, "superadmin");

    store.reset_password("superadmin", "newpassword456")?;
    let old_auth = store.authenticate("superadmin", "securepassword123")?;
    assert!(old_auth.is_none());
    let new_auth = store.authenticate("superadmin", "newpassword456")?;
    assert!(new_auth.is_some());

    let session_after_reset = store.verify_session(&session_token)?;
    assert!(session_after_reset.is_none());

    Ok(())
}

#[test]
fn test_app_auth_providers_and_users_crud() -> anyhow::Result<()> {
    let dir = tempdir()?;
    let db_path = dir.path().join("flamebaze.db");
    let store = AdminStore::new(&db_path)?;

    let app = store.create_app("Demo App", Some("demo-app"))?;

    // Default provider config
    let defaults = store.get_auth_providers(&app.id)?;
    assert!(!defaults.email_password_enabled);
    assert!(defaults.email_enumeration_protection);
    assert!(!defaults.google_enabled);

    // Upsert provider config
    let updated = store.upsert_auth_providers(
        &app.id,
        &UpdateAuthProvidersInput {
            email_password_enabled: true,
            email_enumeration_protection: false,
            google_enabled: true,
            google_client_id: "client-123".to_string(),
            google_client_secret: "secret-456".to_string(),
            phone_password_enabled: true,
            phone_otp_enabled: true,
        },
    )?;
    assert!(updated.email_password_enabled);
    assert!(!updated.email_enumeration_protection);
    assert!(updated.google_enabled);
    assert_eq!(updated.google_client_id, "client-123");

    let fetched = store.get_auth_providers(&app.id)?;
    assert_eq!(fetched.google_client_secret, "secret-456");
    assert!(fetched.phone_otp_enabled);

    // Create users
    let u1 = store.create_app_user(
        &app.id,
        CreateAppUserInput {
            email: Some("Alice@Example.com".to_string()),
            phone: None,
            password: Some("secret123".to_string()),
            display_name: Some("Alice".to_string()),
            provider: None,
        },
    )?;
    assert_eq!(u1.email.as_deref(), Some("alice@example.com"));
    assert_eq!(u1.providers, vec!["password"]);
    assert!(!u1.disabled);

    let u2 = store.create_app_user(
        &app.id,
        CreateAppUserInput {
            email: None,
            phone: Some("+15550100".to_string()),
            password: Some("secret123".to_string()),
            display_name: None,
            provider: Some("phone".to_string()),
        },
    )?;
    assert_eq!(u2.phone.as_deref(), Some("+15550100"));
    assert_eq!(u2.providers, vec!["phone"]);

    // List & search
    let all = store.list_app_users(&app.id, None, 1, 10)?;
    assert_eq!(all.total, 2);
    assert_eq!(all.users.len(), 2);

    let filtered = store.list_app_users(&app.id, Some("alice"), 1, 10)?;
    assert_eq!(filtered.total, 1);
    assert_eq!(filtered.users[0].uid, u1.uid);

    // Disable / Enable
    let disabled = store
        .set_app_user_disabled(&app.id, &u1.uid, true)?
        .expect("user should exist");
    assert!(disabled.disabled);

    // Reset password
    assert!(store.reset_app_user_password(&app.id, &u1.uid, "newpass123")?);
    assert!(store
        .reset_app_user_password(&app.id, &u1.uid, "123")
        .is_err());

    // Delete user
    assert!(store.delete_app_user(&app.id, &u2.uid)?);
    assert!(!store.delete_app_user(&app.id, &u2.uid)?);
    let after_delete = store.list_app_users(&app.id, None, 1, 10)?;
    assert_eq!(after_delete.total, 1);

    // Update user details & custom claims
    let mut claims = serde_json::Map::new();
    claims.insert("role".to_string(), serde_json::json!("editor"));
    let edited = store
        .update_app_user(
            &app.id,
            &u1.uid,
            UpdateAppUserInput {
                disabled: Some(false),
                display_name: Some("Alice Updated".to_string()),
                email: None,
                phone: Some("+15550109".to_string()),
                custom_claims: Some(claims),
            },
        )?
        .expect("updated user");
    assert_eq!(edited.display_name.as_deref(), Some("Alice Updated"));
    assert_eq!(edited.phone.as_deref(), Some("+15550109"));
    assert_eq!(
        edited.custom_claims.get("role"),
        Some(&serde_json::json!("editor"))
    );

    // Authorized domains
    let default_domains = store.get_authorized_domains(&app.id)?;
    assert!(default_domains.contains(&"localhost".to_string()));
    let saved_domains = store.set_authorized_domains(
        &app.id,
        &["localhost".to_string(), "app.example.com".to_string()],
    )?;
    assert_eq!(saved_domains, vec!["app.example.com", "localhost"]);

    Ok(())
}

#[test]
fn test_storage_settings_crud_and_secret_masking() -> anyhow::Result<()> {
    let dir = tempdir()?;
    let db_path = dir.path().join("flamebaze.db");
    let store = AdminStore::new(&db_path)?;

    let defaults = store.get_storage_settings()?;
    assert_eq!(defaults.provider, "local");
    assert!(!defaults.has_secret);

    let saved = store.upsert_storage_settings(UpdateStorageSettingsInput {
        provider: "r2".to_string(),
        max_storage_bytes: 5_000_000,
        max_file_size_bytes: 500_000,
        min_free_disk_bytes: 100_000,
        endpoint_url: "https://acct.r2.cloudflarestorage.com".to_string(),
        region: "".to_string(),
        backing_bucket: "my-bucket".to_string(),
        access_key_id: "AK123".to_string(),
        secret_access_key: Some("supersecret".to_string()),
    })?;
    assert_eq!(saved.provider, "r2");
    assert_eq!(saved.region, "auto");
    assert!(saved.has_secret);

    let json = serde_json::to_value(&saved)?;
    assert!(json.get("secretAccessKey").is_none());
    assert_eq!(json["hasSecret"], true);

    Ok(())
}
