#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod benchmark;
mod bindings;
mod catalog_predictor;
mod config;
mod discord_rpc;
mod engines;
mod hardware;
mod mods;
mod pcsetup;
mod process;
mod runtimes;
mod saves;
mod settings;
mod shaders;
mod updater;

use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use anyhow::{Context, Result, ensure};
use config::{Config, LaunchOptions, validate_path};
use serde::Serialize;
use settings::Values;
use tauri::{AppHandle, Manager, State, WindowEvent, async_runtime};

#[derive(Clone)]
struct Launcher {
    base: PathBuf,
    operations: Arc<Mutex<()>>,
    settings_io: Arc<Mutex<()>>,
    runner: process::Runner,
    shader_compiler: shaders::ShaderCompiler,
    discord_rpc: discord_rpc::DiscordRpc,
    prewarmed: Arc<Mutex<Option<std::thread::JoinHandle<Prewarmed>>>>,
}

struct Prewarmed {
    config: Config,
    notice: Option<String>,
    hardware: hardware::Hardware,
    settings: Values,
    settings_mtime: u64,
    shader_cache: shaders::ShaderCacheStatus,
    engines: engines::EngineInventory,
}

fn build_prewarmed(base: &Path) -> Prewarmed {
    let (config, notice) = match Config::load(base) {
        Ok(config) => (config, None),
        Err(error) => (Config::initial(base), Some(format!("{error:#}"))),
    };
    let hardware = hardware::detect_for_adapter(&config.launch.gpu_adapter);
    let (settings, settings_mtime) = match config::data_dir(&config.paths.data_dir) {
        Ok(dir) => (
            settings::load(&dir).unwrap_or_default(),
            settings::modified_ms(&dir),
        ),
        Err(_) => (Values::new(), 0),
    };
    let engines = engines::detect_inventory(base, &config, &hardware);
    let shader_cache = shaders::quick_cache_status_for_config(base, &config);
    Prewarmed {
        config,
        notice,
        hardware,
        settings,
        settings_mtime,
        shader_cache,
        engines,
    }
}

type Reply<T> = std::result::Result<T, String>;

fn reply<T>(result: Result<T>) -> Reply<T> {
    result.map_err(|error| format!("{error:#}"))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Bootstrap {
    app_version: String,
    base_dir: PathBuf,
    config: Config,
    config_path: PathBuf,
    default_launch: LaunchOptions,
    definitions: Vec<settings::Definition>,
    notice: Option<String>,
    hardware: hardware::Hardware,
    settings: Values,
    settings_mtime: u64,
    shader_cache: shaders::ShaderCacheStatus,
    engines: engines::EngineInventory,
    custom_profiles: Vec<Option<config::CustomProfileInfo>>,
}

#[tauri::command]
fn engine_inventory(state: State<'_, Launcher>, config: Config) -> engines::EngineInventory {
    let hw = hardware::detect_for_adapter(&config.launch.gpu_adapter);
    engines::detect_inventory(&state.base, &config, &hw)
}

#[tauri::command]
fn bootstrap(state: State<'_, Launcher>) -> Bootstrap {
    let base_for_prune = state.base.clone();
    std::thread::spawn(move || {
        process::prune_old_logs(&base_for_prune);
        let _ = pcsetup::clean_stray_shader_sources(&base_for_prune.join("shader-replace"));
    });
    let pre = state
        .prewarmed
        .lock()
        .unwrap()
        .take()
        .and_then(|handle| handle.join().ok())
        .unwrap_or_else(|| build_prewarmed(&state.base));
    Bootstrap {
        app_version: updater::CURRENT_VERSION.to_owned(),
        base_dir: state.base.clone(),
        config: pre.config,
        config_path: state.base.join("launcher-config.json"),
        default_launch: LaunchOptions::default(),
        definitions: settings::definitions(),
        notice: pre.notice,
        hardware: pre.hardware,
        settings: pre.settings,
        settings_mtime: pre.settings_mtime,
        shader_cache: pre.shader_cache,
        engines: pre.engines,
        custom_profiles: config::list_custom_profiles(&state.base),
    }
}

#[tauri::command]
fn hardware_info(gpu_adapter: Option<String>) -> hardware::Hardware {
    hardware::detect_for_adapter(gpu_adapter.as_deref().unwrap_or("auto"))
}

#[tauri::command]
fn check_path(key: String, path: PathBuf) -> Reply<()> {
    reply(validate_path(&key, &path))
}

#[tauri::command]
fn save_config(state: State<'_, Launcher>, config: Config) -> Reply<()> {
    let _lock = state.settings_io.lock().unwrap();
    reply(config.save(&state.base))
}

#[tauri::command]
fn load_settings(state: State<'_, Launcher>, data_dir: PathBuf) -> Reply<Values> {
    let _lock = state.settings_io.lock().unwrap();
    reply(config::data_dir(&data_dir).and_then(|dir| settings::load(&dir)))
}

#[tauri::command]
fn settings_mtime(data_dir: PathBuf) -> u64 {
    config::data_dir(&data_dir)
        .map(|dir| settings::modified_ms(&dir))
        .unwrap_or(0)
}

#[tauri::command]
fn save_settings(state: State<'_, Launcher>, data_dir: PathBuf, changes: Values) -> Reply<Values> {
    let _lock = state.settings_io.lock().unwrap();
    reply(config::data_dir(&data_dir).and_then(|dir| settings::save(&dir, &changes)))
}

#[tauri::command]
fn load_bindings(
    state: State<'_, Launcher>,
    bindings_path: PathBuf,
    game_dir: PathBuf,
) -> Reply<bindings::BindingsPayload> {
    let _lock = state.settings_io.lock().unwrap();
    let target = bindings::resolve_path(&bindings_path, &game_dir, &state.base);
    reply(bindings::load(&target))
}

#[tauri::command]
fn save_bindings(
    state: State<'_, Launcher>,
    bindings_path: PathBuf,
    game_dir: PathBuf,
    bindings: bindings::Bindings,
) -> Reply<bindings::BindingsPayload> {
    let _lock = state.settings_io.lock().unwrap();
    let target = bindings::resolve_path(&bindings_path, &game_dir, &state.base);
    reply(bindings::save(&target, bindings))
}

#[tauri::command]
fn reset_bindings(
    state: State<'_, Launcher>,
    bindings_path: PathBuf,
    game_dir: PathBuf,
) -> Reply<bindings::BindingsPayload> {
    let _lock = state.settings_io.lock().unwrap();
    let target = bindings::resolve_path(&bindings_path, &game_dir, &state.base);
    reply(bindings::save(&target, bindings::Bindings::default()))
}

fn ensure_play_ready(base: &Path, config: &Config) -> Result<()> {
    let hw = hardware::detect();
    let inv = engines::detect_inventory(base, config, &hw);
    if inv.effective == engines::EngineKind::Modern {
        ensure!(
            shaders::has_modern_pack_ready(&inv.modern.cache_dir),
            "Preparação obrigatória pendente (Motor Modern): abra a aba Shaders & Updates e gere o render.pack antes de jogar pela primeira vez."
        );
        return Ok(());
    }
    ensure!(
        shaders::has_minimum_shaders_fast(&inv.legacy.cache_dir),
        "Preparação obrigatória de shaders pendente: abra a aba Shaders & Updates e compile pelo menos o nível Rápido (Obrigatório) antes de jogar pela primeira vez."
    );
    Ok(())
}

#[tauri::command]
fn start_process(
    app: AppHandle,
    state: State<'_, Launcher>,
    config: Config,
    kind: process::Kind,
    changes: Values,
) -> Reply<()> {
    let _operation = state
        .operations
        .try_lock()
        .map_err(|_| "Outra instalação ou atualização está em andamento.".to_owned())?;
    if state.shader_compiler.busy() {
        return Err("Pause ou aguarde a compilação de shaders antes de iniciar o jogo.".to_owned());
    }
    if kind == process::Kind::Play {
        reply(ensure_play_ready(&state.base, &config))?;
    }
    let _settings = state.settings_io.lock().unwrap();
    let res = state.runner.start(app, &state.base, config.clone(), kind, changes);
    if res.is_ok() {
        let details = format!(
            "reMono v{} · {} · {}",
            updater::CURRENT_VERSION,
            config.launch.console.to_uppercase(),
            config.launch.resolution
        );
        let st_txt = match kind {
            process::Kind::Play => {
                let gpu = hardware::detect().gpu.unwrap_or_else(|| "PC".into());
                format!("Running · {gpu}")
            }
            process::Kind::Shaders => "Preparing Shaders".into(),
            process::Kind::Profile => "Configuring Profile".into(),
        };
        state.discord_rpc.update_status(
            config.launch.discord_rpc,
            &config.launch.discord_rpc_app_id,
            &details,
            &st_txt,
        );
    }
    reply(res)
}

#[tauri::command]
fn stop_process(state: State<'_, Launcher>) -> Reply<()> {
    state.discord_rpc.clear();
    reply(state.runner.stop())
}

#[tauri::command]
async fn shader_cache_status(
    state: State<'_, Launcher>,
    cache_dir: PathBuf,
    config: Option<Config>,
) -> Reply<shaders::ShaderCacheStatus> {
    let base = state.base.clone();
    async_runtime::spawn_blocking(move || match config {
        Some(cfg) => shaders::cache_status_for_config(&base, &cfg),
        None => shaders::cache_status(&base, &cache_dir),
    })
    .await
    .map_err(|error| error.to_string())
}

#[tauri::command]
async fn shader_cache_quick(
    state: State<'_, Launcher>,
    cache_dir: PathBuf,
    config: Option<Config>,
) -> Reply<shaders::ShaderCacheStatus> {
    let base = state.base.clone();
    async_runtime::spawn_blocking(move || match config {
        Some(cfg) => shaders::quick_cache_status_for_config(&base, &cfg),
        None => shaders::quick_cache_status(&base, &cache_dir),
    })
    .await
    .map_err(|error| error.to_string())
}

#[tauri::command]
fn start_shader_compile(
    app: AppHandle,
    state: State<'_, Launcher>,
    config: Config,
    tier: shaders::ShaderTier,
    jobs: Option<usize>,
    force_retranslate: Option<bool>,
) -> Reply<()> {
    if state.runner.busy() {
        return Err("Feche o jogo antes de compilar shaders.".to_owned());
    }
    reply(state.shader_compiler.start(
        app,
        state.base.clone(),
        config,
        tier,
        jobs,
        force_retranslate.unwrap_or(false),
    ))
}

#[tauri::command]
fn stop_shader_compile(state: State<'_, Launcher>) -> Reply<()> {
    reply(state.shader_compiler.stop())
}

fn resolve_effective_cache_for_cmd(base: &Path, cache_dir: PathBuf, config: Option<Config>) -> PathBuf {
    let Some(cfg) = config else {
        return cache_dir;
    };
    let hw = hardware::detect_for_adapter(&cfg.launch.gpu_adapter);
    let inv = engines::detect_inventory(base, &cfg, &hw);
    engines::effective_cache_dir(base, &cfg, inv.effective)
}

#[tauri::command]
async fn verify_shader_cache(
    state: State<'_, Launcher>,
    cache_dir: PathBuf,
    config: Option<Config>,
) -> Reply<shaders::CacheVerifyReport> {
    let target = resolve_effective_cache_for_cmd(&state.base, cache_dir, config);
    async_runtime::spawn_blocking(move || reply(shaders::verify_cache(&target)))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn repair_shader_cache(
    state: State<'_, Launcher>,
    cache_dir: PathBuf,
    config: Option<Config>,
) -> Reply<shaders::CacheRepairReport> {
    let target = resolve_effective_cache_for_cmd(&state.base, cache_dir, config);
    async_runtime::spawn_blocking(move || reply(shaders::repair_cache(&target)))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
fn reset_shader_progress(
    state: State<'_, Launcher>,
    cache_dir: PathBuf,
    config: Option<Config>,
) -> Reply<()> {
    let target = resolve_effective_cache_for_cmd(&state.base, cache_dir, config);
    reply(shaders::reset_progress(&target))
}

#[tauri::command]
fn shader_phases_info() -> Vec<shaders::PhaseInfo> {
    shaders::phases_summary()
}

#[tauri::command]
fn zip_logs(state: State<'_, Launcher>, config: Config) -> Reply<PathBuf> {
    reply((|| {
        let zip_path = process::zip_logs(&state.base, &config)?;
        if spawn_explorer_select(&zip_path).is_err()
            && let Some(parent) = zip_path.parent()
        {
            let _ = spawn_explorer(parent.as_os_str());
        }
        Ok(zip_path)
    })())
}

#[tauri::command]
async fn runtime_status(larp_exe: PathBuf) -> Reply<Vec<runtimes::Status>> {
    async_runtime::spawn_blocking(move || {
        let root = process::runtime_dir(&larp_exe).ok();
        runtimes::list(root.as_deref())
    })
    .await
    .map_err(|error| error.to_string())
}

fn runtime_operation(
    state: &Launcher,
    exe: &Path,
    action: impl FnOnce(&Path) -> Result<()>,
) -> Result<Vec<runtimes::Status>> {
    let _operation = state
        .operations
        .try_lock()
        .map_err(|_| anyhow::anyhow!("Uma instalação já está em andamento."))?;
    ensure!(
        !state.runner.busy() && !state.shader_compiler.busy(),
        "Pare o jogo e a compilação de shaders antes de instalar runtimes."
    );
    let root = process::runtime_dir(exe)?;
    action(&root)?;
    Ok(runtimes::list(Some(&root)))
}

#[tauri::command]
async fn auto_detect_game_dir(state: State<'_, Launcher>) -> Reply<Option<PathBuf>> {
    let base = state.base.clone();
    async_runtime::spawn_blocking(move || Ok(config::auto_detect_game_dir(&base, 2800)))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn install_runtimes(
    app: AppHandle,
    state: State<'_, Launcher>,
    larp_exe: PathBuf,
    id: Option<String>,
) -> Reply<Vec<runtimes::Status>> {
    let state = state.inner().clone();
    async_runtime::spawn_blocking(move || {
        reply(runtime_operation(&state, &larp_exe, |root| {
            runtimes::install(&app, root, id.as_deref())
        }))
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn install_runtime_list(
    app: AppHandle,
    state: State<'_, Launcher>,
    larp_exe: PathBuf,
    ids: Vec<String>,
) -> Reply<Vec<runtimes::Status>> {
    let state = state.inner().clone();
    async_runtime::spawn_blocking(move || {
        reply(runtime_operation(&state, &larp_exe, |root| {
            runtimes::install_selected(&app, root, &ids)
        }))
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
fn cancel_runtime_download() {
    runtimes::request_cancel();
}

#[tauri::command]
async fn import_runtime(
    app: AppHandle,
    state: State<'_, Launcher>,
    larp_exe: PathBuf,
    id: String,
    files: Vec<PathBuf>,
) -> Reply<Vec<runtimes::Status>> {
    let state = state.inner().clone();
    async_runtime::spawn_blocking(move || {
        reply(runtime_operation(&state, &larp_exe, |root| {
            runtimes::import(&app, root, &id, &files)
        }))
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn list_releases(
    git_url: Option<String>,
    include_prereleases: Option<bool>,
) -> Reply<Vec<updater::ReleaseEntry>> {
    let beta = include_prereleases.unwrap_or(false);
    async_runtime::spawn_blocking(move || reply(updater::list_releases(git_url.as_deref(), beta)))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn install_release_tag(
    app: AppHandle,
    state: State<'_, Launcher>,
    larp_exe: PathBuf,
    git_url: Option<String>,
    tag: String,
) -> Reply<updater::UpdateInfo> {
    let state = state.inner().clone();
    async_runtime::spawn_blocking(move || {
        reply((|| {
            let _operation = state
                .operations
                .try_lock()
                .map_err(|_| anyhow::anyhow!("Outra instalação ou atualização já está em andamento."))?;
            ensure!(
                !state.runner.busy() && !state.shader_compiler.busy(),
                "Feche o jogo e a compilação de shaders antes de trocar a versão do reMono."
            );
            updater::install_tag_and_restart(&app, &state.base, &larp_exe, git_url.as_deref(), &tag)
        })())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn check_update(
    state: State<'_, Launcher>,
    git_url: Option<String>,
    include_prereleases: Option<bool>,
) -> Reply<updater::UpdateInfo> {
    let base = state.base.clone();
    let beta = include_prereleases.unwrap_or(false);
    async_runtime::spawn_blocking(move || {
        reply(updater::check_for_base(Some(&base), git_url.as_deref(), beta))
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn install_update_component(
    app: AppHandle,
    state: State<'_, Launcher>,
    larp_exe: PathBuf,
    git_url: Option<String>,
    include_prereleases: Option<bool>,
    tag: Option<String>,
    component: String,
) -> Reply<updater::UpdateInfo> {
    let state = state.inner().clone();
    let beta = include_prereleases.unwrap_or(false);
    async_runtime::spawn_blocking(move || {
        reply((|| {
            let _operation = state
                .operations
                .try_lock()
                .map_err(|_| anyhow::anyhow!("Outra instalação ou atualização já está em andamento."))?;
            ensure!(
                !state.runner.busy() && !state.shader_compiler.busy(),
                "Feche o jogo e a compilação de shaders antes de atualizar componentes do reMono."
            );
            updater::install_component(
                &app,
                &state.base,
                &larp_exe,
                git_url.as_deref(),
                beta,
                tag.as_deref(),
                &component,
            )
        })())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn install_update(
    app: AppHandle,
    state: State<'_, Launcher>,
    larp_exe: PathBuf,
    git_url: Option<String>,
    include_prereleases: Option<bool>,
) -> Reply<updater::UpdateInfo> {
    let state = state.inner().clone();
    let beta = include_prereleases.unwrap_or(false);
    async_runtime::spawn_blocking(move || {
        reply((|| {
            let _operation = state
                .operations
                .try_lock()
                .map_err(|_| anyhow::anyhow!("Outra instalação ou atualização já está em andamento."))?;
            ensure!(
                !state.runner.busy() && !state.shader_compiler.busy(),
                "Feche o jogo e a compilação de shaders antes de atualizar o reMono."
            );
            updater::install_and_restart(&app, &state.base, &larp_exe, git_url.as_deref(), beta)
        })())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
fn list_mods(state: State<'_, Launcher>, config: Config) -> mods::ModsPayload {
    let root = runtime_root(&state, &config);
    mods::list(&root, &config)
}

#[tauri::command]
async fn sync_mods_registry(
    state: State<'_, Launcher>,
    config: Config,
) -> Reply<mods::ModsPayload> {
    let root = runtime_root(&state, &config);
    async_runtime::spawn_blocking(move || {
        reply((|| {
            mods::sync_registry(&root, &config)?;
            Ok(mods::list(&root, &config))
        })())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn check_mods_updates(
    state: State<'_, Launcher>,
    config: Config,
) -> Reply<mods::ModsPayload> {
    let root = runtime_root(&state, &config);
    async_runtime::spawn_blocking(move || reply(mods::check_updates(&root, &config)))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn install_mod(
    app: AppHandle,
    state: State<'_, Launcher>,
    config: Config,
    id: String,
) -> Reply<mods::ModsPayload> {
    let root = runtime_root(&state, &config);
    async_runtime::spawn_blocking(move || reply(mods::install(&app, &root, &config, &id)))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
fn toggle_curated_mod(
    state: State<'_, Launcher>,
    config: Config,
    id: String,
    enable: bool,
) -> Reply<mods::ModsPayload> {
    let root = runtime_root(&state, &config);
    reply(mods::toggle_curated(&root, &config, &id, enable))
}

#[tauri::command]
fn toggle_local_mod(
    state: State<'_, Launcher>,
    config: Config,
    filename: String,
    enable: bool,
) -> Reply<mods::ModsPayload> {
    let root = runtime_root(&state, &config);
    reply(mods::toggle_local_file(&root, &config, &filename, enable))
}

#[tauri::command]
fn uninstall_mod(
    state: State<'_, Launcher>,
    config: Config,
    id: String,
) -> Reply<mods::ModsPayload> {
    let root = runtime_root(&state, &config);
    reply(mods::uninstall_curated(&root, &config, &id))
}

#[tauri::command]
fn launch_coop(state: State<'_, Launcher>, config: Config) -> Reply<()> {
    reply(ensure_play_ready(&state.base, &config))?;
    let root = runtime_root(&state, &config);
    reply(mods::launch_coop(&root, &config))
}

#[tauri::command]
fn load_mod_config(state: State<'_, Launcher>, config: Config, id: String) -> Reply<mods::ModConfigPayload> {
    let root = runtime_root(&state, &config);
    reply(mods::load_mod_config(&root, &id))
}

#[tauri::command]
fn save_mod_config(
    state: State<'_, Launcher>,
    config: Config,
    id: String,
    entries: Vec<mods::ModConfigEntry>,
) -> Reply<mods::ModConfigPayload> {
    let root = runtime_root(&state, &config);
    reply(mods::save_mod_config(&root, &id, entries))
}

#[tauri::command]
fn list_save_slots(state: State<'_, Launcher>, data_dir: PathBuf) -> saves::SaveSlotsPayload {
    saves::list_slots(&state.base, &data_dir)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RestoreSlotReply {
    restored_configs: Vec<String>,
    payload: saves::SaveSlotsPayload,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct QuickSaveReply {
    slot_name: String,
    restored_configs: Vec<String>,
    payload: saves::SaveSlotsPayload,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ImportZipReply {
    files: u64,
    restored_configs: Vec<String>,
    payload: saves::SaveSlotsPayload,
}

#[tauri::command]
fn backup_save_slot(
    state: State<'_, Launcher>,
    config: Config,
    name: String,
) -> Reply<saves::SaveSlotsPayload> {
    let _settings = state.settings_io.lock().unwrap();
    reply((|| {
        ensure!(
            !state.runner.busy(),
            "Close the game before backing up active saves."
        );
        saves::backup_slot(&state.base, &config, &name)
    })())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TogglePinReply {
    pinned: bool,
    payload: saves::SaveSlotsPayload,
}

#[tauri::command]
fn toggle_pin_save_slot(
    state: State<'_, Launcher>,
    data_dir: PathBuf,
    name: String,
) -> Reply<TogglePinReply> {
    let _settings = state.settings_io.lock().unwrap();
    reply((|| {
        let (pinned, payload) = saves::toggle_pin_slot(&state.base, &data_dir, &name)?;
        Ok(TogglePinReply { pinned, payload })
    })())
}

#[tauri::command]
fn rename_save_slot(
    state: State<'_, Launcher>,
    data_dir: PathBuf,
    old_name: String,
    new_name: String,
) -> Reply<saves::SaveSlotsPayload> {
    let _settings = state.settings_io.lock().unwrap();
    reply(saves::rename_slot(&state.base, &data_dir, &old_name, &new_name))
}

#[tauri::command]
fn restore_save_slot(
    state: State<'_, Launcher>,
    config: Config,
    name: String,
    restore_config: bool,
) -> Reply<RestoreSlotReply> {
    let _settings = state.settings_io.lock().unwrap();
    reply((|| {
        ensure!(
            !state.runner.busy(),
            "Close the game before restoring a save slot."
        );
        let (restored_configs, payload) =
            saves::restore_slot(&state.base, &config, &name, restore_config)?;
        Ok(RestoreSlotReply {
            restored_configs,
            payload,
        })
    })())
}

#[tauri::command]
fn delete_save_slot(
    state: State<'_, Launcher>,
    data_dir: PathBuf,
    name: String,
) -> Reply<saves::SaveSlotsPayload> {
    let _settings = state.settings_io.lock().unwrap();
    reply(saves::delete_slot(&state.base, &data_dir, &name))
}

#[tauri::command]
fn quick_checkpoint_save(
    state: State<'_, Launcher>,
    config: Config,
) -> Reply<QuickSaveReply> {
    let _settings = state.settings_io.lock().unwrap();
    reply((|| {
        ensure!(
            !state.runner.busy(),
            "Close the game before creating a save checkpoint."
        );
        let (slot_name, payload) = saves::quick_checkpoint(&state.base, &config)?;
        Ok(QuickSaveReply {
            slot_name,
            restored_configs: Vec::new(),
            payload,
        })
    })())
}

#[tauri::command]
fn reset_active_save(state: State<'_, Launcher>, config: Config) -> Reply<QuickSaveReply> {
    let _settings = state.settings_io.lock().unwrap();
    reply((|| {
        ensure!(
            !state.runner.busy(),
            "Feche o jogo antes de zerar o save ativo."
        );
        let (backup_name, payload) = saves::reset_active_save(&state.base, &config)?;
        Ok(QuickSaveReply {
            slot_name: backup_name.unwrap_or_default(),
            restored_configs: Vec::new(),
            payload,
        })
    })())
}

#[tauri::command]
fn restore_latest_checkpoint(
    state: State<'_, Launcher>,
    config: Config,
    restore_config: bool,
) -> Reply<QuickSaveReply> {
    let _settings = state.settings_io.lock().unwrap();
    reply((|| {
        ensure!(
            !state.runner.busy(),
            "Close the game before restoring a checkpoint."
        );
        let (slot_name, restored_configs, payload) =
            saves::restore_latest_checkpoint(&state.base, &config, restore_config)?;
        Ok(QuickSaveReply {
            slot_name,
            restored_configs,
            payload,
        })
    })())
}

#[tauri::command]
fn export_save_zip(
    state: State<'_, Launcher>,
    config: Config,
    slot_name: Option<String>,
    out_zip: PathBuf,
) -> Reply<saves::ExportZipReply> {
    let _settings = state.settings_io.lock().unwrap();
    reply((|| {
        if slot_name.is_none() {
            ensure!(
                !state.runner.busy(),
                "Close the game before exporting the active save folder."
            );
        }
        saves::export_save_zip(&state.base, &config, slot_name.as_deref(), &out_zip)
    })())
}

#[tauri::command]
fn inspect_save_zip(zip_path: PathBuf) -> Reply<saves::SaveZipInfo> {
    reply(saves::inspect_save_zip(&zip_path))
}

#[tauri::command]
fn import_save_zip(
    state: State<'_, Launcher>,
    config: Config,
    zip_path: PathBuf,
    restore_config: bool,
) -> Reply<ImportZipReply> {
    let _settings = state.settings_io.lock().unwrap();
    reply((|| {
        ensure!(
            !state.runner.busy(),
            "Close the game before importing a save archive."
        );
        let (files, restored_configs, payload) =
            saves::import_save_zip(&state.base, &config, &zip_path, restore_config)?;
        Ok(ImportZipReply {
            files,
            restored_configs,
            payload,
        })
    })())
}

#[tauri::command]
fn export_settings_bundle(
    state: State<'_, Launcher>,
    config: Config,
    out_zip: PathBuf,
) -> Reply<Vec<String>> {
    let _settings = state.settings_io.lock().unwrap();
    reply(saves::export_settings_bundle(&state.base, &config, &out_zip))
}

#[tauri::command]
fn import_settings_bundle(
    state: State<'_, Launcher>,
    config: Config,
    input_path: PathBuf,
) -> Reply<Vec<String>> {
    let _settings = state.settings_io.lock().unwrap();
    reply(saves::import_settings_bundle(&state.base, &config, &input_path))
}

/// Fixed system links the launcher may open.
const FIXED_LINKS: &[(&str, &str)] = &[
    ("fluxer", config::DEFAULT_FLUXER_URL),
    ("git", config::DEFAULT_GIT_URL),
    ("nvidia-driver", "https://www.nvidia.com/en-us/geforce/drivers/"),
];

fn runtime_root(state: &Launcher, config: &Config) -> PathBuf {
    process::runtime_dir(&config.paths.larp_exe).unwrap_or_else(|_| state.base.clone())
}

#[tauri::command]
async fn pc_checks(
    state: State<'_, Launcher>,
    config: Config,
    console: String,
    texture: String,
) -> Reply<Vec<pcsetup::Check>> {
    let root = runtime_root(&state, &config);
    async_runtime::spawn_blocking(move || pcsetup::run_checks(&config, &root, &console, &texture))
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
async fn pc_fix(state: State<'_, Launcher>, config: Config, id: String) -> Reply<String> {
    let root = runtime_root(&state, &config);
    let result = async_runtime::spawn_blocking(move || pcsetup::apply(&id, &config, &root))
        .await
        .map_err(|error| error.to_string())?;
    reply(result)
}

#[tauri::command]
fn find_saves(data_dir: PathBuf, extra: Option<PathBuf>) -> Vec<pcsetup::SaveSource> {
    pcsetup::find_saves(&data_dir, extra.as_deref())
}

#[tauri::command]
fn import_saves(state: State<'_, Launcher>, config: Config, source: PathBuf) -> Reply<String> {
    let _settings = state.settings_io.lock().unwrap();
    let had_active = !config.paths.data_dir.as_os_str().is_empty()
        && crate::config::title_data_dir(&config.paths.data_dir)
            .join("saves")
            .is_dir();
    if had_active {
        saves::write_safety_backup(&state.base, &config, "_auto_backup_before_import");
    }
    reply(pcsetup::import_saves(&source, &config.paths.data_dir))
}

fn spawn_explorer(target: &std::ffi::OsStr) -> Result<()> {
    let explorer = std::env::var_os("WINDIR")
        .map(PathBuf::from)
        .context("The Windows folder could not be located")?
        .join("explorer.exe");
    process::command(explorer)
        .arg(target)
        .spawn()
        .context("Opening in Windows")?;
    Ok(())
}

fn spawn_explorer_select(path: &Path) -> Result<()> {
    let explorer = std::env::var_os("WINDIR")
        .map(PathBuf::from)
        .context("The Windows folder could not be located")?
        .join("explorer.exe");
    let clean = path.to_string_lossy();
    let clean = clean.strip_prefix(r"\\?\").unwrap_or(&clean);
    let mut cmd = process::command(explorer);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.raw_arg(format!("/select,\"{clean}\""));
    }
    #[cfg(not(windows))]
    {
        cmd.arg(format!("/select,{clean}"));
    }
    cmd.spawn()
        .context("Highlighting file in Windows Explorer")?;
    Ok(())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RestoredConfig {
    config: Config,
    settings: Values,
    info: config::ConfigSnapshotInfo,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LoadedCustomProfile {
    config: Config,
    settings: Values,
    profile: config::CustomProfileInfo,
    report: config::ProfileImportReport,
}

#[tauri::command]
fn list_custom_profiles(state: State<'_, Launcher>) -> Vec<Option<config::CustomProfileInfo>> {
    config::list_custom_profiles(&state.base)
}

#[tauri::command]
fn save_custom_profile(
    state: State<'_, Launcher>,
    slot: u8,
    name: String,
    config: Config,
    settings: Values,
) -> Reply<Vec<Option<config::CustomProfileInfo>>> {
    let _lock = state.settings_io.lock().unwrap();
    reply(config::save_custom_profile(
        &state.base,
        slot,
        &name,
        &config.launch,
        &settings,
    ))
}

#[tauri::command]
fn load_custom_profile(
    state: State<'_, Launcher>,
    slot: u8,
    mut config: Config,
) -> Reply<LoadedCustomProfile> {
    let _lock = state.settings_io.lock().unwrap();
    reply((|| {
        let raw_prof = config::load_custom_profile(&state.base, slot)?;
        let hw = hardware::detect();
        let (prof, report) = config::sanitize_loaded_profile(&raw_prof, Some(&hw));
        let info = prof.info();
        let keep_first_boot = config.launch.first_boot_done;
        let keep_ui_mode = config.launch.ui_mode.clone();
        let keep_lang = config.launch.language.clone();
        let keep_logs = config.launch.keep_gameplay_logs;
        config.launch = prof.launch;
        config.launch.first_boot_done = keep_first_boot;
        config.launch.keep_gameplay_logs = keep_logs;
        if config.launch.ui_mode.is_empty() {
            config.launch.ui_mode = keep_ui_mode;
        }
        if config.launch.language.is_empty() {
            config.launch.language = keep_lang;
        }
        config.save(&state.base)?;
        let dir = config::data_dir(&config.paths.data_dir)?;
        let reset = settings::reset_to_defaults(&dir)?;
        let mut merged = reset;
        if !prof.settings.is_empty() {
            merged = settings::save(&dir, &prof.settings)?;
        }
        Ok(LoadedCustomProfile {
            config,
            settings: merged,
            profile: info,
            report,
        })
    })())
}

#[tauri::command]
fn delete_custom_profile(
    state: State<'_, Launcher>,
    slot: u8,
) -> Reply<Vec<Option<config::CustomProfileInfo>>> {
    let _lock = state.settings_io.lock().unwrap();
    reply(config::delete_custom_profile(&state.base, slot))
}

#[tauri::command]
fn config_snapshot_info(state: State<'_, Launcher>) -> Option<config::ConfigSnapshotInfo> {
    config::snapshot_info(&state.base)
}

#[tauri::command]
fn save_config_snapshot(
    state: State<'_, Launcher>,
    config: Config,
    settings: Values,
    reason: Option<String>,
) -> Reply<config::ConfigSnapshotInfo> {
    reply(config::save_snapshot(
        &state.base,
        &config.launch,
        &settings,
        reason.as_deref().unwrap_or("manual"),
    ))
}

#[tauri::command]
fn restore_config_snapshot(
    state: State<'_, Launcher>,
    mut config: Config,
) -> Reply<RestoredConfig> {
    let _lock = state.settings_io.lock().unwrap();
    reply((|| {
        let snap = config::load_snapshot(&state.base)?;
        let info = snap.info();
        let keep_first_boot = config.launch.first_boot_done;
        let keep_ui_mode = config.launch.ui_mode.clone();
        let keep_lang = config.launch.language.clone();
        config.launch = snap.launch;
        config.launch.first_boot_done = keep_first_boot;
        if config.launch.ui_mode.is_empty() {
            config.launch.ui_mode = keep_ui_mode;
        }
        if config.launch.language.is_empty() {
            config.launch.language = keep_lang;
        }
        config.save(&state.base)?;
        settings::save(&config.paths.data_dir, &snap.settings)?;
        Ok(RestoredConfig {
            config,
            settings: snap.settings,
            info,
        })
    })())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct FactoryResetReply {
    config: Config,
    settings: Values,
    backup_info: config::ConfigSnapshotInfo,
}

#[tauri::command]
fn reset_factory_config(
    state: State<'_, Launcher>,
    mut config: Config,
    reset_game_settings: bool,
) -> Reply<FactoryResetReply> {
    let _lock = state.settings_io.lock().unwrap();
    reply((|| {
        let current_settings = config::data_dir(&config.paths.data_dir)
            .and_then(|dir| settings::load(&dir))
            .unwrap_or_default();
        let backup_info = config::save_snapshot(
            &state.base,
            &config.launch,
            &current_settings,
            "auto-pre-factory-reset",
        )?;

        let hw = hardware::detect();
        config.launch = config::factory_reset_launch(&config.launch, &hw);
        config.theme = config::Theme::default();
        config.save(&state.base)?;

        let next_settings = if reset_game_settings {
            let dir = config::data_dir(&config.paths.data_dir)?;
            settings::reset_to_defaults(&dir)?
        } else {
            current_settings
        };

        Ok(FactoryResetReply {
            config,
            settings: next_settings,
            backup_info,
        })
    })())
}

#[tauri::command]
fn benchmark_status(
    state: State<'_, Launcher>,
    config: Config,
    settings: Values,
) -> benchmark::BenchmarkStatus {
    let root = runtime_root(&state, &config);
    benchmark::status(&root, &config, &settings)
}

#[tauri::command]
fn build_ai_prompt(
    state: State<'_, Launcher>,
    config: Config,
    settings: Values,
    lang: Option<String>,
) -> String {
    let root = runtime_root(&state, &config);
    let l = lang.as_deref().unwrap_or(&config.launch.language);
    benchmark::build_ai_diagnostic_prompt(&root, &config, &settings, l)
}

#[tauri::command]
fn start_benchmark_capture(
    state: State<'_, Launcher>,
    config: Config,
    duration_secs: Option<u32>,
) -> Reply<PathBuf> {
    let root = runtime_root(&state, &config);
    reply(benchmark::start_timed_capture(&root, duration_secs.unwrap_or(65)))
}

#[tauri::command]
fn open_benchmarks_folder(state: State<'_, Launcher>, config: Config) -> Reply<()> {
    let root = runtime_root(&state, &config);
    let dir = benchmark::benchmarks_dir(&root);
    reply((|| {
        fs::create_dir_all(&dir)?;
        spawn_explorer(dir.as_os_str())
    })())
}

#[tauri::command]
fn open_profiles_dir(state: State<'_, Launcher>) -> Reply<()> {
    let dir = config::custom_profiles_dir(&state.base);
    reply((|| {
        fs::create_dir_all(&dir)?;
        spawn_explorer(dir.as_os_str())
    })())
}

#[tauri::command]
fn export_custom_profile_json(
    state: State<'_, Launcher>,
    slot: u8,
    dst_path: PathBuf,
) -> Reply<PathBuf> {
    reply(config::export_custom_profile_json(&state.base, slot, &dst_path))
}

#[tauri::command]
fn export_custom_profile_code(state: State<'_, Launcher>, slot: u8) -> Reply<String> {
    reply(config::export_custom_profile_code(&state.base, slot))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CommittedImportProfile {
    saved_slot: Option<u8>,
    custom_profiles: Vec<Option<config::CustomProfileInfo>>,
    applied: bool,
    config: Option<Config>,
    settings: Option<std::collections::BTreeMap<String, String>>,
    snapshot: Option<config::ConfigSnapshotInfo>,
}

#[tauri::command]
fn preview_custom_profile_json(
    state: State<'_, Launcher>,
    src_path: PathBuf,
    target_slot: Option<u8>,
) -> Reply<config::ProfileImportPreview> {
    let hw = hardware::detect();
    reply(config::preview_custom_profile_json(
        &state.base,
        &src_path,
        target_slot,
        Some(&hw),
    ))
}

#[tauri::command]
fn preview_custom_profile_code(
    state: State<'_, Launcher>,
    code: String,
    target_slot: Option<u8>,
) -> Reply<config::ProfileImportPreview> {
    let hw = hardware::detect();
    reply(config::preview_custom_profile_code(
        &state.base,
        &code,
        target_slot,
        Some(&hw),
    ))
}

#[tauri::command]
fn commit_imported_profile(
    state: State<'_, Launcher>,
    name: String,
    launch: config::LaunchOptions,
    settings_map: std::collections::BTreeMap<String, String>,
    target_slot: Option<u8>,
    apply_now: bool,
    mut config: Config,
) -> Reply<CommittedImportProfile> {
    let _lock = state.settings_io.lock().unwrap();
    reply((|| {
        let hw = hardware::detect();
        let raw_prof = config::CustomProfile {
            slot: target_slot.unwrap_or(1),
            name: name.clone(),
            saved_at: 0,
            app_version: Some(env!("CARGO_PKG_VERSION").to_owned()),
            launch,
            settings: settings_map,
        };
        let (clean, _) = config::sanitize_loaded_profile(&raw_prof, Some(&hw));

        let custom_profiles = if let Some(slot) = target_slot {
            config::save_custom_profile(&state.base, slot, &clean.name, &clean.launch, &clean.settings)?
        } else {
            config::list_custom_profiles(&state.base)
        };

        let should_apply = apply_now || target_slot.is_none();
        if !should_apply {
            return Ok(CommittedImportProfile {
                saved_slot: target_slot,
                custom_profiles,
                applied: false,
                config: None,
                settings: None,
                snapshot: config::snapshot_info(&state.base),
            });
        }

        // Save automatic safety snapshot of the user's previous active config before applying!
        let dir = config::data_dir(&config.paths.data_dir)?;
        let prev_settings = settings::load(&dir).unwrap_or_default();
        let snap_reason = format!("Before importing \"{}\"", clean.name);
        let _ = config::save_snapshot(
            &state.base,
            &config.launch,
            &prev_settings,
            &snap_reason,
        );

        let keep_first_boot = config.launch.first_boot_done;
        let keep_ui_mode = config.launch.ui_mode.clone();
        let keep_lang = config.launch.language.clone();
        let keep_logs = config.launch.keep_gameplay_logs;
        config.launch = clean.launch;
        config.launch.first_boot_done = keep_first_boot;
        config.launch.keep_gameplay_logs = keep_logs;
        if config.launch.ui_mode.is_empty() {
            config.launch.ui_mode = keep_ui_mode;
        }
        if config.launch.language.is_empty() {
            config.launch.language = keep_lang;
        }
        config.save(&state.base)?;
        let reset = settings::reset_to_defaults(&dir)?;
        let mut merged = reset;
        if !clean.settings.is_empty() {
            merged = settings::save(&dir, &clean.settings)?;
        }
        Ok(CommittedImportProfile {
            saved_slot: target_slot,
            custom_profiles,
            applied: true,
            config: Some(config),
            settings: Some(merged),
            snapshot: config::snapshot_info(&state.base),
        })
    })())
}

#[tauri::command]
fn import_custom_profile_json(
    state: State<'_, Launcher>,
    src_path: PathBuf,
    target_slot: Option<u8>,
) -> Reply<(config::ProfileImportReport, Vec<Option<config::CustomProfileInfo>>)> {
    let hw = hardware::detect();
    reply(config::import_custom_profile_json(
        &state.base,
        &src_path,
        target_slot,
        Some(&hw),
    ))
}

#[tauri::command]
fn import_custom_profile_code(
    state: State<'_, Launcher>,
    code: String,
    target_slot: Option<u8>,
) -> Reply<(config::ProfileImportReport, Vec<Option<config::CustomProfileInfo>>)> {
    let hw = hardware::detect();
    reply(config::import_custom_profile_code(
        &state.base,
        &code,
        target_slot,
        Some(&hw),
    ))
}

#[tauri::command]
fn disable_root_proxy_mods(
    state: State<'_, Launcher>,
    config: Config,
) -> Reply<mods::ModsPayload> {
    reply(mods::disable_root_proxy_mods(&state.base, &config))
}

#[tauri::command]
fn fetch_mod_release_notes(
    state: State<'_, Launcher>,
    config: Config,
    id: String,
) -> Reply<mods::ModReleaseNotes> {
    reply(mods::fetch_mod_release_notes(&state.base, &config, &id))
}

#[tauri::command]
async fn inspect_git_mod(repo_url: String) -> Reply<mods::InspectedGitMod> {
    async_runtime::spawn_blocking(move || reply(mods::inspect_git_mod(&repo_url)))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn install_custom_mod(
    app: AppHandle,
    state: State<'_, Launcher>,
    config: Config,
    repo_url: String,
    asset_name: Option<String>,
    custom_name: Option<String>,
) -> Reply<mods::ModsPayload> {
    let base = state.base.clone();
    async_runtime::spawn_blocking(move || {
        reply(mods::install_custom_mod(
            &app,
            &base,
            &config,
            &repo_url,
            asset_name.as_deref(),
            custom_name.as_deref(),
        ))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn toggle_custom_mod(
    state: State<'_, Launcher>,
    config: Config,
    id: String,
    enable: bool,
) -> Reply<mods::ModsPayload> {
    reply(mods::toggle_custom_mod(&state.base, &config, &id, enable))
}

#[tauri::command]
fn uninstall_custom_mod(
    state: State<'_, Launcher>,
    config: Config,
    id: String,
) -> Reply<mods::ModsPayload> {
    reply(mods::uninstall_custom_mod(&state.base, &config, &id))
}

#[tauri::command]
fn open_custom_mod_dir(state: State<'_, Launcher>, id: String) -> Reply<()> {
    reply((|| {
        let dir = mods::custom_mod_dir(&state.base, &id).context("Pasta do mod não encontrada")?;
        fs::create_dir_all(&dir)?;
        spawn_explorer(dir.as_os_str())
    })())
}

#[tauri::command]
fn open_link(name: String) -> Reply<()> {
    reply((|| {
        let url = FIXED_LINKS
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, url)| *url)
            .context("Unknown link")?;
        spawn_explorer(std::ffi::OsStr::new(url))
    })())
}

#[tauri::command]
fn open_custom_url(url: String) -> Reply<()> {
    reply((|| {
        let clean = url.trim();
        ensure!(
            clean.starts_with("https://") || clean.starts_with("http://"),
            "Apenas URLs http:// ou https:// são permitidas."
        );
        ensure!(!clean.contains([' ', '\n', '\r', '"', '\'']), "URL inválida.");
        spawn_explorer(std::ffi::OsStr::new(clean))
    })())
}

#[tauri::command]
fn open_logs(state: State<'_, Launcher>) -> Reply<()> {
    reply((|| {
        let logs = state.base.join("logs");
        fs::create_dir_all(&logs).context("Creating the logs folder")?;
        spawn_explorer(logs.as_os_str())
    })())
}

#[tauri::command]
fn open_folder(path: PathBuf) -> Reply<()> {
    reply((|| {
        fs::create_dir_all(&path).with_context(|| format!("Creating {}", path.display()))?;
        spawn_explorer(path.as_os_str())
    })())
}

/// The build's identity (`build.rs`), kept in the executable as `REMONO-BUILD-ID:<id>;`.
#[used]
static BUILD_ID: &str = concat!("REMONO-BUILD-ID:", env!("REMONO_BUILD_ID"), ";");

fn main() {
    std::hint::black_box(BUILD_ID);
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            updater::cleanup_old_launcher();
            let exe_dir = std::env::current_exe()
                .ok()
                .and_then(|exe| exe.parent().map(Path::to_owned));
            let portable = exe_dir.filter(|dir| {
                dir.join("reMono.exe").is_file()
                    || dir.join("engines").join("modern").join("reMono-modern.exe").is_file()
                    || dir.join("engines").join("legacy").join("reMono.exe").is_file()
                    || dir.join("larp.exe").is_file()
                    || dir.join("game-dir.txt").is_file()
                    || dir.join("launcher-config.json").is_file()
            });
            let base = if let Some(dir) = portable {
                dir
            } else {
                app.path().app_config_dir()?
            };
            let webview_data = base.join("webview");
            fs::create_dir_all(&webview_data)?;
            // Pre-compute config, hardware, settings.ini and quick shader cache in parallel while WebView2 boots.
            let prewarm_base = base.clone();
            let prewarm_handle = std::thread::Builder::new()
                .name("remono-prewarm".into())
                .spawn(move || build_prewarmed(&prewarm_base))
                .ok();
            app.manage(Launcher {
                base,
                operations: Arc::default(),
                settings_io: Arc::default(),
                runner: process::Runner::default(),
                shader_compiler: shaders::ShaderCompiler::default(),
                discord_rpc: discord_rpc::DiscordRpc::default(),
                prewarmed: Arc::new(Mutex::new(prewarm_handle)),
            });
            let window = &app.config().app.windows[0];
            tauri::WebviewWindowBuilder::from_config(app, window)?
                .data_directory(webview_data)
                .build()?;
            Ok(())
        })
        .on_window_event(|window, event| {
            if matches!(event, WindowEvent::CloseRequested { .. }) {
                let st = window.state::<Launcher>();
                let _ = st.runner.stop();
                let _ = st.shader_compiler.stop();
                st.discord_rpc.clear();
            }
        })
        .invoke_handler(tauri::generate_handler![
            bootstrap,
            engine_inventory,
            hardware_info,
            check_path,
            save_config,
            load_settings,
            settings_mtime,
            save_settings,
            load_bindings,
            save_bindings,
            reset_bindings,
            start_process,
            stop_process,
            shader_cache_status,
            shader_cache_quick,
            start_shader_compile,
            stop_shader_compile,
            verify_shader_cache,
            repair_shader_cache,
            reset_shader_progress,
            shader_phases_info,
            zip_logs,
            runtime_status,
            auto_detect_game_dir,
            install_runtimes,
            install_runtime_list,
            cancel_runtime_download,
            import_runtime,
            check_update,
            install_update,
            install_update_component,
            list_releases,
            install_release_tag,
            list_mods,
            sync_mods_registry,
            check_mods_updates,
            install_mod,
            toggle_curated_mod,
            toggle_local_mod,
            uninstall_mod,
            disable_root_proxy_mods,
            fetch_mod_release_notes,
            inspect_git_mod,
            install_custom_mod,
            toggle_custom_mod,
            uninstall_custom_mod,
            open_custom_mod_dir,
            launch_coop,
            load_mod_config,
            save_mod_config,
            list_save_slots,
            backup_save_slot,
            toggle_pin_save_slot,
            rename_save_slot,
            restore_save_slot,
            delete_save_slot,
            quick_checkpoint_save,
            reset_active_save,
            restore_latest_checkpoint,
            export_save_zip,
            inspect_save_zip,
            import_save_zip,
            export_settings_bundle,
            import_settings_bundle,
            open_logs,
            open_folder,
            open_link,
            open_custom_url,
            benchmark_status,
            build_ai_prompt,
            start_benchmark_capture,
            open_benchmarks_folder,
            config_snapshot_info,
            save_config_snapshot,
            restore_config_snapshot,
            reset_factory_config,
            list_custom_profiles,
            save_custom_profile,
            load_custom_profile,
            delete_custom_profile,
            open_profiles_dir,
            export_custom_profile_json,
            export_custom_profile_code,
            preview_custom_profile_json,
            preview_custom_profile_code,
            commit_imported_profile,
            import_custom_profile_json,
            import_custom_profile_code,
            pc_checks,
            pc_fix,
            find_saves,
            import_saves,
        ])
        .run(tauri::generate_context!())
        .expect("reMono Launcher failed to start");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn play_is_hard_blocked_when_minimum_shaders_are_missing() {
        let tmp = tempfile::tempdir().unwrap();
        let mut cfg = Config::default();
        cfg.paths.cache_dir = tmp.path().join("empty-cache");
        let err = ensure_play_ready(tmp.path(), &cfg).unwrap_err();
        assert!(
            err.to_string().contains("obrigatória"),
            "unexpected message: {err}"
        );

        // Once >= 500 translated shaders exist, the play gate opens automatically
        let sh = cfg.paths.cache_dir.join("shaders");
        fs::create_dir_all(&sh).unwrap();
        for i in 0..500 {
            fs::write(sh.join(format!("s{i:04}")), b"dxil").unwrap();
        }
        assert!(ensure_play_ready(tmp.path(), &cfg).is_ok());
    }
}
