//! Start-up advisories about the PC: localized PT-BR/EN top-center Neon Sunset
//! Glass notices without polluting the screen with Launcher-managed driver tips.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use windows_sys::Win32::System::SystemInformation::{GetSystemFirmwareTable, RSMB};

static LITTLE_ROOM: AtomicBool = AtomicBool::new(false);
static PROFILE: OnceLock<String> = OnceLock::new();
static CLOSED: AtomicBool = AtomicBool::new(false);
static NO_FILES: AtomicBool = AtomicBool::new(false);

pub(crate) fn driver_profile(name: String) {
    let _ = PROFILE.set(name);
}

fn little_room(profile: Option<&str>, pt: bool) -> String {
    if pt {
        let named = profile
            .map(|name| format!(" no perfil \"{}\"", name.chars().take(32).collect::<String>()))
            .unwrap_or_default();
        format!("Espaço de shaders do driver{named} está baixo. Execute como administrador uma vez.")
    } else {
        let named = profile
            .map(|name| format!(" in profile \"{}\"", name.chars().take(32).collect::<String>()))
            .unwrap_or_default();
        format!("Driver shader room{named} is small. Start the game as administrator once.")
    }
}

pub(crate) fn driver_keeps_little_room() {
    LITTLE_ROOM.store(true, Relaxed);
}

pub(crate) fn driver_profiles_closed() {
    CLOSED.store(true, Relaxed);
}

pub(crate) fn driver_keeps_no_files() {
    NO_FILES.store(true, Relaxed);
}

/// Emits localized top-center start-up advisories. Driver shader-heap notices are
/// logged cleanly and only shown on-screen if explicitly requested via
/// `LARP_REMONO_SHADER_HEAP_NOTICE=1` (avoiding redundant popups when managed by
/// the reMono Launcher).
pub(crate) fn begins() {
    if !crate::rows::advice() {
        return;
    }
    let pt = crate::panels::remono_ui::limiter::portuguese();
    let show_heap_toast = std::env::var("LARP_REMONO_SHADER_HEAP_NOTICE").is_ok_and(|v| v.trim() == "1");
    let head_driver = if pt { "DRIVER" } else { "DRIVER" };
    if LITTLE_ROOM.load(Relaxed) {
        let msg = little_room(PROFILE.get().map(String::as_str), pt);
        if show_heap_toast {
            crate::panels::notice(head_driver, msg);
        } else {
            tracing::info!("advice: driver shader heap small (suppressed from HUD; Launcher-managed): {msg}");
        }
    }
    if CLOSED.load(Relaxed) {
        let msg = if pt {
            "Perfis do driver só podem ser lidos como administrador."
        } else {
            "Driver profiles require administrator privileges to read shader room."
        };
        if show_heap_toast {
            crate::panels::notice(head_driver, msg);
        } else {
            tracing::info!("advice: {msg}");
        }
    }
    if NO_FILES.load(Relaxed) {
        crate::panels::notice(
            head_driver,
            if pt {
                "Cache de shaders do driver está desativado. Ative 'Tamanho do Cache de Shaders: Padrão do Driver'."
            } else {
                "Driver shader cache is disabled. Set Shader Cache Size to Driver Default."
            },
        );
    }
    if let Some((runs, made_for)) = slow_memory() {
        crate::panels::notice(
            if pt { "MEMÓRIA" } else { "MEMORY" },
            if pt {
                format!("RAM rodando a {runs} MT/s (nominal {made_for} MT/s): XMP/EXPO desativado na BIOS.")
            } else {
                format!("RAM running at {runs} MT/s (rated {made_for} MT/s): XMP/EXPO is off in BIOS.")
            },
        );
    }
}

pub(crate) fn slow_memory() -> Option<(u16, u16)> {
    static SAID: OnceLock<Option<(u16, u16)>> = OnceLock::new();
    *SAID.get_or_init(|| {
        let size = unsafe { GetSystemFirmwareTable(RSMB, 0, std::ptr::null_mut(), 0) } as usize;
        let mut table = vec![0; size.min(4 << 20)];
        let size = unsafe { GetSystemFirmwareTable(RSMB, 0, table.as_mut_ptr(), table.len() as u32) } as usize;
        slower(table.get(8..size.min(table.len()))?)
    })
}

fn slower(table: &[u8]) -> Option<(u16, u16)> {
    const STICK: u8 = 17;
    let (mut rest, mut slowest) = (table, None::<(u16, u16)>);
    while let [kind, len, ..] = *rest {
        let len = usize::from(len);
        if len < 4 || len > rest.len() {
            break;
        }
        let word = |at: usize| u16::from_le_bytes([rest[at], rest[at + 1]]);
        if kind == STICK && len >= 0x22 {
            let (size, made_for, runs) = (word(0x0c), word(0x15), word(0x20));
            let known = size != 0 && size != 0xffff && (2400..20000).contains(&made_for) && runs >= 1600;
            if known && runs.saturating_add(200) < made_for && slowest.is_none_or(|(least, _)| runs < least) {
                slowest = Some((runs, made_for));
            }
        }
        let Some(end) = rest[len..].windows(2).position(|two| two == [0, 0]) else { break };
        rest = &rest[len + end + 2..];
    }
    slowest
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stick(size: u16, made_for: u16, runs: u16, texts: &[u8]) -> Vec<u8> {
        let mut s = vec![0; 0x28];
        (s[0], s[1]) = (17, 0x28);
        for (at, value) in [(0x0c, size), (0x15, made_for), (0x20, runs)] {
            s[at..at + 2].copy_from_slice(&u16::to_le_bytes(value));
        }
        [&s, texts, &[0, 0]].concat()
    }

    #[test]
    fn little_room_names_the_profile_localized() {
        assert!(little_room(Some("reMono"), true).contains("reMono"));
        assert!(little_room(Some("reMono"), false).contains("reMono"));
        assert!(little_room(Some(&"x".repeat(2000)), false).len() < 120);
    }

    #[test]
    fn the_slowest_stick_that_could_be_faster_is_named() {
        let bios = [&[0, 5, 0, 0, 9][..], b"maker\0one", &[0, 0]].concat();
        let all = [bios.clone(), stick(16384, 6000, 4800, b"A1"), stick(16384, 6000, 3600, b""), stick(0, 6000, 1600, b"")].concat();
        assert_eq!(slower(&all), Some((3600, 6000)));
        assert_eq!(slower(&[bios, stick(16384, 3200, 3200, b"A1"), stick(0xffff, 6000, 3200, b"")].concat()), None);
    }
}
