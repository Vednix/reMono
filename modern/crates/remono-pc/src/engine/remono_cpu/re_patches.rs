//! Clean-room CPU binary micro-optimizations ported from reMono Legado.
//!
//! Installed *after* the native PC renderer hooks; every patch verifies exact
//! retail machine bytes before modifying code and exposes a `LARP_REMONO_*=0`
//! opt-out switch.

use std::ffi::c_void;

pub fn remono_re_patches(blake3_hex: &str, base: usize) {
    const RETAIL_1021: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";
    if blake3_hex != RETAIL_1021 {
        return;
    }
    let env_remono_on = |remono_name: &str, legacy_name: Option<&str>| {
        let val = std::env::var(remono_name)
            .ok()
            .or_else(|| legacy_name.and_then(|l| std::env::var(l).ok()));
        match val {
            Some(v) => {
                let s = v.trim();
                !(s == "0"
                    || s.eq_ignore_ascii_case("false")
                    || s.eq_ignore_ascii_case("off")
                    || s.eq_ignore_ascii_case("no"))
            }
            None => true,
        }
    };
    // 1. LARP_REMONO_NO_CLWB (default ON): eliminate unhooked Xbox UMA CLWB cache-writeback loop at `0x4ecc83b`
    //    (`0x4e4b670` and `0x532f140` are skipped in `heap_events::written_back` & `planes_written_back`).
    if env_remono_on("LARP_REMONO_NO_CLWB", Some("LARP_OPT_NO_CLWB")) {
        const CLWB2_OLD: [u8; 6] = [0x8b, 0x05, 0xbf, 0xa7, 0x71, 0x02];
        const CLWB2_NEW: [u8; 6] = [0xeb, 0x1b, 0x90, 0x90, 0x90, 0x90];
        // SAFETY: verified retail build 1.0.2.1 exact bytes before title threads start.
        let r2 = unsafe { remono_loader::patch(base + 0x04EC_C83B, &CLWB2_OLD, &CLWB2_NEW) };
        tracing::info!(clwb2 = ?r2.is_ok(), "reMono (LARP_REMONO_NO_CLWB): bypassed Xbox CLWB loops (+0x4e4b670, +0x4ecc83b, +0x532f140)");
    }
    // 2. LARP_REMONO_NO_REDUNDANT_MFENCE (default ON): NOP 17 redundant `mfence` + 3 redundant `sfence` sites.
    if env_remono_on("LARP_REMONO_NO_REDUNDANT_MFENCE", Some("LARP_OPT_NO_REDUNDANT_MFENCE")) {
        const MF_OLD: [u8; 3] = [0x0f, 0xae, 0xf0];
        const SF_OLD: [u8; 3] = [0x0f, 0xae, 0xf8];
        const NOP3: [u8; 3] = [0x90, 0x90, 0x90];
        const MF_RVAS: [usize; 17] = [
            0x0006_FFCF, 0x00C4_0D68, 0x00CA_52F0, 0x00FC_F052,
            0x0126_714D, 0x0130_7FD0, 0x016F_5A40, 0x044B_8AB2,
            0x044B_8EE2, 0x0486_DDED, 0x04ED_8B3F, 0x04F6_7681,
            0x04FB_9AF2, 0x0502_6BA6, 0x0504_44AB, 0x052D_DB2E,
            0x054C_DFB1,
        ];
        const SF_RVAS: [usize; 3] = [0x017E_A3B9, 0x002A_5C38, 0x0065_FF7B];
        let mut mf_ok = 0usize;
        for rva in MF_RVAS {
            if unsafe { remono_loader::patch(base + rva, &MF_OLD, &NOP3) }.is_ok() {
                mf_ok += 1;
            }
        }
        let mut sf_ok = 0usize;
        for rva in SF_RVAS {
            if unsafe { remono_loader::patch(base + rva, &SF_OLD, &NOP3) }.is_ok() {
                sf_ok += 1;
            }
        }
        tracing::info!(mf_ok, sf_ok, "reMono (LARP_REMONO_NO_REDUNDANT_MFENCE): NOPed 17 redundant mfences + 3 sfences");
    }
    // 3. LARP_REMONO_NTSTORE_MEMSET (default ON): convert `vmovntdq` + `sfence` 0xFF-fill (`0x4f181e0..0x4f1826f`) to cached `vmovdqa`.
    if env_remono_on("LARP_REMONO_NTSTORE_MEMSET", Some("LARP_OPT_NTSTORE_MEMSET")) {
        let mut old = [0u8; 0x8f];
        let mut new = [0u8; 0x8f];
        unsafe {
            std::ptr::copy_nonoverlapping((base + 0x04F1_81E0) as *const u8, old.as_mut_ptr(), 0x8f);
        }
        if old[0..3] == [0x83, 0xfa, 0x10] && old[0x8c..0x8f] == [0x0f, 0xae, 0xf8] {
            new.copy_from_slice(&old);
            let mut patched = 0usize;
            for i in 0..0x89 {
                if new[i] == 0xc5 && (new[i + 1] == 0xf9 || new[i + 1] == 0xfd) && new[i + 2] == 0xe7 {
                    new[i + 2] = 0x7f; // vmovntdq -> vmovdqa
                    patched += 1;
                }
            }
            if patched == 10 {
                new[0x8c..0x8f].copy_from_slice(&[0x90, 0x90, 0x90]); // NOP sfence
                let r = unsafe { remono_loader::patch(base + 0x04F1_81E0, &old, &new) };
                tracing::info!(ok = r.is_ok(), patched, "reMono (LARP_REMONO_NTSTORE_MEMSET): 10x vmovntdq -> vmovdqa at title+0x4f181e0");
            }
        }
    }
    // 4. LARP_REMONO_TTAS_SPINLOCK (default ON): TTAS read-only spin + inline `pause` in `TITLE_SPINLOCK` (`0x4b8a`, 14,456 callers).
    if env_remono_on("LARP_REMONO_TTAS_SPINLOCK", Some("LARP_OPT_TTAS_SPINLOCK")) {
        const OLD_43: [u8; 43] = [
            0x85, 0xed, 0x74, 0x1d,
            0x49, 0xbe, 0x00, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff, 0xff,
            0x4c, 0x89, 0xf0,
            0xf0, 0x4c, 0x0f, 0xb1, 0x3e,
            0x74, 0x3d,
            0xe8, 0x79, 0x6a, 0xf4, 0x04,
            0xff, 0xcd,
            0x75, 0xed,
            0x49, 0xbe, 0x00, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff, 0xff,
        ];
        const NEW_43: [u8; 43] = [
            0x49, 0xbe, 0x00, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff, 0xff,
            0x85, 0xed,
            0x74, 0x1d,
            0x4c, 0x39, 0x36,
            0x75, 0x0a,
            0x4c, 0x89, 0xf0,
            0xf0, 0x4c, 0x0f, 0xb1, 0x3e,
            0x74, 0x38,
            0xf3, 0x90,
            0xff, 0xcd,
            0x75, 0xeb,
            0x48, 0x8b, 0x1e,
            0x0f, 0x1f, 0x44, 0x00, 0x00,
        ];
        let r = unsafe { remono_loader::patch(base + 0x0000_4B8A, &OLD_43, &NEW_43) };
        tracing::info!(ok = r.is_ok(), "reMono (LARP_REMONO_TTAS_SPINLOCK): patched TITLE_SPINLOCK (0x4b8a) to TTAS + inline pause");
    }
    // 5. LARP_REMONO_AUDIO_NO_NTSTORE (default ON): convert 1 KiB audio mix buffer zeroer (`0x4d9f6c0..0x4d9f7ba`)
    //    from non-temporal `vmovntps` + `sfence` to L1-cached `vmovaps`.
    if env_remono_on("LARP_REMONO_AUDIO_NO_NTSTORE", Some("LARP_OPT_AUDIO_NO_NTSTORE")) {
        let mut old = [0u8; 250];
        let mut new = [0u8; 250];
        unsafe {
            std::ptr::copy_nonoverlapping((base + 0x04D9_F6C0) as *const u8, old.as_mut_ptr(), 250);
        }
        if old[0..4] == [0xc5, 0xf8, 0x57, 0xc0] && old[247..250] == [0x0f, 0xae, 0xf8] {
            new.copy_from_slice(&old);
            let mut i = 4usize;
            let mut patched_stores = 0usize;
            while i + 3 < 247 {
                if new[i] == 0xc5 && new[i + 1] == 0xfc && new[i + 2] == 0x2b {
                    new[i + 2] = 0x29; // vmovntps -> vmovaps
                    patched_stores += 1;
                    let modrm = new[i + 3];
                    i += match modrm >> 6 {
                        0 => 4,
                        1 => 5,
                        2 => 8,
                        _ => 4,
                    };
                } else {
                    break;
                }
            }
            if patched_stores == 32 && i == 247 {
                new[247..250].copy_from_slice(&[0x90, 0x90, 0x90]); // NOP sfence
                let r = unsafe { remono_loader::patch(base + 0x04D9_F6C0, &old, &new) };
                tracing::info!(ok = r.is_ok(), patched_stores, "reMono (LARP_REMONO_AUDIO_NO_NTSTORE): 32x vmovntps -> vmovaps at title+0x4d9f6c0");
            }
        }
    }
    // 6. LARP_REMONO_TEST_BEFORE_LOCK_AND (default ON): visibility/culling hot path (`0x262831b`, #1 title hotspot)
    //    executes an unconditional `lock and [base+0x8d7aa70], ~([rdi]>>8)` across worker threads, causing
    //    exclusive MESI cache-line bounces even when every bit being cleared is already 0.
    //    Check `([base+0x8d7aa70] & mask) != 0` with a shared load first; only issue `lock and` when needed.
    if env_remono_on("LARP_REMONO_TEST_BEFORE_LOCK_AND", Some("LARP_OPT_TEST_BEFORE_LOCK_AND")) {
        const OLD_18: [u8; 18] = [
            0x48, 0x8b, 0x07,                               // mov rax, [rdi]
            0x48, 0xc1, 0xe8, 0x08,                         // shr rax, 8
            0x48, 0xf7, 0xd0,                               // not rax
            0xf0, 0x48, 0x21, 0x05, 0x43, 0x27, 0x75, 0x06, // lock and [rip+0x6752743], rax -> [base+0x8d7aa70]
        ];
        let target_qword = (base + 0x08D7_AA70) as u64;
        let mut stub = [0u8; 32];
        stub[0..3].copy_from_slice(&[0x48, 0x8b, 0x07]);           // mov rax, [rdi]
        stub[3..7].copy_from_slice(&[0x48, 0xc1, 0xe8, 0x08]);     // shr rax, 8
        stub[7] = 0x51;                                            // push rcx
        stub[8..10].copy_from_slice(&[0x48, 0xb9]);                // movabs rcx, base+0x8d7aa70
        stub[10..18].copy_from_slice(&target_qword.to_le_bytes());
        stub[18..21].copy_from_slice(&[0x48, 0x85, 0x01]);         // test qword ptr [rcx], rax
        stub[21..23].copy_from_slice(&[0x74, 0x07]);               // je +7 (pop rcx at 30)
        stub[23..26].copy_from_slice(&[0x48, 0xf7, 0xd0]);         // not rax
        stub[26..30].copy_from_slice(&[0xf0, 0x48, 0x21, 0x01]);   // lock and qword ptr [rcx], rax
        stub[30] = 0x59;                                           // pop rcx
        stub[31] = 0xc3;                                           // ret
        // SAFETY: verified retail build 1.0.2.1 exact bytes before title threads start;
        // stub is 32B (<= SLOT 48B), preserves all live registers (rax/rflags dead at 0x262832d).
        let r = unsafe { remono_loader::call_stub(base + 0x0262_831B, &OLD_18, &stub) };
        tracing::info!(ok = r.is_ok(), "reMono (LARP_REMONO_TEST_BEFORE_LOCK_AND): test-before-lock-and at title+0x262831b");
    }
    // 7. LARP_REMONO_DAG_AVX2_SPARSE (default ON): upgrade 7-bit bit-sliced DAG dependency solver
    //    (`0x4e53ef0` add-1 + fused OR, `0x4e53ad0` sub-1; ~2.7 ms/f combined downtown) from dense
    //    34x16B XMM loops to 17x32B AVX2 YMM loops with sparse zero-chunk skip (`vptest`), zero-carry
    //    fast path, `vandnps` half-subtractor, and fused AVX2 OR eliminating the redundant 544B `memcpy`.
    if env_remono_on("LARP_REMONO_DAG_AVX2_SPARSE", Some("LARP_OPT_DAG_AVX2_SPARSE")) {
        // Verify all three in-place regions' start/end bytes before patching so 1A/1B stay atomic.
        const A_START: [u8; 16] = [0x45, 0x31, 0xdb, 0x66, 0x2e, 0x0f, 0x1f, 0x84, 0x00, 0x00, 0x00, 0x00, 0x00, 0xc4, 0x81, 0x78];
        const A_END: [u8; 16] = [0x83, 0xc3, 0x10, 0x49, 0x81, 0xfb, 0x20, 0x02, 0x00, 0x00, 0x0f, 0x85, 0x0b, 0xff, 0xff, 0xff];
        const B_START: [u8; 16] = [0x4c, 0x89, 0xc3, 0x49, 0x89, 0xce, 0x49, 0x89, 0xd4, 0x41, 0xb8, 0x20, 0x02, 0x00, 0x00, 0x48];
        const B_END: [u8; 16] = [0x16, 0x00, 0x00, 0x41, 0xc6, 0x86, 0x50, 0x18, 0x00, 0x00, 0x00, 0xe9, 0x65, 0xf9, 0xff, 0xff];
        const C_START: [u8; 16] = [0x48, 0x0f, 0xbf, 0xc2, 0x48, 0xc7, 0xc2, 0xe0, 0xfd, 0xff, 0xff, 0x89, 0xc0, 0x48, 0x69, 0xc0];
        const C_END: [u8; 16] = [0xc2, 0x10, 0x0f, 0x85, 0xde, 0xfe, 0xff, 0xff, 0xc6, 0x81, 0x50, 0x18, 0x00, 0x00, 0x01, 0xc3];

        // 1A: 0x4e54033..0x4e54135 (258B) — hot AVX2 + sparse zero-skip + zero-carry fast path (96B)
        const CODE_1A: [u8; 96] = [
            0x45, 0x31, 0xdb, 0xc4, 0x81, 0x7c, 0x10, 0x04, 0x1a, 0xc4, 0xe2, 0x7d, 0x17, 0xc0, 0x74, 0x3b,
            0xc4, 0xa1, 0x7c, 0x10, 0x8c, 0x19, 0x10, 0x03, 0x00, 0x00, 0xc5, 0xf4, 0x57, 0xd0, 0xc5, 0xf4,
            0x54, 0xc0, 0xc4, 0xa1, 0x7c, 0x11, 0x94, 0x19, 0x10, 0x03, 0x00, 0x00, 0xc4, 0xe2, 0x7d, 0x17,
            0xc0, 0x0f, 0x85, 0xd1, 0x01, 0x00, 0x00, 0xc4, 0xa1, 0x6c, 0x56, 0x94, 0x19, 0xf0, 0x11, 0x00,
            0x00, 0xc4, 0xa1, 0x7c, 0x11, 0x94, 0x19, 0xf0, 0x11, 0x00, 0x00, 0x49, 0x83, 0xc3, 0x20, 0x49,
            0x81, 0xfb, 0x20, 0x02, 0x00, 0x00, 0x75, 0xab, 0xc5, 0xf8, 0x77, 0xe9, 0xa2, 0x00, 0x00, 0x00,
        ];
        // 1B: 0x4e54206..0x4e545d5 (975B) — fused AVX2 OR (53B) + carry cold block for 1A (199B) = 252B
        const CODE_1B: [u8; 252] = [
            0x45, 0x31, 0xdb, 0xc4, 0xa1, 0x7c, 0x10, 0x04, 0x1e, 0xc4, 0xa1, 0x7c, 0x56, 0x84, 0x19, 0x30,
            0x16, 0x00, 0x00, 0xc4, 0xa1, 0x7c, 0x11, 0x04, 0x1f, 0x49, 0x83, 0xc3, 0x20, 0x49, 0x81, 0xfb,
            0x20, 0x02, 0x00, 0x00, 0x75, 0xdd, 0xc5, 0xf8, 0x77, 0xc6, 0x81, 0x50, 0x18, 0x00, 0x00, 0x00,
            0xe9, 0xff, 0xfc, 0xff, 0xff, 0xc4, 0xa1, 0x7c, 0x10, 0x8c, 0x19, 0x30, 0x05, 0x00, 0x00, 0xc5,
            0xf4, 0x57, 0xd8, 0xc5, 0xf4, 0x54, 0xc0, 0xc4, 0xa1, 0x7c, 0x11, 0x9c, 0x19, 0x30, 0x05, 0x00,
            0x00, 0xc5, 0xe4, 0x56, 0xca, 0xc4, 0xa1, 0x7c, 0x10, 0x94, 0x19, 0x50, 0x07, 0x00, 0x00, 0xc5,
            0xec, 0x57, 0xd8, 0xc5, 0xec, 0x54, 0xc0, 0xc4, 0xa1, 0x7c, 0x11, 0x9c, 0x19, 0x50, 0x07, 0x00,
            0x00, 0xc5, 0xe4, 0x56, 0xc9, 0xc4, 0xa1, 0x7c, 0x10, 0x94, 0x19, 0x70, 0x09, 0x00, 0x00, 0xc5,
            0xec, 0x57, 0xd8, 0xc5, 0xec, 0x54, 0xc0, 0xc4, 0xa1, 0x7c, 0x11, 0x9c, 0x19, 0x70, 0x09, 0x00,
            0x00, 0xc5, 0xe4, 0x56, 0xc9, 0xc4, 0xa1, 0x7c, 0x10, 0x94, 0x19, 0x90, 0x0b, 0x00, 0x00, 0xc5,
            0xec, 0x57, 0xd8, 0xc5, 0xec, 0x54, 0xc0, 0xc4, 0xa1, 0x7c, 0x11, 0x9c, 0x19, 0x90, 0x0b, 0x00,
            0x00, 0xc5, 0xe4, 0x56, 0xc9, 0xc4, 0xa1, 0x7c, 0x10, 0x94, 0x19, 0xb0, 0x0d, 0x00, 0x00, 0xc5,
            0xec, 0x57, 0xd8, 0xc5, 0xec, 0x54, 0xc0, 0xc4, 0xa1, 0x7c, 0x11, 0x9c, 0x19, 0xb0, 0x0d, 0x00,
            0x00, 0xc5, 0xe4, 0x56, 0xc9, 0xc4, 0xa1, 0x7c, 0x57, 0x84, 0x19, 0xd0, 0x0f, 0x00, 0x00, 0xc5,
            0xfc, 0x56, 0xc9, 0xc4, 0xa1, 0x7c, 0x11, 0x84, 0x19, 0xd0, 0x0f, 0x00, 0x00, 0xc4, 0xa1, 0x7c,
            0x11, 0x8c, 0x19, 0xf0, 0x11, 0x00, 0x00, 0xe9, 0x7c, 0xfd, 0xff, 0xff,
        ];
        // 1C: 0x4e53ad0..0x4e53c1a (330B) — AVX2 + sparse skip + `vandnps` half-subtractor (275B)
        const CODE_1C: [u8; 275] = [
            0x48, 0x0f, 0xbf, 0xc2, 0x48, 0xc7, 0xc2, 0xe0, 0xfd, 0xff, 0xff, 0x89, 0xc0, 0x48, 0x69, 0xc0,
            0x20, 0x02, 0x00, 0x00, 0x48, 0x03, 0x81, 0xa0, 0x1a, 0x00, 0x00, 0xc5, 0xfc, 0x10, 0x84, 0x10,
            0x20, 0x02, 0x00, 0x00, 0xc4, 0xe2, 0x7d, 0x17, 0xc0, 0x0f, 0x84, 0xcf, 0x00, 0x00, 0x00, 0xc5,
            0xfc, 0x10, 0x8c, 0x11, 0x30, 0x05, 0x00, 0x00, 0xc5, 0xf4, 0x57, 0xd0, 0xc5, 0xf4, 0x55, 0xc8,
            0xc5, 0xfc, 0x11, 0x94, 0x11, 0x30, 0x05, 0x00, 0x00, 0xc5, 0xfc, 0x10, 0x9c, 0x11, 0x50, 0x07,
            0x00, 0x00, 0xc5, 0xe4, 0x57, 0xe1, 0xc5, 0xe4, 0x55, 0xc9, 0xc5, 0xfc, 0x11, 0xa4, 0x11, 0x50,
            0x07, 0x00, 0x00, 0xc5, 0xdc, 0x56, 0xd2, 0xc5, 0xfc, 0x10, 0x9c, 0x11, 0x70, 0x09, 0x00, 0x00,
            0xc5, 0xe4, 0x57, 0xe1, 0xc5, 0xe4, 0x55, 0xc9, 0xc5, 0xfc, 0x11, 0xa4, 0x11, 0x70, 0x09, 0x00,
            0x00, 0xc5, 0xdc, 0x56, 0xd2, 0xc5, 0xfc, 0x10, 0x9c, 0x11, 0x90, 0x0b, 0x00, 0x00, 0xc5, 0xe4,
            0x57, 0xe1, 0xc5, 0xe4, 0x55, 0xc9, 0xc5, 0xfc, 0x11, 0xa4, 0x11, 0x90, 0x0b, 0x00, 0x00, 0xc5,
            0xdc, 0x56, 0xd2, 0xc5, 0xfc, 0x10, 0x9c, 0x11, 0xb0, 0x0d, 0x00, 0x00, 0xc5, 0xe4, 0x57, 0xe1,
            0xc5, 0xe4, 0x55, 0xc9, 0xc5, 0xfc, 0x11, 0xa4, 0x11, 0xb0, 0x0d, 0x00, 0x00, 0xc5, 0xdc, 0x56,
            0xd2, 0xc5, 0xfc, 0x10, 0x9c, 0x11, 0xd0, 0x0f, 0x00, 0x00, 0xc5, 0xe4, 0x57, 0xe1, 0xc5, 0xe4,
            0x55, 0xc9, 0xc5, 0xfc, 0x11, 0xa4, 0x11, 0xd0, 0x0f, 0x00, 0x00, 0xc5, 0xdc, 0x56, 0xd2, 0xc5,
            0xf4, 0x57, 0x8c, 0x11, 0xf0, 0x11, 0x00, 0x00, 0xc5, 0xfc, 0x11, 0x8c, 0x11, 0xf0, 0x11, 0x00,
            0x00, 0xc5, 0xf4, 0x56, 0xd2, 0xc5, 0xfc, 0x11, 0x94, 0x11, 0x10, 0x14, 0x00, 0x00, 0x48, 0x83,
            0xc2, 0x20, 0x0f, 0x85, 0x13, 0xff, 0xff, 0xff, 0xc5, 0xf8, 0x77, 0xc6, 0x81, 0x50, 0x18, 0x00,
            0x00, 0x01, 0xc3,
        ];

        let mut old_a = [0u8; 258];
        let mut old_b = [0u8; 975];
        let mut old_c = [0u8; 330];
        unsafe {
            std::ptr::copy_nonoverlapping((base + 0x04E5_4033) as *const u8, old_a.as_mut_ptr(), 258);
            std::ptr::copy_nonoverlapping((base + 0x04E5_4206) as *const u8, old_b.as_mut_ptr(), 975);
            std::ptr::copy_nonoverlapping((base + 0x04E5_3AD0) as *const u8, old_c.as_mut_ptr(), 330);
        }
        let ab_match = old_a[..16] == A_START && old_a[242..] == A_END
            && old_b[..16] == B_START && old_b[959..] == B_END;
        let ab_ok = if ab_match {
            let mut new_a = [0xCCu8; 258];
            let mut new_b = [0xCCu8; 975];
            new_a[..CODE_1A.len()].copy_from_slice(&CODE_1A);
            new_b[..CODE_1B.len()].copy_from_slice(&CODE_1B);
            let ra = unsafe { remono_loader::patch(base + 0x04E5_4033, &old_a, &new_a) };
            let rb = unsafe { remono_loader::patch(base + 0x04E5_4206, &old_b, &new_b) };
            ra.is_ok() && rb.is_ok()
        } else {
            false
        };
        let c_ok = if old_c[..16] == C_START && old_c[314..] == C_END {
            let mut new_c = [0xCCu8; 330];
            new_c[..CODE_1C.len()].copy_from_slice(&CODE_1C);
            unsafe { remono_loader::patch(base + 0x04E5_3AD0, &old_c, &new_c) }.is_ok()
        } else {
            false
        };
        tracing::info!(
            ef0_ok = ab_ok,
            ad0_ok = c_ok,
            "reMono (LARP_REMONO_DAG_AVX2_SPARSE): 256-bit AVX2 + sparse zero-skip bit-sliced DAG solver (+0x4e53ef0, +0x4e53ad0)"
        );
    }
    // 8. LARP_REMONO_COALESCE_LOCK_BITSET (default ON):
    //    (a) `0x5563be0` (+0x5563da7): skip zero words before 2x `lock or` & hoist `[r9]/[r10]` pointers.
    //    (b) `0x4f2ab60` (+0x4f2adf0): coalesce 4 back-to-back `lock or` + 4 table loads on the same dword into 1 `lock or`.
    if env_remono_on("LARP_REMONO_COALESCE_LOCK_BITSET", Some("LARP_OPT_COALESCE_LOCK_BITSET")) {
        const OLD_5563: [u8; 40] = [
            0x31, 0xc0, 0x8b, 0x0c, 0x83, 0x4d, 0x8b, 0x01, 0x89, 0xc2, 0x48, 0xff, 0xc0, 0x81, 0xe2, 0xff,
            0xff, 0xff, 0x07, 0xc1, 0xe2, 0x02, 0xf0, 0x41, 0x09, 0x0c, 0x10, 0x4d, 0x8b, 0x02, 0xf0, 0x41,
            0x09, 0x0c, 0x10, 0x49, 0x39, 0xc5, 0x75, 0xda,
        ];
        const NEW_5563_CORE: [u8; 31] = [
            0x31, 0xc0, 0x49, 0x8b, 0x31, 0x49, 0x8b, 0x3a, 0x8b, 0x0c, 0x83, 0x85, 0xc9, 0x74, 0x08, 0xf0,
            0x09, 0x0c, 0x86, 0xf0, 0x09, 0x0c, 0x87, 0x48, 0xff, 0xc0, 0x49, 0x39, 0xc5, 0x75, 0xe9,
        ];
        let mut new_5563 = [0x90u8; 40];
        new_5563[..NEW_5563_CORE.len()].copy_from_slice(&NEW_5563_CORE);
        let r_5563 = unsafe { remono_loader::patch(base + 0x0556_3DA7, &OLD_5563, &new_5563) };

        const START_4F2A: [u8; 16] = [0x45, 0x31, 0xdb, 0x4c, 0x85, 0x44, 0x24, 0x58, 0x41, 0x89, 0xca, 0x4c, 0x89, 0xff, 0x89, 0xc2];
        const END_4F2A: [u8; 16] = [0x00, 0xf0, 0x45, 0x09, 0x0c, 0x1a, 0x4c, 0x8b, 0x6c, 0x24, 0x50, 0xe9, 0xdd, 0xfe, 0xff, 0xff];
        const NEW_4F2A_CORE: [u8; 68] = [
            0x31, 0xd2, 0x4d, 0x85, 0xf8, 0x0f, 0x95, 0xc2, 0x31, 0xdb, 0x4c, 0x85, 0x44, 0x24, 0x58, 0x0f,
            0x95, 0xc3, 0x8d, 0x54, 0x5a, 0x08, 0x45, 0x0f, 0xb6, 0xc9, 0x42, 0x8d, 0x14, 0x8a, 0x41, 0x89,
            0xc2, 0xc1, 0xe8, 0x05, 0x41, 0x83, 0xe2, 0x1c, 0xc4, 0xe2, 0x29, 0xf7, 0xd2, 0xc1, 0xe1, 0x04,
            0x4c, 0x8d, 0x0d, 0x89, 0xb1, 0xc4, 0x05, 0x4a, 0x8b, 0x0c, 0x09, 0xf0, 0x09, 0x14, 0x81, 0xe9,
            0x45, 0xff, 0xff, 0xff,
        ];
        let mut old_4f2a = [0u8; 149];
        unsafe {
            std::ptr::copy_nonoverlapping((base + 0x04F2_ADF0) as *const u8, old_4f2a.as_mut_ptr(), 149);
        }
        let r_4f2a_ok = if old_4f2a[..16] == START_4F2A && old_4f2a[133..] == END_4F2A {
            let mut new_4f2a = [0xCCu8; 149];
            new_4f2a[..NEW_4F2A_CORE.len()].copy_from_slice(&NEW_4F2A_CORE);
            unsafe { remono_loader::patch(base + 0x04F2_ADF0, &old_4f2a, &new_4f2a) }.is_ok()
        } else {
            false
        };
        tracing::info!(
            skip_zero_5563 = r_5563.is_ok(),
            coalesce_4f2a = r_4f2a_ok,
            "reMono (LARP_REMONO_COALESCE_LOCK_BITSET): zero-skip (+0x5563da7) & 4->1 lock-or coalesce (+0x4f2adf0)"
        );
    }
    // 9. LARP_REMONO_LOCAL_XCHG_MOV (default ON): replace implicit-LOCK `xchg [rsp+0x58], eax` with plain
    //    `mov [rsp+0x58], eax` on private thread-local stack struct in `0x258b150` (`eax` dead after).
    if env_remono_on("LARP_REMONO_LOCAL_XCHG_MOV", Some("LARP_OPT_LOCAL_XCHG_MOV")) {
        const OLD_4: [u8; 4] = [0x87, 0x44, 0x24, 0x58];
        const NEW_4: [u8; 4] = [0x89, 0x44, 0x24, 0x58];
        let r = unsafe { remono_loader::patch(base + 0x0258_B883, &OLD_4, &NEW_4) };
        tracing::info!(ok = r.is_ok(), "reMono (LARP_REMONO_LOCAL_XCHG_MOV): stack-local xchg -> mov at title+0x258b883");
    }
    // 10. LARP_REMONO_INLINE_HELPERS (default ON): global in-place inlining of tiny un-inlined engine
    //     helpers + stack-spill AVX2 lane-extractors + branchless 128-bit format classifiers (583
    //     statically verified non-overlapping sites in build 1.0.2.1; bit-exact output & flags).
    if env_remono_on("LARP_REMONO_INLINE_HELPERS", Some("LARP_OPT_INLINE_HELPERS")) {
        remono_inline_helpers(base);
    }
    // 11. LARP_REMONO_SCARLETT_W3 (default ON): zero-push leaf fast paths (in a single near code page
    //     so `.pdata` unwinding stays exact on both leaf fast paths and original slow paths) for:
    //     - `0x4b40` (`TITLE_SPINLOCK`, 14,456 callers): uncontended + re-entrant acquire in 0 stack pushes
    //     - `0x4d9d7a0` (857 callers): inlines `0x4d9d8a0`/`0x4d9d8d0` into 10 leaf instructions
    //     - `0x47dc0` (281 callers): zero-push open-address hash probe (5-insn loop)
    //     - `0x4db8000` (25 callers, top of `0x3261fd0`): zero-push single-GS TLS offset getter
    //     - `0x4da2450` (jobs #2): zero-push leaf inlining `0x4da24a0` + deref
    //     plus direct `call 0x4dccb20` (skipping `vzeroupper` + thunk at `0x4dcc93f`) and inlining
    //     all 6 remaining `call 0x4f4b620` (`pause; ret`) spin-wait calls into `pause; nop3`.
    if env_remono_on("LARP_REMONO_SCARLETT_W3", Some("LARP_OPT_SCARLETT_W3")) {
        let skip_pacer_pause = env_remono_on("LARP_REMONO_PACER_YIELD", None);
        remono_scarlett_w3(base, skip_pacer_pause);
    }
    // 12. LARP_REMONO_SCARLETT_W4 (default ON): Wave 4A Scarlett `.exe` hot-function optimizations:
    //     - `0x4da33f0` (jobs #1 title function, 3.05 ms/f): in-place zero-push pure leaf (297B <= 312B)
    //     - `0x4e333f0` (1.40 ms/f): eliminate 4 overlapping YMM stack-spill store-forwarding stalls
    //     - `0x267868e` (1.27 ms/f): `prefetchnta` -> `prefetcht0` (keep hot entity struct in L1/L2)
    //     - `0x4ddab50` (1.14 ms/f): inline 3x `call 0x4ddb0d0` into `mov word ptr [rcx], 0xffff`
    if env_remono_on("LARP_REMONO_SCARLETT_W4", None) {
        remono_scarlett_w4(base);
    }
    // 13. Wave 1 native job replacements & fixed-pool headroom:
    //     - `LARP_REMONO_RECYCLE_BUCKETS` (`+0x55ae100`, `+0x55ae190`): 16-wide AVX2 sparse bucket recyclers
    //     - `LARP_REMONO_SPHERE_SELECT` (`+0x54c03e0`): AVX2+FMA zero-hit skip sphere selector
    //     - `LARP_REMONO_AT_POOL_GROW` (`+0xcc83ec`): 48B fixed pool 20k -> 80k entries
    super::native_jobs::install(blake3_hex, base);
}

/// Applies the 583 statically verified non-overlapping helper inlines and
/// branchless micro-kernel replacements for `LARP_OPT_INLINE_HELPERS`.
///
/// # Safety
/// Caller verified the mapped retail 1.0.2.1 image at `base` before any title
/// threads run; every patch compares exact original bytes first.
fn remono_inline_helpers(base: usize) {
    const PAIRS_E10_350: [u32; 72] = [
        0x0039DDF, 0x0039FAB, 0x0039FC7, 0x003A0A8, 0x006B730, 0x022B928, 0x03B0E10, 0x03B1397,
        0x04470B2, 0x06AB55F, 0x06AB688, 0x076131F, 0x0DD8AAC, 0x0DD8BE5, 0x0DD8C0D, 0x0DD8C4C,
        0x0DD9472, 0x0DD9489, 0x0DD9669, 0x0DDA0C2, 0x0DDA0FA, 0x16F0BB3, 0x16F0DD8, 0x16F0E01,
        0x16F0E3E, 0x16F0E6E, 0x16F13A6, 0x16F1441, 0x16F153D, 0x25D887B, 0x25D8B4F, 0x2BD4DCA,
        0x2BD4DE1, 0x325BACF, 0x326D932, 0x326D94D, 0x32BC11A, 0x35A3D21, 0x35A3E21, 0x35A4A34,
        0x35A4AB6, 0x35A4ADD, 0x35A4AF6, 0x35A4B1B, 0x35A4B34, 0x35A4B59, 0x35A4B7D, 0x35C4DDD,
        0x35D4E5D, 0x4E4B27E, 0x4E4B318, 0x4E4B38B, 0x4E4B3D1, 0x4E4B469, 0x4E4B485, 0x4E4B4A4,
        0x4E4B504, 0x4EE09B7, 0x4EE0A0D, 0x4EE0F1B, 0x4EE0F2D, 0x4EE0F41, 0x4EE0F53, 0x4EE0FEA,
        0x4EE1025, 0x50BA0EC, 0x5310E23, 0x5310E3A, 0x5310E51, 0x5575191, 0x557630F, 0x5576365,
    ];
    const STANDALONE_350: [u32; 145] = [
        0x011758E, 0x03140A3, 0x032D0FD, 0x032D120, 0x032D140, 0x032D15A, 0x032D320, 0x032D59B,
        0x032EDB6, 0x032EDF5, 0x0341F47, 0x07C701C, 0x0864F30, 0x0865121, 0x08746D7, 0x0C27CE4,
        0x0CC861D, 0x0CC86B5, 0x0CE6F42, 0x0CF9FEB, 0x0FA1591, 0x0FA17F2, 0x0FA1A56, 0x0FE8BAE,
        0x10EB294, 0x1183043, 0x118393B, 0x1478206, 0x1478221, 0x1478384, 0x1545D12, 0x1869BE0,
        0x1869BEA, 0x18B6417, 0x18C73B8, 0x1AD8EC6, 0x1BD523B, 0x1BD539E, 0x1BD53C9, 0x1C81B7B,
        0x1CFF1FF, 0x1E1CFD2, 0x1EDD02C, 0x1F6E847, 0x1F8B1CB, 0x1F8B1E0, 0x1F8B2D3, 0x1F8B303,
        0x1FEEB6E, 0x20F3DE4, 0x2477D3A, 0x24790DA, 0x24790F7, 0x2479114, 0x2479131, 0x24B9175,
        0x2577053, 0x257706B, 0x25770B3, 0x25770CB, 0x258E3D1, 0x2594044, 0x27A3C54, 0x27A75B8,
        0x27A794A, 0x27A7DD4, 0x27A8281, 0x27A8423, 0x27A8996, 0x27A8AF0, 0x27A8CC8, 0x27A8E8A,
        0x27A9298, 0x27A9328, 0x27A9E01, 0x27A9F3C, 0x27B0518, 0x27B07C8, 0x27C1B7D, 0x27C66F9,
        0x27C6B37, 0x27C7614, 0x27C7990, 0x27C7A03, 0x2B8EEDA, 0x2DD4A01, 0x2F7FE01, 0x2F803AA,
        0x35F0DC7, 0x35F24D9, 0x35F24F7, 0x35F2620, 0x35F26CD, 0x35F2728, 0x35F278D, 0x35F27F2,
        0x35F2855, 0x35F2BC4, 0x374537A, 0x3997ED7, 0x3997F77, 0x39981C5, 0x3998B79, 0x3AEA6B7,
        0x4042078, 0x40420C2, 0x43F5725, 0x4419CEF, 0x4488BC1, 0x448A1AD, 0x448A221, 0x448A56E,
        0x448B792, 0x44B553B, 0x44B5573, 0x44B55B8, 0x44B5606, 0x44B5647, 0x4AEE785, 0x4DA2333,
        0x4ED889A, 0x4ED8959, 0x4F4A8D6, 0x4FD28B2, 0x4FD28C9, 0x4FFD97A, 0x4FFD992, 0x5042D9F,
        0x504D13E, 0x51EA9E7, 0x524BA68, 0x537D603, 0x537DB7F, 0x53C6370, 0x53C638F, 0x53C6533,
        0x53C6547, 0x53C6562, 0x53C6583, 0x550A5E5, 0x5541588, 0x55416C3, 0x56B2CDF, 0x575B199,
        0x57D6125,
    ];
    const TEST_DB40: [u32; 185] = [
        0x0014ECB, 0x0019D3C, 0x00926AF, 0x009270A, 0x00927BF, 0x009281A, 0x019F9D4, 0x023F6A8,
        0x024184A, 0x0242776, 0x0242BFE, 0x0249EE2, 0x0249F4E, 0x025DB06, 0x02F1626, 0x02F17C6,
        0x02F1896, 0x02F3A16, 0x02F5336, 0x02F6DE0, 0x02F6EC6, 0x02F784B, 0x02F8FE6, 0x02F90D6,
        0x02F9576, 0x02FC656, 0x02FC7A6, 0x02FD0B6, 0x02FDEB6, 0x03B7305, 0x049472A, 0x059AA0B,
        0x059AA80, 0x06638DE, 0x06E1B64, 0x06E1B74, 0x06E4136, 0x06E41B6, 0x06E4236, 0x06E4656,
        0x06F1AAA, 0x0752E4B, 0x07D08E7, 0x07E0DD4, 0x07E0DE1, 0x07E0DF2, 0x07E0DFF, 0x07E0E0C,
        0x07E0E19, 0x0825D70, 0x0825DF0, 0x08D85EC, 0x08E90F6, 0x08E920F, 0x093DF2C, 0x0976833,
        0x098C65F, 0x0BBCC98, 0x0CEBFE1, 0x0CEC035, 0x0E481B9, 0x0F840A9, 0x121F5A4, 0x12EB100,
        0x12EB126, 0x12EB146, 0x12EB166, 0x12EB186, 0x12EB1A6, 0x1421379, 0x153EC11, 0x153EC3A,
        0x16436F3, 0x16437E9, 0x16438AF, 0x16438E1, 0x16D8F56, 0x16D8F8B, 0x197AE0D, 0x19B179C,
        0x19B17C5, 0x208551B, 0x20CC7B0, 0x225ACF0, 0x225AD2C, 0x22B429C, 0x22BF8BA, 0x22BFA29,
        0x22BFDA6, 0x22BFEB7, 0x22C1A1D, 0x22CD7AE, 0x264B643, 0x2A22E21, 0x2B51642, 0x2B66549,
        0x2DBD131, 0x2DBD504, 0x2DBD51E, 0x2DBD6BF, 0x2DBD6D7, 0x2DBDC3A, 0x2DBDC60, 0x2DBDC94,
        0x2E595BC, 0x3034882, 0x3039525, 0x303AC8A, 0x3098FF9, 0x309996E, 0x309B3D7, 0x318080C,
        0x3269028, 0x326A293, 0x3364889, 0x33A96F2, 0x343EA44, 0x343EA54, 0x35A435F, 0x369EEE6,
        0x369EF50, 0x36B12C9, 0x3985486, 0x3985845, 0x3997463, 0x39A49AE, 0x40426EE, 0x438F7FC,
        0x438F84F, 0x4658447, 0x466CEF4, 0x49A9A26, 0x4A66C86, 0x4A67546, 0x4A67DB6, 0x4A67E76,
        0x4B1089A, 0x4C5EE86, 0x4C5F5D8, 0x4C5F645, 0x4D9DB18, 0x4DEBD78, 0x4DEBEB8, 0x4DEC256,
        0x4E3B958, 0x4EDFBAD, 0x4EE0453, 0x4EE04E8, 0x4F1AF19, 0x4F214A8, 0x4F5BF98, 0x4F5C019,
        0x4F80486, 0x4FAFC3D, 0x4FB6FDA, 0x505BAA4, 0x5075122, 0x507515C, 0x5075D98, 0x5075DF8,
        0x5075EF8, 0x50A0DAE, 0x50C0910, 0x5101FC2, 0x515FC57, 0x51D9AAC, 0x521456F, 0x528C442,
        0x528C466, 0x52ED5A3, 0x530D716, 0x53567C1, 0x5410372, 0x5567F83, 0x5575CEB, 0x55943A0,
        0x56B11D6, 0x56D1DF6, 0x5744510, 0x5756626, 0x59BB112, 0x5B1F83E, 0x5B7D88E, 0x5CA2E71,
        0x5D1525C,
    ];
    const TEST_B170: [u32; 137] = [
        0x0035C1B, 0x007B2CE, 0x007CF27, 0x012722F, 0x0127B0D, 0x0219BA6, 0x0261278, 0x0279FF7,
        0x03C94DB, 0x04A778A, 0x050F717, 0x0542B70, 0x0542BAA, 0x0542BFC, 0x0542C12, 0x0629388,
        0x07A8D90, 0x07A903F, 0x081CD59, 0x08E6599, 0x08E65BD, 0x099100D, 0x09A30E5, 0x0A7B385,
        0x0A7B3EE, 0x0BB68F8, 0x0BF20DE, 0x0BF2251, 0x0C40C69, 0x0C40C84, 0x0C40CAE, 0x0C40E53,
        0x0C40E6A, 0x0C58BC6, 0x0D2B068, 0x0D44F1F, 0x0D44FCC, 0x0DF7577, 0x0E12895, 0x0E129D5,
        0x0EE5E85, 0x11AF6B1, 0x11D4233, 0x12B250D, 0x12E60A5, 0x12E60D4, 0x149E7FF, 0x1AC6AE8,
        0x1BE0CD0, 0x1D01ADB, 0x20CD921, 0x20CD953, 0x20F55FE, 0x20F62E5, 0x213D774, 0x213D7B5,
        0x2431ECC, 0x24456C9, 0x244BB4C, 0x2457FEE, 0x245ADF6, 0x24B6610, 0x2AA2EAD, 0x31F4998,
        0x31FA70F, 0x31FC455, 0x320B645, 0x320B655, 0x320B69E, 0x320B6AE, 0x320C824, 0x320C8A2,
        0x320C93F, 0x320C95B, 0x33BD2E7, 0x34309E1, 0x343AD62, 0x348FB91, 0x3622A80, 0x362AC25,
        0x39AA408, 0x3C8E96B, 0x3D19F36, 0x433FF5A, 0x43A723E, 0x43A7274, 0x43A72DC, 0x43A9FAF,
        0x43D396B, 0x43D71E0, 0x4521A60, 0x45241EF, 0x4528365, 0x452C0AA, 0x4532FDF, 0x4B5382F,
        0x4B53880, 0x4C66A38, 0x4DA439A, 0x4DA4432, 0x4DDAE6F, 0x4DDAECB, 0x4DDB147, 0x4DDB807,
        0x4E382A0, 0x4E382DE, 0x4E38486, 0x4E385D7, 0x4E38A92, 0x4E38AE9, 0x4E38B61, 0x4E38D62,
        0x4EA555E, 0x4F926C4, 0x502678B, 0x5026B3B, 0x50BBD59, 0x50BBE09, 0x50BBE74, 0x5122C75,
        0x5123157, 0x51CCA77, 0x51D3C57, 0x52666DA, 0x5266769, 0x526688C, 0x5266917, 0x5297984,
        0x52E4175, 0x535E597, 0x54CEC8E, 0x54CF4F8, 0x54CF53D, 0x5596006, 0x56D8B70, 0x58C5F27,
        0x5B37BA0,
    ];
    const SUBADD_B170: [u32; 3] = [0x003510D, 0x0035180, 0x5026942];
    const SUBADD_E260: [u32; 3] = [0x147F846, 0x147FC02, 0x1480380];
    const VZ_4DCDFC0: [u32; 32] = [
        0x4DCD922, 0x4DCD947, 0x4DCD96C, 0x4DCD991, 0x4DCD9BC, 0x4DCD9E4, 0x4DCDA0C, 0x4DCDA34,
        0x4DCDA8E, 0x4DCDAB6, 0x4DCDADE, 0x4DCDB06, 0x4DCDB31, 0x4DCDB59, 0x4DCDB81, 0x4DCDBA9,
        0x4DCDC03, 0x4DCDC2B, 0x4DCDC53, 0x4DCDC7B, 0x4DCDCA6, 0x4DCDCCE, 0x4DCDCF6, 0x4DCDD1E,
        0x4DCDD78, 0x4DCDDA0, 0x4DCDDC8, 0x4DCDDF0, 0x4DCDE1B, 0x4DCDE43, 0x4DCDE6B, 0x4DCDE93,
    ];

    // (a) 72x `call 0x4da8e10; mov rcx, rax; call 0x4da2350` -> `sub rcx, [rip+disp]; mov rax, rcx; nop3`
    const GPU_BASE_RVA: i64 = 0x075D_F140;
    let mut pairs_ok = 0usize;
    for rva in PAIRS_E10_350 {
        let r = rva as i64;
        let d1 = (0x04DA_8E10_i64 - (r + 5)) as i32;
        let d2 = (0x04DA_2350_i64 - (r + 13)) as i32;
        let mut old = [0u8; 13];
        old[0] = 0xe8;
        old[1..5].copy_from_slice(&d1.to_le_bytes());
        old[5..8].copy_from_slice(&[0x48, 0x89, 0xc1]);
        old[8] = 0xe8;
        old[9..13].copy_from_slice(&d2.to_le_bytes());
        let disp = (GPU_BASE_RVA - (r + 7)) as i32;
        let mut new = [0u8; 13];
        new[0..3].copy_from_slice(&[0x48, 0x2b, 0x0d]);
        new[3..7].copy_from_slice(&disp.to_le_bytes());
        new[7..10].copy_from_slice(&[0x48, 0x89, 0xc8]);
        new[10..13].copy_from_slice(&[0x0f, 0x1f, 0x00]);
        if unsafe { remono_loader::patch(base + rva as usize, &old, &new) }.is_ok() {
            pairs_ok += 1;
        }
    }

    // (b) 145x standalone `call 0x4da2350` (`mov rax, rcx; ret`) -> `mov rax, rcx; nop2`
    let mut standalone_ok = 0usize;
    for rva in STANDALONE_350 {
        let d = (0x04DA_2350_i64 - (rva as i64 + 5)) as i32;
        let mut old = [0u8; 5];
        old[0] = 0xe8;
        old[1..5].copy_from_slice(&d.to_le_bytes());
        const NEW: [u8; 5] = [0x48, 0x89, 0xc8, 0x66, 0x90];
        if unsafe { remono_loader::patch(base + rva as usize, &old, &NEW) }.is_ok() {
            standalone_ok += 1;
        }
    }

    // (c) 185x `call 0x4d9db40; test al, al` -> `test rcx, rcx; setne al; nop` (exact al & ZF)
    let mut db40_ok = 0usize;
    for rva in TEST_DB40 {
        let d = (0x04D9_DB40_i64 - (rva as i64 + 5)) as i32;
        let mut old = [0u8; 7];
        old[0] = 0xe8;
        old[1..5].copy_from_slice(&d.to_le_bytes());
        old[5..7].copy_from_slice(&[0x84, 0xc0]);
        const NEW: [u8; 7] = [0x48, 0x85, 0xc9, 0x0f, 0x95, 0xc0, 0x90];
        if unsafe { remono_loader::patch(base + rva as usize, &old, &NEW) }.is_ok() {
            db40_ok += 1;
        }
    }

    // (d) 137x `call 0x4ddb170; test al, al` -> `cmp cx, -1; setne al` (exact al & ZF)
    let mut b170_ok = 0usize;
    for rva in TEST_B170 {
        let d = (0x04DD_B170_i64 - (rva as i64 + 5)) as i32;
        let mut old = [0u8; 7];
        old[0] = 0xe8;
        old[1..5].copy_from_slice(&d.to_le_bytes());
        old[5..7].copy_from_slice(&[0x84, 0xc0]);
        const NEW: [u8; 7] = [0x66, 0x83, 0xf9, 0xff, 0x0f, 0x95, 0xc0];
        if unsafe { remono_loader::patch(base + rva as usize, &old, &NEW) }.is_ok() {
            b170_ok += 1;
        }
    }

    // (e) 3x `sub rsp, 0x20; call 0x4ddb170; add rsp, 0x20` & 3x `sub rsp, 0x20; call 0x4d9e260; add rsp, 0x20`
    let mut sub_ok = 0usize;
    for rva in SUBADD_B170 {
        let d = (0x04DD_B170_i64 - (rva as i64 + 9)) as i32;
        let mut old = [0u8; 13];
        old[0..4].copy_from_slice(&[0x48, 0x83, 0xec, 0x20]);
        old[4] = 0xe8;
        old[5..9].copy_from_slice(&d.to_le_bytes());
        old[9..13].copy_from_slice(&[0x48, 0x83, 0xc4, 0x20]);
        const NEW: [u8; 13] = [0x66, 0x83, 0xf9, 0xff, 0x0f, 0x95, 0xc0, 0x66, 0x0f, 0x1f, 0x44, 0x00, 0x00];
        if unsafe { remono_loader::patch(base + rva as usize, &old, &NEW) }.is_ok() {
            sub_ok += 1;
        }
    }
    for rva in SUBADD_E260 {
        let d = (0x04D9_E260_i64 - (rva as i64 + 9)) as i32;
        let mut old = [0u8; 13];
        old[0..4].copy_from_slice(&[0x48, 0x83, 0xec, 0x20]);
        old[4] = 0xe8;
        old[5..9].copy_from_slice(&d.to_le_bytes());
        old[9..13].copy_from_slice(&[0x48, 0x83, 0xc4, 0x20]);
        const NEW: [u8; 13] = [0x83, 0xe1, 0xfe, 0x83, 0xf9, 0x10, 0x0f, 0x94, 0xc0, 0x0f, 0x1f, 0x40, 0x00];
        if unsafe { remono_loader::patch(base + rva as usize, &old, &NEW) }.is_ok() {
            sub_ok += 1;
        }
    }

    // (f) Redundant second `call 0x4db8000` in #1 `0x43c4140` hotspot `0x3261fd0` (+0x326205e):
    //     `xmm6` already holds `[rax+0x48]` from the identical call 15 bytes earlier; square `xmm6` directly.
    const OLD_DUP: [u8; 17] = [
        0x48, 0x8b, 0x8e, 0xe0, 0x00, 0x00, 0x00, 0xe8, 0x96, 0x5f, 0xb5, 0x01, 0xc5, 0xca, 0x59, 0x40, 0x48,
    ];
    let mut new_dup = [0x90u8; 17];
    new_dup[0..4].copy_from_slice(&[0xc5, 0xca, 0x59, 0xc6]); // vmulss xmm0, xmm6, xmm6
    let dup_ok = unsafe { remono_loader::patch(base + 0x0326_205E, &OLD_DUP, &new_dup) }.is_ok();

    // (g) 3x stack-spilling AVX2 lane extractors (`0x4dcdfc0` float, `0x3ef2b00`/`0x55cb500` u32)
    //     -> direct indexed load `[rcx + rax*4]` with zero stack frame, zero store-forwarding stall, zero vzeroupper;
    //     plus inline all 32 `vzeroupper; call 0x4dcdfc0` call sites inside `0x4dcd7d0`.
    const OLD_F32_LANE: [u8; 38] = [
        0x55, 0x48, 0x83, 0xec, 0x30, 0x48, 0x8d, 0x6c, 0x24, 0x30, 0x48, 0x83, 0xe4, 0xe0, 0xc5, 0xfc,
        0x28, 0x01, 0x89, 0xd0, 0xc5, 0xfc, 0x29, 0x04, 0x24, 0xc5, 0xfa, 0x10, 0x04, 0x84, 0x48, 0x89,
        0xec, 0x5d, 0xc5, 0xf8, 0x77, 0xc3,
    ];
    let mut new_f32_lane = [0xCCu8; 38];
    new_f32_lane[0..8].copy_from_slice(&[0x89, 0xd0, 0xc5, 0xfa, 0x10, 0x04, 0x81, 0xc3]);
    const OLD_U32_LANE: [u8; 36] = [
        0x55, 0x48, 0x83, 0xec, 0x30, 0x48, 0x8d, 0x6c, 0x24, 0x30, 0x48, 0x83, 0xe4, 0xe0, 0xc5, 0xfc,
        0x28, 0x01, 0x89, 0xd0, 0xc5, 0xfc, 0x29, 0x04, 0x24, 0x8b, 0x04, 0x84, 0x48, 0x89, 0xec, 0x5d,
        0xc5, 0xf8, 0x77, 0xc3,
    ];
    let mut new_u32_lane = [0xCCu8; 36];
    new_u32_lane[0..6].copy_from_slice(&[0x89, 0xd0, 0x8b, 0x04, 0x81, 0xc3]);
    let mut lane_ok = 0usize;
    if unsafe { remono_loader::patch(base + 0x04DC_DFC0, &OLD_F32_LANE, &new_f32_lane) }.is_ok() {
        lane_ok += 1;
    }
    if unsafe { remono_loader::patch(base + 0x03EF_2B00, &OLD_U32_LANE, &new_u32_lane) }.is_ok() {
        lane_ok += 1;
    }
    if unsafe { remono_loader::patch(base + 0x055C_B500, &OLD_U32_LANE, &new_u32_lane) }.is_ok() {
        lane_ok += 1;
    }
    let mut vz_ok = 0usize;
    for rva in VZ_4DCDFC0 {
        let d = (0x04DC_DFC0_i64 - (rva as i64 + 8)) as i32;
        let mut old = [0u8; 8];
        old[0..3].copy_from_slice(&[0xc5, 0xf8, 0x77]);
        old[3] = 0xe8;
        old[4..8].copy_from_slice(&d.to_le_bytes());
        const NEW: [u8; 8] = [0x89, 0xd0, 0xc5, 0xfa, 0x10, 0x04, 0x81, 0x90];
        if unsafe { remono_loader::patch(base + rva as usize, &old, &NEW) }.is_ok() {
            vz_ok += 1;
        }
    }

    // (h) Branchless 128-bit bitmask replacements for format classifiers `0x4d9e230` (41B) and `0x4d9e270` (70B),
    //     eliminating stack frame, jump table, and nested helper calls (clean 64-bit 0/1 return in `rax`).
    const OLD_E230: [u8; 41] = [
        0x56, 0x48, 0x83, 0xec, 0x20, 0x80, 0xe1, 0x7f, 0x0f, 0xb6, 0xf1, 0x89, 0xf1, 0xe8, 0x2e, 0x00,
        0x00, 0x00, 0x84, 0xc0, 0x75, 0x0f, 0x89, 0xf1, 0xe8, 0x13, 0x00, 0x00, 0x00, 0x34, 0x01, 0x48,
        0x83, 0xc4, 0x20, 0x5e, 0xc3, 0x31, 0xc0, 0xeb, 0xf6,
    ];
    const NEW_E230_CORE: [u8; 40] = [
        0x31, 0xc0, 0x83, 0xe1, 0x7f, 0x49, 0xb8, 0xfd, 0x7f, 0x9c, 0x03, 0x00, 0x00, 0x00, 0x00, 0x49,
        0xb9, 0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0xf8, 0xff, 0x83, 0xf9, 0x40, 0x4d, 0x0f, 0x43, 0xc1,
        0x49, 0x0f, 0xa3, 0xc8, 0x0f, 0x92, 0xc0, 0xc3,
    ];
    let mut new_e230 = [0xCCu8; 41];
    new_e230[..NEW_E230_CORE.len()].copy_from_slice(&NEW_E230_CORE);

    const OLD_E270: [u8; 70] = [
        0x56, 0x48, 0x83, 0xec, 0x20, 0x89, 0xce, 0x8d, 0x46, 0xe6, 0x83, 0xf8, 0x40, 0x72, 0x2f, 0x8d,
        0x46, 0xff, 0x83, 0xf8, 0x71, 0x77, 0x10, 0x48, 0x8d, 0x0d, 0x16, 0x12, 0x9b, 0x01, 0x48, 0x63,
        0x04, 0x81, 0x48, 0x01, 0xc8, 0xff, 0xe0, 0x89, 0xf1, 0xe8, 0x22, 0x00, 0x00, 0x00, 0x84, 0xc0,
        0x75, 0x0c, 0x89, 0xf1, 0x48, 0x83, 0xc4, 0x20, 0x5e, 0xe9, 0x22, 0x00, 0x00, 0x00, 0xb0, 0x01,
        0x48, 0x83, 0xc4, 0x20, 0x5e, 0xc3,
    ];
    const NEW_E270_CORE: [u8; 45] = [
        0x31, 0xc0, 0x81, 0xf9, 0x80, 0x00, 0x00, 0x00, 0x73, 0x22, 0x49, 0xb8, 0x02, 0x80, 0x60, 0xfc,
        0xff, 0xff, 0xff, 0xff, 0x49, 0xb9, 0xff, 0xff, 0xff, 0xfb, 0xff, 0xff, 0x07, 0x00, 0x83, 0xf9,
        0x40, 0x4d, 0x0f, 0x43, 0xc1, 0x49, 0x0f, 0xa3, 0xc8, 0x0f, 0x92, 0xc0, 0xc3,
    ];
    let mut new_e270 = [0xCCu8; 70];
    new_e270[..NEW_E270_CORE.len()].copy_from_slice(&NEW_E270_CORE);

    let mut mask_ok = 0usize;
    if unsafe { remono_loader::patch(base + 0x04D9_E230, &OLD_E230, &new_e230) }.is_ok() {
        mask_ok += 1;
    }
    if unsafe { remono_loader::patch(base + 0x04D9_E270, &OLD_E270, &new_e270) }.is_ok() {
        mask_ok += 1;
    }

    tracing::info!(
        pairs_ok,
        standalone_ok,
        db40_ok,
        b170_ok,
        sub_ok,
        dup_ok,
        lane_ok,
        vz_ok,
        mask_ok,
        "reMono (LARP_REMONO_INLINE_HELPERS): inlined 583 tiny helpers, AVX2 lane extractors & branchless format masks"
    );
}

/// Allocates a 4 KiB read-write page within ±1.5 GiB of `base` so 5-byte `E9 rel32`
/// jumps reach between `.text` functions and leaf fast-path trampolines.
fn alloc_near_code_page(base: usize) -> Option<usize> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn VirtualAlloc(at: *const u8, bytes: usize, kind: u32, protect: u32) -> *mut u8;
    }
    const MEM_COMMIT: u32 = 0x1000;
    const MEM_RESERVE: u32 = 0x2000;
    const PAGE_READWRITE: u32 = 0x04;
    const STEP: usize = 64 * 1024;
    const LIMIT: usize = 0x5800_0000; // 1.375 GiB (< 2 GiB signed rel32 reach)
    let aligned = base & !(STEP - 1);
    let mut dist = STEP;
    while dist <= LIMIT {
        for cand in [aligned.wrapping_sub(dist), aligned.wrapping_add(dist)] {
            if cand < 0x10000 {
                continue;
            }
            // SAFETY: OS validates candidate address and returns null if unavailable.
            let p = unsafe { VirtualAlloc(cand as *const _, 4096, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) };
            if !p.is_null() {
                let addr = p as usize;
                if addr.abs_diff(base) <= 0x7000_0000 {
                    return Some(addr);
                }
            }
        }
        dist += STEP;
    }
    None
}

/// Applies Wave 3 Scarlett `.exe` micro-optimizations (`LARP_OPT_SCARLETT_W3`).
fn remono_scarlett_w3(base: usize, skip_pacer_pause: bool) {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn VirtualProtect(addr: *const c_void, size: usize, new_protect: u32, old_protect: *mut u32) -> i32;
        fn FlushInstructionCache(process: *mut c_void, base: *const c_void, size: usize) -> i32;
        fn GetCurrentProcess() -> *mut c_void;
    }
    const PAGE_EXECUTE_READ: u32 = 0x20;

    // 1. Inline the 6 remaining direct `call 0x4f4b620` (`pause; ret`) -> `pause; nop3` (`f3 90 0f 1f 00`).
    //    (The 7th site `0x4ba2` is already replaced by `LARP_OPT_TTAS_SPINLOCK`; `0x0120_72D` is left
    //    intact when `LARP_REMONO_PACER_YIELD` replaces it with a `SwitchToThread` call site.)
    const PAUSE_SITES: [usize; 6] = [
        0x0054_998, 0x0056_232, 0x0120_72D, 0x0C75_49F, 0x2482_C2F, 0x4F4B_604,
    ];
    const PAUSE_NOP3: [u8; 5] = [0xF3, 0x90, 0x0F, 0x1F, 0x00];
    let mut pause_ok = 0usize;
    for rva in PAUSE_SITES {
        if skip_pacer_pause && rva == 0x0120_72D {
            continue;
        }
        let rel = (0x04F4_B620_i64 - (rva as i64 + 5)) as i32;
        let rb = rel.to_le_bytes();
        let old = [0xE8, rb[0], rb[1], rb[2], rb[3]];
        if unsafe { remono_loader::patch(base + rva, &old, &PAUSE_NOP3) }.is_ok() {
            pause_ok += 1;
        }
    }

    // 2. At `0x4dcc93f` inside `0x4dcc8f0`: `vzeroupper; call 0x4dccae0` (which only jumps to
    //    `0x4dccb20` without touching XMM/YMM) -> `call 0x4dccb20; nop3`.
    const OLD_DCC93F: [u8; 8] = [0xC5, 0xF8, 0x77, 0xE8, 0x99, 0x01, 0x00, 0x00];
    const NEW_DCC93F: [u8; 8] = [0xE8, 0xDC, 0x01, 0x00, 0x00, 0x0F, 0x1F, 0x00];
    let dcc_ok = unsafe { remono_loader::patch(base + 0x04DC_C93F, &OLD_DCC93F, &NEW_DCC93F) }.is_ok();

    // 3. Leaf fast-path trampolines in a single near executable page (no `.pdata` entry => Windows
    //    ABI treats the fast path as a leaf function; rare slow paths restore the displaced prolog
    //    instructions and jump into `entry + 5` with exact `.pdata` unwinding state).
    let Some(page) = alloc_near_code_page(base) else {
        tracing::warn!("reMono (LARP_REMONO_SCARLETT_W3): could not allocate near code page; leaf stubs skipped");
        return;
    };
    let tls_index = remono_loader::title_tls_index().unwrap_or(0);
    let Some(tls_disp) = tls_index.checked_mul(8) else {
        tracing::warn!(tls_index, "reMono (LARP_REMONO_SCARLETT_W3): title TLS index overflow");
        return;
    };
    let tls_disp_le = tls_disp.to_le_bytes();
    let teb_val_off: Option<u32> = None;

    // Verified assembler output (`w3b_stubs.s`):
    // - `0x4b40` (TITLE_SPINLOCK, 14,456 callers): 94B, `tls_disp32` at [12..16], tail jmp rel32 at [90..94] -> `base + 0x4b45`.
    let mut stub_4b40: [u8; 94] = [
        0x65, 0x48, 0x8b, 0x04, 0x25, 0x58, 0x00, 0x00, 0x00, 0x48, 0x8b, 0x80, 0x78, 0x56, 0x34, 0x12,
        0x8b, 0x90, 0x54, 0x14, 0x00, 0x00, 0x83, 0xfa, 0xff, 0x74, 0x39, 0x4c, 0x8b, 0x01, 0x48, 0xb8,
        0x00, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff, 0xff, 0x49, 0x39, 0xc0, 0x75, 0x1a, 0x49, 0x89, 0xd1,
        0x49, 0xc1, 0xe1, 0x20, 0x49, 0x83, 0xc9, 0x01, 0xf0, 0x4c, 0x0f, 0xb1, 0x09, 0x75, 0x15, 0xc7,
        0x41, 0x10, 0x01, 0x00, 0x00, 0x00, 0xc3, 0x49, 0xc1, 0xe8, 0x20, 0x41, 0x39, 0xd0, 0x75, 0x04,
        0xff, 0x41, 0x10, 0xc3, 0x41, 0x57, 0x41, 0x56, 0x56, 0xe9, 0x00, 0x00, 0x00, 0x00,
    ];
    // - `0x4d9d7a0` (857 callers): 39B pure leaf.
    const STUB_4D9D7A0: [u8; 39] = [
        0x31, 0xc0, 0x66, 0x85, 0xc9, 0x78, 0x1f, 0x0f, 0xb7, 0xca, 0xf6, 0xc1, 0x01, 0x75, 0x0e, 0x83,
        0xf9, 0x7c, 0x0f, 0x92, 0xc0, 0xd1, 0xe9, 0x83, 0xe1, 0x01, 0x09, 0xc8, 0xc3, 0x81, 0xf9, 0x00,
        0x04, 0x00, 0x00, 0x0f, 0x92, 0xc0, 0xc3,
    ];
    // - `0x47dc0` (281 callers): 105B pure leaf hash probe.
    const STUB_47DC0: [u8; 105] = [
        0x83, 0x79, 0x1c, 0x00, 0x74, 0x3a, 0x83, 0xfa, 0xff, 0x74, 0x57, 0x44, 0x8b, 0x49, 0x18, 0x45,
        0x85, 0xc9, 0x74, 0x4e, 0x48, 0x8b, 0x41, 0x20, 0x41, 0xff, 0xc9, 0x44, 0x89, 0xc9, 0x21, 0xd1,
        0x44, 0x8b, 0x14, 0xc8, 0x41, 0x39, 0xd2, 0x74, 0x0d, 0x41, 0x83, 0xfa, 0xff, 0x74, 0x33, 0xff,
        0xc1, 0x44, 0x21, 0xc9, 0xeb, 0xea, 0x8b, 0x54, 0xc8, 0x04, 0xb0, 0x01, 0x41, 0x89, 0x10, 0xc3,
        0x0f, 0xb7, 0x41, 0x6c, 0x83, 0xf8, 0x01, 0x75, 0x15, 0x85, 0xd2, 0x74, 0x18, 0x48, 0x8b, 0x49,
        0x28, 0x31, 0xc0, 0x39, 0x51, 0x1c, 0xba, 0x00, 0x00, 0x00, 0x00, 0x74, 0xdd, 0xc3, 0x39, 0xd0,
        0x77, 0xd8, 0x31, 0xc0, 0xc3, 0x31, 0xd2, 0xeb, 0xd1,
    ];
    // - `0x4db8000` (25 callers, top of `0x3261fd0`): 60B, `tls_disp32` at [12..16], tail jmp rel32 at [56..60] -> `base + 0x4db8005`.
    //   `0x6e08b2c` is verified PE `TLS.AddressOfIndex`, zeroed by `remono_loader::tls::redirect`, so
    //   `[gs:[0x58] + title_tls_index * 8]` is the exact title static TLS block for both checks.
    let mut stub_4db8000: [u8; 60] = [
        0x65, 0x48, 0x8b, 0x14, 0x25, 0x58, 0x00, 0x00, 0x00, 0x48, 0x8b, 0x92, 0x78, 0x56, 0x34, 0x12,
        0x80, 0x7a, 0x08, 0x00, 0x74, 0x1c, 0x48, 0x89, 0xc8, 0x4c, 0x8d, 0x91, 0xb0, 0x02, 0x00, 0x00,
        0x48, 0x05, 0x40, 0x01, 0x00, 0x00, 0xf6, 0x82, 0xd8, 0x12, 0x00, 0x00, 0x06, 0x49, 0x0f, 0x45,
        0xc2, 0xc3, 0x56, 0x48, 0x83, 0xec, 0x20, 0xe9, 0x00, 0x00, 0x00, 0x00,
    ];
    // - `0x4da2450` (jobs #2 hotspot, 1.97 ms/f): 68B pure leaf inlining `0x4da24a0` + deref `[rax]`
    //   with zero stack frame and zero nested call/ret.
    const STUB_4DA2450: [u8; 68] = [
        0x89, 0xd0, 0x25, 0xff, 0xff, 0x3f, 0x00, 0x3d, 0xff, 0xff, 0x3f, 0x00, 0x74, 0x29, 0x48, 0x8b,
        0x51, 0x60, 0x41, 0x89, 0xc0, 0x41, 0xc1, 0xe8, 0x03, 0x42, 0x0f, 0xb6, 0x14, 0x02, 0x41, 0x89,
        0xc0, 0x41, 0x83, 0xe0, 0x07, 0x44, 0x0f, 0xa3, 0xc2, 0x73, 0x13, 0x0f, 0xaf, 0x41, 0x40, 0x48,
        0x03, 0x41, 0x38, 0x48, 0x8b, 0x00, 0xc3, 0xb8, 0xff, 0xff, 0xff, 0xff, 0xeb, 0xd0, 0x31, 0xc0,
        0x48, 0x8b, 0x00, 0xc3,
    ];

    // Layout 16-byte-aligned stubs inside our near 4 KiB page.
    let off_4b40 = 0usize;
    let off_7a0 = 0x80usize;
    let off_7dc0 = 0xC0usize;
    let off_b8000 = 0x140usize;
    let off_a2450 = 0x180usize;

    let rel32 = |from_end: usize, to: usize| -> Option<[u8; 4]> {
        i32::try_from(to as i64 - from_end as i64).ok().map(i32::to_le_bytes)
    };

    if let Some(teb_off) = teb_val_off {
        // Direct single-load TEB.TlsSlots (`mov rax, gs:[teb_off]` + 7B NOP) instead of
        // `mov rax, gs:[0x58]; mov rax, [rax + tls_disp]`, exact same 16-byte prefix.
        let teb_le = teb_off.to_le_bytes();
        stub_4b40[5..9].copy_from_slice(&teb_le);
        stub_4b40[9..16].copy_from_slice(&[0x0F, 0x1F, 0x80, 0x00, 0x00, 0x00, 0x00]);
        stub_4db8000[5..9].copy_from_slice(&teb_le);
        stub_4db8000[9..16].copy_from_slice(&[0x0F, 0x1F, 0x80, 0x00, 0x00, 0x00, 0x00]);
    } else {
        stub_4b40[12..16].copy_from_slice(&tls_disp_le);
        stub_4db8000[12..16].copy_from_slice(&tls_disp_le);
    }
    let Some(back_4b40) = rel32(page + off_4b40 + 94, base + 0x0000_4B45) else { return };
    stub_4b40[90..94].copy_from_slice(&back_4b40);

    let Some(back_b8000) = rel32(page + off_b8000 + 60, base + 0x04DB_8005) else { return };
    stub_4db8000[56..60].copy_from_slice(&back_b8000);

    // SAFETY: `page` is a freshly committed 4 KiB RW page we own exclusively; flips to RX before patching targets.
    unsafe {
        std::ptr::write_bytes(page as *mut u8, 0xCC, 4096);
        std::ptr::copy_nonoverlapping(stub_4b40.as_ptr(), (page + off_4b40) as *mut u8, stub_4b40.len());
        std::ptr::copy_nonoverlapping(STUB_4D9D7A0.as_ptr(), (page + off_7a0) as *mut u8, STUB_4D9D7A0.len());
        std::ptr::copy_nonoverlapping(STUB_47DC0.as_ptr(), (page + off_7dc0) as *mut u8, STUB_47DC0.len());
        std::ptr::copy_nonoverlapping(stub_4db8000.as_ptr(), (page + off_b8000) as *mut u8, stub_4db8000.len());
        std::ptr::copy_nonoverlapping(STUB_4DA2450.as_ptr(), (page + off_a2450) as *mut u8, STUB_4DA2450.len());
        let mut old = 0u32;
        if VirtualProtect(page as *const _, 4096, PAGE_EXECUTE_READ, &mut old) == 0 {
            tracing::warn!("reMono (LARP_REMONO_SCARLETT_W3): VirtualProtect RX failed");
            return;
        }
        FlushInstructionCache(GetCurrentProcess(), page as *const _, 4096);
    }

    let install_jmp = |rva: usize, orig: &[u8; 5], dst: usize| -> bool {
        let Some(rb) = rel32(base + rva + 5, dst) else { return false };
        let jmp = [0xE9, rb[0], rb[1], rb[2], rb[3]];
        unsafe { remono_loader::patch(base + rva, orig, &jmp) }.is_ok()
    };

    let lock_ok = install_jmp(0x0000_4B40, &[0x41, 0x57, 0x41, 0x56, 0x56], page + off_4b40);
    let slot_ok = install_jmp(0x04D9_D7A0, &[0x56, 0x48, 0x83, 0xEC, 0x30], page + off_7a0);
    let hash_ok = install_jmp(0x0004_7DC0, &[0x56, 0x83, 0x79, 0x1C, 0x00], page + off_7dc0);
    let tls_ok = install_jmp(0x04DB_8000, &[0x56, 0x48, 0x83, 0xEC, 0x20], page + off_b8000);
    let get_ok = install_jmp(0x04DA_2450, &[0x48, 0x83, 0xEC, 0x28, 0xE8], page + off_a2450);

    tracing::info!(
        tls_index,
        lock_ok,
        slot_ok,
        hash_ok,
        tls_ok,
        get_ok,
        dcc_ok,
        pause_ok,
        "reMono (LARP_REMONO_SCARLETT_W3): leaf fast paths (0x4b40/0x4d9d7a0/0x47dc0/0x4db8000/0x4da2450) + dcc93f + pause inline"
    );
}

/// Verified assembled in-place zero-push leaf replacement for `0x4da33f0`
/// (297 bytes <= 312-byte body), with exact RIP displacements to retail 1.0.2.1
/// globals `0x0752_89AC`, `0x0752_89B0`, and `0x0752_89A0`.
const CODE_4DA33F0: [u8; 297] = [
    0x39, 0x0d, 0xb6, 0x55, 0x78, 0x02, 0x0f, 0x86, 0xfd, 0x00, 0x00, 0x00, 0x4c, 0x8b, 0x15, 0xad,
    0x55, 0x78, 0x02, 0x89, 0xc9, 0x48, 0x8d, 0x0c, 0x49, 0x4d, 0x8d, 0x14, 0xca, 0x41, 0x0f, 0xb6,
    0x4a, 0x14, 0xf6, 0xc1, 0x01, 0x0f, 0x84, 0xd2, 0x00, 0x00, 0x00, 0x41, 0x8b, 0x02, 0x45, 0x8b,
    0x5a, 0x04, 0x48, 0xc1, 0xe0, 0x05, 0x48, 0x03, 0x05, 0x73, 0x55, 0x78, 0x02, 0x49, 0xc1, 0xe3,
    0x06, 0x4c, 0x03, 0x58, 0x08, 0x41, 0x8b, 0x42, 0x0c, 0x41, 0x88, 0xca, 0x41, 0x80, 0xe2, 0x06,
    0x41, 0x80, 0xfa, 0x02, 0x74, 0x72, 0x48, 0xc1, 0xe0, 0x05, 0x49, 0x03, 0x43, 0x18, 0xf6, 0xc1,
    0x02, 0x75, 0x45, 0xf6, 0xc1, 0x08, 0x75, 0x46, 0x44, 0x8b, 0x50, 0x04, 0x44, 0x89, 0x12, 0x44,
    0x8b, 0x50, 0x08, 0x45, 0x89, 0x10, 0x44, 0x8b, 0x50, 0x0c, 0x4c, 0x8b, 0x5c, 0x24, 0x30, 0x45,
    0x89, 0x13, 0x44, 0x8b, 0x50, 0x10, 0x4c, 0x8b, 0x5c, 0x24, 0x38, 0x45, 0x89, 0x13, 0x44, 0x8b,
    0x50, 0x14, 0x45, 0x89, 0x11, 0x4c, 0x8b, 0x5c, 0x24, 0x28, 0x31, 0xd2, 0xf6, 0xc1, 0x02, 0x75,
    0x03, 0x8b, 0x50, 0x1c, 0x41, 0x89, 0x13, 0xc3, 0x44, 0x8b, 0x50, 0x04, 0xeb, 0x06, 0x41, 0xba,
    0x00, 0x00, 0x80, 0x3f, 0x44, 0x89, 0x12, 0x45, 0x89, 0x10, 0x44, 0x8b, 0x50, 0x0c, 0x4c, 0x8b,
    0x5c, 0x24, 0x30, 0x45, 0x89, 0x13, 0xeb, 0xbe, 0x49, 0x8b, 0x4b, 0x08, 0x48, 0xc1, 0xe0, 0x04,
    0x44, 0x8b, 0x54, 0x01, 0x04, 0x44, 0x89, 0x12, 0x45, 0x89, 0x10, 0x31, 0xd2, 0x41, 0x89, 0x11,
    0x4c, 0x8b, 0x5c, 0x24, 0x28, 0x41, 0x89, 0x13, 0x8b, 0x44, 0x01, 0x08, 0x4c, 0x8b, 0x5c, 0x24,
    0x30, 0x41, 0x89, 0x03, 0x4c, 0x8b, 0x5c, 0x24, 0x38, 0x41, 0x89, 0x03, 0xc3, 0x31, 0xc0, 0x4c,
    0x8b, 0x5c, 0x24, 0x38, 0x41, 0x89, 0x03, 0xeb, 0x05, 0xb8, 0x00, 0x00, 0x80, 0x3f, 0x89, 0x02,
    0x41, 0x89, 0x00, 0x31, 0xc0, 0x41, 0x89, 0x01, 0x4c, 0x8b, 0x5c, 0x24, 0x28, 0x41, 0x89, 0x03,
    0x4c, 0x8b, 0x5c, 0x24, 0x30, 0x41, 0x89, 0x03, 0xc3,
];

/// Applies Wave 4A Scarlett `.exe` micro-optimizations (`LARP_REMONO_SCARLETT_W4`).
fn remono_scarlett_w4(base: usize) {
    // 1. `0x4da33f0` (jobs #1 title hotspot, 3.05 ms/f): in-place zero-push pure leaf (312B body).
    const ORIG_4DA_START16: [u8; 16] = [
        0x41, 0x56, 0x56, 0x57, 0x55, 0x53, 0x4c, 0x8b, 0x5c, 0x24, 0x58, 0x48, 0x8b, 0x44, 0x24, 0x50,
    ];
    const ORIG_4DA_END16: [u8; 16] = [
        0x89, 0x3a, 0x41, 0x89, 0x38, 0x8b, 0x56, 0x0c, 0x41, 0x89, 0x13, 0xe9, 0x69, 0xff, 0xff, 0xff,
    ];
    let mut old_4da = [0u8; 312];
    unsafe {
        std::ptr::copy_nonoverlapping((base + 0x04DA_33F0) as *const u8, old_4da.as_mut_ptr(), 312);
    }
    let fn4da_ok = if old_4da[..16] == ORIG_4DA_START16 && old_4da[296..] == ORIG_4DA_END16 {
        let mut new_4da = [0xCCu8; 312];
        new_4da[..CODE_4DA33F0.len()].copy_from_slice(&CODE_4DA33F0);
        unsafe { remono_loader::patch(base + 0x04DA_33F0, &old_4da, &new_4da) }.is_ok()
    } else {
        false
    };

    // 2. `0x4e333f0` (1.40 ms/f): eliminate 3 overlapping YMM stack-spill store-forwarding stalls
    //    (`[rsp+0x40]` + `[rsp+0x30]` 32B stores followed immediately by 16B loads from `[rsp+0x30..0x50]`)
    //    with direct `vmovups xmm` loads. For sites 1 & 2, cold fallback branches jump directly into
    //    the stack-reload tail (`0x4e3354a`, `0x4e3379c`, `0x4e337a1`), so we patch ONLY the 24-byte
    //    spill prefix and emit a 2-byte `jmp` over the untouched reload block (`+0x16`). Site 4 has
    //    no incoming mid-jumps and is replaced directly across all 36 bytes.
    const E33_OLD_1: [u8; 24] = [
        0xc5, 0xfc, 0x10, 0x44, 0x08, 0x30, 0xc5, 0xfc, 0x10, 0x4c, 0x08, 0x40,
        0xc5, 0xfc, 0x11, 0x4c, 0x24, 0x40, 0xc5, 0xfc, 0x11, 0x44, 0x24, 0x30,
    ];
    // vmovups xmm10/xmm9/xmm11, [rax+rcx+0x30/0x40/0x50]; jmp +0x16 (skips 4 NOPs + 18B untouched reload -> 0x4e3355c)
    const E33_NEW_1: [u8; 20] = [
        0xc5, 0x78, 0x10, 0x54, 0x08, 0x30, 0xc5, 0x78, 0x10, 0x4c, 0x08, 0x40,
        0xc5, 0x78, 0x10, 0x5c, 0x08, 0x50, 0xeb, 0x16,
    ];
    const E33_OLD_2: [u8; 24] = [
        0xc5, 0xfc, 0x10, 0x44, 0x08, 0x30, 0xc5, 0xfc, 0x10, 0x4c, 0x08, 0x40,
        0xc5, 0xfc, 0x11, 0x4c, 0x24, 0x40, 0xc5, 0xfc, 0x11, 0x44, 0x24, 0x30,
    ];
    // vmovups xmm10/xmm9, [rax+rcx+0x30/0x40]; mov r15, [rsp+0x20]; jmp +0x16 (skips 5 NOPs + 17B untouched reload -> 0x4e337ad)
    const E33_NEW_2: [u8; 19] = [
        0xc5, 0x78, 0x10, 0x54, 0x08, 0x30, 0xc5, 0x78, 0x10, 0x4c, 0x08, 0x40,
        0x4c, 0x8b, 0x7c, 0x24, 0x20, 0xeb, 0x16,
    ];
    const E33_OLD_4: [u8; 36] = [
        0xc5, 0xfc, 0x10, 0x44, 0x08, 0x30, 0xc5, 0xfc, 0x10, 0x4c, 0x08, 0x40, 0xc5, 0xfc, 0x11, 0x4c,
        0x24, 0x40, 0xc5, 0xfc, 0x11, 0x44, 0x24, 0x30, 0xc5, 0x78, 0x28, 0x54, 0x24, 0x30, 0xc5, 0x78,
        0x28, 0x4c, 0x24, 0x40,
    ];
    const E33_NEW_4: [u8; 12] = [
        0xc5, 0x78, 0x10, 0x54, 0x08, 0x30, 0xc5, 0x78, 0x10, 0x4c, 0x08, 0x40,
    ];

    let patch_nop_pad = |rva: usize, old: &[u8], core: &[u8]| -> bool {
        let mut buf = vec![0x90u8; old.len()];
        buf[..core.len()].copy_from_slice(core);
        unsafe { remono_loader::patch(base + rva, old, &buf) }.is_ok()
    };
    let mut e33_ok = 0usize;
    if patch_nop_pad(0x04E3_3532, &E33_OLD_1, &E33_NEW_1) { e33_ok += 1; }
    if patch_nop_pad(0x04E3_3784, &E33_OLD_2, &E33_NEW_2) { e33_ok += 1; }
    if patch_nop_pad(0x04E3_3BCD, &E33_OLD_4, &E33_NEW_4) { e33_ok += 1; }

    // 3. `0x267868e` inside `0x2678660` (1.27 ms/f): `prefetchnta [rax+0x20]` -> `prefetcht0 [rax+0x20]`.
    let pfetch_ok = unsafe {
        remono_loader::patch(base + 0x0267_868E, &[0x0f, 0x18, 0x40, 0x20], &[0x0f, 0x18, 0x48, 0x20])
    }.is_ok();

    // 4. `0x4ddab50` (1.14 ms/f): 3x `call 0x4ddb0d0` (where `rax` is immediately overwritten after
    //    every call) -> `mov word ptr [rcx], 0xffff` (exact 5B).
    const MOV_FFFF: [u8; 5] = [0x66, 0xc7, 0x01, 0xff, 0xff];
    const DD_SITES: [(usize, [u8; 5]); 3] = [
        (0x04DD_AB8D, [0xe8, 0x3e, 0x05, 0x00, 0x00]),
        (0x04DD_ABCB, [0xe8, 0x00, 0x05, 0x00, 0x00]),
        (0x04DD_ABF1, [0xe8, 0xda, 0x04, 0x00, 0x00]),
    ];
    let mut dd_ok = 0usize;
    for (rva, old) in DD_SITES {
        if unsafe { remono_loader::patch(base + rva, &old, &MOV_FFFF) }.is_ok() {
            dd_ok += 1;
        }
    }

    tracing::info!(
        fn4da_ok,
        e33_ok,
        pfetch_ok,
        dd_ok,
        "reMono (LARP_REMONO_SCARLETT_W4): 0x4da33f0 leaf + 0x4e333f0 YMM spill fix + 0x267868e prefetcht0 + 0x4ddab50 inline"
    );
}

#[cfg(test)]
mod tests {
    /// Exhaustive algebraic verification for `LARP_OPT_DAG_AVX2_SPARSE`:
    /// checks all 256 (7-bit counter, mask) states for bit-exact equivalence
    /// of both `+1` (`0x4e53ef0`) and `-1` (`0x4e53ad0`) bit-sliced kernels.
    #[test]
    fn dag_bitsliced_add_and_sub_patches_are_bit_exact() {
        for count in 0u8..128 {
            for m in 0u8..=1 {
                let b: [u8; 7] = std::array::from_fn(|i| (count >> i) & 1);
                let nz_in = u8::from(count != 0);

                // Original 0x4e53ef0 (+1)
                let mut orig_add = b;
                let mut carry = m;
                let mut orig_add_nz = 0u8;
                for i in 0..6 {
                    let s = orig_add[i] ^ carry;
                    carry &= orig_add[i];
                    orig_add[i] = s;
                    orig_add_nz |= s;
                }
                orig_add[6] ^= carry;
                orig_add_nz |= orig_add[6];

                // Patched 0x4e53ef0 (sparse zero-skip + zero-carry fast path)
                let mut new_add = b;
                let new_add_nz = if m == 0 {
                    nz_in
                } else {
                    let s0 = new_add[0] ^ m;
                    let mut c = new_add[0] & m;
                    new_add[0] = s0;
                    if c == 0 {
                        nz_in | s0
                    } else {
                        let mut nz = s0;
                        for i in 1..6 {
                            let s = new_add[i] ^ c;
                            c &= new_add[i];
                            new_add[i] = s;
                            nz |= s;
                        }
                        new_add[6] ^= c;
                        nz | new_add[6]
                    }
                };
                assert_eq!((new_add, new_add_nz), (orig_add, orig_add_nz), "add count={count} m={m}");

                // Original 0x4e53ad0 (-1 via full-adder + 0b1111111)
                let mut orig_sub = b;
                let s0 = orig_sub[0] ^ m;
                let mut c = orig_sub[0] & m;
                orig_sub[0] = s0;
                let mut orig_sub_nz = s0;
                for i in 1..6 {
                    let t = orig_sub[i] ^ m;
                    let a = orig_sub[i] & m;
                    let s = t ^ c;
                    c = (t & c) | a;
                    orig_sub[i] = s;
                    orig_sub_nz |= s;
                }
                orig_sub[6] = (c ^ orig_sub[6]) ^ m;
                orig_sub_nz |= orig_sub[6];

                // Patched 0x4e53ad0 (sparse zero-skip + vandnps half-subtractor)
                let mut new_sub = b;
                let new_sub_nz = if m == 0 {
                    nz_in
                } else {
                    let s0 = new_sub[0] ^ m;
                    let mut borrow = (!new_sub[0] & 1) & m;
                    new_sub[0] = s0;
                    let mut nz = s0;
                    for i in 1..6 {
                        let s = new_sub[i] ^ borrow;
                        borrow = (!new_sub[i] & 1) & borrow;
                        new_sub[i] = s;
                        nz |= s;
                    }
                    new_sub[6] ^= borrow;
                    nz | new_sub[6]
                };
                assert_eq!((new_sub, new_sub_nz), (orig_sub, orig_sub_nz), "sub count={count} m={m}");
            }
        }
    }

    /// Exhaustive verification for `LARP_OPT_INLINE_HELPERS` 128-bit bitmask
    /// format classifiers (`0x4d9e230` & `0x4d9e270`) against the original
    /// `0x4d9e260` / `0x4d9e270` / `0x4d9e230` logic across `0..=512` & `u32::MAX`.
    #[test]
    fn format_classifier_bitmasks_are_exact() {
        const E230_LO: u64 = 0x0000_0000_039C_7FFD;
        const E230_HI: u64 = 0xFFF8_0000_0400_0000;
        const E270_LO: u64 = 0xFFFF_FFFF_FC60_8002;
        const E270_HI: u64 = 0x0007_FFFF_FBFF_FFFF;

        let mask_test = |lo: u64, hi: u64, x: u32| -> bool {
            let word = if x < 64 { lo } else { hi };
            ((word >> (x & 63)) & 1) != 0
        };
        let orig_e260 = |x: u32| (x & !1) == 0x10;
        let orig_e270 = |x: u32| -> bool {
            if x >= 128 {
                return false;
            }
            if x.wrapping_sub(26) < 64 {
                return true;
            }
            // Jump-table + fallback (`0x4d9e2c0` 91..=98, `0x4d9e2d0` 99..=106):
            // true for {1, 15, 21, 22, 26..=89, 91..=114}
            matches!(x, 1 | 15 | 21 | 22 | 26..=89 | 91..=114)
        };
        let orig_e230 = |x: u32| -> bool {
            let c = x & 0x7f;
            !orig_e270(c) && !orig_e260(c)
        };

        for x in (0u32..=512).chain([u32::MAX - 1, u32::MAX]) {
            let fast_e270 = x < 128 && mask_test(E270_LO, E270_HI, x);
            let fast_e230 = mask_test(E230_LO, E230_HI, x & 0x7f);
            assert_eq!(fast_e270, orig_e270(x), "0x4d9e270 mismatch at x={x}");
            assert_eq!(fast_e230, orig_e230(x), "0x4d9e230 mismatch at x={x}");
        }
        // Complement invariant over 0..128: E230 | E270 | E260 covers all 128 values disjointly.
        assert_eq!(E230_LO | E270_LO | 0x0003_0000, u64::MAX);
        assert_eq!(E230_LO & E270_LO, 0);
        assert_eq!(E230_HI | E270_HI, u64::MAX);
        assert_eq!(E230_HI & E270_HI, 0);
    }

    /// Exhaustive algebraic verification for `LARP_OPT_SCARLETT_W3` (`0x4d9d7a0`
    /// inlining `0x4d9d8a0` and `0x4d9d8d0`) across every 16-bit `dx` and sign of `cx`.
    #[test]
    fn scarlett_w3_4d9d7a0_is_bit_exact() {
        let orig_4d9d8a0 = |cx: u32| -> u32 {
            let eax = (cx as i16) as i32 as u32;
            let even = (cx & 1) == 0;
            let q = (eax >> 2) as u16;
            if even && q < 0x1f { u32::from(q) } else { u32::MAX }
        };
        let orig_4d9d8d0 = |cx: u32| -> u32 {
            let eax = (cx as i16) as i32 as u32;
            let q = (eax >> 2) as u16;
            let r8 = if q < 0x100 { u32::from(q) } else { u32::MAX };
            if (cx & 1) != 0 { r8 } else { u32::MAX }
        };
        let orig_4d9d7a0 = |cx: i16, dx: u32| -> u8 {
            if cx < 0 {
                return 0;
            }
            if (dx & 1) == 0 {
                let tmp = orig_4d9d8a0(dx);
                let al = u8::from(tmp < 0x1f);
                let bit = ((dx & 2) >> 1) as u8;
                al | bit
            } else {
                let tmp = orig_4d9d8d0(dx);
                u8::from(tmp < 0x100)
            }
        };
        let fast_4d9d7a0 = |cx: i16, dx: u32| -> u8 {
            if cx < 0 {
                return 0;
            }
            let d = dx as u16 as u32;
            if (d & 1) == 0 {
                u8::from(d < 0x7c) | (((d >> 1) & 1) as u8)
            } else {
                u8::from(d < 0x400)
            }
        };
        for cx in [-32768i16, -1, 0, 1, 32767] {
            for dx in 0u32..=65535 {
                assert_eq!(fast_4d9d7a0(cx, dx), orig_4d9d7a0(cx, dx), "cx={cx} dx={dx:#x}");
                // Verify upper 16 bits of dx have no effect.
                let dx_hi = dx | 0xDEAD_0000;
                assert_eq!(fast_4d9d7a0(cx, dx_hi), orig_4d9d7a0(cx, dx_hi), "cx={cx} dx={dx_hi:#x}");
            }
        }
    }

    /// Structural & branch verification for `LARP_REMONO_SCARLETT_W4` (`0x4da33f0`
    /// zero-push pure leaf): validates RIP-relative target RVAs, body budget,
    /// and bit-exact output equivalence across all 16 flag combinations + OOB.
    #[test]
    fn scarlett_w4_4da33f0_rvas_and_branches_are_exact() {
        assert!(super::CODE_4DA33F0.len() <= 312);
        let d1 = i32::from_le_bytes(super::CODE_4DA33F0[2..6].try_into().unwrap()) as i64;
        let d2 = i32::from_le_bytes(super::CODE_4DA33F0[0x0f..0x13].try_into().unwrap()) as i64;
        let d3 = i32::from_le_bytes(super::CODE_4DA33F0[0x39..0x3d].try_into().unwrap()) as i64;
        assert_eq!(0x04DA_33F0_i64 + 0x06 + d1, 0x0752_89AC);
        assert_eq!(0x04DA_33F0_i64 + 0x13 + d2, 0x0752_89B0);
        assert_eq!(0x04DA_33F0_i64 + 0x3d + d3, 0x0752_89A0);

        const ONE: u32 = 0x3f80_0000;
        const SENTINEL: u32 = 0xDEAD_BEEF;
        // Sample entry words: [w4, w8, wc, w10, w14, w1c] and mode2 [m4, m8]
        let (w4, w8, wc, w10, w14, w1c) = (0x1111, 0x2222, 0x3333, 0x4444, 0x5555, 0x6666);
        let (m4, m8) = (0x7777, 0x8888);

        // Reference state transition directly from original 0x4da33f0 CFG.
        let orig = |oob: bool, flags: u8| -> [u32; 6] {
            let mut out = [SENTINEL; 6]; // [rdx, r8, r9, out_f(rsp+28), out_c(rsp+30), out_d(rsp+38)]
            if oob {
                out[0] = ONE; out[1] = ONE; out[2] = 0; out[3] = 0; out[4] = 0;
                return out;
            }
            if (flags & 1) == 0 {
                return [0; 6];
            }
            if (flags & 6) == 2 {
                return [m4, m4, 0, 0, m8, m8];
            }
            if (flags & 2) != 0 {
                out[0] = w4; out[1] = w4; out[4] = wc; out[5] = wc;
            } else if (flags & 8) != 0 {
                out[0] = ONE; out[1] = ONE; out[4] = wc; out[5] = wc;
            } else {
                out[0] = w4; out[1] = w8; out[4] = wc; out[5] = w10;
            }
            out[2] = w14;
            out[3] = if (flags & 2) != 0 { 0 } else { w1c };
            out
        };

        // Leaf implementation mirrors `CODE_4DA33F0` shared tails `.Ltail_d` & `.Lfill_ab`.
        let leaf = |oob: bool, flags: u8| -> [u32; 6] {
            let mut out = [SENTINEL; 6];
            if oob {
                out[0] = ONE; out[1] = ONE; out[2] = 0; out[3] = 0; out[4] = 0;
                return out;
            }
            if (flags & 1) == 0 {
                out[5] = 0;
                out[0] = 0; out[1] = 0; out[2] = 0; out[3] = 0; out[4] = 0;
                return out;
            }
            if (flags & 6) == 2 {
                out[0] = m4; out[1] = m4; out[2] = 0; out[3] = 0; out[4] = m8; out[5] = m8;
                return out;
            }
            let r10d = if (flags & 2) != 0 {
                out[0] = w4; out[1] = w4; out[4] = wc; wc
            } else if (flags & 8) != 0 {
                out[0] = ONE; out[1] = ONE; out[4] = wc; wc
            } else {
                out[0] = w4; out[1] = w8; out[4] = wc; w10
            };
            out[5] = r10d;
            out[2] = w14;
            out[3] = if (flags & 2) != 0 { 0 } else { w1c };
            out
        };

        for oob in [false, true] {
            for flags in 0u8..16 {
                assert_eq!(leaf(oob, flags), orig(oob, flags), "oob={oob} flags={flags:#x}");
            }
        }
    }
}
