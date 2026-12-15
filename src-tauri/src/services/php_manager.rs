use crate::config::paths;
use crate::error::AppError;
use crate::services::download_manager::DownloadManager;
use crate::services::utils;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use tauri::{AppHandle, Emitter};

const PHP_VERSIONS: &[&str] = &["8.1", "8.2", "8.3", "8.4"];

/// php.ini directives that load code or run commands; not settable from the UI.
const INI_DENYLIST: &[&str] = &[
    "extension",
    "zend_extension",
    "extension_dir",
    "auto_prepend_file",
    "auto_append_file",
    "sendmail_path",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PhpVersion {
    pub version: String,
    pub installed: bool,
    pub running: bool,
    pub port: u16,
    pub pid: Option<u32>,
    pub path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PhpIniDirective {
    pub key: String,
    pub value: String,
    pub section: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PhpExtension {
    pub name: String,
    pub enabled: bool,
    pub builtin: bool,
}

pub struct PhpManager;

impl PhpManager {
    // --- macOS: Homebrew-based paths ---

    #[cfg(target_os = "macos")]
    fn get_php_prefix(version: &str) -> PathBuf {
        utils::get_brew_prefix()
            .join("opt")
            .join(format!("php@{}", version))
    }

    #[cfg(target_os = "macos")]
    fn get_php_binary(version: &str) -> PathBuf {
        Self::get_php_prefix(version).join("bin").join("php")
    }

    #[cfg(target_os = "macos")]
    fn get_php_fpm_binary(version: &str) -> PathBuf {
        Self::get_php_prefix(version).join("sbin").join("php-fpm")
    }

    #[cfg(target_os = "macos")]
    fn get_php_ini_path(version: &str) -> PathBuf {
        utils::get_brew_prefix()
            .join("etc")
            .join("php")
            .join(version)
            .join("php.ini")
    }

    #[cfg(target_os = "macos")]
    fn is_installed_via_brew(version: &str) -> bool {
        let php_bin = Self::get_php_binary(version);
        php_bin.exists()
    }

    // --- Windows: Direct binary download paths ---

    #[cfg(target_os = "windows")]
    fn get_version_dir(version: &str) -> PathBuf {
        paths::get_php_dir().join(version)
    }

    #[cfg(target_os = "windows")]
    fn get_php_binary(version: &str) -> PathBuf {
        Self::get_version_dir(version).join("php.exe")
    }

    #[cfg(target_os = "windows")]
    fn get_php_fpm_binary(version: &str) -> PathBuf {
        Self::get_version_dir(version).join("php-cgi.exe")
    }

    #[cfg(target_os = "windows")]
    fn get_php_ini_path(version: &str) -> PathBuf {
        Self::get_version_dir(version).join("php.ini")
    }

    // --- Fallback for other platforms ---

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    fn get_version_dir(version: &str) -> PathBuf {
        paths::get_php_dir().join(version)
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    fn get_php_binary(version: &str) -> PathBuf {
        Self::get_version_dir(version).join("bin").join("php")
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    fn get_php_fpm_binary(version: &str) -> PathBuf {
        Self::get_version_dir(version).join("sbin").join("php-fpm")
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    fn get_php_ini_path(version: &str) -> PathBuf {
        Self::get_version_dir(version).join("lib").join("php.ini")
    }

    // --- Common paths ---

    fn get_fpm_pid_path(version: &str) -> PathBuf {
        paths::get_data_dir()
            .join("data")
            .join(format!("php-fpm-{}.pid", version))
    }

    fn get_fpm_log_path(version: &str) -> PathBuf {
        paths::get_logs_dir().join(format!("php-fpm-{}.log", version))
    }

    // --- Downloads (Windows only) ---

    /// Zip file name on windows.php.net and its SHA-256 (from releases.json).
    /// Bump the patch version and the hash together.
    #[cfg(target_os = "windows")]
    fn get_download(version: &str) -> (&'static str, &'static str) {
        match version {
            "8.1" => ("php-8.1.34-nts-Win32-vs16-x64.zip", "9cfe246cb144076c16f5913a3ef88a474c3dd7e60f0f0c8bb95faf68674016cc"),
            "8.2" => ("php-8.2.36-nts-Win32-vs16-x64.zip", "0b541b7e9db3c55b9324f3f1f30f084a340657d1b57ca4f7a3acaca6b2e8a799"),
            "8.4" => ("php-8.4.28-nts-Win32-vs17-x64.zip", "c1f9280588b7b6ad7b518969022f0b0175f106fab9d0639ad0e4ce7cd47ac1ed"),
            _ => ("php-8.3.37-nts-Win32-vs16-x64.zip", "38808a798485e1c0938dfcce7e942131415fc6c7834f83a5a85a4c4edb5539d6"),
        }
    }

    // --- emit helper ---

    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    fn emit_progress(app: &AppHandle, id: &str, status: &str, message: &str) {
        let _ = app.emit(
            "download-progress",
            DownloadManager::progress(id, 0, None, if status == "completed" || status == "extracting" { 100.0 } else { 0.0 }, status, Some(message.to_string())),
        );
    }

    // --- Core functions ---

    /// Reject anything that isn't a supported version: the string is used in paths
    /// (`remove_dir_all`), brew formula names and service ids.
    pub fn validate_version(version: &str) -> Result<(), AppError> {
        if PHP_VERSIONS.contains(&version) {
            Ok(())
        } else {
            Err(AppError::Config(format!("Unsupported PHP version: {}", version)))
        }
    }

    pub fn list_versions() -> Vec<PhpVersion> {
        PHP_VERSIONS
            .iter()
            .map(|v| {
                let installed = Self::get_php_binary(v).exists();
                let pid_file = Self::get_fpm_pid_path(v);
                let (running, pid) = if installed {
                    utils::read_pid_file(&pid_file)
                } else {
                    (false, None)
                };

                let path = if installed {
                    Self::get_php_binary(v)
                        .parent()
                        .and_then(|p| p.parent())
                        .map(|p| p.to_string_lossy().to_string())
                } else {
                    None
                };

                PhpVersion {
                    version: v.to_string(),
                    installed,
                    running,
                    port: utils::php_version_to_port(v),
                    pid,
                    path,
                }
            })
            .collect()
    }

    // --- macOS: Install via Homebrew ---

    #[cfg(target_os = "macos")]
    pub async fn install_version(app: &AppHandle, version: &str) -> Result<PhpVersion, AppError> {
        Self::validate_version(version)?;
        if Self::is_installed_via_brew(version) {
            return Err(AppError::Service(format!(
                "PHP {} is already installed",
                version
            )));
        }

        utils::ensure_homebrew()?;

        let dl_id = format!("php-{}", version);

        // Tap shivammathur/php
        Self::emit_progress(app, &dl_id, "extracting", "Tapping shivammathur/php...");
        let tap = utils::run_blocking(|| {
            Command::new(utils::brew_path())
                .args(["tap", "shivammathur/php"])
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .output()
        })
        .await?
        .map_err(|e| AppError::Process(format!("Failed to tap: {}", e)))?;

        if !tap.status.success() {
            let stderr = String::from_utf8_lossy(&tap.stderr);
            if !stderr.contains("already tapped") {
                let msg = format!("brew tap failed: {}", stderr.chars().take(500).collect::<String>());
                Self::emit_progress(app, &dl_id, "failed", &msg);
                return Err(AppError::Process(msg));
            }
        }

        // Install PHP
        Self::emit_progress(app, &dl_id, "extracting", &format!("Installing PHP {} via Homebrew...", version));
        let formula = format!("shivammathur/php/php@{}", version);
        let install = utils::run_blocking(move || {
            Command::new(utils::brew_path())
                .args(["install", &formula])
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .output()
        })
        .await?
        .map_err(|e| {
            let msg = format!("brew install failed: {}", e);
            Self::emit_progress(app, &dl_id, "failed", &msg);
            AppError::Process(msg)
        })?;

        // Check result by binary existence, not exit code
        // brew may return non-zero for warnings that don't prevent installation
        if !Self::get_php_binary(version).exists() {
            let stderr = String::from_utf8_lossy(&install.stderr);
            let stdout = String::from_utf8_lossy(&install.stdout);
            let msg = format!(
                "PHP {} installation failed: {}",
                version,
                format!("{} {}", stdout, stderr).chars().take(500).collect::<String>()
            );
            Self::emit_progress(app, &dl_id, "failed", &msg);
            return Err(AppError::Process(msg));
        }

        // Setup custom FPM pool config with our port
        Self::ensure_fpm_pool_config(version)?;

        Self::emit_progress(app, &dl_id, "completed", &format!("PHP {} installed", version));

        Ok(PhpVersion {
            version: version.to_string(),
            installed: true,
            running: false,
            port: utils::php_version_to_port(version),
            pid: None,
            path: Self::get_php_binary(version)
                .parent()
                .and_then(|p| p.parent())
                .map(|p| p.to_string_lossy().to_string()),
        })
    }

    // --- Windows: Install via direct download ---

    #[cfg(target_os = "windows")]
    pub async fn install_version(app: &AppHandle, version: &str) -> Result<PhpVersion, AppError> {
        Self::validate_version(version)?;
        let version_dir = Self::get_version_dir(version);
        if version_dir.exists() {
            return Err(AppError::Service(format!(
                "PHP {} is already installed",
                version
            )));
        }

        let (file, sha256) = Self::get_download(version);
        let archive_path = paths::get_php_dir().join(format!("php-{}.zip", version));
        let dl_id = format!("php-{}", version);
        let base = "https://windows.php.net/downloads/releases";

        // php.net moves a release to archives/ as soon as a newer patch ships
        // (the old hard-coded URLs all ended up 404). Same file, same hash.
        let mut result = DownloadManager::download_file(app, &dl_id, &format!("{}/{}", base, file), &archive_path, Some(sha256))
            .await
            .map(|_| ());
        if result.is_err() {
            result = DownloadManager::download_file(app, &dl_id, &format!("{}/archives/{}", base, file), &archive_path, Some(sha256))
                .await
                .map(|_| ());
        }
        if result.is_ok() {
            result = DownloadManager::extract_zip(app, &format!("php-{}", version), &archive_path, &version_dir).await;
        }
        if let Err(e) = result {
            // A leftover version_dir would make every retry report "already installed"
            let _ = std::fs::remove_dir_all(&version_dir);
            let _ = std::fs::remove_file(&archive_path);
            return Err(e);
        }

        let _ = std::fs::remove_file(&archive_path);
        Self::ensure_php_ini_default(version)?;

        Ok(PhpVersion {
            version: version.to_string(),
            installed: true,
            running: false,
            port: utils::php_version_to_port(version),
            pid: None,
            path: Some(version_dir.to_string_lossy().to_string()),
        })
    }

    // --- Fallback for other platforms ---

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    pub async fn install_version(_app: &AppHandle, _version: &str) -> Result<PhpVersion, AppError> {
        Err(AppError::Service("PHP install not supported on this platform yet".to_string()))
    }

    // --- Remove ---

    #[cfg(target_os = "macos")]
    pub fn remove_version(version: &str) -> Result<(), AppError> {
        Self::validate_version(version)?;
        let _ = Self::stop_fpm(version);
        let formula = format!("shivammathur/php/php@{}", version);
        let output = Command::new(utils::brew_path())
            .args(["uninstall", &formula])
            .output()
            .map_err(|e| AppError::Process(format!("brew uninstall failed: {}", e)))?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(AppError::Process(format!("brew uninstall failed: {}", stderr)));
        }
        log::info!("Removed PHP {} via Homebrew", version);
        Ok(())
    }

    #[cfg(not(target_os = "macos"))]
    pub fn remove_version(version: &str) -> Result<(), AppError> {
        Self::validate_version(version)?;
        let version_dir = Self::get_version_dir(version);
        if !version_dir.exists() {
            return Err(AppError::NotFound(format!(
                "PHP {} is not installed",
                version
            )));
        }
        let _ = Self::stop_fpm(version);
        std::fs::remove_dir_all(&version_dir)?;
        log::info!("Removed PHP {}", version);
        Ok(())
    }

    // --- FPM start/stop ---

    pub fn start_fpm(version: &str) -> Result<(Child, u32), AppError> {
        Self::validate_version(version)?;
        let fpm_bin = Self::get_php_fpm_binary(version);
        if !fpm_bin.exists() {
            return Err(AppError::NotFound(format!(
                "PHP-FPM binary not found for version {}. Path: {}",
                version,
                fpm_bin.display()
            )));
        }

        let port = utils::php_version_to_port(version);

        if let (true, pid) = utils::read_pid_file(&Self::get_fpm_pid_path(version)) {
            return Err(AppError::Service(format!(
                "PHP-FPM {} is already running (PID {})",
                version,
                pid.unwrap_or(0)
            )));
        }

        #[cfg(target_os = "windows")]
        let child = {
            // Windows: php-cgi.exe in FastCGI mode bound to a port
            Command::new(&fpm_bin)
                .arg("-b")
                .arg(format!("127.0.0.1:{}", port))
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| {
                    AppError::Process(format!("Failed to start PHP-CGI {}: {}", version, e))
                })?
        };

        #[cfg(not(target_os = "windows"))]
        let child = {
            // Unix: php-fpm with custom config
            Self::ensure_fpm_pool_config(version)?;
            let lokcaldev_conf = paths::get_data_dir()
                .join("config")
                .join(format!("php-fpm-{}.conf", version));

            Command::new(&fpm_bin)
                .arg("--fpm-config")
                .arg(&lokcaldev_conf)
                .arg("--nodaemonize")
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| {
                    AppError::Process(format!("Failed to start PHP-FPM {}: {}", version, e))
                })?
        };

        let mut child = child;
        let pid = child.id();

        // Write PID file
        let pid_path = Self::get_fpm_pid_path(version);
        let _ = std::fs::write(&pid_path, pid.to_string());

        #[cfg(target_os = "windows")]
        let log_path: Option<PathBuf> = None;
        #[cfg(not(target_os = "windows"))]
        let log_path = Some(Self::get_fpm_log_path(version));
        if let Err(e) = utils::ensure_still_running(
            &mut child,
            &format!("PHP-FPM {}", version),
            log_path.as_deref(),
            std::time::Duration::from_millis(500),
        ) {
            let _ = std::fs::remove_file(&pid_path);
            return Err(e);
        }

        log::info!(
            "Started PHP-FPM {} on port {} (PID: {})",
            version,
            port,
            pid
        );
        Ok((child, pid))
    }

    pub fn stop_fpm(version: &str) -> Result<(), AppError> {
        Self::validate_version(version)?;
        let pid_path = Self::get_fpm_pid_path(version);
        if pid_path.exists() {
            if let Ok(pid_str) = std::fs::read_to_string(&pid_path) {
                if let Ok(pid) = pid_str.trim().parse::<u32>() {
                    // A stale PID (e.g. after a reboot) may now belong to an unrelated process
                    if utils::is_our_process(pid, &["php-fpm", "php-cgi"]) {
                        utils::stop_process(pid, std::time::Duration::from_secs(10));
                    } else {
                        log::info!("PHP-FPM {} PID {} is stale, not signalling it", version, pid);
                    }
                }
            }
            let _ = std::fs::remove_file(&pid_path);
        }
        log::info!("Stopped PHP-FPM {}", version);
        Ok(())
    }

    // --- FPM config: LokcalDev's own config in data dir ---

    #[cfg_attr(target_os = "windows", allow(dead_code))]
    fn ensure_fpm_pool_config(version: &str) -> Result<(), AppError> {
        let config_dir = paths::get_data_dir().join("config");
        std::fs::create_dir_all(&config_dir)?;

        let conf_path = config_dir.join(format!("php-fpm-{}.conf", version));
        let port = utils::php_version_to_port(version);
        let pid_path = Self::get_fpm_pid_path(version);
        let log_path = Self::get_fpm_log_path(version);

        // Always regenerate to ensure correct port
        let content = format!(
            "[global]\n\
             pid = {}\n\
             error_log = {}\n\
             log_level = notice\n\
             daemonize = no\n\
             \n\
             [www]\n\
             listen = 127.0.0.1:{}\n\
             pm = dynamic\n\
             pm.max_children = 5\n\
             pm.start_servers = 2\n\
             pm.min_spare_servers = 1\n\
             pm.max_spare_servers = 3\n",
            pid_path.display(),
            log_path.display(),
            port,
        );
        std::fs::write(&conf_path, content)?;

        Ok(())
    }

    // --- php.ini fallback for Windows ---

    #[allow(dead_code)]
    fn ensure_php_ini_default(version: &str) -> Result<(), AppError> {
        let ini_path = Self::get_php_ini_path(version);
        if let Some(parent) = ini_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        if !ini_path.exists() {
            let mut content = concat!(
                "[PHP]\n",
                "engine = On\n",
                "short_open_tag = Off\n",
                "precision = 14\n",
                "output_buffering = 4096\n",
                "memory_limit = 256M\n",
                "error_reporting = E_ALL\n",
                "display_errors = On\n",
                "display_startup_errors = On\n",
                "log_errors = On\n",
                "post_max_size = 64M\n",
                "default_charset = \"UTF-8\"\n",
                "file_uploads = On\n",
                "upload_max_filesize = 64M\n",
                "max_file_uploads = 20\n",
                "date.timezone = UTC\n",
            )
            .to_string();
            if cfg!(target_os = "windows") {
                // The Windows zip ships no php.ini, so without these no extension loads.
                // Absolute: a relative extension_dir resolves against php-cgi's working dir.
                let ext_dir = ini_path.parent().map(|p| p.join("ext")).unwrap_or_default();
                content.push_str(&format!("extension_dir = \"{}\"\n", utils::to_forward_slash(&ext_dir)));
                for ext in ["mysqli", "pdo_mysql", "mbstring", "openssl", "curl", "fileinfo"] {
                    content.push_str(&format!("extension={}\n", ext));
                }
            }
            std::fs::write(&ini_path, content)?;
        }
        Ok(())
    }

    // --- INI read/write ---

    pub fn get_ini(version: &str) -> Result<Vec<PhpIniDirective>, AppError> {
        Self::validate_version(version)?;
        let ini_path = Self::get_php_ini_path(version);
        if !ini_path.exists() {
            return Ok(Vec::new());
        }

        let content = std::fs::read_to_string(&ini_path)?;
        let mut directives = Vec::new();
        let mut current_section = "PHP".to_string();

        for line in content.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with(';') {
                continue;
            }
            if trimmed.starts_with('[') && trimmed.ends_with(']') {
                current_section = trimmed[1..trimmed.len() - 1].to_string();
                continue;
            }
            if let Some((key, value)) = trimmed.split_once('=') {
                directives.push(PhpIniDirective {
                    key: key.trim().to_string(),
                    value: value.trim().to_string(),
                    section: current_section.clone(),
                });
            }
        }

        Ok(directives)
    }

    pub fn set_ini_directive(version: &str, key: &str, value: &str) -> Result<(), AppError> {
        Self::validate_version(version)?;
        Self::validate_ini_directive(key, value)?;
        let ini_path = Self::get_php_ini_path(version);
        if !ini_path.exists() {
            return Err(AppError::NotFound(format!(
                "php.ini not found for PHP {}",
                version
            )));
        }

        let content = std::fs::read_to_string(&ini_path)?;
        std::fs::write(&ini_path, Self::set_directive_in(&content, key, value))?;
        Ok(())
    }

    fn validate_ini_directive(key: &str, value: &str) -> Result<(), AppError> {
        // A newline in the value would let the caller inject arbitrary extra directives
        let key_ok = !key.is_empty()
            && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.')
            && !INI_DENYLIST.iter().any(|d| d.eq_ignore_ascii_case(key));
        if !key_ok || value.contains(['\n', '\r']) {
            return Err(AppError::Config("Invalid php.ini directive".to_string()));
        }
        Ok(())
    }

    fn set_directive_in(content: &str, key: &str, value: &str) -> String {
        let mut lines: Vec<String> = content.lines().map(|l| l.to_string()).collect();
        let mut found = false;

        for line in &mut lines {
            let trimmed = line.trim();
            if trimmed.starts_with(';') || trimmed.is_empty() || trimmed.starts_with('[') {
                continue;
            }
            if let Some((k, _)) = trimmed.split_once('=') {
                if k.trim() == key {
                    *line = format!("{} = {}", key, value);
                    found = true;
                    break;
                }
            }
        }

        if !found {
            lines.push(format!("{} = {}", key, value));
        }

        lines.join("\n") + "\n"
    }

    // --- Extensions ---

    pub fn list_extensions(version: &str) -> Result<Vec<PhpExtension>, AppError> {
        Self::validate_version(version)?;
        let php_bin = Self::get_php_binary(version);
        if !php_bin.exists() {
            return Err(AppError::NotFound(format!(
                "PHP {} is not installed",
                version
            )));
        }

        let output = Command::new(&php_bin)
            .arg("-m")
            .output()
            .map_err(|e| AppError::Process(format!("Failed to list extensions: {}", e)))?;

        let stdout = String::from_utf8_lossy(&output.stdout);
        let mut extensions = Vec::new();
        let mut in_zend = false;

        for line in stdout.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if trimmed == "[PHP Modules]" {
                in_zend = false;
                continue;
            }
            if trimmed == "[Zend Modules]" {
                in_zend = true;
                continue;
            }
            extensions.push(PhpExtension {
                name: trimmed.to_string(),
                enabled: true,
                builtin: in_zend,
            });
        }

        extensions.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(extensions)
    }

    pub fn toggle_extension(
        version: &str,
        extension: &str,
        enable: bool,
    ) -> Result<(), AppError> {
        Self::validate_version(version)?;
        Self::validate_extension_name(extension)?;
        let ini_path = Self::get_php_ini_path(version);
        if !ini_path.exists() {
            return Err(AppError::NotFound(format!(
                "php.ini not found for PHP {}",
                version
            )));
        }

        let content = std::fs::read_to_string(&ini_path)?;
        std::fs::write(&ini_path, Self::toggle_extension_in(&content, extension, enable))?;
        Ok(())
    }

    /// Only bare extension names: a path would load an arbitrary shared library.
    fn validate_extension_name(extension: &str) -> Result<(), AppError> {
        if extension.is_empty()
            || !extension.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        {
            return Err(AppError::Config("Invalid extension name".to_string()));
        }
        Ok(())
    }

    fn toggle_extension_in(content: &str, extension: &str, enable: bool) -> String {
        let mut lines: Vec<String> = content.lines().map(|l| l.to_string()).collect();
        let ext_line = format!("extension={}", extension);
        let disabled_line = format!(";extension={}", extension);

        let mut found = false;
        for line in &mut lines {
            let trimmed = line.trim();
            if trimmed == ext_line || trimmed == disabled_line {
                *line = if enable {
                    ext_line.clone()
                } else {
                    disabled_line.clone()
                };
                found = true;
                break;
            }
        }

        if !found {
            if enable {
                lines.push(ext_line);
            } else {
                lines.push(disabled_line);
            }
        }

        lines.join("\n") + "\n"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_version_accepts_only_supported() {
        assert!(PhpManager::validate_version("8.3").is_ok());
        for bad in ["8.3 ", "../8.3", "8.5", ""] {
            assert!(PhpManager::validate_version(bad).is_err(), "accepted {:?}", bad);
        }
    }

    #[test]
    fn set_directive_replaces_existing_key() {
        let ini = "[PHP]\n;memory_limit = 1M\nmemory_limit = 128M\nupload_max_filesize = 2M\n";
        assert_eq!(
            PhpManager::set_directive_in(ini, "memory_limit", "256M"),
            "[PHP]\n;memory_limit = 1M\nmemory_limit = 256M\nupload_max_filesize = 2M\n"
        );
    }

    #[test]
    fn set_directive_appends_missing_key() {
        assert_eq!(
            PhpManager::set_directive_in("[PHP]\nengine = On\n", "date.timezone", "UTC"),
            "[PHP]\nengine = On\ndate.timezone = UTC\n"
        );
    }

    #[test]
    fn toggle_extension_off_and_on() {
        let off = PhpManager::toggle_extension_in("[PHP]\nextension=gd\n", "gd", false);
        assert_eq!(off, "[PHP]\n;extension=gd\n");
        assert_eq!(PhpManager::toggle_extension_in(&off, "gd", true), "[PHP]\nextension=gd\n");
    }

    #[test]
    fn ini_inputs_that_load_code_are_rejected() {
        assert!(PhpManager::validate_extension_name("/tmp/x.so").is_err());
        assert!(PhpManager::validate_extension_name("pdo_mysql").is_ok());
        assert!(PhpManager::validate_ini_directive("auto_prepend_file", "/tmp/x.php").is_err());
        assert!(PhpManager::validate_ini_directive("Zend_Extension", "x").is_err());
        assert!(PhpManager::validate_ini_directive("memory_limit\nauto_prepend_file", "x").is_err());
        assert!(PhpManager::validate_ini_directive("memory_limit", "1G\nextension=x").is_err());
        assert!(PhpManager::validate_ini_directive("date.timezone", "UTC").is_ok());
        assert!(PhpManager::validate_ini_directive("disable_functions", "exec").is_ok());
    }
}
