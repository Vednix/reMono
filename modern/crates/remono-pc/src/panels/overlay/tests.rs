use super::*;

fn sample_snapshot() -> Snapshot {
    let minute: Vec<f32> = (0..1800)
        .map(|i| if i % 97 == 0 { 31.0 } else { 18.2 + (i % 7) as f32 * 0.25 })
        .collect();
    let mut numbers = Figures::of_frames(&minute);
    numbers.card = Some(92.0);
    numbers.processor = Some([54.0, 62.0]);
    numbers.shown = Some(108);
    let gb = |n: f64| (n * f64::from(1 << 30)) as u64;
    Snapshot {
        numbers,
        minute,
        picture: [2560, 1440],
        model: "Xbox Series X",
        made: Made {
            output: [2560, 1440],
            upscaler: Some(("DLSS", [1704, 960])),
            hdr: false,
            reflex: 1,
            rays: true,
            reconstruction: State::Makes,
        },
        counted: Counted {
            frames: 5400,
            draws: 4800,
            late: 0,
            pipelines: 91_607,
            pipelines_made: 12,
            pipelines_loaded: 91_595,
            pipelines_waiting: 0,
            copied_bytes: 0,
            held: [0; crate::render::slow::KINDS],
        },
        card: Some([[gb(9.8), gb(14.9)], [gb(0.6), gb(31.9)]]),
        kept: Kept { files: gb(4.2), later: gb(0.8), free: gb(0.4), drawn: gb(2.4), buffers: gb(1.5) },
        vram_target: Some(gb(13.0)),
        stream_pool: Some((gb(3.6), gb(6.1), 0)),
        private_ram: gb(8.9),
        ram_goal_mb: None,
        busiest_thread: Some(81.0),
        vendor: Some(GpuVendor::Nvidia),
        gpu_sensors: Some(sensors::GpuSensors {
            temp_c: Some(64),
            core_mhz: Some(2715),
            memory_mhz: Some(14001),
            power_w: Some(208.0),
            limit_w: Some(300.0),
            throttle: 0,
            pcie_gen: Some(4),
            pcie_max_gen: Some(4),
            pcie_width: Some(16),
            pcie_max_width: Some(16),
        }),
        cpu_live: sensors::CpuLiveSensors {
            base_mhz: Some(3400),
            effective_mhz: Some(4550),
            temp_c: Some(66),
            on_battery: false,
            power_saver: false,
        },
        sys_mem: Some(sensors::SystemMemory {
            total: gb(64.0),
            available: gb(40.0),
            commit_used: gb(28.0),
            commit_limit: gb(80.0),
        }),
        cap_fps: Some(120.0),
        fg_each: 1,
        fg_dispatch_ms: 1.2,
        gameplay_secs: 301,
        gameplay_total_avg: Some(53.2),
        submit_ms: Some(0.4),
        gpu_wait_ms: Some(0.8),
        copied_mb_per_frame: Some(12.4),
        config: settings::OverlayConfigSummary {
            ps5_pro: false,
            upscaler_mode: "Quality".into(),
            rr_on: true,
            rt_light: false,
            nr_on: false,
            nr_scale: "100%".into(),
            fg_generator: "DLSS".into(),
            texture_detail: "full".into(),
            draw_scale: "100%".into(),
            traffic_density: "100%".into(),
            crowd_density: "100%".into(),
            reflection_quality: "high".into(),
            mirror_quality: "high".into(),
            gi_quality: "high".into(),
            sun_shadow_quality: "high".into(),
            local_shadow_quality: "high".into(),
            rt_shadow_quality: "low".into(),
        },
    }
}

#[test]
fn badge_uses_console_x_or_s_never_m_and_advanced_shows_modern_engine() {
    assert_eq!(build_badge_text("Xbox Series X", "reMono-2.0.0-pgo"), "REMONO-X 2.0.0");
    assert_eq!(build_badge_text("Xbox Series S", "reMono-2.0.0-pgo"), "REMONO-S 2.0.0");
    assert!(!build_badge_text("Xbox Series X", "reMono-2.0.0").contains("-M"));
    assert!(!crate::rows::fps_line(), "F9 Off must never fall back to top-left fps_line by default");

    let snap = sample_snapshot();
    let view = snap.perf_view(ADVANCED, Instant::now());
    assert!(view.badge_text.starts_with("REMONO-X "));
    assert!(view.rows.iter().any(|r| r.label == "Stream Pool"));
    assert!(view.rows.iter().any(|r| r.label == "VRAM Target"));
    assert!(view.rows.iter().any(|r| r.label == "Made / Loaded"));
    assert!(view.rows.iter().any(|r| r.label == "GPU" && r.value.contains("MB/f")));
    assert!(view.advanced.iter().any(|r| r.value == "Modern (D3D12 Native)"));
    assert!(view.advanced.iter().any(|r| r.label == "Min / Max"));
    assert!(view.advanced.iter().any(|r| r.label == "DLSS 5 Neural"));
    assert!(view.advanced.iter().any(|r| r.label == "Texturas" || r.label == "Textures"));
    assert!(view.rows.iter().any(|r| (r.label == "Latência FG" || r.label == "FG Latency") && r.value.starts_with('+')));
    assert!(view.advanced.iter().any(|r| (r.label == "Latência FG" || r.label == "FG Latency") && r.value.contains("disp 1.2")));
}

#[test]
fn fg_extra_input_lag_scales_with_multiplier_and_frametime() {
    assert_eq!(fg_extra_input_lag_ms(33.3, 1, 1.2), None);
    let lag2 = fg_extra_input_lag_ms(33.3, 2, 1.2).unwrap();
    assert!((lag2 - (16.65 + 1.2)).abs() < 0.05, "got {lag2}");
    let lag4 = fg_extra_input_lag_ms(33.3, 4, 1.2).unwrap();
    assert!((lag4 - (24.975 + 1.2)).abs() < 0.05, "got {lag4}");
    let lag6 = fg_extra_input_lag_ms(20.0, 6, 1.2).unwrap();
    assert!((lag6 - (16.666 + 1.2)).abs() < 0.05, "got {lag6}");
}

#[test]
fn f9_cycles_through_all_six_canonical_modes() {
    assert_eq!(
        [NOTHING, MINI_LARP, MINI_STRIP, SUMMARY, FULL, ADVANCED].map(next_size),
        [MINI_LARP, MINI_STRIP, SUMMARY, FULL, ADVANCED, NOTHING]
    );
    assert_eq!([NOTHING, MINI_LARP, FULL, ADVANCED].map(shown_or_not), [FULL, NOTHING, NOTHING, NOTHING]);
    assert_eq!(
        ["0", "off", "larp", "mini", "summary", "full", "advanced"].map(size_named),
        [NOTHING, NOTHING, MINI_LARP, MINI_STRIP, SUMMARY, FULL, ADVANCED]
    );
}

#[test]
fn all_six_canonical_hud_modes_render_cleanly() {
    let snap = sample_snapshot();
    let now = Instant::now();
    let compact = perf_ui::render(&snap.perf_view(MINI_STRIP, now), 2560, 1440, 100);
    let summary = perf_ui::render(&snap.perf_view(SUMMARY, now), 2560, 1440, 100);
    let full = perf_ui::render(&snap.perf_view(FULL, now), 2560, 1440, 100);
    let adv = perf_ui::render(&snap.perf_view(ADVANCED, now), 2560, 1440, 100);
    assert!(compact.width < summary.width);
    assert!(full.height > summary.height);
    assert!(adv.width > full.width);
}
