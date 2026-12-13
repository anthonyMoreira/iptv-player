//! GitHub Releases auto-updater for `anthonyMoreira/iptv-player`.
//!
//! Queries GitHub Releases (`releases/latest`), compares SemVer tags against
//! `CARGO_PKG_VERSION`, streams the Windows x64 `.zip` or `.exe` asset with
//! real-time progress reporting, and atomically replaces the running Windows
//! binary using `self_replace`.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use futures_util::StreamExt;
use semver::Version;
use serde::Deserialize;
use thiserror::Error;

pub const REPO_OWNER: &str = "anthonyMoreira";
pub const REPO_NAME: &str = "iptv-player";
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Error)]
pub enum UpdateError {
    #[error("Erreur réseau lors de la vérification : {0}")]
    Http(#[from] reqwest::Error),
    #[error("Erreur d'entrée/sortie : {0}")]
    Io(#[from] std::io::Error),
    #[error("Version invalide : {0}")]
    InvalidVersion(String),
    #[error("Aucun exécutable Windows compatible trouvé dans la release {0}")]
    NoWindowsAsset(String),
    #[error("Archive ZIP invalide : {0}")]
    Zip(String),
    #[error("Échec du remplacement de l'exécutable : {0}")]
    Replace(String),
}

#[derive(Debug, Clone)]
pub struct ReleaseInfo {
    pub tag_name: String,
    pub version: Version,
    pub notes: String,
    pub html_url: String,
    pub asset_name: String,
    pub download_url: String,
    pub asset_size: u64,
}

#[derive(Debug, Clone)]
pub enum UpdateCheckOutcome {
    UpToDate { current: String, latest: Option<String> },
    UpdateAvailable(ReleaseInfo),
}

#[derive(Debug, Deserialize)]
struct GithubRelease {
    tag_name: String,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<GithubAsset>,
}

#[derive(Debug, Deserialize)]
struct GithubAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: u64,
}

pub fn parse_semver_tag(tag: &str) -> Result<Version, UpdateError> {
    let cleaned = tag.trim().trim_start_matches(['v', 'V']);
    Version::parse(cleaned).map_err(|e| UpdateError::InvalidVersion(format!("{tag}: {e}")))
}

pub fn is_newer(current_str: &str, candidate: &Version) -> bool {
    match parse_semver_tag(current_str) {
        Ok(current) => candidate > &current,
        Err(_) => false,
    }
}

fn select_windows_asset(assets: &[GithubAsset]) -> Option<&GithubAsset> {
    let is_windows_arch = |lower: &str| {
        !lower.contains("linux")
            && !lower.contains("macos")
            && !lower.contains("darwin")
            && !lower.contains("arm64")
            && !lower.contains("aarch64")
    };

    let is_installer = |lower: &str| lower.contains("setup") || lower.contains("installer");

    // Priority 1: Windows x64 zip archive
    if let Some(a) = assets.iter().find(|a| {
        let l = a.name.to_lowercase();
        l.ends_with(".zip")
            && is_windows_arch(&l)
            && !is_installer(&l)
            && (l.contains("win") || l.contains("x86_64") || l.contains("x64"))
    }) {
        return Some(a);
    }

    // Priority 2: Direct standalone Windows .exe binary (excluding Setup installers)
    if let Some(a) = assets.iter().find(|a| {
        let l = a.name.to_lowercase();
        l.ends_with(".exe") && is_windows_arch(&l) && !is_installer(&l)
    }) {
        return Some(a);
    }

    // Priority 3: Any generic .zip matching the crate name
    assets.iter().find(|a| {
        let l = a.name.to_lowercase();
        l.ends_with(".zip") && is_windows_arch(&l)
    })
}

fn build_http_client() -> Result<reqwest::Client, UpdateError> {
    Ok(reqwest::Client::builder()
        .user_agent(format!("iptv-player/{CURRENT_VERSION}"))
        .connect_timeout(Duration::from_secs(12))
        .timeout(Duration::from_secs(180))
        .build()?)
}

/// Checks GitHub Releases for `anthonyMoreira/iptv-player`.
pub async fn check_for_updates() -> Result<UpdateCheckOutcome, UpdateError> {
    let api_url = format!(
        "https://api.github.com/repos/{REPO_OWNER}/{REPO_NAME}/releases/latest"
    );
    check_for_updates_at(&api_url, CURRENT_VERSION).await
}

/// Checks a configurable GitHub-compatible `releases/latest` endpoint (used directly by tests).
pub async fn check_for_updates_at(
    latest_release_url: &str,
    current_version: &str,
) -> Result<UpdateCheckOutcome, UpdateError> {
    let client = build_http_client()?;
    let resp = client
        .get(latest_release_url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await?;

    // 404 is returned by GitHub when a repo has no published releases yet.
    if resp.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(UpdateCheckOutcome::UpToDate {
            current: current_version.to_string(),
            latest: None,
        });
    }

    let resp = resp.error_for_status()?;
    let release: GithubRelease = resp.json().await?;

    if release.draft || release.prerelease {
        return Ok(UpdateCheckOutcome::UpToDate {
            current: current_version.to_string(),
            latest: Some(release.tag_name),
        });
    }

    let latest_ver = parse_semver_tag(&release.tag_name)?;
    if !is_newer(current_version, &latest_ver) {
        return Ok(UpdateCheckOutcome::UpToDate {
            current: current_version.to_string(),
            latest: Some(release.tag_name),
        });
    }

    let asset = select_windows_asset(&release.assets)
        .ok_or_else(|| UpdateError::NoWindowsAsset(release.tag_name.clone()))?;

    Ok(UpdateCheckOutcome::UpdateAvailable(ReleaseInfo {
        tag_name: release.tag_name,
        version: latest_ver,
        notes: release.body.unwrap_or_default(),
        html_url: release.html_url,
        asset_name: asset.name.clone(),
        download_url: asset.browser_download_url.clone(),
        asset_size: asset.size,
    }))
}

/// Downloads the release asset (streaming progress via `on_progress(downloaded, total)`),
/// extracts `iptv-player.exe` if zipped, and returns the path to the staged new executable.
pub async fn download_and_stage_update<F>(
    release: &ReleaseInfo,
    staging_dir: &Path,
    mut on_progress: F,
) -> Result<PathBuf, UpdateError>
where
    F: FnMut(u64, u64),
{
    std::fs::create_dir_all(staging_dir)?;
    let client = build_http_client()?;
    let resp = client.get(&release.download_url).send().await?.error_for_status()?;

    let total = resp.content_length().unwrap_or(release.asset_size);
    let download_path = staging_dir.join(&release.asset_name);

    {
        let mut file = std::fs::File::create(&download_path)?;
        let mut stream = resp.bytes_stream();
        let mut downloaded: u64 = 0;

        while let Some(chunk) = stream.next().await {
            let chunk = chunk?;
            file.write_all(&chunk)?;
            downloaded += chunk.len() as u64;
            on_progress(downloaded, total);
        }
        file.flush()?;
    }

    if release.asset_name.to_lowercase().ends_with(".zip") {
        let exe_path = extract_exe_from_zip(&download_path, staging_dir)?;
        let _ = extract_compat_vulkan_from_zip(&download_path, staging_dir);
        let _ = std::fs::remove_file(&download_path);
        Ok(exe_path)
    } else {
        Ok(download_path)
    }
}

/// Extracts `iptv-player.exe` (or the first `.exe`) from a downloaded release ZIP archive.
pub fn extract_exe_from_zip(zip_path: &Path, out_dir: &Path) -> Result<PathBuf, UpdateError> {
    let file = std::fs::File::open(zip_path)?;
    let mut archive =
        zip::ZipArchive::new(file).map_err(|e| UpdateError::Zip(e.to_string()))?;

    let mut chosen_index = None;
    for i in 0..archive.len() {
        let entry = archive
            .by_index(i)
            .map_err(|e| UpdateError::Zip(e.to_string()))?;
        if entry.is_dir() {
            continue;
        }
        let lower = entry.name().to_lowercase();
        if lower.ends_with("iptv-player.exe") {
            chosen_index = Some(i);
            break;
        }
        if chosen_index.is_none() && lower.ends_with(".exe") {
            chosen_index = Some(i);
        }
    }

    let idx = chosen_index.ok_or_else(|| {
        UpdateError::Zip("Aucun fichier .exe trouvé dans l'archive ZIP de la release".into())
    })?;

    let mut entry = archive
        .by_index(idx)
        .map_err(|e| UpdateError::Zip(e.to_string()))?;
    let out_exe = out_dir.join("iptv-player-new.exe");
    let mut out_file = std::fs::File::create(&out_exe)?;
    std::io::copy(&mut entry, &mut out_file)?;
    out_file.flush()?;
    Ok(out_exe)
}

/// Optionally extracts `compat/vulkan-1.dll` from a release ZIP archive when present.
fn extract_compat_vulkan_from_zip(
    zip_path: &Path,
    out_dir: &Path,
) -> Result<Option<PathBuf>, UpdateError> {
    let file = std::fs::File::open(zip_path)?;
    let mut archive =
        zip::ZipArchive::new(file).map_err(|e| UpdateError::Zip(e.to_string()))?;

    let mut chosen_index = None;
    for i in 0..archive.len() {
        let entry = archive
            .by_index(i)
            .map_err(|e| UpdateError::Zip(e.to_string()))?;
        if entry.is_dir() {
            continue;
        }
        let lower = entry.name().replace('\\', "/").to_lowercase();
        if lower.ends_with("compat/vulkan-1.dll") || lower.ends_with("/vulkan-1.dll") || lower == "vulkan-1.dll" {
            chosen_index = Some(i);
            break;
        }
    }

    let Some(idx) = chosen_index else {
        return Ok(None);
    };

    let mut entry = archive
        .by_index(idx)
        .map_err(|e| UpdateError::Zip(e.to_string()))?;
    let compat_out_dir = out_dir.join("compat");
    std::fs::create_dir_all(&compat_out_dir)?;
    let out_vk = compat_out_dir.join("vulkan-1.dll");
    let mut out_file = std::fs::File::create(&out_vk)?;
    std::io::copy(&mut entry, &mut out_file)?;
    out_file.flush()?;
    Ok(Some(out_vk))
}

/// Atomically replaces the currently running executable on Windows using `self_replace`,
/// and copies any staged `compat/vulkan-1.dll` alongside it.
pub fn apply_staged_update(new_exe: &Path) -> Result<(), UpdateError> {
    if let (Some(stage_dir), Ok(cur_exe)) = (new_exe.parent(), std::env::current_exe()) {
        let staged_vk = stage_dir.join("compat").join("vulkan-1.dll");
        if staged_vk.is_file() {
            if let Some(app_dir) = cur_exe.parent() {
                let target_compat = app_dir.join("compat");
                if std::fs::create_dir_all(&target_compat).is_ok() {
                    let target_vk = target_compat.join("vulkan-1.dll");
                    // Best-effort copy: ignore if already loaded and locked in memory
                    let _ = std::fs::copy(&staged_vk, &target_vk);
                }
            }
            let _ = std::fs::remove_file(&staged_vk);
        }
    }
    self_replace::self_replace(new_exe).map_err(|e| UpdateError::Replace(e.to_string()))?;
    let _ = std::fs::remove_file(new_exe);
    Ok(())
}

/// Spawns a fresh instance of the newly updated executable so the user can restart cleanly.
pub fn spawn_restarted_app() -> Result<(), UpdateError> {
    let exe = std::env::current_exe()?;
    std::process::Command::new(exe).spawn()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::*;

    #[test]
    fn compares_semver_tags_correctly() {
        let v020 = parse_semver_tag("v0.2.0").unwrap();
        let v010 = parse_semver_tag("0.1.0").unwrap();
        assert!(is_newer("0.1.0", &v020));
        assert!(!is_newer("0.1.0", &v010));
        assert!(!is_newer("0.2.0", &v010));
    }

    #[test]
    fn picks_windows_x64_zip_and_ignores_setup_installer_exe() {
        let assets = vec![
            GithubAsset {
                name: "iptv-player-setup-windows-x86_64.exe".into(),
                browser_download_url: "https://example.test/setup.exe".into(),
                size: 500,
            },
            GithubAsset {
                name: "iptv-player-linux-x86_64.tar.gz".into(),
                browser_download_url: "https://example.test/linux".into(),
                size: 100,
            },
            GithubAsset {
                name: "iptv-player-windows-x86_64.zip".into(),
                browser_download_url: "https://example.test/win.zip".into(),
                size: 200,
            },
        ];
        let picked = select_windows_asset(&assets).expect("must pick windows zip");
        assert_eq!(picked.name, "iptv-player-windows-x86_64.zip");

        // Even if only setup .exe and raw .exe exist, must pick raw .exe, never setup .exe
        let exe_only = vec![
            GithubAsset {
                name: "iptv-player-setup-windows-x86_64.exe".into(),
                browser_download_url: "https://example.test/setup.exe".into(),
                size: 500,
            },
            GithubAsset {
                name: "iptv-player-windows-x86_64.exe".into(),
                browser_download_url: "https://example.test/raw.exe".into(),
                size: 200,
            },
        ];
        let picked2 = select_windows_asset(&exe_only).expect("must pick raw exe");
        assert_eq!(picked2.name, "iptv-player-windows-x86_64.exe");
    }

    #[test]
    fn extracts_exe_from_release_zip() {
        let dir = std::env::temp_dir().join("iptv_updater_zip_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let zip_path = dir.join("release.zip");
        {
            let file = std::fs::File::create(&zip_path).unwrap();
            let mut zw = zip::ZipWriter::new(file);
            let opts = zip::write::SimpleFileOptions::default();
            zw.start_file("iptv-player/iptv-player.exe", opts).unwrap();
            zw.write_all(b"MZ-FAKE-PE-BINARY").unwrap();
            zw.start_file("iptv-player/compat/vulkan-1.dll", opts).unwrap();
            zw.write_all(b"MZ-FAKE-VULKAN-DLL").unwrap();
            zw.finish().unwrap();
        }

        let extracted = extract_exe_from_zip(&zip_path, &dir).unwrap();
        assert_eq!(std::fs::read(&extracted).unwrap(), b"MZ-FAKE-PE-BINARY");
        let extracted_vk = extract_compat_vulkan_from_zip(&zip_path, &dir)
            .unwrap()
            .expect("compat vulkan-1.dll should be extracted");
        assert_eq!(std::fs::read(&extracted_vk).unwrap(), b"MZ-FAKE-VULKAN-DLL");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn end_to_end_mock_github_release_check_and_download() {
        // Build a tiny zip payload in memory
        let mut zip_buf = std::io::Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut zip_buf);
            let opts = zip::write::SimpleFileOptions::default();
            zw.start_file("iptv-player.exe", opts).unwrap();
            zw.write_all(b"MZ-UPDATED-VERSION-0.2.0").unwrap();
            zw.finish().unwrap();
        }
        let zip_bytes = zip_buf.into_inner();

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let zip_for_srv = zip_bytes.clone();

        let server = tokio::spawn(async move {
            for _ in 0..2 {
                let (mut sock, _) = listener.accept().await.unwrap();
                let mut req_buf = [0u8; 1024];
                let n = sock.read(&mut req_buf).await.unwrap();
                let req_str = String::from_utf8_lossy(&req_buf[..n]);

                if req_str.starts_with("GET /releases/latest ") {
                    let body = format!(
                        r#"{{"tag_name":"v0.2.0","body":"Nouveautés v0.2.0","html_url":"https://github.com/anthonyMoreira/iptv-player/releases/tag/v0.2.0","draft":false,"prerelease":false,"assets":[{{"name":"iptv-player-windows-x86_64.zip","browser_download_url":"http://{addr}/download/win.zip","size":{}}}]}}"#,
                        zip_for_srv.len()
                    );
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    sock.write_all(resp.as_bytes()).await.unwrap();
                } else {
                    let header = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/zip\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        zip_for_srv.len()
                    );
                    sock.write_all(header.as_bytes()).await.unwrap();
                    sock.write_all(&zip_for_srv).await.unwrap();
                }
            }
        });

        let check_url = format!("http://{addr}/releases/latest");
        let outcome = check_for_updates_at(&check_url, "0.1.0").await.unwrap();
        let release = match outcome {
            UpdateCheckOutcome::UpdateAvailable(r) => r,
            other => panic!("Expected UpdateAvailable, got {other:?}"),
        };
        assert_eq!(release.tag_name, "v0.2.0");

        let stage_dir = std::env::temp_dir().join("iptv_updater_e2e_stage");
        let _ = std::fs::remove_dir_all(&stage_dir);
        let mut progress_hits = 0usize;
        let staged = download_and_stage_update(&release, &stage_dir, |done, total| {
            if done > 0 && total > 0 {
                progress_hits += 1;
            }
        })
        .await
        .unwrap();

        assert!(progress_hits >= 1);
        assert_eq!(std::fs::read(&staged).unwrap(), b"MZ-UPDATED-VERSION-0.2.0");

        let _ = std::fs::remove_dir_all(&stage_dir);
        server.await.unwrap();
    }

    #[tokio::test]
    async fn live_github_repo_handles_no_releases_gracefully() {
        // Verifies the real target repo anthonyMoreira/iptv-player returns Ok (either UpToDate or UpdateAvailable)
        let res = check_for_updates().await;
        assert!(res.is_ok(), "GitHub check failed: {res:?}");
    }
}
