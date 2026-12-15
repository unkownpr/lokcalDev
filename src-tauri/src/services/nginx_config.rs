use crate::config::paths;
use crate::error::AppError;
use crate::services::utils;

pub struct NginxConfigGenerator;

impl NginxConfigGenerator {
    #[allow(clippy::too_many_arguments)]
    pub fn generate_site_config(
        domain: &str,
        document_root: &str,
        php_port: u16,
        ssl: bool,
        ssl_cert: Option<&str>,
        ssl_key: Option<&str>,
        listen_port: u16,
        ssl_port: u16,
    ) -> String {
        let fastcgi_params_path = paths::get_nginx_config_dir().join("fastcgi_params");
        let log_dir = paths::get_logs_dir();

        // Ensure all paths use forward slashes for nginx compatibility
        let fastcgi_params = utils::to_forward_slash(&fastcgi_params_path);
        let log_dir_str = utils::to_forward_slash(&log_dir);
        let doc_root = document_root.replace('\\', "/");

        // nginx refuses to load ANY config when one ssl_certificate file is missing,
        // so a site whose certificate is gone is served over plain HTTP instead.
        let ssl_files = match (ssl_cert, ssl_key) {
            (Some(cert), Some(key))
                if std::path::Path::new(cert).is_file() && std::path::Path::new(key).is_file() =>
            {
                Some((cert, key))
            }
            _ => None,
        };
        if ssl && ssl_files.is_none() {
            log::warn!(
                "SSL is enabled for {} but its certificate or key file is missing; generating a non-SSL config",
                domain
            );
        }
        let ssl = ssl && ssl_files.is_some();

        let mut config = String::new();

        if ssl {
            // HTTP -> HTTPS redirect (include port for non-standard SSL ports)
            let redirect_target = if ssl_port == 443 {
                "return 301 https://$host$request_uri;".to_string()
            } else {
                format!("return 301 https://$host:{}$request_uri;", ssl_port)
            };
            config.push_str(&format!(
                r#"server {{
    listen 127.0.0.1:{listen_port};
    server_name {domain};
    {redirect_target}
}}

"#
            ));
        }

        config.push_str(&format!(
            "server {{\n    listen 127.0.0.1:{};\n    server_name {};\n",
            if ssl { format!("{} ssl", ssl_port) } else { listen_port.to_string() },
            domain,
        ));

        if let (true, Some((cert, key))) = (ssl, ssl_files) {
            let cert_path = cert.replace('\\', "/");
            let key_path = key.replace('\\', "/");
            config.push_str(&format!(
                "    ssl_certificate \"{}\";\n    ssl_certificate_key \"{}\";\n    ssl_protocols TLSv1.2 TLSv1.3;\n    ssl_ciphers HIGH:!aNULL:!MD5;\n",
                cert_path, key_path,
            ));
        }

        config.push_str(&format!(
            r#"    root "{}";
    index index.php index.html index.htm;

    access_log "{}/{}-access.log";
    error_log "{}/{}-error.log";

    location / {{
        try_files $uri $uri/ /index.php?$query_string;
    }}

    # Before the PHP location: regex locations match in order (/.git/x.php)
    location ~ /\.(?!well-known) {{
        deny all;
    }}

    location ~ \.php$ {{
        try_files $uri =404;
        fastcgi_pass 127.0.0.1:{};
        fastcgi_index index.php;
        include "{}";
    }}
"#,
            doc_root,
            log_dir_str,
            domain,
            log_dir_str,
            domain,
            php_port,
            fastcgi_params,
        ));

        // Add phpMyAdmin location if installed
        // Use root (parent dir) instead of alias to avoid nginx's known issue
        // with alias + nested PHP location blocks
        let pma_dir = paths::get_phpmyadmin_dir();
        if pma_dir.join("index.php").exists() {
            let pma_root = utils::to_forward_slash(
                &pma_dir.parent().unwrap_or(&pma_dir).to_path_buf(),
            );
            config.push_str(&format!(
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
    }}
"#,
                pma_root, pma_root, php_port, fastcgi_params,
            ));
        }

        config.push_str("}\n");

        config
    }

    pub fn write_site_config(domain: &str, config_content: &str) -> Result<(), AppError> {
        let config_dir = paths::get_nginx_config_dir().join("sites-enabled");
        std::fs::create_dir_all(&config_dir)?;

        let config_path = config_dir.join(format!("{}.conf", domain));
        std::fs::write(&config_path, config_content)?;
        log::info!("Wrote nginx config for {}", domain);
        Ok(())
    }

    pub fn remove_site_config(domain: &str) -> Result<(), AppError> {
        let config_path = paths::get_nginx_config_dir()
            .join("sites-enabled")
            .join(format!("{}.conf", domain));

        if config_path.exists() {
            std::fs::remove_file(&config_path)?;
            log::info!("Removed nginx config for {}", domain);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_site_binds_loopback_without_ssl() {
        let conf = NginxConfigGenerator::generate_site_config("a.test", "/x", 9083, false, None, None, 8080, 8443);
        assert!(conf.contains("listen 127.0.0.1:8080;"), "{}", conf);
        assert!(conf.contains("server_name a.test;"), "{}", conf);
        assert!(conf.contains("location ~ /\\.(?!well-known) {"), "{}", conf);
        assert!(!conf.contains("ssl_certificate"), "{}", conf);
        assert!(!conf.contains("listen 8080"), "{}", conf);
    }

    #[test]
    fn ssl_site_with_certificate_files() {
        let dir = std::env::temp_dir().join(format!("lokcaldev-test-{}-{}", std::process::id(), "nginx-ssl"));
        std::fs::create_dir_all(&dir).unwrap();
        let cert = dir.join("a.test.pem");
        let key = dir.join("a.test-key.pem");
        std::fs::write(&cert, "cert").unwrap();
        std::fs::write(&key, "key").unwrap();
        let (cert, key) = (cert.to_string_lossy().to_string(), key.to_string_lossy().to_string());

        let conf = NginxConfigGenerator::generate_site_config(
            "a.test",
            "/x",
            9083,
            true,
            Some(cert.as_str()),
            Some(key.as_str()),
            8080,
            8443,
        );
        std::fs::remove_dir_all(&dir).unwrap();

        assert!(conf.contains("listen 127.0.0.1:8443 ssl;"), "{}", conf);
        assert!(conf.contains("listen 127.0.0.1:8080;"), "{}", conf);
        assert!(conf.contains("return 301 https://$host:8443$request_uri;"), "{}", conf);
        assert!(conf.contains("ssl_certificate "), "{}", conf);
    }

    #[test]
    fn ssl_site_with_missing_certificate_falls_back_to_http() {
        let missing = std::env::temp_dir().join(format!("lokcaldev-test-{}-{}", std::process::id(), "no-such.pem"));
        let missing = missing.to_string_lossy().to_string();
        let conf = NginxConfigGenerator::generate_site_config(
            "a.test", "/x", 9083, true, Some(missing.as_str()), Some(missing.as_str()), 8080, 8443,
        );
        assert!(conf.contains("listen 127.0.0.1:8080;"), "{}", conf);
        assert!(!conf.contains(" ssl;"), "{}", conf);
        assert!(!conf.contains("ssl_certificate"), "{}", conf);
        assert!(!conf.contains("return 301"), "{}", conf);
    }
}
