//! Build script for `remono-pc`:
//! 1. Generates `achievement_icons.rs` (`build_pictures::write()`).
//! 2. Builds the NVNGX forwarder DLL (`remono_nvngx.dll`) from `forward/nvngx.rs`.
//! 3. Writes `usual.bin` from `LARP_REMONO_USUAL` (or empty if unset).
//! 4. Compiles the official reMono D3D11 boot splash curtain (`src/panels/boot.cpp`).
mod build_pictures;

use std::path::Path;

fn forwarder() {
    println!("cargo:rerun-if-changed=forward/nvngx.rs");
    let var = |name: &str| std::env::var_os(name).expect("cargo sets it");
    let linker = std::env::var_os("RUSTC_LINKER")
        .or_else(|| std::env::var_os("CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER"))
        .map(|path| {
            let mut arg = std::ffi::OsString::from("linker=");
            arg.push(path);
            ["-C".into(), arg]
        });
    let mut cmd = std::process::Command::new(var("RUSTC"));
    cmd.args(["--crate-type", "cdylib", "--crate-name", "remono_nvngx", "--edition", "2021"])
        .args(["-C", "opt-level=2", "-C", "panic=abort", "-C", "strip=symbols", "-C", "target-feature=+crt-static"])
        .args(["-C", "link-arg=/DEBUG:NONE"])
        .arg("--target")
        .arg(var("TARGET"))
        .arg("-o")
        .arg(Path::new(&var("OUT_DIR")).join("remono_nvngx.dll"))
        .arg("forward/nvngx.rs")
        .args(linker.into_iter().flatten());
    // Forward /winsysroot link-arg when present in CARGO_ENCODED_RUSTFLAGS (xwin MSVC sysroot).
    if let Ok(encoded) = std::env::var("CARGO_ENCODED_RUSTFLAGS") {
        let parts: Vec<&str> = encoded.split('\u{1f}').collect();
        let mut i = 0;
        while i < parts.len() {
            if parts[i] == "-C" && i + 1 < parts.len() && parts[i + 1].starts_with("link-arg=/winsysroot:") {
                cmd.arg("-C").arg(parts[i + 1]);
                i += 2;
                continue;
            }
            i += 1;
        }
    }
    let status = cmd.status().expect("rustc runs");
    assert!(status.success(), "forward/nvngx.rs did not compile");
}

fn usual() {
    println!("cargo:rerun-if-env-changed=LARP_REMONO_USUAL");
    println!("cargo:rerun-if-changed=src/render/usual_seed.bin");
    let names = match std::env::var_os("LARP_REMONO_USUAL").filter(|file| !file.is_empty()) {
        Some(file) => {
            println!("cargo:rerun-if-changed={}", Path::new(&file).display());
            std::fs::read(&file).unwrap_or_else(|e| panic!("LARP_REMONO_USUAL: {}: {e}", Path::new(&file).display()))
        }
        None => {
            let seed = Path::new("src/render/usual_seed.bin");
            if seed.is_file() {
                std::fs::read(seed).unwrap_or_else(|e| panic!("{}: {e}", seed.display()))
            } else {
                Vec::new()
            }
        }
    };
    assert!(names.len().is_multiple_of(16), "LARP_REMONO_USUAL is no list of names");
    std::fs::write(Path::new(&std::env::var_os("OUT_DIR").unwrap()).join("usual.bin"), names).expect("writing usual.bin");
}

fn boot_splash() {
    println!("cargo:rerun-if-changed=src/panels/boot.cpp");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut build = cc::Build::new();
    build
        .cpp(true)
        .std("c++17")
        .define("_DISABLE_CONSTEXPR_MUTEX_CONSTRUCTOR", None)
        .file("src/panels/boot.cpp")
        .warnings(false);
    if build.get_compiler().is_like_msvc() {
        build.flag("/EHsc");
    }
    build.compile("remono_boot_splash");
    println!("cargo:rustc-link-lib=d3d11");
    println!("cargo:rustc-link-lib=d3dcompiler");
}

fn main() {
    println!("cargo:rustc-check-cfg=cfg(remono_profile_train)");
    println!("cargo:rerun-if-env-changed=LARP_REMONO_PROFILE_TRAIN");
    if std::env::var("LARP_REMONO_PROFILE_TRAIN").as_deref() == Ok("1") {
        println!("cargo:rustc-cfg=remono_profile_train");
    }
    println!("cargo:rerun-if-changed=build.rs");
    build_pictures::write();
    forwarder();
    usual();
    boot_splash();
}
