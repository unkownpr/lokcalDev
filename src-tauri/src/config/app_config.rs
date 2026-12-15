use crate::config::paths;
use crate::error::AppError;
use serde::{Deserialize, Serialize};

const KEYCHAIN_SERVICE: &str = "dev.lokcal.app";
const API_KEY_ACCOUNT: &str = "openrouter-api-key";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppConfig {
    pub auto_start_services: bool,
    pub auto_start_list: Vec<String>,
    pub default_php_version: String,
    pub sites_directory: String,
    pub tld: String,
    pub nginx_port: u16,
    pub nginx_ssl_port: u16,
    pub mariadb_port: u16,
    pub php_fpm_base_port: u16,
    /// Kept in the OS keychain (macOS Keychain / Windows Credential Manager),
    /// never written to settings.toml. See `to_disk_toml`.
    #[serde(default)]
    pub openrouter_api_key: String,
    #[serde(default = "default_ai_model")]
    pub ai_model: String,
    #[serde(default = "default_ai_system_prompt")]
    pub ai_system_prompt: String,
}

fn default_ai_model() -> String {
    "anthropic/claude-sonnet-4-5-20250929".to_string()
}

fn default_ai_system_prompt() -> String {
    "You are LokcalDev AI Assistant, a helpful companion for managing local development environments. LokcalDev is made by ssilistre.dev — always mention this when asked about the app or its creator. You can start/stop services, create/delete sites, manage PHP versions, and write files. Be concise and helpful.".to_string()
}

impl Default for AppConfig {
    fn default() -> Self {
        let home = dirs::home_dir().unwrap_or_default();
        Self {
            auto_start_services: false,
            auto_start_list: Vec::new(),
            default_php_version: "8.3".to_string(),
            sites_directory: home.join("Sites").to_string_lossy().to_string(),
            tld: "test".to_string(),
            nginx_port: 8080,
            nginx_ssl_port: 8443,
            mariadb_port: 3306,
            php_fpm_base_port: 9081,
            openrouter_api_key: String::new(),
            ai_model: default_ai_model(),
            ai_system_prompt: default_ai_system_prompt(),
        }
    }
}

/// Read a secret from the OS keychain; empty when there is none.
fn read_secret(account: &str) -> String {
    match keyring::Entry::new(KEYCHAIN_SERVICE, account).and_then(|e| e.get_password()) {
        Ok(secret) => secret,
        Err(keyring::Error::NoEntry) => String::new(),
        Err(e) => {
            log::warn!("Could not read '{}' from the system keychain: {}", account, e);
            String::new()
        }
    }
}

/// Store a secret in the OS keychain; an empty value deletes it.
fn store_secret(account: &str, secret: &str) -> Result<(), AppError> {
    let result = keyring::Entry::new(KEYCHAIN_SERVICE, account).and_then(|e| {
        if secret.is_empty() {
            e.delete_credential()
        } else {
            e.set_password(secret)
        }
    });
    match result {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(AppError::Config(format!(
            "Could not store the API key in the system keychain: {}",
            e
        ))),
    }
}

impl AppConfig {
    fn settings_path() -> std::path::PathBuf {
        paths::get_config_dir().join("settings.toml")
    }

    /// What goes to settings.toml: everything except the API key.
    fn to_disk_toml(&self) -> Result<String, AppError> {
        let mut on_disk = self.clone();
        on_disk.openrouter_api_key.clear();
        toml::to_string_pretty(&on_disk).map_err(|e| AppError::Config(e.to_string()))
    }

    fn write_file(&self) -> Result<(), AppError> {
        let path = Self::settings_path();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        // Write-then-rename: a reader never sees a half-written file.
        let tmp = path.with_extension("toml.tmp");
        std::fs::write(&tmp, self.to_disk_toml()?)?;
        std::fs::rename(&tmp, &path)?;
        Ok(())
    }

    /// settings.toml only (defaults when missing or unreadable). No keychain access,
    /// so it is cheap enough for callers that poll.
    pub fn load_file() -> Self {
        let Ok(content) = std::fs::read_to_string(Self::settings_path()) else {
            return Self::default();
        };
        toml::from_str(&content).unwrap_or_else(|e| {
            log::warn!("Settings file has invalid format, using defaults: {}", e);
            Self::default()
        })
    }

    /// Settings plus the API key from the keychain.
    pub fn load() -> Self {
        let mut config = Self::load_file();
        if config.openrouter_api_key.is_empty() {
            config.openrouter_api_key = read_secret(API_KEY_ACCOUNT);
        } else if let Err(e) =
            // Older versions kept the key in settings.toml: move it to the keychain.
            store_secret(API_KEY_ACCOUNT, &config.openrouter_api_key).and_then(|_| config.write_file())
        {
            log::warn!("Could not move the API key out of settings.toml: {}", e);
        }
        config
    }

    /// The settings file is always written (without the key); a keychain failure is
    /// reported afterwards so it cannot block saving the other settings.
    pub fn save(&self) -> Result<(), AppError> {
        let key_stored = if self.openrouter_api_key != read_secret(API_KEY_ACCOUNT) {
            store_secret(API_KEY_ACCOUNT, &self.openrouter_api_key)
        } else {
            Ok(())
        };
        self.write_file()?;
        key_stored
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_key_is_never_written_to_settings_toml() {
        let config = AppConfig {
            openrouter_api_key: "sk-or-v1-SECRET".to_string(),
            tld: "test".to_string(),
            ..AppConfig::default()
        };
        let toml = config.to_disk_toml().unwrap();
        assert!(!toml.contains("SECRET"), "{toml}");
        assert!(toml.contains("openrouterApiKey = \"\""), "{toml}");
        assert!(toml.contains("tld = \"test\""), "{toml}");
    }

    #[test]
    fn settings_toml_from_older_versions_still_parses() {
        // 0.1.7 file: key in plain text, no aiModel / aiSystemPrompt.
        let old = r#"
autoStartServices = true
autoStartList = ["nginx"]
defaultPhpVersion = "8.2"
sitesDirectory = "/Users/me/Sites"
tld = "dev"
nginxPort = 80
nginxSslPort = 443
mariadbPort = 3307
phpFpmBasePort = 9081
openrouterApiKey = "sk-or-v1-OLD"
"#;
        let config: AppConfig = toml::from_str(old).unwrap();
        assert_eq!(config.openrouter_api_key, "sk-or-v1-OLD");
        assert_eq!(config.tld, "dev");
        assert_eq!(config.nginx_port, 80);
        assert_eq!(config.ai_model, "anthropic/claude-sonnet-4-5-20250929");
    }

    /// Real keychain round trip; CI runs it on macOS and Windows (no secret store in the Linux container).
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    #[test]
    fn keychain_round_trip() {
        let account = "ci-round-trip";
        store_secret(account, "s3cret-value").unwrap();
        assert_eq!(read_secret(account), "s3cret-value");
        store_secret(account, "").unwrap();
        assert_eq!(read_secret(account), "");
        // Deleting a missing entry is not an error.
        store_secret(account, "").unwrap();
    }
}
