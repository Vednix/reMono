//! Exports the two data symbols the D3D12 loader reads to pick the Agility
//! SDK's runtime (`src/agility.rs`), and compiles the replacement shaders.
//!
//! The replacement shaders (`shaders/replace/`, its `README.md`) are loaded
//! by the layer from `target/shader-replace/`, compiled. They are compiled
//! here so that no build of the program leaves them out or behind their
//! sources: each `<16 hex>.<stage>.hlsl` into `<16 hex>.<stage>.dxil` when
//! that is missing or older than the source or than any include (`*.hlsli`,
//! `*.h` under `shaders/`); and a `.views` or `.interface` file beside a
//! source is copied beside the output. A file that fails, or is misnamed,
//! fails the build.
//!
//! The compiler is dxc: the one `DXC` names, else on a Windows host the
//! newest of the Windows Kits, else `dxc` on the path. Flags: `-O3` (dxc's
//! default, stated), plus a separate -Od tiled-shadow variant for affected
//! Blackwell drivers. Validation is on and also writes the container's hash
//! (native D3D12 refuses a container without one outside developer mode);
//! `-Qstrip_reflect` drops the reflection part, which no runtime reads.
//!
//! The script runs again when anything under `shaders/` changes, and when
//! the output folder does: a compiled file taken out of it (to see a fault
//! go with a replacement) is put back by the next build. A build that
//! wrote into that folder is therefore followed by one more run of the
//! script, which writes nothing.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;

#[path = "build_support/shader_output.rs"]
mod shader_output;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=build_support/shader_output.rs");
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bins=/EXPORT:D3D12SDKVersion,DATA");
        println!("cargo:rustc-link-arg-bins=/EXPORT:D3D12SDKPath,DATA");
    } else if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu") {
        let out_dir = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR"));
        let def_path = out_dir.join("larp_agility.def");
        std::fs::write(&def_path, "EXPORTS\n  D3D12SDKVersion DATA\n  D3D12SDKPath DATA\n")
            .unwrap_or_else(|e| panic!("{}: {e}", def_path.display()));
        println!("cargo:rustc-link-arg-bins={}", def_path.display());
    }
    replacements();
    build_id();
    win_icon();
}

/// Embeds `apps/larp/icon.ico` as Win32 icon resource #1 so Explorer, Taskbar,
/// Alt+Tab and the open game window (`WM_SETICON`) all display the reMono icon.
fn win_icon() {
    let manifest_dir = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let icon = manifest_dir.join("icon.ico");
    println!("cargo:rerun-if-changed={}", icon.display());
    if !icon.is_file() {
        return;
    }
    let out_dir = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR"));
    let rc_path = out_dir.join("remono_icon.rc");
    let icon_escaped = icon.to_string_lossy().replace('\\', "\\\\");
    std::fs::write(&rc_path, format!("1 ICON \"{icon_escaped}\"\n"))
        .unwrap_or_else(|e| panic!("{}: {e}", rc_path.display()));
    let env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if env == "gnu" {
        let obj_path = out_dir.join("remono_icon.o");
        let status = Command::new("windres")
            .args(["-O", "coff"])
            .arg(&rc_path)
            .arg(&obj_path)
            .status();
        match status {
            Ok(s) if s.success() => {
                println!("cargo:rustc-link-arg-bins={}", obj_path.display());
            }
            _ => {
                println!("cargo:warning=windres failed or missing; reMono.exe icon skipped");
            }
        }
    } else if env == "msvc" {
        let res_path = out_dir.join("remono_icon.res");
        let run_rc = |tool: &str| {
            Command::new(tool)
                .arg("/nologo")
                .arg("/fo")
                .arg(&res_path)
                .arg(&rc_path)
                .status()
        };
        let ok = run_rc("rc.exe")
            .or_else(|_| run_rc("llvm-rc.exe"))
            .is_ok_and(|s| s.success());
        if ok {
            println!("cargo:rustc-link-arg-bins={}", res_path.display());
        } else {
            println!("cargo:warning=rc.exe/llvm-rc.exe missing or failed; reMono.exe icon skipped");
        }
    }
}

/// Embeds `REMONO_BUILD_ID` (set by `scripts/build-release.ps1` to the release
/// version and a per-build nonce; otherwise falls back to the launcher crate
/// version with `-dev`, or `dev` if unavailable) as `BUILD_ID` in `main.rs`.
/// The release script looks for that exact text in the executable it packages,
/// so it cannot ship an executable left over from an earlier build.
fn build_id() {
    println!("cargo:rerun-if-env-changed=REMONO_BUILD_ID");
    let launcher_toml = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("launcher")
        .join("src-tauri")
        .join("Cargo.toml");
    println!("cargo:rerun-if-changed={}", launcher_toml.display());
    let id = std::env::var("REMONO_BUILD_ID")
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| {
            let ver = std::fs::read_to_string(&launcher_toml)
                .ok()
                .and_then(|txt| {
                    txt.lines().find_map(|line| {
                        let rest = line.trim().strip_prefix("version")?.trim().strip_prefix('=')?.trim();
                        rest.strip_prefix('"')?.strip_suffix('"').map(str::to_owned)
                    })
                });
            match ver {
                Some(v) if !v.is_empty() => format!("reMono-{v}-dev"),
                _ => "dev".to_owned(),
            }
        });
    println!("cargo:rustc-env=REMONO_BUILD_ID={id}");
}

/// A replacement's stage names and dxc's target profiles.
const STAGES: [(&str, &str); 4] = [("compute", "cs_6_6"), ("pixel", "ps_6_6"), ("vertex", "vs_6_6"), ("mesh", "ms_6_6")];

/// The target profile of a file named `<16 hex>.<stage>` (without its
/// extension); `None` for any other name.
fn profile(name: &str) -> Option<&'static str> {
    let (hash, stage) = name.split_once('.')?;
    if hash.len() != 16 || !hash.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
        return None;
    }
    STAGES.iter().find(|(s, _)| *s == stage).map(|(_, p)| *p)
}

fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// The newest include under `dir`, by modification time (excluding `no_rt_stub.hlsli`,
/// which is only included by the `no-rt/` sidecar variants).
fn newest_include(dir: &Path, newest: &mut Option<SystemTime>) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            newest_include(&path, newest);
        } else if path.file_name().and_then(|n| n.to_str()) == Some("no_rt_stub.hlsli") {
            continue;
        } else if matches!(path.extension().and_then(|e| e.to_str()), Some("hlsli" | "h")) {
            *newest = (*newest).max(modified(&path));
        }
    }
}

fn dxc() -> PathBuf {
    if let Some(named) = std::env::var_os("DXC").filter(|d| !d.is_empty()) {
        return named.into();
    }
    #[cfg(windows)]
    {
        let kits = Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
        let mut found: Vec<PathBuf> = std::fs::read_dir(kits)
            .into_iter()
            .flatten()
            .flatten()
            .map(|version| version.path().join("x64").join("dxc.exe"))
            .filter(|exe| exe.is_file())
            .collect();
        found.sort();
        if let Some(newest) = found.pop() {
            return newest;
        }
    }
    "dxc".into()
}

/// One file compiled; written beside the output and renamed, so a reader
/// never sees half a file, and on failure the old output stays.
fn compile(
    dxc: &Path,
    from: &Path,
    to: &Path,
    profile: &str,
    opt: &str,
    includes: &[PathBuf],
    defines: &[&str],
) -> Result<(), String> {
    let part = to.with_extension("dxil.part");
    let mut cmd = Command::new(dxc);
    cmd.args(["-nologo", "-T", profile, "-E", "main", "-HV", "2021", opt, "-Qstrip_reflect"]);
    for def in defines {
        cmd.arg("-D").arg(def);
    }
    for inc in includes {
        cmd.arg("-I").arg(inc);
    }
    let run = cmd
        .arg(from)
        .arg("-Fo")
        .arg(&part)
        .output()
        .map_err(|e| format!("dxc ({}) did not start: {e}; name the compiler in DXC", dxc.display()))?;
    if !run.status.success() {
        return Err(format!("{}:\n{}", from.display(), String::from_utf8_lossy(&run.stderr)));
    }
    std::fs::rename(&part, to).map_err(|e| format!("{}: {e}", to.display()))
}

/// Rewrites an RT replacement shader's HLSL source into a plain SM 6.6 non-RT
/// miss-stub source that compiles cleanly without `RAYTRACING_TIER_1_1` or
/// `RaytracingAccelerationStructure` / RT-position UAV bindings.
fn rewrite_no_rt_hlsl(source: &str) -> String {
    let mut out = String::with_capacity(source.len() + 128);
    out.push_str("#include \"no_rt_stub.hlsli\"\n");
    for line in source.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("//") {
            out.push_str(line);
            out.push('\n');
            continue;
        }
        // Global TLAS binding: `[uniform] RaytracingAccelerationStructure <name> : register(t..., space1);`
        let rest_as = trimmed
            .strip_prefix("uniform ")
            .unwrap_or(trimmed)
            .strip_prefix("RaytracingAccelerationStructure ");
        if let Some(after_ty) = rest_as {
            if let Some((before_colon, after_colon)) = after_ty.split_once(':')
                && after_colon.contains("register(")
                && after_colon.contains("space1")
            {
                let ident = before_colon.trim();
                let indent = &line[..line.len() - trimmed.len()];
                out.push_str(&format!("{indent}static const LarpNoRtAs {ident} = {{ 0u }};\n"));
                continue;
            }
            if let Some((before_eq, after_eq)) = after_ty.split_once('=')
                && after_eq.contains("ResourceDescriptorHeap")
            {
                let ident = before_eq.trim();
                let indent = &line[..line.len() - trimmed.len()];
                out.push_str(&format!("{indent}LarpNoRtAs {ident} = {{ 0u }};\n"));
                continue;
            }
        }
        // Global RT position / instance / counter UAVs: `RWByteAddressBuffer <name> : register(u248..254, space1);`
        if let Some(after_ty) = trimmed.strip_prefix("RWByteAddressBuffer ")
            && let Some((before_colon, after_colon)) = after_ty.split_once(':')
            && after_colon.contains("space1")
            && ["u248", "u249", "u250", "u251", "u252", "u253", "u254"]
                .iter()
                .any(|reg| after_colon.contains(reg))
        {
            let ident = before_colon.trim();
            let indent = &line[..line.len() - trimmed.len()];
            out.push_str(&format!("{indent}static LarpZeroRwBab {ident};\n"));
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

/// Rewrites an RT replacement shader that declares `positions` into a native NVIDIA
/// NVAPI op98 variant reading committed triangle vertices directly from hardware BLASes
/// via `g_NvidiaExt : register(u127, space99)` without binding `rt_pool` / `rt_instances*`.
fn rewrite_nvapi_op98_hlsl(source: &str) -> Result<String, String> {
    const NVAPI_PREAMBLE: &str = "\
struct NvShaderExtnStruct
{
    uint opcode;
    uint rid;
    uint sid;
    uint4 dst1u;
    uint4 src3u;
    uint4 src4u;
    uint4 src5u;
    uint4 src0u;
    uint4 src1u;
    uint4 src2u;
    uint4 dst0u;
    uint markUavRef;
    uint numOutputsForIncCounter;
    float padding1[27];
};
RWStructuredBuffer<NvShaderExtnStruct> g_NvidiaExt : register(u127, space99);
struct NvRtTri
{
    bool ok;
    uint v0x; uint v0y; uint v0z;
    uint v1x; uint v1y; uint v1z;
    uint v2x; uint v2y; uint v2z;
};
NvRtTri nv_rt_none()
{
    NvRtTri r = (NvRtTri)0;
    return r;
}
NvRtTri nv_rt_triangle(uint ray_flags_anchor)
{
    NvRtTri r;
    r.ok = true;
    uint idx = g_NvidiaExt.IncrementCounter();
    g_NvidiaExt[idx].opcode = 98u;
    g_NvidiaExt[idx].src0u.x = ray_flags_anchor;
    r.v0x = g_NvidiaExt.IncrementCounter();
    r.v0y = g_NvidiaExt.IncrementCounter();
    r.v0z = g_NvidiaExt.IncrementCounter();
    r.v1x = g_NvidiaExt.IncrementCounter();
    r.v1y = g_NvidiaExt.IncrementCounter();
    r.v1z = g_NvidiaExt.IncrementCounter();
    r.v2x = g_NvidiaExt.IncrementCounter();
    r.v2y = g_NvidiaExt.IncrementCounter();
    r.v2z = g_NvidiaExt.IncrementCounter();
    return r;
}
";
    let mut out = String::with_capacity(source.len() + 1024);
    let mut skip_rt_triangle = false;
    let mut brace_depth: i32 = 0;
    let mut tri_vars: Vec<String> = Vec::new();
    let mut injected = false;
    let mut assign_count = 0usize;

    for line in source.lines() {
        let trimmed = line.trim();
        if skip_rt_triangle {
            for ch in trimmed.chars() {
                if ch == '{' {
                    brace_depth += 1;
                } else if ch == '}' {
                    brace_depth -= 1;
                    if brace_depth == 0 {
                        skip_rt_triangle = false;
                    }
                }
            }
            continue;
        }
        if trimmed.starts_with("//") {
            out.push_str(line);
            out.push('\n');
            continue;
        }
        if trimmed.starts_with("RWByteAddressBuffer rt_pool ") && trimmed.contains("u254") {
            out.push_str(NVAPI_PREAMBLE);
            injected = true;
            continue;
        }
        if (trimmed.starts_with("RWByteAddressBuffer rt_instances")
            && (trimmed.contains("u248") || trimmed.contains("u249")))
            || (trimmed.starts_with("RWByteAddressBuffer rt_counts ") && trimmed.contains("u252"))
            || trimmed.contains("rt_counts.InterlockedAdd")
        {
            continue;
        }
        if trimmed.starts_with("uint rt_triangle(") {
            skip_rt_triangle = true;
            brace_depth = 0;
            for ch in trimmed.chars() {
                if ch == '{' {
                    brace_depth += 1;
                } else if ch == '}' {
                    brace_depth -= 1;
                }
            }
            continue;
        }
        // `uint <var>_tri = RT_NONE;` -> `NvRtTri <var>_tri = nv_rt_none();`
        if let Some(rest) = trimmed.strip_prefix("uint ")
            && let Some((var, rhs)) = rest.split_once('=')
            && var.trim().ends_with("_tri")
            && rhs.trim() == "RT_NONE;"
        {
            let var_name = var.trim();
            if !tri_vars.iter().any(|v| v == var_name) {
                tri_vars.push(var_name.to_owned());
            }
            let indent = &line[..line.len() - line.trim_start().len()];
            out.push_str(&format!("{indent}NvRtTri {var_name} = nv_rt_none();\n"));
            continue;
        }
        // `<var>_tri = rt_triangle(rt_instances[0|1].Load(4u * rq.CommittedInstanceIndex()), ...);`
        if trimmed.contains("= rt_triangle(rt_instances")
            && let Some((lhs, _)) = trimmed.split_once('=')
        {
            let var_name = lhs.trim();
            let indent = &line[..line.len() - line.trim_start().len()];
            out.push_str(&format!("{indent}{var_name} = nv_rt_triangle(rq.RayFlags());\n"));
            assign_count += 1;
            continue;
        }
        let mut rewritten = line.to_owned();
        if rewritten.contains(" != RT_NONE") {
            for var in &tri_vars {
                let pat = format!("{var} != RT_NONE");
                if rewritten.contains(&pat) {
                    rewritten = rewritten.replace(&pat, &format!("{var}.ok"));
                }
            }
        }
        if rewritten.contains("rt_pool.Load") {
            for var in &tri_vars {
                if !rewritten.contains(var.as_str()) {
                    continue;
                }
                let reps = [
                    (
                        format!("rt_pool.Load3({var} + 24u)"),
                        format!("uint3({var}.v2x, {var}.v2y, {var}.v2z)"),
                    ),
                    (format!("rt_pool.Load({var} + 0u + 8u)"), format!("{var}.v0z")),
                    (format!("rt_pool.Load({var} + 0u + 4u)"), format!("{var}.v0y")),
                    (format!("rt_pool.Load({var} + 0u)"), format!("{var}.v0x")),
                    (format!("rt_pool.Load({var} + 4u)"), format!("{var}.v0y")),
                    (format!("rt_pool.Load({var} + 8u)"), format!("{var}.v0z")),
                    (format!("rt_pool.Load({var} + 12u + 8u)"), format!("{var}.v1z")),
                    (format!("rt_pool.Load({var} + 12u + 4u)"), format!("{var}.v1y")),
                    (format!("rt_pool.Load({var} + 12u)"), format!("{var}.v1x")),
                    (format!("rt_pool.Load({var} + 16u)"), format!("{var}.v1y")),
                    (format!("rt_pool.Load({var} + 20u)"), format!("{var}.v1z")),
                    (format!("rt_pool.Load({var} + 24u + 8u)"), format!("{var}.v2z")),
                    (format!("rt_pool.Load({var} + 24u + 4u)"), format!("{var}.v2y")),
                    (format!("rt_pool.Load({var} + 24u)"), format!("{var}.v2x")),
                    (format!("rt_pool.Load({var} + 28u)"), format!("{var}.v2y")),
                    (format!("rt_pool.Load({var} + 32u)"), format!("{var}.v2z")),
                ];
                for (from, to) in reps {
                    if rewritten.contains(&from) {
                        rewritten = rewritten.replace(&from, &to);
                    }
                }
            }
        }
        out.push_str(&rewritten);
        out.push('\n');
    }

    if !injected || assign_count == 0 {
        return Err(format!("nvapi op98 rewrite incomplete (injected={injected}, assigns={assign_count})"));
    }
    for line in out.lines() {
        let code = line.split("//").next().unwrap_or_default();
        for forbidden in ["rt_pool.Load", "rt_instances0", "rt_instances1", "uint rt_triangle(", "= rt_triangle("] {
            if code.contains(forbidden) {
                return Err(format!("nvapi op98 rewrite left residual '{forbidden}'"));
            }
        }
    }
    Ok(out)
}

/// The loader checks beside the executable and two directories above it.
/// Only the usual `target/<triple>/<profile>` layout reaches the packager's
/// shader folder that way. Stage the same files beside other Cargo builds.
fn stage_replacements(out: &Path, built: &[PathBuf], no_rt_built: &[PathBuf], nvapi_built: &[PathBuf]) {
    let cargo_out = PathBuf::from(std::env::var_os("OUT_DIR").expect("Cargo sets OUT_DIR"));
    // <profile>/build/larp-<hash>/out
    let Some(bin) = cargo_out.ancestors().nth(2)
        .filter(|p| p.ends_with("build")).and_then(Path::parent) else {
        println!("cargo:warning=Cannot locate the profile folder from {}", cargo_out.display());
        return;
    };
    if bin.ancestors().nth(2) == out.parent() {
        return;
    }
    let dir = bin.join("shader-replace");
    println!("cargo:rerun-if-changed={}", dir.display());
    let stage = |dir: &Path, files: &[PathBuf]| {
        if !shader_output::stage(dir, files).unwrap_or_else(|e| panic!("{}: {e}", dir.display())) {
            println!("cargo:warning=Leaving custom shader folder intact: {}", dir.display());
            return false;
        }
        true
    };
    if stage(&dir, built) {
        let sidecar = out.join("nvidia-od").join("191ecaed66eea3b1.compute.dxil");
        if sidecar.is_file() {
            stage(&dir.join("nvidia-od"), &[sidecar]);
        }
        let soft_sun = out.join("soft-sun").join("191ecaed66eea3b1.compute.dxil");
        if soft_sun.is_file() {
            stage(&dir.join("soft-sun"), &[soft_sun]);
        }
        if !no_rt_built.is_empty() {
            stage(&dir.join("no-rt"), no_rt_built);
        }
        if !nvapi_built.is_empty() {
            stage(&dir.join("nvapi"), nvapi_built);
        }
    }
}

// The output directory is locked across builds. Within a build every job
// owns a distinct destination (and staging file). Limit parallel DXC memory
// use even on large machines, and keep cargo -j1 serial.
fn compile_pending(
    jobs: Vec<(PathBuf, PathBuf, &str, &str, Vec<PathBuf>, Vec<&'static str>)>,
    failed: &mut Vec<String>,
) {
    if jobs.is_empty() {
        return;
    }
    let compiler = dxc();
    let workers = std::env::var("NUM_JOBS")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(1)
        .clamp(1, 4)
        .min(jobs.len());
    let queue = std::sync::Mutex::new(jobs.into_iter());
    let worker = || {
        std::iter::from_fn(|| queue.lock().unwrap().next())
            .filter_map(|(from, to, profile, opt, includes, defines)| {
                compile(&compiler, &from, &to, profile, opt, &includes, &defines).err()
            })
            .collect::<Vec<_>>()
    };
    std::thread::scope(|scope| {
        let others: Vec<_> = (1..workers).map(|_| scope.spawn(worker)).collect();
        failed.extend(worker());
        for handle in others {
            failed.extend(handle.join().unwrap());
        }
    });
    failed.sort_unstable();
}

fn replacements() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).unwrap();
    let shaders = repo.join("shaders");
    let sources = shaders.join("replace");
    let out = repo.join("target").join("shader-replace");
    println!("cargo:rerun-if-changed={}", shaders.display());
    println!("cargo:rerun-if-changed={}", out.display());
    println!("cargo:rerun-if-env-changed=DXC");
    let Ok(entries) = std::fs::read_dir(&sources) else {
        return;
    };
    let mut files: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    files.sort();
    std::fs::create_dir_all(&out).unwrap_or_else(|e| panic!("{}: {e}", out.display()));
    // Debug, release and cross-target builds share this output, even with
    // separate Cargo target directories. Serialize the freshness check and
    // publication so another build cannot rename the same DXC staging file.
    let guard = std::fs::File::options().create(true).truncate(false).read(true).write(true)
        .open(repo.join("target").join("shader-replace.lock"))
        .expect("open shader replacement build lock");
    guard.lock().expect("lock shader replacement outputs");
    let mut include = None;
    newest_include(&shaders, &mut include);
    let no_rt_stub_time = modified(&shaders.join("no_rt_stub.hlsli"));
    let no_rt_include = include.max(no_rt_stub_time);
    let no_rt_out = out.join("no-rt");
    std::fs::create_dir_all(&no_rt_out).unwrap_or_else(|e| panic!("{}: {e}", no_rt_out.display()));
    println!("cargo:rerun-if-changed={}", no_rt_out.display());
    let nvapi_out = out.join("nvapi");
    std::fs::create_dir_all(&nvapi_out).unwrap_or_else(|e| panic!("{}: {e}", nvapi_out.display()));
    println!("cargo:rerun-if-changed={}", nvapi_out.display());
    let build_rs_time = modified(Path::new(env!("CARGO_MANIFEST_DIR")).join("build.rs").as_path());
    let nvapi_include = include.max(build_rs_time);
    let cargo_out = PathBuf::from(std::env::var_os("OUT_DIR").expect("Cargo sets OUT_DIR"));
    let no_rt_src_dir = cargo_out.join("no-rt-hlsl");
    std::fs::create_dir_all(&no_rt_src_dir).unwrap_or_else(|e| panic!("{}: {e}", no_rt_src_dir.display()));
    let nvapi_src_dir = cargo_out.join("nvapi-hlsl");
    std::fs::create_dir_all(&nvapi_src_dir).unwrap_or_else(|e| panic!("{}: {e}", nvapi_src_dir.display()));
    let mut jobs = Vec::new();
    let mut failed: Vec<String> = Vec::new();
    let mut built = Vec::new();
    let mut no_rt_built = Vec::new();
    let mut nvapi_built = Vec::new();
    for path in &files {
        let (Some(name), Some(kind)) =
            (path.file_stem().and_then(|s| s.to_str()), path.extension().and_then(|e| e.to_str()))
        else {
            continue;
        };
        if !matches!(kind, "hlsl" | "views" | "interface") {
            continue;
        }
        let Some(profile) = profile(name) else {
            failed.push(format!("{}: not named <16 hex digits>.<compute|pixel|vertex|mesh>.{kind}", path.display()));
            continue;
        };
        let from = modified(path);
        let extension = if kind == "hlsl" { "dxil" } else { kind };
        let to = out.join(format!("{name}.{extension}"));
        built.push(to.clone());
        if kind != "hlsl" {
            if modified(&to) < from
                && let Err(e) = std::fs::copy(path, &to)
            {
                failed.push(format!("{}: {e}", to.display()));
            }
            continue;
        }
        let fresh = |to: &Path| modified(to).is_some_and(|made| Some(made) >= from && Some(made) >= include);
        if !fresh(&to) {
            jobs.push((path.clone(), to, profile, "-O3", Vec::new(), Vec::new()));
        }
        if name == "191ecaed66eea3b1.compute" {
            let dir = out.join("nvidia-od");
            std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
            println!("cargo:rerun-if-changed={}", dir.display());
            let od = dir.join(format!("{name}.dxil"));
            if !fresh(&od) {
                jobs.push((path.clone(), od, profile, "-Od", Vec::new(), Vec::new()));
            }
            let soft_dir = out.join("soft-sun");
            std::fs::create_dir_all(&soft_dir).unwrap_or_else(|e| panic!("{}: {e}", soft_dir.display()));
            println!("cargo:rerun-if-changed={}", soft_dir.display());
            let soft = soft_dir.join(format!("{name}.dxil"));
            if !fresh(&soft) {
                jobs.push((
                    path.clone(),
                    soft,
                    profile,
                    "-O3",
                    Vec::new(),
                    vec!["LARP_REMONO_SOFT_SUN_SHADOWS=1"],
                ));
            }
        }
        // Non-RT miss-stub sidecar for every shader that declares RT structure views,
        // and native NVAPI op98 sidecar for every RT shader whose `.views` declares `positions`.
        let views_path = sources.join(format!("{name}.views"));
        if views_path.is_file() {
            let no_rt_dxil = no_rt_out.join(format!("{name}.dxil"));
            no_rt_built.push(no_rt_dxil.clone());
            let no_rt_fresh =
                modified(&no_rt_dxil).is_some_and(|made| Some(made) >= from && Some(made) >= no_rt_include);
            if !no_rt_fresh {
                match std::fs::read_to_string(path) {
                    Ok(src) => {
                        let rewritten = rewrite_no_rt_hlsl(&src);
                        let gen_path = no_rt_src_dir.join(format!("{name}.hlsl"));
                        if let Err(e) = std::fs::write(&gen_path, rewritten) {
                            failed.push(format!("{}: {e}", gen_path.display()));
                        } else {
                            jobs.push((
                                gen_path,
                                no_rt_dxil,
                                profile,
                                "-O3",
                                vec![shaders.clone(), sources.clone()],
                                Vec::new(),
                            ));
                        }
                    }
                    Err(e) => failed.push(format!("{}: {e}", path.display())),
                }
            }
            let declares_positions = std::fs::read_to_string(&views_path).is_ok_and(|text| {
                text.lines().any(|line| {
                    let body = line.split('#').next().unwrap_or_default();
                    body.split_whitespace().any(|w| w == "positions")
                })
            });
            if declares_positions {
                let nvapi_dxil = nvapi_out.join(format!("{name}.dxil"));
                nvapi_built.push(nvapi_dxil.clone());
                let nvapi_fresh =
                    modified(&nvapi_dxil).is_some_and(|made| Some(made) >= from && Some(made) >= nvapi_include);
                if !nvapi_fresh {
                    match std::fs::read_to_string(path) {
                        Ok(src) => match rewrite_nvapi_op98_hlsl(&src) {
                            Ok(rewritten) => {
                                let gen_path = nvapi_src_dir.join(format!("{name}.hlsl"));
                                if let Err(e) = std::fs::write(&gen_path, rewritten) {
                                    failed.push(format!("{}: {e}", gen_path.display()));
                                } else {
                                    jobs.push((
                                        gen_path,
                                        nvapi_dxil,
                                        profile,
                                        "-O3",
                                        vec![shaders.clone(), sources.clone()],
                                        Vec::new(),
                                    ));
                                }
                            }
                            Err(e) => failed.push(format!("{}: {e}", path.display())),
                        },
                        Err(e) => failed.push(format!("{}: {e}", path.display())),
                    }
                }
            }
        }
    }
    compile_pending(jobs, &mut failed);
    assert!(failed.is_empty(), "replacement shaders:\n{}", failed.join("\n"));
    stage_replacements(&out, &built, &no_rt_built, &nvapi_built);
}
