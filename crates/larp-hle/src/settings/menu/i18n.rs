//! Extensible localization and Title-Case formatting for the reMono F10 Settings Overlay.
//!
//! Adding a new language in the future only requires adding a variant to [`Lang`]
//! and extending its match arms here — `menu_ui` stays 100% language-agnostic.

use larp_game::settings::When;
use larp_gpu::overlay::menu_ui::UiStrings;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Lang {
    En,
    PtBr,
}

impl Lang {
    pub(super) fn parse(raw: &str) -> Option<Self> {
        let s = raw.trim().to_ascii_lowercase();
        if s.is_empty() {
            return None;
        }
        if s == "pt" || s.starts_with("pt-") || s.starts_with("pt_") || s.contains("portug") {
            return Some(Self::PtBr);
        }
        if s == "en" || s.starts_with("en-") || s.starts_with("en_") || s.contains("english") {
            return Some(Self::En);
        }
        None
    }

    /// Resolves the active overlay language:
    /// 1. `LARP_LANGUAGE` (set by reMono Launcher so F10 matches the user's choice)
    /// 2. Windows UI locale (`GetUserDefaultUILanguage()`): Portuguese -> `PtBr`, everything else -> `En`.
    pub(super) fn current() -> Self {
        if let Ok(env_lang) = std::env::var("LARP_LANGUAGE")
            && let Some(parsed) = Self::parse(&env_lang)
        {
            return parsed;
        }
        #[cfg(windows)]
        {
            #[link(name = "kernel32", kind = "raw-dylib")]
            unsafe extern "system" {
                fn GetUserDefaultUILanguage() -> u16;
            }
            // Primary language ID 0x16 = LANG_PORTUGUESE.
            let lang_id = unsafe { GetUserDefaultUILanguage() };
            if (lang_id & 0x03FF) == 0x16 {
                return Self::PtBr;
            }
            return Self::En;
        }
        #[cfg(not(windows))]
        {
            for var in ["LC_ALL", "LANG"] {
                if let Ok(v) = std::env::var(var)
                    && let Some(parsed) = Self::parse(&v)
                {
                    return parsed;
                }
            }
            Self::En
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct CategoryMeta {
    pub(super) tab: &'static str,
    pub(super) title: &'static str,
    pub(super) subtitle: &'static str,
}

pub(super) fn categories(lang: Lang) -> [CategoryMeta; 9] {
    match lang {
        Lang::En => [
            CategoryMeta {
                tab: "Display",
                title: "DISPLAY",
                subtitle: "Window mode, HDR10, frame-rate cap, VSync, and HUD scale.",
            },
            CategoryMeta {
                tab: "Upscaling",
                title: "UPSCALING & FG",
                subtitle: "Upscaler, quality preset, sharpening, DLSS 5, and frame generation.",
            },
            CategoryMeta {
                tab: "Performance",
                title: "PERFORMANCE",
                subtitle: "Draw distance, crowd and traffic density, LODs, and GPU queues.",
            },
            CategoryMeta {
                tab: "Image",
                title: "IMAGE & EFFECTS",
                subtitle: "Gamma, motion blur, post-processing, lighting, reflections, and water.",
            },
            CategoryMeta {
                tab: "Ray Tracing",
                title: "RAY TRACING & SHADOWS",
                subtitle: "BVH quality, global illumination, ray-traced shadows, and cascades.",
            },
            CategoryMeta {
                tab: "Textures",
                title: "TEXTURES & WORLD",
                subtitle: "Texture detail, mip bias, streaming, geometry, foliage, and characters.",
            },
            CategoryMeta {
                tab: "Game",
                title: "CAMERA & GAME",
                subtitle: "First-person camera toggle and live horizontal FOV slider.",
            },
            CategoryMeta {
                tab: "DualSense",
                title: "DUALSENSE & DS4",
                subtitle: "Live adaptive triggers, light bar, USB haptics, and capacitive touchpad.",
            },
            CategoryMeta {
                tab: "Controls",
                title: "MOUSE & KEYBOARD",
                subtitle: "Live sensitivity, vehicle camera, native PC actions, and key rebinding.",
            },
        ],
        Lang::PtBr => [
            CategoryMeta {
                tab: "Tela",
                title: "TELA",
                subtitle: "Modo de janela, HDR10, limite de FPS, VSync e escala da HUD.",
            },
            CategoryMeta {
                tab: "Upscaling",
                title: "UPSCALING & FG",
                subtitle: "Upscaler, qualidade, nitidez, DLSS 5 e geração de quadros.",
            },
            CategoryMeta {
                tab: "Desempenho",
                title: "DESEMPENHO",
                subtitle: "Distância de renderização, multidão, trânsito, LODs e filas da GPU.",
            },
            CategoryMeta {
                tab: "Imagem",
                title: "IMAGEM & EFEITOS",
                subtitle: "Gama, motion blur, pós-processamento, iluminação, reflexos e água.",
            },
            CategoryMeta {
                tab: "Ray Tracing",
                title: "RAY TRACING & SOMBRAS",
                subtitle: "Qualidade do BVH, iluminação global, sombras RT e cascatas.",
            },
            CategoryMeta {
                tab: "Texturas",
                title: "TEXTURAS & MUNDO",
                subtitle: "Detalhes de textura, mip bias, streaming, geometria e vegetação.",
            },
            CategoryMeta {
                tab: "Câmera",
                title: "CÂMERA & JOGO",
                subtitle: "Câmera em primeira pessoa e controle deslizante de FOV ao vivo.",
            },
            CategoryMeta {
                tab: "DualSense",
                title: "DUALSENSE & DS4",
                subtitle: "Gatilhos adaptativos, barra de luz, hápticos USB e touchpad ao vivo.",
            },
            CategoryMeta {
                tab: "Controles",
                title: "MOUSE & TECLADO",
                subtitle: "Sensibilidade ao vivo, câmera de veículos, ações PC e teclas.",
            },
        ],
    }
}

pub(super) fn simple_categories(lang: Lang) -> [CategoryMeta; 4] {
    match lang {
        Lang::En => [
            CategoryMeta {
                tab: "Quick",
                title: "QUICK",
                subtitle: "Most-used graphics, upscaling, frame generation, and performance settings.",
            },
            CategoryMeta {
                tab: "Upscaling",
                title: "UPSCALING & FG",
                subtitle: "Upscaler, quality preset, Ray Reconstruction, and frame generation.",
            },
            CategoryMeta {
                tab: "Display",
                title: "DISPLAY & VISUALS",
                subtitle: "Display mode, HDR10, frame cap, lighting, reflections, and FOV.",
            },
            CategoryMeta {
                tab: "Controls & HUD",
                title: "CONTROLS & HUD",
                subtitle: "F9 HUD mode, frametime graph style, live DualSense / DS4, and mouse sensitivity.",
            },
        ],
        Lang::PtBr => [
            CategoryMeta {
                tab: "Rápido",
                title: "RÁPIDO",
                subtitle: "Ajustes mais usados de gráficos, upscaling, geração de quadros e desempenho.",
            },
            CategoryMeta {
                tab: "Upscaling",
                title: "UPSCALING & FG",
                subtitle: "Upscaler, qualidade, Ray Reconstruction e geração de quadros.",
            },
            CategoryMeta {
                tab: "Tela",
                title: "TELA & VISUAL",
                subtitle: "Modo de janela, HDR10, limite de FPS, iluminação, reflexos e FOV.",
            },
            CategoryMeta {
                tab: "Controles & HUD",
                title: "CONTROLES & HUD",
                subtitle: "Modo da HUD F9, estilo do gráfico, DualSense / DS4 ao vivo e sensibilidade.",
            },
        ],
    }
}

pub(super) fn ui_strings(lang: Lang) -> UiStrings {
    match lang {
        Lang::En => UiStrings {
            badge_instant: "INSTANT".into(),
            badge_reloads: "RELOADS".into(),
            badge_restart: "RESTART".into(),
            badge_env: "ENV".into(),
            badge_info: "INFO".into(),
            badge_listening: "LISTEN".into(),
            badge_untested: "UNTESTED".into(),
            badge_saved: "SAVED".into(),
            desc_untested_pill: "UNTESTED · VERIFY IN GAME".into(),
            reset_btn: "Reset".into(),
            restart_pending_prefix: "Restart to Apply:".into(),
            mode_simple: "Simple".into(),
            mode_advanced: "Advanced".into(),
            header_graphics: "Graphics".into(),
            dot_live: "Live".into(),
            dot_reloads: "Resets frame".into(),
            dot_restart: "Restart".into(),
            dot_env: "Env".into(),
            dot_info: "Status".into(),
        },
        Lang::PtBr => UiStrings {
            badge_instant: "AO VIVO".into(),
            badge_reloads: "RECARREGA".into(),
            badge_restart: "REINICIAR".into(),
            badge_env: "ENV".into(),
            badge_info: "INFO".into(),
            badge_listening: "TECLA...".into(),
            badge_untested: "N/TESTADO".into(),
            badge_saved: "SALVO".into(),
            desc_untested_pill: "NÃO TESTADO · TESTE EM JOGO".into(),
            reset_btn: "Padrão".into(),
            restart_pending_prefix: "Reiniciar p/ Aplicar:".into(),
            mode_simple: "Simples".into(),
            mode_advanced: "Avançado".into(),
            header_graphics: "Gráficos".into(),
            dot_live: "Ao vivo".into(),
            dot_reloads: "Reinicia quadro".into(),
            dot_restart: "Reiniciar".into(),
            dot_env: "Env".into(),
            dot_info: "Status".into(),
        },
    }
}

fn format_word(word: &str, is_first: bool) -> String {
    if word.is_empty() {
        return String::new();
    }
    // Separate leading/trailing punctuation so `(on)` or `ray-traced` capitalizes cleanly.
    let bytes = word.as_bytes();
    let mut start = 0;
    while start < bytes.len() && matches!(bytes[start], b'(' | b'[' | b'"' | b'\'') {
        start += 1;
    }
    let mut end = bytes.len();
    while end > start && matches!(bytes[end - 1], b')' | b']' | b',' | b'.' | b':' | b';' | b'"' | b'\'') {
        end -= 1;
    }
    let prefix = &word[..start];
    let core = &word[start..end];
    let suffix = &word[end..];

    if core.is_empty() {
        return word.to_owned();
    }
    if core.contains('-') && !core.starts_with('-') {
        let joined: Vec<String> = core
            .split('-')
            .enumerate()
            .map(|(i, part)| format_word(part, is_first && i == 0))
            .collect();
        return format!("{prefix}{}{suffix}", joined.join("-"));
    }
    if core.contains('/') {
        let joined: Vec<String> = core
            .split('/')
            .map(|part| format_word(part, true))
            .collect();
        return format!("{prefix}{}{suffix}", joined.join("/"));
    }

    let lower = core.to_ascii_lowercase();
    let canonical = match lower.as_str() {
        "dlss" => Some("DLSS"),
        "fsr" => Some("FSR"),
        "xess" => Some("XeSS"),
        "hdr" => Some("HDR"),
        "hdr10" => Some("HDR10"),
        "sdr" => Some("SDR"),
        "fov" => Some("FOV"),
        "fps" => Some("FPS"),
        "gpu" => Some("GPU"),
        "cpu" => Some("CPU"),
        "rt" => Some("RT"),
        "rtx" => Some("RTX"),
        "bvh" => Some("BVH"),
        "gi" => Some("GI"),
        "lod" => Some("LOD"),
        "lods" => Some("LODs"),
        "taa" => Some("TAA"),
        "vrs" => Some("VRS"),
        "msaa" => Some("MSAA"),
        "fxaa" => Some("FXAA"),
        "smaa" => Some("SMAA"),
        "ssr" => Some("SSR"),
        "ssro" => Some("SSRO"),
        "ssao" => Some("SSAO"),
        "hbao" => Some("HBAO"),
        "hd" => Some("HD"),
        "pc" => Some("PC"),
        "usb" => Some("USB"),
        "ds4" => Some("DS4"),
        "ds5" => Some("DS5"),
        "ps4" => Some("PS4"),
        "ps5" => Some("PS5"),
        "ev" => Some("EV"),
        "rcas" => Some("RCAS"),
        "cas" => Some("CAS"),
        "fg" => Some("FG"),
        "hud" => Some("HUD"),
        "ai" => Some("AI"),
        "rgb" => Some("RGB"),
        "vram" => Some("VRAM"),
        "ram" => Some("RAM"),
        "dxr" => Some("DXR"),
        "vsync" => Some("VSync"),
        "nvidia" => Some("NVIDIA"),
        "amd" => Some("AMD"),
        "intel" => Some("Intel"),
        "dualsense" => Some("DualSense"),
        "dualshock" => Some("DualShock"),
        "padhaptics" => Some("PadHaptics"),
        "playstation" => Some("PlayStation"),
        "xbox" => Some("Xbox"),
        "db" => Some("dB"),
        "ms" => Some("ms"),
        "mb" => Some("MB"),
        "gb" => Some("GB"),
        "mib" => Some("MiB"),
        "mip" => Some("Mip"),
        "y" => Some("Y"),
        "x" => Some("X"),
        "2x" => Some("2x"),
        "3x" => Some("3x"),
        "4x" => Some("4x"),
        "and" | "or" | "of" | "to" | "in" | "at" | "by" | "for" | "with" | "de" | "da" | "do" | "em" | "e" | "ou" | "p/" if !is_first => {
            return format!("{prefix}{lower}{suffix}");
        }
        _ => None,
    };
    if let Some(c) = canonical {
        return format!("{prefix}{c}{suffix}");
    }
    // Preserve numbers/dimensions like 2560x1440, 1.5s, 100%, 0.0012
    if core.bytes().next().is_some_and(|b| b.is_ascii_digit() || b == b'+' || b == b'-') {
        return format!("{prefix}{core}{suffix}");
    }
    let mut chars = core.chars();
    let Some(first) = chars.next() else {
        return word.to_owned();
    };
    let mut out = String::with_capacity(word.len());
    out.push_str(prefix);
    for ch in first.to_uppercase() {
        out.push(ch);
    }
    out.push_str(chars.as_str());
    out.push_str(suffix);
    out
}

/// Formats any option label or value string in clean, formal Title Case
/// while preserving technical acronyms (DLSS, FSR, XeSS, HDR10, RT, FOV, etc.).
pub(super) fn format_title_case(raw: &str) -> String {
    raw.split_whitespace()
        .enumerate()
        .map(|(i, w)| format_word(w, i == 0))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Formats an option value cleanly for display in the active language without
/// ever modifying the raw INI value saved to disk.
pub(super) fn format_value(raw: &str, lang: Lang) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let lower = trimmed.to_ascii_lowercase();
    if lang == Lang::PtBr {
        if let Some(rest) = lower.strip_prefix("default (").and_then(|s| s.strip_suffix(')')) {
            return format!("Padrão ({})", format_value(rest, lang));
        }
        if let Some(rest) = lower.strip_prefix("title (").and_then(|s| s.strip_suffix(')')) {
            return format!("Jogo ({})", format_value(rest, lang));
        }
        match lower.as_str() {
            "default" => return "Padrão".into(),
            "off" => return "Desligado".into(),
            "on" => return "Ligado".into(),
            "auto" => return "Auto".into(),
            "auto (1.5s)" => return "Auto (1.5s)".into(),
            "low" => return "Baixo".into(),
            "medium" => return "Médio".into(),
            "high" => return "Alto".into(),
            "very high" => return "Muito Alto".into(),
            "ultra" => return "Ultra".into(),
            "native" => return "Nativo".into(),
            "native, no upscale" => return "Nativo (Sem Upscale)".into(),
            "ultra quality" => return "Ultra Qualidade".into(),
            "quality" => return "Qualidade".into(),
            "balanced" => return "Equilibrado".into(),
            "performance" => return "Desempenho".into(),
            "ultra performance" => return "Ultra Desempenho".into(),
            "borderless" => return "Sem Bordas".into(),
            "windowed" => return "Janela".into(),
            "fullscreen" => return "Tela Cheia".into(),
            "full" => return "Completo".into(),
            "half" => return "Metade".into(),
            "quarter" => return "Quarto".into(),
            "none" => return "Nenhum".into(),
            "weak" => return "Fraco".into(),
            "strong" => return "Forte".into(),
            "keys" => return "Teclas PC".into(),
            _ => {}
        }
    } else {
        match lower.as_str() {
            "native, no upscale" => return "Native (No Upscale)".into(),
            _ => {}
        }
    }
    format_title_case(trimmed)
}

/// Returns the formatted display label for a `SETTINGS` option in `lang`.
pub(super) fn setting_label(key: &str, raw_label: &str, lang: Lang) -> String {
    if lang == Lang::PtBr {
        let mapped = match key {
            "display_mode" => Some("Modo de Exibição"),
            "hdr" => Some("HDR10"),
            "frame_rate" => Some("Limite de FPS"),
            "sync_interval" => Some("Sincronização Vertical (VSync)"),
            "panel_scale" => Some("Escala da HUD"),
            "scaling_mode" => Some("Modo de Escala"),
            "upscaler" => Some("Upscaler"),
            "upscaler_mode" => Some("Qualidade do Upscaler"),
            "upscaler_sharpening" => Some("Nitidez do Upscaler"),
            "upscaler_sharpener" => Some("Filtro de Nitidez"),
            "ray_reconstruction" => Some("DLSS Ray Reconstruction"),
            "neural_rendering" => Some("DLSS 5 Neural Rendering"),
            "neural_rendering_scale" => Some("Escala do DLSS 5"),
            "neural_rendering_color_tone" => Some("Tom de Cor do DLSS 5"),
            "frame_generation" => Some("Frame Generation"),
            "frame_generator" => Some("Gerador de Quadros"),
            "reflex" => Some("NVIDIA Reflex"),
            "frame_warp" => Some("Frame Warp"),
            "sharpen_intensity" => Some("Intensidade de Nitidez"),
            "draw_scale" => Some("Distância de Renderização"),
            "crowd_density" => Some("Densidade de Multidão"),
            "traffic_density" => Some("Densidade de Trânsito"),
            "desired_fps" => Some("FPS Alvo"),
            "graphics_quality_preset" => Some("Preset de Qualidade Gráfica"),
            "lod_scale" => Some("Escala de LOD"),
            "grass_lod" => Some("LOD de Grama"),
            "gamma" => Some("Gama"),
            "motion_blur" => Some("Desfoque de Movimento"),
            "motion_blur_limit" => Some("Limite do Motion Blur"),
            "motion_blur_scale" => Some("Intensidade do Motion Blur"),
            "depth_of_field" => Some("Profundidade de Campo (DoF)"),
            "vignette" => Some("Vinheta"),
            "aim_vignette" => Some("Vinheta ao Mirar"),
            "dark_edges" => Some("Bordas Escuras"),
            "heat_haze" => Some("Distorção de Calor"),
            "lighting_quality" => Some("Qualidade de Iluminação"),
            "reflection_quality" => Some("Qualidade de Reflexos"),
            "mirror_quality" => Some("Qualidade de Espelhos"),
            "particle_quality" => Some("Qualidade de Partículas"),
            "volumetrics_quality" => Some("Qualidade de Volumétricos"),
            "water_quality" => Some("Qualidade da Água"),
            "bvh_quality" => Some("Qualidade do BVH (RT)"),
            "global_illumination_quality" => Some("Iluminação Global (RTGI)"),
            "rt_directional_shadows" => Some("Sombras Direcionais RT"),
            "rt_local_shadows" => Some("Sombras Locais RT"),
            "rt_lod_light_shadows" => Some("Sombras de Luzes LOD RT"),
            "rt_dynamic_shadows" => Some("Sombras Dinâmicas RT"),
            "directional_shadow_quality" => Some("Qualidade de Sombras Direcionais"),
            "local_shadow_quality" => Some("Qualidade de Sombras Locais"),
            "shadow_soft_shadows" => Some("Sombras Suaves"),
            "first_person" => Some("Câmera em Primeira Pessoa"),
            "first_person_fov" => Some("FOV em Primeira Pessoa"),
            _ => None,
        };
        if let Some(m) = mapped {
            return m.to_owned();
        }
    }
    format_title_case(raw_label)
}

pub(super) fn profile_subtitle(console_name: &str, lang: Lang) -> String {
    match lang {
        Lang::En => format!("Engine Settings · {console_name}"),
        Lang::PtBr => format!("Configurações da Engine · {console_name}"),
    }
}

pub(super) fn when_text(when: When, lang: Lang) -> String {
    match (when, lang) {
        (When::Now, Lang::En) => "Applies immediately.".into(),
        (When::Reset, Lang::En) => "Applies immediately (triggers a brief frame reload).".into(),
        (When::Start(why), Lang::En) => format!("Saved to settings.ini; applies on next restart ({why})."),
        (When::Now, Lang::PtBr) => "Aplica instantaneamente ao vivo.".into(),
        (When::Reset, Lang::PtBr) => "Aplica agora (recarrega brevemente o quadro).".into(),
        (When::Start(why), Lang::PtBr) => format!("Salvo em settings.ini; aplica ao reiniciar o jogo ({why})."),
    }
}

pub(super) fn fixed_by_env_desc(var: &str, text: &str, lang: Lang) -> String {
    match lang {
        Lang::En => format!("Fixed by {var}={text} in the environment; settings.ini value is overridden."),
        Lang::PtBr => format!("Fixado por {var}={text} no ambiente; o valor do settings.ini é ignorado."),
    }
}

pub(super) fn fixed_by_env_note(var: &str, lang: Lang) -> String {
    match lang {
        Lang::En => format!("Fixed by {var} in the environment: cannot be changed here."),
        Lang::PtBr => format!("Fixado por {var} no ambiente: não pode ser alterado aqui."),
    }
}

pub(super) fn this_run_text(running: &str, lang: Lang) -> String {
    match lang {
        Lang::En => format!("Active This Run: {running}."),
        Lang::PtBr => format!("Ativo Nesta Execução: {running}."),
    }
}

pub(super) fn save_error_note(lang: Lang) -> String {
    match lang {
        Lang::En => "Could not save settings.ini. Check file permissions and try again.".into(),
        Lang::PtBr => "Não foi possível salvar settings.ini. Verifique as permissões do arquivo.".into(),
    }
}

pub(super) fn no_hooks_note(lang: Lang) -> String {
    match lang {
        Lang::En => "No live hooks for this build: title settings are read-only.".into(),
        Lang::PtBr => "Sem hooks ativos nesta build: opções do jogo somente leitura.".into(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum HintDevice {
    KeyboardMouse,
    PlayStation,
    Xbox,
}

pub(super) fn hints_browse(device: HintDevice, lang: Lang) -> Vec<(String, String)> {
    match (device, lang) {
        (HintDevice::PlayStation, Lang::En) => vec![
            ("D-Pad".into(), "Move".into()),
            ("◀▶".into(), "Change".into()),
            ("L1 R1".into(), "Tab".into()),
            ("△".into(), "Simple".into()),
            ("○".into(), "Close".into()),
        ],
        (HintDevice::PlayStation, Lang::PtBr) => vec![
            ("D-Pad".into(), "Mover".into()),
            ("◀▶".into(), "Alterar".into()),
            ("L1 R1".into(), "Aba".into()),
            ("△".into(), "Simples".into()),
            ("○".into(), "Fechar".into()),
        ],
        (HintDevice::Xbox, Lang::En) => vec![
            ("D-Pad".into(), "Move".into()),
            ("◀▶".into(), "Change".into()),
            ("LB RB".into(), "Tab".into()),
            ("Y".into(), "Simple".into()),
            ("B".into(), "Close".into()),
        ],
        (HintDevice::Xbox, Lang::PtBr) => vec![
            ("D-Pad".into(), "Mover".into()),
            ("◀▶".into(), "Alterar".into()),
            ("LB RB".into(), "Aba".into()),
            ("Y".into(), "Simples".into()),
            ("B".into(), "Fechar".into()),
        ],
        (HintDevice::KeyboardMouse, Lang::En) => vec![
            ("↑↓".into(), "Move".into()),
            ("←→".into(), "Change".into()),
            ("Tab".into(), "Tab".into()),
            ("M".into(), "Simple".into()),
            ("Esc · F10".into(), "Close".into()),
        ],
        (HintDevice::KeyboardMouse, Lang::PtBr) => vec![
            ("↑↓".into(), "Mover".into()),
            ("←→".into(), "Alterar".into()),
            ("Tab".into(), "Aba".into()),
            ("M".into(), "Simples".into()),
            ("Esc · F10".into(), "Fechar".into()),
        ],
    }
}

pub(super) fn hints_simple(device: HintDevice, lang: Lang) -> Vec<(String, String)> {
    match (device, lang) {
        (HintDevice::PlayStation, Lang::En) => vec![
            ("✕".into(), "Change".into()),
            ("L1 R1".into(), "Tabs".into()),
            ("△".into(), "Adv".into()),
            ("○".into(), "Close".into()),
        ],
        (HintDevice::PlayStation, Lang::PtBr) => vec![
            ("✕".into(), "Alterar".into()),
            ("L1 R1".into(), "Abas".into()),
            ("△".into(), "Avançado".into()),
            ("○".into(), "Fechar".into()),
        ],
        (HintDevice::Xbox, Lang::En) => vec![
            ("A".into(), "Change".into()),
            ("LB RB".into(), "Tabs".into()),
            ("Y".into(), "Adv".into()),
            ("B".into(), "Close".into()),
        ],
        (HintDevice::Xbox, Lang::PtBr) => vec![
            ("A".into(), "Alterar".into()),
            ("LB RB".into(), "Abas".into()),
            ("Y".into(), "Avançado".into()),
            ("B".into(), "Fechar".into()),
        ],
        (HintDevice::KeyboardMouse, Lang::En) => vec![
            ("Enter".into(), "Change".into()),
            ("Tab".into(), "Tabs".into()),
            ("M".into(), "Adv".into()),
            ("Esc · F10".into(), "Close".into()),
        ],
        (HintDevice::KeyboardMouse, Lang::PtBr) => vec![
            ("Enter".into(), "Alterar".into()),
            ("Tab".into(), "Abas".into()),
            ("M".into(), "Avançado".into()),
            ("Esc · F10".into(), "Fechar".into()),
        ],
    }
}

pub(super) fn hints_dropdown(device: HintDevice, lang: Lang) -> Vec<(String, String)> {
    match (device, lang) {
        (HintDevice::PlayStation, Lang::En) => vec![
            ("D-Pad".into(), "Browse".into()),
            ("✕".into(), "Select".into()),
            ("○".into(), "Cancel".into()),
        ],
        (HintDevice::PlayStation, Lang::PtBr) => vec![
            ("D-Pad".into(), "Navegar".into()),
            ("✕".into(), "Selecionar".into()),
            ("○".into(), "Cancelar".into()),
        ],
        (HintDevice::Xbox, Lang::En) => vec![
            ("D-Pad".into(), "Browse".into()),
            ("A".into(), "Select".into()),
            ("B".into(), "Cancel".into()),
        ],
        (HintDevice::Xbox, Lang::PtBr) => vec![
            ("D-Pad".into(), "Navegar".into()),
            ("A".into(), "Selecionar".into()),
            ("B".into(), "Cancelar".into()),
        ],
        (HintDevice::KeyboardMouse, Lang::En) => vec![
            ("↑↓ / Wheel".into(), "Browse".into()),
            ("Click / Enter".into(), "Select".into()),
            ("Esc / Right-Click".into(), "Cancel".into()),
        ],
        (HintDevice::KeyboardMouse, Lang::PtBr) => vec![
            ("↑↓ / Scroll".into(), "Navegar".into()),
            ("Clique / Enter".into(), "Selecionar".into()),
            ("Esc / Botão Dir.".into(), "Cancelar".into()),
        ],
    }
}

pub(super) fn hints_edit(device: HintDevice, lang: Lang) -> Vec<(String, String)> {
    match (device, lang) {
        (HintDevice::PlayStation, Lang::En) => vec![
            ("◀▶".into(), "Choose".into()),
            ("✕".into(), "Apply".into()),
            ("○".into(), "Cancel".into()),
        ],
        (HintDevice::PlayStation, Lang::PtBr) => vec![
            ("◀▶".into(), "Escolher".into()),
            ("✕".into(), "Aplicar".into()),
            ("○".into(), "Cancelar".into()),
        ],
        (HintDevice::Xbox, Lang::En) => vec![
            ("◀▶".into(), "Choose".into()),
            ("A".into(), "Apply".into()),
            ("B".into(), "Cancel".into()),
        ],
        (HintDevice::Xbox, Lang::PtBr) => vec![
            ("◀▶".into(), "Escolher".into()),
            ("A".into(), "Aplicar".into()),
            ("B".into(), "Cancelar".into()),
        ],
        (HintDevice::KeyboardMouse, Lang::En) => vec![
            ("←→".into(), "Choose".into()),
            ("Enter".into(), "Apply".into()),
            ("Esc".into(), "Cancel".into()),
        ],
        (HintDevice::KeyboardMouse, Lang::PtBr) => vec![
            ("←→".into(), "Escolher".into()),
            ("Enter".into(), "Aplicar".into()),
            ("Esc".into(), "Cancelar".into()),
        ],
    }
}

pub(super) fn hints_fov(device: HintDevice, lang: Lang) -> Vec<(String, String)> {
    match (device, lang) {
        (HintDevice::PlayStation, Lang::En) => vec![
            ("◀▶".into(), "Adjust".into()),
            ("▼".into(), "Reset".into()),
            ("✕".into(), "Save".into()),
            ("○".into(), "Cancel".into()),
        ],
        (HintDevice::PlayStation, Lang::PtBr) => vec![
            ("◀▶".into(), "Ajustar".into()),
            ("▼".into(), "Padrão".into()),
            ("✕".into(), "Salvar".into()),
            ("○".into(), "Cancelar".into()),
        ],
        (HintDevice::Xbox, Lang::En) => vec![
            ("◀▶".into(), "Adjust".into()),
            ("▼".into(), "Reset".into()),
            ("A".into(), "Save".into()),
            ("B".into(), "Cancel".into()),
        ],
        (HintDevice::Xbox, Lang::PtBr) => vec![
            ("◀▶".into(), "Ajustar".into()),
            ("▼".into(), "Padrão".into()),
            ("A".into(), "Salvar".into()),
            ("B".into(), "Cancelar".into()),
        ],
        (HintDevice::KeyboardMouse, Lang::En) => vec![
            ("←→".into(), "Adjust".into()),
            ("Down".into(), "Reset".into()),
            ("Enter".into(), "Save".into()),
            ("Esc".into(), "Cancel".into()),
        ],
        (HintDevice::KeyboardMouse, Lang::PtBr) => vec![
            ("←→".into(), "Ajustar".into()),
            ("Baixo".into(), "Padrão".into()),
            ("Enter".into(), "Salvar".into()),
            ("Esc".into(), "Cancelar".into()),
        ],
    }
}

pub(super) fn hints_rebind(lang: Lang) -> Vec<(String, String)> {
    match lang {
        Lang::En => vec![
            ("Key / Mouse1-5".into(), "Bind".into()),
            ("Esc".into(), "Cancel".into()),
            ("Delete".into(), "Clear".into()),
        ],
        Lang::PtBr => vec![
            ("Tecla / Mouse1-5".into(), "Atribuir".into()),
            ("Esc".into(), "Cancelar".into()),
            ("Delete".into(), "Limpar".into()),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hints_adapt_to_keyboard_playstation_and_xbox() {
        let kbd = hints_simple(HintDevice::KeyboardMouse, Lang::PtBr);
        let ps = hints_simple(HintDevice::PlayStation, Lang::PtBr);
        let xb = hints_simple(HintDevice::Xbox, Lang::PtBr);
        assert!(kbd.iter().any(|(k, _)| k == "M"));
        assert!(ps.iter().any(|(k, _)| k == "✕") && ps.iter().any(|(k, _)| k == "△"));
        assert!(xb.iter().any(|(k, _)| k == "A") && xb.iter().any(|(k, _)| k == "Y"));
    }

    #[test]
    fn title_case_preserves_technical_acronyms() {
        assert_eq!(format_title_case("motion blur"), "Motion Blur");
        assert_eq!(format_title_case("dlss ray reconstruction"), "DLSS Ray Reconstruction");
        assert_eq!(format_title_case("first-person fov"), "First-Person FOV");
        assert_eq!(format_title_case("ray-traced local shadows"), "Ray-Traced Local Shadows");
        assert_eq!(format_title_case("default (on)"), "Default (On)");
        assert_eq!(format_title_case("2560x1440"), "2560x1440");
    }

    #[test]
    fn pt_br_values_translate_cleanly() {
        assert_eq!(format_value("default (on)", Lang::PtBr), "Padrão (Ligado)");
        assert_eq!(format_value("ultra performance", Lang::PtBr), "Ultra Desempenho");
        assert_eq!(format_value("native, no upscale", Lang::En), "Native (No Upscale)");
        assert_eq!(format_value("native, no upscale", Lang::PtBr), "Nativo (Sem Upscale)");
    }

    #[test]
    fn lang_parser_defaults_and_matches_variants() {
        assert_eq!(Lang::parse("pt-BR"), Some(Lang::PtBr));
        assert_eq!(Lang::parse("pt_BR"), Some(Lang::PtBr));
        assert_eq!(Lang::parse("en"), Some(Lang::En));
        assert_eq!(Lang::parse("en-US"), Some(Lang::En));
        assert_eq!(Lang::parse(""), None);
    }
}
