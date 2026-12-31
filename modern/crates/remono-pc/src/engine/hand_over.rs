//! Early graphics command-list batch hand-over (`LARP_REMONO_HAND_OVER`, default on, `=0` opts out).
//!
//! When recording threads finish out of order, the render thread waits for the next ordered
//! job's completion event before appending its lists. Normally the graphics ring only flushes
//! when 32 lists accumulate; if 8+ lists are already queued and the next ordered job is not yet
//! done, flushing early keeps the GPU fed across recording waits instead of idling until frame end.

struct Site {
    at: usize,
    bytes: &'static [u8],
}

// Ordered append loop: r14 = &job.turn, r12 = jobs remaining including current.
const ORDERED: Site = Site {
    at: 0x43C_3D41,
    bytes: &[
        0x4C, 0x8D, 0x35, 0x40, 0x81, 0x87, 0x05, 0x4C, 0x89, 0xF1, 0x49, 0x8D, 0x6E, 0xD8, 0xE8,
        0xBC, 0x91, 0x1E, 0x01, 0x49, 0x8B, 0x4E, 0xF0, 0xE8, 0x73, 0x47, 0xDB, 0xFB, 0x49, 0x8B,
        0x4E, 0xE8, 0x4C, 0x89, 0x79, 0x18, 0x48, 0x89, 0x69, 0x20, 0xE8, 0x32, 0xC9, 0xDA, 0x00,
        0x49, 0x83, 0xC6, 0x30, 0x49, 0xFF, 0xCC, 0x75, 0xD1,
    ],
};
const AFTER_APPEND: usize = 0x43C_3D6E;
const CLEARED: Site = Site {
    at: 0x55C_C04D,
    bytes: &[0xC6, 0x41, 0x20, 0x00],
};
const DONE: Site = Site {
    at: 0x4DE_B5B6,
    bytes: &[0xC6, 0x46, 0x20, 0x01],
};
const APPEND: Site = Site {
    at: 0x517_06A0,
    bytes: &[0xE9, 0x2B, 0x3C, 0x13, 0xFB],
};
const ENTRY: Site = Site {
    at: 0x2A_42D0,
    bytes: &[
        0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53, 0x48, 0x83, 0xEC,
        0x48,
    ],
};
const COUNT: Site = Site {
    at: 0x2A_4500,
    bytes: &[
        0xB0, 0x01, 0xF6, 0xC1, 0x01, 0x75, 0x1C, 0x8B, 0x05, 0xC7, 0x19, 0x34, 0x07, 0x31, 0xC9,
        0x2B, 0x05, 0xBB, 0x19, 0x34, 0x07, 0x0F, 0x92, 0xC1, 0xC1, 0xE1, 0x08, 0x01, 0xC8,
    ],
};
const LIMIT: Site = Site {
    at: 0x2A_451D,
    bytes: &[0x83, 0xF8, 0x20, 0x0F, 0x93, 0xC0],
};
const CALLBACK: Site = Site {
    at: 0x2A_4523,
    bytes: &[0x48, 0x8B, 0x73, 0x18, 0x48, 0x85, 0xF6, 0x74, 0x4A],
};
const POST: Site = Site {
    at: 0x2A_4576,
    bytes: &[
        0x84, 0xC0, 0x74, 0x11, 0x48, 0x8D, 0x0D, 0x17, 0xC9, 0x33, 0x07, 0x48, 0x8D, 0x54, 0x24,
        0x30, 0xE8, 0xF5, 0x6C, 0xE1, 0x04,
    ],
};
const SITES: &[&Site] = &[
    &ORDERED, &CLEARED, &DONE, &APPEND, &ENTRY, &COUNT, &LIMIT, &CALLBACK, &POST,
];

const EARLY: u32 = 8;
const NORMAL: u32 = 32;

fn env_enabled() -> bool {
    !std::env::var("LARP_REMONO_HAND_OVER")
        .ok()
        .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no"))
}

extern "system" fn allowed() -> u8 {
    1
}

/// Invoked from the call stub at `LIMIT`. Inspects the ordered-append return address (`rsp+0x90`),
/// remaining wave jobs (`rsp+0x70`) and the next job's done flag (`[r14 + 0x28]`).
#[unsafe(naked)]
unsafe extern "system" fn threshold() {
    core::arch::naked_asm!(
        "cmp eax, {normal}",
        "jae 2f",
        "cmp eax, {early}",
        "jb 2f",
        "cmp [rsp + 0x90], r10",
        "jne 2f",
        "cmp dword ptr [rsp + 0x70], 1",
        "jbe 2f",
        "mov rcx, [rsp + 0x80]",
        "cmp byte ptr [rcx + 0x28], 0",
        "jne 2f",
        "jmp r11",
        "2:",
        "cmp eax, {normal}",
        "setae al",
        "ret",
        normal = const NORMAL,
        early = const EARLY,
    )
}

fn stub(base: usize, policy: extern "system" fn() -> u8) -> Vec<u8> {
    let mut code = vec![0x49, 0xBA]; // mov r10, ordered caller's return address
    code.extend((base + AFTER_APPEND).to_le_bytes());
    code.extend([0x49, 0xBB]); // mov r11, policy
    code.extend((policy as usize).to_le_bytes());
    code.extend([0xFF, 0x25, 0, 0, 0, 0]); // jmp [rip] (preserves eax)
    code.extend((threshold as *const () as usize).to_le_bytes());
    code
}

unsafe fn verify_sites(base: usize) -> Result<(), String> {
    for site in SITES {
        // SAFETY: mapped idle title image.
        let actual = unsafe { std::slice::from_raw_parts((base + site.at) as *const u8, site.bytes.len()) };
        if actual != site.bytes {
            return Err(format!("byte mismatch at title+{:#x}", site.at));
        }
    }
    Ok(())
}

/// # Safety
/// Must be called on the verified idle image BEFORE `order::install` / `phase_split::install`
/// modifies `SITE_WAVE_WAIT` inside `ORDERED`.
pub(super) unsafe fn install(base: usize) {
    if !env_enabled() {
        tracing::info!("reMono (LARP_REMONO_HAND_OVER): disabled by environment");
        return;
    }
    // SAFETY: verified idle title image.
    let res = unsafe {
        verify_sites(base).and_then(|()| {
            remono_loader::call_stub(base + LIMIT.at, LIMIT.bytes, &stub(base, allowed))
                .map_err(|e| e.to_string())
        })
    };
    match res {
        Ok(()) => tracing::info!(
            "reMono (LARP_REMONO_HAND_OVER): early graphics batch flush at {EARLY}+ lists before recording waits (+0x2a451d) ok=true"
        ),
        Err(why) => tracing::warn!(
            "reMono (LARP_REMONO_HAND_OVER): skipped ({why})"
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stub_encodes_expected_targets() {
        let s = stub(0x1_4000_0000, allowed);
        assert_eq!(s.len(), 10 + 10 + 14);
        assert_eq!(&s[0..2], &[0x49, 0xBA]);
        let ret_addr = usize::from_le_bytes(s[2..10].try_into().unwrap());
        assert_eq!(ret_addr, 0x1_4000_0000 + AFTER_APPEND);
    }
}
