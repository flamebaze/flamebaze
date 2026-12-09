use crate::error::StorageError;
use async_trait::async_trait;
use rand::RngCore;
use std::path::{Component, Path, PathBuf};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt, SeekFrom};

/// Abstraction over object byte storage (local filesystem, S3, R2, etc.).
#[async_trait]
pub trait StorageBackend: Send + Sync {
    async fn put_object(&self, bucket: &str, key: &str, data: &[u8]) -> Result<(), StorageError>;
    async fn get_object(&self, bucket: &str, key: &str) -> Result<Vec<u8>, StorageError>;
    async fn get_range(
        &self,
        bucket: &str,
        key: &str,
        start: u64,
        end_inclusive: u64,
    ) -> Result<Vec<u8>, StorageError>;
    async fn delete_object(&self, bucket: &str, key: &str) -> Result<(), StorageError>;
    async fn available_disk_bytes(&self) -> Option<u64>;
}

#[derive(Debug, Clone)]
pub struct LocalBackend {
    root_dir: PathBuf,
}

impl LocalBackend {
    pub fn new(root_dir: impl AsRef<Path>) -> Result<Self, StorageError> {
        let root_dir = root_dir.as_ref().to_path_buf();
        std::fs::create_dir_all(&root_dir)?;
        Ok(Self { root_dir })
    }

    fn resolve_path(&self, bucket: &str, key: &str) -> Result<PathBuf, StorageError> {
        validate_segment(bucket, "bucket")?;
        let rel_key = validate_object_key(key)?;
        // Folder placeholder keys ending with '/' are stored under a sentinel file
        // so creating `foo/` does not collide with an object named `foo`.
        let file_rel = if key.ends_with('/') {
            rel_key.join(".folder_placeholder")
        } else {
            rel_key
        };
        Ok(self.root_dir.join(bucket).join(file_rel))
    }
}

pub fn validate_segment(value: &str, label: &str) -> Result<(), StorageError> {
    if value.is_empty()
        || value.contains('\0')
        || value.contains('/')
        || value.contains('\\')
        || value == "."
        || value == ".."
    {
        return Err(StorageError::BadRequest(format!("Invalid {label} name")));
    }
    Ok(())
}

pub fn validate_object_key(key: &str) -> Result<PathBuf, StorageError> {
    if key.is_empty() || key.contains('\0') || key.starts_with('/') || key.starts_with('\\') {
        return Err(StorageError::BadRequest("Invalid object path".to_string()));
    }
    let mut rel = PathBuf::new();
    for comp in Path::new(key).components() {
        match comp {
            Component::Normal(part) => rel.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(StorageError::BadRequest(
                    "Path traversal is not allowed".to_string(),
                ));
            }
        }
    }
    if rel.as_os_str().is_empty() {
        return Err(StorageError::BadRequest("Invalid object path".to_string()));
    }
    Ok(rel)
}

#[async_trait]
impl StorageBackend for LocalBackend {
    async fn put_object(&self, bucket: &str, key: &str, data: &[u8]) -> Result<(), StorageError> {
        let dest = self.resolve_path(bucket, key)?;
        if let Some(parent) = dest.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }

        let mut rand_bytes = [0u8; 8];
        rand::thread_rng().fill_bytes(&mut rand_bytes);
        let tmp_name = format!(".tmp.{}", hex::encode(rand_bytes));
        let tmp_path = dest.parent().unwrap_or(&self.root_dir).join(tmp_name);

        let mut file = tokio::fs::File::create(&tmp_path).await?;
        file.write_all(data).await?;
        file.flush().await?;
        drop(file);

        tokio::fs::rename(&tmp_path, &dest).await?;
        Ok(())
    }

    async fn get_object(&self, bucket: &str, key: &str) -> Result<Vec<u8>, StorageError> {
        let path = self.resolve_path(bucket, key)?;
        match tokio::fs::read(&path).await {
            Ok(bytes) => Ok(bytes),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                Err(StorageError::NotFound(format!("Object '{key}' not found")))
            }
            Err(e) => Err(StorageError::Internal(e.to_string())),
        }
    }

    async fn get_range(
        &self,
        bucket: &str,
        key: &str,
        start: u64,
        end_inclusive: u64,
    ) -> Result<Vec<u8>, StorageError> {
        if end_inclusive < start {
            return Err(StorageError::RangeNotSatisfiable(
                "Invalid byte range".to_string(),
            ));
        }
        let path = self.resolve_path(bucket, key)?;
        let mut file = match tokio::fs::File::open(&path).await {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(StorageError::NotFound(format!("Object '{key}' not found")));
            }
            Err(e) => return Err(StorageError::Internal(e.to_string())),
        };

        let len = (end_inclusive - start + 1) as usize;
        file.seek(SeekFrom::Start(start)).await?;
        let mut buf = vec![0u8; len];
        let n = file.read_exact(&mut buf).await.map_err(|e| {
            if e.kind() == std::io::ErrorKind::UnexpectedEof {
                StorageError::RangeNotSatisfiable("Requested range exceeds object size".to_string())
            } else {
                StorageError::Internal(e.to_string())
            }
        })?;
        buf.truncate(n);
        Ok(buf)
    }

    async fn delete_object(&self, bucket: &str, key: &str) -> Result<(), StorageError> {
        let path = self.resolve_path(bucket, key)?;
        match tokio::fs::remove_file(&path).await {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(StorageError::Internal(e.to_string())),
        }
    }

    async fn available_disk_bytes(&self) -> Option<u64> {
        #[cfg(unix)]
        {
            let output = tokio::process::Command::new("df")
                .arg("-Pk")
                .arg(&self.root_dir)
                .output()
                .await
                .ok()?;
            if !output.status.success() {
                return None;
            }
            let stdout = String::from_utf8_lossy(&output.stdout);
            let line = stdout.lines().nth(1)?;
            let cols: Vec<&str> = line.split_whitespace().collect();
            let avail_kb: u64 = cols.get(3)?.parse().ok()?;
            Some(avail_kb.saturating_mul(1024))
        }
        #[cfg(not(unix))]
        {
            None
        }
    }
}
