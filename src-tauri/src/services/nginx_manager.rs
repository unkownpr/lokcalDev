use crate::config::paths;
use crate::error::AppError;
use crate::services::download_manager::DownloadManager;
use crate::services::utils;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::process::Command;
#[cfg(any(target_os = "macos", target_os = "windows"))]
use std::process::Stdio;
use tauri::{AppHandle, Emitter};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NginxInfo {
    pub installed: bool,
    pub running: bool,
    pub version: Option<String>,
    pub pid: Option<u32>,
    pub port: u16,
    pub ssl_port: u16,
    pub config_path: String,
}

pub struct NginxManager;

impl NginxManager {
    // ── macOS: Homebrew-based paths ──────────────────────────────────

    #[cfg(target_os = "macos")]
    fn get_nginx_binary() -> PathBuf {
        utils::get_brew_prefix().join("opt").join("nginx").join("bin").join("nginx")
    }

    // ── Windows: Direct download paths ──────────────────────────────

    #[cfg(target_os = "windows")]
    fn get_nginx_binary() -> PathBuf {
        paths::get_nginx_dir().join("nginx.exe")
    }

    // ── Fallback ────────────────────────────────────────────────────

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    fn get_nginx_binary() -> PathBuf {
        paths::get_nginx_dir().join("sbin").join("nginx")
    }

    // ── Common paths ────────────────────────────────────────────────

    fn get_config_path() -> PathBuf {
        paths::get_nginx_config_dir().join("nginx.conf")
    }

    fn get_pid_path() -> PathBuf {
        paths::get_nginx_config_dir().join("nginx.pid")
    }

    fn get_log_dir() -> PathBuf {
        paths::get_logs_dir()
    }

    // ── Helpers ─────────────────────────────────────────────────────

    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    fn emit_progress(app: &AppHandle, status: &str, message: &str) {
        let _ = app.emit(
            "download-progress",
            DownloadManager::progress(
                "nginx",
                0,
                None,
                if status == "completed" || status == "extracting" { 100.0 } else { 0.0 },
                status,
                Some(message.to_string()),
            ),
        );
    }

    /// Remove root-owned log/pid files so non-privileged nginx can write them.
    fn fix_log_permissions() {
        let log_dir = Self::get_log_dir();
        let _ = std::fs::create_dir_all(&log_dir);
        // Check ALL files in logs dir (nginx + site-specific logs)
        if let Ok(entries) = std::fs::read_dir(&log_dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_file() && std::fs::OpenOptions::new().write(true).open(&path).is_err() {
                    let _ = std::fs::remove_file(&path);
                }
            }
        }
        let pid_path = Self::get_pid_path();
        if pid_path.exists() && std::fs::OpenOptions::new().write(true).open(&pid_path).is_err() {
            let _ = std::fs::remove_file(&pid_path);
        }
    }

    fn detect_version() -> Option<String> {
        let binary = Self::get_nginx_binary();
        utils::cached_version(&binary, || Self::run_version_command(&binary))
    }

    fn run_version_command(binary: &std::path::Path) -> Option<String> {
        if !binary.exists() {
            return None;
        }
        Command::new(binary)
            .arg("-v")
            .output()
            .ok()
            .and_then(|o| {
                // nginx writes version to stderr: "nginx version: nginx/1.28.2"
                let stderr = String::from_utf8_lossy(&o.stderr).to_string();
                stderr
                    .split('/')
                    .next_back()
                    .map(|v| v.trim().to_string())
            })
    }

    // ── Install (macOS — Homebrew) ──────────────────────────────────

    #[cfg(target_os = "macos")]
    pub async fn install(app: &AppHandle) -> Result<NginxInfo, AppError> {
        if Self::get_nginx_binary().exists() {
            return Err(AppError::Service("Nginx is already installed".to_string()));
        }

        utils::ensure_homebrew()?;

        Self::emit_progress(app, "extracting", "Installing Nginx via Homebrew...");

        let install = utils::run_blocking(|| {
            Command::new(utils::brew_path())
                .args(["install", "nginx"])
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .output()
        })
        .await?
        .map_err(|e| {
            let msg = format!("brew install failed: {}", e);
            Self::emit_progress(app, "failed", &msg);
            AppError::Process(msg)
        })?;

        // Check result by binary existence, not exit code
        // brew may return non-zero for warnings that don't prevent installation
        if !Self::get_nginx_binary().exists() {
            let stderr = String::from_utf8_lossy(&install.stderr);
            let stdout = String::from_utf8_lossy(&install.stdout);
            let msg = format!(
                "Nginx installation failed: {}",
                format!("{} {}", stdout, stderr).chars().take(500).collect::<String>()
            );
            Self::emit_progress(app, "failed", &msg);
            return Err(AppError::Process(msg));
        }

        // Generate default config
        Self::ensure_config()?;

        Self::emit_progress(app, "completed", "Nginx installed");
        Ok(Self::get_info())
    }

    // ── Install (Windows — direct download) ─────────────────────────

    #[cfg(target_os = "windows")]
    pub async fn install(app: &AppHandle) -> Result<NginxInfo, AppError> {
        let nginx_dir = paths::get_nginx_dir();
        if Self::get_nginx_binary().exists() {
            return Err(AppError::Service("Nginx is already installed".to_string()));
        }

        let version = "1.28.2";
        let url = format!("https://nginx.org/download/nginx-{}.zip", version);
        let archive_path = nginx_dir.join("nginx.zip");

        // SHA-256 of nginx-1.28.2.zip; update together with `version`.
        let sha256 = "6af87a4a0968111ff22a9bc75e32f4abb01ca2fe8c8ee3507d344fdbded8f7ad";
        DownloadManager::download_file(app, "nginx", &url, &archive_path, Some(sha256)).await?;
        DownloadManager::extract_zip(app, "nginx", &archive_path, &nginx_dir).await?;

        let _ = std::fs::remove_file(&archive_path);

        // Flatten: extracted zip creates nginx-1.28.2/ subdirectory
        utils::flatten_extracted_dir(&nginx_dir, &format!("nginx-{}", version))?;

        // Generate default config
        Self::ensure_config()?;

        Ok(Self::get_info())
    }

    // ── Install (fallback) ──────────────────────────────────────────

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    pub async fn install(_app: &AppHandle) -> Result<NginxInfo, AppError> {
        Err(AppError::Service("Nginx install not supported on this platform yet".to_string()))
    }

    // ── read configured port ────────────────────────────────────────

    fn read_configured_ports() -> (u16, u16) {
        let config = crate::config::app_config::AppConfig::load_file();
        (config.nginx_port, config.nginx_ssl_port)
    }

    // ── get_info ────────────────────────────────────────────────────

    pub fn get_info() -> NginxInfo {
        let binary = Self::get_nginx_binary();
        let installed = binary.exists();
        let pid_file = Self::get_pid_path();
        let (running, pid) = if installed {
            utils::read_pid_file(&pid_file)
        } else {
            (false, None)
        };

        let (port, ssl_port) = Self::read_configured_ports();
        NginxInfo {
            installed,
            running,
            version: if installed { Self::detect_version() } else { None },
            pid,
            port,
            ssl_port,
            config_path: Self::get_config_path().to_string_lossy().to_string(),
        }
    }

    // ── start ───────────────────────────────────────────────────────

    pub fn start() -> Result<u32, AppError> {
        use crate::services::site_manager::SiteManager;

        let binary = Self::get_nginx_binary();
        if !binary.exists() {
            return Err(AppError::NotFound("Nginx is not installed".to_string()));
        }

        // Ensure log files are writable (may be root-owned from previous port-80 era)
        Self::fix_log_permissions();

        // Always ensure config is up to date
        let config_changed = Self::ensure_config()?;

        // Regenerate all site configs to match current port settings
        let _ = SiteManager::regenerate_all_configs();

        // If nginx is already running, reload if config changed, then return existing PID
        let current = Self::get_info();
        if current.running {
            if config_changed {
                log::info!("Config updated, reloading nginx");
                let _ = Self::reload();
            }
            if let Some(pid) = current.pid {
                log::info!("Nginx is already running (PID: {})", pid);
                return Ok(pid);
            }
        }

        let config = Self::get_config_path();

        // nginx for Windows does not daemonize: `.output()` would wait for it forever.
        // Detach it and rely on the PID file below.
        #[cfg(target_os = "windows")]
        #[allow(clippy::zombie_processes)] // detached on purpose; `stop` uses `-s stop`
        {
            let mut child = Command::new(&binary)
                .arg("-c")
                .arg(&config)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| AppError::Process(format!("Failed to start Nginx: {}", e)))?;
            // A config error or a busy port makes it exit right away.
            std::thread::sleep(std::time::Duration::from_millis(500));
            if let Ok(Some(status)) = child.try_wait() {
                return Err(AppError::Process(format!(
                    "Nginx exited during startup ({}); see the nginx error log",
                    status
                )));
            }
        }

        #[cfg(not(target_os = "windows"))]
        {
            let output = Command::new(&binary)
                .arg("-c")
                .arg(&config)
                .output()
                .map_err(|e| AppError::Process(format!("Failed to start Nginx: {}", e)))?;

            if !output.status.success() {
                let stderr = String::from_utf8_lossy(&output.stderr);
                return Err(AppError::Process(format!("Failed to start Nginx: {}", stderr)));
            }
        }

        // Wait for PID file
        std::thread::sleep(std::time::Duration::from_millis(500));

        let pid_path = Self::get_pid_path();
        let pid = std::fs::read_to_string(&pid_path)
            .ok()
            .and_then(|s| s.trim().parse::<u32>().ok())
            .unwrap_or(0);

        log::info!("Started Nginx (PID: {})", pid);
        Ok(pid)
    }

    // ── stop ────────────────────────────────────────────────────────

    pub fn stop() -> Result<(), AppError> {
        let binary = Self::get_nginx_binary();
        let config = Self::get_config_path();

        let pid_path = Self::get_pid_path();
        let pid = std::fs::read_to_string(&pid_path)
            .ok()
            .and_then(|s| s.trim().parse::<u32>().ok());

        // `-s stop` signals the PID in the file; after a reboot it may be an unrelated process
        let stale = pid.is_some_and(|pid| !utils::is_our_process(pid, &["nginx"]));
        if stale {
            log::info!("Nginx PID file is stale, not signalling it");
        }

        if binary.exists() && config.exists() && !stale {
            let _ = Command::new(&binary)
                .arg("-c")
                .arg(&config)
                .arg("-s")
                .arg("stop")
                .output();
            // `-s stop` only signals the master; wait until it has released the ports
            if let Some(pid) = pid {
                if !utils::wait_for_exit(pid, std::time::Duration::from_secs(10)) {
                    log::warn!("Nginx master (PID {}) still running after stop", pid);
                }
            }
        }

        if pid_path.exists() {
            let _ = std::fs::remove_file(&pid_path);
        }

        log::info!("Stopped Nginx");
        Ok(())
    }

    // ── reload ──────────────────────────────────────────────────────

    pub fn reload() -> Result<(), AppError> {
        let binary = Self::get_nginx_binary();
        if !binary.exists() {
            return Err(AppError::NotFound("Nginx is not installed".to_string()));
        }
        let config = Self::get_config_path();

        let output = Command::new(&binary)
            .arg("-c")
            .arg(&config)
            .arg("-s")
            .arg("reload")
            .output()
            .map_err(|e| AppError::Process(format!("Failed to reload Nginx: {}", e)))?;

        if !output.status.success() {
            return Err(AppError::Process(format!(
                "Nginx reload failed: {}",
                String::from_utf8_lossy(&output.stderr)
            )));
        }

        log::info!("Nginx reloaded");
        Ok(())
    }

    // ── test_config ─────────────────────────────────────────────────

    pub fn test_config() -> Result<String, AppError> {
        let binary = Self::get_nginx_binary();
        if !binary.exists() {
            return Err(AppError::NotFound("Nginx is not installed".to_string()));
        }
        let config = Self::get_config_path();
        let output = Command::new(&binary)
            .arg("-c")
            .arg(&config)
            .arg("-t")
            .output()
            .map_err(|e| AppError::Process(format!("Failed to test config: {}", e)))?;

        let result = String::from_utf8_lossy(&output.stderr).to_string();
        if output.status.success() {
            Ok(result)
        } else {
            Err(AppError::Config(result))
        }
    }

    // ── detect active PHP-FPM port ────────────────────────────────

    /// Find the port of the first running PHP-FPM, or the first installed PHP version.
    /// Falls back to 9081 (PHP 8.1) if nothing is found.
    fn detect_php_fpm_port() -> u16 {
        let versions = ["8.1", "8.2", "8.3", "8.4"];

        // First, try to find a running PHP-FPM
        for v in &versions {
            let pid_path = paths::get_data_dir()
                .join("data")
                .join(format!("php-fpm-{}.pid", v));
            let (alive, _) = utils::read_pid_file(&pid_path);
            if alive {
                return utils::php_version_to_port(v);
            }
        }

        // Fallback: first installed PHP version (check Homebrew on macOS)
        #[cfg(target_os = "macos")]
        {
            let brew_prefix = utils::get_brew_prefix();
            for v in &versions {
                let php_bin = brew_prefix
                    .join("opt")
                    .join(format!("php@{}", v))
                    .join("bin")
                    .join("php");
                if php_bin.exists() {
                    return utils::php_version_to_port(v);
                }
            }
        }

        // Default fallback
        9081
    }

    // ── phpMyAdmin location block ──────────────────────────────────

    fn get_phpmyadmin_location_block(php_port: u16) -> String {
        let pma_dir = paths::get_phpmyadmin_dir();
        if !pma_dir.join("index.php").exists() {
            return String::new();
        }
        // Use root (parent of phpmyadmin dir) instead of alias to avoid
        // nginx's known issue with alias + nested PHP location blocks
        let pma_root = utils::to_forward_slash(
            pma_dir.parent().unwrap_or(&pma_dir),
        );
        let fastcgi_params = utils::to_forward_slash(&paths::get_nginx_config_dir().join("fastcgi_params"));
        format!(
            r#"

        location ^~ /phpmyadmin {{
            root "{}";
            index index.php;

            location ~ \.php$ {{
                root "{}";
                fastcgi_pass 127.0.0.1:{};
                fastcgi_index index.php;
                include "{}";
            }}
        }}"#,
            pma_root, pma_root, php_port, fastcgi_params,
        )
    }

    // ── ensure_config ───────────────────────────────────────────────

    /// Ensures nginx.conf is present and up-to-date.
    /// Returns `true` if the config was (re)written.
    fn ensure_config() -> Result<bool, AppError> {
        let config_dir = paths::get_nginx_config_dir();
        std::fs::create_dir_all(&config_dir)?;
        std::fs::create_dir_all(config_dir.join("sites-enabled"))?;

        let config_path = Self::get_config_path();
        // Regenerate config if missing, has stale user directive, PHP port or
        // listen port changed, or phpMyAdmin installation state changed
        let pma_installed = paths::get_phpmyadmin_dir().join("index.php").exists();
        let php_port = Self::detect_php_fpm_port();
        let (listen_port, _ssl_port) = Self::read_configured_ports();
        let needs_config = if config_path.exists() {
            let existing = std::fs::read_to_string(&config_path).unwrap_or_default();
            let has_pma = existing.contains("^~ /phpmyadmin");
            let current_port_str = format!("fastcgi_pass 127.0.0.1:{}", php_port);
            let current_listen_str = format!("listen 127.0.0.1:{} default_server", listen_port);
            !existing.contains("fastcgi_pass")
                || existing.contains("\nuser ")
                || pma_installed != has_pma
                || !existing.contains(&current_port_str)
                || !existing.contains(&current_listen_str)
        } else {
            true
        };
        if needs_config {
            let log_dir = Self::get_log_dir();
            let pid_path = Self::get_pid_path();
            let www_dir = paths::get_data_dir().join("www");
            std::fs::create_dir_all(&www_dir)?;

            let content = format!(
                r#"worker_processes auto;
pid "{pid}";
error_log "{error_log}" warn;

events {{
    worker_connections 256;
}}

http {{
    include       "{mime_types}";
    default_type  application/octet-stream;

    log_format  main  '$remote_addr - $remote_user [$time_local] "$request" '
                      '$status $body_bytes_sent "$http_referer" '
                      '"$http_user_agent"';

    access_log  "{access_log}"  main;

    sendfile        on;
    tcp_nopush      on;
    keepalive_timeout  65;
    gzip  on;

    include "{sites_enabled}/*.conf";

    server {{
        listen 127.0.0.1:{listen_port} default_server;
        server_name localhost;
        root "{default_root}";
        index index.php index.html index.htm;

        location / {{
            try_files $uri $uri/ /index.php?$query_string;
        }}

        location ~ \.php$ {{
            try_files $uri =404;
            fastcgi_pass 127.0.0.1:{php_port};
            fastcgi_index index.php;
            include "{fastcgi_params}";
        }}

        location ~ /\.ht {{
            deny all;
        }}{phpmyadmin_location}
    }}
}}
"#,
                listen_port = listen_port,
                php_port = php_port,
                phpmyadmin_location = Self::get_phpmyadmin_location_block(php_port),
                pid = utils::to_forward_slash(&pid_path),
                error_log = utils::to_forward_slash(&log_dir.join("nginx-error.log")),
                mime_types = utils::to_forward_slash(&config_dir.join("mime.types")),
                access_log = utils::to_forward_slash(&log_dir.join("nginx-access.log")),
                sites_enabled = utils::to_forward_slash(&config_dir.join("sites-enabled")),
                default_root = utils::to_forward_slash(&www_dir),
                fastcgi_params = utils::to_forward_slash(&config_dir.join("fastcgi_params")),
            );
            std::fs::write(&config_path, content)?;
        }

        // Write default index.php if www dir has no index file
        let www_dir = paths::get_data_dir().join("www");
        std::fs::create_dir_all(&www_dir)?;
        let index_php = www_dir.join("index.php");
        if !index_php.exists() {
            let index_content = include_str!("../../resources/index.php");
            std::fs::write(&index_php, index_content)?;
        }

        // Write mime.types if missing
        let mime_path = config_dir.join("mime.types");
        if !mime_path.exists() {
            let mime_content = include_str!("../../resources/mime.types");
            std::fs::write(&mime_path, mime_content).or_else(|_| {
                // Fallback minimal mime.types
                std::fs::write(&mime_path, "types {\n    text/html html htm;\n    text/css css;\n    application/javascript js;\n    application/json json;\n    image/png png;\n    image/jpeg jpg jpeg;\n    image/gif gif;\n    image/svg+xml svg;\n}")
            })?;
        }

        // Write fastcgi_params if missing
        let fastcgi_path = config_dir.join("fastcgi_params");
        if !fastcgi_path.exists() {
            let fastcgi_content = concat!(
                "fastcgi_param  QUERY_STRING       $query_string;\n",
                "fastcgi_param  REQUEST_METHOD     $request_method;\n",
                "fastcgi_param  CONTENT_TYPE       $content_type;\n",
                "fastcgi_param  CONTENT_LENGTH     $content_length;\n",
                "fastcgi_param  SCRIPT_NAME        $fastcgi_script_name;\n",
                "fastcgi_param  REQUEST_URI        $request_uri;\n",
                "fastcgi_param  DOCUMENT_URI       $document_uri;\n",
                "fastcgi_param  DOCUMENT_ROOT      $document_root;\n",
                "fastcgi_param  SERVER_PROTOCOL    $server_protocol;\n",
                "fastcgi_param  GATEWAY_INTERFACE  CGI/1.1;\n",
                "fastcgi_param  SERVER_SOFTWARE    nginx/$nginx_version;\n",
                "fastcgi_param  REMOTE_ADDR        $remote_addr;\n",
                "fastcgi_param  REMOTE_PORT        $remote_port;\n",
                "fastcgi_param  SERVER_ADDR        $server_addr;\n",
                "fastcgi_param  SERVER_PORT        $server_port;\n",
                "fastcgi_param  SERVER_NAME        $server_name;\n",
                "fastcgi_param  SCRIPT_FILENAME    $document_root$fastcgi_script_name;\n",
                "fastcgi_param  REDIRECT_STATUS    200;\n",
            );
            std::fs::write(&fastcgi_path, fastcgi_content)?;
        }

        Ok(needs_config)
    }
}
