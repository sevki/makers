//! POSIX-specific glue: jobserver (pipe/fifo token protocol), the
//! output-sync mutex, and fd helpers.
//!
//! Port of `posixos.c`. The jobserver/output-sync state lives on
//! `ExecContext` (not a process-wide global) behind C-shaped accessors,
//! because `job.rs` and `main.rs` drive it through the original entry
//! points.

use ::core::{
    ffi::{CStr, c_char, c_longlong, c_uint, c_void},
    ptr::{null, null_mut},
};

use std::sync::atomic::Ordering;

use libc::{
    __errno_location, EAGAIN, EBADF, EINTR, F_GETFD, F_GETFL, F_SETFD, F_SETFL, FD_CLOEXEC, FD_SET,
    O_APPEND, O_EXCL, O_NONBLOCK, O_WRONLY, SEEK_SET, close, fcntl, free, open, read, sigset_t,
    strcmp, strerror, timespec, write,
};
// `flock`/`mkfifo`/`pipe`/`pselect`/`sigemptyset` and the `F_SETLKW`/
// `F_UNLCK`/`F_WRLCK`/`O_TMPFILE` constants are part of the jobserver/
// output-sync POSIX surface that WASI does not expose; see
// `crate::compat` for the wasm stand-ins (accepted architectural gap —
// job control does not work on wasm, it only needs to compile there).
#[cfg(target_family = "wasm")]
use crate::compat::{
    F_SETLKW, F_UNLCK, F_WRLCK, O_TMPFILE, flock, mkfifo, pipe, pselect, sigemptyset,
};
#[cfg(unix)]
use libc::{F_SETLKW, F_UNLCK, F_WRLCK, O_TMPFILE, flock, mkfifo, pipe, pselect, sigemptyset};

use crate::{
    commands::handling_fatal_signal,
    entry::db_level,
    floc::Floc,
    misc::{get_tmpdir, make_pid, open_named_tmpfd},
    output::{FmtArg, fatal_err, perror_with_name, pfatal_with_name, pfatal_with_name_err},
};

/// `check_io_state` bits (see os.h).
pub const IO_UNKNOWN: u32 = 0x1;
pub const IO_COMBINED_OUTERR: u32 = 0x2;
pub const IO_STDIN_OK: u32 = 0x4;
pub const IO_STDOUT_OK: u32 = 0x8;
pub const IO_STDERR_OK: u32 = 0x10;

/// What probing one standard descriptor found.
struct StdFdProbe {
    /// The descriptor is usable: only a closed descriptor (`EBADF`) is not.
    ok: bool,
    /// The open file's identity, when it could be read.
    id: Option<crate::fs::FileId>,
}

/// Probe a standard stream's descriptor without taking it over.
///
/// The C original asked `fcntl(fd, F_GETFD)` and treated every failure
/// except `EBADF` as "usable". Duplicating the descriptor fails with
/// `EBADF` under exactly the same condition, and the duplicate (closed on
/// return) is what `fstat` then reads the file identity from.
fn probe_std_fd(fd: std::os::fd::BorrowedFd<'_>) -> StdFdProbe {
    match fd.try_clone_to_owned() {
        Ok(dup) => StdFdProbe {
            ok: true,
            id: crate::fs::metadata_of(&std::fs::File::from(dup))
                .ok()
                .and_then(|m| m.id()),
        },
        Err(e) => StdFdProbe {
            ok: e.raw_os_error() != Some(EBADF),
            id: None,
        },
    }
}

/// Which validity bits hold for stdin/stdout/stderr, computed once.
pub fn check_io_state(ctx: &crate::execctx::ExecContext) -> u32 {
    use std::os::fd::AsFd;

    let mut state = ctx.io_state.0.load(Ordering::Relaxed);
    if state != IO_UNKNOWN {
        return state;
    }

    // The C original probed `fileno(stdin/stdout/stderr)`; make never
    // reopens the standard streams, so those are the process's fds 0/1/2.
    let stdin = probe_std_fd(std::io::stdin().as_fd());
    let stdout = probe_std_fd(std::io::stdout().as_fd());
    let stderr = probe_std_fd(std::io::stderr().as_fd());
    for (probe, bit) in [
        (&stdin, IO_STDIN_OK),
        (&stdout, IO_STDOUT_OK),
        (&stderr, IO_STDERR_OK),
    ] {
        if probe.ok {
            state |= bit;
        }
    }

    // If stdout and stderr are both usable, check whether they refer to the
    // same file. They are one destination only if the platform reports a
    // file identity for both and the two agree. Where it reports none (see
    // `crate::fs::file_id`) `zip` yields `None` and they count as distinct:
    // the cost is output that is not merged, where guessing the other way
    // would merge unrelated streams.
    if stdout.ok
        && stderr.ok
        && stdout
            .id
            .zip(stderr.id)
            .is_some_and(|(out, err)| out == err)
    {
        state |= IO_COMBINED_OUTERR;
    }

    ctx.io_state.0.store(state, Ordering::Relaxed);
    state
}

// ---------------------------------------------------------------------------
// Jobserver.

const FIFO_PREFIX: &CStr = c"fifo:";

/// The jobserver fifo's path: `<tmpdir>/GmFIFO<pid>`, the pid zero-padded to
/// at least three digits (what `sprintf("%s/GmFIFO%03lld")` produced).
fn fifo_path_in(tmpdir: ::std::ffi::CString, pid: c_longlong) -> ::std::ffi::CString {
    let mut path = tmpdir.into_bytes();
    path.extend_from_slice(format!("/GmFIFO{pid:03}").as_bytes());
    ::std::ffi::CString::new(path).expect("a C string and a numeric suffix hold no NUL")
}

#[repr(u8)]
#[derive(Copy, Clone, PartialEq, Eq)]
enum JsType {
    None = 0,
    Pipe = 1,
    Fifo = 2,
}

fn js_type_get(ctx: &crate::execctx::ExecContext) -> JsType {
    match ctx.js_type.0.load(Ordering::Relaxed) {
        x if x == JsType::Pipe as u8 => JsType::Pipe,
        x if x == JsType::Fifo as u8 => JsType::Fifo,
        _ => JsType::None,
    }
}

fn js_type_set(ctx: &crate::execctx::ExecContext, t: JsType) {
    ctx.js_type.0.store(t as u8, Ordering::Relaxed);
}

fn job_rfd(ctx: &crate::execctx::ExecContext) -> i32 {
    ctx.job_rfd.0.load(Ordering::Relaxed)
}
/// The token character written for each available job slot. Never
/// reassigned after this initializer, so unlike `job_fds`/`fifo_name` it
/// needs no `ExecContext` slot at all.
const token: c_char = b'+' as c_char;

/// On POSIX with pselect there is no need for a separate read dup; the
/// blocking read is interruptible already.
fn make_job_rfd() -> i32 {
    0
}

/// Retry-on-EINTR wrapper around `fcntl(fd, cmd)`.
///
/// Only used with the integer-only commands `F_GETFD`/`F_GETFL`, which
/// read no memory, so any `fd` (even a closed one) is memory-safe: a bad
/// descriptor just yields `-1`/`EBADF`.
fn fcntl_retry(fd: i32, cmd: i32) -> i32 {
    loop {
        // SAFETY: `cmd` is an integer-only fcntl command (`F_GETFD`/`F_GETFL`)
        // that takes no pointer argument and touches no caller memory.
        let r = unsafe { fcntl(fd, cmd) };
        if !(r == -1 && std::io::Error::last_os_error().raw_os_error() == Some(EINTR)) {
            return r;
        }
    }
}

/// Retry-on-EINTR wrapper around `fcntl(fd, cmd, arg)`.
///
/// Only used with the integer-argument commands `F_SETFD`/`F_SETFL`, which
/// read no memory, so any `fd` is memory-safe: a bad descriptor just
/// yields `-1`/`EBADF`.
fn fcntl_set_retry(fd: i32, cmd: i32, arg: i32) -> i32 {
    loop {
        // SAFETY: `cmd` is an integer-argument fcntl command
        // (`F_SETFD`/`F_SETFL`); `arg` is a plain flag word, not a pointer.
        let r = unsafe { fcntl(fd, cmd, arg) };
        if !(r == -1 && std::io::Error::last_os_error().raw_os_error() == Some(EINTR)) {
            return r;
        }
    }
}

/// Set or clear `O_NONBLOCK` on `fd`. Returns `Err(BuildError::Failure)`
/// on a fatal `fcntl` failure instead of exiting (#432 Phase B, #540:
/// `std::process::exit` belongs only in `bin/make.rs`'s `main()`).
unsafe fn set_blocking(
    ctx: &crate::execctx::ExecContext,
    fd: i32,
    blocking: bool,
) -> Result<(), crate::build_result::BuildError> {
    let flags = fcntl_retry(fd, F_GETFL);
    if flags < 0 {
        return Ok(());
    }
    let new_flags = if blocking {
        flags & !O_NONBLOCK
    } else {
        flags | O_NONBLOCK
    };
    if fcntl_set_retry(fd, F_SETFL, new_flags) < 0 {
        return Err(pfatal_with_name_err(ctx, c"fcntl(O_NONBLOCK)".as_ptr()));
    }
    Ok(())
}

/// Create the jobserver (fifo if possible, else an anonymous pipe) with
/// `slots` available tokens. Returns `Ok(1)` on success, or the
/// [`crate::build_result::BuildError`] a fatal setup failure produced
/// (#432 Phase B: this only runs once at startup, from a single call site
/// already inside `main_0`'s `Result` chain).
///
/// # Safety
/// `style` must be null or a valid NUL-terminated string; must run
/// single-threaded during startup.
pub unsafe fn jobserver_setup(
    ctx: &crate::execctx::ExecContext,
    slots: i32,
    style: *const c_char,
) -> Result<c_uint, crate::build_result::BuildError> {
    let mut r: i32;

    ctx.job_root.0.store(true, Ordering::Relaxed);

    if style.is_null() || strcmp(style, c"fifo".as_ptr()) == 0 {
        let fifo_path = fifo_path_in(get_tmpdir(ctx), c_longlong::from(make_pid()));
        // The raw pointer the libc calls below take; `fifo_path` owns it.
        let fifo_name = fifo_path.as_ptr();
        // Recorded before `mkfifo`, so a fatal signal between the two still
        // unlinks the fifo.
        ctx.fifo_name.set(Some(fifo_path.clone()));

        loop {
            r = mkfifo(fifo_name, 0o600);
            if !(r == -1 && *__errno_location() == EINTR) {
                break;
            }
        }
        if r < 0 {
            perror_with_name(ctx, c"jobserver mkfifo: ".as_ptr(), fifo_name);
            ctx.fifo_name.set(None);
        } else {
            let mut fds = ctx.job_fds.0.get();
            loop {
                fds[0] = open(fifo_name, O_NONBLOCK);
                if !(fds[0] == -1 && *__errno_location() == EINTR) {
                    break;
                }
            }
            ctx.job_fds.0.set(fds);
            if fds[0] < 0 {
                return Err(fatal_err(
                    ctx,
                    null::<Floc>(),
                    0,
                    c"cannot open jobserver %s: %s".as_ptr(),
                    &[
                        FmtArg::Str(fifo_name),
                        FmtArg::Str(strerror(*__errno_location())),
                    ],
                ));
            }
            loop {
                fds[1] = open(fifo_name, O_WRONLY);
                if !(fds[1] == -1 && *__errno_location() == EINTR) {
                    break;
                }
            }
            ctx.job_fds.0.set(fds);
            if fds[0] < 0 {
                return Err(fatal_err(
                    ctx,
                    null::<Floc>(),
                    0,
                    c"cannot open jobserver %s: %s".as_ptr(),
                    &[
                        FmtArg::Str(fifo_name),
                        FmtArg::Str(strerror(*__errno_location())),
                    ],
                ));
            }
            js_type_set(ctx, JsType::Fifo);
        }
    }

    if js_type_get(ctx) == JsType::None {
        if !style.is_null() && strcmp(style, c"pipe".as_ptr()) != 0 {
            return Err(fatal_err(
                ctx,
                null::<Floc>(),
                0,
                c"unknown jobserver auth style '%s'".as_ptr(),
                &[FmtArg::Str(style)],
            ));
        }
        let mut fds = ctx.job_fds.0.get();
        loop {
            r = pipe(fds.as_mut_ptr());
            if !(r == -1 && *__errno_location() == EINTR) {
                break;
            }
        }
        ctx.job_fds.0.set(fds);
        if r < 0 {
            return Err(pfatal_with_name_err(ctx, c"creating jobs pipe".as_ptr()));
        }
        js_type_set(ctx, JsType::Pipe);
    }

    let fds = ctx.job_fds.0.get();
    fd_noinherit(fds[0]);
    fd_noinherit(fds[1]);
    if make_job_rfd() < 0 {
        return Err(pfatal_with_name_err(ctx, c"duping jobs pipe".as_ptr()));
    }

    // Fill the pipe with tokens, one per slot, without blocking so we can
    // detect when the requested job count exceeds the pipe capacity.
    set_blocking(ctx, fds[1], false)?;
    let token_byte: c_char = token;
    for k in 0..slots {
        loop {
            r = write(fds[1], &raw const token_byte as *const c_void, 1) as i32;
            if !(r == -1 && *__errno_location() == EINTR) {
                break;
            }
        }
        if r != 1 {
            if *__errno_location() != EAGAIN {
                return Err(pfatal_with_name_err(ctx, c"init jobserver pipe".as_ptr()));
            }
            return Err(fatal_err(
                ctx,
                null::<Floc>(),
                0,
                c"requested job count (%d) is larger than system limit (%d)".as_ptr(),
                &[FmtArg::Int((slots + 1) as i64), FmtArg::Int(k as i64)],
            ));
        }
    }
    set_blocking(ctx, fds[1], true)?;
    set_blocking(ctx, fds[0], false)?;

    Ok(1)
}

/// Skip the leading whitespace `scanf`'s `%d` skips (C `isspace`).
fn skip_c_space(s: &[u8]) -> &[u8] {
    let start = s
        .iter()
        .position(|b| !matches!(b, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r'))
        .unwrap_or(s.len());
    &s[start..]
}

/// One `scanf("%d")` conversion: optional whitespace, optional sign, at least
/// one decimal digit. Returns the value and the unconsumed rest. Like glibc,
/// an out-of-range value clamps to the `long` range (`strtol`) and is then
/// truncated to `int`.
fn scan_c_int(s: &[u8]) -> Option<(i32, &[u8])> {
    let s = skip_c_space(s);
    let sign_len = usize::from(matches!(s.first(), Some(b'+' | b'-')));
    let digits_len = s[sign_len..]
        .iter()
        .position(|b| !b.is_ascii_digit())
        .unwrap_or(s.len() - sign_len);
    if digits_len == 0 {
        return None;
    }
    let (number, rest) = s.split_at(sign_len + digits_len);
    let negative = number.first() == Some(&b'-');
    // Only a sign and ASCII digits, so the sole parse failure is overflow.
    let wide = std::str::from_utf8(number)
        .ok()
        .and_then(|n| n.parse::<i64>().ok())
        .unwrap_or(if negative { i64::MIN } else { i64::MAX });
    let low = wide.to_le_bytes();
    let value = i32::from_le_bytes([low[0], low[1], low[2], low[3]]);
    Some((value, rest))
}

/// Parse the `<rfd>,<wfd>` form exactly as `sscanf(auth, "%d,%d")` matches
/// it: the comma must follow the first number directly, and anything after
/// the second number is ignored.
fn parse_pipe_auth(auth: &[u8]) -> Option<(i32, i32)> {
    let (rfd, rest) = scan_c_int(auth)?;
    let rest = rest.strip_prefix(b",")?;
    let (wfd, _) = scan_c_int(rest)?;
    Some((rfd, wfd))
}

/// Open the inherited jobserver fifo at `path` for reading or writing,
/// returning the raw descriptor the jobserver keeps for its lifetime.
fn open_fifo_end(path: &CStr, write: bool) -> ::std::io::Result<i32> {
    use crate::fs::OsStrExt;
    use std::os::fd::IntoRawFd;

    let file = ::std::fs::OpenOptions::new()
        .read(!write)
        .write(write)
        .open(::std::ffi::OsStr::from_bytes(path.to_bytes()))?;
    Ok(file.into_raw_fd())
}

/// Adopt the jobserver described by an inherited `--jobserver-auth` value
/// (`fifo:<path>` or `<rfd>,<wfd>`). Returns `true` on success, `false` if
/// the jobserver is unusable.
///
/// # Safety
/// The descriptors named by a `<rfd>,<wfd>` value are adopted (made
/// non-blocking and close-on-exec) as the jobserver's own; must run
/// single-threaded during startup.
pub unsafe fn jobserver_parse_auth(
    ctx: &crate::execctx::ExecContext,
    auth: &CStr,
) -> Result<bool, crate::build_result::BuildError> {
    let auth_bytes = auth.to_bytes();
    let fifo_path = auth
        .to_bytes_with_nul()
        .strip_prefix(FIFO_PREFIX.to_bytes())
        .and_then(|rest| CStr::from_bytes_with_nul(rest).ok());

    if let Some(fifo_path) = fifo_path {
        let path = fifo_path.to_bytes();
        ctx.fifo_name.set(Some(fifo_path.to_owned()));
        // Read end first, then write end; a failed open records -1 in its
        // slot, as the C original's `fds[i] = open(..)` did.
        let mut fds = ctx.job_fds.0.get();
        for (end, write) in [(0, false), (1, true)] {
            let opened = open_fifo_end(fifo_path, write);
            fds[end] = *opened.as_ref().unwrap_or(&-1);
            ctx.job_fds.0.set(fds);
            if let Err(e) = opened {
                crate::error!(
                    ctx,
                    None,
                    "cannot open jobserver {}: {}",
                    String::from_utf8_lossy(path),
                    crate::misc::strerror_text(&e)
                );
                return Ok(false);
            }
        }
        js_type_set(ctx, JsType::Fifo);
    } else if let Some((rfd, wfd)) = parse_pipe_auth(auth_bytes) {
        // A simple pipe; reject the "invalid" marker and dead descriptors.
        if rfd == -2 || wfd == -2 {
            return Ok(false);
        }
        if fcntl(rfd, F_GETFD) == -1 || fcntl(wfd, F_GETFD) == -1 {
            return Ok(false);
        }
        ctx.job_fds.0.set([rfd, wfd]);
        js_type_set(ctx, JsType::Pipe);
    } else {
        crate::error!(
            ctx,
            None,
            "invalid --jobserver-auth string '{}'",
            String::from_utf8_lossy(auth_bytes)
        );
        return Ok(false);
    }

    // The C original re-checks `make_job_rfd()` here; on POSIX with pselect
    // it always succeeds (see `make_job_rfd`), so there is no failure path.
    let fds = ctx.job_fds.0.get();
    set_blocking(ctx, fds[0], false)?;
    fd_noinherit(fds[0]);
    fd_noinherit(fds[1]);
    Ok(true)
}

/// The `--jobserver-auth` value describing this jobserver: `fifo:<path>`
/// for a fifo jobserver, otherwise `<rfd>,<wfd>`.
///
/// The jobserver must already be set up. A non-UTF-8 fifo path is converted
/// lossily, the same way the caller used to convert the C string.
pub fn jobserver_get_auth(ctx: &crate::execctx::ExecContext) -> String {
    if js_type_get(ctx) == JsType::Fifo {
        let fifo_name = ctx
            .fifo_name
            .get()
            .expect("a fifo jobserver always has a recorded path");
        format!(
            "{}{}",
            FIFO_PREFIX.to_string_lossy(),
            fifo_name.to_string_lossy()
        )
    } else {
        let [rfd, wfd] = ctx.job_fds.0.get();
        format!("{rfd},{wfd}")
    }
}

/// The auth value handed to non-recursive children so they detect — and
/// warn about — using the jobserver without a `+` prefix. Fifo-style
/// jobservers have no such marker.
pub fn jobserver_get_invalid_auth(ctx: &crate::execctx::ExecContext) -> *const c_char {
    if js_type_get(ctx) == JsType::Fifo {
        return null();
    }
    c" --jobserver-auth=-2,-2".as_ptr()
}

/// Whether a jobserver is active.
pub fn jobserver_enabled(ctx: &crate::execctx::ExecContext) -> c_uint {
    (js_type_get(ctx) != JsType::None) as c_uint
}

/// Close `fd` if it is a live descriptor (`>= 0`); errors are ignored, as in
/// the C original.
fn close_if_open(fd: i32) {
    if fd >= 0 {
        // SAFETY: `close` takes a plain integer and touches no Rust memory;
        // the fd is one the jobserver owns and forgets right after this call.
        unsafe { close(fd) };
    }
}

/// unlink(2) the fifo at `name`, retrying on EINTR. Failure is ignored (the
/// C original discards `unlink`'s result too).
fn unlink_fifo(name: &CStr) {
    #[cfg(unix)]
    use std::os::unix::ffi::OsStrExt;
    #[cfg(target_os = "wasi")]
    use std::os::wasi::ffi::OsStrExt;
    let path = std::ffi::OsStr::from_bytes(name.to_bytes());
    while let Err(e) = std::fs::remove_file(path) {
        if e.kind() != std::io::ErrorKind::Interrupted {
            break;
        }
    }
}

/// Close down the jobserver, unlinking the fifo if we created it.
///
/// Must run single-threaded. Also called from the fatal-signal path (where
/// it avoids freeing), so it reaches `main_0`'s live context through the
/// `CTX_PTR` borrow channel rather than taking `&ExecContext` — and, since
/// bare unit tests (and the fallback allocator path) may run with no
/// context installed at all, `try_with_exec_context` treats that as "no
/// fds/fifo to clear" rather than panicking, matching the former statics'
/// all-default behavior outside `main_0`.
pub fn jobserver_clear() {
    crate::entry::try_with_exec_context(|ctx| {
        let [rfd, wfd] = ctx.job_fds.0.get();
        close_if_open(rfd);
        close_if_open(wfd);
        ctx.job_fds.0.set([-1, -1]);

        let job_root = ctx.job_root.0.load(Ordering::Relaxed);
        if handling_fatal_signal(ctx) {
            // The signal path only reads the name: it neither frees nor
            // clears it (the process is about to die), and `try_with` never
            // blocks or allocates. If the lock is held at this instant, the
            // fifo file is left behind (see `SignalPathCell`).
            if job_root {
                let _ = ctx.fifo_name.try_with(unlink_fifo);
            }
        } else if let Some(name) = ctx.fifo_name.take() {
            if job_root {
                unlink_fifo(&name);
            }
        }

        close_if_open(job_rfd(ctx));
        ctx.job_rfd.0.store(-1, Ordering::Relaxed);

        js_type_set(ctx, JsType::None);
    });
}

/// Return a token to the jobserver. When `is_fatal`, die on failure;
/// otherwise just report it.
///
/// Deliberately left calling the diverging [`pfatal_with_name`] rather than
/// [`crate::output::pfatal_with_name_err`) — unlike every other call in this
/// file, its only `is_fatal` caller is job.rs's `release_jobserver_token`
/// (job.rs:1132), which already calls `fatal()` directly itself and sits in
/// `reap_children`'s 7+-entry-point fan-in explicitly called out in #432 as
/// "the hard part — do that last." Converting this one in isolation
/// wouldn't remove a `process::exit` from that call chain (the caller's own
/// `fatal()` would still fire), so it stays paired with the job.rs pass
/// (#441) rather than this slice (#432, #538, #540).
///
/// # Safety
/// The jobserver must be set up; must run single-threaded.
pub unsafe fn jobserver_release(ctx: &crate::execctx::ExecContext, is_fatal: bool) {
    let wfd = ctx.job_fds.0.get()[1];
    // Retry on EINTR; any other outcome (one byte written, or a real error)
    // ends the loop.
    let written = loop {
        let n = write(wfd, ::core::ptr::from_ref(&token).cast(), 1);
        if n != -1 || last_errno() != EINTR {
            break n;
        }
    };
    if written != 1 {
        if is_fatal {
            pfatal_with_name(ctx, c"write jobserver".as_ptr());
        }
        perror_with_name(ctx, c"write".as_ptr(), c"".as_ptr());
    }
}

/// Drain every available token (used before exec'ing a re-invoked make).
/// Returns the number of tokens read.
///
/// Called from the `die_cleanup`/`clean_jobserver` shutdown path — make is
/// already on its way out by the time this runs.
///
/// `set_blocking`'s failure is therefore *reported, not fatal*: it has
/// already printed its `fcntl(O_NONBLOCK)` diagnostic (via
/// `pfatal_with_name_err`, which formats and prints before returning the
/// error), and terminating the process here would take down every other
/// tenant of an embedded `Session` — the exit belongs to `bin/make.rs`
/// alone (#442). Draining continues on the fds we have; a jobserver pipe we
/// could not put back into blocking mode at worst returns fewer tokens,
/// which the caller already diagnoses ("exiting with %u jobserver tokens
/// available; should be %u!").
///
/// # Safety
/// The jobserver must be set up; must run single-threaded.
pub unsafe fn jobserver_acquire_all(ctx: &crate::execctx::ExecContext) -> u32 {
    let [rfd, wfd] = ctx.job_fds.0.get();
    // Diagnostic already emitted by `pfatal_with_name_err`; see above for why
    // this does not exit.
    let _blocking = set_blocking(ctx, rfd, true);
    // Close the write side so the read below sees EOF once the pipe drains.
    close(wfd);
    ctx.job_fds.0.set([rfd, -1]);

    // One byte per token; retry on EINTR, stop at EOF or any other error.
    let mut tokens: u32 = 0;
    let mut intake = [0u8; 1];
    loop {
        let n = read(rfd, intake.as_mut_ptr().cast(), intake.len());
        if n == 1 {
            tokens += 1;
        } else if n != -1 || last_errno() != EINTR {
            break;
        }
    }

    if 0x4 & db_level(ctx) != 0 {
        crate::output::trace_out(format!("Acquired all {} jobserver tokens.\n", tokens).as_bytes());
    }

    jobserver_clear();
    tokens
}

/// Re-share the pipe fds with a recursive child (fifo jobservers pass the
/// path instead). Meant to run single-threaded around fork/exec.
pub fn jobserver_pre_child(ctx: &crate::execctx::ExecContext, recursive: i32) {
    if recursive != 0 && js_type_get(ctx) == JsType::Pipe {
        let fds = ctx.job_fds.0.get();
        fd_inherit(fds[0]);
        fd_inherit(fds[1]);
    }
}

/// Undo [`jobserver_pre_child`].
pub fn jobserver_post_child(ctx: &crate::execctx::ExecContext, recursive: i32) {
    if recursive != 0 && js_type_get(ctx) == JsType::Pipe {
        let fds = ctx.job_fds.0.get();
        fd_noinherit(fds[0]);
        fd_noinherit(fds[1]);
    }
}

/// Called from the SIGCHLD handler: close the private read dup so a
/// blocked acquire wakes up. Async-signal-safe (only `close`). Reaches
/// `ExecContext` through the `CTX_PTR` borrow channel since a real signal
/// handler cannot carry an extra parameter, matching `child_handler`.
pub fn jobserver_signal() {
    crate::entry::try_with_exec_context(|ctx| {
        let rfd = job_rfd(ctx);
        if rfd >= 0 {
            // SAFETY: `close` is async-signal-safe, and closing a file
            // descriptor is not a Rust memory-safety hazard; any `i32` is a
            // valid argument.
            unsafe { close(rfd) };
            ctx.job_rfd.0.store(-1, Ordering::Relaxed);
        }
    });
}

/// Re-create the private read dup before waiting for a token. Returns
/// `Err(BuildError::Failure)` instead of exiting on a fatal dup failure
/// (#432 Phase B, per review on #540: `std::process::exit` belongs only in
/// `bin/make.rs`'s `main()` — no leaf function calls it directly anymore).
/// Its only caller is job.rs's scheduling loop (`new_job`), which isn't
/// itself `Result`-returning yet (that's #441's job.rs pass), so the call
/// site bridges through [`crate::output::exit_on_err`] to keep today's
/// exact exit behavior.
///
/// # Safety
/// The jobserver must be set up; must run single-threaded.
pub unsafe fn jobserver_pre_acquire(
    ctx: &crate::execctx::ExecContext,
) -> Result<(), crate::build_result::BuildError> {
    if job_rfd(ctx) < 0 && ctx.job_fds.0.get()[0] >= 0 && make_job_rfd() < 0 {
        return Err(pfatal_with_name_err(ctx, c"duping jobs pipe".as_ptr()));
    }
    Ok(())
}

/// The calling thread's current `errno`, read through std rather than a raw
/// `__errno_location()` dereference.
fn last_errno() -> i32 {
    std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
}

/// Wait (with pselect) for a token; with `timeout` set, give up after a
/// second. Returns `Ok(true)` if a token was read, `Ok(false)` on timeout/
/// interrupt/EOF, or `Err(BuildError::Failure)` on a fatal jobserver
/// failure — same non-diverging rule as [`jobserver_pre_acquire`] (#432
/// Phase B, #540).
///
/// # Safety
/// The jobserver must be set up; must run single-threaded.
pub unsafe fn jobserver_acquire(
    ctx: &crate::execctx::ExecContext,
    timeout: bool,
) -> Result<bool, crate::build_result::BuildError> {
    // Alarms don't interrupt pselect, so use its own timeout instead.
    let one_second = timespec {
        tv_sec: 1,
        tv_nsec: 0,
    };
    let specp: *const timespec = if timeout {
        ::core::ptr::from_ref(&one_second)
    } else {
        null()
    };
    let mut empty: sigset_t = ::core::mem::zeroed();
    sigemptyset(&mut empty);

    let rfd = ctx.job_fds.0.get()[0];
    loop {
        // An all-zero `fd_set` is already the empty set (`FD_ZERO`).
        let mut readfds: libc::fd_set = ::core::mem::zeroed();
        FD_SET(rfd, &mut readfds);

        let r = pselect(rfd + 1, &mut readfds, null_mut(), null_mut(), specp, &empty);
        if r < 0 {
            match last_errno() {
                EINTR => return Ok(false),
                EBADF => {
                    // The read side was closed by jobserver_signal().
                    return Err(fatal_err(
                        ctx,
                        null::<Floc>(),
                        0,
                        c"job server shut down".as_ptr(),
                        &[],
                    ));
                }
                _ => return Err(pfatal_with_name_err(ctx, c"pselect jobs pipe".as_ptr())),
            }
        }
        if r == 0 {
            return Ok(false);
        }

        let mut intake = [0u8; 1];
        let n = loop {
            let n = read(rfd, intake.as_mut_ptr().cast(), intake.len());
            if n != -1 || last_errno() != EINTR {
                break n;
            }
        };
        if n < 0 {
            // The token was taken by another instance between the pselect
            // and the read; wait again.
            if last_errno() == EAGAIN {
                continue;
            }
            return Err(pfatal_with_name_err(ctx, c"read jobs pipe".as_ptr()));
        }
        return Ok(n > 0);
    }
}

// ---------------------------------------------------------------------------
// Output-sync mutex.

const MUTEX_PREFIX: &CStr = c"fnm:";

/// Whether the output-sync mutex is available.
pub fn osync_enabled(ctx: &crate::execctx::ExecContext) -> c_uint {
    (ctx.osync_handle.0.load(Ordering::Relaxed) >= 0) as c_uint
}

/// Create the output-sync lock file.
///
/// # Safety
/// Must run single-threaded during startup.
pub unsafe fn osync_setup(ctx: &crate::execctx::ExecContext) {
    let (h, nm) = open_named_tmpfd(ctx);
    // `nm` is an `xmalloc`'d name (null on failure): keep an owned copy and
    // free the original, which this function used to adopt as-is.
    let name = (!nm.is_null()).then(|| CStr::from_ptr(nm).to_owned());
    free(nm.cast());
    ctx.osync_tmpfile.set(name);
    ctx.osync_handle.0.store(h, Ordering::Relaxed);
    fd_noinherit(h);
    ctx.sync_root.0.store(true, Ordering::Relaxed);
}

/// Return the `--sync-mutex` value (`fnm:<path>`, lossily decoded as the
/// option string stores it) or `None` when output sync is off.
pub fn osync_get_mutex(ctx: &crate::execctx::ExecContext) -> Option<String> {
    if osync_enabled(ctx) == 0 {
        return None;
    }
    let osync_tmpfile = ctx
        .osync_tmpfile
        .get()
        .expect("an enabled output sync mutex always has a recorded path");
    let mut mutex = MUTEX_PREFIX.to_bytes().to_vec();
    mutex.extend_from_slice(osync_tmpfile.to_bytes());
    Some(String::from_utf8_lossy(&mutex).into_owned())
}

/// Adopt the output-sync mutex described by an inherited `--sync-mutex`
/// value. Returns `Ok(true)` on success, `Ok(false)` on a malformed value
/// (after reporting it), or the [`crate::build_result::BuildError`] a fatal
/// open failure produced (#432 Phase B). Both call sites are startup-only;
/// the one inside `main_0` propagates with `?`, the other
/// (`decode_output_sync_flags`) propagates likewise.
pub fn osync_parse_mutex(
    ctx: &crate::execctx::ExecContext,
    mutex: &CStr,
) -> Result<bool, crate::build_result::BuildError> {
    use std::os::fd::IntoRawFd;
    #[cfg(unix)]
    use std::os::unix::ffi::OsStrExt;
    #[cfg(target_os = "wasi")]
    use std::os::wasi::ffi::OsStrExt;

    // The suffix of a `CStr` is itself a valid `CStr`.
    let Some(path) = mutex
        .to_bytes_with_nul()
        .strip_prefix(MUTEX_PREFIX.to_bytes())
        .and_then(|rest| CStr::from_bytes_with_nul(rest).ok())
    else {
        crate::error!(
            ctx,
            None,
            "invalid --sync-mutex string '{}'",
            mutex.to_string_lossy()
        );
        return Ok(false);
    };

    // Replaces (and drops) any earlier name, as the `free` of the old pointer did.
    ctx.osync_tmpfile.set(Some(path.to_owned()));

    // `File::open` retries on `EINTR` and opens with `O_CLOEXEC`, which is
    // what the old `open` loop plus `fd_noinherit` did.
    let opened = std::fs::OpenOptions::new()
        .write(true)
        .open(std::ffi::OsStr::from_bytes(path.to_bytes()));
    match opened {
        Ok(file) => {
            ctx.osync_handle
                .0
                .store(file.into_raw_fd(), Ordering::Relaxed);
            Ok(true)
        }
        Err(err) => {
            ctx.osync_handle.0.store(-1, Ordering::Relaxed);
            // `pump_perror` renders `<what>: <strerror(errno)>\n`.
            let mut msg = Vec::new();
            crate::output::pump_perror(
                &mut msg,
                &format!("cannot open output sync mutex {}", path.to_string_lossy()),
                &err,
            );
            msg.pop();
            Err(crate::output::msg::fatal_err(
                ctx,
                None,
                &String::from_utf8_lossy(&msg),
            ))
        }
    }
}

/// Close the output-sync mutex, unlinking the file if we created it.
///
/// # Safety
/// Must run single-threaded. Also called from the fatal-signal path, so it
/// reaches `main_0`'s live context through the `CTX_PTR` borrow channel
/// rather than taking `&ExecContext` — and, since bare unit tests may run
/// with no context installed, `try_with_exec_context` treats that as "no
/// tmpfile to clear" rather than panicking.
pub unsafe fn osync_clear() {
    crate::entry::try_with_exec_context(|ctx| {
        let h = ctx.osync_handle.0.load(Ordering::Relaxed);
        if h >= 0 {
            close(h);
            ctx.osync_handle.0.store(-1, Ordering::Relaxed);
        }
        // Only the process that created the lock file removes it; one that
        // merely adopted an inherited mutex keeps its recorded name.
        if ctx.sync_root.0.load(Ordering::Relaxed) {
            if handling_fatal_signal(ctx) {
                // The signal path only reads the name: `try_with` never
                // blocks or allocates, and nothing is freed or cleared (the
                // process is about to die). If the lock is held at this
                // instant, the file is left behind (see `SignalPathCell`).
                let _ = ctx
                    .osync_tmpfile
                    .try_with(|name| crate::misc::unlink_c(name.as_ptr()));
            } else if let Some(name) = ctx.osync_tmpfile.take() {
                let _ = crate::misc::unlink_c(name.as_ptr());
            }
        }
    });
}

/// Take the output-sync lock (a blocking write lock on the first byte).
/// Returns `false` if locking failed and output sync should be disabled;
/// with output sync off there is nothing to lock and this returns `true`.
pub fn osync_acquire(ctx: &crate::execctx::ExecContext) -> bool {
    if osync_enabled(ctx) == 0 {
        return true;
    }
    let mut fl = flock {
        l_type: ::core::ffi::c_short::try_from(F_WRLCK).expect("F_WRLCK fits in c_short"),
        l_whence: ::core::ffi::c_short::try_from(SEEK_SET).expect("SEEK_SET fits in c_short"),
        l_start: 0,
        l_len: 1,
        l_pid: 0,
    };
    let fd = ctx.osync_handle.0.load(Ordering::Relaxed);
    // SAFETY: `fl` is a live, initialized `flock` that `F_SETLKW` only reads
    // (and may write back) for the duration of the call; any `fd` value is
    // sound, an invalid one just fails with `EBADF`.
    if unsafe { fcntl(fd, F_SETLKW, &raw mut fl) } == -1 {
        let err = ::std::io::Error::last_os_error();
        crate::output::pump_perror(&mut ::std::io::stderr(), "fcntl()", &err);
        return false;
    }
    true
}

/// Release the output-sync lock (unlock the first byte of the mutex file).
/// A failure is reported perror-style on stderr and otherwise ignored, as in
/// the C original.
pub fn osync_release(ctx: &crate::execctx::ExecContext) {
    if osync_enabled(ctx) == 0 {
        return;
    }
    let fl = flock {
        l_type: i16::try_from(F_UNLCK).expect("F_UNLCK fits in flock.l_type"),
        l_whence: i16::try_from(SEEK_SET).expect("SEEK_SET fits in flock.l_whence"),
        l_start: 0,
        l_len: 1,
        l_pid: 0,
    };
    let fd = ctx.osync_handle.0.load(Ordering::Relaxed);
    // SAFETY: `fcntl(F_SETLKW)` only reads the `flock` borrowed for the
    // duration of the call; an invalid `fd` is reported via `-1`/errno.
    let rc = unsafe { fcntl(fd, F_SETLKW, &raw const fl) };
    if rc == -1 {
        let err = std::io::Error::last_os_error();
        crate::output::pump_perror(&mut std::io::stderr(), "fcntl()", &err);
    }
}

// ---------------------------------------------------------------------------
// fd helpers.

/// A read fd that always reports EOF, handed to non-interactive children
/// as stdin. Created once and cached.
///
/// # Safety
/// Must run single-threaded the first time.
pub unsafe fn get_bad_stdin(ctx: &crate::execctx::ExecContext) -> i32 {
    let cached = ctx.bad_stdin.0.load(Ordering::Relaxed);
    if cached != -1 {
        return cached;
    }

    let mut pd: [i32; 2] = [0; 2];
    if pipe(pd.as_mut_ptr()) == 0 {
        // Close the write side so reads see EOF.
        close(pd[1]);
        fd_noinherit(pd[0]);
        match ctx
            .bad_stdin
            .0
            .compare_exchange(-1, pd[0], Ordering::Relaxed, Ordering::Relaxed)
        {
            Ok(_) => pd[0],
            Err(existing) => {
                close(pd[0]);
                existing
            }
        }
    } else {
        -1
    }
}

/// Clear `FD_CLOEXEC` on `fd` (a no-op if `fd` is not open).
pub fn fd_inherit(fd: i32) {
    let flags = fcntl_retry(fd, F_GETFD);
    if flags >= 0 {
        fcntl_set_retry(fd, F_SETFD, flags & !FD_CLOEXEC);
    }
}

/// Set `FD_CLOEXEC` on `fd` (a no-op if `fd` is not open).
pub fn fd_noinherit(fd: i32) {
    let flags = fcntl_retry(fd, F_GETFD);
    if flags >= 0 {
        fcntl_set_retry(fd, F_SETFD, flags | FD_CLOEXEC);
    }
}

/// If `fd` refers to a regular file, switch it to append mode (so parallel
/// writers don't clobber each other). Returns the previous flags, or -1 if
/// nothing was changed.
///
/// # Safety
/// `fd` must be an open descriptor.
pub unsafe fn fd_set_append(fd: i32) -> i32 {
    let mut flags: i32 = -1;
    // Only a regular file can meaningfully be put in append mode; a pipe or
    // terminal is left as it is.
    if crate::fs::metadata_of_fd(fd).is_ok_and(|m| m.is_file()) {
        flags = fcntl_retry(fd, F_GETFL);
        if flags >= 0 {
            fcntl_set_retry(fd, F_SETFL, flags | O_APPEND);
        }
    }
    flags
}

/// Restore the flags saved by [`fd_set_append`] (`flags` should come from
/// it; a negative value means nothing was changed and is ignored).
pub fn fd_reset_append(fd: i32, flags: i32) {
    if flags >= 0 {
        fcntl_set_retry(fd, F_SETFL, flags);
    }
}

/// Create an anonymous (unlinked) temp file fd, preferring `O_TMPFILE` and
/// falling back to `tmpfile(3)` when the temp dir is the default `/tmp`.
/// Returns -1 if no anonymous file can be made here.
///
/// # Safety
/// Must run single-threaded (reports errors through the printers).
pub unsafe fn os_anontmp(ctx: &crate::execctx::ExecContext) -> i32 {
    use std::os::fd::IntoRawFd;

    let tdir = get_tmpdir(ctx);

    if ctx.tmpfile_works.0.load(Ordering::Relaxed) {
        match open_tmpfile_in(&tdir) {
            Ok(file) => return file.into_raw_fd(),
            Err(e) => {
                if 0x1 & db_level(ctx) != 0 {
                    let mut msg = Vec::with_capacity(64);
                    msg.extend_from_slice(b"Cannot open '");
                    msg.extend_from_slice(tdir.to_bytes());
                    msg.extend_from_slice(b"' with O_TMPFILE: ");
                    msg.extend_from_slice(crate::misc::strerror_text(&e).as_bytes());
                    msg.extend_from_slice(b".\n");
                    crate::output::trace_out(&msg);
                }
                ctx.tmpfile_works.0.store(false, Ordering::Relaxed);
            }
        }
    }

    // tmpfile() used the system default temp dir, so only fall back to this
    // when that's where we want the file anyway. The std replacement does
    // what tmpfile(3) does — create an unnamed (immediately unlinked) file
    // in /tmp, mode 0600 — and keeps the C 'tmpfile: <strerror>' error
    // bytes. The separate 'dup:' error path is gone: we own the fd, so no
    // dup happens (C could hit it only by exhausting fds on the dup after
    // a successful tmpfile; that now fails at the open with 'tmpfile:').
    if tdir.as_c_str() != c"/tmp" {
        return -1;
    }
    match anon_unlinked_tmp() {
        Ok(file) => file.into_raw_fd(),
        Err(e) => {
            crate::error!(ctx, None, "tmpfile: {}", crate::misc::strerror_text(&e));
            -1
        }
    }
}

/// `open(dir, O_RDWR | O_TMPFILE | O_EXCL, 0600)` through `std::fs`, which
/// also retries on `EINTR` as the C `EINTRLOOP` did.
fn open_tmpfile_in(dir: &CStr) -> std::io::Result<std::fs::File> {
    #[cfg(unix)]
    use std::os::unix::fs::OpenOptionsExt;
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true).write(true);
    // WASI's `OpenOptions` has neither `custom_flags` nor `mode`; there the
    // open is the plain `O_RDWR` one (O_TMPFILE is a stand-in on wasm anyway).
    #[cfg(unix)]
    opts.custom_flags(O_TMPFILE | O_EXCL).mode(0o600);
    opts.open(crate::fs::path(dir.to_bytes()))
}

/// tmpfile(3) via std::fs: create a fresh 0600 file in /tmp with a pid- and
/// counter-qualified name (create_new retries collisions), then unlink it so
/// only the descriptor remains.
fn anon_unlinked_tmp() -> std::io::Result<std::fs::File> {
    #[cfg(unix)]
    use std::os::unix::fs::OpenOptionsExt;
    static SEQ: ::core::sync::atomic::AtomicU32 = ::core::sync::atomic::AtomicU32::new(0);
    let pid = std::process::id();
    loop {
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let path = format!("/tmp/GmAnon{pid}-{seq}");
        let mut opts = std::fs::OpenOptions::new();
        opts.read(true).write(true).create_new(true);
        // WASI's `OpenOptions` has no `mode()` extension (no POSIX permission
        // bits over its capability-based filesystem API); the file is opened
        // with the target's default permissions there instead.
        #[cfg(unix)]
        opts.mode(0o600);
        match opts.open(&path) {
            Ok(f) => {
                let _ = std::fs::remove_file(&path);
                return Ok(f);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Tests that open fds or probe fd numbers (`F_GETFD`) share one process,
    /// so a closed fd number can be reused by a concurrent test and make an
    /// "is it closed?" probe lie. Serialize them.
    static FD_TEST_LOCK: ::std::sync::Mutex<()> = ::std::sync::Mutex::new(());

    fn fd_guard() -> ::std::sync::MutexGuard<'static, ()> {
        FD_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner())
    }
    use crate::misc::xmalloc;
    use crate::output::{INTSTR_LENGTH, error};
    use libc::{O_RDONLY, O_RDWR, perror, sprintf, sscanf, strncmp};

    /// The preserved c2rust `osync_get_mutex`: an `xmalloc`'d, `sprintf`-built
    /// `fnm:<path>` or null when output sync is off.
    unsafe fn osync_get_mutex_unsafe_oracle(ctx: &crate::execctx::ExecContext) -> *mut c_char {
        if osync_enabled(ctx) == 0 {
            return null_mut();
        }
        let osync_tmpfile = ctx
            .osync_tmpfile
            .get()
            .expect("an enabled output sync mutex always has a recorded path");
        let mutex =
            xmalloc(osync_tmpfile.count_bytes() + MUTEX_PREFIX.to_bytes().len() + 1) as *mut c_char;
        sprintf(mutex, c"fnm:%s".as_ptr(), osync_tmpfile.as_ptr());
        mutex
    }

    /// The c2rust `fcntl_retry`, kept verbatim as a differential oracle.
    unsafe fn fcntl_retry_unsafe_oracle(fd: i32, cmd: i32) -> i32 {
        loop {
            let r = fcntl(fd, cmd);
            if !(r == -1 && *__errno_location() == EINTR) {
                return r;
            }
        }
    }

    /// The c2rust `fcntl_set_retry`, kept verbatim as a differential oracle.
    unsafe fn fcntl_set_retry_unsafe_oracle(fd: i32, cmd: i32, arg: i32) -> i32 {
        loop {
            let r = fcntl(fd, cmd, arg);
            if !(r == -1 && *__errno_location() == EINTR) {
                return r;
            }
        }
    }

    /// The safe `fcntl_retry`/`fcntl_set_retry` agree with the c2rust
    /// originals on return value and resulting fd state, for open and
    /// closed descriptors alike.
    #[test]
    fn fcntl_retry_wrappers_match_unsafe_oracle() {
        let _fds = fd_guard();
        let mut fds = [-1i32; 2];
        assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
        let fd = fds[0];

        for &(cmd, arg) in &[
            (F_SETFD, FD_CLOEXEC),
            (F_SETFD, 0),
            (F_SETFL, O_NONBLOCK),
            (F_SETFL, 0),
        ] {
            let get = if cmd == F_SETFD { F_GETFD } else { F_GETFL };
            let new = fcntl_set_retry(fd, cmd, arg);
            let after_new = fcntl_retry(fd, get);
            let old = unsafe { fcntl_set_retry_unsafe_oracle(fd, cmd, arg) };
            let after_old = unsafe { fcntl_retry_unsafe_oracle(fd, get) };
            assert_eq!(new, old);
            assert_eq!(after_new, after_old);
        }

        // An invalid descriptor fails identically (-1, no retry loop).
        assert_eq!(fcntl_retry(-1, F_GETFD), unsafe {
            fcntl_retry_unsafe_oracle(-1, F_GETFD)
        });
        assert_eq!(fcntl_set_retry(-1, F_SETFD, FD_CLOEXEC), unsafe {
            fcntl_set_retry_unsafe_oracle(-1, F_SETFD, FD_CLOEXEC)
        });
        unsafe {
            close(fds[0]);
            close(fds[1]);
        }
    }

    /// `fd_reset_append` restores saved flags and ignores the `-1`
    /// "nothing changed" sentinel.
    #[test]
    fn fd_reset_append_restores_flags_and_ignores_sentinel() {
        let _fds = fd_guard();
        let mut fds = [-1i32; 2];
        assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
        let fd = fds[1];
        let orig = fcntl_retry(fd, F_GETFL);
        assert!(orig >= 0);
        assert!(fcntl_set_retry(fd, F_SETFL, orig | O_NONBLOCK) >= 0);
        fd_reset_append(fd, -1);
        assert_ne!(fcntl_retry(fd, F_GETFL) & O_NONBLOCK, 0, "-1 is a no-op");
        fd_reset_append(fd, orig);
        assert_eq!(fcntl_retry(fd, F_GETFL), orig);
        unsafe {
            close(fds[0]);
            close(fds[1]);
        }
    }

    /// The c2rust `osync_release`, kept verbatim as a differential oracle.
    unsafe fn osync_release_unsafe_oracle(ctx: &crate::execctx::ExecContext) {
        if osync_enabled(ctx) != 0 {
            let mut fl: flock = ::core::mem::zeroed();
            fl.l_type = F_UNLCK as ::core::ffi::c_short;
            fl.l_whence = SEEK_SET as ::core::ffi::c_short;
            fl.l_start = 0;
            fl.l_len = 1;
            if fcntl(
                ctx.osync_handle.0.load(Ordering::Relaxed),
                F_SETLKW,
                &mut fl,
            ) == -1
            {
                perror(c"fcntl()".as_ptr());
            }
        }
    }

    /// The safe `osync_release` and the preserved oracle agree: a disabled
    /// handle is a no-op, a held lock is released (so it can be re-taken),
    /// and a bad descriptor is reported without aborting.
    #[test]
    fn osync_release_matches_unsafe_oracle() {
        let _fds = fd_guard();
        let ctx = crate::execctx::ExecContext::default();

        ctx.osync_handle.0.store(-1, Ordering::Relaxed);
        osync_release(&ctx);
        unsafe { osync_release_unsafe_oracle(&ctx) };

        let path =
            std::env::temp_dir().join(format!("makers_osync_release_{}", std::process::id()));
        let file = std::fs::File::create(&path).expect("create mutex file");
        let fd = std::os::fd::AsRawFd::as_raw_fd(&file);
        ctx.osync_handle.0.store(fd, Ordering::Relaxed);
        for release in [
            |c: &crate::execctx::ExecContext| osync_release(c),
            |c: &crate::execctx::ExecContext| unsafe { osync_release_unsafe_oracle(c) },
        ] {
            assert!(osync_acquire(&ctx));
            release(&ctx);
            assert!(osync_acquire(&ctx), "lock re-taken after release");
            release(&ctx);
        }
        drop(file);
        let _ = std::fs::remove_file(&path);

        // A descriptor far past any open fd: both report the `fcntl()`
        // failure on stderr and return normally.
        ctx.osync_handle.0.store(1 << 30, Ordering::Relaxed);
        osync_release(&ctx);
        unsafe { osync_release_unsafe_oracle(&ctx) };
        ctx.osync_handle.0.store(-1, Ordering::Relaxed);
    }

    /// The c2rust `jobserver_get_auth`, kept verbatim as a differential
    /// oracle: an `xmalloc`'d, `sprintf`-formatted auth string.
    unsafe fn jobserver_get_auth_unsafe_oracle(ctx: &crate::execctx::ExecContext) -> *mut c_char {
        if js_type_get(ctx) == JsType::Fifo {
            let fifo_name = ctx
                .fifo_name
                .get()
                .expect("a fifo jobserver always has a recorded path");
            let auth =
                xmalloc(fifo_name.count_bytes() + FIFO_PREFIX.to_bytes().len() + 1) as *mut c_char;
            sprintf(auth, c"fifo:%s".as_ptr(), fifo_name.as_ptr());
            auth
        } else {
            let fds = ctx.job_fds.0.get();
            let auth = xmalloc(INTSTR_LENGTH * 2 + 2) as *mut c_char;
            sprintf(auth, c"%d,%d".as_ptr(), fds[0], fds[1]);
            auth
        }
    }

    #[test]
    fn jobserver_get_auth_matches_oracle() {
        let ctx = crate::entry::install_default_exec_context_for_test();
        let saved_type = js_type_get(&ctx);
        let saved_fds = ctx.job_fds.0.get();
        let saved_name = ctx.fifo_name.take();

        let check = |case: &str| {
            let new = jobserver_get_auth(&ctx);
            // SAFETY: the oracle returns a fresh `xmalloc`'d NUL-terminated
            // string, read once and freed once here.
            let old = unsafe {
                let p = jobserver_get_auth_unsafe_oracle(&ctx);
                let s = CStr::from_ptr(p).to_string_lossy().into_owned();
                libc::free(p.cast());
                s
            };
            assert_eq!(new, old, "{case}");
        };

        for (ty, fds) in [
            (JsType::Pipe, [3, 4]),
            (JsType::Pipe, [-1, -1]),
            (JsType::Pipe, [i32::MAX, i32::MIN]),
            (JsType::None, [7, 0]),
        ] {
            js_type_set(&ctx, ty);
            ctx.job_fds.0.set(fds);
            check(&format!("type {} fds {fds:?}", ty as u8));
        }

        js_type_set(&ctx, JsType::Fifo);
        for name in [c"/tmp/GmFIFO123", c"", c"/tmp/dir with space/\xffx"] {
            ctx.fifo_name.set(Some(name.to_owned()));
            check(&format!("fifo {name:?}"));
        }

        js_type_set(&ctx, saved_type);
        ctx.job_fds.0.set(saved_fds);
        ctx.fifo_name.set(saved_name);
    }

    /// The c2rust `O_TMPFILE` open loop from `os_anontmp`, kept verbatim as
    /// a differential oracle for `open_tmpfile_in`. Returns the fd or errno.
    unsafe fn open_tmpfile_unsafe_oracle(tdir: &CStr) -> Result<i32, i32> {
        let mut fd: i32;
        loop {
            fd = open(tdir.as_ptr(), O_RDWR | O_TMPFILE | O_EXCL, 0o600_i32);
            if !(fd == -1 && *__errno_location() == EINTR) {
                break;
            }
        }
        if fd >= 0 {
            Ok(fd)
        } else {
            Err(*__errno_location())
        }
    }

    #[test]
    fn open_tmpfile_in_matches_oracle() {
        let missing = c"/nonexistent-dir-for-os-anontmp-test";
        let regular = c"/proc/self/exe";
        for dir in [c"/tmp", missing, regular] {
            let new = open_tmpfile_in(dir).map_err(|e| e.raw_os_error().unwrap_or(0));
            // SAFETY: `dir` is a NUL-terminated literal; the oracle only
            // calls `open` and reads errno.
            let old = unsafe { open_tmpfile_unsafe_oracle(dir) };
            assert_eq!(new.is_ok(), old.is_ok(), "{dir:?}");
            if let (Err(a), Err(b)) = (&new, &old) {
                assert_eq!(a, b, "{dir:?}");
            }
            // `new`'s `File` closes itself on drop.
            if let Ok(fd) = old {
                // SAFETY: the oracle's fd was just opened here and is unowned.
                unsafe { close(fd) };
            }
        }
    }

    /// The c2rust `check_io_state`, kept verbatim as a differential oracle
    /// for the safe rewrite.
    unsafe fn check_io_state_unsafe_oracle(ctx: &crate::execctx::ExecContext) -> c_uint {
        let mut state = ctx.io_state.0.load(Ordering::Relaxed);
        if state != IO_UNKNOWN as c_uint {
            return state;
        }

        if fcntl(libc::STDIN_FILENO, F_GETFD) != -1 || *__errno_location() != EBADF {
            state |= IO_STDIN_OK as c_uint;
        }
        if fcntl(libc::STDOUT_FILENO, F_GETFD) != -1 || *__errno_location() != EBADF {
            state |= IO_STDOUT_OK as c_uint;
        }
        if fcntl(libc::STDERR_FILENO, F_GETFD) != -1 || *__errno_location() != EBADF {
            state |= IO_STDERR_OK as c_uint;
        }

        if state & (IO_STDOUT_OK | IO_STDERR_OK) as c_uint
            == (IO_STDOUT_OK | IO_STDERR_OK) as c_uint
        {
            let file_id = |fd| unsafe { crate::fs::metadata_of_fd(fd) }
                .ok()
                .and_then(|m| m.id());
            if file_id(libc::STDOUT_FILENO)
                .zip(file_id(libc::STDERR_FILENO))
                .is_some_and(|(out, err)| out == err)
            {
                state |= IO_COMBINED_OUTERR as c_uint;
            }
        }

        ctx.io_state.0.store(state, Ordering::Relaxed);
        state
    }

    /// The safe `check_io_state` agrees with the c2rust original on this
    /// process's real stdio, and both memoize into the context.
    #[test]
    fn check_io_state_matches_unsafe_oracle() {
        let safe_ctx = crate::execctx::ExecContext::default();
        let oracle_ctx = crate::execctx::ExecContext::default();
        let got = check_io_state(&safe_ctx);
        let want = unsafe { check_io_state_unsafe_oracle(&oracle_ctx) };
        assert_eq!(got, want);
        assert_ne!(got, IO_UNKNOWN);
        assert_eq!(safe_ctx.io_state.0.load(Ordering::Relaxed), got);
    }

    /// A cached result is returned as-is, without re-probing.
    #[test]
    fn check_io_state_returns_cached_value() {
        let ctx = crate::execctx::ExecContext::default();
        ctx.io_state.0.store(IO_STDERR_OK, Ordering::Relaxed);
        assert_eq!(check_io_state(&ctx), IO_STDERR_OK);
        let oracle_ctx = crate::execctx::ExecContext::default();
        oracle_ctx.io_state.0.store(IO_STDERR_OK, Ordering::Relaxed);
        assert_eq!(
            unsafe { check_io_state_unsafe_oracle(&oracle_ctx) },
            IO_STDERR_OK
        );
    }

    /// Probing a pipe: both ends are usable, and two descriptors for the
    /// same pipe end share an identity while the two ends differ.
    #[test]
    fn probe_std_fd_reports_open_fds_and_identity() {
        let _fds = fd_guard();
        use std::os::fd::AsFd;
        let (r, w) = std::io::pipe().expect("pipe");
        let w2 = w.try_clone().expect("dup");
        let pr = probe_std_fd(r.as_fd());
        let pw = probe_std_fd(w.as_fd());
        let pw2 = probe_std_fd(w2.as_fd());
        assert!(pr.ok && pw.ok && pw2.ok);
        assert!(pw.id.is_some());
        assert_eq!(pw.id, pw2.id);
        assert_eq!(pr.id, pw.id, "both ends of one pipe are one inode");
    }

    /// The tmpfile(3) replacement hands back a read-write descriptor whose
    /// path is already gone: data round-trips through the fd, and /tmp
    /// holds no GmAnon file for this pid afterwards.
    #[test]
    fn anon_unlinked_tmp_round_trips_and_leaves_no_name() {
        use std::io::{Read, Seek, Write};
        let mut f = anon_unlinked_tmp().expect("anon tmp file");
        f.write_all(b"osync probe").expect("write");
        f.rewind().expect("rewind");
        let mut back = String::new();
        f.read_to_string(&mut back).expect("read");
        assert_eq!(back, "osync probe");
        let pid = std::process::id();
        let leftover = std::fs::read_dir("/tmp")
            .expect("read /tmp")
            .filter_map(|e| e.ok())
            .any(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with(&format!("GmAnon{pid}-"))
            });
        assert!(!leftover, "temp name should be unlinked immediately");
    }

    /// `osync_enabled` reflects the sign of the output-sync handle: a
    /// negative handle (the unset default) means disabled, a non-negative
    /// fd means enabled. Each test now gets its own `ExecContext`, so no
    /// shared-state lock or save/restore dance is needed.
    #[test]
    fn osync_enabled_tracks_handle_sign() {
        let ctx = crate::execctx::ExecContext::default();

        ctx.osync_handle.0.store(-1, Ordering::Relaxed);
        assert_eq!(osync_enabled(&ctx), 0, "negative handle is disabled");

        ctx.osync_handle.0.store(0, Ordering::Relaxed);
        assert_eq!(osync_enabled(&ctx), 1, "fd 0 is enabled");

        ctx.osync_handle.0.store(7, Ordering::Relaxed);
        assert_eq!(osync_enabled(&ctx), 1, "positive fd is enabled");
    }

    /// Original c2rust `osync_acquire`, preserved verbatim.
    unsafe fn osync_acquire_unsafe_oracle(ctx: &crate::execctx::ExecContext) -> c_uint {
        if osync_enabled(ctx) != 0 {
            let mut fl: flock = ::core::mem::zeroed();
            fl.l_type = F_WRLCK as ::core::ffi::c_short;
            fl.l_whence = SEEK_SET as ::core::ffi::c_short;
            fl.l_start = 0;
            fl.l_len = 1;
            if fcntl(
                ctx.osync_handle.0.load(Ordering::Relaxed),
                F_SETLKW,
                &mut fl,
            ) == -1
            {
                perror(c"fcntl()".as_ptr());
                return 0;
            }
        }
        1
    }

    /// The safe `osync_acquire` agrees with the c2rust original when output
    /// sync is off, when the lock is taken on a writable file, and when the
    /// lock fails (a write lock on a read-only fd is `EBADF`).
    #[test]
    fn osync_acquire_matches_unsafe_oracle() {
        let _fds = fd_guard();
        use std::os::fd::AsRawFd;

        let path = std::env::temp_dir().join(format!("osync-acquire-{}", std::process::id()));
        let rw = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(&path)
            .expect("create lock file");
        let ro = std::fs::File::open(&path).expect("reopen lock file read-only");

        for (fd, expected) in [(-1, true), (rw.as_raw_fd(), true), (ro.as_raw_fd(), false)] {
            let ctx = crate::execctx::ExecContext::default();
            ctx.osync_handle.0.store(fd, Ordering::Relaxed);
            let new = osync_acquire(&ctx);
            // SAFETY: test-only call of the preserved oracle on a valid context.
            let old = unsafe { osync_acquire_unsafe_oracle(&ctx) };
            assert_eq!(new, expected, "fd {fd}");
            assert_eq!(new, old != 0, "fd {fd}");
        }
        let _ = std::fs::remove_file(&path);
    }

    /// `jobserver_enabled` is true for any active style and false for
    /// `None`, and `ctx.js_type` round-trips through `js_type_get`/
    /// `js_type_set` for every variant.
    #[test]
    fn jobserver_enabled_tracks_js_type() {
        let ctx = crate::execctx::ExecContext::default();

        js_type_set(&ctx, JsType::None);
        assert!(js_type_get(&ctx) == JsType::None);
        assert_eq!(jobserver_enabled(&ctx), 0, "None is disabled");

        js_type_set(&ctx, JsType::Pipe);
        assert!(js_type_get(&ctx) == JsType::Pipe);
        assert_eq!(jobserver_enabled(&ctx), 1, "Pipe is enabled");

        js_type_set(&ctx, JsType::Fifo);
        assert!(js_type_get(&ctx) == JsType::Fifo);
        assert_eq!(jobserver_enabled(&ctx), 1, "Fifo is enabled");
    }

    /// `jobserver_get_invalid_auth` returns null for fifo jobservers (which
    /// carry no `+`-prefix marker) and the sentinel `--jobserver-auth=-2,-2`
    /// string otherwise.
    #[test]
    fn invalid_auth_is_null_only_for_fifo() {
        let ctx = crate::execctx::ExecContext::default();

        js_type_set(&ctx, JsType::Fifo);
        assert!(
            jobserver_get_invalid_auth(&ctx).is_null(),
            "fifo has no marker"
        );

        for t in [JsType::None, JsType::Pipe] {
            js_type_set(&ctx, t);
            let p = jobserver_get_invalid_auth(&ctx);
            assert!(!p.is_null(), "non-fifo returns the sentinel auth");
            // SAFETY: `p` points at a `&'static CStr` literal when non-null.
            let s = unsafe { CStr::from_ptr(p) };
            assert_eq!(s.to_bytes(), b" --jobserver-auth=-2,-2");
        }
    }

    /// `jobserver_acquire_all` drains every token sitting in the jobserver
    /// pipe and reports how many it got, closing the write side first so the
    /// read loop sees EOF once the pipe is empty.
    ///
    /// Also pins the teardown-path contract from #442: the function returns a
    /// count rather than terminating, so a `set_blocking` failure on the way
    /// out can be reported without taking the process (and, in an embedded
    /// `Session`, every other tenant) down with it.
    #[test]
    fn jobserver_acquire_all_drains_the_pipe_and_counts_tokens() {
        let _fds = fd_guard();
        let ctx = crate::execctx::ExecContext::default();

        let mut fds: [i32; 2] = [-1, -1];
        assert_eq!(
            unsafe { libc::pipe(fds.as_mut_ptr()) },
            0,
            "pipe() for the fake jobserver"
        );

        // Seed the pipe the way `jobserver_setup` would: one byte per token.
        const TOKENS: usize = 5;
        let seed = [b'+'; TOKENS];
        assert_eq!(
            unsafe { libc::write(fds[1], seed.as_ptr() as *const libc::c_void, TOKENS) },
            TOKENS as isize,
            "seed the jobserver tokens"
        );

        // `-d`'s jobserver bit (0x4) also exercises the trace line.
        crate::entry::set_db_level(&ctx, 0x4);

        ctx.job_fds.0.set(fds);
        let tokens = unsafe { jobserver_acquire_all(&ctx) };
        assert_eq!(tokens as usize, TOKENS, "every seeded token is drained");

        // The write side is closed by the drain; only the read side is left.
        let left = ctx.job_fds.0.get();
        assert_eq!(left[1], -1, "write side closed and recorded as -1");
        unsafe { libc::close(left[0]) };
    }

    /// The c2rust body of `jobserver_release`, kept verbatim as a
    /// differential oracle for the cleaned-up version.
    unsafe fn jobserver_release_unsafe_oracle(ctx: &crate::execctx::ExecContext, is_fatal: i32) {
        let mut r: i32;
        let wfd = ctx.job_fds.0.get()[1];
        let token_byte: c_char = token;
        loop {
            r = write(wfd, &raw const token_byte as *const c_void, 1) as i32;
            if !(r == -1 && *__errno_location() == EINTR) {
                break;
            }
        }
        if r != 1 {
            if is_fatal != 0 {
                pfatal_with_name(ctx, c"write jobserver".as_ptr());
            }
            perror_with_name(ctx, c"write".as_ptr(), c"".as_ptr());
        }
    }

    /// `jobserver_release` writes exactly one `+` token to the jobserver's
    /// write end, same as the c2rust oracle; with a bad write fd and
    /// `is_fatal == false` both report the error and return.
    #[test]
    fn jobserver_release_matches_unsafe_oracle() {
        let _fds = fd_guard();
        let ctx = crate::execctx::ExecContext::default();
        let mut fds: [i32; 2] = [-1, -1];
        assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0, "pipe()");
        ctx.job_fds.0.set(fds);

        unsafe { jobserver_release(&ctx, false) };
        unsafe { jobserver_release_unsafe_oracle(&ctx, 0) };
        unsafe { jobserver_release(&ctx, true) };
        unsafe { jobserver_release_unsafe_oracle(&ctx, 1) };

        let mut buf = [0u8; 8];
        let n = unsafe { libc::read(fds[0], buf.as_mut_ptr().cast(), buf.len()) };
        assert_eq!(n, 4, "one token byte per release");
        assert_eq!(&buf[..4], b"++++");

        // A closed write end: both versions report and return (non-fatal).
        unsafe { libc::close(fds[1]) };
        ctx.job_fds.0.set([fds[0], -1]);
        unsafe { jobserver_release(&ctx, false) };
        unsafe { jobserver_release_unsafe_oracle(&ctx, 0) };

        unsafe { libc::close(fds[0]) };
    }

    /// An empty jobserver pipe drains to zero tokens rather than blocking:
    /// closing the write side first makes the very first read see EOF. The
    /// untraced (`-d` off) path is the default here, covering the other side
    /// of the debug branch above.
    #[test]
    fn jobserver_acquire_all_reports_zero_for_an_empty_pipe() {
        let _fds = fd_guard();
        let ctx = crate::execctx::ExecContext::default();

        let mut fds: [i32; 2] = [-1, -1];
        assert_eq!(
            unsafe { libc::pipe(fds.as_mut_ptr()) },
            0,
            "pipe() for the fake jobserver"
        );

        ctx.job_fds.0.set(fds);
        let tokens = unsafe { jobserver_acquire_all(&ctx) };
        assert_eq!(tokens, 0, "nothing to drain");

        unsafe { libc::close(ctx.job_fds.0.get()[0]) };
    }

    /// `job_rfd()` reflects `ctx.job_rfd`: negative when there is no private
    /// read dup (the default), the fd value once set.
    #[test]
    fn job_rfd_tracks_atomic() {
        let ctx = crate::execctx::ExecContext::default();
        assert_eq!(job_rfd(&ctx), -1, "default is unset");

        ctx.job_rfd.0.store(5, Ordering::Relaxed);
        assert_eq!(job_rfd(&ctx), 5, "reflects the stored fd");
    }

    /// `jobserver_signal` is a safe `fn` reached directly from the `SIGCHLD`
    /// handler with no `&ExecContext` parameter, so it resolves the live
    /// context through the `CTX_PTR` borrow channel (thread-local, so this
    /// doesn't race other tests' own contexts). It's a no-op when no private
    /// read dup is installed (`job_rfd < 0`).
    #[test]
    fn jobserver_signal_is_noop_when_unset() {
        let _fds = fd_guard();
        let _ctx = crate::entry::install_default_exec_context_for_test();
        crate::entry::with_exec_context(|ctx| ctx.job_rfd.0.store(-1, Ordering::Relaxed));

        jobserver_signal();

        assert_eq!(
            crate::entry::with_exec_context(|ctx| ctx.job_rfd.0.load(Ordering::Relaxed)),
            -1,
            "stays unset; nothing was closed"
        );
    }

    /// `jobserver_pre_child`/`jobserver_post_child` only touch the fds when
    /// both `recursive` is set and the active style is `Pipe` — the other
    /// two conditions (non-recursive, or recursive but fifo-style) must
    /// short-circuit as no-ops. Drives a real pipe through all three
    /// branches so the `FD_CLOEXEC` toggle is actually observed via
    /// `fcntl`, not just inferred from the guard logic.
    #[test]
    fn pre_post_child_toggle_cloexec_only_for_recursive_pipe() {
        let _fds = fd_guard();
        let ctx = crate::execctx::ExecContext::default();

        let mut fds = [-1i32; 2];
        assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
        ctx.job_fds.0.set(fds);
        fd_noinherit(fds[0]);
        fd_noinherit(fds[1]);
        let cloexec = |fd: i32| fcntl_retry(fd, F_GETFD) & FD_CLOEXEC;

        // recursive == 0: no-op regardless of style.
        js_type_set(&ctx, JsType::Pipe);
        jobserver_pre_child(&ctx, 0);
        assert_eq!(cloexec(fds[0]), FD_CLOEXEC, "non-recursive is a no-op");

        // recursive != 0 but fifo-style: no-op.
        js_type_set(&ctx, JsType::Fifo);
        jobserver_pre_child(&ctx, 1);
        assert_eq!(cloexec(fds[0]), FD_CLOEXEC, "fifo style is a no-op");

        // recursive != 0 and pipe-style: actually clears FD_CLOEXEC.
        js_type_set(&ctx, JsType::Pipe);
        jobserver_pre_child(&ctx, 1);
        assert_eq!(cloexec(fds[0]), 0, "pre_child inherits both fds");
        assert_eq!(cloexec(fds[1]), 0, "pre_child inherits both fds");

        // jobserver_post_child undoes it under the same conditions.
        jobserver_post_child(&ctx, 1);
        assert_eq!(cloexec(fds[0]), FD_CLOEXEC, "post_child restores cloexec");
        assert_eq!(cloexec(fds[1]), FD_CLOEXEC, "post_child restores cloexec");

        unsafe {
            close(fds[0]);
            close(fds[1]);
        }
    }

    /// A closed read fd makes `pselect` fail with `EBADF` — the
    /// "jobserver_signal() closed the read side" case — which is fatal:
    /// `Err(BuildError::Failure)`, not a plain `Ok(0)`.
    ///
    /// The read end is first moved to a high descriptor number and closed
    /// *there*: `pipe()`/`open()` always hand back the lowest free fd, so
    /// closing a low one and expecting it to stay invalid races any test
    /// that opens a descriptor concurrently (which is how this used to flake
    /// once posixos grew a second pipe-driving test).
    #[test]
    fn jobserver_acquire_fatals_on_closed_read_fd() {
        let _fds = fd_guard();
        let ctx = crate::execctx::ExecContext::default();
        let mut fds = [-1i32; 2];
        assert_eq!(unsafe { pipe(fds.as_mut_ptr()) }, 0);
        let high = unsafe { libc::fcntl(fds[0], libc::F_DUPFD, 900) };
        assert!(high >= 900, "relocate the read end above the busy range");
        unsafe {
            close(fds[0]);
            close(high);
        }
        fds[0] = high;
        ctx.job_fds.0.set(fds);

        let result = unsafe { jobserver_acquire(&ctx, false) };

        assert_eq!(result, Err(crate::build_result::BuildError::Failure));

        unsafe { close(fds[1]) };
    }

    /// `jobserver_acquire` reads a token byte off `ctx.job_fds`'s read end. A
    /// byte already sitting in the pipe makes `pselect` return immediately
    /// readable, and the following `read` picks it up: a token was
    /// acquired. Drives the read pipe directly (no integration harness),
    /// so this branch has direct, deterministic coverage instead of relying
    /// on indirect exercise from parallel-build integration tests.
    #[test]
    fn acquire_reads_a_pending_token_byte() {
        let _fds = fd_guard();
        let ctx = crate::execctx::ExecContext::default();
        let mut fds = [-1i32; 2];
        assert_eq!(unsafe { pipe(fds.as_mut_ptr()) }, 0);
        ctx.job_fds.0.set(fds);

        let token_byte = b'+' as c_char;
        assert_eq!(
            unsafe { write(fds[1], &token_byte as *const c_char as *const c_void, 1) },
            1
        );

        assert_eq!(
            unsafe { jobserver_acquire(&ctx, false) },
            Ok(true),
            "token was read"
        );

        unsafe {
            close(fds[0]);
            close(fds[1]);
        }
    }

    /// When the write end is closed with nothing pending, the read end
    /// hits EOF: `pselect` still reports it readable, but `read` returns 0
    /// bytes, so `jobserver_acquire` reports no token acquired (`0`) rather
    /// than treating EOF as a token.
    #[test]
    fn acquire_reports_no_token_on_pipe_eof() {
        let _fds = fd_guard();
        let ctx = crate::execctx::ExecContext::default();
        let mut fds = [-1i32; 2];
        assert_eq!(unsafe { pipe(fds.as_mut_ptr()) }, 0);
        ctx.job_fds.0.set(fds);
        unsafe { close(fds[1]) };

        assert_eq!(
            unsafe { jobserver_acquire(&ctx, false) },
            Ok(false),
            "EOF is not a token"
        );

        unsafe { close(fds[0]) };
    }

    /// A nonzero `timeout` arms `pselect`'s own 1-second timer (the
    /// `Alarms don't interrupt pselect` branch) instead of blocking
    /// indefinitely. With a token already pending, `pselect` still returns
    /// readable immediately, so this exercises the timer-arming branch
    /// without actually waiting out the timeout.
    #[test]
    fn acquire_with_nonzero_timeout_still_reads_a_pending_token() {
        let _fds = fd_guard();
        let ctx = crate::execctx::ExecContext::default();
        let mut fds = [-1i32; 2];
        assert_eq!(unsafe { pipe(fds.as_mut_ptr()) }, 0);
        ctx.job_fds.0.set(fds);

        let token_byte = b'+' as c_char;
        assert_eq!(
            unsafe { write(fds[1], &token_byte as *const c_char as *const c_void, 1) },
            1
        );

        assert_eq!(
            unsafe { jobserver_acquire(&ctx, true) },
            Ok(true),
            "token was read under the armed timeout"
        );

        unsafe {
            close(fds[0]);
            close(fds[1]);
        }
    }

    /// The c2rust-shaped `jobserver_acquire`, preserved verbatim as a
    /// differential oracle for the cleaned-up version.
    unsafe fn jobserver_acquire_unsafe_oracle(
        ctx: &crate::execctx::ExecContext,
        timeout: i32,
    ) -> Result<c_uint, crate::build_result::BuildError> {
        let mut spec = timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        let mut specp: *mut timespec = null_mut();
        let mut empty: sigset_t = ::core::mem::zeroed();
        sigemptyset(&mut empty);

        if timeout != 0 {
            spec.tv_sec = 1;
            spec.tv_nsec = 0;
            specp = &mut spec;
        }

        let rfd = ctx.job_fds.0.get()[0];
        loop {
            let mut readfds: libc::fd_set = ::core::mem::zeroed();
            libc::FD_ZERO(&mut readfds);
            FD_SET(rfd, &mut readfds);

            let mut r = pselect(rfd + 1, &mut readfds, null_mut(), null_mut(), specp, &empty);
            if r < 0 {
                match *__errno_location() {
                    EINTR => return Ok(0),
                    EBADF => {
                        return Err(fatal_err(
                            ctx,
                            null::<Floc>(),
                            0,
                            c"job server shut down".as_ptr(),
                            &[],
                        ));
                    }
                    _ => return Err(pfatal_with_name_err(ctx, c"pselect jobs pipe".as_ptr())),
                }
            }
            if r == 0 {
                return Ok(0);
            }

            let mut intake: c_char = 0;
            loop {
                r = read(rfd, &mut intake as *mut c_char as *mut c_void, 1) as i32;
                if !(r == -1 && *__errno_location() == EINTR) {
                    break;
                }
            }
            if r < 0 {
                if *__errno_location() == EAGAIN {
                    continue;
                }
                return Err(pfatal_with_name_err(ctx, c"read jobs pipe".as_ptr()));
            }
            return Ok((r > 0) as c_uint);
        }
    }

    /// Drive the same pipe states (token pending, EOF, closed read fd,
    /// empty pipe with the 1s timeout) through both the cleaned-up
    /// `jobserver_acquire` and the preserved oracle; the results must agree.
    #[test]
    fn jobserver_acquire_matches_unsafe_oracle() {
        let _fds = fd_guard();
        // (bytes to seed, close write end, close read end, timeout)
        let cases: [(usize, bool, bool, bool); 6] = [
            (1, false, false, false),
            (2, false, false, true),
            (0, true, false, false),
            (1, true, false, true),
            (0, false, true, false),
            (0, false, false, true),
        ];
        for (seed, close_w, close_r, timeout) in cases {
            let run = |oracle: bool| {
                let ctx = crate::execctx::ExecContext::default();
                let mut fds = [-1i32; 2];
                assert_eq!(unsafe { pipe(fds.as_mut_ptr()) }, 0);
                let tokens = [b'+'; 2];
                assert_eq!(
                    unsafe { write(fds[1], tokens.as_ptr().cast(), seed) },
                    isize::try_from(seed).unwrap()
                );
                if close_w {
                    unsafe { close(fds[1]) };
                }
                if close_r {
                    // Relocate above the busy range before closing, as in
                    // `jobserver_acquire_fatals_on_closed_read_fd`.
                    let high = unsafe { libc::fcntl(fds[0], libc::F_DUPFD, 900) };
                    unsafe {
                        close(fds[0]);
                        close(high);
                    }
                    fds[0] = high;
                }
                ctx.job_fds.0.set(fds);
                let got = if oracle {
                    unsafe { jobserver_acquire_unsafe_oracle(&ctx, i32::from(timeout)) }
                        .map(|t| t == 1)
                } else {
                    unsafe { jobserver_acquire(&ctx, timeout) }
                };
                unsafe {
                    if !close_r {
                        close(fds[0]);
                    }
                    if !close_w {
                        close(fds[1]);
                    }
                }
                got
            };
            assert_eq!(
                run(false),
                run(true),
                "case seed={seed} close_w={close_w} close_r={close_r} timeout={timeout}"
            );
        }
    }

    /// A value that's neither `fifo:<path>` nor `<rfd>,<wfd>` is a malformed
    /// `--jobserver-auth` string, not a fatal condition: `Ok(false)`.
    #[test]
    fn jobserver_parse_auth_rejects_malformed_string() {
        let ctx = crate::execctx::ExecContext::default();
        let result = unsafe { jobserver_parse_auth(&ctx, c"not-an-auth-string") };
        assert_eq!(result, Ok(false));
    }

    /// `-2,-2` is the sentinel a parent make uses to say "no usable
    /// jobserver was inherited" — rejected without touching fds, `Ok(false)`.
    #[test]
    fn jobserver_parse_auth_rejects_invalid_marker() {
        let ctx = crate::execctx::ExecContext::default();
        let result = unsafe { jobserver_parse_auth(&ctx, c"-2,-2") };
        assert_eq!(result, Ok(false));
    }

    /// A syntactically valid `<rfd>,<wfd>` pair naming closed/nonexistent
    /// descriptors fails the `fcntl(F_GETFD)` liveness check, `Ok(false)`.
    #[test]
    fn jobserver_parse_auth_rejects_dead_descriptors() {
        let ctx = crate::execctx::ExecContext::default();
        let result = unsafe { jobserver_parse_auth(&ctx, c"12345,12346") };
        assert_eq!(result, Ok(false));
    }

    /// A `fifo:<path>` value naming a path that can't be opened hits the
    /// "cannot open jobserver" `error()`-then-`Ok(false)` path (not fatal —
    /// only fcntl-after-open failures reach `pfatal_with_name_err`).
    #[test]
    fn jobserver_parse_auth_reports_unopenable_fifo() {
        let _fds = fd_guard();
        let ctx = crate::execctx::ExecContext::default();
        let result =
            unsafe { jobserver_parse_auth(&ctx, c"fifo:/nonexistent-dir-for-jobserver-test/fifo") };
        assert_eq!(result, Ok(false));
        assert_eq!(ctx.job_fds.0.get()[0], -1);
    }

    /// A live `<rfd>,<wfd>` pair (a real pipe) is adopted successfully:
    /// `Ok(true)`, `job_fds` set to the pair, and the read side left
    /// non-blocking (exercises the success path through `set_blocking`/
    /// `fd_noinherit`).
    #[test]
    fn jobserver_parse_auth_adopts_a_live_pipe() {
        let _fds = fd_guard();
        let ctx = crate::execctx::ExecContext::default();
        let mut fds = [-1i32; 2];
        assert_eq!(unsafe { pipe(fds.as_mut_ptr()) }, 0);

        let auth = std::ffi::CString::new(format!("{},{}", fds[0], fds[1])).unwrap();
        let result = unsafe { jobserver_parse_auth(&ctx, &auth) };

        assert_eq!(result, Ok(true));
        assert_eq!(ctx.job_fds.0.get(), fds);
        assert!(js_type_get(&ctx) == JsType::Pipe);

        unsafe {
            close(fds[0]);
            close(fds[1]);
        }
    }

    /// `parse_pipe_auth` accepts exactly what `sscanf("%d,%d")` converts.
    #[test]
    fn parse_pipe_auth_matches_sscanf() {
        let cases: &[&CStr] = &[
            c"3,4",
            c" 3, 4",
            c"+3,-4",
            c"3 ,4",
            c"3,4junk",
            c"3,",
            c",4",
            c"-,4",
            c"3,x",
            c"",
            c"\t\n7,\x0b8",
            c"99999999999999999999,1",
            c"-99999999999999999999,1",
            c"4294967299,1",
        ];
        for auth in cases {
            let (mut r, mut w) = (0i32, 0i32);
            let n = unsafe { sscanf(auth.as_ptr(), c"%d,%d".as_ptr(), &mut r, &mut w) };
            let expected = (n == 2).then_some((r, w));
            assert_eq!(parse_pipe_auth(auth.to_bytes()), expected, "{auth:?}");
        }
    }

    /// The pre-cleanup `jobserver_parse_auth`, kept verbatim as a
    /// differential oracle for the safe-parsing rewrite.
    unsafe fn jobserver_parse_auth_unsafe_oracle(
        ctx: &crate::execctx::ExecContext,
        auth: *const c_char,
    ) -> Result<c_uint, crate::build_result::BuildError> {
        let mut rfd: i32 = 0;
        let mut wfd: i32 = 0;

        if strncmp(auth, FIFO_PREFIX.as_ptr(), FIFO_PREFIX.to_bytes().len()) == 0 {
            let fifo_path = CStr::from_ptr(auth.add(FIFO_PREFIX.to_bytes().len())).to_owned();
            // The raw pointer the libc calls below take; `fifo_path` owns it.
            let fifo_name = fifo_path.as_ptr();
            ctx.fifo_name.set(Some(fifo_path.clone()));
            let mut fds = ctx.job_fds.0.get();
            loop {
                fds[0] = open(fifo_name, O_RDONLY);
                if !(fds[0] == -1 && *__errno_location() == EINTR) {
                    break;
                }
            }
            ctx.job_fds.0.set(fds);
            if fds[0] < 0 {
                error(
                    ctx,
                    null::<Floc>(),
                    0,
                    c"cannot open jobserver %s: %s".as_ptr(),
                    &[
                        FmtArg::Str(fifo_name),
                        FmtArg::Str(strerror(*__errno_location())),
                    ],
                );
                return Ok(0);
            }
            loop {
                fds[1] = open(fifo_name, O_WRONLY);
                if !(fds[1] == -1 && *__errno_location() == EINTR) {
                    break;
                }
            }
            ctx.job_fds.0.set(fds);
            if fds[1] < 0 {
                error(
                    ctx,
                    null::<Floc>(),
                    0,
                    c"cannot open jobserver %s: %s".as_ptr(),
                    &[
                        FmtArg::Str(fifo_name),
                        FmtArg::Str(strerror(*__errno_location())),
                    ],
                );
                return Ok(0);
            }
            js_type_set(ctx, JsType::Fifo);
        } else if sscanf(auth, c"%d,%d".as_ptr(), &mut rfd, &mut wfd) == 2 {
            // A simple pipe; reject the "invalid" marker and dead descriptors.
            if rfd == -2 || wfd == -2 {
                return Ok(0);
            }
            if fcntl(rfd, F_GETFD) == -1 || fcntl(wfd, F_GETFD) == -1 {
                return Ok(0);
            }
            ctx.job_fds.0.set([rfd, wfd]);
            js_type_set(ctx, JsType::Pipe);
        } else {
            error(
                ctx,
                null::<Floc>(),
                0,
                c"invalid --jobserver-auth string '%s'".as_ptr(),
                &[FmtArg::Str(auth)],
            );
            return Ok(0);
        }

        if make_job_rfd() < 0 {
            if *__errno_location() != EBADF {
                return Err(pfatal_with_name_err(ctx, c"jobserver readfd".as_ptr()));
            }
            jobserver_clear();
            return Ok(0);
        }

        let fds = ctx.job_fds.0.get();
        set_blocking(ctx, fds[0], false)?;
        fd_noinherit(fds[0]);
        fd_noinherit(fds[1]);
        Ok(1)
    }

    /// Drive the safe `jobserver_parse_auth` and the preserved oracle over
    /// the same inputs on fresh contexts and require identical outcomes:
    /// result, jobserver type, recorded fifo name, and adopted pipe fds.
    #[test]
    fn jobserver_parse_auth_matches_unsafe_oracle() {
        let _fds = fd_guard();
        let mut pipe_fds = [-1i32; 2];
        assert_eq!(unsafe { pipe(pipe_fds.as_mut_ptr()) }, 0);
        let fifo = std::env::temp_dir().join(format!("makers_parse_auth_{}", std::process::id()));
        let _ = std::fs::remove_file(&fifo);
        let fifo_c = std::ffi::CString::new(fifo.to_str().unwrap()).unwrap();
        assert_eq!(unsafe { mkfifo(fifo_c.as_ptr(), 0o600) }, 0);
        // Hold both ends so the blocking `O_RDONLY`/`O_WRONLY` opens return,
        // as they do when a parent make holds the jobserver fifo open.
        let holder = unsafe { open(fifo_c.as_ptr(), O_RDWR) };
        assert!(holder >= 0);

        let cases = [
            "not-an-auth-string".to_owned(),
            "-2,-2".to_owned(),
            "12345,12346".to_owned(),
            "fifo:/nonexistent-dir-for-jobserver-test/fifo".to_owned(),
            "fifo:".to_owned(),
            "fif".to_owned(),
            format!("{},{}", pipe_fds[0], pipe_fds[1]),
            format!(" {}, {}trailing", pipe_fds[0], pipe_fds[1]),
            format!("{} ,{}", pipe_fds[0], pipe_fds[1]),
            format!("fifo:{}", fifo.display()),
        ];
        for case in &cases {
            let auth = std::ffi::CString::new(case.as_str()).unwrap();
            let new_ctx = crate::execctx::ExecContext::default();
            let old_ctx = crate::execctx::ExecContext::default();
            let new = unsafe { jobserver_parse_auth(&new_ctx, &auth) };
            let old = unsafe { jobserver_parse_auth_unsafe_oracle(&old_ctx, auth.as_ptr()) };
            assert_eq!(new, old.map(|r| r != 0), "{case}");
            assert!(js_type_get(&new_ctx) == js_type_get(&old_ctx), "{case}");
            assert_eq!(new_ctx.fifo_name.get(), old_ctx.fifo_name.get(), "{case}");
            if js_type_get(&new_ctx) == JsType::Fifo {
                for ctx in [&new_ctx, &old_ctx] {
                    for fd in ctx.job_fds.0.get() {
                        unsafe { close(fd) };
                    }
                }
            } else {
                assert_eq!(new_ctx.job_fds.0.get(), old_ctx.job_fds.0.get(), "{case}");
            }
        }

        let _ = std::fs::remove_file(&fifo);
        unsafe {
            close(holder);
            close(pipe_fds[0]);
            close(pipe_fds[1]);
        }
    }

    /// `osync_parse_mutex` rejects a value without the `fnm:` prefix without
    /// touching any state, returning `Ok(false)` (a malformed value, not a
    /// fatal condition).
    #[test]
    fn osync_parse_mutex_rejects_missing_prefix() {
        let ctx = crate::execctx::ExecContext::default();
        let result = osync_parse_mutex(&ctx, c"not-a-mutex-string");
        assert_eq!(result, Ok(false));
        assert!(ctx.osync_tmpfile.get().is_none());
    }

    /// The pre-cleanup `osync_parse_mutex`, kept verbatim as a differential
    /// oracle for the safe rewrite.
    unsafe fn osync_parse_mutex_unsafe_oracle(
        ctx: &crate::execctx::ExecContext,
        mutex: *const c_char,
    ) -> Result<c_uint, crate::build_result::BuildError> {
        if strncmp(mutex, MUTEX_PREFIX.as_ptr(), MUTEX_PREFIX.to_bytes().len()) != 0 {
            error(
                ctx,
                null::<Floc>(),
                0,
                c"invalid --sync-mutex string '%s'".as_ptr(),
                &[FmtArg::Str(mutex)],
            );
            return Ok(0);
        }

        let osync_path = CStr::from_ptr(mutex.add(MUTEX_PREFIX.to_bytes().len())).to_owned();
        let osync_tmpfile = osync_path.as_ptr();
        ctx.osync_tmpfile.set(Some(osync_path.clone()));

        loop {
            let h = open(osync_tmpfile, O_WRONLY);
            ctx.osync_handle.0.store(h, Ordering::Relaxed);
            if !(h == -1 && *__errno_location() == EINTR) {
                break;
            }
        }
        if ctx.osync_handle.0.load(Ordering::Relaxed) < 0 {
            return Err(fatal_err(
                ctx,
                null::<Floc>(),
                0,
                c"cannot open output sync mutex %s: %s".as_ptr(),
                &[
                    FmtArg::Str(osync_tmpfile),
                    FmtArg::Str(strerror(*__errno_location())),
                ],
            ));
        }
        fd_noinherit(ctx.osync_handle.0.load(Ordering::Relaxed));
        Ok(1)
    }

    /// The safe `osync_parse_mutex` and the preserved unsafe oracle agree on
    /// the result, the recorded name, whether a handle was opened, and its
    /// close-on-exec flag, across malformed, unopenable and valid inputs.
    #[test]
    fn osync_parse_mutex_matches_unsafe_oracle() {
        let path = std::env::temp_dir().join(format!("makers_osync_oracle_{}", std::process::id()));
        std::fs::write(&path, b"").unwrap();
        let good = std::ffi::CString::new(format!("fnm:{}", path.to_str().unwrap())).unwrap();
        let inputs: [&CStr; 6] = [
            c"",
            c"fnm",
            c"FNM:/tmp/x",
            c"not-a-mutex-string",
            c"fnm:/nonexistent-dir-for-osync-oracle/mutex",
            &good,
        ];
        for input in inputs {
            let new_ctx = crate::execctx::ExecContext::default();
            let old_ctx = crate::execctx::ExecContext::default();
            let new = osync_parse_mutex(&new_ctx, input).map(c_uint::from);
            let old = unsafe { osync_parse_mutex_unsafe_oracle(&old_ctx, input.as_ptr()) };
            assert_eq!(new, old, "result for {input:?}");
            assert_eq!(new_ctx.osync_tmpfile.get(), old_ctx.osync_tmpfile.get());
            assert_eq!(
                new_ctx.dying.0.load(Ordering::Relaxed),
                old_ctx.dying.0.load(Ordering::Relaxed)
            );
            let new_h = new_ctx.osync_handle.0.load(Ordering::Relaxed);
            let old_h = old_ctx.osync_handle.0.load(Ordering::Relaxed);
            assert_eq!(new_h >= 0, old_h >= 0, "handle for {input:?}");
            for h in [new_h, old_h].into_iter().filter(|&h| h >= 0) {
                let flags = unsafe { fcntl(h, F_GETFD) };
                assert_eq!(
                    flags & FD_CLOEXEC,
                    FD_CLOEXEC,
                    "close-on-exec for {input:?}"
                );
                unsafe { close(h) };
            }
        }
        std::fs::remove_file(&path).unwrap();
    }

    /// A well-formed `fnm:<path>` value whose path can't be opened (parent
    /// directory doesn't exist) hits the `fatal_err` path (#432 Phase B):
    /// `osync_parse_mutex` returns `Err(BuildError::Failure)` instead of
    /// exiting, and the context is marked dying by the shared `die_cleanup`
    /// it runs on the way out.
    #[test]
    fn osync_parse_mutex_fatals_on_unopenable_path() {
        let ctx = crate::execctx::ExecContext::default();
        let mutex = c"fnm:/nonexistent-dir-for-osync-test/mutex";

        let result = osync_parse_mutex(&ctx, mutex);

        assert_eq!(result, Err(crate::build_result::BuildError::Failure));
        assert!(ctx.dying.0.load(Ordering::Relaxed));
    }

    /// `jobserver_setup` with a `style` that is neither `fifo` nor `pipe`
    /// (and null-style is the fifo default, so this only fires once fifo
    /// setup was skipped by naming an unknown style) hits the "unknown
    /// jobserver auth style" `fatal_err` path (#432 Phase B) — the one
    /// `jobserver_setup` failure controllable without forcing a real fd
    /// exhaustion.
    #[test]
    fn jobserver_setup_rejects_unknown_style() {
        let ctx = crate::execctx::ExecContext::default();

        let result = unsafe { jobserver_setup(&ctx, 1, c"bogus-style".as_ptr()) };

        assert_eq!(result, Err(crate::build_result::BuildError::Failure));
        assert!(ctx.dying.0.load(Ordering::Relaxed));
    }

    /// `fifo_path_in` against the `sprintf("%s/GmFIFO%03lld")` it replaced,
    /// across short and long pids (the zero padding) and odd directories.
    #[test]
    #[cfg_attr(
        miri,
        ignore = "the oracle calls snprintf, a foreign function Miri cannot run",
    )]
    fn fifo_path_matches_the_sprintf_oracle() {
        for tmpdir in [c"/tmp", c"/var/tmp/", c"/a b/c"] {
            for pid in [0, 1, 7, 42, 999, 1000, 123_456, 4_194_304, i64::MAX] {
                let mut buf = [0 as c_char; 128];
                // SAFETY: `buf` is large enough for the longest case, and
                // `snprintf` NUL-terminates within it.
                let written = unsafe {
                    libc::snprintf(
                        buf.as_mut_ptr(),
                        buf.len(),
                        c"%s/GmFIFO%03lld".as_ptr(),
                        tmpdir.as_ptr(),
                        pid as c_longlong,
                    )
                };
                assert!(written > 0 && (written as usize) < buf.len());
                // SAFETY: `snprintf` left a NUL-terminated string in `buf`.
                let want = unsafe { CStr::from_ptr(buf.as_ptr()) };
                let got = fifo_path_in(tmpdir.to_owned(), pid);
                assert_eq!(got.as_c_str(), want, "tmpdir {tmpdir:?}, pid {pid}");
            }
        }
    }

    /// `jobserver_clear`: on the ordinary path the job root unlinks the fifo
    /// and everyone forgets its name; on the fatal-signal path it unlinks but
    /// leaves the name alone (the process is about to die, and the handler
    /// must not free or clear anything).
    #[test]
    fn jobserver_clear_unlinks_and_forgets_the_fifo_name() {
        let ctx = crate::entry::install_default_exec_context_for_test();
        let make = |tag: &str| {
            let path = std::env::temp_dir()
                .join(format!("makers_fifo_clear_{}_{tag}", std::process::id()));
            std::fs::write(&path, b"").unwrap();
            let name = std::ffi::CString::new(path.to_str().unwrap()).unwrap();
            (path, name)
        };

        // Not the job root (an inherited jobserver): the file is not ours to
        // remove, but the name is still dropped.
        let (path, name) = make("child");
        ctx.job_root.0.store(false, Ordering::Relaxed);
        ctx.fifo_name.set(Some(name));
        jobserver_clear();
        assert!(path.exists(), "a non-root must not unlink the fifo");
        assert!(ctx.fifo_name.get().is_none());
        std::fs::remove_file(&path).unwrap();

        // The job root, ordinary path: unlinked, and the name forgotten.
        let (path, name) = make("root");
        ctx.job_root.0.store(true, Ordering::Relaxed);
        ctx.fifo_name.set(Some(name));
        jobserver_clear();
        assert!(!path.exists(), "the job root unlinks its fifo");
        assert!(ctx.fifo_name.get().is_none());

        // The job root, fatal-signal path: unlinked, name left in place.
        let (path, name) = make("signal");
        ctx.fifo_name.set(Some(name.clone()));
        ctx.handling_fatal_signal.0.store(true, Ordering::Relaxed);
        jobserver_clear();
        ctx.handling_fatal_signal.0.store(false, Ordering::Relaxed);
        assert!(!path.exists(), "the signal path still unlinks the fifo");
        assert_eq!(ctx.fifo_name.get().as_deref(), Some(name.as_c_str()));
        ctx.fifo_name.set(None);
    }

    /// The c2rust `jobserver_clear`, kept verbatim as a differential oracle
    /// for the safe version.
    unsafe fn jobserver_clear_unsafe_oracle() {
        crate::entry::try_with_exec_context(|ctx| {
            let fds = ctx.job_fds.0.get();
            if fds[0] >= 0 {
                close(fds[0]);
            }
            if fds[1] >= 0 {
                close(fds[1]);
            }
            ctx.job_fds.0.set([-1, -1]);

            if handling_fatal_signal(ctx) {
                if ctx.job_root.0.load(Ordering::Relaxed) {
                    let _ = ctx
                        .fifo_name
                        .try_with(|name| crate::misc::unlink_c(name.as_ptr()));
                }
            } else if let Some(name) = ctx.fifo_name.take() {
                if ctx.job_root.0.load(Ordering::Relaxed) {
                    let _ = crate::misc::unlink_c(name.as_ptr());
                }
            }

            let rfd = job_rfd(ctx);
            if rfd >= 0 {
                close(rfd);
            }
            ctx.job_rfd.0.store(-1, Ordering::Relaxed);

            js_type_set(ctx, JsType::None);
        });
    }

    /// Drive the safe `jobserver_clear` and its preserved oracle through
    /// every (job root, fatal signal) combination with live pipe fds, a
    /// dup'd read fd, and a fifo file, and assert identical end states.
    #[test]
    fn jobserver_clear_matches_unsafe_oracle() {
        let _fds = fd_guard();
        let ctx = crate::entry::install_default_exec_context_for_test();
        let is_open = |fd: i32| unsafe { fcntl(fd, libc::F_GETFD) } != -1;
        let run = |use_oracle: bool, root: bool, signal: bool| {
            let path = std::env::temp_dir().join(format!(
                "makers_fifo_oracle_{}_{use_oracle}_{root}_{signal}",
                std::process::id()
            ));
            std::fs::write(&path, b"").unwrap();
            let name = std::ffi::CString::new(path.to_str().unwrap()).unwrap();
            let mut fds = [-1; 2];
            assert_eq!(unsafe { pipe(fds.as_mut_ptr()) }, 0);
            let dup_rfd = unsafe { libc::dup(fds[0]) };
            assert!(dup_rfd >= 0);
            ctx.job_fds.0.set(fds);
            ctx.job_rfd.0.store(dup_rfd, Ordering::Relaxed);
            js_type_set(ctx, JsType::Pipe);
            ctx.job_root.0.store(root, Ordering::Relaxed);
            ctx.fifo_name.set(Some(name));
            ctx.handling_fatal_signal.0.store(signal, Ordering::Relaxed);
            if use_oracle {
                unsafe { jobserver_clear_unsafe_oracle() };
            } else {
                jobserver_clear();
            }
            ctx.handling_fatal_signal.0.store(false, Ordering::Relaxed);
            let state = (
                path.exists(),
                ctx.fifo_name.take(),
                ctx.job_fds.0.get(),
                job_rfd(ctx),
                js_type_get(ctx) == JsType::None,
                [fds[0], fds[1], dup_rfd].map(is_open),
            );
            let _ = std::fs::remove_file(&path);
            // Normalize the per-run path so the two runs compare equal.
            (
                state.0,
                state.1.is_some(),
                state.2,
                state.3,
                state.4,
                state.5,
            )
        };
        for root in [false, true] {
            for signal in [false, true] {
                assert_eq!(
                    run(false, root, signal),
                    run(true, root, signal),
                    "root {root}, signal {signal}"
                );
            }
        }
    }

    /// `osync_clear`: only the process that created the lock file
    /// (`sync_root`) unlinks it and forgets its name; one that merely adopted an
    /// inherited mutex keeps its name; and on the fatal-signal path the creator
    /// unlinks but leaves the name alone.
    #[test]
    fn osync_clear_unlinks_only_for_the_creator() {
        let ctx = crate::entry::install_default_exec_context_for_test();
        let make = |tag: &str| {
            let path = std::env::temp_dir()
                .join(format!("makers_osync_clear_{}_{tag}", std::process::id()));
            std::fs::write(&path, b"").unwrap();
            let name = std::ffi::CString::new(path.to_str().unwrap()).unwrap();
            (path, name)
        };

        // An adopter: the file is not ours to remove, and the name is kept.
        let (path, name) = make("adopter");
        ctx.sync_root.0.store(false, Ordering::Relaxed);
        ctx.osync_tmpfile.set(Some(name.clone()));
        unsafe { osync_clear() };
        assert!(path.exists(), "an adopter must not unlink the lock file");
        assert_eq!(ctx.osync_tmpfile.get().as_deref(), Some(name.as_c_str()));
        std::fs::remove_file(&path).unwrap();

        // The creator, ordinary path: unlinked, and the name forgotten.
        let (path, name) = make("creator");
        ctx.sync_root.0.store(true, Ordering::Relaxed);
        ctx.osync_tmpfile.set(Some(name));
        unsafe { osync_clear() };
        assert!(!path.exists(), "the creator unlinks the lock file");
        assert!(ctx.osync_tmpfile.get().is_none());

        // The creator, fatal-signal path: unlinked, name left in place.
        let (path, name) = make("signal");
        ctx.osync_tmpfile.set(Some(name.clone()));
        ctx.handling_fatal_signal.0.store(true, Ordering::Relaxed);
        unsafe { osync_clear() };
        ctx.handling_fatal_signal.0.store(false, Ordering::Relaxed);
        assert!(
            !path.exists(),
            "the signal path still unlinks the lock file"
        );
        assert_eq!(ctx.osync_tmpfile.get().as_deref(), Some(name.as_c_str()));
        ctx.osync_tmpfile.set(None);
        ctx.sync_root.0.store(false, Ordering::Relaxed);
    }

    /// The creator's whole lifecycle: `osync_setup` copies the `xmalloc`'d name
    /// `open_named_tmpfd` returns into an owned one (and frees the original),
    /// `osync_get_mutex` reports it as `fnm:<path>`, and `osync_clear` removes
    /// the file and forgets it.
    #[test]
    fn osync_setup_records_an_owned_name_that_get_mutex_and_clear_use() {
        use std::os::unix::ffi::OsStrExt;
        let ctx = crate::entry::install_default_exec_context_for_test();

        unsafe { osync_setup(ctx) };
        let name = ctx
            .osync_tmpfile
            .get()
            .expect("setup records the lock file's name");
        let path = std::path::Path::new(std::ffi::OsStr::from_bytes(name.to_bytes()));
        assert!(path.exists(), "setup creates the lock file");
        assert_ne!(osync_enabled(ctx), 0);

        // The oracle returns an `xmalloc`'d NUL-terminated string, read once
        // and freed.
        let oracle = unsafe {
            let mutex = osync_get_mutex_unsafe_oracle(ctx);
            let bytes = CStr::from_ptr(mutex).to_string_lossy().into_owned();
            free(mutex.cast());
            bytes
        };
        let reported = osync_get_mutex(ctx).expect("output sync is enabled");
        assert_eq!(reported, oracle);
        assert_eq!(
            reported.as_bytes(),
            [b"fnm:".as_slice(), name.to_bytes()].concat()
        );

        unsafe { osync_clear() };
        assert!(!path.exists(), "clear removes the lock file");
        assert!(ctx.osync_tmpfile.get().is_none());
        assert_eq!(osync_enabled(ctx), 0, "clear closes the handle");
        ctx.sync_root.0.store(false, Ordering::Relaxed);
    }

    /// `osync_parse_mutex` adopts an inherited `fnm:<path>`: the path is
    /// recorded as an owned name (replacing any earlier one) and the file is
    /// opened.
    #[test]
    fn osync_parse_mutex_adopts_an_inherited_path() {
        let ctx = crate::execctx::ExecContext::default();
        let path = std::env::temp_dir().join(format!("makers_osync_parse_{}", std::process::id()));
        std::fs::write(&path, b"").unwrap();
        ctx.osync_tmpfile
            .set(Some(c"/some/earlier/path".to_owned()));

        let mutex = std::ffi::CString::new(format!("fnm:{}", path.to_str().unwrap())).unwrap();
        let result = osync_parse_mutex(&ctx, &mutex);

        assert_eq!(result, Ok(true));
        assert_eq!(
            ctx.osync_tmpfile.get().as_deref().map(CStr::to_bytes),
            Some(path.to_str().unwrap().as_bytes()),
        );
        let handle = ctx.osync_handle.0.load(Ordering::Relaxed);
        assert!(handle >= 0, "the inherited lock file was opened");
        unsafe { close(handle) };
        std::fs::remove_file(&path).unwrap();
    }
}
