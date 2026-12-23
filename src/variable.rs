pub use crate::ffi_types::{size_t, uintmax_t};
use {
    crate::{
        file::{Commands, Dep, FileId, TargetVariable, VarExport, VarFlavor, VarOrigin, file},
        misc::{next_token, xcalloc, xmalloc, xrealloc, xstrdup, xstrndup},
    },
    libc::{free, sprintf, strchr, strcmp, strcpy, strstr},
};
extern "C" {
    fn memcpy(
        __dest: *mut ::core::ffi::c_void,
        __src: *const ::core::ffi::c_void,
        __n: size_t,
    ) -> *mut ::core::ffi::c_void;
    #[cfg(test)]
    fn memcmp(
        __s1: *const ::core::ffi::c_void,
        __s2: *const ::core::ffi::c_void,
        __n: size_t,
    ) -> i32;
    #[cfg(test)]
    fn strncmp(
        __s1: *const ::core::ffi::c_char,
        __s2: *const ::core::ffi::c_char,
        __n: size_t,
    ) -> i32;
    fn mempcpy(
        __dest: *mut ::core::ffi::c_void,
        __src: *const ::core::ffi::c_void,
        __n: size_t,
    ) -> *mut ::core::ffi::c_void;
    fn strlen(__s: *const ::core::ffi::c_char) -> size_t;
}
use crate::warning::{self, Action, Type};
pub type variable_set_list = VariableSetList;
pub type variable_set = VariableSet;
pub type HashTable = crate::hash::HashTable;
pub type hash_cmp_func_t = crate::hash::hash_cmp_func_t;
pub type hash_func_t = crate::hash::hash_func_t;

/// A scoped set of variables: a `HashTable` of `variable` records. Legacy
/// c2rust `#[repr(C)]` container; `file.rs` re-exports it for compatibility.
#[derive(Copy, Clone)]
#[repr(C)]
pub struct VariableSet {
    pub table: HashTable,
}

/// A stack of [`VariableSet`] scopes, innermost first, linked by `next`. Legacy
/// c2rust `#[repr(C)]` container; `file.rs` re-exports it for compatibility.
#[derive(Copy, Clone)]
#[repr(C)]
pub struct VariableSetList {
    pub next: *mut VariableSetList,
    pub set: *mut VariableSet,
    pub next_is_parent: i32,
}

pub type dep = Dep;
pub type commands = Commands;
use crate::{
    entry::stopchar_map,
    execctx::ExecContext,
    expand::{
        allocated_expand_string_for_file, allocated_expand_variable, initialize_variable_output,
        recursively_expand_for_file, swap_variable_buffer,
    },
    floc::Floc,
    function::func_shell_base,
    hash::{
        hash_delete_at, hash_deleted_item, hash_find_item, hash_find_slot, hash_free, hash_init,
        hash_insert_at, hash_map, hash_map_arg, hash_print_stats, is_real_item, jhash,
    },
    job::default_shell,
    misc::{concat, cstr_bytes_or_empty},
    output::{fatal_err, msg},
    posixos::jobserver_get_invalid_auth,
};

pub const o_invalid: variable_origin = 7;
pub const o_automatic: variable_origin = 6;
pub const o_override: variable_origin = 5;
pub const o_command: variable_origin = 4;
pub const o_env_override: variable_origin = 3;
pub const o_file: variable_origin = 2;
pub const o_env: variable_origin = 1;
pub const o_default: variable_origin = 0;
#[derive(Copy, Clone)]
#[repr(C)]
pub struct variable {
    pub name: *mut ::core::ffi::c_char,
    pub value: *mut ::core::ffi::c_char,
    pub fileinfo: Floc,
    pub length: ::core::ffi::c_uint,
    pub(crate) recursive: ::core::ffi::c_uint,
    pub(crate) append: ::core::ffi::c_uint,
    pub(crate) conditional: ::core::ffi::c_uint,
    pub(crate) per_target: ::core::ffi::c_uint,
    pub(crate) special: ::core::ffi::c_uint,
    pub(crate) exportable: ::core::ffi::c_uint,
    pub(crate) expanding: ::core::ffi::c_uint,
    pub(crate) private_var: ::core::ffi::c_uint,
    pub(crate) exp_count: ::core::ffi::c_uint,
    pub(crate) flavor: variable_flavor,
    pub(crate) origin: variable_origin,
    pub(crate) export: variable_export,
}

impl variable {
    pub fn recursive(&self) -> ::core::ffi::c_uint {
        self.recursive
    }
    pub fn set_recursive(&mut self, val: ::core::ffi::c_uint) {
        self.recursive = val;
    }
    pub fn append(&self) -> ::core::ffi::c_uint {
        self.append
    }
    pub fn set_append(&mut self, val: ::core::ffi::c_uint) {
        self.append = val;
    }
    pub fn conditional(&self) -> ::core::ffi::c_uint {
        self.conditional
    }
    pub fn set_conditional(&mut self, val: ::core::ffi::c_uint) {
        self.conditional = val;
    }
    pub fn per_target(&self) -> ::core::ffi::c_uint {
        self.per_target
    }
    pub fn set_per_target(&mut self, val: ::core::ffi::c_uint) {
        self.per_target = val;
    }
    pub fn special(&self) -> ::core::ffi::c_uint {
        self.special
    }
    pub fn set_special(&mut self, val: ::core::ffi::c_uint) {
        self.special = val;
    }
    pub fn exportable(&self) -> ::core::ffi::c_uint {
        self.exportable
    }
    pub fn set_exportable(&mut self, val: ::core::ffi::c_uint) {
        self.exportable = val;
    }
    pub fn expanding(&self) -> ::core::ffi::c_uint {
        self.expanding
    }
    pub fn set_expanding(&mut self, val: ::core::ffi::c_uint) {
        self.expanding = val;
    }
    pub fn private_var(&self) -> ::core::ffi::c_uint {
        self.private_var
    }
    pub fn set_private_var(&mut self, val: ::core::ffi::c_uint) {
        self.private_var = val;
    }
    pub fn exp_count(&self) -> ::core::ffi::c_uint {
        self.exp_count
    }
    pub fn set_exp_count(&mut self, val: ::core::ffi::c_uint) {
        self.exp_count = val;
    }
    pub fn flavor(&self) -> variable_flavor {
        self.flavor
    }
    pub fn set_flavor(&mut self, val: variable_flavor) {
        self.flavor = val;
    }
    pub fn origin(&self) -> variable_origin {
        self.origin
    }
    pub fn set_origin(&mut self, val: variable_origin) {
        self.origin = val;
    }
    pub fn export(&self) -> variable_export {
        self.export
    }
    pub fn set_export(&mut self, val: variable_export) {
        self.export = val;
    }
}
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
#[derive(Copy, Clone)]
#[repr(C)]
pub struct PatternVar {
    pub next: *mut PatternVar,
    pub suffix: *const ::core::ffi::c_char,
    pub target: *const ::core::ffi::c_char,
    pub len: size_t,
    pub variable: variable,
}
pub type hash_map_arg_func_t = crate::hash::hash_map_arg_func_t;
pub type hash_map_func_t = crate::hash::hash_map_func_t;
pub type variable_scope = ::core::ffi::c_uint;
pub const s_pattern: variable_scope = 2;
pub const s_target: variable_scope = 1;
pub const s_global: variable_scope = 0;
#[derive(Copy, Clone)]
#[repr(C)]
pub struct DefinedVars {
    pub name: *const ::core::ffi::c_char,
    pub len: size_t,
}
pub const NULL: *mut ::core::ffi::c_void = ::core::ptr::null_mut::<::core::ffi::c_void>();
pub const NILF: *mut Floc = ::core::ptr::null_mut::<Floc>();
pub const MAKELEVEL_NAME: [::core::ffi::c_char; 10] =
    unsafe { ::core::mem::transmute::<[u8; 10], [::core::ffi::c_char; 10]>(*b"MAKELEVEL\0") };
pub const RECIPEPREFIX_DEFAULT: i32 = '\t' as i32;
/// Current environment-variable expansion recursion depth.
pub fn env_recursion(ctx: &ExecContext) -> u64 {
    ctx.env_recursion
        .0
        .load(::std::sync::atomic::Ordering::Relaxed)
}

/// Reads the change counter masked to the C `unsigned long` width. The original
/// counter is a `c_ulong`, which is 32-bit on some targets (Windows, 32-bit
/// Unix); masking keeps the wraparound point — and therefore the `.VARIABLES`
/// invalidation behavior — identical to the C oracle on every target. The mask
/// is `u64::MAX` (a no-op) where `c_ulong` is already 64-bit.
fn variable_changenum(ctx: &ExecContext) -> u64 {
    // No-op (`u64::MAX`) on 64-bit `c_ulong`; the low 32 bits where `c_ulong`
    // is 32-bit. Computed via a shift to avoid a cast that clippy flags as
    // redundant on 64-bit targets.
    let mask = u64::MAX >> (u64::BITS - ::core::ffi::c_ulong::BITS);
    ctx.variable_changenum
        .0
        .load(::std::sync::atomic::Ordering::Relaxed)
        & mask
}

/// Map a c2rust `variable_flavor` discriminant to the idiomatic [`VarFlavor`].
fn flavor_from_c(f: variable_flavor) -> VarFlavor {
    match f as i32 {
        x if x == f_simple as i32 => VarFlavor::Simple,
        x if x == f_recursive as i32 => VarFlavor::Recursive,
        x if x == f_expand as i32 => VarFlavor::Expand,
        x if x == f_append as i32 => VarFlavor::Append,
        x if x == f_shell as i32 => VarFlavor::Shell,
        x if x == f_append_value as i32 => VarFlavor::AppendValue,
        _ => VarFlavor::Bogus,
    }
}

/// Map a c2rust `variable_origin` discriminant to the idiomatic [`VarOrigin`].
fn origin_from_c(o: variable_origin) -> VarOrigin {
    match o as i32 {
        x if x == o_env as i32 => VarOrigin::Environment,
        x if x == o_file as i32 => VarOrigin::File,
        x if x == o_env_override as i32 => VarOrigin::EnvOverride,
        x if x == o_command as i32 => VarOrigin::Command,
        x if x == o_override as i32 => VarOrigin::Override,
        x if x == o_automatic as i32 => VarOrigin::Automatic,
        x if x == o_invalid as i32 => VarOrigin::Invalid,
        _ => VarOrigin::Default,
    }
}

/// Map a c2rust `variable_export` discriminant to the idiomatic [`VarExport`].
fn export_from_c(e: variable_export) -> VarExport {
    match e as i32 {
        x if x == v_export as i32 => VarExport::Export,
        x if x == v_noexport as i32 => VarExport::NoExport,
        x if x == v_ifset as i32 => VarExport::IfSet,
        _ => VarExport::Default,
    }
}

/// Read the NUL-terminated bytes of a c2rust C string into an owned `Vec<u8>`
/// (without the trailing NUL). A null pointer yields an empty vector.
///
/// # Safety
/// `p` must be null or a valid NUL-terminated C string for the call.
unsafe fn c_str_to_vec(p: *const ::core::ffi::c_char) -> Vec<u8> {
    if p.is_null() {
        return Vec::new();
    }
    let len = strlen(p);
    ::core::slice::from_raw_parts(p as *const u8, len).to_vec()
}

/// Build an idiomatic [`TargetVariable`] from a c2rust `variable` record (the
/// representation held in a `PatternVar`). This is the bridge used when the
/// per-target/pattern variable store moves onto [`FileNode`]'s `Vec`s.
///
/// Takes `&variable` rather than `*const variable` (AGENTS.md §246): the body
/// only ever wanted a reference — it opened by binding one and asserting the
/// pointer was non-null — so the null case belongs to the caller, which
/// already knows whether it holds a live record.
///
/// # Safety
/// `vr`'s `name`/`value` must be valid NUL-terminated C strings (or null,
/// which reads as absent) for the length of the call.
unsafe fn target_variable_from_c(vr: &variable) -> TargetVariable {
    let defined_in = vr.fileinfo.filenm.map(|name| name.to_bytes().to_vec());
    TargetVariable {
        name: c_str_to_vec(vr.name),
        value: c_str_to_vec(vr.value),
        defined_in,
        defined_lineno: vr.fileinfo.lineno.wrapping_add(vr.fileinfo.offset),
        flavor: flavor_from_c(vr.flavor()),
        origin: origin_from_c(vr.origin()),
        export: export_from_c(vr.export()),
        recursive: vr.recursive() != 0,
        append: vr.append() != 0,
        conditional: vr.conditional() != 0,
        per_target: vr.per_target() != 0,
        special: vr.special() != 0,
        exportable: vr.exportable() != 0,
        private_var: vr.private_var() != 0,
    }
}

/// Materialize a transient c2rust `variable` from a [`TargetVariable`] so the
/// existing pointer-based printers (`print_variable`) can render it. The
/// returned `variable` borrows the NUL-terminated buffers handed back in the
/// tuple's second/third slots; keep those alive for the call. Its source file
/// name is the interned copy of `defined_in`, so it needs no buffer of its own.
///
/// Returns `(variable, name_buf, value_buf)`. The bitfields are set
/// through the c2rust setters so the rendered output matches the legacy path.
fn c_variable_from_target(ctx: &ExecContext, tv: &TargetVariable) -> (variable, Vec<u8>, Vec<u8>) {
    let mut name_buf = tv.name.clone();
    name_buf.push(0);
    let mut value_buf = tv.value.clone();
    value_buf.push(0);
    let mut v: variable = variable {
        name: name_buf.as_ptr() as *mut ::core::ffi::c_char,
        value: value_buf.as_ptr() as *mut ::core::ffi::c_char,
        fileinfo: Floc {
            filenm: tv
                .defined_in
                .as_ref()
                .map(|f| crate::strcache::strcache_intern(ctx, f)),
            lineno: tv.defined_lineno,
            offset: 0,
        },
        length: tv.name.len() as ::core::ffi::c_uint,
        recursive: 0,
        append: 0,
        conditional: 0,
        per_target: 0,
        special: 0,
        exportable: 0,
        expanding: 0,
        private_var: 0,
        exp_count: 0,
        flavor: 0,
        origin: 0,
        export: 0,
    };
    v.set_flavor(tv.flavor as i32 as variable_flavor);
    v.set_origin(tv.origin as i32 as variable_origin);
    v.set_export(tv.export as i32 as variable_export);
    v.set_recursive(tv.recursive as ::core::ffi::c_uint);
    v.set_append(tv.append as ::core::ffi::c_uint);
    v.set_conditional(tv.conditional as ::core::ffi::c_uint);
    v.set_per_target(tv.per_target as ::core::ffi::c_uint);
    v.set_special(tv.special as ::core::ffi::c_uint);
    v.set_exportable(tv.exportable as ::core::ffi::c_uint);
    v.set_private_var(tv.private_var as ::core::ffi::c_uint);
    (v, name_buf, value_buf)
}

/// Define (or replace) a per-target variable directly on a [`FileNode`]'s
/// `variables` vec — the idiomatic stand-in for `define_variable_in_set` into a
/// file's own `variable_set`. Used for the automatic variables (`$@`, `$<`, …)
/// that `set_file_variables` attaches to a target. An existing entry of the same
/// name is overwritten in place (matching the hash-table upsert); otherwise the
/// new definition is appended. No raw pointers, no `c_char`.
pub fn define_target_variable(
    ctx: &crate::execctx::ExecContext,
    file: FileId,
    name: &[u8],
    value: &[u8],
    origin: VarOrigin,
) {
    let Some(node) = ctx.filenodes.get(file) else {
        return;
    };
    let mut guard = node.lock().expect("file node poisoned");
    let tv = TargetVariable {
        name: name.to_vec(),
        value: value.to_vec(),
        defined_in: None,
        defined_lineno: 0,
        // Automatic variables are *simply* expanded: GNU make's
        // `set_file_variables` defines each one through `DEFINE_VARIABLE`,
        // which passes `recursive = 0`. Defining them recursively made
        // `$(flavor $@)` report "recursive" where the C oracle reports
        // "simple", and would re-expand a `$` that appeared in a file name
        // (#459).
        flavor: VarFlavor::Simple,
        origin,
        export: VarExport::Default,
        recursive: false,
        append: false,
        conditional: false,
        per_target: true,
        special: false,
        exportable: false,
        private_var: false,
    };
    if let Some(slot) = guard.variables.iter_mut().find(|v| v.name == name) {
        *slot = tv;
    } else {
        guard.variables.push(tv);
    }
}

/// Allocates a zeroed pattern variable for `target` (whose `%` is at
/// `suffix`) and links it into `ctx.pattern_vars`, which is kept sorted by
/// target length. A new entry goes after every existing entry of the same or
/// shorter length; `ctx.last_pattern_vars` remembers the most recent entry per
/// length (below 256) so repeated lengths skip the scan.
///
/// # Safety
///
/// `target` must be a NUL-terminated string and `suffix` must point into it;
/// both must outlive the returned entry, which stores them. Every node already
/// reachable from `ctx.pattern_vars` / `ctx.last_pattern_vars` must be a live
/// `PatternVar` allocated by this function.
pub unsafe fn create_pattern_var(
    ctx: &ExecContext,
    target: *const ::core::ffi::c_char,
    suffix: *const ::core::ffi::c_char,
) -> *mut PatternVar {
    let len: size_t = strlen(target);
    let p = xcalloc(::core::mem::size_of::<PatternVar>()).cast::<PatternVar>();
    let cache = ::core::cell::Cell::as_slice_of_cells(&ctx.last_pattern_vars.0);
    let slot = cache.get(len);
    // Splice point: `prev` (null means the list head) and the node after it.
    // A cached entry of this length is only ever set once the list is
    // non-empty, so a hit always has a live `next` link to splice into.
    let (prev, next) = match slot.map(::core::cell::Cell::get).filter(|c| !c.is_null()) {
        Some(last) => (last, (*last).next),
        None => {
            let mut prev = ::core::ptr::null_mut::<PatternVar>();
            let mut next = ctx.pattern_vars.0.get();
            while let Some(node) = next.as_ref().filter(|n| n.len <= len) {
                prev = next;
                next = node.next;
            }
            (prev, next)
        }
    };
    match prev.as_mut() {
        Some(prev) => prev.next = p,
        None => ctx.pattern_vars.0.set(p),
    }
    let pv = &mut *p;
    pv.next = next;
    pv.target = target;
    pv.len = len;
    pv.suffix = suffix.wrapping_add(1);
    if let Some(slot) = slot {
        slot.set(p);
    }
    p
}
/// Does the `%` pattern `pattern` (with its `%` at byte `percent`) match
/// `target`?
///
/// A match needs the target to be at least as long as the pattern (so the stem
/// is non-empty), to start with the text before the `%`, and to end with the
/// text after it.
fn pattern_var_matches(pattern: &[u8], percent: usize, target: &[u8]) -> bool {
    let (prefix, suffix) = (&pattern[..percent], &pattern[percent + 1..]);
    pattern.len() <= target.len() && target.starts_with(prefix) && target.ends_with(suffix)
}

/// Find the next pattern-specific variable whose pattern matches `target`,
/// searching after `start`, or from the head of `ctx.pattern_vars` when
/// `start` is null. Returns null when nothing further matches.
///
/// # Safety
///
/// `start` must be null or a live node of `ctx.pattern_vars`, and every node in
/// that list must have `target` pointing at a NUL-terminated pattern with
/// `suffix` pointing just past its `%` (as `create_pattern_var` builds them).
unsafe fn lookup_pattern_var(
    ctx: &ExecContext,
    start: *mut PatternVar,
    target: &[u8],
) -> *mut PatternVar {
    let mut p = match start.as_ref() {
        Some(prev) => prev.next,
        None => ctx.pattern_vars.0.get(),
    };
    while let Some(pv) = p.as_ref() {
        let pattern = ::core::ffi::CStr::from_ptr(pv.target).to_bytes();
        let percent = pv
            .suffix
            .addr()
            .wrapping_sub(pv.target.addr())
            .wrapping_sub(1);
        if pattern_var_matches(pattern, percent, target) {
            break;
        }
        p = pv.next;
    }
    p
}
/// # Safety
///
/// C-style API operating on raw pointers inherited from the c2rust
/// translation; all pointer arguments must be valid for the call.
pub unsafe fn variable_hash_1(keyv: *const ::core::ffi::c_void) -> u64 {
    let key: *const variable = keyv as *const variable;
    let mut _result_: u64 = 0;
    let _key_: *const ::core::ffi::c_uchar = (*key).name as *const ::core::ffi::c_uchar;
    _result_ = _result_.wrapping_add(jhash(
        ::core::slice::from_raw_parts(_key_, (*key).length as usize),
    ) as u64);
    _result_
}
/// Secondary hash for [`variable`] keys; always zero, kept for the callback
/// ABI. The raw key pointer is accepted to match the signature but never
/// inspected.
pub fn variable_hash_2(keyv: *const ::core::ffi::c_void) -> u64 {
    let mut _key: *const variable = keyv as *const variable;
    let mut _result_: u64 = 0;
    _result_
}
/// Order two variable names the way the variable hash table expects: shorter
/// names sort first, and names of equal length sort by their raw bytes.
///
/// This is the safe, pointer-free core of [`variable_hash_cmp`]. The C original
/// compared `length` first and only fell back to a `memcmp` of `length` bytes
/// when the lengths matched; that is exactly `len`-then-bytes ordering, since a
/// `memcmp` over equal-length buffers ranks them by their first differing byte.
fn variable_cmp(x_name: &[u8], y_name: &[u8]) -> ::core::cmp::Ordering {
    x_name
        .len()
        .cmp(&y_name.len())
        .then_with(|| x_name.cmp(y_name))
}

unsafe fn variable_hash_cmp(xv: *const ::core::ffi::c_void, yv: *const ::core::ffi::c_void) -> i32 {
    let x: &variable = &*(xv as *const variable);
    let y: &variable = &*(yv as *const variable);
    let x_name = ::core::slice::from_raw_parts(x.name as *const u8, x.length as usize);
    let y_name = ::core::slice::from_raw_parts(y.name as *const u8, y.length as usize);
    // `Ordering` is `#[repr(i8)]` with `Less = -1`, `Equal = 0`, `Greater = 1`,
    // so the cast reproduces the C callback's tri-state result without a branch.
    variable_cmp(x_name, y_name) as i32
}
pub const VARIABLE_BUCKETS: i32 = 523;
pub const PERFILE_VARIABLE_BUCKETS: i32 = 23;
pub const SMALL_SCOPE_VARIABLE_BUCKETS: i32 = 13;
// The former `static mut global_variable_set`/`global_setlist`/
// `current_variable_set_list` trio now lives on `ExecContext` as
// `ctx.variable_globals` (see `execctx::VariableGlobals`); every use below
// takes the address off that owned field instead of a process-wide static.
/// Character-class bits in `stopchar_map` (see `makeint.h`).
const MAP_BLANK: i32 = 0x2;
const MAP_NEWLINE: i32 = 0x4;

/// `STOP_SET (c, mask)` from `makeint.h`: is `c` in any of the character
/// classes selected by `mask`?
fn stop_set(c: u8, mask: i32) -> bool {
    stopchar_map()[c as usize] as i32 & mask != 0
}

/// Emit the "invalid/undefined variable" diagnostic shared by the three
/// `check_*`/`warn_undefined` warnings. Fully safe: the message is built with
/// `format!` and routed through the safe [`msg`] wrappers (no `format`/
/// `xstrdup`/`free`/`fatal`/`error` FFI). When the warning action is `Error`
/// it fatals (which never returns); otherwise it emits a `warning:` line.
///
/// `kind` is the leading text (e.g. "invalid variable name") and `name` is the
/// offending name bytes — together they reproduce the C `"... '%.*s'"` text.
fn emit_var_name_warning(
    ctx: &crate::execctx::ExecContext,
    loc: Option<&Floc>,
    is_error: bool,
    kind: &str,
    name: &[u8],
) -> Result<(), crate::build_result::BuildError> {
    let body = format!("{kind} '{}'", String::from_utf8_lossy(name));
    if is_error {
        return Err(msg::fatal_err(ctx, loc, &body));
    }
    msg::error(ctx, loc, &format!("warning: {body}"));
    Ok(())
}

/// Warn about (or reject, per the `invalid-var` policy) a variable name that
/// contains an unquoted blank or newline.
fn check_valid_name(
    ctx: &crate::execctx::ExecContext,
    floc: Option<&Floc>,
    name: &[u8],
) -> Result<(), crate::build_result::BuildError> {
    if !warning::is_active(ctx, Type::InvalidVar)
        || !name.iter().any(|&c| stop_set(c, MAP_BLANK | MAP_NEWLINE))
    {
        return Ok(());
    }
    emit_var_name_warning(
        ctx,
        floc,
        warning::action(ctx, Type::InvalidVar) == Action::Error,
        "invalid variable name",
        name,
    )
}
/// # Safety
///
/// C-style API operating on raw pointers inherited from the c2rust
/// translation; all pointer arguments must be valid for the call.
pub unsafe fn init_hash_global_variable_set(ctx: &crate::execctx::ExecContext) {
    hash_init(
        &raw mut (*ctx.variable_globals.global_variable_set.as_ptr()).table,
        VARIABLE_BUCKETS as u64,
        Some(variable_hash_1),
        Some(variable_hash_2),
        Some(variable_hash_cmp),
    );
}
/// Apply a redefinition to a variable that already exists in the set: the new
/// value wins only if its origin is at least as strong as the one on record.
///
/// # Safety
///
/// `value` must be a valid NUL-terminated string and `flocp` null or a valid
/// location; the existing value is freed here.
unsafe fn redefine_existing(
    ctx: &crate::execctx::ExecContext,
    vr: &mut variable,
    value: *const ::core::ffi::c_char,
    origin: variable_origin,
    recursive: i32,
    flocp: *const Floc,
) {
    if crate::entry::env_overrides(ctx) && vr.origin() as i32 == o_env as i32 {
        vr.set_origin(o_env_override as variable_origin);
    }
    if origin as i32 >= vr.origin() as i32 {
        free(vr.value as *mut ::core::ffi::c_void);
        vr.value = xstrdup(value);
        if let Some(floc) = flocp.as_ref() {
            vr.fileinfo = *floc;
        } else {
            vr.fileinfo.filenm = None;
        }
        vr.set_origin(origin as variable_origin);
        vr.set_recursive(recursive as ::core::ffi::c_uint as ::core::ffi::c_uint);
    }
}
/// Define a variable whose name is a NUL-terminated byte literal in the current
/// scope, at `origin`. The trailing NUL is not part of the name, so the length
/// passed down is one less than the literal's. This is the shape every built-in
/// seeding site in the tree uses.
///
/// # Safety
///
/// Inherits [`define_variable_in_set`]'s contract; `name` must end in a NUL
/// byte and `value` must be a valid NUL-terminated string.
pub unsafe fn define_named(
    ctx: &crate::execctx::ExecContext,
    name: &'static [u8],
    value: *const ::core::ffi::c_char,
    origin: variable_origin,
    recursive: i32,
) -> Result<*mut variable, crate::build_result::BuildError> {
    define_variable_in_set(
        ctx,
        name.as_ptr() as *const ::core::ffi::c_char,
        (name.len() - 1) as size_t,
        value,
        origin,
        recursive,
        (*ctx.variable_globals.current_variable_set_list.get()).set,
        NILF,
    )
}
/// # Safety
///
/// C-style API operating on raw pointers inherited from the c2rust
/// translation; all pointer arguments must be valid for the call.
#[allow(clippy::too_many_arguments)]
pub unsafe fn define_variable_in_set(
    ctx: &crate::execctx::ExecContext,
    mut name: *const ::core::ffi::c_char,
    length: size_t,
    value: *const ::core::ffi::c_char,
    mut origin: variable_origin,
    recursive: i32,
    set: *mut variable_set,
    flocp: *const Floc,
) -> Result<*mut variable, crate::build_result::BuildError> {
    let mut v: *mut variable;
    let var_slot: *mut *mut variable;
    let mut var_key: variable = variable {
        name: ::core::ptr::null::<::core::ffi::c_char>() as *mut ::core::ffi::c_char,
        value: ::core::ptr::null::<::core::ffi::c_char>() as *mut ::core::ffi::c_char,
        fileinfo: Floc {
            filenm: None,
            lineno: 0,
            offset: 0,
        },
        length: 0,
        recursive: 0,
        append: 0,
        conditional: 0,
        per_target: 0,
        special: 0,
        exportable: 0,
        expanding: 0,
        private_var: 0,
        exp_count: 0,
        flavor: 0,
        origin: 0,
        export: 0,
    };
    let floc = flocp.as_ref();
    check_valid_name(
        ctx,
        floc,
        ::core::slice::from_raw_parts(name.cast(), length),
    )?;
    // Route SET through a checked reference; null means the global set.
    let set = if set.is_null() {
        ctx.variable_globals.global_variable_set.as_ptr()
    } else {
        set
    };
    let set: &mut variable_set = set
        .as_mut()
        .expect("variable set pointer is non-null after the null-to-global fallback");
    var_key.name = name as *mut ::core::ffi::c_char;
    var_key.length = length as ::core::ffi::c_uint;
    var_slot = hash_find_slot(
        &raw mut set.table,
        &raw mut var_key as *const ::core::ffi::c_void,
    ) as *mut *mut variable;
    v = *var_slot;
    if crate::entry::env_overrides(ctx)
        && origin as ::core::ffi::c_uint == o_env as i32 as ::core::ffi::c_uint
    {
        origin = o_env_override;
    }
    if !(v.is_null()
        || v as *mut ::core::ffi::c_void == hash_deleted_item as *mut ::core::ffi::c_void)
    {
        // SAFETY: `v` was just checked to be neither null nor the hash
        // deleted-item sentinel, so it points to a valid `variable`. Bind a
        // checked reference so the field accesses below go through a
        // provably-valid reference rather than raw-pointer derefs.
        let vr = v
            .as_mut()
            .expect("existing variable slot pointer is non-null");
        redefine_existing(ctx, vr, value, origin, recursive, flocp);
        return Ok(v);
    }
    v = xcalloc(::core::mem::size_of::<variable>()).cast::<variable>();
    // SAFETY: `xcalloc` aborts on allocation failure, so `v` is non-null and
    // points to a zeroed `variable`. Bind a checked reference for the rest of
    // this block so all field accesses go through a provably-valid reference.
    let vr = v
        .as_mut()
        .expect("xcalloc returns a non-null variable pointer");
    vr.name = xstrndup(name, length);
    vr.length = length as ::core::ffi::c_uint;
    hash_insert_at(
        &raw mut (*set).table,
        v as *const ::core::ffi::c_void,
        var_slot as *const ::core::ffi::c_void,
    );
    if ::core::ptr::eq(
        &raw const *set,
        ctx.variable_globals.global_variable_set.as_ptr() as *const variable_set,
    ) {
        ctx.variable_changenum
            .0
            .fetch_add(1, ::std::sync::atomic::Ordering::Relaxed);
    }
    vr.value = xstrdup(value);
    if let Some(floc) = floc {
        vr.fileinfo = *floc;
    }
    vr.set_origin(origin as variable_origin);
    vr.set_recursive(recursive as ::core::ffi::c_uint as ::core::ffi::c_uint);
    vr.set_export(v_default as variable_export);
    vr.set_exportable(1 as ::core::ffi::c_uint as ::core::ffi::c_uint);
    name = vr.name;
    if *name as i32 != '_' as i32
        && ((*name as i32) < 'A' as i32 || *name as i32 > 'Z' as i32)
        && ((*name as i32) < 'a' as i32 || *name as i32 > 'z' as i32)
    {
        vr.set_exportable(0 as ::core::ffi::c_uint as ::core::ffi::c_uint);
    } else {
        name = name.offset(1_i32 as isize);
        while *name as i32 != 0 {
            if *name as i32 != '_' as i32
                && ((*name as i32) < 'a' as i32 || *name as i32 > 'z' as i32)
                && ((*name as i32) < 'A' as i32 || *name as i32 > 'Z' as i32)
                && !((*name as ::core::ffi::c_uint).wrapping_sub('0' as i32 as ::core::ffi::c_uint)
                    <= 9)
            {
                break;
            }
            name = name.offset(1_i32 as isize);
        }
        if *name as i32 != 0 {
            vr.set_exportable(0 as ::core::ffi::c_uint as ::core::ffi::c_uint);
        }
    }
    Ok(v)
}
/// # Safety
///
/// C-style API operating on raw pointers inherited from the c2rust
/// translation; all pointer arguments must be valid for the call.
pub unsafe fn free_variable_name_and_value(item: *const ::core::ffi::c_void) {
    let v: *mut variable = item as *mut variable;
    free((*v).name as *mut ::core::ffi::c_void);
    free((*v).value as *mut ::core::ffi::c_void);
}
/// # Safety
///
/// C-style API operating on raw pointers inherited from the c2rust
/// translation; all pointer arguments must be valid for the call.
pub unsafe fn free_variable_set(list: *mut variable_set_list) {
    // SAFETY: caller guarantees `list` and its `set` are valid. Read the set
    // pointer through a checked reference, then take the table address through
    // a checked reference (no raw-pointer field derefs).
    let set = list.as_ref().expect("variable_set_list is non-null").set;
    let table = &mut set.as_mut().expect("variable_set is non-null").table;
    hash_map(table, free_variable_name_and_value);
    hash_free(table, true);
    free(set as *mut ::core::ffi::c_void);
    free(list as *mut ::core::ffi::c_void);
}
/// # Safety
///
/// C-style API operating on raw pointers inherited from the c2rust
/// translation; all pointer arguments must be valid for the call.
pub unsafe fn undefine_variable_in_set(
    ctx: &crate::execctx::ExecContext,
    flocp: *const Floc,
    name: *const ::core::ffi::c_char,
    length: size_t,
    origin: variable_origin,
    set: *mut variable_set,
) -> Result<(), crate::build_result::BuildError> {
    check_valid_name(
        ctx,
        flocp.as_ref(),
        ::core::slice::from_raw_parts(name.cast(), length),
    )?;
    let env_overrides = crate::entry::env_overrides(ctx);
    // `-e` promotes an environment-origin undefine to env-override strength.
    let origin = if env_overrides && origin == o_env {
        o_env_override
    } else {
        origin
    };
    // A null SET means the global set.
    let global = ctx.variable_globals.global_variable_set.as_ptr();
    let set_ptr = if set.is_null() { global } else { set };
    let set = set_ptr
        .as_mut()
        .expect("variable set pointer is non-null after the null-to-global fallback");
    // Only `name`/`length` take part in hashing and comparison.
    let var_key = variable {
        name: name.cast_mut(),
        value: ::core::ptr::null_mut(),
        fileinfo: Floc {
            filenm: None,
            lineno: 0,
            offset: 0,
        },
        length: u32::try_from(length).expect("variable name length fits in u32"),
        recursive: 0,
        append: 0,
        conditional: 0,
        per_target: 0,
        special: 0,
        exportable: 0,
        expanding: 0,
        private_var: 0,
        exp_count: 0,
        flavor: 0,
        origin: 0,
        export: 0,
    };
    let var_slot = hash_find_slot(&raw mut set.table, (&raw const var_key).cast())
        .as_mut()
        .expect("hash_find_slot always returns a slot");
    let v = *var_slot;
    if !is_real_item(v) {
        return Ok(());
    }
    let existing = v
        .cast::<variable>()
        .as_mut()
        .expect("a real hash item is a non-null variable");
    if env_overrides && existing.origin() == o_env {
        existing.set_origin(o_env_override);
    }
    if origin >= existing.origin() {
        hash_delete_at(&mut set.table, var_slot);
        free_variable_name_and_value(v);
        free(v);
        if ::core::ptr::eq(set_ptr, global) {
            ctx.variable_changenum
                .0
                .fetch_add(1, ::std::sync::atomic::Ordering::Relaxed);
        }
    }
    Ok(())
}
/// Resolve a `special` variable at lookup time.
///
/// The only special variable with a computed value is `.VARIABLES`: when the
/// global set has changed since the last rebuild, its value is replaced by
/// the space-separated names of every live global variable (in hash-table
/// order). Any other variable — or an unchanged set — is returned as is.
///
/// # Safety
///
/// `var` must point at a live variable record whose `name` is a
/// NUL-terminated string and whose `value` is null or a `malloc`-owned
/// allocation, and the context's global variable set must be initialized
/// and not mutated for the duration of the call.
pub unsafe fn lookup_special_var(ctx: &ExecContext, var: *mut variable) -> *mut variable {
    use ::std::sync::atomic::Ordering::Relaxed;
    let changenum = variable_changenum(ctx);
    if changenum == ctx.last_changenum.0.load(Relaxed)
        || ::core::ffi::CStr::from_ptr((*var).name).to_bytes() != b".VARIABLES"
    {
        return var;
    }
    // Only shared borrows of the table are taken while the names are
    // gathered: `var` itself lives in that table, so it is written through
    // the raw pointer only after the walk is over.
    let globals = &*ctx.variable_globals.global_variable_set.as_ptr();
    let mut names: Vec<u8> = Vec::new();
    for v in live_variables(&globals.table) {
        let len = usize::try_from(v.length).expect("variable name length fits in usize");
        names.extend_from_slice(::core::slice::from_raw_parts(v.name.cast::<u8>(), len));
        names.push(b' ');
    }
    // The trailing separator becomes the terminating NUL.
    match names.last_mut() {
        Some(last) => *last = 0,
        None => names.push(0),
    }
    let value = xrealloc((*var).value.cast(), names.len()).cast::<u8>();
    value.copy_from_nonoverlapping(names.as_ptr(), names.len());
    (*var).value = value.cast();
    ctx.last_changenum.0.store(changenum, Relaxed);
    var
}
/// Warn (or error, per the `invalid-ref` warning action) when the variable
/// reference `name_bytes` contains an unquoted blank or newline.
///
/// `loc` is the location reported with the diagnostic (the expanding
/// variable's, else the makefile being read).
fn check_variable_reference(
    ctx: &crate::execctx::ExecContext,
    loc: Option<&Floc>,
    name_bytes: &[u8],
) -> Result<(), crate::build_result::BuildError> {
    if !(warning::is_active(ctx, Type::InvalidRef)) {
        return Ok(());
    }
    // The reference is valid unless it contains an unquoted blank or newline.
    if !name_bytes
        .iter()
        .any(|&c| stop_set(c, MAP_BLANK | MAP_NEWLINE))
    {
        return Ok(());
    }
    emit_var_name_warning(
        ctx,
        loc,
        warning::action(ctx, Type::InvalidRef) == Action::Error,
        "invalid variable reference",
        name_bytes,
    )
}
/// # Safety
///
/// C-style API operating on raw pointers inherited from the c2rust
/// translation; all pointer arguments must be valid for the call.
pub unsafe fn lookup_variable(
    ctx: &crate::execctx::ExecContext,
    name: *const ::core::ffi::c_char,
    length: size_t,
) -> Result<*mut variable, crate::build_result::BuildError> {
    check_variable_reference(
        ctx,
        ctx.expanding_var_floc().as_ref(),
        ::core::slice::from_raw_parts(name.cast::<u8>(), length),
    )?;
    Ok(search_variable_set_list(ctx, name, length))
}
/// Walk the current variable set list outward looking for `name`, honouring
/// the privacy rule that a parent scope's private variables are invisible.
/// Returns null when no set defines it.
///
/// # Safety
///
/// `name` must point to `length` readable bytes that stay live for the call.
unsafe fn search_variable_set_list(
    ctx: &crate::execctx::ExecContext,
    name: *const ::core::ffi::c_char,
    length: size_t,
) -> *mut variable {
    let mut var_key: variable = variable {
        name: name as *mut ::core::ffi::c_char,
        value: ::core::ptr::null::<::core::ffi::c_char>() as *mut ::core::ffi::c_char,
        fileinfo: Floc {
            filenm: None,
            lineno: 0,
            offset: 0,
        },
        length: length as ::core::ffi::c_uint,
        recursive: 0,
        append: 0,
        conditional: 0,
        per_target: 0,
        special: 0,
        exportable: 0,
        expanding: 0,
        private_var: 0,
        exp_count: 0,
        flavor: 0,
        origin: 0,
        export: 0,
    };
    let mut is_parent: i32 = 0;
    let mut setlist: *const variable_set_list =
        ctx.variable_globals.current_variable_set_list.get();
    while !setlist.is_null() {
        let set: *const variable_set = (*setlist).set;
        let v: *mut variable = hash_find_item(
            &raw const (*set).table as *mut HashTable,
            &raw mut var_key as *const ::core::ffi::c_void,
        );
        if !v.is_null() && (is_parent == 0 || (*v).private_var() == 0) {
            return if (*v).special() as i32 != 0 {
                lookup_special_var(ctx, v)
            } else {
                v
            };
        }
        is_parent |= (*setlist).next_is_parent;
        setlist = (*setlist).next;
    }
    ::core::ptr::null_mut::<variable>()
}
/// # Safety
///
/// C-style API operating on raw pointers inherited from the c2rust
/// translation; all pointer arguments must be valid for the call.
pub unsafe fn lookup_variable_in_set(
    ctx: &crate::execctx::ExecContext,
    name: *const ::core::ffi::c_char,
    length: size_t,
    set: *const variable_set,
) -> Result<*mut variable, crate::build_result::BuildError> {
    let mut var_key: variable = variable {
        name: ::core::ptr::null::<::core::ffi::c_char>() as *mut ::core::ffi::c_char,
        value: ::core::ptr::null::<::core::ffi::c_char>() as *mut ::core::ffi::c_char,
        fileinfo: Floc {
            filenm: None,
            lineno: 0,
            offset: 0,
        },
        length: 0,
        recursive: 0,
        append: 0,
        conditional: 0,
        per_target: 0,
        special: 0,
        exportable: 0,
        expanding: 0,
        private_var: 0,
        exp_count: 0,
        flavor: 0,
        origin: 0,
        export: 0,
    };
    check_variable_reference(
        ctx,
        ctx.expanding_var_floc().as_ref(),
        ::core::slice::from_raw_parts(name.cast::<u8>(), length),
    )?;
    var_key.name = name as *mut ::core::ffi::c_char;
    var_key.length = length as ::core::ffi::c_uint;
    let Some(setr) = set.as_ref() else {
        return Ok(::core::ptr::null_mut::<variable>());
    };
    Ok(hash_find_item(
        &raw const setr.table as *mut HashTable,
        &raw mut var_key as *const ::core::ffi::c_void,
    ))
}
/// # Safety
///
/// C-style API operating on raw pointers inherited from the c2rust
/// translation; all pointer arguments must be valid for the call.
pub fn initialize_file_variables(
    ctx: &ExecContext,
    file: FileId,
    reading: i32,
) -> Result<(), crate::build_result::BuildError> {
    // Per-target variable storage now lives directly on the `FileNode`
    // (`variables` / `pat_variables` as `Vec<TargetVariable>`); there is no
    // per-file `variable_set_list` to allocate. The former chain wiring
    // (`(*l).next`, `next_is_parent`, the `global_setlist` link) belonged to the
    // legacy lookup machinery and is reconstructed on demand by the lookup layer
    // (see the slice5 boundary note below), so this routine's remaining job is to
    // perform the pattern-variable search and populate `FileNode.pat_variables`.
    let Some(node) = ctx.filenodes.get(file) else {
        return Ok(());
    };

    // Recurse into the parent first (matching the original ordering) without
    // holding this node's lock across the call.
    let parent = {
        let guard = node.lock().expect("file node poisoned");
        guard.parent
    };
    if let Some(parent_id) = parent {
        initialize_file_variables(ctx, parent_id, reading)?;
    }

    // The pattern-variable search only runs when building (not while reading)
    // and only once per file.
    let (need_search, name) = {
        let guard = node.lock().expect("file node poisoned");
        (reading == 0 && !guard.pat_searched, guard.name.clone())
    };
    if !need_search {
        return Ok(());
    }

    let mut collected: Vec<TargetVariable> = Vec::new();
    // SAFETY: the pattern-var list and the legacy definition helpers are still
    // the c2rust pointer-based machinery; only their inputs/outputs cross into
    // the idiomatic side here.
    unsafe {
        let mut p: *mut PatternVar =
            lookup_pattern_var(ctx, ::core::ptr::null_mut::<PatternVar>(), &name);
        if !p.is_null() {
            // Expand the matched pattern values inside a throwaway scope so the
            // legacy expanders behave exactly as before, then snapshot each
            // resulting `variable` into an owned `TargetVariable`.
            let global: *mut variable_set_list =
                ctx.variable_globals.current_variable_set_list.get();
            let scope = create_new_variable_set(ctx);
            ctx.variable_globals.current_variable_set_list.set(scope);
            // Held rather than `?`-ed inside the loop: the teardown below has to
            // run on the error path too, or a rejected pattern-variable
            // definition would leave the throwaway scope installed as the
            // current set list (the cleanup-paths contract from #561).
            let mut rejected = None;
            loop {
                let v = if (*p).variable.flavor() as i32 == f_simple as i32 {
                    let v = define_variable_in_set(
                        ctx,
                        (*p).variable.name,
                        strlen((*p).variable.name) as size_t,
                        (*p).variable.value,
                        (*p).variable.origin(),
                        0,
                        (*ctx.variable_globals.current_variable_set_list.get()).set,
                        &raw mut (*p).variable.fileinfo,
                    )?
                    .as_mut()
                    .expect("define_variable_in_set returned null");
                    v.set_flavor(f_simple as variable_flavor);
                    v
                } else {
                    // A malformed pattern-specific definition — say
                    // `%.o: CFLAGS := $(word 1)` — now stops this search and
                    // travels out to the caller instead of ending the process
                    // (#442).
                    match do_variable_definition(
                        ctx,
                        &raw mut (*p).variable.fileinfo,
                        (*p).variable.name,
                        (*p).variable.value,
                        VariableAssignment {
                            origin: (*p).variable.origin(),
                            flavor: (*p).variable.flavor(),
                            conditional: (*p).variable.conditional() != 0,
                            scope: s_pattern,
                        },
                    ) {
                        Ok(v) => v.as_mut().expect("do_variable_definition returned null"),
                        Err(e) => {
                            rejected = Some(e);
                            break;
                        }
                    }
                };
                v.set_per_target((*p).variable.per_target() as ::core::ffi::c_uint);
                v.set_export((*p).variable.export() as variable_export);
                v.set_private_var((*p).variable.private_var() as ::core::ffi::c_uint);
                collected.push(target_variable_from_c(v));
                p = lookup_pattern_var(ctx, p, &name);
                if p.is_null() {
                    break;
                }
            }
            // Tear the throwaway scope back down: we own the snapshots now.
            pop_variable_scope(ctx);
            ctx.variable_globals.current_variable_set_list.set(global);
            if let Some(e) = rejected {
                // The search never completed, so the node keeps its previous
                // (unsearched) state and the partial snapshots are dropped.
                return Err(e);
            }
        }
    }

    // Commit the snapshot onto the FileNode's pattern-variable store.
    {
        let mut guard = node.lock().expect("file node poisoned");
        guard.pat_variables = collected;
        guard.pat_searched = true;
    }
    Ok(())
}
/// # Safety
///
/// C-style API operating on raw pointers inherited from the c2rust
/// translation; all pointer arguments must be valid for the call.
pub unsafe fn create_new_variable_set(ctx: &crate::execctx::ExecContext) -> *mut variable_set_list {
    let setlist: *mut variable_set_list;
    let set: *mut variable_set;
    set = xmalloc(::core::mem::size_of::<variable_set>() as size_t) as *mut variable_set;
    hash_init(
        &raw mut (*set).table,
        SMALL_SCOPE_VARIABLE_BUCKETS as u64,
        Some(variable_hash_1),
        Some(variable_hash_2),
        Some(variable_hash_cmp),
    );
    setlist =
        xmalloc(::core::mem::size_of::<variable_set_list>() as size_t) as *mut variable_set_list;
    (*setlist).set = set;
    (*setlist).next = ctx.variable_globals.current_variable_set_list.get();
    (*setlist).next_is_parent = 0;
    setlist
}
/// # Safety
///
/// C-style API operating on raw pointers inherited from the c2rust
/// translation; all pointer arguments must be valid for the call.
pub unsafe fn push_new_variable_scope(ctx: &crate::execctx::ExecContext) -> *mut variable_set_list {
    ctx.variable_globals
        .current_variable_set_list
        .set(create_new_variable_set(ctx));
    let global_setlist_ptr = ctx.variable_globals.global_setlist.as_ptr();
    let cur = ctx.variable_globals.current_variable_set_list.get();
    if (*cur).next == global_setlist_ptr {
        std::ptr::swap(&raw mut (*cur).set, &raw mut (*global_setlist_ptr).set);
        (*cur).next = (*global_setlist_ptr).next;
        (*global_setlist_ptr).next = cur;
        ctx.variable_globals
            .current_variable_set_list
            .set(global_setlist_ptr);
    }
    ctx.variable_globals.current_variable_set_list.get()
}
/// Tear down the innermost variable scope pushed by
/// [`push_new_variable_scope`] (or installed from [`create_new_variable_set`]),
/// freeing its set list node and every variable in its set.
///
/// When the current scope is the global set list itself, the pushed scope's
/// set was swapped into it on push, so the parent node's set is swapped back
/// and the parent node is the one released.
///
/// # Safety
///
/// `ctx`'s current variable set list must be a live, xmalloc-owned scope
/// chain whose head has a non-null `next`, and no other borrow of the nodes
/// or sets involved may be live for the call.
pub unsafe fn pop_variable_scope(ctx: &crate::execctx::ExecContext) {
    let globals = &ctx.variable_globals;
    let global_setlist_ptr = globals.global_setlist.as_ptr();
    let cur_ptr = globals.current_variable_set_list.get();
    let cur = &mut *cur_ptr;
    assert!(
        !cur.next.is_null(),
        "assertion failed: current_variable_set_list->next != NULL"
    );
    let (setlist, set) = if cur_ptr == global_setlist_ptr {
        // The global node holds the pushed set; hand it back and drop the
        // parent node instead, so `global_setlist`'s address stays fixed.
        let parent = &mut *cur.next;
        let set = ::core::mem::replace(&mut cur.set, parent.set);
        cur.next = parent.next;
        cur.next_is_parent = parent.next_is_parent;
        (::core::ptr::from_mut(parent), set)
    } else {
        globals.current_variable_set_list.set(cur.next);
        (cur_ptr, cur.set)
    };
    free(setlist.cast());
    let table = &mut (*set).table;
    hash_map(table, free_variable_name_and_value);
    hash_free(table, true);
    free(set.cast());
}

#[cfg(test)]
mod pop_variable_scope_tests {
    use super::*;
    use crate::execctx::{Config, ExecContext};

    /// The c2rust translation of `pop_variable_scope`, kept verbatim as a
    /// differential oracle for the cleaned-up version.
    unsafe fn pop_variable_scope_unsafe_oracle(ctx: &ExecContext) {
        let setlist: *mut variable_set_list;
        let set: *mut variable_set;
        let global_setlist_ptr = ctx.variable_globals.global_setlist.as_ptr();
        let cur = ctx.variable_globals.current_variable_set_list.get();
        if !(*cur).next.is_null() {} else {
            panic!("assertion failed: current_variable_set_list->next != NULL");
        };
        if cur != global_setlist_ptr {
            setlist = cur;
            set = (*setlist).set;
            ctx.variable_globals
                .current_variable_set_list
                .set((*setlist).next);
        } else {
            setlist = (*global_setlist_ptr).next;
            set = (*global_setlist_ptr).set;
            (*global_setlist_ptr).set = (*setlist).set;
            (*global_setlist_ptr).next = (*setlist).next;
            (*global_setlist_ptr).next_is_parent = (*setlist).next_is_parent;
        }
        free(setlist as *mut ::core::ffi::c_void);
        hash_map(&mut (*set).table, free_variable_name_and_value);
        hash_free(&mut (*set).table, true);
        free(set as *mut ::core::ffi::c_void);
    }

    fn fresh_ctx() -> ExecContext {
        ExecContext::new(Config {
            makelevel: 0,
            ..Default::default()
        })
    }

    /// Observable scope-chain state: the current list, plus the global node's
    /// set/next/next_is_parent (compared relative to each context's own
    /// global records so two contexts can be checked against each other).
    fn snapshot(ctx: &ExecContext) -> (bool, bool, bool, bool) {
        let g = ctx.variable_globals.global_setlist.as_ptr();
        // SAFETY: `g` is the context's own boxed global set list.
        let gl = unsafe { &*g };
        (
            ctx.variable_globals.current_variable_set_list.get() == g,
            gl.set == ctx.variable_globals.global_variable_set.as_ptr(),
            gl.next.is_null(),
            gl.next_is_parent != 0,
        )
    }

    fn drive(pop: unsafe fn(&ExecContext)) -> Vec<(bool, bool, bool, bool)> {
        let ctx = fresh_ctx();
        let mut states = vec![snapshot(&ctx)];
        // SAFETY: every scope is created by the crate's own allocators and
        // popped exactly once, innermost first.
        unsafe {
            // Global-node branch: push swaps the new set into the global node.
            push_new_variable_scope(&ctx);
            states.push(snapshot(&ctx));
            pop(&ctx);
            states.push(snapshot(&ctx));
            // Non-global branch: a throwaway scope installed on top.
            let scope = create_new_variable_set(&ctx);
            ctx.variable_globals.current_variable_set_list.set(scope);
            states.push(snapshot(&ctx));
            pop(&ctx);
            states.push(snapshot(&ctx));
            // Nested: non-global scope above a pushed one.
            push_new_variable_scope(&ctx);
            let scope = create_new_variable_set(&ctx);
            ctx.variable_globals.current_variable_set_list.set(scope);
            pop(&ctx);
            states.push(snapshot(&ctx));
            pop(&ctx);
            states.push(snapshot(&ctx));
        }
        states
    }

    #[test]
    fn pop_variable_scope_matches_oracle() {
        let new = drive(pop_variable_scope);
        let old = drive(pop_variable_scope_unsafe_oracle);
        assert_eq!(new, old);
        // After every pop the chain is back at the pristine global state.
        let pristine = new[0];
        assert!(pristine.0 && pristine.1);
        assert_eq!(new[2], pristine);
        assert_eq!(new[4], pristine);
        assert_eq!(new[6], pristine);
    }
}
/// # Safety
///
/// C-style API operating on raw pointers inherited from the c2rust
/// translation; all pointer arguments must be valid for the call.
pub unsafe fn install_file_context(
    ctx: &crate::execctx::ExecContext,
    file: *mut file,
    oldlist: *mut *mut variable_set_list,
    oldfloc: *mut *const Floc,
) {
    *oldlist = ctx.variable_globals.current_variable_set_list.get();
    ctx.variable_globals
        .current_variable_set_list
        .set((*file).variables);
    if !oldfloc.is_null() {
        *oldfloc = ctx.reading_file.0.get();
        ctx.reading_file.0.set(file_recipe_floc(file));
    }
}

/// The `reading_file` location to adopt while expanding in `file`'s context: the
/// file's recipe `fileinfo` when it has one with a real source name, else null.
/// Split out of [`install_file_context`] so its branch lives on its own.
///
/// # Safety
/// `file` must be a valid pointer for the call.
unsafe fn file_recipe_floc(file: *mut file) -> *const Floc {
    if !(*file).cmds.is_null() && (*(*file).cmds).fileinfo.filenm.is_some() {
        &raw mut (*(*file).cmds).fileinfo
    } else {
        ::core::ptr::null::<Floc>()
    }
}
/// # Safety
///
/// C-style API operating on raw pointers inherited from the c2rust
/// translation; all pointer arguments must be valid for the call.
pub unsafe fn restore_file_context(
    ctx: &crate::execctx::ExecContext,
    oldlist: *mut variable_set_list,
    oldfloc: *const Floc,
) {
    ctx.variable_globals.current_variable_set_list.set(oldlist);
    if !oldfloc.is_null() {
        ctx.reading_file.0.set(oldfloc);
    }
}

/// Populate a freshly-created `variable_set` from a slice of [`TargetVariable`]
/// records (the FileNode's `variables` / `pat_variables`). Each entry is
/// inserted via `define_variable_in_set` and then has its full flag set copied
/// across so the resulting `variable` is faithful to the idiomatic record.
///
/// # Safety
/// `set` must point at a live, initialised `variable_set` for the call.
unsafe fn populate_set_from_targets(
    ctx: &crate::execctx::ExecContext,
    set: *mut variable_set,
    targets: &[TargetVariable],
) -> Result<(), crate::build_result::BuildError> {
    for tv in targets {
        let name_buf: Vec<u8> = tv.name.iter().copied().chain([0]).collect();
        let value_buf: Vec<u8> = tv.value.iter().copied().chain([0]).collect();
        // A synthetic entry (no recorded source file) gets a fully zeroed
        // floc; the callee always receives a real `Floc`, never null.
        let floc = Floc {
            filenm: tv
                .defined_in
                .as_ref()
                .map(|f| crate::strcache::strcache_intern(ctx, f)),
            lineno: if tv.defined_in.is_some() {
                tv.defined_lineno
            } else {
                0
            },
            offset: 0,
        };
        let v = define_variable_in_set(
            ctx,
            name_buf.as_ptr().cast(),
            tv.name.len() as size_t,
            value_buf.as_ptr().cast(),
            tv.origin as variable_origin,
            i32::from(tv.recursive),
            set,
            &raw const floc,
        )?;
        if let Some(v) = v.as_mut() {
            v.set_flavor(tv.flavor as variable_flavor);
            v.set_export(tv.export as variable_export);
            v.set_append(u32::from(tv.append));
            v.set_conditional(u32::from(tv.conditional));
            v.set_per_target(u32::from(tv.per_target));
            v.set_special(u32::from(tv.special));
            v.set_exportable(u32::from(tv.exportable));
            v.set_private_var(u32::from(tv.private_var));
        }
    }
    Ok(())
}

/// Build a transient C-ABI `variable_set_list` chain for a [`FileId`],
/// mirroring the per-file `variables` list the legacy `*mut file` carried.
///
/// The head set holds the file's own per-target variables (its `variables`
/// plus any pattern-specific `pat_variables`); its `next` link is the parent
/// file's chain (recursively) when the node has a `parent`, otherwise the
/// global set list — `next_is_parent` set so private variables stay private to
/// the file. The returned chain is owned by the caller and must be released
/// with [`free_file_setlist`] after use.
pub unsafe fn build_file_setlist(
    ctx: &crate::execctx::ExecContext,
    file: FileId,
) -> Result<*mut variable_set_list, crate::build_result::BuildError> {
    let next: *mut variable_set_list;
    let (variables, pat_variables, parent) = {
        let Some(node) = ctx.filenodes.get(file) else {
            return Ok(ctx.variable_globals.global_setlist.as_ptr());
        };
        let guard = node.lock().expect("file node poisoned");
        (
            guard.variables.clone(),
            guard.pat_variables.clone(),
            guard.parent,
        )
    };
    if let Some(parent_id) = parent {
        next = build_file_setlist(ctx, parent_id)?;
    } else {
        next = ctx.variable_globals.global_setlist.as_ptr();
    }

    let set = xmalloc(::core::mem::size_of::<variable_set>() as size_t) as *mut variable_set;
    hash_init(
        &raw mut (*set).table,
        SMALL_SCOPE_VARIABLE_BUCKETS as u64,
        Some(variable_hash_1),
        Some(variable_hash_2),
        Some(variable_hash_cmp),
    );
    // Pattern-specific variables first, then the explicit per-target ones (so
    // an explicit definition overrides a pattern one of the same name).
    populate_set_from_targets(ctx, set, &pat_variables)?;
    populate_set_from_targets(ctx, set, &variables)?;

    let setlist =
        xmalloc(::core::mem::size_of::<variable_set_list>() as size_t) as *mut variable_set_list;
    (*setlist).set = set;
    (*setlist).next = next;
    (*setlist).next_is_parent = 1;
    Ok(setlist)
}

/// The live `variable` records in one variable set's hash table.
///
/// A slot array holds three kinds of entry — a live `variable`, an empty slot
/// (null), and [`hash_deleted_item`], the tombstone `hash_delete` leaves
/// behind — and every walk over one has to skip the latter two before it
/// touches a field. Callers used to each write that walk themselves with an
/// `.offset()` cursor; this is the one place it lives now, so a caller asking
/// what a set contains neither repeats the tombstone check nor names a raw
/// pointer (AGENTS.md §246).
///
/// # Safety
///
/// `table` must be a variable set's live hash table: `ht_vec` either null or
/// valid for `ht_size` `*mut variable` slots, each non-sentinel slot pointing
/// at a `variable` the table owns and which outlives `'a`. Nothing here
/// copies, so the caller must also hold the table still for `'a` — an
/// intervening insert can rehash the array and dangle the yielded references.
unsafe fn live_variables<'a>(table: &'a HashTable) -> impl Iterator<Item = &'a variable> + 'a {
    // `slice::from_raw_parts` is undefined on a null pointer even for a
    // zero-length slice, and a set legitimately holds a null `ht_vec` with
    // `ht_size` 0 until it is first populated — so the emptiness test is on
    // the pointer, not the size.
    let slots: &'a [*mut variable] = if table.ht_vec.is_null() {
        &[]
    } else {
        ::core::slice::from_raw_parts(table.ht_vec as *const *mut variable, table.ht_size as usize)
    };
    slots.iter().filter_map(|&v| {
        if v.is_null() || ::core::ptr::eq(v as *const ::core::ffi::c_void, hash_deleted_item) {
            None
        } else {
            Some(&*v)
        }
    })
}

/// Snapshot every live variable in `set` into owned [`TargetVariable`] records
/// — the inverse of [`populate_set_from_targets`], used to write a file's
/// per-target variable definitions back onto its [`FileNode`] after the
/// pointer-based definition machinery has run.
pub unsafe fn snapshot_set_to_targets(set: *mut variable_set) -> Vec<TargetVariable> {
    let Some(setr) = set.as_ref() else {
        return Vec::new();
    };
    live_variables(&setr.table)
        .map(|v| target_variable_from_c(v))
        .collect()
}

/// One variable by name, as an owned record — the single-name counterpart to
/// [`global_variables`].
///
/// Goes through [`lookup_variable`], so it resolves the way make itself
/// resolves a `$(NAME)` reference in global scope, special variables
/// included. `None` means undefined: either no record, or a record whose
/// value pointer is null, which is the shape make leaves behind for a name
/// it knows of but has no value for.
pub fn lookup_global_variable(ctx: &ExecContext, name: &str) -> Option<TargetVariable> {
    let name_c = ::std::ffi::CString::new(name).ok()?;
    let len = name_c.as_bytes().len() as size_t;
    // SAFETY: `name_c` is a live NUL-terminated buffer for the whole call,
    // meeting `lookup_variable`'s pointer/length contract, and the record it
    // returns is owned by the variable set and outlives the read below.
    unsafe {
        let v = lookup_variable(ctx, name_c.as_ptr(), len).ok()?;
        let vr = v.as_ref()?;
        if vr.value.is_null() {
            return None;
        }
        Some(target_variable_from_c(vr))
    }
}

/// Every variable in make's global set, as owned records.
///
/// The global set is the root scope every target- and pattern-specific scope
/// chains up to, and it is the set `$(origin ...)` and `.VARIABLES` answer
/// from. A safe accessor exists because the alternative is that every caller
/// wanting to know what is defined reaches through
/// `ctx.variable_globals.global_variable_set` into the raw slot array and
/// repeats the walk above — which is exactly how the build-plugin host came
/// to carry its own copy of it (#655).
///
/// Reads `.VARIABLES`' contents without reading `.VARIABLES`: that special
/// variable rebuilds its value into an `xrealloc`ed buffer as a side effect
/// of being looked up (see [`lookup_special_var`]), and a caller that only
/// wants to observe the set has no business mutating it. One pass also
/// carries each variable's origin, flavor and export disposition, where a
/// name-only listing would need a second lookup per name to recover them.
///
/// Order is the hash table's own — a function of the table's size and
/// insertion history rather than of anything about the build — so a caller
/// that needs a reproducible order must sort.
pub fn global_variables(ctx: &ExecContext) -> Vec<TargetVariable> {
    // SAFETY: `global_variable_set` is make's own long-lived root set, owned
    // by `ctx` and initialized by `init_hash_global_variable_set` before any
    // caller can reach this; `as_ptr` on the owning `Box<Cell<_>>` is
    // therefore a valid, aligned, non-null `*mut VariableSet`. The borrow of
    // `ctx` holds the set still for the walk: every path that inserts into
    // or rehashes the global table runs from makefile reading or expansion,
    // neither of which can be in progress while this synchronous read is.
    unsafe {
        let set = &*ctx.variable_globals.global_variable_set.as_ptr();
        live_variables(&set.table)
            // A record with a null name is skipped rather than reported with
            // an empty one. Defensive — `define_variable_in_set` always sets
            // `name`, and an empty left-hand side is rejected outright — but
            // a nameless variable cannot be looked up, printed or overridden,
            // so it is not part of the set in any sense a caller can use.
            // `snapshot_set_to_targets` deliberately does not filter: it
            // mirrors one set's contents back onto a file node, where
            // dropping an entry would lose a definition.
            .filter(|v| !v.name.is_null())
            .map(|v| target_variable_from_c(v))
            .collect()
    }
}

/// Release a chain built by [`build_file_setlist`], stopping at the shared
/// `global_setlist` (owned by `ctx`, never freed).
///
/// # Safety
///
/// C-style API operating on raw pointers inherited from the c2rust
/// translation; all pointer arguments must be valid for the call.
pub unsafe fn free_file_setlist(
    ctx: &crate::execctx::ExecContext,
    mut list: *mut variable_set_list,
) {
    let global_setlist_ptr = ctx.variable_globals.global_setlist.as_ptr();
    while !list.is_null() && list != global_setlist_ptr {
        // SAFETY: `list` was just checked non-null; read `next` through a
        // checked reference before freeing the node.
        let next = list.as_ref().expect("list node is non-null").next;
        free_variable_set(list);
        list = next;
    }
}

/// FileId-based form of [`install_file_context`]: build a transient set list
/// for the target, make it current, and point `reading_file` at the recipe's
/// source location. Returns the previous list (to restore) via `oldlist`; when
/// `oldfloc` is non-null the previous `reading_file` is saved there.
pub unsafe fn install_file_context_id(
    ctx: &crate::execctx::ExecContext,
    file: FileId,
    oldlist: *mut *mut variable_set_list,
    oldfloc: *mut *const Floc,
) -> Result<(), crate::build_result::BuildError> {
    *oldlist = ctx.variable_globals.current_variable_set_list.get();
    ctx.variable_globals
        .current_variable_set_list
        .set(build_file_setlist(ctx, file)?);
    if !oldfloc.is_null() {
        *oldfloc = ctx.reading_file.0.get();
        let recipe_floc: Option<(Vec<u8>, u64)> = ctx.filenodes.get(file).and_then(|node| {
            let guard = node.lock().expect("file node poisoned");
            guard
                .recipe
                .as_ref()
                .and_then(|r| r.defined_in.as_ref().map(|f| (f.clone(), r.defined_lineno)))
        });
        if let Some((fname, lineno)) = recipe_floc {
            ctx.recipe_reading_floc.0.set(Floc {
                filenm: Some(crate::strcache::strcache_intern(ctx, &fname)),
                lineno,
                offset: 0,
            });
            ctx.reading_file
                .0
                .set(ctx.recipe_reading_floc.as_ptr() as *const Floc);
        } else {
            ctx.reading_file.0.set(::core::ptr::null::<Floc>());
        }
    }
    Ok(())
}

/// FileId-based form of [`restore_file_context`] that also frees the transient
/// set list built by [`install_file_context_id`].
pub unsafe fn restore_file_context_id(
    ctx: &crate::execctx::ExecContext,
    cur: *mut variable_set_list,
    oldlist: *mut variable_set_list,
    oldfloc: *const Floc,
) {
    free_file_setlist(ctx, cur);
    ctx.variable_globals.current_variable_set_list.set(oldlist);
    if !oldfloc.is_null() {
        ctx.reading_file.0.set(oldfloc);
    }
}
/// Move every variable of `from_set` into `to_set`. A variable `to_set`
/// already defines wins: the `from_set` duplicate is freed instead.
///
/// # Safety
///
/// `to_set` must point at a live variable set distinct from `from_set`;
/// `from_set` is either null or a live set whose variables the caller hands
/// over (each is either moved into `to_set` or freed).
unsafe fn merge_variable_sets(
    ctx: &ExecContext,
    to_set: *mut variable_set,
    from_set: *mut variable_set,
) {
    let Some(from_set_ref) = from_set.as_ref() else {
        return;
    };
    let inc = u64::from(to_set == ctx.variable_globals.global_variable_set.as_ptr());
    let to_table = &raw mut (*to_set).table;
    for from_var in live_variables(&from_set_ref.table) {
        let from_var_ptr = ::core::ptr::from_ref(from_var).cast::<::core::ffi::c_void>();
        let to_var_slot = hash_find_slot(to_table, from_var_ptr);
        if crate::hash::is_real_item(*to_var_slot) {
            // `to_set` already defines this name: drop the incoming duplicate.
            free(from_var.value.cast::<::core::ffi::c_void>());
            free(from_var_ptr.cast_mut());
        } else {
            hash_insert_at(
                to_table,
                from_var_ptr,
                to_var_slot.cast_const().cast::<::core::ffi::c_void>(),
            );
            ctx.variable_changenum
                .0
                .fetch_add(inc, ::std::sync::atomic::Ordering::Relaxed);
        }
    }
}
/// # Safety
///
/// C-style API operating on raw pointers inherited from the c2rust
/// translation; all pointer arguments must be valid for the call.
pub unsafe fn merge_variable_set_lists(
    ctx: &ExecContext,
    setlist0: *mut *mut variable_set_list,
    mut setlist1: *mut variable_set_list,
) {
    let mut to: *mut variable_set_list = *setlist0;
    let mut last0: *mut variable_set_list = ::core::ptr::null_mut::<variable_set_list>();
    let global_setlist_ptr = ctx.variable_globals.global_setlist.as_ptr();
    if setlist1.is_null() || setlist1 == global_setlist_ptr {
        return;
    }
    if !to.is_null() {
        while to != global_setlist_ptr {
            if to == setlist1 {
                return;
            }
            to = (*to).next;
        }
        to = *setlist0;
        while setlist1 != global_setlist_ptr && to != global_setlist_ptr {
            // Both pointers are non-null inside this loop: `setlist1` was
            // null-checked at the top, and `to` came through the `!to.is_null()`
            // guard. Read them via checked references (keeps CodeQL satisfied)
            // without adding a branch.
            let fromr = setlist1.as_ref().expect("setlist1 non-null in merge loop");
            let tor = to.as_ref().expect("to non-null in merge loop");
            setlist1 = fromr.next;
            merge_variable_sets(ctx, tor.set, fromr.set);
            last0 = to;
            to = tor.next;
        }
    }
    if setlist1 != global_setlist_ptr {
        if let Some(last0r) = last0.as_mut() {
            last0r.next = setlist1;
        } else {
            *setlist0 = setlist1;
        }
    }
}
/// The NUL-terminated value of `MAKELEVEL`: the recursion depth in decimal.
fn makelevel_value(ctx: &crate::execctx::ExecContext) -> Vec<u8> {
    format!("{}\0", ctx.makelevel()).into_bytes()
}
/// The NUL-terminated value of `MAKE_VERSION`: the version string, plus
/// `-<description>` when a remote job backend is configured.
fn make_version_value(ctx: &crate::execctx::ExecContext) -> Vec<u8> {
    let version = crate::version::PACKAGE_VERSION.trim_end_matches('\0');
    let mut value = version.as_bytes().to_vec();
    if let Some(desc) = ctx.remote_backend.0.description() {
        value.push(b'-');
        value.extend_from_slice(desc.to_bytes());
    }
    value.push(0);
    value
}
/// Seed `SHELL` and `MAKEFILES`, the two automatic variables that need more
/// than a name and a body: `SHELL` falls back to the built-in default when the
/// environment supplied an empty or inherited value, and `MAKEFILES` is
/// exported only once something sets it.
///
/// # Safety
///
/// `ctx` must have its global variable set initialized.
unsafe fn seed_shell_and_makefiles(
    ctx: &crate::execctx::ExecContext,
) -> Result<(), crate::build_result::BuildError> {
    // `define_named` hands back the live, non-null entry in the global set.
    let shell = &mut *define_named(ctx, b"SHELL\0", default_shell, o_default, 0)?;
    if *shell.value == 0 || matches!(shell.origin(), o_env | o_env_override) {
        free(shell.value.cast());
        shell.set_origin(o_file);
        shell.value = xstrdup(default_shell);
    }
    let makefiles = &mut *define_named(ctx, b"MAKEFILES\0", c"".as_ptr(), o_default, 0)?;
    makefiles.set_export(v_ifset);
    Ok(())
}
/// The `$(dir ...)`/`$(notdir ...)` automatic variables, defined verbatim by
/// [`define_automatic_variables`]. Each entry is `(name, body)`, both
/// NUL-terminated so they can be handed straight to the variable layer.
const AUTOMATIC_PATTERN_VARS: &[(&[u8], &[u8])] = &[
    (b"+F\0", b"$(notdir $+)\0"),
    (b"@D\0", b"$(patsubst %/,%,$(dir $@))\0"),
    (b"%D\0", b"$(patsubst %/,%,$(dir $%))\0"),
    (b"*D\0", b"$(patsubst %/,%,$(dir $*))\0"),
    (b"<D\0", b"$(patsubst %/,%,$(dir $<))\0"),
    (b"?D\0", b"$(patsubst %/,%,$(dir $?))\0"),
    (b"^D\0", b"$(patsubst %/,%,$(dir $^))\0"),
    (b"+D\0", b"$(patsubst %/,%,$(dir $+))\0"),
    (b"@F\0", b"$(notdir $@)\0"),
    (b"%F\0", b"$(notdir $%)\0"),
    (b"*F\0", b"$(notdir $*)\0"),
    (b"<F\0", b"$(notdir $<)\0"),
    (b"?F\0", b"$(notdir $?)\0"),
    (b"^F\0", b"$(notdir $^)\0"),
];
/// Define the variables `make` provides before reading any makefile:
/// `MAKELEVEL`, `MAKE_VERSION`, `MAKE_HOST`, `SHELL`, `MAKEFILES`, and the
/// `$(@D)`/`$(@F)`-style automatic variables.
///
/// # Safety
///
/// `ctx` must have its global variable set initialized.
pub unsafe fn define_automatic_variables(
    ctx: &crate::execctx::ExecContext,
) -> Result<(), crate::build_result::BuildError> {
    // `define_named` copies the value, so these buffers only need to outlive
    // each call.
    let makelevel = makelevel_value(ctx);
    define_named(ctx, b"MAKELEVEL\0", makelevel.as_ptr().cast(), o_env, 0)?;
    let make_version = make_version_value(ctx);
    define_named(
        ctx,
        b"MAKE_VERSION\0",
        make_version.as_ptr().cast(),
        o_default,
        0,
    )?;
    define_named(
        ctx,
        b"MAKE_HOST\0",
        crate::version::make_host(),
        o_default,
        0,
    )?;
    seed_shell_and_makefiles(ctx)?;
    // The dir/notdir automatic variables are pure data: same origin, same
    // recursive flag, names and bodies fixed at compile time. Driving them from
    // a table keeps this frame from carrying one decision point per definition
    // now that each can be refused (#442).
    AUTOMATIC_PATTERN_VARS.iter().try_for_each(|&(name, body)| {
        define_named(ctx, name, body.as_ptr().cast(), o_automatic, 1).map(|_| ())
    })
}
/// Pure decision behind [`should_export`]: given a variable's export mode,
/// origin, whether it is exportable, and the `export_all_variables` flag,
/// decide whether the variable belongs in a child process's environment.
fn should_export_decision(
    export: variable_export,
    origin: variable_origin,
    exportable: bool,
    export_all: bool,
) -> bool {
    match export {
        // v_noexport: never export.
        2 => false,
        // v_ifset: export only if the variable was actually set somewhere.
        3 => origin != o_default,
        // v_default: export an exportable variable unless its origin forbids
        // it (default/automatic vars, or non-command/env vars when
        // `export_all_variables` is off).
        0 => {
            origin != o_default
                && origin != o_automatic
                && exportable
                && (export_all
                    || origin == o_command
                    || origin == o_env
                    || origin == o_env_override)
        }
        // v_export (1) and any unexpected value: export.
        _ => true,
    }
}

/// Should variable `v` be placed in a child process's environment?
///
/// Safe wrapper over [`should_export_decision`]: it borrows the variable and
/// returns a plain `bool`. The `export_all_variables` flag is read from the
/// owned `Options` through the `with_options` borrow channel
/// ([`crate::entry::opt_export_all_variables`]), so this is fully safe —
/// no `unsafe` and no global remain.
pub fn should_export(ctx: &crate::execctx::ExecContext, v: &variable) -> bool {
    let export_all = crate::entry::opt_export_all_variables(ctx);
    should_export_decision(v.export(), v.origin(), v.exportable() != 0, export_all)
}
/// # Safety
///
/// C-style API operating on raw pointers inherited from the c2rust
/// translation; all pointer arguments must be valid for the call.
pub unsafe fn target_environment(
    ctx: &crate::execctx::ExecContext,
    file: Option<FileId>,
    recursive: i32,
) -> Result<*mut *mut ::core::ffi::c_char, crate::build_result::BuildError> {
    let set_list: *mut variable_set_list;
    // For a target context, build the transient per-file variable chain and
    // install it as current so the nested `recursively_expand_for_file` calls
    // (which expand in `current_variable_set_list`) see the file's scope. The
    // chain is freed before returning.
    let mut owned_list: *mut variable_set_list = ::core::ptr::null_mut::<variable_set_list>();
    let saved_current: *mut variable_set_list =
        ctx.variable_globals.current_variable_set_list.get();
    if let Some(f) = file {
        // Plain `?`: the set-list swap below has not happened yet, so a
        // rejection here leaves nothing installed to unwind.
        owned_list = build_file_setlist(ctx, f)?;
        ctx.variable_globals
            .current_variable_set_list
            .set(owned_list);
    }
    let mut s: *mut variable_set_list;
    let mut table: HashTable = HashTable {
        ht_vec: ::core::ptr::null::<*mut ::core::ffi::c_void>() as *mut *mut ::core::ffi::c_void,
        ht_hash_1: None,
        ht_hash_2: None,
        ht_compare: None,
        ht_size: 0,
        ht_capacity: 0,
        ht_fill: 0,
        ht_empty_slots: 0,
        ht_collisions: 0,
        ht_lookups: 0,
        ht_rehashes: 0,
        ht_in_map: 0,
    };
    let mut v_slot: *mut *mut variable;
    let mut v_end: *mut *mut variable;
    let result_0: *mut *mut ::core::ffi::c_char;
    let mut result: *mut *mut ::core::ffi::c_char;
    let mut invalid: *const ::core::ffi::c_char = ::core::ptr::null::<::core::ffi::c_char>();
    let mut added_shell: i32 = ctx.shell_var.0.get().value.is_null() as i32;
    let mut found_makelevel: i32 = 0;
    let mut found_mflags: i32 = 0;
    let mut found_makeflags: i32 = 0;
    if file.is_none() {
        ctx.env_recursion
            .0
            .fetch_add(1, ::std::sync::atomic::Ordering::Relaxed);
    }
    if recursive == 0 && crate::entry::opt_jobserver_auth_present(ctx) {
        invalid = jobserver_get_invalid_auth(ctx);
    }
    if file.is_some() {
        set_list = owned_list;
    } else {
        set_list = ctx.variable_globals.current_variable_set_list.get();
    }
    hash_init(
        &raw mut table,
        VARIABLE_BUCKETS as u64,
        Some(variable_hash_1),
        Some(variable_hash_2),
        Some(variable_hash_cmp),
    );
    s = set_list;
    while !s.is_null() {
        // SAFETY: `s` was just checked non-null; read its fields through a
        // checked reference rather than raw pointer derefs.
        let sr = s.as_ref().expect("set-list node is non-null");
        let set: *mut variable_set = sr.set;
        let islocal: i32 = (s == set_list) as i32;
        let isglobal: i32 = (set == ctx.variable_globals.global_variable_set.as_ptr()) as i32;
        // SAFETY: `set` came from a valid set-list node; read the table fields
        // through a checked reference.
        let set_ref = set.as_ref().expect("variable_set is non-null");
        v_slot = set_ref.table.ht_vec as *mut *mut variable;
        v_end = v_slot.offset(set_ref.table.ht_size as isize);
        while v_slot < v_end {
            // SAFETY: `v_slot` ranges over the table's slot array; read the slot
            // through a checked reference.
            let v: *mut variable = *v_slot.as_ref().expect("slot pointer in bounds");
            if !(v.is_null()
                || v as *mut ::core::ffi::c_void == hash_deleted_item as *mut ::core::ffi::c_void)
            {
                let evslot: *mut *mut variable;
                // SAFETY: the slot is occupied (checked above), so `v` is a
                // live, non-null variable; bind a checked reference.
                let vr = v.as_ref().expect("variable in occupied slot is non-null");
                if !(islocal == 0 && vr.private_var() as i32 != 0) {
                    evslot = hash_find_slot(&raw mut table, v as *const ::core::ffi::c_void)
                        as *mut *mut variable;
                    // SAFETY: `hash_find_slot` returns a valid slot pointer; read
                    // the stored entry through a checked reference.
                    let existing: *mut variable =
                        *evslot.as_ref().expect("hash slot pointer is non-null");
                    if existing.is_null()
                        || existing as *mut ::core::ffi::c_void
                            == hash_deleted_item as *mut ::core::ffi::c_void
                    {
                        // `v` is a live, non-null variable taken from an
                        // occupied hash slot just above.
                        if isglobal == 0 || should_export(ctx, vr) {
                            hash_insert_at(
                                &raw mut table,
                                v as *const ::core::ffi::c_void,
                                evslot as *const ::core::ffi::c_void,
                            );
                        }
                    } else {
                        // SAFETY: `existing` is the non-null entry already in the
                        // merged table; bind a checked reference to update it.
                        let er = existing.as_mut().expect("existing variable is non-null");
                        if er.export() as i32 == v_default as i32 {
                            er.set_export(vr.export() as variable_export);
                        }
                    }
                }
            }
            v_slot = v_slot.offset(1_i32 as isize);
        }
        s = sr.next;
    }
    result_0 = xmalloc(
        (table.ht_fill as size_t)
            .wrapping_add(3)
            .wrapping_mul(::core::mem::size_of::<*mut ::core::ffi::c_char>() as size_t),
    ) as *mut *mut ::core::ffi::c_char;
    result = result_0;
    v_slot = table.ht_vec as *mut *mut variable;
    v_end = v_slot.offset(table.ht_size as isize);
    // Held rather than `?`-ed inside the walk: the teardown at the tail — the
    // `env_recursion` decrement, restoring `current_variable_set_list` and
    // freeing the transient per-file chain — has to run on the error path too
    // (the cleanup-paths contract from #561).
    let mut rejected = None;
    while v_slot < v_end {
        if !((*v_slot).is_null()
            || *v_slot as *mut ::core::ffi::c_void == hash_deleted_item as *mut ::core::ffi::c_void)
        {
            let v_0: *mut variable = *v_slot;
            let mut value: *mut ::core::ffi::c_char = (*v_0).value;
            let mut cp: *mut ::core::ffi::c_char = ::core::ptr::null_mut::<::core::ffi::c_char>();
            // `v_0` is a live, non-null variable taken from an
            // occupied hash slot just above.
            if should_export(ctx, &*v_0) {
                if (*v_0).recursive() as i32 != 0
                    && ((*v_0).origin() as i32 != o_env as i32
                        && (*v_0).origin() as i32 != o_env_override as i32
                        || *(*v_0).name as i32
                            == *(b"MAKEFLAGS\0" as *const u8 as *const ::core::ffi::c_char) as i32
                            && (*(*v_0).name as i32 == 0
                                || strcmp(
                                    (*v_0).name.offset(1_i32 as isize),
                                    (b"MAKEFLAGS\0" as *const u8 as *const ::core::ffi::c_char)
                                        .offset(1_i32 as isize),
                                ) == 0))
                {
                    // `current_variable_set_list` is already the file's scope
                    // (installed above when `file` is Some), so expand in that
                    // context with a null file pointer. Since #442 a variable
                    // whose exported value cannot be expanded stops the walk
                    // and travels out instead of ending the process.
                    match recursively_expand_for_file(ctx, v_0, ::core::ptr::null_mut::<file>()) {
                        Ok(expanded) => {
                            cp = expanded;
                            value = cp;
                        }
                        Err(e) => {
                            rejected = Some(e);
                            break;
                        }
                    }
                }
                if added_shell == 0
                    && (*(*v_0).name as i32
                        == *(b"SHELL\0" as *const u8 as *const ::core::ffi::c_char) as i32
                        && (*(*v_0).name as i32 == 0
                            || strcmp(
                                (*v_0).name.offset(1_i32 as isize),
                                (b"SHELL\0" as *const u8 as *const ::core::ffi::c_char)
                                    .offset(1_i32 as isize),
                            ) == 0))
                {
                    added_shell = 1;
                } else if found_makelevel == 0
                    && (*(*v_0).name as i32
                        == *(b"MAKELEVEL\0" as *const u8 as *const ::core::ffi::c_char) as i32
                        && (*(*v_0).name as i32 == 0
                            || strcmp(
                                (*v_0).name.offset(1_i32 as isize),
                                (b"MAKELEVEL\0" as *const u8 as *const ::core::ffi::c_char)
                                    .offset(1_i32 as isize),
                            ) == 0))
                {
                    let mut val: [::core::ffi::c_char; 23] = [0; 23];
                    sprintf(
                        &raw mut val as *mut ::core::ffi::c_char,
                        b"%u\0" as *const u8 as *const ::core::ffi::c_char,
                        ctx.makelevel().wrapping_add(1),
                    );
                    free(cp as *mut ::core::ffi::c_void);
                    cp = xstrdup(&raw mut val as *mut ::core::ffi::c_char);
                    value = cp;
                    found_makelevel = 1;
                } else if !invalid.is_null() {
                    if found_makeflags == 0
                        && (*(*v_0).name as i32
                            == *(b"MAKEFLAGS\0" as *const u8 as *const ::core::ffi::c_char) as i32
                            && (*(*v_0).name as i32 == 0
                                || strcmp(
                                    (*v_0).name.offset(1_i32 as isize),
                                    (b"MAKEFLAGS\0" as *const u8 as *const ::core::ffi::c_char)
                                        .offset(1_i32 as isize),
                                ) == 0))
                    {
                        let mf: *mut ::core::ffi::c_char;
                        let vars: *mut ::core::ffi::c_char;
                        found_makeflags = 1;
                        if !strstr(
                            value,
                            b" --jobserver-auth=\0" as *const u8 as *const ::core::ffi::c_char,
                        ).is_null()
                        {
                            vars =
                                strstr(value, b" -- \0" as *const u8 as *const ::core::ffi::c_char);
                            if vars.is_null() {
                                mf = xstrdup(concat(&[
                                    cstr_bytes_or_empty(value),
                                    cstr_bytes_or_empty(invalid),
                                ]).as_ptr() as *const ::core::ffi::c_char);
                            } else {
                                let lf: size_t =
                                    vars.offset_from(value) as ::core::ffi::c_long as size_t;
                                let li: size_t = strlen(invalid) as size_t;
                                mf = xmalloc(
                                    (strlen(value) as size_t).wrapping_add(li).wrapping_add(1),
                                ) as *mut ::core::ffi::c_char;
                                strcpy(
                                    mempcpy(
                                        mempcpy(
                                            mf as *mut ::core::ffi::c_void,
                                            value as *const ::core::ffi::c_void,
                                            lf as size_t,
                                        ),
                                        invalid as *const ::core::ffi::c_void,
                                        li as size_t,
                                    ) as *mut ::core::ffi::c_char,
                                    vars,
                                );
                            }
                            free(cp as *mut ::core::ffi::c_void);
                            cp = mf;
                            value = cp;
                            if found_mflags != 0 {
                                invalid = ::core::ptr::null::<::core::ffi::c_char>();
                            }
                        }
                    } else if found_mflags == 0
                        && (*(*v_0).name as i32
                            == *(b"MFLAGS\0" as *const u8 as *const ::core::ffi::c_char) as i32
                            && (*(*v_0).name as i32 == 0
                                || strcmp(
                                    (*v_0).name.offset(1_i32 as isize),
                                    (b"MFLAGS\0" as *const u8 as *const ::core::ffi::c_char)
                                        .offset(1_i32 as isize),
                                ) == 0))
                    {
                        found_mflags = 1;
                        if !strstr(
                            value,
                            b" --jobserver-auth=\0" as *const u8 as *const ::core::ffi::c_char,
                        ).is_null()
                            && !((*v_0).origin() as i32 != o_env as i32)
                        {
                            let mf_0 =
                                concat(&[cstr_bytes_or_empty(value), cstr_bytes_or_empty(invalid)]);
                            free(cp as *mut ::core::ffi::c_void);
                            cp = xstrdup(mf_0.as_ptr() as *const ::core::ffi::c_char);
                            value = cp;
                            if found_makeflags != 0 {
                                invalid = ::core::ptr::null::<::core::ffi::c_char>();
                            }
                        }
                    }
                }
                let fresh10 = result;
                result = result.offset(1_i32 as isize);
                *fresh10 = xstrdup(concat(&[
                    cstr_bytes_or_empty((*v_0).name),
                    b"=",
                    cstr_bytes_or_empty(value),
                ]).as_ptr() as *const ::core::ffi::c_char);
                free(cp as *mut ::core::ffi::c_void);
            }
        }
        v_slot = v_slot.offset(1_i32 as isize);
    }
    if added_shell == 0 {
        let shell_var = ctx.shell_var.0.get();
        let fresh11 = result;
        result = result.offset(1_i32 as isize);
        *fresh11 = xstrdup(concat(&[
            cstr_bytes_or_empty(shell_var.name),
            b"=",
            cstr_bytes_or_empty(shell_var.value),
        ]).as_ptr() as *const ::core::ffi::c_char);
    }
    if found_makelevel == 0 {
        let mut val_0: [::core::ffi::c_char; 33] = [0; 33];
        sprintf(
            &raw mut val_0 as *mut ::core::ffi::c_char,
            b"%s=%u\0" as *const u8 as *const ::core::ffi::c_char,
            MAKELEVEL_NAME.as_ptr(),
            ctx.makelevel().wrapping_add(1),
        );
        let fresh12 = result;
        result = result.offset(1_i32 as isize);
        *fresh12 = xstrdup(&raw mut val_0 as *mut ::core::ffi::c_char);
    }
    *result = ::core::ptr::null_mut::<::core::ffi::c_char>();
    hash_free(&mut table, false);
    if file.is_none() {
        ctx.env_recursion
            .0
            .fetch_sub(1, ::std::sync::atomic::Ordering::Relaxed);
    }
    if !owned_list.is_null() {
        ctx.variable_globals
            .current_variable_set_list
            .set(saved_current);
        free_file_setlist(ctx, owned_list);
    }
    match rejected {
        // The environment block is incomplete, so it is released rather than
        // handed to a caller that would treat it as a finished `envp`.
        Some(e) => {
            free(result_0 as *mut ::core::ffi::c_void);
            Err(e)
        }
        None => Ok(result_0),
    }
}
/// Apply the side effect of assigning one of the special variables
/// (`MAKEFLAGS`, `.RECIPEPREFIX`, `.WARNINGS`); any other name is a no-op.
///
/// # Safety
///
/// `var.name` and `var.value` must point to valid NUL-terminated strings, as
/// they do for every variable stored in a variable set.
unsafe fn set_special_var(
    ctx: &crate::execctx::ExecContext,
    var: &variable,
    origin: variable_origin,
) -> Result<(), crate::build_result::BuildError> {
    const WARNINGS: &::core::ffi::CStr = c".WARNINGS";
    match ::core::ffi::CStr::from_ptr(var.name).to_bytes() {
        b"MAKEFLAGS" => crate::entry::reset_makeflags(ctx, &ctx.options, origin)?,
        b".RECIPEPREFIX" => {
            // An empty value restores the default prefix (a tab).
            let new_prefix = match *var.value {
                0 => ::core::ffi::c_char::from_ne_bytes([crate::rule::RECIPEPREFIX_DEFAULT]),
                first => first,
            };
            crate::entry::with_options(ctx, |o| o.cmd_prefix.set(new_prefix));
        }
        b".WARNINGS" => {
            let actions =
                allocated_expand_variable(ctx, WARNINGS.as_ptr(), WARNINGS.count_bytes())?;
            let arg = ::core::ffi::CStr::from_ptr(actions).to_str().unwrap_or("");
            warning::decode_actions(ctx, arg, Some(&var.fileinfo));
            free(actions.cast());
        }
        _ => {}
    }
    Ok(())
}
/// # Safety
///
/// C-style API operating on raw pointers inherited from the c2rust
/// translation; all pointer arguments must be valid for the call.
pub unsafe fn shell_result(
    ctx: &crate::execctx::ExecContext,
    p: *const ::core::ffi::c_char,
) -> Result<*mut ::core::ffi::c_char, crate::build_result::BuildError> {
    let mut args: [*mut ::core::ffi::c_char; 2] =
        [::core::ptr::null_mut::<::core::ffi::c_char>(); 2];
    let saved = ctx.variable_buffer.take();
    initialize_variable_output(ctx);
    args[0_i32 as usize] = p as *mut ::core::ffi::c_char;
    args[1_i32 as usize] = ::core::ptr::null_mut::<::core::ffi::c_char>();
    let outcome = func_shell_base(
        ctx,
        ctx.variable_buffer.ptr(),
        &raw mut args as *mut *mut ::core::ffi::c_char,
        0,
    );
    // The installed buffer is swapped back before the rejection escapes, so the
    // caller's expansion buffer is never left displaced by this shell.
    crate::expand::claim_expansion(outcome.map(|_| ()), swap_variable_buffer(ctx, saved))
}
/// How a variable definition is to be applied: where it came from, which
/// assignment operator produced it, whether it was a conditional (`?=`)
/// assignment, and which variable set it lands in.
///
/// These four always travel together from the parsed assignment into
/// [`do_variable_definition`], so they are bundled rather than passed as
/// separate positional arguments.
#[derive(Clone, Copy, Debug)]
pub struct VariableAssignment {
    pub origin: variable_origin,
    pub flavor: variable_flavor,
    /// `?=`: leave an already-defined variable untouched.
    pub conditional: bool,
    pub scope: variable_scope,
}

/// # Safety
///
/// C-style API operating on raw pointers inherited from the c2rust
/// translation; all pointer arguments must be valid for the call.
pub unsafe fn do_variable_definition(
    ctx: &crate::execctx::ExecContext,
    flocp: *const Floc,
    varname: *const ::core::ffi::c_char,
    value: *const ::core::ffi::c_char,
    assignment: VariableAssignment,
) -> Result<*mut variable, crate::build_result::BuildError> {
    let VariableAssignment {
        origin,
        mut flavor,
        conditional,
        scope,
    } = assignment;
    // Set to false by the one branch that must keep the existing value
    // (appending an empty string); every other branch defines the variable.
    let mut do_define = true;
    let mut newval: *const ::core::ffi::c_char = ::core::ptr::null::<::core::ffi::c_char>();
    let mut alloc_value: *mut ::core::ffi::c_char = ::core::ptr::null_mut::<::core::ffi::c_char>();
    let mut v: *mut variable = ::core::ptr::null_mut::<variable>();
    let mut append: i32 = 0;
    if conditional {
        v = lookup_variable(ctx, varname, strlen(varname) as size_t)?;
        if !v.is_null() {
            return Ok(v);
        }
    }
    match flavor as ::core::ffi::c_uint {
        1 => {
            alloc_value =
                allocated_expand_string_for_file(ctx, value, ::core::ptr::null_mut::<file>())?;
            newval = alloc_value;
        }
        3 => {
            let t: *mut ::core::ffi::c_char =
                allocated_expand_string_for_file(ctx, value, ::core::ptr::null_mut::<file>())?;
            alloc_value = xmalloc((strlen(t) as size_t).wrapping_mul(2).wrapping_add(1))
                as *mut ::core::ffi::c_char;
            let mut np: *mut ::core::ffi::c_char = alloc_value;
            let mut op: *mut ::core::ffi::c_char = t;
            while *op.offset(0_i32 as isize) as i32 != 0 {
                if *op.offset(0_i32 as isize) as i32 == '$' as i32 {
                    let fresh0 = np;
                    np = np.offset(1_i32 as isize);
                    *fresh0 = '$' as i32 as ::core::ffi::c_char;
                }
                let fresh1 = op;
                op = op.offset(1_i32 as isize);
                let fresh2 = np;
                np = np.offset(1_i32 as isize);
                *fresh2 = *fresh1;
            }
            *np = 0;
            free(t as *mut ::core::ffi::c_void);
            newval = alloc_value;
        }
        5 => {
            let q: *mut ::core::ffi::c_char =
                allocated_expand_string_for_file(ctx, value, ::core::ptr::null_mut::<file>())?;
            let produced = shell_result(ctx, q);
            free(q as *mut ::core::ffi::c_void);
            alloc_value = produced?;
            flavor = f_recursive;
            newval = alloc_value;
        }
        2 => {
            newval = value;
        }
        4 | 6 => {
            let mut override_0: i32 = 0;
            if scope as ::core::ffi::c_uint == s_global as i32 as ::core::ffi::c_uint {
                v = lookup_variable(ctx, varname, strlen(varname) as size_t)?;
            } else {
                append = 1;
                v = lookup_variable_in_set(
                    ctx,
                    varname,
                    strlen(varname) as size_t,
                    (*ctx.variable_globals.current_variable_set_list.get()).set,
                )?;
                if let Some(vr) = v.as_ref() {
                    if vr.append() == 0 {
                        append = 0;
                    }
                    if scope as ::core::ffi::c_uint == s_pattern as i32 as ::core::ffi::c_uint
                        && (vr.origin() as i32 == o_env_override as i32
                            || vr.origin() as i32 == o_command as i32)
                    {
                        override_0 = 1;
                        append = 1;
                    }
                }
            }
            if v.is_null() {
                newval = value;
                flavor = f_recursive;
            } else if override_0 != 0 {
                newval = value;
                flavor = f_recursive;
            } else if let Some(vr) = v.as_ref() {
                let oldlen: size_t;
                let vallen: size_t;
                let alloclen: size_t;
                let mut val: *const ::core::ffi::c_char;
                let mut cp: *mut ::core::ffi::c_char;
                let mut tp: *mut ::core::ffi::c_char =
                    ::core::ptr::null_mut::<::core::ffi::c_char>();
                val = value;
                if vr.recursive() != 0 {
                    flavor = f_recursive;
                } else if flavor as ::core::ffi::c_uint
                    != f_append_value as i32 as ::core::ffi::c_uint
                {
                    tp = allocated_expand_string_for_file(
                        ctx,
                        val,
                        ::core::ptr::null_mut::<file>(),
                    )?;
                    val = tp;
                }
                vallen = strlen(val) as size_t;
                if vallen == 0 {
                    alloc_value = tp;
                    do_define = false;
                } else {
                    oldlen = strlen(vr.value) as size_t;
                    alloclen = oldlen.wrapping_add(1).wrapping_add(vallen).wrapping_add(1);
                    alloc_value = xmalloc(alloclen) as *mut ::core::ffi::c_char;
                    cp = alloc_value;
                    if oldlen != 0 {
                        let s: *mut ::core::ffi::c_char;
                        if varname.as_ref().is_some_and(|vn| {
                            *vn as i32
                                == *(b"MAKEFLAGS\0" as *const u8 as *const ::core::ffi::c_char)
                                    as i32
                                && (*vn as i32 == 0
                                    || strcmp(
                                        varname.offset(1_i32 as isize),
                                        (b"MAKEFLAGS\0" as *const u8 as *const ::core::ffi::c_char)
                                            .offset(1_i32 as isize),
                                    ) == 0)
                        }) && {
                            s = strstr(
                                vr.value,
                                b" -- \0" as *const u8 as *const ::core::ffi::c_char,
                            );
                            !s.is_null()
                        } {
                            cp = mempcpy(
                                cp as *mut ::core::ffi::c_void,
                                vr.value as *const ::core::ffi::c_void,
                                s.offset_from(vr.value) as ::core::ffi::c_long as size_t,
                            ) as *mut ::core::ffi::c_char;
                        } else {
                            cp = mempcpy(
                                cp as *mut ::core::ffi::c_void,
                                vr.value as *const ::core::ffi::c_void,
                                oldlen as size_t,
                            ) as *mut ::core::ffi::c_char;
                        }
                        let fresh3 = cp;
                        cp = cp.offset(1_i32 as isize);
                        *fresh3 = ' ' as i32 as ::core::ffi::c_char;
                    }
                    memcpy(
                        cp as *mut ::core::ffi::c_void,
                        val as *const ::core::ffi::c_void,
                        (vallen as size_t).wrapping_add(1),
                    );
                    free(tp as *mut ::core::ffi::c_void);
                    newval = alloc_value;
                }
            }
        }
        // `flavor` comes from the parser's own `variable_flavor` set; a
        // value outside it means the caller built a malformed assignment.
        0 | _ => unreachable!("unhandled variable flavor {flavor}"),
    }
    if do_define {
        if newval.is_null() {
            panic!("assertion failed: newval");
        }
        v = define_variable_in_set(
            ctx,
            varname,
            strlen(varname) as size_t,
            newval,
            origin,
            (flavor as ::core::ffi::c_uint == f_recursive as i32 as ::core::ffi::c_uint
                || flavor as ::core::ffi::c_uint == f_expand as i32 as ::core::ffi::c_uint) as i32,
            if scope as ::core::ffi::c_uint == s_global as i32 as ::core::ffi::c_uint {
                ::core::ptr::null_mut::<variable_set>()
            } else {
                (*ctx.variable_globals.current_variable_set_list.get()).set
            },
            flocp,
        )?;
        // SAFETY: `define_variable_in_set` always returns a valid, non-null
        // `variable` pointer (it either upserts into the set or `xcalloc`s a new
        // entry, aborting on OOM). Bind a checked reference so these flag writes
        // go through a provably-valid reference.
        let vr = v
            .as_mut()
            .expect("define_variable_in_set returns a non-null variable pointer");
        vr.set_append(append as ::core::ffi::c_uint as ::core::ffi::c_uint);
        vr.set_conditional(u32::from(conditional));
    }
    free(alloc_value as *mut ::core::ffi::c_void);
    if let Some(vr) = v.as_ref().filter(|vr| vr.special() != 0) {
        set_special_var(ctx, vr, origin)?;
    }
    Ok(v)
}
/// # Safety
///
/// C-style API operating on raw pointers inherited from the c2rust
/// translation; all pointer arguments must be valid for the call.
pub unsafe fn parse_variable_definition(
    ctx: &crate::execctx::ExecContext,
    str: *const ::core::ffi::c_char,
    var: *mut variable,
) -> *mut ::core::ffi::c_char {
    // The operator-detection state machine now lives in the typed AST layer
    // (`crate::parser`), which parses the line as a safe byte slice. Here we
    // only marshal the result back into the C-facing `struct variable`: the
    // name points into the original buffer (it is not copied or terminated),
    // and the returned pointer is the address just past the operator.
    let bytes = ::core::ffi::CStr::from_ptr(str).to_bytes();
    match crate::parser::assignment_ast(&ctx.db, bytes) {
        None => ::core::ptr::null_mut::<::core::ffi::c_char>(),
        Some(a) => {
            (*var).name = str.add(a.name_start) as *mut ::core::ffi::c_char;
            (*var).length = a.name_len as ::core::ffi::c_uint;
            (*var).set_conditional(a.conditional as ::core::ffi::c_uint);
            (*var).set_flavor(a.flavor.to_variable_flavor());
            (*var).value = str.add(a.value_start) as *mut ::core::ffi::c_char;
            str.add(a.op_end) as *mut ::core::ffi::c_char
        }
    }
}
/// # Safety
///
/// C-style API operating on raw pointers inherited from the c2rust
/// translation; all pointer arguments must be valid for the call.
pub unsafe fn assign_variable_definition(
    ctx: &crate::execctx::ExecContext,
    v: *mut variable,
    line: *const ::core::ffi::c_char,
) -> Result<*mut variable, crate::build_result::BuildError> {
    if parse_variable_definition(ctx, line, v).is_null() {
        return Ok(::core::ptr::null_mut::<variable>());
    }
    // `parse_variable_definition` pointed `name` into `line` (not terminated)
    // and recorded its byte length; copy it out as an owned, NUL-terminated
    // buffer for the expander.
    let parsed = &*v;
    let len = usize::try_from(parsed.length).expect("variable name length fits in usize");
    let mut name = ::core::slice::from_raw_parts(parsed.name.cast::<u8>(), len).to_vec();
    name.push(0);
    install_expanded_variable_name(ctx, v, name.as_ptr().cast())?;
    Ok(v)
}

/// Expand `name` in the global context, install it as `v`'s name, and reject an
/// empty result. Paired with [`fatal_on_empty_variable_name`] here rather than
/// at the call site so `assign_variable_definition` stays the flat sequence it
/// was before the expander started returning `Result` (#442).
///
/// # Safety
///
/// `name` must be a live NUL-terminated string and `v` a valid `variable`.
unsafe fn install_expanded_variable_name(
    ctx: &crate::execctx::ExecContext,
    v: *mut variable,
    name: *const ::core::ffi::c_char,
) -> Result<(), crate::build_result::BuildError> {
    (*v).name = allocated_expand_string_for_file(ctx, name, ::core::ptr::null_mut::<file>())?;
    fatal_on_empty_variable_name(ctx, v)
}

/// Abort with "empty variable name" when `v`'s (already expanded) name is the
/// empty string. Split out of `assign_variable_definition` so that function
/// stays a flat two-branch sequence; this guard is a never-returning error path
/// (the makefile must name the variable being defined), so it is exercised only
/// by the error-handling integration cases, not the unit tests.
///
/// # Safety
///
/// `v` must be a valid `variable` whose `name` points at a live NUL-terminated
/// string, and `ctx` must be valid for diagnostic reporting.
unsafe fn fatal_on_empty_variable_name(
    ctx: &crate::execctx::ExecContext,
    v: *mut variable,
) -> Result<(), crate::build_result::BuildError> {
    if *(*v).name.offset(0_i32 as isize) as i32 == 0 {
        // Since #442 `assign_variable_definition` returns `Result`, so an
        // empty variable name is handed back as a value instead of ending the
        // process — the bridge this comment used to describe is gone.
        return Err(fatal_err(
            ctx,
            &raw mut (*v).fileinfo,
            0,
            b"empty variable name\0" as *const u8 as *const ::core::ffi::c_char,
            &[],
        ));
    }
    Ok(())
}
/// # Safety
///
/// C-style API operating on raw pointers inherited from the c2rust
/// translation; all pointer arguments must be valid for the call.
pub unsafe fn try_variable_definition(
    ctx: &crate::execctx::ExecContext,
    flocp: *const Floc,
    line: *const ::core::ffi::c_char,
    origin: variable_origin,
    scope: variable_scope,
) -> Result<*mut variable, crate::build_result::BuildError> {
    let mut v: variable = variable {
        name: ::core::ptr::null::<::core::ffi::c_char>() as *mut ::core::ffi::c_char,
        value: ::core::ptr::null::<::core::ffi::c_char>() as *mut ::core::ffi::c_char,
        fileinfo: Floc {
            filenm: None,
            lineno: 0,
            offset: 0,
        },
        length: 0,
        recursive: 0,
        append: 0,
        conditional: 0,
        per_target: 0,
        special: 0,
        exportable: 0,
        expanding: 0,
        private_var: 0,
        exp_count: 0,
        flavor: 0,
        origin: 0,
        export: 0,
    };
    // SAFETY: dereference `flocp` only behind the null check; `as_ref` yields a
    // checked reference so the read is provably valid. The `None` arm keeps the
    // zeroed `fileinfo` the initializer above already installed, so a copied
    // default is the same thing the former `else` branch wrote by hand.
    v.fileinfo = flocp.as_ref().copied().unwrap_or(v.fileinfo);
    if assign_variable_definition(ctx, &raw mut v, line)?.is_null() {
        return Ok(::core::ptr::null_mut::<variable>());
    }
    // Held rather than `?`-ed: `v.name` is `malloc`ed and must be released on
    // the error path too, so the free below has to run before the `BuildError`
    // leaves this frame (the cleanup-paths-report contract from #561).
    let defined = do_variable_definition(
        ctx,
        flocp,
        v.name,
        v.value,
        VariableAssignment {
            origin,
            flavor: v.flavor(),
            conditional: v.conditional() != 0,
            scope,
        },
    );
    free(v.name as *mut ::core::ffi::c_void);
    defined
}
// Read-only table (populated once by a c2rust `.init_array` ctor and never
// mutated afterward): `const` avoids the `Sync` bound a `static` would need
// for the raw-pointer `name` fields, and drops the ctor machinery entirely —
// same treatment as job.rs's `default_shell`/`sh_chars`/`sh_cmds`.
// Kept only for the `warn_undefined` test oracle; the shipping code uses the
// safe `BUILTIN_VAR_NAMES`.
#[cfg(test)]
const DEFINED_VARS: [DefinedVars; 13] = [
    DefinedVars {
        name: b"MAKECMDGOALS\0" as *const u8 as *const ::core::ffi::c_char,
        len: (::core::mem::size_of::<[::core::ffi::c_char; 13]>() as size_t).wrapping_sub(1),
    },
    DefinedVars {
        name: b"MAKE_RESTARTS\0" as *const u8 as *const ::core::ffi::c_char,
        len: (::core::mem::size_of::<[::core::ffi::c_char; 14]>() as size_t).wrapping_sub(1),
    },
    DefinedVars {
        name: b"MAKE_TERMOUT\0" as *const u8 as *const ::core::ffi::c_char,
        len: (::core::mem::size_of::<[::core::ffi::c_char; 13]>() as size_t).wrapping_sub(1),
    },
    DefinedVars {
        name: b"MAKE_TERMERR\0" as *const u8 as *const ::core::ffi::c_char,
        len: (::core::mem::size_of::<[::core::ffi::c_char; 13]>() as size_t).wrapping_sub(1),
    },
    DefinedVars {
        name: b"MAKEOVERRIDES\0" as *const u8 as *const ::core::ffi::c_char,
        len: (::core::mem::size_of::<[::core::ffi::c_char; 14]>() as size_t).wrapping_sub(1),
    },
    DefinedVars {
        name: b".DEFAULT\0" as *const u8 as *const ::core::ffi::c_char,
        len: (::core::mem::size_of::<[::core::ffi::c_char; 9]>() as size_t).wrapping_sub(1),
    },
    DefinedVars {
        name: b"-*-command-variables-*-\0" as *const u8 as *const ::core::ffi::c_char,
        len: (::core::mem::size_of::<[::core::ffi::c_char; 24]>() as size_t).wrapping_sub(1),
    },
    DefinedVars {
        name: b"-*-eval-flags-*-\0" as *const u8 as *const ::core::ffi::c_char,
        len: (::core::mem::size_of::<[::core::ffi::c_char; 17]>() as size_t).wrapping_sub(1),
    },
    DefinedVars {
        name: b"VPATH\0" as *const u8 as *const ::core::ffi::c_char,
        len: (::core::mem::size_of::<[::core::ffi::c_char; 6]>() as size_t).wrapping_sub(1),
    },
    DefinedVars {
        name: b"GPATH\0" as *const u8 as *const ::core::ffi::c_char,
        len: (::core::mem::size_of::<[::core::ffi::c_char; 6]>() as size_t).wrapping_sub(1),
    },
    DefinedVars {
        name: b".WARNINGS\0" as *const u8 as *const ::core::ffi::c_char,
        len: (::core::mem::size_of::<[::core::ffi::c_char; 10]>() as size_t).wrapping_sub(1),
    },
    DefinedVars {
        name: b"GNUMAKEFLAGS\0" as *const u8 as *const ::core::ffi::c_char,
        len: (::core::mem::size_of::<[::core::ffi::c_char; 13]>() as size_t).wrapping_sub(1),
    },
    DefinedVars {
        name: ::core::ptr::null::<::core::ffi::c_char>(),
        len: 0,
    },
];
/// Variables that GNU make treats as always defined for the purposes of
/// `warn_undefined`, even when nothing has set them.
const BUILTIN_VAR_NAMES: [&[u8]; 12] = [
    b"MAKECMDGOALS",
    b"MAKE_RESTARTS",
    b"MAKE_TERMOUT",
    b"MAKE_TERMERR",
    b"MAKEOVERRIDES",
    b".DEFAULT",
    b"-*-command-variables-*-",
    b"-*-eval-flags-*-",
    b"VPATH",
    b"GPATH",
    b".WARNINGS",
    b"GNUMAKEFLAGS",
];

/// Whether `name` is one of the always-defined [`BUILTIN_VAR_NAMES`].
fn is_builtin_var(name: &[u8]) -> bool {
    BUILTIN_VAR_NAMES.contains(&name)
}

/// Emit a "reference to undefined variable" warning for `name`, unless `name`
/// is one of the [`BUILTIN_VAR_NAMES`], or the warning is inactive.
pub fn warn_undefined(
    ctx: &crate::execctx::ExecContext,
    name: &[u8],
) -> Result<(), crate::build_result::BuildError> {
    if !warning::is_active(ctx, Type::UndefinedVar) || is_builtin_var(name) {
        return Ok(());
    }
    emit_var_name_warning(
        ctx,
        // SAFETY: `reading_file` is a pointer to the current Floc,
        // set during makefile evaluation; read-only here.
        unsafe { ctx.reading_file.0.get().as_ref() },
        warning::action(ctx, Type::UndefinedVar) == Action::Error,
        "reference to undefined variable",
        name,
    )
}

#[cfg(test)]
mod check_variable_reference_unsafe_oracle {
    use super::*;

    /// Verbatim pre-conversion implementation, preserved as a differential
    /// test oracle.
    unsafe fn check_variable_reference_unsafe_oracle(
        ctx: &crate::execctx::ExecContext,
        name: *const ::core::ffi::c_char,
        length: size_t,
    ) -> Result<(), crate::build_result::BuildError> {
        if !(warning::is_active(ctx, Type::InvalidRef)) {
            return Ok(());
        }
        // The reference is valid unless it contains an unquoted blank or newline.
        let name_bytes = ::core::slice::from_raw_parts(name as *const u8, length);
        if !name_bytes
            .iter()
            .any(|&c| stop_set(c, MAP_BLANK | MAP_NEWLINE))
        {
            return Ok(());
        }
        if warning::is_active(ctx, Type::InvalidRef) {
            return emit_var_name_warning(
                ctx,
                ctx.expanding_var_floc().as_ref(),
                warning::action(ctx, Type::InvalidRef) == Action::Error,
                "invalid variable reference",
                name_bytes,
            );
        }
        Ok(())
    }

    #[test]
    fn safe_matches_oracle() {
        crate::entry::initialize_stopchar_map();
        let names: [&[u8]; 6] = [b"foo", b"foo bar", b"a\nb", b"", b"x\ty", b"$(x)"];
        for action in [Action::Ignore, Action::Warn, Action::Error] {
            let ctx = crate::execctx::ExecContext::default();
            warning::set_action(&ctx, Type::InvalidRef, action);
            for name in names {
                let safe = check_variable_reference(&ctx, None, name);
                // SAFETY: `name` is a live slice of exactly `name.len()` bytes.
                let oracle = unsafe {
                    check_variable_reference_unsafe_oracle(&ctx, name.as_ptr().cast(), name.len())
                };
                assert_eq!(format!("{safe:?}"), format!("{oracle:?}"), "{name:?}");
            }
        }
    }
}
#[cfg(test)]
mod warn_undefined_unsafe_oracle {
    use super::*;

    /// Verbatim pre-conversion implementation, preserved as a differential
    /// test oracle.
    unsafe fn warn_undefined(
        ctx: &crate::execctx::ExecContext,
        name: *const ::core::ffi::c_char,
        len: size_t,
    ) {
        if warning::is_active(ctx, Type::UndefinedVar) {
            let mut dp: *const DefinedVars;
            dp = DEFINED_VARS.as_ptr();
            while !(*dp).name.is_null() {
                if (*dp).len == len
                    && memcmp(
                        (*dp).name as *const ::core::ffi::c_void,
                        name as *const ::core::ffi::c_void,
                        len as size_t,
                    ) == 0
                {
                    return;
                }
                dp = dp.offset(1 as i32 as isize);
            }
            if warning::is_active(ctx, Type::UndefinedVar) {
                // The oracle keeps the original diverging behaviour so it
                // stays faithful to the translated source (AGENTS.md rule 3).
                emit_var_name_warning(
                    ctx,
                    ctx.reading_file.0.get().as_ref(),
                    warning::action(ctx, Type::UndefinedVar) == Action::Error,
                    "reference to undefined variable",
                    ::core::slice::from_raw_parts(name as *const u8, len),
                ).unwrap_or_else(|e| crate::output::exit_on_err(e));
            }
        }
    }

    /// Membership decision mirroring the oracle's `memcmp` scan.
    fn is_builtin_oracle(name: *const ::core::ffi::c_char, len: size_t) -> bool {
        // SAFETY: read-only walk of the process-wide built-in table.
        unsafe {
            let mut dp = DEFINED_VARS.as_ptr();
            while !(*dp).name.is_null() {
                if (*dp).len == len
                    && memcmp(
                        (*dp).name as *const ::core::ffi::c_void,
                        name as *const ::core::ffi::c_void,
                        len as size_t,
                    ) == 0
                {
                    return true;
                }
                dp = dp.offset(1 as i32 as isize);
            }
            false
        }
    }

    /// The observable side effect (whether a warning is emitted) is gated on
    /// the global warning state, which we do not perturb. What this pins down
    /// is the membership decision against `DEFINED_VARS`: the safe version must
    /// classify a name as built-in iff the oracle's `memcmp`-based scan would
    /// have early-returned. Both sides read identical bytes (cast through
    /// platform `c_char`), and we assert agreement across representative inputs
    /// (empty, embedded NUL, high bytes 0x80/0xff, and known built-in names).
    #[test]
    fn differential_membership() {
        let cases: &[&[u8]] = &[
            b"",
            b"\0",
            b"a\0b",
            b".VARIABLES",
            b"MAKE",
            b"MAKEFILE_LIST",
            b"definitely-not-a-builtin",
            &[0x80, 0xff],
            &[b'M', b'A', b'K', b'E', 0xff],
            b"MAKECMDGOAL",
            b"GNUMAKEFLAGSX",
            b"VPATH\0",
        ];
        for &c in cases.iter().chain(BUILTIN_VAR_NAMES.iter()) {
            let safe = is_builtin_var(c);
            let oracle = is_builtin_oracle(c.as_ptr() as *const ::core::ffi::c_char, c.len());
            assert_eq!(safe, oracle, "membership mismatch for {c:?}");
        }
        // Exercise the original oracle entry point. Warning state is inactive
        // in unit tests, so this is a no-op beyond confirming it runs.
        unsafe {
            let ctx = crate::execctx::ExecContext::default();
            warn_undefined(&ctx, b"MAKE\0".as_ptr() as *const ::core::ffi::c_char, 4);
        }
    }
}
unsafe fn set_env_override(item: *const ::core::ffi::c_void, arg: *mut ::core::ffi::c_void) {
    // SAFETY: `reset_env_override` passes `ctx as *const ExecContext as *mut
    // c_void` as `arg` for every walk of this callback (no thread-local
    // needed — the C-style void* arg slot carries context through the
    // hash-table walk directly).
    let ctx = &*(arg as *const crate::execctx::ExecContext);
    let v: *mut variable = item as *mut variable;
    let old: variable_origin = (if crate::entry::env_overrides(ctx) {
        o_env as i32
    } else {
        o_env_override as i32
    }) as variable_origin;
    let new: variable_origin = (if crate::entry::env_overrides(ctx) {
        o_env_override as i32
    } else {
        o_env as i32
    }) as variable_origin;
    if (*v).origin() as ::core::ffi::c_uint == old as ::core::ffi::c_uint {
        (*v).set_origin(new as variable_origin);
    }
}
/// # Safety
///
/// C-style API operating on raw pointers inherited from the c2rust
/// translation; all pointer arguments must be valid for the call.
pub unsafe fn reset_env_override(ctx: &crate::execctx::ExecContext) {
    hash_map_arg(
        &mut (*ctx.variable_globals.global_variable_set.as_ptr()).table,
        set_env_override,
        ctx as *const crate::execctx::ExecContext as *mut ::core::ffi::c_void,
    );
}
unsafe fn print_variable(item: *const ::core::ffi::c_void, arg: *mut ::core::ffi::c_void) {
    let v: *const variable = item as *const variable;
    let prefix: *const ::core::ffi::c_char = arg as *const ::core::ffi::c_char;
    let mut origin: *const ::core::ffi::c_char = ::core::ptr::null::<::core::ffi::c_char>();
    match (*v).origin() as i32 {
        6 => {
            origin = b"automatic\0" as *const u8 as *const ::core::ffi::c_char;
        }
        0 => {
            origin = b"default\0" as *const u8 as *const ::core::ffi::c_char;
        }
        1 => {
            origin = b"environment\0" as *const u8 as *const ::core::ffi::c_char;
        }
        2 => {
            origin = b"makefile\0" as *const u8 as *const ::core::ffi::c_char;
        }
        3 => {
            origin = b"environment under -e\0" as *const u8 as *const ::core::ffi::c_char;
        }
        4 => {
            origin = b"command line\0" as *const u8 as *const ::core::ffi::c_char;
        }
        5 => {
            origin = b"'override' directive\0" as *const u8 as *const ::core::ffi::c_char;
        }
        // o_invalid: never stored on a live variable.
        7 => unreachable!("variable has the invalid origin"),
        _ => {}
    }
    crate::output::trace_parts(&[b"# ", ::core::ffi::CStr::from_ptr(origin).to_bytes()]);
    if (*v).private_var() != 0 {
        crate::output::trace_out(b" private");
    }
    if let Some(filenm) = (*v).fileinfo.filenm {
        crate::output::trace_parts(&[
            b" (from '",
            filenm.to_bytes(),
            b"', line ",
            (*v).fileinfo
                .lineno
                .wrapping_add((*v).fileinfo.offset)
                .to_string()
                .as_bytes(),
            b")",
        ]);
    }
    crate::output::trace_out(b"\n");
    crate::output::trace_out(::core::ffi::CStr::from_ptr(prefix).to_bytes());
    if (*v).recursive() as i32 != 0 && !strchr((*v).value, '\n' as i32).is_null() {
        crate::output::trace_parts(&[
            b"define ",
            ::core::ffi::CStr::from_ptr((*v).name).to_bytes(),
            b"\n",
            ::core::ffi::CStr::from_ptr((*v).value).to_bytes(),
            b"\nendef\n",
        ]);
    } else {
        let assign: &[u8] = if (*v).recursive() as i32 != 0 {
            if (*v).append() as i32 != 0 { b"+" } else { b"" }
        } else {
            b":"
        };
        crate::output::trace_parts(&[
            ::core::ffi::CStr::from_ptr((*v).name).to_bytes(),
            b" ",
            assign,
            b"= ",
        ]);
        // All-blank (but non-empty) values need `$(subst ,,...)` to survive.
        let value_bytes = ::core::ffi::CStr::from_ptr((*v).value).to_bytes();
        let tok = next_token(value_bytes);
        if tok != 0 && tok == value_bytes.len() {
            crate::output::trace_parts(&[b"$(subst ,,", value_bytes, b")"]);
        } else if (*v).recursive() != 0 {
            crate::output::trace_out(value_bytes);
        } else {
            let mut escaped: Vec<u8> = Vec::new();
            for &b in value_bytes {
                if b == b'$' {
                    escaped.push(b'$');
                }
                escaped.push(b);
            }
            crate::output::trace_out(&escaped);
        }
        crate::output::trace_out(b"\n");
    };
}
/// Print every variable in `set` (unprefixed), followed by the set's
/// hash-table statistics.
///
/// The C original also took a line prefix and an "automatic variables only"
/// flag, but its sole remaining caller ([`print_variable_data_base`]) always
/// passed `""` and `0`; per-target sets are printed from
/// [`FileNode::variables`] by [`print_file_variables`] instead.
///
/// # Safety
///
/// `set` must point at a live, initialised [`variable_set`] whose table
/// holds valid `variable` records.
unsafe fn print_variable_set(set: *mut variable_set) {
    let table = &mut (*set).table;
    hash_map_arg(table, print_variable, c"".as_ptr().cast_mut().cast());
    crate::output::trace_out(b"# variable set hash-table stats:\n# ");
    hash_print_stats(table);
    crate::output::trace_out(b"\n");
}
/// # Safety
///
/// C-style API operating on raw pointers inherited from the c2rust
/// translation; all pointer arguments must be valid for the call.
pub unsafe fn print_variable_data_base(ctx: &ExecContext) {
    crate::output::trace_out(b"\n# Variables\n\n");
    print_variable_set(ctx.variable_globals.global_variable_set.as_ptr());
    crate::output::trace_out(b"\n# Pattern-specific Variable Values\n");
    let mut p: *mut PatternVar;
    let mut rules: ::core::ffi::c_uint = 0;
    p = ctx.pattern_vars.0.get();
    while !p.is_null() {
        rules = rules.wrapping_add(1);
        crate::output::trace_parts(&[
            b"\n",
            ::core::ffi::CStr::from_ptr((*p).target).to_bytes(),
            b" :\n",
        ]);
        print_variable(
            &raw mut (*p).variable as *const ::core::ffi::c_void,
            b"# \0" as *const u8 as *const ::core::ffi::c_char as *mut ::core::ffi::c_void,
        );
        p = (*p).next;
    }
    if rules == 0 {
        crate::output::trace_out(b"\n# No pattern-specific variable values.\n");
    } else {
        crate::output::trace_parts(&[
            b"\n# ",
            rules.to_string().as_bytes(),
            b" pattern-specific variable values",
        ]);
    };
}
/// Print the per-target variable set of `file` (the automatic variables), each
/// line prefixed with `"# "`. Reads from [`FileNode::variables`] rather than the
/// legacy per-file `variable_set_list`.
pub fn print_file_variables(ctx: &ExecContext, file: FileId) {
    let Some(node) = ctx.filenodes.get(file) else {
        return;
    };
    let vars = {
        let guard = node.lock().expect("file node poisoned");
        guard.variables.clone()
    };
    let prefix = b"# \0";
    vars.iter()
        .filter(|tv| tv.origin == VarOrigin::Automatic)
        .for_each(|tv| {
            // SAFETY: `cv` borrows the NUL-terminated buffers held in the tuple,
            // which outlive the `print_variable` call below.
            let (cv, _n, _v) = c_variable_from_target(ctx, tv);
            unsafe {
                print_variable(
                    &raw const cv as *const ::core::ffi::c_void,
                    prefix.as_ptr() as *mut ::core::ffi::c_void,
                );
            }
        });
    // NOTE (slice5 boundary): the legacy path also emitted hash-table stats for
    // the per-file `variable_set`; the `FileNode` store has no hash table, so
    // those stats lines are intentionally dropped.
}
/// Print the per-target variable set of `file` (the non-automatic variables),
/// each line prefixed with `"<target>: "`. Reads from [`FileNode::variables`].
pub fn print_target_variables(ctx: &ExecContext, file: FileId) {
    let Some(node) = ctx.filenodes.get(file) else {
        return;
    };
    let (vars, name) = {
        let guard = node.lock().expect("file node poisoned");
        (guard.variables.clone(), guard.name.clone())
    };
    // Prefix each variable line with "<target>: ".
    let mut prefix: Vec<u8> = Vec::with_capacity(name.len() + 3);
    prefix.extend_from_slice(&name);
    prefix.extend_from_slice(b": \0");
    vars.iter()
        .filter(|tv| tv.origin != VarOrigin::Automatic)
        .for_each(|tv| {
            // SAFETY: `cv` borrows the NUL-terminated buffers held in the tuple,
            // which outlive the `print_variable` call below.
            let (cv, _n, _v) = c_variable_from_target(ctx, tv);
            unsafe {
                print_variable(
                    &raw const cv as *const ::core::ffi::c_void,
                    prefix.as_mut_ptr() as *mut ::core::ffi::c_void,
                );
            }
        });
}

#[cfg(test)]
mod should_export_tests {
    use super::{
        o_automatic, o_command, o_default, o_env, o_env_override, should_export_decision, v_default,
        v_export, v_ifset, v_noexport,
    };

    #[test]
    fn noexport_never_exports() {
        // v_noexport wins regardless of origin / exportable / export_all.
        assert!(!should_export_decision(v_noexport, o_command, true, true));
        assert!(!should_export_decision(v_noexport, o_env, true, false));
    }

    #[test]
    fn export_always_exports() {
        assert!(should_export_decision(v_export, o_default, false, false));
        assert!(should_export_decision(v_export, o_automatic, false, false));
    }

    #[test]
    fn ifset_exports_unless_default_origin() {
        assert!(!should_export_decision(v_ifset, o_default, true, true));
        assert!(should_export_decision(v_ifset, o_command, false, false));
        assert!(should_export_decision(v_ifset, o_env, false, false));
    }

    #[test]
    fn default_mode_respects_origin_and_export_all() {
        // Not exportable -> never.
        assert!(!should_export_decision(v_default, o_command, false, true));
        // default / automatic origins -> never, even if exportable & export_all.
        assert!(!should_export_decision(v_default, o_default, true, true));
        assert!(!should_export_decision(v_default, o_automatic, true, true));
        // command / env / env_override always export when exportable.
        assert!(should_export_decision(v_default, o_command, true, false));
        assert!(should_export_decision(v_default, o_env, true, false));
        assert!(
            should_export_decision(v_default, o_env_override, true, false)
        );
        // Other origins (e.g. file/makefile) only export when export_all is set.
        let o_file = 2; // some non-command/env origin
        assert!(!should_export_decision(v_default, o_file, true, false));
        assert!(should_export_decision(v_default, o_file, true, true));
    }
}

/// Differential test: the rewritten [`create_pattern_var`] must build the same
/// pattern-variable list (order, lengths, target/suffix pointers) and the same
/// per-length cache as the original c2rust implementation, preserved verbatim.
#[cfg(test)]
mod create_pattern_var_unsafe_oracle {
    use {
        super::{PatternVar, create_pattern_var, size_t, strlen},
        crate::{execctx::ExecContext, misc::xcalloc},
        ::std::ffi::CString,
    };

    unsafe fn create_pattern_var_unsafe_oracle(
        ctx: &ExecContext,
        target: *const ::core::ffi::c_char,
        suffix: *const ::core::ffi::c_char,
    ) -> *mut PatternVar {
        let len: size_t = strlen(target) as size_t;
        let p: *mut PatternVar =
            xcalloc(::core::mem::size_of::<PatternVar>() as size_t) as *mut PatternVar;
        let last_pattern_vars = ctx.last_pattern_vars.0.as_ptr();
        if !ctx.pattern_vars.0.get().is_null() {
            if len < 256 && !(*last_pattern_vars)[len as usize].is_null() {
                (*p).next = (*(*last_pattern_vars)[len as usize]).next;
                (*(*last_pattern_vars)[len as usize]).next = p;
            } else {
                let mut v: *mut *mut PatternVar;
                v = ctx.pattern_vars.0.as_ptr();
                loop {
                    if (*v).is_null() || (**v).len > len {
                        (*p).next = *v;
                        *v = p;
                        break;
                    } else {
                        v = &raw mut (**v).next;
                    }
                }
            }
        } else {
            ctx.pattern_vars.0.set(p);
            (*p).next = ::core::ptr::null_mut::<PatternVar>();
        }
        (*p).target = target;
        (*p).len = len;
        (*p).suffix = suffix.offset(1_i32 as isize);
        if len < 256 {
            (*last_pattern_vars)[len as usize] = p;
        }
        p
    }

    type Snapshot = Vec<(*const ::core::ffi::c_char, size_t, *const ::core::ffi::c_char)>;

    /// Walks the list head-to-tail and records each node's identity fields,
    /// plus which list position each cache slot points at.
    unsafe fn snapshot(ctx: &ExecContext) -> (Snapshot, Vec<(usize, Option<usize>)>) {
        let mut nodes = Vec::new();
        let mut order = Vec::new();
        let mut p = ctx.pattern_vars.0.get();
        while let Some(node) = p.as_ref() {
            nodes.push((node.target, node.len, node.suffix));
            order.push(p);
            p = node.next;
        }
        let cache = ctx
            .last_pattern_vars
            .0
            .get()
            .iter()
            .enumerate()
            .filter(|(_, c)| !c.is_null())
            .map(|(len, c)| (len, order.iter().position(|o| o == c)))
            .collect();
        (nodes, cache)
    }

    #[test]
    fn rewritten_list_matches_oracle() {
        // Mix of repeated, shorter, longer and >= 256-byte (uncached) targets,
        // with the `%` at varying offsets.
        let long_a = format!("{}%", "a".repeat(300));
        let long_b = format!("%{}", "b".repeat(300));
        let long_c = format!("{}%", "c".repeat(255));
        let targets: Vec<CString> = [
            "%.o",
            "%.c",
            "lib%.a",
            "%",
            "x%",
            "%.o",
            long_a.as_str(),
            "a%b",
            long_b.as_str(),
            long_c.as_str(),
            "%.oo",
            "%",
            "dir/%.o",
            long_a.as_str(),
            "%.h",
        ]
        .iter()
        .map(|s| CString::new(*s).unwrap())
        .collect();

        let new_ctx = ExecContext::default();
        let old_ctx = ExecContext::default();
        // SAFETY: every target is a live NUL-terminated `CString` that
        // outlives both contexts, `suffix` points at its `%`, and both
        // contexts are fresh so their lists hold only entries made here.
        unsafe {
            for t in &targets {
                let pct = t.as_bytes().iter().position(|&b| b == b'%').unwrap();
                let suffix = t.as_ptr().add(pct);
                let a = create_pattern_var(&new_ctx, t.as_ptr(), suffix);
                let b = create_pattern_var_unsafe_oracle(&old_ctx, t.as_ptr(), suffix);
                assert_eq!((*a).len, (*b).len);
                assert_eq!((*a).suffix, (*b).suffix);
                assert_eq!(snapshot(&new_ctx), snapshot(&old_ctx));
            }
            let (nodes, _) = snapshot(&new_ctx);
            assert_eq!(nodes.len(), targets.len());
            assert!(nodes.windows(2).all(|w| w[0].1 <= w[1].1));
        }
    }
}

/// Differential test: the new safe [`should_export`] must agree byte-for-byte
/// with the original c2rust unsafe implementation across every relevant input.
#[cfg(test)]
mod should_export_unsafe_oracle {
    use {
        super::{
            o_automatic, o_command, o_default, o_env, o_env_override, o_file, o_invalid, o_override,
            should_export, should_export_decision, v_default, v_export, v_ifset, v_noexport,
            variable, variable_export, variable_origin,
        },
        crate::entry::{install_default_exec_context_for_test, with_options},
    };

    /// Original c2rust implementation, preserved as the behavioral oracle (raw
    /// `*const variable`, `i32` result). The `export_all_variables` flag now
    /// lives on the owned `Options`, read through the `with_options` channel.
    unsafe fn should_export_oracle(ctx: &crate::execctx::ExecContext, v: *const variable) -> i32 {
        let v = v
            .as_ref()
            .expect("should_export requires a non-null variable");
        should_export_decision(
            v.export(),
            v.origin(),
            v.exportable() != 0,
            with_options(ctx, |o| o.export_all_variables.get()),
        ) as i32
    }

    /// Build a zeroed `variable` carrying just the fields `should_export`
    /// inspects, so both implementations see identical state.
    fn make_var(export: variable_export, origin: variable_origin, exportable: bool) -> variable {
        // SAFETY: `variable` is `#[repr(C)]` and all-zeroes is a valid bit
        // pattern (null pointers, cleared bitfields); only the export/origin/
        // exportable fields are then set.
        let mut v: variable = unsafe { ::core::mem::zeroed() };
        v.set_export(export);
        v.set_origin(origin);
        v.set_exportable(exportable as ::core::ffi::c_uint);
        v
    }

    #[test]
    fn safe_matches_oracle_over_full_cross_product() {
        let exports = [v_default, v_export, v_noexport, v_ifset];
        let origins = [
            o_default,
            o_env,
            o_file,
            o_env_override,
            o_command,
            o_override,
            o_automatic,
            o_invalid,
        ];
        // Toggle the owned `Options` flag both ways through the borrow channel,
        // restoring it afterwards so the test leaves no residue in shared state.
        let ctx = install_default_exec_context_for_test();
        let saved = with_options(ctx, |o| o.export_all_variables.get());
        for &export_all in &[false, true] {
            with_options(ctx, |o| o.export_all_variables.set(export_all));
            for &export in &exports {
                for &origin in &origins {
                    for &exportable in &[false, true] {
                        let v = make_var(export, origin, exportable);
                        // SAFETY: `v` is a live local.
                        let oracle = unsafe { should_export_oracle(ctx, &raw const v) };
                        let safe = should_export(ctx, &v) as i32;
                        assert_eq!(
                            safe, oracle,
                            "mismatch: export={export} origin={origin} exportable={exportable} \
                             export_all={export_all}"
                        );
                    }
                }
            }
        }
        // Restore the previous value through the borrow channel.
        with_options(ctx, |o| o.export_all_variables.set(saved));
    }
}

#[cfg(test)]
mod env_recursion_tests {
    use {super::env_recursion, std::sync::atomic::Ordering};

    /// `env_recursion()` is a plain load of `ctx.env_recursion`, so it agrees
    /// with a direct load. Each test gets its own `ExecContext`, so this
    /// doesn't need to worry about a shared production counter.
    #[test]
    fn env_recursion_reflects_the_counter() {
        let ctx = crate::execctx::ExecContext::default();
        assert_eq!(
            env_recursion(&ctx),
            ctx.env_recursion.0.load(Ordering::Relaxed)
        );
    }

    /// The fetch_add/fetch_sub the enter/leave paths use round-trip back to the
    /// starting value.
    #[test]
    fn env_recursion_add_sub_round_trips() {
        let ctx = crate::execctx::ExecContext::default();
        ctx.env_recursion.0.fetch_add(1, Ordering::Relaxed);
        assert_eq!(env_recursion(&ctx), 1);
        ctx.env_recursion.0.fetch_sub(1, Ordering::Relaxed);
        assert_eq!(env_recursion(&ctx), 0);
    }
}

#[cfg(test)]
mod initialize_file_variables_tests {
    use {super::initialize_file_variables, crate::file::enter_file, std::sync::Mutex};

    // The pattern-var database / global sets are process-wide; serialize so
    // these tests don't race other variable-layer tests.
    static GLOBAL_VARS_LOCK: Mutex<()> = Mutex::new(());

    /// With `reading != 0` the pattern-variable scan is skipped, so the call is
    /// a no-op on a fresh node: `pat_searched` stays clear.
    #[test]
    fn reading_nonzero_skips_pattern_search() {
        let _g = GLOBAL_VARS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        crate::entry::initialize_stopchar_map();
        let ctx = crate::execctx::ExecContext::default();
        let f = enter_file(&ctx, b"ifv_probe_target");
        initialize_file_variables(&ctx, f, 1).expect("initialize_file_variables rejected");
        let node = ctx.filenodes.get(f).expect("interned");
        assert!(
            !node.lock().unwrap().pat_searched,
            "reading!=0 must not run (or record) the pattern search"
        );
    }

    /// With `reading == 0`, the pattern-variable search arm runs once. A target
    /// name that matches no defined pattern variable yields no match, but the
    /// search is still recorded by latching `pat_searched`.
    #[test]
    fn reading_zero_runs_pattern_search_and_latches() {
        let _g = GLOBAL_VARS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        crate::entry::initialize_stopchar_map();
        let ctx = crate::execctx::ExecContext::default();
        let f = enter_file(&ctx, b"ifv_reading0_unmatched_probe");
        {
            let node = ctx.filenodes.get(f).expect("interned");
            assert!(!node.lock().unwrap().pat_searched, "starts un-searched");
        }
        initialize_file_variables(&ctx, f, 0).expect("initialize_file_variables rejected");
        let node = ctx.filenodes.get(f).expect("interned");
        assert!(
            node.lock().unwrap().pat_searched,
            "pattern search ran and was recorded"
        );
    }

    /// A second `reading == 0` call is a no-op once `pat_searched` is set: the
    /// search is performed at most once per file.
    #[test]
    fn pattern_search_runs_at_most_once() {
        let _g = GLOBAL_VARS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        crate::entry::initialize_stopchar_map();
        let ctx = crate::execctx::ExecContext::default();
        let f = enter_file(&ctx, b"ifv_probe_once");
        initialize_file_variables(&ctx, f, 0).expect("initialize_file_variables rejected");
        initialize_file_variables(&ctx, f, 0).expect("initialize_file_variables rejected");
        let node = ctx.filenodes.get(f).expect("interned");
        assert!(node.lock().unwrap().pat_searched);
    }

    /// A pattern-specific definition whose value cannot be expanded is now a
    /// rejection travelling out of `initialize_file_variables`, not a
    /// `process::exit` from inside the variable layer. #577 wired the arm but
    /// could not reach it: `do_variable_definition` had no `Err` return of its
    /// own until this slice made `allocated_expand_string_for_file` fallible.
    ///
    /// The teardown is checked alongside the verdict: the search runs inside a
    /// throwaway variable scope, and the error path has to put the caller's set
    /// list back before returning (the cleanup-paths contract from #561).
    #[test]
    fn rejected_pattern_variable_propagates_and_restores_the_scope() {
        let _g = GLOBAL_VARS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        crate::entry::initialize_stopchar_map();
        let ctx = crate::execctx::ExecContext::default();
        // SAFETY: the pattern-var database and the function table are the
        // legacy pointer machinery; every string handed across is a
        // NUL-terminated `CString`, and the context is fresh.
        unsafe {
            crate::function::hash_init_function_table(&ctx);
            crate::variable::init_hash_global_variable_set(&ctx);
            let target = ::std::ffi::CString::new("%.o").unwrap();
            let pv = super::create_pattern_var(&ctx, target.as_ptr(), target.as_ptr().add(0));
            let name = ::std::ffi::CString::new("IFV_BAD").unwrap();
            // `$(word 1)` is a well-formed reference to a builtin called with
            // the wrong number of arguments, so expanding it is refused.
            let value = ::std::ffi::CString::new("$(word 1)").unwrap();
            (*pv).variable.name = name.as_ptr() as *mut ::core::ffi::c_char;
            (*pv).variable.value = value.as_ptr() as *mut ::core::ffi::c_char;
            (*pv).variable.set_origin(super::o_file);
            // `f_expand` (`::=`) rather than `f_simple`: the simple flavour is
            // routed straight to `define_variable_in_set`, which never expands.
            (*pv).variable.set_flavor(super::f_expand);

            let before = ctx.variable_globals.current_variable_set_list.get();
            let f = enter_file(&ctx, b"ifv_reject_probe.o");
            let outcome = initialize_file_variables(&ctx, f, 0);

            assert!(
                matches!(outcome, Err(crate::build_result::BuildError::Failure)),
                "a rejected pattern-specific definition must come back as a value"
            );
            assert_eq!(
                ctx.variable_globals.current_variable_set_list.get(),
                before,
                "the throwaway scope must be torn down on the error path too"
            );
            assert!(
                !ctx.filenodes.get(f).unwrap().lock().unwrap().pat_searched,
                "an incomplete search must not be recorded as done"
            );
        }
    }

    /// A file with a `parent` recurses into the parent first, latching the
    /// parent's `pat_searched` too (the non-null-`parent` arm).
    #[test]
    fn parent_chains_into_parent_scope() {
        let _g = GLOBAL_VARS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        crate::entry::initialize_stopchar_map();
        let ctx = crate::execctx::ExecContext::default();
        let parent = enter_file(&ctx, b"ifv_parent_probe");
        let child = enter_file(&ctx, b"ifv_child_probe");
        ctx.filenodes.get(child).unwrap().lock().unwrap().parent = Some(parent);

        initialize_file_variables(&ctx, child, 0).expect("initialize_file_variables rejected");

        assert!(
            ctx.filenodes
                .get(parent)
                .unwrap()
                .lock()
                .unwrap()
                .pat_searched,
            "parent's pattern search ran via recursion"
        );
        assert!(
            ctx.filenodes
                .get(child)
                .unwrap()
                .lock()
                .unwrap()
                .pat_searched,
            "child's pattern search ran"
        );
    }
}

#[cfg(test)]
mod lookup_pattern_var_tests {
    use {
        super::{
            PatternVar, create_pattern_var, lookup_pattern_var, pattern_var_matches, strcmp,
            strncmp,
        },
        crate::{execctx::ExecContext, ffi_types::size_t},
        ::std::ffi::CString,
    };

    /// The c2rust translation of `lookup_pattern_var`, kept verbatim as a
    /// differential oracle for the slice-based rewrite.
    unsafe fn lookup_pattern_var_unsafe_oracle(
        ctx: &ExecContext,
        start: *mut PatternVar,
        target: *const ::core::ffi::c_char,
        targlen: size_t,
    ) -> *mut PatternVar {
        let mut p: *mut PatternVar;
        p = if !start.is_null() {
            (*start).next
        } else {
            ctx.pattern_vars.0.get()
        };
        while !p.is_null() {
            let stem: *const ::core::ffi::c_char;
            let stemlen: size_t;
            if !((*p).len > targlen) {
                stem = target.offset(
                    ((*p).suffix.offset_from((*p).target) as ::core::ffi::c_long - 1) as isize,
                );
                stemlen = targlen.wrapping_sub((*p).len).wrapping_add(1);
                if !(stem > target
                    && !(strncmp(
                        (*p).target,
                        target,
                        stem.offset_from(target) as ::core::ffi::c_long as size_t,
                    ) == 0))
                    && *(*p).suffix as i32 == *stem.offset(stemlen as isize) as i32
                    && (*(*p).suffix as i32 == 0
                        || *(*p).suffix.offset(1_i32 as isize) as i32
                            == *stem.offset(stemlen.wrapping_add(1) as isize) as i32
                            && (*(*p).suffix.offset(1_i32 as isize) as i32 == 0
                                || strcmp(
                                    ((*p).suffix.offset(1_i32 as isize)
                                        as *const ::core::ffi::c_char)
                                        .offset(1_i32 as isize),
                                    (stem.offset(stemlen.wrapping_add(1) as isize)
                                        as *const ::core::ffi::c_char)
                                        .offset(1_i32 as isize),
                                ) == 0))
                {
                    break;
                }
            }
            p = (*p).next;
        }
        p
    }

    #[test]
    fn pattern_var_matches_prefix_and_suffix() {
        assert!(pattern_var_matches(b"%.o", 0, b"foo.o"));
        assert!(pattern_var_matches(b"%", 0, b"x"));
        assert!(pattern_var_matches(b"lib%.a", 3, b"libfoo.a"));
        assert!(pattern_var_matches(b"lib%.a", 3, b"libx.a"));
        assert!(!pattern_var_matches(b"lib%.a", 3, b"lib.a"));
        assert!(!pattern_var_matches(b"%.o", 0, b".o"));
        assert!(!pattern_var_matches(b"%.o", 0, b"foo.c"));
        assert!(!pattern_var_matches(b"a%", 1, b"ba"));
    }

    /// Every match the rewrite reports, in order, equals the oracle's.
    #[test]
    fn lookup_matches_unsafe_oracle() {
        let ctx = ExecContext::default();
        let patterns: Vec<(CString, usize)> = [
            "%.o", "%", "lib%.a", "foo%", "%bar.o", "a%b", "x%", "%.oo", "f%.o", "%o",
        ]
        .iter()
        .map(|s| {
            let percent = s.find('%').unwrap();
            (CString::new(*s).unwrap(), percent)
        })
        .collect();
        // SAFETY: each pattern is a NUL-terminated `CString` outliving `ctx`'s
        // use of it, and the suffix pointer is one past its `%`.
        for (pat, percent) in &patterns {
            unsafe {
                create_pattern_var(&ctx, pat.as_ptr(), pat.as_ptr().add(*percent));
            }
        }
        let targets: [&str; 12] = [
            "foo.o", "libfoo.a", "lib.a", "foobar.o", "ab", "axb", "x", "o", "f.o", "", "bar.o",
            "foo.oo",
        ];
        for t in targets {
            let tc = CString::new(t).unwrap();
            let mut got = Vec::new();
            let mut want = Vec::new();
            // SAFETY: the list was built by `create_pattern_var` above and the
            // target is NUL-terminated with `t.len()` bytes before the NUL.
            unsafe {
                let mut p = lookup_pattern_var(&ctx, ::core::ptr::null_mut(), t.as_bytes());
                while !p.is_null() {
                    got.push(p);
                    p = lookup_pattern_var(&ctx, p, t.as_bytes());
                }
                let len = t.len() as size_t;
                let mut q = lookup_pattern_var_unsafe_oracle(
                    &ctx,
                    ::core::ptr::null_mut(),
                    tc.as_ptr(),
                    len,
                );
                while !q.is_null() {
                    want.push(q);
                    q = lookup_pattern_var_unsafe_oracle(&ctx, q, tc.as_ptr(), len);
                }
            }
            assert_eq!(got, want, "target {t:?}");
        }
    }
}

#[cfg(test)]
mod do_variable_definition_tests {
    use super::{
        VariableAssignment, do_variable_definition, f_recursive, init_hash_global_variable_set,
        o_file, s_global,
    };

    fn assignment(conditional: bool) -> VariableAssignment {
        VariableAssignment {
            origin: o_file,
            flavor: f_recursive,
            conditional,
            scope: s_global,
        }
    }

    /// `?=` defines an unset variable and records it as conditional; a second
    /// `?=` leaves the existing value alone; a plain `=` then overwrites it and
    /// clears the conditional bit.
    #[test]
    fn conditional_assignment_only_defines_unset_variables() {
        crate::entry::initialize_stopchar_map();
        let ctx = crate::execctx::ExecContext::default();
        let name = c"DVD_PROBE";
        // SAFETY: the context is fresh and its global set is initialised before
        // use; every string handed across is a NUL-terminated literal that
        // outlives the call, and the returned `variable` lives in that set.
        unsafe {
            init_hash_global_variable_set(&ctx);
            let first = do_variable_definition(
                &ctx,
                core::ptr::null(),
                name.as_ptr(),
                c"first".as_ptr(),
                assignment(true),
            ).expect("first ?= rejected");
            assert!(!first.is_null());
            assert_eq!(core::ffi::CStr::from_ptr((*first).value), c"first");
            assert_eq!((*first).conditional(), 1);

            let second = do_variable_definition(
                &ctx,
                core::ptr::null(),
                name.as_ptr(),
                c"second".as_ptr(),
                assignment(true),
            ).expect("second ?= rejected");
            assert!(!second.is_null());
            assert_eq!(second, first, "?= hands back the existing variable");
            assert_eq!(core::ffi::CStr::from_ptr((*second).value), c"first");

            let third = do_variable_definition(
                &ctx,
                core::ptr::null(),
                name.as_ptr(),
                c"third".as_ptr(),
                assignment(false),
            ).expect("= rejected");
            assert!(!third.is_null());
            assert_eq!(core::ffi::CStr::from_ptr((*third).value), c"third");
            assert_eq!((*third).conditional(), 0);
        }
    }
}

#[cfg(test)]
mod assign_variable_definition_tests {
    use super::{assign_variable_definition, variable};

    /// When the line is not a variable definition, `parse_variable_definition`
    /// fails and `assign_variable_definition` returns null up front — before any
    /// name allocation or expansion. This early-return arm is the self-contained
    /// half of the function (no global expansion bootstrap needed); the success
    /// arm is driven by the makefile differential suite through a fully
    /// initialized runtime.
    #[test]
    fn rejects_non_definition_line() {
        // The assignment parser keys off the global stopchar map to find the
        // line terminator; initialize it first (idempotent) so the scan stops.
        crate::entry::initialize_stopchar_map();
        let ctx = crate::execctx::ExecContext::default();
        // SAFETY: `assign_variable_definition` is the c2rust raw-pointer API. We
        // pass a freshly zeroed `variable` and a valid NUL-terminated line,
        // matching how `try_variable_definition` calls it. A bare word is not an
        // assignment, so parsing fails and the call returns null without
        // allocating or expanding anything.
        unsafe {
            let mut v: variable = ::core::mem::zeroed();
            let not_def = c"just_a_bare_word";
            let r = assign_variable_definition(&ctx, &raw mut v, not_def.as_ptr())
                .expect("a non-definition line is a reject, not an error");
            assert!(r.is_null(), "a non-definition line yields null");
            assert!(v.name.is_null(), "no name is allocated on the reject path");
        }
    }

    /// A definition whose left-hand side is empty (`= value`) is fatal. Since
    /// #442 `assign_variable_definition` returns `Result`, so the diagnostic
    /// comes back as a value — reaching this line used to end the process, which
    /// is why it sat uncovered.
    #[test]
    fn rejects_empty_variable_name() {
        crate::entry::initialize_stopchar_map();
        let _g = crate::expand::VARIABLE_BUFFER_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let ctx = crate::execctx::ExecContext::default();
        // SAFETY: as above — a zeroed `variable` and a valid NUL-terminated
        // line, exactly the shape `try_variable_definition` passes.
        unsafe {
            crate::function::hash_init_function_table(&ctx);
            super::init_hash_global_variable_set(&ctx);
            for empty in [c"= value", c"  = value", c":= value"] {
                let mut v: variable = ::core::mem::zeroed();
                assert!(
                    matches!(
                        assign_variable_definition(&ctx, &raw mut v, empty.as_ptr()),
                        Err(crate::build_result::BuildError::Failure)
                    ),
                    "an empty left-hand side must be rejected, not defined"
                );
            }
        }
    }

    /// The matching well-formed definition still parses and names the variable,
    /// so the rejection above is about the empty name and nothing else.
    #[test]
    fn accepts_named_definition() {
        crate::entry::initialize_stopchar_map();
        let _g = crate::expand::VARIABLE_BUFFER_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let ctx = crate::execctx::ExecContext::default();
        // SAFETY: as above.
        unsafe {
            crate::function::hash_init_function_table(&ctx);
            super::init_hash_global_variable_set(&ctx);
            let mut v: variable = ::core::mem::zeroed();
            let def = c"FOO = bar";
            let r = assign_variable_definition(&ctx, &raw mut v, def.as_ptr())
                .expect("a well-formed definition is not an error");
            assert!(!r.is_null(), "a well-formed definition yields the variable");
            assert_eq!(
                ::std::ffi::CStr::from_ptr(v.name).to_bytes(),
                b"FOO",
                "the parsed name is the left-hand side"
            );
        }
    }

    /// Verbatim c2rust body of `assign_variable_definition` (alloca buffer +
    /// `memcpy` + manual terminator), kept as a differential oracle for the
    /// slice-based rewrite.
    unsafe fn assign_variable_definition_unsafe_oracle(
        ctx: &crate::execctx::ExecContext,
        v: *mut variable,
        line: *const ::core::ffi::c_char,
    ) -> Result<*mut variable, crate::build_result::BuildError> {
        let mut alloca_allocations: Vec<Vec<u8>> = Vec::new();
        let name: *mut ::core::ffi::c_char;
        if super::parse_variable_definition(ctx, line, v).is_null() {
            return Ok(::core::ptr::null_mut::<variable>());
        }
        alloca_allocations.push(::std::vec::from_elem(
            0,
            (*v).length.wrapping_add(1) as ::core::ffi::c_ulong as usize,
        ));
        name = alloca_allocations.last_mut().unwrap().as_mut_ptr() as *mut ::core::ffi::c_char;
        super::memcpy(
            name as *mut ::core::ffi::c_void,
            (*v).name as *const ::core::ffi::c_void,
            (*v).length as super::size_t,
        );
        *name.offset((*v).length as isize) = 0;
        super::install_expanded_variable_name(ctx, v, name)?;
        Ok(v)
    }

    /// The slice-based rewrite and the preserved oracle agree on the reject,
    /// error and success paths: same null/non-null result, same expanded name.
    #[test]
    fn matches_unsafe_oracle() {
        crate::entry::initialize_stopchar_map();
        let _g = crate::expand::VARIABLE_BUFFER_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let ctx = crate::execctx::ExecContext::default();
        // SAFETY: zeroed `variable`s and valid NUL-terminated lines, the shape
        // `try_variable_definition` passes to both implementations.
        unsafe {
            crate::function::hash_init_function_table(&ctx);
            super::init_hash_global_variable_set(&ctx);
            for line in [
                c"just_a_bare_word",
                c"FOO = bar",
                c"  BAR := baz",
                c"X ?= y",
                c"LONG_NAME_42 += more",
                c"A$(EMPTY)B = c",
                c"= value",
            ] {
                let mut new_v: variable = ::core::mem::zeroed();
                let mut old_v: variable = ::core::mem::zeroed();
                let new_r = assign_variable_definition(&ctx, &raw mut new_v, line.as_ptr());
                let old_r =
                    assign_variable_definition_unsafe_oracle(&ctx, &raw mut old_v, line.as_ptr());
                match (new_r, old_r) {
                    (Ok(n), Ok(o)) => {
                        assert_eq!(n.is_null(), o.is_null(), "{line:?}");
                        if !n.is_null() {
                            assert_eq!(
                                ::std::ffi::CStr::from_ptr(new_v.name),
                                ::std::ffi::CStr::from_ptr(old_v.name),
                                "{line:?}"
                            );
                            assert_eq!(new_v.length, old_v.length, "{line:?}");
                            assert_eq!(new_v.flavor(), old_v.flavor(), "{line:?}");
                        }
                    }
                    (Err(_), Err(_)) => {}
                    _ => panic!("implementations disagree on {line:?}"),
                }
            }
        }
    }
}

#[cfg(test)]
mod variable_cmp_tests {
    use {super::*, ::core::cmp::Ordering};

    /// Verbatim preservation of the original raw-pointer `variable_hash_cmp`
    /// callback, retained as a differential oracle per the project rule for
    /// swapping an unsafe implementation for a safe one.
    ///
    /// SAFETY: callers pass pointers to live `variable` values whose `name`
    /// fields address `length` readable bytes — the same contract the hash
    /// table handed the original callback.
    unsafe fn variable_hash_cmp_unsafe_oracle(
        xv: *const ::core::ffi::c_void,
        yv: *const ::core::ffi::c_void,
    ) -> i32 {
        let x: *const variable = xv as *const variable;
        let y: *const variable = yv as *const variable;
        let result: i32 = (*x).length.wrapping_sub((*y).length) as i32;
        if result != 0 {
            return result;
        }
        if (*x).name == (*y).name {
            0
        } else {
            memcmp(
                (*x).name as *const ::core::ffi::c_void,
                (*y).name as *const ::core::ffi::c_void,
                (*x).length as size_t,
            )
        }
    }

    /// Build a throwaway `variable` whose `name`/`length` denote `bytes`.
    fn var_for(bytes: &[u8]) -> variable {
        // SAFETY: a zeroed `variable` is a valid (inert) value; the tests only
        // read its `name`/`length` fields.
        let mut v: variable = unsafe { ::core::mem::zeroed() };
        v.name = bytes.as_ptr() as *mut ::core::ffi::c_char;
        v.length = bytes.len() as ::core::ffi::c_uint;
        v
    }

    /// Drive the production callback with two name slices.
    fn callback(x: &[u8], y: &[u8]) -> i32 {
        let vx = var_for(x);
        let vy = var_for(y);
        // SAFETY: both variables address live byte slices of the stated length.
        unsafe {
            variable_hash_cmp(
                &raw const vx as *const ::core::ffi::c_void,
                &raw const vy as *const ::core::ffi::c_void,
            )
        }
    }

    /// Drive the verbatim oracle with two name slices.
    fn oracle(x: &[u8], y: &[u8]) -> i32 {
        let vx = var_for(x);
        let vy = var_for(y);
        // SAFETY: both variables address live byte slices of the stated length.
        unsafe {
            variable_hash_cmp_unsafe_oracle(
                &raw const vx as *const ::core::ffi::c_void,
                &raw const vy as *const ::core::ffi::c_void,
            )
        }
    }

    const SAMPLES: &[&[u8]] = &[
        b"", b"a", b"b", b"A", b"ab", b"ba", b"abc", b"abd", b"CC", b"CXX", b"foo", b"foobar",
        b"\xff", b"\x00",
    ];

    #[test]
    fn callback_matches_oracle_in_sign() {
        for &x in SAMPLES {
            for &y in SAMPLES {
                assert_eq!(
                    callback(x, y).signum(),
                    oracle(x, y).signum(),
                    "sign mismatch for {x:?} vs {y:?}",
                );
            }
        }
    }

    #[test]
    fn pure_core_matches_callback_sign() {
        for &x in SAMPLES {
            for &y in SAMPLES {
                let expected = match variable_cmp(x, y) {
                    Ordering::Less => -1,
                    Ordering::Greater => 1,
                    Ordering::Equal => 0,
                };
                assert_eq!(callback(x, y).signum(), expected, "{x:?} vs {y:?}");
            }
        }
    }

    #[test]
    fn orders_by_length_then_bytes() {
        // Shorter names sort first, whatever their bytes.
        assert_eq!(variable_cmp(b"zzz", b"aaaa"), Ordering::Less);
        // Equal length falls back to lexicographic byte order.
        assert_eq!(variable_cmp(b"abc", b"abd"), Ordering::Less);
        assert_eq!(variable_cmp(b"abd", b"abc"), Ordering::Greater);
        assert_eq!(variable_cmp(b"abc", b"abc"), Ordering::Equal);
    }

    #[test]
    fn is_antisymmetric() {
        for &x in SAMPLES {
            for &y in SAMPLES {
                assert_eq!(
                    variable_cmp(x, y),
                    variable_cmp(y, x).reverse(),
                    "{x:?} vs {y:?}",
                );
            }
        }
    }
}

#[cfg(test)]
mod file_context_coverage_tests {
    use super::*;

    /// Install a (default) file's context — swapping `ctx`'s
    /// `current_variable_set_list` and `reading_file` — then restore the
    /// saved values. Exercises both `install_file_context` and
    /// `restore_file_context`. Both fields now live on this test's own
    /// `ExecContext`, so no cross-test serialization lock is needed.
    #[test]
    fn install_then_restore_file_context_roundtrips_globals() {
        unsafe {
            let ctx = crate::execctx::ExecContext::default();
            let saved_list = ctx.variable_globals.current_variable_set_list.get();
            let saved_reading = ctx.reading_file.0.get();

            let mut f = crate::file::File::default();
            let mut oldlist: *mut variable_set_list = ::core::ptr::null_mut();
            let mut oldfloc: *const Floc = ::core::ptr::null();
            install_file_context(&ctx, &raw mut f, &raw mut oldlist, &raw mut oldfloc);
            // The saved-out list is whatever was active before the swap.
            assert_eq!(oldlist, saved_list);
            restore_file_context(&ctx, oldlist, oldfloc);
            let current_list = ctx.variable_globals.current_variable_set_list.get();
            assert_eq!(current_list, saved_list);
            assert_eq!(ctx.reading_file.0.get(), saved_reading);
        }
    }
}

#[cfg(test)]
mod shell_assignment_tests {
    //! Since #442 `shell_result` returns `Result`: a `!=` assignment whose
    //! right-hand side cannot be run comes back as a rejection instead of
    //! ending the process. It installs a variable buffer for the shell's
    //! output, so the swap back has to happen on the rejection path too (the
    //! cleanup-paths contract from #561).

    use {
        super::shell_result,
        crate::{build_result::BuildError, expand::VARIABLE_BUFFER_TEST_LOCK},
        std::ffi::CString,
    };

    fn fresh_ctx() -> crate::execctx::ExecContext {
        crate::entry::initialize_stopchar_map();
        let ctx = crate::execctx::ExecContext::default();
        // SAFETY: fresh context; each table is initialized once.
        unsafe {
            crate::function::hash_init_function_table(&ctx);
            crate::variable::init_hash_global_variable_set(&ctx);
            crate::expand::initialize_variable_output(&ctx);
        }
        ctx
    }

    /// A `SHELL` that cannot be expanded makes the whole shell assignment
    /// fail, and the buffer installed for the output is swapped back before
    /// the rejection leaves the frame.
    #[test]
    fn rejected_shell_restores_the_variable_buffer() {
        let _g = VARIABLE_BUFFER_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let ctx = fresh_ctx();
        // SAFETY: NUL-terminated command; single-threaded fresh context.
        unsafe {
            let name = CString::new("SHELL").unwrap();
            let value = CString::new("$(word 1)").unwrap();
            super::define_variable_in_set(
                &ctx,
                name.as_ptr(),
                5,
                value.as_ptr(),
                super::o_file,
                1,
                ctx.variable_globals.global_variable_set.as_ptr(),
                ::core::ptr::null::<crate::floc::Floc>(),
            ).expect("test fixture defines a well-formed name");
            let outer = ctx.variable_buffer.ptr();

            let cmd = CString::new("echo hi").unwrap();
            assert!(
                matches!(shell_result(&ctx, cmd.as_ptr()), Err(BuildError::Failure))
            );
            assert_eq!(
                ctx.variable_buffer.ptr(),
                outer,
                "the caller's variable buffer must be swapped back in"
            );
        }
    }
}

#[cfg(test)]
mod var_name_rejection_tests {
    //! Since #442 `emit_var_name_warning` returns `Result`, so the
    //! `invalid-ref` policy no longer ends the process from inside the
    //! variable layer: `lookup_variable` and `lookup_variable_in_set` hand the
    //! rejection back to whichever expansion frame asked for the name.

    use {
        super::{lookup_variable, lookup_variable_in_set},
        crate::{
            build_result::BuildError,
            warning::{Action, Type},
        },
        std::ffi::CString,
    };

    fn fresh_ctx() -> crate::execctx::ExecContext {
        crate::entry::initialize_stopchar_map();
        let ctx = crate::execctx::ExecContext::default();
        // SAFETY: fresh context; each table is initialized once.
        unsafe {
            crate::function::hash_init_function_table(&ctx);
            crate::variable::init_hash_global_variable_set(&ctx);
            crate::expand::initialize_variable_output(&ctx);
        }
        crate::warning::set_action(&ctx, Type::InvalidRef, Action::Error);
        ctx
    }

    /// A reference whose name carries an unquoted blank is refused rather than
    /// exiting, and the refusal is the hard `Failure` the C code exited with.
    #[test]
    fn blank_in_reference_is_rejected() {
        let ctx = fresh_ctx();
        let name = CString::new("foo bar").unwrap();
        // SAFETY: `name` outlives the call and its length is exact.
        let outcome = unsafe { lookup_variable(&ctx, name.as_ptr(), 7) };
        assert!(matches!(outcome, Err(BuildError::Failure)));
    }

    /// The set-scoped twin takes the same path, so neither entry point can
    /// still tear the process down on a bad reference.
    #[test]
    fn blank_in_reference_is_rejected_in_set() {
        let ctx = fresh_ctx();
        let name = CString::new("foo\nbar").unwrap();
        // SAFETY: as above; the global set is initialized by `fresh_ctx`.
        let outcome = unsafe {
            lookup_variable_in_set(
                &ctx,
                name.as_ptr(),
                7,
                ctx.variable_globals.global_variable_set.as_ptr(),
            )
        };
        assert!(matches!(outcome, Err(BuildError::Failure)));
    }

    /// Defining a variable whose *name* carries a blank is refused rather than
    /// exiting. This is the arm that retired the last convertible bridge: until
    /// #442 `check_valid_name` called `exit_on_err` from inside the variable
    /// layer, so a bad name in one tenant's makefile ended the process.
    #[test]
    fn blank_in_defined_name_is_rejected() {
        let ctx = fresh_ctx();
        crate::warning::set_action(&ctx, Type::InvalidVar, Action::Error);
        let name = CString::new("foo bar").unwrap();
        let value = CString::new("x").unwrap();
        // SAFETY: both strings outlive the call and the length is exact; the
        // global set is initialized by `fresh_ctx`.
        let outcome = unsafe {
            super::define_variable_in_set(
                &ctx,
                name.as_ptr(),
                7,
                value.as_ptr(),
                super::o_file,
                0,
                ctx.variable_globals.global_variable_set.as_ptr(),
                ::core::ptr::null::<crate::floc::Floc>(),
            )
        };
        assert!(matches!(outcome, Err(BuildError::Failure)));
    }

    /// `undefine` runs the same check, so neither direction can still tear the
    /// process down on a malformed name.
    #[test]
    fn blank_in_undefined_name_is_rejected() {
        let ctx = fresh_ctx();
        crate::warning::set_action(&ctx, Type::InvalidVar, Action::Error);
        let name = CString::new("foo\nbar").unwrap();
        // SAFETY: as above.
        let outcome = unsafe {
            super::undefine_variable_in_set(
                &ctx,
                ::core::ptr::null::<crate::floc::Floc>(),
                name.as_ptr(),
                7,
                super::o_file,
                ctx.variable_globals.global_variable_set.as_ptr(),
            )
        };
        assert!(matches!(outcome, Err(BuildError::Failure)));
    }

    /// `undefine` only removes a variable whose origin is no stronger than the
    /// requested one, treats a null set as the global set, bumps the global
    /// change counter on removal, and is a no-op for an unknown name.
    #[test]
    fn undefine_respects_origin_and_defaults_to_global_set() {
        let ctx = fresh_ctx();
        let name = CString::new("UNDEF_ME").unwrap();
        let value = CString::new("v").unwrap();
        let global = ctx.variable_globals.global_variable_set.as_ptr();
        let changenum = || {
            ctx.variable_changenum
                .0
                .load(::std::sync::atomic::Ordering::Relaxed)
        };
        // SAFETY: `name`/`value` are NUL-terminated and outlive every call;
        // the global set is initialized by `fresh_ctx`.
        unsafe {
            super::define_variable_in_set(
                &ctx,
                name.as_ptr(),
                8,
                value.as_ptr(),
                super::o_override,
                0,
                global,
                ::core::ptr::null(),
            ).expect("well-formed definition");
            let undefine = |origin| {
                super::undefine_variable_in_set(
                    &ctx,
                    ::core::ptr::null(),
                    name.as_ptr(),
                    8,
                    origin,
                    ::core::ptr::null_mut(),
                ).expect("well-formed name")
            };
            let before = changenum();
            // A weaker origin leaves the override in place.
            undefine(super::o_file);
            assert!(!lookup_variable(&ctx, name.as_ptr(), 8).unwrap().is_null());
            assert_eq!(changenum(), before);
            // An equal origin removes it and bumps the counter.
            undefine(super::o_override);
            assert!(lookup_variable(&ctx, name.as_ptr(), 8).unwrap().is_null());
            assert_eq!(changenum(), before + 1);
            // Undefining a missing name changes nothing.
            undefine(super::o_override);
            assert_eq!(changenum(), before + 1);
        }
    }

    /// A well-formed definition still lands, so the flip did not turn ordinary
    /// assignment into an error.
    #[test]
    fn well_formed_definition_still_lands() {
        let ctx = fresh_ctx();
        crate::warning::set_action(&ctx, Type::InvalidVar, Action::Error);
        let name = CString::new("PLAIN").unwrap();
        let value = CString::new("x").unwrap();
        // SAFETY: as above.
        let v = unsafe {
            super::define_variable_in_set(
                &ctx,
                name.as_ptr(),
                5,
                value.as_ptr(),
                super::o_file,
                0,
                ctx.variable_globals.global_variable_set.as_ptr(),
                ::core::ptr::null::<crate::floc::Floc>(),
            )
        }.expect("well-formed name");
        assert!(!v.is_null());
    }

    /// A well-formed name still resolves, so the flip did not turn ordinary
    /// lookups into errors: an undefined name is `Ok(null)`, not `Err`.
    #[test]
    fn well_formed_reference_still_resolves() {
        let ctx = fresh_ctx();
        let name = CString::new("PLAIN").unwrap();
        // SAFETY: as above.
        let v = unsafe { lookup_variable(&ctx, name.as_ptr(), 5) }.expect("well-formed name");
        assert!(v.is_null());
    }

    /// The pre-conversion raw-pointer `check_valid_name`, kept verbatim as a
    /// differential oracle for the safe slice-based version.
    unsafe fn check_valid_name_unsafe_oracle(
        ctx: &crate::execctx::ExecContext,
        flocp: *const crate::floc::Floc,
        name: *const ::core::ffi::c_char,
        length: super::size_t,
    ) -> Result<(), BuildError> {
        use super::{MAP_BLANK, MAP_NEWLINE, emit_var_name_warning, stop_set};
        if !(crate::warning::is_active(ctx, Type::InvalidVar)) {
            return Ok(());
        }
        // The name is valid unless it contains an unquoted blank or newline.
        let name_bytes = ::core::slice::from_raw_parts(name as *const u8, length);
        if !name_bytes
            .iter()
            .any(|&c| stop_set(c, MAP_BLANK | MAP_NEWLINE))
        {
            return Ok(());
        }
        if crate::warning::is_active(ctx, Type::InvalidVar) {
            return emit_var_name_warning(
                ctx,
                flocp.as_ref(),
                crate::warning::action(ctx, Type::InvalidVar) == Action::Error,
                "invalid variable name",
                name_bytes,
            );
        }
        Ok(())
    }

    /// The safe `check_valid_name` agrees with the preserved raw-pointer
    /// version for every policy and a spread of good and bad names.
    #[test]
    fn check_valid_name_matches_unsafe_oracle() {
        let names: [&[u8]; 7] = [
            b"",
            b"PLAIN",
            b"foo bar",
            b"foo\tbar",
            b"foo\nbar",
            b"trailing ",
            b"a$(b)c",
        ];
        let floc = crate::floc::Floc {
            filenm: None,
            lineno: 3,
            offset: 0,
        };
        for action in [Action::Ignore, Action::Warn, Action::Error] {
            let ctx = fresh_ctx();
            crate::warning::set_action(&ctx, Type::InvalidVar, action);
            for name in names {
                for loc in [None, Some(&floc)] {
                    let safe = super::check_valid_name(&ctx, loc, name);
                    let flocp = loc.map_or(::core::ptr::null(), ::core::ptr::from_ref);
                    // SAFETY: `name` is a live slice of exactly `name.len()`
                    // bytes and `flocp` is null or points at `floc`.
                    let oracle = unsafe {
                        check_valid_name_unsafe_oracle(
                            &ctx,
                            flocp,
                            name.as_ptr().cast(),
                            name.len(),
                        )
                    };
                    assert_eq!(
                        format!("{safe:?}"),
                        format!("{oracle:?}"),
                        "action {action:?}, name {:?}",
                        String::from_utf8_lossy(name)
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod special_var_rejection_tests {
    //! Since #442 `set_special_var` returns `Result`, so the makefile-time
    //! `MAKEFLAGS` reassignment it performs no longer needs the
    //! `reset_makeflags_special` bridge: a bad switch in a makefile-assigned
    //! `MAKEFLAGS` travels back out through `do_variable_definition` instead
    //! of ending the process from inside the variable layer.

    use {super::set_special_var, crate::build_result::BuildError, std::ffi::CString};

    fn fresh_ctx() -> crate::execctx::ExecContext {
        crate::entry::initialize_stopchar_map();
        let ctx = crate::execctx::ExecContext::default();
        // SAFETY: fresh context; each table is initialized once.
        unsafe {
            crate::function::hash_init_function_table(&ctx);
            crate::variable::init_hash_global_variable_set(&ctx);
            crate::expand::initialize_variable_output(&ctx);
        }
        ctx
    }

    /// Define `MAKEFLAGS` globally with `value` and hand it to
    /// `set_special_var`, which is the arm `do_variable_definition` takes.
    ///
    /// # Safety
    /// `ctx` must have its global variable set initialized.
    unsafe fn assign_makeflags(
        ctx: &crate::execctx::ExecContext,
        value: &str,
    ) -> Result<*mut super::variable, BuildError> {
        let name = CString::new("MAKEFLAGS").unwrap();
        let cvalue = CString::new(value).unwrap();
        let v = super::define_variable_in_set(
            ctx,
            name.as_ptr(),
            9,
            cvalue.as_ptr(),
            super::o_file,
            0,
            ctx.variable_globals.global_variable_set.as_ptr(),
            ::core::ptr::null::<crate::floc::Floc>(),
        )?;
        set_special_var(ctx, &*v, super::o_file)?;
        Ok(v)
    }

    /// A switch that cannot be decoded is refused rather than exiting.
    #[test]
    fn bad_makeflags_switch_is_rejected() {
        let ctx = fresh_ctx();
        // SAFETY: see `assign_makeflags`; single-threaded fresh context.
        unsafe {
            assert!(matches!(
                assign_makeflags(&ctx, "--output-sync=bogus"),
                Err(BuildError::Failure)
            ));
        }
    }

    /// A well-formed assignment still returns the variable, so the flip did
    /// not turn ordinary `MAKEFLAGS` reassignment into an error.
    #[test]
    fn well_formed_makeflags_still_applies() {
        let ctx = fresh_ctx();
        // SAFETY: as above.
        unsafe {
            let v = assign_makeflags(&ctx, "-k").expect("well-formed switch");
            assert!(!v.is_null());
        }
    }
}

#[cfg(test)]
mod set_special_var_oracle_tests {
    //! Differential test for the slice/`match` rewrite of `set_special_var`
    //! against the c2rust `strcmp`/`.offset()` original, kept verbatim below.

    use {
        super::{
            RECIPEPREFIX_DEFAULT, allocated_expand_variable, free, o_file, set_special_var, size_t,
            strcmp, variable, variable_origin, warning,
        },
        std::ffi::CString,
    };

    unsafe fn set_special_var_unsafe_oracle(
        ctx: &crate::execctx::ExecContext,
        var: *mut variable,
        origin: variable_origin,
    ) -> Result<*mut variable, crate::build_result::BuildError> {
        let Some(varr) = var.as_ref() else {
            return Ok(var);
        };
        let vname: *const ::core::ffi::c_char = varr.name;
        let vn0: i32 = vname.as_ref().map_or(-1, |c| *c as i32);
        if vn0 == *(b"MAKEFLAGS\0" as *const u8 as *const ::core::ffi::c_char) as i32
            && (vn0 == 0
                || strcmp(
                    vname.offset(1_i32 as isize),
                    (b"MAKEFLAGS\0" as *const u8 as *const ::core::ffi::c_char)
                        .offset(1_i32 as isize),
                ) == 0)
        {
            crate::entry::reset_makeflags(ctx, &ctx.options, origin)?;
        } else if vn0 == *(b".RECIPEPREFIX\0" as *const u8 as *const ::core::ffi::c_char) as i32
            && (vn0 == 0
                || strcmp(
                    vname.offset(1_i32 as isize),
                    (b".RECIPEPREFIX\0" as *const u8 as *const ::core::ffi::c_char)
                        .offset(1_i32 as isize),
                ) == 0)
        {
            let new_prefix = (if *varr.value.offset(0_i32 as isize) as i32 == 0 {
                RECIPEPREFIX_DEFAULT
            } else {
                *varr.value.offset(0_i32 as isize) as i32
            }) as ::core::ffi::c_char;
            crate::entry::with_options(ctx, |o| o.cmd_prefix.set(new_prefix));
        } else if vn0 == *(b".WARNINGS\0" as *const u8 as *const ::core::ffi::c_char) as i32
            && (vn0 == 0
                || strcmp(
                    vname.offset(1_i32 as isize),
                    (b".WARNINGS\0" as *const u8 as *const ::core::ffi::c_char)
                        .offset(1_i32 as isize),
                ) == 0)
        {
            let actions: *mut ::core::ffi::c_char = allocated_expand_variable(
                ctx,
                b".WARNINGS\0" as *const u8 as *const ::core::ffi::c_char,
                (::core::mem::size_of::<[::core::ffi::c_char; 10]>() as size_t).wrapping_sub(1),
            )?;
            let arg = ::core::ffi::CStr::from_ptr(actions).to_str().unwrap_or("");
            warning::decode_actions(ctx, arg, Some(&varr.fileinfo));
            free(actions as *mut ::core::ffi::c_void);
        }
        Ok(var)
    }

    fn fresh_ctx() -> crate::execctx::ExecContext {
        crate::entry::initialize_stopchar_map();
        let ctx = crate::execctx::ExecContext::default();
        // SAFETY: fresh context; each table is initialized once.
        unsafe {
            crate::function::hash_init_function_table(&ctx);
            crate::variable::init_hash_global_variable_set(&ctx);
            crate::expand::initialize_variable_output(&ctx);
        }
        ctx
    }

    /// Observable state after an assignment: did it succeed, and the recipe
    /// prefix it left behind.
    type Outcome = (bool, ::core::ffi::c_char);

    /// Define `name = value` globally in a fresh context and run either the
    /// rewrite or the oracle on it.
    fn run(name: &str, value: &str, oracle: bool) -> Outcome {
        let ctx = fresh_ctx();
        let cname = CString::new(name).unwrap();
        let cvalue = CString::new(value).unwrap();
        // SAFETY: `ctx` has its global set initialized; the strings outlive the
        // call and `define_variable_in_set` returns a valid non-null variable.
        unsafe {
            let v = super::define_variable_in_set(
                &ctx,
                cname.as_ptr(),
                name.len(),
                cvalue.as_ptr(),
                o_file,
                0,
                ctx.variable_globals.global_variable_set.as_ptr(),
                ::core::ptr::null::<crate::floc::Floc>(),
            ).expect("define");
            let ok = if oracle {
                set_special_var_unsafe_oracle(&ctx, v, o_file).is_ok_and(|r| r == v)
            } else {
                set_special_var(&ctx, &*v, o_file).is_ok()
            };
            (ok, crate::entry::opt_cmd_prefix(&ctx))
        }
    }

    #[test]
    fn rewrite_matches_oracle() {
        let cases = [
            ("MAKEFLAGS", "-k"),
            ("MAKEFLAGS", "--output-sync=bogus"),
            ("MAKEFLAGS", ""),
            (".RECIPEPREFIX", ">"),
            (".RECIPEPREFIX", ">>"),
            (".RECIPEPREFIX", ""),
            (".WARNINGS", "error"),
            (".WARNINGS", ""),
            ("MAKEFLAGSX", "--output-sync=bogus"),
            (".RECIPEPREFI", ">"),
            ("FOO", "bar"),
            ("M", "x"),
        ];
        for (name, value) in cases {
            assert_eq!(
                run(name, value, false),
                run(name, value, true),
                "{name} = {value:?}"
            );
        }
    }

    #[test]
    fn recipeprefix_sets_and_resets() {
        assert_eq!(
            run(".RECIPEPREFIX", ">", false),
            (true, b'>' as ::core::ffi::c_char)
        );
        assert_eq!(
            run(".RECIPEPREFIX", "", false),
            (true, b'\t' as ::core::ffi::c_char)
        );
    }
}

#[cfg(test)]
mod global_variables_tests {
    use super::{
        TargetVariable, VarOrigin, global_variables, o_command, o_env, o_file,
        snapshot_set_to_targets, target_variable_from_c, variable, variable_set,
    };

    /// The pointer-cursor walk [`snapshot_set_to_targets`] used before the
    /// slice-based [`super::live_variables`] replaced it, preserved verbatim
    /// as the oracle AGENTS.md requires for an unsafe-to-safe conversion.
    ///
    /// Kept byte-for-byte as it was — `.offset()` cursor, `end` sentinel and
    /// all — so the differential test below compares against what actually
    /// shipped rather than against a re-derivation of it.
    ///
    /// # Safety
    /// As the original: `set` must be null or a live `variable_set`.
    unsafe fn snapshot_set_to_targets_unsafe_oracle(set: *mut variable_set) -> Vec<TargetVariable> {
        let mut out: Vec<TargetVariable> = Vec::new();
        let Some(setr) = set.as_ref() else {
            return out;
        };
        let mut slot = setr.table.ht_vec as *mut *mut variable;
        let end = slot.offset(setr.table.ht_size as isize);
        while slot < end {
            let v = *slot;
            if !(v.is_null() || ::core::ptr::eq(v, super::hash_deleted_item as *mut variable)) {
                out.push(target_variable_from_c(&*v));
            }
            slot = slot.offset(1_i32 as isize);
        }
        out
    }

    /// A context whose global set holds one variable of each origin the digest
    /// exclusion rule cares about. Returns the context; the caller reads the
    /// set back through whichever accessor it is exercising.
    fn ctx_with_globals() -> crate::execctx::ExecContext {
        crate::entry::initialize_stopchar_map();
        let ctx = crate::execctx::ExecContext::default();
        // SAFETY: the standard test prelude used throughout this module —
        // initialize the function table and the global variable set, then
        // define through make's own entry point, which is what every real
        // definition goes through.
        unsafe {
            crate::function::hash_init_function_table(&ctx);
            super::init_hash_global_variable_set(&ctx);
            super::define_named(&ctx, b"FROM_FILE\0", c"file-value".as_ptr(), o_file, 0)
                .expect("define FROM_FILE");
            super::define_named(&ctx, b"FROM_ENV\0", c"env-value".as_ptr(), o_env, 0)
                .expect("define FROM_ENV");
            super::define_named(&ctx, b"FROM_CMD\0", c"cmd-value".as_ptr(), o_command, 0)
                .expect("define FROM_CMD");
        }
        ctx
    }

    fn named<'a>(vars: &'a [TargetVariable], name: &str) -> Option<&'a TargetVariable> {
        vars.iter().find(|v| v.name == name.as_bytes())
    }

    /// `print_variable_set` walks the whole global table (printing each
    /// variable and the table stats) without disturbing its contents.
    #[test]
    fn print_variable_set_leaves_the_table_intact() {
        let ctx = ctx_with_globals();
        let set = ctx.variable_globals.global_variable_set.as_ptr();
        let before = ctx
            .variable_globals
            .global_variable_set
            .0
            .get()
            .table
            .ht_fill;
        // SAFETY: `set` is the context's initialised global set, populated
        // above through make's own definition path.
        unsafe { super::print_variable_set(set) };
        let after = ctx.variable_globals.global_variable_set.0.get().table;
        assert_eq!(after.ht_fill, before);
        assert_eq!(
            after.ht_in_map(),
            0,
            "hash_map_arg must clear its in-map flag"
        );
    }

    /// The safe slice walk and the preserved pointer-cursor oracle report the
    /// same records, in the same order, over a real populated set — which is
    /// the whole claim the conversion makes.
    #[test]
    fn slice_walk_matches_the_pointer_cursor_oracle() {
        let ctx = ctx_with_globals();
        // SAFETY: `global_variable_set` is live for the whole test; both
        // walks are synchronous reads with nothing mutating the table in
        // between.
        let (safe, oracle) = unsafe {
            let set = ctx.variable_globals.global_variable_set.as_ptr();
            (
                snapshot_set_to_targets(set),
                snapshot_set_to_targets_unsafe_oracle(set),
            )
        };
        assert_eq!(
            safe, oracle,
            "the slice walk must report exactly what the pointer cursor did"
        );
        assert!(
            named(&safe, "FROM_FILE").is_some(),
            "the fixture set should be non-empty, or the comparison proves nothing"
        );
    }

    /// A set whose table was never populated has a null `ht_vec`, and
    /// `slice::from_raw_parts` is undefined on a null pointer even at length
    /// zero — so the walk must test the pointer, not the size.
    #[test]
    fn an_unpopulated_set_walks_as_empty() {
        let ctx = crate::execctx::ExecContext::default();
        // SAFETY: a default `ExecContext` has a zeroed global set — null
        // `ht_vec`, zero `ht_size` — which is exactly the shape under test.
        let vars =
            unsafe { snapshot_set_to_targets(ctx.variable_globals.global_variable_set.as_ptr()) };
        assert!(vars.is_empty());
        assert!(global_variables(&ctx).is_empty());
    }

    /// The accessor reports every defined global with make's own origin —
    /// the field the plugin host's digest exclusion rule turns on.
    #[test]
    fn reports_every_global_with_its_origin() {
        let ctx = ctx_with_globals();
        let vars = global_variables(&ctx);
        assert_eq!(
            named(&vars, "FROM_FILE").map(|v| v.origin),
            Some(VarOrigin::File)
        );
        assert_eq!(
            named(&vars, "FROM_ENV").map(|v| v.origin),
            Some(VarOrigin::Environment)
        );
        assert_eq!(
            named(&vars, "FROM_CMD").map(|v| v.origin),
            Some(VarOrigin::Command)
        );
        assert_eq!(
            named(&vars, "FROM_FILE").map(|v| v.value.as_slice()),
            Some(b"file-value".as_slice())
        );
    }

    /// Reading the set must not change it. `.VARIABLES` rebuilds its value
    /// into a fresh buffer as a side effect of being looked up, which is the
    /// reason this walks the table instead of expanding that variable — so
    /// assert the thing being measured does not move when measured.
    #[test]
    fn reading_the_set_does_not_disturb_it() {
        let ctx = ctx_with_globals();
        let before = global_variables(&ctx);
        let again = global_variables(&ctx);
        assert_eq!(before, again, "a read must be idempotent");
        assert_eq!(
            before.len(),
            again.len(),
            "reading must not add or drop entries"
        );
    }
}

/// `c_variable_from_target` carries a per-target variable's source location as
/// an interned name, so the transient `variable` needs no file buffer beside it.
#[cfg(test)]
mod c_variable_from_target_tests {
    use super::c_variable_from_target;
    use crate::{execctx::ExecContext, strcache::strcache_iscached, target_var::TargetVariable};

    #[test]
    fn the_source_file_is_interned_and_a_synthetic_variable_has_none() {
        let ctx = ExecContext::default();

        let defined = TargetVariable {
            name: b"V".to_vec(),
            value: b"1".to_vec(),
            defined_in: Some(b"c-variable-test/Makefile".to_vec()),
            defined_lineno: 12,
            ..TargetVariable::default()
        };
        let (cv, _name, _value) = c_variable_from_target(&ctx, &defined);
        let filenm = cv
            .fileinfo
            .filenm
            .expect("the variable carries its file name");
        assert_ne!(
            strcache_iscached(filenm.as_ptr()),
            0,
            "the name is interned"
        );
        assert_eq!(filenm.to_bytes(), b"c-variable-test/Makefile");
        assert_eq!(cv.fileinfo.lineno, 12);

        let synthetic = TargetVariable {
            name: b"S".to_vec(),
            ..TargetVariable::default()
        };
        let (cv, _name, _value) = c_variable_from_target(&ctx, &synthetic);
        assert!(cv.fileinfo.filenm.is_none(), "no source file, no name");
    }
}

#[cfg(test)]
mod lookup_special_var_tests {
    //! Differential test for [`lookup_special_var`]: the pointer-cursor
    //! c2rust translation is kept verbatim below as an oracle, and both
    //! rebuild `.VARIABLES` over the same global set.

    use {
        super::*,
        std::{ffi::CStr, ffi::CString, sync::atomic::Ordering},
    };

    /// The c2rust translation `lookup_special_var` replaced, kept verbatim.
    unsafe fn lookup_special_var_unsafe_oracle(
        ctx: &ExecContext,
        var: *mut variable,
    ) -> *mut variable {
        if variable_changenum(ctx)
            != ctx
                .last_changenum
                .0
                .load(::std::sync::atomic::Ordering::Relaxed)
            && (*(*var).name as i32
                == *(b".VARIABLES\0" as *const u8 as *const ::core::ffi::c_char) as i32
                && (*(*var).name as i32 == 0
                    || strcmp(
                        (*var).name.offset(1_i32 as isize),
                        (b".VARIABLES\0" as *const u8 as *const ::core::ffi::c_char)
                            .offset(1_i32 as isize),
                    ) == 0))
        {
            let mut max: size_t = (strlen((*var).value) as size_t)
                .wrapping_div(500)
                .wrapping_add(1)
                .wrapping_mul(500);
            let mut len: size_t;
            let mut p: *mut ::core::ffi::c_char;
            let gvs = ctx.variable_globals.global_variable_set.as_ptr();
            let mut vp: *mut *mut variable = (*gvs).table.ht_vec as *mut *mut variable;
            let end: *mut *mut variable = vp.offset((*gvs).table.ht_size as isize);
            (*var).value =
                xrealloc((*var).value as *mut ::core::ffi::c_void, max) as *mut ::core::ffi::c_char;
            p = (*var).value;
            len = 0;
            while vp < end {
                if !((*vp).is_null()
                    || *vp as *mut ::core::ffi::c_void
                        == hash_deleted_item as *mut ::core::ffi::c_void)
                {
                    let v: *mut variable = *vp;
                    let l: i32 = (*v).length as i32;
                    len = len.wrapping_add((l + 1) as size_t);
                    if len > max {
                        let off: size_t =
                            p.offset_from((*var).value) as ::core::ffi::c_long as size_t;
                        max = max.wrapping_add((((l + 1) / 500 + 1) * 500) as size_t);
                        (*var).value = xrealloc((*var).value as *mut ::core::ffi::c_void, max)
                            as *mut ::core::ffi::c_char;
                        p = (*var).value.offset(off as isize) as *mut ::core::ffi::c_char;
                    }
                    p = mempcpy(
                        p as *mut ::core::ffi::c_void,
                        (*v).name as *const ::core::ffi::c_void,
                        l as size_t,
                    ) as *mut ::core::ffi::c_char;
                    let fresh4 = p;
                    p = p.offset(1_i32 as isize);
                    *fresh4 = ' ' as i32 as ::core::ffi::c_char;
                }
                vp = vp.offset(1_i32 as isize);
            }
            *p.offset(-(1_i32 as isize)) = 0;
            ctx.last_changenum.0.store(
                variable_changenum(ctx),
                ::std::sync::atomic::Ordering::Relaxed,
            );
        }
        var
    }

    fn fresh_ctx() -> ExecContext {
        crate::entry::initialize_stopchar_map();
        let ctx = ExecContext::default();
        // SAFETY: fresh context; each table is initialized once.
        unsafe {
            crate::function::hash_init_function_table(&ctx);
            init_hash_global_variable_set(&ctx);
            crate::expand::initialize_variable_output(&ctx);
        }
        ctx
    }

    /// Define `name = value` in the global set and return the record.
    ///
    /// # Safety
    /// `ctx` must have its global variable set initialized.
    unsafe fn define_global(ctx: &ExecContext, name: &str, value: &str) -> *mut variable {
        let cname = CString::new(name).unwrap();
        let cvalue = CString::new(value).unwrap();
        define_variable_in_set(
            ctx,
            cname.as_ptr(),
            cname.as_bytes().len(),
            cvalue.as_ptr(),
            o_file,
            0,
            ctx.variable_globals.global_variable_set.as_ptr(),
            ::core::ptr::null::<crate::floc::Floc>(),
        ).expect("valid variable name")
    }

    /// Force the next lookup to rebuild, as if the set had changed.
    fn invalidate(ctx: &ExecContext) {
        ctx.last_changenum.0.store(u64::MAX, Ordering::Relaxed);
    }

    /// # Safety
    /// `var` must be a live record with a NUL-terminated value.
    unsafe fn value_of(var: *mut variable) -> Vec<u8> {
        CStr::from_ptr((*var).value).to_bytes().to_vec()
    }

    #[test]
    fn variables_listing_matches_oracle() {
        let ctx = fresh_ctx();
        // SAFETY: single-threaded fresh context; every record comes from the
        // initialized global set and stays live for the test.
        unsafe {
            let special = define_global(&ctx, ".VARIABLES", "");
            // Enough long names to push the oracle through its grow path.
            for i in 0..80 {
                define_global(&ctx, &format!("SOME_RATHER_LONG_VARIABLE_NAME_{i}"), "x");
            }
            assert!(lookup_special_var(&ctx, special) == special);
            let safe = value_of(special);
            assert_eq!(
                ctx.last_changenum.0.load(Ordering::Relaxed),
                variable_changenum(&ctx)
            );

            invalidate(&ctx);
            assert!(lookup_special_var_unsafe_oracle(&ctx, special) == special);
            let oracle = value_of(special);

            assert_eq!(safe, oracle);
            assert!(safe.len() > 500, "listing exercised the grow path");
            let names: Vec<&[u8]> = safe.split(|&b| b == b' ').collect();
            assert!(names.contains(&&b".VARIABLES"[..]));
            assert!(names.contains(&&b"SOME_RATHER_LONG_VARIABLE_NAME_79"[..]));
        }
    }

    #[test]
    fn unchanged_set_and_other_names_are_left_alone() {
        let ctx = fresh_ctx();
        // SAFETY: as above.
        unsafe {
            let special = define_global(&ctx, ".VARIABLES", "stale");
            let other = define_global(&ctx, ".FEATURES", "keep");

            // A name other than `.VARIABLES` is never rewritten.
            invalidate(&ctx);
            lookup_special_var(&ctx, other);
            assert_eq!(value_of(other), b"keep");
            lookup_special_var_unsafe_oracle(&ctx, other);
            assert_eq!(value_of(other), b"keep");

            // Memoized: with the change number current, nothing is rebuilt.
            ctx.last_changenum
                .0
                .store(variable_changenum(&ctx), Ordering::Relaxed);
            lookup_special_var(&ctx, special);
            assert_eq!(value_of(special), b"stale");
            lookup_special_var_unsafe_oracle(&ctx, special);
            assert_eq!(value_of(special), b"stale");
        }
    }
}

/// `merge_variable_sets` walks the incoming set through [`live_variables`]
/// instead of an `.offset()` cursor; the c2rust body is kept here as an oracle.
#[cfg(test)]
mod merge_variable_sets_tests {
    use super::*;
    use ::std::ffi::{CStr, CString};

    unsafe fn merge_variable_sets_unsafe_oracle(
        ctx: &ExecContext,
        to_set: *mut variable_set,
        from_set: *mut variable_set,
    ) {
        let Some(from_set_ref) = from_set.as_ref() else {
            return;
        };
        let mut from_var_slot: *mut *mut variable = from_set_ref.table.ht_vec as *mut *mut variable;
        let from_var_end: *mut *mut variable =
            from_var_slot.offset(from_set_ref.table.ht_size as isize);
        let inc: i32 = if to_set == ctx.variable_globals.global_variable_set.as_ptr() {
            1
        } else {
            0
        };
        while from_var_slot < from_var_end {
            if let Some(&from_var) = from_var_slot.as_ref().filter(|slot| {
                !slot.is_null()
                    && !::core::ptr::eq(**slot as *const ::core::ffi::c_void, hash_deleted_item)
            }) {
                let to_var_slot: *mut *mut variable = hash_find_slot(
                    &raw mut (*to_set).table,
                    from_var as *const ::core::ffi::c_void,
                ) as *mut *mut variable;
                if (*to_var_slot).is_null()
                    || *to_var_slot as *mut ::core::ffi::c_void
                        == hash_deleted_item as *mut ::core::ffi::c_void
                {
                    hash_insert_at(
                        &raw mut (*to_set).table,
                        from_var as *const ::core::ffi::c_void,
                        to_var_slot as *const ::core::ffi::c_void,
                    );
                    ctx.variable_changenum
                        .0
                        .fetch_add(inc as u64, ::std::sync::atomic::Ordering::Relaxed);
                } else {
                    if let Some(fv) = from_var.as_ref() {
                        free(fv.value as *mut ::core::ffi::c_void);
                    }
                    free(from_var as *mut ::core::ffi::c_void);
                }
            }
            from_var_slot = from_var_slot.offset(1_i32 as isize);
        }
    }

    fn fresh_ctx() -> ExecContext {
        crate::entry::initialize_stopchar_map();
        let ctx = ExecContext::default();
        // SAFETY: fresh context; each table is initialized once.
        unsafe {
            crate::function::hash_init_function_table(&ctx);
            init_hash_global_variable_set(&ctx);
            crate::expand::initialize_variable_output(&ctx);
        }
        ctx
    }

    fn define(ctx: &ExecContext, set: *mut variable_set, name: &str, value: &str) {
        let n = CString::new(name).unwrap();
        let v = CString::new(value).unwrap();
        // SAFETY: both strings outlive the call, the length is exact and
        // `set` is a live, initialized variable set.
        unsafe {
            define_variable_in_set(
                ctx,
                n.as_ptr(),
                size_t::try_from(name.len()).unwrap(),
                v.as_ptr(),
                o_file,
                0,
                set,
                ::core::ptr::null::<Floc>(),
            )
        }.expect("well-formed definition");
    }

    type Contents = (Vec<(Vec<u8>, Vec<u8>)>, u64);

    /// Sorted `(name, value)` pairs of `set`, plus the change number.
    fn contents(ctx: &ExecContext, set: *mut variable_set) -> Contents {
        // SAFETY: `set` is a live set held still for the walk; a live
        // variable's name and value are NUL-terminated.
        let mut pairs: Vec<_> = unsafe {
            live_variables(&(*set).table)
                .map(|v| {
                    (
                        CStr::from_ptr(v.name).to_bytes().to_vec(),
                        CStr::from_ptr(v.value).to_bytes().to_vec(),
                    )
                })
                .collect()
        };
        pairs.sort();
        let n = ctx
            .variable_changenum
            .0
            .load(::std::sync::atomic::Ordering::Relaxed);
        (pairs, n)
    }

    type Merge = unsafe fn(&ExecContext, *mut variable_set, *mut variable_set);

    fn run(merge: Merge, into_global: bool, null_from: bool) -> Contents {
        let ctx = fresh_ctx();
        // SAFETY: the context's tables are initialized; every set used is
        // live, `to` and `from` are distinct, and `from`'s variables are
        // handed over to `merge` and not touched again.
        unsafe {
            let to = if into_global {
                ctx.variable_globals.global_variable_set.as_ptr()
            } else {
                (*create_new_variable_set(&ctx)).set
            };
            let from = (*create_new_variable_set(&ctx)).set;
            define(&ctx, to, "KEEP", "to-only");
            define(&ctx, to, "BOTH", "to-wins");
            define(&ctx, from, "BOTH", "from-loses");
            for i in 0..40 {
                define(&ctx, from, &format!("FROM_{i}"), &format!("v{i}"));
            }
            let from = if null_from {
                ::core::ptr::null_mut()
            } else {
                from
            };
            merge(&ctx, to, from);
            contents(&ctx, to)
        }
    }

    #[test]
    fn safe_matches_oracle() {
        for into_global in [false, true] {
            for null_from in [false, true] {
                let safe = run(merge_variable_sets, into_global, null_from);
                let oracle = run(merge_variable_sets_unsafe_oracle, into_global, null_from);
                assert_eq!(
                    safe, oracle,
                    "into_global={into_global} null_from={null_from}"
                );
                if !null_from {
                    assert!(safe.0.contains(&(b"BOTH".to_vec(), b"to-wins".to_vec())));
                    assert!(safe.0.contains(&(b"FROM_39".to_vec(), b"v39".to_vec())));
                }
            }
        }
    }
}

#[cfg(test)]
mod seed_shell_and_makefiles_tests {
    use super::{
        default_shell, define_named, free, lookup_variable, o_default, o_env, o_env_override,
        o_file, seed_shell_and_makefiles, v_ifset, variable_export, variable_origin, xstrdup,
    };
    use crate::execctx::ExecContext;
    use std::ffi::CStr;

    /// The c2rust shape of [`seed_shell_and_makefiles`], preserved verbatim as
    /// the differential oracle for the reference-based rewrite.
    ///
    /// # Safety
    /// As the original: `ctx` must have its global variable set initialized.
    unsafe fn seed_shell_and_makefiles_unsafe_oracle(
        ctx: &ExecContext,
    ) -> Result<(), crate::build_result::BuildError> {
        let v = define_named(ctx, b"SHELL\0", default_shell, o_default, 0)?;
        if *(*v).value as i32 == 0
            || (*v).origin() as i32 == o_env as i32
            || (*v).origin() as i32 == o_env_override as i32
        {
            free((*v).value as *mut ::core::ffi::c_void);
            (*v).set_origin(o_file as variable_origin);
            (*v).value = xstrdup(default_shell);
        }
        let v = define_named(
            ctx,
            b"MAKEFILES\0",
            b"\0" as *const u8 as *const ::core::ffi::c_char,
            o_default,
            0,
        )?;
        (*v).set_export(v_ifset as variable_export);
        Ok(())
    }

    /// `(value, origin, export)` of a variable after seeding.
    type Seen = (Vec<u8>, variable_origin, variable_export);

    fn seen(ctx: &ExecContext, name: &CStr) -> Seen {
        // SAFETY: `name` is NUL-terminated and the context's global set is
        // initialized; the returned entry is live for the context's lifetime.
        unsafe {
            let v = &*lookup_variable(ctx, name.as_ptr(), name.count_bytes()).expect("lookup");
            (
                CStr::from_ptr(v.value).to_bytes().to_vec(),
                v.origin(),
                v.export(),
            )
        }
    }

    /// Run `seed` on a fresh context whose `SHELL` was optionally pre-set to
    /// `preset` at `origin`, and report what `SHELL` and `MAKEFILES` became.
    fn run(
        preset: Option<(&CStr, variable_origin)>,
        seed: unsafe fn(&ExecContext) -> Result<(), crate::build_result::BuildError>,
    ) -> (Seen, Seen) {
        crate::entry::initialize_stopchar_map();
        let ctx = ExecContext::default();
        // SAFETY: the standard prelude — initialize the function table and the
        // global variable set before defining anything through make's own
        // entry point.
        unsafe {
            crate::function::hash_init_function_table(&ctx);
            super::init_hash_global_variable_set(&ctx);
            if let Some((value, origin)) = preset {
                define_named(&ctx, b"SHELL\0", value.as_ptr(), origin, 0).expect("preset SHELL");
            }
            seed(&ctx).expect("seed");
        }
        (seen(&ctx, c"SHELL"), seen(&ctx, c"MAKEFILES"))
    }

    #[test]
    fn matches_unsafe_oracle() {
        let cases: [Option<(&CStr, variable_origin)>; 6] = [
            None,
            Some((c"", o_file)),
            Some((c"/bin/zsh", o_env)),
            Some((c"/bin/zsh", o_env_override)),
            Some((c"/bin/zsh", o_file)),
            Some((c"", o_env)),
        ];
        for preset in cases {
            let new = run(preset, seed_shell_and_makefiles);
            let old = run(preset, seed_shell_and_makefiles_unsafe_oracle);
            assert_eq!(new, old, "preset {preset:?}");
        }
    }

    #[test]
    fn environment_shell_is_replaced_by_default() {
        let ((shell, origin, _), (makefiles, _, export)) =
            run(Some((c"/bin/zsh", o_env)), seed_shell_and_makefiles);
        assert_eq!(shell, b"/bin/sh");
        assert_eq!(origin, o_file);
        assert!(makefiles.is_empty());
        assert_eq!(export, v_ifset);
    }

    #[test]
    fn makefile_shell_is_kept() {
        let ((shell, origin, _), _) = run(Some((c"/bin/zsh", o_file)), seed_shell_and_makefiles);
        assert_eq!(shell, b"/bin/zsh");
        assert_eq!(origin, o_file);
    }
}

#[cfg(test)]
mod populate_set_from_targets_tests {
    use super::*;
    use crate::target_var::{VarExport, VarFlavor};

    /// The pre-cleanup c2rust shape of [`populate_set_from_targets`], kept
    /// verbatim as the differential oracle AGENTS.md requires.
    unsafe fn populate_set_from_targets_unsafe_oracle(
        ctx: &crate::execctx::ExecContext,
        set: *mut variable_set,
        targets: &[TargetVariable],
    ) -> Result<(), crate::build_result::BuildError> {
        for tv in targets {
            let mut name_buf = tv.name.clone();
            name_buf.push(0);
            let mut value_buf = tv.value.clone();
            value_buf.push(0);
            let mut floc_storage = Floc {
                filenm: None,
                lineno: 0,
                offset: 0,
            };
            if let Some(ref f) = tv.defined_in {
                floc_storage.filenm = Some(crate::strcache::strcache_intern(ctx, f));
                floc_storage.lineno = tv.defined_lineno;
            }
            let flocp: *const Floc = &raw const floc_storage;
            let v = define_variable_in_set(
                ctx,
                name_buf.as_ptr() as *const ::core::ffi::c_char,
                tv.name.len() as size_t,
                value_buf.as_ptr() as *const ::core::ffi::c_char,
                tv.origin as i32 as variable_origin,
                tv.recursive as i32,
                set,
                flocp,
            )?;
            if !v.is_null() {
                (*v).set_flavor(tv.flavor as i32 as variable_flavor);
                (*v).set_export(tv.export as i32 as variable_export);
                (*v).set_append(tv.append as ::core::ffi::c_uint);
                (*v).set_conditional(tv.conditional as ::core::ffi::c_uint);
                (*v).set_per_target(tv.per_target as ::core::ffi::c_uint);
                (*v).set_special(tv.special as ::core::ffi::c_uint);
                (*v).set_exportable(tv.exportable as ::core::ffi::c_uint);
                (*v).set_private_var(tv.private_var as ::core::ffi::c_uint);
            }
        }
        Ok(())
    }

    fn targets() -> Vec<TargetVariable> {
        vec![
            TargetVariable {
                name: b"CFLAGS".to_vec(),
                value: b"-O2 -g".to_vec(),
                defined_in: Some(b"Makefile".to_vec()),
                defined_lineno: 12,
                flavor: VarFlavor::Simple,
                origin: VarOrigin::File,
                export: VarExport::Export,
                append: true,
                per_target: true,
                ..TargetVariable::default()
            },
            // Synthetic: no source file, so the stray line number must not
            // leak into the stored floc.
            TargetVariable {
                name: b"SYNTH".to_vec(),
                value: b"$(CFLAGS)".to_vec(),
                defined_in: None,
                defined_lineno: 99,
                flavor: VarFlavor::Recursive,
                origin: VarOrigin::Override,
                export: VarExport::IfSet,
                recursive: true,
                conditional: true,
                special: true,
                exportable: true,
                private_var: true,
                ..TargetVariable::default()
            },
            TargetVariable {
                name: b"EMPTY".to_vec(),
                origin: VarOrigin::Command,
                export: VarExport::NoExport,
                ..TargetVariable::default()
            },
            // A later definition of the same name overrides the earlier one.
            TargetVariable {
                name: b"CFLAGS".to_vec(),
                value: b"-O0".to_vec(),
                defined_in: Some(b"other.mk".to_vec()),
                defined_lineno: 3,
                flavor: VarFlavor::Append,
                origin: VarOrigin::Override,
                ..TargetVariable::default()
            },
        ]
    }

    type Populate = unsafe fn(
        &crate::execctx::ExecContext,
        *mut variable_set,
        &[TargetVariable],
    ) -> Result<(), crate::build_result::BuildError>;

    fn run(populate: Populate) -> Vec<TargetVariable> {
        crate::entry::initialize_stopchar_map();
        let ctx = crate::execctx::ExecContext::default();
        // SAFETY: the standard test prelude; the fresh set from
        // `create_new_variable_set` is live for the populate and snapshot.
        let mut vars = unsafe {
            crate::function::hash_init_function_table(&ctx);
            init_hash_global_variable_set(&ctx);
            let set = (*create_new_variable_set(&ctx)).set;
            populate(&ctx, set, &targets()).expect("populate");
            snapshot_set_to_targets(set)
        };
        vars.sort_by(|a, b| a.name.cmp(&b.name));
        vars
    }

    #[test]
    fn matches_unsafe_oracle() {
        let new = run(populate_set_from_targets);
        let old = run(populate_set_from_targets_unsafe_oracle);
        assert_eq!(new, old);
        assert_eq!(new.len(), 3);
        let synth = new.iter().find(|v| v.name == b"SYNTH").expect("SYNTH");
        assert_eq!(synth.defined_in, None);
        assert_eq!(synth.defined_lineno, 0);
        assert!(synth.private_var && synth.special && synth.recursive);
    }
}

#[cfg(test)]
mod define_automatic_variables_tests {
    use {
        super::{make_version_value, makelevel_value},
        crate::execctx::ExecContext,
        libc::sprintf,
    };

    /// The original c2rust `MAKE_VERSION` rendering, kept as a differential
    /// oracle for [`make_version_value`].
    unsafe fn write_make_version_unsafe_oracle(ctx: &ExecContext, buf: *mut ::core::ffi::c_char) {
        sprintf(
            buf,
            b"%s%s%s\0" as *const u8 as *const ::core::ffi::c_char,
            crate::version::version_string(),
            match ctx.remote_backend.0.description() {
                None => b"\0" as *const u8 as *const ::core::ffi::c_char,
                Some(_) => b"-\0" as *const u8 as *const ::core::ffi::c_char,
            },
            match ctx.remote_backend.0.description() {
                None => b"\0" as *const u8 as *const ::core::ffi::c_char,
                Some(desc) => desc.as_ptr(),
            },
        );
    }

    /// The original c2rust `MAKELEVEL` rendering, kept as a differential
    /// oracle for [`makelevel_value`].
    unsafe fn write_makelevel_unsafe_oracle(level: u32, buf: *mut ::core::ffi::c_char) {
        sprintf(
            buf,
            b"%u\0" as *const u8 as *const ::core::ffi::c_char,
            level,
        );
    }

    /// The C string in `buf`, as bytes including its terminating NUL.
    fn nul_terminated(buf: &[::core::ffi::c_char; 200]) -> Vec<u8> {
        // SAFETY: the oracle wrote a NUL-terminated string into `buf`.
        let s = unsafe { ::core::ffi::CStr::from_ptr(buf.as_ptr()) };
        s.to_bytes_with_nul().to_vec()
    }

    #[test]
    fn make_version_matches_unsafe_oracle() {
        let ctx = ExecContext::default();
        let mut buf: [::core::ffi::c_char; 200] = [0; 200];
        // SAFETY: `buf` is 200 bytes, far more than the version string plus
        // any backend description.
        unsafe { write_make_version_unsafe_oracle(&ctx, buf.as_mut_ptr()) };
        let safe = make_version_value(&ctx);
        assert_eq!(safe, nul_terminated(&buf));
        assert!(safe.starts_with(env!("CARGO_PKG_VERSION").as_bytes()));
    }

    #[test]
    fn makelevel_matches_unsafe_oracle() {
        let ctx = ExecContext::default();
        let mut buf: [::core::ffi::c_char; 200] = [0; 200];
        // SAFETY: `buf` holds any decimal `u32` with room to spare.
        unsafe { write_makelevel_unsafe_oracle(ctx.makelevel(), buf.as_mut_ptr()) };
        assert_eq!(makelevel_value(&ctx), nul_terminated(&buf));
        for level in [0u32, 1, 9, 10, u32::MAX] {
            let mut buf: [::core::ffi::c_char; 200] = [0; 200];
            // SAFETY: as above.
            unsafe { write_makelevel_unsafe_oracle(level, buf.as_mut_ptr()) };
            assert_eq!(format!("{level}\0").into_bytes(), nul_terminated(&buf));
        }
    }
}
