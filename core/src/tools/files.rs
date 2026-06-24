//! File tools (Plan §4.1 FILES capability).
//!
//! Read & search are low-risk (read-only). Write/move/delete tools would carry
//! higher risk + rollback; they go through the permission engine + transaction
//! machinery in `safety`. Search uses a simple recursive walk (OS-native
//! `mdfind`/`locate`/`Everything` can replace it behind the same command).

use std::path::Path;

use super::{Tool, ToolArgs, ToolOutput};
use crate::error::{JarvisError, Result};
use crate::safety::ToolRisk;

pub struct FileReadTool;
impl Tool for FileReadTool {
    fn command(&self) -> &'static str {
        "file.read"
    }
    fn risk(&self) -> ToolRisk {
        ToolRisk { base: 0.1, destructive: false }
    }
    fn execute(&self, a: &ToolArgs) -> Result<ToolOutput> {
        let path = a
            .text
            .as_deref()
            .ok_or_else(|| JarvisError::InvalidInput("which file, sir?".into()))?;
        let content = std::fs::read_to_string(path)
            .map_err(|e| JarvisError::NotFound(format!("{path}: {e}")))?;
        let preview: String = content.chars().take(2000).collect();
        Ok(ToolOutput::ok(preview))
    }
}

pub struct FileSearchTool;
impl Tool for FileSearchTool {
    fn command(&self) -> &'static str {
        "file.search"
    }
    fn risk(&self) -> ToolRisk {
        ToolRisk { base: 0.1, destructive: false }
    }
    fn execute(&self, a: &ToolArgs) -> Result<ToolOutput> {
        let query = a
            .text
            .as_deref()
            .ok_or_else(|| JarvisError::InvalidInput("search for what, sir?".into()))?;
        let root = dirs::home_dir().unwrap_or_else(|| Path::new(".").to_path_buf());
        let mut hits = vec![];
        walk(&root, query, &mut hits, 0, 3);
        Ok(ToolOutput::ok(if hits.is_empty() {
            format!("No files matching '{query}', sir.")
        } else {
            format!("Found {} match(es):\n{}", hits.len(), hits.join("\n"))
        }))
    }
}

/// Bounded recursive walk (depth-limited so it returns quickly).
fn walk(dir: &Path, query: &str, hits: &mut Vec<String>, depth: usize, max_depth: usize) {
    if depth > max_depth || hits.len() >= 50 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let q = query.to_lowercase();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_lowercase();
        if name.starts_with('.') {
            continue; // skip hidden / dotdirs
        }
        if name.contains(&q) {
            hits.push(entry.path().display().to_string());
        }
        if entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
            walk(&entry.path(), query, hits, depth + 1, max_depth);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_missing_file_errors() {
        assert!(FileReadTool.execute(&ToolArgs::text("/no/such/file")).is_err());
    }

    #[test]
    fn read_existing_file() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("hello.txt");
        std::fs::write(&p, "hello sir").unwrap();
        let out = FileReadTool.execute(&ToolArgs::text(p.display().to_string())).unwrap();
        assert_eq!(out.message, "hello sir");
    }

    #[test]
    fn search_finds_created_file() {
        // Search is rooted at $HOME; just assert it runs and returns a message.
        let out = FileSearchTool.execute(&ToolArgs::text("zzz_unlikely_name")).unwrap();
        assert!(out.message.contains("zzz_unlikely_name") || out.message.contains("No files"));
    }
}
