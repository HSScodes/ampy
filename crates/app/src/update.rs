//! Signed update-feed verification and user-approved package staging.

use anyhow::{Context, Result};
use base64::Engine;
use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::PathBuf;
use std::time::Duration;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateManifest {
    pub version: String,
    pub release_notes: String,
    pub package_url: String,
    pub sha256: String,
    pub signature: String,
}

impl UpdateManifest {
    fn signed_payload(&self) -> String {
        format!(
            "{}\n{}\n{}\n{}",
            self.version, self.release_notes, self.package_url, self.sha256
        )
    }
}

pub fn check(feed_url: &str, public_key_base64: &str) -> Result<UpdateManifest> {
    require_https(feed_url)?;
    let response = http_agent()
        .get(feed_url)
        .call()
        .with_context(|| format!("fetch update feed {feed_url}"))?;
    let manifest: UpdateManifest =
        serde_json::from_reader(response.into_reader()).context("parse update feed")?;
    verify(&manifest, public_key_base64)?;
    Ok(manifest)
}

pub fn stage(manifest: &UpdateManifest) -> Result<PathBuf> {
    require_https(&manifest.package_url)?;
    validate_version(&manifest.version)?;
    let response = http_agent()
        .get(&manifest.package_url)
        .call()
        .with_context(|| format!("download update package {}", manifest.package_url))?;
    let mut bytes = Vec::new();
    response
        .into_reader()
        .read_to_end(&mut bytes)
        .context("read update package")?;
    let digest = format!("{:x}", Sha256::digest(&bytes));
    if !digest.eq_ignore_ascii_case(&manifest.sha256) {
        anyhow::bail!("update package hash mismatch");
    }
    let directory = dirs::data_local_dir()
        .context("local application-data directory is unavailable")?
        .join("ProductDashboard")
        .join("updates")
        .join(&manifest.version);
    fs::create_dir_all(&directory).context("create update staging directory")?;
    let path = directory.join(package_name());
    fs::write(&path, bytes).with_context(|| format!("write {}", path.display()))?;
    Ok(path)
}

fn http_agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(30))
        .build()
}

pub fn install_staged(manifest: &UpdateManifest) -> Result<()> {
    validate_version(&manifest.version)?;
    let path = staged_path(&manifest.version)?;
    if !path.is_file() {
        anyhow::bail!("verified update has not been staged");
    }
    #[cfg(windows)]
    {
        std::process::Command::new("msiexec.exe")
            .args(["/i", path.to_string_lossy().as_ref()])
            .spawn()
            .context("open Windows Installer")?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        anyhow::bail!("automatic installation is unavailable on this platform")
    }
}

fn staged_path(version: &str) -> Result<PathBuf> {
    validate_version(version)?;
    Ok(dirs::data_local_dir()
        .context("local application-data directory is unavailable")?
        .join("ProductDashboard")
        .join("updates")
        .join(version)
        .join(package_name()))
}

fn package_name() -> &'static str {
    if cfg!(windows) {
        "product-dashboard-update.msi"
    } else {
        "product-dashboard-update.bin"
    }
}

fn require_https(url: &str) -> Result<()> {
    if !url.starts_with("https://") {
        anyhow::bail!("update URLs must use HTTPS");
    }
    Ok(())
}

fn validate_version(version: &str) -> Result<()> {
    if version.is_empty()
        || version.len() > 64
        || !version
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'))
        || version.contains("..")
    {
        anyhow::bail!("update version is not a safe path component");
    }
    Ok(())
}

pub fn verify(manifest: &UpdateManifest, public_key_base64: &str) -> Result<()> {
    let key_bytes = base64::engine::general_purpose::STANDARD
        .decode(public_key_base64)
        .context("decode update public key")?;
    let signature_bytes = base64::engine::general_purpose::STANDARD
        .decode(&manifest.signature)
        .context("decode update signature")?;
    let key = VerifyingKey::from_bytes(
        key_bytes
            .as_slice()
            .try_into()
            .context("update public key must contain 32 bytes")?,
    )
    .context("invalid update public key")?;
    let signature = Signature::from_slice(&signature_bytes).context("invalid update signature")?;
    key.verify(manifest.signed_payload().as_bytes(), &signature)
        .context("update-feed signature verification failed")
}

use std::io::Read;

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    #[test]
    fn verifies_signed_manifest_and_rejects_tampering() {
        let signing = SigningKey::from_bytes(&[7; 32]);
        let mut manifest = UpdateManifest {
            version: "1.2.3".to_owned(),
            release_notes: "Release notes".to_owned(),
            package_url: "https://example.invalid/update.exe".to_owned(),
            sha256: "abc".to_owned(),
            signature: String::new(),
        };
        manifest.signature = base64::engine::general_purpose::STANDARD.encode(
            signing
                .sign(manifest.signed_payload().as_bytes())
                .to_bytes(),
        );
        let public_key =
            base64::engine::general_purpose::STANDARD.encode(signing.verifying_key().to_bytes());
        assert!(verify(&manifest, &public_key).is_ok());
        manifest.version = "9.9.9".to_owned();
        assert!(verify(&manifest, &public_key).is_err());
    }

    #[test]
    fn rejects_unsafe_versions_and_insecure_urls() {
        assert!(validate_version("../escape").is_err());
        assert!(validate_version("1.2.3-beta").is_ok());
        assert!(require_https("http://example.invalid/feed.json").is_err());
        assert!(require_https("https://example.invalid/feed.json").is_ok());
    }
}
