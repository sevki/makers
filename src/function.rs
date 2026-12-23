#[cfg(target_family = "wasm")]
use crate::compat::pipe;
pub use crate::ffi_types::{
    __blkcnt_t, __blksize_t, __dev_t, __gid_t, __ino_t, __mode_t, __nlink_t, __off_t, __off64_t,
    __pid_t, __syscall_slong_t, __time_t, __uid_t, pid_t, ptrdiff_t, size_t, ssize_t, uintmax_t,
};
#[cfg(unix)]
use libc::pipe;
use {
    crate::{
        file::{File, VariableSet, VariableSetList},
        misc::{alpha_cmp, end_of_token, find_next_token, next_token, xmalloc, xstrndup},
        output::FmtArg,
        stdio::FILE,
        strcache::strcache_add,
    },
    libc::{__errno_location, close, free, remove, sprintf, strerror},
    std::sync::atomic::Ordering,
};
extern "C" {
    fn read(__fd: i32, __buf: *mut ::core::ffi::c_void, __nbytes: size_t) -> ssize_t;
    static mut stderr: *mut FILE;
    fn fileno(__stream: *mut FILE) -> i32;
    fn memcmp(
        __s1: *const ::core::ffi::c_void,
        __s2: *const ::core::ffi::c_void,
        __n: size_t,
    ) -> i32;
    fn strlen(__s: *const ::core::ffi::c_char) -> size_t;
}

/// RAII owner for a string produced by `expand_argument`.
///
/// `expand_argument` hands back a freshly `malloc`ed, NUL-terminated buffer
/// that the caller must release. Wrapping it here lets `Drop` free the buffer
/// on every exit path, replacing the hand-written `expand_argument(...) ...
/// free(...)` ownership pairs the `$(if)`/`$(or)`/`$(and)` builtins used.
struct ExpandedArg(*mut ::core::ffi::c_char);

impl ExpandedArg {
    /// Expand `arg`, stopping at `end` (or at the NUL when `end` is null).
    unsafe fn new(
        ctx: &crate::execctx::ExecContext,
        arg: *const ::core::ffi::c_char,
        end: *const ::core::ffi::c_char,
    ) -> Result<Self, crate::build_result::BuildError> {
        Ok(ExpandedArg(expand_argument(ctx, arg, end)?))
    }

    /// Take ownership of an already-expanded, `malloc`ed buffer (e.g. from
    /// `allocated_expand_string_for_file`).
    unsafe fn from_raw(ptr: *mut ::core::ffi::c_char) -> Self {
        ExpandedArg(ptr)
    }

    /// Borrow the underlying NUL-terminated buffer.
    fn as_ptr(&self) -> *mut ::core::ffi::c_char {
        self.0
    }
}

impl Drop for ExpandedArg {
    fn drop(&mut self) {
        unsafe { free(self.0 as *mut ::core::ffi::c_void) }
    }
}

pub type gmk_func_ptr = Option<
    unsafe extern "C" fn(
        *const ::core::ffi::c_char,
        ::core::ffi::c_uint,
        *mut *mut ::core::ffi::c_char,
    ) -> *mut ::core::ffi::c_char,
>;
pub use crate::sys_stat::{stat, timespec};
pub type __compar_fn_t =
    Option<unsafe extern "C" fn(*const ::core::ffi::c_void, *const ::core::ffi::c_void) -> i32>;
pub type file = File;
pub type cmd_state = ::core::ffi::c_uint;
pub const cs_finished: cmd_state = 3;
pub const cs_running: cmd_state = 2;
pub const cs_deps_running: cmd_state = 1;
pub const cs_not_started: cmd_state = 0;
pub type update_status = ::core::ffi::c_uint;
pub type update_status_0 = u32;
pub const us_failed: update_status_0 = 3;
pub const us_question: update_status_0 = 2;
pub const us_none: update_status_0 = 1;
pub const us_success: update_status_0 = 0;
pub type variable_set_list = VariableSetList;
pub type variable_set = VariableSet;
pub type HashTable = crate::hash::HashTable;
pub type hash_cmp_func_t = crate::hash::hash_cmp_func_t;
pub type hash_func_t = crate::hash::hash_func_t;
use crate::floc::Floc;

pub const o_invalid: variable_origin = 7;
pub const o_automatic: variable_origin = 6;
pub const o_override: variable_origin = 5;
pub const o_command: variable_origin = 4;
pub const o_env_override: variable_origin = 3;
pub const o_file: variable_origin = 2;
pub const o_env: variable_origin = 1;
pub const o_default: variable_origin = 0;
pub use crate::variable::variable;
pub type variable_export = ::core::ffi::c_uint;
pub const v_ifset: variable_export = 3;
pub const v_noexport: variable_export = 2;
pub const v_export: variable_export = 1;
pub const v_default: variable_export = 0;
pub type variable_origin = ::core::ffi::c_uint;
pub type variable_flavor = ::core::ffi::c_uint;
pub const f_append_value: variable_flavor = 6;
pub const f_shell: variable_flavor = 5;
pub const f_append: variable_flavor = 4;
pub const f_expand: variable_flavor = 3;
pub const f_recursive: variable_flavor = 2;
pub const f_simple: variable_flavor = 1;
pub const f_bogus: variable_flavor = 0;
pub use crate::{file::nameseq, job::ChildBase, output::output};
use {
    crate::{
        entry::{db_level, stopchar_map},
        expand::{
            allocated_expand_string_for_file, expand_argument, expand_string_buf,
            expand_variable_output, install_variable_buffer, restore_variable_buffer,
            variable_buffer_output,
        },
        hash::{hash_find_item, hash_init, hash_insert, hash_load, jhash},
        job::{child_execute_job, construct_command_argv, free_childbase, reap_children},
        output::{error, fatal_err, out_of_memory, output_context, outputs},
        posixos::fd_noinherit,
        read::{eval_buffer, parse_file_seq},
        variable::{
            define_variable_in_set, lookup_variable, pop_variable_scope, push_new_variable_scope,
            target_environment, warn_undefined,
        },
    },
    rustc_hash::FxHashMap,
};
#[derive(Copy, Clone)]
#[repr(C)]
pub struct FunctionTableEntry {
    pub fptr: C2RustUnnamed,
    pub name: *const ::core::ffi::c_char,
    pub len: ::core::ffi::c_uchar,
    pub minimum_args: ::core::ffi::c_uchar,
    pub maximum_args: ::core::ffi::c_uchar,
    pub(crate) expand_args: ::core::ffi::c_uint,
    pub(crate) alloc_fn: ::core::ffi::c_uint,
    pub(crate) adds_command: ::core::ffi::c_uint,
    // Flags a *safe* handler: one written as a pure `SafeFunc`
    // (`fn(&[u8], &[&[u8]]) -> Vec<u8>`) rather than the raw-pointer C ABI. The
    // dispatcher (`expand_builtin_function`) converts argv/output at the edge.
    pub(crate) safe_fn: ::core::ffi::c_uint,
}

impl FunctionTableEntry {
    pub fn expand_args(&self) -> ::core::ffi::c_uint {
        self.expand_args
    }
    pub fn set_expand_args(&mut self, val: ::core::ffi::c_uint) {
        self.expand_args = val;
    }
    pub fn alloc_fn(&self) -> ::core::ffi::c_uint {
        self.alloc_fn
    }
    pub fn set_alloc_fn(&mut self, val: ::core::ffi::c_uint) {
        self.alloc_fn = val;
    }
    pub fn adds_command(&self) -> ::core::ffi::c_uint {
        self.adds_command
    }
    pub fn set_adds_command(&mut self, val: ::core::ffi::c_uint) {
        self.adds_command = val;
    }
    pub fn safe_fn(&self) -> ::core::ffi::c_uint {
        self.safe_fn
    }
    pub fn set_safe_fn(&mut self, val: ::core::ffi::c_uint) {
        self.safe_fn = val;
    }
}
/// A builtin handler written in fully safe Rust: it receives the function name
/// and its already-expanded arguments as byte slices and returns the bytes to
/// append to the variable buffer. All raw-pointer/FFI marshalling lives in the
/// dispatcher, never in the handler itself.
pub type SafeFunc = fn(name: &[u8], args: &[&[u8]]) -> Vec<u8>;
/// A builtin handler still written against the c2rust raw-pointer ABI: it
/// appends to the variable buffer itself and returns the new write position.
///
/// The `Result` is the #442 conversion — handlers that used to call
/// `output::exit_on_err` in place now return the [`BuildError`] and let
/// `expand_builtin_function` → `handle_function` carry it out to the expander.
///
/// [`BuildError`]: crate::build_result::BuildError
pub type RawFunc = unsafe fn(
    &crate::execctx::ExecContext,
    *mut ::core::ffi::c_char,
    *mut *mut ::core::ffi::c_char,
    *const ::core::ffi::c_char,
) -> Result<*mut ::core::ffi::c_char, crate::build_result::BuildError>;
#[derive(Copy, Clone)]
#[repr(C)]
pub union C2RustUnnamed {
    /// A raw-ABI builtin handler. Since #442 it hands a diagnostic back as a
    /// [`BuildError`](crate::build_result::BuildError) instead of ending the
    /// process, so a bad `$(word …)` argument in one tenant's makefile unwinds
    /// to that tenant rather than exiting for everyone (#432 Phase B).
    pub func_ptr: Option<RawFunc>,
    pub alloc_func_ptr: gmk_func_ptr,
    pub safe_func_ptr: Option<SafeFunc>,
}
pub const EOF: i32 = -1_i32;
pub const ENOENT: i32 = 2;
pub const EINTR: i32 = 4;
pub const ERANGE: i32 = 34;
pub const PATH_MAX: i32 = 4096_i32;
pub const GET_PATH_MAX: i32 = PATH_MAX;
pub const SIZE_MAX: ::core::ffi::c_ulong = ::core::ffi::c_ulong::MAX;
pub const NULL: *mut ::core::ffi::c_void = ::core::ptr::null_mut::<::core::ffi::c_void>();
pub const MAP_NUL: i32 = 0x1_i32;
pub const MAP_BLANK: i32 = 0x2_i32;
pub const MAP_NEWLINE: i32 = 0x4_i32;
pub const MAP_VARSEP: i32 = 0x80_i32;
pub const MAP_DOT: i32 = 0x200_i32;
pub const MAP_COMMA: i32 = 0x400_i32;
pub const MAP_DIRSEP: i32 = 0x8000_i32;

/// `STOP_SET (c, mask)` from `makeint.h`: is `c` in any of the character
/// classes selected by `mask`?
fn stop_set(c: u8, mask: i32) -> bool {
    stopchar_map()[c as usize] as i32 & mask != 0
}
pub const NILF: *mut Floc = ::core::ptr::null_mut::<Floc>();
pub const INTSTR_LENGTH: usize = 53_usize
    .wrapping_mul(::core::mem::size_of::<uintmax_t>() as usize)
    .wrapping_div(22_usize)
    .wrapping_add(3_usize);
pub const EXP_COUNT_BITS: i32 = 15;
pub const EXP_COUNT_MAX: i32 = ((1) << EXP_COUNT_BITS) - 1;
unsafe fn function_table_entry_hash_1(keyv: *const ::core::ffi::c_void) -> u64 {
    let key: *const FunctionTableEntry = keyv as *const FunctionTableEntry;
    let mut _result_: u64 = 0;
    let _key_: *const ::core::ffi::c_uchar = (*key).name as *const ::core::ffi::c_uchar;
    _result_ = _result_.wrapping_add(jhash(
        ::core::slice::from_raw_parts(_key_, (*key).len as usize),
    ) as u64);
    _result_
}
fn function_table_entry_hash_2(keyv: *const ::core::ffi::c_void) -> u64 {
    let mut _key: *const FunctionTableEntry = keyv as *const FunctionTableEntry;
    let mut _result_: u64 = 0;
    _result_
}
/// Hash-table comparator for the function table: orders entries by name
/// length, then by name bytes (`memcmp`), short-circuiting on a shared name
/// pointer.
///
/// # Safety
///
/// `xv` and `yv` must each point to a valid `FunctionTableEntry` whose `name`
/// addresses at least `len` readable bytes.
unsafe fn function_table_entry_hash_cmp(
    xv: *const ::core::ffi::c_void,
    yv: *const ::core::ffi::c_void,
) -> i32 {
    let x = &*xv.cast::<FunctionTableEntry>();
    let y = &*yv.cast::<FunctionTableEntry>();
    let result = i32::from(x.len) - i32::from(y.len);
    if result != 0 || x.name == y.name {
        return result;
    }
    memcmp(x.name.cast(), y.name.cast(), size_t::from(x.len))
}

#[cfg(test)]
mod hash_cmp_tests {
    use super::*;

    /// The c2rust translation, kept verbatim as a differential oracle.
    unsafe fn function_table_entry_hash_cmp_unsafe_oracle(
        xv: *const ::core::ffi::c_void,
        yv: *const ::core::ffi::c_void,
    ) -> i32 {
        let x: *const FunctionTableEntry = xv as *const FunctionTableEntry;
        let y: *const FunctionTableEntry = yv as *const FunctionTableEntry;
        let result: i32 = (*x).len as i32 - (*y).len as i32;
        if result != 0 {
            return result;
        }
        if (*x).name == (*y).name {
            0
        } else {
            memcmp(
                (*x).name as *const ::core::ffi::c_void,
                (*y).name as *const ::core::ffi::c_void,
                (*x).len as size_t,
            )
        }
    }

    #[test]
    fn matches_oracle_on_static_table_and_copies() {
        let table = unsafe { std::slice::from_raw_parts(function_table_init.as_ptr(), 38) };
        let mut entries: Vec<FunctionTableEntry> = table.to_vec();
        // Same name bytes behind a distinct pointer, and same-length names
        // that differ in content, to exercise the `memcmp` path.
        // Heap copies, so no name can share a pointer with the static table.
        let names: Vec<Vec<u8>> = [&b"subst\0"[..], b"substX\0", b"aaaaa\0", b"zzzzz\0"]
            .iter()
            .map(|n| n.to_vec())
            .collect();
        for n in &names {
            let mut e = table[0];
            e.name = n.as_ptr().cast();
            e.len = u8::try_from(n.len() - 1).unwrap();
            entries.push(e);
        }
        let mut saw_eq = false;
        for x in &entries {
            for y in &entries {
                let xp = std::ptr::from_ref(x).cast::<::core::ffi::c_void>();
                let yp = std::ptr::from_ref(y).cast::<::core::ffi::c_void>();
                let got = unsafe { function_table_entry_hash_cmp(xp, yp) };
                let want = unsafe { function_table_entry_hash_cmp_unsafe_oracle(xp, yp) };
                assert_eq!(got, want);
                saw_eq |= got == 0 && x.name != y.name;
            }
        }
        assert!(
            saw_eq,
            "expected an equal-by-content, distinct-pointer pair"
        );
    }
}
/// Append `bytes` to the variable buffer at `o`, returning the new cursor.
///
/// The one place the pure substitution results cross back into the C-shaped
/// output buffer; an empty result leaves the cursor untouched.
unsafe fn append_bytes(
    ctx: &crate::execctx::ExecContext,
    o: *mut ::core::ffi::c_char,
    bytes: &[u8],
) -> *mut ::core::ffi::c_char {
    if bytes.is_empty() {
        o
    } else {
        variable_buffer_output(
            ctx,
            o,
            bytes.as_ptr() as *const ::core::ffi::c_char,
            bytes.len(),
        )
    }
}
/// Pure core of make's `subst_expand`: replace every occurrence of `subst` in
/// `text` with `replace`.
///
/// With `by_word` only standalone words (bounded by blanks/newlines or the
/// ends of `text`) are replaced, and a non-standalone match keeps the original
/// `subst`; this is how `patsubst` without a `%` is evaluated. An empty `subst`
/// outside word mode copies `text` and appends `replace`; in word mode it
/// matches at the end of each token. `text` is the string without its NUL.
fn subst_bytes(text: &[u8], subst: &[u8], replace: &[u8], by_word: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    if subst.is_empty() && !by_word {
        out.extend_from_slice(text);
        out.extend_from_slice(replace);
        return out;
    }
    // `ti` is the offset of the scan cursor within `text`.
    let mut ti: usize = 0;
    loop {
        // `p` is the offset of the next match (or token end, in word mode).
        let p = if subst.is_empty() {
            let rest = &text[ti..];
            let nt = ti
                + rest
                    .iter()
                    .position(|&b| !is_map_space(b))
                    .unwrap_or(rest.len());
            nt + text[nt..]
                .iter()
                .position(|&b| is_map_space(b))
                .unwrap_or(text.len() - nt)
        } else {
            match text[ti..].windows(subst.len()).position(|w| w == subst) {
                Some(rel) => ti + rel,
                None => {
                    out.extend_from_slice(&text[ti..]);
                    return out;
                }
            }
        };
        out.extend_from_slice(&text[ti..p]);
        // Whole-word boundary test (word mode only): keep the original `subst`
        // when the match is not a standalone word — preceded by a non-blank
        // (and not at the start), or followed by a non-blank, non-terminator.
        let prev_breaks = p > 0 && !stop_set(text[p - 1], MAP_BLANK | MAP_NEWLINE);
        let after = text.get(p + subst.len()).copied().unwrap_or(0);
        let after_breaks = !stop_set(after, MAP_BLANK | MAP_NEWLINE | MAP_NUL);
        if by_word && (prev_breaks || after_breaks) {
            out.extend_from_slice(subst);
        } else {
            out.extend_from_slice(replace);
        }
        // Advance past the match; stop when the cursor reaches the end.
        ti = p + subst.len();
        if ti >= text.len() {
            return out;
        }
    }
}
/// Pure core of make's `patsubst_expand_pat`. `pat_pct`/`rep_pct` are the
/// offsets of the (already unquoted) `%` within `pattern`/`replace`, if any.
///
/// Without a `%` in `pattern` this is a whole-word [`subst_bytes`]. Otherwise
/// each whitespace-separated token of `text` that matches `prefix%suffix` is
/// rewritten (its stem spliced into `replace`'s `%`, if it has one) and the
/// results are joined by single spaces; non-matching tokens pass through.
pub(crate) fn patsubst_bytes(
    text: &[u8],
    pattern: &[u8],
    pat_pct: Option<usize>,
    replace: &[u8],
    rep_pct: Option<usize>,
) -> Vec<u8> {
    let Some(pp) = pat_pct else {
        return subst_bytes(text, pattern, replace, true);
    };
    let (pat_prefix, pat_suffix) = (&pattern[..pp], &pattern[pp + 1..]);
    let (rep_prefix, rep_suffix) = match rep_pct {
        Some(rp) => (&replace[..rp], &replace[rp + 1..]),
        None => (replace, &replace[..0]),
    };
    let mut out = Vec::with_capacity(text.len());
    let mut doneany = false;
    for tok in tokens(text) {
        // A token matches `prefix % suffix` when it is long enough and both
        // ends line up; `&&` short-circuits so the slices stay in bounds.
        let matched = tok.len() >= pat_prefix.len() + pat_suffix.len()
            && tok.starts_with(pat_prefix)
            && tok.ends_with(pat_suffix);
        if matched {
            out.extend_from_slice(rep_prefix);
            if rep_pct.is_some() {
                // The stem is what '%' captured: the token minus prefix/suffix.
                out.extend_from_slice(&tok[pat_prefix.len()..tok.len() - pat_suffix.len()]);
                out.extend_from_slice(rep_suffix);
            }
        } else {
            out.extend_from_slice(tok);
        }
        if !matched
            || !rep_prefix.is_empty()
            || rep_pct.is_some() && tok.len() + rep_suffix.len() > 0
        {
            out.push(b' ');
            doneany = true;
        }
    }
    if doneany {
        out.pop();
    }
    out
}
/// Locate the first unquoted `%` in an argument and drop the backslashes that
/// quoted it, as `find_percent` does in place: the unquoted bytes and the `%`
/// offset within them. Borrows `s` unchanged unless it held an escaped `%`.
pub(crate) fn unquote_percent(s: &[u8]) -> (::std::borrow::Cow<'_, [u8]>, Option<usize>) {
    use crate::parser::{FindPercentCached, find_percent_cached};
    match find_percent_cached(s) {
        FindPercentCached::AsIs(idx) => (::std::borrow::Cow::Borrowed(s), idx),
        FindPercentCached::Collapsed { mut buf, idx } => {
            // The collapse happens in place over a NUL-terminated copy.
            buf.truncate(buf.iter().position(|&b| b == 0).unwrap_or(buf.len()));
            (::std::borrow::Cow::Owned(buf), idx)
        }
    }
}
/// # Safety
///
/// `text`, `pattern` and `replace` must be valid NUL-terminated strings;
/// `pattern_percent`/`replace_percent` are null or point just past the `%`
/// inside `pattern`/`replace` respectively.
pub unsafe fn patsubst_expand_pat(
    ctx: &crate::execctx::ExecContext,
    o: *mut ::core::ffi::c_char,
    text: *const ::core::ffi::c_char,
    pattern: *const ::core::ffi::c_char,
    replace: *const ::core::ffi::c_char,
    pattern_percent: *const ::core::ffi::c_char,
    replace_percent: *const ::core::ffi::c_char,
) -> *mut ::core::ffi::c_char {
    // The `%` offsets are address differences from the string start (an
    // accepted span computation), minus one for the `%` itself.
    let pct = |base: *const ::core::ffi::c_char, after: *const ::core::ffi::c_char| {
        (!after.is_null()).then(|| after as usize - base as usize - 1)
    };
    let out = patsubst_bytes(
        ::core::ffi::CStr::from_ptr(text).to_bytes(),
        ::core::ffi::CStr::from_ptr(pattern).to_bytes(),
        pct(pattern, pattern_percent),
        ::core::ffi::CStr::from_ptr(replace).to_bytes(),
        pct(replace, replace_percent),
    );
    append_bytes(ctx, o, &out)
}
/// Look up the builtin function whose name starts `s`.
///
/// The name is the leading run of `MAP_USERFUNC` bytes; it must be non-empty
/// and be followed by a NUL, blank or newline, otherwise `s` does not name a
/// builtin and null is returned. Returns null as well when no builtin has
/// that name.
///
/// # Safety
///
/// `s` must point to a valid NUL-terminated string, and `ctx.function_table`
/// must have been initialised by [`hash_init_function_table`].
unsafe fn lookup_function(
    ctx: &crate::execctx::ExecContext,
    s: *const ::core::ffi::c_char,
) -> *const FunctionTableEntry {
    let bytes = ::core::ffi::CStr::from_ptr(s).to_bytes_with_nul();
    // The trailing NUL is never `MAP_USERFUNC`, so the run always ends in
    // bounds and `bytes[len]` is the delimiter.
    let len = bytes
        .iter()
        .position(|&c| !stop_set(c, crate::entry::MAP_USERFUNC))
        .unwrap_or(bytes.len() - 1);
    if len == 0 || !stop_set(bytes[len], MAP_NUL | MAP_BLANK | MAP_NEWLINE) {
        return ::core::ptr::null();
    }
    let key = FunctionTableEntry {
        fptr: C2RustUnnamed { func_ptr: None },
        name: s,
        // C stores `(unsigned char) (e - s)`: keep the mod-256 wrap.
        len: u8::try_from(len % 256).unwrap_or_default(),
        minimum_args: 0,
        maximum_args: 0,
        expand_args: 0,
        alloc_fn: 0,
        adds_command: 0,
        safe_fn: 0,
    };
    hash_find_item::<FunctionTableEntry>(ctx.function_table.0.as_ptr(), (&raw const key).cast())
        .cast_const()
}
#[cfg(test)]
mod lookup_function_tests {
    use super::*;

    /// The pre-cleanup c2rust body, kept verbatim as a differential oracle.
    unsafe fn lookup_function_unsafe_oracle(
        ctx: &crate::execctx::ExecContext,
        s: *const ::core::ffi::c_char,
    ) -> *const FunctionTableEntry {
        let mut function_table_entry_key: FunctionTableEntry = FunctionTableEntry {
            fptr: C2RustUnnamed { func_ptr: None },
            name: ::core::ptr::null::<::core::ffi::c_char>(),
            len: 0,
            minimum_args: 0,
            maximum_args: 0,
            expand_args: 0,
            alloc_fn: 0,
            adds_command: 0,
            safe_fn: 0,
        };
        let mut e: *const ::core::ffi::c_char = s;
        while *(stopchar_map().as_ptr() as *mut ::core::ffi::c_ushort)
            .offset(*e as ::core::ffi::c_uchar as isize) as i32
            & 0x2000_i32
            != 0
        {
            e = e.offset(1_i32 as isize);
        }
        if e == s
            || !(*(stopchar_map().as_ptr() as *mut ::core::ffi::c_ushort)
                .offset(*e as ::core::ffi::c_uchar as isize) as i32
                & (0x1_i32 | (0x2_i32 | 0x4_i32))
                != 0)
        {
            return ::core::ptr::null::<FunctionTableEntry>();
        }
        function_table_entry_key.name = s;
        function_table_entry_key.len =
            e.offset_from(s) as ::core::ffi::c_long as ::core::ffi::c_uchar;
        hash_find_item::<::core::ffi::c_void>(
            ctx.function_table.0.as_ptr(),
            &raw mut function_table_entry_key as *const ::core::ffi::c_void,
        ) as *const FunctionTableEntry
    }

    #[test]
    fn lookup_function_matches_unsafe_oracle() {
        let ctx = crate::execctx::ExecContext::default();
        unsafe { hash_init_function_table(&ctx) };
        let long_and = {
            // 256 + 3 bytes: the C `(unsigned char)` length wraps to 3, so this
            // resolves to `and` in both versions.
            let mut v = b"and".to_vec();
            v.extend(std::iter::repeat_n(b'x', 256));
            v.extend_from_slice(b" a\0");
            v
        };
        let inputs: Vec<&[u8]> = vec![
            b"and a,b\0",
            b"subst a,b,c\0",
            b"word\0",
            b"words\tx\0",
            b"foreach\nx\0",
            b"eval\0",
            b"call f\0",
            b"nosuchfn x\0",
            b"subst,a\0",
            b"subst)\0",
            b" subst x\0",
            b"\0",
            b"$(x)\0",
            b"or x\0",
            b"orx\0",
            &long_and,
        ];
        let mut found = 0;
        for input in inputs {
            let p = input.as_ptr().cast::<::core::ffi::c_char>();
            let (new, old) = unsafe {
                (
                    lookup_function(&ctx, p),
                    lookup_function_unsafe_oracle(&ctx, p),
                )
            };
            assert_eq!(new, old, "input {:?}", String::from_utf8_lossy(input));
            found += usize::from(!new.is_null());
        }
        assert_eq!(found, 9);
    }
}
/// Does `s` match a `%`-pattern whose literal text before the `%` is
/// `prefix` and whose literal text after it is `suffix`? The `%` stands for
/// any (possibly empty) run, so `s` must be at least `prefix.len() +
/// suffix.len()` bytes long and bookended by the two literals. The length
/// guard matters when the literals would otherwise overlap (e.g. pattern
/// `ab%bc` must not match `abc`).
fn pattern_matches_parts(prefix: &[u8], suffix: &[u8], s: &[u8]) -> bool {
    s.len() >= prefix.len() + suffix.len() && s.starts_with(prefix) && s.ends_with(suffix)
}

/// Does `s` match `pattern`, whose first unquoted `%` (if any) has not been
/// located yet? Backslash escapes in front of `%` are collapsed on a private
/// copy (as `find_percent` would in place); without a wildcard the collapsed
/// pattern must equal `s` outright.
fn pattern_matches_unlocated(pattern: &[u8], s: &[u8]) -> bool {
    let mut buf = Vec::with_capacity(pattern.len() + 1);
    buf.extend_from_slice(pattern);
    buf.push(0);
    let percent = crate::parser::find_char_unquote_idx(&mut buf, b'%');
    // Collapsing shifts the terminator left; only bytes before it count.
    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    let collapsed = &buf[..end];
    match percent {
        Some(i) => pattern_matches_parts(&collapsed[..i], &collapsed[i + 1..], s),
        None => collapsed == s,
    }
}

/// Does `str` match `pattern`? `percent` points at the `%` inside `pattern`
/// when the caller already located (and unescaped) it, or is null to have it
/// located here. Returns 1 on a match, 0 otherwise.
///
/// # Safety
///
/// `pattern` and `str` must be valid NUL-terminated strings, and a non-null
/// `percent` must point into `pattern`.
pub unsafe fn pattern_matches(
    pattern: *const ::core::ffi::c_char,
    percent: *const ::core::ffi::c_char,
    str: *const ::core::ffi::c_char,
) -> i32 {
    let s = ::core::ffi::CStr::from_ptr(str).to_bytes();
    let pattern_bytes = ::core::ffi::CStr::from_ptr(pattern).to_bytes();
    let matched = if percent.is_null() {
        pattern_matches_unlocated(pattern_bytes, s)
    } else {
        // Split the pattern's byte view at the `%` (dropping it) instead of
        // forming sub-pointers.
        let idx = percent.addr() - pattern.addr();
        pattern_matches_parts(&pattern_bytes[..idx], &pattern_bytes[idx + 1..], s)
    };
    i32::from(matched)
}
/// The byte offset of the next top-level `,` argument separator within
/// `bytes`, or `None` if there is none. `startparen`/`endparen` track nesting
/// so commas inside a balanced paren group are skipped; an unbalanced closing
/// paren ends the scan with `None`, matching the original argument splitter.
fn find_next_argument(startparen: u8, endparen: u8, bytes: &[u8]) -> Option<usize> {
    let mut count: i32 = 0;
    for (i, &c) in bytes.iter().enumerate() {
        // The explicit char checks are exact, so no `stop_set` structural
        // pre-filter is needed: a non-structural byte simply matches no arm.
        if c == startparen {
            count += 1;
        } else if c == endparen {
            count -= 1;
            if count < 0 {
                return None;
            }
        } else if c == b',' && count == 0 {
            return Some(i);
        }
    }
    None
}
/// Glob `line` (make's `$(wildcard ...)`) and return the matched names joined
/// by single spaces as an owned byte buffer (no trailing space or NUL).
///
/// # Safety
///
/// `line` must be valid for [`parse_file_seq`]: a writable, NUL-terminated C
/// string, which this consumes as the glob input.
pub unsafe fn string_glob(
    ctx: &crate::execctx::ExecContext,
    mut line: *mut ::core::ffi::c_char,
) -> Result<Vec<u8>, crate::build_result::BuildError> {
    // 0x1 = MAP_NUL stopmap; 0x1|0x10|0x8 = PARSEFS_NOSTRIP|PARSEFS_NOCACHE|PARSEFS_EXISTS
    let chain = parse_file_seq(
        ctx,
        &raw mut line,
        ::core::mem::size_of::<nameseq>() as size_t,
        0x1_i32,
        ::core::ptr::null::<::core::ffi::c_char>(),
        0x1_i32 | 0x10_i32 | 0x8_i32,
    )?;
    Ok(join_glob_names(&chain))
}

/// Join glob-matched names into an owned buffer, replacing the pre-conversion
/// `static mut` scratch buffer that was grown in place through raw pointer
/// arithmetic. Reproduces make's exact byte production: each name is followed by
/// a space and the final trailing space is dropped (the C code overwrote it with
/// the terminating NUL), so a leading empty name still yields a leading space.
/// `ParsedName::name` already carries the observable bytes with no NUL. Split
/// out so the behavior oracle in tests can exercise it without the filesystem.
fn join_glob_names(chain: &[crate::read::ParsedName]) -> Vec<u8> {
    let mut names = Vec::new();
    for pn in chain {
        names.extend_from_slice(&pn.name);
        names.push(b' ');
    }
    names.pop();
    names
}

#[cfg(test)]
mod string_glob_tests {
    use {super::join_glob_names, crate::read::ParsedName};

    /// Behavior oracle: the pre-conversion accumulation, reproduced faithfully —
    /// grow a scratch buffer, append each name followed by a space, then
    /// overwrite the final space with a NUL — returning the observable bytes (up
    /// to that NUL) that `func_wildcard` copied out. AGENTS.md: keep the original
    /// behavior as a `#[cfg(test)]` oracle and assert the safe version agrees.
    fn join_glob_names_unsafe_oracle(chain: &[ParsedName]) -> Vec<u8> {
        let mut length: usize = 100;
        let mut buf = vec![0u8; length];
        let mut idx: usize = 0;
        for pn in chain {
            let len = pn.name.len();
            if idx + len + 1 > length {
                length += (len + 1) * 2;
                buf.resize(length, 0);
            }
            buf[idx..idx + len].copy_from_slice(&pn.name);
            idx += len;
            buf[idx] = b' ';
            idx += 1;
        }
        if idx == 0 {
            buf[0] = 0;
        } else {
            buf[idx - 1] = 0;
        }
        let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
        buf[..end].to_vec()
    }

    fn pn(name: &[u8]) -> ParsedName {
        ParsedName {
            name: name.to_vec(),
            wait: false,
        }
    }

    #[test]
    fn matches_unsafe_oracle() {
        let cases: &[Vec<ParsedName>] = &[
            vec![],
            vec![pn(b"a")],
            vec![pn(b"foo"), pn(b"bar"), pn(b"baz")],
            // Long enough to force the oracle's scratch buffer to grow.
            vec![pn(&[b'x'; 250]), pn(b"y")],
            // Empty names exercise the leading/interior-space edge cases.
            vec![pn(b""), pn(b"z")],
            vec![pn(b"a"), pn(b""), pn(b"b")],
        ];
        for chain in cases {
            assert_eq!(join_glob_names(chain), join_glob_names_unsafe_oracle(chain));
        }
        // Exact bytes for the common shapes.
        assert_eq!(join_glob_names(&[pn(b"foo"), pn(b"bar")]), b"foo bar");
        assert!(join_glob_names(&[]).is_empty());
    }
}
/// make's `$(patsubst pattern,replacement,text)`.
fn func_patsubst(_name: &[u8], args: &[&[u8]]) -> Vec<u8> {
    let (pattern, pat_pct) = unquote_percent(args[0]);
    let (replace, rep_pct) = unquote_percent(args[1]);
    patsubst_bytes(args[2], &pattern, pat_pct, &replace, rep_pct)
}
/// make's `$(join list1,list2)`: concatenate the i-th word of `list1` with the
/// i-th word of `list2`, for every row up to the longer list, space-separated
/// with no trailing space. A missing word on either side contributes nothing,
/// so `$(join a b,1 2 3)` is `a1 b2 3`. Pure over the two whitespace-token
/// lists, replacing the paired `find_next_token` pointer walks with `tokens`.
fn join_lists(list1: &[u8], list2: &[u8]) -> Vec<u8> {
    // Stream both token iterators once in lockstep, as the C loop did, rather
    // than materializing the word lists.
    let mut it1 = tokens(list1);
    let mut it2 = tokens(list2);
    let mut out = Vec::new();
    loop {
        let (t, p) = (it1.next(), it2.next());
        if t.is_none() && p.is_none() {
            break;
        }
        if let Some(t) = t {
            out.extend_from_slice(t);
        }
        if let Some(p) = p {
            out.extend_from_slice(p);
        }
        out.push(b' ');
    }
    // Drop the trailing separator the C loop trimmed via `o -= 1` (no-op when
    // both lists are empty and nothing was emitted).
    out.pop();
    out
}
fn func_join(
    ctx: &crate::execctx::ExecContext,
    mut o: *mut ::core::ffi::c_char,
    argv: *mut *mut ::core::ffi::c_char,
    _funcname: *const ::core::ffi::c_char,
) -> Result<*mut ::core::ffi::c_char, crate::build_result::BuildError> {
    // A safe `fn` still coerces to the function table's `unsafe fn` pointer; the
    // only unsafe is the FFI at the edges. SAFETY: the dispatcher passes an
    // `argv` of at least `maximum_args` NUL-terminated C strings (`join` has
    // min = max = 2), so `argv[0]`/`argv[1]` are valid.
    let (list1, list2) = unsafe {
        (
            ::core::ffi::CStr::from_ptr(*argv.offset(0_i32 as isize)).to_bytes(),
            ::core::ffi::CStr::from_ptr(*argv.offset(1_i32 as isize)).to_bytes(),
        )
    };
    let joined = join_lists(list1, list2);
    if !joined.is_empty() {
        // SAFETY: `o` is the caller's variable-buffer output cursor and `joined`
        // is a valid byte buffer of the given length.
        o = unsafe {
            variable_buffer_output(
                ctx,
                o,
                joined.as_ptr() as *const ::core::ffi::c_char,
                joined.len() as size_t,
            )
        };
    }
    Ok(o)
}

#[cfg(test)]
mod func_join_tests {
    use super::join_lists;

    /// Tokenize `list` with the actual pre-conversion pointer walk
    /// (`misc::find_next_token`) over a NUL-terminated buffer. Using the *old*
    /// tokenizer — not `tokens` — is what makes the oracle a genuine check: the
    /// test then also proves `tokens` agrees with `find_next_token` for these
    /// inputs, not just that the pairing logic is self-consistent.
    unsafe fn tokens_via_pointer_walk(list: &[u8]) -> Vec<Vec<u8>> {
        let cbuf: Vec<u8> = list.iter().copied().chain(::core::iter::once(0)).collect();
        let mut iter: *const ::core::ffi::c_char = cbuf.as_ptr() as *const ::core::ffi::c_char;
        let mut words = Vec::new();
        loop {
            let mut len: usize = 0;
            let p = crate::misc::find_next_token(&raw mut iter, &raw mut len);
            if p.is_null() {
                break;
            }
            words.push(::core::slice::from_raw_parts(p as *const u8, len).to_vec());
        }
        words
    }

    /// Behavior oracle: the pre-conversion `find_next_token` loop, reproduced
    /// over the two lists tokenized by the old pointer walk — advance each list
    /// independently, emit this row's word1 then word2, append a space while
    /// either side produced a word, and trim the final space. Structurally
    /// mirrors the C control flow (not `join_lists`' streaming form).
    fn join_lists_oracle(list1: &[u8], list2: &[u8]) -> Vec<u8> {
        let w1 = unsafe { tokens_via_pointer_walk(list1) };
        let w2 = unsafe { tokens_via_pointer_walk(list2) };
        let mut out = Vec::new();
        let (mut i1, mut i2) = (0usize, 0usize);
        let mut doneany = false;
        loop {
            let t = w1.get(i1);
            if t.is_some() {
                i1 += 1;
            }
            let p = w2.get(i2);
            if p.is_some() {
                i2 += 1;
            }
            if let Some(t) = t {
                out.extend_from_slice(t);
            }
            if let Some(p) = p {
                out.extend_from_slice(p);
            }
            if t.is_some() || p.is_some() {
                out.push(b' ');
                doneany = true;
            } else {
                break;
            }
        }
        if doneany {
            out.pop();
        }
        out
    }

    #[test]
    fn matches_unsafe_oracle() {
        // `find_next_token` classifies whitespace through the runtime
        // `stopchar_map`; initialize it (as the read/file tests do) so the old
        // pointer walk sees the same blank/newline classes `tokens` uses.
        crate::entry::initialize_stopchar_map();
        let cases: &[(&[u8], &[u8])] = &[
            (b"", b""),
            (b"a", b""),
            (b"", b"1"),
            (b"a b", b"1 2"),
            (b"a b", b"1 2 3"),      // list2 longer
            (b"a b c", b"1 2"),      // list1 longer
            (b"  a   b  ", b"1\t2"), // irregular whitespace
        ];
        for &(l1, l2) in cases {
            assert_eq!(join_lists(l1, l2), join_lists_oracle(l1, l2));
        }
        // Exact bytes for the documented example and the empty case.
        assert_eq!(join_lists(b"a b", b"1 2 3"), b"a1 b2 3");
        assert!(join_lists(b"", b"").is_empty());
    }
}
/// `$(origin NAME)` result text for a variable with the given C
/// `variable_origin` discriminant (`None` for a lookup miss). Mirrors the
/// original C `switch`; `o_invalid` (7) aborts and is handled by the caller
/// before reaching this table, so it never appears here.
fn origin_message(origin: Option<i32>) -> Option<&'static [u8]> {
    match origin {
        None => Some(b"undefined"),
        Some(0) => Some(b"default"),
        Some(1) => Some(b"environment"),
        Some(2) => Some(b"file"),
        Some(3) => Some(b"environment override"),
        Some(4) => Some(b"command line"),
        Some(5) => Some(b"override"),
        Some(6) => Some(b"automatic"),
        Some(_) => None,
    }
}
fn func_origin(
    ctx: &crate::execctx::ExecContext,
    mut o: *mut ::core::ffi::c_char,
    argv: *mut *mut ::core::ffi::c_char,
    mut _funcname: *const ::core::ffi::c_char,
) -> Result<*mut ::core::ffi::c_char, crate::build_result::BuildError> {
    // SAFETY: the dispatcher passes an `argv` of at least `maximum_args`
    // NUL-terminated C strings (`origin` has min = max = 1), so `argv[0]`
    // and its `strlen` are valid inputs to `lookup_variable`.
    let v: *mut variable = unsafe {
        lookup_variable(
            ctx,
            *argv.offset(0_i32 as isize),
            strlen(*argv.offset(0_i32 as isize)) as size_t,
        )
    }?;
    let origin = if v.is_null() {
        None
    } else {
        // SAFETY: `v` is non-null, so it's a valid pointer to a live
        // `variable` returned by `lookup_variable`.
        Some(unsafe { (*v).origin() as i32 })
    };
    // o_invalid: never stored on a live variable (the C original aborts here).
    if origin == Some(7) {
        unreachable!("variable has the invalid origin");
    }
    if let Some(msg) = origin_message(origin) {
        // SAFETY: `o` is the caller's variable-buffer output cursor and
        // `msg` is a valid byte buffer of the given length.
        o = unsafe {
            variable_buffer_output(
                ctx,
                o,
                msg.as_ptr() as *const ::core::ffi::c_char,
                msg.len() as size_t,
            )
        };
    }
    Ok(o)
}
/// `$(flavor NAME)` result text: `None` for a lookup miss, `Some(true)`/
/// `Some(false)` for a recursively/simply expanded variable.
fn flavor_message(recursive: Option<bool>) -> &'static [u8] {
    match recursive {
        None => b"undefined",
        Some(true) => b"recursive",
        Some(false) => b"simple",
    }
}
fn func_flavor(
    ctx: &crate::execctx::ExecContext,
    mut o: *mut ::core::ffi::c_char,
    argv: *mut *mut ::core::ffi::c_char,
    mut _funcname: *const ::core::ffi::c_char,
) -> Result<*mut ::core::ffi::c_char, crate::build_result::BuildError> {
    // SAFETY: as in `func_origin`, `argv[0]` is a valid NUL-terminated
    // string owned by the dispatcher for the call's duration.
    let v: *mut variable = unsafe {
        lookup_variable(
            ctx,
            *argv.offset(0_i32 as isize),
            strlen(*argv.offset(0_i32 as isize)) as size_t,
        )
    }?;
    let recursive = if v.is_null() {
        None
    } else {
        // SAFETY: `v` is non-null, so it's a valid pointer to a live
        // `variable` returned by `lookup_variable`.
        Some(unsafe { (*v).recursive() != 0 })
    };
    let msg = flavor_message(recursive);
    // SAFETY: `o` is the caller's variable-buffer output cursor and `msg`
    // is a valid byte buffer of the given length.
    o = unsafe {
        variable_buffer_output(
            ctx,
            o,
            msg.as_ptr() as *const ::core::ffi::c_char,
            msg.len() as size_t,
        )
    };
    Ok(o)
}

#[cfg(test)]
mod func_origin_flavor_tests {
    // Since #442 the raw-ABI handlers return `Result`, while the verbatim-C
    // oracles they are compared against still return the bare output cursor
    // (AGENTS.md rule 3 keeps those byte-identical to the translated source).
    // These shims bridge the two shapes. Every input this harness drives is a
    // valid, non-fatal one — the rejection paths are covered separately — so
    // `Ok` is the only reachable arm.
    unsafe fn func_origin_checked(
        ctx: &crate::execctx::ExecContext,
        o: *mut c_char,
        argv: *mut *mut c_char,
        name: *const c_char,
    ) -> *mut c_char {
        super::func_origin(ctx, o, argv, name).expect("harness drives only valid inputs")
    }
    unsafe fn func_flavor_checked(
        ctx: &crate::execctx::ExecContext,
        o: *mut c_char,
        argv: *mut *mut c_char,
        name: *const c_char,
    ) -> *mut c_char {
        super::func_flavor(ctx, o, argv, name).expect("harness drives only valid inputs")
    }
    use {
        super::{
            define_variable_in_set, flavor_message, lookup_variable, o_override, origin_message,
            size_t, strlen, variable, variable_buffer_output, variable_origin,
        },
        crate::expand::{VARIABLE_BUFFER_TEST_LOCK, initialize_variable_output},
        std::ffi::{CString, c_char},
    };
    #[test]
    fn origin_message_matches_c_switch() {
        assert_eq!(origin_message(None), Some(&b"undefined"[..]));
        assert_eq!(origin_message(Some(0)), Some(&b"default"[..]));
        assert_eq!(origin_message(Some(1)), Some(&b"environment"[..]));
        assert_eq!(origin_message(Some(2)), Some(&b"file"[..]));
        assert_eq!(origin_message(Some(3)), Some(&b"environment override"[..]));
        assert_eq!(origin_message(Some(4)), Some(&b"command line"[..]));
        assert_eq!(origin_message(Some(5)), Some(&b"override"[..]));
        assert_eq!(origin_message(Some(6)), Some(&b"automatic"[..]));
        // `o_invalid` (7) is rejected by the caller (`unreachable!`) before
        // reaching this table; any other out-of-range value is the C
        // switch's silent-no-output default.
        assert_eq!(origin_message(Some(8)), None);
        assert_eq!(origin_message(Some(-1)), None);
    }

    #[test]
    fn flavor_message_matches_c_if_chain() {
        assert_eq!(flavor_message(None), b"undefined");
        assert_eq!(flavor_message(Some(true)), b"recursive");
        assert_eq!(flavor_message(Some(false)), b"simple");
    }

    // AGENTS.md rule #3: the pre-conversion `unsafe` bodies of `func_origin`
    // and `func_flavor` are preserved verbatim below (renamed
    // `*_unsafe_oracle`) and driven through the real variable-output buffer
    // alongside the converted safe handlers, asserting byte-identical output.

    unsafe fn func_origin_unsafe_oracle(
        ctx: &crate::execctx::ExecContext,
        mut o: *mut c_char,
        argv: *mut *mut c_char,
        mut _funcname: *const c_char,
    ) -> *mut c_char {
        // The oracle keeps the original diverging behaviour so it stays
        // faithful to the translated source (AGENTS.md rule 3).
        let v: *mut variable = lookup_variable(
            ctx,
            *argv.offset(0_i32 as isize),
            strlen(*argv.offset(0_i32 as isize)) as size_t,
        ).unwrap_or_else(|e| crate::output::exit_on_err(e));
        if v.is_null() {
            o = variable_buffer_output(ctx, o, b"undefined\0" as *const u8 as *const c_char, 9);
        } else {
            match (*v).origin() as i32 {
                // o_invalid: never stored on a live variable.
                7 => unreachable!("variable has the invalid origin"),
                0 => {
                    o = variable_buffer_output(
                        ctx,
                        o,
                        b"default\0" as *const u8 as *const c_char,
                        7,
                    );
                }
                1 => {
                    o = variable_buffer_output(
                        ctx,
                        o,
                        b"environment\0" as *const u8 as *const c_char,
                        11,
                    );
                }
                2 => {
                    o = variable_buffer_output(ctx, o, b"file\0" as *const u8 as *const c_char, 4);
                }
                3 => {
                    o = variable_buffer_output(
                        ctx,
                        o,
                        b"environment override\0" as *const u8 as *const c_char,
                        20,
                    );
                }
                4 => {
                    o = variable_buffer_output(
                        ctx,
                        o,
                        b"command line\0" as *const u8 as *const c_char,
                        12,
                    );
                }
                5 => {
                    o = variable_buffer_output(
                        ctx,
                        o,
                        b"override\0" as *const u8 as *const c_char,
                        8,
                    );
                }
                6 => {
                    o = variable_buffer_output(
                        ctx,
                        o,
                        b"automatic\0" as *const u8 as *const c_char,
                        9,
                    );
                }
                _ => {}
            }
        }
        o
    }

    unsafe fn func_flavor_unsafe_oracle(
        ctx: &crate::execctx::ExecContext,
        mut o: *mut c_char,
        argv: *mut *mut c_char,
        mut _funcname: *const c_char,
    ) -> *mut c_char {
        // The oracle keeps the original diverging behaviour so it stays
        // faithful to the translated source (AGENTS.md rule 3).
        let v: *mut variable = lookup_variable(
            ctx,
            *argv.offset(0_i32 as isize),
            strlen(*argv.offset(0_i32 as isize)) as size_t,
        ).unwrap_or_else(|e| crate::output::exit_on_err(e));
        if v.is_null() {
            o = variable_buffer_output(ctx, o, b"undefined\0" as *const u8 as *const c_char, 9);
        } else if (*v).recursive() != 0 {
            o = variable_buffer_output(ctx, o, b"recursive\0" as *const u8 as *const c_char, 9);
        } else {
            o = variable_buffer_output(ctx, o, b"simple\0" as *const u8 as *const c_char, 6);
        }
        o
    }

    type Handler = unsafe fn(
        &crate::execctx::ExecContext,
        *mut c_char,
        *mut *mut c_char,
        *const c_char,
    ) -> *mut c_char;

    /// Optionally define `name` in the global variable set with the given
    /// origin/recursive flag, drive `handler` with `argv = [name]` through a
    /// freshly initialized variable-output buffer, and return the bytes
    /// written. Undefines the variable again afterward.
    unsafe fn emit(
        handler: Handler,
        name: &[u8],
        origin: Option<(variable_origin, bool)>,
    ) -> Vec<u8> {
        let _buf_g = VARIABLE_BUFFER_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        // `define_variable_in_set` reads `env_overrides()`, which needs a
        // thread-local `Options` installed (there's no `main`-driven startup
        // in a unit-test binary).
        let ctx = crate::execctx::ExecContext::default();
        // `ctx.variable_globals.global_variable_set`'s hash table has no
        // `main`-driven startup in a unit-test binary; initialize it here so
        // `lookup_variable`'s `hash_find_item` has a valid table to probe,
        // even for the lookup-miss (`origin: None`) case. `ctx` is fresh per
        // call now (no longer a process global), so no serialization lock is
        // needed for this anymore.
        crate::variable::init_hash_global_variable_set(&ctx);
        let cname = CString::new(name).unwrap();
        let cvalue = CString::new("v").unwrap();
        if let Some((org, recursive)) = origin {
            define_variable_in_set(
                &ctx,
                cname.as_ptr(),
                name.len() as size_t,
                cvalue.as_ptr(),
                org,
                recursive as i32,
                ::core::ptr::null_mut(),
                ::core::ptr::null(),
            ).expect("test fixture defines a well-formed name");
        }
        let mut argv: [*mut c_char; 2] = [cname.as_ptr() as *mut c_char, ::core::ptr::null_mut()];
        let fname = CString::new("f").unwrap();
        let start = initialize_variable_output(&ctx);
        let end = handler(&ctx, start, argv.as_mut_ptr(), fname.as_ptr());
        // `variable_buffer_output` may `xrealloc` and move the global buffer,
        // so measure the written span from the current base rather than the
        // possibly-stale `start`.
        let base = ctx.variable_buffer.ptr();
        assert!(!base.is_null());
        let len = end.offset_from(base);
        assert!(len >= 0, "output cursor moved before the buffer start");
        let out = ::core::slice::from_raw_parts(base as *const u8, len as usize).to_vec();
        if origin.is_some() {
            crate::variable::undefine_variable_in_set(
                &ctx,
                ::core::ptr::null(),
                cname.as_ptr(),
                name.len() as size_t,
                o_override,
                ::core::ptr::null_mut(),
            ).expect("test fixture defines a well-formed name");
        }
        out
    }

    /// Compare the safe handler against the verbatim unsafe oracle for a
    /// representative sample of origin/recursive states: a lookup miss, a
    /// plain file-defined variable (recursive and simple), and an
    /// `override`-origin variable — covering the lookup-miss path, the
    /// common case, and the high end of the origin table below `o_invalid`.
    fn assert_matches(
        safe: Handler,
        oracle: Handler,
        name: &[u8],
        origin: Option<(variable_origin, bool)>,
    ) {
        let got = unsafe { emit(safe, name, origin) };
        let want = unsafe { emit(oracle, name, origin) };
        assert_eq!(
            got, want,
            "safe vs unsafe oracle diverged for name {name:?}, origin {origin:?}"
        );
    }

    #[test]
    fn func_origin_matches_unsafe_oracle() {
        assert_matches(
            func_origin_checked,
            func_origin_unsafe_oracle,
            b"CODEX_ORACLE_UNDEFINED",
            None,
        );
        assert_matches(
            func_origin_checked,
            func_origin_unsafe_oracle,
            b"CODEX_ORACLE_FILE",
            Some((super::o_file, true)),
        );
        assert_matches(
            func_origin_checked,
            func_origin_unsafe_oracle,
            b"CODEX_ORACLE_OVERRIDE",
            Some((super::o_override, true)),
        );
    }

    #[test]
    fn func_flavor_matches_unsafe_oracle() {
        assert_matches(
            func_flavor_checked,
            func_flavor_unsafe_oracle,
            b"CODEX_ORACLE_UNDEFINED_2",
            None,
        );
        assert_matches(
            func_flavor_checked,
            func_flavor_unsafe_oracle,
            b"CODEX_ORACLE_RECURSIVE",
            Some((super::o_file, true)),
        );
        assert_matches(
            func_flavor_checked,
            func_flavor_unsafe_oracle,
            b"CODEX_ORACLE_SIMPLE",
            Some((super::o_file, false)),
        );
    }
}

/// `$(notdir ...)` / `$(suffix ...)`: for each whitespace-separated word, keep
/// the tail after the last directory separator (`notdir`) or the extension from
/// the last `.` (`suffix`), space-separated with no trailing space. `suffix`
/// contributes nothing for a word with no `.`; `notdir` echoes a word with no
/// separator. Mirrors the C loop's emit-space-then-`o -= 1` via `pop()`.
fn notdir_suffix_result(list: &[u8], is_suffix: bool) -> Vec<u8> {
    let stop: i32 = MAP_DIRSEP | if is_suffix { MAP_DOT } else { 0 };
    let mut out = Vec::new();
    for tok in tokens(list) {
        match tok.iter().rposition(|&c| stop_set(c, stop)) {
            Some(pos) => {
                if !is_suffix {
                    out.extend_from_slice(&tok[pos + 1..]);
                } else if tok[pos] != b'.' {
                    // A separator with no extension: `$(suffix)` emits nothing.
                    continue;
                } else {
                    out.extend_from_slice(&tok[pos..]);
                }
                out.push(b' ');
            }
            None => {
                if !is_suffix {
                    out.extend_from_slice(tok);
                    out.push(b' ');
                }
            }
        }
    }
    out.pop();
    out
}
fn func_notdir_suffix(name: &[u8], args: &[&[u8]]) -> Vec<u8> {
    // Classify the list-trimming function (`notdir`/`suffix`) through the typed
    // AST layer instead of switching on the raw first byte of the name.
    let is_suffix = matches!(
        crate::parser::NotdirSuffix::from_funcname(name),
        Some(crate::parser::NotdirSuffix::Suffix)
    );
    notdir_suffix_result(args[0], is_suffix)
}
/// `$(basename ...)` / `$(dir ...)`: for each whitespace-separated word, keep
/// the stem before the last `.` (`basename`) or the directory prefix through the
/// last separator (`dir`), space-separated with no trailing space. A `basename`
/// word with no `.` echoes whole; a `dir` word with no separator becomes `./`.
/// Every word contributes, so the C loop's emit-space-then-`o -= 1` is a `pop()`.
fn basename_dir_result(list: &[u8], is_basename: bool) -> Vec<u8> {
    let is_dir = !is_basename;
    let stop: i32 = MAP_DIRSEP | (if is_basename { MAP_DOT } else { 0 }) | MAP_NUL;
    let mut out = Vec::new();
    for tok in tokens(list) {
        match tok.iter().rposition(|&c| stop_set(c, stop)) {
            // Keep the directory part, including the separator.
            Some(pos) if is_dir => out.extend_from_slice(&tok[..pos + 1]),
            // $(basename): drop the extension from the last '.'.
            Some(pos) if tok[pos] == b'.' => out.extend_from_slice(&tok[..pos]),
            _ if is_dir => out.extend_from_slice(b"./"),
            _ => out.extend_from_slice(tok),
        }
        out.push(b' ');
    }
    out.pop();
    out
}
fn func_basename_dir(name: &[u8], args: &[&[u8]]) -> Vec<u8> {
    // Classify the path-component function (`basename`/`dir`) through the typed
    // AST layer instead of switching on the raw first byte of the name.
    let is_basename = matches!(
        crate::parser::BasenameDir::from_funcname(name),
        Some(crate::parser::BasenameDir::Basename)
    );
    basename_dir_result(args[0], is_basename)
}
/// `$(addprefix fix,list)` / `$(addsuffix fix,list)`: attach `fix` to each
/// whitespace-separated word of `list` — on the front for `addprefix`, the back
/// for `addsuffix` — space-separated with no trailing space. Mirrors the C
/// loop's emit-space-then-`o -= 1` via `pop()` (every word contributes).
fn addprefix_addsuffix_result(fix: &[u8], list: &[u8], is_addprefix: bool) -> Vec<u8> {
    let mut out = Vec::new();
    for tok in tokens(list) {
        if is_addprefix {
            out.extend_from_slice(fix);
        }
        out.extend_from_slice(tok);
        if !is_addprefix {
            out.extend_from_slice(fix);
        }
        out.push(b' ');
    }
    out.pop();
    out
}
fn func_addsuffix_addprefix(name: &[u8], args: &[&[u8]]) -> Vec<u8> {
    // Classify the affix function (`addprefix`/`addsuffix`) through the typed
    // AST layer instead of switching on the raw fourth byte of the name.
    let is_addprefix = matches!(
        crate::parser::AddprefixAddsuffix::from_funcname(name),
        Some(crate::parser::AddprefixAddsuffix::Addprefix)
    );
    addprefix_addsuffix_result(args[0], args[1], is_addprefix)
}
/// make's `$(subst from,to,text)`: replace every occurrence of `from` in `text`.
fn func_subst(_name: &[u8], args: &[&[u8]]) -> Vec<u8> {
    subst_bytes(args[2], args[0], args[1], false)
}
/// Iterate the whitespace-separated tokens of `s`, matching make's
/// `find_next_token`/`next_token`/`end_of_token`: each token is a maximal run
/// of bytes that are not in `MAP_SPACE`. Pure: borrows the byte view and
/// yields sub-slices in order.
fn tokens(s: &[u8]) -> impl DoubleEndedIterator<Item = &[u8]> {
    s.split(|&b| is_map_space(b)).filter(|w| !w.is_empty())
}

/// Return the sub-slice of `s` spanning words `start..=stop` (1-based,
/// whitespace-separated), preserving the original separators between them —
/// the semantics of `$(wordlist start,stop,s)`. `stop` is clamped to the last
/// word. Returns `None` when `stop < start` or there are fewer than `start`
/// words. Pure: scans byte indices, no pointer arithmetic.
fn word_span(s: &[u8], start: usize, stop: usize) -> Option<&[u8]> {
    if start == 0 || stop < start {
        return None;
    }
    let mut begin = None;
    let mut end = 0;
    let mut word = 0usize;
    let mut i = 0;
    while i < s.len() {
        if is_map_space(s[i]) {
            i += 1;
            continue;
        }
        word += 1;
        let ws = i;
        while i < s.len() && !is_map_space(s[i]) {
            i += 1;
        }
        if word == start {
            begin = Some(ws);
        }
        if word >= start {
            end = i; // end of the latest word within [start, stop]
        }
        if word >= stop {
            break;
        }
    }
    begin.map(|b| &s[b..end])
}

fn func_firstword(_name: &[u8], args: &[&[u8]]) -> Vec<u8> {
    tokens(args[0]).next().unwrap_or_default().to_vec()
}
fn func_lastword(_name: &[u8], args: &[&[u8]]) -> Vec<u8> {
    tokens(args[0]).next_back().unwrap_or_default().to_vec()
}
fn func_words(_name: &[u8], args: &[&[u8]]) -> Vec<u8> {
    // Format the count in decimal in Rust rather than through `sprintf` into a
    // stack buffer. Narrow to `c_uint` first so the bytes match the C
    // `sprintf("%u", (unsigned)count)` across the whole domain — including the
    // (absurd) case of more than `u32::MAX` words, where C wraps to 32 bits.
    (tokens(args[0]).count() as ::core::ffi::c_uint)
        .to_string()
        .into_bytes()
}
#[cfg(test)]
mod word_family_tests {
    //! AGENTS.md rule #3: the pre-conversion `unsafe` bodies of `func_firstword`,
    //! `func_lastword` and `func_words` are preserved verbatim below as
    //! `*_unsafe_oracle` and driven through the real variable-output buffer
    //! alongside the converted safe handlers, asserting byte-identical output.
    //! For `func_words` this cross-checks `u32::to_string` against the original
    //! `sprintf("%u")`.
    use {
        super::{SafeFunc, func_firstword, func_lastword, func_words, size_t, tokens},
        crate::{
            entry::initialize_stopchar_map,
            expand::{VARIABLE_BUFFER_TEST_LOCK, initialize_variable_output},
        },
        std::ffi::{CString, c_char},
    };

    type Handler = unsafe fn(
        &crate::execctx::ExecContext,
        *mut c_char,
        *mut *mut c_char,
        *const c_char,
    ) -> *mut c_char;

    unsafe fn func_firstword_unsafe_oracle(
        ctx: &crate::execctx::ExecContext,
        mut o: *mut c_char,
        argv: *mut *mut c_char,
        mut _funcname: *const c_char,
    ) -> *mut c_char {
        let bytes = ::core::ffi::CStr::from_ptr(*argv.offset(0_i32 as isize)).to_bytes();
        if let Some(w) = tokens(bytes).next() {
            o = super::variable_buffer_output(
                ctx,
                o,
                w.as_ptr() as *const c_char,
                w.len() as size_t,
            );
        }
        o
    }

    unsafe fn func_lastword_unsafe_oracle(
        ctx: &crate::execctx::ExecContext,
        mut o: *mut c_char,
        argv: *mut *mut c_char,
        mut _funcname: *const c_char,
    ) -> *mut c_char {
        let bytes = ::core::ffi::CStr::from_ptr(*argv.offset(0_i32 as isize)).to_bytes();
        if let Some(w) = tokens(bytes).next_back() {
            o = super::variable_buffer_output(
                ctx,
                o,
                w.as_ptr() as *const c_char,
                w.len() as size_t,
            );
        }
        o
    }

    unsafe fn func_words_unsafe_oracle(
        ctx: &crate::execctx::ExecContext,
        mut o: *mut c_char,
        argv: *mut *mut c_char,
        mut _funcname: *const c_char,
    ) -> *mut c_char {
        let bytes = ::core::ffi::CStr::from_ptr(*argv.offset(0_i32 as isize)).to_bytes();
        let i = tokens(bytes).count() as ::core::ffi::c_uint;
        let mut buf: [c_char; 22] = [0; 22];
        o = super::variable_buffer_output(
            ctx,
            o,
            &raw mut buf as *mut c_char,
            super::sprintf(
                &raw mut buf as *mut c_char,
                b"%u\0" as *const u8 as *const c_char,
                i,
            ) as size_t,
        );
        o
    }

    /// Drive `handler` with a single argument through a freshly initialized
    /// variable-output buffer and return the bytes it wrote (`[start, end)`).
    unsafe fn emit(handler: Handler, arg: &[u8]) -> Vec<u8> {
        let _g = VARIABLE_BUFFER_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        initialize_stopchar_map();
        let cstr = CString::new(arg).unwrap();
        let mut argv: [*mut c_char; 2] = [cstr.as_ptr() as *mut c_char, ::core::ptr::null_mut()];
        let name = CString::new("f").unwrap();
        let ctx = crate::execctx::ExecContext::default();
        let start = initialize_variable_output(&ctx);
        let end = handler(&ctx, start, argv.as_mut_ptr(), name.as_ptr());
        // `variable_buffer_output` may `xrealloc` and move the buffer, so
        // `start` can be stale after the call. Measure the written span from the
        // current base (`ctx.variable_buffer`), which `end` is guaranteed to
        // point into, rather than the possibly-freed `start`.
        let base = ctx.variable_buffer.ptr();
        assert!(!base.is_null());
        let len = end.offset_from(base);
        assert!(len >= 0, "output cursor moved before the buffer start");
        let out = ::core::slice::from_raw_parts(base as *const u8, len as usize).to_vec();
        drop(cstr);
        out
    }

    /// Compare the safe handler — called directly, since it returns its owned
    /// result — against the verbatim `unsafe` oracle driven through the buffer.
    fn assert_matches(safe: SafeFunc, oracle: Handler, arg: &[u8]) {
        let got = safe(b"f", &[arg]);
        let want = unsafe { emit(oracle, arg) };
        assert_eq!(
            got, want,
            "safe vs unsafe oracle diverged for input {arg:?}"
        );
    }

    const CASES: &[&[u8]] = &[b"", b"   ", b"a", b"a b c", b"  a   b  ", b"a\tb\nc"];

    #[test]
    fn func_firstword_matches_unsafe_oracle() {
        initialize_stopchar_map();
        for &c in CASES {
            assert_matches(func_firstword, func_firstword_unsafe_oracle, c);
        }
        assert_eq!(func_firstword(b"f", &[b"  a b c "]), b"a");
        assert!(func_firstword(b"f", &[b"   "]).is_empty());
    }

    #[test]
    fn func_lastword_matches_unsafe_oracle() {
        initialize_stopchar_map();
        for &c in CASES {
            assert_matches(func_lastword, func_lastword_unsafe_oracle, c);
        }
        assert_eq!(func_lastword(b"f", &[b"  a b c "]), b"c");
        assert!(func_lastword(b"f", &[b"   "]).is_empty());
    }

    #[test]
    fn func_words_matches_unsafe_oracle() {
        initialize_stopchar_map();
        for &c in CASES {
            assert_matches(func_words, func_words_unsafe_oracle, c);
        }
        // Decimal count, matching sprintf("%u").
        assert_eq!(func_words(b"f", &[b"a b c"]), b"3");
        assert_eq!(func_words(b"f", &[b"   "]), b"0");
    }
}
#[cfg(test)]
mod path_family_tests {
    //! AGENTS.md rule #3: the pre-conversion `unsafe` bodies of
    //! `func_notdir_suffix` and `func_basename_dir` — which tokenized with the
    //! raw `find_next_token` pointer walk and emitted directly into the variable
    //! buffer with a trailing-space-then-`o -= 1` fixup — are preserved verbatim
    //! below as `*_unsafe_oracle` and driven through the real variable-output
    //! buffer alongside the converted safe handlers, asserting byte-identical
    //! output for both `notdir`/`suffix` and `basename`/`dir`.
    use {
        super::{
            MAP_DIRSEP, MAP_DOT, MAP_NUL, SafeFunc, find_next_token, func_basename_dir,
            func_notdir_suffix, size_t, stop_set, variable_buffer_output,
        },
        crate::{
            entry::initialize_stopchar_map,
            expand::{VARIABLE_BUFFER_TEST_LOCK, initialize_variable_output},
        },
        std::ffi::{CString, c_char},
    };

    type Handler = unsafe fn(
        &crate::execctx::ExecContext,
        *mut c_char,
        *mut *mut c_char,
        *const c_char,
    ) -> *mut c_char;

    unsafe fn func_notdir_suffix_unsafe_oracle(
        ctx: &crate::execctx::ExecContext,
        mut o: *mut c_char,
        argv: *mut *mut c_char,
        funcname: *const c_char,
    ) -> *mut c_char {
        let mut list_iterator: *const c_char = *argv.offset(0_i32 as isize);
        let mut p2: *const c_char;
        let mut doneany: i32 = 0;
        let mut len: size_t = 0;
        let is_suffix: i32 = matches!(
            crate::parser::NotdirSuffix::from_funcname(
                ::std::ffi::CStr::from_ptr(funcname).to_bytes()
            ),
            Some(crate::parser::NotdirSuffix::Suffix)
        ) as i32;
        let is_notdir: i32 = (is_suffix == 0) as i32;
        let stop: i32 = MAP_DIRSEP | (if is_suffix != 0 { MAP_DOT } else { 0 });
        loop {
            p2 = find_next_token(&raw mut list_iterator, &raw mut len);
            if p2.is_null() {
                break;
            }
            let tok = ::core::slice::from_raw_parts(p2 as *const u8, len as usize);
            match tok.iter().rposition(|&c| stop_set(c, stop)) {
                Some(pos) => {
                    if is_notdir != 0 {
                        o = variable_buffer_output(
                            ctx,
                            o,
                            tok[pos + 1..].as_ptr() as *const c_char,
                            (tok.len() - pos - 1) as size_t,
                        );
                    } else if tok[pos] != b'.' {
                        continue;
                    } else {
                        o = variable_buffer_output(
                            ctx,
                            o,
                            tok[pos..].as_ptr() as *const c_char,
                            (tok.len() - pos) as size_t,
                        );
                    }
                    o = variable_buffer_output(ctx, o, b" \0" as *const u8 as *const c_char, 1);
                    doneany = 1;
                }
                None => {
                    if is_notdir != 0 {
                        o = variable_buffer_output(ctx, o, p2, len);
                        o = variable_buffer_output(ctx, o, b" \0" as *const u8 as *const c_char, 1);
                        doneany = 1;
                    }
                }
            }
        }
        if doneany != 0 {
            o = o.offset(-1_i32 as isize);
        }
        o
    }

    unsafe fn func_basename_dir_unsafe_oracle(
        ctx: &crate::execctx::ExecContext,
        mut o: *mut c_char,
        argv: *mut *mut c_char,
        funcname: *const c_char,
    ) -> *mut c_char {
        let mut p3: *const c_char = *argv.offset(0_i32 as isize);
        let mut p2: *const c_char;
        let mut doneany: i32 = 0;
        let mut len: size_t = 0;
        let is_basename: i32 = matches!(
            crate::parser::BasenameDir::from_funcname(
                ::std::ffi::CStr::from_ptr(funcname).to_bytes()
            ),
            Some(crate::parser::BasenameDir::Basename)
        ) as i32;
        let is_dir: i32 = (is_basename == 0) as i32;
        let stop: i32 = MAP_DIRSEP | (if is_basename != 0 { MAP_DOT } else { 0 }) | MAP_NUL;
        loop {
            p2 = find_next_token(&raw mut p3, &raw mut len);
            if p2.is_null() {
                break;
            }
            let tok = ::core::slice::from_raw_parts(p2 as *const u8, len as usize);
            match tok.iter().rposition(|&c| stop_set(c, stop)) {
                Some(pos) if is_dir != 0 => {
                    o = variable_buffer_output(ctx, o, p2, (pos + 1) as size_t);
                }
                Some(pos) if tok[pos] == b'.' => {
                    o = variable_buffer_output(ctx, o, p2, pos as size_t);
                }
                _ if is_dir != 0 => {
                    o = variable_buffer_output(ctx, o, b"./\0" as *const u8 as *const c_char, 2);
                }
                _ => {
                    o = variable_buffer_output(ctx, o, p2, len);
                }
            }
            o = variable_buffer_output(ctx, o, b" \0" as *const u8 as *const c_char, 1);
            doneany = 1;
        }
        if doneany != 0 {
            o = o.offset(-1_i32 as isize);
        }
        o
    }

    /// Drive `handler` with a single argument and a real function name through a
    /// freshly initialized variable-output buffer and return the bytes it wrote.
    unsafe fn emit(handler: Handler, funcname: &[u8], arg: &[u8]) -> Vec<u8> {
        let _g = VARIABLE_BUFFER_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        initialize_stopchar_map();
        let cstr = CString::new(arg).unwrap();
        let mut argv: [*mut c_char; 2] = [cstr.as_ptr() as *mut c_char, ::core::ptr::null_mut()];
        let name = CString::new(funcname).unwrap();
        let ctx = crate::execctx::ExecContext::default();
        let start = initialize_variable_output(&ctx);
        let end = handler(&ctx, start, argv.as_mut_ptr(), name.as_ptr());
        // `variable_buffer_output` may `xrealloc` and move the buffer, so
        // measure the span from the current base rather than the stale `start`.
        let base = ctx.variable_buffer.ptr();
        assert!(!base.is_null());
        let len = end.offset_from(base);
        assert!(len >= 0, "output cursor moved before the buffer start");
        let out = ::core::slice::from_raw_parts(base as *const u8, len as usize).to_vec();
        drop(cstr);
        out
    }

    /// Compare the safe handler — called directly, since it returns its owned
    /// result — against the verbatim `unsafe` oracle driven through the buffer.
    fn assert_matches(safe: SafeFunc, oracle: Handler, funcname: &[u8], arg: &[u8]) {
        let got = safe(funcname, &[arg]);
        let want = unsafe { emit(oracle, funcname, arg) };
        assert_eq!(
            got, want,
            "safe vs unsafe oracle diverged for {funcname:?} input {arg:?}"
        );
    }

    const CASES: &[&[u8]] = &[
        b"",
        b"   ",
        b"a",
        b"a b c",
        b"  a   b  ",
        b"a\tb\nc",
        b"src/foo.c",
        b"src/foo.c bar.h baz",
        b"/a/b/c.tar.gz",
        b"noext",
        b"dir/.hidden",
        b"a.b/c d.e/f.g",
        b"./x ../y",
        b"trailing/",
    ];

    #[test]
    fn func_notdir_suffix_matches_unsafe_oracle() {
        initialize_stopchar_map();
        for &c in CASES {
            assert_matches(
                func_notdir_suffix,
                func_notdir_suffix_unsafe_oracle,
                b"notdir",
                c,
            );
            assert_matches(
                func_notdir_suffix,
                func_notdir_suffix_unsafe_oracle,
                b"suffix",
                c,
            );
        }
        assert_eq!(
            func_notdir_suffix(b"notdir", &[b"src/foo.c bar"]),
            b"foo.c bar"
        );
        assert_eq!(
            func_notdir_suffix(b"suffix", &[b"src/foo.c bar.h noext"]),
            b".c .h"
        );
    }

    #[test]
    fn func_basename_dir_matches_unsafe_oracle() {
        initialize_stopchar_map();
        for &c in CASES {
            assert_matches(
                func_basename_dir,
                func_basename_dir_unsafe_oracle,
                b"basename",
                c,
            );
            assert_matches(
                func_basename_dir,
                func_basename_dir_unsafe_oracle,
                b"dir",
                c,
            );
        }
        assert_eq!(
            func_basename_dir(b"basename", &[b"src/foo.c bar"]),
            b"src/foo bar"
        );
        assert_eq!(func_basename_dir(b"dir", &[b"src/foo.c noext"]), b"src/ ./");
    }
}
#[cfg(test)]
mod affix_tests {
    //! AGENTS.md rule #3: the pre-conversion `unsafe` body of
    //! `func_addsuffix_addprefix` — which tokenized `list` (argv[1]) with the raw
    //! `find_next_token` pointer walk and emitted the fixed affix (argv[0]) plus
    //! each word directly into the variable buffer with a trailing-space-then-
    //! `o -= 1` fixup — is preserved verbatim below as `*_unsafe_oracle` and
    //! driven through the real variable-output buffer alongside the converted
    //! safe handler, asserting byte-identical output for both addprefix/addsuffix.
    use {
        super::{
            SafeFunc, find_next_token, func_addsuffix_addprefix, size_t, strlen,
            variable_buffer_output,
        },
        crate::{
            entry::initialize_stopchar_map,
            expand::{VARIABLE_BUFFER_TEST_LOCK, initialize_variable_output},
        },
        std::ffi::{CString, c_char},
    };

    type Handler = unsafe fn(
        &crate::execctx::ExecContext,
        *mut c_char,
        *mut *mut c_char,
        *const c_char,
    ) -> *mut c_char;

    unsafe fn func_addsuffix_addprefix_unsafe_oracle(
        ctx: &crate::execctx::ExecContext,
        mut o: *mut c_char,
        argv: *mut *mut c_char,
        funcname: *const c_char,
    ) -> *mut c_char {
        let fixlen: size_t = strlen(*argv.offset(0_i32 as isize)) as size_t;
        let mut list_iterator: *const c_char = *argv.offset(1_i32 as isize);
        let is_addprefix: i32 = (*funcname.offset(3_i32 as isize) as i32 == 'p' as i32) as i32;
        let is_addsuffix: i32 = (is_addprefix == 0) as i32;
        let mut doneany: i32 = 0;
        let mut p: *const c_char;
        let mut len: size_t = 0;
        loop {
            p = find_next_token(&raw mut list_iterator, &raw mut len);
            if p.is_null() {
                break;
            }
            if is_addprefix != 0 {
                o = variable_buffer_output(ctx, o, *argv.offset(0_i32 as isize), fixlen);
            }
            o = variable_buffer_output(ctx, o, p, len);
            if is_addsuffix != 0 {
                o = variable_buffer_output(ctx, o, *argv.offset(0_i32 as isize), fixlen);
            }
            o = variable_buffer_output(ctx, o, b" \0" as *const u8 as *const c_char, 1);
            doneany = 1;
        }
        if doneany != 0 {
            o = o.offset(-1_i32 as isize);
        }
        o
    }

    /// Drive `handler` with a fixed affix (argv[0]) and a list (argv[1]) plus a
    /// real function name through a freshly initialized variable-output buffer
    /// and return the bytes it wrote.
    unsafe fn emit(handler: Handler, funcname: &[u8], fix: &[u8], list: &[u8]) -> Vec<u8> {
        let _g = VARIABLE_BUFFER_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        initialize_stopchar_map();
        let fix_c = CString::new(fix).unwrap();
        let list_c = CString::new(list).unwrap();
        let mut argv: [*mut c_char; 3] = [
            fix_c.as_ptr() as *mut c_char,
            list_c.as_ptr() as *mut c_char,
            ::core::ptr::null_mut(),
        ];
        let name = CString::new(funcname).unwrap();
        let ctx = crate::execctx::ExecContext::default();
        let start = initialize_variable_output(&ctx);
        let end = handler(&ctx, start, argv.as_mut_ptr(), name.as_ptr());
        // `variable_buffer_output` may `xrealloc` and move the buffer, so
        // measure the span from the current base rather than the stale `start`.
        let base = ctx.variable_buffer.ptr();
        assert!(!base.is_null());
        let len = end.offset_from(base);
        assert!(len >= 0, "output cursor moved before the buffer start");
        let out = ::core::slice::from_raw_parts(base as *const u8, len as usize).to_vec();
        drop(fix_c);
        drop(list_c);
        out
    }

    fn assert_matches(safe: SafeFunc, oracle: Handler, funcname: &[u8], fix: &[u8], list: &[u8]) {
        let got = safe(funcname, &[fix, list]);
        let want = unsafe { emit(oracle, funcname, fix, list) };
        assert_eq!(
            got, want,
            "safe vs unsafe oracle diverged for {funcname:?} fix {fix:?} list {list:?}"
        );
    }

    const LISTS: &[&[u8]] = &[
        b"",
        b"   ",
        b"a",
        b"a b c",
        b"  a   b  ",
        b"a\tb\nc",
        b"src/foo.c bar.h",
        b"one two three four",
    ];
    const FIXES: &[&[u8]] = &[b"", b"pre_", b".o", b"/", b"x"];

    #[test]
    fn func_addsuffix_addprefix_matches_unsafe_oracle() {
        initialize_stopchar_map();
        for &fix in FIXES {
            for &list in LISTS {
                assert_matches(
                    func_addsuffix_addprefix,
                    func_addsuffix_addprefix_unsafe_oracle,
                    b"addprefix",
                    fix,
                    list,
                );
                assert_matches(
                    func_addsuffix_addprefix,
                    func_addsuffix_addprefix_unsafe_oracle,
                    b"addsuffix",
                    fix,
                    list,
                );
            }
        }
        assert_eq!(
            func_addsuffix_addprefix(b"addprefix", &[b"src/", b"foo.c bar.c"]),
            b"src/foo.c src/bar.c"
        );
        assert_eq!(
            func_addsuffix_addprefix(b"addsuffix", &[b".o", b"foo bar"]),
            b"foo.o bar.o"
        );
    }
}
/// Trim whitespace from both ends of the inclusive byte span `s` that the C
/// `strip_whitespace` walks between its two cursors. `is_ws` is the whitespace
/// classifier (the wrapper passes the runtime `stopchar_map` test so any
/// locale-specific classification is honoured). Returns `(lead, trail)`: how
/// many bytes to drop from the front and from the back.
///
/// Mirrors the cursor walk exactly: the leading scan may consume the whole span
/// (`lead == s.len()` when every byte is whitespace), after which nothing
/// remains for the trailing scan (`trail == 0`).
fn trim_whitespace_span(s: &[u8], is_ws: impl Fn(u8) -> bool) -> (usize, usize) {
    let lead = s.iter().take_while(|&&c| is_ws(c)).count();
    let trail = s[lead..].iter().rev().take_while(|&&c| is_ws(c)).count();
    (lead, trail)
}

/// Strip make whitespace (blanks and newlines) from both ends of `s`, the
/// slice port of C make's two-cursor `strip_whitespace (&beg, &end)`.
///
/// Whitespace is classified via the runtime `stopchar_map`
/// (`MAP_BLANK | MAP_NEWLINE`), exactly as the C loops did, so any locale
/// bytes `initialize_stopchar_map` tagged from `__ctype_b_loc()` are honoured.
/// An empty or all-whitespace input yields an empty slice — the C
/// `beg > end` state.
pub fn strip_whitespace(s: &[u8]) -> &[u8] {
    let (lead, trail) = trim_whitespace_span(s, |c| stop_set(c, MAP_BLANK | MAP_NEWLINE));
    &s[lead..s.len() - trail]
}
/// Outcome of classifying a make integer argument; see [`classify_numeric`].
#[derive(Debug, PartialEq, Eq)]
enum NumParse {
    Ok(i64),
    Empty,
    OutOfRange,
    Invalid,
}

/// Pure, allocation-free port of the parsing half of make's `parse_numeric`.
///
/// Mirrors `strtoll(.., 10)` over the make-whitespace-trimmed token: an optional
/// `+`/`-` sign followed by decimal digits, with the digit run required to span
/// the entire trimmed token. Precedence matches the C code, where the `strtoll`
/// range check happens before the "trailing garbage" check — so an overflowing
/// value reports [`NumParse::OutOfRange`] even when it is also followed by junk.
fn classify_numeric(s: &[u8]) -> NumParse {
    // make's ISSPACE is C `isspace` in the C locale: space, \t, \n, \v, \f, \r.
    const WS: &[u8] = b" \t\n\x0b\x0c\r";
    let mut token = s;
    while let [first, rest @ ..] = token {
        if WS.contains(first) {
            token = rest;
        } else {
            break;
        }
    }
    while let [rest @ .., last] = token {
        if WS.contains(last) {
            token = rest;
        } else {
            break;
        }
    }
    if token.is_empty() {
        return NumParse::Empty;
    }
    let sign_len = usize::from(matches!(token.first(), Some(b'+' | b'-')));
    let ndigits = token[sign_len..]
        .iter()
        .take_while(|b| b.is_ascii_digit())
        .count();
    if ndigits == 0 {
        return NumParse::Invalid; // strtoll consumed nothing (endp == beg)
    }
    let prefix = &token[..sign_len + ndigits];
    // `prefix` is a sign plus ASCII digits, so it is always valid UTF-8.
    match std::str::from_utf8(prefix).unwrap_or("").parse::<i64>() {
        Err(e)
            if matches!(
                e.kind(),
                ::core::num::IntErrorKind::PosOverflow | ::core::num::IntErrorKind::NegOverflow
            ) =>
        {
            NumParse::OutOfRange
        }
        _ if sign_len + ndigits != token.len() => NumParse::Invalid, // trailing junk (endp <= end)
        Ok(n) => NumParse::Ok(n),
        Err(_) => NumParse::Invalid,
    }
}

/// Validate the single base-10 integer in `s`, aborting via `fatal` (with the
/// `msg` context) on empty / out-of-range / otherwise-invalid input. The parsing
/// is done in safe Rust by [`classify_numeric`]; the only `unsafe` here is the
/// variadic `fatal` reporting, which still needs the C string pointers.
///
/// Thin diverging wrapper over [`parse_numeric_err`].
///
/// Test-only since #442: the `$(word …)`/`$(wordlist …)` handlers propagate the
/// `BuildError` now, and the sole remaining callers are the verbatim-C oracles
/// in `selection_tests`, which must keep the original diverging behaviour to
/// stay faithful to the translated source (AGENTS.md rule 3).
#[cfg(test)]
unsafe fn parse_numeric(
    ctx: &crate::execctx::ExecContext,
    s: &::core::ffi::CStr,
    msg: &::core::ffi::CStr,
) -> i64 {
    parse_numeric_err(ctx, s, msg).unwrap_or_else(|e| crate::output::exit_on_err(e))
}

/// Non-diverging counterpart to [`parse_numeric`]: returns
/// [`BuildError::Failure`](crate::build_result::BuildError::Failure) on
/// empty / out-of-range / otherwise-invalid input instead of exiting the
/// process (#432 Phase B).
unsafe fn parse_numeric_err(
    ctx: &crate::execctx::ExecContext,
    s: &::core::ffi::CStr,
    msg: &::core::ffi::CStr,
) -> Result<i64, crate::build_result::BuildError> {
    match classify_numeric(s.to_bytes()) {
        NumParse::Ok(n) => Ok(n),
        NumParse::Empty => Err(fatal_err(
            ctx,
            ctx.expanding_var_floc(),
            msg.to_bytes().len() as size_t,
            c"%s: empty value".as_ptr(),
            &[FmtArg::Str((msg.as_ptr()) as *const ::core::ffi::c_char)],
        )),
        other => {
            let fmt = if other == NumParse::OutOfRange {
                c"%s: '%s' out of range"
            } else {
                c"%s: '%s'"
            };
            Err(fatal_err(
                ctx,
                ctx.expanding_var_floc(),
                (msg.to_bytes().len() + s.to_bytes().len()) as size_t,
                fmt.as_ptr(),
                &[
                    FmtArg::Str((msg.as_ptr()) as *const ::core::ffi::c_char),
                    FmtArg::Str((s.as_ptr()) as *const ::core::ffi::c_char),
                ],
            ))
        }
    }
}
fn func_word(
    ctx: &crate::execctx::ExecContext,
    mut o: *mut ::core::ffi::c_char,
    argv: *mut *mut ::core::ffi::c_char,
    _funcname: *const ::core::ffi::c_char,
) -> Result<*mut ::core::ffi::c_char, crate::build_result::BuildError> {
    use ::core::ffi::CStr;

    // SAFETY: the dispatcher passes an `argv` of at least `maximum_args`
    // NUL-terminated C strings (`word` has min = max = 2), so `argv[0..2]`
    // are valid for the duration of this call.
    let (index, list) = unsafe {
        let args = ::core::slice::from_raw_parts(argv.cast_const(), 2);
        (CStr::from_ptr(args[0]), CStr::from_ptr(args[1]))
    };
    // SAFETY: `index` and the message are valid `CStr`s that
    // `parse_numeric_err` only reads.
    let i = unsafe { parse_numeric_err(ctx, index, c"invalid first argument to 'word' function") }?;
    if i < 1 {
        // SAFETY: the format string is a NUL-terminated literal with no
        // conversion specifiers, so the empty argument list matches it.
        return Err(unsafe {
            fatal_err(
                ctx,
                ctx.expanding_var_floc(),
                0,
                c"first argument to 'word' function must be greater than 0".as_ptr(),
                &[],
            )
        });
    }
    // `i >= 1` here; an index too large for `usize` (only reachable on 32-bit
    // targets) scans past the end and yields the empty string, as in C make.
    let word = usize::try_from(i - 1)
        .ok()
        .and_then(|n| tokens(list.to_bytes()).nth(n));
    if let Some(w) = word {
        // SAFETY: `o` is the caller's variable-buffer output cursor and `w`
        // is a valid byte slice of the given length.
        o = unsafe { variable_buffer_output(ctx, o, w.as_ptr().cast(), w.len()) };
    }
    Ok(o)
}
fn func_wordlist(
    ctx: &crate::execctx::ExecContext,
    mut o: *mut ::core::ffi::c_char,
    argv: *mut *mut ::core::ffi::c_char,
    _funcname: *const ::core::ffi::c_char,
) -> Result<*mut ::core::ffi::c_char, crate::build_result::BuildError> {
    use ::core::ffi::CStr;

    // SAFETY: the dispatcher passes an `argv` of at least `maximum_args`
    // NUL-terminated C strings (`wordlist` has min = max = 3), so
    // `argv[0..3]` are valid for the duration of this call.
    let (first, second, list) = unsafe {
        let args = ::core::slice::from_raw_parts(argv.cast_const(), 3);
        (
            CStr::from_ptr(args[0]),
            CStr::from_ptr(args[1]),
            CStr::from_ptr(args[2]),
        )
    };
    // Parse `arg` as an integer of at least `min`, reporting the same
    // `MSG: 'N'` fatal error C make emits when it is below the bound.
    let bounded = |arg: &CStr, min: i64, msg: &CStr| {
        // SAFETY: `arg` and `msg` are valid `CStr`s; `parse_numeric_err` only
        // reads them.
        let n = unsafe { parse_numeric_err(ctx, arg, msg) }?;
        if n >= min {
            return Ok(n);
        }
        let text = format!("{}: '{n}'", msg.to_string_lossy());
        let text = ::std::ffi::CString::new(text).expect("no interior NUL in message");
        // SAFETY: `text` is a NUL-terminated string that outlives the call
        // and the `%s` format consumes exactly that one string argument.
        Err(unsafe {
            fatal_err(
                ctx,
                ctx.expanding_var_floc(),
                text.as_bytes().len(),
                c"%s".as_ptr(),
                &[FmtArg::Str(text.as_ptr())],
            )
        })
    };
    let start = bounded(first, 1, c"invalid first argument to 'wordlist' function")?;
    let stop = bounded(second, 0, c"invalid second argument to 'wordlist' function")?;
    // `start >= 1` and `stop >= 0` here. An index beyond `usize` (only
    // reachable on 32-bit) falls off the end; `word_span` returns `None` when
    // `stop < start`, matching the original `count > 0` guard.
    let span = usize::try_from(start).ok().and_then(|start| {
        word_span(
            list.to_bytes(),
            start,
            usize::try_from(stop).unwrap_or(usize::MAX),
        )
    });
    if let Some(span) = span {
        // SAFETY: `o` is the caller's variable-buffer output cursor and
        // `span` is a valid byte slice of the given length.
        o = unsafe { variable_buffer_output(ctx, o, span.as_ptr().cast(), span.len()) };
    }
    Ok(o)
}
/// `$(findstring find,in)`: yields `find` if it occurs as a substring of `in`,
/// otherwise nothing. An empty `find` is always found (as with `strstr`).
/// Dispatched through the safe [`SafeFunc`] table (`findstring` has
/// min = max = 2, so `args` always holds both arguments).
fn func_findstring(_name: &[u8], args: &[&[u8]]) -> Vec<u8> {
    let (find, text) = (args[0], args[1]);
    if find.is_empty() || text.windows(find.len()).any(|w| w == find) {
        find.to_vec()
    } else {
        Vec::new()
    }
}
#[cfg(test)]
mod filter_filterout_tests {
    //! AGENTS.md rule #3: the pre-conversion `unsafe` body of
    //! `func_filter_filterout` — which tokenized both arguments with the raw
    //! `find_next_token` pointer walk into xcalloc'd `a_word`/`a_pattern`
    //! arrays, matched wildcard patterns via `pattern_matches`, literal
    //! patterns via a hash table of raw pointers (above a size threshold) or a
    //! linear `memcmp` scan otherwise, and emitted directly into the variable
    //! buffer with a trailing-space-then-`o -= 1` fixup — is preserved
    //! verbatim below (with its two now-file-private helper structs
    //! re-declared locally) as `func_filter_filterout_unsafe_oracle`, driven
    //! through the real variable-output buffer alongside the converted safe
    //! handler, asserting byte-identical output for both `filter` and
    //! `filter-out`.
    use {
        super::{
            SafeFunc, find_next_token, func_filter_filterout, memcmp, pattern_matches, size_t,
            strlen, variable_buffer_output,
        },
        crate::read::find_percent,
        crate::{
            entry::initialize_stopchar_map,
            expand::{VARIABLE_BUFFER_TEST_LOCK, initialize_variable_output},
        },
        rustc_hash::FxHashMap,
        std::ffi::{CString, c_char, c_void},
    };

    type Handler = unsafe fn(
        &crate::execctx::ExecContext,
        *mut c_char,
        *mut *mut c_char,
        *const c_char,
    ) -> *mut c_char;

    #[derive(Default)]
    struct AWord {
        chain: *mut AWord,
        str_0: *mut c_char,
        length: size_t,
        matched: i32,
    }

    #[derive(Copy, Clone, Default)]
    struct APattern {
        str_0: *mut c_char,
        percent: *mut c_char,
        length: size_t,
    }

    unsafe fn func_filter_filterout_unsafe_oracle(
        ctx: &crate::execctx::ExecContext,
        mut o: *mut c_char,
        argv: *mut *mut c_char,
        funcname: *const c_char,
    ) -> *mut c_char {
        let words: *mut AWord;
        let word_end: *mut AWord;
        let mut wp: *mut AWord;
        let patterns: *mut APattern;
        let pat_end: *mut APattern;
        let mut pp: *mut APattern;
        let mut pat_count: ::core::ffi::c_ulong = 0;
        let mut word_count: ::core::ffi::c_ulong = 0;
        let mut a_word_table: FxHashMap<Box<[u8]>, *mut AWord> = FxHashMap::default();
        let is_filter: i32 = (*funcname
            .offset((::core::mem::size_of::<[c_char; 7]>() as usize).wrapping_sub(1_usize) as isize)
            as i32
            == 0) as i32;
        let mut cp: *const c_char;
        let mut literals: i32 = 0;
        let hashing: i32;
        let mut p: *mut c_char;
        let mut len: size_t = 0;
        let mut doneany: i32 = 0;
        cp = *argv.offset(1_i32 as isize);
        loop {
            p = find_next_token(&raw mut cp, ::core::ptr::null_mut::<size_t>());
            if p.is_null() {
                break;
            }
            word_count = word_count.wrapping_add(1);
        }
        if word_count == 0 {
            return o;
        }
        let mut words_vec: Vec<AWord> = Vec::with_capacity(word_count as usize);
        words_vec.resize_with(word_count as usize, Default::default);
        words = words_vec.as_mut_ptr();
        word_end = words.offset(word_count as isize);
        cp = *argv.offset(0_i32 as isize);
        loop {
            p = find_next_token(&raw mut cp, ::core::ptr::null_mut::<size_t>());
            if p.is_null() {
                break;
            }
            pat_count = pat_count.wrapping_add(1);
        }
        let mut patterns_vec: Vec<APattern> = Vec::with_capacity(pat_count as usize);
        patterns_vec.resize_with(pat_count as usize, Default::default);
        patterns = patterns_vec.as_mut_ptr();
        pat_end = patterns.offset(pat_count as isize);
        cp = *argv.offset(0_i32 as isize);
        pp = patterns;
        loop {
            p = find_next_token(&raw mut cp, &raw mut len);
            if p.is_null() {
                break;
            }
            if *cp as i32 != 0 {
                cp = cp.offset(1_i32 as isize);
            }
            *p.offset(len as isize) = 0;
            (*pp).str_0 = p;
            (*pp).percent = find_percent(p);
            if (*pp).percent.is_null() {
                literals += 1;
            }
            (*pp).length = strlen((*pp).str_0) as size_t;
            pp = pp.offset(1_i32 as isize);
        }
        cp = *argv.offset(1_i32 as isize);
        wp = words;
        loop {
            p = find_next_token(&raw mut cp, &raw mut len);
            if p.is_null() {
                break;
            }
            if *cp as i32 != 0 {
                cp = cp.offset(1_i32 as isize);
            }
            *p.offset(len as isize) = 0;
            (*wp).str_0 = p;
            (*wp).length = len;
            wp = wp.offset(1_i32 as isize);
        }
        hashing = (literals > 1
            && (literals as ::core::ffi::c_ulong).wrapping_mul(word_count) >= 10) as i32;
        if hashing != 0 {
            a_word_table.reserve(word_count as usize);
            wp = words;
            while wp < word_end {
                let key: Box<[u8]> =
                    ::core::slice::from_raw_parts((*wp).str_0 as *const u8, (*wp).length).into();
                if let Some(owp) = a_word_table.insert(key, wp) {
                    (*wp).chain = owp;
                }
                wp = wp.offset(1_i32 as isize);
            }
        }
        pp = patterns;
        while pp < pat_end {
            if !(*pp).percent.is_null() {
                wp = words;
                while wp < word_end {
                    (*wp).matched |= pattern_matches((*pp).str_0, (*pp).percent, (*wp).str_0);
                    wp = wp.offset(1_i32 as isize);
                }
            } else if hashing != 0 {
                let key = ::core::slice::from_raw_parts((*pp).str_0 as *const u8, (*pp).length);
                if let Some(&head) = a_word_table.get(key) {
                    wp = head;
                    while let Some(wpref) = wp.as_mut() {
                        wpref.matched |= 1;
                        wp = wpref.chain;
                    }
                }
            } else {
                wp = words;
                while wp < word_end {
                    (*wp).matched |= ((*wp).length == (*pp).length
                        && memcmp(
                            (*pp).str_0 as *const c_void,
                            (*wp).str_0 as *const c_void,
                            (*wp).length as size_t,
                        ) == 0) as i32;
                    wp = wp.offset(1_i32 as isize);
                }
            }
            pp = pp.offset(1_i32 as isize);
        }
        wp = words;
        while wp < word_end {
            if if is_filter != 0 {
                (*wp).matched
            } else {
                ((*wp).matched == 0) as i32
            } != 0
            {
                o = variable_buffer_output(ctx, o, (*wp).str_0, strlen((*wp).str_0) as size_t);
                o = variable_buffer_output(ctx, o, b" \0" as *const u8 as *const c_char, 1);
                doneany = 1;
            }
            wp = wp.offset(1_i32 as isize);
        }
        if doneany != 0 {
            o = o.offset(-1_i32 as isize);
        }
        o
    }

    /// Drive `handler` with a patterns arg (argv[0]) and a words arg (argv[1])
    /// plus a real function name through a freshly initialized
    /// variable-output buffer and return the bytes it wrote.
    unsafe fn emit(handler: Handler, funcname: &[u8], patterns: &[u8], words: &[u8]) -> Vec<u8> {
        let _g = VARIABLE_BUFFER_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        initialize_stopchar_map();
        let patterns_c = CString::new(patterns).unwrap();
        let words_c = CString::new(words).unwrap();
        let mut argv: [*mut c_char; 3] = [
            patterns_c.as_ptr() as *mut c_char,
            words_c.as_ptr() as *mut c_char,
            ::core::ptr::null_mut(),
        ];
        let name = CString::new(funcname).unwrap();
        let ctx = crate::execctx::ExecContext::default();
        let start = initialize_variable_output(&ctx);
        let end = handler(&ctx, start, argv.as_mut_ptr(), name.as_ptr());
        let base = ctx.variable_buffer.ptr();
        assert!(!base.is_null());
        let len = end.offset_from(base);
        assert!(len >= 0, "output cursor moved before the buffer start");
        let out = ::core::slice::from_raw_parts(base as *const u8, len as usize).to_vec();
        drop(patterns_c);
        drop(words_c);
        out
    }

    fn assert_matches(
        safe: SafeFunc,
        oracle: Handler,
        funcname: &[u8],
        patterns: &[u8],
        words: &[u8],
    ) {
        let got = safe(funcname, &[patterns, words]);
        let want = unsafe { emit(oracle, funcname, patterns, words) };
        assert_eq!(
            got, want,
            "safe vs unsafe oracle diverged for {funcname:?} patterns {patterns:?} words {words:?}"
        );
    }

    const CASES: &[(&[u8], &[u8])] = &[
        (b"", b"a b c"),
        (b"a b c", b""),
        (b"a", b"a b c"),
        (b"b", b"a b c"),
        (b"%.c", b"a.c b.o c.c"),
        (b"%.c %.o", b"a.c b.o c.h"),
        (b"a\\%", b"a% b c"),
        (
            b"lit1 lit2 lit3",
            b"lit1 lit2 lit3 lit4 lit5 lit6 lit7 lit8 lit9 lit10 lit11",
        ),
    ];

    #[test]
    fn filter_matches_unsafe_oracle() {
        initialize_stopchar_map();
        for &(patterns, words) in CASES {
            assert_matches(
                func_filter_filterout,
                func_filter_filterout_unsafe_oracle,
                b"filter",
                patterns,
                words,
            );
        }
        assert_eq!(
            func_filter_filterout(b"filter", &[b"%.c", b"a.c b.o c.c"]),
            b"a.c c.c"
        );
        assert!(func_filter_filterout(b"filter", &[b"", b"a b c"]).is_empty());
    }

    #[test]
    fn filter_out_matches_unsafe_oracle() {
        initialize_stopchar_map();
        for &(patterns, words) in CASES {
            assert_matches(
                func_filter_filterout,
                func_filter_filterout_unsafe_oracle,
                b"filter-out",
                patterns,
                words,
            );
        }
        assert_eq!(
            func_filter_filterout(b"filter-out", &[b"%.c", b"a.c b.o c.c"]),
            b"b.o"
        );
    }

    #[test]
    fn filter_hashing_threshold_matches_unsafe_oracle() {
        initialize_stopchar_map();
        let patterns: &[u8] = b"w1 w2 w3 w4 w5";
        let words: &[u8] = b"w1 w2 w3 w4 w5 w6 w7 w8 w9 w10";
        assert_matches(
            func_filter_filterout,
            func_filter_filterout_unsafe_oracle,
            b"filter",
            patterns,
            words,
        );
        assert_matches(
            func_filter_filterout,
            func_filter_filterout_unsafe_oracle,
            b"filter-out",
            patterns,
            words,
        );
    }
}
#[cfg(test)]
mod selection_tests {
    //! AGENTS.md rule #3: the pre-conversion `unsafe` bodies of `func_findstring`,
    //! `func_word` and `func_wordlist` are preserved verbatim below as
    //! `*_unsafe_oracle` and driven through the real variable-output buffer
    //! against the converted safe handlers over the non-fatal (valid-argument)
    //! paths — the error paths call `fatal`, which aborts and cannot be unit
    //! tested. `func_word`/`func_wordlist` were signature-only conversions
    //! (moving `unsafe` from the `fn` signature into blocks); `func_findstring`
    //! is now a pure `SafeFunc` whose returned bytes are compared against what
    //! the oracle writes into the buffer.
    use {
        super::{
            FmtArg, func_findstring, func_word, func_wordlist, parse_numeric, size_t, strlen,
            tokens, variable_buffer_output, word_span,
        },
        crate::{
            entry::initialize_stopchar_map,
            expand::{VARIABLE_BUFFER_TEST_LOCK, initialize_variable_output},
            misc::make_lltoa,
            output::fatal,
        },
        libc::strstr,
        std::ffi::{CString, c_char},
    };

    // Since #442 the raw-ABI handlers return `Result`, while the verbatim-C
    // oracles they are compared against still return the bare output cursor
    // (AGENTS.md rule 3 keeps those byte-identical to the translated source).
    // These shims bridge the two shapes. Every input this harness drives is a
    // valid, non-fatal one — the rejection paths are covered separately — so
    // `Ok` is the only reachable arm.
    unsafe fn func_word_checked(
        ctx: &crate::execctx::ExecContext,
        o: *mut c_char,
        argv: *mut *mut c_char,
        name: *const c_char,
    ) -> *mut c_char {
        func_word(ctx, o, argv, name).expect("harness drives only valid inputs")
    }
    unsafe fn func_wordlist_checked(
        ctx: &crate::execctx::ExecContext,
        o: *mut c_char,
        argv: *mut *mut c_char,
        name: *const c_char,
    ) -> *mut c_char {
        func_wordlist(ctx, o, argv, name).expect("harness drives only valid inputs")
    }
    type Handler = unsafe fn(
        &crate::execctx::ExecContext,
        *mut c_char,
        *mut *mut c_char,
        *const c_char,
    ) -> *mut c_char;

    unsafe fn func_findstring_unsafe_oracle(
        ctx: &crate::execctx::ExecContext,
        mut o: *mut c_char,
        argv: *mut *mut c_char,
        mut _funcname: *const c_char,
    ) -> *mut c_char {
        if !strstr(*argv.offset(1_i32 as isize), *argv.offset(0_i32 as isize)).is_null() {
            o = variable_buffer_output(
                ctx,
                o,
                *argv.offset(0_i32 as isize),
                strlen(*argv.offset(0_i32 as isize)) as size_t,
            );
        }
        o
    }

    unsafe fn func_word_unsafe_oracle(
        ctx: &crate::execctx::ExecContext,
        mut o: *mut c_char,
        argv: *mut *mut c_char,
        mut _funcname: *const c_char,
    ) -> *mut c_char {
        let i = parse_numeric(
            ctx,
            ::core::ffi::CStr::from_ptr(*argv.offset(0_i32 as isize)),
            c"invalid first argument to 'word' function",
        );
        if i < 1 {
            fatal(
                ctx,
                ctx.expanding_var_floc(),
                0,
                c"first argument to 'word' function must be greater than 0".as_ptr(),
                &[],
            );
        }
        let bytes = ::core::ffi::CStr::from_ptr(*argv.offset(1_i32 as isize)).to_bytes();
        if let Some(w) = usize::try_from(i - 1)
            .ok()
            .and_then(|n| tokens(bytes).nth(n))
        {
            o = variable_buffer_output(ctx, o, w.as_ptr() as *const c_char, w.len() as size_t);
        }
        o
    }

    unsafe fn func_wordlist_unsafe_oracle(
        ctx: &crate::execctx::ExecContext,
        mut o: *mut c_char,
        argv: *mut *mut c_char,
        mut _funcname: *const c_char,
    ) -> *mut c_char {
        let mut buf: [c_char; 23] = [0; 23];
        let badfirst = c"invalid first argument to 'wordlist' function";
        let badsecond = c"invalid second argument to 'wordlist' function";
        let start = parse_numeric(
            ctx,
            ::core::ffi::CStr::from_ptr(*argv.offset(0_i32 as isize)),
            badfirst,
        );
        if start < 1 {
            fatal(
                ctx,
                ctx.expanding_var_floc(),
                (badfirst.to_bytes().len() as size_t).wrapping_add(strlen(
                    make_lltoa(start, &raw mut buf as *mut c_char),
                ) as size_t),
                c"%s: '%s'".as_ptr(),
                &[
                    FmtArg::Str((badfirst.as_ptr()) as *const c_char),
                    FmtArg::Str((make_lltoa(start, &raw mut buf as *mut c_char)) as *const c_char),
                ],
            );
        }
        let stop = parse_numeric(
            ctx,
            ::core::ffi::CStr::from_ptr(*argv.offset(1_i32 as isize)),
            badsecond,
        );
        if stop < 0 {
            fatal(
                ctx,
                ctx.expanding_var_floc(),
                (badsecond.to_bytes().len() as size_t).wrapping_add(strlen(
                    make_lltoa(stop, &raw mut buf as *mut c_char),
                ) as size_t),
                c"%s: '%s'".as_ptr(),
                &[
                    FmtArg::Str((badsecond.as_ptr()) as *const c_char),
                    FmtArg::Str((make_lltoa(stop, &raw mut buf as *mut c_char)) as *const c_char),
                ],
            );
        }
        let bytes = ::core::ffi::CStr::from_ptr(*argv.offset(2_i32 as isize)).to_bytes();
        let span = usize::try_from(start)
            .ok()
            .and_then(|start| word_span(bytes, start, usize::try_from(stop).unwrap_or(usize::MAX)));
        if let Some(span) = span {
            o = variable_buffer_output(
                ctx,
                o,
                span.as_ptr() as *const c_char,
                span.len() as size_t,
            );
        }
        o
    }

    /// Drive `handler` with `args` through a freshly initialized variable-output
    /// buffer and return the bytes it wrote. Measures the span from the current
    /// `ctx.variable_buffer` base after the call (it may `xrealloc`), per #315.
    unsafe fn emit(handler: Handler, args: &[&[u8]]) -> Vec<u8> {
        let _g = VARIABLE_BUFFER_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        initialize_stopchar_map();
        let cstrs: Vec<CString> = args.iter().map(|a| CString::new(*a).unwrap()).collect();
        let mut argv: Vec<*mut c_char> = cstrs.iter().map(|c| c.as_ptr() as *mut c_char).collect();
        argv.push(::core::ptr::null_mut());
        let name = CString::new("f").unwrap();
        let ctx = crate::execctx::ExecContext::default();
        let start = initialize_variable_output(&ctx);
        let end = handler(&ctx, start, argv.as_mut_ptr(), name.as_ptr());
        let base = ctx.variable_buffer.ptr();
        assert!(!base.is_null());
        let len = end.offset_from(base);
        assert!(len >= 0, "output cursor moved before the buffer start");
        let out = ::core::slice::from_raw_parts(base as *const u8, len as usize).to_vec();
        drop(cstrs);
        out
    }

    fn assert_matches(safe: Handler, oracle: Handler, args: &[&[u8]]) {
        let got = unsafe { emit(safe, args) };
        let want = unsafe { emit(oracle, args) };
        assert_eq!(
            got, want,
            "safe vs unsafe oracle diverged for args {args:?}"
        );
    }

    #[test]
    fn func_findstring_matches_unsafe_oracle() {
        let cases: &[&[&[u8]]] = &[
            &[b"ab", b"xaby"], // present -> echoes the needle
            &[b"z", b"xaby"],  // absent  -> empty
            &[b"", b"xaby"],   // empty needle is always found
            &[b"xaby", b"xaby"],
        ];
        for c in cases {
            let want = unsafe { emit(func_findstring_unsafe_oracle, c) };
            assert_eq!(
                func_findstring(b"findstring", c),
                want,
                "safe vs unsafe oracle diverged for args {c:?}"
            );
        }
        assert_eq!(func_findstring(b"findstring", &[b"ab", b"xaby"]), b"ab");
        assert!(func_findstring(b"findstring", &[b"z", b"xaby"]).is_empty());
        assert!(func_findstring(b"findstring", &[b"ab", b""]).is_empty());
        assert_eq!(func_findstring(b"findstring", &[b"", b""]), b"");
    }

    #[test]
    fn func_word_matches_unsafe_oracle() {
        let cases: &[&[&[u8]]] = &[
            &[b"1", b"a b c"],
            &[b"2", b"a b c"],
            &[b"3", b"a b c"],
            &[b"4", b"a b c"], // past the end -> empty
            &[b"2", b"  a   b  "],
        ];
        for c in cases {
            assert_matches(func_word_checked, func_word_unsafe_oracle, c);
        }
        assert_eq!(unsafe { emit(func_word_checked, &[b"2", b"a b c"]) }, b"b");
        assert!(unsafe { emit(func_word_checked, &[b"9", b"a b c"]) }.is_empty());
    }

    #[test]
    fn func_wordlist_matches_unsafe_oracle() {
        let cases: &[&[&[u8]]] = &[
            &[b"1", b"2", b"a b c d"],
            &[b"2", b"3", b"a b c d"],
            &[b"2", b"9", b"a b c d"], // stop past the end -> clamps
            &[b"3", b"2", b"a b c d"], // stop < start -> empty
            &[b"1", b"0", b"a b c d"], // stop 0 -> empty
        ];
        for c in cases {
            assert_matches(func_wordlist_checked, func_wordlist_unsafe_oracle, c);
        }
        assert_eq!(
            unsafe { emit(func_wordlist_checked, &[b"2", b"3", b"a b c d"]) },
            b"b c"
        );
        assert!(unsafe { emit(func_wordlist_checked, &[b"3", b"2", b"a b c d"]) }.is_empty());
    }
}
/// `$(foreach VAR,LIST,TEXT)`: bind `VAR` (the first word of its expanded
/// argument) as an automatic variable in a fresh scope, expand `TEXT` once
/// per whitespace-separated word of the expanded `LIST`, and append the
/// results to the output buffer separated by single spaces.
unsafe fn func_foreach(
    ctx: &crate::execctx::ExecContext,
    mut o: *mut ::core::ffi::c_char,
    argv: *mut *mut ::core::ffi::c_char,
    _funcname: *const ::core::ffi::c_char,
) -> Result<*mut ::core::ffi::c_char, crate::build_result::BuildError> {
    // The function table registers `foreach` with exactly three arguments.
    let [varname_arg, list_arg, body] = *argv.cast::<[*mut ::core::ffi::c_char; 3]>();
    let varname = ExpandedArg::new(ctx, varname_arg, ::core::ptr::null())?;
    let list = ExpandedArg::new(ctx, list_arg, ::core::ptr::null())?;
    let name = tokens(::core::ffi::CStr::from_ptr(varname.as_ptr()).to_bytes())
        .next()
        .unwrap_or_default();
    let words = ::core::ffi::CStr::from_ptr(list.as_ptr()).to_bytes();
    push_new_variable_scope(ctx);
    // `inspect_err` rather than a bare `?`: the scope pushed above is popped at
    // the tail, and that has to happen on the rejection path too or the
    // rejected expansion leaves an automatic scope installed (#561).
    let var = define_variable_in_set(
        ctx,
        name.as_ptr().cast(),
        name.len(),
        c"".as_ptr(),
        o_automatic,
        0,
        (*ctx.variable_globals.current_variable_set_list.get()).set,
        NILF,
    ).inspect_err(|_| pop_variable_scope(ctx))?;
    for (i, word) in tokens(words).enumerate() {
        free(::core::mem::replace(
            &mut (*var).value,
            xstrndup(word.as_ptr().cast(), word.len()),
        ).cast());
        let result = ExpandedArg::from_raw(
            allocated_expand_string_for_file(ctx, body, ::core::ptr::null_mut())
                .inspect_err(|_| pop_variable_scope(ctx))?,
        );
        if i > 0 {
            o = variable_buffer_output(ctx, o, c" ".as_ptr(), 1);
        }
        let expanded = ::core::ffi::CStr::from_ptr(result.as_ptr()).to_bytes();
        o = variable_buffer_output(ctx, o, expanded.as_ptr().cast(), expanded.len());
    }
    pop_variable_scope(ctx);
    Ok(o)
}
#[cfg(test)]
mod foreach_tests {
    //! AGENTS.md rule #3: the pre-conversion body of `func_foreach` is kept
    //! verbatim as `func_foreach_unsafe_oracle` and driven through the real
    //! variable-output buffer against the converted handler.
    use {
        super::{
            ExpandedArg, File, NILF, allocated_expand_string_for_file, define_variable_in_set,
            end_of_token, find_next_token, free, func_foreach, next_token, o_automatic,
            pop_variable_scope, push_new_variable_scope, size_t, strlen, variable,
            variable_buffer_output, xstrndup,
        },
        crate::{
            entry::initialize_stopchar_map,
            expand::{VARIABLE_BUFFER_TEST_LOCK, initialize_variable_output},
        },
        std::ffi::{CString, c_char},
    };

    unsafe fn func_foreach_unsafe_oracle(
        ctx: &crate::execctx::ExecContext,
        mut o: *mut ::core::ffi::c_char,
        argv: *mut *mut ::core::ffi::c_char,
        mut _funcname: *const ::core::ffi::c_char,
    ) -> Result<*mut ::core::ffi::c_char, crate::build_result::BuildError> {
        let varname = ExpandedArg::new(
            ctx,
            *argv.offset(0_i32 as isize),
            ::core::ptr::null::<::core::ffi::c_char>(),
        )?;
        let list = ExpandedArg::new(
            ctx,
            *argv.offset(1_i32 as isize),
            ::core::ptr::null::<::core::ffi::c_char>(),
        )?;
        let body: *const ::core::ffi::c_char = *argv.offset(2_i32 as isize);
        let mut doneany: i32 = 0;
        let mut list_iterator: *const ::core::ffi::c_char = list.as_ptr();
        let mut p: *const ::core::ffi::c_char;
        let mut len: size_t = 0;
        let var: *mut variable;
        let vp: *mut ::core::ffi::c_char = next_token(varname.as_ptr());
        // Bridge to the safe `end_of_token`: terminate the token by writing a NUL
        // at `vp + token_len` (the offset of the first whitespace/NUL).
        let vp_eot = vp.add(end_of_token(
            ::core::slice::from_raw_parts(vp as *const u8, strlen(vp)),
        ));
        *vp_eot = 0;
        push_new_variable_scope(ctx);
        // `inspect_err` rather than a bare `?`: the scope pushed above is popped at
        // the tail, and that has to happen on the rejection path too or the
        // rejected expansion leaves an automatic scope installed (#561).
        var = define_variable_in_set(
            ctx,
            vp,
            strlen(vp) as size_t,
            b"\0" as *const u8 as *const ::core::ffi::c_char,
            o_automatic,
            0,
            (*ctx.variable_globals.current_variable_set_list.get()).set,
            NILF,
        ).inspect_err(|_| pop_variable_scope(ctx))?;
        loop {
            p = find_next_token(&raw mut list_iterator, &raw mut len);
            if p.is_null() {
                break;
            }
            free((*var).value as *mut ::core::ffi::c_void);
            (*var).value = xstrndup(p, len);
            let result = ExpandedArg::from_raw(
                allocated_expand_string_for_file(ctx, body, ::core::ptr::null_mut::<File>())
                    .inspect_err(|_| pop_variable_scope(ctx))?,
            );
            o = variable_buffer_output(ctx, o, result.as_ptr(), strlen(result.as_ptr()) as size_t);
            o = variable_buffer_output(
                ctx,
                o,
                b" \0" as *const u8 as *const ::core::ffi::c_char,
                1,
            );
            doneany = 1;
        }
        if doneany != 0 {
            o = o.offset(-1_i32 as isize);
        }
        pop_variable_scope(ctx);
        Ok(o)
    }

    pub(super) type Handler = unsafe fn(
        &crate::execctx::ExecContext,
        *mut c_char,
        *mut *mut c_char,
        *const c_char,
    ) -> Result<*mut c_char, crate::build_result::BuildError>;

    /// Run `handler` over `args` through a fresh variable-output buffer and
    /// return the bytes up to the returned cursor.
    pub(super) fn emit(handler: Handler, args: &[&[u8]]) -> Vec<u8> {
        let _g = VARIABLE_BUFFER_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        initialize_stopchar_map();
        let cstrs: Vec<CString> = args.iter().map(|a| CString::new(*a).unwrap()).collect();
        let mut argv: Vec<*mut c_char> = cstrs.iter().map(|c| c.as_ptr().cast_mut()).collect();
        argv.push(::core::ptr::null_mut());
        let ctx = crate::execctx::ExecContext::default();
        // SAFETY: `ctx` is freshly built and only used on this thread; `argv`
        // holds three NUL-terminated strings that outlive the call, and
        // `start` is the freshly initialized output cursor.
        let end = unsafe {
            super::hash_init_function_table(&ctx);
            crate::variable::init_hash_global_variable_set(&ctx);
            let start = initialize_variable_output(&ctx);
            handler(&ctx, start, argv.as_mut_ptr(), c"foreach".as_ptr())
        }.expect("harness drives only valid inputs");
        let base = ctx.variable_buffer.ptr();
        let len = end.addr() - base.addr();
        (0..len)
            .map(|i| u8::from_ne_bytes(ctx.variable_buffer.byte_at(i).to_ne_bytes()))
            .collect()
    }

    #[test]
    fn func_foreach_matches_unsafe_oracle() {
        let cases: &[&[&[u8]]] = &[
            &[b"x", b"a b c", b"<$(x)>"],
            &[b"  x  ", b"  a\tb   c  ", b"$(x).o"],
            &[b"x y", b"a b", b"$(x)$(y)"], // only the first word names the var
            &[b"x", b"", b"$(x)"],          // empty list -> empty
            &[b"x", b"   ", b"$(x)"],
            &[b"x", b"a b c", b""], // empty bodies still get separators
            &[b"", b"a b", b"-"],   // empty variable name
            &[b"x", b"a b", b"$(foreach y,1 2,$(x)$(y))"],
        ];
        for c in cases {
            assert_eq!(
                emit(func_foreach, c),
                emit(func_foreach_unsafe_oracle, c),
                "safe vs unsafe oracle diverged for args {c:?}"
            );
        }
        assert_eq!(
            emit(func_foreach, &[b"x", b"a b c", b"<$(x)>"]),
            b"<a> <b> <c>"
        );
        assert_eq!(emit(func_foreach, &[b"x", b"a b c", b""]), b"  ");
        assert!(emit(func_foreach, &[b"x", b"", b"$(x)"]).is_empty());
    }
}
/// Pair each name in `names` with its `$(let ...)` value drawn from `list`:
/// every name but the last takes the next whitespace-separated word of
/// `list` (or nothing once the words run out), and the last name takes the
/// remainder of `list` with its leading whitespace dropped (trailing
/// whitespace is kept). No names means no bindings.
fn let_bindings<'a>(names: &'a [u8], list: &'a [u8]) -> Vec<(&'a [u8], &'a [u8])> {
    fn skip_space(s: &[u8]) -> &[u8] {
        &s[s.iter().take_while(|&&b| is_map_space(b)).count()..]
    }
    let names: Vec<&[u8]> = tokens(names).collect();
    let Some((&last, init)) = names.split_last() else {
        return Vec::new();
    };
    let mut rest = list;
    let mut bindings: Vec<(&[u8], &[u8])> = init
        .iter()
        .map(|&name| {
            let word = skip_space(rest);
            let (word, tail) = word.split_at(
                word.iter()
                    .position(|&b| is_map_space(b))
                    .unwrap_or(word.len()),
            );
            rest = tail;
            (name, word)
        })
        .collect();
    bindings.push((last, skip_space(rest)));
    bindings
}

/// `$(let VAR...,LIST,TEXT)`: in a fresh scope, bind each `VAR` as an
/// automatic variable per [`let_bindings`] and expand `TEXT` into the output
/// buffer, returning the cursor past the expansion.
unsafe fn func_let(
    ctx: &crate::execctx::ExecContext,
    o: *mut ::core::ffi::c_char,
    argv: *mut *mut ::core::ffi::c_char,
    _funcname: *const ::core::ffi::c_char,
) -> Result<*mut ::core::ffi::c_char, crate::build_result::BuildError> {
    // The function table registers `let` with exactly three arguments.
    let [varnames_arg, list_arg, body] = *argv.cast::<[*mut ::core::ffi::c_char; 3]>();
    let varnames = ExpandedArg::new(ctx, varnames_arg, ::core::ptr::null())?;
    let list = ExpandedArg::new(ctx, list_arg, ::core::ptr::null())?;
    let bindings = let_bindings(
        ::core::ffi::CStr::from_ptr(varnames.as_ptr()).to_bytes(),
        ::core::ffi::CStr::from_ptr(list.as_ptr()).to_bytes(),
    );
    push_new_variable_scope(ctx);
    let set = (*ctx.variable_globals.current_variable_set_list.get()).set;
    // Pop the scope on every path, including a rejected definition or body
    // expansion (#561).
    let expanded = bindings
        .into_iter()
        .try_for_each(|(name, value)| {
            let value = [value, b"\0"].concat();
            define_variable_in_set(
                ctx,
                name.as_ptr().cast(),
                name.len(),
                value.as_ptr().cast(),
                o_automatic,
                0,
                set,
                NILF,
            ).map(drop)
        })
        .and_then(|()| expand_string_buf(ctx, o, body, usize::MAX));
    pop_variable_scope(ctx);
    let o = expanded?;
    Ok(o.add(strlen(o)))
}
#[cfg(test)]
mod let_tests {
    //! AGENTS.md rule #3: the pre-conversion body of `func_let` is kept
    //! verbatim as `func_let_unsafe_oracle` and driven through the real
    //! variable-output buffer against the converted handler.
    use super::{
        ExpandedArg, NILF, SIZE_MAX, define_variable_in_set, expand_string_buf, find_next_token,
        foreach_tests::emit, func_let, let_bindings, next_token, o_automatic, pop_variable_scope,
        push_new_variable_scope, size_t, stopchar_map, strlen,
    };

    unsafe fn func_let_unsafe_oracle(
        ctx: &crate::execctx::ExecContext,
        mut o: *mut ::core::ffi::c_char,
        argv: *mut *mut ::core::ffi::c_char,
        mut _funcname: *const ::core::ffi::c_char,
    ) -> Result<*mut ::core::ffi::c_char, crate::build_result::BuildError> {
        let varnames = ExpandedArg::new(
            ctx,
            *argv.offset(0_i32 as isize),
            ::core::ptr::null::<::core::ffi::c_char>(),
        )?;
        let list = ExpandedArg::new(
            ctx,
            *argv.offset(1_i32 as isize),
            ::core::ptr::null::<::core::ffi::c_char>(),
        )?;
        let body: *const ::core::ffi::c_char = *argv.offset(2_i32 as isize);
        let mut vp: *const ::core::ffi::c_char;
        let mut vp_next: *const ::core::ffi::c_char = varnames.as_ptr();
        let mut list_iterator: *const ::core::ffi::c_char = list.as_ptr();
        let mut vlen: size_t = 0;
        push_new_variable_scope(ctx);
        vp = find_next_token(&raw mut vp_next, &raw mut vlen);
        while *(stopchar_map().as_ptr() as *mut ::core::ffi::c_ushort)
            .offset(*vp_next as ::core::ffi::c_uchar as isize) as i32
            & (0x2_i32 | 0x4_i32)
            != 0
        {
            vp_next = vp_next.offset(1_i32 as isize);
        }
        while *vp_next as i32 != 0 {
            let mut len: size_t = 0;
            let p: *mut ::core::ffi::c_char = find_next_token(&raw mut list_iterator, &raw mut len);
            if !p.is_null() && *list_iterator as i32 != 0 {
                list_iterator = list_iterator.offset(1_i32 as isize);
                *p.offset(len as isize) = 0;
            }
            define_variable_in_set(
                ctx,
                vp,
                vlen,
                if !p.is_null() {
                    p as *const ::core::ffi::c_char
                } else {
                    b"\0" as *const u8 as *const ::core::ffi::c_char
                },
                o_automatic,
                0,
                (*ctx.variable_globals.current_variable_set_list.get()).set,
                NILF,
            ).inspect_err(|_| pop_variable_scope(ctx))?;
            vp = find_next_token(&raw mut vp_next, &raw mut vlen);
            while *(stopchar_map().as_ptr() as *mut ::core::ffi::c_ushort)
                .offset(*vp_next as ::core::ffi::c_uchar as isize) as i32
                & (0x2_i32 | 0x4_i32)
                != 0
            {
                vp_next = vp_next.offset(1_i32 as isize);
            }
        }
        if !vp.is_null() {
            define_variable_in_set(
                ctx,
                vp,
                vlen,
                next_token(list_iterator),
                o_automatic,
                0,
                (*ctx.variable_globals.current_variable_set_list.get()).set,
                NILF,
            ).inspect_err(|_| pop_variable_scope(ctx))?;
        }
        o = expand_string_buf(ctx, o, body, SIZE_MAX as size_t)
            .inspect_err(|_| pop_variable_scope(ctx))?;
        pop_variable_scope(ctx);
        Ok(o.add(strlen(o)))
    }

    #[test]
    fn let_bindings_splits_words_and_remainder() {
        assert!(let_bindings(b"", b"a b").is_empty());
        assert!(let_bindings(b"  \t ", b"a b").is_empty());
        assert_eq!(
            let_bindings(b"x", b"  a b  "),
            vec![(&b"x"[..], &b"a b  "[..])]
        );
        assert_eq!(
            let_bindings(b" x  y z ", b"a\tb  c d "),
            vec![(&b"x"[..], &b"a"[..]), (b"y", b"b"), (b"z", b"c d ")]
        );
        assert_eq!(
            let_bindings(b"x y z", b"a"),
            vec![(&b"x"[..], &b"a"[..]), (b"y", b""), (b"z", b"")]
        );
    }

    #[test]
    fn func_let_matches_unsafe_oracle() {
        let cases: &[&[&[u8]]] = &[
            &[b"x", b"a b c", b"<$(x)>"],
            &[b"x y", b"a b c", b"<$(x)|$(y)>"],
            &[b"x y z", b"a", b"<$(x)|$(y)|$(z)>"],
            &[b"  x \t y  ", b"  a\tb   c  ", b"<$(x)|$(y)>"],
            &[b"x y", b"a\n b\n c ", b"<$(x)|$(y)>"],
            &[b"x", b"", b"<$(x)>"],
            &[b"x y", b"   ", b"<$(x)|$(y)>"],
            &[b"", b"a b", b"<$(x)>"],
            &[b"   ", b"a b", b"-"],
            &[b"x y", b"a b c", b"$(let y,1 2,$(x)$(y))"],
            &[b"x", b"a", b""],
        ];
        for c in cases {
            assert_eq!(
                emit(func_let, c),
                emit(func_let_unsafe_oracle, c),
                "safe vs unsafe oracle diverged for args {c:?}"
            );
        }
        assert_eq!(
            emit(func_let, &[b"x y", b"a b c", b"<$(x)|$(y)>"]),
            b"<a|b c>"
        );
    }
}
/// A pattern from `$(filter ...)`/`$(filter-out ...)`'s first argument: its
/// literal bytes (with any escaped `%` already collapsed) plus the index of
/// the first unescaped `%`, if any. `None` means a plain literal pattern.
struct FilterPattern {
    bytes: Vec<u8>,
    percent: Option<usize>,
}

fn func_filter_filterout(name: &[u8], args: &[&[u8]]) -> Vec<u8> {
    let is_filter = name == b"filter";

    let words: Vec<&[u8]> = tokens(args[1]).collect();
    if words.is_empty() {
        return Vec::new();
    }

    let mut literals = 0usize;
    let patterns: Vec<FilterPattern> = tokens(args[0])
        .map(|tok| {
            let (bytes, percent) = match crate::parser::find_percent_cached(tok) {
                crate::parser::FindPercentCached::AsIs(idx) => (tok.to_vec(), idx),
                crate::parser::FindPercentCached::Collapsed { mut buf, idx } => {
                    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
                    buf.truncate(end);
                    (buf, idx)
                }
            };
            if percent.is_none() {
                literals += 1;
            }
            FilterPattern { bytes, percent }
        })
        .collect();

    // Matches the C threshold for switching the literal-pattern fast path
    // from a linear scan to a hash-table lookup.
    let hashing = literals > 1 && literals.saturating_mul(words.len()) >= 10;

    let mut matched = vec![false; words.len()];

    // Word lookup table for the literal-pattern fast path, built only when
    // `hashing`: keyed by word content, valued by every index sharing that
    // content, so a matching literal pattern marks them all at once.
    let mut word_table: FxHashMap<&[u8], Vec<usize>> = FxHashMap::default();
    if hashing {
        word_table.reserve(words.len());
        for (i, w) in words.iter().enumerate() {
            word_table.entry(*w).or_default().push(i);
        }
    }

    for pat in &patterns {
        match pat.percent {
            Some(pi) => {
                let prefix = &pat.bytes[..pi];
                let suffix = &pat.bytes[pi + 1..];
                for (i, w) in words.iter().enumerate() {
                    matched[i] |= pattern_matches_parts(prefix, suffix, w);
                }
            }
            None if hashing => {
                if let Some(indices) = word_table.get(pat.bytes.as_slice()) {
                    for &i in indices {
                        matched[i] = true;
                    }
                }
            }
            None => {
                for (i, w) in words.iter().enumerate() {
                    matched[i] |= *w == pat.bytes.as_slice();
                }
            }
        }
    }

    let mut out = Vec::new();
    for (i, w) in words.iter().enumerate() {
        if matched[i] == is_filter {
            out.extend_from_slice(w);
            out.push(b' ');
        }
    }
    if !out.is_empty() {
        out.pop();
    }
    out
}
/// Collapse `bytes` to its whitespace-separated words rejoined by single
/// spaces — the transformation `$(strip ...)` performs. Word boundaries use
/// make's `MAP_BLANK | MAP_NEWLINE` separator class (not Unicode whitespace).
/// Every emitted word is non-empty, so the append-space-then-`pop` form is
/// byte-identical to the C loop's "emit a space after each word, then `o -= 1`".
fn strip_words(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut idx = 0usize;
    while idx < bytes.len() {
        // Skip the whitespace separating words.
        while idx < bytes.len() && stop_set(bytes[idx], MAP_BLANK | MAP_NEWLINE) {
            idx += 1;
        }
        let word_start = idx;
        while idx < bytes.len() && !stop_set(bytes[idx], MAP_BLANK | MAP_NEWLINE) {
            idx += 1;
        }
        if idx == word_start {
            break;
        }
        out.extend_from_slice(&bytes[word_start..idx]);
        out.push(b' ');
    }
    // Drop the trailing separator (no-op when nothing was emitted).
    out.pop();
    out
}
fn func_strip(
    ctx: &crate::execctx::ExecContext,
    mut o: *mut ::core::ffi::c_char,
    argv: *mut *mut ::core::ffi::c_char,
    _funcname: *const ::core::ffi::c_char,
) -> Result<*mut ::core::ffi::c_char, crate::build_result::BuildError> {
    // A safe `fn` still coerces to the function table's `unsafe fn` pointer; the
    // only unsafe is the FFI at the edges. SAFETY: the dispatcher passes an
    // `argv` of at least `maximum_args` NUL-terminated C strings (`strip` has
    // min = max = 1), so `argv[0]` is valid.
    let stripped = strip_words(unsafe {
        ::core::ffi::CStr::from_ptr(*argv.offset(0_i32 as isize)).to_bytes()
    });
    if !stripped.is_empty() {
        // SAFETY: `o` is the caller's variable-buffer output cursor and
        // `stripped` is a valid byte buffer of the given length.
        o = unsafe {
            variable_buffer_output(
                ctx,
                o,
                stripped.as_ptr() as *const ::core::ffi::c_char,
                stripped.len() as size_t,
            )
        };
    }
    Ok(o)
}
unsafe fn func_error(
    ctx: &crate::execctx::ExecContext,
    o: *mut ::core::ffi::c_char,
    argv: *mut *mut ::core::ffi::c_char,
    funcname: *const ::core::ffi::c_char,
) -> Result<*mut ::core::ffi::c_char, crate::build_result::BuildError> {
    use crate::parser::LogFunction;
    // The dispatcher passes a NUL-terminated `funcname` and an `argv` holding
    // at least one NUL-terminated argument (`error`/`warning`/`info` all have
    // min = max = 1); borrow both once as `CStr` so lengths come from the
    // slice instead of repeated `strlen` walks.
    let name = ::core::ffi::CStr::from_ptr(funcname);
    let arg = ::core::ffi::CStr::from_ptr(*argv);
    // Classify the diagnostic function through the typed AST layer instead of
    // switching on the raw first byte of the name.
    match LogFunction::from_funcname(name.to_bytes()) {
        Some(LogFunction::Error) => Err(fatal_err(
            ctx,
            ctx.reading_file.0.get(),
            arg.to_bytes().len(),
            c"%s".as_ptr(),
            &[FmtArg::Str(arg.as_ptr())],
        )),
        Some(LogFunction::Warning) => {
            error(
                ctx,
                ctx.reading_file.0.get(),
                arg.to_bytes().len(),
                c"%s".as_ptr(),
                &[FmtArg::Str(arg.as_ptr())],
            );
            Ok(o)
        }
        Some(LogFunction::Info) => {
            // $(info ...): "<arg>\n" on stdout, built in an owned,
            // NUL-terminated buffer for `outputs`.
            let mut msg = Vec::with_capacity(arg.to_bytes().len() + 2);
            msg.extend_from_slice(arg.to_bytes());
            msg.extend_from_slice(b"\n\0");
            outputs(ctx, 0, msg.as_ptr().cast());
            Ok(o)
        }
        None => Err(fatal_err(
            ctx,
            ctx.expanding_var_floc(),
            name.to_bytes().len(),
            c"INTERNAL: func_error: '%s'".as_ptr(),
            &[FmtArg::Str(name.as_ptr())],
        )),
    }
}
#[cfg(test)]
mod func_error_tests {
    use super::*;

    /// The pre-cleanup c2rust body, kept verbatim as a differential oracle.
    unsafe fn func_error_unsafe_oracle(
        ctx: &crate::execctx::ExecContext,
        o: *mut ::core::ffi::c_char,
        argv: *mut *mut ::core::ffi::c_char,
        funcname: *const ::core::ffi::c_char,
    ) -> Result<*mut ::core::ffi::c_char, crate::build_result::BuildError> {
        let logfn = crate::parser::LogFunction::from_funcname(
            ::std::ffi::CStr::from_ptr(funcname).to_bytes(),
        );
        match logfn {
            Some(crate::parser::LogFunction::Error) => {
                return Err(fatal_err(
                    ctx,
                    ctx.reading_file.0.get(),
                    strlen(*argv.offset(0_i32 as isize)) as size_t,
                    b"%s\0" as *const u8 as *const ::core::ffi::c_char,
                    &[FmtArg::Str(
                        (*argv.offset(0_i32 as isize)) as *const ::core::ffi::c_char,
                    )],
                ));
            }
            Some(crate::parser::LogFunction::Warning) => {
                error(
                    ctx,
                    ctx.reading_file.0.get(),
                    strlen(*argv.offset(0_i32 as isize)) as size_t,
                    b"%s\0" as *const u8 as *const ::core::ffi::c_char,
                    &[FmtArg::Str(
                        (*argv.offset(0_i32 as isize)) as *const ::core::ffi::c_char,
                    )],
                );
            }
            Some(crate::parser::LogFunction::Info) => {
                let src = *argv.offset(0_i32 as isize);
                let len = strlen(src) as usize;
                let mut msg = Vec::<u8>::with_capacity(len + 2);
                msg.extend_from_slice(::core::slice::from_raw_parts(src as *const u8, len));
                msg.push(b'\n');
                msg.push(0);
                outputs(ctx, 0, msg.as_ptr() as *const ::core::ffi::c_char);
            }
            _ => {
                return Err(fatal_err(
                    ctx,
                    ctx.expanding_var_floc(),
                    strlen(funcname) as size_t,
                    b"INTERNAL: func_error: '%s'\0" as *const u8 as *const ::core::ffi::c_char,
                    &[FmtArg::Str((funcname) as *const ::core::ffi::c_char)],
                ));
            }
        }
        Ok(o)
    }

    /// The non-fatal arms (`warning`, `info`) print and hand back the output
    /// cursor unchanged; the safe and oracle bodies must agree on that for
    /// every argument shape. (The fatal arms run `die_cleanup`, which a unit
    /// test must not trigger; the fixtures cover them against the C oracle.)
    #[test]
    fn func_error_matches_unsafe_oracle() {
        let ctx = crate::execctx::ExecContext::default();
        let mut buf = [0 as ::core::ffi::c_char; 4];
        let o = buf.as_mut_ptr();
        for name in [c"warning", c"info"] {
            for arg in [c"", c"msg", c"two words", c"tab\there"] {
                let mut argv = [arg.as_ptr().cast_mut(), ::core::ptr::null_mut()];
                // SAFETY: `argv` holds one valid NUL-terminated argument and
                // `name` is a NUL-terminated `error`/`warning`/`info` name.
                let (got, want) = unsafe {
                    (
                        func_error(&ctx, o, argv.as_mut_ptr(), name.as_ptr()),
                        func_error_unsafe_oracle(&ctx, o, argv.as_mut_ptr(), name.as_ptr()),
                    )
                };
                assert_eq!(got.ok(), Some(o), "{name:?} {arg:?}");
                assert_eq!(want.ok(), Some(o), "{name:?} {arg:?}");
            }
        }
    }
}
/// Alphabetically sort the whitespace-separated words of `bytes`, drop
/// duplicates, and rejoin single-space-separated — the transformation
/// `$(sort ...)` performs. Duplicates are byte-equal, hence adjacent after
/// sorting, so `dedup` removes them. Every retained word is non-empty, so the
/// append-space-then-`pop` form matches the C loop's trailing `o -= 1`.
fn sort_words(bytes: &[u8]) -> Vec<u8> {
    let mut words: Vec<&[u8]> = tokens(bytes).collect();
    let mut out = Vec::new();
    if !words.is_empty() {
        words.sort_by(|a, b| alpha_cmp(a, b));
        words.dedup();
        for w in words {
            out.extend_from_slice(w);
            out.push(b' ');
        }
        out.pop();
    }
    out
}
fn func_sort(
    ctx: &crate::execctx::ExecContext,
    mut o: *mut ::core::ffi::c_char,
    argv: *mut *mut ::core::ffi::c_char,
    _funcname: *const ::core::ffi::c_char,
) -> Result<*mut ::core::ffi::c_char, crate::build_result::BuildError> {
    // A safe `fn` still coerces to the function table's `unsafe fn` pointer; the
    // only unsafe is the FFI at the edges. SAFETY: the dispatcher passes an
    // `argv` of at least `maximum_args` NUL-terminated C strings (`sort` has
    // min = max = 1), so `argv[0]` is valid.
    let sorted =
        sort_words(unsafe { ::core::ffi::CStr::from_ptr(*argv.offset(0_i32 as isize)).to_bytes() });
    if !sorted.is_empty() {
        // SAFETY: `o` is the caller's variable-buffer output cursor and `sorted`
        // is a valid byte buffer of the given length.
        o = unsafe {
            variable_buffer_output(
                ctx,
                o,
                sorted.as_ptr() as *const ::core::ffi::c_char,
                sorted.len() as size_t,
            )
        };
    }
    Ok(o)
}
#[cfg(test)]
mod strip_sort_tests {
    //! AGENTS.md rule #3: the pre-conversion `unsafe` bodies of `func_strip`
    //! and `func_sort` are preserved *verbatim* below as `*_unsafe_oracle` and
    //! driven through the real variable-output buffer alongside the converted
    //! safe handlers, asserting the emitted bytes are identical — including the
    //! per-word `variable_buffer_output` calls and the trailing `o -= 1` trim
    //! the safe versions replaced with an owned buffer + `pop()`.
    use {
        super::{MAP_BLANK, MAP_NEWLINE, func_sort, func_strip, size_t, stop_set, tokens},
        crate::{
            entry::initialize_stopchar_map,
            expand::{VARIABLE_BUFFER_TEST_LOCK, initialize_variable_output},
            misc::alpha_cmp,
        },
        std::ffi::{CString, c_char},
    };

    // Since #442 the raw-ABI handlers return `Result`, while the verbatim-C
    // oracles they are compared against still return the bare output cursor
    // (AGENTS.md rule 3 keeps those byte-identical to the translated source).
    // These shims bridge the two shapes. Every input this harness drives is a
    // valid, non-fatal one — the rejection paths are covered separately — so
    // `Ok` is the only reachable arm.
    unsafe fn func_strip_checked(
        ctx: &crate::execctx::ExecContext,
        o: *mut c_char,
        argv: *mut *mut c_char,
        name: *const c_char,
    ) -> *mut c_char {
        func_strip(ctx, o, argv, name).expect("harness drives only valid inputs")
    }
    unsafe fn func_sort_checked(
        ctx: &crate::execctx::ExecContext,
        o: *mut c_char,
        argv: *mut *mut c_char,
        name: *const c_char,
    ) -> *mut c_char {
        func_sort(ctx, o, argv, name).expect("harness drives only valid inputs")
    }
    type Handler = unsafe fn(
        &crate::execctx::ExecContext,
        *mut c_char,
        *mut *mut c_char,
        *const c_char,
    ) -> *mut c_char;

    /// Verbatim pre-conversion `func_strip`: emit each word followed by a
    /// separator space via `variable_buffer_output`, then trim the trailing
    /// space by walking the cursor back one byte.
    unsafe fn func_strip_unsafe_oracle(
        ctx: &crate::execctx::ExecContext,
        mut o: *mut c_char,
        argv: *mut *mut c_char,
        mut _funcname: *const c_char,
    ) -> *mut c_char {
        let s: *const c_char = *argv.offset(0_i32 as isize);
        let bytes = ::core::ffi::CStr::from_ptr(s).to_bytes();
        let mut idx = 0usize;
        let mut doneany = false;
        while idx < bytes.len() {
            while idx < bytes.len() && stop_set(bytes[idx], MAP_BLANK | MAP_NEWLINE) {
                idx += 1;
            }
            let word_start = idx;
            while idx < bytes.len() && !stop_set(bytes[idx], MAP_BLANK | MAP_NEWLINE) {
                idx += 1;
            }
            let word_len = idx - word_start;
            if word_len == 0 {
                break;
            }
            o = super::variable_buffer_output(
                ctx,
                o,
                bytes[word_start..].as_ptr() as *const c_char,
                word_len as size_t,
            );
            o = super::variable_buffer_output(ctx, o, b" \0" as *const u8 as *const c_char, 1);
            doneany = true;
        }
        if doneany {
            o = o.offset(-1_i32 as isize);
        }
        o
    }

    /// Verbatim pre-conversion `func_sort`: sort/dedup the tokens, emit each
    /// followed by a separator space, then trim the trailing space by walking
    /// the cursor back one byte.
    unsafe fn func_sort_unsafe_oracle(
        ctx: &crate::execctx::ExecContext,
        mut o: *mut c_char,
        argv: *mut *mut c_char,
        mut _funcname: *const c_char,
    ) -> *mut c_char {
        let bytes = ::core::ffi::CStr::from_ptr(*argv.offset(0_i32 as isize)).to_bytes();
        let mut words: Vec<&[u8]> = tokens(bytes).collect();
        if !words.is_empty() {
            words.sort_by(|a, b| alpha_cmp(a, b));
            words.dedup();
            for w in words {
                o = super::variable_buffer_output(
                    ctx,
                    o,
                    w.as_ptr() as *const c_char,
                    w.len() as size_t,
                );
                o = super::variable_buffer_output(ctx, o, b" \0" as *const u8 as *const c_char, 1);
            }
            o = o.offset(-1_i32 as isize);
        }
        o
    }

    /// Drive `handler` with a single argument through a freshly initialized
    /// variable-output buffer and return the bytes it wrote (`[start, end)`).
    unsafe fn emit(handler: Handler, arg: &[u8]) -> Vec<u8> {
        let _g = VARIABLE_BUFFER_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        initialize_stopchar_map();
        let cstr = CString::new(arg).unwrap();
        let mut argv: [*mut c_char; 2] = [cstr.as_ptr() as *mut c_char, ::core::ptr::null_mut()];
        let name = CString::new("f").unwrap();
        let ctx = crate::execctx::ExecContext::default();
        let start = initialize_variable_output(&ctx);
        let end = handler(&ctx, start, argv.as_mut_ptr(), name.as_ptr());
        // `variable_buffer_output` may `xrealloc` and move the buffer, so
        // `start` can be stale after the call. Measure the written span from the
        // current base (`ctx.variable_buffer`), which `end` is guaranteed to
        // point into, rather than the possibly-freed `start`.
        let base = ctx.variable_buffer.ptr();
        assert!(!base.is_null());
        let len = end.offset_from(base);
        assert!(len >= 0, "output cursor moved before the buffer start");
        let out = ::core::slice::from_raw_parts(base as *const u8, len as usize).to_vec();
        // Keep `cstr` alive until after the handler has read `argv`.
        drop(cstr);
        out
    }

    fn assert_matches(safe: Handler, oracle: Handler, arg: &[u8]) {
        let got = unsafe { emit(safe, arg) };
        let want = unsafe { emit(oracle, arg) };
        assert_eq!(
            got, want,
            "safe vs unsafe oracle diverged for input {arg:?}"
        );
    }

    #[test]
    fn func_strip_matches_unsafe_oracle() {
        let cases: &[&[u8]] = &[
            b"",
            b"   ",
            b"a",
            b"a b c",
            b"  a   b  ",
            b"a\tb\nc",
            b"\ta\t",
        ];
        for &c in cases {
            assert_matches(func_strip_checked, func_strip_unsafe_oracle, c);
        }
        // Exact bytes for the documented collapse.
        assert_eq!(unsafe { emit(func_strip_checked, b"  a   b  ") }, b"a b");
        assert!(unsafe { emit(func_strip_checked, b"   ") }.is_empty());
    }

    #[test]
    fn func_sort_matches_unsafe_oracle() {
        let cases: &[&[u8]] = &[
            b"",
            b"foo",
            b"foo bar baz",
            b"c b a",
            b"foo foo bar bar", // duplicates collapse
            b"  b   a  ",       // irregular whitespace
            b"2 10 1",          // byte order, not numeric
        ];
        for &c in cases {
            assert_matches(func_sort_checked, func_sort_unsafe_oracle, c);
        }
        // Exact bytes: sorted, de-duplicated, single-space-joined.
        assert_eq!(
            unsafe { emit(func_sort_checked, b"foo foo bar") },
            b"bar foo"
        );
        assert!(unsafe { emit(func_sort_checked, b"") }.is_empty());
    }
}
/// Is `c` whitespace in make's `MAP_SPACE` class (`next_token`'s skip set):
/// space, tab, newline, vertical tab, form feed, or carriage return? This is
/// the ASCII `isspace` set; it deliberately does not use Unicode whitespace,
/// which would widen make's language definition (e.g. U+00A0).
fn is_map_space(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

/// Outcome of parsing a textual integer with [`parse_textint`].
enum TextInt {
    /// The (post-whitespace) value is empty.
    Empty,
    /// The value is not a well-formed integer (no digits, or trailing junk).
    NotNumeric,
    /// A valid integer. `sign` is `-1`/`0`/`+1` for negative-nonzero / zero /
    /// positive-nonzero; `num_start..num_end` is the run of significant digits
    /// (leading zeros stripped), as offsets into the token slice.
    Parsed {
        sign: i32,
        num_start: usize,
        num_end: usize,
    },
}

/// Pure mirror of make's `parse_textint` digit/sign parsing, over the token
/// slice `t` (the bytes from `next_token(number)`, without the NUL).
fn classify_textint(t: &[u8]) -> TextInt {
    if t.is_empty() {
        return TextInt::Empty;
    }
    let negative = t[0] == b'-';
    let mut i = 0;
    if negative || t[0] == b'+' {
        i = 1;
    }
    let after_sign = i;
    while i < t.len() && t[i] == b'0' {
        i += 1;
    }
    let num_start = i;
    while i < t.len() && t[i].is_ascii_digit() {
        i += 1;
    }
    let num_end = i;
    // No digits at all after the sign, or non-whitespace trailing the number.
    let trailing_ok = t[num_end..].iter().all(|&c| is_map_space(c));
    if num_end == after_sign || !trailing_ok {
        return TextInt::NotNumeric;
    }
    let nonzero = (num_start != num_end) as i32;
    let sign = if negative { -nonzero } else { nonzero };
    TextInt::Parsed {
        sign,
        num_start,
        num_end,
    }
}

/// Parse a textual integer the way make's `parse_textint` does: skip leading
/// `MAP_SPACE` whitespace (`next_token`), then classify the rest. On success
/// returns the sign (`-1`/`0`/`+1`) and the significant digits (leading zeros
/// stripped, empty for zero) as a sub-slice of `number`; on failure returns
/// the [`TextInt`] diagnostic class (`Empty` or `NotNumeric`). Pure.
fn parse_textint(number: &[u8]) -> Result<(i32, &[u8]), TextInt> {
    let lead = number
        .iter()
        .position(|&c| !is_map_space(c))
        .unwrap_or(number.len());
    let t = &number[lead..];
    match classify_textint(t) {
        TextInt::Parsed {
            sign,
            num_start,
            num_end,
        } => Ok((sign, &t[num_start..num_end])),
        failure => Err(failure),
    }
}

/// Which optional result argument of `$(intcmp lhs,rhs[,lt[,eq[,gt]]])` to
/// expand, as an index into the `n_extra` arguments after the two operands,
/// or `None` when nothing is expanded. An omitted `gt` falls back to `eq`;
/// an omitted `eq` expands to nothing. Pure.
fn intcmp_branch(cmp: i32, n_extra: usize) -> Option<usize> {
    let idx = match cmp.cmp(&0) {
        ::core::cmp::Ordering::Less => 0,
        ::core::cmp::Ordering::Equal => 1,
        ::core::cmp::Ordering::Greater if n_extra >= 3 => 2,
        ::core::cmp::Ordering::Greater => 1,
    };
    (idx < n_extra).then_some(idx)
}
/// Compare two integers parsed by `parse_textint`, given each one's sign
/// (`-1`, `0`, or `+1`) and the byte span of its magnitude digits as the
/// parser delimited them. Returns a value `< 0`, `0`, or `> 0` following
/// `intcmp`'s rules: order by sign first, then by digit count, then by a
/// byte-wise comparison of the digits, flipping the result for negatives.
/// Pure: depends only on its arguments.
fn compare_textint(lsign: i32, ldigits: &[u8], rsign: i32, rdigits: &[u8]) -> i32 {
    let mut cmp = lsign - rsign;
    if cmp == 0 {
        cmp = (ldigits.len() > rdigits.len()) as i32 - (ldigits.len() < rdigits.len()) as i32;
        if cmp == 0 {
            cmp = match ldigits.cmp(rdigits) {
                ::core::cmp::Ordering::Less => -1,
                ::core::cmp::Ordering::Equal => 0,
                ::core::cmp::Ordering::Greater => 1,
            };
        }
        if lsign < 0 {
            cmp = -cmp;
        }
    }
    cmp
}

/// `$(intcmp lhs,rhs[,lt[,eq[,gt]]])`: compare two integers of arbitrary
/// length; with no result arguments, echo the (normalised) value when equal.
/// Rejects an empty or non-numeric operand with a fatal
/// [`BuildError`](crate::build_result::BuildError).
///
/// # Safety
///
/// `argv` must be the dispatcher's NULL-terminated array of 2..=5
/// NUL-terminated C strings, and `o` the current variable-buffer cursor.
unsafe fn func_intcmp(
    ctx: &crate::execctx::ExecContext,
    mut o: *mut ::core::ffi::c_char,
    argv: *mut *mut ::core::ffi::c_char,
    _funcname: *const ::core::ffi::c_char,
) -> Result<*mut ::core::ffi::c_char, crate::build_result::BuildError> {
    let argc = (0..).take_while(|&i| !(*argv.add(i)).is_null()).count();
    let args = ::core::slice::from_raw_parts(argv, argc);
    let lhs = ExpandedArg::new(ctx, args[0], ::core::ptr::null())?;
    let rhs = ExpandedArg::new(ctx, args[1], ::core::ptr::null())?;
    let msgs = [
        c"non-numeric first argument to 'intcmp' function",
        c"non-numeric second argument to 'intcmp' function",
    ];
    let mut operands: [(i32, &[u8]); 2] = [(0, b""); 2];
    for ((slot, arg), msg) in operands.iter_mut().zip([&lhs, &rhs]).zip(msgs) {
        let number = ::core::ffi::CStr::from_ptr(arg.as_ptr());
        *slot = match parse_textint(number.to_bytes()) {
            Ok(parsed) => parsed,
            Err(TextInt::NotNumeric) => {
                return Err(fatal_err(
                    ctx,
                    ctx.expanding_var_floc(),
                    msg.to_bytes().len().wrapping_add(number.to_bytes().len()),
                    c"%s: '%s'".as_ptr(),
                    &[FmtArg::Str(msg.as_ptr()), FmtArg::Str(number.as_ptr())],
                ));
            }
            Err(_) => {
                return Err(fatal_err(
                    ctx,
                    ctx.expanding_var_floc(),
                    msg.to_bytes().len(),
                    c"%s: empty value".as_ptr(),
                    &[FmtArg::Str(msg.as_ptr())],
                ));
            }
        };
    }
    let [(lsign, ldigits), (rsign, rdigits)] = operands;
    let cmp = compare_textint(lsign, ldigits, rsign, rdigits);
    let extra = &args[2..];
    if extra.is_empty() && cmp == 0 {
        if lsign < 0 {
            o = variable_buffer_output(ctx, o, c"-".as_ptr(), 1);
        }
        // Zero has no significant digits left after stripping; echo one `0`.
        let digits: &[u8] = if lsign == 0 { b"0" } else { ldigits };
        o = variable_buffer_output(ctx, o, digits.as_ptr().cast(), digits.len());
    }
    if let Some(i) = intcmp_branch(cmp, extra.len()) {
        let expansion = ExpandedArg::new(ctx, extra[i], ::core::ptr::null())?;
        let len = ::core::ffi::CStr::from_ptr(expansion.as_ptr()).count_bytes();
        o = variable_buffer_output(ctx, o, expansion.as_ptr(), len);
    }
    Ok(o)
}
/// Byte offsets `[start, end)` of the make-whitespace-trimmed content of
/// `bytes`, or `None` when the span is empty (an empty or all-whitespace
/// argument). This is the span the boolean builtins (`if`/`or`/`and`) feed to
/// `expand_argument`; it replaces the C `begp = arg; endp = arg + strlen - 1;
/// strip_whitespace(&begp, &endp)` pointer walk with slice indexing over the
/// same `MAP_BLANK | MAP_NEWLINE` whitespace class.
fn trimmed_span_offsets(bytes: &[u8]) -> Option<(usize, usize)> {
    let (lead, trail) = trim_whitespace_span(bytes, |c| stop_set(c, MAP_BLANK | MAP_NEWLINE));
    if lead + trail >= bytes.len() {
        None
    } else {
        Some((lead, bytes.len() - trail))
    }
}

/// Expand argument `arg` after trimming leading/trailing make-whitespace,
/// mirroring the C `strip_whitespace` + `expand_argument` pair. Returns `None`
/// when the trimmed span is empty (the `begp > endp` state the C loops leave
/// behind). The `[start, end)` slice pointers are derived by indexing the
/// argument bytes rather than by raw `begp`/`endp` pointer arithmetic.
///
/// A safe `fn`: the only `unsafe` is the FFI at the edges (`CStr::from_ptr`,
/// `ExpandedArg::new` → `expand_argument`).
fn expand_trimmed(
    ctx: &crate::execctx::ExecContext,
    arg: *const ::core::ffi::c_char,
) -> Result<Option<ExpandedArg>, crate::build_result::BuildError> {
    // SAFETY: `arg` is a NUL-terminated C string supplied by the dispatcher.
    let with_nul = unsafe { ::core::ffi::CStr::from_ptr(arg) }.to_bytes_with_nul();
    let content = &with_nul[..with_nul.len() - 1];
    let Some((start, end)) = trimmed_span_offsets(content) else {
        return Ok(None);
    };
    // Index a NUL-inclusive view so the end pointer stays dereferenceable:
    // when the trimmed span has no trailing whitespace `end == content.len()`,
    // and `with_nul[end..]` then points *at* the terminator (in-bounds) rather
    // than one past a NUL-excluding `to_bytes()` slice. `expand_argument`
    // dereferences a non-null `end` to test for NUL, so it must be valid.
    let beg = with_nul[start..].as_ptr() as *const ::core::ffi::c_char;
    let end = with_nul[end..].as_ptr() as *const ::core::ffi::c_char;
    // SAFETY: `beg`/`end` index the NUL-inclusive slice, so both are valid,
    // in-bounds, dereferenceable pointers into the argument buffer.
    Ok(Some(unsafe { ExpandedArg::new(ctx, beg, end)? }))
}
unsafe fn func_if(
    ctx: &crate::execctx::ExecContext,
    mut o: *mut ::core::ffi::c_char,
    mut argv: *mut *mut ::core::ffi::c_char,
    mut _funcname: *const ::core::ffi::c_char,
) -> Result<*mut ::core::ffi::c_char, crate::build_result::BuildError> {
    // The condition is true when its trimmed, expanded text is non-empty (first
    // byte is not the terminating NUL), matching the C `*expansion != '\0'`.
    let condition =
        expand_trimmed(ctx, *argv.offset(0_i32 as isize))?.is_some_and(|e| *e.as_ptr() != 0);
    // then-branch is argv[1]; else-branch is argv[2]. Skip the extra argument
    // when the condition is false.
    argv = argv.offset((1 + (!condition) as i32) as isize);
    if !(*argv).is_null() {
        let expansion = ExpandedArg::new(ctx, *argv, ::core::ptr::null::<::core::ffi::c_char>())?;
        o = variable_buffer_output(
            ctx,
            o,
            expansion.as_ptr(),
            strlen(expansion.as_ptr()) as size_t,
        );
    }
    Ok(o)
}
unsafe fn func_or(
    ctx: &crate::execctx::ExecContext,
    mut o: *mut ::core::ffi::c_char,
    mut argv: *mut *mut ::core::ffi::c_char,
    mut _funcname: *const ::core::ffi::c_char,
) -> Result<*mut ::core::ffi::c_char, crate::build_result::BuildError> {
    while !(*argv).is_null() {
        if let Some(expansion) = expand_trimmed(ctx, *argv)? {
            let result = strlen(expansion.as_ptr()) as size_t;
            if result != 0 {
                o = variable_buffer_output(ctx, o, expansion.as_ptr(), result);
                break;
            }
        }
        argv = argv.offset(1_i32 as isize);
    }
    Ok(o)
}
unsafe fn func_and(
    ctx: &crate::execctx::ExecContext,
    mut o: *mut ::core::ffi::c_char,
    mut argv: *mut *mut ::core::ffi::c_char,
    mut _funcname: *const ::core::ffi::c_char,
) -> Result<*mut ::core::ffi::c_char, crate::build_result::BuildError> {
    loop {
        // An empty argument (empty trimmed span) makes the whole `$(and ...)`
        // empty, matching the C `begp > endp` early return.
        let Some(expansion) = expand_trimmed(ctx, *argv)? else {
            return Ok(o);
        };
        let result = strlen(expansion.as_ptr()) as size_t;
        if result == 0 {
            break;
        }
        argv = argv.offset(1_i32 as isize);
        if (*argv).is_null() {
            o = variable_buffer_output(ctx, o, expansion.as_ptr(), result);
            break;
        }
        // More arguments remain: drop this expansion and evaluate the next.
    }
    Ok(o)
}
#[cfg(test)]
mod trimmed_span_tests {
    //! `trimmed_span_offsets` replaces the boolean builtins' `begp/endp`
    //! pointer-arithmetic whitespace trim. Validate it against the *actual*
    //! pre-conversion path — the real `strip_whitespace` walked over a
    //! NUL-terminated buffer — so agreement proves the arithmetic removal is
    //! byte-for-byte behavior-preserving.
    use {
        super::{
            MAP_BLANK, MAP_NEWLINE, stop_set, strip_whitespace, trim_whitespace_span,
            trimmed_span_offsets,
        },
        crate::entry::initialize_stopchar_map,
        std::ffi::c_char,
    };

    /// Verbatim copy of the pre-conversion two-cursor `strip_whitespace`,
    /// preserved as a behavioral oracle for the safe slice version.
    unsafe fn strip_whitespace_unsafe_oracle(
        begpp: *mut *const ::core::ffi::c_char,
        endpp: *mut *const ::core::ffi::c_char,
    ) -> *mut ::core::ffi::c_char {
        let beg = *begpp;
        let end = *endpp;
        if !beg.is_null() && end >= beg {
            let len = (end as usize - beg as usize) + 1;
            let span = ::core::slice::from_raw_parts(beg as *const u8, len);
            let (lead, trail) =
                trim_whitespace_span(span, |c| stop_set(c, MAP_BLANK | MAP_NEWLINE));
            *begpp = span[lead..].as_ptr() as *const ::core::ffi::c_char;
            *endpp = span[len - 1 - trail..].as_ptr() as *const ::core::ffi::c_char;
        }
        *begpp as *mut ::core::ffi::c_char
    }

    /// Pre-conversion span computation: `begp = arg; endp = arg + strlen - 1;
    /// strip_whitespace(&begp, &endp)`, then read back `[start, end)` offsets
    /// (`None` when `begp > endp`, i.e. empty/all-whitespace).
    fn oracle(bytes: &[u8]) -> Option<(usize, usize)> {
        if bytes.is_empty() {
            // The C code sets `endp = arg - 1` here; `begp > endp` immediately,
            // so the span is empty. Handled directly to avoid forming an
            // out-of-bounds pointer in the oracle.
            return None;
        }
        let cbuf: Vec<u8> = bytes.iter().copied().chain(std::iter::once(0)).collect();
        unsafe {
            let base = cbuf.as_ptr() as *const c_char;
            let mut begp: *const c_char = base;
            let mut endp: *const c_char = base.add(bytes.len()).offset(-1);
            strip_whitespace_unsafe_oracle(&raw mut begp, &raw mut endp);
            if begp > endp {
                return None;
            }
            Some((
                begp.offset_from(base) as usize,
                endp.offset_from(base) as usize + 1,
            ))
        }
    }

    #[test]
    fn matches_strip_whitespace_pointer_walk() {
        initialize_stopchar_map();
        let cases: &[&[u8]] = &[
            b"",
            b"   ",
            b"\t\n ",
            b"x",
            b"  x  ",
            b"a b",
            b"\t\na\r ",
            b"  ab cd  ",
            b"no-trim",
            b" \tlead",
            b"trail\n ",
        ];
        for &c in cases {
            assert_eq!(trimmed_span_offsets(c), oracle(c), "input {c:?}");
            // The safe `strip_whitespace` must yield exactly the span the
            // preserved pointer walk leaves between its cursors.
            let expected: &[u8] = match oracle(c) {
                Some((s, e)) => &c[s..e],
                None => b"",
            };
            assert_eq!(strip_whitespace(c), expected, "input {c:?}");
        }
        assert_eq!(strip_whitespace(b" \t foo.c bar.c \n"), b"foo.c bar.c");
        assert_eq!(strip_whitespace(b""), b"");
        assert_eq!(strip_whitespace(b" \n\t"), b"");
        // Exact spans for a couple of documented cases.
        assert_eq!(trimmed_span_offsets(b"  ab cd  "), Some((2, 7)));
        assert_eq!(trimmed_span_offsets(b"   "), None);
    }
}
unsafe fn func_wildcard(
    ctx: &crate::execctx::ExecContext,
    mut o: *mut ::core::ffi::c_char,
    argv: *mut *mut ::core::ffi::c_char,
    mut _funcname: *const ::core::ffi::c_char,
) -> Result<*mut ::core::ffi::c_char, crate::build_result::BuildError> {
    // `map` rather than `?`: the glob's verdict is the whole function, so
    // threading it through keeps this frame branch-free.
    string_glob(ctx, *argv.offset(0_i32 as isize)).map(|names| {
        o = variable_buffer_output(
            ctx,
            o,
            names.as_ptr() as *const ::core::ffi::c_char,
            names.len() as size_t,
        );
        o
    })
}
unsafe fn func_eval(
    ctx: &crate::execctx::ExecContext,
    o: *mut ::core::ffi::c_char,
    argv: *mut *mut ::core::ffi::c_char,
    mut _funcname: *const ::core::ffi::c_char,
) -> Result<*mut ::core::ffi::c_char, crate::build_result::BuildError> {
    let mut buf: *mut ::core::ffi::c_char = ::core::ptr::null_mut::<::core::ffi::c_char>();
    let mut len: size_t = 0;
    install_variable_buffer(ctx, &raw mut buf, &raw mut len);
    // #563 left this bridging through `exit_on_err` because the dispatch ABI
    // could not carry a `Result`; since #442 flipped it, a failed `$(eval …)`
    // propagates instead. The result is still held rather than `?`-ed on the
    // spot so the variable buffer is restored first — the error path must not
    // leave it swapped out (#432 Phase B).
    let evaluated = eval_buffer(ctx, *argv.offset(0_i32 as isize));
    restore_variable_buffer(ctx, buf, len);
    evaluated?;
    Ok(o)
}
unsafe fn func_value(
    ctx: &crate::execctx::ExecContext,
    mut o: *mut ::core::ffi::c_char,
    argv: *mut *mut ::core::ffi::c_char,
    mut _funcname: *const ::core::ffi::c_char,
) -> Result<*mut ::core::ffi::c_char, crate::build_result::BuildError> {
    let name = ::core::ffi::CStr::from_ptr(*argv);
    // A miss expands to nothing; a hit copies the raw (unexpanded) value.
    if let Some(v) = lookup_variable(ctx, name.as_ptr(), name.count_bytes())?.as_ref() {
        let value = ::core::ffi::CStr::from_ptr(v.value).to_bytes();
        o = variable_buffer_output(ctx, o, value.as_ptr().cast(), value.len());
    }
    Ok(o)
}

#[cfg(test)]
mod func_value_tests {
    use {
        super::{
            define_variable_in_set, lookup_variable, o_file, size_t, strlen, variable,
            variable_buffer_output,
        },
        crate::expand::{VARIABLE_BUFFER_TEST_LOCK, initialize_variable_output},
        std::ffi::{CString, c_char},
    };

    /// AGENTS.md rule #3: the pre-conversion body of `func_value`, verbatim.
    unsafe fn func_value_unsafe_oracle(
        ctx: &crate::execctx::ExecContext,
        mut o: *mut c_char,
        argv: *mut *mut c_char,
        mut _funcname: *const c_char,
    ) -> Result<*mut c_char, crate::build_result::BuildError> {
        let v: *mut variable = lookup_variable(
            ctx,
            *argv.offset(0_i32 as isize),
            strlen(*argv.offset(0_i32 as isize)) as size_t,
        )?;
        if !v.is_null() {
            o = variable_buffer_output(ctx, o, (*v).value, strlen((*v).value) as size_t);
        }
        Ok(o)
    }

    type Handler = unsafe fn(
        &crate::execctx::ExecContext,
        *mut c_char,
        *mut *mut c_char,
        *const c_char,
    ) -> Result<*mut c_char, crate::build_result::BuildError>;

    /// Optionally define `name = value`, run `handler` with `argv = [name]`
    /// on a fresh output buffer, and return the bytes it wrote.
    unsafe fn emit(handler: Handler, name: &str, value: Option<&str>) -> Vec<u8> {
        let _g = VARIABLE_BUFFER_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let ctx = crate::execctx::ExecContext::default();
        crate::variable::init_hash_global_variable_set(&ctx);
        let cname = CString::new(name).unwrap();
        if let Some(value) = value {
            let cvalue = CString::new(value).unwrap();
            define_variable_in_set(
                &ctx,
                cname.as_ptr(),
                name.len(),
                cvalue.as_ptr(),
                o_file,
                1,
                ::core::ptr::null_mut(),
                ::core::ptr::null(),
            ).expect("test fixture defines a well-formed name");
        }
        let mut argv: [*mut c_char; 2] = [cname.as_ptr().cast_mut(), ::core::ptr::null_mut()];
        let fname = CString::new("value").unwrap();
        let start = initialize_variable_output(&ctx);
        let end = handler(&ctx, start, argv.as_mut_ptr(), fname.as_ptr())
            .expect("well-formed name never errors");
        // The buffer may have moved; measure from the current base.
        let base = ctx.variable_buffer.ptr();
        let len = usize::try_from(end.offset_from(base)).expect("cursor before buffer");
        ::core::slice::from_raw_parts(base.cast::<u8>(), len).to_vec()
    }

    #[test]
    fn func_value_matches_unsafe_oracle() {
        let cases: [(&str, Option<&str>); 4] = [
            ("FV_UNDEFINED", None),
            ("FV_EMPTY", Some("")),
            ("FV_PLAIN", Some("hello world")),
            ("FV_REF", Some("$(FV_PLAIN) $$x")),
        ];
        for (name, value) in cases {
            let got = unsafe { emit(super::func_value, name, value) };
            let want = unsafe { emit(func_value_unsafe_oracle, name, value) };
            assert_eq!(got, want, "diverged for {name}");
            assert_eq!(
                got,
                value.unwrap_or("").as_bytes(),
                "wrong output for {name}"
            );
        }
    }
}
/// Fold the first `buf.len()` bytes in place: each `\n` becomes a single space
/// and the `\r` of a `\r\n` pair is dropped. The write cursor never overtakes
/// the read cursor, so the rewrite is safe in place. Returns the new length.
///
/// With `trim_newlines` the result is cut immediately after the last
/// non-newline byte (dropping every trailing folded space); otherwise at most
/// one trailing space is kept. Mirrors the C `fold_newlines` exactly, including
/// its `last_nonnl == buffer - 1` "no non-newline seen" sentinel (here the
/// signed index `-1`) and the `dst - 2` trailing-space rule.
fn fold_newlines_bytes(buf: &mut [u8], trim_newlines: bool) -> usize {
    let mut dst = 0usize;
    let mut last_nonnl: isize = -1;
    let mut src = 0usize;
    while src < buf.len() && buf[src] != 0 {
        // A `\r` immediately followed by `\n` is skipped (the `\n` that follows
        // becomes the space); a trailing lone `\r` is a normal byte.
        let is_crlf = buf[src] == b'\r' && src + 1 < buf.len() && buf[src + 1] == b'\n';
        if !is_crlf {
            if buf[src] == b'\n' {
                buf[dst] = b' ';
            } else {
                last_nonnl = dst as isize;
                buf[dst] = buf[src];
            }
            dst += 1;
        }
        src += 1;
    }
    if !trim_newlines && last_nonnl < dst as isize - 2 {
        last_nonnl = dst as isize - 2;
    }
    (last_nonnl + 1) as usize
}

/// # Safety
///
/// `buffer` must be valid for reads and writes of `*length + 1` bytes — the
/// content plus the one extra slot for the terminating NUL the caller already
/// reserves; `length` must be valid.
unsafe fn fold_newlines(buffer: *mut ::core::ffi::c_char, length: *mut size_t, trim_newlines: i32) {
    let len = *length;
    // Include the caller's reserved NUL slot so the terminator is written by
    // indexing rather than raw pointer arithmetic.
    let buf = ::core::slice::from_raw_parts_mut(buffer as *mut u8, len + 1);
    let new_len = fold_newlines_bytes(&mut buf[..len], trim_newlines != 0);
    buf[new_len] = 0;
    *length = new_len as size_t;
}
/// Read the running `$(shell)` child's PID (`0` when none).
pub fn shell_function_pid(ctx: &crate::execctx::ExecContext) -> pid_t {
    ctx.shell_function_pid.0.load(Ordering::Relaxed)
}

#[cfg(test)]
mod shell_function_pid_tests {
    use super::*;

    /// `shell_function_pid()` reflects `ExecContext::shell_function_pid`: `0`
    /// when no `$(shell)` child is running, the PID while one is.
    #[test]
    fn accessor_tracks_atomic() {
        let ctx = crate::execctx::ExecContext::default();

        assert_eq!(shell_function_pid(&ctx), 0, "no child running");

        ctx.shell_function_pid.0.store(4242, Ordering::Relaxed);
        assert_eq!(shell_function_pid(&ctx), 4242, "reflects the running PID");
    }
}

/// Read the `$(shell)` completion flag: `0` while the child is still running,
/// `1` on success, `-1` when the shell could not be started.
fn shell_function_completed(ctx: &crate::execctx::ExecContext) -> i32 {
    ctx.shell_function_completed.0.load(Ordering::Relaxed)
}

#[cfg(test)]
mod shell_function_completed_tests {
    use super::*;

    /// `shell_function_completed()` reflects
    /// `ExecContext::shell_function_completed` across the three states the
    /// reaper callback can leave it in.
    #[test]
    fn accessor_tracks_atomic() {
        let ctx = crate::execctx::ExecContext::default();

        assert_eq!(shell_function_completed(&ctx), 0, "pending");

        ctx.shell_function_completed.0.store(1, Ordering::Relaxed);
        assert_eq!(shell_function_completed(&ctx), 1, "completed ok");

        ctx.shell_function_completed.0.store(-1, Ordering::Relaxed);
        assert_eq!(shell_function_completed(&ctx), -1, "failed to start");
    }
}
/// # Safety
///
/// C-style API operating on raw pointers inherited from the c2rust
/// translation; all pointer arguments must be valid for the call.
pub unsafe fn shell_completed(
    ctx: &crate::execctx::ExecContext,
    mut exit_code: i32,
    exit_sig: i32,
) -> Result<(), crate::build_result::BuildError> {
    let mut buf: [::core::ffi::c_char; 22] = [0; 22];
    ctx.shell_function_pid.0.store(0, Ordering::Relaxed);
    if exit_sig == 0 && exit_code == 127 {
        ctx.shell_function_completed
            .0
            .store(-1_i32, Ordering::Relaxed);
    } else {
        ctx.shell_function_completed.0.store(1, Ordering::Relaxed);
    }
    if exit_code == 0 && exit_sig > 0 {
        exit_code = 128 + exit_sig;
    }
    sprintf(
        &raw mut buf as *mut ::core::ffi::c_char,
        b"%d\0" as *const u8 as *const ::core::ffi::c_char,
        exit_code,
    );
    // `map` rather than `?` + `Ok(())`: the definition's verdict is this
    // function's whole result, so threading it through costs no decision point.
    crate::variable::define_named(
        ctx,
        b".SHELLSTATUS\0",
        &raw mut buf as *mut ::core::ffi::c_char,
        o_override,
        0,
    ).map(|_| ())
}
/// Read everything from pipe `fd` into an owned, growing buffer (was the inline
/// xmalloc/xrealloc read loop in `func_shell_base`). Retries on `EINTR`, grows
/// by 512 bytes when full, stops at EOF/error, and NUL-terminates. Returns the
/// buffer (kept fully initialized so a growth preserves bytes already read) and
/// the filled length.
///
/// Reading from an arbitrary descriptor into an owned slice cannot violate
/// memory safety (a bad `fd` just fails with `EBADF`, ending the read), so
/// this is a safe function.
fn read_all_pipe(fd: i32) -> (Vec<u8>, size_t) {
    let mut maxlen: usize = 200;
    let mut buffer: Vec<u8> = vec![0u8; maxlen + 1];
    let mut len: usize = 0;
    loop {
        if len == maxlen {
            maxlen += 512;
            buffer.resize(maxlen + 1, 0);
        }
        let chunk = &mut buffer[len..maxlen];
        // SAFETY: `chunk` is a live, exclusively borrowed slice, so `read` may
        // write up to `chunk.len()` bytes into it. libc `read` has no safe
        // std equivalent for a borrowed raw descriptor without another unsafe
        // call (`BorrowedFd::borrow_raw`), so this one block has to stay.
        let cc = unsafe { read(fd, chunk.as_mut_ptr().cast(), chunk.len()) };
        if cc == -1 && std::io::Error::last_os_error().raw_os_error() == Some(EINTR) {
            continue;
        }
        // EOF (0) or error (negative) ends the read.
        match usize::try_from(cc) {
            Ok(n) if n > 0 => len += n,
            _ => break,
        }
    }
    buffer[len] = 0;
    (buffer, len)
}

#[cfg(test)]
mod read_all_pipe_tests {
    use super::*;

    /// The original c2rust-shaped implementation, preserved verbatim as a
    /// differential oracle for the safe `read_all_pipe`.
    unsafe fn read_all_pipe_unsafe_oracle(fd: i32) -> (Vec<u8>, size_t) {
        let mut maxlen: size_t = 200;
        let mut buffer: Vec<u8> = vec![0u8; maxlen.wrapping_add(1) as usize];
        let mut i: size_t = 0;
        loop {
            if i == maxlen {
                maxlen = maxlen.wrapping_add(512);
                buffer.resize(maxlen.wrapping_add(1) as usize, 0);
            }
            let mut cc: i32;
            loop {
                cc = read(
                    fd,
                    buffer.as_mut_ptr().add(i as usize) as *mut ::core::ffi::c_void,
                    (maxlen as size_t).wrapping_sub(i as size_t),
                ) as i32;
                if !(cc == -1_i32 && *__errno_location() == EINTR) {
                    break;
                }
            }
            if cc <= 0 {
                break;
            }
            i = i.wrapping_add(cc as size_t);
        }
        *buffer.as_mut_ptr().add(i as usize) = 0;
        (buffer, i)
    }

    /// Drive `read_all_pipe` through a real `pipe(2)`: write `payload` to the
    /// write end (in a thread so a payload larger than the pipe buffer cannot
    /// deadlock), close it to signal EOF, and read from the read end. Returns
    /// the `(buffer, len)` the helper produced.
    unsafe fn run(payload: Vec<u8>) -> (Vec<u8>, size_t) {
        run_with(payload, read_all_pipe)
    }

    /// Like `run`, but with the reader under test supplied by the caller.
    unsafe fn run_with(
        payload: Vec<u8>,
        reader: impl FnOnce(i32) -> (Vec<u8>, size_t),
    ) -> (Vec<u8>, size_t) {
        let mut fds = [0_i32; 2];
        assert_eq!(libc::pipe(fds.as_mut_ptr()), 0, "pipe() failed");
        let (rd, wr) = (fds[0], fds[1]);

        let writer = std::thread::spawn(move || {
            let mut off = 0usize;
            while off < payload.len() {
                let n = libc::write(
                    wr,
                    payload.as_ptr().add(off) as *const ::core::ffi::c_void,
                    payload.len() - off,
                );
                if n <= 0 {
                    break;
                }
                off += n as usize;
            }
            libc::close(wr);
        });

        let (buffer, len) = reader(rd);
        libc::close(rd);
        writer.join().unwrap();
        (buffer, len)
    }

    /// Empty pipe (immediate EOF): zero length and a NUL at offset 0.
    #[test]
    fn empty_pipe_yields_zero_length_nul_terminated() {
        unsafe {
            let (buffer, len) = run(Vec::new());
            assert_eq!(len, 0);
            assert_eq!(buffer[0], 0, "NUL-terminated at offset 0");
        }
    }

    /// A payload that fits inside the initial 200-byte buffer round-trips
    /// byte-for-byte and is NUL-terminated just past the data.
    #[test]
    fn small_payload_round_trips() {
        unsafe {
            let payload = b"hello from the pipe".to_vec();
            let (buffer, len) = run(payload.clone());
            assert_eq!(len as usize, payload.len());
            assert_eq!(&buffer[..len as usize], &payload[..]);
            assert_eq!(buffer[len as usize], 0, "NUL-terminated past the data");
        }
    }

    /// A payload well past the initial 200 bytes forces the 512-byte growth
    /// path (potentially several times) and must still round-trip exactly.
    #[test]
    fn large_payload_exercises_buffer_growth() {
        unsafe {
            let payload: Vec<u8> = (0..5000u32).map(|n| (n % 251) as u8).collect();
            let (buffer, len) = run(payload.clone());
            assert_eq!(len as usize, payload.len(), "all bytes read across growth");
            assert_eq!(&buffer[..len as usize], &payload[..], "bytes preserved");
            assert_eq!(buffer[len as usize], 0, "NUL-terminated past the data");
        }
    }

    /// The safe reader and the preserved unsafe oracle produce identical
    /// `(buffer, len)` results — including buffer capacity growth — across
    /// empty, in-capacity, exactly-at-boundary, and multi-growth payloads.
    #[test]
    fn matches_unsafe_oracle() {
        for size in [0usize, 1, 199, 200, 201, 711, 712, 713, 5000, 70_000] {
            let payload: Vec<u8> = (0..size).map(|n| (n % 253) as u8).collect();
            unsafe {
                let safe = run(payload.clone());
                let oracle = run_with(payload, |fd| read_all_pipe_unsafe_oracle(fd));
                assert_eq!(safe, oracle, "payload size {size}");
            }
        }
    }
}

/// Remove and free the temporary batch file `construct_command_argv` may have
/// written for this shell, tracing the cleanup under `-d`. A null name means
/// no batch file was used.
///
/// # Safety
///
/// `batch_filename` must be null or a NUL-terminated allocation owned by the
/// caller; ownership transfers into this function.
unsafe fn discard_batch_file(
    ctx: &crate::execctx::ExecContext,
    batch_filename: *mut ::core::ffi::c_char,
) {
    if batch_filename.is_null() {
        return;
    }
    if 0x2_i32 & db_level(ctx) != 0 {
        crate::output::trace_parts(&[
            b"Cleaning up temporary batch file ",
            ::core::ffi::CStr::from_ptr(batch_filename).to_bytes(),
            b"\n",
        ]);
    }
    remove(batch_filename);
    free(batch_filename as *mut ::core::ffi::c_void);
}

/// # Safety
///
/// C-style API operating on raw pointers inherited from the c2rust
/// translation; all pointer arguments must be valid for the call.
pub unsafe fn func_shell_base(
    ctx: &crate::execctx::ExecContext,
    mut o: *mut ::core::ffi::c_char,
    argv: *mut *mut ::core::ffi::c_char,
    trim_newlines: i32,
) -> Result<*mut ::core::ffi::c_char, crate::build_result::BuildError> {
    let mut child: ChildBase = ChildBase {
        cmd_name: ::core::ptr::null_mut::<::core::ffi::c_char>(),
        environment: ::core::ptr::null_mut::<*mut ::core::ffi::c_char>(),
        output: output {
            out: 0,
            err: 0,
            syncout: 0,
        },
    };
    let mut batch_filename: *mut ::core::ffi::c_char =
        ::core::ptr::null_mut::<::core::ffi::c_char>();
    let errfd: i32;
    let command_argv: *mut *mut ::core::ffi::c_char;
    let mut pipedes: [i32; 2] = [0; 2];
    let pid: pid_t;
    command_argv = construct_command_argv(
        ctx,
        *argv.offset(0_i32 as isize),
        ::core::ptr::null_mut::<*mut ::core::ffi::c_char>(),
        None,
        0,
        &raw mut batch_filename,
    )?;
    if command_argv.is_null() {
        return Ok(o);
    }
    crate::output::output_start(ctx);
    let osync = output_context();
    errfd = if !osync.is_null() && (*osync).err >= 0 {
        (*osync).err
    } else {
        fileno(stderr)
    };
    // The two rejections below are held rather than `?`-ed on the spot: the
    // argv buffer and the `childbase` are released at the tail, and that has to
    // run on the error path too (the cleanup-paths contract from #561).
    let rejected: Option<crate::build_result::BuildError> = 'shell: {
        child.environment = match target_environment(ctx, None, 0) {
            Ok(env) => env,
            Err(e) => break 'shell Some(e),
        };
        if pipe(&raw mut pipedes as *mut i32) < 0 {
            error(
                ctx,
                ctx.reading_file.0.get(),
                strlen(strerror(*__errno_location())) as size_t,
                b"pipe: %s\0" as *const u8 as *const ::core::ffi::c_char,
                &[FmtArg::Str(
                    (strerror(*__errno_location())) as *const ::core::ffi::c_char,
                )],
            );
        } else {
            fd_noinherit(pipedes[1_i32 as usize]);
            fd_noinherit(pipedes[0_i32 as usize]);
            child
                .output
                .set_syncout(1 as ::core::ffi::c_uint as ::core::ffi::c_uint);
            child.output.out = pipedes[1_i32 as usize];
            child.output.err = errfd;
            pid = child_execute_job(ctx, &raw mut child, 1, command_argv);
            if pid < 0 {
                shell_completed(ctx, 127, 0)?;
            } else {
                ctx.shell_function_pid.0.store(pid, Ordering::Relaxed);
                ctx.shell_function_completed.0.store(0, Ordering::Relaxed);
                if pipedes[1_i32 as usize] >= 0 {
                    close(pipedes[1_i32 as usize]);
                }
                let (mut buffer, mut i) = read_all_pipe(pipedes[0_i32 as usize]);
                close(pipedes[0_i32 as usize]);
                while shell_function_completed(ctx) == 0 {
                    // #539 left this bridging because `func_shell_base` returned a
                    // raw pointer and its second caller (`$(shell …)` reached
                    // through `variable::do_variable_definition`) would have needed
                    // a fresh bridge. Both frames carry a `Result` now, so the
                    // reaping failure propagates (#432 Phase B, #441, #539).
                    if let Err(e) = reap_children(ctx, 1, 0) {
                        break 'shell Some(e);
                    }
                }
                discard_batch_file(ctx, batch_filename);
                ctx.shell_function_pid.0.store(0, Ordering::Relaxed);
                fold_newlines(
                    buffer.as_mut_ptr() as *mut ::core::ffi::c_char,
                    &raw mut i,
                    trim_newlines,
                );
                o = variable_buffer_output(
                    ctx,
                    o,
                    buffer.as_mut_ptr() as *mut ::core::ffi::c_char,
                    i,
                );
            }
        }
        None
    };
    if !command_argv.is_null() {
        free(*command_argv.offset(0_i32 as isize) as *mut ::core::ffi::c_void);
        free(command_argv as *mut ::core::ffi::c_void);
    }
    free_childbase(&mut child);
    match rejected {
        Some(e) => Err(e),
        None => Ok(o),
    }
}
unsafe fn func_shell(
    ctx: &crate::execctx::ExecContext,
    o: *mut ::core::ffi::c_char,
    argv: *mut *mut ::core::ffi::c_char,
    mut _funcname: *const ::core::ffi::c_char,
) -> Result<*mut ::core::ffi::c_char, crate::build_result::BuildError> {
    func_shell_base(ctx, o, argv, 1)
}
pub const ROOT_LEN: i32 = 1;
/// Normalize a path into `out`, mirroring GNU make's `abspath`.
///
/// `name` is the input path token (no trailing NUL required). `starting_dir`
/// is the process working directory used to resolve relative paths; an empty
/// slice means it is unavailable. The result (with a trailing NUL) is written
/// to `out`, which must hold at least `GET_PATH_MAX + 1` bytes.
///
/// Returns `Some(len)` where `out[..len]` is the normalized path, or `None`
/// when the input is empty, a relative path cannot be resolved, or the result
/// would not fit. This is a pure byte transform over slices with no raw
/// pointers; the only `unsafe` boundary lives in the caller that supplies the
/// argv token and the working-directory global.
fn abspath_into(name: &[u8], starting_dir: &[u8], out: &mut [u8]) -> Option<usize> {
    const ROOT: usize = ROOT_LEN as usize;
    // `apath_limit = apath + GET_PATH_MAX`: the index just past the last
    // writable byte, leaving room for the trailing NUL in `out`.
    let limit = out.len().saturating_sub(1);
    if name.is_empty() || name[0] == 0 {
        return None;
    }
    let mut dest: usize;
    // Cursor into `name`, advanced component by component.
    let mut i: usize;
    if name[0] != b'/' {
        // Relative path: seed `out` with the working directory.
        if starting_dir.is_empty() {
            return None;
        }
        let n = starting_dir.len();
        if n >= limit {
            return None;
        }
        out[..n].copy_from_slice(starting_dir);
        out[n] = 0;
        dest = n;
        i = 0;
    } else {
        // Absolute path: copy the leading root separator.
        out[..ROOT].copy_from_slice(&name[..ROOT]);
        out[ROOT] = 0;
        dest = ROOT;
        i = ROOT;
    }
    while i < name.len() && name[i] != 0 {
        // Skip directory separators (MAP_DIRSEP).
        while i < name.len() && name[i] == b'/' {
            i += 1;
        }
        // Scan one component up to the next separator or NUL.
        let start = i;
        while i < name.len() && name[i] != b'/' && name[i] != 0 {
            i += 1;
        }
        let len = i - start;
        if len == 0 {
            break;
        }
        let comp = &name[start..i];
        if len == 1 && comp[0] == b'.' {
            // "." — current directory, drop it.
        } else if len == 2 && comp[0] == b'.' && comp[1] == b'.' {
            // ".." — back up over the previous component.
            if dest > ROOT {
                dest -= 1;
                while dest > 0 && out[dest - 1] != b'/' {
                    dest -= 1;
                }
            }
        } else {
            // Ordinary component: add a separator unless one is already there.
            if !(dest > 0 && out[dest - 1] == b'/') {
                out[dest] = b'/';
                dest += 1;
            }
            if limit - dest <= len {
                return None;
            }
            out[dest..dest + len].copy_from_slice(comp);
            dest += len;
            out[dest] = 0;
        }
    }
    // Strip a trailing separator, but keep the root.
    if dest > ROOT && out[dest - 1] == b'/' {
        dest -= 1;
    }
    out[dest] = 0;
    Some(dest)
}
/// Resolve `token` to its canonical absolute path, mirroring make's
/// `$(realpath)` (libc `realpath` followed by a `stat`): it yields a path only
/// when every component exists. This is safe code with no raw pointers — the
/// argv/FFI plumbing stays in the caller. Returns the resolved bytes (no
/// trailing NUL), or `None` when resolution fails, the result no longer
/// `stat`s, or it would overflow the `PATH_MAX` buffer libc `realpath` uses.
fn realpath_token(token: &[u8]) -> Option<Vec<u8>> {
    #[cfg(unix)]
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    #[cfg(target_os = "wasi")]
    use std::os::wasi::ffi::{OsStrExt, OsStringExt};
    // Retry on EINTR, mirroring the C `realpath`/`stat` loops: a signal
    // arriving mid-call must not silently drop the token.
    fn retry_eintr<T>(mut f: impl FnMut() -> std::io::Result<T>) -> std::io::Result<T> {
        loop {
            match f() {
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                other => return other,
            }
        }
    }
    let input = std::path::Path::new(std::ffi::OsStr::from_bytes(token));
    let canon = retry_eintr(|| std::fs::canonicalize(input)).ok()?;
    // C follows `realpath` with `stat(out)`; `canonicalize` already requires
    // existence, but mirror the explicit check to match the C control flow.
    retry_eintr(|| std::fs::metadata(&canon)).ok()?;
    let bytes = canon.into_os_string().into_vec();
    // libc `realpath` writes into a `PATH_MAX` buffer, so an over-long result
    // would fail there (`ENAMETOOLONG`); reject it to match that behavior.
    if bytes.len() >= GET_PATH_MAX as usize {
        return None;
    }
    Some(bytes)
}
unsafe fn func_realpath(
    ctx: &crate::execctx::ExecContext,
    mut o: *mut ::core::ffi::c_char,
    argv: *mut *mut ::core::ffi::c_char,
    mut _funcname: *const ::core::ffi::c_char,
) -> Result<*mut ::core::ffi::c_char, crate::build_result::BuildError> {
    let mut p: *const ::core::ffi::c_char = *argv.offset(0_i32 as isize);
    let mut path: *const ::core::ffi::c_char;
    let mut doneany: i32 = 0;
    let mut len: size_t = 0;
    loop {
        path = find_next_token(&raw mut p, &raw mut len);
        if path.is_null() {
            break;
        }
        if len < GET_PATH_MAX as size_t {
            // Borrow the argv token at the FFI edge; resolution is safe code.
            let token = ::core::slice::from_raw_parts(path as *const u8, len as usize);
            if let Some(resolved) = realpath_token(token) {
                o = variable_buffer_output(
                    ctx,
                    o,
                    resolved.as_ptr() as *const ::core::ffi::c_char,
                    resolved.len() as size_t,
                );
                o = variable_buffer_output(
                    ctx,
                    o,
                    b" \0" as *const u8 as *const ::core::ffi::c_char,
                    1,
                );
                doneany = 1;
            }
        }
    }
    if doneany != 0 {
        o = o.offset(-1_i32 as isize);
    }
    Ok(o)
}
/// Build the diagnostic for a `$(file ...)` io failure, byte-identical to the C
/// oracle's `OS(fatal, ...)` calls: `<op>: <name>: <strerror(errno)>`.
///
/// Returns the [`BuildError`](crate::build_result::BuildError) rather than
/// exiting; `func_file` hands it back through the dispatch ABI (#432 Phase B,
/// #442). The message is still printed here, at the point of failure, so
/// output ordering is unchanged.
unsafe fn file_io_fatal(
    ctx: &crate::execctx::ExecContext,
    fmt: *const ::core::ffi::c_char,
    name: &::std::ffi::CStr,
    err: &::std::io::Error,
) -> crate::build_result::BuildError {
    let es: *const ::core::ffi::c_char = strerror(err.raw_os_error().unwrap_or(0));
    fatal_err(
        ctx,
        ctx.reading_file.0.get(),
        (name.to_bytes().len() as size_t).wrapping_add(strlen(es) as size_t),
        fmt,
        &[
            FmtArg::Str(name.as_ptr()),
            FmtArg::Str(es as *const ::core::ffi::c_char),
        ],
    )
}
unsafe fn func_file(
    ctx: &crate::execctx::ExecContext,
    mut o: *mut ::core::ffi::c_char,
    argv: *mut *mut ::core::ffi::c_char,
    mut _funcname: *const ::core::ffi::c_char,
) -> Result<*mut ::core::ffi::c_char, crate::build_result::BuildError> {
    use ::std::io::{Read, Write};
    #[cfg(unix)]
    use std::os::unix::ffi::OsStrExt;
    #[cfg(target_os = "wasi")]
    use std::os::wasi::ffi::OsStrExt;
    let fn_0: *mut ::core::ffi::c_char = *argv.offset(0_i32 as isize);
    if *fn_0.offset(0_i32 as isize) as i32 == '>' as i32 {
        let append = *fn_0.offset(1_i32 as isize) as i32 == '>' as i32;
        let start: *const ::core::ffi::c_char = next_token(fn_0.offset(1 + append as isize));
        if *start.offset(0_i32 as isize) as i32 == 0 {
            return Err(fatal_err(
                ctx,
                ctx.expanding_var_floc(),
                0,
                b"file: missing filename\0" as *const u8 as *const ::core::ffi::c_char,
                &[],
            ));
        }
        // The filename is the first token: everything up to the first
        // whitespace byte (`end_of_token` is the safe offset form).
        let start_bytes = ::core::ffi::CStr::from_ptr(start).to_bytes();
        let name = &start_bytes[..end_of_token(start_bytes)];
        let name_c = ::std::ffi::CString::new(name)
            .expect("token bytes come from a C string and contain no NUL");
        let path = ::std::path::Path::new(::std::ffi::OsStr::from_bytes(name));
        // fopen("w"/"a") equivalents; retry EINTR like the C loop did.
        let mut opts = ::std::fs::OpenOptions::new();
        opts.write(true).create(true);
        if append {
            opts.append(true);
        } else {
            opts.truncate(true);
        }
        let mut file = loop {
            match opts.open(path) {
                Ok(f) => break f,
                Err(e) if e.raw_os_error() == Some(EINTR) => continue,
                Err(e) => {
                    return Err(file_io_fatal(
                        ctx,
                        b"open: %s: %s\0" as *const u8 as *const ::core::ffi::c_char,
                        &name_c,
                        &e,
                    ));
                }
            }
        };
        crate::entry::bump_command_count(ctx);
        if !(*argv.offset(1_i32 as isize)).is_null() {
            let text = ::core::ffi::CStr::from_ptr(*argv.offset(1_i32 as isize)).to_bytes();
            // The C code appends a newline unless the text already ends in
            // one — including for empty text, which writes just "\n".
            let write_result = file.write_all(text).and_then(|()| {
                if text.last() != Some(&b'\n') {
                    file.write_all(b"\n")
                } else {
                    Ok(())
                }
            });
            if let Err(e) = write_result {
                return Err(file_io_fatal(
                    ctx,
                    b"write: %s: %s\0" as *const u8 as *const ::core::ffi::c_char,
                    &name_c,
                    &e,
                ));
            }
        }
        // `File` is unbuffered, so every write error already surfaced above;
        // dropping it is the C `fclose` (whose flush-at-close error path has
        // nothing left to report here).
        drop(file);
    } else if *fn_0.offset(0_i32 as isize) as i32 == '<' as i32 {
        let mut n: size_t = 0;
        let start_0: *const ::core::ffi::c_char = next_token(fn_0.offset(1_i32 as isize));
        if *start_0.offset(0_i32 as isize) as i32 == 0 {
            return Err(fatal_err(
                ctx,
                ctx.expanding_var_floc(),
                0,
                b"file: missing filename\0" as *const u8 as *const ::core::ffi::c_char,
                &[],
            ));
        }
        if !(*argv.offset(1_i32 as isize)).is_null() {
            return Err(fatal_err(
                ctx,
                ctx.expanding_var_floc(),
                0,
                b"file: too many arguments\0" as *const u8 as *const ::core::ffi::c_char,
                &[],
            ));
        }
        let start_bytes = ::core::ffi::CStr::from_ptr(start_0).to_bytes();
        let name = &start_bytes[..end_of_token(start_bytes)];
        let name_c = ::std::ffi::CString::new(name)
            .expect("token bytes come from a C string and contain no NUL");
        let path = ::std::path::Path::new(::std::ffi::OsStr::from_bytes(name));
        let mut file = loop {
            match ::std::fs::File::open(path) {
                Ok(f) => break f,
                Err(e) if e.raw_os_error() == Some(EINTR) => continue,
                Err(e) if e.raw_os_error() == Some(ENOENT) => {
                    if 0x2_i32 & db_level(ctx) != 0 {
                        // The C path printf'd and fflush'd stdout; write the
                        // same bytes through Rust's stdout and flush so the
                        // trace interleaves identically with libc printers.
                        let mut out = ::std::io::stdout();
                        let _ = out.write_all(b"file: Failed to open '");
                        let _ = out.write_all(name);
                        let _ = out.write_all(b"': ");
                        let _ =
                            out.write_all(::core::ffi::CStr::from_ptr(strerror(ENOENT)).to_bytes());
                        let _ = out.write_all(b"\n");
                        let _ = out.flush();
                    }
                    return Ok(o);
                }
                Err(e) => {
                    return Err(file_io_fatal(
                        ctx,
                        b"open: %s: %s\0" as *const u8 as *const ::core::ffi::c_char,
                        &name_c,
                        &e,
                    ));
                }
            }
        };
        let mut buf = [0u8; 1024];
        loop {
            match file.read(&mut buf) {
                Ok(0) => break,
                Ok(l) => {
                    o = variable_buffer_output(
                        ctx,
                        o,
                        buf.as_ptr() as *const ::core::ffi::c_char,
                        l as size_t,
                    );
                    n = n.wrapping_add(l as size_t);
                }
                Err(e) if e.kind() == ::std::io::ErrorKind::Interrupted => continue,
                Err(e) => {
                    return Err(file_io_fatal(
                        ctx,
                        b"read: %s: %s\0" as *const u8 as *const ::core::ffi::c_char,
                        &name_c,
                        &e,
                    ));
                }
            }
        }
        drop(file);
        if n != 0 && *o.offset(-1_i32 as isize) as i32 == '\n' as i32 {
            o = o.offset(
                -((1 + (n > 1 && *o.offset(-2_i32 as isize) as i32 == '\r' as i32) as i32)
                    as isize),
            );
        }
    } else {
        return Err(fatal_err(
            ctx,
            ctx.expanding_var_floc(),
            strlen(fn_0) as size_t,
            b"file: invalid file operation: %s\0" as *const u8 as *const ::core::ffi::c_char,
            &[FmtArg::Str((fn_0) as *const ::core::ffi::c_char)],
        ));
    }
    Ok(o)
}
/// `$(abspath ...)`: for each whitespace-separated word, resolve it to an
/// absolute path lexically (`abspath_into`, no filesystem access), relative to
/// `starting_dir`. Words are space-separated with no trailing space; a word at
/// or past `GET_PATH_MAX` bytes, or one `abspath_into` rejects, contributes
/// nothing. Mirrors the C loop's emit-space-then-`o -= 1` via `pop()`.
fn abspath_result(list: &[u8], starting_dir: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    for tok in tokens(list) {
        if tok.len() < GET_PATH_MAX as usize {
            let mut buf: [u8; 4097] = [0; 4097];
            if let Some(n) = abspath_into(tok, starting_dir, &mut buf) {
                out.extend_from_slice(&buf[..n]);
                out.push(b' ');
            }
        }
    }
    out.pop();
    out
}
/// Make's recorded working directory as owned bytes (empty when unknown),
/// read from `ExecContext::starting_directory` through the borrow channel:
/// `$(abspath)` dispatch goes through the pure `SafeFunc` table, which
/// carries no context parameter.
fn starting_directory_bytes() -> Vec<u8> {
    crate::entry::try_with_exec_context(|ctx| ctx.starting_directory_bytes().unwrap_or_default())
        .unwrap_or_default()
}
fn func_abspath(_name: &[u8], args: &[&[u8]]) -> Vec<u8> {
    abspath_result(args[0], &starting_directory_bytes())
}
#[cfg(test)]
mod func_abspath_tests {
    //! AGENTS.md rule #3: the pre-conversion `unsafe` body of `func_abspath` —
    //! which tokenized argv[0] with the raw `find_next_token` pointer walk and
    //! emitted each `abspath_into` result directly into the variable buffer with
    //! a trailing-space-then-`o -= 1` fixup — is preserved verbatim below as
    //! `func_abspath_unsafe_oracle` and driven through the real variable-output
    //! buffer alongside the converted safe handler, asserting byte-identical
    //! output. Both read the same `starting_directory` context field (via
    //! `starting_directory_bytes`), so they agree regardless of its value;
    //! the direct assertions pin the pure helper's behavior with an explicit
    //! base.
    use {
        super::{
            GET_PATH_MAX, SafeFunc, abspath_into, abspath_result, find_next_token, func_abspath,
            size_t, starting_directory_bytes, variable_buffer_output,
        },
        crate::{
            entry::initialize_stopchar_map,
            expand::{VARIABLE_BUFFER_TEST_LOCK, initialize_variable_output},
        },
        std::ffi::{CString, c_char},
    };

    type Handler = unsafe fn(
        &crate::execctx::ExecContext,
        *mut c_char,
        *mut *mut c_char,
        *const c_char,
    ) -> *mut c_char;

    unsafe fn func_abspath_unsafe_oracle(
        ctx: &crate::execctx::ExecContext,
        mut o: *mut c_char,
        argv: *mut *mut c_char,
        mut _funcname: *const c_char,
    ) -> *mut c_char {
        let mut p: *const c_char = *argv.offset(0_i32 as isize);
        let mut path: *const c_char;
        let mut doneany: i32 = 0;
        let mut len: size_t = 0;
        let starting_dir_owned = starting_directory_bytes();
        let starting_dir: &[u8] = &starting_dir_owned;
        loop {
            path = find_next_token(&raw mut p, &raw mut len);
            if path.is_null() {
                break;
            }
            if len < GET_PATH_MAX as size_t {
                let mut out: [u8; 4097] = [0; 4097];
                let name = ::core::slice::from_raw_parts(path as *const u8, len as usize);
                if let Some(out_len) = abspath_into(name, starting_dir, &mut out) {
                    o = variable_buffer_output(
                        ctx,
                        o,
                        out.as_ptr() as *mut c_char,
                        out_len as size_t,
                    );
                    o = variable_buffer_output(ctx, o, b" \0" as *const u8 as *const c_char, 1);
                    doneany = 1;
                }
            }
        }
        if doneany != 0 {
            o = o.offset(-1_i32 as isize);
        }
        o
    }

    /// Drive `handler` with a single argument through a freshly initialized
    /// variable-output buffer and return the bytes it wrote.
    unsafe fn emit(handler: Handler, arg: &[u8]) -> Vec<u8> {
        let _g = VARIABLE_BUFFER_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        initialize_stopchar_map();
        let cstr = CString::new(arg).unwrap();
        let mut argv: [*mut c_char; 2] = [cstr.as_ptr() as *mut c_char, ::core::ptr::null_mut()];
        let name = CString::new("abspath").unwrap();
        let ctx = crate::execctx::ExecContext::default();
        let start = initialize_variable_output(&ctx);
        let end = handler(&ctx, start, argv.as_mut_ptr(), name.as_ptr());
        // `variable_buffer_output` may `xrealloc` and move the buffer, so
        // measure the span from the current base rather than the stale `start`.
        let base = ctx.variable_buffer.ptr();
        assert!(!base.is_null());
        let len = end.offset_from(base);
        assert!(len >= 0, "output cursor moved before the buffer start");
        let out = ::core::slice::from_raw_parts(base as *const u8, len as usize).to_vec();
        drop(cstr);
        out
    }

    fn assert_matches(safe: SafeFunc, oracle: Handler, arg: &[u8]) {
        let got = safe(b"abspath", &[arg]);
        let want = unsafe { emit(oracle, arg) };
        assert_eq!(
            got, want,
            "safe vs unsafe oracle diverged for input {arg:?}"
        );
    }

    const CASES: &[&[u8]] = &[
        b"",
        b"   ",
        b"/a/b/../c",
        b"/x//y",
        b"/foo/./bar",
        b"/a/b/../c /x//y /foo/./bar",
        b"/",
        b"/.././..",
        b"rel/path",
        b"a b /abs/./x",
        b"/trailing/",
        b"/tab\t/newline\n/here",
    ];

    #[test]
    fn func_abspath_matches_unsafe_oracle() {
        initialize_stopchar_map();
        for &c in CASES {
            assert_matches(func_abspath, func_abspath_unsafe_oracle, c);
        }
    }

    #[test]
    fn abspath_result_normalizes_lexically() {
        // Absolute inputs resolve independently of the base.
        assert_eq!(abspath_result(b"/a/b/../c", b""), b"/a/c");
        assert_eq!(abspath_result(b"/x//y", b""), b"/x/y");
        assert_eq!(abspath_result(b"/foo/./bar", b""), b"/foo/bar");
        assert_eq!(
            abspath_result(b"/a/b/../c /x//y /foo/./bar", b""),
            b"/a/c /x/y /foo/bar"
        );
        // A relative word resolves against the explicit base; a bare "." drops.
        assert_eq!(abspath_result(b"rel", b"/base"), b"/base/rel");
        assert_eq!(abspath_result(b"a/../b", b"/base"), b"/base/b");
        // With no base a relative word contributes nothing.
        assert!(abspath_result(b"rel", b"").is_empty());
        // A relative and an absolute word: only the absolute survives (no base).
        assert_eq!(abspath_result(b"rel /abs/./x", b""), b"/abs/x");
        // Empty / whitespace-only lists yield nothing.
        assert!(abspath_result(b"", b"").is_empty());
        assert!(abspath_result(b"   ", b"").is_empty());
    }
}
/// Build a `FunctionTableEntry` at compile time. Replaces the c2rust-
/// translated `run_static_initializers` constructor that ran ~1000 lines of
/// runtime bitfield-setter calls. The bitfield byte layout matches
/// `FunctionTableEntry`'s `BitfieldStruct` derive: bit 0 = `expand_args`,
/// bit 1 = `alloc_fn`, bit 2 = `adds_command`. All static-table entries set
/// only `expand_args`; `alloc_fn` and `adds_command` are zero.
const fn ft_entry(
    name: &'static [u8],
    min: ::core::ffi::c_uchar,
    max: ::core::ffi::c_uchar,
    expand: u8,
    func: RawFunc,
) -> FunctionTableEntry {
    FunctionTableEntry {
        fptr: C2RustUnnamed {
            func_ptr: Some(func),
        },
        name: name.as_ptr() as *const ::core::ffi::c_char,
        len: (name.len() - 1) as ::core::ffi::c_uchar,
        minimum_args: min,
        maximum_args: max,
        expand_args: (expand & 1) as ::core::ffi::c_uint,
        alloc_fn: 0,
        adds_command: 0,
        safe_fn: 0,
    }
}
/// Like [`ft_entry`], but registers a fully-safe [`SafeFunc`] handler. Sets the
/// `safe_fn` flag (bit 3) so the dispatcher marshals `argv`/output across the
/// FFI edge on the handler's behalf. `expand` still populates `expand_args`
/// (bit 0); safe builtins never set `alloc_fn`/`adds_command`.
const fn ft_entry_safe(
    name: &'static [u8],
    min: ::core::ffi::c_uchar,
    max: ::core::ffi::c_uchar,
    expand: u8,
    func: SafeFunc,
) -> FunctionTableEntry {
    FunctionTableEntry {
        fptr: C2RustUnnamed {
            safe_func_ptr: Some(func),
        },
        name: name.as_ptr() as *const ::core::ffi::c_char,
        len: (name.len() - 1) as ::core::ffi::c_uchar,
        minimum_args: min,
        maximum_args: max,
        expand_args: (expand & 1) as ::core::ffi::c_uint,
        alloc_fn: 0,
        adds_command: 0,
        safe_fn: 1,
    }
}

const function_table_init: [FunctionTableEntry; 38] = [
    ft_entry_safe(b"abspath\0", 0, 1, 1, func_abspath),
    ft_entry_safe(b"addprefix\0", 2, 2, 1, func_addsuffix_addprefix),
    ft_entry_safe(b"addsuffix\0", 2, 2, 1, func_addsuffix_addprefix),
    ft_entry(b"and\0", 1, 0, 0, func_and),
    ft_entry_safe(b"basename\0", 0, 1, 1, func_basename_dir),
    ft_entry(b"call\0", 1, 0, 1, func_call),
    ft_entry_safe(b"dir\0", 0, 1, 1, func_basename_dir),
    ft_entry(b"error\0", 0, 1, 1, func_error),
    ft_entry(b"eval\0", 0, 1, 1, func_eval),
    ft_entry(b"file\0", 1, 2, 1, func_file),
    ft_entry_safe(b"filter\0", 2, 2, 1, func_filter_filterout),
    ft_entry_safe(b"filter-out\0", 2, 2, 1, func_filter_filterout),
    ft_entry_safe(b"findstring\0", 2, 2, 1, func_findstring),
    ft_entry_safe(b"firstword\0", 0, 1, 1, func_firstword),
    ft_entry(b"flavor\0", 0, 1, 1, func_flavor),
    ft_entry(b"foreach\0", 3, 3, 0, func_foreach),
    ft_entry(b"if\0", 2, 3, 0, func_if),
    ft_entry(b"info\0", 0, 1, 1, func_error),
    ft_entry(b"intcmp\0", 2, 5, 0, func_intcmp),
    ft_entry(b"join\0", 2, 2, 1, func_join),
    ft_entry_safe(b"lastword\0", 0, 1, 1, func_lastword),
    ft_entry(b"let\0", 3, 3, 0, func_let),
    ft_entry_safe(b"notdir\0", 0, 1, 1, func_notdir_suffix),
    ft_entry(b"or\0", 1, 0, 0, func_or),
    ft_entry(b"origin\0", 0, 1, 1, func_origin),
    ft_entry_safe(b"patsubst\0", 3, 3, 1, func_patsubst),
    ft_entry(b"realpath\0", 0, 1, 1, func_realpath),
    ft_entry(b"shell\0", 0, 1, 1, func_shell),
    ft_entry(b"sort\0", 0, 1, 1, func_sort),
    ft_entry(b"strip\0", 0, 1, 1, func_strip),
    ft_entry_safe(b"subst\0", 3, 3, 1, func_subst),
    ft_entry_safe(b"suffix\0", 0, 1, 1, func_notdir_suffix),
    ft_entry(b"value\0", 0, 1, 1, func_value),
    ft_entry(b"warning\0", 0, 1, 1, func_error),
    ft_entry(b"wildcard\0", 0, 1, 1, func_wildcard),
    ft_entry(b"word\0", 2, 2, 1, func_word),
    ft_entry(b"wordlist\0", 3, 3, 1, func_wordlist),
    ft_entry_safe(b"words\0", 0, 1, 1, func_words),
];
/// Append an alloc-style builtin's freshly `malloc`ed result to the variable
/// buffer, releasing it via the RAII `ExpandedArg` wrapper instead of a manual
/// `free`. Kept separate so the owned buffer's `Drop` scope stays out of the
/// hot `expand_builtin_function` dispatch.
unsafe fn output_owned_result(
    ctx: &crate::execctx::ExecContext,
    o: *mut ::core::ffi::c_char,
    p: *mut ::core::ffi::c_char,
) -> *mut ::core::ffi::c_char {
    let owned = ExpandedArg::from_raw(p);
    variable_buffer_output(ctx, o, owned.as_ptr(), strlen(owned.as_ptr()) as size_t)
}
/// Dispatch a builtin `$(function ...)` call: check its arity, then run the
/// table entry's handler on the `argc` NUL-terminated strings in `argv` and
/// append its output at `o`.
///
/// # Safety
///
/// `o` must be a live position in the variable buffer, and `argv` must point
/// to at least `argc` valid NUL-terminated strings (null-terminated array).
unsafe fn expand_builtin_function(
    ctx: &crate::execctx::ExecContext,
    o: *mut ::core::ffi::c_char,
    argc: u32,
    argv: *mut *mut ::core::ffi::c_char,
    entry: &FunctionTableEntry,
) -> Result<*mut ::core::ffi::c_char, crate::build_result::BuildError> {
    // Every table entry's `name` is a static NUL-terminated literal.
    let name = ::core::ffi::CStr::from_ptr(entry.name);
    if argc < u32::from(entry.minimum_args) {
        return Err(fatal_err(
            ctx,
            ctx.expanding_var_floc(),
            name.to_bytes().len(),
            c"insufficient number of arguments (%u) to function '%s'".as_ptr(),
            &[FmtArg::Uint(u64::from(argc)), FmtArg::Str(entry.name)],
        ));
    }
    if argc == 0 && entry.alloc_fn() == 0 {
        return Ok(o);
    }
    if entry.fptr.func_ptr.is_none() {
        return Err(fatal_err(
            ctx,
            ctx.expanding_var_floc(),
            name.to_bytes().len(),
            c"unimplemented on this platform: function '%s'".as_ptr(),
            &[FmtArg::Str(entry.name)],
        ));
    }
    if entry.adds_command() != 0 {
        crate::entry::bump_command_count(ctx);
    }
    if entry.safe_fn() != 0 {
        // Safe handler: marshal the C `argv` into borrowed byte slices at this
        // FFI edge, call the pure `SafeFunc`, then append its owned result.
        // The handler itself never touches a raw pointer.
        let raw_args = ::core::slice::from_raw_parts(argv, argc as usize);
        let args: Vec<&[u8]> = raw_args
            .iter()
            .map(|&arg| ::core::ffi::CStr::from_ptr(arg).to_bytes())
            .collect();
        let result =
            entry.fptr.safe_func_ptr.expect("non-null function pointer")(name.to_bytes(), &args);
        if result.is_empty() {
            return Ok(o);
        }
        return Ok(variable_buffer_output(
            ctx,
            o,
            result.as_ptr().cast(),
            result.len(),
        ));
    }
    if entry.alloc_fn() == 0 {
        return entry.fptr.func_ptr.expect("non-null function pointer")(ctx, o, argv, entry.name);
    }
    let p = entry
        .fptr
        .alloc_func_ptr
        .expect("non-null function pointer")(entry.name, argc, argv);
    if p.is_null() {
        return Ok(o);
    }
    Ok(output_owned_result(ctx, o, p))
}
/// Build the owned, NUL-terminated working buffer that `handle_function` uses
/// to split a non-`expand_args` function's argument list in place.
///
/// This is the RAII replacement for the original `xmalloc(len + 1)` +
/// `mempcpy(abeg, beg, len)` + trailing `'\0'` + `free(abeg)` sequence: the
/// returned `Vec<u8>` owns exactly `src.len() + 1` bytes (the copy plus the
/// terminator) and frees itself on drop. It is a real, mutable allocation
/// (`Vec`, not `CString`) because the caller rewrites it in place while
/// carving out argument substrings.
fn copy_args_buffer(src: &[u8]) -> Vec<u8> {
    // The original `xmalloc(len + 1)` routed allocation failure through make's
    // `out_of_memory()` ("virtual memory exhausted", make's own exit status)
    // rather than aborting the process the way plain `Vec` growth does. Mirror
    // that: reserve exactly `len + 1` bytes up front and, on reservation
    // failure, route through make's `out_of_memory()`. The subsequent
    // `extend`/`push` cannot reallocate because the capacity is already
    // guaranteed.
    let total = src.len() + 1;
    let mut v: Vec<u8> = Vec::new();
    if v.try_reserve_exact(total).is_err() {
        out_of_memory();
    }
    v.extend_from_slice(src);
    v.push(0);
    v
}

/// # Safety
///
/// C-style API operating on raw pointers inherited from the c2rust
/// translation; all pointer arguments must be valid for the call.
pub unsafe fn handle_function(
    ctx: &crate::execctx::ExecContext,
    op: *mut *mut ::core::ffi::c_char,
    stringp: *mut *const ::core::ffi::c_char,
) -> Result<i32, crate::build_result::BuildError> {
    let mut alloca_allocations: Vec<Vec<u8>> = Vec::new();
    let openparen: ::core::ffi::c_char = *(*stringp).offset(0_i32 as isize);
    let closeparen: ::core::ffi::c_char = (if openparen as i32 == '(' as i32 {
        ')' as i32
    } else {
        '}' as i32
    }) as ::core::ffi::c_char;
    let mut beg: *const ::core::ffi::c_char;
    let mut end: *const ::core::ffi::c_char;
    let mut count: i32 = 0;
    let argv: *mut *mut ::core::ffi::c_char;
    let mut argvp: *mut *mut ::core::ffi::c_char;
    let mut nargs: ::core::ffi::c_uint;
    beg = (*stringp).offset(1_i32 as isize);
    let entry_p = lookup_function(ctx, beg);
    if entry_p.is_null() {
        return Ok(0);
    }
    // SAFETY: `entry_p` was just checked non-null and points to a valid
    // function-table entry. Bind a checked reference so the field reads below
    // go through a provably-valid reference rather than raw pointer derefs.
    let entry = entry_p
        .as_ref()
        .expect("FunctionTableEntry pointer is non-null");
    beg = beg.offset(entry.len as i32 as isize);
    while *(stopchar_map().as_ptr() as *mut ::core::ffi::c_ushort)
        .offset(*beg as ::core::ffi::c_uchar as isize) as i32
        & (0x2_i32 | 0x4_i32)
        != 0
    {
        beg = beg.offset(1_i32 as isize);
    }
    nargs = 1;
    end = beg;
    while *end as i32 != 0 {
        if *(stopchar_map().as_ptr() as *mut ::core::ffi::c_ushort)
            .offset(*end as ::core::ffi::c_uchar as isize) as i32
            & (0x80_i32 | 0x400_i32)
            != 0
        {
            if *end as i32 == ',' as i32 {
                nargs = nargs.wrapping_add(1);
            } else if *end as i32 == openparen as i32 {
                count += 1;
            } else if *end as i32 == closeparen as i32 && {
                count -= 1;
                count < 0
            } {
                break;
            }
        }
        end = end.offset(1_i32 as isize);
    }
    if count >= 0 {
        return Err(fatal_err(
            ctx,
            ctx.expanding_var_floc(),
            strlen(entry.name) as size_t,
            b"unterminated call to function '%s': missing '%c'\0"
                as *const u8 as *const ::core::ffi::c_char,
            &[
                FmtArg::Str((entry.name) as *const ::core::ffi::c_char),
                FmtArg::Int((closeparen as i32) as i64),
            ],
        ));
    }
    *stringp = end;
    alloca_allocations.push(::std::vec::from_elem(
        0,
        (::core::mem::size_of::<*mut ::core::ffi::c_char>() as usize)
            .wrapping_mul(nargs.wrapping_add(2) as usize) as usize,
    ));
    argv = alloca_allocations.last_mut().unwrap().as_mut_ptr() as *mut *mut ::core::ffi::c_char;
    argvp = argv;
    if entry.expand_args() != 0 {
        let mut p: *const ::core::ffi::c_char;
        p = beg;
        nargs = 0;
        while p <= end {
            let mut next: *const ::core::ffi::c_char;
            nargs = nargs.wrapping_add(1);
            if nargs == entry.maximum_args as ::core::ffi::c_uint || {
                let span = end as usize - p as usize;
                let bytes = ::core::slice::from_raw_parts(p as *const u8, span);
                next = match find_next_argument(openparen as u8, closeparen as u8, bytes) {
                    Some(i) => p.add(i),
                    None => ::core::ptr::null(),
                };
                next.is_null()
            } {
                next = end;
            }
            *argvp = expand_argument(ctx, p, next)?;
            p = next.offset(1_i32 as isize);
            argvp = argvp.offset(1_i32 as isize);
        }
    } else {
        let len: size_t = end.offset_from(beg) as ::core::ffi::c_long as size_t;
        let mut p_0: *mut ::core::ffi::c_char;
        let aend: *mut ::core::ffi::c_char;
        // Owned, genuinely-mutable copy of `[beg, end)` plus a NUL terminator
        // (was `xmalloc(len+1)` + `mempcpy` + `free(abeg)`). The arg-splitter
        // below rewrites this buffer in place (`*next_0 = 0`) and `argv` holds
        // borrows into it, so it must be a real `Vec<u8>` (mutable) -- a
        // `CString::as_ptr()` here would be UB. Pushing it onto
        // `alloca_allocations` ties its lifetime to the function, dropping it
        // (the former `free`) only after `expand_builtin_function` has consumed
        // the borrowed `argv` slices.
        alloca_allocations.push(copy_args_buffer(
            ::core::slice::from_raw_parts(beg as *const u8, len as usize),
        ));
        let abeg: *mut ::core::ffi::c_char =
            alloca_allocations.last_mut().unwrap().as_mut_ptr() as *mut ::core::ffi::c_char;
        aend = abeg.add(len as usize);
        p_0 = abeg;
        nargs = 0;
        while p_0 <= aend {
            let mut next_0: *mut ::core::ffi::c_char;
            nargs = nargs.wrapping_add(1);
            if nargs == entry.maximum_args as ::core::ffi::c_uint || {
                let span = aend as usize - p_0 as usize;
                let bytes = ::core::slice::from_raw_parts(p_0 as *const u8, span);
                next_0 = match find_next_argument(openparen as u8, closeparen as u8, bytes) {
                    Some(i) => p_0.add(i),
                    None => ::core::ptr::null_mut(),
                };
                next_0.is_null()
            } {
                next_0 = aend;
            }
            *argvp = p_0;
            *next_0.as_mut().expect("split_args: next_0 is null") = 0;
            p_0 = next_0.offset(1_i32 as isize);
            argvp = argvp.offset(1_i32 as isize);
        }
    }
    *argvp = ::core::ptr::null_mut::<::core::ffi::c_char>();
    // Hold the dispatch result rather than using `?`: the expanded `argv`
    // entries are `malloc`ed and must be released on the error path too, so the
    // free loop below has to run before the `BuildError` leaves this frame
    // (the cleanup-paths-report contract established in #561).
    let expanded = expand_builtin_function(ctx, *op, nargs, argv, entry);
    if entry.expand_args() != 0 {
        argvp = argv;
        while !(*argvp).is_null() {
            free(*argvp as *mut ::core::ffi::c_void);
            argvp = argvp.offset(1_i32 as isize);
        }
    }
    *op = expanded?;
    // In the non-expand-args branch the former `free(abeg)` is now handled by
    // `alloca_allocations` dropping at end of scope (RAII).
    Ok(1)
}
unsafe fn func_call(
    ctx: &crate::execctx::ExecContext,
    mut o: *mut ::core::ffi::c_char,
    mut argv: *mut *mut ::core::ffi::c_char,
    mut _funcname: *const ::core::ffi::c_char,
) -> Result<*mut ::core::ffi::c_char, crate::build_result::BuildError> {
    let fname: *mut ::core::ffi::c_char;
    let flen: size_t;
    let mut i: ::core::ffi::c_uint;
    let v: *mut variable;
    fname = next_token(*argv.offset(0_i32 as isize));
    // Bridge to the safe `end_of_token`: terminate the function name by writing
    // a NUL at `fname + token_len` (offset of the first whitespace/NUL).
    let fname_eot = fname.add(end_of_token(
        ::core::slice::from_raw_parts(fname as *const u8, strlen(fname)),
    ));
    *fname_eot = 0;
    if *fname as i32 == 0 {
        return Ok(o);
    }
    if let Some(entry) = lookup_function(ctx, fname).as_ref() {
        i = 0;
        while !(*argv.offset(i.wrapping_add(1) as isize)).is_null() {
            i = i.wrapping_add(1);
        }
        return expand_builtin_function(ctx, o, i, argv.offset(1_i32 as isize), entry);
    }
    flen = strlen(fname) as size_t;
    v = lookup_variable(ctx, fname, flen)?;
    if v.is_null() {
        // SAFETY: `fname` points to `flen` valid bytes (length precomputed
        // above via `strlen`); read-only bridge to the safe `warn_undefined`.
        warn_undefined(ctx, ::core::slice::from_raw_parts(fname as *const u8, flen))?;
    }
    if v.is_null() || *(*v).value as i32 == 0 {
        return Ok(o);
    }
    push_new_variable_scope(ctx);
    i = 0;
    while !(*argv).is_null() {
        let mut num: [::core::ffi::c_char; 22] = [0; 22];
        define_variable_in_set(
            ctx,
            &raw mut num as *mut ::core::ffi::c_char,
            sprintf(
                &raw mut num as *mut ::core::ffi::c_char,
                b"%u\0" as *const u8 as *const ::core::ffi::c_char,
                i,
            ) as size_t,
            *argv,
            o_automatic,
            0,
            (*ctx.variable_globals.current_variable_set_list.get()).set,
            NILF,
        )?;
        i = i.wrapping_add(1);
        argv = argv.offset(1_i32 as isize);
    }
    while i < ctx.max_args.0.load(Ordering::Relaxed) {
        let mut num_0: [::core::ffi::c_char; 22] = [0; 22];
        define_variable_in_set(
            ctx,
            &raw mut num_0 as *mut ::core::ffi::c_char,
            sprintf(
                &raw mut num_0 as *mut ::core::ffi::c_char,
                b"%u\0" as *const u8 as *const ::core::ffi::c_char,
                i,
            ) as size_t,
            b"\0" as *const u8 as *const ::core::ffi::c_char,
            o_automatic,
            0,
            (*ctx.variable_globals.current_variable_set_list.get()).set,
            NILF,
        )?;
        i = i.wrapping_add(1);
    }
    (*v).set_exp_count(EXP_COUNT_MAX as ::core::ffi::c_uint as ::core::ffi::c_uint);
    let saved_args = ctx.max_args.0.load(Ordering::Relaxed) as i32;
    ctx.max_args.0.store(i, Ordering::Relaxed);
    // Held rather than `?`-ed on the spot: `max_args` and the recursion guard
    // below must be put back on the error path too, or a rejected `$(call ...)`
    // would leave the function stack skewed (the cleanup-paths contract
    // from #561).
    let expanded = expand_variable_output(ctx, o, fname, flen);
    ctx.max_args
        .0
        .store(saved_args as ::core::ffi::c_uint, Ordering::Relaxed);
    (*v).set_exp_count(0 as ::core::ffi::c_uint as ::core::ffi::c_uint);
    o = expanded?;
    pop_variable_scope(ctx);
    Ok(o.add(strlen(o)))
}
/// Register a plugin-supplied builtin under `name`.
///
/// The five name/arity validations reject the definition by returning
/// [`BuildError`](crate::build_result::BuildError) rather than ending the
/// process; the sole caller (`gmk_add_function`) is a C-ABI boundary and
/// bridges there (#432 Phase B, #442).
///
/// # Safety
///
/// C-style API operating on raw pointers inherited from the c2rust
/// translation; all pointer arguments must be valid for the call.
pub unsafe fn define_new_function(
    ctx: &crate::execctx::ExecContext,
    flocp: *const Floc,
    name: *const ::core::ffi::c_char,
    min: ::core::ffi::c_uint,
    max: ::core::ffi::c_uint,
    flags: ::core::ffi::c_uint,
    func: gmk_func_ptr,
) -> Result<(), crate::build_result::BuildError> {
    let mut e: *const ::core::ffi::c_char = name;
    let mut ent: *mut FunctionTableEntry;
    let len: size_t;
    while *(stopchar_map().as_ptr() as *mut ::core::ffi::c_ushort)
        .offset(*e as ::core::ffi::c_uchar as isize) as i32
        & 0x2000_i32
        != 0
    {
        e = e.offset(1_i32 as isize);
    }
    len = e.offset_from(name) as ::core::ffi::c_long as size_t;
    if len == 0 {
        return Err(fatal_err(
            ctx,
            flocp,
            0,
            b"empty function name\0" as *const u8 as *const ::core::ffi::c_char,
            &[],
        ));
    }
    if *name as i32 == '.' as i32 || *e as i32 != 0 {
        return Err(fatal_err(
            ctx,
            flocp,
            strlen(name) as size_t,
            b"invalid function name: %s\0" as *const u8 as *const ::core::ffi::c_char,
            &[FmtArg::Str((name) as *const ::core::ffi::c_char)],
        ));
    }
    if len > 255 {
        return Err(fatal_err(
            ctx,
            flocp,
            strlen(name) as size_t,
            b"function name too long: %s\0" as *const u8 as *const ::core::ffi::c_char,
            &[FmtArg::Str((name) as *const ::core::ffi::c_char)],
        ));
    }
    if min > 255 {
        return Err(fatal_err(
            ctx,
            flocp,
            INTSTR_LENGTH.wrapping_add(strlen(name) as size_t),
            b"invalid minimum argument count (%u) for function %s\0"
                as *const u8 as *const ::core::ffi::c_char,
            &[
                FmtArg::Uint((min) as u32 as u64),
                FmtArg::Str((name) as *const ::core::ffi::c_char),
            ],
        ));
    }
    if max > 255 || max != 0 && max < min {
        return Err(fatal_err(
            ctx,
            flocp,
            INTSTR_LENGTH.wrapping_add(strlen(name) as size_t),
            b"invalid maximum argument count (%u) for function %s\0"
                as *const u8 as *const ::core::ffi::c_char,
            &[
                FmtArg::Uint((max) as u32 as u64),
                FmtArg::Str((name) as *const ::core::ffi::c_char),
            ],
        ));
    }
    ent =
        xmalloc(::core::mem::size_of::<FunctionTableEntry>() as size_t) as *mut FunctionTableEntry;
    (*ent).name = strcache_add(ctx, name);
    (*ent).len = len as ::core::ffi::c_uchar;
    (*ent).minimum_args = min as ::core::ffi::c_uchar;
    (*ent).maximum_args = max as ::core::ffi::c_uchar;
    (*ent).set_expand_args(
        (if flags & 0x1 as ::core::ffi::c_uint != 0 {
            0
        } else {
            1
        }) as ::core::ffi::c_uint as ::core::ffi::c_uint,
    );
    (*ent).set_alloc_fn(1 as ::core::ffi::c_uint as ::core::ffi::c_uint);
    (*ent).set_adds_command(1 as ::core::ffi::c_uint as ::core::ffi::c_uint);
    (*ent).fptr.alloc_func_ptr = func;
    ent = hash_insert(ctx.function_table.0.as_ptr(), ent.cast_const());
    free(ent as *mut ::core::ffi::c_void);
    Ok(())
}
/// # Safety
///
/// C-style API operating on raw pointers inherited from the c2rust
/// translation; all pointer arguments must be valid for the call.
pub unsafe fn hash_init_function_table(ctx: &crate::execctx::ExecContext) {
    hash_init(
        ctx.function_table.0.as_ptr(),
        (::core::mem::size_of::<[FunctionTableEntry; 38]>() as u64)
            .wrapping_div(::core::mem::size_of::<FunctionTableEntry>() as u64)
            .wrapping_mul(2),
        Some(function_table_entry_hash_1),
        Some(function_table_entry_hash_2),
        Some(function_table_entry_hash_cmp),
    );
    hash_load(ctx.function_table.0.as_ptr(), &function_table_init);
}

#[cfg(test)]
mod ft_init_tests {
    use super::*;

    /// `ft_entry`/`ft_entry_safe` never set `alloc_fn`/`adds_command` —
    /// verify the static table upholds that for every entry.
    #[test]
    fn alloc_and_adds_are_always_zero_in_the_static_table() {
        let entries = unsafe { std::slice::from_raw_parts(function_table_init.as_ptr(), 38) };
        for (i, e) in entries.iter().enumerate() {
            assert!(
                e.alloc_fn() == 0 && e.adds_command() == 0,
                "idx {i}: alloc/adds expected zero in static table"
            );
        }
    }
}

#[cfg(test)]
mod parse_numeric_tests {
    use super::{NumParse, classify_numeric};

    #[test]
    fn classifies_valid_integers() {
        assert_eq!(classify_numeric(b"0"), NumParse::Ok(0));
        assert_eq!(classify_numeric(b"42"), NumParse::Ok(42));
        assert_eq!(classify_numeric(b"007"), NumParse::Ok(7));
        assert_eq!(classify_numeric(b"+5"), NumParse::Ok(5));
        assert_eq!(classify_numeric(b"-5"), NumParse::Ok(-5));
        // Leading/trailing make-whitespace (incl. \v and \f) is stripped.
        assert_eq!(classify_numeric(b"  12\t\n"), NumParse::Ok(12));
        assert_eq!(classify_numeric(b"\x0b\x0c9\x0c"), NumParse::Ok(9));
        assert_eq!(
            classify_numeric(&i64::MAX.to_string().into_bytes()),
            NumParse::Ok(i64::MAX)
        );
        assert_eq!(
            classify_numeric(&i64::MIN.to_string().into_bytes()),
            NumParse::Ok(i64::MIN)
        );
    }

    #[test]
    fn classifies_empty_as_empty() {
        assert_eq!(classify_numeric(b""), NumParse::Empty);
        assert_eq!(classify_numeric(b"   \t \n"), NumParse::Empty);
    }

    #[test]
    fn classifies_overflow_as_out_of_range() {
        assert_eq!(
            classify_numeric(b"9223372036854775808"),
            NumParse::OutOfRange
        ); // MAX+1
        assert_eq!(
            classify_numeric(b"-9223372036854775809"),
            NumParse::OutOfRange
        ); // MIN-1
        assert_eq!(
            classify_numeric(b"99999999999999999999999"),
            NumParse::OutOfRange
        );
        // Range check precedes the trailing-garbage check, mirroring strtoll+errno.
        assert_eq!(
            classify_numeric(b"99999999999999999999abc"),
            NumParse::OutOfRange
        );
    }

    #[test]
    fn classifies_malformed_as_invalid() {
        assert_eq!(classify_numeric(b"x"), NumParse::Invalid);
        assert_eq!(classify_numeric(b"+"), NumParse::Invalid);
        assert_eq!(classify_numeric(b"-"), NumParse::Invalid);
        assert_eq!(classify_numeric(b"12abc"), NumParse::Invalid); // trailing junk
        assert_eq!(classify_numeric(b"0x10"), NumParse::Invalid); // base 10 only
        assert_eq!(classify_numeric(b"1 2"), NumParse::Invalid); // internal whitespace
    }
}

#[cfg(test)]
mod classify_textint_tests {
    use super::{TextInt, classify_textint};

    /// Reduce a parse to `(sign, significant_digits)` for easy assertions, or
    /// a marker string for the error cases.
    fn parse(s: &str) -> Result<(i32, &str), &'static str> {
        match classify_textint(s.as_bytes()) {
            TextInt::Empty => Err("empty"),
            TextInt::NotNumeric => Err("not-numeric"),
            TextInt::Parsed {
                sign,
                num_start,
                num_end,
            } => Ok((sign, &s[num_start..num_end])),
        }
    }

    #[test]
    fn parses_signs_and_strips_leading_zeros() {
        assert_eq!(parse("12"), Ok((1, "12")));
        assert_eq!(parse("+12"), Ok((1, "12")));
        assert_eq!(parse("-12"), Ok((-1, "12")));
        assert_eq!(parse("0012"), Ok((1, "12"))); // leading zeros stripped
        assert_eq!(parse("-0012"), Ok((-1, "12")));
    }

    #[test]
    fn zero_has_sign_zero_and_no_significant_digits() {
        assert_eq!(parse("0"), Ok((0, "")));
        assert_eq!(parse("000"), Ok((0, "")));
        assert_eq!(parse("-0"), Ok((0, "")));
        assert_eq!(parse("+000"), Ok((0, "")));
    }

    #[test]
    fn surrounding_whitespace_is_allowed() {
        // The token slice begins after next_token, but trailing whitespace
        // (any MAP_SPACE byte, including vertical tab) is still permitted.
        assert_eq!(parse("12\t"), Ok((1, "12")));
        assert_eq!(parse("12\u{0b}"), Ok((1, "12"))); // vertical tab
        assert_eq!(parse("7 "), Ok((1, "7")));
    }

    #[test]
    fn empty_and_non_numeric_are_rejected() {
        assert_eq!(parse(""), Err("empty"));
        assert_eq!(parse("-"), Err("not-numeric")); // sign with no digits
        assert_eq!(parse("+"), Err("not-numeric"));
        assert_eq!(parse("abc"), Err("not-numeric"));
        assert_eq!(parse("12abc"), Err("not-numeric")); // trailing junk
        assert_eq!(parse("1 2"), Err("not-numeric")); // internal whitespace
    }
}

#[cfg(test)]
mod pattern_matches_tests {
    use super::pattern_matches_parts;

    /// Match `pattern` (containing a single `%`) against `s` using the same
    /// prefix/suffix split that `pattern_matches` computes.
    fn matches(pattern: &str, s: &str) -> bool {
        let (prefix, suffix) = pattern.split_once('%').expect("pattern needs a %");
        pattern_matches_parts(prefix.as_bytes(), suffix.as_bytes(), s.as_bytes())
    }

    #[test]
    fn percent_matches_any_run() {
        // "%" alone matches everything, including the empty string.
        assert!(matches("%", ""));
        assert!(matches("%", "anything"));
        // Prefix + suffix with the wildcard filled in.
        assert!(matches("%.o", "foo.o"));
        assert!(matches("lib%.a", "libfoo.a"));
        // The wildcard may match an empty run.
        assert!(matches("%.o", ".o"));
        assert!(matches("a%b", "ab"));
    }

    #[test]
    fn non_matches() {
        assert!(!matches("%.o", "foo.c")); // wrong suffix
        assert!(!matches("lib%.a", "foo.a")); // wrong prefix
        assert!(!matches("%.o", "o")); // suffix longer than string
        // Overlapping literals must not match a too-short string.
        assert!(!matches("ab%bc", "abc"));
        assert!(matches("ab%bc", "abbc"));
    }

    /// The c2rust implementation of `pattern_matches`, kept verbatim as a
    /// differential oracle for the safe rewrite.
    unsafe fn pattern_matches_unsafe_oracle(
        mut pattern: *const ::core::ffi::c_char,
        mut percent: *const ::core::ffi::c_char,
        str: *const ::core::ffi::c_char,
    ) -> i32 {
        use crate::function::{size_t, strlen};
        use crate::read::find_percent;
        use libc::memcpy;
        let s = ::core::ffi::CStr::from_ptr(str).to_bytes();
        let mut alloca_allocations: Vec<Vec<u8>> = Vec::new();
        if percent.is_null() {
            let len: size_t = (strlen(pattern) as size_t).wrapping_add(1);
            alloca_allocations.push(::std::vec::from_elem(0, len as usize));
            let new_chars: *mut ::core::ffi::c_char =
                alloca_allocations.last_mut().unwrap().as_mut_ptr() as *mut ::core::ffi::c_char;
            memcpy(
                new_chars as *mut ::core::ffi::c_void,
                pattern as *const ::core::ffi::c_void,
                len as size_t,
            );
            percent = find_percent(new_chars);
            if percent.is_null() {
                return (::core::ffi::CStr::from_ptr(new_chars).to_bytes() == s) as i32;
            }
            pattern = new_chars;
        }
        let pattern_bytes = ::core::ffi::CStr::from_ptr(pattern).to_bytes();
        let percent_idx = percent as usize - pattern as usize;
        let prefix = &pattern_bytes[..percent_idx];
        let suffix = &pattern_bytes[percent_idx + 1..];
        pattern_matches_parts(prefix, suffix, s) as i32
    }

    /// Drive the safe `pattern_matches` and the preserved oracle over the
    /// same inputs, both with the `%` left for it to find (null `percent`,
    /// exercising backslash-escape collapsing) and with it pre-located.
    #[test]
    fn matches_unsafe_oracle() {
        use std::ffi::CString;
        let patterns: &[&[u8]] = &[
            b"%",
            b"%.o",
            b"lib%.a",
            b"ab%bc",
            b"foo.c",
            b"",
            b"a\\%b",
            b"a\\\\%b",
            b"a\\\\\\%b",
            b"\\%%",
            b"a\\b%",
            b"x\\%y%z",
            b"%%",
        ];
        let strs: &[&[u8]] = &[
            b"",
            b"foo.o",
            b"libfoo.a",
            b"abc",
            b"abbc",
            b"foo.c",
            b"a%b",
            b"a\\b",
            b"a\\xb",
            b"a\\%b",
            b"%x",
            b"%",
            b"a\\bq",
            b"x%yqz",
            b"x%yz",
            b"%%",
            b"o",
        ];
        for &p in patterns {
            let pc = CString::new(p).unwrap();
            for &s in strs {
                let sc = CString::new(s).unwrap();
                let null = ::core::ptr::null();
                let (new, old) = unsafe {
                    (
                        super::pattern_matches(pc.as_ptr(), null, sc.as_ptr()),
                        pattern_matches_unsafe_oracle(pc.as_ptr(), null, sc.as_ptr()),
                    )
                };
                assert_eq!(new, old, "pattern {:?} str {:?}", pc, sc);
                if let Some(i) = p.iter().position(|&b| b == b'%') {
                    let pct = pc.as_bytes()[i..].as_ptr().cast::<::core::ffi::c_char>();
                    let (new, old) = unsafe {
                        (
                            super::pattern_matches(pc.as_ptr(), pct, sc.as_ptr()),
                            pattern_matches_unsafe_oracle(pc.as_ptr(), pct, sc.as_ptr()),
                        )
                    };
                    assert_eq!(new, old, "pattern {:?} str {:?} (located)", pc, sc);
                }
            }
        }
    }
}

#[cfg(test)]
mod compare_textint_tests {
    use super::compare_textint;

    fn sgn(x: i32) -> i32 {
        x.signum()
    }

    #[test]
    fn positive_beats_negative_and_zero() {
        assert_eq!(sgn(compare_textint(1, b"3", -1, b"3")), 1);
        assert_eq!(sgn(compare_textint(1, b"3", 0, b"0")), 1);
        assert_eq!(sgn(compare_textint(0, b"0", -1, b"3")), 1);
        assert_eq!(sgn(compare_textint(-1, b"3", 1, b"3")), -1);
    }

    #[test]
    fn equal_values_compare_equal() {
        assert_eq!(compare_textint(1, b"42", 1, b"42"), 0);
        assert_eq!(compare_textint(0, b"0", 0, b"0"), 0);
        assert_eq!(compare_textint(-1, b"7", -1, b"7"), 0);
    }

    #[test]
    fn longer_magnitude_is_larger_when_positive() {
        // 100 > 99: more digits wins before any byte compare.
        assert_eq!(sgn(compare_textint(1, b"100", 1, b"99")), 1);
        assert_eq!(sgn(compare_textint(1, b"99", 1, b"100")), -1);
    }

    #[test]
    fn equal_length_falls_back_to_digit_bytes() {
        assert_eq!(sgn(compare_textint(1, b"19", 1, b"21")), -1);
        assert_eq!(sgn(compare_textint(1, b"21", 1, b"19")), 1);
    }

    #[test]
    fn negative_magnitude_order_is_reversed() {
        // -100 < -99: the larger magnitude is the smaller number.
        assert_eq!(sgn(compare_textint(-1, b"100", -1, b"99")), -1);
        assert_eq!(sgn(compare_textint(-1, b"19", -1, b"21")), 1);
    }
}

#[cfg(test)]
mod tokens_tests {
    use super::tokens;

    fn collect(s: &[u8]) -> Vec<&[u8]> {
        tokens(s).collect()
    }

    #[test]
    fn splits_on_runs_of_whitespace() {
        assert_eq!(
            collect(b"  foo\tbar \n baz  "),
            vec![b"foo".as_slice(), b"bar".as_slice(), b"baz".as_slice()]
        );
    }

    #[test]
    fn empty_and_all_whitespace_yield_nothing() {
        assert_eq!(tokens(b"").count(), 0);
        assert_eq!(tokens(b" \t\n\x0b\x0c\r ").count(), 0);
    }

    #[test]
    fn count_first_last_and_nth_match_word_semantics() {
        let s = b"alpha beta gamma delta";
        assert_eq!(tokens(s).count(), 4);
        assert_eq!(tokens(s).next(), Some(b"alpha".as_slice())); // $(firstword ...)
        assert_eq!(tokens(s).next_back(), Some(b"delta".as_slice())); // $(lastword ...)
        assert_eq!(tokens(s).nth(2), Some(b"gamma".as_slice())); // $(word 3,...) -> nth(2)
        assert_eq!(tokens(s).nth(99), None);
    }

    #[test]
    fn all_six_map_space_bytes_separate() {
        // space, tab, newline, vtab, formfeed, carriage-return.
        assert_eq!(collect(b"a\x20b\x09c\x0ad\x0be\x0cf\x0dg").len(), 7);
    }
}

#[cfg(test)]
mod word_span_tests {
    use super::word_span;

    #[test]
    fn spans_preserve_original_separators() {
        let s = b"a  b\tc   d";
        // words 2..=3 -> "b\tc" with the original tab between them.
        assert_eq!(word_span(s, 2, 3), Some(b"b\tc".as_slice()));
        // single word.
        assert_eq!(word_span(s, 1, 1), Some(b"a".as_slice()));
        // whole list (leading/trailing spaces trimmed to word bounds).
        assert_eq!(word_span(s, 1, 4), Some(b"a  b\tc   d".as_slice()));
    }

    #[test]
    fn stop_is_clamped_to_last_word() {
        let s = b"one two three";
        assert_eq!(word_span(s, 2, 99), Some(b"two three".as_slice()));
    }

    #[test]
    fn start_past_end_yields_none() {
        assert_eq!(word_span(b"a b", 3, 5), None);
        assert_eq!(word_span(b"   ", 1, 2), None);
    }

    #[test]
    fn empty_or_inverted_range_yields_none() {
        assert_eq!(word_span(b"a b c", 3, 2), None); // stop < start
        assert_eq!(word_span(b"a b c", 0, 2), None); // 0 is not a valid 1-based index
    }
}

#[cfg(test)]
mod alpha_cmp_tests {
    use {super::alpha_cmp, core::cmp::Ordering};

    #[test]
    fn ascii_is_lexicographic() {
        assert_eq!(alpha_cmp(b"abc", b"abd"), Ordering::Less);
        assert_eq!(alpha_cmp(b"abc", b"abc"), Ordering::Equal);
        assert_eq!(alpha_cmp(b"ab", b"abc"), Ordering::Less); // strcmp: shorter < longer
        assert_eq!(alpha_cmp(b"B", b"a"), Ordering::Less); // 'B'(66) < 'a'(97)
    }

    #[test]
    fn differing_first_byte_follows_char_signedness() {
        // The first differing byte is promoted through `c_char`, so the order
        // of a high-bit byte vs. ASCII tracks the target's char signedness
        // (matching make's alpha_compare). Derive the expectation the same way
        // so the test holds on both signed- and unsigned-char targets.
        let hi = 0x80u8 as ::core::ffi::c_char as i32;
        let a = b'A' as i32;
        assert_eq!(alpha_cmp(&[0x80], b"A"), hi.cmp(&a));
        assert_eq!(alpha_cmp(b"A", &[0x80]), a.cmp(&hi));
        // Two high bytes order by their (equally-promoted) values.
        assert_eq!(alpha_cmp(&[0x81], &[0x82]), Ordering::Less);
    }

    #[test]
    fn equal_first_byte_falls_back_to_unsigned_rest() {
        // First bytes equal -> strcmp over the remainder (unsigned).
        assert_eq!(alpha_cmp(&[b'a', 0x80], &[b'a', 0x10]), Ordering::Greater);
    }

    #[test]
    fn sort_then_dedup_matches_word_set() {
        let mut v: Vec<&[u8]> = vec![b"b".as_slice(), b"a", b"b", b"c", b"a"];
        v.sort_by(|a, b| alpha_cmp(a, b));
        v.dedup();
        assert_eq!(v, vec![b"a".as_slice(), b"b", b"c"]);
    }
}

#[cfg(test)]
mod trim_whitespace_span_tests {
    use super::{is_map_space, trim_whitespace_span};

    /// Trim under the C-locale `stopchar_map` classification (`is_map_space`),
    /// which is what `strip_whitespace`'s runtime `stop_set` resolves to there.
    fn trim(s: &[u8]) -> (usize, usize) {
        trim_whitespace_span(s, is_map_space)
    }

    /// Trim `s` and return the surviving byte slice, mirroring what
    /// `strip_whitespace` leaves between its cursors.
    fn trimmed(s: &[u8]) -> &[u8] {
        let (lead, trail) = trim(s);
        &s[lead..s.len() - trail]
    }

    #[test]
    fn no_whitespace_is_unchanged() {
        assert_eq!(trim(b"abc"), (0, 0));
        assert_eq!(trim(b"a"), (0, 0));
    }

    #[test]
    fn trims_each_end() {
        assert_eq!(trim(b"  abc"), (2, 0));
        assert_eq!(trim(b"abc  "), (0, 2));
        assert_eq!(trim(b" abc "), (1, 1));
        assert_eq!(trimmed(b" \tabc\t "), b"abc");
    }

    #[test]
    fn all_whitespace_consumed_by_leading_scan() {
        // The leading scan eats the whole span, leaving nothing for the trailing
        // scan — exactly the empty-result state the C loops produce.
        assert_eq!(trim(b"   "), (3, 0));
        assert_eq!(trimmed(b"   "), b"");
        assert_eq!(trim(b""), (0, 0));
    }

    #[test]
    fn covers_full_isspace_set_but_not_nul() {
        // space, tab, newline, vtab, formfeed, carriage-return are whitespace;
        // NUL is not (stopchar_map()[0] is MAP_NUL only).
        assert_eq!(trim(b"\t\n a \r\x0b"), (3, 3));
        assert_eq!(trimmed(b"\t\n a \r\x0b"), b"a");
        assert_eq!(trim(b"\0"), (0, 0));
    }

    #[test]
    fn classifier_is_honoured() {
        // The helper trims whatever the injected predicate marks; here only 'x'
        // is "whitespace", proving the wrapper's runtime classifier drives it.
        assert_eq!(trim_whitespace_span(b"xxabcxx", |c| c == b'x'), (2, 2));
    }
}

#[cfg(test)]
mod fold_newlines_tests {
    use super::fold_newlines_bytes;

    /// Fold a copy of `s` and return the resulting bytes as a `String`.
    fn fold(s: &[u8], trim: bool) -> String {
        let mut buf = s.to_vec();
        let n = fold_newlines_bytes(&mut buf, trim);
        String::from_utf8(buf[..n].to_vec()).unwrap()
    }

    #[test]
    fn internal_newline_becomes_space() {
        // Internal newlines fold to single spaces; the trailing newline is
        // dropped under trim and kept-as-nothing here too ("a b" either way).
        assert_eq!(fold(b"a\nb\n", true), "a b");
        assert_eq!(fold(b"a\nb\n", false), "a b");
        assert_eq!(fold(b"abc", true), "abc");
    }

    #[test]
    fn crlf_drops_the_cr() {
        // "\r\n" folds to one space; an internal CRLF yields a single space.
        assert_eq!(fold(b"a\r\nb", true), "a b");
        assert_eq!(fold(b"\r\n", true), "");
        // A lone trailing '\r' is an ordinary (non-newline) byte, so it stays.
        assert_eq!(fold(b"a\rb", true), "a\rb");
    }

    #[test]
    fn trim_controls_trailing_spaces() {
        // trim cuts right after the last non-newline byte; without trim at most
        // one folded space survives a single trailing newline...
        assert_eq!(fold(b"a\n\n", true), "a");
        assert_eq!(fold(b"a\n\n", false), "a ");
        // ...and the C `dst - 2` rule keeps two for a longer trailing run.
        assert_eq!(fold(b"ab\n\n\n", true), "ab");
        assert_eq!(fold(b"ab\n\n\n", false), "ab  ");
    }

    #[test]
    fn empty_and_all_newlines() {
        assert_eq!(fold(b"", true), "");
        assert_eq!(fold(b"\n", true), "");
        assert_eq!(fold(b"\n", false), "");
    }

    #[test]
    fn stops_at_embedded_nul() {
        // The C loop runs `while *src`, so an embedded NUL ends processing.
        let mut buf = b"a\nb\0c\nd".to_vec();
        let n = fold_newlines_bytes(&mut buf, true);
        assert_eq!(&buf[..n], b"a b");
    }
}

#[cfg(test)]
mod abspath_tests {
    use super::abspath_into;

    /// Normalize `name` against `cwd` and return the result as a `String`.
    fn abs(name: &[u8], cwd: &[u8]) -> Option<String> {
        let mut out = [0u8; 4097];
        abspath_into(name, cwd, &mut out).map(|n| String::from_utf8(out[..n].to_vec()).unwrap())
    }

    #[test]
    fn absolute_paths_are_collapsed() {
        assert_eq!(abs(b"/usr/bin", b"/home"), Some("/usr/bin".into()));
        // Redundant separators collapse to one.
        assert_eq!(abs(b"/usr//bin", b"/home"), Some("/usr/bin".into()));
        assert_eq!(abs(b"/", b"/home"), Some("/".into()));
        // A trailing slash is stripped (but the root is preserved above).
        assert_eq!(abs(b"/usr/bin/", b"/home"), Some("/usr/bin".into()));
    }

    #[test]
    fn dot_components_are_dropped() {
        assert_eq!(abs(b"/usr/./bin", b"/home"), Some("/usr/bin".into()));
        assert_eq!(abs(b"/./usr", b"/home"), Some("/usr".into()));
    }

    #[test]
    fn dotdot_backs_up_one_component() {
        assert_eq!(abs(b"/usr/lib/../bin", b"/home"), Some("/usr/bin".into()));
        // ".." at the root stays at the root.
        assert_eq!(abs(b"/../usr", b"/home"), Some("/usr".into()));
        assert_eq!(abs(b"/..", b"/home"), Some("/".into()));
    }

    #[test]
    fn relative_paths_resolve_against_cwd() {
        assert_eq!(abs(b"bin", b"/usr"), Some("/usr/bin".into()));
        assert_eq!(abs(b"./bin", b"/usr"), Some("/usr/bin".into()));
        assert_eq!(abs(b"../lib", b"/usr/bin"), Some("/usr/lib".into()));
    }

    #[test]
    fn empty_input_or_missing_cwd_yields_none() {
        assert_eq!(abs(b"", b"/home"), None);
        assert_eq!(abs(&[0], b"/home"), None);
        // A relative path with no working directory cannot be resolved.
        assert_eq!(abs(b"bin", b""), None);
    }

    #[test]
    fn input_stops_at_embedded_nul() {
        // The token is logically NUL-terminated, mirroring the C scan.
        assert_eq!(abs(b"/usr\0/bin", b"/home"), Some("/usr".into()));
    }

    #[test]
    fn overflowing_result_yields_none() {
        // A component that would not fit before the limit returns None rather
        // than writing past the buffer.
        let mut out = [0u8; 8]; // limit == 7
        let long = b"/aaaaaaaaaa";
        assert_eq!(abspath_into(long, b"/home", &mut out), None);
    }
}

#[cfg(test)]
mod realpath_tests {
    use super::realpath_token;

    #[test]
    fn root_resolves_to_itself() {
        // "/" is canonical and always exists.
        assert_eq!(realpath_token(b"/"), Some(b"/".to_vec()));
    }

    #[test]
    fn nonexistent_path_yields_none() {
        assert_eq!(realpath_token(b"/no/such/path/xyzzy_makers_test"), None);
    }

    #[test]
    fn resolves_real_directory_and_collapses_dots() {
        // A directory that exists on every unix; "." / redundant separators are
        // collapsed by canonicalization, matching libc realpath.
        let tmp = std::env::temp_dir();
        let canon = std::fs::canonicalize(&tmp).unwrap();
        let expected = canon.as_os_str().as_encoded_bytes().to_vec();

        let mut noisy = tmp.as_os_str().as_encoded_bytes().to_vec();
        noisy.extend_from_slice(b"/./");
        assert_eq!(realpath_token(&noisy), Some(expected));
    }
}

#[cfg(test)]
mod subst_and_strip_tests {
    use {
        super::{func_strip, subst_bytes},
        crate::{
            entry::initialize_stopchar_map,
            expand::{VARIABLE_BUFFER_TEST_LOCK, initialize_variable_output, variable_buffer_output},
        },
        std::ffi::{CStr, CString, c_char},
    };

    /// Run `body` with a freshly initialized variable-output buffer, returning
    /// the bytes it wrote (`[buffer, end_cursor)`), where `body` returns the
    /// end cursor produced by the function under test. `body` receives the same
    /// freshly built [`crate::execctx::ExecContext`] that owns the buffer, so
    /// whatever it calls (`subst_expand`, `func_strip`, ...) writes into the
    /// buffer this helper measures rather than some other context's.
    unsafe fn with_output<F: FnOnce(&crate::execctx::ExecContext, *mut c_char) -> *mut c_char>(
        body: F,
    ) -> Vec<u8> {
        let _g = VARIABLE_BUFFER_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        initialize_stopchar_map();
        let ctx = crate::execctx::ExecContext::default();
        let start = initialize_variable_output(&ctx);
        let end = body(&ctx, start);
        // `variable_buffer_output` may `xrealloc` and move the buffer, so
        // `start` can be stale after the call. Measure the written span from the
        // current base (`ctx.variable_buffer`), which `end` is guaranteed to
        // point into, rather than the possibly-freed `start`.
        let base = ctx.variable_buffer.ptr();
        assert!(!base.is_null());
        let len = end.offset_from(base);
        assert!(len >= 0, "output cursor moved before the buffer start");
        std::slice::from_raw_parts(base as *const u8, len as usize).to_vec()
    }

    #[test]
    fn subst_bytes_replaces_each_occurrence() {
        assert_eq!(subst_bytes(b"a.b.c", b".", b"-", false), b"a-b-c");
    }

    #[test]
    fn subst_bytes_empty_subst_appends_replacement() {
        // empty subst && !by_word: copy text verbatim then append replace.
        assert_eq!(subst_bytes(b"xy", b"", b"Z", false), b"xyZ");
    }

    #[test]
    fn subst_bytes_by_word_only_replaces_whole_words() {
        // by_word: "foo" is replaced as a standalone word, but the "foo"
        // inside "foobar" is preserved.
        initialize_stopchar_map();
        assert_eq!(
            subst_bytes(b"foo foobar foo", b"foo", b"Q", true),
            b"Q foobar Q"
        );
    }

    #[test]
    fn func_strip_collapses_internal_and_edge_whitespace() {
        unsafe {
            let arg = CString::new("  a\t b   c  ").unwrap();
            // argv is a NULL-terminated vector of arg pointers.
            let mut argv: [*mut c_char; 2] = [arg.as_ptr() as *mut c_char, std::ptr::null_mut()];
            let name = CString::new("strip").unwrap();
            let out = with_output(|ctx, o| {
                func_strip(ctx, o, argv.as_mut_ptr(), name.as_ptr())
                    .expect("`$(strip …)` cannot fail on a valid argument")
            });
            // Words separated by single spaces, no leading/trailing space.
            assert_eq!(out, b"a b c");
            // Keep `arg` alive until after the call.
            let _ = CStr::from_ptr(argv[0]);
        }
    }

    #[test]
    fn func_strip_all_whitespace_yields_empty() {
        unsafe {
            let arg = CString::new("   \t  ").unwrap();
            let mut argv: [*mut c_char; 2] = [arg.as_ptr() as *mut c_char, std::ptr::null_mut()];
            let name = CString::new("strip").unwrap();
            let out = with_output(|ctx, o| {
                func_strip(ctx, o, argv.as_mut_ptr(), name.as_ptr())
                    .expect("`$(strip …)` cannot fail on a valid argument")
            });
            assert_eq!(out, b"");
        }
    }

    // Touch the buffer-output helper directly so the import is always used even
    // if the functions above short-circuit.
    #[test]
    fn variable_buffer_output_appends_and_nul_terminates() {
        unsafe {
            let _g = VARIABLE_BUFFER_TEST_LOCK
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let ctx = crate::execctx::ExecContext::default();
            let start = initialize_variable_output(&ctx);
            let s = CString::new("hi").unwrap();
            let end = variable_buffer_output(&ctx, start, s.as_ptr(), 2);
            assert_eq!(end.offset_from(start), 2);
            assert_eq!(*end, 0, "buffer is NUL-terminated at the cursor");
            assert!(!ctx.variable_buffer.ptr().is_null());
        }
    }
}

#[cfg(test)]
mod handle_function_abeg_unsafe_oracle {
    //! Pure-Rust expected-value test for the RAII conversion of
    //! `handle_function`'s `abeg` argument-copy buffer.
    //!
    //! The original c2rust code allocated the buffer with `xmalloc(len + 1)`,
    //! filled it with `mempcpy(abeg, beg, len)` followed by a NUL terminator,
    //! and released it with `free(abeg)`. The conversion replaces this with an
    //! owned `Vec<u8>` produced by `copy_args_buffer`. Rather than replaying the
    //! removed C functions, we compute the expected NUL-terminated bytes in safe
    //! Rust and assert `copy_args_buffer(src)` matches, across edge cases: empty
    //! input, single byte, embedded NUL, high bytes (0x80 / 0xff), a full
    //! `0..=255` sweep, and `%`/paren-laden function-call payloads.

    fn assert_copy(src: &[u8]) {
        // Expected: a verbatim copy of `src` followed by a single NUL byte.
        let mut want = src.to_vec();
        want.push(0);
        assert_eq!(
            super::copy_args_buffer(src),
            want,
            "copy_args_buffer differs from expected NUL-terminated copy for input {src:?}"
        );
    }

    #[test]
    fn byte_identical_across_edge_cases() {
        assert_copy(b"");
        assert_copy(b"x");
        assert_copy(b"foo,bar");
        // Embedded NUL: the copy is length-based, so the NUL is preserved.
        assert_copy(b"a\0b");
        // High bytes must round-trip unchanged.
        assert_copy(b"\x80\xff\x00\x7f");
        assert_copy(&[0x80u8; 16]);
        assert_copy(&[0xffu8; 16]);
        // `%` patterns and nested parens, the kind of payload the splitter sees.
        assert_copy(b"patsubst %.c,%.o,$(SRCS)");
        assert_copy(b"$(foo $(bar),baz),%qux%");
        // A full sweep spanning every byte value.
        let big: Vec<u8> = (0u16..=255).map(|b| b as u8).collect();
        assert_copy(&big);
    }
}

#[cfg(test)]
mod find_next_argument_tests {
    use {
        super::{MAP_COMMA, MAP_VARSEP, find_next_argument, stop_set},
        ::core::ffi::c_char,
    };

    /// Original c2rust raw-pointer implementation, preserved verbatim as a
    /// differential oracle (returns a pointer into `[ptr, end)` or null).
    unsafe fn find_next_argument_unsafe_oracle(
        startparen: c_char,
        endparen: c_char,
        ptr: *const c_char,
        end: *const c_char,
    ) -> *mut c_char {
        let mut count: i32 = 0;
        let span = end as usize - ptr as usize;
        let bytes = ::core::slice::from_raw_parts(ptr as *const u8, span);
        for (i, &c) in bytes.iter().enumerate() {
            if stop_set(c, MAP_VARSEP | MAP_COMMA) {
                if c as i32 == startparen as i32 {
                    count += 1;
                } else if c as i32 == endparen as i32 {
                    count -= 1;
                    if count < 0 {
                        return ::core::ptr::null_mut::<c_char>();
                    }
                } else if c as i32 == ',' as i32 && count == 0 {
                    return bytes[i..].as_ptr() as *mut c_char;
                }
            }
        }
        ::core::ptr::null_mut::<c_char>()
    }

    /// The safe offset-returning form yields exactly the same split point as the
    /// original raw-pointer oracle across nesting, unbalanced parens and the
    /// no-comma case.
    #[test]
    fn matches_unsafe_oracle() {
        crate::entry::initialize_stopchar_map();
        let cases: &[&[u8]] = &[
            b"a,b", b"abc", b"(a,b),c", b"a(,)b,c", b"))", b"(((", b",", b"", b"{a,b},c",
            b"a,b,c,d",
        ];
        for &(sp, ep) in &[(b'(', b')'), (b'{', b'}')] {
            for &bytes in cases {
                let safe = find_next_argument(sp, ep, bytes);
                let ptr = bytes.as_ptr() as *const c_char;
                let end = unsafe { ptr.add(bytes.len()) };
                let oracle = unsafe {
                    find_next_argument_unsafe_oracle(sp as c_char, ep as c_char, ptr, end)
                };
                let oracle_off = if oracle.is_null() {
                    None
                } else {
                    Some(oracle as usize - ptr as usize)
                };
                assert_eq!(
                    safe,
                    oracle_off,
                    "input {:?}",
                    String::from_utf8_lossy(bytes)
                );
            }
        }
    }

    /// Spot-check the absolute offsets and nesting behaviour.
    #[test]
    fn splits_at_top_level_comma() {
        crate::entry::initialize_stopchar_map();
        assert_eq!(find_next_argument(b'(', b')', b"a,b"), Some(1));
        // comma nested inside parens is skipped; the top-level one is at 5.
        assert_eq!(find_next_argument(b'(', b')', b"(a,b),c"), Some(5));
        // no top-level comma.
        assert_eq!(find_next_argument(b'(', b')', b"(a,b)"), None);
        // an unbalanced close paren ends the scan with no split.
        assert_eq!(find_next_argument(b'(', b')', b")a,b"), None);
        // closing an inner paren leaves nesting depth > 0; the top-level comma
        // after the outer close is still found (depth must reach 0, not just
        // decrease, before a comma counts).
        assert_eq!(find_next_argument(b'(', b')', b"((a)),b"), Some(5));
    }
}

#[cfg(test)]
mod define_new_function_tests {
    //! Since #442 the five name/arity validations in
    //! [`define_new_function`](super::define_new_function) hand their
    //! diagnostic back as a `BuildError` instead of ending the process, so
    //! each rejection is reachable from a test. Every case returns before the
    //! function table is touched, so no registration is observable.

    use {
        super::define_new_function,
        crate::execctx::{Config, ExecContext},
        std::ffi::CString,
    };

    fn ctx() -> ExecContext {
        ExecContext::new(Config {
            makelevel: 0,
            ..Default::default()
        })
    }

    /// Attempt a definition of `name` with the given arity, returning whether
    /// it was rejected. `func` is null throughout: every case under test bails
    /// out before the pointer is stored.
    fn rejects(name: &str, min: u32, max: u32) -> bool {
        let ctx = ctx();
        crate::entry::initialize_stopchar_map();
        let cname = CString::new(name).unwrap();
        // SAFETY: `cname` outlives the call and `flocp` is the documented null
        // ("no source location") case; no table entry is created on any path
        // this test exercises.
        unsafe {
            define_new_function(
                &ctx,
                ::core::ptr::null::<crate::floc::Floc>(),
                cname.as_ptr(),
                min,
                max,
                0,
                None,
            )
        }.is_err()
    }

    /// An empty name has no characters to scan, so the length check rejects it.
    #[test]
    fn empty_name_is_rejected() {
        assert!(rejects("", 0, 0));
    }

    /// A leading `.` is reserved and rejected, as is a name carrying a
    /// character outside the function-name class.
    #[test]
    fn malformed_names_are_rejected() {
        assert!(rejects(".hidden", 0, 0));
        assert!(rejects("has space", 0, 0));
    }

    /// The name length is stored in a `u8`, so 256 characters overflow it.
    #[test]
    fn overlong_name_is_rejected() {
        assert!(rejects(&"a".repeat(256), 0, 0));
    }

    /// Both arity bounds are stored in a `u8`; either exceeding 255 is a
    /// rejection, as is a maximum below the minimum.
    #[test]
    fn out_of_range_arity_is_rejected() {
        assert!(rejects("myfunc", 256, 0), "minimum above u8 range");
        assert!(rejects("myfunc", 0, 256), "maximum above u8 range");
        assert!(rejects("myfunc", 3, 2), "maximum below minimum");
    }
}

#[cfg(test)]
mod builtin_rejection_tests {
    //! Since #442 the raw-ABI dispatch chain returns `Result`, so the argument
    //! validations inside the builtins hand a `BuildError` back instead of
    //! ending the process. That makes every one of them reachable from a unit
    //! test for the first time — previously reaching any of these lines aborted
    //! the test binary, which is why they sat at 0% coverage.
    //!
    //! Each case asserts the *rejection*, and each rejecting builtin is also
    //! driven over a valid input so the success path stays pinned alongside it.

    use {
        super::{
            RawFunc, expand_builtin_function, func_intcmp, func_word, func_wordlist,
            function_table_init,
        },
        crate::{
            entry::initialize_stopchar_map,
            expand::{VARIABLE_BUFFER_TEST_LOCK, initialize_variable_output},
        },
        std::ffi::{CString, c_char},
    };

    /// Drive `handler` with `args` through a real variable-output buffer and
    /// return the bytes it wrote, or the `BuildError` it rejected with.
    unsafe fn drive(
        handler: RawFunc,
        funcname: &str,
        args: &[&str],
    ) -> Result<Vec<u8>, crate::build_result::BuildError> {
        let _g = VARIABLE_BUFFER_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        initialize_stopchar_map();
        let ctx = crate::execctx::ExecContext::default();
        let cargs: Vec<CString> = args.iter().map(|a| CString::new(*a).unwrap()).collect();
        let mut argv: Vec<*mut c_char> = cargs.iter().map(|c| c.as_ptr() as *mut c_char).collect();
        argv.push(::core::ptr::null_mut());
        let name = CString::new(funcname).unwrap();
        let start = initialize_variable_output(&ctx);
        let end = handler(&ctx, start, argv.as_mut_ptr(), name.as_ptr())?;
        // `variable_buffer_output` may `xrealloc` and move the buffer, so
        // measure from the current base rather than the possibly-stale `start`.
        let base = ctx.variable_buffer.ptr();
        assert!(!base.is_null());
        let len = end.offset_from(base);
        assert!(len >= 0, "output cursor moved before the buffer start");
        Ok(::core::slice::from_raw_parts(base as *const u8, len as usize).to_vec())
    }

    #[test]
    fn intcmp_rejects_non_numeric_operands() {
        // Both `parse_textint` diagnostics — first and second argument — plus
        // the empty-value arm, which is a distinct branch from non-numeric.
        assert!(unsafe { drive(func_intcmp, "intcmp", &["x", "2"]) }.is_err());
        assert!(unsafe { drive(func_intcmp, "intcmp", &["1", "y"]) }.is_err());
        assert!(unsafe { drive(func_intcmp, "intcmp", &["", "2"]) }.is_err());
        assert!(unsafe { drive(func_intcmp, "intcmp", &["1", "  "]) }.is_err());
    }

    #[test]
    fn intcmp_compares_valid_operands() {
        // The three-way result: `$(intcmp lhs,rhs)` echoes `lhs` when the
        // comparison holds and expands to nothing otherwise.
        let eq = unsafe { drive(func_intcmp, "intcmp", &["7", "7"]) }.expect("7 == 7 is valid");
        assert_eq!(eq, b"7", "equal operands echo the left-hand side");
        let lt = unsafe { drive(func_intcmp, "intcmp", &["2", "10"]) }.expect("2 < 10 is valid");
        assert!(lt.is_empty(), "a failed comparison expands to nothing");
        // Signed and whitespace-padded operands take the sign/skip branches in
        // `parse_textint`. Only the branch taken is asserted here, not the
        // echoed bytes: make normalises the operand it echoes (` +4 ` comes
        // back as `4`), which is `parse_textint`'s span handling rather than
        // anything this conversion touches.
        let neg = unsafe { drive(func_intcmp, "intcmp", &["-3", "-3"]) }.expect("-3 == -3");
        assert_eq!(neg, b"-3", "a negative operand still compares equal");
        let pad = unsafe { drive(func_intcmp, "intcmp", &[" +4 ", "4"]) }.expect("+4 == 4");
        assert!(
            !pad.is_empty(),
            "sign and padding do not defeat the compare"
        );
    }

    /// The pre-cleanup `parse_textint`, preserved verbatim as a test oracle.
    unsafe fn parse_textint_unsafe_oracle(
        ctx: &crate::execctx::ExecContext,
        number: *const ::core::ffi::c_char,
        msg: *const ::core::ffi::c_char,
        sign: *mut i32,
        numstart: *mut *const ::core::ffi::c_char,
    ) -> Result<*const ::core::ffi::c_char, crate::build_result::BuildError> {
        use super::{FmtArg, TextInt, classify_textint, fatal_err, next_token, size_t, strlen};
        let p: *const ::core::ffi::c_char = next_token(number);
        let t = ::core::ffi::CStr::from_ptr(p).to_bytes();
        match classify_textint(t) {
            TextInt::Empty => Err(fatal_err(
                ctx,
                ctx.expanding_var_floc(),
                strlen(msg) as size_t,
                b"%s: empty value\0" as *const u8 as *const ::core::ffi::c_char,
                &[FmtArg::Str((msg) as *const ::core::ffi::c_char)],
            )),
            TextInt::NotNumeric => Err(fatal_err(
                ctx,
                ctx.expanding_var_floc(),
                (strlen(msg) as size_t).wrapping_add(strlen(number) as size_t),
                b"%s: '%s'\0" as *const u8 as *const ::core::ffi::c_char,
                &[
                    FmtArg::Str((msg) as *const ::core::ffi::c_char),
                    FmtArg::Str((number) as *const ::core::ffi::c_char),
                ],
            )),
            TextInt::Parsed {
                sign: s,
                num_start,
                num_end,
            } => {
                *sign = s;
                *numstart = p.add(num_start);
                Ok(p.add(num_end))
            }
        }
    }

    /// The pre-cleanup `func_intcmp`, preserved verbatim as a test oracle.
    unsafe fn func_intcmp_unsafe_oracle(
        ctx: &crate::execctx::ExecContext,
        mut o: *mut ::core::ffi::c_char,
        mut argv: *mut *mut ::core::ffi::c_char,
        mut _funcname: *const ::core::ffi::c_char,
    ) -> Result<*mut ::core::ffi::c_char, crate::build_result::BuildError> {
        use super::{ExpandedArg, compare_textint, ptrdiff_t, size_t, strlen};
        use crate::expand::variable_buffer_output;
        let mut lsign: i32 = 0;
        let mut rsign: i32 = 0;
        let mut lnum: *const ::core::ffi::c_char = ::core::ptr::null::<::core::ffi::c_char>();
        let mut rnum: *const ::core::ffi::c_char = ::core::ptr::null::<::core::ffi::c_char>();
        let lhs_str = ExpandedArg::new(
            ctx,
            *argv.offset(0_i32 as isize),
            ::core::ptr::null::<::core::ffi::c_char>(),
        )?;
        let rhs_str = ExpandedArg::new(
            ctx,
            *argv.offset(1_i32 as isize),
            ::core::ptr::null::<::core::ffi::c_char>(),
        )?;
        let llim: *const ::core::ffi::c_char = parse_textint_unsafe_oracle(
            ctx,
            lhs_str.as_ptr(),
            b"non-numeric first argument to 'intcmp' function\0"
                as *const u8 as *const ::core::ffi::c_char,
            &raw mut lsign,
            &raw mut lnum,
        )?;
        let rlim: *const ::core::ffi::c_char = parse_textint_unsafe_oracle(
            ctx,
            rhs_str.as_ptr(),
            b"non-numeric second argument to 'intcmp' function\0"
                as *const u8 as *const ::core::ffi::c_char,
            &raw mut rsign,
            &raw mut rnum,
        )?;
        let ldigits =
            ::core::slice::from_raw_parts(lnum as *const u8, llim.offset_from(lnum) as usize);
        let rdigits =
            ::core::slice::from_raw_parts(rnum as *const u8, rlim.offset_from(rnum) as usize);
        let llen: ptrdiff_t = ldigits.len() as ptrdiff_t;
        let cmp: i32 = compare_textint(lsign, ldigits, rsign, rdigits);
        argv = argv.offset(2_i32 as isize);
        if (*argv).is_null() && cmp == 0 {
            if lsign < 0 {
                o = variable_buffer_output(
                    ctx,
                    o,
                    b"-\0" as *const u8 as *const ::core::ffi::c_char,
                    1,
                );
            }
            o = variable_buffer_output(
                ctx,
                o,
                lnum.offset(-((lsign == 0) as i32 as isize)),
                (llen + (lsign == 0) as i32 as ptrdiff_t) as size_t,
            );
        }
        if !(*argv).is_null() && cmp >= 0 {
            argv = argv.offset(1_i32 as isize);
            if cmp > 0 && !(*argv).is_null() && !(*argv.offset(1_i32 as isize)).is_null() {
                argv = argv.offset(1_i32 as isize);
            }
        }
        if !(*argv).is_null() {
            let expansion =
                ExpandedArg::new(ctx, *argv, ::core::ptr::null::<::core::ffi::c_char>())?;
            o = variable_buffer_output(
                ctx,
                o,
                expansion.as_ptr(),
                strlen(expansion.as_ptr()) as size_t,
            );
        }
        Ok(o)
    }

    #[test]
    fn intcmp_matches_unsafe_oracle() {
        let cases: &[&[&str]] = &[
            &["7", "7"],
            &["2", "10"],
            &["10", "2"],
            &["-3", "-3"],
            &["-0", "+000"],
            &["0", "0"],
            &[" +4 ", "4"],
            &["-12", "-9"],
            &["0012", "12"],
            &[
                "123456789012345678901234567890",
                "123456789012345678901234567891",
            ],
            &["1", "2", "lt"],
            &["2", "2", "lt"],
            &["3", "2", "lt"],
            &["1", "2", "lt", "eq"],
            &["2", "2", "lt", "eq"],
            &["3", "2", "lt", "eq"],
            &["1", "2", "lt", "eq", "gt"],
            &["2", "2", "lt", "eq", "gt"],
            &["3", "2", "lt", "eq", "gt"],
            &["-5", "5", "", "eq", "gt"],
            &["x", "2"],
            &["1", "y"],
            &["", "2"],
            &["1", "  "],
            &["1 2", "1"],
        ];
        for args in cases {
            let new = unsafe { drive(func_intcmp, "intcmp", args) };
            let old = unsafe { drive(func_intcmp_unsafe_oracle, "intcmp", args) };
            match (new, old) {
                (Ok(n), Ok(o)) => assert_eq!(n, o, "intcmp output differs for {args:?}"),
                (Err(_), Err(_)) => {}
                (n, o) => panic!("intcmp result kind differs for {args:?}: {n:?} vs {o:?}"),
            }
        }
    }

    #[test]
    fn intcmp_branch_selects_result_argument() {
        use super::intcmp_branch;
        assert_eq!(intcmp_branch(-1, 0), None);
        assert_eq!(intcmp_branch(0, 0), None);
        assert_eq!(intcmp_branch(1, 0), None);
        assert_eq!(intcmp_branch(-1, 1), Some(0));
        assert_eq!(intcmp_branch(0, 1), None);
        assert_eq!(intcmp_branch(1, 1), None);
        assert_eq!(intcmp_branch(0, 2), Some(1));
        assert_eq!(intcmp_branch(1, 2), Some(1));
        assert_eq!(intcmp_branch(1, 3), Some(2));
    }

    #[test]
    fn word_rejects_a_zero_index() {
        // `$(word 0,…)` — "must be greater than 0". The non-numeric index goes
        // through `parse_numeric_err`, a separate diagnostic.
        assert!(unsafe { drive(func_word, "word", &["0", "a b c"]) }.is_err());
        assert!(unsafe { drive(func_word, "word", &["x", "a b c"]) }.is_err());
        let ok = unsafe { drive(func_word, "word", &["2", "a b c"]) }.expect("index 2 is valid");
        assert_eq!(ok, b"b");
    }

    #[test]
    fn wordlist_rejects_out_of_range_bounds() {
        // Both bounds have their own diagnostic: start < 1 and stop < 0.
        assert!(unsafe { drive(func_wordlist, "wordlist", &["0", "2", "a b c"]) }.is_err());
        assert!(unsafe { drive(func_wordlist, "wordlist", &["1", "-1", "a b c"]) }.is_err());
        let ok = unsafe { drive(func_wordlist, "wordlist", &["2", "3", "a b c"]) }
            .expect("2..3 is in range");
        assert_eq!(ok, b"b c");
    }

    #[test]
    fn dispatcher_rejects_too_few_arguments() {
        // `expand_builtin_function`'s arity check, which fires before the
        // handler runs at all. `$(word)` has `minimum_args == 2`.
        let entry = function_table_init
            .iter()
            .find(|e| unsafe { ::core::ffi::CStr::from_ptr(e.name) }.to_bytes() == b"word")
            .expect("`word` is in the builtin table");
        let _g = VARIABLE_BUFFER_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        initialize_stopchar_map();
        let ctx = crate::execctx::ExecContext::default();
        let arg = CString::new("1").unwrap();
        let mut argv: [*mut c_char; 2] = [arg.as_ptr() as *mut c_char, ::core::ptr::null_mut()];
        let o = initialize_variable_output(&ctx);
        let got = unsafe { expand_builtin_function(&ctx, o, 1, argv.as_mut_ptr(), entry) };
        assert!(
            got.is_err(),
            "one argument is below `word`'s minimum of two"
        );
    }

    #[test]
    fn dispatcher_runs_safe_handler_and_appends_output() {
        // The `safe_fn` arm: argv is marshalled into slices, the pure handler
        // runs, and its result lands in the variable buffer. An empty result
        // leaves the cursor where it was.
        let entry = function_table_init
            .iter()
            .find(|e| unsafe { ::core::ffi::CStr::from_ptr(e.name) }.to_bytes() == b"subst")
            .expect("`subst` is in the builtin table");
        let _g = VARIABLE_BUFFER_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        initialize_stopchar_map();
        let ctx = crate::execctx::ExecContext::default();
        let cargs: Vec<CString> = ["a", "b", "banana"]
            .iter()
            .map(|a| CString::new(*a).unwrap())
            .collect();
        let mut argv: Vec<*mut c_char> = cargs.iter().map(|c| c.as_ptr().cast_mut()).collect();
        argv.push(::core::ptr::null_mut());
        let start = initialize_variable_output(&ctx);
        let end = unsafe { expand_builtin_function(&ctx, start, 3, argv.as_mut_ptr(), entry) }
            .expect("subst with three arguments succeeds");
        let base = ctx.variable_buffer.ptr();
        let len = usize::try_from(unsafe { end.offset_from(base) }).unwrap();
        let out = unsafe { ::core::slice::from_raw_parts(base.cast::<u8>(), len) };
        assert_eq!(out, b"bbnbnb");

        // `$(subst a,b,)` produces nothing: the cursor must not move.
        let empty = CString::new("").unwrap();
        argv[2] = empty.as_ptr().cast_mut();
        let again = unsafe { expand_builtin_function(&ctx, end, 3, argv.as_mut_ptr(), entry) }
            .expect("subst on an empty text succeeds");
        assert_eq!(again, end);
    }
}

#[cfg(test)]
mod subst_family_tests {
    //! AGENTS.md rule #3: the pre-conversion `unsafe` bodies of `subst_expand`,
    //! `patsubst_expand_pat`, `patsubst_expand` and the `$(subst)`/`$(patsubst)`
    //! handlers are preserved verbatim below as `*_unsafe_oracle` and driven
    //! through the real variable-output buffer alongside the safe `subst_bytes`/
    //! `patsubst_bytes` conversions, asserting byte-identical output.
    use {
        super::*,
        crate::{
            entry::initialize_stopchar_map,
            expand::{VARIABLE_BUFFER_TEST_LOCK, initialize_variable_output},
            read::find_percent,
        },
        std::ffi::{CString, c_char},
    };

    /// # Safety
    ///
    /// C-style API operating on raw pointers inherited from the c2rust
    /// translation; all pointer arguments must be valid for the call.
    unsafe fn subst_expand_unsafe_oracle(
        ctx: &crate::execctx::ExecContext,
        mut o: *mut ::core::ffi::c_char,
        text: *const ::core::ffi::c_char,
        subst: *const ::core::ffi::c_char,
        replace: *const ::core::ffi::c_char,
        slen: size_t,
        rlen: size_t,
        by_word: i32,
    ) -> *mut ::core::ffi::c_char {
        // `text` is NUL-terminated; view it as a byte slice so the scan runs over
        // indices instead of walking raw pointers. `subst`/`replace` are emitted
        // straight to the output buffer, which is the genuine FFI boundary.
        let text_bytes = ::core::ffi::CStr::from_ptr(text).to_bytes();
        let subst_bytes = ::core::slice::from_raw_parts(subst as *const u8, slen);
        if slen == 0 && by_word == 0 {
            o = variable_buffer_output(ctx, o, text, text_bytes.len());
            if rlen > 0 {
                o = variable_buffer_output(ctx, o, replace, rlen);
            }
            return o;
        }
        // `ti` is the offset of the C cursor `t` within `text_bytes`.
        let mut ti: usize = 0;
        loop {
            // `p` is the offset of the next match (or token end, in word mode).
            let p: usize;
            if by_word != 0 && slen == 0 {
                // p = end_of_token(next_token(t)); recover its offset by address
                // difference (an accepted span computation, not pointer arithmetic).
                let t_ptr = text_bytes[ti..].as_ptr() as *const ::core::ffi::c_char;
                let nt = next_token(t_ptr);
                // `nt` points within `text_bytes`; recover its offset and scan only
                // the already-bounded remaining slice for the token end. Feeding the
                // bounded `text_bytes[nt_off..]` (which ends at the NUL) avoids a
                // fresh `strlen` over the whole suffix per token, keeping this
                // per-token loop O(n) overall instead of O(n^2).
                let nt_off = nt as usize - text_bytes.as_ptr() as usize;
                p = nt_off + end_of_token(&text_bytes[nt_off..]);
            } else {
                // p = strstr(t, subst)
                match text_bytes[ti..]
                    .windows(subst_bytes.len())
                    .position(|w| w == subst_bytes)
                {
                    Some(rel) => p = ti + rel,
                    None => {
                        o = variable_buffer_output(
                            ctx,
                            o,
                            text_bytes[ti..].as_ptr() as *const ::core::ffi::c_char,
                            text_bytes.len() - ti,
                        );
                        return o;
                    }
                }
            }
            if p > ti {
                o = variable_buffer_output(
                    ctx,
                    o,
                    text_bytes[ti..].as_ptr() as *const ::core::ffi::c_char,
                    p - ti,
                );
            }
            // Whole-word boundary test (word mode only): keep the original `subst`
            // when the match is not a standalone word — preceded by a non-blank
            // (and not at the start), or followed by a non-blank, non-terminator.
            let prev_breaks = p > 0 && !stop_set(text_bytes[p - 1], MAP_BLANK | MAP_NEWLINE);
            let after = text_bytes.get(p + slen).copied().unwrap_or(0);
            let after_breaks = !stop_set(after, MAP_BLANK | MAP_NEWLINE | MAP_NUL);
            if by_word != 0 && (prev_breaks || after_breaks) {
                o = variable_buffer_output(ctx, o, subst, slen);
            } else if rlen > 0 {
                o = variable_buffer_output(ctx, o, replace, rlen);
            }
            // Advance past the match; stop when the cursor reaches the NUL.
            ti = p + slen;
            if ti >= text_bytes.len() {
                break;
            }
        }
        o
    }
    /// # Safety
    ///
    /// C-style API operating on raw pointers inherited from the c2rust
    /// translation; all pointer arguments must be valid for the call.
    unsafe fn patsubst_expand_pat_unsafe_oracle(
        ctx: &crate::execctx::ExecContext,
        mut o: *mut ::core::ffi::c_char,
        mut text: *const ::core::ffi::c_char,
        pattern: *const ::core::ffi::c_char,
        replace: *const ::core::ffi::c_char,
        pattern_percent: *const ::core::ffi::c_char,
        replace_percent: *const ::core::ffi::c_char,
    ) -> *mut ::core::ffi::c_char {
        let mut len: size_t = 0;
        let mut doneany: i32 = 0;
        // Replacement halves around the '%'. `replace`/`replace_percent` are emitted
        // straight to the output buffer; only their split lengths are needed here.
        // The '%' offset is an address difference, not pointer arithmetic.
        let replace_prepercent_len: usize;
        let replace_postpercent_len: usize;
        if !replace_percent.is_null() {
            replace_prepercent_len = (replace_percent as usize - replace as usize) - 1;
            replace_postpercent_len = strlen(replace_percent) as usize;
        } else {
            replace_prepercent_len = strlen(replace) as usize;
            replace_postpercent_len = 0;
        }
        if pattern_percent.is_null() {
            return subst_expand_unsafe_oracle(
                ctx,
                o,
                text,
                pattern,
                replace,
                strlen(pattern) as size_t,
                strlen(replace) as size_t,
                1,
            );
        }
        // Split the pattern into its prefix and suffix around the '%' and match
        // each token against them by slice comparison instead of walking pointers.
        let pat = ::core::ffi::CStr::from_ptr(pattern).to_bytes();
        let prepercent_len = (pattern_percent as usize - pattern as usize) - 1;
        let pat_prefix = &pat[..prepercent_len];
        let pat_suffix = &pat[prepercent_len + 1..];
        let postpercent_len = pat_suffix.len();
        loop {
            let t = find_next_token(&raw mut text, &raw mut len);
            if t.is_null() {
                break;
            }
            let tok = ::core::slice::from_raw_parts(t as *const u8, len as usize);
            // A token matches `prefix % suffix` when it is long enough and both
            // ends line up; `&&` short-circuits so the slices stay in bounds.
            let matched = tok.len() >= prepercent_len + postpercent_len
                && tok[..prepercent_len] == *pat_prefix
                && tok[tok.len() - postpercent_len..] == *pat_suffix;
            if matched {
                o = variable_buffer_output(ctx, o, replace, replace_prepercent_len);
                if !replace_percent.is_null() {
                    // The stem is what '%' captured: the token minus prefix/suffix.
                    let stem = &tok[prepercent_len..tok.len() - postpercent_len];
                    o = variable_buffer_output(
                        ctx,
                        o,
                        stem.as_ptr() as *const ::core::ffi::c_char,
                        stem.len(),
                    );
                    o = variable_buffer_output(ctx, o, replace_percent, replace_postpercent_len);
                }
            } else {
                o = variable_buffer_output(ctx, o, t, len);
            }
            if !matched
                || replace_prepercent_len > 0
                || !replace_percent.is_null() && len.wrapping_add(replace_postpercent_len) > 0
            {
                o = variable_buffer_output(
                    ctx,
                    o,
                    b" \0" as *const u8 as *const ::core::ffi::c_char,
                    1,
                );
                doneany = 1;
            }
        }
        if doneany != 0 {
            o = o.offset(-1_i32 as isize);
        }
        o
    }
    /// # Safety
    ///
    /// C-style API operating on raw pointers inherited from the c2rust
    /// translation; all pointer arguments must be valid for the call.
    unsafe fn patsubst_expand_unsafe_oracle(
        ctx: &crate::execctx::ExecContext,
        o: *mut ::core::ffi::c_char,
        text: *const ::core::ffi::c_char,
        pattern: *mut ::core::ffi::c_char,
        replace: *mut ::core::ffi::c_char,
    ) -> *mut ::core::ffi::c_char {
        let mut pattern_percent: *const ::core::ffi::c_char = find_percent(pattern);
        let mut replace_percent: *const ::core::ffi::c_char = find_percent(replace);
        if !replace_percent.is_null() {
            replace_percent = replace_percent.offset(1_i32 as isize);
        }
        if !pattern_percent.is_null() {
            pattern_percent = pattern_percent.offset(1_i32 as isize);
        }
        patsubst_expand_pat_unsafe_oracle(
            ctx,
            o,
            text,
            pattern,
            replace,
            pattern_percent,
            replace_percent,
        )
    }
    unsafe fn func_patsubst_unsafe_oracle(
        ctx: &crate::execctx::ExecContext,
        mut o: *mut ::core::ffi::c_char,
        argv: *mut *mut ::core::ffi::c_char,
        mut _funcname: *const ::core::ffi::c_char,
    ) -> Result<*mut ::core::ffi::c_char, crate::build_result::BuildError> {
        o = patsubst_expand_unsafe_oracle(
            ctx,
            o,
            *argv.offset(2_i32 as isize),
            *argv.offset(0_i32 as isize),
            *argv.offset(1_i32 as isize),
        );
        Ok(o)
    }
    unsafe fn func_subst_unsafe_oracle(
        ctx: &crate::execctx::ExecContext,
        mut o: *mut ::core::ffi::c_char,
        argv: *mut *mut ::core::ffi::c_char,
        mut _funcname: *const ::core::ffi::c_char,
    ) -> Result<*mut ::core::ffi::c_char, crate::build_result::BuildError> {
        o = subst_expand_unsafe_oracle(
            ctx,
            o,
            *argv.offset(2_i32 as isize),
            *argv.offset(0_i32 as isize),
            *argv.offset(1_i32 as isize),
            strlen(*argv.offset(0_i32 as isize)) as size_t,
            strlen(*argv.offset(1_i32 as isize)) as size_t,
            0,
        );
        Ok(o)
    }

    /// Run the oracle handler on fresh C copies of `args`, returning the bytes
    /// it wrote into a freshly initialized variable buffer.
    unsafe fn emit_oracle(
        handler: unsafe fn(
            &crate::execctx::ExecContext,
            *mut c_char,
            *mut *mut c_char,
            *const c_char,
        ) -> Result<*mut c_char, crate::build_result::BuildError>,
        args: [&[u8]; 3],
    ) -> Vec<u8> {
        let _g = VARIABLE_BUFFER_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        initialize_stopchar_map();
        let c: Vec<CString> = args.iter().map(|a| CString::new(*a).unwrap()).collect();
        let mut argv: [*mut c_char; 4] = [
            c[0].as_ptr() as *mut c_char,
            c[1].as_ptr() as *mut c_char,
            c[2].as_ptr() as *mut c_char,
            ::core::ptr::null_mut(),
        ];
        let name = CString::new("f").unwrap();
        let ctx = crate::execctx::ExecContext::default();
        let start = initialize_variable_output(&ctx);
        let end = handler(&ctx, start, argv.as_mut_ptr(), name.as_ptr()).unwrap();
        written(&ctx, end)
    }

    /// The bytes between the buffer base and the output cursor `end`
    /// (`variable_buffer_output` may move the buffer, so measure from its base).
    unsafe fn written(ctx: &crate::execctx::ExecContext, end: *mut c_char) -> Vec<u8> {
        let base = ctx.variable_buffer.ptr();
        assert!(!base.is_null());
        let len = end.offset_from(base);
        assert!(len >= 0, "output cursor moved before the buffer start");
        ::core::slice::from_raw_parts(base as *const u8, len as usize).to_vec()
    }

    const TEXTS: &[&[u8]] = &[
        b"",
        b"a",
        b"a b c",
        b"  foo.c  bar.o\tbaz ",
        b"foo foobar foo",
        b"a.b.c",
        b"%",
        b"x%y",
        b"a\\%b",
        b"foo.c\nbar.c ",
    ];
    const PATTERNS: &[&[u8]] = &[
        b"", b"a", b"foo", b".", b"%.c", b"%", b"a%", b"%b", b"a%c", b"a\\%b", b"a\\\\%b", b"%%",
        b"foo%bar",
    ];
    const REPLACES: &[&[u8]] = &[
        b"", b"X", b"%.o", b"%", b"pre%", b"%post", b"a%b%c", b"\\%", b"-",
    ];

    #[test]
    fn func_subst_matches_unsafe_oracle() {
        for &text in TEXTS {
            for &from in PATTERNS {
                for &to in REPLACES {
                    let want = unsafe { emit_oracle(func_subst_unsafe_oracle, [from, to, text]) };
                    assert_eq!(
                        func_subst(b"subst", &[from, to, text]),
                        want,
                        "subst diverged for from={from:?} to={to:?} text={text:?}"
                    );
                }
            }
        }
        assert_eq!(
            func_subst(b"subst", &[b"ee", b"EE", b"feet on the street"]),
            b"fEEt on the strEEt"
        );
    }

    #[test]
    fn func_patsubst_matches_unsafe_oracle() {
        for &text in TEXTS {
            for &pat in PATTERNS {
                for &rep in REPLACES {
                    let want =
                        unsafe { emit_oracle(func_patsubst_unsafe_oracle, [pat, rep, text]) };
                    assert_eq!(
                        func_patsubst(b"patsubst", &[pat, rep, text]),
                        want,
                        "patsubst diverged for pat={pat:?} rep={rep:?} text={text:?}"
                    );
                }
            }
        }
        assert_eq!(
            func_patsubst(b"patsubst", &[b"%.c", b"%.o", b"x.c y.c z.h"]),
            b"x.o y.o z.h"
        );
    }

    /// The pointer-API wrappers other modules call (`subst_expand`,
    /// `patsubst_expand_pat`) agree with the verbatim originals.
    #[test]
    fn pointer_wrappers_match_unsafe_oracle() {
        for &text in TEXTS {
            for &pat in PATTERNS {
                for &rep in REPLACES {
                    unsafe {
                        let run = |oracle: bool| {
                            let _g = VARIABLE_BUFFER_TEST_LOCK
                                .lock()
                                .unwrap_or_else(|e| e.into_inner());
                            initialize_stopchar_map();
                            let t = CString::new(text).unwrap();
                            let p = CString::new(pat).unwrap();
                            let r = CString::new(rep).unwrap();
                            let pp = find_percent(p.as_ptr() as *mut c_char);
                            let rp = find_percent(r.as_ptr() as *mut c_char);
                            let (pp, rp) = (
                                if pp.is_null() { pp } else { pp.add(1) },
                                if rp.is_null() { rp } else { rp.add(1) },
                            );
                            let ctx = crate::execctx::ExecContext::default();
                            let start = initialize_variable_output(&ctx);
                            let end = if oracle {
                                patsubst_expand_pat_unsafe_oracle(
                                    &ctx,
                                    start,
                                    t.as_ptr(),
                                    p.as_ptr(),
                                    r.as_ptr(),
                                    pp,
                                    rp,
                                )
                            } else {
                                patsubst_expand_pat(
                                    &ctx,
                                    start,
                                    t.as_ptr(),
                                    p.as_ptr(),
                                    r.as_ptr(),
                                    pp,
                                    rp,
                                )
                            };
                            written(&ctx, end)
                        };
                        assert_eq!(
                            run(false),
                            run(true),
                            "patsubst_expand_pat diverged for pat={pat:?} rep={rep:?} text={text:?}"
                        );
                    }
                }
            }
        }
    }
}
