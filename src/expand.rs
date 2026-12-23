//! Variable and string expansion: the `$`-reference scanner, recursive
//! variable expansion, and the shared grow-on-demand output buffer that
//! every expansion appends into.
//!
//! Port of `expand.c`.

pub use crate::ffi_types::size_t;
use {
    crate::{
        file::{File, VariableSet, VariableSetList},
        misc::{lindex, xstrdup, xstrndup},
        output::FmtArg,
    },
    libc::{free, strchr, strlen, strncmp},
};
extern "C" {
    static mut environ: *mut *mut ::core::ffi::c_char;
}

/// Owns a `malloc`ed C string and frees it on drop, replacing the manual
/// `xstrdup`/`expand_argument` + `free` ownership pairs in this module.
struct OwnedCStr(*mut ::core::ffi::c_char);

impl OwnedCStr {
    /// Borrow the underlying NUL-terminated buffer.
    fn as_ptr(&self) -> *mut ::core::ffi::c_char {
        self.0
    }
}

impl Drop for OwnedCStr {
    fn drop(&mut self) {
        unsafe { free(self.0 as *mut ::core::ffi::c_void) }
    }
}

/// Build a NUL-terminated `%`-prefixed copy of `s`: `b'%'`, then the bytes of
/// `s`, then a trailing NUL. Used to rewrite a `$(name:a=b)` substitution
/// reference as a `%a` -> `%b` patsubst, where the leading `%` ensures an
/// explicit percent in the makefile takes precedence over the implicit one.
fn percent_prefixed(s: &[u8]) -> Vec<u8> {
    let mut buf = Vec::with_capacity(s.len() + 2);
    buf.push(b'%');
    buf.extend_from_slice(s);
    buf.push(0);
    buf
}

pub type file = File;
pub type variable_set_list = VariableSetList;
pub type variable_set = VariableSet;
pub use crate::variable::variable;
use crate::{
    entry::{db_level, stopchar_map},
    floc::Floc,
    function::{handle_function, patsubst_expand_pat},
    output::fatal_err,
    read::find_percent,
    variable::{
        env_recursion, install_file_context, lookup_variable, lookup_variable_in_set, o_command,
        o_env_override, o_override, restore_file_context, warn_undefined,
    },
};

/// "Whole string" length sentinel accepted by [`expand_string_buf`].
pub const SIZE_MAX: size_t = size_t::MAX;

/// `DB_VERBOSE`: `-d`-style debug output enabled in `db_level`.
const DB_VERBOSE: i32 = 0x2;

/// Character-class bits in `stopchar_map` (see `makeint.h`).
const MAP_BLANK: i32 = 0x0002;
const MAP_NEWLINE: i32 = 0x0004;

/// `STOP_SET (c, mask)` from `makeint.h`: is `c` in any of the character
/// classes selected by `mask`?
fn stop_set(c: ::core::ffi::c_char, mask: i32) -> bool {
    stopchar_map()[c as u8 as usize] as i32 & mask != 0
}
// The former `static mut expanding_var`/`reading_file` pair now lives on
// `ExecContext` as `ctx.expanding_var`/`ctx.reading_file` (see
// `execctx::ExecContext::expanding_var_floc`); every use below reads/writes
// through those owned fields instead of process-wide statics.
/// Slack kept past the written bytes before `variable_buffer_output` grows
/// the buffer.
pub const VARIABLE_BUFFER_ZONE: usize = 5;
/// Process-wide lock serializing tests that drive the `variable_buffer`
/// global (the output buffer for `$(...)` expansion). Tests in different
/// modules share this single lock so they never race on the buffer.
#[cfg(test)]
pub static VARIABLE_BUFFER_TEST_LOCK: ::std::sync::Mutex<()> = ::std::sync::Mutex::new(());
/// Append `bytes` at the cursor `ptr` in `ctx.variable_buffer`, growing the
/// buffer if needed, NUL-terminate, and return the cursor just past the
/// copied bytes (at the NUL).
///
/// `ptr` is only used for its address: it is converted to an offset into the
/// buffer (panicking if it lies outside the current allocation) and never
/// dereferenced, so this is safe to call with any cursor.
pub fn variable_buffer_append(
    ctx: &crate::execctx::ExecContext,
    ptr: *mut ::core::ffi::c_char,
    bytes: &[u8],
) -> *mut ::core::ffi::c_char {
    let buf = &ctx.variable_buffer;
    let cur_len = buf.length();
    let offset = ptr
        .addr()
        .checked_sub(buf.ptr().addr())
        .expect("output cursor before the buffer");
    assert!(offset < cur_len, "output cursor past the buffer");
    let newlen = bytes.len() + offset;

    if newlen + VARIABLE_BUFFER_ZONE + 1 > cur_len {
        buf.ensure_len(newlen + 100);
    }
    buf.write_nul_terminated_at(offset, bytes);
    buf.ptr().wrapping_add(newlen)
}
/// Raw-pointer form of [`variable_buffer_append`] for callers that still
/// hold a `char *` + length pair.
///
/// # Safety
///
/// `string` must be valid for reads of `length` bytes and must not point
/// into `ctx.variable_buffer`.
pub unsafe fn variable_buffer_output(
    ctx: &crate::execctx::ExecContext,
    ptr: *mut ::core::ffi::c_char,
    string: *const ::core::ffi::c_char,
    length: size_t,
) -> *mut ::core::ffi::c_char {
    // SAFETY: the caller guarantees `string` is valid for `length` bytes and
    // does not alias the variable buffer, which the append mutates.
    let src = unsafe { ::core::slice::from_raw_parts(string.cast::<u8>(), length) };
    variable_buffer_append(ctx, ptr, src)
}
/// Ensure the buffer is allocated (200 bytes, the former initial `xmalloc`
/// size) and NUL-terminate it at the start, returning the base pointer.
pub fn initialize_variable_output(ctx: &crate::execctx::ExecContext) -> *mut ::core::ffi::c_char {
    if ctx.variable_buffer.length() == 0 {
        ctx.variable_buffer.ensure_len(200);
    }
    ctx.variable_buffer.set_byte_at(0, 0);
    ctx.variable_buffer.ptr()
}
/// # Safety
///
/// `bufp`/`lenp` must be valid for writes.
pub unsafe fn install_variable_buffer(
    ctx: &crate::execctx::ExecContext,
    bufp: *mut *mut ::core::ffi::c_char,
    lenp: *mut size_t,
) {
    let (old_ptr, old_len) = ctx.variable_buffer.take_raw();
    unsafe {
        *bufp = old_ptr.map_or(::core::ptr::null_mut(), |p| p.as_ptr());
        *lenp = old_len;
    }
    initialize_variable_output(ctx);
}
/// Park the active variable buffer and start a fresh one, returning the
/// parked contents for a later [`restore_variable_buffer`].
pub fn park_variable_buffer(ctx: &crate::execctx::ExecContext) -> Vec<u8> {
    let saved = ctx.variable_buffer.take();
    initialize_variable_output(ctx);
    saved
}
/// Reinstate `saved` (a buffer parked with [`park_variable_buffer`]) as the
/// active variable buffer, dropping whatever was active.
pub fn restore_variable_buffer(ctx: &crate::execctx::ExecContext, saved: Vec<u8>) {
    drop(ctx.variable_buffer.replace(saved));
}
/// The pre-cleanup raw-pointer `restore_variable_buffer`, kept verbatim as a
/// differential oracle for the `Vec`-taking version.
///
/// # Safety
///
/// `buf`/`len` must be exactly a pair previously produced by
/// [`crate::execctx::VariableBuffer::take_raw`] (e.g. via
/// [`install_variable_buffer`]'s out-params).
#[cfg(test)]
pub unsafe fn restore_variable_buffer_unsafe_oracle(
    ctx: &crate::execctx::ExecContext,
    buf: *mut ::core::ffi::c_char,
    len: size_t,
) {
    unsafe { ctx.variable_buffer.set_raw(buf, len) };
}
/// Reinstate `saved` (a buffer parked with
/// [`crate::execctx::VariableBuffer::take`]) as the active variable buffer and
/// hand the finished expansion out as a `free`-compatible allocation the
/// caller now owns.
///
/// # Panics
///
/// If the outgoing buffer is empty: every caller runs
/// [`initialize_variable_output`] after parking, so there is always a real
/// allocation to hand out, and an empty `Vec` has none that `free()` could
/// reclaim.
pub fn swap_variable_buffer(
    ctx: &crate::execctx::ExecContext,
    saved: Vec<u8>,
) -> *mut ::core::ffi::c_char {
    let produced = ctx.variable_buffer.replace(saved);
    assert!(
        !produced.is_empty(),
        "take_raw_nonnull: buffer must be initialized (missing install_variable_buffer?)"
    );
    // `into_boxed_slice` shrinks to exactly `len` bytes, so the escaped
    // pointer is the whole allocation, as `take_raw` hands out.
    Box::into_raw(produced.into_boxed_slice()).cast::<::core::ffi::c_char>()
}
/// The pre-cleanup raw-pointer `swap_variable_buffer`, kept verbatim as a
/// differential oracle for the `Vec`-taking version.
///
/// # Safety
///
/// `buf`/`len` must be exactly a pair previously produced by
/// [`crate::execctx::VariableBuffer::take_raw`] (e.g. via
/// [`install_variable_buffer`]'s out-params).
#[cfg(test)]
pub unsafe fn swap_variable_buffer_unsafe_oracle(
    ctx: &crate::execctx::ExecContext,
    buf: *mut ::core::ffi::c_char,
    len: size_t,
) -> *mut ::core::ffi::c_char {
    let (old_ptr, _old_len) = ctx.variable_buffer.take_raw_nonnull();
    unsafe { ctx.variable_buffer.set_raw(buf, len) };
    old_ptr.as_ptr()
}
#[cfg(test)]
mod swap_variable_buffer_oracle {
    use super::{
        initialize_variable_output, swap_variable_buffer, swap_variable_buffer_unsafe_oracle,
        variable_buffer_output,
    };

    /// Seed the buffer with `outer` (or leave it empty), let `swap` park it,
    /// fill a fresh one and swap back, and report the handed-out string plus
    /// the restored buffer's contents and length.
    fn run(
        outer: Option<&[u8]>,
        swap: impl FnOnce(&crate::execctx::ExecContext) -> *mut ::core::ffi::c_char,
    ) -> (Vec<u8>, Vec<u8>, usize) {
        let ctx = crate::execctx::ExecContext::default();
        if let Some(o) = outer {
            let start = initialize_variable_output(&ctx);
            // SAFETY: `start` is the buffer head; `o` is a live slice.
            unsafe { variable_buffer_output(&ctx, start, o.as_ptr().cast(), o.len()) };
        }
        let p = swap(&ctx);
        // SAFETY: `p` is the NUL-terminated, malloc-compatible buffer handed out.
        let produced = unsafe {
            let s = ::core::ffi::CStr::from_ptr(p).to_bytes().to_vec();
            libc::free(p.cast());
            s
        };
        let len = ctx.variable_buffer.length();
        let restored = (0..len)
            .map(|i| ctx.variable_buffer.byte_at(i).to_ne_bytes()[0])
            .collect();
        (produced, restored, len)
    }

    fn fill(ctx: &crate::execctx::ExecContext, inner: &[u8]) {
        let start = initialize_variable_output(ctx);
        // SAFETY: `start` is the buffer head; `inner` is a live slice.
        unsafe { variable_buffer_output(ctx, start, inner.as_ptr().cast(), inner.len()) };
    }

    #[test]
    fn safe_swap_matches_oracle() {
        for outer in [None, Some(&b""[..]), Some(&b"outer text"[..])] {
            for inner in [&b""[..], b"x", &[b'y'; 500][..]] {
                let new = run(outer, |ctx| {
                    let saved = ctx.variable_buffer.take();
                    fill(ctx, inner);
                    swap_variable_buffer(ctx, saved)
                });
                let old = run(outer, |ctx| {
                    let (saved, len) = ctx.variable_buffer.take_raw();
                    fill(ctx, inner);
                    let saved = saved.map_or(::core::ptr::null_mut(), ::core::ptr::NonNull::as_ptr);
                    // SAFETY: `saved`/`len` came straight from `take_raw`.
                    unsafe { swap_variable_buffer_unsafe_oracle(ctx, saved, len) }
                });
                assert_eq!(new, old, "outer {outer:?}, inner len {}", inner.len());
                assert_eq!(new.0, inner);
            }
        }
    }

    #[test]
    #[should_panic(expected = "buffer must be initialized")]
    fn swap_of_empty_buffer_panics() {
        let ctx = crate::execctx::ExecContext::default();
        swap_variable_buffer(&ctx, Vec::new());
    }

    fn contents(ctx: &crate::execctx::ExecContext) -> Vec<u8> {
        (0..ctx.variable_buffer.length())
            .map(|i| ctx.variable_buffer.byte_at(i).to_ne_bytes()[0])
            .collect()
    }

    #[test]
    fn safe_park_restore_matches_oracle() {
        use super::{
            install_variable_buffer, park_variable_buffer, restore_variable_buffer,
            restore_variable_buffer_unsafe_oracle,
        };
        for outer in [None, Some(&b""[..]), Some(&b"outer text"[..])] {
            for inner in [&b""[..], b"x", &[b'y'; 500][..]] {
                let seed = |ctx: &crate::execctx::ExecContext| {
                    if let Some(o) = outer {
                        fill(ctx, o);
                    }
                };
                let ctx = crate::execctx::ExecContext::default();
                seed(&ctx);
                let saved = park_variable_buffer(&ctx);
                let parked_new = contents(&ctx);
                fill(&ctx, inner);
                restore_variable_buffer(&ctx, saved);
                let new = (parked_new, contents(&ctx));

                let ctx = crate::execctx::ExecContext::default();
                seed(&ctx);
                let mut buf: *mut ::core::ffi::c_char = ::core::ptr::null_mut();
                let mut len = 0;
                // SAFETY: `buf`/`len` are live locals; the pair goes straight
                // back through the oracle.
                unsafe {
                    install_variable_buffer(&ctx, &raw mut buf, &raw mut len);
                }
                let parked_old = contents(&ctx);
                fill(&ctx, inner);
                // SAFETY: `buf`/`len` came straight from `install_variable_buffer`.
                unsafe { restore_variable_buffer_unsafe_oracle(&ctx, buf, len) };
                let old = (parked_old, contents(&ctx));

                assert_eq!(new, old, "outer {outer:?}, inner len {}", inner.len());
            }
        }
    }
}
/// Read one byte from the variable expansion buffer at `off`.
///
/// Bounds-checked access into `ctx.variable_buffer` via `Vec` indexing, used
/// in place of raw-pointer dereferences of cursors derived from it (e.g.
/// pointers returned by `find_char_unquote`) so the access cannot touch a
/// stale pointer.
pub fn variable_buffer_byte(ctx: &crate::execctx::ExecContext, off: size_t) -> ::core::ffi::c_char {
    ctx.variable_buffer.byte_at(off)
}
/// Write one byte into the variable expansion buffer at `off`.
///
/// Bounds-checked counterpart to [`variable_buffer_byte`].
pub fn set_variable_buffer_byte(
    ctx: &crate::execctx::ExecContext,
    off: size_t,
    b: ::core::ffi::c_char,
) {
    ctx.variable_buffer.set_byte_at(off, b);
}
/// The `-d` verbose line for a self-referencing variable being exported to
/// a `$(shell …)` function. A NULL file name renders as `(null)`, exactly
/// as glibc printf did for built-in and environment variables.
fn no_recursive_expand_msg(
    filenm: Option<&::core::ffi::CStr>,
    lineno: u64,
    name: &[u8],
) -> Vec<u8> {
    let mut msg = Vec::with_capacity(64);
    msg.extend_from_slice(filenm.map_or(&b"(null)"[..], |f| f.to_bytes()));
    msg.extend_from_slice(b":");
    msg.extend_from_slice(lineno.to_string().as_bytes());
    msg.extend_from_slice(b": not recursively expanding ");
    msg.extend_from_slice(name);
    msg.extend_from_slice(b" to export to shell function\n");
    msg
}

/// # Safety
///
/// C-style API operating on raw pointers inherited from the c2rust
/// translation; all pointer arguments must be valid for the call.
pub unsafe fn recursively_expand_for_file(
    ctx: &crate::execctx::ExecContext,
    v: *mut variable,
    file: *mut File,
) -> Result<*mut ::core::ffi::c_char, crate::build_result::BuildError> {
    let mut savev: *mut variable_set_list = ::core::ptr::null_mut::<variable_set_list>();
    let mut set_reading: i32 = 0;
    let nl: size_t = strlen((*v).name) as size_t;
    if (*v).expanding() != 0 && env_recursion(ctx) != 0 {
        // A self-referencing variable being exported to a $(shell ...)
        // function: hand back the unexpanded environment value instead.
        if DB_VERBOSE & db_level(ctx) != 0 {
            crate::output::trace_out(&no_recursive_expand_msg(
                (*v).fileinfo.filenm,
                (*v).fileinfo.lineno,
                ::core::ffi::CStr::from_ptr((*v).name).to_bytes(),
            ));
        }
        let mut ep = environ;
        while !(*ep).is_null() {
            if strncmp(*ep, (*v).name, nl) == 0
                && *(*ep).add(nl as usize) == b'=' as ::core::ffi::c_char
            {
                return Ok(xstrdup((*ep).add(nl as usize + 1)));
            }
            ep = ep.add(1);
        }
        return Ok(xstrdup(c"".as_ptr()));
    }
    let saved_varp = ctx.expanding_var.get();
    if (*v).fileinfo.filenm.is_some() {
        ctx.expanding_var
            .set(Some(&raw mut (*v).fileinfo as *const Floc));
    }
    if ctx.reading_file.0.get().is_null() {
        set_reading = 1;
        ctx.reading_file.0.set(&raw mut (*v).fileinfo);
    }
    if (*v).expanding() != 0 {
        if (*v).exp_count() == 0 {
            // Built before the unwind below, because the diagnostic reports the
            // location this frame installed into `ctx.expanding_var`.
            let err = fatal_err(
                ctx,
                ctx.expanding_var_floc(),
                strlen((*v).name),
                c"recursive variable '%s' references itself (eventually)".as_ptr(),
                &[FmtArg::Str(((*v).name) as *const ::core::ffi::c_char)],
            );
            // The old `exit_on_err` made unwinding moot — the process ended
            // here. Now the error travels back to a caller that keeps running,
            // so the context this frame installed has to come back off first,
            // exactly as the success path does at the tail (#442).
            if set_reading != 0 {
                ctx.reading_file.0.set(::core::ptr::null::<Floc>());
            }
            ctx.expanding_var.set(saved_varp);
            return Err(err);
        }
        (*v).set_exp_count((*v).exp_count() - 1);
    }
    if !file.is_null() {
        install_file_context(
            ctx,
            file,
            &raw mut savev,
            ::core::ptr::null_mut::<*const Floc>(),
        );
    }
    (*v).set_expanding(1 as ::core::ffi::c_uint as ::core::ffi::c_uint);
    // Held rather than `?`-ed on the spot: the four restorations below have to
    // run on the error path too, or a rejected expansion would leave `v`
    // flagged as expanding and the file context installed (the cleanup-paths
    // contract from #561). The parent search joins the same hold because it
    // now runs after that context is installed, and its own reference check
    // can be rejected.
    let value = append_override_parent(ctx, v, nl).and_then(|parent| {
        if let Some(pref) = parent {
            if (*v).origin() == o_override {
                allocated_variable_append(ctx, v)
            } else {
                Ok(xstrdup(pref.value))
            }
        } else if (*v).origin() == o_command || (*v).origin() == o_env_override {
            allocated_expand_string_for_file(ctx, (*v).value, ::core::ptr::null_mut::<file>())
        } else if (*v).append() != 0 {
            allocated_variable_append(ctx, v)
        } else {
            allocated_expand_string_for_file(ctx, (*v).value, ::core::ptr::null_mut::<file>())
        }
    });
    (*v).set_expanding(0 as ::core::ffi::c_uint as ::core::ffi::c_uint);
    if set_reading != 0 {
        ctx.reading_file.0.set(::core::ptr::null::<Floc>());
    }
    if !file.is_null() {
        restore_file_context(ctx, savev, ::core::ptr::null::<Floc>());
    }
    ctx.expanding_var.set(saved_varp);
    value
}
/// Find the `override` definition of `v` that a pending `+=` should append to,
/// walking the current variable set list outward. Returns `None` when `v` is
/// not an append or no override is in scope.
///
/// # Safety
///
/// `v` must point to a live `variable` whose name is `nl` bytes long, and the
/// variable set list reachable from `ctx` must be well formed; the returned
/// variable stays owned by its set for as long as `ctx` is borrowed.
unsafe fn append_override_parent(
    ctx: &crate::execctx::ExecContext,
    v: *mut variable,
    nl: size_t,
) -> Result<Option<&variable>, crate::build_result::BuildError> {
    let var = &*v;
    if var.append() == 0 {
        return Ok(None);
    }
    let mut sl = ctx.variable_globals.current_variable_set_list.get();
    while let Some(list) = sl.as_ref() {
        let found = lookup_variable_in_set(ctx, var.name, nl, list.set)?.as_ref();
        if let Some(parent) =
            found.filter(|p| !::core::ptr::eq(*p, var) && p.origin() == o_override)
        {
            return Ok(Some(parent));
        }
        sl = list.next;
    }
    Ok(None)
}
/// Resolve `name` the way variable output needs it: the variable if one is
/// defined, null otherwise, having first announced an undefined reference
/// under the `undefined-var` warning. Since #442 that announcement can be a
/// rejection, which travels out instead of ending the process.
fn lookup_for_output(
    ctx: &crate::execctx::ExecContext,
    name: &[u8],
) -> Result<*mut variable, crate::build_result::BuildError> {
    // SAFETY: `name` is a live slice, so its pointer addresses `name.len()`
    // readable bytes for the duration of the lookup.
    let v = unsafe { lookup_variable(ctx, name.as_ptr().cast(), name.len()) }?;
    if v.is_null() {
        warn_undefined(ctx, name)?;
    }
    Ok(v)
}
/// Append the value of the variable `name` to the variable buffer at `ptr`
/// and return the advanced output cursor. A recursive variable is expanded
/// first; an undefined variable, or an empty one that is not a pending `+=`,
/// leaves the buffer untouched.
///
/// # Safety
///
/// `ptr` must be an output cursor into `ctx.variable_buffer`'s current
/// allocation, and `name` must point to `length` readable bytes.
pub unsafe fn expand_variable_output(
    ctx: &crate::execctx::ExecContext,
    ptr: *mut ::core::ffi::c_char,
    name: *const ::core::ffi::c_char,
    length: size_t,
) -> Result<*mut ::core::ffi::c_char, crate::build_result::BuildError> {
    let v = lookup_for_output(
        ctx,
        ::core::slice::from_raw_parts(name.cast::<u8>(), length),
    )?;
    let Some(var) = v.as_ref() else {
        return Ok(ptr);
    };
    if *var.value == 0 && var.append() == 0 {
        return Ok(ptr);
    }
    // Copied out so the shared borrow of `*v` ends before the recursive
    // expansion below updates the variable's flags through `v`.
    let (stored, recursive) = (var.value, var.recursive() != 0);
    // A recursive variable's value is freshly expanded and owned here; an
    // `OwnedCStr` reclaims it on drop instead of the manual `free` the C code
    // did. A non-recursive variable's value is borrowed from the variable.
    //
    // Since #442 a rejected recursion travels out of here rather than ending
    // the process; `OwnedCStr` still reclaims the buffer on the success path.
    let owned = recursive
        .then(|| {
            recursively_expand_for_file(ctx, v, ::core::ptr::null_mut::<file>()).map(OwnedCStr)
        })
        .transpose()?;
    let value = owned.as_ref().map_or(stored, OwnedCStr::as_ptr);
    Ok(variable_buffer_output(ctx, ptr, value, strlen(value)))
}
/// Expand the variable `name` into a freshly reset variable buffer and return
/// the start of the NUL-terminated result.
///
/// Every caller started from an empty buffer (C's `expand_variable`), so the
/// output always begins at offset 0; the start is re-read after expansion
/// because the buffer may have been reallocated while growing.
pub fn expand_variable_buf(
    ctx: &crate::execctx::ExecContext,
    name: &[u8],
) -> Result<*mut ::core::ffi::c_char, crate::build_result::BuildError> {
    let start = initialize_variable_output(ctx);
    // SAFETY: `start` is the head of `ctx.variable_buffer`'s current
    // allocation, and `name` is a live slice addressing `name.len()` bytes.
    unsafe { expand_variable_output(ctx, start, name.as_ptr().cast(), name.len()) }?;
    Ok(ctx.variable_buffer.ptr())
}
/// # Safety
///
/// C-style API operating on raw pointers inherited from the c2rust
/// translation; all pointer arguments must be valid for the call.
pub unsafe fn allocated_expand_variable(
    ctx: &crate::execctx::ExecContext,
    name: *const ::core::ffi::c_char,
    length: size_t,
) -> Result<*mut ::core::ffi::c_char, crate::build_result::BuildError> {
    // Park the caller's buffer and expand into a fresh one; the parked buffer
    // is handed straight back to `swap_variable_buffer` below.
    let outer = ctx.variable_buffer.take();
    let start = initialize_variable_output(ctx);
    // Held rather than `?`-ed on the spot so the swap runs on the error path
    // too; `claim_expansion` releases the orphaned partial expansion (#561).
    let expanded = expand_variable_output(ctx, start, name, length).map(drop);
    claim_expansion(expanded, swap_variable_buffer(ctx, outer))
}
/// # Safety
///
/// C-style API operating on raw pointers inherited from the c2rust
/// translation; all pointer arguments must be valid for the call.
pub unsafe fn expand_string_buf(
    ctx: &crate::execctx::ExecContext,
    mut buf: *mut ::core::ffi::c_char,
    string: *const ::core::ffi::c_char,
    length: size_t,
) -> Result<*mut ::core::ffi::c_char, crate::build_result::BuildError> {
    let mut p: *const ::core::ffi::c_char;
    let mut p1: *const ::core::ffi::c_char;
    let mut o: *mut ::core::ffi::c_char;
    if buf.is_null() {
        buf = initialize_variable_output(ctx);
    }
    o = buf;
    let line_offset = buf.offset_from(ctx.variable_buffer.ptr()) as usize;
    if length == 0 {
        return Ok(ctx.variable_buffer.ptr());
    }
    // Work on a stable copy: expansion may reuse the variable buffer the
    // input could be pointing into.
    let save = OwnedCStr(if length == SIZE_MAX {
        xstrdup(string)
    } else {
        xstrndup(string, length)
    });
    p = save.as_ptr();
    loop {
        // Copy everything up to the next `$` (or the rest of the string,
        // including its NUL) verbatim.
        p1 = strchr(p, '$' as i32);
        o = variable_buffer_output(
            ctx,
            o,
            p,
            if !p1.is_null() {
                p1.offset_from(p) as size_t
            } else {
                strlen(p) + 1
            },
        );
        if p1.is_null() {
            break;
        }
        p = p1.add(1);
        match *p as u8 {
            b'$' | 0 => {
                // `$$` (or a trailing lone `$`) expands to a literal `$`.
                o = variable_buffer_output(ctx, o, p1, 1);
            }
            b'(' | b'{' => {
                let openparen = *p as u8;
                let closeparen = if openparen == b'(' { b')' } else { b'}' };
                let mut beg: *const ::core::ffi::c_char = p.add(1);
                let mut abeg: Option<OwnedCStr> = None;
                let mut end: *const ::core::ffi::c_char;
                let mut colon: *const ::core::ffi::c_char;
                // #570 made the builtin dispatch chain (`handle_function` →
                // `expand_builtin_function` → the raw handlers) hand its
                // diagnostics back as `BuildError` values, and left this
                // bridge naming `expand_string_buf` as the thing it waited on.
                // That is now this function, so the error propagates.
                let handled = handle_function(ctx, &raw mut o, &raw mut p)?;
                if handled == 0 {
                    end = strchr(beg, closeparen as i32);
                    if end.is_null() {
                        return Err(fatal_err(
                            ctx,
                            ctx.expanding_var_floc(),
                            0,
                            c"unterminated variable reference".as_ptr(),
                            &[],
                        ));
                    }
                    // Bridge the safe `lindex(&[u8], u8) -> Option<usize>` to
                    // the pointer-walking code below: view `[b, e)` as a byte
                    // slice, search it, and map the index back to a pointer
                    // (or null when not found, exactly as the old `lindex`).
                    // The `e <= b` guard ensures we never form a slice from an
                    // empty/invalid range.
                    let lindex_ptr = |b: *const ::core::ffi::c_char,
                                      e: *const ::core::ffi::c_char,
                                      c: u8|
                                      -> *const ::core::ffi::c_char {
                        // SAFETY: when `b < e`, `[b, e)` is a single valid
                        // readable range (both point into the same buffer the
                        // surrounding code already walks); the cast to `*const
                        // u8` is a reinterpret of the same bytes.
                        let hay = unsafe {
                            if e <= b {
                                &[][..]
                            } else {
                                ::core::slice::from_raw_parts(
                                    b as *const u8,
                                    e.offset_from(b) as usize,
                                )
                            }
                        };
                        match lindex(hay, c) {
                            // SAFETY: `i` is within `[b, e)`.
                            Some(i) => unsafe { b.add(i) },
                            None => ::core::ptr::null(),
                        }
                    };
                    // A nested `$` means the variable name itself needs
                    // expanding first; find the matching close paren.
                    p1 = lindex_ptr(beg, end, b'$');
                    if !p1.is_null() {
                        let mut count = 1;
                        p = beg;
                        while *p != 0 {
                            if *p as u8 == openparen {
                                count += 1;
                            } else if *p as u8 == closeparen && {
                                count -= 1;
                                count == 0
                            } {
                                break;
                            }
                            p = p.add(1);
                        }
                        if count == 0 {
                            let owned = OwnedCStr(expand_argument(ctx, beg, p)?);
                            beg = owned.as_ptr();
                            abeg = Some(owned);
                            end = strchr(beg, 0);
                        }
                    } else {
                        p = end;
                    }
                    // `$(name:a=b)` substitution reference: rewrite it as
                    // a `%a` -> `%b` patsubst over the variable's value.
                    colon = lindex_ptr(beg, end, b':');
                    if !colon.is_null() {
                        let subst_beg: *const ::core::ffi::c_char = colon.add(1);
                        let subst_end: *const ::core::ffi::c_char =
                            lindex_ptr(subst_beg, end, b'=');
                        if subst_end.is_null() {
                            // A colon without `=` is just part of the name.
                            colon = ::core::ptr::null::<::core::ffi::c_char>();
                        } else {
                            let replace_beg: *const ::core::ffi::c_char = subst_end.add(1);
                            let replace_end: *const ::core::ffi::c_char = end;
                            let name_len = colon.offset_from(beg) as size_t;
                            // Bound before the reference is taken, so the
                            // pointer `as_mut` reads is only ever one the
                            // `Result` has already yielded.
                            let looked = lookup_variable(ctx, beg, name_len)?;
                            let v = looked.as_mut();
                            if v.is_none() {
                                // SAFETY: `beg` points to `name_len` valid
                                // bytes (`name_len = colon - beg`, both within
                                // the same buffer); read-only bridge to the
                                // safe `warn_undefined`.
                                warn_undefined(
                                    ctx,
                                    ::core::slice::from_raw_parts(beg as *const u8, name_len),
                                )?;
                            }
                            if let Some(v) = v.filter(|v| *v.value != 0) {
                                // Recursive values are freshly expanded and
                                // owned; `OwnedCStr` frees on drop in place of
                                // the manual `free` below.
                                let owned = (v.recursive() != 0)
                                    .then(|| {
                                        recursively_expand_for_file(
                                            ctx,
                                            &raw mut *v,
                                            ::core::ptr::null_mut::<file>(),
                                        ).map(OwnedCStr)
                                    })
                                    .transpose()?;
                                let value: *mut ::core::ffi::c_char =
                                    owned.as_ref().map_or(v.value, OwnedCStr::as_ptr);

                                // Prefix both sides with `%` so an explicit
                                // percent in the makefile takes precedence.
                                // SAFETY: `subst_beg..subst_end` and
                                // `replace_beg..replace_end` are spans within the
                                // reference being parsed; each length is computed
                                // once via `offset_from` and the bytes are read as
                                // a single slice (no per-element strlen).
                                let mut pattern_buf = percent_prefixed(unsafe {
                                    ::core::slice::from_raw_parts(
                                        subst_beg as *const u8,
                                        subst_end.offset_from(subst_beg) as usize,
                                    )
                                });
                                let mut replace_buf = percent_prefixed(unsafe {
                                    ::core::slice::from_raw_parts(
                                        replace_beg as *const u8,
                                        replace_end.offset_from(replace_beg) as usize,
                                    )
                                });
                                let mut pattern =
                                    pattern_buf.as_mut_ptr() as *mut ::core::ffi::c_char;
                                let mut replace =
                                    replace_buf.as_mut_ptr() as *mut ::core::ffi::c_char;
                                let mut ppercent = find_percent(pattern.add(1));
                                let rpercent;
                                if !ppercent.is_null() {
                                    pattern = pattern.add(1);
                                    ppercent = ppercent.add(1);
                                    let r = find_percent(replace.add(1));
                                    replace = replace.add(1);
                                    rpercent = if r.is_null() { r } else { r.add(1) };
                                } else {
                                    // No explicit `%`: use the implicit one
                                    // we prefixed.
                                    ppercent = pattern.add(1);
                                    rpercent = replace.add(1);
                                }
                                o = patsubst_expand_pat(
                                    ctx, o, value, pattern, replace, ppercent, rpercent,
                                );
                            }
                        }
                    }
                    if colon.is_null() {
                        o = expand_variable_output(ctx, o, beg, end.offset_from(beg) as size_t)?;
                    }
                    // Free the expanded reference here, as the C code did.
                    drop(abeg);
                }
            }
            _ => {
                // `$X`: a single-character variable name. The guard mirrors
                // the C original, which tests `p[-1]` (the `$` itself).
                if !stop_set(*p1, MAP_BLANK | MAP_NEWLINE) {
                    o = expand_variable_output(ctx, o, p, 1)?;
                }
            }
        }
        if *p == 0 {
            break;
        }
        p = p.add(1);
    }
    Ok(ctx.variable_buffer.ptr().add(line_offset))
}
/// Expand the argument text `[str, end)` in the global context.
///
/// Returns a freshly `malloc`ed, NUL-terminated string the caller owns and
/// must `free`. A null `end`, or one sitting on the terminating NUL, means
/// "to the end of `str`", so the text is expanded in place without a copy.
///
/// # Safety
///
/// `str` must point to a NUL-terminated string, and `end` must be null or
/// point into that same string at or after `str`.
pub unsafe fn expand_argument(
    ctx: &crate::execctx::ExecContext,
    str: *const ::core::ffi::c_char,
    end: *const ::core::ffi::c_char,
) -> Result<*mut ::core::ffi::c_char, crate::build_result::BuildError> {
    if str == end {
        return Ok(xstrdup(c"".as_ptr()));
    }
    // Owned, NUL-terminated copy of `[str, end)` when `end` stops short of
    // the NUL (the C code chose alloca vs xmalloc by length; a Vec covers
    // both). It must outlive the expansion that reads it.
    let tmp_buf: Vec<u8>;
    let source = match end.as_ref() {
        None | Some(&0) => str,
        Some(_) => {
            // `end` lies at or after `str` in the same string, so the address
            // difference is the span length.
            let len = end.addr() - str.addr();
            tmp_buf = ::core::slice::from_raw_parts(str.cast::<u8>(), len)
                .iter()
                .copied()
                .chain(::core::iter::once(0))
                .collect();
            tmp_buf.as_ptr().cast()
        }
    };
    allocated_expand_string_for_file(ctx, source, ::core::ptr::null_mut())
}
/// # Safety
///
/// C-style API operating on raw pointers inherited from the c2rust
/// translation; all pointer arguments must be valid for the call.
pub unsafe fn expand_string_for_file_c(
    ctx: &crate::execctx::ExecContext,
    string: *const ::core::ffi::c_char,
    file: *mut File,
) -> Result<*mut ::core::ffi::c_char, crate::build_result::BuildError> {
    let mut savev: *mut variable_set_list = ::core::ptr::null_mut::<variable_set_list>();
    let mut savef: *const Floc = ::core::ptr::null::<Floc>();
    if file.is_null() {
        return expand_string_buf(
            ctx,
            ::core::ptr::null_mut::<::core::ffi::c_char>(),
            string,
            SIZE_MAX,
        );
    }
    install_file_context(ctx, file, &raw mut savev, &raw mut savef);
    // Held rather than `?`-ed: the file context must be restored before the
    // error leaves this frame, per the cleanup-paths-report contract (#561).
    let result = expand_string_buf(
        ctx,
        ::core::ptr::null_mut::<::core::ffi::c_char>(),
        string,
        SIZE_MAX,
    );
    restore_file_context(ctx, savev, savef);
    result
}

/// FileId-based string expansion in a target's variable context.
///
/// `string` is the NUL-terminated source bytes to expand; the trailing NUL is
/// required (callers push one). Returns the expanded bytes, NUL-terminated.
/// Installs the target's transient variable-set chain (per-target/pattern
/// variables plus the parent/global scopes) for the duration of the expansion,
/// the idiomatic replacement for the former `*mut File` install/restore dance.
pub fn expand_string_for_file(
    ctx: &crate::execctx::ExecContext,
    string: &[u8],
    file: crate::file::FileId,
) -> Result<Vec<u8>, crate::build_result::BuildError> {
    let mut savev = ::core::ptr::null_mut::<variable_set_list>();
    let mut savef = ::core::ptr::null::<Floc>();
    let source = string.as_ptr().cast::<::core::ffi::c_char>();
    // SAFETY: `source` is NUL-terminated (callers push the terminator), the
    // save slots are live locals, and `cur`/`savev`/`savef` are exactly what
    // the install handed out. The global-context allocating expander sets the
    // caller's variable buffer aside and swaps it back on both paths; its
    // result is a fresh `malloc`ed string (or the error), owned here.
    unsafe {
        crate::variable::install_file_context_id(ctx, file, &raw mut savev, &raw mut savef)?;
        let cur = ctx.variable_globals.current_variable_set_list.get();
        // Held rather than `?`-ed so the file context is restored before the
        // error leaves this frame (the cleanup-paths contract from #561).
        let expanded = allocated_expand_string_for_file(ctx, source, ::core::ptr::null_mut());
        crate::variable::restore_file_context_id(ctx, cur, savev, savef);
        expanded.map(|p| owned_nul_bytes(p))
    }
}
/// Expand `string` (in `file`'s variable context, or the global one when
/// `file` is null) into a fresh buffer the caller owns and must `free`.
///
/// The caller's in-progress variable buffer is set aside for the duration
/// and swapped back in afterwards, on the error path as well.
///
/// # Safety
///
/// `string` must point to a NUL-terminated string, and `file` must be null
/// or point to a live `File` for the duration of the call.
pub unsafe fn allocated_expand_string_for_file(
    ctx: &crate::execctx::ExecContext,
    string: *const ::core::ffi::c_char,
    file: *mut File,
) -> Result<*mut ::core::ffi::c_char, crate::build_result::BuildError> {
    // Set the caller's buffer aside and start a fresh one to expand into.
    let saved = ctx.variable_buffer.take();
    initialize_variable_output(ctx);
    // Held rather than `?`-ed on the spot: the swap has to run on the error
    // path too, or a failed expansion would leave the caller's variable buffer
    // swapped out (the cleanup-paths contract from #561).
    let expanded = expand_string_for_file_c(ctx, string, file);
    claim_expansion(expanded.map(|_| ()), swap_variable_buffer(ctx, saved))
}

/// Hand the buffer a completed variable-buffer swap produced to the caller, or
/// release it when the expansion that filled it was rejected.
///
/// The swap transfers ownership of the buffer out unconditionally, so on the
/// error path nobody would claim it — the free belongs here. Shared by the
/// entry points that swap a buffer in, so none of them grows a branch for the
/// seam (#432 Phase B, #442).
///
/// # Safety
///
/// `produced` must be the (possibly null) buffer just returned by
/// `swap_variable_buffer`; ownership transfers into this function.
pub(crate) unsafe fn claim_expansion(
    outcome: Result<(), crate::build_result::BuildError>,
    produced: *mut ::core::ffi::c_char,
) -> Result<*mut ::core::ffi::c_char, crate::build_result::BuildError> {
    match outcome {
        Ok(()) => Ok(produced),
        Err(e) => {
            free(produced.cast());
            Err(e)
        }
    }
}

/// Copy a NUL-terminated expander result into owned bytes (keeping the
/// terminator) and release the original. A null buffer — the expander produced
/// nothing — reads as the empty string.
///
/// # Safety
///
/// `produced` must be null or a live NUL-terminated `malloc`ed buffer;
/// ownership transfers into this function.
unsafe fn owned_nul_bytes(produced: *mut ::core::ffi::c_char) -> Vec<u8> {
    if produced.is_null() {
        return vec![0];
    }
    let bytes = ::core::ffi::CStr::from_ptr(produced)
        .to_bytes_with_nul()
        .to_vec();
    free(produced.cast());
    bytes
}
/// Walk the variable-set chain outward from `set`, concatenating every
/// `+=`-style definition of `name` (outermost first) into the variable buffer,
/// and return the output cursor just past what was written.
///
/// `local` is true while `set` is still the requesting target's own scope;
/// private definitions are only visible there.
///
/// # Safety
///
/// Every `next` link reachable from `set` must be null or point to a live
/// variable-set list whose `set` is a live variable set, and every definition
/// of `name` found along the way must hold a NUL-terminated `value`.
unsafe fn variable_append(
    ctx: &crate::execctx::ExecContext,
    name: &[u8],
    set: Option<&variable_set_list>,
    local: bool,
) -> Result<*mut ::core::ffi::c_char, crate::build_result::BuildError> {
    let Some(set) = set else {
        return Ok(initialize_variable_output(ctx));
    };
    // If this set is local and the next is not a parent, the next is local.
    let nextlocal = local && set.next_is_parent == 0;
    // A private definition is invisible from any scope but its own.
    let own = lookup_variable_in_set(ctx, name.as_ptr().cast(), name.len(), set.set)?
        .as_ref()
        .filter(|v| local || v.private_var() == 0);

    // With no definition here, or an appending one, the value stacks on
    // whatever the outer sets produce.
    let mut buf = if own.is_none_or(|v| v.append() != 0) {
        variable_append(ctx, name, set.next.as_ref(), nextlocal)?
    } else {
        initialize_variable_output(ctx)
    };
    let Some(v) = own else {
        return Ok(buf);
    };
    if buf > ctx.variable_buffer.ptr() {
        buf = variable_buffer_output(ctx, buf, c" ".as_ptr(), 1);
    }
    let value = ::core::ffi::CStr::from_ptr(v.value);
    if v.recursive() == 0 {
        return Ok(variable_buffer_output(
            ctx,
            buf,
            value.as_ptr(),
            value.count_bytes(),
        ));
    }
    // A malformed reference inside an appended definition — say
    // `FOO += $(word 1)` — now travels out through the recursion and through
    // `allocated_variable_append` instead of ending the process (#442).
    buf = expand_string_buf(ctx, buf, value.as_ptr(), value.count_bytes())?;
    // Leave the cursor on the expansion's terminating NUL.
    let mut end = buf.addr() - ctx.variable_buffer.ptr().addr();
    while ctx.variable_buffer.byte_at(end) != 0 {
        end += 1;
    }
    Ok(ctx.variable_buffer.ptr().wrapping_add(end))
}
/// # Safety
///
/// C-style API operating on raw pointers inherited from the c2rust
/// translation; all pointer arguments must be valid for the call.
pub unsafe fn allocated_variable_append(
    ctx: &crate::execctx::ExecContext,
    v: *const variable,
) -> Result<*mut ::core::ffi::c_char, crate::build_result::BuildError> {
    let saved = ctx.variable_buffer.take();
    initialize_variable_output(ctx);
    // Held rather than `?`-ed on the spot: the swap has to run on the error
    // path too, or a failed append would leave the caller's variable buffer
    // swapped out (the cleanup-paths contract from #561).
    let name = ::core::ffi::CStr::from_ptr((*v).name).to_bytes();
    let appended = variable_append(
        ctx,
        name,
        ctx.variable_globals
            .current_variable_set_list
            .get()
            .as_ref(),
        true,
    );
    // On error the partial expansion handed out by the swap is owned by
    // nobody, so `claim_expansion` releases it rather than leaking it.
    claim_expansion(appended.map(|_| ()), swap_variable_buffer(ctx, saved))
}

#[cfg(test)]
mod variable_append_unsafe_oracle {
    use {
        super::{
            VARIABLE_BUFFER_TEST_LOCK, expand_string_buf, initialize_variable_output,
            install_variable_buffer, lookup_variable_in_set, strlen,
            swap_variable_buffer_unsafe_oracle as swap_variable_buffer, variable_buffer_output,
        },
        crate::{
            ffi_types::size_t,
            variable::{
                create_new_variable_set, define_variable_in_set, o_file, variable,
                variable_set_list,
            },
        },
        std::ffi::{CStr, CString},
    };

    /// Original c2rust pointer-based implementation, preserved verbatim as a
    /// differential-test oracle for the reference-based
    /// [`super::variable_append`].
    unsafe fn variable_append(
        ctx: &crate::execctx::ExecContext,
        name: *const ::core::ffi::c_char,
        length: size_t,
        set: *const variable_set_list,
        local: i32,
    ) -> Result<*mut ::core::ffi::c_char, crate::build_result::BuildError> {
        if set.is_null() {
            return Ok(initialize_variable_output(ctx));
        }
        let nextlocal = (local != 0 && (*set).next_is_parent == 0) as i32;
        let v: *const variable = lookup_variable_in_set(ctx, name, length, (*set).set)?;
        if v.is_null() || (local == 0 && (*v).private_var() != 0) {
            return variable_append(ctx, name, length, (*set).next, nextlocal);
        }

        // An appending definition stacks on whatever the outer sets produce.
        let mut buf = if (*v).append() != 0 {
            variable_append(ctx, name, length, (*set).next, nextlocal)?
        } else {
            initialize_variable_output(ctx)
        };
        if buf > ctx.variable_buffer.ptr() {
            buf = variable_buffer_output(ctx, buf, c" ".as_ptr(), 1);
        }
        if (*v).recursive() == 0 {
            return Ok(variable_buffer_output(
                ctx,
                buf,
                (*v).value,
                strlen((*v).value),
            ));
        }
        buf = expand_string_buf(ctx, buf, (*v).value, strlen((*v).value))?;
        Ok(buf.add(strlen(buf) as usize))
    }

    /// Run one append walk inside a fresh variable buffer and return the
    /// finished value together with where the returned cursor landed, or
    /// `None` if the walk was refused.
    unsafe fn collect(
        ctx: &crate::execctx::ExecContext,
        walk: impl FnOnce() -> Result<*mut ::core::ffi::c_char, crate::build_result::BuildError>,
    ) -> Option<(Vec<u8>, usize)> {
        let mut obuf: *mut ::core::ffi::c_char = ::core::ptr::null_mut();
        let mut olen: size_t = 0;
        install_variable_buffer(ctx, &raw mut obuf, &raw mut olen);
        let outcome = walk().map(|end| end.addr() - ctx.variable_buffer.ptr().addr());
        let p = swap_variable_buffer(ctx, obuf, olen);
        let out = outcome
            .ok()
            .map(|cursor| (CStr::from_ptr(p).to_bytes().to_vec(), cursor));
        libc::free(p.cast());
        out
    }

    #[test]
    fn safe_variable_append_matches_oracle() {
        let _g = VARIABLE_BUFFER_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        crate::entry::initialize_stopchar_map();
        let ctx = crate::execctx::ExecContext::default();
        // SAFETY: single-threaded under the shared variable-buffer lock; every
        // set list is built by `create_new_variable_set` and lives in `ctx`'s
        // scope chain for the rest of the test, and every string is a
        // NUL-terminated `CString`.
        unsafe {
            crate::function::hash_init_function_table(&ctx);
            crate::variable::init_hash_global_variable_set(&ctx);
            let global = ctx.variable_globals.current_variable_set_list.get();
            let local = create_new_variable_set(&ctx);

            let define = |set: *mut variable_set_list,
                          name: &str,
                          value: &str,
                          recursive: bool,
                          append: bool,
                          private: bool| {
                let cname = CString::new(name).unwrap();
                let cvalue = CString::new(value).unwrap();
                let v = define_variable_in_set(
                    &ctx,
                    cname.as_ptr(),
                    cname.as_bytes().len(),
                    cvalue.as_ptr(),
                    o_file,
                    i32::from(recursive),
                    (*set).set,
                    ::core::ptr::null::<crate::floc::Floc>(),
                ).expect("well-formed name");
                (*v).set_append(u32::from(append));
                (*v).set_private_var(u32::from(private));
            };
            define(global, "B", "bee", true, false, false);
            define(global, "STACK", "base", false, false, false);
            define(local, "STACK", "$(B) more", true, true, false);
            define(global, "PRIV", "hidden", false, false, true);
            define(local, "PRIV", "seen", false, true, false);
            define(local, "LOCALPRIV", "mine", false, true, true);
            define(global, "RESET", "outer", false, false, false);
            define(local, "RESET", "inner $(B)", true, false, false);
            define(global, "ONLYOUTER", "x $(B)", true, true, false);
            define(local, "EMPTY", "", false, true, false);
            define(local, "BAD", "$(word 1)", true, true, false);

            for name in [
                "STACK",
                "PRIV",
                "LOCALPRIV",
                "RESET",
                "ONLYOUTER",
                "EMPTY",
                "MISSING",
                "BAD",
            ] {
                for (set, local_flag) in [(local, true), (local, false), (global, true)] {
                    let cname = CString::new(name).unwrap();
                    let safe = collect(&ctx, || {
                        super::variable_append(&ctx, cname.as_bytes(), set.as_ref(), local_flag)
                    });
                    let oracle = collect(&ctx, || {
                        variable_append(
                            &ctx,
                            cname.as_ptr(),
                            cname.as_bytes().len(),
                            set,
                            i32::from(local_flag),
                        )
                    });
                    assert_eq!(safe, oracle, "{name} (local = {local_flag})");
                }
            }
            let stack = CString::new("STACK").unwrap();
            assert_eq!(
                collect(&ctx, || {
                    super::variable_append(&ctx, stack.as_bytes(), local.as_ref(), true)
                }).map(|(v, _)| v),
                Some(b"base bee more".to_vec())
            );
        }
    }
}

#[cfg(test)]
mod percent_prefixed_unsafe_oracle {
    /// Original c2rust pointer-based implementation, preserved verbatim as a
    /// differential-test oracle for the safe [`super::percent_prefixed`].
    unsafe fn percent_prefixed(
        beg: *const ::core::ffi::c_char,
        end: *const ::core::ffi::c_char,
    ) -> Vec<u8> {
        let len = end.offset_from(beg) as usize;
        let mut buf = Vec::with_capacity(len + 2);
        buf.push(b'%');
        buf.extend_from_slice(::core::slice::from_raw_parts(beg as *const u8, len));
        buf.push(0);
        buf
    }

    #[test]
    fn matches_oracle() {
        let cases: &[&[u8]] = &[
            b"",
            b"a",
            b"foo",
            b"foo.o",
            b"a=b",
            b"with space",
            b"%already",
            b"\x00trailing-nul-mid", // arbitrary embedded byte
            b"\xff\x80\x01",
        ];
        for &s in cases {
            let safe = super::percent_prefixed(s);
            // Build the same [beg, end) span the C bridge sees.
            let beg = s.as_ptr() as *const ::core::ffi::c_char;
            let end = unsafe { beg.add(s.len()) };
            let oracle = unsafe { percent_prefixed(beg, end) };
            assert_eq!(safe, oracle, "mismatch for input {s:?}");
        }
    }
}

#[cfg(test)]
mod variable_buffer_output_unsafe_oracle {
    use super::{VARIABLE_BUFFER_TEST_LOCK, initialize_variable_output, size_t};
    use libc::memcpy;

    /// Original c2rust implementation, preserved verbatim (apart from the
    /// zone constant's type) as a differential-test oracle for the safe
    /// [`super::variable_buffer_output`].
    unsafe fn variable_buffer_output_unsafe_oracle(
        ctx: &crate::execctx::ExecContext,
        mut ptr: *mut ::core::ffi::c_char,
        string: *const ::core::ffi::c_char,
        length: size_t,
    ) -> *mut ::core::ffi::c_char {
        let base = ctx.variable_buffer.ptr();
        let cur_len = ctx.variable_buffer.length();
        assert!(ptr >= base, "output cursor before the buffer");
        assert!(
            ptr < unsafe { base.add(cur_len) },
            "output cursor past the buffer"
        );
        let offset = unsafe { ptr.offset_from(base) as size_t };
        let newlen = length + offset;

        if newlen + super::VARIABLE_BUFFER_ZONE + 1 > cur_len {
            ctx.variable_buffer.ensure_len(newlen + 100);
            ptr = unsafe { ctx.variable_buffer.ptr().add(offset) };
        }
        unsafe {
            memcpy(
                ptr as *mut ::core::ffi::c_void,
                string as *const ::core::ffi::c_void,
                length,
            );
            ptr = ptr.add(length);
            *ptr = 0;
        }
        ptr
    }

    type Appender = unsafe fn(
        &crate::execctx::ExecContext,
        *mut ::core::ffi::c_char,
        *const ::core::ffi::c_char,
        size_t,
    ) -> *mut ::core::ffi::c_char;

    /// Append every chunk in turn; return the final buffer bytes up to and
    /// including the NUL at the cursor, plus each intermediate cursor offset.
    fn drive(f: Appender, chunks: &[&[u8]]) -> (Vec<u8>, Vec<usize>, usize) {
        let ctx = crate::execctx::ExecContext::default();
        let mut o = initialize_variable_output(&ctx);
        let mut offsets = Vec::new();
        for c in chunks {
            o = unsafe { f(&ctx, o, c.as_ptr().cast(), c.len()) };
            offsets.push(o.addr() - ctx.variable_buffer.ptr().addr());
        }
        let end = *offsets.last().unwrap_or(&0);
        let bytes = (0..=end)
            .map(|i| ctx.variable_buffer.byte_at(i).to_ne_bytes()[0])
            .collect();
        (bytes, offsets, ctx.variable_buffer.length())
    }

    #[test]
    fn matches_oracle() {
        let _g = VARIABLE_BUFFER_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let big = vec![b'x'; 500];
        let exact = vec![b'y'; 194];
        let cases: &[&[&[u8]]] = &[
            &[b""],
            &[b"hi"],
            &[b"foo", b" ", b"bar", b""],
            &[b"a\0b", b"\xff\x80"],
            &[&big],
            &[&exact, b"z"],
            &[b"pre", &big, b"post", &big],
        ];
        for chunks in cases {
            let safe = drive(super::variable_buffer_output, chunks);
            let oracle = drive(variable_buffer_output_unsafe_oracle, chunks);
            assert_eq!(safe, oracle, "mismatch for chunks {chunks:?}");
        }
    }

    /// The safe slice entry point produces the same buffer as the oracle.
    #[test]
    fn slice_append_matches_oracle() {
        let _g = VARIABLE_BUFFER_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let big = vec![b'q'; 300];
        let chunks: &[&[u8]] = &[b"one", b"", &big, b"\x00\xfe", b"tail"];
        let ctx = crate::execctx::ExecContext::default();
        let mut o = initialize_variable_output(&ctx);
        let mut offsets = Vec::new();
        for c in chunks {
            o = super::variable_buffer_append(&ctx, o, c);
            offsets.push(o.addr() - ctx.variable_buffer.ptr().addr());
        }
        let end = *offsets.last().unwrap_or(&0);
        let bytes: Vec<u8> = (0..=end)
            .map(|i| ctx.variable_buffer.byte_at(i).to_ne_bytes()[0])
            .collect();
        let safe = (bytes, offsets, ctx.variable_buffer.length());
        assert_eq!(safe, drive(variable_buffer_output_unsafe_oracle, chunks));
    }

    /// A cursor outside the buffer is rejected rather than written through.
    #[test]
    #[should_panic(expected = "output cursor before the buffer")]
    fn slice_append_rejects_foreign_cursor() {
        let ctx = crate::execctx::ExecContext::default();
        initialize_variable_output(&ctx);
        super::variable_buffer_append(&ctx, ::core::ptr::null_mut(), b"x");
    }
}

#[cfg(test)]
mod no_recursive_expand_msg_tests {
    use super::no_recursive_expand_msg;

    /// Named and unnamed (built-in/env) variables format like the C
    /// printf did, including the glibc "(null)" for a NULL file name.
    #[test]
    fn formats_with_and_without_file_name() {
        assert_eq!(
            no_recursive_expand_msg(Some(c"Makefile"), 12, b"FOO"),
            b"Makefile:12: not recursively expanding FOO to export to shell function\n".to_vec()
        );
        assert_eq!(
            no_recursive_expand_msg(None, 0, b"PATH"),
            b"(null):0: not recursively expanding PATH to export to shell function\n".to_vec()
        );
    }
}

#[cfg(test)]
mod expander_rejection_tests {
    //! Since #442 `expand_string_buf` returns `Result`, so a malformed variable
    //! reference hands a `BuildError` back instead of ending the process. That
    //! makes the `unterminated variable reference` arm reachable from a unit
    //! test for the first time — reaching it used to abort the test binary,
    //! which is why it sat at 0% coverage.
    //!
    //! Each rejection is asserted next to a well-formed input, so the success
    //! path stays pinned alongside it.

    use {
        super::{SIZE_MAX, VARIABLE_BUFFER_TEST_LOCK, expand_string_buf, initialize_variable_output},
        crate::{build_result::BuildError, entry::initialize_stopchar_map},
        std::ffi::CString,
    };

    /// Expand `input` in a fresh context and return the expanded bytes, or the
    /// `BuildError` the expander rejected it with.
    unsafe fn expand(input: &str) -> Result<Vec<u8>, BuildError> {
        let _g = VARIABLE_BUFFER_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        initialize_stopchar_map();
        // `$(word …)` and friends are looked up in the builtin table, and
        // `$(FOO)` in the variable sets; both are hash tables that must be
        // constructed before the expander walks a `$(` reference.
        let ctx = crate::execctx::ExecContext::default();
        crate::function::hash_init_function_table(&ctx);
        crate::variable::init_hash_global_variable_set(&ctx);
        let src = CString::new(input).unwrap();
        initialize_variable_output(&ctx);
        let end = expand_string_buf(
            &ctx,
            ::core::ptr::null_mut::<::core::ffi::c_char>(),
            src.as_ptr(),
            SIZE_MAX,
        )?;
        assert!(!end.is_null(), "expansion returned a null cursor");
        Ok(::std::ffi::CStr::from_ptr(end).to_bytes().to_vec())
    }

    /// A reference opened with `$(` or `${` and never closed is a fatal error.
    /// Before #442 this line exited the process from inside the expander.
    #[test]
    fn rejects_unterminated_variable_reference() {
        // SAFETY: single-threaded under the shared variable-buffer lock; the
        // inputs are NUL-terminated `CString`s.
        unsafe {
            for bad in ["$(FOO", "${FOO", "text $(unclosed"] {
                assert!(
                    matches!(expand(bad), Err(BuildError::Failure)),
                    "expected {bad:?} to be rejected, not expanded"
                );
            }
        }
    }

    /// The matching well-formed references still expand. An undefined variable
    /// is empty, not an error — only the *syntax* above is fatal.
    #[test]
    fn expands_terminated_variable_reference() {
        // SAFETY: as above.
        unsafe {
            assert_eq!(expand("$(FOO)").expect("well-formed"), b"".to_vec());
            assert_eq!(expand("${FOO}").expect("well-formed"), b"".to_vec());
            assert_eq!(
                expand("text $(FOO) tail").expect("well-formed"),
                b"text  tail".to_vec()
            );
        }
    }

    /// A builtin's own rejection now travels out through the dispatch ABI
    /// (#570) and then through `expand_string_buf` (this change), rather than
    /// stopping at the bridge that used to sit between them.
    #[test]
    fn propagates_builtin_rejection_through_the_expander() {
        // SAFETY: as above.
        unsafe {
            assert!(
                matches!(expand("$(word 0,a b c)"), Err(BuildError::Failure)),
                "a bad $(word ...) index must reach the caller as a value"
            );
            assert_eq!(
                expand("$(word 2,a b c)").expect("valid index"),
                b"b".to_vec()
            );
        }
    }

    /// `$(let …)` binds its names to the words of the list, then expands its
    /// body in that scope. It is exercised here because it is one of the
    /// builtins whose body now carries the expander's `Result` out through
    /// `?` — the branch count went up, so the success path is pinned.
    #[test]
    fn expands_let_bindings() {
        // SAFETY: as above.
        unsafe {
            // Each name takes one word; the last name absorbs the remainder.
            assert_eq!(
                expand("$(let a b,1 2 3,$(a)-$(b))").expect("well-formed let"),
                b"1-2 3".to_vec()
            );
            // Fewer words than names leaves the surplus names empty.
            assert_eq!(
                expand("$(let a b,1,[$(a)][$(b)])").expect("well-formed let"),
                b"[1][]".to_vec()
            );
            // The bindings are scoped to the body and do not leak out.
            assert_eq!(
                expand("$(let x,inner,$(x))[$(x)]").expect("well-formed let"),
                b"inner[]".to_vec()
            );
        }
    }

    /// `$(foreach …)` is the other list-binding builtin reached through the
    /// same converted path.
    #[test]
    fn expands_foreach_bindings() {
        // SAFETY: as above.
        unsafe {
            assert_eq!(
                expand("$(foreach v,a b c,<$(v)>)").expect("well-formed foreach"),
                b"<a> <b> <c>".to_vec()
            );
            assert_eq!(
                expand("$(foreach v,,<$(v)>)").expect("empty list"),
                b"".to_vec()
            );
        }
    }

    /// Literal text and `$$` escapes are untouched by the conversion.
    #[test]
    fn expands_literal_text_unchanged() {
        // SAFETY: as above.
        unsafe {
            assert_eq!(
                expand("plain text").expect("literal"),
                b"plain text".to_vec()
            );
            assert_eq!(expand("a$$b").expect("escape"), b"a$b".to_vec());
        }
    }
}

#[cfg(test)]
mod recursive_expansion_tests {
    //! Since #442 `recursively_expand_for_file` returns `Result`, so the
    //! `recursive variable '%s' references itself (eventually)` diagnostic is a
    //! value rather than a `process::exit`. That makes the arm reachable from a
    //! unit test for the first time — reaching it used to abort the test
    //! binary, which is why it sat at 0% coverage.
    //!
    //! Both branches of `expand_string_buf` are covered: the substitution
    //! reference (`$(NAME:a=b)`), which has propagated since #576, and the
    //! plain `$(NAME)` reference, which goes through `expand_variable_output`
    //! and only started propagating when that cone converted.

    use {
        super::{SIZE_MAX, VARIABLE_BUFFER_TEST_LOCK, expand_string_buf, initialize_variable_output},
        crate::{
            build_result::BuildError,
            entry::initialize_stopchar_map,
            variable::{define_variable_in_set, o_file},
        },
        std::ffi::CString,
    };

    /// Define `name` as a recursive variable holding `value`, then expand
    /// `input` in the same context. `appending` marks the definition `+=`,
    /// which routes the lookup through `variable_append` instead of straight
    /// into `allocated_expand_string_for_file`.
    unsafe fn expand_with(
        name: &str,
        value: &str,
        input: &str,
        appending: bool,
    ) -> Result<Vec<u8>, BuildError> {
        let _g = VARIABLE_BUFFER_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        initialize_stopchar_map();
        let ctx = crate::execctx::ExecContext::default();
        crate::function::hash_init_function_table(&ctx);
        crate::variable::init_hash_global_variable_set(&ctx);
        let cname = CString::new(name).unwrap();
        let cvalue = CString::new(value).unwrap();
        let v = define_variable_in_set(
            &ctx,
            cname.as_ptr(),
            name.len() as libc::size_t,
            cvalue.as_ptr(),
            o_file,
            // Recursive: the value is expanded on reference, which is what
            // routes the lookup through `recursively_expand_for_file`.
            1,
            ctx.variable_globals.global_variable_set.as_ptr(),
            ::core::ptr::null::<crate::floc::Floc>(),
        ).expect("test fixture defines a well-formed name");
        if appending {
            (*v).set_append(1);
        }
        let src = CString::new(input).unwrap();
        initialize_variable_output(&ctx);
        let end = expand_string_buf(
            &ctx,
            ::core::ptr::null_mut::<::core::ffi::c_char>(),
            src.as_ptr(),
            SIZE_MAX,
        )?;
        assert!(!end.is_null(), "expansion returned a null cursor");
        Ok(::std::ffi::CStr::from_ptr(end).to_bytes().to_vec())
    }

    /// A recursive variable whose value references itself never terminates, so
    /// the expander refuses it. Before #442 this line ended the process from
    /// inside `recursively_expand_for_file`.
    ///
    /// Both definition flavours are checked. The appending one (`+=`) reaches
    /// the rejection through `variable_append`, which has called
    /// `expand_string_buf` directly since #576. The plain one re-enters through
    /// `allocated_expand_string_for_file`, which #578 flipped.
    #[test]
    fn rejects_self_referencing_recursive_variable() {
        // SAFETY: single-threaded under the shared variable-buffer lock; every
        // string handed across is a NUL-terminated `CString`.
        unsafe {
            for appending in [true, false] {
                assert!(
                    matches!(
                        expand_with("SELF", "$(SELF:x=y)", "$(SELF:x=y)", appending),
                        Err(BuildError::Failure)
                    ),
                    "a self-referencing recursive variable must come back as a value (appending = \
                     {appending})"
                );
            }
        }
    }

    /// The same rejection reached through a plain `$(NAME)` reference rather
    /// than a substitution reference. That route runs through
    /// `expand_variable_output`, which bridged until this slice — so #576 and
    /// #578 could only test the substitution form.
    #[test]
    fn rejects_self_reference_through_a_plain_reference() {
        // SAFETY: as above.
        unsafe {
            for appending in [true, false] {
                assert!(
                    matches!(
                        expand_with("PSELF", "$(PSELF)", "$(PSELF)", appending),
                        Err(BuildError::Failure)
                    ),
                    "a plain self-reference must come back as a value (appending = {appending})"
                );
            }
            // A single-character name takes the `$X` arm of `expand_string_buf`,
            // which reaches `expand_variable_output` by its own path.
            assert!(matches!(
                expand_with("S", "$S", "$S", false),
                Err(BuildError::Failure)
            ));
        }
    }

    /// The same route with a value that terminates still expands, so the
    /// rejection above is about the recursion and not about substitution
    /// references in general. This pins the success path of the arms that now
    /// carry a `Result` back out of `recursively_expand_for_file` — the
    /// appending case through `allocated_variable_append`, and the plain one
    /// through the expander.
    #[test]
    fn expands_substitution_reference_on_a_recursive_variable() {
        // SAFETY: as above.
        unsafe {
            assert_eq!(
                expand_with("SRCS", "a.c b.c", "$(SRCS:.c=.o)", false).expect("well-formed"),
                b"a.o b.o".to_vec()
            );
            assert_eq!(
                expand_with("SRCS", "a.c b.c", "$(SRCS:.c=.o)", true).expect("well-formed"),
                b"a.o b.o".to_vec()
            );
        }
    }
}

#[cfg(test)]
mod expand_variable_buf_tests {
    //! Differential check of the safe `expand_variable_buf` against the
    //! c2rust shape it replaced, preserved verbatim below as the oracle.

    use {
        super::{
            VARIABLE_BUFFER_TEST_LOCK, expand_variable_buf, expand_variable_output,
            initialize_variable_output, size_t,
        },
        crate::{
            build_result::BuildError,
            entry::initialize_stopchar_map,
            execctx::ExecContext,
            variable::{define_variable_in_set, o_file},
        },
        std::ffi::{CStr, CString},
    };

    unsafe fn expand_variable_buf_unsafe_oracle(
        ctx: &crate::execctx::ExecContext,
        mut buf: *mut ::core::ffi::c_char,
        name: *const ::core::ffi::c_char,
        length: size_t,
    ) -> Result<*mut ::core::ffi::c_char, crate::build_result::BuildError> {
        if buf.is_null() {
            buf = initialize_variable_output(ctx);
        }
        let variable_buffer = ctx.variable_buffer.ptr();
        let variable_buffer_length = ctx.variable_buffer.length();
        assert!(buf >= variable_buffer, "output cursor before the buffer");
        assert!(
            buf < variable_buffer.add(variable_buffer_length),
            "output cursor past the buffer"
        );
        let offs = buf.offset_from(variable_buffer) as size_t;
        expand_variable_output(ctx, buf, name, length)
            .map(|_| ctx.variable_buffer.ptr().add(offs as usize))
    }

    fn define(ctx: &ExecContext, name: &str, value: &str, recursive: bool) {
        let cname = CString::new(name).unwrap();
        let cvalue = CString::new(value).unwrap();
        // SAFETY: both strings are live NUL-terminated `CString`s and the
        // global set was initialised by the caller.
        unsafe {
            define_variable_in_set(
                ctx,
                cname.as_ptr(),
                name.len(),
                cvalue.as_ptr(),
                o_file,
                i32::from(recursive),
                ctx.variable_globals.global_variable_set.as_ptr(),
                ::core::ptr::null::<crate::floc::Floc>(),
            )
        }.expect("test fixture defines a well-formed name");
    }

    fn fresh_ctx() -> ExecContext {
        initialize_stopchar_map();
        let ctx = ExecContext::default();
        // SAFETY: a fresh context, initialised once on this thread.
        unsafe {
            crate::function::hash_init_function_table(&ctx);
            crate::variable::init_hash_global_variable_set(&ctx);
        }
        define(&ctx, "SIMPLE", "plain value", false);
        define(&ctx, "INNER", "world", true);
        define(&ctx, "OUTER", "hello $(INNER) $(SIMPLE)", true);
        define(&ctx, "EMPTY", "", false);
        define(&ctx, "LOOP", "$(LOOP)", true);
        // Long enough to force the 200-byte buffer to grow mid-expansion.
        define(&ctx, "LONG", &"x".repeat(1000), false);
        ctx
    }

    fn outcome(r: Result<*mut ::core::ffi::c_char, BuildError>) -> Result<Vec<u8>, BuildError> {
        // SAFETY: a successful expansion returns the NUL-terminated head of
        // the live variable buffer.
        r.map(|p| unsafe { CStr::from_ptr(p) }.to_bytes().to_vec())
    }

    #[test]
    fn matches_unsafe_oracle() {
        let _g = VARIABLE_BUFFER_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        for name in [
            "SIMPLE",
            "OUTER",
            "EMPTY",
            "UNDEFINED",
            "LONG",
            "LOOP",
            "OUTERX",
        ] {
            // The trailing `X` exercises a length shorter than the slice.
            let bytes = name.as_bytes();
            let used = if name == "OUTERX" { &bytes[..5] } else { bytes };
            let ctx = fresh_ctx();
            let safe = outcome(expand_variable_buf(&ctx, used));
            let ctx = fresh_ctx();
            // SAFETY: `used` is a live slice of `used.len()` bytes.
            let oracle = outcome(unsafe {
                expand_variable_buf_unsafe_oracle(
                    &ctx,
                    ::core::ptr::null_mut(),
                    used.as_ptr().cast(),
                    used.len(),
                )
            });
            match (&safe, &oracle) {
                (Ok(a), Ok(b)) => assert_eq!(a, b, "{name}"),
                (Err(BuildError::Failure), Err(BuildError::Failure)) => {}
                _ => panic!("{name}: outcomes diverge"),
            }
        }
        let ctx = fresh_ctx();
        assert_eq!(
            outcome(expand_variable_buf(&ctx, b"OUTER")).expect("well-formed"),
            b"hello world plain value".to_vec()
        );
        assert!(
            matches!(expand_variable_buf(&ctx, b"LOOP"), Err(BuildError::Failure))
        );
    }
}

#[cfg(test)]
mod expander_cleanup_path_tests {
    //! Since #442 the three expander entry points — `expand_argument`,
    //! `expand_string_for_file{,_c}` and `allocated_expand_string_for_file` —
    //! return `Result`, so a malformed reference comes back as a value instead
    //! of ending the process. Each of them swaps a buffer or installs a context
    //! that has to be undone before the error leaves the frame; these tests
    //! drive that error path and then check the frame was left clean.

    use {
        super::{
            VARIABLE_BUFFER_TEST_LOCK, allocated_expand_string_for_file, expand_argument,
            expand_string_for_file, expand_string_for_file_c, install_variable_buffer,
        },
        crate::{build_result::BuildError, ffi_types::size_t, file::File},
        std::ffi::CString,
    };

    /// `$(word 1)` is a well-formed reference to a builtin called with the
    /// wrong number of arguments, so expanding it is refused.
    const BAD: &str = "$(word 1)";

    fn fresh_ctx() -> crate::execctx::ExecContext {
        crate::entry::initialize_stopchar_map();
        let ctx = crate::execctx::ExecContext::default();
        // SAFETY: fresh context; both tables are initialized once per test.
        unsafe {
            crate::function::hash_init_function_table(&ctx);
            crate::variable::init_hash_global_variable_set(&ctx);
        }
        ctx
    }

    /// The allocating entry point installs a fresh variable buffer and swaps it
    /// back out. On the error path the swap still has to run — otherwise the
    /// caller's buffer stays swapped out — and the partial expansion it hands
    /// back is owned by nobody, so it is freed rather than leaked.
    #[test]
    fn allocated_expansion_rejects_and_restores_the_buffer() {
        let _g = VARIABLE_BUFFER_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let ctx = fresh_ctx();
        // SAFETY: NUL-terminated source; null file means the global context.
        unsafe {
            let mut obuf: *mut ::core::ffi::c_char = ::core::ptr::null_mut();
            let mut olen: size_t = 0;
            install_variable_buffer(&ctx, &raw mut obuf, &raw mut olen);
            let outer = ctx.variable_buffer.ptr();

            let bad = CString::new(BAD).unwrap();
            let outcome = allocated_expand_string_for_file(
                &ctx,
                bad.as_ptr(),
                ::core::ptr::null_mut::<File>(),
            );

            assert!(matches!(outcome, Err(BuildError::Failure)));
            assert_eq!(
                ctx.variable_buffer.ptr(),
                outer,
                "the caller's variable buffer must be swapped back in"
            );

            // The same call on a well-formed source still yields the expansion.
            let good = CString::new("plain").unwrap();
            let p = allocated_expand_string_for_file(
                &ctx,
                good.as_ptr(),
                ::core::ptr::null_mut::<File>(),
            ).expect("well-formed");
            assert_eq!(::std::ffi::CStr::from_ptr(p).to_bytes(), b"plain");
            libc::free(p as *mut ::core::ffi::c_void);
        }
    }

    /// The pre-cleanup body of `allocated_expand_string_for_file`, kept
    /// verbatim as a differential oracle for the out-param-free rewrite.
    unsafe fn allocated_expand_string_for_file_unsafe_oracle(
        ctx: &crate::execctx::ExecContext,
        string: *const ::core::ffi::c_char,
        file: *mut File,
    ) -> Result<*mut ::core::ffi::c_char, crate::build_result::BuildError> {
        let mut obuf: *mut ::core::ffi::c_char = ::core::ptr::null_mut::<::core::ffi::c_char>();
        let mut olen: size_t = 0;
        install_variable_buffer(ctx, &raw mut obuf, &raw mut olen);
        let expanded = super::expand_string_for_file_c(ctx, string, file);
        super::claim_expansion(
            expanded.map(|_| ()),
            super::swap_variable_buffer_unsafe_oracle(ctx, obuf, olen),
        )
    }

    /// The rewrite and the oracle agree on output, on rejection, and on
    /// leaving the caller's buffer (pointer and length) in place.
    #[test]
    fn allocated_expansion_matches_unsafe_oracle() {
        let _g = VARIABLE_BUFFER_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let ctx = fresh_ctx();
        let inputs = [
            "",
            "plain",
            "$(subst a,b,banana) x",
            "$(word 1)",
            "a$$b",
            "$(foo",
        ];
        // SAFETY: NUL-terminated sources; null file means the global context;
        // each returned buffer is freed exactly once.
        unsafe {
            let mut obuf: *mut ::core::ffi::c_char = ::core::ptr::null_mut();
            let mut olen: size_t = 0;
            install_variable_buffer(&ctx, &raw mut obuf, &raw mut olen);
            let outer = (ctx.variable_buffer.ptr(), ctx.variable_buffer.length());
            for src in inputs {
                let c = CString::new(src).unwrap();
                let run = |f: unsafe fn(
                    &crate::execctx::ExecContext,
                    *const ::core::ffi::c_char,
                    *mut File,
                ) -> Result<*mut ::core::ffi::c_char, BuildError>| {
                    let r = f(&ctx, c.as_ptr(), ::core::ptr::null_mut()).map(|p| {
                        let bytes = ::std::ffi::CStr::from_ptr(p).to_bytes().to_vec();
                        libc::free(p.cast());
                        bytes
                    });
                    let after = (ctx.variable_buffer.ptr(), ctx.variable_buffer.length());
                    (r.map_err(|e| format!("{e:?}")), after)
                };
                let new = run(allocated_expand_string_for_file);
                let old = run(allocated_expand_string_for_file_unsafe_oracle);
                assert_eq!(new, old, "divergence on {src:?}");
                assert_eq!(new.1, outer, "caller buffer not restored for {src:?}");
            }
        }
    }

    /// `allocated_variable_append` swaps a buffer in the same way: a rejected
    /// appending definition must still swap the caller's buffer back, and a
    /// well-formed one yields the concatenated value.
    #[test]
    fn allocated_append_rejects_and_restores_the_buffer() {
        let _g = VARIABLE_BUFFER_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let ctx = fresh_ctx();
        // SAFETY: NUL-terminated name/value; the variable lives in the global
        // set owned by `ctx` for the rest of the test.
        unsafe {
            let mut obuf: *mut ::core::ffi::c_char = ::core::ptr::null_mut();
            let mut olen: size_t = 0;
            install_variable_buffer(&ctx, &raw mut obuf, &raw mut olen);
            let outer = ctx.variable_buffer.ptr();

            let define = |name: &str, value: &str| {
                let cname = CString::new(name).unwrap();
                let cvalue = CString::new(value).unwrap();
                let v = crate::variable::define_variable_in_set(
                    &ctx,
                    cname.as_ptr(),
                    cname.as_bytes().len(),
                    cvalue.as_ptr(),
                    crate::variable::o_file,
                    1,
                    ctx.variable_globals.global_variable_set.as_ptr(),
                    ::core::ptr::null::<crate::floc::Floc>(),
                ).expect("well-formed name");
                (*v).set_append(1);
                v
            };

            let bad = define("APPBAD", BAD);
            assert!(matches!(
                super::allocated_variable_append(&ctx, bad),
                Err(BuildError::Failure)
            ));
            assert_eq!(
                ctx.variable_buffer.ptr(),
                outer,
                "the caller's variable buffer must be swapped back in"
            );

            let good = define("APPGOOD", "plain");
            let p = super::allocated_variable_append(&ctx, good).expect("well-formed");
            assert_eq!(::std::ffi::CStr::from_ptr(p).to_bytes(), b"plain");
            libc::free(p.cast::<::core::ffi::c_void>());
        }
    }

    /// `expand_string_for_file_c` with a null file takes the no-context arm,
    /// which now returns the expander's verdict directly.
    #[test]
    fn raw_expansion_without_a_file_context_rejects() {
        let _g = VARIABLE_BUFFER_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let ctx = fresh_ctx();
        // SAFETY: NUL-terminated source; null file selects the global context.
        unsafe {
            super::initialize_variable_output(&ctx);
            let bad = CString::new(BAD).unwrap();
            assert!(matches!(
                expand_string_for_file_c(&ctx, bad.as_ptr(), ::core::ptr::null_mut::<File>()),
                Err(BuildError::Failure)
            ));
        }
    }

    /// `expand_argument` has two routes: a null/empty `end` delegates straight
    /// to the allocating entry point, a non-null `end` copies the `[str, end)`
    /// slice first. Both must surface the rejection, and the degenerate
    /// `str == end` case still yields an empty string.
    #[test]
    fn expand_argument_rejects_on_both_routes() {
        let _g = VARIABLE_BUFFER_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let ctx = fresh_ctx();
        // SAFETY: `bad` is NUL-terminated and the end pointer indexes it.
        unsafe {
            let bad = CString::new(BAD).unwrap();
            let beg = bad.as_ptr();

            assert!(matches!(
                expand_argument(&ctx, beg, ::core::ptr::null()),
                Err(BuildError::Failure)
            ));
            assert!(matches!(
                expand_argument(&ctx, beg, beg.add(BAD.len())),
                Err(BuildError::Failure)
            ));

            let empty = expand_argument(&ctx, beg, beg).expect("str == end is the empty string");
            assert_eq!(::std::ffi::CStr::from_ptr(empty).to_bytes(), b"");
            libc::free(empty as *mut ::core::ffi::c_void);
        }
    }

    /// The pre-cleanup `expand_argument`, kept verbatim as a differential
    /// oracle for the restructured version.
    unsafe fn expand_argument_unsafe_oracle(
        ctx: &crate::execctx::ExecContext,
        str: *const ::core::ffi::c_char,
        end: *const ::core::ffi::c_char,
    ) -> Result<*mut ::core::ffi::c_char, crate::build_result::BuildError> {
        use super::{file, xstrdup};
        if str == end {
            return Ok(xstrdup(c"".as_ptr()));
        }
        if end.is_null() || *end.as_ref().unwrap() == 0 {
            return allocated_expand_string_for_file(ctx, str, ::core::ptr::null_mut::<file>());
        }
        let len = end.offset_from(str) as usize;
        let mut tmp_buf = ::core::slice::from_raw_parts(str as *const u8, len).to_vec();
        tmp_buf.push(0);
        allocated_expand_string_for_file(
            ctx,
            tmp_buf.as_ptr() as *const ::core::ffi::c_char,
            ::core::ptr::null_mut::<file>(),
        )
    }

    /// Drive every route of `expand_argument` — `str == end`, null `end`,
    /// `end` on the NUL, and a proper sub-span — through both the cleaned-up
    /// function and the oracle, and require identical expansions.
    #[test]
    fn expand_argument_matches_unsafe_oracle() {
        let _g = VARIABLE_BUFFER_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let ctx = fresh_ctx();
        let take = |r: Result<*mut ::core::ffi::c_char, BuildError>| -> Vec<u8> {
            let p = r.expect("well-formed source");
            // SAFETY: `p` is a fresh NUL-terminated malloc'd buffer we own.
            unsafe {
                let out = ::std::ffi::CStr::from_ptr(p).to_bytes().to_vec();
                libc::free(p.cast::<::core::ffi::c_void>());
                out
            }
        };
        let src = CString::new("$(subst a,b,banana) tail").unwrap();
        let beg = src.as_ptr();
        let total = src.as_bytes().len();
        for (start, stop) in [
            (0, None),
            (0, Some(total)),
            (0, Some(19)),
            (3, Some(10)),
            (5, Some(5)),
            (20, Some(24)),
        ] {
            // SAFETY: `start`/`stop` index within `src` (including its NUL).
            let (s, e) = unsafe {
                (
                    beg.add(start),
                    stop.map_or(::core::ptr::null(), |n| beg.add(n)),
                )
            };
            // SAFETY: `s` is NUL-terminated and `e` is null or points into it.
            let (got, want) = unsafe {
                (
                    expand_argument(&ctx, s, e),
                    expand_argument_unsafe_oracle(&ctx, s, e),
                )
            };
            assert_eq!(take(got), take(want), "span {start}..{stop:?}");
        }
    }

    /// Expand `src` in a fresh global context and return the bytes.
    unsafe fn expand(ctx: &crate::execctx::ExecContext, src: &str) -> Vec<u8> {
        let c = CString::new(src).unwrap();
        let p = allocated_expand_string_for_file(ctx, c.as_ptr(), ::core::ptr::null_mut::<File>())
            .unwrap_or_else(|_| panic!("`{src}` should expand"));
        let out = ::std::ffi::CStr::from_ptr(p).to_bytes().to_vec();
        libc::free(p as *mut ::core::ffi::c_void);
        out
    }

    /// The builtins that expand their own arguments — `$(foreach)`, `$(let)`,
    /// `$(intcmp)`, `$(if)`, `$(or)`, `$(and)` — each grew a `?` on that
    /// expansion in this slice. Pin their success paths so the rejection
    /// plumbing below is a change in the failure behaviour only.
    #[test]
    fn argument_expanding_builtins_still_expand() {
        let _g = VARIABLE_BUFFER_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let ctx = fresh_ctx();
        // SAFETY: every source is a NUL-terminated `CString` in a fresh context.
        unsafe {
            assert_eq!(expand(&ctx, "$(foreach v,a b,[$(v)])"), b"[a] [b]".to_vec());
            assert_eq!(expand(&ctx, "$(let x,7,<$(x)>)"), b"<7>".to_vec());
            assert_eq!(expand(&ctx, "$(intcmp 1,2,lt,eq,gt)"), b"lt".to_vec());
            assert_eq!(expand(&ctx, "$(intcmp 2,2,lt,eq,gt)"), b"eq".to_vec());
            assert_eq!(expand(&ctx, "$(if ,then,else)"), b"else".to_vec());
            assert_eq!(expand(&ctx, "$(if x,then,else)"), b"then".to_vec());
            assert_eq!(expand(&ctx, "$(or ,,last)"), b"last".to_vec());
            assert_eq!(expand(&ctx, "$(and x,y)"), b"y".to_vec());
            assert_eq!(expand(&ctx, "$(and x,,y)"), b"".to_vec());
        }
    }

    /// ...and each of them now surfaces a rejection from inside an argument
    /// instead of ending the process there.
    #[test]
    fn argument_expanding_builtins_propagate_rejections() {
        let _g = VARIABLE_BUFFER_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let ctx = fresh_ctx();
        // SAFETY: as above.
        unsafe {
            for src in [
                "$(foreach $(word 1),a,x)",
                "$(let $(word 1),a,x)",
                "$(intcmp $(word 1),2,lt,eq,gt)",
                "$(if $(word 1),then)",
                "$(or $(word 1))",
                "$(and $(word 1))",
            ] {
                let c = CString::new(src).unwrap();
                assert!(
                    matches!(
                        allocated_expand_string_for_file(
                            &ctx,
                            c.as_ptr(),
                            ::core::ptr::null_mut::<File>()
                        ),
                        Err(BuildError::Failure)
                    ),
                    "`{src}` must come back as a value"
                );
            }
        }
    }

    /// The `FileId` form installs the target's scope and a fresh buffer. Both
    /// have to be undone on the error path, so a second expansion in the same
    /// context still behaves.
    #[test]
    fn file_scoped_expansion_rejects_and_stays_usable() {
        let _g = VARIABLE_BUFFER_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let ctx = fresh_ctx();
        let f = crate::file::enter_file(&ctx, b"expander_reject_probe");
        let before = ctx.variable_globals.current_variable_set_list.get();

        let mut bad = BAD.as_bytes().to_vec();
        bad.push(0);
        assert!(matches!(
            expand_string_for_file(&ctx, &bad, f),
            Err(BuildError::Failure)
        ));
        assert_eq!(
            ctx.variable_globals.current_variable_set_list.get(),
            before,
            "the file's scope must be restored on the error path too"
        );

        assert_eq!(
            expand_string_for_file(&ctx, b"plain\0", f).expect("well-formed"),
            b"plain\0".to_vec()
        );
    }

    /// The pre-cleanup body of `expand_string_for_file`, kept verbatim as a
    /// differential oracle for the version that delegates the buffer swap to
    /// `allocated_expand_string_for_file`.
    fn expand_string_for_file_unsafe_oracle(
        ctx: &crate::execctx::ExecContext,
        string: &[u8],
        file: crate::file::FileId,
    ) -> Result<Vec<u8>, BuildError> {
        use super::{
            Floc, SIZE_MAX, claim_expansion, expand_string_buf, owned_nul_bytes,
            swap_variable_buffer_unsafe_oracle as swap_variable_buffer, variable_set_list,
        };
        // SAFETY: as in the pre-cleanup original.
        unsafe {
            let mut savev: *mut variable_set_list = ::core::ptr::null_mut::<variable_set_list>();
            let mut savef: *const Floc = ::core::ptr::null::<Floc>();
            crate::variable::install_file_context_id(ctx, file, &raw mut savev, &raw mut savef)?;
            let cur = ctx.variable_globals.current_variable_set_list.get();
            let mut obuf: *mut ::core::ffi::c_char = ::core::ptr::null_mut::<::core::ffi::c_char>();
            let mut olen: size_t = 0;
            install_variable_buffer(ctx, &raw mut obuf, &raw mut olen);
            let expanded = expand_string_buf(
                ctx,
                ::core::ptr::null_mut::<::core::ffi::c_char>(),
                string.as_ptr() as *const ::core::ffi::c_char,
                SIZE_MAX,
            );
            let result = swap_variable_buffer(ctx, obuf, olen);
            crate::variable::restore_file_context_id(ctx, cur, savev, savef);
            claim_expansion(expanded.map(|_| ()), result).map(|p| owned_nul_bytes(p))
        }
    }

    /// The rewrite and the preserved original agree on output, on rejection,
    /// and on leaving both the file scope and the caller's variable buffer as
    /// they found them.
    #[test]
    fn file_scoped_expansion_matches_unsafe_oracle() {
        let _g = VARIABLE_BUFFER_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let ctx = fresh_ctx();
        let f = crate::file::enter_file(&ctx, b"expander_oracle_probe");
        // SAFETY: NUL-terminated sources; fresh context.
        unsafe {
            let name = CString::new("ORACLE_VAR").unwrap();
            let value = CString::new("value $@").unwrap();
            crate::variable::define_variable_in_set(
                &ctx,
                name.as_ptr(),
                name.as_bytes().len(),
                value.as_ptr(),
                crate::variable::o_file,
                1,
                (*ctx.variable_globals.current_variable_set_list.get()).set,
                ::core::ptr::null(),
            ).expect("define ORACLE_VAR");
        }
        let mut obuf: *mut ::core::ffi::c_char = ::core::ptr::null_mut();
        let mut olen: size_t = 0;
        // SAFETY: the out-params are live locals.
        unsafe { install_variable_buffer(&ctx, &raw mut obuf, &raw mut olen) };
        let outer = ctx.variable_buffer.ptr();
        let before = ctx.variable_globals.current_variable_set_list.get();
        for src in [
            "",
            "plain",
            "$(ORACLE_VAR)",
            "a $@ b",
            "$(subst a,b,aaa)",
            BAD,
            "$(word 1) x",
        ] {
            let mut s = src.as_bytes().to_vec();
            s.push(0);
            let new = expand_string_for_file(&ctx, &s, f);
            let old = expand_string_for_file_unsafe_oracle(&ctx, &s, f);
            match (new, old) {
                (Ok(n), Ok(o)) => assert_eq!(n, o, "`{src}`"),
                (Err(BuildError::Failure), Err(BuildError::Failure)) => {}
                (n, o) => panic!("`{src}` diverged: {n:?} vs {o:?}"),
            }
            assert_eq!(ctx.variable_buffer.ptr(), outer, "`{src}`: buffer");
            assert_eq!(
                ctx.variable_globals.current_variable_set_list.get(),
                before,
                "`{src}`: scope"
            );
        }
    }
}

#[cfg(test)]
mod allocated_expand_variable_oracle {
    //! The pre-cleanup `allocated_expand_variable`, kept verbatim as a
    //! differential oracle for the version that parks the caller's buffer
    //! through `take_raw` instead of `install_variable_buffer`'s out-params.

    use {
        super::{
            VARIABLE_BUFFER_TEST_LOCK, allocated_expand_variable, claim_expansion,
            expand_variable_output, install_variable_buffer,
            swap_variable_buffer_unsafe_oracle as swap_variable_buffer,
        },
        crate::{
            build_result::BuildError,
            ffi_types::size_t,
            variable::{define_variable_in_set, o_file},
        },
        std::ffi::{CStr, CString},
    };

    unsafe fn allocated_expand_variable_unsafe_oracle(
        ctx: &crate::execctx::ExecContext,
        name: *const ::core::ffi::c_char,
        length: size_t,
    ) -> Result<*mut ::core::ffi::c_char, BuildError> {
        let mut obuf: *mut ::core::ffi::c_char = ::core::ptr::null_mut::<::core::ffi::c_char>();
        let mut olen: size_t = 0;
        install_variable_buffer(ctx, &raw mut obuf, &raw mut olen);
        let expanded = expand_variable_output(ctx, ctx.variable_buffer.ptr(), name, length);
        claim_expansion(expanded.map(|_| ()), swap_variable_buffer(ctx, obuf, olen))
    }

    /// `claim_expansion` hands the buffer through on success and releases it
    /// (returning the error unchanged) on rejection.
    #[test]
    fn claim_expansion_passes_through_or_frees() {
        // SAFETY: each buffer is a fresh `malloc` allocation whose ownership
        // moves into `claim_expansion`; the one handed back is freed here.
        unsafe {
            let kept = libc::strdup(c"kept".as_ptr());
            let out = claim_expansion(Ok(()), kept).expect("ok passes through");
            assert_eq!(out, kept);
            assert_eq!(CStr::from_ptr(out).to_bytes(), b"kept");
            libc::free(out.cast());

            let dropped = libc::strdup(c"dropped".as_ptr());
            let err = claim_expansion(Err(BuildError::Failure), dropped);
            assert!(matches!(err, Err(BuildError::Failure)));
            let err = claim_expansion(Err(BuildError::Trouble), ::core::ptr::null_mut());
            assert!(matches!(err, Err(BuildError::Trouble)));
        }
    }

    type Expander = unsafe fn(
        &crate::execctx::ExecContext,
        *const ::core::ffi::c_char,
        size_t,
    ) -> Result<*mut ::core::ffi::c_char, BuildError>;

    /// Define `defs` in a fresh context, run `expander` on `lookup` (with or
    /// without an outer expansion already in the buffer), and report the
    /// expansion (`None` on error) plus the outer buffer's contents afterwards.
    fn run(
        expander: Expander,
        defs: &[(&str, &str, bool)],
        lookup: &str,
        with_outer: bool,
    ) -> (Option<Vec<u8>>, Vec<u8>) {
        crate::entry::initialize_stopchar_map();
        let ctx = crate::execctx::ExecContext::default();
        // SAFETY: fresh context, single-threaded under the buffer lock; every
        // string handed across is a NUL-terminated `CString`, and the
        // returned expansion is a `free`-compatible allocation owned here.
        unsafe {
            crate::function::hash_init_function_table(&ctx);
            crate::variable::init_hash_global_variable_set(&ctx);
            for &(n, v, recursive) in defs {
                let cn = CString::new(n).unwrap();
                let cv = CString::new(v).unwrap();
                define_variable_in_set(
                    &ctx,
                    cn.as_ptr(),
                    n.len(),
                    cv.as_ptr(),
                    o_file,
                    i32::from(recursive),
                    ctx.variable_globals.global_variable_set.as_ptr(),
                    ::core::ptr::null::<crate::floc::Floc>(),
                ).expect("well-formed name");
            }
            if with_outer {
                let base = super::initialize_variable_output(&ctx);
                super::variable_buffer_output(&ctx, base, c"outer".as_ptr(), 6);
            }
            let cl = CString::new(lookup).unwrap();
            let out = expander(&ctx, cl.as_ptr(), lookup.len()).ok().map(|p| {
                let bytes = CStr::from_ptr(p).to_bytes().to_vec();
                libc::free(p.cast());
                bytes
            });
            let outer = if ctx.variable_buffer.length() == 0 {
                Vec::new()
            } else {
                CStr::from_ptr(ctx.variable_buffer.ptr())
                    .to_bytes()
                    .to_vec()
            };
            (out, outer)
        }
    }

    #[test]
    fn matches_unsafe_oracle() {
        let _g = VARIABLE_BUFFER_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let defs: &[(&str, &str, bool)] = &[
            ("SIMPLE", "plain value", false),
            ("REC", "x $(SIMPLE) y", true),
            ("EMPTY", "", false),
            ("SELF", "$(SELF)", true),
        ];
        for lookup in ["SIMPLE", "REC", "EMPTY", "UNDEFINED", "SELF"] {
            for with_outer in [false, true] {
                let new = run(allocated_expand_variable, defs, lookup, with_outer);
                let old = run(
                    allocated_expand_variable_unsafe_oracle,
                    defs,
                    lookup,
                    with_outer,
                );
                assert_eq!(new, old, "lookup = {lookup}, with_outer = {with_outer}");
            }
        }
        assert_eq!(
            run(allocated_expand_variable, defs, "REC", true),
            (Some(b"x plain value y".to_vec()), b"outer".to_vec())
        );
        assert_eq!(run(allocated_expand_variable, defs, "SELF", false).0, None);
    }
}

#[cfg(test)]
mod expand_variable_output_oracle {
    //! The pre-cleanup `expand_variable_output`, kept verbatim as a
    //! differential oracle for the version that borrows the looked-up
    //! variable once instead of re-dereferencing the raw pointer.

    use {
        super::{
            OwnedCStr, VARIABLE_BUFFER_TEST_LOCK, expand_variable_output,
            initialize_variable_output, lookup_for_output, recursively_expand_for_file,
            variable_buffer_output,
        },
        crate::{
            build_result::BuildError,
            ffi_types::size_t,
            file::file,
            variable::{define_variable_in_set, o_file, o_override},
        },
        libc::strlen,
        std::ffi::{CStr, CString},
    };

    unsafe fn expand_variable_output_unsafe_oracle(
        ctx: &crate::execctx::ExecContext,
        mut ptr: *mut ::core::ffi::c_char,
        name: *const ::core::ffi::c_char,
        length: size_t,
    ) -> Result<*mut ::core::ffi::c_char, BuildError> {
        let v = lookup_for_output(
            ctx,
            ::core::slice::from_raw_parts(name.cast::<u8>(), length),
        )?;
        if v.is_null() || *(*v).value.offset(0_i32 as isize) as i32 == 0 && (*v).append() == 0 {
            return Ok(ptr);
        }
        let owned = ((*v).recursive() != 0)
            .then(|| {
                recursively_expand_for_file(ctx, v, ::core::ptr::null_mut::<file>()).map(OwnedCStr)
            })
            .transpose()?;
        let value = owned.as_ref().map_or((*v).value, OwnedCStr::as_ptr);
        ptr = variable_buffer_output(ctx, ptr, value, strlen(value) as size_t);
        Ok(ptr)
    }

    type Expander = unsafe fn(
        &crate::execctx::ExecContext,
        *mut ::core::ffi::c_char,
        *const ::core::ffi::c_char,
        size_t,
    ) -> Result<*mut ::core::ffi::c_char, BuildError>;

    /// Define `defs` (name, value, recursive, override) in a fresh context,
    /// write `prefix` into the buffer, run `expander` on `lookup` after it,
    /// and report the buffer contents (`None` on error) and the cursor offset.
    fn run(
        expander: Expander,
        defs: &[(&str, &str, bool, bool)],
        lookup: &str,
        prefix: &str,
    ) -> Option<(Vec<u8>, usize)> {
        crate::entry::initialize_stopchar_map();
        let ctx = crate::execctx::ExecContext::default();
        // SAFETY: fresh context, single-threaded under the buffer lock; every
        // string handed across is a NUL-terminated `CString` that outlives
        // the call, and the cursor always comes from the variable buffer.
        unsafe {
            crate::function::hash_init_function_table(&ctx);
            crate::variable::init_hash_global_variable_set(&ctx);
            for &(n, v, recursive, over) in defs {
                let cn = CString::new(n).unwrap();
                let cv = CString::new(v).unwrap();
                define_variable_in_set(
                    &ctx,
                    cn.as_ptr(),
                    n.len(),
                    cv.as_ptr(),
                    if over { o_override } else { o_file },
                    i32::from(recursive),
                    ctx.variable_globals.global_variable_set.as_ptr(),
                    ::core::ptr::null::<crate::floc::Floc>(),
                ).expect("well-formed name");
            }
            let base = initialize_variable_output(&ctx);
            let cp = CString::new(prefix).unwrap();
            let cursor = variable_buffer_output(&ctx, base, cp.as_ptr(), prefix.len());
            let cl = CString::new(lookup).unwrap();
            let end = expander(&ctx, cursor, cl.as_ptr(), lookup.len()).ok()?;
            let start = ctx.variable_buffer.ptr();
            let offset = usize::try_from(end.offset_from(start)).unwrap();
            let bytes = CStr::from_ptr(start).to_bytes().to_vec();
            Some((bytes, offset))
        }
    }

    #[test]
    fn matches_unsafe_oracle() {
        let _g = VARIABLE_BUFFER_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let defs: &[(&str, &str, bool, bool)] = &[
            ("SIMPLE", "plain value", false, false),
            ("REC", "x $(SIMPLE) y", true, false),
            ("EMPTY", "", false, false),
            ("EMPTYREC", "", true, false),
            ("SELF", "$(SELF)", true, false),
            ("OVR", "forced", false, true),
            ("LONG", &"z".repeat(600), false, false),
        ];
        let lookups = [
            "SIMPLE",
            "REC",
            "EMPTY",
            "EMPTYREC",
            "UNDEFINED",
            "SELF",
            "OVR",
            "LONG",
        ];
        for lookup in lookups {
            for prefix in ["", "pre:"] {
                let new = run(expand_variable_output, defs, lookup, prefix);
                let old = run(expand_variable_output_unsafe_oracle, defs, lookup, prefix);
                assert_eq!(new, old, "lookup = {lookup}, prefix = {prefix:?}");
            }
        }
        assert_eq!(
            run(expand_variable_output, defs, "REC", "pre:"),
            Some((b"pre:x plain value y".to_vec(), 19))
        );
        assert_eq!(
            run(expand_variable_output, defs, "EMPTY", "pre:"),
            Some((b"pre:".to_vec(), 4))
        );
        assert_eq!(run(expand_variable_output, defs, "SELF", ""), None);
    }
}

#[cfg(test)]
mod lookup_for_output_oracle {
    //! The pre-cleanup `lookup_for_output`, kept verbatim as a differential
    //! oracle for the slice-taking safe version.

    use {
        super::lookup_for_output,
        crate::{
            build_result::BuildError,
            ffi_types::size_t,
            variable::{define_variable_in_set, lookup_variable, o_file, variable, warn_undefined},
        },
        std::ffi::CString,
    };

    unsafe fn lookup_for_output_unsafe_oracle(
        ctx: &crate::execctx::ExecContext,
        name: *const ::core::ffi::c_char,
        length: size_t,
    ) -> Result<*mut variable, BuildError> {
        let v = lookup_variable(ctx, name, length)?;
        if v.is_null() {
            warn_undefined(
                ctx,
                ::core::slice::from_raw_parts(name as *const u8, length),
            )?;
        }
        Ok(v)
    }

    #[test]
    fn matches_unsafe_oracle() {
        crate::entry::initialize_stopchar_map();
        let ctx = crate::execctx::ExecContext::default();
        // SAFETY: fresh single-threaded context; every name handed across is
        // a `CString` that outlives the call.
        unsafe {
            crate::function::hash_init_function_table(&ctx);
            crate::variable::init_hash_global_variable_set(&ctx);
            let (cn, cv) = (CString::new("DEFINED").unwrap(), CString::new("v").unwrap());
            define_variable_in_set(
                &ctx,
                cn.as_ptr(),
                7,
                cv.as_ptr(),
                o_file,
                0,
                ctx.variable_globals.global_variable_set.as_ptr(),
                ::core::ptr::null::<crate::floc::Floc>(),
            ).expect("well-formed name");
            for name in ["DEFINED", "UNDEFINED", "DEF", "DEFINEDX", "CURDIR"] {
                let c = CString::new(name).unwrap();
                let new = lookup_for_output(&ctx, name.as_bytes()).ok();
                let old = lookup_for_output_unsafe_oracle(&ctx, c.as_ptr(), name.len()).ok();
                assert_eq!(new, old, "name = {name}");
            }
            assert!(!lookup_for_output(&ctx, b"DEFINED").unwrap().is_null());
            assert!(lookup_for_output(&ctx, b"UNDEFINED").unwrap().is_null());
        }
    }
}

#[cfg(test)]
mod append_override_parent_oracle {
    //! The pre-cleanup `append_override_parent`, kept verbatim as a
    //! differential oracle for the `Option<&variable>`-returning version.

    use {
        super::append_override_parent,
        crate::{
            build_result::BuildError,
            ffi_types::size_t,
            variable::{
                define_variable_in_set, lookup_variable_in_set, o_file, o_override,
                push_new_variable_scope, variable,
            },
        },
        std::ffi::CString,
    };

    unsafe fn append_override_parent_unsafe_oracle(
        ctx: &crate::execctx::ExecContext,
        v: *mut variable,
        nl: size_t,
    ) -> Result<*mut variable, BuildError> {
        let mut parent = ::core::ptr::null_mut::<variable>();
        if (*v).append() == 0 {
            return Ok(parent);
        }
        let mut sl = ctx.variable_globals.current_variable_set_list.get();
        while !sl.is_null() && parent.is_null() {
            let vp: *mut variable = lookup_variable_in_set(ctx, (*v).name, nl, (*sl).set)?;
            if !vp.is_null() && vp != v && (*vp).origin() as i32 == o_override as i32 {
                parent = vp;
            }
            sl = (*sl).next;
        }
        Ok(parent)
    }

    /// Define `outer` (origin, if any) as `NAME` in the global set, push a
    /// scope, define `NAME` there with the `append` flag set to `append`, and
    /// report what the new and the oracle search each found (as addresses).
    fn run(outer: Option<u32>, append: bool) -> (Option<*const variable>, *const variable) {
        crate::entry::initialize_stopchar_map();
        let ctx = crate::execctx::ExecContext::default();
        let name = CString::new("NAME").unwrap();
        let value = CString::new("v").unwrap();
        // SAFETY: fresh context on this thread; every string handed across is
        // a NUL-terminated `CString` that outlives the calls, and each set
        // pointer comes from the context's own live set list.
        unsafe {
            crate::function::hash_init_function_table(&ctx);
            crate::variable::init_hash_global_variable_set(&ctx);
            if let Some(origin) = outer {
                define_variable_in_set(
                    &ctx,
                    name.as_ptr(),
                    4,
                    value.as_ptr(),
                    origin,
                    0,
                    ctx.variable_globals.global_variable_set.as_ptr(),
                    ::core::ptr::null::<crate::floc::Floc>(),
                ).expect("well-formed name");
            }
            push_new_variable_scope(&ctx);
            let inner_set = (*ctx.variable_globals.current_variable_set_list.get()).set;
            let v = define_variable_in_set(
                &ctx,
                name.as_ptr(),
                4,
                value.as_ptr(),
                o_file,
                0,
                inner_set,
                ::core::ptr::null::<crate::floc::Floc>(),
            ).expect("well-formed name");
            (*v).set_append(u32::from(append));
            let new = append_override_parent(&ctx, v, 4)
                .expect("no rejection")
                .map(::core::ptr::from_ref);
            let old = append_override_parent_unsafe_oracle(&ctx, v, 4).expect("no rejection");
            (new, old.cast_const())
        }
    }

    #[test]
    fn matches_unsafe_oracle() {
        for outer in [None, Some(o_file), Some(o_override)] {
            for append in [false, true] {
                let (new, old) = run(outer, append);
                assert_eq!(
                    new.unwrap_or(::core::ptr::null()),
                    old,
                    "outer = {outer:?}, append = {append}"
                );
                let expect_found = append && outer == Some(o_override);
                assert_eq!(
                    new.is_some(),
                    expect_found,
                    "outer = {outer:?}, append = {append}"
                );
            }
        }
    }
}

#[cfg(test)]
mod owned_nul_bytes_oracle {
    //! The pre-cleanup `owned_nul_bytes`, kept verbatim as a differential
    //! oracle for the `CStr`-based version.

    use {
        super::owned_nul_bytes,
        libc::{free, strdup, strlen},
        std::ffi::CString,
    };

    unsafe fn owned_nul_bytes_unsafe_oracle(produced: *mut ::core::ffi::c_char) -> Vec<u8> {
        if produced.is_null() {
            return vec![0];
        }
        let len = strlen(produced) as usize;
        let mut v = ::core::slice::from_raw_parts(produced as *const u8, len).to_vec();
        v.push(0);
        free(produced as *mut ::core::ffi::c_void);
        v
    }

    #[test]
    fn matches_unsafe_oracle() {
        // SAFETY: null is accepted by both; it is never dereferenced or freed.
        let (new, old) = unsafe {
            (
                owned_nul_bytes(::core::ptr::null_mut()),
                owned_nul_bytes_unsafe_oracle(::core::ptr::null_mut()),
            )
        };
        assert_eq!(new, old);
        assert_eq!(new, b"\0");
        for s in ["", "a", "hello world", "$(FOO) bar\tbaz\n"] {
            let c = CString::new(s).unwrap();
            // SAFETY: each `strdup` yields a fresh NUL-terminated `malloc`ed
            // copy whose ownership passes to exactly one of the two functions.
            let (new, old) = unsafe {
                (
                    owned_nul_bytes(strdup(c.as_ptr())),
                    owned_nul_bytes_unsafe_oracle(strdup(c.as_ptr())),
                )
            };
            assert_eq!(new, old, "s = {s:?}");
            assert_eq!(new, c.as_bytes_with_nul(), "s = {s:?}");
        }
    }
}
