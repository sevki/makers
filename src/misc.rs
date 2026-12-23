//! Miscellaneous generally-useful functions: checked allocation, token
//! scanning, temporary files, and small string helpers.
//!
//! Port of `misc.c`. Most helpers still traffic in raw C strings because
//! their callers (the makefile reader, the variable expander, the job
//! runner) are still C-shaped.

#[cfg(target_family = "wasm")]
use crate::compat::{getpid, mkstemp, umask};
use ::core::{
    ffi::{c_char, c_longlong, c_uint, c_ulonglong, c_void},
    ptr::{null, null_mut},
};
#[cfg(unix)]
use libc::{mkstemp, umask};

use libc::{
    __errno_location, EINTR, calloc, free, malloc, realloc, sprintf, strdup, strerror, strlen,
    strndup,
};

use crate::{
    entry::{posix_pedantic, stopchar_map},
    ffi_types::{mode_t, pid_t, size_t},
    file::nameseq,
    floc::Floc,
    output::{FmtArg, error, out_of_memory},
    posixos::os_anontmp,
};

/// Character-class bits in `stopchar_map` (see `makeint.h`).
const MAP_NUL: i32 = 0x0001;
const MAP_BLANK: i32 = 0x0002;
const MAP_NEWLINE: i32 = 0x0004;
const MAP_VARSEP: i32 = 0x0080;
const MAP_DIRSEP: i32 = 0x8000;
const MAP_SPACE: i32 = MAP_BLANK | MAP_NEWLINE;

/// `STOP_SET (c, mask)` from `makeint.h`: is `c` in any of the character
/// classes selected by `mask`?
fn stop_set(c: c_char, mask: i32) -> bool {
    stopchar_map()[c as u8 as usize] as i32 & mask != 0
}

#[inline]
unsafe fn free_ns(n: *mut nameseq) {
    free(n as *mut c_void);
}

/// Why [`make_toui`] rejected its input, mirroring C `make_toui`'s two error
/// messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MakeToUiError {
    /// The string was empty (C "Missing value").
    Missing,
    /// No digits, or trailing non-digit characters (C "Invalid value").
    Invalid,
}

/// Parse the leading base-10 unsigned integer of `bytes` with C `strtoul`
/// semantics: skip leading whitespace and an optional `+`/`-` sign, then take
/// the run of decimal digits. Returns `Err(Missing)` for empty input and
/// `Err(Invalid)` when there are no digits or any trailing non-digit characters
/// remain (the C "Missing value"/"Invalid value" cases), else `Ok(value)`.
///
/// On this target `c_ulong` is `u64`, so the magnitude is accumulated in `u64`
/// and saturated exactly as `strtoul` clamps to `ULONG_MAX`, then truncated to
/// `u32` like the `(unsigned int)` cast in C `make_toui`; a `-` sign wraps
/// through that cast the same way.
pub(crate) fn parse_uint_strtoul(bytes: &[u8]) -> Result<u32, MakeToUiError> {
    if bytes.is_empty() {
        return Err(MakeToUiError::Missing);
    }
    // C-locale isspace, which `strtoul` skips: space, \t, \n, \v, \f, \r.
    const WS: &[u8] = b" \t\n\x0b\x0c\r";
    let mut rest = bytes;
    while let [c, tail @ ..] = rest {
        if WS.contains(c) {
            rest = tail;
        } else {
            break;
        }
    }
    let negate = matches!(rest.first(), Some(b'-'));
    if matches!(rest.first(), Some(b'+' | b'-')) {
        rest = &rest[1..];
    }
    let ndigits = rest.iter().take_while(|b| b.is_ascii_digit()).count();
    if ndigits == 0 || ndigits != rest.len() {
        return Err(MakeToUiError::Invalid);
    }
    let mut mag: u64 = 0;
    for &d in &rest[..ndigits] {
        mag = mag.saturating_mul(10).saturating_add(u64::from(d - b'0'));
    }
    Ok(if negate { 0u64.wrapping_sub(mag) } else { mag } as u32)
}

/// Safe port of make's `make_toui`: parse `s` as a base-10 unsigned integer,
/// returning `Err` for the C "Missing value"/"Invalid value" cases. See
/// [`parse_uint_strtoul`] for the exact `strtoul`-matching semantics.
pub fn make_toui(s: &::core::ffi::CStr) -> Result<u32, MakeToUiError> {
    parse_uint_strtoul(s.to_bytes())
}

/// Format `val` into `buf` as decimal; returns `buf`.
/// # Safety
/// `buf` must be large enough for the formatted value and its terminator.
pub unsafe fn make_lltoa(val: c_longlong, buf: *mut c_char) -> *mut c_char {
    sprintf(buf, c"%lld".as_ptr(), val);
    buf
}

/// Format `val` into `buf` as decimal; returns `buf`.
/// # Safety
/// `buf` must be large enough for the formatted value and its terminator.
pub unsafe fn make_ulltoa(val: c_ulonglong, buf: *mut c_char) -> *mut c_char {
    sprintf(buf, c"%llu".as_ptr(), val);
    buf
}

/// Order two strings the way make's `alpha_compare` does: by the signed
/// difference of their first bytes when those differ (`char` is signed on the
/// supported targets), otherwise by a `strcmp`-equivalent unsigned byte
/// comparison.
///
/// This replaces the c2rust `qsort` comparator `unsafe extern "C" fn
/// alpha_compare(*const c_void, *const c_void) -> i32` — a safe `Ordering` over
/// byte slices is what a Rust `sort_by` wants, and it lets callers drop the
/// `void*`/`qsort` FFI entirely. The original is preserved verbatim as a test
/// oracle (see `alpha_compare_tests`). An absent first byte (empty slice) is
/// treated as the NUL the C code reads at `*s`, so the ordering matches
/// `alpha_compare` for every input, including empty operands.
pub(crate) fn alpha_cmp(a: &[u8], b: &[u8]) -> ::core::cmp::Ordering {
    let c1 = a.first().copied().unwrap_or(0);
    let c2 = b.first().copied().unwrap_or(0);
    if c1 != c2 {
        // Promote through `c_char` so the first differing byte's sign follows
        // the target's `char` signedness, exactly as `*s1 as i32 - *s2 as i32`.
        (c1 as c_char as i32).cmp(&(c2 as c_char as i32))
    } else {
        // Equal first byte (or both empty): `strcmp`, i.e. unsigned
        // lexicographic order. These strings carry no interior NUL, so the
        // shorter-is-a-prefix case matches `strcmp` reaching the terminator.
        a.cmp(b)
    }
}

/// Collapse backslash-newline continuations in `buf` in place, returning the
/// new length. `is_blank` classifies `MAP_BLANK` bytes (space/tab) and
/// `posix_pedantic` selects POSIX whitespace handling.
///
/// Pure port of [`collapse_continuations`]: the write cursor `out` never
/// overtakes the read cursor `in_0`, so the in-place rewrite — and the backward
/// scans over the already-written output — are sound. Mirrors the C exactly,
/// including the trailing-backslash halving (a run is shortened by copying
/// fewer bytes), the odd-`$` escape (`$\n` collapses to nothing), and the
/// non-POSIX trimming of whitespace before a folded newline.
fn collapse_continuations_bytes(
    buf: &mut [u8],
    posix: bool,
    is_blank: impl Fn(u8) -> bool,
) -> usize {
    let mut out = 0usize;
    let mut in_0 = 0usize;
    // First newline, or leave the line untouched when there is none.
    let mut q = match buf.iter().position(|&c| c == b'\n') {
        Some(i) => i,
        None => return buf.len(),
    };
    loop {
        // Length of the backslash run immediately preceding the newline.
        let backslashes = buf[..q].iter().rev().take_while(|&&c| c == b'\\').count();

        // Output up to the newline, halving any trailing backslash run (an odd
        // run also drops the backslash that escapes the newline).
        let out_line_length = q - in_0 - backslashes.div_ceil(2);
        if out != in_0 {
            buf.copy_within(in_0..in_0 + out_line_length, out);
        }
        out += out_line_length;
        in_0 = q + 1;

        if backslashes % 2 == 1 {
            // Escaped newline: skip it and any leading whitespace on the next
            // line.
            while in_0 < buf.len() && is_blank(buf[in_0]) {
                in_0 += 1;
            }

            // A newline preceded by an odd number of '$'s is escaped: `$\n`
            // turns into nothing rather than a space.
            let mut dp = out;
            while dp > 0 && buf[dp - 1] == b'$' {
                dp -= 1;
            }
            let dollar = !(out - dp).is_multiple_of(2);
            if dollar {
                out -= 1;
            }

            // Unless in POSIX mode, also collapse preceding whitespace.
            if !posix {
                while out > 0 && is_blank(buf[out - 1]) {
                    out -= 1;
                }
            }

            if !dollar {
                buf[out] = b' ';
                out += 1;
            }
        } else {
            // The newline was not escaped: keep it.
            buf[out] = b'\n';
            out += 1;
        }

        match buf[in_0..].iter().position(|&c| c == b'\n') {
            Some(rel) => q = in_0 + rel,
            None => break,
        }
    }

    // Copy the remaining tail down.
    let tail = buf.len() - in_0;
    if out != in_0 {
        buf.copy_within(in_0..buf.len(), out);
    }
    out + tail
}

/// Discard each backslash-newline and any following white space, in place.
/// Backslash-backslash-newline pairs become backslash-newlines.
/// # Safety
/// `line` must be a valid, writable NUL-terminated string.
pub unsafe fn collapse_continuations(ctx: &crate::execctx::ExecContext, line: *mut c_char) {
    let len = strlen(line);
    // Include the existing NUL slot so the new terminator is written by
    // indexing rather than raw pointer arithmetic.
    let buf = ::core::slice::from_raw_parts_mut(line.cast::<u8>(), len + 1);
    let new_len = collapse_continuations_bytes(&mut buf[..len], posix_pedantic(ctx), |c| {
        stop_set(c_char::from_ne_bytes([c]), MAP_BLANK)
    });
    buf[new_len] = 0;
}

/// Write `n` spaces to stdout.
/// # Safety
/// Always safe; unsafe only for C-API signature compatibility.
pub fn print_spaces(n: c_uint) {
    use std::io::Write;
    // No flush: the caller's trace line follows in the same Rust stdout
    // buffer and flushes both together, as the C putchar+printf+fflush did.
    let _ = std::io::stdout().write_all(&vec![b' '; n as usize]);
}

/// Concatenate byte strings, returning the joined bytes as an owned,
/// NUL-terminated buffer. Empty arguments contribute nothing.
///
/// Safe and pure: no raw pointers, no shared state, no `ctx`. Callers
/// bridging from C strings build `args` with [`cstr_bytes_or_empty`].
pub fn concat(args: &[&[u8]]) -> Vec<u8> {
    let mut buf: Vec<u8> = Vec::new();
    for &s in args {
        if !s.is_empty() {
            buf.extend_from_slice(s);
        }
    }
    buf.push(0);
    buf
}

/// View a NUL-terminated C string as a byte slice up to (not including) its
/// terminator, or an empty slice for a null pointer — the FFI-boundary
/// counterpart callers use to build [`concat`]'s `args`.
///
/// # Safety
/// `p` must be null or point to a valid NUL-terminated C string.
pub unsafe fn cstr_bytes_or_empty<'a>(p: *const c_char) -> &'a [u8] {
    if p.is_null() {
        &[]
    } else {
        ::core::ffi::CStr::from_ptr(p).to_bytes()
    }
}

/// The PID of this make process.
#[cfg(unix)]
pub fn make_pid() -> pid_t {
    // Kernel PIDs are bounded by `pid_max` (<= 2^22), so they always fit.
    pid_t::try_from(std::process::id()).unwrap_or(pid_t::MAX)
}

/// The PID of this make process (a fixed stand-in on wasm).
#[cfg(target_family = "wasm")]
pub fn make_pid() -> pid_t {
    getpid()
}

/// Like `malloc` but abort via `out_of_memory` instead of returning null.
///
/// The caller owns the returned (uninitialized) allocation and must release
/// it with `free`; producing the pointer is safe, using it is not.
pub fn xmalloc(size: size_t) -> *mut c_void {
    // malloc(0) is unpredictable; avoid it.
    let size = if size != 0 { size } else { 1 };
    // SAFETY: `malloc` has no preconditions; a null result is handled below.
    // This is the FFI allocation itself, so the block cannot be removed while
    // callers still hand the memory to `free`.
    let result = unsafe { malloc(size) };
    if result.is_null() {
        out_of_memory();
    }
    result
}

/// Like `calloc` but abort via `out_of_memory` instead of returning null.
///
/// The returned pointer is a fresh, zeroed, non-null `malloc`-family
/// allocation of at least `size` bytes; the caller owns it and must release
/// it with `free`.
pub fn xcalloc(size: size_t) -> *mut c_void {
    // SAFETY: `calloc` has no preconditions; a null result is handled below.
    // It must stay a libc allocation because callers release it with `free`.
    let result = unsafe { calloc(if size != 0 { size } else { 1 }, 1) };
    if result.is_null() {
        out_of_memory();
    }
    result
}

/// Like `realloc` but abort via `out_of_memory` instead of returning null.
/// # Safety
/// `ptr` must be null or a live `malloc`-family allocation; it is consumed.
pub unsafe fn xrealloc(ptr: *mut c_void, mut size: size_t) -> *mut c_void {
    if size == 0 {
        size = 1;
    }
    let result = if !ptr.is_null() {
        realloc(ptr, size)
    } else {
        malloc(size)
    };
    if result.is_null() {
        out_of_memory();
    }
    result
}

/// Like `strdup` but abort via `out_of_memory` instead of returning null.
/// # Safety
/// `ptr` must be a valid NUL-terminated string.
pub unsafe fn xstrdup(ptr: *const c_char) -> *mut c_char {
    let result = strdup(ptr);
    if result.is_null() {
        out_of_memory();
    }
    result
}

/// Like `strndup` but abort via `out_of_memory` instead of returning null.
/// # Safety
/// `str` must be valid for reads of up to `length` bytes.
pub unsafe fn xstrndup(str: *const c_char, length: size_t) -> *mut c_char {
    let result = strndup(str, length);
    if result.is_null() {
        out_of_memory();
    }
    result
}

/// Limited INDEX: search the byte slice `hay` for the first occurrence of the
/// byte `c`, returning its index, or `None` if absent.
///
/// `hay` is the original `s..limit` range; `Option<usize>` replaces the
/// original pointer/null result. An empty slice yields `None`, which also
/// removes the null/empty-range hazard the old pointer signature carried.
pub fn lindex(hay: &[u8], c: u8) -> Option<usize> {
    hay.iter().position(|&b| b == c)
}

/// Return the offset within `s` of the first whitespace byte (make's
/// `MAP_SPACE` class). `s` should be the bytes of a NUL-terminated string
/// *without* the trailing NUL (e.g. via `&buf[..strlen]`); the end of the
/// slice plays the role of the NUL terminator, so a token that runs to the
/// end of `s` yields `s.len()`. This is the offset form of make's
/// `end_of_token`, which returns the address of the first whitespace-or-NUL.
pub fn end_of_token(s: &[u8]) -> usize {
    s.iter()
        .position(|&b| stop_set(b as c_char, MAP_SPACE))
        .unwrap_or(s.len())
}

/// Return the offset within `s` of the first non-whitespace byte (make's
/// `MAP_SPACE` class). As with [`end_of_token`], `s` is a NUL-terminated
/// string's bytes *without* the NUL (or any bounded suffix of one); the end
/// of the slice plays the NUL's role, so an all-blank `s` yields `s.len()`.
/// This is the offset form of make's `next_token`, which returns the address
/// of the first non-blank byte.
pub fn next_token(s: &[u8]) -> usize {
    s.iter()
        .position(|&b| i32::from(stopchar_map()[usize::from(b)]) & MAP_SPACE == 0)
        .unwrap_or(s.len())
}

/// `bytes` starts at the character after a `$` that introduces a variable
/// reference; return the number of bytes consumed, i.e. the offset of the first
/// character after the `$(...)`/`${...}`/`$X` reference, honoring nested
/// parentheses or braces. `bytes` must contain the terminating NUL slot.
pub fn skip_reference(bytes: &[u8]) -> usize {
    let openparen = bytes[0] as c_char;
    let mut count: i32 = 1;

    if openparen == 0 {
        return 0;
    }
    let closeparen: c_char = if openparen as i32 == '(' as i32 {
        ')' as c_char
    } else if openparen as i32 == '{' as i32 {
        '}' as c_char
    } else {
        // Single-character reference like $X.
        return 1;
    };

    let mut p = 0usize;
    loop {
        p += 1;
        let c = bytes[p] as c_char;
        // MAP_VARSEP marks ()/{} characters; skip everything else quickly.
        if !stop_set(c, MAP_NUL | MAP_VARSEP) {
            continue;
        }
        if c == 0 {
            break;
        }
        if c == openparen {
            count += 1;
        } else if c == closeparen {
            count -= 1;
            if count == 0 {
                p += 1;
                break;
            }
        }
    }
    p
}

/// Find the next token in `*ptr`, advancing `*ptr` past it. Returns the
/// token's address (and its length in `*lengthptr` when non-null), or null
/// when no token remains.
/// # Safety
/// `*ptr` must be a valid NUL-terminated string; `lengthptr` must be null or
/// valid for writes.
pub unsafe fn find_next_token(ptr: *mut *const c_char, lengthptr: *mut size_t) -> *mut c_char {
    let cursor = &mut *ptr;
    // Skip leading blanks (make's `next_token`) without measuring the suffix.
    let start = *cursor;
    let p = start.wrapping_add(
        (0..)
            .take_while(|&i| stop_set(*start.wrapping_add(i), MAP_SPACE))
            .count(),
    );
    // `find_next_token` is called once per token over a whitespace-separated
    // list, so it must NOT measure the whole remaining suffix (e.g. via
    // `strlen` + `end_of_token`) per call — that would regress tokenization
    // from O(n) to O(n^2). Scan only the current token, stopping at the first
    // blank/NUL. `next_token` already skipped leading blanks, so an empty
    // token means `p` sits on the terminating NUL: no token remains.
    let len = (0..)
        .take_while(|&i| !stop_set(*p.wrapping_add(i), MAP_SPACE | MAP_NUL))
        .count();
    if len == 0 {
        return null_mut();
    }
    *cursor = p.wrapping_add(len);
    if let Some(lengthptr) = lengthptr.as_mut() {
        *lengthptr = len;
    }
    p.cast_mut()
}

/// unlink(2) via `std::fs::remove_file`, with the C call sites' EINTR retry
/// folded in. Returns 0/-1 like the C call and leaves errno set on failure so
/// the callers' perror-style paths print identical bytes.
/// # Safety
/// `name` must be a valid NUL-terminated path.
pub unsafe fn unlink_c(name: *const c_char) -> i32 {
    match remove_file_retrying(::core::ffi::CStr::from_ptr(name)) {
        Ok(()) => 0,
        Err(e) => {
            crate::entry::set_errno(e.raw_os_error().unwrap_or(0));
            -1
        }
    }
}

/// Write all of `bytes` to `fd`, retrying on EINTR and short writes
/// (`write_all`'s exact contract). On failure errno is left set by the
/// failing write(2), and the same error is returned.
/// # Safety
/// `fd` must be an open descriptor that stays open for the whole call; it is
/// borrowed, never closed.
pub unsafe fn writebuf(fd: i32, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    // Borrow the fd as a File without taking ownership.
    let mut f =
        ::core::mem::ManuallyDrop::new(<std::fs::File as std::os::fd::FromRawFd>::from_raw_fd(fd));
    f.write_all(bytes)
}

/// Fill `buf` from `fd`, retrying on EINTR and short reads. Returns the
/// number of bytes read, which is short of `buf.len()` only at EOF. Any read
/// error is returned, even after a partial read, as the C loop did.
/// # Safety
/// `fd` must be an open descriptor that stays open for the whole call; it is
/// borrowed, never closed.
pub unsafe fn readbuf(fd: i32, buf: &mut [u8]) -> std::io::Result<usize> {
    use std::io::Read;
    // Borrow the fd as a File without taking ownership.
    let mut f =
        ::core::mem::ManuallyDrop::new(<std::fs::File as std::os::fd::FromRawFd>::from_raw_fd(fd));
    let mut done = 0usize;
    while done < buf.len() {
        match f.read(&mut buf[done..]) {
            Ok(0) => break,
            Ok(n) => done += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(done)
}

/// Free a chain of `nameseq` structures (the names themselves are cached and
/// not freed).
/// # Safety
/// `ns` must be null or an `xmalloc`-owned chain; the nodes are freed.
pub unsafe fn free_ns_chain(mut ns: *mut nameseq) {
    while let Some(node) = ns.as_ref() {
        let t = ns;
        ns = node.next;
        free_ns(t);
    }
}

/// The name of the marker file that makes [`spin`] wait: `.make-spin-<kind>`.
fn spin_file_name(kind: &str) -> String {
    format!(".make-spin-{kind}")
}

/// Debugging aid: while a file `.make-spin-<kind>` exists, sleep in a loop.
/// Lets a developer attach a debugger to this process.
pub fn spin(kind: &str) {
    let name = spin_file_name(kind);
    let spinfile = std::path::Path::new(&name);
    if crate::fs::exists(spinfile) {
        eprintln!("SPIN on {name}");
        while crate::fs::exists(spinfile) {
            std::thread::sleep(std::time::Duration::from_secs(1));
        }
    }
}

#[cfg(test)]
mod xcalloc_tests {
    use super::{free, xcalloc};

    #[test]
    fn xcalloc_returns_zeroed_non_null_memory() {
        for size in [0usize, 1, 7, 64, 4096] {
            let p = xcalloc(size).cast::<u8>();
            assert!(!p.is_null());
            // SAFETY: `xcalloc` returned at least `max(size, 1)` zeroed bytes.
            let bytes = unsafe { ::core::slice::from_raw_parts(p, size.max(1)) };
            assert!(bytes.iter().all(|&b| b == 0));
            // SAFETY: `p` is a live `calloc` allocation owned by this test.
            unsafe { free(p.cast()) };
        }
    }
}

#[cfg(test)]
mod spin_tests {
    use super::{spin, spin_file_name};
    use ::core::ffi::{CStr, c_char};
    use libc::{sleep, sprintf};

    use crate::stdio::FILE;

    extern "C" {
        static mut stderr: *mut FILE;
        fn fprintf(stream: *mut FILE, format: *const c_char, ...) -> i32;
    }

    /// The original c2rust `spin`, kept verbatim as a differential oracle.
    unsafe fn spin_unsafe_oracle(type_0: *const c_char) {
        let mut filenm: [c_char; 256] = [0; 256];

        sprintf(filenm.as_mut_ptr(), c".make-spin-%s".as_ptr(), type_0);
        let spinfile = crate::fs::path_from_c(CStr::from_ptr(filenm.as_ptr()));
        if crate::fs::exists(spinfile) {
            fprintf(stderr, c"SPIN on %s\n".as_ptr(), filenm.as_ptr());
            while crate::fs::exists(spinfile) {
                sleep(1);
            }
        }
    }

    #[test]
    fn file_name_matches_oracle_sprintf() {
        for kind in [c"main-entry", c"", c"x y", c"a/b"] {
            let mut buf: [c_char; 256] = [0; 256];
            // SAFETY: `buf` is large enough for every short `kind` above, and
            // `kind` is NUL-terminated.
            unsafe { sprintf(buf.as_mut_ptr(), c".make-spin-%s".as_ptr(), kind.as_ptr()) };
            // SAFETY: `sprintf` NUL-terminated `buf`.
            let want = unsafe { CStr::from_ptr(buf.as_ptr()) };
            assert_eq!(
                spin_file_name(kind.to_str().unwrap()).as_bytes(),
                want.to_bytes()
            );
        }
    }

    #[test]
    fn returns_immediately_without_marker_file() {
        let kind = c"unit-test-no-such-marker";
        assert!(!crate::fs::exists(std::path::Path::new(&spin_file_name(
            kind.to_str().unwrap(),
        ))));
        spin(kind.to_str().unwrap());
        // SAFETY: `kind` is NUL-terminated; the marker is absent so it returns.
        unsafe { spin_unsafe_oracle(kind.as_ptr()) };
    }
}

/// Debugging aid: append a line, tagged with the PID, to `/tmp/gmkdebug.log`.
///
/// # Safety
/// `msg` must be null or a valid NUL-terminated string.
/// Coalesce a possibly-null debug string to a printable `(null)` sentinel.
fn or_null_sentinel(msg: *const c_char) -> *const c_char {
    if msg.is_null() {
        c"(null)".as_ptr()
    } else {
        msg
    }
}

pub unsafe fn dbg(msg: *const c_char) {
    use std::io::Write;
    let Ok(mut fp) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open("/tmp/gmkdebug.log")
    else {
        return;
    };
    let text = ::core::ffi::CStr::from_ptr(or_null_sentinel(msg)).to_bytes();
    let _ = write!(fp, "{}: ", make_pid() as c_uint);
    let _ = fp.write_all(text);
    let _ = fp.write_all(b"\n");
}

const DEFAULT_TMPDIR: &::core::ffi::CStr = c"/tmp";
const DEFAULT_TMPFILE: &::core::ffi::CStr = c"GmXXXXXX";

/// Outcome of probing one `$TMPDIR`-style environment variable.
#[derive(Debug, PartialEq, Eq)]
enum TmpdirCandidate {
    /// Unset or empty: skip silently.
    Unset,
    /// Set and pointing at a usable directory; carries an owned copy of the value.
    Usable(::std::ffi::CString),
    /// Set but unusable (missing, stat error, or not a directory): already
    /// reported, and means the caller should fall back to the default.
    Invalid,
}

/// The bare `strerror` text for an I/O error, without std's
/// ` (os error N)` suffix, so messages match the C `strerror(errno)` output.
pub(crate) fn strerror_text(e: &::std::io::Error) -> String {
    let text = e.to_string();
    e.raw_os_error()
        .and_then(|code| text.strip_suffix(&format!(" (os error {code})")))
        .map_or_else(|| text.clone(), str::to_owned)
}

/// Probe one candidate environment variable, reporting any set-but-unusable
/// value via `error`. Pulled out of `get_tmpdir` to keep that function flat.
fn eval_tmpdir_var(ctx: &crate::execctx::ExecContext, var: &::core::ffi::CStr) -> TmpdirCandidate {
    use crate::fs::{OsStrExt, OsStringExt};

    let Some(val) =
        ::std::env::var_os(::std::ffi::OsStr::from_bytes(var.to_bytes())).filter(|v| !v.is_empty())
    else {
        return TmpdirCandidate::Unset;
    };
    // Environment values never contain an interior NUL.
    let Ok(val) = ::std::ffi::CString::new(val.into_vec()) else {
        return TmpdirCandidate::Unset;
    };

    let reason = match crate::fs::metadata(crate::fs::path(val.as_bytes())) {
        Ok(md) if md.is_dir() => return TmpdirCandidate::Usable(val),
        Ok(_) => String::from("not a directory"),
        Err(e) => strerror_text(&e),
    };
    let reason = ::std::ffi::CString::new(reason).unwrap_or_default();
    // SAFETY: the format string and every `FmtArg::Str` point at live,
    // NUL-terminated `CStr`/`CString`s that outlive the call, and the three
    // `%s` specifiers match the three arguments.
    unsafe {
        error(
            ctx,
            null::<Floc>(),
            0,
            c"%s value %s: %s".as_ptr(),
            &[
                FmtArg::Str(var.as_ptr()),
                FmtArg::Str(val.as_ptr()),
                FmtArg::Str(reason.as_ptr()),
            ],
        );
    }
    TmpdirCandidate::Invalid
}

/// Return the directory for temporary files: `$MAKE_TMPDIR`, `$TMPDIR`, or
/// the default, in that order, warning about set-but-unusable values. The
/// result is computed once per run and cached, as an owned copy, on
/// `ctx.tmpdir`.
///
/// # Safety
/// Reads the environment; the caller's `ExecContext` must not be shared
/// across concurrent callers without synchronization.
pub unsafe fn get_tmpdir(ctx: &crate::execctx::ExecContext) -> ::std::ffi::CString {
    if let Some(cached) = ctx.tmpdir.borrow().clone() {
        return cached;
    }
    let mut found = false;
    for var in [c"MAKE_TMPDIR", c"TMPDIR"] {
        match eval_tmpdir_var(ctx, var) {
            TmpdirCandidate::Unset => {}
            TmpdirCandidate::Usable(dir) => {
                *ctx.tmpdir.borrow_mut() = Some(dir.clone());
                return dir;
            }
            TmpdirCandidate::Invalid => found = true,
        }
    }

    let dir = DEFAULT_TMPDIR.to_owned();
    *ctx.tmpdir.borrow_mut() = Some(dir.clone());
    if found {
        error(
            ctx,
            null::<Floc>(),
            0,
            c"using default temporary directory '%s'".as_ptr(),
            &[FmtArg::Str(dir.as_ptr())],
        );
    }
    dir
}

/// Build the mkstemp template `<tmpdir>/GmXXXXXX`, joining with `/` unless
/// the temporary directory already ends in a directory separator.
pub fn get_tmptemplate(ctx: &crate::execctx::ExecContext) -> ::std::ffi::CString {
    // SAFETY: `get_tmpdir` only reads the environment and `ctx`'s cache; the
    // caller's `ExecContext` is borrowed for this single-threaded call.
    let mut template = unsafe { get_tmpdir(ctx) }.into_bytes();
    let ends_in_sep = template
        .last()
        .is_some_and(|&c| stop_set(c_char::from_ne_bytes([c]), MAP_DIRSEP));
    if !ends_in_sep {
        template.push(b'/');
    }
    template.extend_from_slice(DEFAULT_TMPFILE.to_bytes());
    ::std::ffi::CString::new(template)
        .expect("a C-string directory plus a literal file name has no interior NUL")
}

/// Create a temporary file and return its file descriptor, or -1 on failure
/// (after reporting an error). If `name` is null the file is anonymous
/// (unlinked immediately, or created with `os_anontmp`); otherwise `*name`
/// receives the `xmalloc`'d file name.
///
/// # Safety
/// `name` must be null or valid for writes; the caller takes ownership of
/// `*name`.
/// Create a named temporary file with `mkstemp` and return its descriptor
/// together with the `xmalloc`'d file name the caller owns (and frees). On
/// failure reports the error and returns `(-1, null)`.
///
/// Replaces the c2rust `get_tmpfd(name: *mut *mut c_char)` out-parameter: the
/// descriptor and the name are the result, so callers no longer thread a
/// pointer-to-pointer, and the "name is null ⇒ anonymous" overload is gone (see
/// [`open_anon_tmpfd`]).
///
/// # Safety
/// Always safe in practice; `unsafe` only for the libc temp-file calls. The
/// caller takes ownership of the returned name.
pub unsafe fn open_named_tmpfd(ctx: &crate::execctx::ExecContext) -> (i32, *mut c_char) {
    // Make sure the temporary file is never readable by other users.
    let mask: mode_t = umask(0o77);
    // `mkstemp` rewrites the template in place and the caller frees the name,
    // so hand it an `xmalloc`'d copy.
    let tmpnm = xstrdup(get_tmptemplate(ctx).as_ptr());
    let mut fd: i32;
    loop {
        fd = mkstemp(tmpnm);
        if !(fd == -1 && *__errno_location() == EINTR) {
            break;
        }
    }

    if fd < 0 {
        error(
            ctx,
            null::<Floc>(),
            0,
            c"cannot create temporary file %s: %s".as_ptr(),
            &[
                FmtArg::Str(tmpnm),
                FmtArg::Str(strerror(*__errno_location())),
            ],
        );
        free(tmpnm as *mut c_void);
        // Note: like the original, `umask` is intentionally left at the
        // restrictive value on this failure path.
        return (-1, null_mut());
    }

    umask(mask);
    (fd, tmpnm)
}

/// Create a temporary file descriptor with no visible name: an OS anonymous
/// temp file where available, otherwise an `mkstemp` file unlinked immediately.
/// On failure reports the error and returns `-1`.
///
/// # Safety
/// Always safe in practice; `unsafe` only for the libc temp-file calls.
pub unsafe fn open_anon_tmpfd(ctx: &crate::execctx::ExecContext) -> i32 {
    // If there's an OS-specific way to get an anonymous temp file, use it.
    let fd = os_anontmp(ctx);
    if fd >= 0 {
        return fd;
    }

    let (fd, tmpnm) = open_named_tmpfd(ctx);
    if fd < 0 {
        // `open_named_tmpfd` already reported the error and freed the name.
        return -1;
    }
    // Take an owned copy of the `xmalloc`'d name and release the original
    // right away, so no raw char pointer outlives this point.
    let name = ::core::ffi::CStr::from_ptr(tmpnm).to_owned();
    free(tmpnm.cast());

    // Unlink immediately so the file has no name; `umask` only affects the
    // already-completed creation, so restoring it before the unlink (as
    // `open_named_tmpfd` does) is equivalent to the original's order.
    if let Err(e) = remove_file_retrying(&name) {
        let reason = ::std::ffi::CString::new(strerror_text(&e)).unwrap_or_default();
        error(
            ctx,
            null::<Floc>(),
            0,
            c"cannot unlink temporary file %s: %s".as_ptr(),
            &[FmtArg::Str(name.as_ptr()), FmtArg::Str(reason.as_ptr())],
        );
    }
    fd
}

/// `unlink(2)` of `name`, retrying on `EINTR` like the C call sites.
pub(crate) fn remove_file_retrying(name: &::core::ffi::CStr) -> ::std::io::Result<()> {
    let path = crate::fs::path(name.to_bytes());
    loop {
        match ::std::fs::remove_file(path) {
            Err(e) if e.kind() == ::std::io::ErrorKind::Interrupted => {}
            result => return result,
        }
    }
}

/// Create a read-write temporary file (the former `fopen "wb+"`) and return
/// it together with its owned name. Returns `None` on failure (after
/// `open_named_tmpfd` reported the error). The C version's separate
/// `fdopen` failure path is gone: wrapping an already-open fd in a
/// `std::fs::File` cannot fail.
///
/// Replaces the c2rust `name: *mut *mut c_char` out-parameter, whose
/// `xmalloc`'d name every caller had to `free`.
///
/// # Safety
/// Always safe in practice; `unsafe` only for the libc temp-file calls.
pub unsafe fn get_tmpfile(
    ctx: &crate::execctx::ExecContext,
) -> Option<(std::fs::File, ::std::ffi::CString)> {
    let (fd, tmpnm) = open_named_tmpfd(ctx);
    if fd < 0 {
        // `open_named_tmpfd` already reported the error; the name is null.
        return None;
    }
    // Take an owned copy of the `xmalloc`'d name and release the original
    // right away, so no raw char pointer outlives this call.
    let name = ::core::ffi::CStr::from_ptr(tmpnm).to_owned();
    free(tmpnm.cast());
    // `open_named_tmpfd` hands back exclusive ownership of an open fd; the
    // `File` now owns it and closes it on drop.
    Some((
        <std::fs::File as std::os::fd::FromRawFd>::from_raw_fd(fd),
        name,
    ))
}

#[cfg(test)]
mod bufio_tests {
    use {
        super::{readbuf, writebuf},
        std::os::fd::AsRawFd,
    };

    /// writebuf writes everything and readbuf reads it back, stopping at
    /// EOF with a short count (the C loops' contract, now write_all/read).
    #[test]
    fn writebuf_readbuf_round_trip_and_short_read_at_eof() {
        use std::io::Seek;
        let mut f = tempfile_for_test();
        let data = b"raw fd round trip";
        unsafe {
            writebuf(f.as_raw_fd(), data).expect("writebuf");
            f.rewind().expect("rewind");
            let mut buf = [0u8; 64];
            let n = readbuf(f.as_raw_fd(), &mut buf).expect("readbuf");
            assert_eq!(n, data.len(), "short count at EOF, not an error");
            assert_eq!(&buf[..data.len()], data);
        }
    }

    /// The pre-cleanup raw-pointer `readbuf`, kept verbatim as a test oracle.
    unsafe fn readbuf_unsafe_oracle(
        fd: i32,
        buffer: *mut ::core::ffi::c_void,
        len: usize,
    ) -> isize {
        use std::io::Read;
        let buf = ::core::slice::from_raw_parts_mut(buffer as *mut u8, len);
        // Borrow the fd as a File without taking ownership.
        let mut f = ::core::mem::ManuallyDrop::new(
            <std::fs::File as std::os::fd::FromRawFd>::from_raw_fd(fd),
        );
        let mut done = 0usize;
        while done < buf.len() {
            match f.read(&mut buf[done..]) {
                Ok(0) => break,
                Ok(n) => done += n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => return -1,
            }
        }
        done as isize
    }

    /// The slice-based `readbuf` matches the raw-pointer oracle on full
    /// reads, short reads at EOF, empty buffers and read errors.
    #[test]
    fn readbuf_matches_unsafe_oracle() {
        use std::io::{Seek, Write};
        let mut f = tempfile_for_test();
        let data: Vec<u8> = (0..=255u8).cycle().take(1000).collect();
        f.write_all(&data).expect("write");
        for len in [0usize, 1, 7, 60, 999, 1000, 1001, 4096] {
            f.rewind().expect("rewind");
            let mut new_buf = vec![0xAAu8; len];
            // SAFETY: `f` is open for the whole call.
            let new = unsafe { readbuf(f.as_raw_fd(), &mut new_buf) };
            f.rewind().expect("rewind");
            let mut old_buf = vec![0xAAu8; len];
            // SAFETY: `old_buf` is valid for `len` writes; `f` is open.
            let old =
                unsafe { readbuf_unsafe_oracle(f.as_raw_fd(), old_buf.as_mut_ptr().cast(), len) };
            let new = new.map_or(-1, |n| isize::try_from(n).expect("fits"));
            assert_eq!(new, old, "len {len}");
            assert_eq!(new_buf, old_buf, "len {len}");
        }
        let wr = std::fs::OpenOptions::new()
            .write(true)
            .open("/dev/null")
            .expect("open wo");
        let mut buf = [0u8; 4];
        // SAFETY: `wr` is open; `buf` is valid for 4 writes.
        let (new, old) = unsafe {
            (
                readbuf(wr.as_raw_fd(), &mut buf).is_err(),
                readbuf_unsafe_oracle(wr.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len()),
            )
        };
        assert!(new);
        assert_eq!(old, -1);
    }

    /// writebuf returns -1 and readbuf an error on a descriptor opened the
    /// wrong way (EBADF from the
    /// kernel — the C loops' failure path), without touching valid fds.
    #[test]
    fn writebuf_readbuf_report_failure_as_minus_one() {
        let rd = std::fs::File::open("/dev/null").expect("open ro");
        let wr = std::fs::OpenOptions::new()
            .write(true)
            .open("/dev/null")
            .expect("open wo");
        let mut buf = [0u8; 4];
        unsafe {
            assert!(writebuf(rd.as_raw_fd(), &buf).is_err());
            assert!(readbuf(wr.as_raw_fd(), &mut buf).is_err());
        }
    }

    /// The pre-cleanup raw-pointer `writebuf`, kept verbatim as a test oracle.
    unsafe fn writebuf_unsafe_oracle(
        fd: i32,
        buffer: *const ::core::ffi::c_void,
        len: usize,
    ) -> isize {
        use std::io::Write;
        let bytes = ::core::slice::from_raw_parts(buffer as *const u8, len);
        // Borrow the fd as a File without taking ownership.
        let mut f = ::core::mem::ManuallyDrop::new(
            <std::fs::File as std::os::fd::FromRawFd>::from_raw_fd(fd),
        );
        match f.write_all(bytes) {
            Ok(()) => len as isize,
            Err(_) => -1,
        }
    }

    /// The slice-based `writebuf` writes the same bytes and reports the same
    /// success/failure as the raw-pointer oracle.
    #[test]
    fn writebuf_matches_unsafe_oracle() {
        use std::io::{Read, Seek};
        let data: Vec<u8> = (0..=255u8).cycle().take(5000).collect();
        for len in [0usize, 1, 7, 60, 999, 5000] {
            let mut new_f = tempfile_for_test();
            let mut old_f = tempfile_for_test();
            // SAFETY: both files are open for the whole call; `data` is valid
            // for `len` reads.
            let (new, old) = unsafe {
                (
                    writebuf(new_f.as_raw_fd(), &data[..len]),
                    writebuf_unsafe_oracle(old_f.as_raw_fd(), data.as_ptr().cast(), len),
                )
            };
            let new = new.map_or(-1, |()| isize::try_from(len).expect("fits"));
            assert_eq!(new, old, "len {len}");
            let mut new_out = Vec::new();
            let mut old_out = Vec::new();
            new_f.rewind().expect("rewind");
            old_f.rewind().expect("rewind");
            new_f.read_to_end(&mut new_out).expect("read");
            old_f.read_to_end(&mut old_out).expect("read");
            assert_eq!(new_out, old_out, "len {len}");
        }
        let rd = std::fs::File::open("/dev/null").expect("open ro");
        let buf = [1u8; 4];
        // SAFETY: `rd` is open; `buf` is valid for 4 reads.
        let (new, old) = unsafe {
            (
                writebuf(rd.as_raw_fd(), &buf).is_err(),
                writebuf_unsafe_oracle(rd.as_raw_fd(), buf.as_ptr().cast(), buf.len()),
            )
        };
        assert!(new);
        assert_eq!(old, -1);
    }

    fn tempfile_for_test() -> std::fs::File {
        let ctx = crate::execctx::ExecContext::default();
        let fd = unsafe { super::open_anon_tmpfd(&ctx) };
        assert!(fd >= 0, "open_anon_tmpfd failed");
        // SAFETY: fresh fd owned by this test.
        unsafe { <std::fs::File as std::os::fd::FromRawFd>::from_raw_fd(fd) }
    }
}

/// `get_tmpdir`/`get_tmptemplate` over the owned `ctx.tmpdir` cache. The
/// process environment is only read, never changed: parallel tests consult
/// `TMPDIR` too.
#[cfg(test)]
mod tmpdir_tests {
    use super::{DEFAULT_TMPFILE, MAP_DIRSEP, get_tmpdir, get_tmptemplate, stop_set, xmalloc};
    use crate::execctx::ExecContext;
    use ::core::ffi::{CStr, c_char};
    use libc::{stpcpy, strcpy};

    /// The algorithm `get_tmpdir` replaced, restated over `std`: the first of
    /// `$MAKE_TMPDIR`/`$TMPDIR` that is non-empty and names a directory, else
    /// `/tmp`.
    fn tmpdir_oracle() -> Vec<u8> {
        use std::os::unix::ffi::OsStrExt;
        for var in ["MAKE_TMPDIR", "TMPDIR"] {
            if let Some(val) = std::env::var_os(var) {
                if !val.is_empty() && std::fs::metadata(&val).is_ok_and(|m| m.is_dir()) {
                    return val.as_bytes().to_vec();
                }
            }
        }
        b"/tmp".to_vec()
    }

    #[test]
    fn computes_once_and_matches_the_environment_oracle() {
        let ctx = ExecContext::default();
        assert!(ctx.tmpdir.borrow().is_none());

        // SAFETY: single-threaded use of a private context.
        let first = unsafe { get_tmpdir(&ctx) };
        assert_eq!(first.to_bytes(), tmpdir_oracle().as_slice());
        // Cached as an owned copy, and handed back unchanged.
        assert_eq!(ctx.tmpdir.borrow().as_deref(), Some(first.as_c_str()));
        assert_eq!(unsafe { get_tmpdir(&ctx) }, first);
    }

    #[test]
    fn a_cached_directory_is_used_without_consulting_the_environment() {
        let ctx = ExecContext::default();
        *ctx.tmpdir.borrow_mut() = Some(c"/cached".to_owned());
        assert_eq!(unsafe { get_tmpdir(&ctx) }.as_c_str(), c"/cached");

        // (A trailing-'/' directory is not pinned to one answer here: whether
        // it is joined without a second '/' depends on the process-global
        // `MAP_DIRSEP` stopchar map, which other tests set up. The oracle
        // test below compares both versions against the same map instead.)
        assert_eq!(get_tmptemplate(&ctx).as_c_str(), c"/cached/GmXXXXXX");
    }

    /// The c2rust `get_tmptemplate`, preserved verbatim as a differential
    /// oracle for the safe rewrite.
    unsafe fn get_tmptemplate_unsafe_oracle(ctx: &ExecContext) -> *mut c_char {
        let tmpdir = get_tmpdir(ctx);

        let template =
            xmalloc(tmpdir.count_bytes() + DEFAULT_TMPFILE.to_bytes().len() + 2) as *mut c_char;
        let mut cp = stpcpy(template, tmpdir.as_ptr());
        if !stop_set(*cp.sub(1), MAP_DIRSEP) {
            *cp = '/' as c_char;
            cp = cp.add(1);
        }
        strcpy(cp, DEFAULT_TMPFILE.as_ptr());
        template
    }

    #[test]
    fn safe_template_matches_the_unsafe_oracle() {
        for dir in [c"/cached", c"/cached/", c"/", c"rel/dir", c"/tmp"] {
            let ctx = ExecContext::default();
            *ctx.tmpdir.borrow_mut() = Some(dir.to_owned());
            let safe = get_tmptemplate(&ctx);
            // SAFETY: the oracle returns an `xmalloc`'d NUL-terminated string
            // for a non-empty directory; it is copied out once and freed.
            let oracle = unsafe {
                let p = get_tmptemplate_unsafe_oracle(&ctx);
                let owned = CStr::from_ptr(p).to_owned();
                ::libc::free(p.cast());
                owned
            };
            assert_eq!(safe, oracle, "template for {dir:?}");
            assert!(safe.to_bytes().ends_with(b"GmXXXXXX"));
        }
    }

    #[test]
    fn the_cache_survives_the_main_0_carry_over() {
        let mut ctx = ExecContext::default();
        *ctx.tmpdir.borrow_mut() = Some(c"/kept".to_owned());
        let carried = ::core::mem::take(&mut ctx.tmpdir);
        assert!(ctx.tmpdir.borrow().is_none());
        let rebuilt = ExecContext {
            tmpdir: carried,
            ..ExecContext::default()
        };
        assert_eq!(unsafe { get_tmpdir(&rebuilt) }.as_c_str(), c"/kept");
    }
}

#[cfg(test)]
mod tmpfile_tests {
    use {
        super::{dbg, get_tmpfile, open_anon_tmpfd, open_named_tmpfd},
        ::core::{ffi::c_char, ptr::null_mut},
    };

    // `get_tmpfile` drives the whole temp-file chain (`open_named_tmpfd` ->
    // `get_tmptemplate` -> `get_tmpdir`): it must hand back a read-write
    // `std::fs::File` and an owned, non-null name. Round-trip a write
    // through it to prove the descriptor is real, then clean up.
    #[test]
    fn get_tmpfile_round_trips_and_names_the_file() {
        use std::io::{Read, Seek, Write};
        let ctx = crate::execctx::ExecContext::default();
        let (mut fp, name) = unsafe { get_tmpfile(&ctx) }.expect("get_tmpfile returned no file");
        assert!(
            !name.as_bytes().is_empty(),
            "get_tmpfile left the name empty"
        );

        let data = b"crap-coverage-probe\n";
        fp.write_all(data).expect("write to temp file");
        fp.rewind().expect("rewind temp file");

        let mut buf = [0u8; 32];
        fp.read_exact(&mut buf[..data.len()]).expect("read back");
        assert_eq!(&buf[..data.len()], data);

        drop(fp);
        super::remove_file_retrying(&name).expect("temp file should still exist to unlink");
    }

    /// The pre-cleanup out-parameter `get_tmpfile`, kept verbatim as a test
    /// oracle.
    unsafe fn get_tmpfile_unsafe_oracle(
        ctx: &crate::execctx::ExecContext,
        name: *mut *mut c_char,
    ) -> Option<std::fs::File> {
        let name = name.as_mut().expect("get_tmpfile: name must be non-null");

        let (fd, tmpnm) = open_named_tmpfd(ctx);
        *name = tmpnm;
        if fd < 0 {
            return None;
        }
        Some(<std::fs::File as std::os::fd::FromRawFd>::from_raw_fd(fd))
    }

    /// The owned-name `get_tmpfile` and the out-parameter oracle both create
    /// a fresh file from the same `<tmpdir>/GmXXXXXX` template: same name
    /// shape, distinct files, both writable and still present on disk.
    #[test]
    fn get_tmpfile_matches_unsafe_oracle() {
        use std::io::Write;
        let ctx = crate::execctx::ExecContext::default();
        let template = super::get_tmptemplate(&ctx).into_bytes();
        let prefix = &template[..template.len() - b"XXXXXX".len()];

        let (mut new_fp, new_name) = unsafe { get_tmpfile(&ctx) }.expect("safe version");
        let mut raw: *mut c_char = null_mut();
        let mut old_fp = unsafe { get_tmpfile_unsafe_oracle(&ctx, &mut raw) }.expect("oracle");
        assert!(!raw.is_null());
        let old_name = unsafe { ::core::ffi::CStr::from_ptr(raw) }.to_owned();
        unsafe { libc::free(raw.cast()) };

        for (fp, name) in [(&mut new_fp, &new_name), (&mut old_fp, &old_name)] {
            let bytes = name.as_bytes();
            assert_eq!(bytes.len(), template.len(), "{name:?}");
            assert!(bytes.starts_with(prefix), "{name:?} vs {prefix:?}");
            fp.write_all(b"x").expect("writable");
        }
        assert_ne!(new_name, old_name);
        drop((new_fp, old_fp));
        super::remove_file_retrying(&new_name).expect("safe file exists");
        super::remove_file_retrying(&old_name).expect("oracle file exists");
    }

    // The anonymous path takes the `os_anontmp` / unlink-immediately branch and
    // just returns a bare descriptor with no visible name.
    #[test]
    fn open_anon_tmpfd_returns_open_descriptor() {
        let ctx = crate::execctx::ExecContext::default();
        unsafe {
            let fd = open_anon_tmpfd(&ctx);
            assert!(fd >= 0, "anonymous open_anon_tmpfd failed: {fd}");
            libc::close(fd);
        }
    }

    /// The pre-cleanup body of `unlink_c`, kept verbatim as a differential
    /// oracle for the rewrite on top of `remove_file_retrying`/`set_errno`.
    unsafe fn unlink_c_unsafe_oracle(name: *const ::core::ffi::c_char) -> i32 {
        #[cfg(unix)]
        use std::os::unix::ffi::OsStrExt;
        #[cfg(target_os = "wasi")]
        use std::os::wasi::ffi::OsStrExt;
        let os = ::std::ffi::OsStr::from_bytes(::core::ffi::CStr::from_ptr(name).to_bytes());
        loop {
            match ::std::fs::remove_file(os) {
                Ok(()) => return 0,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => {
                    *libc::__errno_location() = e.raw_os_error().unwrap_or(0);
                    return -1;
                }
            }
        }
    }

    // `unlink_c` and its preserved oracle agree on return value, errno and
    // file-system effect for: a live file, a missing file (ENOENT), a
    // directory (EISDIR/EPERM), and a path under a non-directory (ENOTDIR).
    #[test]
    fn unlink_c_matches_unsafe_oracle() {
        let dir = std::env::temp_dir().join(format!("unlink_c_oracle_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("subdir")).unwrap();
        let file = dir.join("file");
        let cpath =
            |p: &std::path::Path| std::ffi::CString::new(p.as_os_str().as_encoded_bytes()).unwrap();
        let run = |f: unsafe fn(*const ::core::ffi::c_char) -> i32, p: &std::ffi::CStr| unsafe {
            *libc::__errno_location() = 0;
            let r = f(p.as_ptr());
            (r, *libc::__errno_location())
        };
        let cases = [
            file.clone(),
            dir.join("missing"),
            dir.join("subdir"),
            file.join("child"),
        ];
        for case in &cases {
            let c = cpath(case);
            std::fs::write(&file, b"x").unwrap();
            let new = run(super::unlink_c, &c);
            let new_exists = case.exists();
            std::fs::write(&file, b"x").unwrap();
            let old = run(unlink_c_unsafe_oracle, &c);
            assert_eq!(new, old, "{case:?}");
            assert_eq!(new_exists, case.exists(), "{case:?}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // `remove_file_retrying` unlinks an existing file and, on a missing one,
    // reports the same error text the old `unlink_c` + `strerror(errno)`
    // pair produced.
    #[test]
    fn remove_file_retrying_matches_unlink_c() {
        let ctx = crate::execctx::ExecContext::default();
        unsafe {
            let (fd, tmpnm) = open_named_tmpfd(&ctx);
            assert!(fd >= 0);
            let name = ::core::ffi::CStr::from_ptr(tmpnm).to_owned();
            libc::free(tmpnm.cast());
            libc::close(fd);

            assert!(super::remove_file_retrying(&name).is_ok());
            assert!(!crate::fs::exists(crate::fs::path(name.to_bytes())));

            // Second removal fails: compare with the C-shaped path.
            let err = super::remove_file_retrying(&name).expect_err("already unlinked");
            assert_eq!(super::unlink_c(name.as_ptr()), -1);
            let c_text = ::core::ffi::CStr::from_ptr(libc::strerror(*libc::__errno_location()));
            assert_eq!(super::strerror_text(&err).as_bytes(), c_text.to_bytes());
        }
    }

    // The named path returns both a live descriptor and the owned, non-null
    // name; the file must exist on disk at that name and the descriptor must be
    // writable. This is the replacement for the old `*mut *mut c_char`
    // out-parameter.
    #[test]
    fn open_named_tmpfd_returns_descriptor_and_name() {
        let ctx = crate::execctx::ExecContext::default();
        unsafe {
            let (fd, name) = open_named_tmpfd(&ctx);
            assert!(fd >= 0, "open_named_tmpfd failed: {fd}");
            assert!(!name.is_null(), "open_named_tmpfd left the name unset");

            let data = b"named-tmpfd-probe\n";
            let wrote = libc::write(fd, data.as_ptr().cast(), data.len());
            assert_eq!(wrote, data.len() as isize);

            // The name must refer to the very file we just wrote.
            assert_eq!(libc::unlink(name), 0, "named temp file should exist");
            libc::close(fd);
            libc::free(name.cast());
        }
    }

    // `dbg` appends a PID-tagged line to /tmp/gmkdebug.log; exercise both the
    // real-message and null-message branches and confirm the line lands.
    #[test]
    fn dbg_appends_tagged_line() {
        const MARKER: &::core::ffi::CStr = c"dbg_unit_probe_marker";
        unsafe {
            dbg(MARKER.as_ptr());
            dbg(null_mut());
        }
        let log = std::fs::read_to_string("/tmp/gmkdebug.log")
            .expect("dbg should have created /tmp/gmkdebug.log");
        assert!(
            log.contains("dbg_unit_probe_marker"),
            "dbg did not write the marker line"
        );
        assert!(
            log.contains("(null)"),
            "dbg did not write the null-message line"
        );
    }
}

#[cfg(test)]
mod make_toui_tests {
    use super::{MakeToUiError, make_toui};

    #[test]
    fn parses_plain_decimals() {
        assert_eq!(make_toui(c"0"), Ok(0));
        assert_eq!(make_toui(c"42"), Ok(42));
        assert_eq!(make_toui(c"007"), Ok(7));
        assert_eq!(make_toui(c"4294967295"), Ok(u32::MAX));
    }

    #[test]
    fn skips_leading_ws_and_sign() {
        assert_eq!(make_toui(c"  12"), Ok(12));
        assert_eq!(make_toui(c"\t\n5"), Ok(5));
        assert_eq!(make_toui(c"+5"), Ok(5));
        // strtoul negates into the unsigned range, then the cast truncates.
        assert_eq!(make_toui(c"-1"), Ok(u32::MAX));
    }

    #[test]
    fn reports_missing_and_invalid() {
        assert_eq!(make_toui(c""), Err(MakeToUiError::Missing)); // empty
        assert_eq!(make_toui(c"abc"), Err(MakeToUiError::Invalid)); // no digits
        assert_eq!(make_toui(c"+"), Err(MakeToUiError::Invalid)); // lone sign
        assert_eq!(make_toui(c"-"), Err(MakeToUiError::Invalid));
        assert_eq!(make_toui(c"12abc"), Err(MakeToUiError::Invalid)); // trailing junk
        assert_eq!(make_toui(c"12 "), Err(MakeToUiError::Invalid)); // trailing ws kept
        assert_eq!(make_toui(c"   "), Err(MakeToUiError::Invalid)); // ws-only is not Missing
    }

    #[test]
    fn overflow_saturates_then_truncates() {
        // On this (64-bit) target `c_ulong` is `u64`: strtoul accumulates in
        // u64 and the `(unsigned int)` cast truncates, so a value that is valid
        // in u64 but overflows u32 wraps rather than erroring.
        assert_eq!(make_toui(c"4294967296"), Ok(0)); // u32::MAX + 1 -> 0
        // True u64 overflow saturates to ULONG_MAX, whose low 32 bits are all-ones.
        assert_eq!(make_toui(c"99999999999999999999999"), Ok(u32::MAX));
    }
}

#[cfg(test)]
mod find_next_token_tests {
    use {
        super::{
            MAP_NUL, MAP_SPACE, find_next_token,
            next_token_tests::next_token_unsafe_oracle as next_token, size_t, stop_set,
        },
        ::core::{
            ffi::c_char,
            ptr::{from_mut, null_mut},
        },
    };

    /// Verbatim pre-refactor `find_next_token`, preserved as the behavior
    /// oracle for the safe-indexing rewrite.
    unsafe fn find_next_token_unsafe_oracle(
        ptr: *mut *const c_char,
        lengthptr: *mut size_t,
    ) -> *mut c_char {
        assert!(!ptr.is_null(), "find_next_token: ptr must not be null");
        let p: *const c_char = next_token(*ptr);
        assert!(
            !p.is_null(),
            "find_next_token: token address must not be null"
        );
        if *p == 0 {
            return null_mut();
        }
        let end = end_of_token_raw(p);
        *ptr = end;
        if !lengthptr.is_null() {
            *lengthptr = end.offset_from(p) as size_t;
        }
        p as *mut c_char
    }

    /// Verbatim pre-refactor helper used only by the oracle above.
    unsafe fn end_of_token_raw(mut p: *const c_char) -> *mut c_char {
        while !stop_set(*p, MAP_SPACE | MAP_NUL) {
            p = p.add(1);
        }
        p as *mut c_char
    }

    type Finder = unsafe fn(*mut *const c_char, *mut size_t) -> *mut c_char;

    /// Tokenize `input` with `f`, returning each token as (offset, length,
    /// cursor offset after the call), plus the final cursor offset. When
    /// `with_len` is false the length pointer is null and the reported
    /// length is the sentinel `usize::MAX`.
    fn tokenize(f: Finder, input: &[u8], with_len: bool) -> (Vec<(usize, usize, usize)>, usize) {
        let buf: Vec<u8> = input.iter().copied().chain([0]).collect();
        let base = buf.as_ptr().cast::<c_char>();
        let mut cursor = base;
        let mut out = Vec::new();
        loop {
            let mut len: size_t = usize::MAX;
            let lp = if with_len {
                from_mut(&mut len)
            } else {
                null_mut()
            };
            // SAFETY: `cursor` stays within the NUL-terminated `buf`.
            let t = unsafe { f(&raw mut cursor, lp) };
            let at = cursor.addr() - base.addr();
            if t.is_null() {
                return (out, at);
            }
            out.push((t.addr() - base.addr(), len, at));
        }
    }

    #[test]
    fn splits_whitespace_separated_words() {
        let (toks, end) = tokenize(find_next_token, b"  foo\tbar  baz ", true);
        assert_eq!(toks, vec![(2, 3, 5), (6, 3, 9), (11, 3, 14)]);
        // Exhaustion leaves the cursor where the previous token ended.
        assert_eq!(end, 14);
        let (toks, end) = tokenize(find_next_token, b"", false);
        assert!(toks.is_empty());
        assert_eq!(end, 0);
    }

    #[test]
    fn matches_unsafe_oracle() {
        let samples: &[&[u8]] = &[
            b"",
            b" ",
            b"\t \t",
            b"a",
            b" a",
            b"a ",
            b"a b",
            b"foo  bar\tbaz",
            b"x\ny",
            b"\x80 \xff",
            b"long-token-without-spaces",
            b"  lead and trail  ",
        ];
        for &s in samples {
            for with_len in [true, false] {
                assert_eq!(
                    tokenize(find_next_token, s, with_len),
                    tokenize(find_next_token_unsafe_oracle, s, with_len),
                    "input {s:?}, with_len {with_len}"
                );
            }
        }
    }
}

#[cfg(test)]
mod alpha_compare_tests {
    use {
        super::alpha_cmp,
        ::core::{
            cmp::Ordering,
            ffi::{c_char, c_void},
        },
    };

    /// Verbatim pre-refactor `qsort` comparator, preserved as the behavior
    /// oracle (AGENTS.md: keep the original `unsafe` code as a `#[cfg(test)]`
    /// oracle and assert the safe replacement agrees with it).
    unsafe extern "C" fn alpha_compare_unsafe_oracle(v1: *const c_void, v2: *const c_void) -> i32 {
        let s1: *const c_char = *(v1 as *mut *mut c_char);
        let s2: *const c_char = *(v2 as *mut *mut c_char);
        if *s1 != *s2 {
            return *s1 as i32 - *s2 as i32;
        }
        libc::strcmp(s1, s2)
    }

    /// Drive two NUL-terminated byte strings through the oracle, matching how
    /// `qsort` invoked it: each element is a `char *`, so pass the address of a
    /// string pointer.
    unsafe fn oracle(a: &[u8], b: &[u8]) -> Ordering {
        let ca: Vec<u8> = a.iter().copied().chain([0]).collect();
        let cb: Vec<u8> = b.iter().copied().chain([0]).collect();
        let pa: *const c_char = ca.as_ptr() as *const c_char;
        let pb: *const c_char = cb.as_ptr() as *const c_char;
        let r = alpha_compare_unsafe_oracle(
            (&pa as *const *const c_char).cast::<c_void>(),
            (&pb as *const *const c_char).cast::<c_void>(),
        );
        r.cmp(&0)
    }

    #[test]
    fn equal_first_byte_falls_back_to_strcmp() {
        assert_eq!(alpha_cmp(b"abc", b"abd"), Ordering::Less);
        assert_eq!(alpha_cmp(b"abc", b"abc"), Ordering::Equal);
        assert_eq!(alpha_cmp(b"abd", b"abc"), Ordering::Greater);
        // A NUL (end of the shorter string) sorts before any byte.
        assert_eq!(alpha_cmp(b"ab", b"abc"), Ordering::Less);
    }

    #[test]
    fn differing_first_byte_orders_by_that_byte() {
        // 'B' (66) sorts before 'a' (97): the first-byte fast path.
        assert_eq!(alpha_cmp(b"B", b"a"), Ordering::Less);
        assert_eq!(alpha_cmp(b"a", b"B"), Ordering::Greater);
    }

    /// The safe `alpha_cmp` must return the same ordering as the preserved
    /// unsafe `qsort` comparator for every pair — including empty operands and
    /// high (sign-bit) bytes, where the signed-first-byte vs unsigned-`strcmp`
    /// split is observable.
    #[test]
    fn matches_unsafe_oracle() {
        let samples: &[&[u8]] = &[
            b"", b"a", b"B", b"ab", b"abc", b"abd", b"abcd", b"\x80", b"\x80a", b"\x01", b"\xff",
            b"\x7f", b"A\x80",
        ];
        for &a in samples {
            for &b in samples {
                let safe = alpha_cmp(a, b);
                let unsafe_ord = unsafe { oracle(a, b) };
                assert_eq!(
                    safe, unsafe_ord,
                    "alpha_cmp({a:?}, {b:?}) = {safe:?} but oracle = {unsafe_ord:?}"
                );
            }
        }
    }
}

#[cfg(test)]
mod collapse_continuations_tests {
    use super::collapse_continuations_bytes;

    /// Collapse a copy of `s` (MAP_BLANK = space/tab) and return the result.
    fn collapse(s: &[u8], posix: bool) -> Vec<u8> {
        let mut buf = s.to_vec();
        let n = collapse_continuations_bytes(&mut buf, posix, |c| c == b' ' || c == b'\t');
        buf.truncate(n);
        buf
    }

    #[test]
    fn no_newline_is_unchanged() {
        assert_eq!(collapse(b"abc", false), b"abc");
        assert_eq!(collapse(b"", false), b"");
    }

    #[test]
    fn unescaped_newline_is_kept() {
        assert_eq!(collapse(b"a\nb", false), b"a\nb");
    }

    #[test]
    fn backslash_newline_folds_to_space() {
        assert_eq!(collapse(b"a\\\nb", false), b"a b");
        // Leading whitespace on the continued line is dropped.
        assert_eq!(collapse(b"a\\\n\t b", false), b"a b");
        // Multiple continuations in a row.
        assert_eq!(collapse(b"a\\\nb\\\nc", false), b"a b c");
    }

    #[test]
    fn even_backslash_run_keeps_the_newline() {
        // `\\` is an escaped backslash, so the newline is literal: one
        // backslash survives and the newline is kept.
        assert_eq!(collapse(b"a\\\\\nb", false), b"a\\\nb");
    }

    #[test]
    fn whitespace_before_fold_trimmed_only_outside_posix() {
        // Non-POSIX collapses the space preceding the fold into the single
        // separator; POSIX keeps it (original space + folded space).
        assert_eq!(collapse(b"a \\\nb", false), b"a b");
        assert_eq!(collapse(b"a \\\nb", true), b"a  b");
    }

    #[test]
    fn odd_dollar_escapes_the_continuation_to_nothing() {
        // A '$' immediately before the backslash-newline (odd count) escapes
        // it: both the '$' and the continuation vanish.
        assert_eq!(collapse(b"a$\\\nb", false), b"ab");
    }

    /// The previous signed-offset port of `collapse_continuations`, kept
    /// verbatim as an oracle for the cast-free backslash counting.
    fn collapse_continuations_bytes_oracle(
        buf: &mut [u8],
        posix: bool,
        is_blank: impl Fn(u8) -> bool,
    ) -> usize {
        let mut out = 0usize;
        let mut in_0 = 0usize;
        let mut q = match buf.iter().position(|&c| c == b'\n') {
            Some(i) => i,
            None => return buf.len(),
        };
        loop {
            let p = q;
            let mut i: i32;
            if p > 0 && buf[p - 1] == b'\\' {
                i = -2;
                while p as isize + i as isize >= 0
                    && buf[(p as isize + i as isize) as usize] == b'\\'
                {
                    i -= 1;
                }
                i += 1;
            } else {
                i = 0;
            }
            let out_line_length =
                (p as isize - in_0 as isize + i as isize - (i / 2) as isize) as usize;
            if out != in_0 {
                buf.copy_within(in_0..in_0 + out_line_length, out);
            }
            out += out_line_length;
            in_0 = q + 1;
            if i & 1 != 0 {
                while in_0 < buf.len() && is_blank(buf[in_0]) {
                    in_0 += 1;
                }
                let mut dp = out;
                while dp > 0 && buf[dp - 1] == b'$' {
                    dp -= 1;
                }
                let dollar = !(out - dp).is_multiple_of(2);
                if dollar {
                    out -= 1;
                }
                if !posix {
                    while out > 0 && is_blank(buf[out - 1]) {
                        out -= 1;
                    }
                }
                if !dollar {
                    buf[out] = b' ';
                    out += 1;
                }
            } else {
                buf[out] = b'\n';
                out += 1;
            }
            match buf[in_0..].iter().position(|&c| c == b'\n') {
                Some(rel) => q = in_0 + rel,
                None => break,
            }
        }
        let tail = buf.len() - in_0;
        if out != in_0 {
            buf.copy_within(in_0..buf.len(), out);
        }
        out + tail
    }

    #[test]
    fn matches_unsafe_oracle_on_exhaustive_small_inputs() {
        // Every string up to length 7 over an alphabet covering backslashes,
        // newlines, dollars, blanks and a plain byte.
        const ALPHABET: &[u8] = b"\\\n$ \tx";
        let blank = |c: u8| c == b' ' || c == b'\t';
        for len in 0..=7u32 {
            let total = ALPHABET.len().pow(len);
            for mut code in 0..total {
                let input: Vec<u8> = (0..len)
                    .map(|_| {
                        let c = ALPHABET[code % ALPHABET.len()];
                        code /= ALPHABET.len();
                        c
                    })
                    .collect();
                for posix in [false, true] {
                    let mut new = input.clone();
                    let n = collapse_continuations_bytes(&mut new, posix, blank);
                    let mut old = input.clone();
                    let o = collapse_continuations_bytes_oracle(&mut old, posix, blank);
                    assert_eq!(new[..n], old[..o], "input {input:?} posix {posix}");
                }
            }
        }
    }

    #[test]
    fn long_backslash_runs_halve() {
        assert_eq!(collapse(b"a\\\\\\\nb", false), b"a\\ b");
        assert_eq!(collapse(b"\\\\\\\\\nb", false), b"\\\\\nb");
        assert_eq!(collapse(b"\\\n", false), b" ");
    }
}

#[cfg(test)]
pub(crate) mod next_token_tests {
    use {
        super::{MAP_SPACE, next_token, stop_set},
        crate::entry::initialize_stopchar_map,
        std::ffi::{CStr, CString, c_char},
    };

    /// Verbatim pre-refactor pointer-walking `next_token`, preserved as the
    /// behavior oracle for the safe offset rewrite (and for the other test
    /// oracles that were written against the pointer form).
    /// # Safety
    /// `s` must be a valid NUL-terminated string.
    pub(crate) unsafe fn next_token_unsafe_oracle(mut s: *const c_char) -> *mut c_char {
        assert!(!s.is_null(), "next_token: s must not be null");
        while stop_set(*s, MAP_SPACE) {
            s = s.add(1);
        }
        s as *mut c_char
    }

    /// `next_token` advances past leading blanks/newlines and returns the offset
    /// of the first non-whitespace byte (or the slice end for all-blank input).
    #[test]
    fn skips_leading_whitespace() {
        initialize_stopchar_map();
        assert_eq!(next_token(b"  \t foo"), 4);
        assert_eq!(next_token(b"bar"), 0);
        assert_eq!(next_token(b"   "), 3);
        assert_eq!(next_token(b""), 0);
        assert_eq!(next_token(b"\n\n x y"), 3);
    }

    /// The safe offset form agrees with the preserved pointer oracle.
    #[test]
    fn matches_unsafe_oracle() {
        initialize_stopchar_map();
        for s in [
            "",
            " ",
            "  \t foo",
            "bar",
            "   ",
            "\n\nx",
            "\t \n a b ",
            "\x0bv",
            "\rr",
        ] {
            let c = CString::new(s).unwrap();
            let off = next_token(c.as_bytes());
            let p = unsafe { next_token_unsafe_oracle(c.as_ptr()) };
            let oracle_off = p as usize - c.as_ptr() as usize;
            assert_eq!(off, oracle_off, "input {s:?}");
            assert_eq!(
                unsafe { CStr::from_ptr(p) }.to_bytes(),
                &c.as_bytes()[off..]
            );
        }
    }
}

#[cfg(test)]
mod lindex_unsafe_oracle {
    use {
        super::lindex,
        ::core::{ffi::c_char, ptr::null_mut},
    };

    /// Verbatim copy of the original c2rust-derived `lindex`, preserved as a
    /// behavioral oracle for the safe slice-based rewrite.
    ///
    /// # Safety
    /// `s..limit` must be a valid readable range.
    unsafe fn lindex_oracle(mut s: *const c_char, limit: *const c_char, c: i32) -> *mut c_char {
        while s < limit {
            if matches!(s.as_ref(), Some(&b) if b as i32 == c) {
                return s as *mut c_char;
            }
            s = s.add(1);
        }
        null_mut()
    }

    /// Drive representative inputs through both the safe `lindex` and the
    /// preserved unsafe oracle, asserting they agree. The safe function's
    /// `Option<usize>` is mapped back to the pointer the oracle returns:
    /// `Some(i)` -> `s.add(i)`, `None` -> null.
    ///
    /// The safe API searches for a `u8`; the oracle compares the (signed)
    /// `c_char` sign-extended to `i32`. To exercise that boundary faithfully
    /// we feed the oracle `(c as i8) as i32`, which is exactly the value its
    /// `b as i32` comparison produces for byte `b == c` (this is what proves
    /// sign-extension parity for the high byte `0xff`).
    #[test]
    fn matches_oracle() {
        let cases: &[(&[u8], u8)] = &[
            (b"hello", b'l'),    // first match mid-string
            (b"hello", b'h'),    // match at start
            (b"hello", b'o'),    // match at last byte
            (b"hello", b'z'),    // no match
            (b"", b'a'),         // empty range
            (b"a\0b", 0),        // searching for NUL, embedded
            (b"aaa", b'a'),      // returns the first of repeats
            (b"\xff\x01", 0xff), // high byte (sign-extension parity)
        ];

        for &(buf, c) in cases {
            let s = buf.as_ptr() as *const c_char;
            let c_oracle = (c as i8) as i32;
            // Exercise every prefix length so the boundary is covered.
            for len in 0..=buf.len() {
                let safe = lindex(&buf[..len], c);
                // SAFETY: `s..s.add(len)` is within `buf`'s allocation.
                let oracle = unsafe { lindex_oracle(s, s.add(len), c_oracle) };
                let safe_ptr = match safe {
                    // SAFETY: `i < len`, so `s.add(i)` is in bounds.
                    Some(i) => (unsafe { s.add(i) }) as *mut c_char,
                    None => null_mut(),
                };
                assert_eq!(safe_ptr, oracle, "mismatch buf={buf:?} c={c} len={len}");
            }
        }
    }
}

#[cfg(test)]
mod skip_reference_unsafe_oracle {
    use {super::skip_reference, ::core::ffi::c_char};

    // Re-derive the helpers the oracle needs, identical to the module ones.
    const MAP_NUL: i32 = 0x0001;
    const MAP_VARSEP: i32 = 0x0080;

    fn stop_set(c: c_char, mask: i32) -> bool {
        crate::entry::stopchar_map()[c as u8 as usize] as i32 & mask != 0
    }

    /// Verbatim copy of the original c2rust-derived `skip_reference`, preserved
    /// as a behavioral oracle for the safe slice-based rewrite.
    ///
    /// # Safety
    /// `p` must be a valid NUL-terminated string.
    unsafe fn skip_reference_oracle(mut p: *const c_char) -> *mut c_char {
        let openparen: c_char = *p;
        let mut count: i32 = 1;

        if openparen == 0 {
            return p as *mut c_char;
        }
        let closeparen: c_char = if openparen as i32 == '(' as i32 {
            ')' as c_char
        } else if openparen as i32 == '{' as i32 {
            '}' as c_char
        } else {
            return p.add(1) as *mut c_char;
        };

        loop {
            p = p.add(1);
            if !stop_set(*p, MAP_NUL | MAP_VARSEP) {
                continue;
            }
            if *p == 0 {
                break;
            }
            if *p == openparen {
                count += 1;
            } else if *p == closeparen {
                count -= 1;
                if count == 0 {
                    p = p.add(1);
                    break;
                }
            }
        }
        p as *mut c_char
    }

    /// Drive representative inputs (the byte just past a `$`) through both the
    /// safe `skip_reference` and the preserved unsafe oracle, asserting that
    /// they return byte-identical results.
    #[test]
    fn matches_oracle() {
        // The oracle and the safe implementation both read the global stopchar
        // map; initialize it up front so this test passes in isolation rather
        // than relying on another test having seeded the global.
        crate::entry::initialize_stopchar_map();

        // Each case is NUL-terminated; the character at index 0 is the one
        // following the `$`.
        let cases: &[&[u8]] = &[
            b"\0",            // empty / bare `$`
            b"X\0",           // single-char reference `$X`
            b")\0",           // lone closer
            b"(foo)\0",       // `$(foo)`
            b"{foo}\0",       // `${foo}`
            b"(foo\0",        // unterminated paren ref
            b"(a$(b)c)\0",    // nested parens
            b"(a${b}c)\0",    // nested mixed braces inside parens
            b"{a$(b)c}\0",    // nested parens inside braces
            b"((()))\0",      // deep nesting
            b"(unbalanced\0", // runs to NUL
            b"(a)b)\0",       // stops at first balanced closer
            b"( )\0",         // whitespace inside
        ];

        for &buf in cases {
            // Run the safe API and map its offset back to the pointer the
            // oracle returns, then compare against the unsafe oracle directly.
            let offset = skip_reference(buf);
            let safe = unsafe { buf.as_ptr().add(offset) as *mut c_char };
            let oracle = unsafe { skip_reference_oracle(buf.as_ptr() as *const c_char) };
            assert_eq!(safe, oracle, "mismatch buf={buf:?}");
        }
    }
}

#[cfg(test)]
mod end_of_token_unsafe_oracle {
    use {
        super::{MAP_NUL, MAP_SPACE, end_of_token},
        ::core::ffi::c_char,
    };

    fn stop_set(c: c_char, mask: i32) -> bool {
        crate::entry::stopchar_map()[c as u8 as usize] as i32 & mask != 0
    }

    /// Verbatim copy of the original c2rust-derived `end_of_token`, preserved
    /// as a behavioral oracle for the safe offset-based rewrite.
    ///
    /// # Safety
    /// `s` must be a valid NUL-terminated string.
    unsafe fn end_of_token_oracle(mut s: *const c_char) -> *mut c_char {
        while !stop_set(*s, MAP_SPACE | MAP_NUL) {
            s = s.add(1);
        }
        s as *mut c_char
    }

    /// Drive representative NUL-terminated inputs through both the safe
    /// `end_of_token` (fed the bytes up to the NUL) and the preserved unsafe
    /// oracle, asserting they agree on the token-end position. The safe API's
    /// returned offset is mapped back to the pointer the oracle returns via
    /// `s.add(offset)`.
    #[test]
    fn matches_oracle() {
        crate::entry::initialize_stopchar_map();

        let cases: &[&[u8]] = &[
            b"\0",            // empty: token end at offset 0
            b"foo\0",         // whole string is the token
            b"foo bar\0",     // stops at the space
            b"foo\tbar\0",    // stops at the tab (MAP_BLANK)
            b"foo\nbar\0",    // stops at the newline (MAP_NEWLINE)
            b" foo\0",        // leading space: token end at offset 0
            b"a b c\0",       // stops at the first space
            b"\xff\x01 z\0",  // high bytes then a space
            b"nospacehere\0", // runs to the NUL
        ];

        for &buf in cases {
            // `buf` is NUL-terminated; feed the bytes up to (not including) the
            // NUL to the safe API, matching how the real callers slice.
            let strlen = buf.iter().position(|&b| b == 0).unwrap();
            let offset = end_of_token(&buf[..strlen]);
            // SAFETY: `offset <= strlen`, so `s.add(offset)` is in bounds.
            let safe = unsafe { buf.as_ptr().add(offset) as *mut c_char };
            let oracle = unsafe { end_of_token_oracle(buf.as_ptr() as *const c_char) };
            assert_eq!(safe, oracle, "mismatch buf={buf:?}");
        }
    }
}

#[cfg(test)]
mod eval_tmpdir_var_tests {
    use {
        super::{TmpdirCandidate, eval_tmpdir_var, strerror_text},
        crate::{floc::Floc, output::FmtArg, output::error},
        ::core::{ffi::c_char, ptr::null},
        libc::{__errno_location, EINTR, S_IFDIR, S_IFMT, getenv, stat, strerror, strlen},
    };

    /// The pre-cleanup `stat(2)` retry loop, kept verbatim as an oracle.
    unsafe fn stat_retrying_eintr(path: *const c_char, st: *mut stat) -> i32 {
        loop {
            let r = stat(path, st);
            if !(r == -1 && *__errno_location() == EINTR) {
                return r;
            }
        }
    }

    /// The pre-cleanup c2rust probe, kept verbatim as a differential oracle;
    /// the only change is that `Usable` now carries an owned copy of the value.
    unsafe fn eval_tmpdir_var_unsafe_oracle(
        ctx: &crate::execctx::ExecContext,
        var: &::core::ffi::CStr,
    ) -> TmpdirCandidate {
        let val = getenv(var.as_ptr());
        if val.is_null() || *val == 0 {
            return TmpdirCandidate::Unset;
        }

        let mut st: stat = ::core::mem::zeroed();
        let r = stat_retrying_eintr(val, &mut st);
        if r < 0 {
            error(
                ctx,
                null::<Floc>(),
                var.count_bytes() + strlen(val) + strlen(strerror(*__errno_location())),
                c"%s value %s: %s".as_ptr(),
                &[
                    FmtArg::Str((var.as_ptr()) as *const ::core::ffi::c_char),
                    FmtArg::Str((val) as *const ::core::ffi::c_char),
                    FmtArg::Str((strerror(*__errno_location())) as *const ::core::ffi::c_char),
                ],
            );
            return TmpdirCandidate::Invalid;
        }
        if st.st_mode & S_IFMT != S_IFDIR {
            error(
                ctx,
                null::<Floc>(),
                var.count_bytes() + strlen(val),
                c"%s value %s: not a directory".as_ptr(),
                &[
                    FmtArg::Str((var.as_ptr()) as *const ::core::ffi::c_char),
                    FmtArg::Str((val) as *const ::core::ffi::c_char),
                ],
            );
            return TmpdirCandidate::Invalid;
        }
        TmpdirCandidate::Usable(::core::ffi::CStr::from_ptr(val).to_owned())
    }

    /// An unset variable yields `Unset`; a variable pointing at a real directory
    /// yields `Usable` carrying its value — without touching the
    /// `error`-reporting path.
    #[test]
    fn unset_then_usable_directory() {
        let ctx = crate::execctx::ExecContext::default();

        std::env::remove_var("MAKE_PROBE_TMPDIR_UNSET");
        let unset = eval_tmpdir_var(&ctx, c"MAKE_PROBE_TMPDIR_UNSET");
        assert!(
            matches!(unset, TmpdirCandidate::Unset),
            "an unset variable is skipped",
        );

        std::env::set_var("MAKE_PROBE_TMPDIR_DIR", "/tmp");
        let usable = eval_tmpdir_var(&ctx, c"MAKE_PROBE_TMPDIR_DIR");
        match usable {
            TmpdirCandidate::Usable(p) => {
                assert_eq!(
                    p.to_bytes(),
                    b"/tmp",
                    "a usable directory returns its value"
                )
            }
            _ => panic!("expected a usable directory"),
        }
        std::env::remove_var("MAKE_PROBE_TMPDIR_DIR");
    }

    /// The safe probe and the preserved c2rust oracle agree on every outcome:
    /// unset, empty, a directory, a regular file, and a missing path.
    #[test]
    fn matches_unsafe_oracle() {
        let ctx = crate::execctx::ExecContext::default();
        let var = c"MAKE_PROBE_TMPDIR_ORACLE";
        let file = std::env::temp_dir().join(format!("tmpdir-oracle-{}", std::process::id()));
        std::fs::write(&file, b"").unwrap();

        let cases: [Option<std::ffi::OsString>; 5] = [
            None,
            Some("".into()),
            Some("/".into()),
            Some(file.clone().into_os_string()),
            Some("/nonexistent/makers-tmpdir-probe".into()),
        ];
        for case in cases {
            match &case {
                Some(v) => std::env::set_var("MAKE_PROBE_TMPDIR_ORACLE", v),
                None => std::env::remove_var("MAKE_PROBE_TMPDIR_ORACLE"),
            }
            let safe = eval_tmpdir_var(&ctx, var);
            // SAFETY: `var` is NUL-terminated; the oracle only reads the
            // environment, `stat`s the value, and reports through `error`.
            let oracle = unsafe { eval_tmpdir_var_unsafe_oracle(&ctx, var) };
            assert_eq!(safe, oracle, "mismatch for {case:?}");
        }
        std::env::remove_var("MAKE_PROBE_TMPDIR_ORACLE");
        let _ = std::fs::remove_file(&file);
    }

    /// `strerror_text` reproduces libc's `strerror` for common errno values.
    #[test]
    fn strerror_text_matches_libc() {
        for code in [libc::ENOENT, libc::EACCES, libc::ENOTDIR, libc::ELOOP, 9999] {
            let e = std::io::Error::from_raw_os_error(code);
            // SAFETY: `strerror` returns a valid NUL-terminated string.
            let c = unsafe { ::core::ffi::CStr::from_ptr(strerror(code)) };
            assert_eq!(strerror_text(&e).as_bytes(), c.to_bytes(), "errno {code}");
        }
    }
}

#[cfg(test)]
mod concat_tests {
    use super::{concat, cstr_bytes_or_empty};

    #[test]
    fn skips_empty_and_joins_the_rest() {
        // Exercises concat's empty-arg skip and multi-arg join, plus the
        // trailing NUL terminator.
        let long =
            b"abcdefghijklmnopqrstuvwxyzabcdefghijklmnopqrstuvwxyzabcdefghijklmnopqrstuvwxyz1234";
        assert!(long.len() > 60, "long arg exercises a multi-arg join");
        let out = concat(&[b"hello", b"", long]);
        assert!(out.ends_with(&[0]), "buffer is NUL-terminated");
        let bytes = &out[..out.len() - 1];
        assert!(bytes.starts_with(b"hello"));
        // Empty args contribute nothing; total is "hello" + the long arg.
        assert_eq!(bytes.len(), 5 + long.len());
    }

    #[test]
    fn returns_a_fresh_buffer_each_call() {
        // No shared/reused state (unlike the former `ctx`-owned scratch
        // buffer): each call is an independent, safely owned `Vec<u8>`.
        let first = concat(&[b"hi"]);
        let second = concat(&[b"bye"]);
        assert_eq!(first, b"hi\0");
        assert_eq!(second, b"bye\0");
    }

    #[test]
    fn cstr_bytes_or_empty_handles_null_and_valid_strings() {
        unsafe {
            assert_eq!(cstr_bytes_or_empty(::core::ptr::null()), b"");
            assert_eq!(cstr_bytes_or_empty(c"hello".as_ptr()), b"hello");
        }
    }
}

#[cfg(test)]
mod concat_unsafe_oracle {
    use {
        super::{cstr_bytes_or_empty, strlen},
        ::core::ffi::c_char,
    };

    /// Verbatim pre-conversion implementation (the last `unsafe fn concat`,
    /// before it became the safe, pure `super::concat`), preserved as a
    /// differential test oracle. The scratch buffer is a plain local
    /// `RefCell` argument rather than `ctx.concat_buffer` — that field no
    /// longer exists on `ExecContext` after this conversion, and the
    /// buffer's storage location isn't what's under test; the
    /// null/empty-skip and growth/terminator algorithm is.
    unsafe fn concat(
        buf_cell: &::core::cell::RefCell<Vec<u8>>,
        args: &[*const c_char],
    ) -> *const c_char {
        let mut buf = buf_cell.borrow_mut();
        buf.clear();
        for &s in args {
            if s.is_null() {
                continue;
            }
            let l = strlen(s);
            if l == 0 {
                continue;
            }
            buf.extend_from_slice(::core::slice::from_raw_parts(s as *const u8, l));
        }
        buf.push(0);
        buf.as_ptr() as *const c_char
    }

    #[test]
    fn safe_matches_oracle_over_representative_inputs() {
        let buf_cell = ::core::cell::RefCell::new(Vec::new());
        let long =
            c"abcdefghijklmnopqrstuvwxyzabcdefghijklmnopqrstuvwxyzabcdefghijklmnopqrstuvwxyz1234";
        let hello = c"hello";
        let empty = c"";
        let hi = c"hi";
        let bye = c"bye";
        unsafe {
            let cases: [Vec<*const c_char>; 5] = [
                vec![
                    hello.as_ptr(),
                    ::core::ptr::null(),
                    empty.as_ptr(),
                    long.as_ptr(),
                ],
                vec![hi.as_ptr()],
                vec![bye.as_ptr()],
                vec![::core::ptr::null()],
                vec![],
            ];
            for case in &cases {
                let safe_args: Vec<&[u8]> = case.iter().map(|&p| cstr_bytes_or_empty(p)).collect();
                let safe_result = super::concat(&safe_args);
                let oracle_ptr = concat(&buf_cell, case);
                let oracle_bytes = ::core::ffi::CStr::from_ptr(oracle_ptr).to_bytes_with_nul();
                assert_eq!(safe_result, oracle_bytes, "mismatch for {case:?}");
            }
        }
    }
}

#[cfg(test)]
mod free_ns_tests {
    use {
        super::{free_ns, free_ns_chain},
        crate::file::NameSeq,
    };

    /// `free_ns_chain` must walk and free every node in a `next`-linked chain
    /// (which exercises `free_ns` on each), and a single-node chain is the base
    /// case. The nodes are `malloc`-allocated so the C `free` inside is valid.
    #[test]
    fn free_ns_chain_walks_and_frees_every_node() {
        unsafe {
            let sz = ::core::mem::size_of::<NameSeq>();
            let a = libc::malloc(sz) as *mut NameSeq;
            let b = libc::malloc(sz) as *mut NameSeq;
            (*a).next = b;
            (*a).name = ::core::ptr::null();
            (*b).next = ::core::ptr::null_mut();
            (*b).name = ::core::ptr::null();
            free_ns_chain(a as *mut crate::file::nameseq);

            // Single node, freed directly through `free_ns`.
            let c = libc::malloc(sz) as *mut NameSeq;
            (*c).next = ::core::ptr::null_mut();
            (*c).name = ::core::ptr::null();
            free_ns(c as *mut crate::file::nameseq);
        }
    }
}

#[cfg(test)]
mod make_pid_unsafe_oracle {
    use super::{make_pid, pid_t};

    /// The original c2rust body, preserved as the behavioural oracle.
    unsafe fn make_pid_unsafe_oracle() -> pid_t {
        libc::getpid() as pid_t
    }

    #[test]
    fn make_pid_matches_getpid() {
        assert_eq!(make_pid(), unsafe { make_pid_unsafe_oracle() });
        assert!(make_pid() > 0);
    }
}
