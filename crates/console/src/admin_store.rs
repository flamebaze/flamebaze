use argon2::{
    password_hash::{rand_core::OsRng, PasswordHash, PasswordHasher, PasswordVerifier, SaltString},
    Argon2,
};
use rand::RngCore;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone)]
pub struct AdminRecord {
    pub id: String,
    pub username: String,
    pub password_hash: String,
    pub role: String,
    pub created_at: String,
    pub disabled: bool,
}

#[derive(Debug, Clone)]
pub struct AdminSummary {
    pub id: String,
    pub username: String,
    pub role: String,
    pub created_at: String,
    pub disabled: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct AppRecord {
    pub id: String,
    pub name: String,
    pub project_id: String,
    pub api_key: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuthProvidersConfig {
    pub email_password_enabled: bool,
    pub email_enumeration_protection: bool,
    pub google_enabled: bool,
    pub google_client_id: String,
    pub google_client_secret: String,
    pub phone_password_enabled: bool,
    pub phone_otp_enabled: bool,
    pub updated_at: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct UpdateAuthProvidersInput {
    pub email_password_enabled: bool,
    pub email_enumeration_protection: bool,
    pub google_enabled: bool,
    #[serde(default)]
    pub google_client_id: String,
    #[serde(default)]
    pub google_client_secret: String,
    pub phone_password_enabled: bool,
    pub phone_otp_enabled: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct AppUserRecord {
    pub uid: String,
    pub app_id: String,
    pub email: Option<String>,
    pub phone: Option<String>,
    pub display_name: Option<String>,
    pub providers: Vec<String>,
    pub disabled: bool,
    pub created_at: String,
    pub last_sign_in_at: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CreateAppUserInput {
    pub email: Option<String>,
    pub phone: Option<String>,
    pub password: Option<String>,
    pub display_name: Option<String>,
    pub provider: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PaginatedAppUsers {
    pub users: Vec<AppUserRecord>,
    pub total: usize,
    pub page: usize,
    pub page_size: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageRulesRecord {
    pub rules_text: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageUsageSummary {
    pub total_bytes: u64,
    pub object_count: u64,
    pub provider: String,
    pub max_storage_bytes: u64,
}

#[derive(Clone)]
pub struct AdminStore {
    conn: Arc<Mutex<Connection>>,
}

impl AdminStore {
    fn get_conn(&self) -> anyhow::Result<std::sync::MutexGuard<'_, Connection>> {
        self.conn
            .lock()
            .map_err(|e| anyhow::anyhow!("Admin database lock poisoned: {}", e))
    }

    pub fn new(db_path: &Path) -> anyhow::Result<Self> {
        if let Some(parent) = db_path.parent() {
            std::fs::create_dir_all(parent)?;
        }

        let conn = Connection::open(db_path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.pragma_update(None, "busy_timeout", 5000)?;

        let store = Self {
            conn: Arc::new(Mutex::new(conn)),
        };
        store.run_migrations()?;
        Ok(store)
    }

    fn run_migrations(&self) -> anyhow::Result<()> {
        let conn = self.get_conn()?;

        conn.execute(
            "CREATE TABLE IF NOT EXISTS console_schema_version (
                version INTEGER PRIMARY KEY,
                applied_at TEXT NOT NULL
            );",
            [],
        )?;

        let mut stmt = conn.prepare("SELECT MAX(version) FROM console_schema_version")?;
        let current_version: Option<i64> = stmt.query_row([], |row| row.get(0)).unwrap_or(None);
        let version = current_version.unwrap_or(0);

        if version < 1 {
            conn.execute_batch(
                "CREATE TABLE IF NOT EXISTS admins (
                    id TEXT PRIMARY KEY,
                    username TEXT UNIQUE NOT NULL,
                    password_hash TEXT NOT NULL,
                    role TEXT NOT NULL,
                    created_at TEXT NOT NULL,
                    disabled INTEGER NOT NULL DEFAULT 0
                );

                CREATE TABLE IF NOT EXISTS admin_sessions (
                    id TEXT PRIMARY KEY,
                    admin_id TEXT NOT NULL,
                    session_hash TEXT UNIQUE NOT NULL,
                    expires_at TEXT NOT NULL,
                    ip TEXT,
                    user_agent TEXT,
                    FOREIGN KEY(admin_id) REFERENCES admins(id) ON DELETE CASCADE
                );

                CREATE TABLE IF NOT EXISTS admin_tokens (
                    id TEXT PRIMARY KEY,
                    admin_id TEXT NOT NULL,
                    name TEXT NOT NULL,
                    token_hash TEXT UNIQUE NOT NULL,
                    expires_at TEXT,
                    last_used TEXT,
                    FOREIGN KEY(admin_id) REFERENCES admins(id) ON DELETE CASCADE
                );

                INSERT INTO console_schema_version (version, applied_at)
                VALUES (1, datetime('now'));",
            )?;
        }

        if version < 2 {
            conn.execute_batch(
                "CREATE TABLE IF NOT EXISTS apps (
                    id TEXT PRIMARY KEY,
                    name TEXT NOT NULL,
                    project_id TEXT UNIQUE NOT NULL,
                    api_key TEXT NOT NULL,
                    created_at TEXT NOT NULL
                );

                INSERT INTO console_schema_version (version, applied_at)
                VALUES (2, datetime('now'));",
            )?;
        }

        if version < 3 {
            conn.execute_batch(
                "CREATE TABLE IF NOT EXISTS app_auth_providers (
                    app_id TEXT PRIMARY KEY,
                    email_password_enabled INTEGER NOT NULL DEFAULT 0,
                    email_enumeration_protection INTEGER NOT NULL DEFAULT 1,
                    google_enabled INTEGER NOT NULL DEFAULT 0,
                    google_client_id TEXT NOT NULL DEFAULT '',
                    google_client_secret TEXT NOT NULL DEFAULT '',
                    phone_password_enabled INTEGER NOT NULL DEFAULT 0,
                    phone_otp_enabled INTEGER NOT NULL DEFAULT 0,
                    updated_at TEXT NOT NULL,
                    FOREIGN KEY(app_id) REFERENCES apps(id) ON DELETE CASCADE
                );

                CREATE TABLE IF NOT EXISTS users (
                    uid TEXT PRIMARY KEY,
                    app_id TEXT NOT NULL,
                    email TEXT,
                    email_verified INTEGER NOT NULL DEFAULT 0,
                    phone_number TEXT,
                    display_name TEXT,
                    photo_url TEXT,
                    providers TEXT NOT NULL DEFAULT '[]',
                    disabled INTEGER NOT NULL DEFAULT 0,
                    valid_since TEXT NOT NULL DEFAULT '0',
                    created_at TEXT NOT NULL,
                    last_login_at TEXT,
                    password_hash TEXT
                );

                CREATE INDEX IF NOT EXISTS idx_users_app_id ON users(app_id);
                CREATE UNIQUE INDEX IF NOT EXISTS idx_users_app_email
                    ON users(app_id, email) WHERE email IS NOT NULL;
                CREATE UNIQUE INDEX IF NOT EXISTS idx_users_app_phone
                    ON users(app_id, phone_number) WHERE phone_number IS NOT NULL;
                CREATE INDEX IF NOT EXISTS idx_users_app_created
                    ON users(app_id, created_at DESC);

                INSERT INTO console_schema_version (version, applied_at)
                VALUES (3, datetime('now'));",
            )?;
        }

        if version < 4 {
            conn.execute_batch(
                "CREATE TABLE IF NOT EXISTS app_storage_rules (
                    app_id TEXT PRIMARY KEY,
                    rules_text TEXT NOT NULL,
                    updated_at TEXT NOT NULL,
                    FOREIGN KEY(app_id) REFERENCES apps(id) ON DELETE CASCADE
                );

                INSERT INTO console_schema_version (version, applied_at)
                VALUES (4, datetime('now'));",
            )?;
        }

        Ok(())
    }

    pub fn count_admins(&self) -> anyhow::Result<usize> {
        let conn = self.get_conn()?;
        let count: i64 = conn.query_row("SELECT COUNT(*) FROM admins", [], |row| row.get(0))?;
        Ok(count as usize)
    }

    pub fn hash_password(password: &str) -> anyhow::Result<String> {
        let salt = SaltString::generate(&mut OsRng);
        let argon2 = Argon2::default();
        let hash = argon2
            .hash_password(password.as_bytes(), &salt)
            .map_err(|e| anyhow::anyhow!("Argon2 hash error: {}", e))?
            .to_string();
        Ok(hash)
    }

    pub fn verify_password(password: &str, hash: &str) -> bool {
        let parsed_hash = match PasswordHash::new(hash) {
            Ok(h) => h,
            Err(_) => return false,
        };
        Argon2::default()
            .verify_password(password.as_bytes(), &parsed_hash)
            .is_ok()
    }

    fn hash_token(token: &str) -> String {
        let mut hasher = Sha256::new();
        hasher.update(token.as_bytes());
        hex::encode(hasher.finalize())
    }

    pub fn create_admin(
        &self,
        username: &str,
        password: &str,
        role: &str,
    ) -> anyhow::Result<AdminRecord> {
        if password.len() < 10 {
            anyhow::bail!("Password must be at least 10 characters long");
        }
        let password_hash = Self::hash_password(password)?;
        let id = flamebaze_common::generate_id("adm");
        let now = chrono_now();

        let conn = self.get_conn()?;
        conn.execute(
            "INSERT INTO admins (id, username, password_hash, role, created_at, disabled)
             VALUES (?1, ?2, ?3, ?4, ?5, 0)",
            params![id, username, password_hash, role, now],
        )?;

        Ok(AdminRecord {
            id,
            username: username.to_string(),
            password_hash,
            role: role.to_string(),
            created_at: now,
            disabled: false,
        })
    }

    pub fn reset_password(&self, username: &str, new_password: &str) -> anyhow::Result<()> {
        if new_password.len() < 10 {
            anyhow::bail!("Password must be at least 10 characters long");
        }
        let new_hash = Self::hash_password(new_password)?;

        let conn = self.get_conn()?;
        let mut stmt = conn.prepare("SELECT id FROM admins WHERE username = ?1")?;
        let admin_id: String = stmt
            .query_row(params![username], |row| row.get(0))
            .map_err(|_| anyhow::anyhow!("Administrator '{}' not found", username))?;

        conn.execute(
            "UPDATE admins SET password_hash = ?1 WHERE id = ?2",
            params![new_hash, admin_id],
        )?;
        conn.execute(
            "DELETE FROM admin_sessions WHERE admin_id = ?1",
            params![admin_id],
        )?;
        conn.execute(
            "DELETE FROM admin_tokens WHERE admin_id = ?1",
            params![admin_id],
        )?;

        Ok(())
    }

    pub fn list_admins(&self) -> anyhow::Result<Vec<AdminSummary>> {
        let conn = self.get_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, username, role, created_at, disabled FROM admins ORDER BY created_at ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            let disabled_int: i32 = row.get(4)?;
            Ok(AdminSummary {
                id: row.get(0)?,
                username: row.get(1)?,
                role: row.get(2)?,
                created_at: row.get(3)?,
                disabled: disabled_int != 0,
            })
        })?;

        let mut list = Vec::new();
        for r in rows {
            list.push(r?);
        }
        Ok(list)
    }

    pub fn authenticate(
        &self,
        username: &str,
        password: &str,
    ) -> anyhow::Result<Option<AdminRecord>> {
        let conn = self.get_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, username, password_hash, role, created_at, disabled
             FROM admins WHERE username = ?1",
        )?;

        let res = stmt.query_row(params![username], |row| {
            let disabled_int: i32 = row.get(5)?;
            Ok(AdminRecord {
                id: row.get(0)?,
                username: row.get(1)?,
                password_hash: row.get(2)?,
                role: row.get(3)?,
                created_at: row.get(4)?,
                disabled: disabled_int != 0,
            })
        });

        match res {
            Ok(record) => {
                if record.disabled {
                    return Ok(None);
                }
                if Self::verify_password(password, &record.password_hash) {
                    Ok(Some(record))
                } else {
                    Ok(None)
                }
            }
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(anyhow::anyhow!(
                "Database error during authentication: {}",
                e
            )),
        }
    }

    pub fn create_session(
        &self,
        admin_id: &str,
        ip: Option<&str>,
        user_agent: Option<&str>,
        ttl_seconds: i64,
    ) -> anyhow::Result<String> {
        let mut raw_bytes = [0u8; 32];
        rand::thread_rng().fill_bytes(&mut raw_bytes);
        let token = hex::encode(raw_bytes);
        let session_hash = Self::hash_token(&token);
        let id = flamebaze_common::generate_id("sess");
        let expires_at = (epoch_secs() + ttl_seconds as u64).to_string();

        let conn = self.get_conn()?;
        conn.execute(
            "INSERT INTO admin_sessions (id, admin_id, session_hash, expires_at, ip, user_agent)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![id, admin_id, session_hash, expires_at, ip, user_agent],
        )?;

        Ok(token)
    }

    pub fn verify_session(&self, token: &str) -> anyhow::Result<Option<AdminRecord>> {
        let session_hash = Self::hash_token(token);
        let now = epoch_secs();

        let conn = self.get_conn()?;
        let mut stmt = conn.prepare(
            "SELECT a.id, a.username, a.password_hash, a.role, a.created_at, a.disabled, s.expires_at, s.id
             FROM admin_sessions s
             JOIN admins a ON s.admin_id = a.id
             WHERE s.session_hash = ?1",
        )?;

        let row = stmt.query_row(params![session_hash], |row| {
            let disabled_int: i32 = row.get(5)?;
            let expires_at_str: String = row.get(6)?;
            let sess_id: String = row.get(7)?;
            Ok((
                AdminRecord {
                    id: row.get(0)?,
                    username: row.get(1)?,
                    password_hash: row.get(2)?,
                    role: row.get(3)?,
                    created_at: row.get(4)?,
                    disabled: disabled_int != 0,
                },
                expires_at_str,
                sess_id,
            ))
        });

        match row {
            Ok((admin, expires_at_str, sess_id)) => {
                let expires_at = expires_at_str.parse::<u64>().unwrap_or(0);
                if expires_at < now {
                    let _ =
                        conn.execute("DELETE FROM admin_sessions WHERE id = ?1", params![sess_id]);
                    return Ok(None);
                }
                if admin.disabled {
                    return Ok(None);
                }
                Ok(Some(admin))
            }
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(anyhow::anyhow!("Session verification error: {}", e)),
        }
    }

    pub fn delete_session(&self, token: &str) -> anyhow::Result<()> {
        let session_hash = Self::hash_token(token);
        let conn = self.get_conn()?;
        conn.execute(
            "DELETE FROM admin_sessions WHERE session_hash = ?1",
            params![session_hash],
        )?;
        Ok(())
    }

    pub fn list_apps(&self) -> anyhow::Result<Vec<AppRecord>> {
        let conn = self.get_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, name, project_id, api_key, created_at FROM apps ORDER BY created_at DESC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(AppRecord {
                id: row.get(0)?,
                name: row.get(1)?,
                project_id: row.get(2)?,
                api_key: row.get(3)?,
                created_at: row.get(4)?,
            })
        })?;

        let mut apps = Vec::new();
        for row in rows {
            apps.push(row?);
        }
        Ok(apps)
    }

    pub fn create_app(&self, name: &str, project_id: Option<&str>) -> anyhow::Result<AppRecord> {
        let mut rand_bytes = [0u8; 16];
        OsRng.fill_bytes(&mut rand_bytes);
        let id = format!(
            "1:{}:web:{}",
            u32::from_be_bytes([rand_bytes[0], rand_bytes[1], rand_bytes[2], rand_bytes[3]]),
            hex::encode(&rand_bytes[4..12])
        );

        let mut key_bytes = [0u8; 16];
        OsRng.fill_bytes(&mut key_bytes);
        let api_key = format!("fb_{}", hex::encode(key_bytes));

        let slug = match project_id.map(str::trim).filter(|s| !s.is_empty()) {
            Some(pid) => pid.to_lowercase(),
            None => {
                let base: String = name
                    .to_lowercase()
                    .chars()
                    .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
                    .collect();
                let trimmed = base.trim_matches('-');
                let prefix = if trimmed.is_empty() { "app" } else { trimmed };
                format!("{}-{}", prefix, hex::encode(&rand_bytes[12..15]))
            }
        };

        let created_at = chrono_now();
        let conn = self.get_conn()?;
        conn.execute(
            "INSERT INTO apps (id, name, project_id, api_key, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![id, name, slug, api_key, created_at],
        )?;

        Ok(AppRecord {
            id,
            name: name.to_string(),
            project_id: slug,
            api_key,
            created_at,
        })
    }

    pub fn get_app(&self, id: &str) -> anyhow::Result<Option<AppRecord>> {
        let conn = self.get_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, name, project_id, api_key, created_at FROM apps WHERE id = ?1 OR project_id = ?1",
        )?;
        let mut rows = stmt.query_map(params![id], |row| {
            Ok(AppRecord {
                id: row.get(0)?,
                name: row.get(1)?,
                project_id: row.get(2)?,
                api_key: row.get(3)?,
                created_at: row.get(4)?,
            })
        })?;

        if let Some(row) = rows.next() {
            Ok(Some(row?))
        } else {
            Ok(None)
        }
    }

    pub fn get_auth_providers(&self, app_id: &str) -> anyhow::Result<AuthProvidersConfig> {
        let conn = self.get_conn()?;
        let row = conn
            .query_row(
                "SELECT email_password_enabled, email_enumeration_protection, google_enabled,
                        google_client_id, google_client_secret, phone_password_enabled,
                        phone_otp_enabled, updated_at
                 FROM app_auth_providers WHERE app_id = ?1",
                params![app_id],
                |row| {
                    Ok(AuthProvidersConfig {
                        email_password_enabled: row.get::<_, i64>(0)? != 0,
                        email_enumeration_protection: row.get::<_, i64>(1)? != 0,
                        google_enabled: row.get::<_, i64>(2)? != 0,
                        google_client_id: row.get(3)?,
                        google_client_secret: row.get(4)?,
                        phone_password_enabled: row.get::<_, i64>(5)? != 0,
                        phone_otp_enabled: row.get::<_, i64>(6)? != 0,
                        updated_at: row.get(7)?,
                    })
                },
            )
            .optional()?;

        Ok(row.unwrap_or_else(|| AuthProvidersConfig {
            email_password_enabled: false,
            email_enumeration_protection: true,
            google_enabled: false,
            google_client_id: String::new(),
            google_client_secret: String::new(),
            phone_password_enabled: false,
            phone_otp_enabled: false,
            updated_at: chrono_now(),
        }))
    }

    pub fn upsert_auth_providers(
        &self,
        app_id: &str,
        input: &UpdateAuthProvidersInput,
    ) -> anyhow::Result<AuthProvidersConfig> {
        let updated_at = chrono_now();
        let conn = self.get_conn()?;
        conn.execute(
            "INSERT INTO app_auth_providers (
                app_id, email_password_enabled, email_enumeration_protection,
                google_enabled, google_client_id, google_client_secret,
                phone_password_enabled, phone_otp_enabled, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(app_id) DO UPDATE SET
                email_password_enabled = excluded.email_password_enabled,
                email_enumeration_protection = excluded.email_enumeration_protection,
                google_enabled = excluded.google_enabled,
                google_client_id = excluded.google_client_id,
                google_client_secret = excluded.google_client_secret,
                phone_password_enabled = excluded.phone_password_enabled,
                phone_otp_enabled = excluded.phone_otp_enabled,
                updated_at = excluded.updated_at",
            params![
                app_id,
                input.email_password_enabled as i64,
                input.email_enumeration_protection as i64,
                input.google_enabled as i64,
                input.google_client_id.trim(),
                input.google_client_secret.trim(),
                input.phone_password_enabled as i64,
                input.phone_otp_enabled as i64,
                updated_at,
            ],
        )?;

        Ok(AuthProvidersConfig {
            email_password_enabled: input.email_password_enabled,
            email_enumeration_protection: input.email_enumeration_protection,
            google_enabled: input.google_enabled,
            google_client_id: input.google_client_id.trim().to_string(),
            google_client_secret: input.google_client_secret.trim().to_string(),
            phone_password_enabled: input.phone_password_enabled,
            phone_otp_enabled: input.phone_otp_enabled,
            updated_at,
        })
    }

    pub fn list_app_users(
        &self,
        app_id: &str,
        search: Option<&str>,
        page: usize,
        page_size: usize,
    ) -> anyhow::Result<PaginatedAppUsers> {
        let page = page.max(1);
        let page_size = page_size.clamp(1, 100);
        let offset = (page - 1) * page_size;
        let query = search.map(str::trim).filter(|s| !s.is_empty());

        let conn = self.get_conn()?;
        let (total, users) = if let Some(q) = query {
            let pattern = format!("%{}%", q);
            let total: i64 = conn.query_row(
                "SELECT COUNT(*) FROM users
                 WHERE app_id = ?1
                   AND (uid LIKE ?2 OR COALESCE(email, '') LIKE ?2 OR COALESCE(phone_number, '') LIKE ?2 OR COALESCE(display_name, '') LIKE ?2)",
                params![app_id, pattern],
                |row| row.get(0),
            )?;

            let mut stmt = conn.prepare(
                "SELECT uid, app_id, email, phone_number, display_name, providers, disabled, created_at, last_login_at
                 FROM users
                 WHERE app_id = ?1
                   AND (uid LIKE ?2 OR COALESCE(email, '') LIKE ?2 OR COALESCE(phone_number, '') LIKE ?2 OR COALESCE(display_name, '') LIKE ?2)
                 ORDER BY created_at DESC
                 LIMIT ?3 OFFSET ?4",
            )?;
            let rows = stmt.query_map(
                params![app_id, pattern, page_size as i64, offset as i64],
                map_app_user_row,
            )?;
            let mut list = Vec::new();
            for row in rows {
                list.push(row?);
            }
            (total as usize, list)
        } else {
            let total: i64 = conn.query_row(
                "SELECT COUNT(*) FROM users WHERE app_id = ?1",
                params![app_id],
                |row| row.get(0),
            )?;

            let mut stmt = conn.prepare(
                "SELECT uid, app_id, email, phone_number, display_name, providers, disabled, created_at, last_login_at
                 FROM users
                 WHERE app_id = ?1
                 ORDER BY created_at DESC
                 LIMIT ?2 OFFSET ?3",
            )?;
            let rows = stmt.query_map(
                params![app_id, page_size as i64, offset as i64],
                map_app_user_row,
            )?;
            let mut list = Vec::new();
            for row in rows {
                list.push(row?);
            }
            (total as usize, list)
        };

        Ok(PaginatedAppUsers {
            users,
            total,
            page,
            page_size,
        })
    }

    pub fn create_app_user(
        &self,
        app_id: &str,
        input: CreateAppUserInput,
    ) -> anyhow::Result<AppUserRecord> {
        let email = input
            .email
            .map(|s| s.trim().to_lowercase())
            .filter(|s| !s.is_empty());
        let phone = input
            .phone
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let display_name = input
            .display_name
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        if email.is_none() && phone.is_none() {
            anyhow::bail!("Either email or phone number is required");
        }

        let password_hash = match input.password.as_deref().map(str::trim) {
            Some(pw) if !pw.is_empty() => {
                if pw.len() < 6 {
                    anyhow::bail!("Password must be at least 6 characters");
                }
                Some(Self::hash_password(pw)?)
            }
            _ => None,
        };

        let mut providers = Vec::new();
        if let Some(p) = input
            .provider
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            providers.push(p.to_string());
        } else {
            if email.is_some() {
                providers.push("password".to_string());
            }
            if phone.is_some() {
                providers.push("phone".to_string());
            }
        }

        let mut rand_bytes = [0u8; 14];
        OsRng.fill_bytes(&mut rand_bytes);
        let uid = hex::encode(rand_bytes);
        let created_at = chrono_now();
        let providers_json = serde_json::to_string(&providers)?;

        let conn = self.get_conn()?;
        conn.execute(
            "INSERT INTO users (uid, app_id, email, email_verified, phone_number, password_hash, display_name, providers, disabled, valid_since, created_at, last_login_at)
             VALUES (?1, ?2, ?3, 0, ?4, ?5, ?6, ?7, 0, ?8, ?8, NULL)",
            params![
                uid,
                app_id,
                email,
                phone,
                password_hash,
                display_name,
                providers_json,
                created_at,
            ],
        )?;

        Ok(AppUserRecord {
            uid,
            app_id: app_id.to_string(),
            email,
            phone,
            display_name,
            providers,
            disabled: false,
            created_at,
            last_sign_in_at: None,
        })
    }

    pub fn set_app_user_disabled(
        &self,
        app_id: &str,
        uid: &str,
        disabled: bool,
    ) -> anyhow::Result<Option<AppUserRecord>> {
        let conn = self.get_conn()?;
        let updated = conn.execute(
            "UPDATE users SET disabled = ?1 WHERE app_id = ?2 AND uid = ?3",
            params![disabled as i64, app_id, uid],
        )?;
        if updated == 0 {
            return Ok(None);
        }

        let user = conn
            .query_row(
                "SELECT uid, app_id, email, phone_number, display_name, providers, disabled, created_at, last_login_at
                 FROM users WHERE app_id = ?1 AND uid = ?2",
                params![app_id, uid],
                map_app_user_row,
            )
            .optional()?;
        Ok(user)
    }

    pub fn reset_app_user_password(
        &self,
        app_id: &str,
        uid: &str,
        new_password: &str,
    ) -> anyhow::Result<bool> {
        let pw = new_password.trim();
        if pw.len() < 6 {
            anyhow::bail!("Password must be at least 6 characters");
        }
        let hash = Self::hash_password(pw)?;
        let conn = self.get_conn()?;
        let updated = conn.execute(
            "UPDATE users SET password_hash = ?1 WHERE app_id = ?2 AND uid = ?3",
            params![hash, app_id, uid],
        )?;
        Ok(updated > 0)
    }

    pub fn delete_app_user(&self, app_id: &str, uid: &str) -> anyhow::Result<bool> {
        let conn = self.get_conn()?;
        let deleted = conn.execute(
            "DELETE FROM users WHERE app_id = ?1 AND uid = ?2",
            params![app_id, uid],
        )?;
        Ok(deleted > 0)
    }

    pub fn get_storage_rules(&self, app_id: &str) -> anyhow::Result<StorageRulesRecord> {
        let conn = self.get_conn()?;
        let row = conn
            .query_row(
                "SELECT rules_text, updated_at FROM app_storage_rules WHERE app_id = ?1",
                params![app_id],
                |row| {
                    Ok(StorageRulesRecord {
                        rules_text: row.get(0)?,
                        updated_at: row.get(1)?,
                    })
                },
            )
            .optional()?;

        Ok(row.unwrap_or_else(|| StorageRulesRecord {
            rules_text: DEFAULT_STORAGE_RULES.to_string(),
            updated_at: chrono_now(),
        }))
    }

    pub fn upsert_storage_rules(
        &self,
        app_id: &str,
        rules_text: &str,
    ) -> anyhow::Result<StorageRulesRecord> {
        let updated_at = chrono_now();
        let conn = self.get_conn()?;
        conn.execute(
            "INSERT INTO app_storage_rules (app_id, rules_text, updated_at)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(app_id) DO UPDATE SET
                rules_text = excluded.rules_text,
                updated_at = excluded.updated_at",
            params![app_id, rules_text, updated_at],
        )?;
        Ok(StorageRulesRecord {
            rules_text: rules_text.to_string(),
            updated_at,
        })
    }

    pub fn get_storage_usage(
        &self,
        data_dir: &Path,
        project_id: &str,
    ) -> anyhow::Result<StorageUsageSummary> {
        let mut provider = "local".to_string();
        let mut max_storage_bytes: u64 = 10 * 1024 * 1024 * 1024;

        {
            let conn = self.get_conn()?;
            if let Ok(Some((prov, max_b))) = conn
                .query_row(
                    "SELECT provider, max_storage_bytes FROM storage_settings WHERE id = 1",
                    [],
                    |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)? as u64)),
                )
                .optional()
            {
                provider = prov;
                max_storage_bytes = max_b;
            }
        }

        let mut total_bytes: u64 = 0;
        let mut object_count: u64 = 0;
        let storage_db = data_dir.join("storage").join("storage.db");
        if storage_db.exists() {
            if let Ok(s_conn) = Connection::open(&storage_db) {
                if let Ok((bytes, count)) = s_conn.query_row(
                    "SELECT COALESCE(SUM(o.size), 0), COUNT(o.name)
                     FROM objects o
                     INNER JOIN buckets b ON o.bucket = b.name
                     WHERE b.project_id = ?1",
                    params![project_id],
                    |row| Ok((row.get::<_, i64>(0)? as u64, row.get::<_, i64>(1)? as u64)),
                ) {
                    total_bytes = bytes;
                    object_count = count;
                }
            }
        }

        Ok(StorageUsageSummary {
            total_bytes,
            object_count,
            provider,
            max_storage_bytes,
        })
    }
}

const DEFAULT_STORAGE_RULES: &str = "rules_version = '2';\nservice firebase.storage {\n  match /b/{bucket}/o {\n    match /{allPaths=**} {\n      allow read, write: if request.auth != null;\n    }\n  }\n}\n";

fn map_app_user_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<AppUserRecord> {
    let providers_raw: String = row.get(5)?;
    let providers: Vec<String> = serde_json::from_str(&providers_raw).unwrap_or_default();
    Ok(AppUserRecord {
        uid: row.get(0)?,
        app_id: row.get(1)?,
        email: row.get(2)?,
        phone: row.get(3)?,
        display_name: row.get(4)?,
        providers,
        disabled: row.get::<_, i64>(6)? != 0,
        created_at: row.get(7)?,
        last_sign_in_at: row.get(8)?,
    })
}

fn epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn chrono_now() -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    format!("{}", now)
}
