use crate::config::paths;
use crate::error::AppError;
use crate::services::dns_manager::DnsManager;
use crate::services::nginx_config::NginxConfigGenerator;
use crate::services::nginx_manager::NginxManager;
use crate::services::php_manager::PhpManager;
use crate::services::utils;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Site {
    pub id: String,
    pub name: String,
    pub domain: String,
    pub document_root: String,
    pub php_version: String,
    pub ssl: bool,
    pub active: bool,
    pub created_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub template: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub template_status: Option<String>,
    /// Transient field: set when DNS entry could not be created during site creation.
    /// Not persisted to disk (skipped in serialization when None).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(default)]
    pub dns_warning: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateSiteRequest {
    pub name: String,
    pub domain: String,
    pub document_root: String,
    pub php_version: String,
    pub ssl: bool,
    pub template: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateSiteRequest {
    pub name: Option<String>,
    pub domain: Option<String>,
    pub document_root: Option<String>,
    pub php_version: Option<String>,
    pub ssl: Option<bool>,
    pub active: Option<bool>,
}

pub struct SiteManager;

impl SiteManager {
    /// Every id-based entry point routes through here; ids are UUIDs, so anything else
    /// (e.g. `../../x`) is treated as an unknown site instead of a path.
    fn get_site_file(id: &str) -> Result<std::path::PathBuf, AppError> {
        if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
            return Err(AppError::NotFound(format!("Site '{}' not found", id)));
        }
        Ok(paths::get_sites_dir().join(format!("{}.toml", id)))
    }

    pub fn list() -> Result<Vec<Site>, AppError> {
        let sites_dir = paths::get_sites_dir();
        std::fs::create_dir_all(&sites_dir)?;

        let mut sites = Vec::new();
        for entry in std::fs::read_dir(&sites_dir)? {
            let entry = entry?;
            let path = entry.path();
            if path.extension().map(|e| e == "toml").unwrap_or(false) {
                let content = std::fs::read_to_string(&path)?;
                if let Ok(site) = toml::from_str::<Site>(&content) {
                    sites.push(site);
                }
            }
        }
        sites.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(sites)
    }

    pub fn get(id: &str) -> Result<Site, AppError> {
        let path = Self::get_site_file(id)?;
        if !path.exists() {
            return Err(AppError::NotFound(format!("Site '{}' not found", id)));
        }
        let content = std::fs::read_to_string(&path)?;
        toml::from_str(&content).map_err(|e| AppError::Config(e.to_string()))
    }

    /// Directory nginx should serve for a site (Laravel serves `{document_root}/public`).
    fn nginx_root(site: &Site) -> String {
        if site.template.as_deref() == Some("laravel") {
            std::path::Path::new(&site.document_root)
                .join("public")
                .to_string_lossy()
                .to_string()
        } else {
            site.document_root.clone()
        }
    }

    /// The document root is written into a quoted nginx `root "..."` directive; characters that
    /// would break out of it make nginx reject the config for every site.
    fn validate_document_root(path: &str) -> Result<(), AppError> {
        if path.trim().is_empty() || !std::path::Path::new(path).is_absolute() {
            return Err(AppError::Config(
                "Document root must be an absolute path".into(),
            ));
        }
        // `/` or `C:\` would serve (and let templates write into) the whole disk
        let has_dir = std::path::Path::new(path)
            .components()
            .any(|c| matches!(c, std::path::Component::Normal(_)));
        if !has_dir {
            return Err(AppError::Config(
                "Document root cannot be the filesystem root".into(),
            ));
        }
        if path.contains(['"', ';', '{', '}', '$', '\r', '\n']) {
            return Err(AppError::Config(
                "Document root contains characters not allowed in nginx config".into(),
            ));
        }
        Ok(())
    }

    /// Sites share nginx config, certificate and hosts entry by domain, so domains must be unique.
    fn ensure_domain_free(domain: &str, except_id: Option<&str>) -> Result<(), AppError> {
        let taken = Self::list()?
            .iter()
            .any(|s| s.domain.eq_ignore_ascii_case(domain) && Some(s.id.as_str()) != except_id);
        if taken {
            return Err(AppError::Config(format!(
                "Domain '{}' is already used by another site",
                domain
            )));
        }
        Ok(())
    }

    pub fn create(req: CreateSiteRequest) -> Result<Site, AppError> {
        utils::validate_domain(&req.domain)?;
        Self::validate_document_root(&req.document_root)?;
        Self::ensure_domain_free(&req.domain, None)?;
        PhpManager::validate_version(&req.php_version)?;

        // Ensure sites directory exists
        let sites_dir = paths::get_sites_dir();
        std::fs::create_dir_all(&sites_dir)?;

        let has_template = req.template.is_some();
        let id = Uuid::new_v4().to_string();
        let mut site = Site {
            id: id.clone(),
            name: req.name,
            domain: req.domain.clone(),
            document_root: req.document_root.clone(),
            php_version: req.php_version.clone(),
            ssl: req.ssl,
            active: true,
            created_at: chrono::Utc::now().to_rfc3339(),
            template_status: if has_template { Some("pending".to_string()) } else { None },
            template: req.template,
            dns_warning: None,
        };

        // Create document root if it doesn't exist
        let doc_root = std::path::Path::new(&req.document_root);
        if !doc_root.exists() {
            std::fs::create_dir_all(doc_root)?;
        }

        // Place default index.php only for blank sites (no template)
        if !has_template {
            let index_php = doc_root.join("index.php");
            let index_html = doc_root.join("index.html");
            if !index_php.exists() && !index_html.exists() {
                let default_page = include_str!("../../resources/index.php");
                std::fs::write(&index_php, default_page)?;
            }
        }

        // For Laravel, nginx root should point to {document_root}/public
        let nginx_root = Self::nginx_root(&site);
        if site.template.as_deref() == Some("laravel") {
            std::fs::create_dir_all(&nginx_root)?;
        }

        // Generate nginx config
        let php_port = utils::php_version_to_port(&req.php_version);
        let ssl_dir = paths::get_ssl_dir();
        let (ssl_cert, ssl_key) = if req.ssl {
            (
                Some(ssl_dir.join(format!("{}.pem", req.domain)).to_string_lossy().to_string()),
                Some(ssl_dir.join(format!("{}-key.pem", req.domain)).to_string_lossy().to_string()),
            )
        } else {
            (None, None)
        };

        let nginx_info = NginxManager::get_info();
        let nginx_config = NginxConfigGenerator::generate_site_config(
            &req.domain,
            &nginx_root,
            php_port,
            req.ssl,
            ssl_cert.as_deref(),
            ssl_key.as_deref(),
            nginx_info.port,
            nginx_info.ssl_port,
        );
        NginxConfigGenerator::write_site_config(&req.domain, &nginx_config)?;

        // Persist only after the fallible setup succeeded, so a failed create leaves no
        // half-made site behind that would also block a retry with the same domain.
        let toml_str = toml::to_string_pretty(&site)
            .map_err(|e| AppError::Config(e.to_string()))?;
        std::fs::write(Self::get_site_file(&id)?, &toml_str)?;

        // Add DNS entry for the domain (hosts file fallback when dnsmasq not configured)
        if let Err(e) = Self::ensure_dns_entry(&req.domain) {
            let warning = format!("DNS entry could not be added for '{}': {}", req.domain, e);
            log::warn!("{}", warning);
            site.dns_warning = Some(warning);
        }

        log::info!("Created site: {} ({})", site.name, site.domain);
        Ok(site)
    }

    pub fn update(id: &str, req: UpdateSiteRequest) -> Result<Site, AppError> {
        if let Some(domain) = &req.domain {
            utils::validate_domain(domain)?;
            Self::ensure_domain_free(domain, Some(id))?;
        }
        let mut site = Self::get(id)?;
        let old_domain = site.domain.clone();

        if let Some(name) = req.name {
            site.name = name;
        }
        if let Some(domain) = req.domain {
            site.domain = domain;
        }
        if let Some(php_version) = req.php_version {
            // Only check on change so sites saved with an older version can still be edited
            if php_version != site.php_version {
                PhpManager::validate_version(&php_version)?;
            }
            site.php_version = php_version;
        }
        if let Some(document_root) = req.document_root {
            if document_root != site.document_root {
                Self::validate_document_root(&document_root)?;
                std::fs::create_dir_all(&document_root)?;
            }
            site.document_root = document_root;
        }
        if let Some(ssl) = req.ssl {
            site.ssl = ssl;
        }
        if let Some(active) = req.active {
            site.active = active;
        }

        // Save updated site
        let toml_str = toml::to_string_pretty(&site)
            .map_err(|e| AppError::Config(e.to_string()))?;
        std::fs::write(Self::get_site_file(id)?, &toml_str)?;

        // Remove old nginx config and DNS entry if domain changed, add DNS for the new one
        if old_domain != site.domain {
            NginxConfigGenerator::remove_site_config(&old_domain)?;
            Self::remove_dns_entry(&old_domain);
            if let Err(e) = Self::ensure_dns_entry(&site.domain) {
                let warning = format!("DNS entry could not be added for '{}': {}", site.domain, e);
                log::warn!("{}", warning);
                site.dns_warning = Some(warning);
            }
        }

        // If site is inactive, remove nginx config
        if !site.active {
            NginxConfigGenerator::remove_site_config(&site.domain)?;
        } else {
            let php_port = utils::php_version_to_port(&site.php_version);
            let ssl_dir = paths::get_ssl_dir();
            let (ssl_cert, ssl_key) = if site.ssl {
                (
                    Some(ssl_dir.join(format!("{}.pem", site.domain)).to_string_lossy().to_string()),
                    Some(ssl_dir.join(format!("{}-key.pem", site.domain)).to_string_lossy().to_string()),
                )
            } else {
                (None, None)
            };

            let nginx_info = NginxManager::get_info();
            let nginx_config = NginxConfigGenerator::generate_site_config(
                &site.domain,
                &Self::nginx_root(&site),
                php_port,
                site.ssl,
                ssl_cert.as_deref(),
                ssl_key.as_deref(),
                nginx_info.port,
                nginx_info.ssl_port,
            );
            NginxConfigGenerator::write_site_config(&site.domain, &nginx_config)?;
        }

        log::info!("Updated site: {} ({})", site.name, site.domain);
        Ok(site)
    }

    pub fn update_template_status(id: &str, status: &str) -> Result<(), AppError> {
        let mut site = Self::get(id)?;
        site.template_status = Some(status.to_string());
        let toml_str = toml::to_string_pretty(&site)
            .map_err(|e| AppError::Config(e.to_string()))?;
        std::fs::write(Self::get_site_file(id)?, &toml_str)?;
        log::info!("Updated template status for site {}: {}", id, status);
        Ok(())
    }

    /// Regenerate nginx configs for ALL active sites.
    /// Called on nginx start to ensure configs match current settings (ports, etc.).
    pub fn regenerate_all_configs() -> Result<(), AppError> {
        let sites = Self::list()?;
        let nginx_info = NginxManager::get_info();
        let ssl_dir = paths::get_ssl_dir();

        for site in &sites {
            if !site.active {
                continue;
            }

            let php_port = utils::php_version_to_port(&site.php_version);

            // For Laravel, nginx root should point to {document_root}/public
            let nginx_root = Self::nginx_root(site);

            let (ssl_cert, ssl_key) = if site.ssl {
                (
                    Some(ssl_dir.join(format!("{}.pem", site.domain)).to_string_lossy().to_string()),
                    Some(ssl_dir.join(format!("{}-key.pem", site.domain)).to_string_lossy().to_string()),
                )
            } else {
                (None, None)
            };

            let config = NginxConfigGenerator::generate_site_config(
                &site.domain,
                &nginx_root,
                php_port,
                site.ssl,
                ssl_cert.as_deref(),
                ssl_key.as_deref(),
                nginx_info.port,
                nginx_info.ssl_port,
            );
            let _ = NginxConfigGenerator::write_site_config(&site.domain, &config);
        }

        log::info!("Regenerated nginx configs for all active sites");
        Ok(())
    }

    pub fn delete(id: &str) -> Result<(), AppError> {
        let site = Self::get(id)?;

        // Remove nginx config
        NginxConfigGenerator::remove_site_config(&site.domain)?;

        // Remove SSL certificate files if they exist
        let ssl_dir = paths::get_ssl_dir();
        let cert = ssl_dir.join(format!("{}.pem", site.domain));
        let key = ssl_dir.join(format!("{}-key.pem", site.domain));
        if cert.exists() {
            let _ = std::fs::remove_file(&cert);
        }
        if key.exists() {
            let _ = std::fs::remove_file(&key);
        }

        // Remove DNS entry
        Self::remove_dns_entry(&site.domain);

        // Remove site file
        let path = Self::get_site_file(id)?;
        if path.exists() {
            std::fs::remove_file(&path)?;
        }

        log::info!("Deleted site: {} ({})", site.name, site.domain);
        Ok(())
    }

    /// Add DNS entry for a domain.
    /// On macOS: if dnsmasq resolver is configured, reload dnsmasq (wildcard handles all .tld).
    /// Otherwise add to hosts file as fallback.
    fn ensure_dns_entry(domain: &str) -> Result<(), AppError> {
        #[cfg(target_os = "macos")]
        {
            let tld = domain.rsplit('.').next().unwrap_or("");
            let status = DnsManager::get_resolver_status(tld);
            if status.configured {
                // dnsmasq wildcard already handles all *.tld — reload to pick up any config changes
                DnsManager::reload_dnsmasq();
                return Ok(());
            }
        }

        // Fallback: add to hosts file (may need admin on macOS/Windows)
        DnsManager::add_entry(domain, "127.0.0.1")
    }

    /// Remove DNS entry for a domain.
    fn remove_dns_entry(domain: &str) {
        #[cfg(target_os = "macos")]
        {
            let tld = domain.rsplit('.').next().unwrap_or("");
            let status = DnsManager::get_resolver_status(tld);
            // Sites created via the hosts fallback before the resolver existed still have an
            // /etc/hosts entry; only skip removal (and its password prompt) when there is none.
            let in_hosts = DnsManager::list_entries()
                .map(|e| e.iter().any(|x| x.domain == domain))
                .unwrap_or(false);
            if status.configured && !in_hosts {
                // dnsmasq wildcard handles removal automatically — reload to confirm
                DnsManager::reload_dnsmasq();
                return;
            }
        }

        if let Err(e) = DnsManager::remove_entry(domain) {
            log::warn!("Failed to remove DNS entry for {}: {}", domain, e);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    fn site(document_root: &str, template: Option<&str>) -> Site {
        Site {
            id: "id".into(),
            name: "n".into(),
            domain: "a.test".into(),
            document_root: document_root.into(),
            php_version: "8.3".into(),
            ssl: false,
            active: true,
            created_at: String::new(),
            template: template.map(String::from),
            template_status: None,
            dns_warning: None,
        }
    }

    #[cfg(unix)]
    #[test]
    fn validate_document_root_accepts_absolute_dir() {
        assert!(SiteManager::validate_document_root("/Users/a/site").is_ok());
    }

    #[cfg(windows)]
    #[test]
    fn validate_document_root_accepts_absolute_dir() {
        assert!(SiteManager::validate_document_root(r"C:\Users\a\site").is_ok());
        assert!(SiteManager::validate_document_root(r"C:\").is_err());
    }

    #[test]
    fn validate_document_root_rejects_bad_paths() {
        for bad in ["site", "", "/", "/a;b", "/a/$x"] {
            assert!(SiteManager::validate_document_root(bad).is_err(), "accepted {:?}", bad);
        }
    }

    #[test]
    fn site_file_accepts_only_uuid_like_ids() {
        assert!(SiteManager::get_site_file("../../x").is_err());
        assert!(SiteManager::get_site_file("a/b").is_err());
        assert!(SiteManager::get_site_file("").is_err());
        let path = SiteManager::get_site_file("6f1c2a4e-8b3d-4c5e-9f00-1a2b3c4d5e6f").unwrap();
        assert_eq!(path.file_name().unwrap(), "6f1c2a4e-8b3d-4c5e-9f00-1a2b3c4d5e6f.toml");
    }

    #[cfg(unix)]
    #[test]
    fn nginx_root_serves_public_for_laravel() {
        assert_eq!(SiteManager::nginx_root(&site("/x", Some("laravel"))), "/x/public");
        assert_eq!(SiteManager::nginx_root(&site("/x", None)), "/x");
        assert_eq!(SiteManager::nginx_root(&site("/x", Some("wordpress"))), "/x");
    }
}
