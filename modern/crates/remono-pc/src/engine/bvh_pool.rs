//! The retail RT scene allocator chooses a 384- or 1,024-entry pool for moving
//! objects. Use the large allocation on cards with at least 10 GiB, preserving
//! the requested tier's animated object filter and all other quality settings.

use std::sync::atomic::{AtomicUsize, Ordering};

use super::image;

const ROOMY_CARD: u64 = 10 << 30;
const LARGE_POOL_TIER: u32 = 3;
const SIZE_STRUCTURES_CALL: usize = 0x00bf_b0d8;
const SIZE_STRUCTURES: usize = 0x0325_e740;
const ANIMATED_OBJECT_FILTER: usize = 0x0840_d8e2;
const CALL: [u8; 5] = [0xe8, 0x63, 0x36, 0x66, 0x02];

// In addition to the call target, check the tier comparison, large-pool
// selector store and the independent animated-object filter store.
const GUARDS: &[(usize, &[u8])] = &[
    (SIZE_STRUCTURES_CALL, &CALL),
    (
        SIZE_STRUCTURES,
        &[0x48, 0x83, 0xec, 0x28, 0x83, 0xf9, 0x03, 0x74, 0x3e],
    ),
    (0x0325_e78c, &[0xc6, 0x05, 0x45, 0x20, 0x1c, 0x05, 0x01]),
    (
        0x0325_e824,
        &[
            0x88, 0x05, 0xb8, 0xf0, 0x1a, 0x05, 0x48, 0x83, 0xc4, 0x28, 0xc3,
        ],
    ),
];

static BASE: AtomicUsize = AtomicUsize::new(0);

fn eligible(card_bytes: u64, enabled: bool) -> bool {
    enabled && card_bytes >= ROOMY_CARD
}

unsafe extern "system" fn size_structures(tier: u32) {
    let base = BASE.load(Ordering::Acquire);
    // SAFETY: verified retail call site and stores. The engine sizes the whole
    // pool itself. Do not raise a counter without allocating its backing store.
    unsafe {
        let original: unsafe extern "system" fn(u32) = std::mem::transmute(base + SIZE_STRUCTURES);
        original(LARGE_POOL_TIER);
        ((base + ANIMATED_OBJECT_FILTER) as *mut u8).write(u8::from(tier == LARGE_POOL_TIER));
    }
}

/// # Safety
/// The title is mapped at base, hash verified, before startup.
pub(super) unsafe fn install(hash: &str, base: usize, card_bytes: u64) {
    if hash != image::BUILD
        || base == 0
        || !eligible(card_bytes, super::enabled("LARP_REMONO_BVH_LARGE_POOL"))
    {
        return;
    }
    for &(rva, bytes) in GUARDS {
        if !image::matches(base, rva, bytes) {
            tracing::warn!(
                "BVH pool: unexpected bytes at title+{rva:#x}, keeping the original pool"
            );
            return;
        }
    }
    BASE.store(base, Ordering::Release);
    // SAFETY: verified original call, same signature, no running title threads.
    match unsafe {
        remono_loader::call_site(
            base + SIZE_STRUCTURES_CALL,
            &CALL,
            size_structures as *const () as usize,
        )
    } {
        Ok(()) => tracing::info!(ok = true, card_mib = card_bytes >> 20, "reMono (LARP_REMONO_BVH_LARGE_POOL): expanded RT moving-object pool to 1024"),
        Err(why) => tracing::warn!("BVH pool: keeping the original pool: {why}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_or_unknown_cards_keep_their_own_pool_even_when_enabled() {
        for bytes in [0, 6 << 30, 8 << 30, ROOMY_CARD - 1] {
            assert!(!eligible(bytes, true));
        }
        for bytes in [ROOMY_CARD, 12 << 30, 32 << 30] {
            assert!(eligible(bytes, true));
            assert!(!eligible(bytes, false));
        }
        assert_eq!(
            SIZE_STRUCTURES_CALL + 5 + u32::from_le_bytes(CALL[1..].try_into().unwrap()) as usize,
            SIZE_STRUCTURES
        );
    }

}
