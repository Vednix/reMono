//! Suppresses the Windows Sticky Keys hotkey popup (5x Shift) while gameplay
//! is active without modifying the Windows Registry or disabling Sticky Keys
//! for users who already rely on it for accessibility.
//!
//! Opt-out: `LARP_ALLOW_STICKY_KEYS=1` leaves the system hotkey untouched.

/// RAII guard restoring the original Windows Sticky Keys state on drop.
pub(crate) struct StickyKeysGuard {
    #[cfg(windows)]
    saved: Option<StickyKeys>,
}

#[cfg(windows)]
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct StickyKeys {
    cb_size: u32,
    dw_flags: u32,
}

#[cfg(windows)]
const SPI_GETSTICKYKEYS: u32 = 0x003A;
#[cfg(windows)]
const SPI_SETSTICKYKEYS: u32 = 0x003B;
#[cfg(windows)]
const SKF_STICKYKEYSON: u32 = 0x0000_0001;
#[cfg(windows)]
const SKF_HOTKEYACTIVE: u32 = 0x0000_0004;
#[cfg(windows)]
const SKF_CONFIRMHOTKEY: u32 = 0x0000_0008;

#[cfg(windows)]
#[link(name = "user32")]
unsafe extern "system" {
    fn SystemParametersInfoW(
        ui_action: u32,
        ui_param: u32,
        pv_param: *mut core::ffi::c_void,
        f_win_ini: u32,
    ) -> i32;
}

fn should_suppress(allow_env: Option<&str>) -> bool {
    !matches!(
        allow_env.map(|s| s.trim().to_ascii_lowercase()).as_deref(),
        Some("1" | "on" | "true" | "yes")
    )
}

#[cfg(windows)]
fn masked_flags(flags: u32) -> Option<u32> {
    // Respect accessibility users who already have Sticky Keys turned on.
    if flags & SKF_STICKYKEYSON != 0 {
        return None;
    }
    let next = flags & !(SKF_HOTKEYACTIVE | SKF_CONFIRMHOTKEY);
    (next != flags).then_some(next)
}

impl StickyKeysGuard {
    pub(crate) fn install() -> Self {
        #[cfg(not(windows))]
        {
            Self {}
        }
        #[cfg(windows)]
        {
            if !should_suppress(std::env::var("LARP_ALLOW_STICKY_KEYS").ok().as_deref()) {
                return Self { saved: None };
            }
            let mut sk = StickyKeys {
                cb_size: std::mem::size_of::<StickyKeys>() as u32,
                dw_flags: 0,
            };
            // SAFETY: valid sized STICKYKEYS struct passed to SystemParametersInfoW.
            let got = unsafe {
                SystemParametersInfoW(
                    SPI_GETSTICKYKEYS,
                    sk.cb_size,
                    (&mut sk as *mut StickyKeys).cast(),
                    0,
                )
            };
            if got == 0 {
                return Self { saved: None };
            }
            let Some(next_flags) = masked_flags(sk.dw_flags) else {
                return Self { saved: None };
            };
            let mut updated = StickyKeys {
                cb_size: sk.cb_size,
                dw_flags: next_flags,
            };
            // SAFETY: session-only update (fWinIni = 0, no registry write).
            let set = unsafe {
                SystemParametersInfoW(
                    SPI_SETSTICKYKEYS,
                    updated.cb_size,
                    (&mut updated as *mut StickyKeys).cast(),
                    0,
                )
            };
            if set != 0 {
                tracing::info!(
                    prev_flags = format_args!("{:#x}", sk.dw_flags),
                    new_flags = format_args!("{:#x}", next_flags),
                    "input: suppressed Windows Sticky Keys 5x-Shift hotkey for session (LARP_ALLOW_STICKY_KEYS=1 disables)"
                );
                Self { saved: Some(sk) }
            } else {
                Self { saved: None }
            }
        }
    }
}

impl Drop for StickyKeysGuard {
    fn drop(&mut self) {
        #[cfg(windows)]
        if let Some(mut orig) = self.saved.take() {
            // SAFETY: restoring the exact STICKYKEYS flags captured before launch.
            unsafe {
                SystemParametersInfoW(
                    SPI_SETSTICKYKEYS,
                    orig.cb_size,
                    (&mut orig as *mut StickyKeys).cast(),
                    0,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_opt_out_is_respected() {
        assert!(should_suppress(None));
        assert!(should_suppress(Some("0")));
        assert!(!should_suppress(Some("1")));
        assert!(!should_suppress(Some("true")));
    }

    #[cfg(windows)]
    #[test]
    fn preserves_accessibility_when_sticky_keys_active() {
        assert_eq!(masked_flags(SKF_STICKYKEYSON | SKF_HOTKEYACTIVE | SKF_CONFIRMHOTKEY), None);
        assert_eq!(masked_flags(SKF_HOTKEYACTIVE | SKF_CONFIRMHOTKEY | 0x0002), Some(0x0002));
        assert_eq!(masked_flags(0x0002), None);
    }
}
