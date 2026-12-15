use crate::commands::service_commands;
use crate::config::app_config::AppConfig;
use crate::config::paths;
use crate::error::AppError;
use crate::services::mariadb_manager::MariaDbManager;
use crate::services::nginx_manager::NginxManager;
use crate::services::php_manager::PhpManager;
use crate::services::site_manager::{CreateSiteRequest, SiteManager};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use crate::state::AppState;
use tauri::{AppHandle, Emitter, State};

// ── Types ─────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiModel {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiMessage {
    pub role: String,
    pub content: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_calls: Option<Vec<AiToolCall>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiToolCall {
    pub id: String,
    #[serde(rename = "type")]
    pub call_type: String,
    pub function: AiToolFunction,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiToolFunction {
    pub name: String,
    pub arguments: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiStreamChunk {
    pub chunk_type: String, // "content", "tool_calls", "done", "error"
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_calls: Option<Vec<AiToolCall>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// phpMyAdmin has no process of its own; service_commands only reports its status.
fn reject_phpmyadmin(service_id: &str) -> Result<(), AppError> {
    if service_id == "phpmyadmin" {
        return Err(AppError::Service(
            "phpMyAdmin has no process; start or stop MariaDB instead".into(),
        ));
    }
    Ok(())
}

/// Reload a running nginx after a site config change (the UI does the same via nginxReload).
/// Returns a note for the model when the reload failed so it does not claim the site is live.
fn reload_nginx_note() -> String {
    if !NginxManager::get_info().running {
        return String::new();
    }
    match NginxManager::reload() {
        Ok(()) => String::new(),
        Err(e) => {
            log::warn!("Nginx reload after AI site change failed: {}", e);
            format!("\nWarning: nginx reload failed, changes are not live yet: {}", e)
        }
    }
}

// ── Tool Definitions ──────────────────────────────────────────────

fn get_tool_definitions() -> Vec<Value> {
    vec![
        json!({
            "type": "function",
            "function": {
                "name": "list_services",
                "description": "List all services and their current status (running/stopped)",
                "parameters": { "type": "object", "properties": {} }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "start_service",
                "description": "Start a service. Valid service IDs: nginx, mariadb, php-fpm-8.1, php-fpm-8.2, php-fpm-8.3, php-fpm-8.4",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "service_id": { "type": "string", "description": "The service ID to start" }
                    },
                    "required": ["service_id"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "stop_service",
                "description": "Stop a service. Valid service IDs: nginx, mariadb, php-fpm-8.1, php-fpm-8.2, php-fpm-8.3, php-fpm-8.4",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "service_id": { "type": "string", "description": "The service ID to stop" }
                    },
                    "required": ["service_id"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "list_sites",
                "description": "List all configured sites with their domains and status",
                "parameters": { "type": "object", "properties": {} }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "create_site",
                "description": "Create a new blank PHP site (templates like Laravel/WordPress must be installed from the Sites page)",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "name": { "type": "string", "description": "Site name (e.g. 'My App')" },
                        "domain": { "type": "string", "description": "Domain (e.g. 'myapp.test')" },
                        "php_version": { "type": "string", "description": "PHP version (e.g. '8.3')", "default": "8.3" }
                    },
                    "required": ["name", "domain"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "delete_site",
                "description": "Delete a site by its domain",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "domain": { "type": "string", "description": "Domain of the site to delete" }
                    },
                    "required": ["domain"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "write_file",
                "description": "Write a file to a site's document root directory",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "domain": { "type": "string", "description": "Domain of the site" },
                        "filename": { "type": "string", "description": "Filename to create (e.g. 'index.php', 'style.css')" },
                        "content": { "type": "string", "description": "File content to write" }
                    },
                    "required": ["domain", "filename", "content"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "list_php_versions",
                "description": "List all PHP versions with their installation and running status",
                "parameters": { "type": "object", "properties": {} }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "get_system_info",
                "description": "Get system information including OS, architecture, and data directory",
                "parameters": { "type": "object", "properties": {} }
            }
        }),
    ]
}

/// A stalled connection must not leave the chat stuck in "streaming" forever:
/// fail when connecting takes too long or no byte arrives for a while.
fn http_client() -> Result<reqwest::Client, AppError> {
    reqwest::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(15))
        .read_timeout(std::time::Duration::from_secs(90))
        .build()
        .map_err(|e| AppError::Service(format!("Failed to create HTTP client: {}", e)))
}

/// Cut the complete lines off the front of an SSE byte buffer. Decoding happens per
/// line, so a multi-byte character split across two network chunks stays intact.
fn take_lines(buffer: &mut Vec<u8>) -> Vec<String> {
    let mut lines = Vec::new();
    while let Some(end) = buffer.iter().position(|&b| b == b'\n') {
        let line: Vec<u8> = buffer.drain(..=end).collect();
        lines.push(String::from_utf8_lossy(&line).trim().to_string());
    }
    lines
}

/// Tool arguments come from the model. Truncated or malformed JSON is an error,
/// not "no arguments": defaults would otherwise create or overwrite things.
fn parse_tool_args(arguments: &str) -> Result<Value, AppError> {
    if arguments.trim().is_empty() {
        return Ok(json!({}));
    }
    serde_json::from_str(arguments)
        .map_err(|e| AppError::Config(format!("Invalid tool arguments: {}", e)))
}

fn required_arg<'a>(args: &'a Value, key: &str) -> Result<&'a str, AppError> {
    args[key]
        .as_str()
        .ok_or_else(|| AppError::Config(format!("Missing required argument '{}'", key)))
}

/// The chat request that is allowed to stream (0 = none). The webview numbers its
/// requests; every chunk carries that number so a late chunk of an older request is
/// ignored there, and the older stream ends here as soon as it is no longer active.
static ACTIVE_REQUEST: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn is_active(request_id: u64) -> bool {
    ACTIVE_REQUEST.load(std::sync::atomic::Ordering::SeqCst) == request_id
}

/// Stop `request_id` if it is still the active one. A cancel that arrives after a
/// newer request started must not stop that newer request.
pub fn cancel_stream(request_id: u64) {
    use std::sync::atomic::Ordering::SeqCst;
    let _ = ACTIVE_REQUEST.compare_exchange(request_id, 0, SeqCst, SeqCst);
}

/// More parallel tool calls than this in one reply is a broken or hostile stream.
const MAX_TOOL_CALLS: usize = 32;

// ── Fetch Models ──────────────────────────────────────────────────

pub async fn fetch_models(api_key: &str) -> Result<Vec<AiModel>, AppError> {
    let resp = http_client()?
        .get("https://openrouter.ai/api/v1/models")
        .header("Authorization", format!("Bearer {}", api_key))
        .send()
        .await
        .map_err(|e| AppError::Service(format!("Failed to fetch models: {}", e)))?;

    if !resp.status().is_success() {
        return Err(AppError::Service(format!(
            "OpenRouter rejected the request ({})",
            resp.status()
        )));
    }

    let body: Value = resp
        .json()
        .await
        .map_err(|e| AppError::Service(format!("Failed to parse models: {}", e)))?;

    let models = body["data"]
        .as_array()
        .unwrap_or(&vec![])
        .iter()
        .filter_map(|m| {
            let id = m["id"].as_str()?.to_string();
            let name = m["name"].as_str().unwrap_or(&id).to_string();
            Some(AiModel { id, name })
        })
        .collect();

    Ok(models)
}

// ── Chat Stream ───────────────────────────────────────────────────

pub async fn chat_stream(
    app: &AppHandle,
    request_id: u64,
    messages: Vec<AiMessage>,
) -> Result<(), AppError> {
    ACTIVE_REQUEST.store(request_id, std::sync::atomic::Ordering::SeqCst);
    let emit = |chunk: AiStreamChunk| {
        let mut payload = serde_json::to_value(&chunk).unwrap_or_default();
        payload["requestId"] = json!(request_id);
        let _ = app.emit("ai-stream", payload);
    };
    let config = AppConfig::load();

    if config.openrouter_api_key.is_empty() {
        emit(AiStreamChunk {
            chunk_type: "error".to_string(),
            content: None,
            tool_calls: None,
            error: Some("OpenRouter API key is not configured. Go to Settings > AI to add your key.".to_string()),
        });
        return Ok(());
    }

    // Build messages array for the API
    let mut api_messages: Vec<Value> = vec![json!({
        "role": "system",
        "content": config.ai_system_prompt,
    })];

    for msg in &messages {
        let mut m = json!({ "role": msg.role });
        if let Some(ref content) = msg.content {
            m["content"] = json!(content);
        }
        if let Some(ref tool_calls) = msg.tool_calls {
            m["tool_calls"] = serde_json::to_value(tool_calls).unwrap_or_default();
        }
        if let Some(ref tool_call_id) = msg.tool_call_id {
            m["tool_call_id"] = json!(tool_call_id);
        }
        api_messages.push(m);
    }

    let body = json!({
        "model": config.ai_model,
        "messages": api_messages,
        "tools": get_tool_definitions(),
        "stream": true,
    });

    let resp = http_client()?
        .post("https://openrouter.ai/api/v1/chat/completions")
        .header("Authorization", format!("Bearer {}", config.openrouter_api_key))
        .header("Content-Type", "application/json")
        .header("HTTP-Referer", "https://lokcaldev.app")
        .header("X-Title", "LokcalDev")
        .json(&body)
        .send()
        .await
        .map_err(|e| AppError::Service(format!("OpenRouter request failed: {}", e)))?;

    if !is_active(request_id) {
        return Ok(());
    }
    if !resp.status().is_success() {
        let status = resp.status();
        let error_body = resp.text().await.unwrap_or_default();
        emit(AiStreamChunk {
            chunk_type: "error".to_string(),
            content: None,
            tool_calls: None,
            error: Some(format!("OpenRouter API error ({}): {}", status, error_body)),
        });
        return Ok(());
    }

    let mut stream = resp.bytes_stream();
    let mut accumulated_tool_calls: Vec<AiToolCall> = Vec::new();
    let mut buffer: Vec<u8> = Vec::new();

    while let Some(chunk_result) = stream.next().await {
        if !is_active(request_id) {
            return Ok(()); // cancelled or superseded; dropping the stream closes the request
        }
        let bytes = match chunk_result {
            Ok(b) => b,
            Err(e) => {
                emit(AiStreamChunk {
                    chunk_type: "error".to_string(),
                    content: None,
                    tool_calls: None,
                    error: Some(format!("Stream error: {}", e)),
                });
                return Ok(());
            }
        };

        buffer.extend_from_slice(&bytes);

        // Process complete SSE lines
        for line in take_lines(&mut buffer) {
            if line.is_empty() || !line.starts_with("data: ") {
                continue;
            }

            let data = &line[6..];
            if data == "[DONE]" {
                if !accumulated_tool_calls.is_empty() {
                    emit(AiStreamChunk {
                        chunk_type: "tool_calls".to_string(),
                        content: None,
                        tool_calls: Some(accumulated_tool_calls.clone()),
                        error: None,
                    });
                }
                emit(AiStreamChunk {
                    chunk_type: "done".to_string(),
                    content: None,
                    tool_calls: None,
                    error: None,
                });
                return Ok(());
            }

            if let Ok(parsed) = serde_json::from_str::<Value>(data) {
                // OpenRouter reports mid-stream failures as an `error` object instead of a delta.
                if let Some(msg) = parsed["error"]["message"]
                    .as_str()
                    .or_else(|| parsed["choices"][0]["error"]["message"].as_str())
                {
                    emit(AiStreamChunk {
                        chunk_type: "error".to_string(),
                        content: None,
                        tool_calls: None,
                        error: Some(format!("OpenRouter error: {}", msg)),
                    });
                    return Ok(());
                }
                let delta = &parsed["choices"][0]["delta"];

                // Handle content delta
                if let Some(content) = delta["content"].as_str() {
                    if !content.is_empty() {
                        emit(AiStreamChunk {
                            chunk_type: "content".to_string(),
                            content: Some(content.to_string()),
                            tool_calls: None,
                            error: None,
                        });
                    }
                }

                // Handle tool_calls delta
                if let Some(tool_calls) = delta["tool_calls"].as_array() {
                    for tc in tool_calls {
                        let index = tc["index"].as_u64().unwrap_or(0) as usize;
                        if index >= MAX_TOOL_CALLS {
                            continue;
                        }

                        // Ensure vector is large enough
                        while accumulated_tool_calls.len() <= index {
                            accumulated_tool_calls.push(AiToolCall {
                                id: String::new(),
                                call_type: "function".to_string(),
                                function: AiToolFunction {
                                    name: String::new(),
                                    arguments: String::new(),
                                },
                            });
                        }

                        if let Some(id) = tc["id"].as_str() {
                            accumulated_tool_calls[index].id = id.to_string();
                        }
                        if let Some(name) = tc["function"]["name"].as_str() {
                            accumulated_tool_calls[index].function.name.push_str(name);
                        }
                        if let Some(args) = tc["function"]["arguments"].as_str() {
                            accumulated_tool_calls[index].function.arguments.push_str(args);
                        }
                    }
                }
            }
        }
    }

    if !is_active(request_id) {
        return Ok(());
    }
    // If stream ended without [DONE], still emit tool calls + done
    if !accumulated_tool_calls.is_empty() {
        emit(AiStreamChunk {
            chunk_type: "tool_calls".to_string(),
            content: None,
            tool_calls: Some(accumulated_tool_calls),
            error: None,
        });
    }
    emit(AiStreamChunk {
        chunk_type: "done".to_string(),
        content: None,
        tool_calls: None,
        error: None,
    });

    Ok(())
}

// ── Tool Execution ────────────────────────────────────────────────

pub fn execute_tool(
    state: State<'_, AppState>,
    tool_name: &str,
    arguments: &str,
) -> Result<String, AppError> {
    let args = parse_tool_args(arguments)?;

    match tool_name {
        "list_services" => {
            let nginx = NginxManager::get_info();
            let mariadb = MariaDbManager::get_info();
            let php_versions = PhpManager::list_versions();

            let mut services = vec![
                json!({
                    "id": "nginx",
                    "name": "Nginx",
                    "running": nginx.running,
                    "version": nginx.version,
                    "port": nginx.port,
                }),
                json!({
                    "id": "mariadb",
                    "name": "MariaDB",
                    "running": mariadb.running,
                    "version": mariadb.version,
                    "port": mariadb.port,
                }),
            ];

            for v in &php_versions {
                if v.installed {
                    services.push(json!({
                        "id": format!("php-fpm-{}", v.version),
                        "name": format!("PHP-FPM {}", v.version),
                        "running": v.running,
                        "version": v.version,
                        "port": v.port,
                    }));
                }
            }

            Ok(serde_json::to_string_pretty(&services).unwrap_or_default())
        }

        // Go through the same commands as the UI so child processes are tracked,
        // reaped and shut down with the app, and service state stays in sync.
        "start_service" => {
            let service_id = args["service_id"].as_str().unwrap_or("");
            reject_phpmyadmin(service_id)?;
            let info = service_commands::start_service(state, service_id.to_string())?;
            Ok(match info.port {
                Some(port) => format!("{} started successfully on port {}", info.name, port),
                None => format!("{} started successfully", info.name),
            })
        }

        "stop_service" => {
            let service_id = args["service_id"].as_str().unwrap_or("");
            reject_phpmyadmin(service_id)?;
            let info = service_commands::stop_service(state, service_id.to_string())?;
            Ok(format!("{} stopped successfully", info.name))
        }

        "list_sites" => {
            let sites = SiteManager::list()?;
            let site_list: Vec<Value> = sites
                .iter()
                .map(|s| {
                    json!({
                        "id": s.id,
                        "name": s.name,
                        "domain": s.domain,
                        "documentRoot": s.document_root,
                        "phpVersion": s.php_version,
                        "ssl": s.ssl,
                        "active": s.active,
                    })
                })
                .collect();
            Ok(serde_json::to_string_pretty(&site_list).unwrap_or_default())
        }

        "create_site" => {
            let name = required_arg(&args, "name")?;
            let domain = required_arg(&args, "domain")?;
            let php_version = args["php_version"].as_str().unwrap_or("8.3");
            // Templates need the async TemplateManager + AppHandle, which tools don't have.
            let template_note = match args["template"].as_str() {
                Some(t) if !t.is_empty() && t != "default" && t != "blank" => {
                    "\nNote: templates are not supported here; a blank site was created."
                }
                _ => "",
            };

            let config = AppConfig::load();
            let document_root = std::path::Path::new(&config.sites_directory)
                .join(domain.split('.').next().unwrap_or(domain))
                .to_string_lossy()
                .to_string();

            let req = CreateSiteRequest {
                name: name.to_string(),
                domain: domain.to_string(),
                document_root,
                php_version: php_version.to_string(),
                ssl: false,
                template: None,
            };

            let site = SiteManager::create(req)?;
            Ok(format!(
                "Site '{}' created successfully at {}\nDomain: {}\nPHP: {}{}{}",
                site.name,
                site.document_root,
                site.domain,
                site.php_version,
                template_note,
                reload_nginx_note()
            ))
        }

        "delete_site" => {
            let domain = args["domain"].as_str().unwrap_or("");
            let sites = SiteManager::list()?;
            let site = sites
                .iter()
                .find(|s| s.domain == domain)
                .ok_or_else(|| AppError::NotFound(format!("Site with domain '{}' not found", domain)))?;

            SiteManager::delete(&site.id)?;
            Ok(format!(
                "Site '{}' ({}) deleted successfully{}",
                site.name,
                domain,
                reload_nginx_note()
            ))
        }

        "write_file" => {
            let domain = required_arg(&args, "domain")?;
            let filename = required_arg(&args, "filename")?;
            let content = required_arg(&args, "content")?;

            let sites = SiteManager::list()?;
            let site = sites
                .iter()
                .find(|s| s.domain == domain)
                .ok_or_else(|| AppError::NotFound(format!("Site with domain '{}' not found", domain)))?;

            // The filename comes from the model: keep it strictly inside the document root.
            let rel = std::path::Path::new(filename);
            if filename.is_empty()
                || rel.is_absolute()
                || rel
                    .components()
                    .any(|c| !matches!(c, std::path::Component::Normal(_)))
            {
                return Err(AppError::Config(
                    "filename must be a relative path inside the site".into(),
                ));
            }

            let doc_root = std::path::Path::new(&site.document_root);
            let file_path = doc_root.join(rel);

            // Containment check before touching the filesystem. symlink_metadata is used so a
            // dangling symlink counts as existing (Path::exists follows links and says false).
            let canon_root = doc_root.canonicalize()?;
            let is_symlink = file_path
                .symlink_metadata()
                .map(|m| m.file_type().is_symlink())
                .unwrap_or(false);
            if is_symlink {
                return Err(AppError::Config("filename must not be a symlink".into()));
            }
            // The deepest existing ancestor must resolve inside the root; canonicalize fails on
            // a dangling intermediate symlink, which rejects that case too.
            let mut existing = file_path.as_path();
            while existing.symlink_metadata().is_err() {
                match existing.parent() {
                    Some(p) => existing = p,
                    None => break,
                }
            }
            if !existing.canonicalize()?.starts_with(&canon_root) {
                return Err(AppError::Config(
                    "filename resolves outside the site directory".into(),
                ));
            }

            if let Some(parent) = file_path.parent() {
                std::fs::create_dir_all(parent)?;
            }

            std::fs::write(&file_path, content)?;
            Ok(format!(
                "File '{}' written to {}", filename, file_path.to_string_lossy()
            ))
        }

        "list_php_versions" => {
            let versions = PhpManager::list_versions();
            let list: Vec<Value> = versions
                .iter()
                .map(|v| {
                    json!({
                        "version": v.version,
                        "installed": v.installed,
                        "running": v.running,
                        "port": v.port,
                    })
                })
                .collect();
            Ok(serde_json::to_string_pretty(&list).unwrap_or_default())
        }

        "get_system_info" => {
            let info = json!({
                "os": std::env::consts::OS,
                "arch": std::env::consts::ARCH,
                "dataDir": paths::get_data_dir().to_string_lossy(),
                "nginxPort": NginxManager::get_info().port,
                "mariadbPort": MariaDbManager::get_info().port,
            });
            Ok(serde_json::to_string_pretty(&info).unwrap_or_default())
        }

        _ => Err(AppError::Service(format!("Unknown tool: {}", tool_name))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn take_lines_keeps_a_character_split_across_chunks() {
        // "ş" is 0xC5 0x9F; the network may deliver the two bytes separately.
        let mut buffer = b"data: a\ndata: \xC5".to_vec();
        assert_eq!(take_lines(&mut buffer), vec!["data: a"]);
        buffer.extend_from_slice(b"\x9F\r\n\ndata: tail");
        assert_eq!(take_lines(&mut buffer), vec!["data: \u{15F}", ""]);
        assert_eq!(buffer, b"data: tail");
    }

    #[test]
    fn cancel_stops_only_the_request_it_names() {
        use std::sync::atomic::Ordering::SeqCst;
        ACTIVE_REQUEST.store(7, SeqCst);
        assert!(is_active(7));
        // A late cancel for an older request must not stop the current one.
        cancel_stream(3);
        assert!(is_active(7));
        cancel_stream(7);
        assert!(!is_active(7));
    }

    #[test]
    fn parse_tool_args_rejects_truncated_json() {
        assert_eq!(parse_tool_args("").unwrap(), json!({}));
        assert_eq!(
            parse_tool_args(r#"{"domain":"a.test"}"#).unwrap()["domain"],
            "a.test"
        );
        let err = parse_tool_args(r#"{"domain":"a.te"#).unwrap_err();
        assert!(err.to_string().contains("Invalid tool arguments"), "{err}");
    }

    #[test]
    fn required_arg_reports_the_missing_key() {
        let args = json!({ "domain": "a.test", "content": "" });
        assert_eq!(required_arg(&args, "domain").unwrap(), "a.test");
        // An empty string is a value (an empty file is legitimate); a missing key is not.
        assert_eq!(required_arg(&args, "content").unwrap(), "");
        let err = required_arg(&args, "filename").unwrap_err();
        assert!(err.to_string().contains("'filename'"), "{err}");
    }
}
