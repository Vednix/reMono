//! Loading a prepared image as a real Windows module and binding it.

use std::collections::HashSet;
use std::ffi::{CString, c_void};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

use anyhow::{Context, Result, bail};
use larp_pe::layout::{self, dir};
use larp_pe::{ImageInfo, ImportSymbol};
use windows_sys::Win32::Foundation::{CloseHandle, FreeLibrary, GetLastError, HMODULE, SetLastError};
use windows_sys::Win32::Security::{
    AdjustTokenPrivileges, LookupPrivilegeValueW, SE_PRIVILEGE_ENABLED, TOKEN_ADJUST_PRIVILEGES,
    TOKEN_PRIVILEGES, TOKEN_QUERY,
};
use windows_sys::Win32::System::Diagnostics::Debug::{
    FlushInstructionCache, IMAGE_RUNTIME_FUNCTION_ENTRY, RtlAddFunctionTable,
    RtlDeleteFunctionTable,
};
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW};
use windows_sys::Win32::System::Memory::{
    GetLargePageMinimum, MEM_COMMIT, MEM_LARGE_PAGES, MEM_RELEASE, MEM_RESERVE,
    PAGE_EXECUTE_READWRITE, PAGE_READWRITE, VirtualAlloc, VirtualFree, VirtualProtect,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

use crate::thunks::{ImportSite, ThunkBlock, UnimplementedPolicy};
use crate::{
    DLL_PROCESS_ATTACH, DLL_PROCESS_DETACH, ImportResolver, PreparedImage, Provenance, Resolution,
    prepare,
};

/// Address range `[LARGE_IMAGE_BASE, LARGE_IMAGE_END)` of a main title image
/// mapped onto 2 MiB OS large pages (`MEM_LARGE_PAGES` + `PAGE_EXECUTE_READWRITE`).
/// `VirtualProtect` on 4 KiB sub-ranges of a `MEM_LARGE_PAGES` region fails with
/// `ERROR_INVALID_PARAMETER`, so patching helpers skip `VirtualProtect` inside
/// this range (the mapping is already RWX) while still flushing the icache.
static LARGE_IMAGE_BASE: AtomicUsize = AtomicUsize::new(0);
static LARGE_IMAGE_END: AtomicUsize = AtomicUsize::new(0);
static EXTERNAL_MODS_LOADED: AtomicBool = AtomicBool::new(false);

/// Notes whether any external `.dll`/`.asi` mods were loaded so `LARP_LARGE_IMAGE=auto`
/// stays on `LoadLibraryExW` when mods expect `EnumProcessModules` to see the title DLL.
pub fn set_external_mods_loaded(loaded: bool) {
    EXTERNAL_MODS_LOADED.store(loaded, Ordering::Release);
}

/// Returns `true` if `addr` lies inside a manually-mapped 2 MiB large-page title image.
#[inline]
pub fn is_large_image_addr(addr: usize) -> bool {
    let base = LARGE_IMAGE_BASE.load(Ordering::Acquire);
    if base == 0 {
        return false;
    }
    let end = LARGE_IMAGE_END.load(Ordering::Relaxed);
    addr >= base && addr < end
}

/// Makes `[addr, addr + len)` writable/executable for patching. Skips
/// `VirtualProtect` when `addr` lies in a 2 MiB large-page title image
/// (already mapped `PAGE_EXECUTE_READWRITE`).
///
/// # Safety
/// Caller guarantees `[addr, addr + len)` is a valid mapped image range.
#[inline]
pub(crate) unsafe fn protect_image(
    addr: *const c_void,
    len: usize,
    new_protect: u32,
    old: &mut u32,
) -> bool {
    if is_large_image_addr(addr as usize) {
        *old = PAGE_EXECUTE_READWRITE;
        return true;
    }
    // SAFETY: forwarded from caller.
    unsafe { VirtualProtect(addr, len, new_protect, old) != 0 }
}

/// Restores protection previously changed by [`protect_image`].
///
/// # Safety
/// Caller guarantees `[addr, addr + len)` matches the prior [`protect_image`] call.
#[inline]
pub(crate) unsafe fn restore_image_protect(addr: *const c_void, len: usize, old: u32) {
    if is_large_image_addr(addr as usize) {
        return;
    }
    let mut ignored = 0u32;
    // SAFETY: forwarded from caller.
    unsafe {
        VirtualProtect(addr, len, old, &mut ignored);
    }
}

/// A title image mapped into this process. A clone names the same mapping
/// (no reference of its own): unload one copy only.
#[derive(Debug, Clone)]
pub struct LoadedImage {
    module: HMODULE,
    path: PathBuf,
    info: ImageInfo,
    large_pages: bool,
    pdata_ptr: usize,
}

// SAFETY: HMODULE is a process-wide handle (the base address); using it from
// any thread is fine.
unsafe impl Send for LoadedImage {}
// SAFETY: as above; `LoadedImage` has no interior mutability.
unsafe impl Sync for LoadedImage {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissingImport {
    pub dll: String,
    pub symbol: String,
}

/// Outcome of [`LoadedImage::bind_imports`].
#[derive(Debug, Default, Clone)]
pub struct BindReport {
    pub hle: usize,
    pub host: usize,
    pub title: usize,
    pub missing: Vec<MissingImport>,
}

/// Whether `LARP_LARGE_IMAGE` should map the main title executable onto 2 MiB
/// OS large pages (opt-in: `1`/`on`/`true`/`yes`; default OFF to preserve
/// `EnumProcessModules` compatibility for third-party `.dll`/`.asi` mods and
/// stable steady-state mean FPS across Zen 3 L2-TLB workloads).
fn large_image_wanted() -> bool {
    matches!(
        std::env::var("LARP_LARGE_IMAGE").ok().as_deref().map(str::trim),
        Some(v)
            if v == "1"
                || v.eq_ignore_ascii_case("on")
                || v.eq_ignore_ascii_case("true")
                || v.eq_ignore_ascii_case("yes")
    )
}

/// Ensures `SeLockMemoryPrivilege` is active on this process token.
pub(crate) fn enable_lock_memory_privilege() -> bool {
    // SAFETY: queries and adjusts only our own process token.
    unsafe {
        let process = GetCurrentProcess();
        let mut token = std::ptr::null_mut();
        let mut change: TOKEN_PRIVILEGES = std::mem::zeroed();
        change.PrivilegeCount = 1;
        change.Privileges[0].Attributes = SE_PRIVILEGE_ENABLED;
        if LookupPrivilegeValueW(
            std::ptr::null(),
            windows_sys::w!("SeLockMemoryPrivilege"),
            &mut change.Privileges[0].Luid,
        ) == 0
            || OpenProcessToken(process, TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, &mut token) == 0
        {
            return false;
        }
        SetLastError(0);
        let ok = AdjustTokenPrivileges(
            token,
            0,
            &change,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        );
        let err = GetLastError();
        CloseHandle(token);
        ok != 0 && err == 0
    }
}

/// Applies base relocations from `prepared.bytes` onto the mapped PE image at `base`.
///
/// # Safety
/// `base..base + size_of_image` is writable memory holding the copied headers & sections.
unsafe fn apply_pe_relocations(
    base: usize,
    size_of_image: usize,
    preferred_base: u64,
    bytes: &[u8],
) -> Result<usize> {
    let Some(dir_off) = layout::data_directory_offset(bytes, dir::BASERELOC) else {
        return Ok(0);
    };
    let reloc_rva = layout::read_u32(bytes, dir_off).unwrap_or(0) as usize;
    let reloc_size = layout::read_u32(bytes, dir_off + 4).unwrap_or(0) as usize;
    if reloc_rva == 0 || reloc_size == 0 {
        return Ok(0);
    }
    if reloc_rva.saturating_add(reloc_size) > size_of_image {
        bail!("BASERELOC directory outside mapped image");
    }
    let delta = (base as u64).wrapping_sub(preferred_base);
    if delta == 0 {
        return Ok(0);
    }
    let mut applied = 0usize;
    let mut off = reloc_rva;
    let end = reloc_rva + reloc_size;
    while off + 8 <= end {
        // SAFETY: bounds checked within `base..base + size_of_image`.
        let page_rva = unsafe { ((base + off) as *const u32).read_unaligned() } as usize;
        let block_size = unsafe { ((base + off + 4) as *const u32).read_unaligned() } as usize;
        if block_size < 8 || off + block_size > end {
            bail!("malformed relocation block at RVA {off:#x} (size {block_size})");
        }
        let mut e_off = off + 8;
        while e_off + 2 <= off + block_size {
            let entry = unsafe { ((base + e_off) as *const u16).read_unaligned() };
            let kind = entry >> 12;
            let disp = (entry & 0x0FFF) as usize;
            match kind {
                0 => {} // IMAGE_REL_BASED_ABSOLUTE (padding / cleared callback reloc)
                10 => {
                    // IMAGE_REL_BASED_DIR64
                    let target = page_rva.checked_add(disp).context("DIR64 RVA overflow")?;
                    if target.saturating_add(8) > size_of_image {
                        bail!("DIR64 relocation target {target:#x} outside image");
                    }
                    let ptr = (base + target) as *mut u64;
                    let val = unsafe { ptr.read_unaligned() };
                    unsafe { ptr.write_unaligned(val.wrapping_add(delta)) };
                    applied += 1;
                }
                3 => {
                    // IMAGE_REL_BASED_HIGHLOW
                    let target = page_rva.checked_add(disp).context("HIGHLOW RVA overflow")?;
                    if target.saturating_add(4) > size_of_image {
                        bail!("HIGHLOW relocation target {target:#x} outside image");
                    }
                    let ptr = (base + target) as *mut u32;
                    let val = unsafe { ptr.read_unaligned() };
                    unsafe { ptr.write_unaligned(val.wrapping_add(delta as u32)) };
                    applied += 1;
                }
                other => {
                    bail!("unsupported PE relocation type {other} at RVA {:#x}", page_rva + disp);
                }
            }
            e_off += 2;
        }
        off += block_size;
    }
    Ok(applied)
}

/// Attempts to manually map a relocatable main title executable onto 2 MiB OS
/// large pages (`MEM_LARGE_PAGES`) so `.text` (~95 MiB = 48 × 2 MiB pages) fits
/// inside Zen 3's 64-entry L1 ITLB and `.rdata`/`.data` (~77 MiB = 39 pages)
/// eliminates 4 KiB page-walk misses across all RAGE threads.
/// Returns `Ok(None)` cleanly on any fallback condition.
fn try_load_large_image(prepared: &PreparedImage, path: PathBuf) -> Option<LoadedImage> {
    if prepared.info.is_dll() || !prepared.info.has_relocations || !large_image_wanted() {
        return None;
    }
    // SAFETY: pure OS query.
    let lp_min = unsafe { GetLargePageMinimum() };
    if lp_min == 0 || !enable_lock_memory_privilege() {
        tracing::info!(
            lp_min,
            "reMono (LARP_LARGE_IMAGE): SeLockMemoryPrivilege unavailable, using LoadLibraryExW"
        );
        return None;
    }
    let size_of_image = prepared.info.size_of_image as usize;
    let alloc_size = size_of_image.checked_next_multiple_of(lp_min)?;
    let opt = layout::optional_header_offset(&prepared.bytes)?;
    let size_of_headers = layout::read_u32(&prepared.bytes, opt + 60)? as usize;
    if size_of_headers == 0 || size_of_headers > prepared.bytes.len() || size_of_headers > size_of_image {
        return None;
    }

    // SAFETY: `SeLockMemoryPrivilege` is active; allocates zeroed 2 MiB RWX large pages.
    let mem = unsafe {
        VirtualAlloc(
            std::ptr::null(),
            alloc_size,
            MEM_RESERVE | MEM_COMMIT | MEM_LARGE_PAGES,
            PAGE_EXECUTE_READWRITE,
        )
    };
    if mem.is_null() {
        let err = std::io::Error::last_os_error();
        tracing::warn!(
            alloc_mib = alloc_size >> 20,
            error = %err,
            "reMono (LARP_LARGE_IMAGE): 2 MiB VirtualAlloc failed, falling back to LoadLibraryExW"
        );
        return None;
    }
    let base = mem as usize;

    let fail = |reason: &str, pdata_ptr: usize| -> Option<LoadedImage> {
        tracing::warn!(reason, "reMono (LARP_LARGE_IMAGE): fallback to LoadLibraryExW");
        unsafe {
            if pdata_ptr != 0 {
                RtlDeleteFunctionTable(pdata_ptr as *const IMAGE_RUNTIME_FUNCTION_ENTRY);
            }
            VirtualFree(mem, 0, MEM_RELEASE);
        }
        LARGE_IMAGE_BASE.store(0, Ordering::Release);
        LARGE_IMAGE_END.store(0, Ordering::Release);
        None
    };

    // 1. Copy PE headers and every section into the zeroed 2 MiB allocation.
    unsafe {
        std::ptr::copy_nonoverlapping(prepared.bytes.as_ptr(), base as *mut u8, size_of_headers);
        for s in &prepared.info.sections {
            let max_va = if s.virtual_size == 0 { s.file_size } else { s.virtual_size };
            let copy_len = (s.file_size as usize).min(max_va as usize);
            if copy_len == 0 {
                continue;
            }
            let src_off = s.file_offset as usize;
            let dst_off = s.rva as usize;
            if src_off.saturating_add(copy_len) > prepared.bytes.len()
                || dst_off.saturating_add(copy_len) > size_of_image
            {
                return fail("section bounds outside image", 0);
            }
            std::ptr::copy_nonoverlapping(
                prepared.bytes.as_ptr().add(src_off),
                (base + dst_off) as *mut u8,
                copy_len,
            );
        }
    }

    // 2. Apply base relocations (`IMAGE_REL_BASED_DIR64` / `HIGHLOW`).
    let relocs = match unsafe {
        apply_pe_relocations(base, size_of_image, prepared.info.image_base, &prepared.bytes)
    } {
        Ok(n) => n,
        Err(e) => return fail(&format!("relocations failed: {e}"), 0),
    };

    // 3. Register `.pdata` unwind table so Windows SEH / C++ exceptions / stack walks work.
    let mut pdata_ptr = 0usize;
    let mut pdata_entries = 0u32;
    if let Some(dir_off) = layout::data_directory_offset(&prepared.bytes, dir::EXCEPTION) {
        let pdata_rva = layout::read_u32(&prepared.bytes, dir_off).unwrap_or(0) as usize;
        let pdata_size = layout::read_u32(&prepared.bytes, dir_off + 4).unwrap_or(0) as usize;
        if pdata_rva != 0 && pdata_size >= 12 && pdata_rva.saturating_add(pdata_size) <= size_of_image {
            let ptr = (base + pdata_rva) as *const IMAGE_RUNTIME_FUNCTION_ENTRY;
            let count = (pdata_size / 12) as u32;
            // SAFETY: `.pdata` lies inside our permanently mapped image until `unload()`.
            if !unsafe { RtlAddFunctionTable(ptr, count, base as u64) } {
                return fail("RtlAddFunctionTable failed", 0);
            }
            pdata_ptr = ptr as usize;
            pdata_entries = count;
        }
    }

    // Publish large-image address range BEFORE TLS & instruction patching.
    LARGE_IMAGE_END.store(base + alloc_size, Ordering::Relaxed);
    LARGE_IMAGE_BASE.store(base, Ordering::Release);

    unsafe {
        FlushInstructionCache(GetCurrentProcess(), mem, size_of_image);
    }

    let loaded = LoadedImage {
        module: mem,
        path,
        info: prepared.info.clone(),
        large_pages: true,
        pdata_ptr,
    };

    // 4. Set up lock-free 2 MiB large-page static TLS + rewrite 100% of `gs:[0x58]` loads.
    if let Err(e) = unsafe { crate::tls::redirect_manual(loaded.base(), &loaded.info) } {
        return fail(&format!("manual static TLS failed: {e}"), pdata_ptr);
    }

    tracing::info!(
        base = format_args!("{:#x}", base),
        alloc_mib = alloc_size >> 20,
        pages_2m = alloc_size / lp_min,
        relocs,
        pdata_entries,
        "reMono (LARP_LARGE_IMAGE): mapped main title executable onto 2 MiB OS large pages"
    );
    Some(loaded)
}

/// Writes the prepared copy into `dir` and maps it with the Windows loader
/// (or directly onto 2 MiB OS large pages when `LARP_LARGE_IMAGE` is active).
///
/// `dir` receives derived game data, so it must be outside the repository.
pub fn load(prepared: &PreparedImage, dir: &Path) -> Result<LoadedImage> {
    larp_core::ensure_outside_repo(dir)?;
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let path = dir.join(prepared.file_name());

    let loaded = if let Some(large) = try_load_large_image(prepared, path.clone()) {
        large
    } else {
        write_if_changed(&path, &prepared.bytes)?;

        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        // SAFETY: `wide` is a NUL-terminated path. The image has no entry point
        // and no imports, so loading it runs no title code.
        let module = unsafe { LoadLibraryExW(wide.as_ptr(), std::ptr::null_mut(), 0) };
        if module.is_null() {
            bail!(
                "LoadLibraryExW({}) failed: {}{}",
                path.display(),
                std::io::Error::last_os_error(),
                if prepared.info.has_relocations {
                    ""
                } else {
                    " (image has no relocations; its preferred base may be taken)"
                }
            );
        }
        let loaded = LoadedImage {
            module,
            path,
            info: prepared.info.clone(),
            large_pages: false,
            pdata_ptr: 0,
        };
        // A DLL indexes its TLS properly; only an exe assumes index 0.
        if !loaded.info.is_dll() {
            // SAFETY: just mapped, and no title code has run.
            unsafe { crate::tls::redirect(loaded.base(), &loaded.info) }?;
        }
        loaded
    };
    // SAFETY: just mapped, and no title code has run.
    unsafe { crate::console_insn::patch_clzero_loops(loaded.base(), &loaded.info) }?;
    tracing::debug!(
        base = format_args!("{:#x}", loaded.base()),
        preferred = format_args!("{:#x}", loaded.info.image_base),
        large_pages = loaded.large_pages,
        path = %loaded.path.display(),
        "image mapped"
    );
    crate::threads::mapped(&loaded);
    Ok(loaded)
}

/// Maps the DLLs the title ships in `title_dir` that `main` imports,
/// directly or through each other, in initialisation order (dependencies
/// first). Only DLL names `wanted` accepts are considered, so DLLs the host
/// or our runtime provide stay with them. Imports are not bound.
pub fn load_title_dlls(
    main: &ImageInfo,
    title_dir: &Path,
    cache_dir: &Path,
    wanted: &dyn Fn(&str) -> bool,
) -> Result<Vec<(String, LoadedImage)>> {
    let mut loaded = Vec::new();
    let dirs = (title_dir, cache_dir);
    map_imports(main, dirs, wanted, &mut HashSet::new(), &mut loaded)?;
    Ok(loaded)
}

/// Maps the DLL `name` from `title_dir` like [`load_title_dlls`] does, with
/// the title DLLs it imports (dependencies first, `name` last); empty if
/// `wanted` refuses it or the folder has no such file. For DLLs a title
/// loads itself; `wanted` must refuse those already mapped.
pub fn load_title_dll(
    name: &str,
    title_dir: &Path,
    cache_dir: &Path,
    wanted: &dyn Fn(&str) -> bool,
) -> Result<Vec<(String, LoadedImage)>> {
    let mut loaded = Vec::new();
    let dirs = (title_dir, cache_dir);
    map_dll(name, dirs, wanted, &mut HashSet::new(), &mut loaded)?;
    Ok(loaded)
}

fn map_imports(
    info: &ImageInfo,
    dirs: (&Path, &Path),
    wanted: &dyn Fn(&str) -> bool,
    seen: &mut HashSet<String>,
    loaded: &mut Vec<(String, LoadedImage)>,
) -> Result<()> {
    for module in info.imports.iter().chain(&info.delay_imports) {
        map_dll(&module.dll, dirs, wanted, seen, loaded)?;
    }
    Ok(())
}

fn map_dll(
    name: &str,
    dirs: (&Path, &Path),
    wanted: &dyn Fn(&str) -> bool,
    seen: &mut HashSet<String>,
    loaded: &mut Vec<(String, LoadedImage)>,
) -> Result<()> {
    let name = name.to_ascii_lowercase();
    let path = dirs.0.join(&name);
    if !seen.insert(name.clone()) || !wanted(&name) || !path.is_file() {
        return Ok(());
    }
    let original = std::fs::read(&path).with_context(|| format!("reading {}", path.display()))?;
    let prepared = prepare(&original).with_context(|| format!("preparing {}", path.display()))?;
    let image = load(&prepared, dirs.1).with_context(|| format!("loading {}", path.display()))?;
    map_imports(&image.info, dirs, wanted, seen, loaded)?;
    loaded.push((name, image));
    Ok(())
}

/// Resolves through `inner`, then through the exports of the title's DLLs.
pub struct WithTitleDlls<'a> {
    pub inner: &'a dyn ImportResolver,
    pub dlls: &'a [(String, LoadedImage)],
}

impl ImportResolver for WithTitleDlls<'_> {
    fn resolve(&self, dll: &str, symbol: &ImportSymbol) -> Resolution {
        let found = self.inner.resolve(dll, symbol);
        if found != Resolution::Missing {
            return found;
        }
        self.dlls
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(dll))
            .and_then(|(_, image)| image.export_symbol(symbol))
            .map_or(Resolution::Missing, |address| Resolution::Found {
                address,
                provenance: Provenance::Title,
            })
    }
}

fn write_if_changed(path: &Path, bytes: &[u8]) -> Result<()> {
    if std::fs::read(path).is_ok_and(|existing| existing == bytes) {
        return Ok(());
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, bytes).with_context(|| format!("writing {}", tmp.display()))?;
    std::fs::rename(&tmp, path).with_context(|| format!("renaming to {}", path.display()))?;
    Ok(())
}

impl LoadedImage {
    pub fn base(&self) -> usize {
        self.module as usize
    }

    /// The prepared file's basename (for crash & diagnostics labels).
    pub(crate) fn file_name(&self) -> Option<&str> {
        self.path.file_name()?.to_str()
    }

    /// True if this image was manually mapped onto 2 MiB OS large pages.
    pub fn is_large_pages(&self) -> bool {
        self.large_pages
    }

    /// Parsed from the original image (imports, entry point, TLS callbacks).
    pub fn info(&self) -> &ImageInfo {
        &self.info
    }

    /// Address of an export of the image, if it has one by that name.
    pub fn export(&self, name: &str) -> Option<usize> {
        let name = CString::new(name).ok()?;
        // SAFETY: valid module handle and NUL-terminated name.
        unsafe { GetProcAddress(self.module, name.as_ptr().cast()) }
            .map(|f| f as *const () as usize)
    }

    /// Address of an export, by name or ordinal.
    pub fn export_symbol(&self, symbol: &ImportSymbol) -> Option<usize> {
        match symbol {
            ImportSymbol::Name { name, .. } => self.export(name),
            // SAFETY: MAKEINTRESOURCE-style ordinal lookup on a valid module.
            ImportSymbol::Ordinal(o) => unsafe { GetProcAddress(self.module, *o as usize as _) }
                .map(|f| f as *const () as usize),
        }
    }

    /// Fills every IAT slot of the image.
    ///
    /// Each import goes to `resolver`; whatever it cannot resolve gets an
    /// unimplemented-import stub that behaves according to `policy`.
    pub fn bind_imports(
        &self,
        resolver: &dyn ImportResolver,
        policy: UnimplementedPolicy,
    ) -> Result<BindReport> {
        let mut report = BindReport::default();
        let mut slots: Vec<(u32, usize)> = Vec::with_capacity(self.info.import_count());
        let mut unresolved: Vec<(u32, &str, &ImportSymbol)> = Vec::new();

        // Delay-load slots are bound eagerly too, so the title's own
        // delay-load helper (which would ask the host) never runs.
        for module in self.info.imports.iter().chain(&self.info.delay_imports) {
            for entry in &module.entries {
                match resolver.resolve(&module.dll, &entry.symbol) {
                    Resolution::Found {
                        address,
                        provenance,
                    } => {
                        match provenance {
                            Provenance::Hle => report.hle += 1,
                            Provenance::Host => report.host += 1,
                            Provenance::Title => report.title += 1,
                        }
                        slots.push((entry.iat_slot_rva, address));
                    }
                    Resolution::Missing => {
                        unresolved.push((entry.iat_slot_rva, &module.dll, &entry.symbol));
                    }
                }
            }
        }

        if !unresolved.is_empty() {
            let mut block = ThunkBlock::new(unresolved.len())?;
            for (slot, dll, symbol) in unresolved {
                let site: &'static ImportSite = Box::leak(Box::new(ImportSite {
                    dll: dll.to_owned(),
                    symbol: symbol.to_string(),
                    policy,
                    calls: AtomicU64::new(0),
                }));
                slots.push((slot, block.emit(site)?));
                report.missing.push(MissingImport {
                    dll: site.dll.clone(),
                    symbol: site.symbol.clone(),
                });
            }
            block.seal()?;
        }

        self.write_slots(&slots)?;
        Ok(report)
    }

    /// The IAT slot (RVA) of the import of a DLL whose name holds `dll`
    /// (any case) and whose symbol name holds `symbol`, and the address it
    /// was bound to; None if the image has no such import.
    pub fn bound_import(&self, dll: &str, symbol: &str) -> Option<(u32, usize)> {
        let dll = dll.to_ascii_lowercase();
        let entry = self
            .info
            .imports
            .iter()
            .filter(|m| m.dll.to_ascii_lowercase().contains(&dll))
            .flat_map(|m| &m.entries)
            .find(|e| matches!(&e.symbol, ImportSymbol::Name { name, .. } if name.contains(symbol)))?;
        let slot = (self.base() + entry.iat_slot_rva as usize) as *const u64;
        // SAFETY: the parser only yields slots inside the image, which are
        // readable once mapped.
        Some((entry.iat_slot_rva, unsafe { slot.read_volatile() } as usize))
    }

    /// Puts `hook` in the IAT slot [`Self::bound_import`] finds, once
    /// imports are bound; returns what the slot held (the function to call
    /// on). None if the image has no such import. The title must not run
    /// yet.
    pub fn hook_import(&self, dll: &str, symbol: &str, hook: usize) -> Result<Option<usize>> {
        let Some((rva, original)) = self.bound_import(dll, symbol) else {
            return Ok(None);
        };
        self.write_slots(&[(rva, hook)])?;
        Ok(Some(original))
    }

    fn in_code(&self, rva: u32, len: u32) -> Option<bool> {
        const SCN_MEM_EXECUTE: u32 = 0x2000_0000;
        let end = rva.checked_add(len)?;
        self.info
            .sections
            .iter()
            .find(|section| {
                let section_end = section.rva.checked_add(section.virtual_size);
                rva >= section.rva && section_end.is_some_and(|section_end| end <= section_end)
            })
            .map(|section| section.characteristics & SCN_MEM_EXECUTE != 0)
    }

    fn pointer_slot(&self, rva: u32) -> Result<*mut usize, SlotError> {
        if !rva
            .checked_add(8)
            .is_some_and(|end| end <= self.info.size_of_image)
        {
            return Err(SlotError::OutsideImage { rva });
        }
        if !rva.is_multiple_of(8) {
            return Err(SlotError::Misaligned { rva });
        }
        if self.in_code(rva, 8) != Some(false) {
            return Err(SlotError::NotData { rva });
        }
        Ok((self.base() + rva as usize) as *mut usize)
    }

    /// The address of the code at `rva`, in a code section.
    pub fn code_address(&self, rva: u32) -> Result<usize, SlotError> {
        if rva >= self.info.size_of_image {
            return Err(SlotError::OutsideImage { rva });
        }
        if self.in_code(rva, 1) != Some(true) {
            return Err(SlotError::NotCode { rva });
        }
        Ok(self.base() + rva as usize)
    }

    /// The pointer in the slot at `rva`, read before a hook is placed there.
    ///
    /// # Safety
    /// No title thread runs yet, and the slot's page is readable.
    pub unsafe fn read_pointer(&self, rva: u32) -> Result<usize, SlotError> {
        let slot = self.pointer_slot(rva)?;
        Ok(unsafe { slot.read_volatile() })
    }

    /// Puts `pointer` in the slot at `rva`, for a hook placed before the
    /// title runs.
    ///
    /// # Safety
    /// No title thread runs yet.
    pub unsafe fn write_pointer(&self, rva: u32, pointer: usize) -> Result<(), SlotError> {
        let slot = self.pointer_slot(rva)?;
        unsafe { write_slot(slot, rva, pointer) }
    }

    /// Protects and restores each slot on its own: import tables can sit in
    /// sections with different protections (delay-load tables in `.didat`).
    fn write_slots(&self, slots: &[(u32, usize)]) -> Result<()> {
        for &(rva, address) in slots {
            let slot = (self.base() + rva as usize) as *mut u64;
            let mut old = 0;
            // SAFETY: the parser only yields slots inside the image.
            if !unsafe { protect_image(slot as *const c_void, 8, PAGE_READWRITE, &mut old) } {
                bail!(
                    "VirtualProtect(IAT slot {rva:#x}) failed: {}",
                    std::io::Error::last_os_error()
                );
            }
            // SAFETY: inside the image, now writable, 8-byte aligned by the PE format.
            unsafe { slot.write_volatile(address as u64) };
            // SAFETY: restoring the protection we just changed.
            unsafe { restore_image_protect(slot as *const c_void, 8, old) };
        }
        Ok(())
    }

    /// Calls the image's TLS callbacks with `reason` (e.g. `DLL_PROCESS_ATTACH`).
    ///
    /// # Safety
    /// Runs title code. Imports must be bound first.
    pub unsafe fn run_tls_callbacks(&self, reason: u32) {
        // SAFETY: forwarded from the caller.
        unsafe { self.tls_callbacks(reason, std::ptr::null_mut()) }
    }

    /// # Safety
    /// See [`Self::run_tls_callbacks`].
    unsafe fn tls_callbacks(&self, reason: u32, reserved: *mut c_void) {
        let Some(tls) = &self.info.tls else { return };
        for &rva in &tls.callback_rvas {
            type TlsCallback = unsafe extern "system" fn(*mut c_void, u32, *mut c_void);
            // SAFETY: the RVA came from the image's own TLS directory.
            let callback: TlsCallback = unsafe { std::mem::transmute(self.base() + rva as usize) };
            // SAFETY: the caller guarantees imports are bound.
            unsafe { callback(self.module, reason, reserved) };
        }
    }

    /// Initialises a DLL as the Windows loader would: its TLS callbacks,
    /// then `DllMain(DLL_PROCESS_ATTACH)`. From then on it hears of every
    /// thread start and end (see `threads`).
    ///
    /// # Safety
    /// Runs title code. Imports must be bound first, and the DLLs this one
    /// depends on attached.
    pub unsafe fn attach(&self) -> Result<()> {
        // SAFETY: forwarded from the caller.
        if unsafe { self.notify(DLL_PROCESS_ATTACH, true, std::ptr::null_mut()) } == Some(0) {
            bail!("DllMain returned FALSE");
        }
        crate::threads::attached(self.base());
        Ok(())
    }

    /// `DLL_PROCESS_DETACH` as `FreeLibrary` sends it (TLS callbacks, then
    /// `DllMain`); the image hears of no more threads.
    ///
    /// # Safety
    /// Runs title code. The image must have been attached (or its attach
    /// failed), and no other thread may be using it.
    pub unsafe fn detach(&self) {
        crate::threads::detached(self.base());
        // SAFETY: forwarded from the caller.
        unsafe { self.notify(DLL_PROCESS_DETACH, true, std::ptr::null_mut()) };
    }

    /// Runs the image's TLS callbacks with `reason`, then, if `dll_main` and
    /// the image is a DLL with an entry point, its `DllMain`, whose result
    /// is returned. `reserved` is the entry points' third argument.
    ///
    /// # Safety
    /// Runs title code. Imports must be bound first.
    pub(crate) unsafe fn notify(
        &self,
        reason: u32,
        dll_main: bool,
        reserved: *mut c_void,
    ) -> Option<i32> {
        // SAFETY: forwarded from the caller.
        unsafe { self.tls_callbacks(reason, reserved) };
        if !dll_main || !self.info.is_dll() || self.info.entry_rva == 0 {
            return None;
        }
        type DllMain = unsafe extern "system" fn(*mut c_void, u32, *mut c_void) -> i32;
        // SAFETY: the entry RVA came from the original image header.
        let main: DllMain =
            unsafe { std::mem::transmute(self.base() + self.info.entry_rva as usize) };
        // SAFETY: forwarded from the caller.
        Some(unsafe { main(self.module, reason, reserved) })
    }

    /// Starts the title: on a new thread with the stack size from the image
    /// header, attaches `dlls` in order (see [`Self::attach`]), runs the
    /// image's TLS callbacks (`DLL_PROCESS_ATTACH`), then its original entry
    /// point. `on_start` runs first on that thread, before any title code.
    /// Returns the thread so the caller can join it.
    ///
    /// # Safety
    /// Runs title code. Imports of the image and of `dlls` must be bound.
    pub unsafe fn spawn_main(
        self: Arc<Self>,
        dlls: Vec<(String, LoadedImage)>,
        on_start: fn(),
    ) -> Result<std::thread::JoinHandle<Result<u32>>> {
        if self.info.entry_rva == 0 {
            bail!("image has no entry point");
        }
        let stack = usize::try_from(self.info.stack_reserve)
            .unwrap_or(usize::MAX)
            .max(1 << 20);
        std::thread::Builder::new()
            .name("title-main".into())
            .stack_size(stack)
            .spawn(move || {
                on_start();
                crate::tls::init_this_thread();
                #[cfg(feature = "diagnostics")]
                crate::tls_watch::arm_this_thread();
                for (name, dll) in &dlls {
                    // SAFETY: forwarded from the caller of `spawn_main`.
                    unsafe { dll.attach() }.with_context(|| format!("attaching {name}"))?;
                }
                // SAFETY: forwarded from the caller of `spawn_main`.
                unsafe { self.run_tls_callbacks(DLL_PROCESS_ATTACH) };
                crate::threads::attached(self.base());
                type Entry = unsafe extern "system" fn(*mut c_void) -> u32;
                // SAFETY: the entry RVA came from the original image header.
                let entry: Entry =
                    unsafe { std::mem::transmute(self.base() + self.info.entry_rva as usize) };
                // SAFETY: forwarded from the caller of `spawn_main`.
                Ok(unsafe { entry(std::ptr::null_mut()) })
            })
            .context("spawning title main thread")
    }

    /// Unmaps the image.
    ///
    /// # Safety
    /// No title code may be running or run later, and no pointer into the
    /// image may be used afterwards.
    pub unsafe fn unload(self) {
        crate::threads::unmapped(self.base());
        // SAFETY: guaranteed by the caller.
        unsafe {
            if self.large_pages {
                if self.pdata_ptr != 0 {
                    RtlDeleteFunctionTable(self.pdata_ptr as *const IMAGE_RUNTIME_FUNCTION_ENTRY);
                }
                LARGE_IMAGE_BASE.store(0, Ordering::Release);
                LARGE_IMAGE_END.store(0, Ordering::Release);
                VirtualFree(self.module, 0, MEM_RELEASE);
            } else {
                FreeLibrary(self.module);
            }
        }
    }
}

/// Why an address in an image could not be used for a hook.
#[derive(Debug, thiserror::Error)]
pub enum SlotError {
    #[error("{rva:#x} is outside the image")]
    OutsideImage { rva: u32 },
    #[error("the pointer slot at {rva:#x} is not 8-byte aligned")]
    Misaligned { rva: u32 },
    #[error("the pointer slot at {rva:#x} is not in a data section")]
    NotData { rva: u32 },
    #[error("{rva:#x} is not in a code section")]
    NotCode { rva: u32 },
    #[error("the page of the slot at {rva:#x} could not be made writable: {error}")]
    Unwritable { rva: u32, error: std::io::Error },
}

unsafe fn write_slot(slot: *mut usize, rva: u32, value: usize) -> Result<(), SlotError> {
    let mut old = 0;
    if !unsafe { protect_image(slot as *const c_void, 8, PAGE_READWRITE, &mut old) } {
        return Err(SlotError::Unwritable {
            rva,
            error: std::io::Error::last_os_error(),
        });
    }
    unsafe { slot.write_volatile(value) };
    unsafe { restore_image_protect(slot as *const c_void, 8, old) };
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apply_pe_relocations_patches_dir64_and_skips_absolute() {
        const PREFERRED: u64 = 0x1_4000_0000;
        const OPT: usize = 0x58;
        let mut pe = vec![0u8; 0x3000];
        pe[0..2].copy_from_slice(b"MZ");
        pe[0x3C..0x40].copy_from_slice(&0x40u32.to_le_bytes());
        pe[0x40..0x44].copy_from_slice(b"PE\0\0");
        pe[0x44..0x46].copy_from_slice(&0x8664u16.to_le_bytes());
        pe[0x54..0x56].copy_from_slice(&0xF0u16.to_le_bytes());
        pe[OPT..OPT + 2].copy_from_slice(&0x20Bu16.to_le_bytes());
        pe[OPT + 24..OPT + 32].copy_from_slice(&PREFERRED.to_le_bytes());
        pe[OPT + 56..OPT + 60].copy_from_slice(&0x3000u32.to_le_bytes());
        pe[OPT + 108..OPT + 112].copy_from_slice(&16u32.to_le_bytes());
        // BASERELOC directory at RVA 0x2000, size 16 bytes (header 8 + 4 entries)
        let dir_at = OPT + 112 + 8 * dir::BASERELOC;
        pe[dir_at..dir_at + 4].copy_from_slice(&0x2000u32.to_le_bytes());
        pe[dir_at + 4..dir_at + 8].copy_from_slice(&16u32.to_le_bytes());
        // Target qwords at RVA 0x1010 (DIR64) and 0x1018 (ABSOLUTE = untouched)
        pe[0x1010..0x1018].copy_from_slice(&(PREFERRED + 0x1234).to_le_bytes());
        pe[0x1018..0x1020].copy_from_slice(&0u64.to_le_bytes());
        // Reloc block: page 0x1000, size 16, entries [DIR64+0x10, ABSOLUTE+0x18, 0, 0]
        pe[0x2000..0x2004].copy_from_slice(&0x1000u32.to_le_bytes());
        pe[0x2004..0x2008].copy_from_slice(&16u32.to_le_bytes());
        pe[0x2008..0x200A].copy_from_slice(&0xA010u16.to_le_bytes());
        pe[0x200A..0x200C].copy_from_slice(&0x0018u16.to_le_bytes());

        let mut mapped = pe.clone();
        let base = mapped.as_mut_ptr() as usize;
        let count = unsafe { apply_pe_relocations(base, mapped.len(), PREFERRED, &pe) }.unwrap();
        assert_eq!(count, 1);
        let patched = u64::from_le_bytes(mapped[0x1010..0x1018].try_into().unwrap());
        let untouched = u64::from_le_bytes(mapped[0x1018..0x1020].try_into().unwrap());
        assert_eq!(patched, base as u64 + 0x1234);
        assert_eq!(untouched, 0);
    }
}
