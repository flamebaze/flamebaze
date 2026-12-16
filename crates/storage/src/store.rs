use crate::error::StorageError;
use rand::RngCore;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BucketRecord {
    pub name: String,
    pub project_id: String,
    pub is_default: bool,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ObjectMetadata {
    pub kind: String,
    pub name: String,
    pub bucket: String,
    pub generation: String,
    pub metageneration: String,
    pub content_type: String,
    pub time_created: String,
    pub updated: String,
    pub storage_class: String,
    pub size: String,
    pub md5_hash: String,
    pub etag: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_control: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content_disposition: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content_encoding: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content_language: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub download_tokens: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metadata: Option<BTreeMap<String, String>>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MetadataPatch {
    pub content_type: Option<String>,
    pub cache_control: Option<String>,
    pub content_disposition: Option<String>,
    pub content_encoding: Option<String>,
    pub content_language: Option<String>,
    pub download_tokens: Option<String>,
    pub metadata: Option<BTreeMap<String, String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResumableSession {
    pub upload_id: String,
    pub bucket: String,
    pub object_name: String,
    pub content_type: String,
    pub metadata_patch: MetadataPatch,
    pub bytes_received: u64,
    pub status: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ListObjectsResult {
    pub kind: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub prefixes: Vec<String>,
    pub items: Vec<ObjectMetadata>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_page_token: Option<String>,
}

#[derive(Clone)]
pub struct StorageStore {
    conn: Arc<Mutex<Connection>>,
}

impl StorageStore {
    pub fn open(db_path: impl AsRef<Path>) -> Result<Self, StorageError> {
        if let Some(parent) = db_path.as_ref().parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(db_path).map_err(|e| StorageError::Internal(e.to_string()))?;
        conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
            PRAGMA foreign_keys = ON;
            CREATE TABLE IF NOT EXISTS buckets (
                name TEXT PRIMARY KEY,
                project_id TEXT NOT NULL,
                is_default INTEGER NOT NULL DEFAULT 0,
                created_at TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS objects (
                bucket TEXT NOT NULL,
                name TEXT NOT NULL,
                size INTEGER NOT NULL,
                content_type TEXT NOT NULL,
                cache_control TEXT,
                content_disposition TEXT,
                content_encoding TEXT,
                content_language TEXT,
                md5_hash TEXT NOT NULL,
                etag TEXT NOT NULL,
                download_tokens TEXT,
                custom_metadata TEXT,
                generation INTEGER NOT NULL DEFAULT 1,
                metageneration INTEGER NOT NULL DEFAULT 1,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                PRIMARY KEY (bucket, name)
            );
            CREATE INDEX IF NOT EXISTS idx_objects_bucket_name ON objects(bucket, name);
            CREATE TABLE IF NOT EXISTS resumable_uploads (
                upload_id TEXT PRIMARY KEY,
                bucket TEXT NOT NULL,
                object_name TEXT NOT NULL,
                content_type TEXT NOT NULL,
                metadata_patch TEXT NOT NULL DEFAULT '{}',
                bytes_received INTEGER NOT NULL DEFAULT 0,
                status TEXT NOT NULL DEFAULT 'active',
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );
            ",
        )
        .map_err(|e| StorageError::Internal(e.to_string()))?;

        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    pub fn open_in_memory() -> Result<Self, StorageError> {
        Self::open(":memory:")
    }

    /// Ensures a bucket exists. Default Firebase bucket names (`*.appspot.com` or
    /// `*.firebasestorage.app`) are lazily auto-provisioned so downloaded client
    /// configs work out of the box without manual bucket creation.
    pub fn ensure_bucket(&self, bucket: &str) -> Result<BucketRecord, StorageError> {
        let conn = self.conn.lock().unwrap();
        if let Some(existing) = Self::get_bucket_locked(&conn, bucket)? {
            return Ok(existing);
        }

        if let Some(project_id) = infer_default_project_id(bucket) {
            let now = now_rfc3339();
            conn.execute(
                "INSERT INTO buckets (name, project_id, is_default, created_at) VALUES (?1, ?2, 1, ?3)",
                params![bucket, project_id, now],
            )
            .map_err(|e| StorageError::Internal(e.to_string()))?;
            return Ok(BucketRecord {
                name: bucket.to_string(),
                project_id,
                is_default: true,
                created_at: now,
            });
        }

        Err(StorageError::NotFound(format!(
            "Bucket '{bucket}' does not exist"
        )))
    }

    pub fn create_bucket(
        &self,
        bucket: &str,
        project_id: &str,
    ) -> Result<BucketRecord, StorageError> {
        if bucket.is_empty() || project_id.is_empty() {
            return Err(StorageError::BadRequest(
                "Bucket name and projectId are required".to_string(),
            ));
        }
        let conn = self.conn.lock().unwrap();
        if Self::get_bucket_locked(&conn, bucket)?.is_some() {
            return Err(StorageError::Conflict(format!(
                "Bucket '{bucket}' already exists"
            )));
        }
        let now = now_rfc3339();
        let is_default = infer_default_project_id(bucket).is_some();
        conn.execute(
            "INSERT INTO buckets (name, project_id, is_default, created_at) VALUES (?1, ?2, ?3, ?4)",
            params![bucket, project_id, is_default as i32, now],
        )
        .map_err(|e| StorageError::Internal(e.to_string()))?;

        Ok(BucketRecord {
            name: bucket.to_string(),
            project_id: project_id.to_string(),
            is_default,
            created_at: now,
        })
    }

    pub fn list_buckets(
        &self,
        project_id: Option<&str>,
    ) -> Result<Vec<BucketRecord>, StorageError> {
        let conn = self.conn.lock().unwrap();
        if let Some(pid) = project_id {
            // Auto-provision default bucket for the project if none exists yet.
            let default_name = format!("{pid}.appspot.com");
            if Self::get_bucket_locked(&conn, &default_name)?.is_none() {
                let now = now_rfc3339();
                conn.execute(
                    "INSERT OR IGNORE INTO buckets (name, project_id, is_default, created_at) VALUES (?1, ?2, 1, ?3)",
                    params![default_name, pid, now],
                )
                .map_err(|e| StorageError::Internal(e.to_string()))?;
            }

            let mut stmt = conn
                .prepare("SELECT name, project_id, is_default, created_at FROM buckets WHERE project_id = ?1 ORDER BY is_default DESC, name ASC")
                .map_err(|e| StorageError::Internal(e.to_string()))?;
            let rows = stmt
                .query_map(params![pid], map_bucket_row)
                .map_err(|e| StorageError::Internal(e.to_string()))?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(|e| StorageError::Internal(e.to_string()))
        } else {
            let mut stmt = conn
                .prepare("SELECT name, project_id, is_default, created_at FROM buckets ORDER BY is_default DESC, name ASC")
                .map_err(|e| StorageError::Internal(e.to_string()))?;
            let rows = stmt
                .query_map([], map_bucket_row)
                .map_err(|e| StorageError::Internal(e.to_string()))?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(|e| StorageError::Internal(e.to_string()))
        }
    }

    fn get_bucket_locked(
        conn: &Connection,
        bucket: &str,
    ) -> Result<Option<BucketRecord>, StorageError> {
        conn.query_row(
            "SELECT name, project_id, is_default, created_at FROM buckets WHERE name = ?1",
            params![bucket],
            map_bucket_row,
        )
        .optional()
        .map_err(|e| StorageError::Internal(e.to_string()))
    }

    pub fn total_bytes_used(&self) -> Result<u64, StorageError> {
        let conn = self.conn.lock().unwrap();
        let total: i64 = conn
            .query_row("SELECT COALESCE(SUM(size), 0) FROM objects", [], |row| {
                row.get(0)
            })
            .map_err(|e| StorageError::Internal(e.to_string()))?;
        Ok(total.max(0) as u64)
    }

    pub fn get_object_size(&self, bucket: &str, name: &str) -> Result<Option<u64>, StorageError> {
        let conn = self.conn.lock().unwrap();
        let size: Option<i64> = conn
            .query_row(
                "SELECT size FROM objects WHERE bucket = ?1 AND name = ?2",
                params![bucket, name],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| StorageError::Internal(e.to_string()))?;
        Ok(size.map(|s| s.max(0) as u64))
    }

    pub fn put_object_metadata(
        &self,
        bucket: &str,
        name: &str,
        data: &[u8],
        patch: MetadataPatch,
    ) -> Result<ObjectMetadata, StorageError> {
        let conn = self.conn.lock().unwrap();
        let now = now_rfc3339();
        let digest = hex::encode(Sha256::digest(data));
        let etag = format!("\"{}\"", &digest[..16]);

        let existing: Option<(i64, Option<String>, String)> = conn
            .query_row(
                "SELECT generation, download_tokens, created_at FROM objects WHERE bucket = ?1 AND name = ?2",
                params![bucket, name],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()
            .map_err(|e| StorageError::Internal(e.to_string()))?;

        let (generation, existing_tokens, created_at) = match existing {
            Some((gen_val, toks, c_at)) => (gen_val + 1, toks, c_at),
            None => (1, None, now.clone()),
        };

        let content_type = patch.content_type.unwrap_or_else(|| {
            mime_guess::from_path(name)
                .first_or_octet_stream()
                .essence_str()
                .to_string()
        });
        let download_tokens = patch
            .download_tokens
            .or(existing_tokens)
            .unwrap_or_else(generate_token);
        let custom_json = patch
            .metadata
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .map_err(|e| StorageError::Internal(e.to_string()))?;

        conn.execute(
            "INSERT INTO objects (
                bucket, name, size, content_type, cache_control, content_disposition,
                content_encoding, content_language, md5_hash, etag, download_tokens,
                custom_metadata, generation, metageneration, created_at, updated_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, 1, ?14, ?15)
            ON CONFLICT(bucket, name) DO UPDATE SET
                size = excluded.size,
                content_type = excluded.content_type,
                cache_control = excluded.cache_control,
                content_disposition = excluded.content_disposition,
                content_encoding = excluded.content_encoding,
                content_language = excluded.content_language,
                md5_hash = excluded.md5_hash,
                etag = excluded.etag,
                download_tokens = excluded.download_tokens,
                custom_metadata = excluded.custom_metadata,
                generation = excluded.generation,
                metageneration = 1,
                updated_at = excluded.updated_at",
            params![
                bucket,
                name,
                data.len() as i64,
                content_type,
                patch.cache_control,
                patch.content_disposition,
                patch.content_encoding,
                patch.content_language,
                digest,
                etag,
                download_tokens,
                custom_json,
                generation,
                created_at,
                now,
            ],
        )
        .map_err(|e| StorageError::Internal(e.to_string()))?;

        Self::get_object_locked(&conn, bucket, name)?
            .ok_or_else(|| StorageError::Internal("Failed to read stored metadata".to_string()))
    }

    pub fn get_object_metadata(
        &self,
        bucket: &str,
        name: &str,
    ) -> Result<ObjectMetadata, StorageError> {
        let conn = self.conn.lock().unwrap();
        Self::get_object_locked(&conn, bucket, name)?
            .ok_or_else(|| StorageError::NotFound(format!("Object '{name}' not found")))
    }

    pub fn update_object_metadata(
        &self,
        bucket: &str,
        name: &str,
        patch: MetadataPatch,
        replace: bool,
    ) -> Result<ObjectMetadata, StorageError> {
        let conn = self.conn.lock().unwrap();
        let current = Self::get_object_locked(&conn, bucket, name)?
            .ok_or_else(|| StorageError::NotFound(format!("Object '{name}' not found")))?;

        let content_type = patch.content_type.unwrap_or(current.content_type);
        let cache_control = if replace {
            patch.cache_control
        } else {
            patch.cache_control.or(current.cache_control)
        };
        let content_disposition = if replace {
            patch.content_disposition
        } else {
            patch.content_disposition.or(current.content_disposition)
        };
        let content_encoding = if replace {
            patch.content_encoding
        } else {
            patch.content_encoding.or(current.content_encoding)
        };
        let content_language = if replace {
            patch.content_language
        } else {
            patch.content_language.or(current.content_language)
        };
        let download_tokens = patch.download_tokens.or(current.download_tokens);
        let merged_custom = if replace {
            patch.metadata
        } else {
            match (current.metadata, patch.metadata) {
                (None, None) => None,
                (Some(m), None) => Some(m),
                (None, Some(m)) => Some(m),
                (Some(mut base), Some(updates)) => {
                    for (k, v) in updates {
                        base.insert(k, v);
                    }
                    Some(base)
                }
            }
        };
        let custom_json = merged_custom
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .map_err(|e| StorageError::Internal(e.to_string()))?;
        let now = now_rfc3339();
        let next_meta_gen: i64 = current.metageneration.parse::<i64>().unwrap_or(1) + 1;

        conn.execute(
            "UPDATE objects SET
                content_type = ?1,
                cache_control = ?2,
                content_disposition = ?3,
                content_encoding = ?4,
                content_language = ?5,
                download_tokens = ?6,
                custom_metadata = ?7,
                metageneration = ?8,
                updated_at = ?9
            WHERE bucket = ?10 AND name = ?11",
            params![
                content_type,
                cache_control,
                content_disposition,
                content_encoding,
                content_language,
                download_tokens,
                custom_json,
                next_meta_gen,
                now,
                bucket,
                name,
            ],
        )
        .map_err(|e| StorageError::Internal(e.to_string()))?;

        Self::get_object_locked(&conn, bucket, name)?
            .ok_or_else(|| StorageError::NotFound(format!("Object '{name}' not found")))
    }

    pub fn delete_object_metadata(&self, bucket: &str, name: &str) -> Result<(), StorageError> {
        let conn = self.conn.lock().unwrap();
        let affected = conn
            .execute(
                "DELETE FROM objects WHERE bucket = ?1 AND name = ?2",
                params![bucket, name],
            )
            .map_err(|e| StorageError::Internal(e.to_string()))?;
        if affected == 0 {
            return Err(StorageError::NotFound(format!("Object '{name}' not found")));
        }
        Ok(())
    }

    pub fn list_objects(
        &self,
        bucket: &str,
        prefix: &str,
        delimiter: Option<&str>,
        max_results: usize,
        page_token: Option<&str>,
    ) -> Result<ListObjectsResult, StorageError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn
            .prepare(
                "SELECT bucket, name, size, content_type, cache_control, content_disposition,
                        content_encoding, content_language, md5_hash, etag, download_tokens,
                        custom_metadata, generation, metageneration, created_at, updated_at
                 FROM objects
                 WHERE bucket = ?1 AND name LIKE ?2
                 ORDER BY name ASC",
            )
            .map_err(|e| StorageError::Internal(e.to_string()))?;

        let like_pattern = format!("{}%", escape_like(prefix));
        let rows = stmt
            .query_map(params![bucket, like_pattern], map_object_row)
            .map_err(|e| StorageError::Internal(e.to_string()))?;
        let all: Vec<ObjectMetadata> = rows
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| StorageError::Internal(e.to_string()))?;

        let mut prefixes = BTreeSet::new();
        let mut items = Vec::new();
        let start_after = page_token.unwrap_or("");

        for obj in all {
            if !obj.name.starts_with(prefix) {
                continue;
            }
            if !start_after.is_empty() && obj.name.as_str() <= start_after {
                continue;
            }
            if let Some(delim) = delimiter.filter(|d| !d.is_empty()) {
                let rest = &obj.name[prefix.len()..];
                if let Some(idx) = rest.find(delim) {
                    let folder_prefix = format!("{}{}{}", prefix, &rest[..idx], delim);
                    prefixes.insert(folder_prefix);
                    continue;
                }
            }
            items.push(obj);
        }

        let limit = max_results.clamp(1, 1000);
        let next_page_token = if items.len() > limit {
            items.truncate(limit);
            items.last().map(|o| o.name.clone())
        } else {
            None
        };

        Ok(ListObjectsResult {
            kind: "storage#objects".to_string(),
            prefixes: prefixes.into_iter().collect(),
            items,
            next_page_token,
        })
    }

    fn get_object_locked(
        conn: &Connection,
        bucket: &str,
        name: &str,
    ) -> Result<Option<ObjectMetadata>, StorageError> {
        conn.query_row(
            "SELECT bucket, name, size, content_type, cache_control, content_disposition,
                    content_encoding, content_language, md5_hash, etag, download_tokens,
                    custom_metadata, generation, metageneration, created_at, updated_at
             FROM objects WHERE bucket = ?1 AND name = ?2",
            params![bucket, name],
            map_object_row,
        )
        .optional()
        .map_err(|e| StorageError::Internal(e.to_string()))
    }

    pub fn create_resumable_session(
        &self,
        bucket: &str,
        object_name: &str,
        content_type: &str,
        patch: &MetadataPatch,
    ) -> Result<ResumableSession, StorageError> {
        let mut rand_bytes = [0u8; 16];
        rand::thread_rng().fill_bytes(&mut rand_bytes);
        let upload_id = hex::encode(rand_bytes);
        let now = now_rfc3339();
        let patch_json =
            serde_json::to_string(patch).map_err(|e| StorageError::Internal(e.to_string()))?;

        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO resumable_uploads (
                upload_id, bucket, object_name, content_type, metadata_patch,
                bytes_received, status, created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, 0, 'active', ?6, ?6)",
            params![
                upload_id,
                bucket,
                object_name,
                content_type,
                patch_json,
                now
            ],
        )
        .map_err(|e| StorageError::Internal(e.to_string()))?;

        Ok(ResumableSession {
            upload_id,
            bucket: bucket.to_string(),
            object_name: object_name.to_string(),
            content_type: content_type.to_string(),
            metadata_patch: patch.clone(),
            bytes_received: 0,
            status: "active".to_string(),
            created_at: now.clone(),
            updated_at: now,
        })
    }

    pub fn get_resumable_session(
        &self,
        bucket: &str,
        upload_id: &str,
    ) -> Result<ResumableSession, StorageError> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT upload_id, bucket, object_name, content_type, metadata_patch,
                    bytes_received, status, created_at, updated_at
             FROM resumable_uploads WHERE bucket = ?1 AND upload_id = ?2",
            params![bucket, upload_id],
            |row| {
                let patch_raw: String = row.get(4)?;
                let metadata_patch: MetadataPatch =
                    serde_json::from_str(&patch_raw).unwrap_or_default();
                Ok(ResumableSession {
                    upload_id: row.get(0)?,
                    bucket: row.get(1)?,
                    object_name: row.get(2)?,
                    content_type: row.get(3)?,
                    metadata_patch,
                    bytes_received: row.get::<_, i64>(5)? as u64,
                    status: row.get(6)?,
                    created_at: row.get(7)?,
                    updated_at: row.get(8)?,
                })
            },
        )
        .optional()
        .map_err(|e| StorageError::Internal(e.to_string()))?
        .ok_or_else(|| StorageError::NotFound(format!("Resumable upload '{upload_id}' not found")))
    }

    pub fn update_resumable_progress(
        &self,
        upload_id: &str,
        bytes_received: u64,
        status: &str,
    ) -> Result<(), StorageError> {
        let now = now_rfc3339();
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE resumable_uploads SET bytes_received = ?1, status = ?2, updated_at = ?3
             WHERE upload_id = ?4",
            params![bytes_received as i64, status, now, upload_id],
        )
        .map_err(|e| StorageError::Internal(e.to_string()))?;
        Ok(())
    }

    pub fn delete_resumable_session(
        &self,
        bucket: &str,
        upload_id: &str,
    ) -> Result<bool, StorageError> {
        let conn = self.conn.lock().unwrap();
        let deleted = conn
            .execute(
                "DELETE FROM resumable_uploads WHERE bucket = ?1 AND upload_id = ?2",
                params![bucket, upload_id],
            )
            .map_err(|e| StorageError::Internal(e.to_string()))?;
        Ok(deleted > 0)
    }
}

fn map_bucket_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<BucketRecord> {
    let is_def: i32 = row.get(2)?;
    Ok(BucketRecord {
        name: row.get(0)?,
        project_id: row.get(1)?,
        is_default: is_def != 0,
        created_at: row.get(3)?,
    })
}

fn map_object_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ObjectMetadata> {
    let size: i64 = row.get(2)?;
    let custom_raw: Option<String> = row.get(11)?;
    let metadata: Option<BTreeMap<String, String>> = custom_raw
        .as_deref()
        .and_then(|s| serde_json::from_str(s).ok());
    let generation: i64 = row.get(12)?;
    let metageneration: i64 = row.get(13)?;

    Ok(ObjectMetadata {
        kind: "storage#object".to_string(),
        bucket: row.get(0)?,
        name: row.get(1)?,
        size: size.to_string(),
        content_type: row.get(3)?,
        cache_control: row.get(4)?,
        content_disposition: row.get(5)?,
        content_encoding: row.get(6)?,
        content_language: row.get(7)?,
        md5_hash: row.get(8)?,
        etag: row.get(9)?,
        download_tokens: row.get(10)?,
        metadata,
        generation: generation.to_string(),
        metageneration: metageneration.to_string(),
        time_created: row.get(14)?,
        updated: row.get(15)?,
        storage_class: "STANDARD".to_string(),
    })
}

fn infer_default_project_id(bucket: &str) -> Option<String> {
    bucket
        .strip_suffix(".appspot.com")
        .or_else(|| bucket.strip_suffix(".firebasestorage.app"))
        .filter(|s| !s.is_empty() && !s.contains('/'))
        .map(ToString::to_string)
}

fn escape_like(s: &str) -> String {
    s.replace('%', "\\%").replace('_', "\\_")
}

pub fn generate_token() -> String {
    let mut b = [0u8; 16];
    rand::thread_rng().fill_bytes(&mut b);
    format!(
        "{}-{}-{}-{}-{}",
        hex::encode(&b[0..4]),
        hex::encode(&b[4..6]),
        hex::encode(&b[6..8]),
        hex::encode(&b[8..10]),
        hex::encode(&b[10..16])
    )
}

fn now_rfc3339() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    format!("{secs}")
}
