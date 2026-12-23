//! Searching the `vpath` / `VPATH` / `GPATH` directory search paths.
//!
//! Port of `vpath.c`. The search-path data structures are still C-shaped
//! (`xmalloc`-owned, nul-terminated string arrays handed out by the string
//! cache) because they are shared with `read.rs`, `remake.rs`, and
//! `implicit.rs` through `extern "C"` boundaries.

use ::core::{
    ffi::{CStr, c_char, c_uint, c_void},
    ptr::{null, null_mut},
};

use libc::{free, strcmp, strlen};

use crate::{
    dir::{dir_file_exists_p, dir_name},
    entry::stopchar_map,
    expand::expand_variable_buf,
    ffi_types::{size_t, uintmax_t},
    file::{file_timestamp_cons, lookup_file, system_time_from_unix},
    function::pattern_matches,
    misc::xmalloc,
    read::find_percent,
    strcache::{strcache_add, strcache_add_len, strcache_intern},
};

/// Character-class bits in `stopchar_map` (see `makeint.h`).
const MAP_BLANK: i32 = 0x0002;
const MAP_NEWLINE: i32 = 0x0004;
const MAP_COLON: i32 = 0x0040;
const MAP_SPACE: i32 = MAP_BLANK | MAP_NEWLINE;
/// On POSIX the search-path separator is `:`.
const MAP_PATHSEP: i32 = MAP_COLON;
const PATH_SEPARATOR_CHAR: i32 = ':' as i32;
/// `PATH_SEPARATOR_CHAR` as the byte it is written out as.
const PATH_SEPARATOR: u8 = b':';

/// `STOP_SET (c, mask)` from `makeint.h`: is `c` in any of the character
/// classes selected by `mask`?
fn stop_set(c: u8, mask: i32) -> bool {
    stopchar_map()[c as usize] as i32 & mask != 0
}

/// `file->last_mtime` value meaning the modtime has not been checked yet
/// (`UNKNOWN_MTIME` in `filedef.h`).
const UNKNOWN_MTIME: uintmax_t = 0;
/// `file->last_mtime` of a file pretended old via `-o` (`OLD_MTIME`).
const OLD_MTIME: uintmax_t = 2;
/// `file->last_mtime` of a file pretended new via `-W` (`NEW_MTIME`): the
/// largest representable timestamp.
const NEW_MTIME: uintmax_t = uintmax_t::MAX;

/// One element of the `vpath` directive chain: a `%` pattern plus the
/// directories to search for files matching it.
#[repr(C)]
pub struct Vpath {
    next: *mut Vpath,
    /// The pattern to match, in the string cache.
    pattern: *const c_char,
    /// Pointer into `pattern` at the `%`, or null if there is none.
    percent: *const c_char,
    patlen: size_t,
    /// Array of cached directory names, owned via `xmalloc`. It carries a
    /// trailing null entry for legacy reasons, but `npaths` is authoritative.
    searchpath: *mut *const c_char,
    /// Number of directory entries in `searchpath`.
    npaths: size_t,
    /// Length of the longest entry in `searchpath`.
    maxlen: size_t,
}

/// The `searchpath` directory entries of a `Vpath` as a slice.
unsafe fn searchpath_entries<'a>(path: *const Vpath) -> &'a [*const c_char] {
    ::core::slice::from_raw_parts((*path).searchpath as *const *const c_char, (*path).npaths)
}

/// The byte offset of the `%` within a pattern, or `None` when there is none.
/// The `%`, when present, points into `pattern`, so its position is the
/// difference of the two byte lengths — recovered here with safe slice
/// arithmetic rather than raw address subtraction. Used to compare the `%`
/// positions of two patterns during de-duplication.
fn percent_off(pattern: &CStr, percent: Option<&CStr>) -> Option<usize> {
    percent.map(|p| pattern.to_bytes().len() - p.to_bytes().len())
}

/// Reverse the chain of vpath directives and build the `VPATH`/`GPATH`
/// pseudo-vpaths from the variables' current values.
///
/// # Safety
/// Must run single-threaded: it reads and writes the module's vpath chains
/// and expands make variables through the global variable tables.
pub unsafe fn build_vpath_lists(
    ctx: &crate::execctx::ExecContext,
) -> Result<(), crate::build_result::BuildError> {
    reverse_vpath_chain(ctx);
    install_variable_vpaths(ctx)
}

/// Reverse the directive-built chain so vpaths are searched in the order their
/// directives appeared in the makefile.
fn reverse_vpath_chain(ctx: &crate::execctx::ExecContext) {
    let mut reversed: *mut Vpath = null_mut();
    let mut old = ctx.vpaths.0.get();
    // SAFETY: every link in `ctx.vpaths` is null or a live, uniquely owned
    // `Vpath` allocated by `construct_vpath_list`; each node is borrowed only
    // for one iteration while its `next` link is swapped.
    while let Some(node) = unsafe { old.as_mut() } {
        old = ::core::mem::replace(&mut node.next, reversed);
        reversed = node;
    }
    ctx.vpaths.0.set(reversed);
}

/// The original c2rust `reverse_vpath_chain`, kept verbatim as a test oracle
/// for the safe-borrow version above.
#[cfg(test)]
unsafe fn reverse_vpath_chain_unsafe_oracle(ctx: &crate::execctx::ExecContext) {
    let mut reversed: *mut Vpath = null_mut();
    let mut old = ctx.vpaths.0.get();
    while !old.is_null() {
        let next = (*old).next;
        (*old).next = reversed;
        reversed = old;
        old = next;
    }
    ctx.vpaths.0.set(reversed);
}

#[cfg(test)]
mod reverse_vpath_chain_tests {
    use super::*;

    /// Build a chain of `n` bare nodes, tagged by `patlen`, head first.
    fn chain(ctx: &crate::execctx::ExecContext, n: usize) {
        let mut head: *mut Vpath = null_mut();
        for tag in (0..n).rev() {
            head = Box::into_raw(Box::new(Vpath {
                next: head,
                pattern: null(),
                percent: null(),
                patlen: tag,
                searchpath: null_mut(),
                npaths: 0,
                maxlen: 0,
            }));
        }
        ctx.vpaths.0.set(head);
    }

    /// Drain the chain, freeing its nodes, and return the tags in order.
    fn drain(ctx: &crate::execctx::ExecContext) -> Vec<usize> {
        let mut tags = Vec::new();
        let mut p = ctx.vpaths.0.replace(null_mut());
        while !p.is_null() {
            // SAFETY: every node was created by `Box::into_raw` in `chain`.
            let node = unsafe { Box::from_raw(p) };
            tags.push(node.patlen);
            p = node.next;
        }
        tags
    }

    #[test]
    fn matches_unsafe_oracle() {
        for n in [0, 1, 2, 5] {
            let safe = crate::execctx::ExecContext::default();
            chain(&safe, n);
            reverse_vpath_chain(&safe);
            let oracle = crate::execctx::ExecContext::default();
            chain(&oracle, n);
            // SAFETY: the chain was just built from live boxed nodes.
            unsafe { reverse_vpath_chain_unsafe_oracle(&oracle) };
            let got = drain(&safe);
            assert_eq!(got, drain(&oracle));
            assert_eq!(got, (0..n).rev().collect::<Vec<_>>());
        }
    }
}

/// Build the `VPATH`/`GPATH` chains from the variables of those names. Split
/// from [`build_vpath_lists`] so the `Result` seam #442 introduced sits in one
/// small function rather than adding branches to the chain reversal above.
///
/// `VPATH` is installed before `GPATH`, and a rejected `VPATH` stops before
/// `GPATH` is expanded, exactly as the two sequential calls in `vpath.c` do.
fn install_variable_vpaths(
    ctx: &crate::execctx::ExecContext,
) -> Result<(), crate::build_result::BuildError> {
    for (name, chain) in [
        (b"VPATH\0".as_slice(), &ctx.general_vpath),
        (b"GPATH\0".as_slice(), &ctx.gpaths),
    ] {
        // SAFETY: `name` is NUL-terminated as `vpath_from_variable` expects,
        // and `ExecContext` is `!Sync` (its chains are `Cell`s), so holding
        // `&ExecContext` already makes this thread the only one touching the
        // vpath chains and the variable buffer.
        if let Some(list) = unsafe { vpath_from_variable(ctx, name) }? {
            chain.0.set(list);
        }
    }
    Ok(())
}

/// Expand the named make variable and build a `%`-pattern vpath chain from
/// its value, leaving the directive-built `vpaths` chain untouched. Returns
/// `None` when the value is empty or whitespace-only.
unsafe fn vpath_from_variable(
    ctx: &crate::execctx::ExecContext,
    name: &[u8],
) -> Result<Option<*mut Vpath>, crate::build_result::BuildError> {
    // `map` rather than `?`: everything downstream of the expansion is in
    // `vpath_chain_from_expansion`, so the `Result` seam #442 introduced does
    // not add a branch to the chain-building logic itself.
    // `name` carries its NUL terminator; the variable name is everything before it.
    expand_variable_buf(ctx, &name[..name.len() - 1])
        .and_then(|p| vpath_chain_from_expansion(ctx, p))
}

/// Build a `%`-pattern vpath chain from an already-expanded search path.
/// Returns `None` when the value is empty or whitespace-only.
///
/// # Safety
/// `p` must be a live NUL-terminated buffer inside the variable buffer, and
/// the caller must be single-threaded with respect to the vpath chains.
unsafe fn vpath_chain_from_expansion(
    ctx: &crate::execctx::ExecContext,
    p: *mut c_char,
) -> Result<Option<*mut Vpath>, crate::build_result::BuildError> {
    // The expansion lives in a mutable buffer that construct_vpath_list may
    // overwrite in place; view it (plus its NUL) as a byte slice.
    let len = strlen(p);
    let buf = ::core::slice::from_raw_parts_mut(p.cast::<u8>(), len + 1);
    // Skip leading whitespace; an all-whitespace (or empty) value is ignored.
    let Some(start) = buf[..len].iter().position(|&c| !stop_set(c, MAP_SPACE)) else {
        return Ok(None);
    };
    let saved = ctx.vpaths.0.replace(null_mut());
    let mut pattern = *b"%\0";
    // The saved chain is restored before a rejection escapes, so a refused
    // `dir_name` never leaves the module's vpath list swapped out.
    let built = construct_vpath_list(
        ctx,
        pattern.as_mut_ptr().cast::<c_char>(),
        buf[start..].as_mut_ptr().cast::<c_char>(),
    );
    let list = ctx.vpaths.0.replace(saved);
    built?;
    Ok(Some(list))
}

/// Construct the `Vpath` listing for the pattern and search path given.
///
/// If `dirpath` is null, remove all previous listings with the same pattern.
/// If `pattern` is null too, remove all `Vpath` listings. The existing
/// chains' contents are not freed beyond the listing structures themselves,
/// since the string-cache strings may still be referenced elsewhere.
///
/// # Safety
/// `pattern` and `dirpath` must be null or valid nul-terminated strings,
/// and the caller must be single-threaded with respect to the vpath chains.
pub unsafe fn construct_vpath_list(
    ctx: &crate::execctx::ExecContext,
    pattern: *mut c_char,
    dirpath: *mut c_char,
) -> Result<(), crate::build_result::BuildError> {
    let percent: *const c_char = if pattern.is_null() {
        null()
    } else {
        find_percent(pattern)
    };

    if dirpath.is_null() {
        // Remove matching listings from the chain.
        let mut lastpath: *mut Vpath = null_mut();
        let mut path = ctx.vpaths.0.get();
        while !path.is_null() {
            let next = (*path).next;
            let matches = pattern.is_null()
                || (percent_off(
                    CStr::from_ptr(pattern),
                    (!percent.is_null()).then(|| CStr::from_ptr(percent)),
                ) == percent_off(
                    CStr::from_ptr((*path).pattern),
                    (!(*path).percent.is_null()).then(|| CStr::from_ptr((*path).percent)),
                ) && strcmp(pattern, (*path).pattern) == 0);
            if matches {
                // Unlink and free this entry.
                if let Some(lp) = lastpath.as_mut() {
                    lp.next = next;
                } else {
                    ctx.vpaths.0.set(next);
                }
                free((*path).searchpath as *mut c_void);
                free(path as *mut c_void);
            } else {
                lastpath = path;
            }
            path = next;
        }
        return Ok(());
    }

    // Tokenize the search path into its directory entries.
    let bytes = CStr::from_ptr(dirpath).to_bytes();
    let mut entries: Vec<*const c_char> = Vec::new();
    let mut maxvpath: size_t = 0;
    let mut i = 0;
    // Skip leading separators and blanks.
    while i < bytes.len() && stop_set(bytes[i], MAP_BLANK | MAP_PATHSEP) {
        i += 1;
    }
    while i < bytes.len() {
        // Find the end of this entry.
        let start = i;
        while i < bytes.len()
            && bytes[i] as i32 != PATH_SEPARATOR_CHAR
            && !stop_set(bytes[i], MAP_BLANK)
        {
            i += 1;
        }
        let mut len = i - start;
        // Omit a trailing slash, unless the entry is just "/".
        if len > 1 && bytes[start + len - 1] == b'/' {
            len -= 1;
        }
        // Skip "." entries: searching "." is implicit.
        if len > 1 || bytes[start] != b'.' {
            let cached =
                strcache_add_len(ctx, bytes[start..].as_ptr() as *const c_char, len as size_t);
            entries.push(dir_name(ctx, cached)?);
            if len as size_t > maxvpath {
                maxvpath = len as size_t;
            }
        }
        // Skip over separators and blanks between entries.
        while i < bytes.len() && stop_set(bytes[i], MAP_BLANK | MAP_PATHSEP) {
            i += 1;
        }
    }

    if entries.is_empty() {
        // There were no entries; forget the whole thing.
        return Ok(());
    }

    // Copy the gathered entries into an xmalloc'd, null-terminated array
    // (freed with free() when the listing is later removed).
    let n = entries.len();
    let searchpath =
        xmalloc((n + 1) * ::core::mem::size_of::<*const c_char>()) as *mut *const c_char;
    let slots = ::core::slice::from_raw_parts_mut(searchpath, n + 1);
    slots[..n].copy_from_slice(&entries);
    slots[n] = null();

    let path = xmalloc(::core::mem::size_of::<Vpath>()) as *mut Vpath;
    (*path).searchpath = searchpath;
    (*path).npaths = n;
    (*path).maxlen = maxvpath;
    (*path).next = ctx.vpaths.0.get();
    ctx.vpaths.0.set(path);
    (*path).pattern = strcache_add(ctx, ::core::ffi::CStr::from_ptr(pattern)).as_ptr();
    (*path).patlen = strlen(pattern);
    // `find_percent` already unquoted `pattern` in place, and the cached copy
    // is byte-identical, so the `%` sits at the same offset. Reuse that
    // offset rather than re-parsing: a second `find_percent` pass would
    // re-unquote the string and mutate the shared cache entry.
    (*path).percent = if percent.is_null() {
        null()
    } else {
        let off = percent as usize - pattern as usize;
        CStr::from_ptr((*path).pattern).to_bytes()[off..]
            .as_ptr()
            .cast::<c_char>()
    };
    Ok(())
}

/// Search the `GPATH` list for a pathname (`file` of length `len`, which is
/// not null-terminated). Returns `true` if it is there, `false` if not.
pub fn gpath_search(ctx: &crate::execctx::ExecContext, file: &[u8]) -> bool {
    // SAFETY: `gpaths` is only read here; the slices it hands out
    // (`searchpath_entries`, `CStr::from_ptr`) borrow that still-C-shaped data
    // for the duration of the comparison.
    unsafe {
        let gpaths = ctx.gpaths.0.get();
        if !gpaths.is_null() && file.len() <= (*gpaths).maxlen {
            for &entry in searchpath_entries(gpaths) {
                // The GPATH entry must equal exactly the first `len` bytes.
                if CStr::from_ptr(entry).to_bytes() == file {
                    return true;
                }
            }
        }
    }
    false
}

#[cfg(test)]
mod percent_off_unsafe_oracle {
    use {super::*, std::ffi::CString};

    /// Verbatim pre-conversion implementation, preserved as a differential
    /// oracle: recovers the `%` offset by raw address subtraction.
    fn percent_off_oracle(pattern: *const c_char, percent: *const c_char) -> Option<usize> {
        if percent.is_null() {
            None
        } else {
            Some(percent as usize - pattern as usize)
        }
    }

    /// The safe slice-length form recovers the same offset as the original
    /// raw-pointer subtraction, for a `%` at varying positions and for the
    /// no-`%` (null) case.
    #[test]
    fn safe_matches_oracle() {
        for pat in [
            &b"%.o"[..],
            &b"src/%.o"[..],
            &b"a/very/long/path/%/tail"[..],
            &b"no-percent-here"[..],
            &b"%"[..],
        ] {
            let c = CString::new(pat).unwrap();
            let base = c.as_ptr();
            // Mirror find_percent: the first unquoted '%', or null.
            let pct_ptr = match pat.iter().position(|&b| b == b'%') {
                Some(i) => unsafe { base.add(i) },
                None => ::core::ptr::null(),
            };

            let oracle = percent_off_oracle(base, pct_ptr);
            let safe = percent_off(
                c.as_c_str(),
                (!pct_ptr.is_null()).then(|| unsafe { CStr::from_ptr(pct_ptr) }),
            );
            assert_eq!(safe, oracle, "pattern {:?}", String::from_utf8_lossy(pat));
        }
    }

    /// Spot-check the absolute offsets the safe form yields.
    #[test]
    fn offsets_are_correct() {
        let c = CString::new("src/%.o").unwrap();
        let pct = c.as_bytes().iter().position(|&b| b == b'%').unwrap();
        let percent = unsafe { CStr::from_ptr(c.as_ptr().add(pct)) };
        assert_eq!(percent_off(c.as_c_str(), Some(percent)), Some(4));
        assert_eq!(percent_off(c.as_c_str(), None), None);
    }
}

#[cfg(test)]
mod gpath_search_unsafe_oracle {
    use super::*;

    /// The removed `cstr_bytes` helper, kept verbatim as an oracle for the
    /// `CStr::from_ptr(..).to_bytes()` calls that replaced it.
    unsafe fn cstr_bytes<'a>(s: *const c_char) -> &'a [u8] {
        ::core::slice::from_raw_parts(s as *const u8, strlen(s))
    }

    #[test]
    fn cstr_from_ptr_matches_cstr_bytes_oracle() {
        for s in [c"", c"a", c"src/%.o", c"/usr/include", c"with space"] {
            // SAFETY: `s` is a live NUL-terminated C string literal.
            let (safe, oracle) = unsafe {
                (
                    CStr::from_ptr(s.as_ptr()).to_bytes(),
                    cstr_bytes(s.as_ptr()),
                )
            };
            assert_eq!(safe, oracle);
        }
    }

    /// Verbatim pre-conversion implementation, preserved as a differential
    /// oracle. Operates on a raw pointer + length and returns `i32`.
    unsafe fn gpath_search_oracle(
        ctx: &crate::execctx::ExecContext,
        file: *const c_char,
        len: size_t,
    ) -> i32 {
        let gpaths = ctx.gpaths.0.get();
        if !gpaths.is_null() && len <= (*gpaths).maxlen {
            let needle = ::core::slice::from_raw_parts(file as *const u8, len);
            for &entry in searchpath_entries(gpaths) {
                // The GPATH entry must equal exactly the first `len` bytes.
                if cstr_bytes(entry) == needle {
                    return 1;
                }
            }
        }
        0
    }

    /// Build a `Vpath` whose `searchpath` holds the given NUL-terminated
    /// entries and publish it as `ctx.gpaths` for the test. The backing
    /// storage is leaked deliberately so it outlives the comparison.
    fn install_gpaths(ctx: &crate::execctx::ExecContext, entries: &[&[u8]]) {
        let mut ptrs: Vec<*const c_char> = entries
            .iter()
            .map(|e| {
                let mut buf = e.to_vec();
                buf.push(0);
                Box::leak(buf.into_boxed_slice()).as_ptr() as *const c_char
            })
            .collect();
        let maxlen = entries.iter().map(|e| e.len()).max().unwrap_or(0);
        let npaths = ptrs.len();
        let searchpath = ptrs.as_mut_ptr();
        Box::leak(ptrs.into_boxed_slice());
        let vp = Box::new(Vpath {
            next: null_mut(),
            pattern: null(),
            percent: null(),
            patlen: 0,
            searchpath,
            npaths,
            maxlen,
        });
        ctx.gpaths.0.set(Box::leak(vp));
    }

    #[test]
    fn safe_matches_oracle() {
        let ctx = crate::execctx::ExecContext::default();
        install_gpaths(&ctx, &[b"src", b"include", b"a/b/c"]);
        let cases: &[&[u8]] = &[
            b"src",
            b"include",
            b"a/b/c",
            b"a/b",         // shorter than an entry, not a match
            b"srcx",        // longer, exceeds maxlen check or differs
            b"",            // empty needle
            b"includ",      // prefix only
            b"a/b/c/d/e/f", // longer than maxlen
        ];
        for &needle in cases {
            let safe = gpath_search(&ctx, needle);
            let oracle = unsafe {
                gpath_search_oracle(&ctx, needle.as_ptr() as *const c_char, needle.len())
            };
            assert_eq!(
                safe,
                oracle != 0,
                "mismatch for {:?}",
                ::core::str::from_utf8(needle)
            );
        }
    }
}

/// Search the given `Vpath` list for a directory where `file` exists. If it
/// is found, return the cached full pathname, storing the file's modtime
/// into `*mtime_ptr` (when non-null) and the index of the matching search
/// path into `path_index` (when given). Returns `None` if not found.
unsafe fn selective_vpath_search(
    ctx: &crate::execctx::ExecContext,
    path: *mut Vpath,
    file: *const c_char,
    mut mtime_ptr: *mut uintmax_t,
    path_index: Option<&mut c_uint>,
) -> Result<Option<&'static CStr>, crate::build_result::BuildError> {
    let maxvpath = (*path).maxlen;

    // If and only if *FILE is NOT a target, accept prospective files that
    // don't exist but are mentioned in a makefile.
    let file_bytes = CStr::from_ptr(file).to_bytes();
    let not_target = match lookup_file(ctx, file_bytes) {
        Some(id) => {
            let node = ctx.filenodes.get(id).expect("looked-up file is interned");
            let g = node.lock().expect("file node lock poisoned");
            !g.is_target
        }
        None => true,
    };

    // Split *FILE into a directory prefix and a name-within-directory:
    // NAME_DPLEN is the length of the prefix, FNAME_START indexes the
    // name-within-directory, and FLEN is its length.
    let (name_dplen, fname_start) = match file_bytes.iter().rposition(|&b| b == b'/') {
        Some(slash) => (slash, slash + 1),
        None => (0, 0),
    };
    let filename = file_bytes[fname_start..].as_ptr() as *const c_char;
    let fname_bytes = &file_bytes[fname_start..];
    let flen = fname_bytes.len();

    // Scratch buffer with room for the biggest VPATH entry, a slash, the
    // directory prefix that came with *FILE, another slash (not always
    // needed), the filename, and a null terminator.
    let mut name_buf = vec![0u8; maxvpath + 1 + name_dplen + 1 + flen + 1];

    // Try each VPATH entry.
    for (i, &entry) in searchpath_entries(path).iter().enumerate() {
        let entry_b = CStr::from_ptr(entry).to_bytes();

        // Lay down "<entry>[/<dirprefix>]/<filename>\0" into the scratch buffer;
        // P is the index of the separator before the filename.
        let p = lay_down_vpath_name(
            &mut name_buf,
            entry_b,
            &file_bytes,
            name_dplen,
            fname_bytes,
            flen,
        );
        // The composed name runs up to the NUL `lay_down_vpath_name` wrote.
        let name_len = name_buf
            .iter()
            .position(|&b| b == 0)
            .unwrap_or(name_buf.len());
        let name = name_buf.as_mut_ptr().cast::<c_char>();

        // Check whether the file is mentioned in a makefile. If *FILE is
        // not a target, that is enough for us to decide this file exists.
        // If *FILE is a target, the file must also be mentioned as a target
        // to be chosen.
        let mut exists = false;
        if let Some(id) = lookup_file(ctx, &name_buf[..name_len]) {
            let node = ctx.filenodes.get(id).expect("looked-up file is interned");
            let g = node.lock().expect("file node lock poisoned");
            exists = not_target || g.is_target;
            // Preserve the special -W / -o timestamps.
            if exists && (g.last_mtime == OLD_MTIME || g.last_mtime == NEW_MTIME) {
                if let Some(slot) = mtime_ptr.as_mut() {
                    *slot = g.last_mtime;
                    mtime_ptr = null_mut();
                }
            }
        }

        let mut exists_in_cache = false;
        if !exists {
            // The file wasn't mentioned in the makefile. Clobber a null into
            // NAME at the last slash, so NAME is the directory to look in
            // (the directory cache knows it already), and ask the cache
            // whether the file exists there.
            name_buf[p] = 0;
            exists = dir_file_exists_p(ctx, name, filename)? != 0;
            exists_in_cache = exists;
        }

        if exists {
            // Put the slash back in NAME.
            name_buf[p] = b'/';

            if exists_in_cache {
                // The directory cache may be out of date; check that the
                // file really exists in the filesystem, because higher
                // levels get confused otherwise.
                let on_disk = name_buf.split(|&b| b == 0).next().unwrap_or_default();
                match crate::fs::metadata(crate::fs::path(on_disk)) {
                    // Stale cache entry: keep searching the remaining vpath
                    // entries instead of returning it.
                    Err(_) => exists = false,
                    Ok(m) => {
                        // A filesystem that reports no mtime leaves the slot
                        // unset, so the caller records UNKNOWN_MTIME below
                        // rather than inventing a timestamp.
                        if let (Some(slot), Some(t)) = (mtime_ptr.as_mut(), m.modified()) {
                            *slot = file_timestamp_cons(
                                ctx,
                                name,
                                system_time_from_unix(t.secs, t.nanos),
                            );
                            mtime_ptr = null_mut();
                        }
                    }
                }
            }
        }

        if exists {
            // We found a file. If mtime_ptr wasn't set above, record
            // UNKNOWN_MTIME to say so.
            if let Some(slot) = mtime_ptr.as_mut() {
                *slot = UNKNOWN_MTIME;
            }
            if let Some(slot) = path_index {
                *slot = i as c_uint;
            }
            return Ok(Some(strcache_intern(ctx, &name_buf[..p + 1 + flen])));
        }
    }

    Ok(None)
}

/// Compose `"<entry>[/<dirprefix>]/<filename>\0"` into `name_buf` and return the
/// index of the separator before the filename (the c2rust `p`). Split out of
/// [`selective_vpath_search`] so its prefix/separator branching lives on its own.
fn lay_down_vpath_name(
    name_buf: &mut [u8],
    entry_b: &[u8],
    file_bytes: &[u8],
    name_dplen: usize,
    fname_bytes: &[u8],
    flen: usize,
) -> usize {
    let mut p = entry_b.len();
    name_buf[..p].copy_from_slice(entry_b);
    if name_dplen > 0 {
        name_buf[p] = b'/';
        p += 1;
        name_buf[p..p + name_dplen].copy_from_slice(&file_bytes[..name_dplen]);
        p += name_dplen;
    }
    // Now add the name-within-directory at the end of NAME.
    if p != 0 && name_buf[p - 1] != b'/' {
        name_buf[p] = b'/';
        name_buf[p + 1..p + 1 + flen].copy_from_slice(fname_bytes);
        name_buf[p + 1 + flen] = 0;
    } else {
        name_buf[p..p + flen].copy_from_slice(fname_bytes);
        name_buf[p + flen] = 0;
    }
    p
}

/// Search the VPATH list whose pattern matches `file` for a directory where
/// `file` exists. On success returns the cached full pathname, fills
/// `*mtime_ptr` and `path_index` as for [`selective_vpath_search`], and
/// leaves in `vpath_index` the position of the matching `vpath` directive
/// (one past the last directive when the general `VPATH` matched); returns
/// `None` if not found.
///
/// # Safety
/// `file` must be a valid nul-terminated string and `mtime_ptr` must be null
/// or valid for writes.
pub unsafe fn vpath_search(
    ctx: &crate::execctx::ExecContext,
    file: *const c_char,
    mtime_ptr: *mut uintmax_t,
    mut vpath_index: Option<&mut c_uint>,
    mut path_index: Option<&mut c_uint>,
) -> Result<Option<&'static CStr>, crate::build_result::BuildError> {
    let vpaths = ctx.vpaths.0.get();
    let general_vpath = ctx.general_vpath.0.get();
    // Absolute names need no vpath search.
    if CStr::from_ptr(file).to_bytes().first() == Some(&b'/')
        || (vpaths.is_null() && general_vpath.is_null())
    {
        return Ok(None);
    }

    if let Some(vi) = vpath_index.as_deref_mut() {
        *vi = 0;
        if let Some(pi) = path_index.as_deref_mut() {
            *pi = 0;
        }
    }

    let mut v = vpaths;
    while let Some(vp) = v.as_ref() {
        if pattern_matches(vp.pattern, vp.percent, file) != 0 {
            if let Some(p) =
                selective_vpath_search(ctx, v, file, mtime_ptr, path_index.as_deref_mut())?
            {
                return Ok(Some(p));
            }
        }
        if let Some(vi) = vpath_index.as_deref_mut() {
            *vi += 1;
        }
        v = vp.next;
    }

    if general_vpath.is_null() {
        return Ok(None);
    }
    selective_vpath_search(ctx, general_vpath, file, mtime_ptr, path_index)
}

/// A borrowed, safe view of one `Vpath` node: its pattern, its directories,
/// and the link to the next node in its chain.
struct VpathView<'a> {
    pattern: &'a CStr,
    dirs: Vec<&'a CStr>,
    next: *const Vpath,
}

/// Borrow the node at `path`, or `None` at the end of a chain.
///
/// # Safety
/// `path` must be null or point to a live `Vpath` whose `pattern` and
/// `searchpath` entries are valid NUL-terminated strings for `'a`.
unsafe fn vpath_view<'a>(path: *const Vpath) -> Option<VpathView<'a>> {
    let vp = path.as_ref()?;
    // Every string a node holds lives in the string cache, so the pattern and
    // the directories all borrow through this one conversion.
    let cstr = |s: *const c_char| -> &'a CStr { CStr::from_ptr(s) };
    Some(VpathView {
        pattern: cstr(vp.pattern),
        dirs: searchpath_entries(vp).iter().copied().map(cstr).collect(),
        next: vp.next,
    })
}

#[cfg(test)]
mod vpath_view_unsafe_oracle {
    use {super::*, std::ffi::CString};

    /// The pre-cleanup implementation, verbatim.
    unsafe fn vpath_view_oracle<'a>(path: *const Vpath) -> Option<VpathView<'a>> {
        let vp = path.as_ref()?;
        Some(VpathView {
            pattern: CStr::from_ptr(vp.pattern),
            dirs: searchpath_entries(vp)
                .iter()
                .map(|&entry| CStr::from_ptr(entry))
                .collect(),
            next: vp.next,
        })
    }

    #[test]
    fn safe_matches_oracle() {
        crate::entry::initialize_stopchar_map();
        let ctx = crate::execctx::ExecContext::default();
        // SAFETY: a null pointer is the end of a chain.
        assert!(unsafe { vpath_view(null()) }.is_none());
        // SAFETY: as above.
        assert!(unsafe { vpath_view_oracle(null()) }.is_none());

        for (pat, dirs) in [("%.c", "src"), ("%.h", "inc:include:/usr/inc")] {
            let pattern = CString::new(pat).unwrap();
            let dirpath = CString::new(dirs).unwrap();
            // SAFETY: owned NUL-terminated strings, leaked into the vpath chain.
            unsafe { construct_vpath_list(&ctx, pattern.into_raw(), dirpath.into_raw()) }.unwrap();
        }

        let mut v: *const Vpath = ctx.vpaths.0.get();
        let mut seen = 0;
        // SAFETY: the chain was built by `construct_vpath_list` above and its
        // strings are leaked, so every node stays valid for the test.
        while let Some(new) = unsafe { vpath_view(v) } {
            // SAFETY: as above.
            let old = unsafe { vpath_view_oracle(v) }.unwrap();
            assert_eq!(new.pattern, old.pattern);
            assert_eq!(new.dirs, old.dirs);
            assert_eq!(new.next, old.next);
            seen += 1;
            v = new.next;
        }
        assert_eq!(seen, 2);
    }
}

/// Print the data base of VPATH search paths.
pub fn print_vpath_data_base(ctx: &crate::execctx::ExecContext) {
    crate::output::trace_out(&render_vpath_data_base(ctx));
}

/// Render the VPATH data base exactly as `print_vpath_data_base` prints it.
fn render_vpath_data_base(ctx: &crate::execctx::ExecContext) -> Vec<u8> {
    // SAFETY: the vpath chains are built once by `construct_vpath_list` /
    // `build_vpath_lists` from string-cache data that is never freed, and
    // nothing mutates them while the data base is being printed.
    let view = |path: *const Vpath| unsafe { vpath_view(path) };

    let mut out = b"\n# VPATH Search Paths\n\n".to_vec();
    let mut nvpaths: usize = 0;
    let mut v: *const Vpath = ctx.vpaths.0.get();
    while let Some(node) = view(v) {
        nvpaths += 1;
        out.extend_from_slice(b"vpath ");
        out.extend_from_slice(node.pattern.to_bytes());
        out.push(b' ');
        push_search_path(&mut out, &node.dirs);
        v = node.next;
    }

    if nvpaths == 0 {
        out.extend_from_slice(b"# No 'vpath' search paths.\n");
    } else {
        out.extend_from_slice(format!("\n# {nvpaths} 'vpath' search paths.\n").as_bytes());
    }

    match view(ctx.general_vpath.0.get()) {
        None => out.extend_from_slice(b"\n# No general ('VPATH' variable) search path.\n"),
        Some(general) => {
            out.extend_from_slice(b"\n# General ('VPATH' variable) search path:\n# ");
            push_search_path(&mut out, &general.dirs);
        }
    }
    out
}

/// Append directory entries separated by the path separator, ending with a
/// newline (nothing at all for an empty list).
fn push_search_path(out: &mut Vec<u8>, dirs: &[&CStr]) {
    for (idx, dir) in dirs.iter().enumerate() {
        out.extend_from_slice(dir.to_bytes());
        out.push(if idx + 1 == dirs.len() {
            b'\n'
        } else {
            PATH_SEPARATOR
        });
    }
}

#[cfg(test)]
mod print_vpath_data_base_unsafe_oracle {
    use {super::*, std::cell::RefCell, std::ffi::CString};

    thread_local! {
        static TRACE: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    }

    /// Stand-ins for `crate::output::{trace_out, trace_parts}` that capture
    /// into `TRACE`, so the oracle below can stay otherwise verbatim.
    mod output {
        pub fn trace_out(bytes: &[u8]) {
            super::TRACE.with(|t| t.borrow_mut().extend_from_slice(bytes));
        }
        pub fn trace_parts(parts: &[&[u8]]) {
            parts.iter().for_each(|p| trace_out(p));
        }
    }

    /// The pre-cleanup implementation, verbatim apart from the trace sink.
    unsafe fn print_vpath_data_base_oracle(ctx: &crate::execctx::ExecContext) {
        output::trace_out(b"\n# VPATH Search Paths\n\n");

        let vpaths = ctx.vpaths.0.get();
        let general_vpath = ctx.general_vpath.0.get();
        let mut nvpaths: c_uint = 0;
        let mut v = vpaths;
        while !v.is_null() {
            nvpaths += 1;
            output::trace_parts(&[b"vpath ", CStr::from_ptr((*v).pattern).to_bytes(), b" "]);
            print_search_path_oracle(v);
            v = (*v).next;
        }

        if vpaths.is_null() {
            output::trace_out(b"# No 'vpath' search paths.\n");
        } else {
            output::trace_parts(&[
                b"\n# ",
                nvpaths.to_string().as_bytes(),
                b" 'vpath' search paths.\n",
            ]);
        }

        if general_vpath.is_null() {
            output::trace_out(b"\n# No general ('VPATH' variable) search path.\n");
        } else {
            output::trace_out(b"\n# General ('VPATH' variable) search path:\n# ");
            print_search_path_oracle(general_vpath);
        }
    }

    unsafe fn print_search_path_oracle(path: *const Vpath) {
        let entries = searchpath_entries(path);
        for (idx, &entry) in entries.iter().enumerate() {
            let sep = if idx + 1 == entries.len() {
                b'\n'
            } else {
                PATH_SEPARATOR_CHAR as u8
            };
            output::trace_parts(&[CStr::from_ptr(entry).to_bytes(), &[sep]]);
        }
    }

    fn oracle(ctx: &crate::execctx::ExecContext) -> Vec<u8> {
        TRACE.with(|t| t.borrow_mut().clear());
        // SAFETY: the chains were built by `construct_vpath_list` in this test.
        unsafe { print_vpath_data_base_oracle(ctx) };
        TRACE.with(|t| t.take())
    }

    #[test]
    fn safe_matches_oracle() {
        crate::entry::initialize_stopchar_map();
        let ctx = crate::execctx::ExecContext::default();
        let empty = render_vpath_data_base(&ctx);
        assert_eq!(empty, oracle(&ctx));
        assert!(empty.ends_with(b"# No general ('VPATH' variable) search path.\n"));

        for (pat, dirs) in [("%.c", "src"), ("%.h", "inc:include:/usr/inc"), ("x%", "a")] {
            let pattern = CString::new(pat).unwrap();
            let dirpath = CString::new(dirs).unwrap();
            // SAFETY: owned NUL-terminated strings, leaked into the vpath chain.
            unsafe { construct_vpath_list(&ctx, pattern.into_raw(), dirpath.into_raw()) }.unwrap();
            assert_eq!(render_vpath_data_base(&ctx), oracle(&ctx));
        }

        // A general (`VPATH`) search path, built the same way and moved over.
        let pattern = CString::new("%").unwrap();
        let dirpath = CString::new("gen1:gen2").unwrap();
        let saved = ctx.vpaths.0.replace(null_mut());
        // SAFETY: as above.
        unsafe { construct_vpath_list(&ctx, pattern.into_raw(), dirpath.into_raw()) }.unwrap();
        ctx.general_vpath.0.set(ctx.vpaths.0.replace(saved));
        let full = render_vpath_data_base(&ctx);
        assert_eq!(full, oracle(&ctx));
        assert!(full.ends_with(b"search path:\n# gen1:gen2\n"));
        assert!(
            full.windows(26)
                .any(|w| w == b"\n# 3 'vpath' search paths.")
        );
    }
}

#[cfg(test)]
mod vpath_search_tests {
    use {super::*, std::ffi::CString};

    /// `vpath_index` counts the directives walked before the hit and
    /// `path_index` names the directory within the matching directive; a miss
    /// leaves `vpath_index` one past the last directive.
    #[test]
    fn reports_vpath_and_path_indices() {
        crate::entry::initialize_stopchar_map();
        let ctx = crate::execctx::ExecContext::default();
        let root = std::env::temp_dir().join(format!("vpath_search_idx_{}", std::process::id()));
        let (da, db1, db2) = (root.join("a"), root.join("b1"), root.join("b2"));
        for d in [&da, &db1, &db2] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::write(db2.join("hit.vsb"), b"").unwrap();
        let directive = |pat: &str, dirs: String| {
            let pattern = CString::new(pat).unwrap();
            let dirpath = CString::new(dirs).unwrap();
            // SAFETY: owned NUL-terminated strings, leaked into the vpath chain.
            unsafe { construct_vpath_list(&ctx, pattern.into_raw(), dirpath.into_raw()) }.unwrap();
        };
        directive("%.vsa", da.to_str().unwrap().to_owned());
        directive(
            "%.vsb",
            format!("{}:{}", db1.to_str().unwrap(), db2.to_str().unwrap()),
        );

        let search = |name: &str| {
            let cname = CString::new(name).unwrap();
            let (mut vi, mut pi) = (99, 99);
            // SAFETY: NUL-terminated name; null mtime slot.
            let found = unsafe {
                vpath_search(
                    &ctx,
                    cname.as_ptr(),
                    null_mut(),
                    Some(&mut vi),
                    Some(&mut pi),
                )
            }
            .unwrap()
            .map(|c| c.to_bytes().to_vec());
            (found, vi, pi)
        };

        let (found, vi, pi) = search("hit.vsb");
        let mut want = db2.to_str().unwrap().as_bytes().to_vec();
        want.extend_from_slice(b"/hit.vsb");
        assert_eq!(found, Some(want));
        // `construct_vpath_list` pushes at the front (`build_vpath_lists`
        // reverses later), so `%.vsb` is directive 0 here.
        assert_eq!((vi, pi), (0, 1));

        let (found, vi, pi) = search("miss.vsb");
        assert_eq!((found, vi, pi), (None, 2, 0));

        // Absolute names are never searched and leave the slots untouched.
        let (found, vi, pi) = search("/hit.vsb");
        assert_eq!((found, vi, pi), (None, 99, 99));
        let _ = std::fs::remove_dir_all(&root);
    }
}

#[cfg(test)]
mod vpath_variable_rejection_tests {
    //! Since #442 `vpath_from_variable` and `build_vpath_lists` return
    //! `Result`: a `VPATH`/`GPATH` value that cannot be expanded comes back as
    //! a rejection instead of ending the process from inside the vpath setup.

    use {
        super::{build_vpath_lists, vpath_from_variable},
        crate::build_result::BuildError,
        std::ffi::CString,
    };

    /// Define `name` as a recursive global variable holding `value`.
    ///
    /// # Safety
    /// `ctx` must have its global variable set initialized.
    unsafe fn define_recursive(ctx: &crate::execctx::ExecContext, name: &str, value: &str) {
        let cname = CString::new(name).unwrap();
        let cvalue = CString::new(value).unwrap();
        crate::variable::define_variable_in_set(
            ctx,
            cname.as_ptr(),
            name.len() as crate::ffi_types::size_t,
            cvalue.as_ptr(),
            crate::variable::o_file,
            1,
            ctx.variable_globals.global_variable_set.as_ptr(),
            ::core::ptr::null::<crate::floc::Floc>(),
        ).expect("test fixture defines a well-formed name");
    }

    fn fresh_ctx() -> crate::execctx::ExecContext {
        crate::entry::initialize_stopchar_map();
        let ctx = crate::execctx::ExecContext::default();
        // SAFETY: fresh context; each table is initialized once.
        unsafe {
            crate::function::hash_init_function_table(&ctx);
            crate::variable::init_hash_global_variable_set(&ctx);
        }
        ctx
    }

    /// `$(word 1)` is a builtin called with the wrong number of arguments, so
    /// expanding it is refused — and the refusal now travels out of the vpath
    /// setup rather than exiting.
    #[test]
    fn rejected_vpath_value_propagates() {
        let ctx = fresh_ctx();
        // SAFETY: NUL-terminated names; single-threaded fresh context.
        unsafe {
            define_recursive(&ctx, "VPATH", "$(word 1)");
            assert!(matches!(
                vpath_from_variable(&ctx, b"VPATH\0"),
                Err(BuildError::Failure)
            ));
            assert!(
                matches!(build_vpath_lists(&ctx), Err(BuildError::Failure)),
                "the rejection must reach `build_vpath_lists`, which `main_0` propagates"
            );
        }
    }

    /// A well-formed value still builds its chain, and an empty or
    /// whitespace-only one is ignored rather than treated as a failure.
    #[test]
    fn well_formed_and_empty_values_still_build() {
        let ctx = fresh_ctx();
        // SAFETY: as above.
        unsafe {
            define_recursive(&ctx, "VPATH", "   ");
            assert!(
                vpath_from_variable(&ctx, b"VPATH\0")
                    .expect("well-formed")
                    .is_none(),
                "a whitespace-only value yields no chain"
            );

            define_recursive(&ctx, "GPATH", "src:include");
            assert!(
                vpath_from_variable(&ctx, b"GPATH\0")
                    .expect("well-formed")
                    .is_some(),
                "a real search path yields a chain"
            );
            assert!(build_vpath_lists(&ctx).is_ok());
        }
    }

    /// The pre-cleanup `install_variable_vpaths`, kept verbatim as an oracle.
    unsafe fn install_variable_vpaths_unsafe_oracle(
        ctx: &crate::execctx::ExecContext,
    ) -> Result<(), crate::build_result::BuildError> {
        if let Some(list) = vpath_from_variable(ctx, b"VPATH\0")? {
            ctx.general_vpath.0.set(list);
        }
        if let Some(list) = vpath_from_variable(ctx, b"GPATH\0")? {
            ctx.gpaths.0.set(list);
        }
        Ok(())
    }

    /// Shape of an installed chain: its search-path entries, or `None`.
    fn chain_dirs(chain: &crate::execctx::VpathChain) -> Option<Vec<Vec<u8>>> {
        let list = chain.0.get();
        // SAFETY: a non-null chain head was just built by `vpath_from_variable`.
        (!list.is_null()).then(|| unsafe {
            super::searchpath_entries(list)
                .iter()
                .map(|&d| ::core::ffi::CStr::from_ptr(d).to_bytes().to_vec())
                .collect()
        })
    }

    /// The safe `install_variable_vpaths` installs the same `VPATH`/`GPATH`
    /// chains as the original, and stops on the same rejection.
    #[test]
    fn install_variable_vpaths_matches_oracle() {
        let cases: [(&str, &str); 5] = [
            ("", ""),
            ("src:include/", ""),
            ("   ", "lib  obj"),
            ("a:b", "c"),
            ("$(word 1)", "c"),
        ];
        for (vpath, gpath) in cases {
            let run = |oracle: bool| {
                let ctx = fresh_ctx();
                // SAFETY: fresh single-threaded context.
                let result = unsafe {
                    define_recursive(&ctx, "VPATH", vpath);
                    define_recursive(&ctx, "GPATH", gpath);
                    if oracle {
                        install_variable_vpaths_unsafe_oracle(&ctx)
                    } else {
                        super::install_variable_vpaths(&ctx)
                    }
                };
                (
                    result.is_ok(),
                    chain_dirs(&ctx.general_vpath),
                    chain_dirs(&ctx.gpaths),
                )
            };
            assert_eq!(run(false), run(true), "VPATH={vpath:?} GPATH={gpath:?}");
        }
    }

    /// `vpath_chain_from_expansion` skips leading whitespace, ignores blank
    /// values, and always leaves the directive-built `vpaths` chain in place.
    #[test]
    fn chain_from_expansion_skips_blanks_and_restores_chain() {
        let ctx = fresh_ctx();
        let sentinel = ::core::ptr::NonNull::<super::Vpath>::dangling().as_ptr();
        ctx.vpaths.0.set(sentinel);
        let mut blank = *b" \t \0";
        let mut empty = *b"\0";
        let mut dirs = *b"  src:include/\0";
        // SAFETY: NUL-terminated local buffers; single-threaded fresh context.
        unsafe {
            for buf in [&mut blank[..], &mut empty[..]] {
                assert!(
                    super::vpath_chain_from_expansion(&ctx, buf.as_mut_ptr().cast())
                        .expect("well-formed")
                        .is_none()
                );
                assert_eq!(ctx.vpaths.0.get(), sentinel);
            }
            let list = super::vpath_chain_from_expansion(&ctx, dirs.as_mut_ptr().cast())
                .expect("well-formed")
                .expect("a real search path yields a chain");
            assert_eq!(ctx.vpaths.0.get(), sentinel, "saved chain restored");
            assert_eq!((*list).npaths, 2);
            assert_eq!((*list).maxlen, b"include".len());
            assert!((*list).next.is_null());
            assert_eq!(
                ::core::ffi::CStr::from_ptr((*list).pattern).to_bytes(),
                b"%"
            );
        }
        // The sentinel is never dereferenced; drop it before `ctx` goes away.
        ctx.vpaths.0.set(::core::ptr::null_mut());
    }
}
