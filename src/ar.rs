#[cfg(target_family = "wasm")]
use crate::compat::fnmatch;
use crate::output::FmtArg;
#[cfg(unix)]
use libc::fnmatch;

pub use crate::ffi_types::{__time_t, intmax_t, size_t, time_t, uintmax_t};
use crate::{
    file::{Dep, File, SeqNode},
    strcache::strcache_intern,
};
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
pub type dep = Dep;

pub use crate::arscan::ar_member_func_t;
pub use crate::file::nameseq;
use crate::{
    arscan::{ArMember, ar_member_touch, ar_name_equal, ar_scan},
    dir::file_exists_p,
    file::{enter_file, lookup_file},
    misc::alpha_cmp,
    output::{error, fatal_err, out_of_memory, perror_with_name},
    remake::f_mtime,
};
/// State of an [`ar_glob`] run, handed to [`ar_glob_match`] through
/// `ar_scan`'s opaque callback argument. Lives on `ar_glob`'s stack and never
/// outlives the `ar_scan` call.
struct ArGlobState<'a> {
    /// The session context, for interning matched member names.
    ctx: &'a crate::execctx::ExecContext,
    /// The archive being scanned.
    arname: &'a ::core::ffi::CStr,
    /// The `fnmatch` pattern member names are tested against.
    pattern: &'a ::core::ffi::CStr,
    /// Interned `archive(member)` names of the matching members, in scan order.
    names: Vec<&'static ::core::ffi::CStr>,
}
pub const CHAR_BIT: i32 = __CHAR_BIT__;
pub const NULL: *mut ::core::ffi::c_void = ::core::ptr::null_mut::<::core::ffi::c_void>();
pub const FNM_PATHNAME: i32 = (1) << 0;
pub const FNM_PERIOD: i32 = (1) << 2;
/// Classification of a target name with respect to the `archive(member)`
/// syntax recognized by [`ar_name`].
enum ArName {
    /// Not an archive reference: no usable `(member)` suffix.
    Plain,
    /// A well-formed `archive(member)` reference.
    Member,
    /// The unsupported nested `archive((member))` form.
    Unsupported,
}

/// Classify `bytes` (a target name, without its terminating NUL) as an archive
/// reference. Pure mirror of make's `ar_name` parsing logic.
fn classify_ar_name(bytes: &[u8]) -> ArName {
    // Find the first '('; it must exist and not be the very first byte.
    let lp = match bytes.iter().position(|&c| c == b'(') {
        None | Some(0) => return ArName::Plain,
        Some(i) => i,
    };
    // The name must end with ')', and the member must be non-empty (the ')'
    // cannot sit immediately after the '(').
    let last = bytes.len() - 1;
    if bytes[last] != b')' || last == lp + 1 {
        return ArName::Plain;
    }
    // `archive((member))` is the unsupported nested form.
    if bytes[lp + 1] == b'(' && bytes[last - 1] == b')' {
        return ArName::Unsupported;
    }
    ArName::Member
}

/// Does `name` refer to an `archive(member)` target?
///
/// Aborts via [`fatal`](crate::output::fatal) on the unsupported nested
/// `archive((member))` form, matching make's behavior. Thin wrapper around
/// [`ar_name_err`].
///
/// Test-only since #442: every production caller propagates the `BuildError`
/// now, and the sole remaining caller is the verbatim-C oracle in
/// `commands::autovar_dep_name`'s tests, which must keep the original
/// diverging behaviour to stay faithful to the translated source
/// (AGENTS.md rule 3).
#[cfg(test)]
pub fn ar_name(ctx: &crate::execctx::ExecContext, name: &::core::ffi::CStr) -> bool {
    ar_name_err(ctx, name).unwrap_or_else(|e| crate::output::exit_on_err(e))
}

/// Non-diverging counterpart to [`ar_name`]: returns
/// [`BuildError::Failure`](crate::build_result::BuildError::Failure) on the
/// unsupported nested `archive((member))` form instead of exiting the
/// process (#432 Phase B).
pub fn ar_name_err(
    ctx: &crate::execctx::ExecContext,
    name: &::core::ffi::CStr,
) -> Result<bool, crate::build_result::BuildError> {
    let bytes = name.to_bytes();
    match classify_ar_name(bytes) {
        ArName::Plain => Ok(false),
        ArName::Member => Ok(true),
        ArName::Unsupported => {
            let args = [FmtArg::Str(name.as_ptr())];
            // SAFETY: the format is a NUL-terminated literal whose single `%s`
            // is matched by `args`, a pointer into the NUL-terminated `name`
            // that outlives the call; a null `flocp` means "no location".
            Err(unsafe {
                fatal_err(
                    ctx,
                    ::core::ptr::null(),
                    bytes.len(),
                    c"attempt to use unsupported feature: '%s'".as_ptr(),
                    &args,
                )
            })
        }
    }
}

/// [`ar_scan`] callback for [`ar_member_date`]: the date of the member whose
/// name matches `name`, or `0` to keep scanning.
///
/// # Safety
///
/// `name` must point at a NUL-terminated member name that outlives the call.
/// The raw-pointer signature is dictated by [`ar_member_func_t`].
unsafe fn ar_member_date_1(member: &ArMember<'_>, name: *const ::core::ffi::c_void) -> intmax_t {
    let name = ::core::ffi::CStr::from_ptr(name.cast());
    if ar_name_equal(name, member.name, member.truncated) {
        member.date
    } else {
        0
    }
}

/// Map an [`ar_scan`] result onto a member date: only a positive value that
/// fits in `time_t` is a real date; anything else (no such archive or member,
/// an I/O error, an out-of-range date) is the `-1` "no date" sentinel.
fn member_date_from_scan(val: intmax_t) -> time_t {
    time_t::try_from(val)
        .ok()
        .filter(|&date| date > 0)
        .unwrap_or(-1)
}
/// Owns a parsed `archive(member)` name split into two NUL-terminated C
/// strings inside a single buffer.
///
/// The historical C `ar_parse_name` did `xstrdup(name)`, overwrote the `(` and
/// the trailing `)` with NULs in place, and handed the caller back two
/// interior pointers it then had to `free`. `ParsedArName` replaces that
/// `xstrdup`/`free` ownership pair with an owned `Vec<u8>` that drops
/// automatically: it holds `archive\0member\0`, so [`arname`](Self::arname) is
/// the leading C string and [`memname`](Self::memname) starts at
/// `member_off`. Nothing escapes — the buffer is allocated, used, and dropped
/// entirely within the calling function.
pub(crate) struct ParsedArName {
    /// The dup of `name` with `(` and the trailing `)` rewritten as NULs,
    /// i.e. `archive\0member\0`, kept owned so it drops at end of scope.
    buf: Vec<u8>,
    /// Byte offset of the member C string within `buf`.
    member_off: usize,
}

impl ParsedArName {
    /// Parse `name` (a well-formed `archive(member)` reference, as guaranteed by
    /// a prior [`ar_name`] check) into an owned buffer. Mirrors the historical
    /// C `ar_parse_name`: split at the first `(`, then drop the trailing `)`.
    ///
    /// Calls [`out_of_memory`] on allocation failure, matching the original
    /// `xstrdup`.
    pub(crate) fn parse(name: &::core::ffi::CStr) -> Self {
        let src = name.to_bytes_with_nul();
        // Reserve fallibly so OOM routes through make's `out_of_memory()`
        // ("virtual memory exhausted") diagnostic, matching the original
        // `xstrdup`, rather than aborting via Rust's allocation-error path.
        let mut buf = Vec::new();
        if buf.try_reserve_exact(src.len()).is_err() {
            out_of_memory();
        }
        buf.extend_from_slice(src);
        // `ar_name` guarantees a '(' exists and the name ends with ')'.
        let lp = buf
            .iter()
            .position(|&c| c == b'(')
            .expect("ParsedArName::parse: ar_name guarantees a '('");
        buf[lp] = 0;
        let member_off = lp + 1;
        // Overwrite the trailing ')' (the byte before the original NUL) with a
        // NUL, exactly as `p[strlen(p) - 1] = '\0'` did.
        let close = buf.len() - 2;
        buf[close] = 0;
        ParsedArName { buf, member_off }
    }

    /// The archive C string (`archive`).
    pub(crate) fn arname(&self) -> *const ::core::ffi::c_char {
        self.buf.as_ptr() as *const ::core::ffi::c_char
    }

    /// The member C string (`member`).
    pub(crate) fn memname(&self) -> *const ::core::ffi::c_char {
        self.buf[self.member_off..].as_ptr() as *const ::core::ffi::c_char
    }

    /// The archive name (`archive`), borrowed from the owned buffer.
    pub(crate) fn archive(&self) -> &::core::ffi::CStr {
        ::core::ffi::CStr::from_bytes_until_nul(&self.buf)
            .expect("ParsedArName: the archive name is NUL-terminated by `parse`")
    }

    /// The member name (`member`), borrowed from the owned buffer.
    pub(crate) fn member(&self) -> &::core::ffi::CStr {
        ::core::ffi::CStr::from_bytes_until_nul(&self.buf[self.member_off..])
            .expect("ParsedArName: the member name is NUL-terminated by `parse`")
    }
}

/// The modification date recorded for the archive member named by `name`, an
/// `archive(member)` reference (as accepted by [`ar_name_err`]), or `-1` when
/// the archive or member does not exist or has no usable date.
///
/// The archive itself is entered into the file store (when it exists) and its
/// own mtime resolved first, as make does; an `Err` only carries a fatal
/// condition raised while doing so.
///
/// # Safety
///
/// `name` must point at a valid NUL-terminated string.
pub unsafe fn ar_member_date(
    ctx: &crate::execctx::ExecContext,
    name: *const ::core::ffi::c_char,
) -> Result<time_t, crate::build_result::BuildError> {
    // `name` is `archive(member)`; own the split buffer here so it drops on
    // return (replacing the old `ar_parse_name` xstrdup + `free`).
    let parsed = ParsedArName::parse(::core::ffi::CStr::from_ptr(name));
    let arname = parsed.archive();
    let arname_bytes = arname.to_bytes();
    let arfile = match lookup_file(ctx, arname_bytes) {
        Some(fid) => Some(fid),
        None if file_exists_p(ctx, arname.as_ptr())? != 0 => Some(enter_file(ctx, arname_bytes)),
        None => None,
    };
    if let Some(fid) = arfile {
        f_mtime(ctx, fid, false)?;
    }
    let val = ar_scan(
        ctx,
        arname.as_ptr(),
        Some(ar_member_date_1),
        parsed.member().as_ptr().cast(),
    );
    Ok(member_date_from_scan(val))
}
/// Update the date of the archive member named by `name`, an
/// `archive(member)` reference (as accepted by [`ar_name_err`]).
///
/// Returns `Ok(true)` when the member was touched. Any other outcome (no such
/// archive, not an archive, an I/O error, no such member) is reported on
/// stderr exactly as make does and yields `Ok(false)`; an `Err` only carries a
/// fatal condition raised while resolving the archive's own mtime.
///
/// # Safety
///
/// `name` is borrowed safely, so callers have no pointer obligations. The
/// function stays `unsafe` because it drives the C-shaped [`ar_member_touch`]
/// scanner and the printf-style [`error`]/[`perror_with_name`] reporters; it
/// passes them only NUL-terminated strings borrowed from `name` or its parsed
/// copy, with every `%s` in each format matched by one [`FmtArg::Str`].
pub unsafe fn ar_touch(
    ctx: &crate::execctx::ExecContext,
    name: &::core::ffi::CStr,
) -> Result<bool, crate::build_result::BuildError> {
    // Own the split `archive`/`member` buffer for the call (replacing the old
    // `ar_parse_name` xstrdup + `free`).
    let parsed = ParsedArName::parse(name);
    let arname = parsed.archive();
    let memname = parsed.member();
    let arfile = enter_file(ctx, arname.to_bytes());
    f_mtime(ctx, arfile, false)?;
    let arname_len = arname.to_bytes().len();
    let (len, fmt, args) = match ar_member_touch(ctx, arname.as_ptr(), memname.as_ptr()) {
        0 => return Ok(true),
        -3 => {
            perror_with_name(ctx, c"touch: ".as_ptr(), arname.as_ptr());
            return Ok(false);
        }
        -1 => (
            arname_len,
            c"touch: archive '%s' does not exist",
            vec![FmtArg::Str(arname.as_ptr())],
        ),
        -2 => (
            arname_len,
            c"touch: '%s' is not a valid archive",
            vec![FmtArg::Str(arname.as_ptr())],
        ),
        1 => (
            memname.to_bytes().len() + arname_len,
            c"touch: member '%s' does not exist in '%s'",
            vec![FmtArg::Str(memname.as_ptr()), FmtArg::Str(arname.as_ptr())],
        ),
        _ => (
            name.to_bytes().len(),
            c"touch: bad return code from ar_member_touch on '%s'",
            vec![FmtArg::Str(name.as_ptr())],
        ),
    };
    error(ctx, ::core::ptr::null(), len, fmt.as_ptr(), &args);
    Ok(false)
}
/// `ar_scan` callback for [`ar_glob`]: record `archive(member)` for every
/// member whose name matches the glob pattern.
///
/// # Safety
///
/// `arg` must be the `&raw mut` address of a live [`ArGlobState`] that nothing
/// else accesses for the duration of the call (as [`ar_glob`] passes it).
unsafe fn ar_glob_match(member: &ArMember<'_>, arg: *const ::core::ffi::c_void) -> intmax_t {
    let state = &mut *arg.cast_mut().cast::<ArGlobState<'_>>();
    if fnmatch(
        state.pattern.as_ptr(),
        member.name.as_ptr(),
        FNM_PATHNAME | FNM_PERIOD,
    ) == 0
    {
        let name = [state.arname.to_bytes(), b"(", member.name.to_bytes(), b")"].concat();
        state.names.push(strcache_intern(state.ctx, &name));
    }
    0
}
/// Does `pattern` contain shell glob metacharacters (`?`, `*`, or a balanced
/// `[`…`]`)? When `quote` is set, a backslash escapes the following byte, so it
/// is skipped rather than treated as a metacharacter. Pure mirror of make's
/// `ar_glob_pattern_p`.
fn ar_glob_pattern_p(pattern: &[u8], quote: bool) -> bool {
    let mut opened = false;
    let mut i = 0;
    while i < pattern.len() {
        match pattern[i] {
            b'?' | b'*' => return true,
            // Skip the escaped byte; bounded indexing avoids the C version's
            // read past the NUL when a trailing backslash is escaped.
            b'\\' if quote => i += 1,
            b'[' => opened = true,
            b']' if opened => return true,
            _ => {}
        }
        i += 1;
    }
    false
}

/// Name of the opt-in switch for the `archive(member)` names an archive-member
/// wildcard should expand to. See [`ar_glob_member_names`].
pub const AR_GLOB_MEMBER_NAMES_VAR: &str = "MAKERS_AR_GLOB_MEMBER_NAMES";

/// Is the value of [`AR_GLOB_MEMBER_NAMES_VAR`] on? Unset, empty, and `0` are
/// off; any other value is on. Split out from the environment read so the
/// parsing is testable without touching process state.
fn flag_on(value: Option<&::std::ffi::OsStr>) -> bool {
    match value {
        None => false,
        Some(v) => !v.is_empty() && v != "0",
    }
}

/// Should `$(wildcard lib.a(*.o))` keep the `archive(member)` names that
/// [`ar_glob_match`] builds, instead of the archive name GNU make 4.4.90
/// substitutes for every element?
///
/// Off by default: the default expansion stays byte-identical to the C oracle,
/// bug included (see `docs/divergences.md` and #460). Set
/// `MAKERS_AR_GLOB_MEMBER_NAMES=1` to get the member names.
pub fn ar_glob_member_names() -> bool {
    flag_on(::std::env::var_os(AR_GLOB_MEMBER_NAMES_VAR).as_deref())
}

#[cfg(test)]
mod ar_glob_member_names_tests {
    use {super::flag_on, std::ffi::OsStr};

    #[test]
    fn unset_empty_and_zero_are_off() {
        assert!(!flag_on(None));
        assert!(!flag_on(Some(OsStr::new(""))));
        assert!(!flag_on(Some(OsStr::new("0"))));
    }

    #[test]
    fn any_other_value_is_on() {
        assert!(flag_on(Some(OsStr::new("1"))));
        assert!(flag_on(Some(OsStr::new("yes"))));
        assert!(flag_on(Some(OsStr::new("00"))));
    }
}

#[cfg(test)]
mod ar_glob_pattern_p_tests {
    use super::ar_glob_pattern_p;

    #[test]
    fn detects_glob_metacharacters() {
        assert!(ar_glob_pattern_p(b"*.o", true));
        assert!(ar_glob_pattern_p(b"foo?", true));
        assert!(ar_glob_pattern_p(b"foo[abc].o", true));
    }

    #[test]
    fn plain_names_are_not_patterns() {
        assert!(!ar_glob_pattern_p(b"", true));
        assert!(!ar_glob_pattern_p(b"foo.o", true));
        // A ']' without a preceding '[' is not a class.
        assert!(!ar_glob_pattern_p(b"foo].o", true));
    }

    #[test]
    fn backslash_quoting() {
        // With quoting on, the escaped '*' is consumed, not matched.
        assert!(!ar_glob_pattern_p(b"foo\\*", true));
        // With quoting off, the backslash is inert and the '*' still matches.
        assert!(ar_glob_pattern_p(b"foo\\*", false));
        // A trailing backslash must not read past the end of the slice.
        assert!(!ar_glob_pattern_p(b"foo\\", true));
    }
}
/// Expand the archive-member glob `member_pattern` against the members of the
/// archive `arname`, returning a newly allocated chain of `archive(member)`
/// names sorted in make's `alpha_compare` order. Returns null when
/// `member_pattern` has no glob metacharacters or nothing matches.
///
/// # Safety
///
/// `arname` and `member_pattern` must point to valid NUL-terminated C strings
/// for the duration of the call. The returned chain is owned by the caller and
/// must be released with [`free_seq_chain`](crate::file::free_seq_chain).
pub unsafe fn ar_glob<T: SeqNode>(
    ctx: &crate::execctx::ExecContext,
    arname: *const ::core::ffi::c_char,
    member_pattern: *const ::core::ffi::c_char,
) -> *mut T {
    let pattern = ::core::ffi::CStr::from_ptr(member_pattern);
    if !ar_glob_pattern_p(pattern.to_bytes(), true) {
        return ::core::ptr::null_mut();
    }
    let mut state = ArGlobState {
        ctx,
        arname: ::core::ffi::CStr::from_ptr(arname),
        pattern,
        names: Vec::new(),
    };
    ar_scan(
        ctx,
        arname,
        Some(ar_glob_match),
        (&raw mut state).cast_const().cast(),
    );
    // `alpha_cmp` is a total order that is `Equal` only for identical bytes,
    // and identical names intern to the same pointer, so sorting in scan order
    // yields exactly the chain the C `qsort` produced.
    state
        .names
        .sort_by(|a, b| alpha_cmp(a.to_bytes(), b.to_bytes()));
    // Prepend from the back so the chain reads in sorted order.
    let mut chain = ::core::ptr::null_mut::<T>();
    for name in state.names.iter().rev() {
        let new = T::alloc();
        T::set_name(new, name.as_ptr());
        T::set_next(new, chain);
        chain = new;
    }
    chain
}

/// The pre-cleanup `ar_glob` and its callback, kept verbatim as a test oracle
/// (AGENTS.md rule 3) and driven against the safe version on real archives.
#[cfg(test)]
mod ar_glob_oracle_tests {
    use super::*;
    use crate::{
        file::NameSeq,
        misc::{concat, cstr_bytes_or_empty},
        strcache::strcache_add,
    };

    #[derive(Copy, Clone)]
    #[repr(C)]
    pub struct ArGlobStateOracle<T: SeqNode> {
        pub ctx: *const crate::execctx::ExecContext,
        pub arname: *const ::core::ffi::c_char,
        pub pattern: *const ::core::ffi::c_char,
        pub chain: *mut T,
        pub n: ::core::ffi::c_uint,
    }

    unsafe fn ar_glob_match_unsafe_oracle<T: SeqNode>(
        member: &ArMember<'_>,
        arg: *const ::core::ffi::c_void,
    ) -> intmax_t {
        let state: *mut ArGlobStateOracle<T> = arg as *mut ArGlobStateOracle<T>;
        // SAFETY: set by `ar_glob` from its borrowed context; live for the scan.
        let ctx = &*(*state).ctx;
        if fnmatch(
            (*state).pattern,
            member.name.as_ptr(),
            FNM_PATHNAME | FNM_PERIOD,
        ) == 0
        {
            let new: *mut T = T::alloc();
            T::set_name(
                new,
                strcache_add(
                    ctx,
                    concat(&[
                        cstr_bytes_or_empty((*state).arname),
                        b"(",
                        member.name.to_bytes(),
                        b")",
                    ]).as_ptr() as *const ::core::ffi::c_char,
                ),
            );
            T::set_next(new, (*state).chain);
            (*state).chain = new;
            (*state).n = (*state).n.wrapping_add(1);
        }
        0 as intmax_t
    }

    unsafe fn ar_glob_unsafe_oracle<T: SeqNode>(
        ctx: &crate::execctx::ExecContext,
        arname: *const ::core::ffi::c_char,
        member_pattern: *const ::core::ffi::c_char,
    ) -> *mut T {
        let mut state: ArGlobStateOracle<T> = ArGlobStateOracle {
            ctx,
            arname: ::core::ptr::null::<::core::ffi::c_char>(),
            pattern: ::core::ptr::null::<::core::ffi::c_char>(),
            chain: ::core::ptr::null_mut::<T>(),
            n: 0,
        };
        if !ar_glob_pattern_p(::core::ffi::CStr::from_ptr(member_pattern).to_bytes(), true) {
            return ::core::ptr::null_mut::<T>();
        }
        state.arname = arname;
        state.pattern = member_pattern;
        state.chain = ::core::ptr::null_mut::<T>();
        state.n = 0;
        ar_scan(
            ctx,
            arname,
            Some(ar_glob_match_unsafe_oracle::<T>),
            &raw mut state as *const ::core::ffi::c_void,
        );
        if state.chain.is_null() {
            return ::core::ptr::null_mut::<T>();
        }
        let mut names: Vec<*const ::core::ffi::c_char> = Vec::with_capacity(state.n as usize);
        let mut n = state.chain;
        while !n.is_null() {
            names.push(T::name(n));
            n = T::next(n);
        }
        names.sort_by(|&a, &b| {
            alpha_cmp(
                ::core::ffi::CStr::from_ptr(a).to_bytes(),
                ::core::ffi::CStr::from_ptr(b).to_bytes(),
            )
        });
        let mut n = state.chain;
        for &name in &names {
            T::set_name(n, name);
            n = T::next(n);
        }
        state.chain
    }

    /// Write a GNU-format `ar` archive holding `members` (each with a
    /// one-byte body) and return its path as a C string.
    fn write_archive(dir: &std::path::Path, file: &str, members: &[&str]) -> std::ffi::CString {
        let mut buf = b"!<arch>\n".to_vec();
        for m in members {
            let name = format!("{m}/");
            buf.extend_from_slice(
                format!("{name:<16}{:<12}{:<6}{:<6}{:<8}{:<10}`\n", 0, 0, 0, 644, 2).as_bytes(),
            );
            buf.extend_from_slice(b"x\n");
        }
        let path = dir.join(file);
        std::fs::write(&path, buf).unwrap();
        std::ffi::CString::new(path.to_str().unwrap()).unwrap()
    }

    /// Collect a chain's names (and pointers, to prove identical interning),
    /// then free it.
    unsafe fn drain(chain: *mut NameSeq) -> Vec<(*const ::core::ffi::c_char, Vec<u8>)> {
        let mut out = Vec::new();
        let mut n = chain;
        while let Some(node) = n.as_ref() {
            out.push((
                node.name,
                ::core::ffi::CStr::from_ptr(node.name).to_bytes().to_vec(),
            ));
            n = node.next;
        }
        crate::file::free_seq_chain(chain);
        out
    }

    #[test]
    fn safe_ar_glob_matches_oracle() {
        let ctx = crate::execctx::ExecContext::default();
        let dir = std::env::temp_dir().join(format!("ar_glob_oracle_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let archive = write_archive(
            &dir,
            "lib.a",
            &[
                "zeta.o",
                "Alpha.o",
                "beta.o",
                "beta.o",
                "b.c",
                ".hidden.o",
                "alpha.o",
            ],
        );
        let empty = write_archive(&dir, "empty.a", &[]);
        let missing = std::ffi::CString::new(dir.join("nope.a").to_str().unwrap()).unwrap();
        let patterns: [&::core::ffi::CStr; 7] = [
            c"*.o",
            c"*",
            c"b*",
            c"[ab]*.o",
            c"?.c",
            c"nomatch*",
            c"beta.o",
        ];
        for ar in [&archive, &empty, &missing] {
            for pat in patterns {
                // SAFETY: both strings are valid, NUL-terminated `CStr`s.
                let (safe, oracle) = unsafe {
                    (
                        drain(ar_glob::<NameSeq>(&ctx, ar.as_ptr(), pat.as_ptr())),
                        drain(
                            ar_glob_unsafe_oracle::<NameSeq>(&ctx, ar.as_ptr(), pat.as_ptr()),
                        ),
                    )
                };
                assert_eq!(safe, oracle, "archive {ar:?}, pattern {pat:?}");
            }
        }
        // Sanity: the archive actually yielded sorted matches.
        // SAFETY: as above.
        let names: Vec<Vec<u8>> =
            unsafe { drain(ar_glob::<NameSeq>(&ctx, archive.as_ptr(), c"*.o".as_ptr())) }
                .into_iter()
                .map(|(_, n)| n)
                .collect();
        let prefix = archive.to_bytes();
        let members: Vec<&[u8]> = names
            .iter()
            .map(|n| &n[prefix.len() + 1..n.len() - 1])
            .collect();
        assert_eq!(
            members,
            [&b"Alpha.o"[..], b"alpha.o", b"beta.o", b"beta.o", b"zeta.o"]
        );
        std::fs::remove_dir_all(&dir).ok();
    }
}
pub const __CHAR_BIT__: i32 = 8;

#[cfg(test)]
mod ar_name_tests {
    use super::{ArName, classify_ar_name};

    fn kind(s: &str) -> &'static str {
        match classify_ar_name(s.as_bytes()) {
            ArName::Plain => "plain",
            ArName::Member => "member",
            ArName::Unsupported => "unsupported",
        }
    }

    #[test]
    fn plain_names_are_not_archives() {
        assert_eq!(kind("foo.o"), "plain"); // no parenthesis
        assert_eq!(kind(""), "plain"); // empty
        assert_eq!(kind("(member)"), "plain"); // '(' at the very start
        assert_eq!(kind("lib("), "plain"); // no closing ')'
        assert_eq!(kind("lib(member"), "plain"); // missing ')'
        assert_eq!(kind("lib()"), "plain"); // empty member
        assert_eq!(kind("lib(member)x"), "plain"); // ')' is not the last byte
    }

    #[test]
    fn well_formed_archive_members() {
        assert_eq!(kind("lib.a(member.o)"), "member");
        assert_eq!(kind("lib(m)"), "member");
        assert_eq!(kind("a(bc)"), "member");
    }

    #[test]
    fn nested_form_is_unsupported() {
        assert_eq!(kind("lib((member))"), "unsupported");
        assert_eq!(kind("a((b))"), "unsupported");
    }

    #[test]
    fn single_inner_open_paren_is_a_member() {
        // Only the unsupported form needs both an inner '(' and a matching
        // inner ')'. A lone inner '(' is treated as part of the member name.
        assert_eq!(kind("lib((member)"), "member");
    }
}

#[cfg(test)]
mod ar_name_err_tests {
    use super::ar_name_err;

    /// [`ar_name_err`] returns the classification as `Ok` for both the
    /// plain and well-formed-member cases (#432 Phase B, #539).
    #[test]
    fn ok_for_plain_and_member_names() {
        let ctx = crate::execctx::ExecContext::default();
        let plain = ::std::ffi::CString::new("foo.o").unwrap();
        let member = ::std::ffi::CString::new("lib.a(member.o)").unwrap();

        assert_eq!(ar_name_err(&ctx, &plain), Ok(false));
        assert_eq!(ar_name_err(&ctx, &member), Ok(true));
    }

    /// The unsupported nested `archive((member))` form returns
    /// `BuildError::Failure` instead of aborting the process, and marks the
    /// context dying (same `die_cleanup` contract as every other `_err`
    /// twin).
    #[test]
    fn err_for_unsupported_nested_form() {
        let ctx = crate::execctx::ExecContext::default();
        let nested = ::std::ffi::CString::new("lib((member))").unwrap();
        assert!(!ctx.dying.0.load(::std::sync::atomic::Ordering::Relaxed));

        let result = ar_name_err(&ctx, &nested);

        assert_eq!(result, Err(crate::build_result::BuildError::Failure));
        assert!(ctx.dying.0.load(::std::sync::atomic::Ordering::Relaxed));
    }
}

#[cfg(test)]
mod parsed_ar_name_tests {
    use super::ParsedArName;

    /// Pre-conversion oracle: the in-place split that `ar_parse_name` did on an
    /// `xstrdup`'d copy. Operates on an owned `Vec<u8>` (mirroring the dup),
    /// overwrites the first `(` and the trailing `)` with NULs, and returns the
    /// resulting `(arname, memname)` C-string byte slices (without their NULs),
    /// reproducing the interior pointers `ar_parse_name` handed back.
    fn ar_parse_name_oracle(name: &[u8]) -> (Vec<u8>, Vec<u8>) {
        // xstrdup: a NUL-terminated copy.
        let mut buf = name.to_vec();
        buf.push(0);
        // p = strchr(arname, '('); *(p++) = '\0';
        let lp = buf
            .iter()
            .position(|&c| c == b'(')
            .expect("oracle: name must contain '('");
        buf[lp] = 0;
        // p[strlen(p) - 1] = '\0';  (the trailing ')' before the copy's NUL).
        let close = buf.len() - 2;
        buf[close] = 0;
        let arname = buf[..lp].to_vec();
        let memname = buf[lp + 1..close].to_vec();
        (arname, memname)
    }

    /// Drive the safe `ParsedArName` and the preserved oracle through the same
    /// inputs and assert byte-identical archive/member strings, including
    /// embedded NUL-adjacent, high-byte, and single-character members.
    fn assert_same(name: &[u8]) {
        let cs = ::std::ffi::CString::new(name).expect("test input has no embedded NUL");
        let parsed = ParsedArName::parse(&cs);
        // Read the produced C strings back as byte slices (no terminating NUL).
        let got_ar = unsafe { ::core::ffi::CStr::from_ptr(parsed.arname()) }.to_bytes();
        let got_mem = unsafe { ::core::ffi::CStr::from_ptr(parsed.memname()) }.to_bytes();
        let (want_ar, want_mem) = ar_parse_name_oracle(name);
        assert_eq!(got_ar, &want_ar[..], "arname mismatch for {name:?}");
        assert_eq!(got_mem, &want_mem[..], "memname mismatch for {name:?}");
    }

    #[test]
    fn matches_oracle_on_representative_inputs() {
        assert_same(b"lib.a(member.o)");
        assert_same(b"a(b)"); // single-char archive and member
        assert_same(b"lib((member)"); // lone inner '(' is part of the member
        assert_same(b"/path/to/lib.a(very_long_member_name.o)");
        assert_same(b"\xc3\xa9lib.a(m\xc3\xa9mber.o)"); // high bytes both sides
        assert_same(b"x(\xff)"); // high-byte single-byte member
    }
}

#[cfg(test)]
mod ar_date_touch_rejection_tests {
    //! Since #442 `ar_member_date` and `ar_touch` return `Result`: an
    //! `archive(member)` reference whose enclosing archive cannot be resolved
    //! travels back out instead of ending the process from inside the archive
    //! layer. These also give the two functions their first coverage.

    use {
        super::{ar_member_date, ar_touch},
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

    /// A member of an archive that does not exist has no date: the scan finds
    /// nothing and the result is the `-1` sentinel, not a rejection.
    #[test]
    fn missing_archive_member_has_no_date() {
        let ctx = fresh_ctx();
        let name = CString::new("no_such_archive_xyz.a(member.o)").unwrap();
        // SAFETY: NUL-terminated `archive(member)` name; fresh context.
        let date = unsafe { ar_member_date(&ctx, name.as_ptr()) }
            .expect("a missing archive is reported, not refused");
        assert_eq!(date, -1, "no such archive, so no member date");
    }

    /// Touching a member of an archive that does not exist reports failure
    /// through the normal return, again without exiting.
    #[test]
    fn touching_a_missing_archive_reports_failure() {
        let ctx = fresh_ctx();
        let name = CString::new("no_such_archive_xyz.a(member.o)").unwrap();
        // SAFETY: `ar_touch` has no caller obligations; fresh context.
        let touched =
            unsafe { ar_touch(&ctx, &name) }.expect("a missing archive is reported, not refused");
        assert!(!touched, "touch of a nonexistent archive does not succeed");
    }

    /// Write a one-member `ar` archive (`a.o`, two bytes) into a fresh
    /// directory and return the archive path.
    fn one_member_archive(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("ar_touch_{tag}_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("lib.a");
        let mut bytes = b"!<arch>\n".to_vec();
        bytes.extend_from_slice(format!(
            "{:<16}{:<12}{:<6}{:<6}{:<8}{:<10}`\n",
            "a.o/", 0, 0, 0, 644, 2
        ).as_bytes());
        bytes.extend_from_slice(b"x\n");
        std::fs::write(&path, bytes).unwrap();
        path
    }

    /// A present member is touched: `Ok(true)`, and its header date is
    /// rewritten from the zero it was created with.
    #[test]
    fn touching_a_present_member_succeeds() {
        let ctx = fresh_ctx();
        let path = one_member_archive("present");
        let name = CString::new(format!("{}(a.o)", path.display())).unwrap();
        // SAFETY: `ar_touch` has no caller obligations; fresh context.
        let touched = unsafe { ar_touch(&ctx, &name) }.expect("touch is not refused");
        let date = std::fs::read(&path).unwrap()[8 + 16..8 + 28].to_vec();
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
        assert!(touched, "an existing member is touched");
        assert_ne!(&date[..], format!("{:<12}", 0).as_bytes(), "date rewritten");
    }

    /// A present member reports its header date once it is nonzero; a member
    /// missing from the same archive has none.
    #[test]
    fn present_member_has_a_date_missing_member_has_none() {
        let ctx = fresh_ctx();
        let path = one_member_archive("date");
        let present = CString::new(format!("{}(a.o)", path.display())).unwrap();
        let missing = CString::new(format!("{}(b.o)", path.display())).unwrap();
        // SAFETY: NUL-terminated `archive(member)` names; fresh context.
        let zero = unsafe { ar_member_date(&ctx, present.as_ptr()) }.unwrap();
        // SAFETY: `ar_touch` has no caller obligations; fresh context.
        let touched = unsafe { ar_touch(&ctx, &present) }.unwrap();
        // SAFETY: as above.
        let date = unsafe { ar_member_date(&ctx, present.as_ptr()) }.unwrap();
        // SAFETY: as above.
        let absent = unsafe { ar_member_date(&ctx, missing.as_ptr()) }.unwrap();
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
        assert_eq!(zero, -1, "a zero header date is no date");
        assert!(touched);
        assert!(date > 0, "a touched member has a real date, got {date}");
        assert_eq!(absent, -1, "an absent member has no date");
    }

    /// The original c2rust range check on `ar_scan`'s result, kept verbatim
    /// as an oracle for [`super::member_date_from_scan`].
    fn member_date_from_scan_unsafe_oracle(val: super::intmax_t) -> super::time_t {
        use super::{CHAR_BIT, intmax_t, time_t};
        if (0 as intmax_t) < val
            && val
                <= (if (0_i32 as time_t) < -1_i32 as time_t {
                    -1_i32 as time_t
                } else {
                    (((1_i32 as time_t)
                        << (::core::mem::size_of::<time_t>() as usize)
                            .wrapping_mul(CHAR_BIT as usize)
                            .wrapping_sub(2_usize))
                        - 1 as time_t)
                        * 2 as time_t
                        + 1 as time_t
                }) as intmax_t
        {
            val as time_t
        } else {
            -1_i32 as time_t
        }
    }

    #[test]
    fn member_date_from_scan_matches_oracle() {
        for val in [
            super::intmax_t::MIN,
            -2,
            -1,
            0,
            1,
            1_700_000_000,
            i64::from(i32::MAX),
            i64::from(i32::MAX) + 1,
            super::intmax_t::MAX - 1,
            super::intmax_t::MAX,
        ] {
            assert_eq!(
                super::member_date_from_scan(val),
                member_date_from_scan_unsafe_oracle(val),
                "scan result {val}"
            );
        }
    }

    /// A member missing from a valid archive is reported, not touched.
    #[test]
    fn touching_a_missing_member_reports_failure() {
        let ctx = fresh_ctx();
        let path = one_member_archive("missing");
        let name = CString::new(format!("{}(b.o)", path.display())).unwrap();
        // SAFETY: `ar_touch` has no caller obligations; fresh context.
        let touched = unsafe { ar_touch(&ctx, &name) }.expect("touch is not refused");
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
        assert!(!touched, "an absent member is not touched");
    }
}
