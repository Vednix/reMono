use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=REMONO_BUILD_ID");
    let bid = std::env::var("REMONO_BUILD_ID")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| format!("reMono-{}", env!("CARGO_PKG_VERSION")));
    println!("cargo:rustc-env=REMONO_EFFECTIVE_BUILD_ID={bid}");
    win_icon();
}

/// Embeds `apps/larp/icon.ico` as Win32 icon resource #1 into BOTH
/// `reMono-modern.exe` and `remono_modern.dll` so Explorer, Taskbar, Alt+Tab
/// and the open game window (`WM_SETICON`) all display the official reMono icon.
fn win_icon() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let manifest_dir = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let icon = [
        manifest_dir.join("..").join("..").join("..").join("apps").join("larp").join("icon.ico"),
        manifest_dir.join("..").join("..").join("..").join("launcher").join("src-tauri").join("icons").join("icon.ico"),
    ]
    .into_iter()
    .find(|p| p.is_file());
    let Some(icon) = icon else {
        println!("cargo:warning=reMono icon.ico not found; Win32 icon resource #1 skipped");
        return;
    };
    println!("cargo:rerun-if-changed={}", icon.display());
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
                println!("cargo:rustc-link-arg-cdylib={}", obj_path.display());
            }
            _ => {
                println!("cargo:warning=windres failed or missing; reMono icon skipped");
            }
        }
    } else if env == "msvc" {
        let res_path = out_dir.join("remono_icon.res");
        let run_rc = |tool: &PathBuf| {
            Command::new(tool)
                .arg("/nologo")
                .arg("/fo")
                .arg(&res_path)
                .arg(&rc_path)
                .status()
        };
        let mut candidates: Vec<PathBuf> = vec![PathBuf::from("rc.exe"), PathBuf::from("llvm-rc.exe")];
        if let Ok(kits) = std::fs::read_dir(r"C:\Program Files (x86)\Windows Kits\10\bin") {
            let mut found: Vec<PathBuf> = kits
                .flatten()
                .map(|v| v.path().join(r"x64\rc.exe"))
                .filter(|p| p.is_file())
                .collect();
            found.sort();
            found.reverse();
            candidates.extend(found);
        }
        let ok = candidates
            .iter()
            .any(|tool| run_rc(tool).is_ok_and(|s| s.success()));
        if ok {
            println!("cargo:rustc-link-arg-bins={}", res_path.display());
            println!("cargo:rustc-link-arg-cdylib={}", res_path.display());
        } else {
            println!("cargo:warning=rc.exe/llvm-rc.exe missing or failed; reMono icon skipped");
        }
    }
}
