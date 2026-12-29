//! Recovers two fatal null-dereference bugs in the title's script interpreter
//! (build `b99f876b74d4a77f`):
//! 1. Method call on a destroyed/null object (`+0x3de5cea`) whose return value
//!    is immediately tested by the next opcode -> answers `0` and resumes at
//!    `+0x3de5e47`.
//! 2. Element read from a null list (`+0x3de39f1`) -> answers `0` in-place on
//!    the script stack and resumes at `+0x3de82f7`.
//!
//! Opt-out: `LARP_TITLE_STOP_GUARDS=0`.

use std::sync::OnceLock;

use windows_sys::Win32::Foundation::EXCEPTION_ACCESS_VIOLATION;
use windows_sys::Win32::System::Diagnostics::Debug::{CONTEXT, EXCEPTION_RECORD, WriteProcessMemory};
use windows_sys::Win32::System::Threading::GetCurrentProcess;

use crate::crash::read_memory;

const IMAGE_PREFIX: &str = "larp-image-b99f876b74d4a77f";

/// `mov rdi, [r15] ; mov rcx, rdi ; vzeroupper`: object class read.
const READ: (usize, [u8; 9]) = (0x3de_5cea, [0x49, 0x8b, 0x3f, 0x48, 0x89, 0xf9, 0xc5, 0xf8, 0x77]);
/// Interpreter post-call dispatch: `lea r12, [steps_table] ; jmp`.
const GO_ON: (usize, [u8; 12]) = (0x3de_5e47, [0x4c, 0x8d, 0x25, 0xb2, 0xda, 0x76, 0x02, 0xe9, 0xd2, 0x37, 0, 0]);
/// `cmp edx, [rax + 8] ; jae ; imul edx, [rax + 16]`: list length read.
const LIST: (usize, [u8; 9]) = (0x3de_39f1, [0x3b, 0x50, 0x08, 0x73, 0x11, 0x0f, 0xaf, 0x50, 0x10]);
/// Interpreter post-list dispatch: `add qword ptr [r13], -8 ; jmp`.
const AFTER_LIST: (usize, [u8; 10]) = (0x3de_82f7, [0x49, 0x83, 0x45, 0, 0xf8, 0xe9, 0x24, 0x13, 0, 0]);
const MOST_ARGS: u64 = 255;

pub(crate) fn guards_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        !std::env::var("LARP_TITLE_STOP_GUARDS")
            .is_ok_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no"))
    })
}

fn read<const N: usize>(at: usize) -> Option<[u8; N]> {
    let mut b = [0; N];
    read_memory(at as u64, &mut b).then_some(b)
}

fn word(base: usize, offset: usize) -> Option<usize> {
    Some(usize::from_le_bytes(read(base.checked_add(offset)?)?))
}

fn step(b: [u8; 2]) -> u16 {
    u16::from_le_bytes(b).wrapping_mul(0x3315)
}

fn tests_the_answer(next: [u8; 4]) -> bool {
    match step([next[0], next[1]]) {
        0x9f..=0xa4 => true,
        0x21..=0x2b => (0xa5..=0xb5).contains(&step([next[2], next[3]])),
        _ => false,
    }
}

pub(crate) fn recover(record: &EXCEPTION_RECORD, ctx: &mut CONTEXT) -> bool {
    if !guards_enabled() || record.ExceptionCode != EXCEPTION_ACCESS_VIOLATION {
        return false;
    }
    let list = ctx.Rax == 0 && (ctx.Rip as usize) & 0xffff == LIST.0 & 0xffff;
    if !list && ctx.R15 != 0 {
        return false;
    }
    let Some(base) = (ctx.Rip as usize).checked_sub(if list { LIST.0 } else { READ.0 }) else {
        return false;
    };
    if !base.is_multiple_of(0x1_0000) {
        return false;
    }
    if !crate::crash::module_of(ctx.Rip as usize).is_some_and(|m| m.starts_with(IMAGE_PREFIX)) {
        return false;
    }
    if list { recover_list(base, record, ctx) } else { recover_at(base, record, ctx) }
}

fn recover_at(base: usize, record: &EXCEPTION_RECORD, ctx: &mut CONTEXT) -> bool {
    if record.NumberParameters != 2
        || record.ExceptionInformation[..2] != [0, 0]
        || ctx.R15 != 0
        || !(1..=MOST_ARGS).contains(&ctx.R14)
        || base.checked_add(READ.0) != Some(ctx.Rip as usize)
        || read(base + READ.0) != Some(READ.1)
        || read(base + GO_ON.0) != Some(GO_ON.1)
    {
        return false;
    }
    let Some(call) = call_of(ctx) else { return false };
    let (kind, method, at, script) = (ctx.Rbx as u32, ctx.Rbp as u32, call.at, call.script);
    if !call.tested {
        tracing::warn!(
            "script {script:#010x}: method {method} of type {kind:#x} called at {at:#x} on null object, answer untested: left to crash"
        );
        return false;
    }
    let top = call.args + 8;
    let mut wrote = 0;
    // SAFETY: kernel validates the destination address verified as the script stack top above.
    let ok = unsafe { WriteProcessMemory(GetCurrentProcess(), ctx.R13 as *mut _, (&raw const top).cast(), 8, &mut wrote) };
    if ok == 0 || wrote != 8 {
        return false;
    }
    ctx.Rbp = call.vm as u64;
    ctx.Rdi = ctx.R14 * 8;
    ctx.Rip = (base + GO_ON.0) as u64;
    static SEEN: std::sync::Mutex<Vec<(u32, usize)>> = std::sync::Mutex::new(Vec::new());
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if !seen.contains(&(script, at)) {
        seen.push((script, at));
        tracing::warn!(
            "script {script:#010x}: method {method} of type {kind:#x} called at {at:#x} on null object, answered 0"
        );
    }
    true
}

fn recover_list(base: usize, record: &EXCEPTION_RECORD, ctx: &mut CONTEXT) -> bool {
    if record.NumberParameters != 2
        || record.ExceptionInformation[..2] != [0, 8]
        || ctx.Rax != 0
        || base.checked_add(LIST.0) != Some(ctx.Rip as usize)
        || read(base + LIST.0) != Some(LIST.1)
        || read(base + AFTER_LIST.0) != Some(AFTER_LIST.1)
    {
        return false;
    }
    let place = ctx.Rcx as usize;
    if word(ctx.R13 as usize, 0) != place.checked_add(16) || word(place, 0) != Some(0) {
        return false;
    }
    let program = word(ctx.Rsp as usize, 0x50);
    let script = program.and_then(|p| read(p.checked_add(0x10)?)).map_or(0, u32::from_le_bytes);
    let at = program.and_then(|p| (ctx.Rsi as usize).checked_sub(word(p, 0xe8)?)).unwrap_or(0);
    ctx.Rip = (base + AFTER_LIST.0) as u64;
    static SEEN: std::sync::Mutex<Vec<(u32, usize)>> = std::sync::Mutex::new(Vec::new());
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if !seen.contains(&(script, at)) {
        seen.push((script, at));
        tracing::warn!(
            "script {script:#010x}: entry {} read at {at:#x} from null list, answered 0",
            ctx.Rdx as u32
        );
    }
    true
}

struct Call {
    vm: usize,
    args: usize,
    script: u32,
    at: usize,
    tested: bool,
}

fn call_of(ctx: &CONTEXT) -> Option<Call> {
    let program = word(ctx.Rsp as usize, 0x50)?;
    let vm = word(ctx.Rsp as usize, 0x58)?;
    let pc = ctx.Rsi as usize;
    if vm.checked_add(0x90)? != ctx.R13 as usize || word(word(vm, 0x48)?, 0)? != pc {
        return None;
    }
    let args = word(vm, 0x90)?.checked_sub(ctx.R14 as usize * 8)?;
    if !args.is_multiple_of(8) || word(args, 0)? != 0 {
        return None;
    }
    Some(Call {
        vm,
        args,
        script: u32::from_le_bytes(read(program.checked_add(0x10)?)?),
        at: pc.checked_sub(word(program, 0xe8)?)?,
        tested: tests_the_answer(read(pc)?),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_steps_that_test_the_answer_count() {
        assert!(tests_the_answer([0x20, 0xa6, 0xc7, 0x7a]));
        assert!(tests_the_answer([0x57, 0x14, 0x45, 0x4c]));
        assert!(!tests_the_answer([0x57, 0x14, 0x57, 0x14]));
        assert!(!tests_the_answer([0, 0, 0x45, 0x4c]));
        assert!(!tests_the_answer([0x45, 0x4c, 0x57, 0x14]));
    }

    #[test]
    fn tested_null_object_call_is_answered_and_others_are_left() {
        let gap = GO_ON.0 - READ.0;
        let mut image = vec![0u8; gap + GO_ON.1.len()];
        image[..READ.1.len()].copy_from_slice(&READ.1);
        image[gap..].copy_from_slice(&GO_ON.1);
        let base = image.as_ptr() as usize - READ.0;
        let mut code = [0u8, 0, 0, 0, 0x57, 0x14, 0x45, 0x4c];
        let first = code.as_mut_ptr();
        let pc = first as usize + 4;
        let step = |b: u8| unsafe { std::ptr::write_volatile(first.add(4), b) };
        let mut program = [0usize; 30];
        program[2] = 0x1234_5678;
        program[0xe8 / 8] = first as usize;
        let frame = [pc];
        let stack = [123usize, 0, 7, 8, 9, 10];
        let full = stack.as_ptr().wrapping_add(6) as usize;
        let mut vm = [0usize; 19];
        vm[0x48 / 8] = frame.as_ptr() as usize;
        vm[0x90 / 8] = full;
        let mut rsp = [0usize; 12];
        rsp[0x50 / 8] = program.as_ptr() as usize;
        rsp[0x58 / 8] = vm.as_ptr() as usize;
        let (mut ctx, mut record): (CONTEXT, EXCEPTION_RECORD) = unsafe { (std::mem::zeroed(), std::mem::zeroed()) };
        ctx.Rip = (base + READ.0) as u64;
        ctx.Rsp = rsp.as_ptr() as u64;
        ctx.R13 = vm.as_mut_ptr().wrapping_add(0x90 / 8) as u64;
        ctx.R14 = 5;
        ctx.Rsi = pc as u64;
        record.ExceptionCode = EXCEPTION_ACCESS_VIOLATION;
        record.NumberParameters = 2;

        step(0);
        assert!(!recover_at(base, &record, &mut ctx));
        step(0x57);
        assert!(recover_at(base, &record, &mut ctx));
        assert_eq!((ctx.Rip as usize, ctx.Rbp as usize), (base + GO_ON.0, vm.as_ptr() as usize));
    }

    #[test]
    fn null_list_read_answers_zero() {
        let gap = AFTER_LIST.0 - LIST.0;
        let mut image = vec![0u8; gap + AFTER_LIST.1.len()];
        image[..LIST.1.len()].copy_from_slice(&LIST.1);
        image[gap..].copy_from_slice(&AFTER_LIST.1);
        let base = image.as_ptr() as usize - LIST.0;
        let mut stack = [7usize, 0, 3, 9];
        let top = [stack.as_ptr().wrapping_add(3) as usize];
        let mut program = [0usize; 30];
        program[2] = 0x1234_5678;
        let mut rsp = [0usize; 12];
        rsp[0x50 / 8] = program.as_ptr() as usize;
        let (mut ctx, mut record): (CONTEXT, EXCEPTION_RECORD) = unsafe { (std::mem::zeroed(), std::mem::zeroed()) };
        ctx.Rip = (base + LIST.0) as u64;
        ctx.Rsp = rsp.as_ptr() as u64;
        ctx.R13 = top.as_ptr() as u64;
        ctx.Rcx = stack.as_ptr().wrapping_add(1) as u64;
        ctx.Rdx = 3;
        record.ExceptionCode = EXCEPTION_ACCESS_VIOLATION;
        record.NumberParameters = 2;
        record.ExceptionInformation[1] = 8;

        assert!(recover_list(base, &record, &mut ctx));
        assert_eq!(ctx.Rip as usize, base + AFTER_LIST.0);
    }
}
