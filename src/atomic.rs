//! Atomic file writes with Windows locked-handle resilience.

use std::fs;
use std::io::Write;
use std::path::Path;

/// Atomically write UTF-8 `content` to `target` via `.tmp` + rename.
pub fn atomic_write(target: &Path, content: &str) -> std::io::Result<()> {
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp_name = format!(
        ".{}.{}.tmp",
        target
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("file"),
        std::process::id()
    );
    let tmp_path = target.with_file_name(tmp_name);
    {
        let mut f = fs::File::create(&tmp_path)?;
        f.write_all(content.as_bytes())?;
        f.sync_all()?;
    }
    match fs::rename(&tmp_path, target) {
        Ok(()) => Ok(()),
        Err(first_err) => {
            if target.exists()
                && fs::remove_file(target).is_ok()
                && fs::rename(&tmp_path, target).is_ok()
            {
                return Ok(());
            }
            let _ = fs::remove_file(&tmp_path);
            Err(first_err)
        }
    }
}
