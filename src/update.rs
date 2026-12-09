use semver::Version;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

const RELEASE_API: &str = "https://api.github.com/repos/zxma-25/RustyDAW/releases/latest";
const RELEASE_DOWNLOADS: &str =
    "https://github.com/zxma-25/RustyDAW/releases/download/";
const RELEASE_PAGE: &str =
    "https://github.com/zxma-25/RustyDAW/releases/";
const RELEASE_EXPANDED_ASSETS: &str =
    "https://github.com/zxma-25/RustyDAW/releases/expanded_assets/";
const RELEASE_LATEST_PAGE: &str =
    "https://github.com/zxma-25/RustyDAW/releases/latest";
const RELEASE_TAG_PREFIX: &str =
    "https://github.com/zxma-25/RustyDAW/releases/tag/";
const MAX_RELEASE_ASSET_PAGE_BYTES: u64 = 2 * 1024 * 1024;

#[derive(Debug, Clone)]
pub(crate) struct ReleaseAsset {
    name: String,
    url: String,
    sha256: String,
}

#[derive(Debug, Clone)]
pub(crate) struct UpdateRelease {
    pub(crate) version: Version,
    pub(crate) page_url: String,
    asset: Option<ReleaseAsset>,
}

impl UpdateRelease {
    pub(crate) fn has_install_asset(&self) -> bool {
        self.asset.is_some()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InstallUpdateResult {
    Launched,
    UnsupportedPlatform,
}

pub(crate) fn check_for_update() -> Result<Option<UpdateRelease>, String> {
    match ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(5))
        .timeout_read(Duration::from_secs(8))
        .build()
        .get(RELEASE_API)
        .set("User-Agent", "Oxide-DAW")
        .set("Accept", "application/vnd.github+json")
        .call()
    {
        Ok(response) => {
            let release: Value = response
                .into_json()
                .map_err(|error| format!("GitHub returned an invalid release response: {error}"))?;
            parse_release(release)
        }
        Err(ureq::Error::Status(403, _)) => check_for_update_via_redirect(),
        Err(ureq::Error::Status(404, _)) => Err(
            "GitHub did not find a public release. The repository must be public and have at least one published release."
                .to_string(),
        ),
        Err(error) => Err(format!("Could not check GitHub releases: {error}")),
    }
}

fn check_for_update_via_redirect() -> Result<Option<UpdateRelease>, String> {
    let response = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(5))
        .timeout_read(Duration::from_secs(8))
        .redirects(0)
        .build()
        .get(RELEASE_LATEST_PAGE)
        .set("User-Agent", "Oxide-DAW")
        .call()
        .map_err(|error| {
            format!("GitHub API rate limit reached and fallback check failed: {error}")
        })?;

    let location = response
        .header("Location")
        .ok_or_else(|| "GitHub API rate limit reached and no release redirect was found.".to_string())?;
    let Some(mut release) = parse_release_redirect_url(location)? else {
        return Ok(None);
    };
    let tag = release
        .page_url
        .strip_prefix(RELEASE_TAG_PREFIX)
        .ok_or_else(|| "GitHub release redirect URL was invalid.".to_string())?;
    release.asset = fetch_release_asset(tag).map_err(|error| {
        format!("GitHub API rate limit reached and release assets could not be loaded: {error}")
    })?;
    Ok(Some(release))
}

fn fetch_release_asset(tag: &str) -> Result<Option<ReleaseAsset>, String> {
    let Some(asset_name) = update_asset_name() else {
        return Ok(None);
    };
    let response = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(5))
        .timeout_read(Duration::from_secs(8))
        .build()
        .get(&format!("{RELEASE_EXPANDED_ASSETS}{tag}"))
        .set("User-Agent", "Oxide-DAW")
        .call()
        .map_err(|error| format!("Could not retrieve the release asset list: {error}"))?;

    let mut html = String::new();
    response
        .into_reader()
        .take(MAX_RELEASE_ASSET_PAGE_BYTES + 1)
        .read_to_string(&mut html)
        .map_err(|error| format!("Could not read the release asset list: {error}"))?;
    if html.len() as u64 > MAX_RELEASE_ASSET_PAGE_BYTES {
        return Err("The release asset list was unexpectedly large.".to_string());
    }

    Ok(parse_release_asset_html(&html, tag, asset_name))
}

fn parse_release_asset_html(
    html: &str,
    tag: &str,
    asset_name: &str,
) -> Option<ReleaseAsset> {
    let expected_path =
        format!("/zxma-25/RustyDAW/releases/download/{tag}/{asset_name}");
    for row in html.split("<li").skip(1) {
        let row = row.split("</li>").next()?;
        if !row.contains(&format!("href=\"{expected_path}\""))
            && !row.contains(&format!("href=\"https://github.com{expected_path}\""))
        {
            continue;
        }

        let digest = row
            .split_once("sha256:")?
            .1
            .split(['<', '"', ' '])
            .next()?;
        if digest.len() != 64 || !digest.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return None;
        }
        return Some(ReleaseAsset {
            name: asset_name.to_string(),
            url: format!("{RELEASE_DOWNLOADS}{tag}/{asset_name}"),
            sha256: digest.to_ascii_lowercase(),
        });
    }
    None
}

pub(crate) fn parse_release_redirect_url(location: &str) -> Result<Option<UpdateRelease>, String> {
    let tag = location
        .strip_prefix(RELEASE_TAG_PREFIX)
        .map(|rest| rest.split(['?', '#']).next().unwrap_or(rest))
        .filter(|tag| !tag.is_empty())
        .ok_or_else(|| "GitHub release redirect URL was invalid.".to_string())?;
    let latest = Version::parse(tag.strip_prefix('v').unwrap_or(tag))
        .map_err(|error| format!("GitHub release tag '{tag}' is not a valid version: {error}"))?;
    let current = Version::parse(env!("CARGO_PKG_VERSION"))
        .map_err(|error| format!("Application version is invalid: {error}"))?;

    Ok((latest > current).then(|| UpdateRelease {
        version: latest,
        page_url: format!("{RELEASE_TAG_PREFIX}{tag}"),
        asset: None,
    }))
}

pub(crate) fn parse_release(release: Value) -> Result<Option<UpdateRelease>, String> {
    let tag = release
        .get("tag_name")
        .and_then(Value::as_str)
        .ok_or_else(|| "GitHub release is missing its version tag.".to_string())?;
    let page_url = release
        .get("html_url")
        .and_then(Value::as_str)
        .filter(|url| url.starts_with(RELEASE_PAGE))
        .ok_or_else(|| "GitHub release URL was invalid.".to_string())?
        .to_string();
    let latest = Version::parse(tag.strip_prefix('v').unwrap_or(tag))
        .map_err(|error| format!("GitHub release tag '{tag}' is not a valid version: {error}"))?;
    let current = Version::parse(env!("CARGO_PKG_VERSION"))
        .map_err(|error| format!("Application version is invalid: {error}"))?;

    Ok((latest > current).then(|| UpdateRelease {
        version: latest,
        page_url,
        asset: select_update_asset(&release),
    }))
}

fn select_update_asset(release: &Value) -> Option<ReleaseAsset> {
    let asset_name = update_asset_name()?;
    release
        .get("assets")?
        .as_array()?
        .iter()
        .find(|asset| asset.get("name").and_then(Value::as_str) == Some(asset_name))
        .and_then(|asset| {
            let url = asset.get("browser_download_url")?.as_str()?;
            if !url.starts_with(RELEASE_DOWNLOADS) {
                return None;
            }
            let digest = asset.get("digest")?.as_str()?.strip_prefix("sha256:")?;
            if digest.len() != 64 || !digest.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                return None;
            }
            Some(ReleaseAsset {
                name: asset_name.to_string(),
                url: url.to_string(),
                sha256: digest.to_ascii_lowercase(),
            })
        })
}

#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
fn update_asset_name() -> Option<&'static str> {
    Some("oxide-windows-x86_64-setup.exe")
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn update_asset_name() -> Option<&'static str> {
    Some("oxide-linux-x86_64")
}

#[cfg(not(any(
    all(target_os = "windows", target_arch = "x86_64"),
    all(target_os = "linux", target_arch = "x86_64")
)))]
fn update_asset_name() -> Option<&'static str> {
    None
}

pub(crate) fn can_install_update() -> bool {
    managed_install_dir().is_ok()
}

pub(crate) fn download_and_launch(release: UpdateRelease) -> Result<InstallUpdateResult, String> {
    let Some(asset) = release.asset else {
        return Ok(InstallUpdateResult::UnsupportedPlatform);
    };
    let install_dir = match managed_install_dir() {
        Ok(path) => path,
        Err(_) => return Ok(InstallUpdateResult::UnsupportedPlatform),
    };

    let staging_dir = install_dir.join(".update-staging");
    fs::create_dir_all(&staging_dir)
        .map_err(|error| format!("Could not create update staging directory: {error}"))?;
    let staged_file = staging_dir.join(&asset.name);
    download_verified_asset(&asset, &staged_file)?;
    launch_platform_installer(&install_dir, &staged_file)?;
    Ok(InstallUpdateResult::Launched)
}

fn download_verified_asset(asset: &ReleaseAsset, destination: &Path) -> Result<(), String> {
    let response = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(60))
        .build()
        .get(&asset.url)
        .set("User-Agent", "Oxide-DAW")
        .call()
        .map_err(|error| format!("Could not download {}: {error}", asset.name))?;
    let mut reader = response.into_reader();
    let mut file = File::create(destination)
        .map_err(|error| format!("Could not stage {}: {error}", asset.name))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let count = reader
            .read(&mut buffer)
            .map_err(|error| format!("Could not read {}: {error}", asset.name))?;
        if count == 0 {
            break;
        }
        hasher.update(&buffer[..count]);
        file.write_all(&buffer[..count])
            .map_err(|error| format!("Could not write {}: {error}", asset.name))?;
    }

    let actual = format!("{:x}", hasher.finalize());
    if actual != asset.sha256 {
        let _ = fs::remove_file(destination);
        return Err(format!(
            "The downloaded {} failed its SHA-256 integrity check.",
            asset.name
        ));
    }
    Ok(())
}

#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
fn launch_platform_installer(install_dir: &Path, installer: &Path) -> Result<(), String> {
    let expected_exe = install_dir.join("oxide.exe");
    let current_exe = std::env::current_exe()
        .map_err(|error| format!("Could not locate the running application: {error}"))?;
    if current_exe != expected_exe {
        return Err("The running app is not in the managed per-user install location.".into());
    }

    Command::new(installer)
        .args([
            "/SILENT",
            "/SUPPRESSMSGBOXES",
            "/NORESTART",
            "/CLOSEAPPLICATIONS",
            "/OXIDEUPDATE=1",
        ])
        .current_dir(install_dir)
        .spawn()
        .map_err(|error| format!("Could not start the Oxide installer: {error}"))?;
    Ok(())
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn launch_platform_installer(install_dir: &Path, binary: &Path) -> Result<(), String> {
    let expected_dir = linux_install_dir()?;
    let expected_exe = expected_dir.join("oxide");
    let current_exe = std::env::current_exe()
        .map_err(|error| format!("Could not locate the running application: {error}"))?;
    if install_dir != expected_dir || current_exe != expected_exe {
        return Err("The running app is not in the managed per-user install location.".into());
    }
    let helper = install_dir.join("update-linux.sh");
    if !helper.is_file() {
        return Err("The Linux update helper is missing. Reinstall Oxide using its installer.".into());
    }

    Command::new(helper)
        .arg(std::process::id().to_string())
        .arg(&expected_exe)
        .arg(binary)
        .spawn()
        .map_err(|error| format!("Could not start the Linux updater: {error}"))?;
    Ok(())
}

#[cfg(not(any(
    all(target_os = "windows", target_arch = "x86_64"),
    all(target_os = "linux", target_arch = "x86_64")
)))]
fn launch_platform_installer(_install_dir: &Path, _installer: &Path) -> Result<(), String> {
    Err("In-app updates are not currently supported on this platform.".into())
}

fn managed_install_dir() -> Result<PathBuf, String> {
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    {
        let local_app_data = std::env::var_os("LOCALAPPDATA")
            .ok_or_else(|| "LOCALAPPDATA is not available.".to_string())?;
        return Ok(PathBuf::from(local_app_data)
            .join("Programs")
            .join("Oxide"));
    }

    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        return linux_install_dir();
    }

    #[allow(unreachable_code)]
    Err("In-app updates are not currently supported on this platform.".into())
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn linux_install_dir() -> Result<PathBuf, String> {
    let home = std::env::var_os("HOME").ok_or_else(|| "HOME is not available.".to_string())?;
    Ok(PathBuf::from(home).join(".local").join("opt").join("oxide"))
}

#[cfg(test)]
mod tests {
    use super::{parse_release, parse_release_redirect_url, select_update_asset};
    use serde_json::json;

    #[test]
    fn update_check_recognizes_new_release_and_accepts_v_prefix() {
        let current = semver::Version::parse(env!("CARGO_PKG_VERSION")).unwrap();
        let newer = format!(
            "v{}.{}.{}",
            current.major,
            current.minor,
            current.patch + 1
        );
        let release = json!({
            "tag_name": newer,
            "html_url": "https://github.com/zxma-25/RustyDAW/releases/tag/v-next"
        });

        let update = parse_release(release)
            .unwrap()
            .expect("newer version should be reported");
        assert_eq!(update.version.patch, current.patch + 1);
    }

    #[test]
    fn update_check_ignores_current_version_and_rejects_external_release_urls() {
        let release = json!({
            "tag_name": format!("v{}", env!("CARGO_PKG_VERSION")),
            "html_url": "https://github.com/zxma-25/RustyDAW/releases/tag/current"
        });
        assert!(parse_release(release).unwrap().is_none());

        let malicious_url = json!({
            "tag_name": "v99.0.0",
            "html_url": "https://example.com/download"
        });
        assert!(parse_release(malicious_url).is_err());
    }

    #[test]
    fn update_assets_require_a_github_release_url_and_sha256_digest() {
        let valid = json!({
            "assets": [{
                "name": super::update_asset_name().unwrap_or("oxide-linux-x86_64"),
                "browser_download_url": "https://github.com/zxma-25/RustyDAW/releases/download/v1/asset",
                "digest": format!("sha256:{}", "a".repeat(64))
            }]
        });
        assert!(select_update_asset(&valid).is_some());

        let missing_digest = json!({
            "assets": [{
                "name": super::update_asset_name().unwrap_or("oxide-linux-x86_64"),
                "browser_download_url": "https://github.com/zxma-25/RustyDAW/releases/download/v1/asset"
            }]
        });
        assert!(select_update_asset(&missing_digest).is_none());
    }

    #[test]
    fn expanded_release_assets_restore_verified_update_downloads() {
        let digest = "a".repeat(64);
        let html = format!(
            r#"<ul><li><a href="/zxma-25/RustyDAW/releases/download/v1.2.3/oxide-linux-x86_64">asset</a><span>sha256:{digest}</span></li></ul>"#
        );
        let asset = super::parse_release_asset_html(
            &html,
            "v1.2.3",
            "oxide-linux-x86_64",
        )
        .expect("matching release asset should be parsed");
        assert_eq!(asset.name, "oxide-linux-x86_64");
        assert_eq!(asset.sha256, digest);
        assert_eq!(
            asset.url,
            "https://github.com/zxma-25/RustyDAW/releases/download/v1.2.3/oxide-linux-x86_64"
        );
    }

    #[test]
    fn expanded_release_assets_reject_untrusted_links_and_bad_digests() {
        let digest = "b".repeat(64);
        let wrong_asset = format!(
            r#"<li><a href="/attacker/RustyDAW/releases/download/v1.2.3/oxide-linux-x86_64">asset</a><span>sha256:{digest}</span></li>"#
        );
        assert!(super::parse_release_asset_html(
            &wrong_asset,
            "v1.2.3",
            "oxide-linux-x86_64"
        )
        .is_none());

        let invalid_digest = r#"<li><a href="/zxma-25/RustyDAW/releases/download/v1.2.3/oxide-linux-x86_64">asset</a><span>sha256:not-a-digest</span></li>"#;
        assert!(super::parse_release_asset_html(
            invalid_digest,
            "v1.2.3",
            "oxide-linux-x86_64"
        )
        .is_none());
    }

    #[test]
    fn redirect_fallback_parses_newer_tag_and_rejects_external_urls() {
        let current = semver::Version::parse(env!("CARGO_PKG_VERSION")).unwrap();
        let newer_url = format!(
            "https://github.com/zxma-25/RustyDAW/releases/tag/v{}.{}.{}",
            current.major,
            current.minor,
            current.patch + 1
        );
        let update = parse_release_redirect_url(&newer_url)
            .unwrap()
            .expect("newer redirect tag should be reported");
        assert_eq!(update.version.patch, current.patch + 1);
        assert_eq!(update.page_url, newer_url);
        assert!(!update.has_install_asset());

        let current_url = format!(
            "https://github.com/zxma-25/RustyDAW/releases/tag/v{}",
            env!("CARGO_PKG_VERSION")
        );
        assert!(parse_release_redirect_url(&current_url).unwrap().is_none());

        assert!(parse_release_redirect_url("https://example.com/releases/tag/v99.0.0").is_err());
    }
}
