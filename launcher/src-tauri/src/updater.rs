use std::{
    cmp::Ordering,
    fs::{self, File},
    io::{Read, Seek, SeekFrom, Write},
    path::{Component, Path, PathBuf},
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail, ensure};
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter};
use tempfile::NamedTempFile;
use zip::ZipArchive;

use crate::{
    config::Config,
    engines::{self, EngineKind, EngineVersionFile},
    process,
};

pub const DEFAULT_REPO: &str = "Vednix/reMono";
pub const ASSET_NAME: &str = "reMono-win64.zip";
pub const CHECKSUMS_NAME: &str = "SHA256SUMS.txt";
pub const MANIFEST_NAME: &str = "manifest.json";
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

const MAX_RELEASE_ZIP: u64 = 512 * 1024 * 1024;
const MAX_RELEASE_MEMBER: u64 = 256 * 1024 * 1024;

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "snake_case")]
pub struct ManifestComponent {
    pub version: String,
    pub asset: String,
    pub size: u64,
    pub sha256: String,
    #[serde(default)]
    pub requires_restart: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub build_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub translator_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pack_abi: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "snake_case")]
pub struct ManifestComponents {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub launcher: Option<ManifestComponent>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub legacy: Option<ManifestComponent>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub modern: Option<ManifestComponent>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "snake_case")]
pub struct LegacyFallbackAssets {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub update: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub full: Option<String>,
}

/// Shared modular release manifest (`Vednix/reMono`, schema v1).
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "snake_case")]
pub struct ReleaseManifest {
    pub schema: u32,
    pub tag: String,
    /// `"full"` | `"launcher-only"` | `"legacy-only"` | `"modern-only"` | `"engines-only"`
    pub scope: String,
    pub published_at: String,
    pub checksums_asset: String,
    pub components: ManifestComponents,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub legacy_fallback_assets: Option<LegacyFallbackAssets>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ComponentUpdateStatus {
    pub id: String,
    pub installed_version: Option<String>,
    pub latest_version: String,
    pub installed: bool,
    pub update_available: bool,
    pub requires_restart: bool,
    pub asset_name: String,
    pub asset_url: String,
    pub asset_size: u64,
    pub sha256: String,
    pub translator_id: Option<String>,
    pub pack_abi: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    pub current_version: String,
    pub latest_version: String,
    pub has_published_release: bool,
    pub is_prerelease: bool,
    pub update_available: bool,
    pub release_name: String,
    pub release_url: String,
    pub notes: String,
    pub asset_name: Option<String>,
    pub asset_kind: String,
    pub asset_url: Option<String>,
    pub asset_size: Option<u64>,
    pub checksums_url: Option<String>,
    pub source: String,
    pub scope: Option<String>,
    pub manifest: Option<ReleaseManifest>,
    pub component_updates: Vec<ComponentUpdateStatus>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateProgress {
    pub stage: String,
    pub message: String,
    pub bytes: u64,
    pub total: Option<u64>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseEntry {
    pub tag: String,
    pub version: String,
    pub name: String,
    pub prerelease: bool,
    pub published_at: String,
    pub asset_name: Option<String>,
    pub asset_kind: String,
    pub asset_size: Option<u64>,
    pub is_current: bool,
    pub installable: bool,
}

#[derive(Deserialize)]
struct GitHubRelease {
    tag_name: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    body: String,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    published_at: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<GitHubAsset>,
}

#[derive(Deserialize)]
struct GitHubAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct SemVer {
    major: u64,
    minor: u64,
    patch: u64,
    pre: String,
}

impl Ord for SemVer {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.major, self.minor, self.patch)
            .cmp(&(other.major, other.minor, other.patch))
            .then_with(|| match (self.pre.is_empty(), other.pre.is_empty()) {
                (true, true) => Ordering::Equal,
                (true, false) => Ordering::Greater,
                (false, true) => Ordering::Less,
                (false, false) => self.pre.cmp(&other.pre),
            })
    }
}

impl PartialOrd for SemVer {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn parse_semver(raw: &str) -> Option<SemVer> {
    let trimmed = raw.trim();
    let stripped = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    let (core, pre) = match stripped.split_once('-') {
        Some((c, p)) => (c, p.to_owned()),
        None => (stripped, String::new()),
    };
    let mut parts = core.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next().unwrap_or("0").parse().ok()?;
    let patch = parts.next().unwrap_or("0").parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some(SemVer {
        major,
        minor,
        patch,
        pre,
    })
}

pub fn is_newer(current: &str, latest: &str) -> bool {
    match (parse_semver(current), parse_semver(latest)) {
        (Some(cur), Some(lat)) => lat > cur,
        _ => false,
    }
}

fn parse_checksum(contents: &str, filename: &str) -> Option<String> {
    for line in contents.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let hash = parts.next()?;
        let name = parts.next().unwrap_or("").trim_start_matches('*');
        if hash.len() == 64
            && hash.bytes().all(|b| b.is_ascii_hexdigit())
            && (name.eq_ignore_ascii_case(filename)
                || Path::new(name)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.eq_ignore_ascii_case(filename)))
        {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

fn http_client(timeout: Duration) -> Result<Client> {
    Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .timeout(timeout)
        .user_agent(format!("reMono-Launcher/{CURRENT_VERSION}"))
        .build()
        .context("Creating HTTP client for updater")
}

pub fn cleanup_old_launcher() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let mut pending = vec![append_suffix(&exe, ".old"), append_suffix(&exe, ".new")];
    if let Some(dir) = exe.parent()
        && let Ok(entries) = fs::read_dir(dir)
    {
        for entry in entries.flatten() {
            let p = entry.path();
            if !p.is_file() {
                continue;
            }
            let lower = p
                .file_name()
                .and_then(|n| n.to_str())
                .map(str::to_ascii_lowercase)
                .unwrap_or_default();
            let is_staged_binary = lower.ends_with(".exe.old")
                || lower.ends_with(".exe.new")
                || lower.ends_with(".dll.old")
                || lower.ends_with(".dll.new");
            if is_staged_binary && !pending.contains(&p) {
                pending.push(p);
            }
        }
    }
    pending.retain(|p| p.is_file());
    if pending.is_empty() {
        return;
    }
    // Retry briefly in background in case the previous launcher instance is still releasing its handle.
    let _ = std::thread::Builder::new()
        .name("remono-cleanup-old".into())
        .spawn(move || {
            for attempt in 0..12 {
                let mut left = false;
                for candidate in &pending {
                    if candidate.is_file() && fs::remove_file(candidate).is_err() {
                        left = true;
                    }
                }
                if !left || attempt == 11 {
                    break;
                }
                std::thread::sleep(Duration::from_millis(250));
            }
        });
}

fn append_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut os = path.as_os_str().to_os_string();
    os.push(suffix);
    PathBuf::from(os)
}

/// Converts a GitHub URL like `https://github.com/Owner/Repo` or `Owner/Repo` into `Owner/Repo`.
pub fn parse_github_repo(raw: &str) -> Option<String> {
    let s = raw.trim().trim_end_matches('/').trim_end_matches(".git");
    let slug = if let Some(rest) = s
        .strip_prefix("https://github.com/")
        .or_else(|| s.strip_prefix("http://github.com/"))
    {
        rest
    } else if !s.contains("://") && s.contains('/') {
        s
    } else {
        return None;
    };
    let mut parts = slug.split('/').filter(|p| !p.is_empty());
    let owner = parts.next()?;
    let repo = parts.next()?;
    if owner.is_empty() || repo.is_empty() {
        return None;
    }
    Some(format!("{owner}/{repo}"))
}

/// Selects the best release archive for the in-app auto-updater:
/// 1. Lightweight `-update.zip` / `_update.zip` package (only modified files — always preferred).
/// 2. Legacy `reMono-win64.zip` package.
/// 3. Full package (`-full.zip` or any remaining `.zip`) as fallback when a release has no split update archive.
fn pick_update_asset(assets: &[GitHubAsset]) -> Option<(&GitHubAsset, &'static str)> {
    let zips: Vec<&GitHubAsset> = assets
        .iter()
        .filter(|a| a.name.to_ascii_lowercase().ends_with(".zip"))
        .collect();
    if let Some(a) = zips.iter().copied().find(|a| {
        let lower = a.name.to_ascii_lowercase();
        lower.ends_with("-update.zip") || lower.ends_with("_update.zip")
    }) {
        return Some((a, "update"));
    }
    if let Some(a) = zips
        .iter()
        .copied()
        .find(|a| a.name.eq_ignore_ascii_case(ASSET_NAME))
    {
        return Some((a, "legacy"));
    }
    if let Some(a) = zips.iter().copied().find(|a| {
        let lower = a.name.to_ascii_lowercase();
        lower.ends_with("-full.zip") || lower.ends_with("_full.zip")
    }) {
        return Some((a, "full"));
    }
    zips.first().copied().map(|a| (a, "full"))
}

fn build_release_info(repo: &str, release: GitHubRelease) -> UpdateInfo {
    let latest_version = release
        .tag_name
        .trim()
        .trim_start_matches(['v', 'V'])
        .to_owned();
    let picked = pick_update_asset(&release.assets);
    let asset = picked.map(|(a, _)| a);
    let asset_kind = picked.map(|(_, k)| k).unwrap_or("").to_owned();
    let checksums = release
        .assets
        .iter()
        .find(|a| a.name.eq_ignore_ascii_case(CHECKSUMS_NAME));
    let update_available = is_newer(CURRENT_VERSION, &latest_version) && asset.is_some();

    UpdateInfo {
        current_version: CURRENT_VERSION.to_owned(),
        latest_version,
        has_published_release: true,
        is_prerelease: release.prerelease,
        update_available,
        release_name: if release.name.trim().is_empty() {
            release.tag_name
        } else {
            release.name
        },
        release_url: if release.html_url.is_empty() {
            format!("https://github.com/{repo}/releases/latest")
        } else {
            release.html_url
        },
        notes: release.body,
        asset_name: asset.map(|a| a.name.clone()),
        asset_kind,
        asset_url: asset.map(|a| a.browser_download_url.clone()),
        asset_size: asset.map(|a| a.size),
        checksums_url: checksums.map(|a| a.browser_download_url.clone()),
        source: format!("GitHub ({repo})"),
        scope: None,
        manifest: None,
        component_updates: Vec::new(),
    }
}

fn no_release_info(repo: &str) -> UpdateInfo {
    UpdateInfo {
        current_version: CURRENT_VERSION.to_owned(),
        latest_version: String::new(),
        has_published_release: false,
        is_prerelease: false,
        update_available: false,
        release_name: "Nenhuma release publicada no GitHub ainda".to_owned(),
        release_url: format!("https://github.com/{repo}/releases"),
        notes: format!(
            "O repositório GitHub ({repo}) ainda não possui nenhuma release publicada. Você está executando a build local v{CURRENT_VERSION}."
        ),
        asset_name: None,
        asset_kind: String::new(),
        asset_url: None,
        asset_size: None,
        checksums_url: None,
        source: format!("GitHub ({repo})"),
        scope: None,
        manifest: None,
        component_updates: Vec::new(),
    }
}

pub fn parse_manifest(raw: &str) -> Result<ReleaseManifest> {
    let manifest: ReleaseManifest =
        serde_json::from_str(raw).context("Parsing modular release manifest.json")?;
    ensure!(
        manifest.schema == 1,
        "Unsupported manifest.json schema version {}",
        manifest.schema
    );
    ensure!(
        matches!(
            manifest.scope.as_str(),
            "full" | "launcher-only" | "legacy-only" | "modern-only" | "engines-only"
        ),
        "Unknown manifest.json scope: {}",
        manifest.scope
    );
    Ok(manifest)
}

/// Extracts the semantic version from an embedded `REMONO-BUILD-ID:reMono-X.Y.Z...;` marker
/// inside an installed engine binary when `engines/<engine>/version.json` is missing.
fn detect_binary_semver(path: &Path) -> Option<String> {
    let bytes = fs::read(path).ok()?;
    let needle = b"REMONO-BUILD-ID:";
    let pos = bytes.windows(needle.len()).position(|w| w == needle)?;
    let tail = &bytes[pos + needle.len()..];
    let end = tail.iter().position(|&b| b == b';' || b == 0).unwrap_or(tail.len().min(64));
    let raw = std::str::from_utf8(&tail[..end]).ok()?.trim();
    let ver = raw.strip_prefix("reMono-").unwrap_or(raw).trim_start_matches('v');
    let core = ver.split('-').next().unwrap_or(ver);
    parse_semver(core)?;
    Some(core.to_owned())
}

pub fn compute_component_updates(
    repo: &str,
    tag: &str,
    manifest: &ReleaseManifest,
    base: Option<&Path>,
) -> Vec<ComponentUpdateStatus> {
    let dl_base = format!("https://github.com/{repo}/releases/download/{tag}");
    let mut out = Vec::new();
    let push_comp = |out: &mut Vec<ComponentUpdateStatus>,
                     id: &str,
                     comp: &ManifestComponent,
                     installed: bool,
                     installed_ver: Option<String>,
                     requires_restart: bool| {
        if comp.asset.trim().is_empty() || comp.version.trim().is_empty() {
            return;
        }
        let update_available = match installed_ver.as_deref() {
            Some(cur) if installed => is_newer(cur, &comp.version),
            _ => false,
        };
        out.push(ComponentUpdateStatus {
            id: id.to_owned(),
            installed_version: installed_ver,
            latest_version: comp.version.clone(),
            installed,
            update_available,
            requires_restart,
            asset_name: comp.asset.clone(),
            asset_url: format!("{dl_base}/{}", comp.asset),
            asset_size: comp.size,
            sha256: comp.sha256.to_ascii_lowercase(),
            translator_id: comp.translator_id.clone(),
            pack_abi: comp.pack_abi.clone(),
        });
    };

    if let Some(ref c) = manifest.components.launcher {
        push_comp(
            &mut out,
            "launcher",
            c,
            true,
            Some(CURRENT_VERSION.to_owned()),
            true,
        );
    }
    if let Some(ref c) = manifest.components.modern {
        let local = base.and_then(|b| engines::read_version_file(b, EngineKind::Modern));
        let installed = base.is_some_and(|b| {
            engines::engine_dir(b, EngineKind::Modern)
                .join("reMono-modern.exe")
                .is_file()
        });
        push_comp(
            &mut out,
            "modern",
            c,
            installed,
            local.map(|v| v.version),
            c.requires_restart,
        );
    }
    if let Some(ref c) = manifest.components.legacy {
        let local = base.and_then(|b| engines::read_version_file(b, EngineKind::Legacy));
        let engine_exe = base.map(|b| engines::engine_dir(b, EngineKind::Legacy).join("reMono.exe"));
        let root_exe = base.map(|b| b.join("reMono.exe"));
        let found_exe = engine_exe
            .filter(|p| p.is_file())
            .or_else(|| root_exe.filter(|p| p.is_file()));
        let installed = found_exe.is_some();
        // Never fall back to the Launcher's CURRENT_VERSION (e.g. 2.0.0) for the Legacy engine,
        // whose independent SemVer track is 1.3.x — read the embedded REMONO-BUILD-ID or fall back
        // to "0.0.0" so post-v2.0.0 Legacy updates (e.g. 1.3.7 in v2.0.1) are always detected.
        let ver = local
            .map(|v| v.version)
            .or_else(|| found_exe.as_deref().and_then(detect_binary_semver))
            .or_else(|| installed.then(|| "0.0.0".to_owned()));
        push_comp(&mut out, "legacy", c, installed, ver, c.requires_restart);
    }
    out
}

fn fetch_manifest_for_tag(client: &Client, repo: &str, tag: &str) -> Option<ReleaseManifest> {
    let url = format!("https://github.com/{repo}/releases/download/{tag}/{MANIFEST_NAME}");
    let resp = client.get(&url).send().ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let body = resp.text().ok()?;
    parse_manifest(&body).ok()
}

fn enrich_with_manifest(
    info: &mut UpdateInfo,
    client: &Client,
    repo: &str,
    tag: &str,
    base: Option<&Path>,
) {
    let Some(manifest) = fetch_manifest_for_tag(client, repo, tag) else {
        return;
    };
    let updates = compute_component_updates(repo, tag, &manifest, base);
    if updates.iter().any(|c| c.update_available) {
        info.update_available = true;
    }
    info.scope = Some(manifest.scope.clone());
    info.component_updates = updates;
    info.manifest = Some(manifest);
}

fn pick_best_release(releases: Vec<GitHubRelease>, include_prereleases: bool) -> Option<GitHubRelease> {
    let mut best: Option<(Option<SemVer>, GitHubRelease)> = None;
    for rel in releases {
        if rel.draft || (!include_prereleases && rel.prerelease) {
            continue;
        }
        let ver = parse_semver(&rel.tag_name);
        let replace = match &best {
            None => true,
            Some((best_ver, _)) => match (&ver, best_ver) {
                (Some(a), Some(b)) => a > b,
                (Some(_), None) => true,
                _ => false,
            },
        };
        if replace {
            best = Some((ver, rel));
        }
    }
    best.map(|(_, r)| r)
}

fn is_rate_limited(status: reqwest::StatusCode) -> bool {
    matches!(status.as_u16(), 403 | 429)
}

fn is_valid_tag(tag: &str) -> bool {
    !tag.is_empty()
        && tag
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '+'))
}

fn extract_tag_from_release_url(url: &str) -> Option<String> {
    let (_, after) = url.split_once("/releases/tag/")?;
    let raw = after
        .split(['?', '#', '/'])
        .next()
        .unwrap_or("")
        .trim();
    is_valid_tag(raw).then(|| raw.to_owned())
}

fn extract_tags_from_atom(xml: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some((_, after)) = rest.split_once("/releases/tag/") {
        let raw = after
            .split(['"', '\'', '<', '?', '#', '/', ' ', '\t', '\r', '\n'])
            .next()
            .unwrap_or("")
            .trim();
        if is_valid_tag(raw) && !out.iter().any(|t: &String| t == raw) {
            out.push(raw.to_owned());
        }
        rest = after;
    }
    out
}

fn head_probe(client: &Client, url: &str) -> Option<Option<u64>> {
    let resp = client.head(url).send().ok()?;
    if !resp.status().is_success() {
        return None;
    }
    Some(resp.content_length())
}

fn build_web_release_info(client: &Client, repo: &str, tag: &str) -> UpdateInfo {
    let latest_version = tag.trim().trim_start_matches(['v', 'V']).to_owned();
    let is_prerelease = latest_version.contains('-');
    let base = format!("https://github.com/{repo}/releases/download/{tag}");
    let mut candidates: Vec<(String, &'static str)> = vec![
        (format!("reMono-{tag}-win64-update.zip"), "update"),
        (format!("reMono-v{latest_version}-win64-update.zip"), "update"),
        (ASSET_NAME.to_owned(), "legacy"),
        (format!("reMono-{tag}-win64-full.zip"), "full"),
        (format!("reMono-v{latest_version}-win64-full.zip"), "full"),
    ];
    let mut seen = Vec::new();
    candidates.retain(|(name, _)| {
        if seen.contains(name) {
            false
        } else {
            seen.push(name.clone());
            true
        }
    });

    let mut picked: Option<(String, &'static str, String, Option<u64>)> = None;
    for (name, kind) in candidates {
        let url = format!("{base}/{name}");
        if let Some(size) = head_probe(client, &url) {
            picked = Some((name, kind, url, size));
            break;
        }
    }
    let checksums_url = {
        let url = format!("{base}/{CHECKSUMS_NAME}");
        head_probe(client, &url).map(|_| url)
    };
    let update_available = is_newer(CURRENT_VERSION, &latest_version) && picked.is_some();
    UpdateInfo {
        current_version: CURRENT_VERSION.to_owned(),
        latest_version,
        has_published_release: true,
        is_prerelease,
        update_available,
        release_name: format!("reMono {tag}"),
        release_url: format!("https://github.com/{repo}/releases/tag/{tag}"),
        notes: format!(
            "Informações obtidas via fallback web do GitHub (limite temporário da API REST). Veja as notas completas em https://github.com/{repo}/releases/tag/{tag}"
        ),
        asset_name: picked.as_ref().map(|(n, _, _, _)| n.clone()),
        asset_kind: picked.as_ref().map(|(_, k, _, _)| (*k).to_owned()).unwrap_or_default(),
        asset_url: picked.as_ref().map(|(_, _, u, _)| u.clone()),
        asset_size: picked.and_then(|(_, _, _, s)| s),
        checksums_url,
        source: format!("GitHub Web ({repo})"),
        scope: None,
        manifest: None,
        component_updates: Vec::new(),
    }
}

/// Rate-limit-proof fallback using GitHub web endpoints (`releases/latest` redirect
/// and `releases.atom`), which are not subject to the 60 req/hr unauthenticated API limit.
fn check_via_web_fallback(client: &Client, repo: &str, include_prereleases: bool) -> Result<UpdateInfo> {
    if include_prereleases {
        let atom_url = format!("https://github.com/{repo}/releases.atom");
        if let Ok(resp) = client.get(&atom_url).send()
            && resp.status().is_success()
            && let Ok(xml) = resp.text()
        {
            let tags = extract_tags_from_atom(&xml);
            let mut best: Option<(Option<SemVer>, String)> = None;
            for tag in tags {
                let ver = parse_semver(&tag);
                let replace = match &best {
                    None => true,
                    Some((best_ver, _)) => match (&ver, best_ver) {
                        (Some(a), Some(b)) => a > b,
                        (Some(_), None) => true,
                        _ => false,
                    },
                };
                if replace {
                    best = Some((ver, tag));
                }
            }
            if let Some((_, tag)) = best {
                return Ok(build_web_release_info(client, repo, &tag));
            }
        }
    }

    let latest_url = format!("https://github.com/{repo}/releases/latest");
    let resp = client
        .get(&latest_url)
        .send()
        .with_context(|| format!("Fallback web check failed for GitHub ({repo})"))?;
    if resp.status().as_u16() == 404 {
        return Ok(no_release_info(repo));
    }
    ensure!(
        resp.status().is_success(),
        "GitHub Web fallback returned HTTP {}",
        resp.status()
    );
    let final_url = resp.url().as_str().to_owned();
    let Some(tag) = extract_tag_from_release_url(&final_url) else {
        return Ok(no_release_info(repo));
    };
    Ok(build_web_release_info(client, repo, &tag))
}

pub fn check(git_url: Option<&str>, include_prereleases: bool) -> Result<UpdateInfo> {
    check_for_base(None, git_url, include_prereleases)
}

pub fn check_for_base(
    base: Option<&Path>,
    git_url: Option<&str>,
    include_prereleases: bool,
) -> Result<UpdateInfo> {
    let repo = git_url
        .and_then(parse_github_repo)
        .unwrap_or_else(|| DEFAULT_REPO.to_owned());
    let client = http_client(Duration::from_secs(20))?;

    if include_prereleases {
        let list_url = format!("https://api.github.com/repos/{repo}/releases?per_page=10");
        let list_resp = client
            .get(&list_url)
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
            .send()
            .with_context(|| format!("Checking GitHub ({repo}) releases (beta channel)"))?;
        if list_resp.status().as_u16() == 404 {
            return Ok(no_release_info(&repo));
        }
        if is_rate_limited(list_resp.status()) {
            let mut info = check_via_web_fallback(&client, &repo, true)?;
            if info.has_published_release {
                let tag = format!("v{}", info.latest_version);
                enrich_with_manifest(&mut info, &client, &repo, &tag, base);
            }
            return Ok(info);
        }
        ensure!(
            list_resp.status().is_success(),
            "GitHub returned HTTP {}",
            list_resp.status()
        );
        let list_body = list_resp.text().context("Reading GitHub releases list")?;
        let releases: Vec<GitHubRelease> =
            serde_json::from_str(&list_body).context("Parsing releases list JSON")?;
        return Ok(match pick_best_release(releases, true) {
            Some(rel) => {
                let tag = rel.tag_name.clone();
                let mut info = build_release_info(&repo, rel);
                enrich_with_manifest(&mut info, &client, &repo, &tag, base);
                info
            }
            None => no_release_info(&repo),
        });
    }

    // Default stable channel: `/releases/latest` only returns published non-prerelease releases.
    let url = format!("https://api.github.com/repos/{repo}/releases/latest");
    let response = client
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .send()
        .with_context(|| format!("Checking GitHub ({repo}) for stable reMono updates"))?;

    if response.status().as_u16() == 404 {
        return Ok(no_release_info(&repo));
    }
    if is_rate_limited(response.status()) {
        let mut info = check_via_web_fallback(&client, &repo, false)?;
        if info.has_published_release {
            let tag = format!("v{}", info.latest_version);
            enrich_with_manifest(&mut info, &client, &repo, &tag, base);
        }
        return Ok(info);
    }
    ensure!(
        response.status().is_success(),
        "GitHub returned HTTP {}",
        response.status()
    );
    let body = response.text().context("Reading GitHub release response")?;
    let release: GitHubRelease = serde_json::from_str(&body).context("Parsing release JSON")?;
    if release.draft || release.prerelease {
        return Ok(no_release_info(&repo));
    }
    let tag = release.tag_name.clone();
    let mut info = build_release_info(&repo, release);
    enrich_with_manifest(&mut info, &client, &repo, &tag, base);
    Ok(info)
}

/// Lists recent published releases on GitHub so users can switch or roll back to
/// any compatible version (with SHA-256 verification).
pub fn list_releases(git_url: Option<&str>, include_prereleases: bool) -> Result<Vec<ReleaseEntry>> {
    let repo = git_url
        .and_then(parse_github_repo)
        .unwrap_or_else(|| DEFAULT_REPO.to_owned());
    let client = http_client(Duration::from_secs(20))?;
    let list_url = format!("https://api.github.com/repos/{repo}/releases?per_page=15");
    let resp = client
        .get(&list_url)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .send()
        .with_context(|| format!("Listing GitHub ({repo}) releases"))?;
    if resp.status().as_u16() == 404 {
        return Ok(Vec::new());
    }
    if is_rate_limited(resp.status()) {
        let atom_url = format!("https://github.com/{repo}/releases.atom");
        let atom_resp = client
            .get(&atom_url)
            .send()
            .with_context(|| format!("Fallback web listing failed for GitHub ({repo})"))?;
        ensure!(
            atom_resp.status().is_success(),
            "GitHub returned HTTP {} (API rate-limited)",
            atom_resp.status()
        );
        let xml = atom_resp.text().context("Reading GitHub releases Atom feed")?;
        let cur = parse_semver(CURRENT_VERSION);
        let mut out = Vec::new();
        for tag in extract_tags_from_atom(&xml).into_iter().take(12) {
            let version = tag.trim().trim_start_matches(['v', 'V']).to_owned();
            let prerelease = version.contains('-');
            if !include_prereleases && prerelease {
                continue;
            }
            let is_current = match (&cur, parse_semver(&version)) {
                (Some(a), Some(b)) => a == &b,
                _ => version.eq_ignore_ascii_case(CURRENT_VERSION),
            };
            out.push(ReleaseEntry {
                tag: tag.clone(),
                version,
                name: format!("reMono {tag}"),
                prerelease,
                published_at: String::new(),
                asset_name: Some(format!("reMono-{tag}-win64-update.zip")),
                asset_kind: "update".to_owned(),
                asset_size: None,
                is_current,
                installable: true,
            });
        }
        return Ok(out);
    }
    ensure!(
        resp.status().is_success(),
        "GitHub returned HTTP {}",
        resp.status()
    );
    let body = resp.text().context("Reading GitHub releases list")?;
    let releases: Vec<GitHubRelease> =
        serde_json::from_str(&body).context("Parsing releases list JSON")?;
    let cur = parse_semver(CURRENT_VERSION);
    let mut out = Vec::new();
    for rel in releases {
        if rel.draft || (!include_prereleases && rel.prerelease) {
            continue;
        }
        let version = rel
            .tag_name
            .trim()
            .trim_start_matches(['v', 'V'])
            .to_owned();
        let picked = pick_update_asset(&rel.assets);
        let has_checksums = rel
            .assets
            .iter()
            .any(|a| a.name.eq_ignore_ascii_case(CHECKSUMS_NAME));
        let is_current = match (&cur, parse_semver(&version)) {
            (Some(a), Some(b)) => a == &b,
            _ => version.eq_ignore_ascii_case(CURRENT_VERSION),
        };
        out.push(ReleaseEntry {
            tag: rel.tag_name.clone(),
            version,
            name: if rel.name.trim().is_empty() {
                rel.tag_name
            } else {
                rel.name
            },
            prerelease: rel.prerelease,
            published_at: rel.published_at,
            asset_name: picked.map(|(a, _)| a.name.clone()),
            asset_kind: picked.map(|(_, k)| k).unwrap_or("").to_owned(),
            asset_size: picked.map(|(a, _)| a.size),
            is_current,
            installable: picked.is_some() && has_checksums,
        });
    }
    Ok(out)
}

fn fetch_release_by_tag(git_url: Option<&str>, tag: &str) -> Result<UpdateInfo> {
    let repo = git_url
        .and_then(parse_github_repo)
        .unwrap_or_else(|| DEFAULT_REPO.to_owned());
    let clean_tag = tag.trim();
    ensure!(
        !clean_tag.is_empty()
            && clean_tag
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_')),
        "Invalid release tag: {clean_tag}"
    );
    let client = http_client(Duration::from_secs(20))?;
    let url = format!("https://api.github.com/repos/{repo}/releases/tags/{clean_tag}");
    let resp = client
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .send()
        .with_context(|| format!("Fetching GitHub ({repo}) release {clean_tag}"))?;
    if is_rate_limited(resp.status()) {
        return Ok(build_web_release_info(&client, &repo, clean_tag));
    }
    ensure!(
        resp.status().is_success(),
        "GitHub returned HTTP {} for tag {clean_tag}",
        resp.status()
    );
    let body = resp.text().context("Reading GitHub tag release JSON")?;
    let release: GitHubRelease =
        serde_json::from_str(&body).context("Parsing GitHub tag release JSON")?;
    ensure!(!release.draft, "Release {clean_tag} is a draft");
    Ok(build_release_info(&repo, release))
}

fn emit_progress(app: &AppHandle, stage: &str, message: impl Into<String>, bytes: u64, total: Option<u64>) {
    let _ = app.emit(
        "update-progress",
        UpdateProgress {
            stage: stage.to_owned(),
            message: message.into(),
            bytes,
            total,
        },
    );
}

fn download_verified_zip(app: &AppHandle, client: &Client, info: &UpdateInfo, dir: &Path) -> Result<NamedTempFile> {
    let asset_url = info.asset_url.as_deref().context("Release has no downloadable ZIP")?;
    let checksums_url = info.checksums_url.as_deref().context("Release is missing SHA256SUMS.txt")?;
    ensure!(asset_url.starts_with("https://"), "Only HTTPS update URLs are allowed");
    ensure!(checksums_url.starts_with("https://"), "Only HTTPS checksum URLs are allowed");

    emit_progress(app, "checksum", "Verifying SHA256SUMS.txt...", 0, None);
    // Use a dedicated short-timeout client (25 s) with automatic retry for the tiny
    // SHA256SUMS.txt file so a stalled CDN TCP socket never freezes the modal for 10 min.
    let fast_client = http_client(Duration::from_secs(25))?;
    let mut checksums = None;
    let mut last_err = None;
    for attempt in 1..=2 {
        match fast_client
            .get(checksums_url)
            .send()
            .and_then(|r| r.error_for_status())
            .and_then(|r| r.text())
        {
            Ok(body) => {
                checksums = Some(body);
                break;
            }
            Err(err) => {
                last_err = Some(err);
                if attempt < 2 {
                    emit_progress(
                        app,
                        "checksum",
                        "Timed out verifying SHA256SUMS.txt — retrying...",
                        0,
                        None,
                    );
                    std::thread::sleep(Duration::from_millis(800));
                }
            }
        }
    }
    let checksums = match checksums {
        Some(body) => body,
        None => anyhow::bail!(
            "Failed to download SHA256SUMS.txt (timeout/network): {}",
            last_err.map(|e| e.to_string()).unwrap_or_default()
        ),
    };
    let expected_name = asset_url.rsplit('/').next().unwrap_or(ASSET_NAME);
    let expected = parse_checksum(&checksums, expected_name)
        .or_else(|| parse_checksum(&checksums, ASSET_NAME))
        .context("Could not find release ZIP hash in SHA256SUMS.txt")?;

    emit_progress(app, "download", format!("Downloading reMono v{}...", info.latest_version), 0, info.asset_size);
    let mut resp = client.get(asset_url).send()?.error_for_status()?;
    let total = resp.content_length().or(info.asset_size);
    let mut tmp = NamedTempFile::new_in(dir)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut written = 0u64;
    let mut last = Instant::now();
    loop {
        let n = resp.read(&mut buf)?;
        if n == 0 {
            break;
        }
        written += n as u64;
        ensure!(written <= MAX_RELEASE_ZIP, "Release ZIP exceeded safety limit");
        hasher.update(&buf[..n]);
        tmp.write_all(&buf[..n])?;
        if last.elapsed() >= Duration::from_millis(120) {
            emit_progress(app, "download", format!("Downloading reMono v{}...", info.latest_version), written, total);
            last = Instant::now();
        }
    }
    tmp.as_file().sync_all()?;
    let got = format!("{:x}", hasher.finalize());
    ensure!(got == expected, "SHA-256 mismatch: expected {expected}, got {got}");
    tmp.as_file_mut().seek(SeekFrom::Start(0))?;
    Ok(tmp)
}

fn safe_member_path(name: &str) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for comp in Path::new(name).components() {
        match comp {
            Component::Normal(p) => out.push(p),
            Component::CurDir => {}
            _ => return None,
        }
    }
    if out.as_os_str().is_empty() { None } else { Some(out) }
}

fn sha256_file(path: &Path) -> Result<[u8; 32]> {
    let mut f = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize().into())
}

/// Safely writes an extracted ZIP member into `target`:
/// - Skips overwriting when an existing file already has identical length and SHA-256 (avoids
///   unnecessary writes and locked-DLL sharing violations on unchanged files like `WebView2Loader.dll`).
/// - If overwriting a changed file hits a Windows lock (e.g. a loaded `.dll` being upgraded), stages
///   to `<target>.new` and swaps via `<target>.old`, which Windows permits on loaded modules and
///   `cleanup_old_launcher()` deletes on restart.
fn write_member_safe(target: &Path, reader: &mut impl Read, expected_size: u64) -> Result<()> {
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }
    let staged = append_suffix(target, ".new");
    let mut hasher = Sha256::new();
    let mut written = 0u64;
    {
        let mut out = File::create(&staged)?;
        let mut buf = [0u8; 64 * 1024];
        loop {
            let n = reader.read(&mut buf)?;
            if n == 0 {
                break;
            }
            written += n as u64;
            ensure!(written <= MAX_RELEASE_MEMBER, "Archive member too large");
            hasher.update(&buf[..n]);
            out.write_all(&buf[..n])?;
        }
        out.sync_all()?;
    }
    let new_hash: [u8; 32] = hasher.finalize().into();

    if let Ok(meta) = fs::metadata(target)
        && meta.is_file()
        && (meta.len() == written || meta.len() == expected_size)
        && let Ok(existing_hash) = sha256_file(target)
        && existing_hash == new_hash
    {
        let _ = fs::remove_file(&staged);
        return Ok(());
    }

    if target.is_file() {
        if fs::remove_file(target).is_err() {
            let old = append_suffix(target, ".old");
            let _ = fs::remove_file(&old);
            fs::rename(target, &old).with_context(|| {
                format!("Moving in-use file {} aside during update", target.display())
            })?;
        }
    }
    fs::rename(&staged, target)
        .with_context(|| format!("Committing updated file {}", target.display()))?;
    Ok(())
}

fn download_verified_asset(
    app: &AppHandle,
    client: &Client,
    label: &str,
    asset_url: &str,
    asset_size: Option<u64>,
    expected_sha256: Option<&str>,
    checksums_url: Option<&str>,
    dir: &Path,
) -> Result<NamedTempFile> {
    ensure!(asset_url.starts_with("https://"), "Only HTTPS update URLs are allowed");
    let expected = if let Some(hash) = expected_sha256
        .map(str::trim)
        .filter(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        hash.to_ascii_lowercase()
    } else {
        let cs_url = checksums_url.context("Release is missing SHA256SUMS.txt and manifest sha256")?;
        ensure!(cs_url.starts_with("https://"), "Only HTTPS checksum URLs are allowed");
        emit_progress(app, "checksum", "Verifying SHA256SUMS.txt...", 0, None);
        let fast_client = http_client(Duration::from_secs(25))?;
        let checksums = fast_client.get(cs_url).send()?.error_for_status()?.text()?;
        let expected_name = asset_url.rsplit('/').next().unwrap_or(ASSET_NAME);
        parse_checksum(&checksums, expected_name)
            .or_else(|| parse_checksum(&checksums, ASSET_NAME))
            .context("Could not find release ZIP hash in SHA256SUMS.txt")?
    };

    emit_progress(app, "download", format!("Downloading {label}..."), 0, asset_size);
    let mut resp = client.get(asset_url).send()?.error_for_status()?;
    let total = resp.content_length().or(asset_size);
    let mut tmp = NamedTempFile::new_in(dir)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut written = 0u64;
    let mut last = Instant::now();
    loop {
        let n = resp.read(&mut buf)?;
        if n == 0 {
            break;
        }
        written += n as u64;
        ensure!(written <= MAX_RELEASE_ZIP, "Release ZIP exceeded safety limit");
        hasher.update(&buf[..n]);
        tmp.write_all(&buf[..n])?;
        if last.elapsed() >= Duration::from_millis(120) {
            emit_progress(app, "download", format!("Downloading {label}..."), written, total);
            last = Instant::now();
        }
    }
    tmp.as_file().sync_all()?;
    let got = format!("{:x}", hasher.finalize());
    ensure!(got == expected, "SHA-256 mismatch: expected {expected}, got {got}");
    tmp.as_file_mut().seek(SeekFrom::Start(0))?;
    Ok(tmp)
}

/// Installs or updates a single modular component (`"modern"`, `"legacy"`, or `"launcher"`) from
/// a release's `manifest.json`. Engine updates (`modern`/`legacy`) extract directly into
/// `engines/{modern,legacy}/`, write `version.json`, and complete WITHOUT restarting the launcher.
pub fn install_component(
    app: &AppHandle,
    base: &Path,
    larp_exe: &Path,
    git_url: Option<&str>,
    include_prereleases: bool,
    tag_override: Option<&str>,
    component_id: &str,
) -> Result<UpdateInfo> {
    let mut info = match tag_override.map(str::trim).filter(|t| !t.is_empty()) {
        Some(tag) => {
            let repo = git_url
                .and_then(parse_github_repo)
                .unwrap_or_else(|| DEFAULT_REPO.to_owned());
            let client = http_client(Duration::from_secs(20))?;
            let mut rel = fetch_release_by_tag(git_url, tag)?;
            enrich_with_manifest(&mut rel, &client, &repo, tag, Some(base));
            rel
        }
        None => check_for_base(Some(base), git_url, include_prereleases)?,
    };

    let target = info
        .component_updates
        .iter()
        .find(|c| c.id.eq_ignore_ascii_case(component_id))
        .cloned()
        .with_context(|| format!("Release does not provide modular component `{component_id}`"))?;

    let install_dir = process::runtime_dir(larp_exe).unwrap_or_else(|_| base.to_owned());
    fs::create_dir_all(&install_dir)?;
    let client = http_client(Duration::from_secs(300))?;
    let label = format!("reMono {} v{}", target.id, target.latest_version);
    let mut zip_file = download_verified_asset(
        app,
        &client,
        &label,
        &target.asset_url,
        (target.asset_size > 0).then_some(target.asset_size),
        (!target.sha256.is_empty()).then_some(target.sha256.as_str()),
        info.checksums_url.as_deref(),
        &install_dir,
    )?;

    emit_progress(app, "extract", format!("Instalando {label}..."), 0, None);
    let mut archive = ZipArchive::new(zip_file.as_file_mut())?;
    let engine_kind = EngineKind::parse(&target.id);
    let dest_root = match engine_kind {
        Some(kind) => engines::engine_dir(base, kind),
        None => install_dir.clone(),
    };
    fs::create_dir_all(&dest_root)?;

    let current_exe = std::env::current_exe().ok();
    let current_name = current_exe
        .as_deref()
        .and_then(Path::file_name)
        .and_then(|n| n.to_str())
        .map(str::to_ascii_lowercase);

    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        if entry.is_dir() {
            continue;
        }
        ensure!(entry.size() <= MAX_RELEASE_MEMBER, "Archive member too large");
        let Some(rel) = safe_member_path(entry.name()) else {
            bail!("Unsafe path in archive: {}", entry.name());
        };
        let member_size = entry.size();
        if engine_kind.is_none()
            && current_name.as_deref().is_some_and(|me| {
                rel.components().count() == 1
                    && rel.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.eq_ignore_ascii_case(me))
            })
        {
            let exe = current_exe.as_ref().unwrap();
            let staged = append_suffix(exe, ".new");
            let mut out = File::create(&staged)?;
            std::io::copy(&mut entry, &mut out)?;
            out.sync_all()?;
            continue;
        }
        // If a modular engine ZIP already prefixes `engines/{modern,legacy}/` or `shader-replace/`,
        // extract relative to `base`; otherwise place directly under `engines/{modern,legacy}/`.
        let out_path = if let Some(kind) = engine_kind {
            let first = rel.components().next().and_then(|c| c.as_os_str().to_str()).unwrap_or("");
            if first.eq_ignore_ascii_case("engines") || first.eq_ignore_ascii_case("shader-replace") {
                base.join(&rel)
            } else {
                engines::engine_dir(base, kind).join(&rel)
            }
        } else {
            dest_root.join(&rel)
        };
        write_member_safe(&out_path, &mut entry, member_size)?;
    }

    if let Some(kind) = engine_kind {
        let comp_meta = info.manifest.as_ref().and_then(|m| match kind {
            EngineKind::Modern => m.components.modern.as_ref(),
            EngineKind::Legacy => m.components.legacy.as_ref(),
        });
        engines::write_version_file(
            base,
            kind,
            &EngineVersionFile {
                engine: kind.as_str().to_owned(),
                version: target.latest_version.clone(),
                build_id: comp_meta.and_then(|c| c.build_id.clone()),
                translator_id: target.translator_id.clone(),
                pack_abi: target.pack_abi.clone(),
            },
        )?;
        if kind == EngineKind::Legacy {
            let _ = crate::pcsetup::clean_stray_shader_sources(&base.join("shader-replace"));
        }
        emit_progress(app, "done", format!("{label} instalado sem reiniciar o Launcher!"), 0, None);
        if let Some(ref manifest) = info.manifest {
            let repo = git_url
                .and_then(parse_github_repo)
                .unwrap_or_else(|| DEFAULT_REPO.to_owned());
            info.component_updates = compute_component_updates(&repo, &manifest.tag, manifest, Some(base));
            info.update_available = info.component_updates.iter().any(|c| c.update_available);
        }
        return Ok(info);
    }

    if let Some(exe) = current_exe.as_deref() {
        let staged = append_suffix(exe, ".new");
        if staged.is_file() {
            let old = append_suffix(exe, ".old");
            let _ = fs::remove_file(&old);
            fs::rename(exe, &old)?;
            fs::rename(&staged, exe)?;
            let _ = std::process::Command::new(exe).spawn();
            let _ = Config::load(base);
            app.exit(0);
        }
    }
    emit_progress(app, "done", "Update complete!", 0, None);
    Ok(info)
}

pub fn install_and_restart(
    app: &AppHandle,
    base: &Path,
    larp_exe: &Path,
    git_url: Option<&str>,
    include_prereleases: bool,
) -> Result<UpdateInfo> {
    let mut info = check_for_base(Some(base), git_url, include_prereleases)?;
    if !info.update_available {
        return Ok(info);
    }
    // If the Launcher binary itself is already on `latest_version`, apply only the pending
    // modular engine components (modern / legacy) in-place without restarting the Launcher.
    if !is_newer(CURRENT_VERSION, &info.latest_version) {
        let pending: Vec<String> = info
            .component_updates
            .iter()
            .filter(|c| c.update_available && c.id != "launcher")
            .map(|c| c.id.clone())
            .collect();
        if !pending.is_empty() {
            for comp_id in pending {
                info = install_component(
                    app,
                    base,
                    larp_exe,
                    git_url,
                    include_prereleases,
                    None,
                    &comp_id,
                )?;
            }
            return Ok(info);
        }
    }
    install_info_and_restart(app, base, larp_exe, info)
}

/// Installs an explicit GitHub release tag (upgrade or rollback) with full SHA-256
/// verification. When rolling back to `<= 1.2.1` on an RT-capable GPU, removes leftover
/// `shader-replace/no-rt/` so older launchers do not trigger a false shader rebuild.
pub fn install_tag_and_restart(
    app: &AppHandle,
    base: &Path,
    larp_exe: &Path,
    git_url: Option<&str>,
    tag: &str,
) -> Result<UpdateInfo> {
    let info = fetch_release_by_tag(git_url, tag)?;
    ensure!(
        info.asset_url.is_some() && info.checksums_url.is_some(),
        "Release {} has no verifiable ZIP + SHA256SUMS.txt",
        tag
    );
    install_info_and_restart(app, base, larp_exe, info)
}

fn should_prune_no_rt_on_rollback(target_version: &str) -> bool {
    match (parse_semver(target_version), parse_semver("1.2.2-alpha.0")) {
        (Some(target), Some(cutoff)) => target < cutoff,
        _ => false,
    }
}

fn install_info_and_restart(
    app: &AppHandle,
    base: &Path,
    larp_exe: &Path,
    info: UpdateInfo,
) -> Result<UpdateInfo> {
    let install_dir = process::runtime_dir(larp_exe).unwrap_or_else(|_| base.to_owned());
    let client = http_client(Duration::from_secs(300))?;
    let mut zip_file = download_verified_zip(app, &client, &info, &install_dir)?;

    emit_progress(app, "extract", "Extracting verified update...", 0, None);
    let mut archive = ZipArchive::new(zip_file.as_file_mut())?;
    let current_exe = std::env::current_exe().ok();
    let current_name = current_exe
        .as_deref()
        .and_then(Path::file_name)
        .and_then(|n| n.to_str())
        .map(str::to_ascii_lowercase);

    // Detect if a release ZIP wrapped all files inside a single top-level directory.
    let mut common_root: Option<std::ffi::OsString> = None;
    let mut all_nested = true;
    for i in 0..archive.len() {
        if let Ok(entry) = archive.by_index(i)
            && !entry.is_dir()
            && let Some(rel) = safe_member_path(entry.name())
        {
            let mut comps = rel.components();
            let first = comps.next();
            let has_more = comps.next().is_some();
            if let (Some(Component::Normal(top)), true) = (first, has_more) {
                match &common_root {
                    None => common_root = Some(top.to_os_string()),
                    Some(prev) if prev != top => {
                        all_nested = false;
                        break;
                    }
                    _ => {}
                }
            } else {
                all_nested = false;
                break;
            }
        }
    }
    let strip_prefix = if all_nested { common_root } else { None };

    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        if entry.is_dir() {
            continue;
        }
        ensure!(entry.size() <= MAX_RELEASE_MEMBER, "Archive member too large");
        let Some(mut rel) = safe_member_path(entry.name()) else {
            bail!("Unsafe path in archive: {}", entry.name());
        };
        if let Some(ref prefix) = strip_prefix
            && let Ok(stripped) = rel.strip_prefix(prefix)
            && !stripped.as_os_str().is_empty()
        {
            rel = stripped.to_path_buf();
        }
        let is_self = current_name.as_deref().is_some_and(|me| {
            rel.components().count() == 1
                && rel.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.eq_ignore_ascii_case(me))
        });
        let member_size = entry.size();
        if is_self {
            let exe = current_exe.as_ref().unwrap();
            let staged = append_suffix(exe, ".new");
            if let Some(parent) = staged.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut out = File::create(&staged)?;
            std::io::copy(&mut entry, &mut out)?;
            out.sync_all()?;
        } else {
            let target = install_dir.join(&rel);
            write_member_safe(&target, &mut entry, member_size)?;
        }
    }

    // Keep runtime `shader-replace/` free of stray `.hlsl`/`.md`/`.bak` files after extraction.
    let _ = crate::pcsetup::clean_stray_shader_sources(&install_dir.join("shader-replace"));

    // When rolling back from 1.2.2+ to <= 1.2.1 on RT-capable GPUs, remove leftover
    // `shader-replace/no-rt/` so older launchers don't see a foreign shader hash mismatch.
    if should_prune_no_rt_on_rollback(&info.latest_version) && crate::hardware::detect().supports_rt {
        let no_rt_dir = install_dir.join("shader-replace").join("no-rt");
        if no_rt_dir.is_dir() {
            let _ = fs::remove_dir_all(&no_rt_dir);
        }
    }

    if let Some(exe) = current_exe.as_deref() {
        let staged = append_suffix(exe, ".new");
        if staged.is_file() {
            let old = append_suffix(exe, ".old");
            let _ = fs::remove_file(&old);
            fs::rename(exe, &old)?;
            fs::rename(&staged, exe)?;
            let _ = std::process::Command::new(exe).spawn();
            let _ = Config::load(base);
            app.exit(0);
        }
    }
    emit_progress(app, "done", "Update complete!", 0, None);
    Ok(info)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_orders_prereleases_before_stable() {
        assert!(is_newer("1.1.0-pre.1", "1.1.0-pre.2"));
        assert!(is_newer("1.1.0-pre.2", "1.1.0"));
        assert!(!is_newer("1.1.0", "1.1.0-pre.2"));
        assert!(!is_newer("1.1.0-pre.2", "1.1.0-pre.2"));
    }

    #[test]
    fn no_release_info_never_pretends_local_version_came_from_github() {
        let info = no_release_info("Vednix/reMono");
        assert!(!info.has_published_release);
        assert!(info.latest_version.is_empty());
        assert!(!info.update_available);
        assert!(info.release_name.contains("Nenhuma release"));
    }

    #[test]
    fn prerelease_json_builds_live_update_info() {
        let raw = r#"{
            "tag_name": "v9.9.9-pre.1",
            "name": "reMono v9.9.9-pre.1",
            "body": "Test pre-release",
            "html_url": "https://github.com/Vednix/reMono/releases/tag/v9.9.9-pre.1",
            "draft": false,
            "prerelease": true,
            "assets": [
                {"name": "reMono-win64.zip", "browser_download_url": "https://example.invalid/reMono-win64.zip", "size": 1024},
                {"name": "SHA256SUMS.txt", "browser_download_url": "https://example.invalid/SHA256SUMS.txt", "size": 128}
            ]
        }"#;
        let rel: GitHubRelease = serde_json::from_str(raw).unwrap();
        let info = build_release_info("Vednix/reMono", rel);
        assert!(info.has_published_release);
        assert!(info.is_prerelease);
        assert_eq!(info.latest_version, "9.9.9-pre.1");
        assert!(info.update_available);
    }

    #[test]
    fn parse_github_repo_supports_urls_and_slugs() {
        assert_eq!(
            parse_github_repo("https://github.com/Vednix/reMono/"),
            Some("Vednix/reMono".to_owned())
        );
        assert_eq!(
            parse_github_repo("https://github.com/Vednix/reMono.git"),
            Some("Vednix/reMono".to_owned())
        );
        assert_eq!(parse_github_repo("Vednix/reMono"), Some("Vednix/reMono".to_owned()));
        assert_eq!(parse_github_repo("https://codeberg.org/user/repo"), None);
    }

    #[test]
    fn pick_update_asset_always_prefers_update_zip_over_full_zip() {
        let raw = r#"{
            "tag_name": "v9.9.9-pre.5",
            "name": "reMono v9.9.9-pre.5",
            "body": "Split packages",
            "html_url": "https://github.com/Vednix/reMono/releases/tag/v9.9.9-pre.5",
            "draft": false,
            "prerelease": true,
            "assets": [
                {"name": "reMono-v9.9.9-pre.5-win64-full.zip", "browser_download_url": "https://example.invalid/full.zip", "size": 20000000},
                {"name": "reMono-v9.9.9-pre.5-win64-update.zip", "browser_download_url": "https://example.invalid/update.zip", "size": 3500000},
                {"name": "SHA256SUMS.txt", "browser_download_url": "https://example.invalid/SHA256SUMS.txt", "size": 256}
            ]
        }"#;
        let rel: GitHubRelease = serde_json::from_str(raw).unwrap();
        let info = build_release_info("Vednix/reMono", rel);
        assert_eq!(info.asset_name.as_deref(), Some("reMono-v9.9.9-pre.5-win64-update.zip"));
        assert_eq!(info.asset_kind, "update");
        assert_eq!(info.asset_url.as_deref(), Some("https://example.invalid/update.zip"));
        assert_eq!(info.asset_size, Some(3_500_000));
    }

    #[test]
    fn pick_update_asset_falls_back_to_full_zip_when_no_update_archive_exists() {
        let assets = vec![
            GitHubAsset {
                name: "reMono-v9.9.9-win64-full.zip".to_owned(),
                browser_download_url: "https://example.invalid/full.zip".to_owned(),
                size: 18_000_000,
            },
            GitHubAsset {
                name: "SHA256SUMS.txt".to_owned(),
                browser_download_url: "https://example.invalid/SHA256SUMS.txt".to_owned(),
                size: 128,
            },
        ];
        let (picked, kind) = pick_update_asset(&assets).unwrap();
        assert_eq!(picked.name, "reMono-v9.9.9-win64-full.zip");
        assert_eq!(kind, "full");
    }

    #[test]
    fn write_member_safe_skips_identical_and_updates_changed_files() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("WebView2Loader.dll");
        fs::write(&target, b"same-content-1234").unwrap();

        let mut same_reader: &[u8] = b"same-content-1234";
        write_member_safe(&target, &mut same_reader, 17).unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"same-content-1234");
        assert!(!append_suffix(&target, ".new").exists());

        let mut new_reader: &[u8] = b"updated-content-5678";
        write_member_safe(&target, &mut new_reader, 20).unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"updated-content-5678");
        assert!(!append_suffix(&target, ".new").exists());
    }

    #[test]
    fn manifest_v1_parses_scopes_and_diffs_components_per_engine() {
        let raw = r#"{
            "schema": 1,
            "tag": "v2.0.1",
            "scope": "modern-only",
            "published_at": "2026-12-31T00:00:00Z",
            "checksums_asset": "SHA256SUMS.txt",
            "components": {
                "launcher": {
                    "version": "2.0.0",
                    "asset": "reMono-launcher-v2.0.0-win64.zip",
                    "size": 12000000,
                    "sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                    "requires_restart": true
                },
                "legacy": {
                    "version": "1.3.6",
                    "asset": "reMono-legacy-v1.3.6-win64.zip",
                    "size": 28000000,
                    "sha256": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
                    "translator_id": "cf1b712316762b685aebef821902d9f7"
                },
                "modern": {
                    "version": "2.0.1",
                    "asset": "reMono-modern-v2.0.1-win64.zip",
                    "size": 18000000,
                    "sha256": "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc",
                    "pack_abi": "0123456789abcdef0123456789abcdef"
                }
            },
            "legacy_fallback_assets": {
                "update": "reMono-v2.0.1-win64-update.zip",
                "full": "reMono-v2.0.1-win64-full.zip"
            }
        }"#;
        let m = parse_manifest(raw).unwrap();
        assert_eq!(m.scope, "modern-only");

        let tmp = tempfile::tempdir().unwrap();
        let mod_dir = engines::engine_dir(tmp.path(), EngineKind::Modern);
        let leg_dir = engines::engine_dir(tmp.path(), EngineKind::Legacy);
        fs::create_dir_all(&mod_dir).unwrap();
        fs::create_dir_all(&leg_dir).unwrap();
        fs::write(mod_dir.join("reMono-modern.exe"), b"MZ").unwrap();
        fs::write(leg_dir.join("reMono.exe"), b"MZ").unwrap();
        engines::write_version_file(
            tmp.path(),
            EngineKind::Modern,
            &EngineVersionFile {
                engine: "modern".into(),
                version: "2.0.0".into(),
                build_id: None,
                translator_id: None,
                pack_abi: Some("0123456789abcdef0123456789abcdef".into()),
            },
        )
        .unwrap();
        engines::write_version_file(
            tmp.path(),
            EngineKind::Legacy,
            &EngineVersionFile {
                engine: "legacy".into(),
                version: "1.3.6".into(),
                build_id: None,
                translator_id: Some("cf1b712316762b685aebef821902d9f7".into()),
                pack_abi: None,
            },
        )
        .unwrap();

        let comps = compute_component_updates("Vednix/reMono", "v2.0.1", &m, Some(tmp.path()));
        let modern = comps.iter().find(|c| c.id == "modern").unwrap();
        let legacy = comps.iter().find(|c| c.id == "legacy").unwrap();
        assert!(modern.installed && modern.update_available && !modern.requires_restart);
        assert!(legacy.installed && !legacy.update_available);
        assert_eq!(legacy.translator_id.as_deref(), Some("cf1b712316762b685aebef821902d9f7"));
    }

    #[test]
    fn legacy_without_version_json_still_receives_13x_updates_on_v200_launcher() {
        let raw = r#"{
            "schema": 1,
            "tag": "v2.0.1",
            "scope": "legacy-only",
            "components": {
                "legacy": {
                    "version": "1.3.7",
                    "asset": "reMono-engine-legacy-1.3.7-win64.zip",
                    "size": 21000000,
                    "sha256": "deadbeef",
                    "translator_id": "cf1b712316762b685aebef821902d9f7"
                }
            }
        }"#;
        let m = parse_manifest(raw).unwrap();
        let tmp = tempfile::tempdir().unwrap();
        // Migrated v1.3.6 root reMono.exe without engines/legacy/version.json.
        fs::write(tmp.path().join("reMono.exe"), b"MZ...REMONO-BUILD-ID:reMono-1.3.6;...").unwrap();
        let comps = compute_component_updates("Vednix/reMono", "v2.0.1", &m, Some(tmp.path()));
        let legacy = comps.iter().find(|c| c.id == "legacy").unwrap();
        assert!(legacy.installed);
        assert_eq!(legacy.installed_version.as_deref(), Some("1.3.6"));
        assert!(legacy.update_available, "1.3.7 must trigger update over 1.3.6 even on v2.0.0 Launcher");

        // Also test missing build-id marker (falls back to 0.0.0, NOT Launcher CURRENT_VERSION).
        fs::write(tmp.path().join("reMono.exe"), b"MZ...no-marker").unwrap();
        let comps2 = compute_component_updates("Vednix/reMono", "v2.0.1", &m, Some(tmp.path()));
        let legacy2 = comps2.iter().find(|c| c.id == "legacy").unwrap();
        assert_eq!(legacy2.installed_version.as_deref(), Some("0.0.0"));
        assert!(legacy2.update_available);
    }

    #[test]
    fn web_fallback_parsers_extract_tags_from_redirect_and_atom() {
        assert_eq!(
            extract_tag_from_release_url("https://github.com/Vednix/reMono/releases/tag/v1.2.4"),
            Some("v1.2.4".to_owned())
        );
        assert_eq!(
            extract_tag_from_release_url("https://github.com/Vednix/reMono/releases/tag/v1.2.4-beta.1?ref=1"),
            Some("v1.2.4-beta.1".to_owned())
        );
        assert_eq!(
            extract_tag_from_release_url("https://github.com/Vednix/reMono/releases"),
            None
        );
        let atom = r#"<feed>
            <entry><link rel="alternate" href="https://github.com/Vednix/reMono/releases/tag/v1.2.4"/></entry>
            <entry><link rel="alternate" href="https://github.com/Vednix/reMono/releases/tag/v1.2.3"/></entry>
            <entry><link rel="alternate" href="https://github.com/Vednix/reMono/releases/tag/v1.2.4"/></entry>
        </feed>"#;
        assert_eq!(
            extract_tags_from_atom(atom),
            vec!["v1.2.4".to_owned(), "v1.2.3".to_owned()]
        );
    }
}
