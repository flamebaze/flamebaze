use serde::{Deserialize, Serialize};
use std::path::Path;

pub const DEFAULT_MAX_STORAGE_BYTES: u64 = 10 * 1024 * 1024 * 1024; // 10 GiB
pub const DEFAULT_MAX_FILE_SIZE_BYTES: u64 = 100 * 1024 * 1024; // 100 MiB
pub const DEFAULT_MIN_FREE_DISK_BYTES: u64 = 1024 * 1024 * 1024; // 1 GiB

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StorageConfig {
    #[serde(default = "default_host")]
    pub host: String,
    #[serde(default = "default_port")]
    pub port: u16,
    #[serde(default = "default_data_dir")]
    pub data_dir: String,
    #[serde(default = "default_provider")]
    pub provider: String,
    #[serde(default = "default_max_storage_bytes")]
    pub max_storage_bytes: u64,
    #[serde(default = "default_max_file_size_bytes")]
    pub max_file_size_bytes: u64,
    #[serde(default = "default_min_free_disk_bytes")]
    pub min_free_disk_bytes: u64,
    #[serde(default)]
    pub endpoint_url: Option<String>,
    #[serde(default = "default_region")]
    pub region: String,
    #[serde(default)]
    pub backing_bucket: Option<String>,
    #[serde(default)]
    pub access_key_id: Option<String>,
    #[serde(default)]
    pub secret_access_key: Option<String>,
}

fn default_host() -> String {
    "0.0.0.0".to_string()
}

fn default_port() -> u16 {
    9199
}

fn default_data_dir() -> String {
    "./data".to_string()
}

fn default_provider() -> String {
    "local".to_string()
}

fn default_max_storage_bytes() -> u64 {
    DEFAULT_MAX_STORAGE_BYTES
}

fn default_max_file_size_bytes() -> u64 {
    DEFAULT_MAX_FILE_SIZE_BYTES
}

fn default_min_free_disk_bytes() -> u64 {
    DEFAULT_MIN_FREE_DISK_BYTES
}

fn default_region() -> String {
    "us-east-1".to_string()
}

impl Default for StorageConfig {
    fn default() -> Self {
        Self {
            host: default_host(),
            port: default_port(),
            data_dir: default_data_dir(),
            provider: default_provider(),
            max_storage_bytes: default_max_storage_bytes(),
            max_file_size_bytes: default_max_file_size_bytes(),
            min_free_disk_bytes: default_min_free_disk_bytes(),
            endpoint_url: None,
            region: default_region(),
            backing_bucket: None,
            access_key_id: None,
            secret_access_key: None,
        }
    }
}

impl StorageConfig {
    pub fn load(config_path: Option<&Path>) -> anyhow::Result<Self> {
        let mut config = Self::default();

        #[derive(Deserialize)]
        struct FileConfig {
            general: Option<GeneralSection>,
            storage: Option<ServiceSection>,
        }

        #[derive(Deserialize)]
        struct GeneralSection {
            data_dir: Option<String>,
        }

        #[derive(Deserialize)]
        struct ServiceSection {
            host: Option<String>,
            port: Option<u16>,
            data_dir: Option<String>,
            provider: Option<String>,
            max_storage_bytes: Option<u64>,
            max_file_size_bytes: Option<u64>,
            min_free_disk_bytes: Option<u64>,
            endpoint_url: Option<String>,
            region: Option<String>,
            backing_bucket: Option<String>,
            access_key_id: Option<String>,
            secret_access_key: Option<String>,
        }

        if let Some(file_cfg) = flamebaze_common::config::load_config::<FileConfig>(config_path)? {
            if let Some(gen) = file_cfg.general {
                if let Some(dir) = gen.data_dir {
                    config.data_dir = dir;
                }
            }
            if let Some(sec) = file_cfg.storage {
                if let Some(h) = sec.host {
                    config.host = h;
                }
                if let Some(p) = sec.port {
                    config.port = p;
                }
                if let Some(d) = sec.data_dir {
                    config.data_dir = d;
                }
                if let Some(prov) = sec.provider {
                    config.provider = prov;
                }
                if let Some(max_b) = sec.max_storage_bytes {
                    config.max_storage_bytes = max_b;
                }
                if let Some(max_f) = sec.max_file_size_bytes {
                    config.max_file_size_bytes = max_f;
                }
                if let Some(min_free) = sec.min_free_disk_bytes {
                    config.min_free_disk_bytes = min_free;
                }
                if let Some(ep) = sec.endpoint_url {
                    config.endpoint_url = Some(ep);
                }
                if let Some(reg) = sec.region {
                    config.region = reg;
                }
                if let Some(bb) = sec.backing_bucket {
                    config.backing_bucket = Some(bb);
                }
                if let Some(ak) = sec.access_key_id {
                    config.access_key_id = Some(ak);
                }
                if let Some(sk) = sec.secret_access_key {
                    config.secret_access_key = Some(sk);
                }
            }
        }

        if let Ok(host_env) = std::env::var("FLAMEBAZE_HOST") {
            config.host = host_env;
        }
        if let Ok(port_env) = std::env::var("FLAMEBAZE_STORAGE_PORT") {
            if let Ok(p) = port_env.parse::<u16>() {
                config.port = p;
            }
        }
        if let Ok(dir_env) = std::env::var("FLAMEBAZE_DATA_DIR") {
            config.data_dir = dir_env;
        }
        if let Ok(prov_env) = std::env::var("FLAMEBAZE_STORAGE_PROVIDER") {
            config.provider = prov_env;
        }
        if let Ok(max_env) = std::env::var("FLAMEBAZE_STORAGE_MAX_BYTES") {
            if let Ok(v) = max_env.parse::<u64>() {
                config.max_storage_bytes = v;
            }
        }
        if let Ok(max_f_env) = std::env::var("FLAMEBAZE_STORAGE_MAX_FILE_BYTES") {
            if let Ok(v) = max_f_env.parse::<u64>() {
                config.max_file_size_bytes = v;
            }
        }
        if let Ok(min_free_env) = std::env::var("FLAMEBAZE_STORAGE_MIN_FREE_BYTES") {
            if let Ok(v) = min_free_env.parse::<u64>() {
                config.min_free_disk_bytes = v;
            }
        }
        if let Ok(ep_env) = std::env::var("FLAMEBAZE_STORAGE_ENDPOINT_URL") {
            if !ep_env.trim().is_empty() {
                config.endpoint_url = Some(ep_env);
            }
        }
        if let Ok(reg_env) = std::env::var("FLAMEBAZE_STORAGE_REGION") {
            if !reg_env.trim().is_empty() {
                config.region = reg_env;
            }
        }
        if let Ok(bb_env) = std::env::var("FLAMEBAZE_STORAGE_BACKING_BUCKET") {
            if !bb_env.trim().is_empty() {
                config.backing_bucket = Some(bb_env);
            }
        }
        if let Ok(ak_env) = std::env::var("FLAMEBAZE_STORAGE_ACCESS_KEY_ID") {
            if !ak_env.trim().is_empty() {
                config.access_key_id = Some(ak_env);
            }
        }
        if let Ok(sk_env) = std::env::var("FLAMEBAZE_STORAGE_SECRET_ACCESS_KEY") {
            if !sk_env.trim().is_empty() {
                config.secret_access_key = Some(sk_env);
            }
        }

        Ok(config)
    }
}
