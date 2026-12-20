//! GitHub Releases based update checks and installer download/launch support.

use serde_json::Value;
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const UPDATE_REPOSITORY: &str = "Fulcrum007/oxide-publisher";
pub const LATEST_RELEASE_URL: &str =
    "https://api.github.com/repos/Fulcrum007/oxide-publisher/releases/latest";
pub const UPDATE_INSTALLER_HOST_PREFIX: &str =
    "https://github.com/Fulcrum007/oxide-publisher/releases/download/";

#[derive(Clone, Debug)]
pub struct ReleaseInfo {
    pub tag: String,
    pub version: String,
    pub notes: String,
    pub html_url: String,
    pub asset_name: String,
    pub download_url: String,
    pub size: u64,
    pub sha256: Option<String>,
}

pub fn current_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

fn release_version_parts(version: &str) -> Option<(u64, u64, u64)> {
    let cleaned = version.trim().trim_start_matches(['v', 'V']);
    let core = cleaned.split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next().unwrap_or("0").parse().ok()?;
    let patch = parts.next().unwrap_or("0").parse().ok()?;
    Some((major, minor, patch))
}

pub fn is_newer_version(latest: &str, current: &str) -> bool {
    match (
        release_version_parts(latest),
        release_version_parts(current),
    ) {
        (Some(latest), Some(current)) => latest > current,
        _ => false,
    }
}

fn http_agent(timeout: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .build()
        .into()
}

pub fn parse_latest_release_json(text: &str) -> Result<ReleaseInfo, String> {
    let value: Value =
        serde_json::from_str(text).map_err(|err| format!("Invalid update response: {}", err))?;
    let tag = value
        .get("tag_name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|tag| !tag.is_empty())
        .ok_or_else(|| "Update response has no release tag.".to_string())?;
    let version = tag.trim_start_matches(['v', 'V']).to_string();
    let notes = value
        .get("body")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let html_url = value
        .get("html_url")
        .and_then(Value::as_str)
        .filter(|url| url.starts_with("https://github.com/"))
        .unwrap_or("https://github.com/Fulcrum007/oxide-publisher/releases")
        .to_string();
    let assets = value
        .get("assets")
        .and_then(Value::as_array)
        .ok_or_else(|| "Update response has no release assets.".to_string())?;
    let asset = assets
        .iter()
        .find(|asset| {
            asset
                .get("name")
                .and_then(Value::as_str)
                .is_some_and(|name| name.ends_with("-setup.exe"))
        })
        .ok_or_else(|| "The latest release has no Windows setup installer.".to_string())?;
    let asset_name = asset
        .get("name")
        .and_then(Value::as_str)
        .filter(|name| !name.is_empty())
        .ok_or_else(|| "The installer asset has no name.".to_string())?
        .to_string();
    let download_url = asset
        .get("browser_download_url")
        .and_then(Value::as_str)
        .filter(|url| url.starts_with(UPDATE_INSTALLER_HOST_PREFIX))
        .ok_or_else(|| "The installer asset URL is not a trusted GitHub release URL.".to_string())?
        .to_string();
    let size = asset.get("size").and_then(Value::as_u64).unwrap_or(0);
    let sha256 = asset
        .get("digest")
        .and_then(Value::as_str)
        .and_then(|digest| digest.strip_prefix("sha256:"))
        .map(str::to_ascii_lowercase);

    Ok(ReleaseInfo {
        tag: tag.to_string(),
        version,
        notes,
        html_url,
        asset_name,
        download_url,
        size,
        sha256,
    })
}

pub fn fetch_latest_release() -> Result<ReleaseInfo, String> {
    let agent = http_agent(Duration::from_secs(20));
    let mut response = agent
        .get(LATEST_RELEASE_URL)
        .header(
            "User-Agent",
            concat!("OxideStudioPublisher/", env!("CARGO_PKG_VERSION")),
        )
        .header("Accept", "application/vnd.github+json")
        .call()
        .map_err(|err| format!("Could not check GitHub for updates: {}", err))?;
    let body = response
        .body_mut()
        .read_to_string()
        .map_err(|err| format!("Could not read the update response: {}", err))?;
    parse_latest_release_json(&body)
}

#[cfg(test)]
fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|byte| format!("{:02x}", byte)).collect()
}

/// Inno Setup rejects `\\?\` verbatim paths in `/DIR` (the `?` is an invalid folder-name
/// character), so convert any Rust canonicalized path back to a normal Windows path before
/// handing it to the update launcher.
fn strip_verbatim_prefix(path: PathBuf) -> PathBuf {
    let Some(path_str) = path.to_str() else {
        return path;
    };
    if let Some(unc) = path_str.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{unc}"));
    }
    if let Some(normal) = path_str.strip_prefix(r"\\?\") {
        return PathBuf::from(normal);
    }
    path
}

pub fn download_installer(release: &ReleaseInfo) -> Result<String, String> {
    let Some(expected) = release.sha256.as_ref().filter(|sha| !sha.is_empty()) else {
        return Err(
            "This release does not publish a SHA-256 digest. Use Open Release Page instead."
                .to_string(),
        );
    };
    if !release
        .download_url
        .starts_with(UPDATE_INSTALLER_HOST_PREFIX)
    {
        return Err("Refusing to download from an untrusted URL.".to_string());
    }
    let file_name = Path::new(&release.asset_name)
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| "The installer asset has no usable file name.".to_string())?;
    let destination = std::env::temp_dir().join(file_name);
    let partial = destination.with_extension("part");
    let agent = http_agent(Duration::from_secs(300));
    let mut response = agent
        .get(&release.download_url)
        .header(
            "User-Agent",
            concat!("OxideStudioPublisher/", env!("CARGO_PKG_VERSION")),
        )
        .call()
        .map_err(|err| format!("Could not download the update: {}", err))?;
    let mut reader = response.body_mut().as_reader();
    let mut file = std::fs::File::create(&partial)
        .map_err(|err| format!("Could not create the update download: {}", err))?;
    let mut buffer = [0u8; 64 * 1024];
    let mut hasher = Sha256::new();
    loop {
        let read = reader
            .read(&mut buffer)
            .map_err(|err| format!("Could not read the update download: {}", err))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        file.write_all(&buffer[..read])
            .map_err(|err| format!("Could not write the update download: {}", err))?;
    }
    file.sync_all()
        .map_err(|err| format!("Could not finish the update download: {}", err))?;
    drop(file);
    let downloaded_size = std::fs::metadata(&partial)
        .map(|meta| meta.len())
        .unwrap_or(0);
    let actual = format!("{:x}", hasher.finalize());
    if !actual.eq_ignore_ascii_case(expected) {
        let _ = std::fs::remove_file(&partial);
        return Err(format!(
            "Update verification failed: SHA-256 mismatch after {} bytes (expected {}, got {}).",
            downloaded_size, expected, actual
        ));
    }
    std::fs::rename(&partial, &destination)
        .map_err(|err| format!("Could not finalize the update installer: {}", err))?;
    Ok(destination.to_string_lossy().into_owned())
}

/// Spawn a detached helper that waits briefly for this process to exit, runs the installer
/// silently in the current installation directory, then relaunches the app.
pub fn install_and_restart(installer: &Path) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        use std::process::Command;

        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let exe = std::env::current_exe()
            .map_err(|err| format!("Could not locate the running application: {}", err))?;
        let exe = strip_verbatim_prefix(exe);
        let install_dir = exe
            .parent()
            .ok_or_else(|| "Could not determine the application folder.".to_string())?;
        let script = std::env::temp_dir().join(format!("oxide-update-{}.cmd", std::process::id()));
        let installer = strip_verbatim_prefix(installer.to_path_buf());
        let script_text = format!(
            "@echo off\r\nping 127.0.0.1 -n 3 >nul\r\nstart \"\" /wait \"{}\" /VERYSILENT /SUPPRESSMSGBOXES /NORESTART /CLOSEAPPLICATIONS /DIR=\"{}\"\r\nstart \"\" \"{}\"\r\ndel \"%~f0\"\r\n",
            installer.display(),
            install_dir.display(),
            exe.display()
        );
        std::fs::write(&script, script_text)
            .map_err(|err| format!("Could not create the update launcher: {}", err))?;
        Command::new("cmd.exe")
            .args(["/C", &script.to_string_lossy()])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|err| format!("Could not start the update installer: {}", err))?;
        Ok(())
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = installer;
        Err("Automatic installer restart is currently Windows-only.".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_comparison_handles_tags_and_prerelease_suffixes() {
        assert!(is_newer_version("v1.53.0", "1.52.1"));
        assert!(is_newer_version("1.53.0", "1.52.9"));
        assert!(!is_newer_version("1.52.1", "1.52.1"));
        assert!(!is_newer_version("1.52.0", "1.52.1"));
        assert!(!is_newer_version("not-a-version", "1.52.1"));
    }

    #[test]
    fn sha256_hex_matches_known_vector() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn release_json_selects_setup_asset_and_digest() {
        let json = r#"{
            "tag_name":"v9.8.7",
            "body":"notes",
            "html_url":"https://github.com/Fulcrum007/oxide-publisher/releases/tag/v9.8.7",
            "assets":[
                {"name":"oxide-studio-publisher-9.8.7-win64.zip","browser_download_url":"https://github.com/Fulcrum007/oxide-publisher/releases/download/v9.8.7/oxide-studio-publisher-9.8.7-win64.zip","size":2},
                {"name":"oxide-studio-publisher-9.8.7-setup.exe","browser_download_url":"https://github.com/Fulcrum007/oxide-publisher/releases/download/v9.8.7/oxide-studio-publisher-9.8.7-setup.exe","size":1,"digest":"sha256:ABCDEF"}
            ]
        }"#;
        let release = parse_latest_release_json(json).expect("parse release");
        assert_eq!(release.version, "9.8.7");
        assert_eq!(release.asset_name, "oxide-studio-publisher-9.8.7-setup.exe");
        assert_eq!(release.sha256.as_deref(), Some("abcdef"));
        assert_eq!(release.size, 1);
    }

    #[test]
    fn release_json_rejects_untrusted_asset_url() {
        let json = r#"{
            "tag_name":"v1.0.0",
            "assets":[{"name":"x-setup.exe","browser_download_url":"https://example.com/x-setup.exe"}]
        }"#;
        assert!(parse_latest_release_json(json).is_err());
    }

    #[test]
    fn strips_verbatim_prefix_before_passing_install_dir() {
        assert_eq!(
            strip_verbatim_prefix(PathBuf::from(
                r"\\?\C:\Users\PDT\AppData\Local\Programs\Oxide Studio Publisher"
            )),
            PathBuf::from(r"C:\Users\PDT\AppData\Local\Programs\Oxide Studio Publisher")
        );
        assert_eq!(
            strip_verbatim_prefix(PathBuf::from(r"\\?\UNC\server\share\folder")),
            PathBuf::from(r"\\server\share\folder")
        );
    }
}
