use crate::config::paths;
use crate::error::AppError;
use crate::state::AppState;
use serde::Serialize;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use tauri::{AppHandle, Emitter, State};
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, Serialize)]
pub struct LogFile {
    pub name: String,
    pub path: String,
    pub size: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct LogLine {
    pub file: String,
    pub line: String,
}

/// Resolve `path` and require it to be inside `dir` (the logs directory).
fn validate_path_in(dir: &std::path::Path, path: &str) -> Result<std::path::PathBuf, AppError> {
    let invalid = || AppError::Config("Invalid log file path".to_string());
    let requested = std::path::Path::new(path);
    let canonical_dir = std::fs::canonicalize(dir)?;

    let canonical_requested = if requested.exists() {
        std::fs::canonicalize(requested)?
    } else {
        // A dangling symlink "does not exist" but writing to it creates its target,
        // which can be anywhere.
        if requested.symlink_metadata().is_ok() {
            return Err(invalid());
        }
        // Not created yet: resolve the parent and append the file name.
        let parent = requested.parent().ok_or_else(invalid)?;
        std::fs::canonicalize(parent)
            .map_err(|_| invalid())?
            .join(requested.file_name().ok_or_else(invalid)?)
    };

    if !canonical_requested.starts_with(&canonical_dir) {
        return Err(AppError::Config(
            "Access denied: path is outside the logs directory".to_string(),
        ));
    }

    Ok(canonical_requested)
}

fn validate_log_path(path: &str) -> Result<std::path::PathBuf, AppError> {
    let logs_dir = paths::get_logs_dir();
    std::fs::create_dir_all(&logs_dir)?;
    validate_path_in(&logs_dir, path)
}

#[tauri::command]
pub fn log_list_files() -> Result<Vec<LogFile>, AppError> {
    let logs_dir = paths::get_logs_dir();
    std::fs::create_dir_all(&logs_dir)?;

    let mut files = Vec::new();
    for entry in std::fs::read_dir(&logs_dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_file() {
            if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                if name.ends_with(".log") {
                    let metadata = std::fs::metadata(&path)?;
                    files.push(LogFile {
                        name: name.to_string(),
                        path: path.to_string_lossy().to_string(),
                        size: metadata.len(),
                    });
                }
            }
        }
    }
    files.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(files)
}

#[tauri::command(async)]
pub fn log_read_file(path: String, lines: Option<usize>) -> Result<Vec<String>, AppError> {
    let validated_path = validate_log_path(&path)?;
    let file = std::fs::File::open(&validated_path)?;
    let mut reader = BufReader::new(file);

    // Keep only the last `count` lines in memory; decode lossily so a line with
    // invalid UTF-8 doesn't get dropped.
    let count = lines.unwrap_or(500).min(10_000);
    let mut tail: std::collections::VecDeque<String> = std::collections::VecDeque::with_capacity(count);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        if reader.read_until(b'\n', &mut buf)? == 0 {
            break;
        }
        if tail.len() == count {
            tail.pop_front();
        }
        if count > 0 {
            tail.push_back(
                String::from_utf8_lossy(&buf)
                    .trim_end_matches(['\r', '\n'])
                    .to_string(),
            );
        }
    }

    Ok(tail.into())
}

#[tauri::command]
pub async fn log_start_tailing(
    app: AppHandle,
    state: State<'_, AppState>,
    path: String,
) -> Result<(), AppError> {
    let validated_path = validate_log_path(&path)?;

    // Cancel any existing tailing task
    {
        let mut cancel_guard = state
            .log_tail_cancel
            .lock()
            .map_err(|e| AppError::Service(e.to_string()))?;
        if let Some(old_token) = cancel_guard.take() {
            old_token.cancel();
        }
        let token = CancellationToken::new();
        *cancel_guard = Some(token.clone());

        let file_name = validated_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("unknown")
            .to_string();

        let path_str = validated_path.to_string_lossy().to_string();

        // Start at the current end: the frontend already loaded the existing
        // content via log_read_file, so only stream lines appended from now on.
        let mut last_pos = std::fs::metadata(&validated_path)
            .map(|m| m.len())
            .unwrap_or(0);

        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = token.cancelled() => {
                        break;
                    }
                    _ = tokio::time::sleep(tokio::time::Duration::from_millis(500)) => {
                        let Ok(file) = std::fs::File::open(&path_str) else { continue };
                        let Ok(metadata) = file.metadata() else { continue };
                        let current_size = metadata.len();
                        if current_size < last_pos {
                            // File was truncated/rotated: start over from the beginning
                            last_pos = 0;
                        }
                        if current_size == last_pos {
                            continue;
                        }
                        let mut reader = BufReader::new(file);
                        if reader.seek(SeekFrom::Start(last_pos)).is_err() {
                            continue;
                        }
                        // Emit only complete lines up to the observed size; a trailing
                        // partial line is picked up on the next tick.
                        let mut reader = reader.take(current_size - last_pos);
                        let mut buf = Vec::new();
                        loop {
                            buf.clear();
                            match reader.read_until(b'\n', &mut buf) {
                                Ok(n) if n > 0 && buf.ends_with(b"\n") => {
                                    last_pos += n as u64;
                                    let line = String::from_utf8_lossy(&buf)
                                        .trim_end_matches(['\r', '\n'])
                                        .to_string();
                                    let _ = app.emit(
                                        "log-line",
                                        LogLine {
                                            file: file_name.clone(),
                                            line,
                                        },
                                    );
                                }
                                _ => break,
                            }
                        }
                    }
                }
            }
        });
    }

    Ok(())
}

#[tauri::command]
pub fn log_stop_tailing(state: State<'_, AppState>) -> Result<(), AppError> {
    let mut cancel_guard = state
        .log_tail_cancel
        .lock()
        .map_err(|e| AppError::Service(e.to_string()))?;
    if let Some(token) = cancel_guard.take() {
        token.cancel();
    }
    Ok(())
}

#[tauri::command]
pub fn log_clear_file(path: String) -> Result<(), AppError> {
    let validated_path = validate_log_path(&path)?;
    std::fs::write(&validated_path, "")?;
    log::info!("Cleared log file: {}", validated_path.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_tree(name: &str) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!("lokcaldev-test-{}-{}", std::process::id(), name));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("logs")).unwrap();
        std::fs::write(root.join("logs/nginx.log"), "line").unwrap();
        std::fs::write(root.join("secret.txt"), "secret").unwrap();
        root
    }

    #[test]
    fn log_path_must_stay_inside_the_logs_dir() {
        let root = temp_tree("log-path");
        let logs = root.join("logs");
        let s = |p: std::path::PathBuf| p.to_string_lossy().to_string();

        let ok = validate_path_in(&logs, &s(logs.join("nginx.log"))).unwrap();
        assert!(ok.ends_with("logs/nginx.log") || ok.ends_with("logs\\nginx.log"), "{ok:?}");
        // Not created yet is fine as long as it is inside.
        assert!(validate_path_in(&logs, &s(logs.join("new.log"))).is_ok());

        let outside = validate_path_in(&logs, &s(root.join("secret.txt"))).unwrap_err();
        assert!(outside.to_string().contains("outside the logs directory"), "{outside}");
        let dotdot = validate_path_in(&logs, &s(logs.join("..").join("secret.txt"))).unwrap_err();
        assert!(dotdot.to_string().contains("outside the logs directory"), "{dotdot}");

        std::fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_out_of_the_logs_dir_are_rejected() {
        let root = temp_tree("log-symlink");
        let logs = root.join("logs");
        std::os::unix::fs::symlink(root.join("secret.txt"), logs.join("leak.log")).unwrap();
        std::os::unix::fs::symlink(root.join("not-there.txt"), logs.join("dangling.log")).unwrap();

        let leak = validate_path_in(&logs, &logs.join("leak.log").to_string_lossy()).unwrap_err();
        assert!(leak.to_string().contains("outside the logs directory"), "{leak}");
        let dangling = validate_path_in(&logs, &logs.join("dangling.log").to_string_lossy()).unwrap_err();
        assert!(dangling.to_string().contains("Invalid log file path"), "{dangling}");

        std::fs::remove_dir_all(&root).unwrap();
    }
}
