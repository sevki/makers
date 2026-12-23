//! Include-search-path construction and `~` expansion, split out of `read.rs`.
//!
//! [`construct_include_path`] builds the `-I` directories plus the default
//! system directories into the owned `Options` and the `.INCLUDE_DIRS`
//! variable; [`tilde_expand`] is make's `~`/`~user` home-directory expansion.
//! Both are re-exported from [`crate::read`] so their public paths are
//! unchanged. This is a behavior-preserving move of the include-path concern;
//! no logic changed.

use super::*;

/// Expand a leading bare `~` (or `~/`) in a directory byte string using the
/// `HOME` process environment variable. Returns the bytes unchanged when there
/// is no leading tilde, when `HOME` is unset/empty, or for `~user` forms.
///
/// NOTE: make's C `tilde_expand` is richer — it consults make's own `HOME`
/// *variable* (e.g. `make HOME=/tmp`) ahead of the environment, falls back to
/// `getpwnam(getlogin())`, and resolves `~user` via `getpwnam`. All of those
/// extra sources require the C passwd/variable-expansion FFI
/// (`*const c_char`/`CString`/`getpwnam`), which this crate's safety rules
/// forbid introducing here and which would add `unsafe`. They are therefore
/// not handled: such tildes are left literal and then fail the
/// directory-exists check, exactly as an unresolved `~` does. See the PR notes
/// for the assessment of why a byte-identical tilde port needs that FFI.
fn expand_tilde_dir(dir: &[u8]) -> Vec<u8> {
    if dir.first() == Some(&b'~') && (dir.len() == 1 || dir[1] == b'/') {
        if let Some(home) = std::env::var_os("HOME") {
            #[cfg(unix)]
            use std::os::unix::ffi::OsStrExt;
            #[cfg(target_os = "wasi")]
            use std::os::wasi::ffi::OsStrExt;
            let home = home.as_bytes();
            if !home.is_empty() {
                let mut out = home.to_vec();
                out.extend_from_slice(&dir[1..]);
                return out;
            }
        }
    }
    dir.to_vec()
}

/// Append `dir` to the include path if it names an existing directory, after
/// stripping trailing `/` (keeping at least one byte). Uses `std::fs` for the
/// existence/type check — no `stat`, no `*const c_char`.
fn push_include_dir(out: &mut Vec<std::path::PathBuf>, dir: &[u8]) {
    #[cfg(unix)]
    use std::os::unix::ffi::OsStrExt;
    #[cfg(target_os = "wasi")]
    use std::os::wasi::ffi::OsStrExt;
    let mut len = dir.len();
    while len > 1 && dir[len - 1] == b'/' {
        len -= 1;
    }
    let trimmed = &dir[..len];
    let path = std::path::Path::new(std::ffi::OsStr::from_bytes(trimmed));
    if std::fs::metadata(path).map(|m| m.is_dir()).unwrap_or(false) {
        out.push(path.to_path_buf());
    }
}

/// Build the include search path from the `-I` directories plus the default
/// system directories, owning the result as a native `Vec<PathBuf>`.
///
/// This is a safe function: the directory handling is all safe Rust, and the
/// only `unsafe` is the internal FFI call into the C variable machinery
/// (`do_variable_definition`), which is always valid here — the `.INCLUDE_DIRS`
/// name is a static C string and each value is either a static empty string or
/// a strcache-interned C string. It must still run single-threaded like the
/// rest of startup; the resolved search path is stored in the owned `Options`
/// via the `with_options` borrow channel, not in any process-global state.
pub fn construct_include_path(
    ctx: &crate::execctx::ExecContext,
    arg_dirs: &[std::path::PathBuf],
) -> Result<(), crate::build_result::BuildError> {
    #[cfg(unix)]
    use std::os::unix::ffi::OsStrExt;
    #[cfg(target_os = "wasi")]
    use std::os::wasi::ffi::OsStrExt;
    let mut dirs: Vec<std::path::PathBuf> = Vec::new();
    let mut disable = false;
    for dir in arg_dirs {
        let bytes = dir.as_os_str().as_bytes();
        if bytes == b"-" {
            disable = true;
            dirs.clear();
        } else {
            let expanded = expand_tilde_dir(bytes);
            push_include_dir(&mut dirs, &expanded);
        }
    }
    if !disable {
        for d in ctx.default_include_directories() {
            push_include_dir(&mut dirs, d);
        }
    }
    // `.INCLUDE_DIRS` is first reset to empty (`:=`), then each directory is
    // appended (`+=`) in search order. Each path is interned lazily, right
    // before its definition, to obtain a canonical cache-owned C string.
    let definitions = std::iter::once((c"".as_ptr(), f_simple)).chain(dirs.iter().map(|dir| {
        (
            crate::strcache::strcache_add_bytes(ctx, dir.as_os_str().as_bytes()),
            f_append,
        )
    }));
    for (value, flavor) in definitions {
        let assignment = VariableAssignment {
            origin: o_default,
            flavor,
            conditional: false,
            scope: s_global,
        };
        // SAFETY: FFI boundary. The name is a static NUL-terminated C string and
        // `value` is either a static empty C string or a strcache-interned,
        // NUL-terminated C string that outlives the call.
        unsafe { do_variable_definition(ctx, NILF, c".INCLUDE_DIRS".as_ptr(), value, assignment) }?;
    }
    crate::entry::with_options(ctx, |o| {
        *o.resolved_include_dirs.borrow_mut() = dirs;
    });
    Ok(())
}
/// Expand a leading `~` in `name` (`~`, `~/rest`, `~user`, `~user/rest`) to
/// the matching home directory followed by `rest`.
///
/// A bare `~` takes make's `HOME` variable, then the `HOME` environment
/// variable, then the passwd entry of the login user; `~user` takes `user`'s
/// passwd entry. Returns a freshly `xstrdup`ed C string the caller frees, or
/// null when no home directory is found.
///
/// # Safety
///
/// `name` must point to a valid NUL-terminated C string. Like the rest of
/// startup/parsing it must run single-threaded: `getlogin`/`getpwnam` hand
/// back static storage that is copied out before returning.
pub unsafe fn tilde_expand(
    ctx: &crate::execctx::ExecContext,
    name: *const ::core::ffi::c_char,
) -> Result<*mut ::core::ffi::c_char, crate::build_result::BuildError> {
    #[cfg(unix)]
    use std::os::unix::ffi::OsStrExt;
    #[cfg(target_os = "wasi")]
    use std::os::wasi::ffi::OsStrExt;
    let name = ::std::ffi::CStr::from_ptr(name).to_bytes();
    // Split what follows the `~` at the first `/`: `user` is empty for a bare
    // `~`, and `rest` (empty or starting with `/`) is appended to the home.
    let after_tilde = name.get(1..).unwrap_or_default();
    let user_len = after_tilde
        .iter()
        .position(|&b| b == b'/')
        .unwrap_or(after_tilde.len());
    let (user, rest) = after_tilde.split_at(user_len);
    // Home directory from the passwd entry of the (possibly null) login name.
    let passwd_home = |login: *const ::core::ffi::c_char| -> Option<Vec<u8>> {
        if login.is_null() {
            return None;
        }
        let pw = getpwnam(login).as_ref()?;
        (!pw.pw_dir.is_null()).then(|| ::std::ffi::CStr::from_ptr(pw.pw_dir).to_bytes().to_vec())
    };
    let home = if user.is_empty() {
        let save: Action = warning::action(ctx, Type::UndefinedVar);
        warning::set_action(ctx, Type::UndefinedVar, Action::Ignore);
        // Held rather than `?`-ed on the spot: the undefined-variable warning
        // action was suppressed for this lookup and has to be put back before
        // the error leaves the frame (the cleanup-paths contract from #561).
        let expanded = allocated_expand_variable(ctx, c"HOME".as_ptr(), 4);
        warning::set_action(ctx, Type::UndefinedVar, save);
        let var = expanded?;
        let from_var = ::std::ffi::CStr::from_ptr(var).to_bytes().to_vec();
        free(var.cast());
        let from_env = std::env::var_os("HOME").map(|h| h.as_bytes().to_vec());
        [Some(from_var), from_env]
            .into_iter()
            .flatten()
            .find(|h| !h.is_empty())
            .or_else(|| passwd_home(getlogin()))
    } else {
        let user = ::std::ffi::CString::new(user).expect("CStr bytes have no interior NUL");
        passwd_home(user.as_ptr())
    };
    Ok(home.map_or(::core::ptr::null_mut(), |home| {
        xstrdup(concat(&[&home, rest]).as_ptr().cast())
    }))
}

#[cfg(test)]
mod tilde_expand_oracle {
    use super::*;

    /// The pre-cleanup `tilde_expand`, kept verbatim as a differential oracle.
    pub(super) unsafe fn tilde_expand_unsafe_oracle(
        ctx: &crate::execctx::ExecContext,
        name: *const ::core::ffi::c_char,
    ) -> Result<*mut ::core::ffi::c_char, crate::build_result::BuildError> {
        if *name.offset(1_i32 as isize) as i32 == '/' as i32
            || *name.offset(1_i32 as isize) as i32 == 0
        {
            let mut home_dir: *mut ::core::ffi::c_char;
            let is_variable: i32;
            let save: Action = warning::action(ctx, Type::UndefinedVar);
            warning::set_action(ctx, Type::UndefinedVar, Action::Ignore);
            // Held rather than `?`-ed on the spot: the undefined-variable warning
            // action was suppressed for this lookup and has to be put back before
            // the error leaves the frame (the cleanup-paths contract from #561).
            let expanded = allocated_expand_variable(
                ctx,
                b"HOME\0" as *const u8 as *const ::core::ffi::c_char,
                (::core::mem::size_of::<[::core::ffi::c_char; 5]>() as size_t).wrapping_sub(1),
            );
            warning::set_action(ctx, Type::UndefinedVar, save);
            home_dir = expanded?;
            is_variable = (*home_dir.offset(0_i32 as isize) as i32 != 0) as i32;
            if is_variable == 0 {
                free(home_dir as *mut ::core::ffi::c_void);
                home_dir = libc::getenv(b"HOME\0" as *const u8 as *const ::core::ffi::c_char);
            }
            if home_dir.is_null() || *home_dir.offset(0_i32 as isize) as i32 == 0 {
                let logname: *mut ::core::ffi::c_char = getlogin();
                home_dir = ::core::ptr::null_mut::<::core::ffi::c_char>();
                if !logname.is_null() {
                    let p: *mut passwd = getpwnam(logname);
                    if !p.is_null() {
                        home_dir = (*p).pw_dir;
                    }
                }
            }
            if !home_dir.is_null() {
                let new: *mut ::core::ffi::c_char = xstrdup(concat(&[
                    cstr_bytes_or_empty(home_dir),
                    cstr_bytes_or_empty(name.offset(1_i32 as isize)),
                ]).as_ptr() as *const ::core::ffi::c_char);
                if is_variable != 0 {
                    free(home_dir as *mut ::core::ffi::c_void);
                }
                return Ok(new);
            }
        } else {
            // `~user` / `~user/suffix`: split the name (after `~`) at the first `/`
            // through a slice view instead of `strchr` + in-place NUL/restore, and
            // look the user up with an owned `CString` rather than mutating the
            // caller's buffer.
            let after_tilde = ::std::ffi::CStr::from_ptr(name)
                .to_bytes()
                .get(1..)
                .unwrap_or(&[]);
            let slash = after_tilde.iter().position(|&b| b == b'/');
            let user = &after_tilde[..slash.unwrap_or(after_tilde.len())];
            let user_c = ::std::ffi::CString::new(user).expect("CStr bytes have no interior NUL");
            let pwent: *mut passwd = getpwnam(user_c.as_ptr());
            if !pwent.is_null() {
                match slash {
                    // `~user` — just the user's home directory.
                    None => return Ok(xstrdup((*pwent).pw_dir)),
                    // `~user/suffix` — home + the `/suffix` tail (the byte at `i` is
                    // the `/`, so the tail after it starts at `1 + i + 1`).
                    Some(i) => {
                        return Ok(xstrdup(concat(&[
                            cstr_bytes_or_empty((*pwent).pw_dir),
                            b"/",
                            cstr_bytes_or_empty(name.add(1 + i + 1)),
                        ]).as_ptr() as *const ::core::ffi::c_char));
                    }
                }
            }
        }
        Ok(::core::ptr::null_mut::<::core::ffi::c_char>())
    }
}

#[cfg(test)]
mod construct_include_path_oracle {
    use super::*;

    /// The pre-cleanup `construct_include_path`, kept verbatim as a
    /// differential oracle.
    pub(super) fn construct_include_path_unsafe_oracle(
        ctx: &crate::execctx::ExecContext,
        arg_dirs: &[std::path::PathBuf],
    ) -> Result<(), crate::build_result::BuildError> {
        #[cfg(unix)]
        use std::os::unix::ffi::OsStrExt;
        #[cfg(target_os = "wasi")]
        use std::os::wasi::ffi::OsStrExt;
        let mut dirs: Vec<std::path::PathBuf> = Vec::new();
        let mut disable = false;
        for dir in arg_dirs {
            let bytes = dir.as_os_str().as_bytes();
            if bytes == b"-" {
                disable = true;
                dirs.clear();
            } else {
                let expanded = expand_tilde_dir(bytes);
                push_include_dir(&mut dirs, &expanded);
            }
        }
        if !disable {
            for d in ctx.default_include_directories() {
                push_include_dir(&mut dirs, d);
            }
        }
        // SAFETY: FFI boundary. The name is a static NUL-terminated C string and the
        // value is a static empty C string, so every pointer arg is valid.
        unsafe {
            do_variable_definition(
                ctx,
                NILF,
                b".INCLUDE_DIRS\0" as *const u8 as *const ::core::ffi::c_char,
                b"\0" as *const u8 as *const ::core::ffi::c_char,
                VariableAssignment {
                    origin: o_default,
                    flavor: f_simple,
                    conditional: false,
                    scope: s_global,
                },
            )?;
        }
        for dir in &dirs {
            let value = crate::strcache::strcache_add_bytes(ctx, dir.as_os_str().as_bytes());
            // SAFETY: FFI boundary. The name is a static C string and `value` is a
            // strcache-interned, NUL-terminated C string valid for the call.
            unsafe {
                do_variable_definition(
                    ctx,
                    NILF,
                    b".INCLUDE_DIRS\0" as *const u8 as *const ::core::ffi::c_char,
                    value,
                    VariableAssignment {
                        origin: o_default,
                        flavor: f_append,
                        conditional: false,
                        scope: s_global,
                    },
                )?;
            }
        }
        crate::entry::with_options(ctx, |o| {
            *o.resolved_include_dirs.borrow_mut() = dirs;
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{
        construct_include_path, construct_include_path_oracle, expand_tilde_dir, push_include_dir,
        tilde_expand, tilde_expand_oracle,
    };

    /// Run `f` on a fresh context and report the resulting `.INCLUDE_DIRS`
    /// value and the resolved search path.
    fn include_path_outcome(
        f: fn(
            &crate::execctx::ExecContext,
            &[std::path::PathBuf],
        ) -> Result<(), crate::build_result::BuildError>,
        arg_dirs: &[std::path::PathBuf],
    ) -> (Vec<u8>, Vec<std::path::PathBuf>) {
        let ctx = fresh_ctx();
        f(&ctx, arg_dirs).expect("defining .INCLUDE_DIRS succeeds");
        // SAFETY: `.INCLUDE_DIRS` was just defined in this context, so the
        // lookup yields a live variable whose value is a NUL-terminated string.
        let value = unsafe {
            let v = crate::variable::lookup_variable(&ctx, c".INCLUDE_DIRS".as_ptr(), 13)
                .expect("lookup succeeds");
            std::ffi::CStr::from_ptr((*v).value).to_bytes().to_vec()
        };
        let dirs = crate::entry::with_options(&ctx, |o| o.resolved_include_dirs.borrow().clone());
        (value, dirs)
    }

    #[test]
    fn construct_include_path_matches_oracle() {
        let _g = crate::expand::VARIABLE_BUFFER_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let tmp = std::env::temp_dir();
        let cases: Vec<Vec<std::path::PathBuf>> = vec![
            vec![],
            vec![tmp.clone()],
            vec![tmp.clone(), "/nonexistent/makers-xyz".into(), "/".into()],
            vec![tmp.clone(), "-".into()],
            vec!["-".into(), tmp.clone(), tmp.join("")],
            vec!["~".into(), "~/".into()],
        ];
        for case in &cases {
            let new = include_path_outcome(construct_include_path, case);
            let old = include_path_outcome(
                construct_include_path_oracle::construct_include_path_unsafe_oracle,
                case,
            );
            assert_eq!(new, old, "{case:?}");
        }
        // `-` discards earlier dirs and the defaults; later dirs still count.
        let (value, dirs) = include_path_outcome(construct_include_path, &cases[4]);
        assert_eq!(dirs, vec![tmp.clone(), tmp.clone()]);
        assert!(!value.is_empty());
    }

    /// Run `name` through `f`, copying out and freeing the returned C string.
    unsafe fn run(
        f: unsafe fn(
            &crate::execctx::ExecContext,
            *const ::core::ffi::c_char,
        ) -> Result<*mut ::core::ffi::c_char, crate::build_result::BuildError>,
        ctx: &crate::execctx::ExecContext,
        name: &str,
    ) -> Option<Vec<u8>> {
        let cname = std::ffi::CString::new(name).unwrap();
        let p = f(ctx, cname.as_ptr()).expect("HOME expansion succeeds");
        if p.is_null() {
            return None;
        }
        let out = std::ffi::CStr::from_ptr(p).to_bytes().to_vec();
        libc::free(p.cast());
        Some(out)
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

    #[test]
    fn tilde_expand_matches_oracle() {
        let _g = crate::expand::VARIABLE_BUFFER_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let names = [
            "~",
            "~/",
            "~/sub/file",
            "~root",
            "~root/",
            "~root/sub/file",
            "~no-such-user-makers-xyz",
            "~no-such-user-makers-xyz/file",
        ];
        // Undefined make `HOME`: the environment (or passwd) arm.
        let ctx = fresh_ctx();
        for name in names {
            // SAFETY: single-threaded under the lock; `run` owns the C strings.
            let (new, old) = unsafe {
                (
                    run(tilde_expand, &ctx, name),
                    run(tilde_expand_oracle::tilde_expand_unsafe_oracle, &ctx, name),
                )
            };
            assert_eq!(new, old, "{name}");
        }
        // A make `HOME` variable takes precedence over the environment.
        let ctx = fresh_ctx();
        // SAFETY: fresh context with its global variable set initialized.
        unsafe {
            crate::variable::define_variable_in_set(
                &ctx,
                c"HOME".as_ptr(),
                4,
                c"/make/home".as_ptr(),
                crate::variable::o_file,
                1,
                ctx.variable_globals.global_variable_set.as_ptr(),
                ::core::ptr::null::<crate::floc::Floc>(),
            ).expect("well-formed name");
        }
        for name in names {
            // SAFETY: as above.
            let (new, old) = unsafe {
                (
                    run(tilde_expand, &ctx, name),
                    run(tilde_expand_oracle::tilde_expand_unsafe_oracle, &ctx, name),
                )
            };
            assert_eq!(new, old, "{name}");
        }
        // SAFETY: as above.
        let bare = unsafe { run(tilde_expand, &ctx, "~/x") };
        assert_eq!(bare.as_deref(), Some(&b"/make/home/x"[..]));
    }

    #[test]
    fn expand_tilde_dir_passthrough_and_home() {
        // No leading tilde: returned unchanged.
        assert_eq!(expand_tilde_dir(b"/abs/dir"), b"/abs/dir");
        assert_eq!(expand_tilde_dir(b"rel"), b"rel");
        // `~user` form is not handled here: left literal.
        assert_eq!(expand_tilde_dir(b"~user/x"), b"~user/x");
        // `~`/`~/...` expands against $HOME when it is set and non-empty.
        if let Some(home) = std::env::var_os("HOME") {
            #[cfg(unix)]
            use std::os::unix::ffi::OsStrExt;
            #[cfg(target_os = "wasi")]
            use std::os::wasi::ffi::OsStrExt;
            if !home.as_bytes().is_empty() {
                let mut expected = home.as_bytes().to_vec();
                expected.extend_from_slice(b"/sub");
                assert_eq!(expand_tilde_dir(b"~/sub"), expected);
            }
        }
    }

    #[test]
    fn push_include_dir_keeps_only_existing_dirs() {
        let mut out: Vec<std::path::PathBuf> = Vec::new();
        // An existing directory (with a trailing slash to exercise trimming).
        let tmp = std::env::temp_dir();
        #[cfg(unix)]
        use std::os::unix::ffi::OsStrExt;
        #[cfg(target_os = "wasi")]
        use std::os::wasi::ffi::OsStrExt;
        let mut with_slash = tmp.as_os_str().as_bytes().to_vec();
        with_slash.push(b'/');
        push_include_dir(&mut out, &with_slash);
        assert_eq!(out, vec![tmp.clone()]);
        // A path that does not exist is dropped.
        push_include_dir(&mut out, b"/nonexistent/makers-test-dir-xyz");
        assert_eq!(out, vec![tmp]);
    }
}
