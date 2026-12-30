use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::Read,
    path::{Component, Path, PathBuf},
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter};
use zip::ZipArchive;

use crate::{config::Config, process, updater};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModGuide {
    pub hotkey: String,
    pub pt_br: String,
    pub en: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModEntry {
    pub id: String,
    pub name: String,
    pub category: String,
    pub description_pt: String,
    pub description_en: String,
    pub default_repo: String,
    pub remote_default_repo: Option<String>,
    pub custom_repo: Option<String>,
    pub effective_repo: String,
    pub installed: bool,
    pub enabled: bool,
    pub installed_version: Option<String>,
    pub latest_version: Option<String>,
    pub update_available: bool,
    pub installed_files: Vec<String>,
    pub is_coop_bundle: bool,
    pub coop_launcher_ready: bool,
    pub config_file: Option<String>,
    pub guide: ModGuide,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModConfigEntry {
    pub section: String,
    pub key: String,
    pub value: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModConfigPayload {
    pub mod_id: String,
    pub file_name: String,
    pub path: PathBuf,
    pub entries: Vec<ModConfigEntry>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalModFile {
    pub name: String,
    pub enabled: bool,
    pub size_bytes: u64,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RootProxyMod {
    pub name: String,
    pub rel_path: String,
    pub size_bytes: u64,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModReleaseNotes {
    pub id: String,
    pub tag_name: String,
    pub body: String,
    pub html_url: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CustomModLayout {
    DllAsi,
    ViseBundle,
    CompanionFolder,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomModEntry {
    pub id: String,
    pub name: String,
    pub repo_url: String,
    pub layout: CustomModLayout,
    pub version: Option<String>,
    pub latest_version: Option<String>,
    pub update_available: bool,
    pub enabled: bool,
    pub files: Vec<String>,
    pub folder: Option<PathBuf>,
    pub asset_name: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InspectedGitAsset {
    pub name: String,
    pub size_bytes: u64,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InspectedGitMod {
    pub slug: String,
    pub suggested_name: String,
    pub repo_url: String,
    pub tag_name: String,
    pub body: String,
    pub html_url: Option<String>,
    pub assets: Vec<InspectedGitAsset>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModsPayload {
    pub mods_dir: PathBuf,
    pub curated: Vec<ModEntry>,
    pub custom: Vec<CustomModEntry>,
    pub local_files: Vec<LocalModFile>,
    pub root_proxy_files: Vec<RootProxyMod>,
    pub fastermp_detected: bool,
    pub registry_synced: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModProgress {
    pub id: String,
    pub stage: String,
    pub message: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct InstalledMeta {
    version: Option<String>,
    repo: String,
    files: Vec<String>,
    enabled: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct RemoteRegistry {
    mods: BTreeMap<String, String>,
}

#[derive(Deserialize)]
struct GhRelease {
    tag_name: String,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    html_url: Option<String>,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

#[derive(Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: u64,
}

struct CuratedSpec {
    id: &'static str,
    name: &'static str,
    category: &'static str,
    default_repo: &'static str,
    is_coop_bundle: bool,
    desc_pt: &'static str,
    desc_en: &'static str,
    hotkey: &'static str,
    guide_pt: &'static str,
    guide_en: &'static str,
}

const CURATED: &[CuratedSpec] = &[
    CuratedSpec {
        id: "vise",
        name: "VISE Mod Menu",
        category: "Mod Menu",
        default_repo: "https://github.com/letilav0/VISE",
        is_coop_bundle: false,
        desc_pt: "Mod menu completo para O Jogo com teleporte, spawn de veículos, clima, hora e utilitários ao vivo.",
        desc_en: "Full-featured The Game mod menu with teleport, vehicle spawner, weather, time, and live tools.",
        hotkey: "F4 / F5 (verifique o README da release)",
        guide_pt: "1. Clique em Instalar para baixar a release mais recente direto do GitHub na pasta mods/.\n2. Garanta que 'Desativar Mods' esteja OFF nas configurações.\n3. No jogo, use a tecla do menu (geralmente F4 ou Insert) para abrir e setas/Enter para navegar.\n4. Se o repositório mudar de fork, edite a URL abaixo ou clique em 'Sincronizar Fontes'.",
        guide_en: "1. Click Install to fetch the latest GitHub release directly into mods/.\n2. Ensure 'Disable Mods' is OFF in settings.\n3. In-game, press the menu hotkey (typically F4 or Insert) to open and arrows/Enter to navigate.\n4. If the repo moves to a fork, edit the URL below or click 'Sync Sources'.",
    },
    CuratedSpec {
        id: "vicehook",
        name: "ViceHook",
        category: "Mod Menu / Coordenadas",
        default_repo: "https://github.com/0x000NULL/vicehook",
        is_coop_bundle: false,
        desc_pt: "Trainer leve com leitor de coordenadas XYZ em tempo real, teleporte preciso e controles de mundo.",
        desc_en: "Lightweight trainer with real-time XYZ coordinate display, precise teleport, and world controls.",
        hotkey: "F3 / F4 (padrão ViceHook)",
        guide_pt: "1. Clique em Instalar para baixar a DLL/ASI oficial na pasta mods/.\n2. Excelente para pegar coordenadas exatas do mapa e testar áreas densas de Downtown.\n3. Você pode ativar/desativar sem desinstalar usando o botão de alternância.",
        guide_en: "1. Click Install to download the official DLL/ASI into mods/.\n2. Ideal for reading exact world coordinates and benchmarking dense Downtown areas.\n3. Toggle on/off anytime without uninstalling.",
    },
    CuratedSpec {
        id: "4playerscoop",
        name: "4 Players Co-op",
        category: "Co-op Local / Parsec",
        default_repo: "https://github.com/vyksav/4PlayersCoop",
        is_coop_bundle: true,
        desc_pt: "Modo cooperativo para 2 a 4 jogadores na mesma tela (local ou online via Parsec) com Câmera Dinâmica Compartilhada.",
        desc_en: "2 to 4-player Story Mode co-op (local or online via Parsec) with Dynamic Shared Camera.",
        hotkey: "F8 | RB + D-Pad Left | L3 + R3",
        guide_pt: "IMPORTANTE: O modo completo com Câmera Dinâmica e roteamento exclusivo de controles usa o executável próprio 'larp-coop.exe' incluído na release!\n\n• Opção A (Recomendada — Co-op Completo): Instale aqui e use o botão 'Jogar Co-op (4PlayersCoop)' na aba Mods ou na Home. O launcher configura automaticamente o caminho do jogo.\n• Opção B (Apenas Plugin no reMono): Ative o plugin story_probe.asi na pasta mods/ (sem câmera dinâmica compartilhada).\n• Jogando Online (Parsec): Abra o jogo em Co-op, convide 1–3 amigos no Parsec dando permissão apenas de Gamepad (ou Teclado) para cada um, aperte F8 (ou RB + D-Pad Esquerdo), crie Clone 1..3, atribua o controle de cada amigo em Clone X -> Device e ligue 'Dynamic camera'.",
        guide_en: "IMPORTANT: Full Co-op with Dynamic Shared Camera and exclusive host input routing uses its bundled 'larp-coop.exe' runtime!\n\n• Option A (Recommended — Full Co-op): Install here and click 'Play Co-op (4PlayersCoop)' in Mods or Home.\n• Option B (Plugin Only in reMono): Toggle story_probe.asi inside mods/ (without dynamic shared camera).\n• Online via Parsec: Launch Co-op, invite 1–3 friends in Parsec granting Gamepad-only access per friend, press F8 (or RB + D-Pad Left), create Clone 1..3, assign each device under Clone X -> Device, and enable 'Dynamic camera'.",
    },
    CuratedSpec {
        id: "variable-weather",
        name: "VarIable Weather Everywhere",
        category: "Clima Dinâmico",
        default_repo: "https://github.com/Adstar123/VarIable-Weather-Everywhere",
        is_coop_bundle: false,
        desc_pt: "Clima dinâmico realista em ciclos (nuvens, garoa, chuva, trovoadas, tempestades tropicais e furacões raros), compatível com missões e estações do save.",
        desc_en: "Realistic dynamic weather in spells (clouds, rain, thunderstorms, tropical storms, and rare hurricanes), mission-aware and chapter-season accurate.",
        hotkey: "Automático (Modo Dev: PageUp / PageDown / Home / End)",
        guide_pt: "1. Clique em Instalar para baixar VarIableWeather.dll e VarIableWeather.ini direto em mods/.\n2. Totalmente compatível com o reMono! O launcher desliga automaticamente o 'Weather Fix' interno para os dois não disputarem o clima.\n3. Clique em '⚙ Configurar' neste card para ajustar frequência de chuvas (fair_share), intensidade (variance), furacões ou forçar um clima fixo (ex: Hurricane) sem editar texto manualmente.",
        guide_en: "1. Click Install to download VarIableWeather.dll and VarIableWeather.ini directly into mods/.\n2. Fully compatible with reMono! The launcher automatically turns off the built-in Weather Fix toggle so both never conflict.\n3. Click '⚙ Configure' on this card to adjust fair weather %, storm intensity, hurricanes, or force a fixed weather (e.g. Hurricane) directly from the launcher.",
    },
    CuratedSpec {
        id: "kerosene",
        name: "Kerosene",
        category: "Modding / Script Hook",
        default_repo: "https://github.com/ACDevkit/Kerosene",
        is_coop_bundle: false,
        desc_pt: "Framework open-source (MIT) de modding e scripting compatível com o runtime do reMono, verificado automaticamente por SHA-256.",
        desc_en: "Open-source (MIT) modding and scripting runtime compatible with reMono, automatically verified via SHA-256.",
        hotkey: "Automático (verifique o README da release)",
        guide_pt: "1. Clique em Instalar para baixar automaticamente o pacote correto para reMono (*-larp.zip) com verificação SHA-256 oficial da release.\n2. Todos os arquivos compatíveis são instalados na pasta mods/ preservando eventuais arquivos .ini existentes.\n3. Você pode atualizar em 1 clique sempre que uma nova release for detectada pelo verificador de updates de mods.",
        guide_en: "1. Click Install to automatically download the matching reMono build (*-larp.zip) with official release SHA-256 verification.\n2. Compatible binaries and configuration files are installed into mods/ while preserving any existing .ini settings.\n3. Update in 1 click whenever a newer release is detected by the mod update checker.",
    },
];

fn mods_root(base: &Path) -> PathBuf {
    base.join("mods")
}

fn mods_disabled_root(base: &Path) -> PathBuf {
    base.join("mods-disabled")
}

fn meta_path(base: &Path) -> PathBuf {
    base.join("mods-installed.json")
}

fn remote_cache_path(base: &Path) -> PathBuf {
    base.join("mods-registry-cache.json")
}

fn updates_cache_path(base: &Path) -> PathBuf {
    base.join("mods-updates-cache.json")
}

fn load_updates_cache(base: &Path) -> BTreeMap<String, String> {
    fs::read_to_string(updates_cache_path(base))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_updates_cache(base: &Path, map: &BTreeMap<String, String>) {
    if let Ok(bytes) = serde_json::to_vec_pretty(map) {
        let _ = crate::settings::atomic_write(&updates_cache_path(base), &bytes);
    }
}

pub fn normalize_version_tag(tag: &str) -> String {
    tag.trim()
        .trim_start_matches(['v', 'V'])
        .to_ascii_lowercase()
}

pub fn is_mod_update_available(installed: Option<&str>, latest: Option<&str>) -> bool {
    let (Some(inst), Some(lat)) = (installed, latest) else {
        return false;
    };
    let a = normalize_version_tag(inst);
    let b = normalize_version_tag(lat);
    !a.is_empty() && !b.is_empty() && a != b
}

fn load_installed_map(base: &Path) -> BTreeMap<String, InstalledMeta> {
    fs::read_to_string(meta_path(base))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_installed_map(base: &Path, map: &BTreeMap<String, InstalledMeta>) -> Result<()> {
    let bytes = serde_json::to_vec_pretty(map)?;
    crate::settings::atomic_write(&meta_path(base), &bytes)
}

fn load_remote_registry(base: &Path) -> RemoteRegistry {
    fs::read_to_string(remote_cache_path(base))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn sync_registry(base: &Path, config: &Config) -> Result<usize> {
    let registry = crate::config::mods_registry_for(&config.community.git_url);
    let url = registry.as_str();
    ensure!(url.starts_with("https://"), "Registry URL must use HTTPS");
    let client = Client::builder()
        .connect_timeout(Duration::from_secs(12))
        .timeout(Duration::from_secs(20))
        .user_agent(format!("reMono-Launcher/{}", updater::CURRENT_VERSION))
        .build()?;
    let resp = client.get(url).send().context("Fetching remote mods registry")?;
    if resp.status().as_u16() == 404 {
        return Ok(0);
    }
    ensure!(resp.status().is_success(), "Registry returned HTTP {}", resp.status());
    let body = resp.text().context("Reading mods-registry.json")?;
    let reg: RemoteRegistry = serde_json::from_str(&body).context("Parsing mods-registry.json")?;
    let count = reg.mods.len();
    let bytes = serde_json::to_vec_pretty(&reg)?;
    crate::settings::atomic_write(&remote_cache_path(base), &bytes)?;
    Ok(count)
}

pub fn list(base: &Path, config: &Config) -> ModsPayload {
    let mdir = mods_root(base);
    let ddir = mods_disabled_root(base);
    let installed_map = load_installed_map(base);
    let remote = load_remote_registry(base);
    let latest_map = load_updates_cache(base);

    let curated: Vec<ModEntry> = CURATED
        .iter()
        .map(|spec| {
            let remote_default = remote.mods.get(spec.id).cloned().filter(|s| !s.trim().is_empty());
            let custom = config
                .mod_repo_overrides
                .get(spec.id)
                .cloned()
                .filter(|s| !s.trim().is_empty());
            let effective = custom
                .clone()
                .or_else(|| remote_default.clone())
                .unwrap_or_else(|| spec.default_repo.to_owned());

            let meta = installed_map.get(spec.id);
            let coop_dir = mdir.join("4PlayersCoop");
            let coop_launcher_ready = spec.is_coop_bundle
                && (coop_dir.join("larp-coop.exe").is_file()
                    || coop_dir.join("bin").join("larp-coop.exe").is_file()
                    || coop_dir.join("Play-Coop.cmd").is_file());
            let installed = meta.is_some_and(|m| !m.files.is_empty()) || coop_launcher_ready;
            let enabled = meta.map_or(installed, |m| m.enabled);

            let installed_files = meta.map(|m| m.files.clone()).unwrap_or_default();
            let config_file = find_mod_config_file(base, spec.id, &installed_files)
                .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()));

            let installed_version = meta.and_then(|m| m.version.clone());
            let latest_version = latest_map.get(spec.id).cloned();
            let update_available =
                installed && is_mod_update_available(installed_version.as_deref(), latest_version.as_deref());

            ModEntry {
                id: spec.id.to_owned(),
                name: spec.name.to_owned(),
                category: spec.category.to_owned(),
                description_pt: spec.desc_pt.to_owned(),
                description_en: spec.desc_en.to_owned(),
                default_repo: spec.default_repo.to_owned(),
                remote_default_repo: remote_default,
                custom_repo: custom,
                effective_repo: effective,
                installed,
                enabled,
                installed_version,
                latest_version,
                update_available,
                installed_files,
                is_coop_bundle: spec.is_coop_bundle,
                coop_launcher_ready,
                config_file,
                guide: ModGuide {
                    hotkey: spec.hotkey.to_owned(),
                    pt_br: spec.guide_pt.to_owned(),
                    en: spec.guide_en.to_owned(),
                },
            }
        })
        .collect();

    let mut local_files = Vec::new();
    for (dir, enabled) in [(&mdir, true), (&ddir, false)] {
        if let Ok(entries) = fs::read_dir(dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if !p.is_file() {
                    continue;
                }
                let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("");
                if !ext.eq_ignore_ascii_case("dll") && !ext.eq_ignore_ascii_case("asi") {
                    continue;
                }
                if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                    let size_bytes = entry.metadata().map(|m| m.len()).unwrap_or(0);
                    local_files.push(LocalModFile {
                        name: name.to_owned(),
                        enabled,
                        size_bytes,
                    });
                }
            }
        }
    }
    local_files.sort_by(|a, b| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()));

    let fastermp_detected = local_files.iter().any(|f| {
        f.enabled && {
            let low = f.name.to_ascii_lowercase();
            low == "sixm_host.dll" || low == "sixm.dll"
        }
    });
    let root_proxy_files = scan_root_proxy_files(base);
    let custom = load_custom_mods(base)
        .into_iter()
        .map(|mut cm| {
            cm.latest_version = latest_map.get(&cm.id).cloned();
            cm.update_available =
                is_mod_update_available(cm.version.as_deref(), cm.latest_version.as_deref());
            cm
        })
        .collect();

    ModsPayload {
        mods_dir: mdir,
        curated,
        custom,
        local_files,
        root_proxy_files,
        fastermp_detected,
        registry_synced: !remote.mods.is_empty(),
    }
}

const ROOT_PROXY_NAMES: &[&str] = &[
    "vise-bundle.json",
    "xinput1_4.dll",
    "vise_core.dll",
    "vicehook.dll",
];

fn scan_root_proxy_files(base: &Path) -> Vec<RootProxyMod> {
    let mut found = Vec::new();
    for &name in ROOT_PROXY_NAMES {
        if let Ok(entries) = fs::read_dir(base) {
            for e in entries.flatten() {
                let p = e.path();
                if p.is_file()
                    && let Some(fname) = p.file_name().and_then(|n| n.to_str())
                    && fname.eq_ignore_ascii_case(name)
                {
                    found.push(RootProxyMod {
                        name: fname.to_owned(),
                        rel_path: fname.to_owned(),
                        size_bytes: e.metadata().map(|m| m.len()).unwrap_or(0),
                    });
                }
            }
        }
    }
    let plugins = base.join("plugins");
    if let Ok(entries) = fs::read_dir(&plugins) {
        for e in entries.flatten() {
            let p = e.path();
            if p.is_file()
                && p.extension()
                    .and_then(|ex| ex.to_str())
                    .is_some_and(|ex| ex.eq_ignore_ascii_case("asi"))
                && let Some(fname) = p.file_name().and_then(|n| n.to_str())
            {
                found.push(RootProxyMod {
                    name: fname.to_owned(),
                    rel_path: format!("plugins/{fname}"),
                    size_bytes: e.metadata().map(|m| m.len()).unwrap_or(0),
                });
            }
        }
    }
    found.sort_by(|a, b| a.rel_path.to_ascii_lowercase().cmp(&b.rel_path.to_ascii_lowercase()));
    found
}

/// Reversibly moves root-proxy mod loaders (e.g. `xinput1_4.dll`, `vise_core.dll`,
/// `plugins/*.asi`) into `mods-disabled/root-proxy/` so they stop bypassing `mods/`.
pub fn disable_root_proxy_mods(base: &Path, config: &Config) -> Result<ModsPayload> {
    let found = scan_root_proxy_files(base);
    let dst_root = mods_disabled_root(base).join("root-proxy");
    for item in found {
        let Some(rel) = safe_rel(&item.rel_path) else {
            continue;
        };
        let src = base.join(&rel);
        if !src.is_file() {
            continue;
        }
        let dst = dst_root.join(&rel);
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent)?;
        }
        if dst.exists() {
            let _ = fs::remove_file(&dst);
        }
        fs::rename(&src, &dst)
            .with_context(|| format!("Movendo {} para {}", src.display(), dst.display()))?;
    }
    Ok(list(base, config))
}

/// Fetches the latest release notes for a curated or user-imported mod before updating.
pub fn fetch_mod_release_notes(base: &Path, config: &Config, id: &str) -> Result<ModReleaseNotes> {
    let repo_url = if let Some(spec) = CURATED.iter().find(|s| s.id == id) {
        let remote = load_remote_registry(base);
        config
            .mod_repo_overrides
            .get(id)
            .cloned()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| remote.mods.get(id).cloned().filter(|s| !s.trim().is_empty()))
            .unwrap_or_else(|| spec.default_repo.to_owned())
    } else if let Some(cm) = load_custom_mods(base).into_iter().find(|m| m.id == id) {
        cm.repo_url
    } else {
        bail!("Mod desconhecido: {id}");
    };
    let api_url = release_api_from_url(&repo_url)?;
    let client = Client::builder()
        .connect_timeout(Duration::from_secs(12))
        .timeout(Duration::from_secs(20))
        .user_agent(format!("reMono-Launcher/{}", updater::CURRENT_VERSION))
        .build()?;
    let resp = client
        .get(&api_url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .context("Buscando notas da release do mod")?;
    ensure!(resp.status().is_success(), "API retornou HTTP {}", resp.status());
    let raw = resp.text().context("Lendo resposta das notas do mod")?;
    let rel: GhRelease = serde_json::from_str(&raw).context("Parseando notas da release")?;
    Ok(ModReleaseNotes {
        id: id.to_owned(),
        tag_name: rel.tag_name,
        body: rel.body.unwrap_or_default(),
        html_url: rel.html_url,
    })
}

fn emit_mod(app: &AppHandle, id: &str, stage: &str, message: impl Into<String>) {
    let _ = app.emit(
        "mod-progress",
        ModProgress {
            id: id.to_owned(),
            stage: stage.to_owned(),
            message: message.into(),
        },
    );
}

fn safe_rel(name: &str) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for c in Path::new(name).components() {
        match c {
            Component::Normal(p) => out.push(p),
            Component::CurDir => {}
            _ => return None,
        }
    }
    (!out.as_os_str().is_empty()).then_some(out)
}

fn release_api_from_url(raw: &str) -> Result<String> {
    let trimmed = raw.trim().trim_end_matches('/').trim_end_matches(".git");
    if let Some(slug) = updater::parse_github_repo(trimmed) {
        return Ok(format!("https://api.github.com/repos/{slug}/releases/latest"));
    }
    // Support Forgejo / Gitea compatible Git hosts: https://host/owner/repo -> https://host/api/v1/repos/owner/repo/releases/latest
    if let Some(rest) = trimmed.strip_prefix("https://") {
        let mut parts = rest.split('/');
        let host = parts.next().unwrap_or("");
        let owner = parts.next().unwrap_or("");
        let repo = parts.next().unwrap_or("");
        if !host.is_empty() && !owner.is_empty() && !repo.is_empty() {
            return Ok(format!("https://{host}/api/v1/repos/{owner}/{repo}/releases/latest"));
        }
    }
    bail!("URL de repositório inválida (use https://github.com/usuario/repo ou usuario/repo): {raw}");
}

fn select_release_asset<'a>(id: &str, assets: &'a [GhAsset]) -> Option<&'a GhAsset> {
    if id == "kerosene" {
        // Kerosene publishes both `-larp.zip` (for reMono) and `-victory-darner.zip`; always select `-larp.zip`.
        if let Some(a) = assets.iter().find(|a| {
            let l = a.name.to_ascii_lowercase();
            !l.contains("source")
                && !l.contains("sha256")
                && !l.contains("victory-darner")
                && l.contains("larp")
                && l.ends_with(".zip")
        }) {
            return Some(a);
        }
    }
    assets
        .iter()
        .find(|a| {
            let l = a.name.to_ascii_lowercase();
            !l.contains("source")
                && !l.contains("sha256")
                && !l.contains("victory-darner")
                && l.ends_with(".zip")
        })
        .or_else(|| {
            assets.iter().find(|a| {
                let l = a.name.to_ascii_lowercase();
                !l.contains("source")
                    && !l.contains("sha256")
                    && (l.ends_with(".dll") || l.ends_with(".asi"))
            })
        })
}

fn verify_sha256sums(bytes: &[u8], asset_name: &str, sums_text: &str) -> Result<()> {
    let target = asset_name.trim().to_ascii_lowercase();
    let expected = sums_text.lines().find_map(|line| {
        let mut parts = line.split_whitespace();
        let hash = parts.next()?.trim();
        let file = parts.next()?.trim().trim_start_matches('*').to_ascii_lowercase();
        if hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()) && file == target {
            Some(hash.to_ascii_lowercase())
        } else {
            None
        }
    });
    let Some(expected) = expected else {
        return Ok(());
    };
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let actual = format!("{:x}", hasher.finalize());
    ensure!(
        actual == expected,
        "Falha na verificação SHA-256 de {asset_name}: esperado {expected}, obtido {actual}"
    );
    Ok(())
}

/// Checks GitHub/Git latest release tags for all installed curated mods (and caches them locally).
pub fn check_updates(base: &Path, config: &Config) -> Result<ModsPayload> {
    let installed_map = load_installed_map(base);
    let remote = load_remote_registry(base);
    let mut cache = load_updates_cache(base);

    let client = Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(15))
        .user_agent(format!("reMono-Launcher/{}", updater::CURRENT_VERSION))
        .build()?;

    for spec in CURATED {
        if !installed_map.contains_key(spec.id) {
            continue;
        }
        let repo_url = config
            .mod_repo_overrides
            .get(spec.id)
            .cloned()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| remote.mods.get(spec.id).cloned().filter(|s| !s.trim().is_empty()))
            .unwrap_or_else(|| spec.default_repo.to_owned());
        let Ok(api_url) = release_api_from_url(&repo_url) else {
            continue;
        };
        let Ok(resp) = client
            .get(&api_url)
            .header("Accept", "application/vnd.github+json")
            .send()
        else {
            continue;
        };
        if !resp.status().is_success() {
            continue;
        }
        if let Ok(body) = resp.text()
            && let Ok(rel) = serde_json::from_str::<GhRelease>(&body)
            && !rel.tag_name.trim().is_empty()
        {
            cache.insert(spec.id.to_owned(), rel.tag_name.trim().to_owned());
        }
    }

    for cm in load_custom_mods(base) {
        let Ok(api_url) = release_api_from_url(&cm.repo_url) else {
            continue;
        };
        let Ok(resp) = client
            .get(&api_url)
            .header("Accept", "application/vnd.github+json")
            .send()
        else {
            continue;
        };
        if !resp.status().is_success() {
            continue;
        }
        if let Ok(body) = resp.text()
            && let Ok(rel) = serde_json::from_str::<GhRelease>(&body)
            && !rel.tag_name.trim().is_empty()
        {
            cache.insert(cm.id, rel.tag_name.trim().to_owned());
        }
    }

    save_updates_cache(base, &cache);
    Ok(list(base, config))
}

pub fn install(app: &AppHandle, base: &Path, config: &Config, id: &str) -> Result<ModsPayload> {
    let spec = CURATED
        .iter()
        .find(|s| s.id == id)
        .context("Mod desconhecido")?;
    let remote = load_remote_registry(base);
    let repo_url = config
        .mod_repo_overrides
        .get(id)
        .cloned()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| remote.mods.get(id).cloned().filter(|s| !s.trim().is_empty()))
        .unwrap_or_else(|| spec.default_repo.to_owned());

    emit_mod(app, id, "fetch", format!("Consultando release em {repo_url}..."));
    let api_url = release_api_from_url(&repo_url)?;
    let client = Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(180))
        .user_agent(format!("reMono-Launcher/{}", updater::CURRENT_VERSION))
        .build()?;

    let resp = client
        .get(&api_url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .with_context(|| format!("Consultando {api_url}"))?;
    ensure!(resp.status().is_success(), "Servidor Git retornou HTTP {}", resp.status());
    let body = resp.text().context("Lendo resposta da release")?;
    let release: GhRelease = serde_json::from_str(&body).context("Lendo JSON da release")?;

    let asset = select_release_asset(id, &release.assets)
        .context("Nenhum asset instalável (.zip, .dll ou .asi) encontrado nesta release")?;

    emit_mod(app, id, "download", format!("Baixando {} ({})...", asset.name, release.tag_name));
    let mut dl = client.get(&asset.browser_download_url).send()?.error_for_status()?;
    let mut bytes = Vec::new();
    dl.read_to_end(&mut bytes)?;

    if let Some(sums_asset) = release.assets.iter().find(|a| {
        let l = a.name.to_ascii_lowercase();
        l.contains("sha256") && l.ends_with(".txt")
    }) {
        emit_mod(app, id, "verify", format!("Verificando SHA-256 ({})...", sums_asset.name));
        if let Ok(resp) = client.get(&sums_asset.browser_download_url).send()
            && resp.status().is_success()
            && let Ok(sums_text) = resp.text()
        {
            verify_sha256sums(&bytes, &asset.name, &sums_text)?;
        }
    }

    let mdir = mods_root(base);
    fs::create_dir_all(&mdir)?;
    let mut written_files = Vec::new();
    let lower_name = asset.name.to_ascii_lowercase();

    if spec.is_coop_bundle && lower_name.ends_with(".zip") {
        let coop_dir = mdir.join("4PlayersCoop");
        fs::create_dir_all(&coop_dir)?;
        let mut zf = ZipArchive::new(std::io::Cursor::new(bytes))?;
        for i in 0..zf.len() {
            let mut entry = zf.by_index(i)?;
            if entry.is_dir() {
                continue;
            }
            let Some(rel) = safe_rel(entry.name()) else { continue };
            let target = coop_dir.join(&rel);
            if let Some(p) = target.parent() {
                fs::create_dir_all(p)?;
            }
            let mut out = File::create(&target)?;
            std::io::copy(&mut entry, &mut out)?;
            written_files.push(format!("4PlayersCoop/{}", rel.to_string_lossy()));
        }
        // Per 4PlayersCoop README: ensure larp-coop.exe is also in bin/ if extracted at root
        let root_coop = coop_dir.join("larp-coop.exe");
        let bin_coop = coop_dir.join("bin").join("larp-coop.exe");
        if root_coop.is_file() && !bin_coop.is_file() {
            fs::create_dir_all(coop_dir.join("bin"))?;
            let _ = fs::copy(&root_coop, &bin_coop);
        }
    } else if lower_name.ends_with(".zip") {
        let mut zf = ZipArchive::new(std::io::Cursor::new(bytes))?;
        for i in 0..zf.len() {
            let mut entry = zf.by_index(i)?;
            if entry.is_dir() {
                continue;
            }
            let Some(rel) = safe_rel(entry.name()) else { continue };
            let fname = rel.file_name().and_then(|n| n.to_str()).unwrap_or("");
            let ext = rel.extension().and_then(|e| e.to_str()).unwrap_or("");
            if ext.eq_ignore_ascii_case("dll")
                || ext.eq_ignore_ascii_case("asi")
                || ext.eq_ignore_ascii_case("ini")
                || ext.eq_ignore_ascii_case("json")
            {
                let target = mdir.join(fname);
                // Preserve user's existing `.ini` configuration when updating a mod.
                if !(ext.eq_ignore_ascii_case("ini") && target.is_file()) {
                    let mut out = File::create(&target)?;
                    std::io::copy(&mut entry, &mut out)?;
                }
                written_files.push(fname.to_owned());
            }
        }
    } else {
        let target = mdir.join(&asset.name);
        fs::write(&target, &bytes)?;
        written_files.push(asset.name.clone());
    }

    let mut map = load_installed_map(base);
    map.insert(
        id.to_owned(),
        InstalledMeta {
            version: Some(release.tag_name.clone()),
            repo: repo_url,
            files: written_files,
            enabled: true,
        },
    );
    save_installed_map(base, &map)?;
    let mut updates = load_updates_cache(base);
    updates.insert(id.to_owned(), release.tag_name.clone());
    save_updates_cache(base, &updates);
    emit_mod(app, id, "done", format!("{} {} instalado!", spec.name, release.tag_name));
    Ok(list(base, config))
}

pub fn toggle_local_file(base: &Path, config: &Config, filename: &str, enable: bool) -> Result<ModsPayload> {
    ensure!(
        !filename.contains(['/', '\\', ':']) && !filename.is_empty(),
        "Nome de arquivo inválido"
    );
    let mdir = mods_root(base);
    let ddir = mods_disabled_root(base);
    fs::create_dir_all(&mdir)?;
    fs::create_dir_all(&ddir)?;
    let (src, dst) = if enable {
        (ddir.join(filename), mdir.join(filename))
    } else {
        (mdir.join(filename), ddir.join(filename))
    };
    ensure!(src.is_file(), "Arquivo não encontrado: {}", src.display());
    fs::rename(&src, &dst)?;
    Ok(list(base, config))
}

pub fn toggle_curated(base: &Path, config: &Config, id: &str, enable: bool) -> Result<ModsPayload> {
    let mut map = load_installed_map(base);
    let mdir = mods_root(base);
    let ddir = mods_disabled_root(base);
    fs::create_dir_all(&mdir)?;
    fs::create_dir_all(&ddir)?;
    if let Some(meta) = map.get_mut(id) {
        for f in &meta.files {
            if f.contains('/') || f.contains('\\') {
                continue;
            }
            let (src, dst) = if enable {
                (ddir.join(f), mdir.join(f))
            } else {
                (mdir.join(f), ddir.join(f))
            };
            if src.is_file() {
                let _ = fs::rename(&src, &dst);
            }
        }
        meta.enabled = enable;
        save_installed_map(base, &map)?;
    }
    Ok(list(base, config))
}

pub fn uninstall_curated(base: &Path, config: &Config, id: &str) -> Result<ModsPayload> {
    let mut map = load_installed_map(base);
    let mdir = mods_root(base);
    let ddir = mods_disabled_root(base);
    if id == "4playerscoop" {
        let coop_dir = mdir.join("4PlayersCoop");
        if coop_dir.is_dir() {
            let _ = fs::remove_dir_all(&coop_dir);
        }
    }
    if let Some(meta) = map.remove(id) {
        for f in meta.files {
            if !f.contains('/') && !f.contains('\\') {
                let _ = fs::remove_file(mdir.join(&f));
                let _ = fs::remove_file(ddir.join(&f));
            }
        }
        save_installed_map(base, &map)?;
    }
    Ok(list(base, config))
}

pub fn launch_coop(base: &Path, config: &Config) -> Result<()> {
    let coop_dir = mods_root(base).join("4PlayersCoop");
    ensure!(coop_dir.is_dir(), "4PlayersCoop não está instalado ainda.");
    if !config.paths.game_dir.as_os_str().is_empty() {
        let _ = fs::write(
            coop_dir.join("game-dir.txt"),
            format!("{}\r\n", config.paths.game_dir.display()),
        );
    }
    let play_cmd = coop_dir.join("Play-Coop.cmd");
    if play_cmd.is_file() {
        process::command("cmd.exe")
            .args(["/C", "start", "", &play_cmd.to_string_lossy()])
            .current_dir(&coop_dir)
            .spawn()
            .context("Iniciando Play-Coop.cmd")?;
        return Ok(());
    }
    let exe = [
        coop_dir.join("bin").join("larp-coop.exe"),
        coop_dir.join("larp-coop.exe"),
    ]
    .into_iter()
    .find(|p| p.is_file())
    .context("larp-coop.exe / Play-Coop.cmd não encontrado em mods/4PlayersCoop")?;
    let title = crate::config::resolve_game_exe(&config.paths.game_dir)
        .context("Pasta do jogo inválida (MicrosoftGame.config não encontrado)")?;
    process::command(&exe)
        .current_dir(&coop_dir)
        .args(["run", &title.to_string_lossy(), "--execute"])
        .spawn()
        .context("Iniciando larp-coop.exe")?;
    Ok(())
}

fn find_mod_config_file(base: &Path, id: &str, files: &[String]) -> Option<PathBuf> {
    let mdir = mods_root(base);
    let ddir = mods_disabled_root(base);
    for f in files {
        if f.to_ascii_lowercase().ends_with(".ini") {
            let active = mdir.join(f);
            if active.is_file() {
                return Some(active);
            }
            let disabled = ddir.join(f);
            if disabled.is_file() {
                return Some(disabled);
            }
        }
    }
    if id == "variable-weather" {
        for root in [&mdir, &ddir] {
            let p = root.join("VarIableWeather.ini");
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

pub fn load_mod_config(base: &Path, id: &str) -> Result<ModConfigPayload> {
    let map = load_installed_map(base);
    let files = map.get(id).map(|m| m.files.clone()).unwrap_or_default();
    let path = find_mod_config_file(base, id, &files)
        .with_context(|| format!("Nenhum arquivo de configuração (.ini) encontrado para o mod '{id}'."))?;
    let text = fs::read_to_string(&path).with_context(|| format!("Lendo {}", path.display()))?;
    let mut section = String::new();
    let mut entries = Vec::new();
    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            section = line[1..line.len() - 1].trim().to_owned();
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            let key = k.trim();
            if !key.is_empty() {
                entries.push(ModConfigEntry {
                    section: section.clone(),
                    key: key.to_owned(),
                    value: v.trim().to_owned(),
                });
            }
        }
    }
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "mod.ini".to_owned());
    Ok(ModConfigPayload {
        mod_id: id.to_owned(),
        file_name,
        path,
        entries,
    })
}

pub fn save_mod_config(base: &Path, id: &str, updates: Vec<ModConfigEntry>) -> Result<ModConfigPayload> {
    let map = load_installed_map(base);
    let files = map.get(id).map(|m| m.files.clone()).unwrap_or_default();
    let path = find_mod_config_file(base, id, &files)
        .with_context(|| format!("Nenhum arquivo de configuração (.ini) encontrado para o mod '{id}'."))?;
    let text = fs::read_to_string(&path).with_context(|| format!("Lendo {}", path.display()))?;
    let mut pending: BTreeMap<(String, String), String> = BTreeMap::new();
    for u in updates {
        pending.insert(
            (u.section.trim().to_ascii_lowercase(), u.key.trim().to_ascii_lowercase()),
            u.value.trim().to_owned(),
        );
    }

    let mut section = String::new();
    let mut out_lines: Vec<String> = Vec::new();
    for raw_line in text.lines() {
        let trimmed = raw_line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            section = trimmed[1..trimmed.len() - 1].trim().to_ascii_lowercase();
            out_lines.push(raw_line.to_owned());
            continue;
        }
        if !trimmed.is_empty() && !trimmed.starts_with(';') && !trimmed.starts_with('#') {
            if let Some((k, _)) = raw_line.split_once('=') {
                let key_clean = k.trim();
                let lookup = (section.clone(), key_clean.to_ascii_lowercase());
                if let Some(new_val) = pending.remove(&lookup) {
                    out_lines.push(format!("{key_clean} = {new_val}"));
                    continue;
                }
            }
        }
        out_lines.push(raw_line.to_owned());
    }

    let mut final_text = out_lines.join("\r\n");
    final_text.push_str("\r\n");
    crate::settings::atomic_write(&path, final_text.as_bytes())?;
    load_mod_config(base, id)
}

fn custom_mods_path(base: &Path) -> PathBuf {
    base.join("mods-custom.json")
}

fn load_custom_mods(base: &Path) -> Vec<CustomModEntry> {
    fs::read_to_string(custom_mods_path(base))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_custom_mods(base: &Path, items: &[CustomModEntry]) -> Result<()> {
    let bytes = serde_json::to_vec_pretty(items)?;
    crate::settings::atomic_write(&custom_mods_path(base), &bytes)
}

/// Normalizes a user-supplied GitHub/Git URL into a safe filesystem slug (`owner-repo`).
pub fn repo_slug_from_url(raw: &str) -> Result<(String, String)> {
    let trimmed = raw.trim().trim_end_matches('/').trim_end_matches(".git");
    if let Some(slug) = updater::parse_github_repo(trimmed) {
        let name = slug.rsplit('/').next().unwrap_or(&slug).to_owned();
        let safe = slug
            .to_ascii_lowercase()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '-' })
            .collect::<String>();
        let clean = safe.trim_matches('-').to_owned();
        ensure!(!clean.is_empty(), "Slug inválido");
        return Ok((clean, name));
    }
    if let Some(rest) = trimmed.strip_prefix("https://") {
        let parts: Vec<&str> = rest.split('/').collect();
        if parts.len() >= 3 && !parts[1].is_empty() && !parts[2].is_empty() {
            let safe = format!("{}-{}", parts[1], parts[2])
                .to_ascii_lowercase()
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '-' })
                .collect::<String>();
            let clean = safe.trim_matches('-').to_owned();
            if !clean.is_empty() {
                return Ok((clean, parts[2].to_owned()));
            }
        }
    }
    bail!("Use uma URL válida do GitHub ou Git HTTPS (ex.: https://github.com/usuario/repo).")
}

/// Classifies a zip archive's entry names into `ViseBundle`, `CompanionFolder`, or `DllAsi`.
pub fn classify_zip_layout(entries: &[String]) -> CustomModLayout {
    if entries.iter().any(|e| {
        e.rsplit(['/', '\\'])
            .next()
            .is_some_and(|n| n.eq_ignore_ascii_case("vise.mod.json"))
    }) {
        return CustomModLayout::ViseBundle;
    }
    if entries.iter().any(|e| {
        let l = e.to_ascii_lowercase();
        l.ends_with(".cmd") || l.ends_with(".bat") || l.ends_with(".exe") || l.ends_with(".py")
    }) {
        return CustomModLayout::CompanionFolder;
    }
    CustomModLayout::DllAsi
}

/// Inspects the latest release of any user-provided GitHub/Git repository URL
/// (zero hardcoded third-party repos or game names).
pub fn inspect_git_mod(repo_url: &str) -> Result<InspectedGitMod> {
    let (slug, suggested_name) = repo_slug_from_url(repo_url)?;
    let api_url = release_api_from_url(repo_url)?;
    let client = Client::builder()
        .connect_timeout(Duration::from_secs(12))
        .timeout(Duration::from_secs(20))
        .user_agent(format!("reMono-Launcher/{}", updater::CURRENT_VERSION))
        .build()?;
    let resp = client
        .get(&api_url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .with_context(|| format!("Consultando {api_url}"))?;
    ensure!(resp.status().is_success(), "Servidor Git retornou HTTP {}", resp.status());
    let body = resp.text().context("Lendo JSON da release")?;
    let rel: GhRelease = serde_json::from_str(&body).context("Parseando release")?;
    let assets: Vec<InspectedGitAsset> = rel
        .assets
        .into_iter()
        .filter(|a| {
            let l = a.name.to_ascii_lowercase();
            !l.contains("source")
                && !l.contains("sha256")
                && (l.ends_with(".zip") || l.ends_with(".dll") || l.ends_with(".asi"))
        })
        .map(|a| InspectedGitAsset {
            name: a.name,
            size_bytes: a.size,
        })
        .collect();
    Ok(InspectedGitMod {
        slug,
        suggested_name,
        repo_url: repo_url.trim().trim_end_matches('/').to_owned(),
        tag_name: rel.tag_name,
        body: rel.body.unwrap_or_default(),
        html_url: rel.html_url,
        assets,
    })
}

/// Downloads and installs a user-imported mod from any GitHub/Git release URL.
/// Verifies `SHA256SUMS.txt` when shipped. Pure `.dll`/`.asi` mods install into `mods/`;
/// bundles (`vise.mod.json` or companion apps/scripts) extract safely into `mods/custom/<slug>/`.
pub fn install_custom_mod(
    app: &AppHandle,
    base: &Path,
    config: &Config,
    repo_url: &str,
    asset_name: Option<&str>,
    custom_name: Option<&str>,
) -> Result<ModsPayload> {
    let (slug, default_name) = repo_slug_from_url(repo_url)?;
    let id = format!("custom-{slug}");
    let display_name = custom_name
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&default_name)
        .to_owned();
    let clean_repo = repo_url.trim().trim_end_matches('/').to_owned();

    emit_mod(app, &id, "fetch", format!("Consultando release em {clean_repo}..."));
    let api_url = release_api_from_url(&clean_repo)?;
    let client = Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(180))
        .user_agent(format!("reMono-Launcher/{}", updater::CURRENT_VERSION))
        .build()?;
    let resp = client
        .get(&api_url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .with_context(|| format!("Consultando {api_url}"))?;
    ensure!(resp.status().is_success(), "Servidor Git retornou HTTP {}", resp.status());
    let body = resp.text().context("Lendo JSON da release")?;
    let release: GhRelease = serde_json::from_str(&body).context("Parseando release")?;

    let asset = if let Some(wanted) = asset_name.map(str::trim).filter(|s| !s.is_empty()) {
        release
            .assets
            .iter()
            .find(|a| a.name.eq_ignore_ascii_case(wanted))
            .with_context(|| format!("Asset '{wanted}' não encontrado na release {}", release.tag_name))?
    } else {
        select_release_asset(&id, &release.assets)
            .context("Nenhum asset instalável (.zip, .dll ou .asi) encontrado nesta release")?
    };

    emit_mod(app, &id, "download", format!("Baixando {} ({})...", asset.name, release.tag_name));
    let mut dl = client.get(&asset.browser_download_url).send()?.error_for_status()?;
    let mut bytes = Vec::new();
    dl.read_to_end(&mut bytes)?;

    if let Some(sums_asset) = release.assets.iter().find(|a| {
        let l = a.name.to_ascii_lowercase();
        l.contains("sha256") && l.ends_with(".txt")
    }) {
        emit_mod(app, &id, "verify", format!("Verificando SHA-256 ({})...", sums_asset.name));
        if let Ok(r) = client.get(&sums_asset.browser_download_url).send()
            && r.status().is_success()
            && let Ok(sums_text) = r.text()
        {
            verify_sha256sums(&bytes, &asset.name, &sums_text)?;
        }
    }

    let mdir = mods_root(base);
    fs::create_dir_all(&mdir)?;
    let lower_name = asset.name.to_ascii_lowercase();
    let mut files = Vec::new();
    let mut folder = None;
    let layout;

    if lower_name.ends_with(".zip") {
        let mut zf = ZipArchive::new(std::io::Cursor::new(bytes))?;
        let names: Vec<String> = (0..zf.len())
            .filter_map(|i| zf.by_index(i).ok().map(|e| e.name().to_owned()))
            .collect();
        layout = classify_zip_layout(&names);
        if layout == CustomModLayout::DllAsi {
            for i in 0..zf.len() {
                let mut entry = zf.by_index(i)?;
                if entry.is_dir() {
                    continue;
                }
                let Some(rel) = safe_rel(entry.name()) else { continue };
                let fname = rel.file_name().and_then(|n| n.to_str()).unwrap_or("");
                let ext = rel.extension().and_then(|e| e.to_str()).unwrap_or("");
                if ext.eq_ignore_ascii_case("dll")
                    || ext.eq_ignore_ascii_case("asi")
                    || ext.eq_ignore_ascii_case("ini")
                    || ext.eq_ignore_ascii_case("json")
                {
                    let target = mdir.join(fname);
                    if !(ext.eq_ignore_ascii_case("ini") && target.is_file()) {
                        let mut out = File::create(&target)?;
                        std::io::copy(&mut entry, &mut out)?;
                    }
                    files.push(fname.to_owned());
                }
            }
        } else {
            let dest = mdir.join("custom").join(&slug);
            fs::create_dir_all(&dest)?;
            for i in 0..zf.len() {
                let mut entry = zf.by_index(i)?;
                if entry.is_dir() {
                    continue;
                }
                let Some(rel) = safe_rel(entry.name()) else { continue };
                let target = dest.join(&rel);
                if let Some(p) = target.parent() {
                    fs::create_dir_all(p)?;
                }
                if !(rel.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("ini"))
                    && target.is_file())
                {
                    let mut out = File::create(&target)?;
                    std::io::copy(&mut entry, &mut out)?;
                }
                files.push(format!("custom/{slug}/{}", rel.to_string_lossy()));
            }
            folder = Some(dest);
        }
    } else {
        layout = CustomModLayout::DllAsi;
        let target = mdir.join(&asset.name);
        fs::write(&target, &bytes)?;
        files.push(asset.name.clone());
    }

    let mut items = load_custom_mods(base);
    items.retain(|m| m.id != id);
    items.push(CustomModEntry {
        id: id.clone(),
        name: display_name.clone(),
        repo_url: clean_repo,
        layout,
        version: Some(release.tag_name.clone()),
        latest_version: Some(release.tag_name.clone()),
        update_available: false,
        enabled: true,
        files,
        folder,
        asset_name: Some(asset.name.clone()),
    });
    items.sort_by(|a, b| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()));
    save_custom_mods(base, &items)?;
    let mut updates = load_updates_cache(base);
    updates.insert(id.clone(), release.tag_name.clone());
    save_updates_cache(base, &updates);
    emit_mod(app, &id, "done", format!("{display_name} {} instalado!", release.tag_name));
    Ok(list(base, config))
}

pub fn toggle_custom_mod(base: &Path, config: &Config, id: &str, enable: bool) -> Result<ModsPayload> {
    let mut items = load_custom_mods(base);
    let mdir = mods_root(base);
    let ddir = mods_disabled_root(base);
    fs::create_dir_all(&mdir)?;
    fs::create_dir_all(&ddir)?;
    if let Some(cm) = items.iter_mut().find(|m| m.id == id) {
        if cm.layout == CustomModLayout::DllAsi {
            for f in &cm.files {
                if f.contains('/') || f.contains('\\') {
                    continue;
                }
                let (src, dst) = if enable {
                    (ddir.join(f), mdir.join(f))
                } else {
                    (mdir.join(f), ddir.join(f))
                };
                if src.is_file() {
                    let _ = fs::rename(&src, &dst);
                }
            }
        }
        cm.enabled = enable;
        save_custom_mods(base, &items)?;
    }
    Ok(list(base, config))
}

pub fn uninstall_custom_mod(base: &Path, config: &Config, id: &str) -> Result<ModsPayload> {
    let mut items = load_custom_mods(base);
    let mdir = mods_root(base);
    let ddir = mods_disabled_root(base);
    if let Some(pos) = items.iter().position(|m| m.id == id) {
        let cm = items.remove(pos);
        if let Some(folder) = cm.folder
            && folder.starts_with(mdir.join("custom"))
            && folder.is_dir()
        {
            let _ = fs::remove_dir_all(&folder);
        }
        for f in cm.files {
            if !f.contains('/') && !f.contains('\\') {
                let _ = fs::remove_file(mdir.join(&f));
                let _ = fs::remove_file(ddir.join(&f));
            }
        }
        save_custom_mods(base, &items)?;
    }
    Ok(list(base, config))
}

pub fn custom_mod_dir(base: &Path, id: &str) -> Option<PathBuf> {
    load_custom_mods(base)
        .into_iter()
        .find(|m| m.id == id)
        .and_then(|m| m.folder)
        .or_else(|| Some(mods_root(base)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_repo_slug_and_layout_classification_work() {
        let (slug, name) = repo_slug_from_url("https://github.com/example-org/sample-addon.git").unwrap();
        assert_eq!(slug, "example-org-sample-addon");
        assert_eq!(name, "sample-addon");
        assert_eq!(
            classify_zip_layout(&["sub/my_mod.dll".into(), "sub/my_mod.ini".into()]),
            CustomModLayout::DllAsi
        );
        assert_eq!(
            classify_zip_layout(&["pkg/vise.mod.json".into(), "pkg/scripts/main.luau".into()]),
            CustomModLayout::ViseBundle
        );
        assert_eq!(
            classify_zip_layout(&["tool/run.cmd".into(), "tool/bridge.py".into()]),
            CustomModLayout::CompanionFolder
        );
    }

    #[test]
    fn kerosene_selects_larp_zip_and_never_victory_darner() {
        let assets = vec![
            GhAsset {
                name: "Kerosene-0.13.5-alpha-victory-darner.zip".into(),
                browser_download_url: "https://example.invalid/vd.zip".into(),
                size: 0,
            },
            GhAsset {
                name: "Kerosene-0.13.5-alpha-SHA256SUMS.txt".into(),
                browser_download_url: "https://example.invalid/sums.txt".into(),
                size: 0,
            },
            GhAsset {
                name: "Kerosene-0.13.5-alpha-larp.zip".into(),
                browser_download_url: "https://example.invalid/larp.zip".into(),
                size: 0,
            },
        ];
        let picked = select_release_asset("kerosene", &assets).expect("asset");
        assert_eq!(picked.name, "Kerosene-0.13.5-alpha-larp.zip");
    }

    #[test]
    fn sha256sums_verification_accepts_match_and_rejects_mismatch() {
        let payload = b"kerosene-test-payload";
        let mut h = Sha256::new();
        h.update(payload);
        let good = format!("{:x}", h.finalize());
        let sums = format!("{good}  Kerosene-0.13.5-alpha-larp.zip\n");
        assert!(verify_sha256sums(payload, "Kerosene-0.13.5-alpha-larp.zip", &sums).is_ok());

        let bad_sums = "0000000000000000000000000000000000000000000000000000000000000000  Kerosene-0.13.5-alpha-larp.zip\n";
        assert!(verify_sha256sums(payload, "Kerosene-0.13.5-alpha-larp.zip", bad_sums).is_err());
    }

    #[test]
    fn mod_update_detection_normalizes_v_prefix() {
        assert!(!is_mod_update_available(Some("v0.13.5-alpha"), Some("0.13.5-alpha")));
        assert!(is_mod_update_available(Some("v0.13.4-alpha"), Some("v0.13.5-alpha")));
        assert!(!is_mod_update_available(None, Some("v0.13.5-alpha")));
    }
}
