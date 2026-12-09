//! One-command MCP client config generator (`claude`, `cursor`, `vscode`, `print`).

use crate::atomic::atomic_write;
use serde::Serialize;
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Serialize)]
pub struct SetupResult {
    pub client: String,
    pub written: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_file: Option<String>,
    pub snippet: Value,
}

pub fn cmd_setup(
    root_dir: &Path,
    client: &str,
    write: bool,
    use_global_bin: bool,
) -> Result<SetupResult, String> {
    let norm_client = client.trim().to_lowercase();
    let root_abs = fs::canonicalize(root_dir).unwrap_or_else(|_| root_dir.to_path_buf());
    let root_str_raw = root_abs.to_string_lossy().to_string();
    let root_str = root_str_raw
        .strip_prefix(r"\\?\")
        .map(str::to_string)
        .unwrap_or(root_str_raw);

    let command_str = if use_global_bin {
        "braingraph".to_string()
    } else {
        std::env::current_exe()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|_| "braingraph".to_string())
    };

    let server_key = if norm_client == "vscode" {
        "servers"
    } else {
        "mcpServers"
    };
    let entry = json!({
        "command": command_str,
        "args": ["--root", root_str, "mcp"]
    });
    let snippet = json!({
        server_key: {
            "braingraph": entry
        }
    });

    if !write || norm_client == "print" {
        return Ok(SetupResult {
            client: norm_client,
            written: false,
            target_file: None,
            snippet,
        });
    }

    let target_path: PathBuf = match norm_client.as_str() {
        "claude" => root_dir.join(".mcp.json"),
        "cursor" => root_dir.join(".cursor").join("mcp.json"),
        "vscode" => root_dir.join(".vscode").join("mcp.json"),
        other => {
            return Err(format!(
                "unsupported client '{}'; choose one of: claude, cursor, vscode, print",
                other
            ));
        }
    };

    let mut existing: Value = if target_path.is_file() {
        let raw = fs::read_to_string(&target_path).map_err(|e| e.to_string())?;
        serde_json::from_str(&raw)
            .map_err(|e| format!("existing {} is invalid JSON: {}", target_path.display(), e))?
    } else {
        json!({})
    };

    let root_obj = existing.as_object_mut().ok_or_else(|| {
        format!(
            "{} must contain a top-level JSON object",
            target_path.display()
        )
    })?;
    let servers = root_obj
        .entry(server_key.to_string())
        .or_insert_with(|| json!({}));
    let servers_obj = servers.as_object_mut().ok_or_else(|| {
        format!(
            "`{}` in {} must be a JSON object",
            server_key,
            target_path.display()
        )
    })?;
    servers_obj.insert("braingraph".to_string(), entry);

    let ser = serde_json::to_string_pretty(&existing).map_err(|e| e.to_string())?;
    atomic_write(&target_path, &format!("{}\n", ser)).map_err(|e| e.to_string())?;

    Ok(SetupResult {
        client: norm_client,
        written: true,
        target_file: Some(target_path.to_string_lossy().replace('\\', "/")),
        snippet: existing,
    })
}
