//! Rust replacement for gnulib's `findprog-in` module.
//!
//! `find_in_given_path` is the one symbol the Rust port still pulled from
//! `lib/libgnu.a`; every other gnulib symbol the translated code references
//! (`glob`, `globfree`, `fnmatch`, `getloadavg`, ...) resolves directly from
//! the C library. Providing it here lets the binary link against libc alone
//! and drops the static `gnu` archive from the build.
//!
//! The behaviour mirrors gnulib `lib/findprog-in.c` for the Unix case, which
//! is all the single call site (`job.rs`) exercises: it passes
//! `directory == NULL` and `optimize_for_exec == false`. The `directory`
//! and `optimize_for_exec` code paths are implemented for completeness so the
//! function remains a faithful drop-in for the C ABI symbol.

use ::core::ffi::{CStr, c_char};
use std::ffi::CString;

/// True if `path` is executable (`X_OK`) and is not a directory, matching the
/// gnulib check that skips directories whose search bit happens to be set.
fn is_executable_file(path: &CStr) -> bool {
    #[cfg(unix)]
    let eaccess = libc::eaccess;
    #[cfg(target_family = "wasm")]
    let eaccess = crate::compat::eaccess;
    // SAFETY: `path` is a valid NUL-terminated C string for the whole call.
    if unsafe { eaccess(path.as_ptr(), libc::X_OK) } != 0 {
        return false;
    }
    // An unreadable path is not executable, so a metadata failure is a plain
    // `false` here, exactly as the `stat < 0` arm was.
    crate::fs::metadata(crate::fs::path(path.to_bytes())).is_ok_and(|m| !m.is_dir())
}

/// Copy `s` into a fresh `malloc`ed, NUL-terminated buffer the C-facing caller
/// releases with `free`. Returns NULL (with `errno` set by `malloc`) on
/// allocation failure.
fn malloc_copy(s: &CStr) -> *mut c_char {
    // `strdup` is exactly `malloc` + copy-through-NUL and returns NULL on OOM.
    // SAFETY: `s` is a valid NUL-terminated C string for the whole call.
    unsafe { libc::strdup(s.as_ptr()) }
}

/// Build `"[base/]dir/progname"` as an owned C string. `base` is prepended
/// (with a separating `/`) only when `Some`, matching gnulib's resolution of
/// relative path elements against `directory`. Returns `None` on allocation
/// failure.
fn join_path(base: Option<&CStr>, dir: &[u8], progname: &CStr) -> Option<CString> {
    const SEP: &[u8] = b"/";
    const NUL: &[u8] = b"\0";
    // The path pieces in order: optional `base` + `/`, then `dir` + `/` +
    // `progname` + NUL. Reserve and append each piece *fallibly* so OOM yields
    // `None` exactly as the C `malloc` failure did, rather than aborting
    // through Rust's infallible allocator. Reserving per piece (rather than a
    // single precomputed total) keeps the size logic free of standalone
    // arithmetic.
    let mut buf: Vec<u8> = Vec::new();
    let pieces = base
        .map(CStr::to_bytes)
        .into_iter()
        .flat_map(|b| [b, SEP])
        .chain([dir, SEP, progname.to_bytes(), NUL]);
    for piece in pieces {
        buf.try_reserve(piece.len()).ok()?;
        buf.extend_from_slice(piece);
    }
    // Every piece but the trailing NUL comes from a C string or a sub-slice of
    // one, so the only NUL is the terminator we appended and this never fails.
    CString::from_vec_with_nul(buf).ok()
}

/// Split a `:`-separated search `path` into its directory elements, mapping
/// each empty element to "." (the current directory), exactly as gnulib's
/// PATH walk does. Pure and lazy: borrows the byte view and yields sub-slices
/// on demand (no eager allocation), so the caller can stop at the first match,
/// with no pointer cursor or length arithmetic.
fn path_dir_elements(path: &[u8]) -> impl Iterator<Item = &[u8]> {
    path.split(|&b| b == b':').map(|elem| {
        if elem.is_empty() {
            b".".as_slice()
        } else {
            elem
        }
    })
}

/// Safe core of [`find_in_given_path`].
///
/// Returns the pointer [`find_in_given_path`] hands back (a `malloc`ed
/// pathname, `progname` itself, or NULL if that final copy ran out of memory),
/// or `Err(errno)` when nothing executable is found.
fn find_in_path(
    progname: &CStr,
    path: Option<&CStr>,
    directory: Option<&CStr>,
    optimize_for_exec: bool,
) -> Result<*const c_char, i32> {
    let name = progname.to_bytes();
    // A name containing a slash is a path itself; it is never searched in PATH.
    if name.contains(&b'/') {
        if optimize_for_exec {
            return Ok(progname.as_ptr());
        }
        let found = match directory {
            // Relative name resolved against `directory`: "directory/progname".
            Some(dir) if !name.starts_with(b"/") => {
                malloc_copy(&join_path(None, dir.to_bytes(), progname).ok_or(libc::ENOMEM)?)
            }
            _ => malloc_copy(progname),
        };
        return Ok(found.cast_const());
    }

    let path = path.ok_or(libc::ENOENT)?;
    // ENOENT unless we hit an existing-but-non-executable match (EACCES).
    let mut failure_errno = libc::ENOENT;
    for elem in path_dir_elements(path.to_bytes()) {
        // `elem` is never empty (empty PATH entries map to "."), so a relative
        // element is exactly one that does not start with '/'.
        let base = directory.filter(|_| !elem.starts_with(b"/"));
        // An allocation failure skips this element, as the C port did.
        let Some(candidate) = join_path(base, elem, progname) else {
            continue;
        };
        if is_executable_file(&candidate) {
            return Ok(malloc_copy(&candidate).cast_const());
        }
        if std::io::Error::last_os_error().raw_os_error() == Some(libc::EACCES) {
            failure_errno = libc::EACCES;
        }
    }
    Err(failure_errno)
}

/// Locate `progname` using the directory list `path` (a `:`-separated string).
///
/// Returns a `malloc`ed pathname to the executable (owned by the caller), the
/// `progname` pointer itself when `optimize_for_exec` lets the caller exec it
/// directly, or NULL with `errno` set when nothing executable is found.
/// `None` for `path` or `directory` stands for the C API's NULL. A non-NULL,
/// non-identity return value is a `malloc`ed buffer the caller must `free`.
pub fn find_in_given_path(
    progname: &CStr,
    path: Option<&CStr>,
    directory: Option<&CStr>,
    optimize_for_exec: bool,
) -> *const c_char {
    find_in_path(progname, path, directory, optimize_for_exec).unwrap_or_else(|errno| {
        crate::entry::set_errno(errno);
        ::core::ptr::null()
    })
}

#[cfg(test)]
mod join_path_unsafe_oracle {
    //! `join_path` now assembles its path in a `Vec<u8>` with bounds-checked
    //! appends and takes safe `Option<&CStr>`/`&[u8]`/`&CStr` inputs. This keeps
    //! the verbatim c2rust pointer-walked implementation as a differential
    //! oracle and asserts both produce identical NUL-terminated buffers
    //! (AGENTS rule 3).
    use super::join_path;
    use ::core::ffi::{CStr, c_char};

    /// Verbatim c2rust-era implementation: `malloc` plus offset-walked copies.
    unsafe fn oracle(
        base: *const c_char,
        dir: *const c_char,
        dir_len: usize,
        progname: *const c_char,
    ) -> *mut c_char {
        let base_len = if base.is_null() {
            0
        } else {
            libc::strlen(base)
        };
        let prog_len = libc::strlen(progname);
        let total = if base.is_null() { 0 } else { base_len + 1 } + dir_len + 1 + prog_len + 1;
        let buf = libc::malloc(total) as *mut c_char;
        if buf.is_null() {
            return buf;
        }
        let mut off = 0usize;
        if !base.is_null() {
            libc::memcpy(buf.add(off) as *mut _, base as *const _, base_len);
            off += base_len;
            *buf.add(off) = b'/' as c_char;
            off += 1;
        }
        libc::memcpy(buf.add(off) as *mut _, dir as *const _, dir_len);
        off += dir_len;
        *buf.add(off) = b'/' as c_char;
        off += 1;
        libc::memcpy(buf.add(off) as *mut _, progname as *const _, prog_len + 1);
        buf
    }

    /// Drive both implementations and assert identical built paths.
    fn check(base: Option<&CStr>, dir: &[u8], progname: &CStr) {
        let safe = join_path(base, dir, progname).expect("allocation");
        // SAFETY: the oracle returns a `malloc`ed NUL-terminated buffer.
        let oracle_buf = unsafe {
            oracle(
                base.map_or(::core::ptr::null(), CStr::as_ptr),
                dir.as_ptr().cast(),
                dir.len(),
                progname.as_ptr(),
            )
        };
        assert!(!oracle_buf.is_null());
        // SAFETY: NUL-terminated; copy the bytes out before freeing.
        let o = unsafe { CStr::from_ptr(oracle_buf).to_bytes().to_vec() };
        assert_eq!(safe.to_bytes(), o.as_slice(), "dir={dir:?}");
        // SAFETY: the buffer came from `malloc`.
        unsafe { libc::free(oracle_buf.cast()) };
    }

    #[test]
    fn differential() {
        // No base: "dir/prog".
        check(None, b"bin", c"ls");
        check(None, b".", c"make");
        check(None, b"/usr/local/bin", c"gcc");
        // With base: "base/dir/prog".
        check(Some(c"/work"), b"src", c"cc");
        check(Some(c"/a/b"), b"rel", c"prog");
    }
}

#[cfg(test)]
mod find_in_given_path_unsafe_oracle {
    //! `find_in_given_path` now delegates to the safe `find_in_path` core over
    //! `&CStr`s. This keeps the previous raw-pointer implementation (and the
    //! helpers it used) verbatim as a differential oracle and asserts both
    //! return the same pathname / identity pointer / NULL and the same `errno`
    //! (AGENTS rule 3).
    use super::{find_in_given_path, path_dir_elements};
    use ::core::ffi::{CStr, c_char};
    use std::ffi::CString;
    use std::os::unix::fs::PermissionsExt;

    unsafe fn is_executable_file(path: *const c_char) -> bool {
        #[cfg(unix)]
        let eaccess = libc::eaccess;
        #[cfg(target_family = "wasm")]
        let eaccess = crate::compat::eaccess;
        if eaccess(path, libc::X_OK) != 0 {
            return false;
        }
        crate::fs::metadata(crate::fs::path_from_c(CStr::from_ptr(path))).is_ok_and(|m| !m.is_dir())
    }

    unsafe fn dup_cstr(s: *const c_char) -> *mut c_char {
        let len = libc::strlen(s);
        let buf = libc::malloc(len + 1) as *mut c_char;
        if !buf.is_null() {
            libc::memcpy(buf as *mut _, s as *const _, len + 1);
        }
        buf
    }

    fn join_path(base: Option<&CStr>, dir: &[u8], progname: &CStr) -> *mut c_char {
        const SEP: &[u8] = b"/";
        const NUL: &[u8] = b"\0";
        let mut buf: Vec<u8> = Vec::new();
        let pieces = base
            .map(CStr::to_bytes)
            .into_iter()
            .flat_map(|b| [b, SEP])
            .chain([dir, SEP, progname.to_bytes(), NUL]);
        for piece in pieces {
            if buf.try_reserve(piece.len()).is_err() {
                return ::core::ptr::null_mut();
            }
            buf.extend_from_slice(piece);
        }
        unsafe { libc::strdup(buf.as_ptr().cast()) }
    }

    /// Verbatim previous implementation of `find_in_given_path`.
    unsafe fn oracle(
        progname: *const c_char,
        path: *const c_char,
        directory: *const c_char,
        optimize_for_exec: bool,
    ) -> *const c_char {
        if !libc::strchr(progname, b'/' as i32).is_null() {
            if optimize_for_exec {
                return progname;
            }
            if !directory.is_null() && *progname != b'/' as c_char {
                return join_path(
                    None,
                    CStr::from_ptr(directory).to_bytes(),
                    CStr::from_ptr(progname),
                ) as *const c_char;
            }
            return dup_cstr(progname) as *const c_char;
        }

        if path.is_null() {
            *libc::__errno_location() = libc::ENOENT;
            return ::core::ptr::null();
        }

        let mut failure_errno = libc::ENOENT;
        let path_bytes = ::core::ffi::CStr::from_ptr(path).to_bytes();
        for elem in path_dir_elements(path_bytes) {
            let base = if !directory.is_null() && elem[0] != b'/' {
                Some(CStr::from_ptr(directory))
            } else {
                None
            };
            let candidate = join_path(base, elem, CStr::from_ptr(progname));
            if !candidate.is_null() {
                if is_executable_file(candidate) {
                    return candidate as *const c_char;
                }
                if *libc::__errno_location() == libc::EACCES {
                    failure_errno = libc::EACCES;
                }
                libc::free(candidate as *mut _);
            }
        }

        *libc::__errno_location() = failure_errno;
        ::core::ptr::null()
    }

    /// What one call produced: the returned pathname (or whether it was the
    /// `progname` pointer itself), plus `errno` when NULL came back.
    #[derive(Debug, PartialEq)]
    enum Outcome {
        Identity,
        Found(Vec<u8>),
        Missing(i32),
    }

    /// The oracle behind the safe signature: `None` becomes NULL.
    fn oracle_safe(
        progname: &CStr,
        path: Option<&CStr>,
        directory: Option<&CStr>,
        optimize_for_exec: bool,
    ) -> *const c_char {
        // SAFETY: every pointer is NULL or a live NUL-terminated C string.
        unsafe {
            oracle(
                progname.as_ptr(),
                path.map_or(::core::ptr::null(), CStr::as_ptr),
                directory.map_or(::core::ptr::null(), CStr::as_ptr),
                optimize_for_exec,
            )
        }
    }

    fn observe(
        f: fn(&CStr, Option<&CStr>, Option<&CStr>, bool) -> *const c_char,
        progname: &CStr,
        path: Option<&CStr>,
        directory: Option<&CStr>,
        optimize_for_exec: bool,
    ) -> Outcome {
        crate::entry::set_errno(0);
        let r = f(progname, path, directory, optimize_for_exec);
        if r.is_null() {
            return Outcome::Missing(std::io::Error::last_os_error().raw_os_error().unwrap());
        }
        if r == progname.as_ptr() {
            return Outcome::Identity;
        }
        // SAFETY: a non-identity, non-NULL result is a `malloc`ed C string.
        let bytes = unsafe { CStr::from_ptr(r) }.to_bytes().to_vec();
        // SAFETY: the caller owns the `malloc`ed result.
        unsafe { libc::free(r.cast_mut().cast()) };
        Outcome::Found(bytes)
    }

    #[test]
    fn differential() {
        let root = std::env::temp_dir().join(format!("findprog-oracle-{}", std::process::id()));
        let bin = root.join("bin");
        let noexec = root.join("noexec");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(&noexec).unwrap();
        std::fs::create_dir_all(bin.join("subdir")).unwrap();
        let tool = bin.join("tool");
        std::fs::write(&tool, b"#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
        let plain = noexec.join("tool");
        std::fs::write(&plain, b"data").unwrap();
        std::fs::set_permissions(&plain, std::fs::Permissions::from_mode(0o644)).unwrap();

        let c = |s: &str| CString::new(s).unwrap();
        let root_c = c(root.to_str().unwrap());
        let bin_c = c(bin.to_str().unwrap());
        let noexec_c = c(noexec.to_str().unwrap());
        let both = c(&format!("{}:{}", noexec.display(), bin.display()));
        let rel = c("noexec:bin");
        let missing = c("/nonexistent-findprog-dir:");
        let abs_tool = c(tool.to_str().unwrap());

        let progs = [c("tool"), c("subdir"), c("nope"), c("bin/tool"), abs_tool];
        let paths = [
            None,
            Some(&*bin_c),
            Some(&*noexec_c),
            Some(&*both),
            Some(&*rel),
            Some(&*missing),
        ];
        let dirs = [None, Some(&*root_c)];
        for prog in &progs {
            for path in paths {
                for dir in dirs {
                    for opt in [false, true] {
                        let safe = observe(find_in_given_path, prog, path, dir, opt);
                        let old = observe(oracle_safe, prog, path, dir, opt);
                        assert_eq!(
                            safe, old,
                            "prog={prog:?} path={path:?} dir={dir:?} opt={opt}"
                        );
                    }
                }
            }
        }
        std::fs::remove_dir_all(&root).unwrap();
    }
}

#[cfg(test)]
mod path_dir_elements_tests {
    use super::path_dir_elements;

    fn elements(path: &[u8]) -> Vec<&[u8]> {
        path_dir_elements(path).collect()
    }

    #[test]
    fn single_element() {
        assert_eq!(elements(b"/usr/bin"), vec![b"/usr/bin".as_slice()]);
    }

    #[test]
    fn multiple_elements() {
        assert_eq!(
            elements(b"/usr/bin:/bin:/usr/local/bin"),
            vec![
                b"/usr/bin".as_slice(),
                b"/bin".as_slice(),
                b"/usr/local/bin".as_slice(),
            ]
        );
    }

    #[test]
    fn empty_element_becomes_dot() {
        // A leading, embedded, or trailing empty element all denote ".".
        assert_eq!(
            elements(b":/bin:"),
            vec![b".".as_slice(), b"/bin".as_slice(), b".".as_slice()]
        );
    }

    #[test]
    fn empty_path_is_single_dot() {
        assert_eq!(elements(b""), vec![b".".as_slice()]);
    }

    #[test]
    fn consecutive_separators_each_dot() {
        assert_eq!(
            elements(b"a::b"),
            vec![b"a".as_slice(), b".".as_slice(), b"b".as_slice()]
        );
    }
}
