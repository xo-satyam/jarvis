//! Model download pipeline (Plan §15.2, Phase 2 Week 11).
//!
//! Resumable HTTP, SHA-256 verification, per-OS storage paths. Network I/O is
//! isolated here; the hashing/verification logic is pure and unit-tested.

use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

use crate::error::{JarvisError, Result};
use crate::platform::models_dir;

#[derive(Debug, Clone)]
pub struct ModelSpec {
    pub file_name: String,
    pub url: String,
    pub sha256: String,
    pub size_bytes: u64,
}

impl ModelSpec {
    pub fn local_path(&self) -> PathBuf {
        models_dir().join(&self.file_name)
    }
}

/// Compute the SHA-256 of a file as a lowercase hex string.
pub fn sha256_file(path: &Path) -> Result<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    std::io::copy(&mut file, &mut hasher)?;
    Ok(hex(&hasher.finalize()))
}

/// Compute the SHA-256 of bytes (testable without the filesystem).
pub fn sha256_bytes(data: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(data);
    hex(&h.finalize())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Verify an already-downloaded model against its expected hash. When the spec
/// has an empty `sha256` (some model repos don't publish stable per-file
/// hashes), a present non-empty file is accepted.
pub fn verify(spec: &ModelSpec) -> Result<bool> {
    let path = spec.local_path();
    if !path.exists() {
        return Ok(false);
    }
    if spec.sha256.is_empty() {
        return Ok(std::fs::metadata(&path).map(|m| m.len() > 0).unwrap_or(false));
    }
    let actual = sha256_file(&path)?;
    Ok(actual.eq_ignore_ascii_case(&spec.sha256))
}

/// Download a model with resume support, then verify. Blocking reqwest is used
/// (the manager runs this off the UI thread). Returns the local path.
pub fn download_and_verify(
    spec: &ModelSpec,
    mut progress: impl FnMut(u64, u64),
) -> Result<PathBuf> {
    let path = spec.local_path();
    if verify(spec)? {
        tracing::info!("model already present and verified: {}", spec.file_name);
        return Ok(path);
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }

    let part = path.with_extension("part");
    let existing = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);

    let client = crate::observability::http_client();
    let mut req = client.get(&spec.url).header("User-Agent", "JARVIS/0.1.0");
    if existing > 0 {
        req = req.header("Range", format!("bytes={existing}-"));
    }
    let mut resp = req
        .send()
        .map_err(|e| JarvisError::NetworkTimeout(e.to_string()))?;
    if !resp.status().is_success() && resp.status().as_u16() != 206 {
        return Err(JarvisError::NetworkTimeout(format!("HTTP {}", resp.status())));
    }

    use std::io::Write;
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(existing > 0)
        .write(true)
        .open(&part)?;
    let mut downloaded = existing;
    let total = spec.size_bytes.max(existing);
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = std::io::Read::read(&mut resp, &mut buf)?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n])?;
        downloaded += n as u64;
        progress(downloaded, total);
    }
    file.flush()?;
    std::fs::rename(&part, &path)?;

    if !verify(spec)? {
        std::fs::remove_file(&path).ok();
        return Err(JarvisError::Other(format!(
            "SHA-256 mismatch for {} — download discarded",
            spec.file_name
        )));
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_known_vector() {
        // SHA-256("abc")
        assert_eq!(
            sha256_bytes(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn verify_missing_file_is_false() {
        let spec = ModelSpec {
            file_name: "does-not-exist.gguf".into(),
            url: "http://localhost/x".into(),
            sha256: "deadbeef".into(),
            size_bytes: 0,
        };
        assert!(!verify(&spec).unwrap());
    }

    #[test]
    fn sha256_file_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("f.bin");
        std::fs::write(&p, b"abc").unwrap();
        assert_eq!(sha256_file(&p).unwrap(), sha256_bytes(b"abc"));
    }
}
