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
pub struct ModsPayload {
    pub mods_dir: PathBuf,
    pub curated: Vec<ModEntry>,
    pub local_files: Vec<LocalModFile>,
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
    assets: Vec<GhAsset>,
}

#[derive(Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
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
                installed_version: meta.and_then(|m| m.version.clone()),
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

    ModsPayload {
        mods_dir: mdir,
        curated,
        local_files,
        registry_synced: !remote.mods.is_empty(),
    }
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

    // Pick best asset: prefer non-source release `.zip` first (bundles DLL + default `.ini` config),
    // then standalone `.dll` / `.asi`.
    let asset = release
        .assets
        .iter()
        .find(|a| {
            let l = a.name.to_ascii_lowercase();
            !l.contains("source") && !l.contains("sha256") && l.ends_with(".zip")
        })
        .or_else(|| {
            release.assets.iter().find(|a| {
                let l = a.name.to_ascii_lowercase();
                !l.contains("source")
                    && !l.contains("sha256")
                    && (l.ends_with(".dll") || l.ends_with(".asi"))
            })
        })
        .context("Nenhum asset instalável (.zip, .dll ou .asi) encontrado nesta release")?;

    emit_mod(app, id, "download", format!("Baixando {} ({})...", asset.name, release.tag_name));
    let mut dl = client.get(&asset.browser_download_url).send()?.error_for_status()?;
    let mut bytes = Vec::new();
    dl.read_to_end(&mut bytes)?;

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
