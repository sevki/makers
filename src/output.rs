//! Output handling: the `message`/`error`/`fatal` printers and the
//! output-sync machinery that captures recipe output into temp files and
//! dumps it atomically.
//!
//! Port of `output.c`. The variadic printers keep their C ABI because they
//! are called with printf-style argument lists from all over the crate; the
//! [`msg`] submodule provides native-Rust counterparts.

use {
    ::core::{ffi::c_uint, ptr::null},
    std::sync::atomic::Ordering,
};

use libc::{__errno_location, close, strerror};

use crate::{
    execctx::ExecContext,
    ffi_types::{size_t, uintmax_t},
    floc::Floc,
    misc::open_anon_tmpfd,
    posixos::{
        check_io_state, fd_noinherit, fd_reset_append, fd_set_append, osync_acquire, osync_clear,
        osync_release,
    },
};

/// Per-target output state: temp-file descriptors for stdout/stderr while
/// output sync is active.
#[derive(Copy, Clone)]
#[repr(C)]
pub struct output {
    pub out: i32,
    pub err: i32,
    pub(crate) syncout: ::core::ffi::c_uint,
}

impl output {
    pub fn syncout(&self) -> ::core::ffi::c_uint {
        self.syncout
    }

    pub fn set_syncout(&mut self, val: ::core::ffi::c_uint) {
        self.syncout = val;
    }
}

/// Bytes needed to print an integer of type `uintmax_t`: digits (53/22
/// approximates bits-to-decimal-digits), sign, and NUL (from makeint.h).
pub const INTSTR_LENGTH: usize = 53 * ::core::mem::size_of::<uintmax_t>() / 22 + 3;

pub const OUTPUT_SYNC_NONE: i32 = 0;
pub const OUTPUT_SYNC_RECURSE: i32 = 3;
pub const MAKE_FAILURE: i32 = 2;

/// `check_io_state` bits (see os.h).
const IO_COMBINED_OUTERR: c_uint = 0x0002;
const IO_STDOUT_OK: c_uint = 0x0008;
const IO_STDERR_OK: c_uint = 0x0010;

/// The active output-sync target (the former `static mut output_context`),
/// now owned per-run on `ExecContext`. Reads resolve the *live* context
/// through the `CTX_PTR` borrow channel rather than the `&ExecContext` a
/// printer was handed: the printers are reachable with a throwaway context
/// (plugin ABI, the fatal-signal handler's prefix-free path) and must still
/// route through the real run's sync state, exactly as the process global
/// did. Null (straight-to-stdio) when no context is installed — startup
/// before `main_0` and bare unit tests, where the former global was null
/// too.
pub fn output_context() -> *mut output {
    crate::entry::try_with_exec_context(|c| c.output_context.0.get())
        .unwrap_or(::core::ptr::null_mut())
}

/// Set the active output-sync target on the live run (see
/// [`output_context`]). A no-op when no context is installed, mirroring the
/// null-global steady state outside `main_0`'s extent.
pub fn set_output_context(value: *mut output) {
    let _ = crate::entry::try_with_exec_context(|c| c.output_context.0.set(value));
}
/// Whether the working-directory "Entering directory" trace has been emitted.
///
/// This is a one-shot latch — set once make logs the trace, so the matching
/// "Leaving directory" is emitted and `MAKE_RESTARTS` is prefixed with `-`. It
/// lives on the owned per-run `Options` (the former `STDIO_TRACED` global
/// atomic), reached through the `with_options`/`OPTIONS_PTR` channel: the
/// `output_start` writer runs on the shared output path, reachable from the
/// `gmk_eval` throwaway-context path, so both ends resolve to `main_0`'s real
/// run state rather than a throwaway `ExecContext`.
pub fn stdio_traced(ctx: &ExecContext) -> bool {
    crate::entry::with_options(ctx, |o| o.stdio_traced.get())
}

/// Record whether the working-directory enter trace has been emitted.
pub fn set_stdio_traced(ctx: &ExecContext, value: bool) {
    crate::entry::with_options(ctx, |o| o.stdio_traced.set(value));
}
pub const OUTPUT_NONE: i32 = -1;
/// errno of the first failed write to Rust stdout, 0 if none — the
/// process-global sticky error libc kept in `ferror(stdout)`, read by the
/// `close_stdout` atexit handler (which is why this isn't on `ExecContext`).
static STDOUT_ERRNO: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);

/// Record a failed stdout write (keeps the first errno, like `ferror`'s
/// sticky flag).
pub fn record_stdout_error(e: &std::io::Error) {
    let _ = STDOUT_ERRNO.compare_exchange(
        0,
        e.raw_os_error().unwrap_or(libc::EIO),
        Ordering::Relaxed,
        Ordering::Relaxed,
    );
}

/// errno of the first failed stdout write, 0 if stdout never failed.
pub fn stdout_error() -> i32 {
    STDOUT_ERRNO.load(Ordering::Relaxed)
}

/// Emit a debug/trace line through `ctx`'s stdout sink and flush — the C
/// `printf` + `fflush(stdout)` pattern of the `-d` traces. Callers format the
/// bytes themselves. This is the entry point a host running several sessions
/// in one process wants: give each session's `ExecContext` its own `Out`
/// (an in-memory buffer, a per-connection socket, ...) and its trace/recipe
/// output never touches another session's. Only `Out` needs a bound here —
/// this function never touches `ctx.stderr` — but `Err` still has to appear
/// in the signature since it's part of `ExecContext`'s type.
pub fn trace_out_ctx<Out: std::io::Write, Err: std::io::Write>(
    ctx: &ExecContext<Out, Err>,
    bytes: &[u8],
) {
    let mut o = ctx.stdout_lock();
    // `StdoutSink::write`/`flush` already feed `record_stdout_error` for the
    // default sink; a non-default `Out` reports its own failures how it
    // sees fit; there is no process-wide stdout to be sticky about there.
    let _ = o.write_all(bytes).and_then(|()| o.flush());
}

/// Ctx-less compatibility wrapper for the callers not yet converted to carry
/// an `&ExecContext` (hash.rs, misc.rs's `spin`, ...). Reaches the live
/// `main_0` context through the same borrow channel `output_context`/
/// `stdio_traced` use, so it lands on the *installed* session's sink rather
/// than always meaning "the process's real stdout"; falls back to a bare
/// default sink only when no context is installed at all (startup, bare unit
/// tests).
pub fn trace_out(bytes: &[u8]) {
    if crate::entry::try_with_exec_context(|ctx| trace_out_ctx(ctx, bytes)).is_some() {
        return;
    }
    use std::io::Write;
    let mut o = std::io::stdout();
    if let Err(e) = o.write_all(bytes).and_then(|()| o.flush()) {
        record_stdout_error(&e);
    }
}

/// Concatenate byte pieces into one line and emit it via [`trace_out`] —
/// the multi-argument `printf` debug-trace shape.
pub fn trace_parts(parts: &[&[u8]]) {
    let mut msg = Vec::with_capacity(parts.iter().map(|p| p.len()).sum());
    for p in parts {
        msg.extend_from_slice(p);
    }
    trace_out(&msg);
}
/// Write `msg` to the current stdout or stderr: the output-sync temp file
/// when `out` has sync active and a descriptor for that stream, otherwise
/// `ctx`'s stdout/stderr sink.
fn _outputs(ctx: &ExecContext, out: Option<&mut output>, is_err: bool, msg: &::core::ffi::CStr) {
    use std::io::{Seek, SeekFrom, Write};
    let bytes = msg.to_bytes();
    let sync_fd = out
        .filter(|o| o.syncout() != 0)
        .map(|o| if is_err { o.err } else { o.out })
        .filter(|&fd| fd != OUTPUT_NONE);
    if let Some(fd) = sync_fd {
        // SAFETY: `fd` is an open descriptor the output-sync machinery owns
        // for the run's duration; `ManuallyDrop` borrows it without taking
        // ownership, so it is not closed here.
        let mut f = ::core::mem::ManuallyDrop::new(unsafe {
            <std::fs::File as std::os::fd::FromRawFd>::from_raw_fd(fd)
        });
        // The C `EINTRLOOP(lseek(fd, 0, SEEK_END))` then `writebuf`: retry
        // the seek only on EINTR, and ignore both results like the C did
        // (`write_all` already retries EINTR and short writes).
        while matches!(f.seek(SeekFrom::End(0)), Err(e) if e.kind() == std::io::ErrorKind::Interrupted)
        {}
        let _ = f.write_all(bytes);
        return;
    }
    // Every non-synced make message lands here: write it through ctx's
    // stdout/stderr sink and flush, exactly the fputs+fflush the C did.
    // Reading the sink off `ctx` (rather than a fresh `std::io::stdout()`
    // handle) is what lets a buffer-backed session's messages land in its
    // own sink instead of the process's real stdout.
    if is_err {
        let mut f = ctx.stderr_lock();
        let _ = f.write_all(bytes);
        let _ = f.flush();
    } else {
        let mut f = ctx.stdout_lock();
        if let Err(e) = f.write_all(bytes).and_then(|()| f.flush()) {
            record_stdout_error(&e);
        }
    }
}
/// Print an entering/leaving-directory line (returns 1).
pub fn log_working_directory(ctx: &ExecContext, entering: i32) -> i32 {
    let line = working_directory_line(ctx, entering != 0);
    // `line` was built with exactly one trailing NUL and no interior one (the
    // format strings never embed one), so this always succeeds.
    let line = ::core::ffi::CStr::from_bytes_with_nul(&line).expect("no interior NUL");
    _outputs(ctx, None, false, line);
    1
}

/// The text [`log_working_directory`] prints, NUL-terminated, split out so
/// the format ladder can be checked without capturing process stdout.
fn working_directory_line(ctx: &ExecContext, entering: bool) -> Vec<u8> {
    // Built in an owned buffer per call (the former grow-only `static mut
    // buf`/`len` pair); `_outputs` copies the bytes before returning.
    let mut line: Vec<u8> = Vec::new();
    if crate::entry::opt_print_data_base(ctx) {
        line.extend_from_slice(b"# ");
    }
    // `program` is unset only on context-less paths handed a throwaway
    // `ExecContext` (plugin ABI); the C original could not get here with a
    // null `program` global. Fall back to the plain name like
    // `msg::program_name`.
    match ctx.program_cstring() {
        Some(program) => line.extend_from_slice(program.to_bytes()),
        None => line.extend_from_slice(b"make"),
    }
    let makelevel = ctx.makelevel();
    if makelevel != 0 {
        line.extend_from_slice(format!("[{makelevel}]").as_bytes());
    }
    let verb: &[u8] = if entering {
        b": Entering "
    } else {
        b": Leaving "
    };
    line.extend_from_slice(verb);
    match ctx.starting_directory_bytes() {
        Some(dir) => {
            line.extend_from_slice(b"directory '");
            line.extend_from_slice(&dir);
            line.extend_from_slice(b"'\n");
        }
        None => line.extend_from_slice(b"an unknown directory\n"),
    }
    line.push(0);
    line
}
/// `perror`'s exact output — `<what>: <strerror(errno)>\n` — for the pump's
/// error paths, sourcing errno from the `io::Error`. Generic over the
/// destination (rather than reaching into `ExecContext` itself) so a caller
/// whose pump destination *is* the stderr sink can reuse that same already
/// -borrowed handle instead of taking a second, conflicting `RefCell`
/// borrow of it.
pub(crate) fn pump_perror<W: std::io::Write>(w: &mut W, what: &str, err: &std::io::Error) {
    // SAFETY: `strerror` returns a static NUL-terminated message for any
    // errno value.
    let es = unsafe { ::core::ffi::CStr::from_ptr(strerror(err.raw_os_error().unwrap_or(0))) };
    let _ = w.write_all(what.as_bytes());
    let _ = w.write_all(b": ");
    let _ = w.write_all(es.to_bytes());
    let _ = w.write_all(b"\n");
}
/// The pump's copy loop over any seekable reader and writer: rewind, then
/// copy 8 KiB chunks until EOF, retrying `Interrupted` reads and stopping
/// (after a perror-style line, via the caller-supplied `report_err`) on any
/// other read or write error — exactly the C `lseek`/`read`/`fwrite` loop's
/// behavior and error text. `report_err` (rather than a `pump_perror` call
/// baked in here) lets each caller decide where the diagnostic goes without
/// `pump_copy` itself needing to know about `ExecContext` or risk a second
/// borrow of a sink already held as `dst`.
fn pump_copy<R, W>(
    src: &mut R,
    dst: &mut W,
    dst_is_stdout: bool,
    mut report_err: impl FnMut(&mut W, &str, &std::io::Error),
) where
    R: std::io::Read + std::io::Seek,
    W: std::io::Write,
{
    if let Err(e) = src.seek(std::io::SeekFrom::Start(0)) {
        report_err(dst, "lseek()", &e);
    }
    let mut buffer = [0u8; 8192];
    loop {
        let len = loop {
            match src.read(&mut buffer) {
                Ok(n) => break n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => {
                    report_err(dst, "read()", &e);
                    break 0;
                }
            }
        };
        if len == 0 {
            break;
        }
        // Keep the C error text: the write is what fwrite() did. A failed
        // stdout write also set `ferror(stdout)` in C; keep that visible to
        // the `close_stdout` exit check via the sticky errno.
        if let Err(e) = dst.write_all(&buffer[..len]).and_then(|()| dst.flush()) {
            report_err(dst, "fwrite()", &e);
            if dst_is_stdout {
                record_stdout_error(&e);
            }
            break;
        }
    }
}
/// Copy everything from fd `from` to stdout or stderr, from the beginning.
///
/// # Safety
/// `from` must be an open, seekable fd this function may read (ownership is
/// borrowed, not taken).
pub unsafe fn pump_from_tmp(ctx: &ExecContext, from: i32, to_stderr: bool) {
    use std::os::fd::FromRawFd;
    // No libc printers remain, so there is no libc stream buffer to flush
    // ahead of the pump; `pump_copy` writes through the same Rust stream the
    // rest of make uses, which keeps ordering inherent (as the C fwrite's
    // shared FILE buffer once did).
    // Borrow the fd as a File without taking ownership.
    let mut src = ::core::mem::ManuallyDrop::new(std::fs::File::from_raw_fd(from));
    if to_stderr {
        // `dst` already *is* the locked stderr sink; report through it
        // directly rather than locking `ctx.stderr` a second time (which
        // would deadlock).
        pump_copy(&mut *src, &mut *ctx.stderr_lock(), false, pump_perror);
    } else {
        // `dst` is the stdout sink here, so the stderr diagnostic locks
        // the separate `ctx.stderr` mutex freely.
        pump_copy(&mut *src, &mut *ctx.stdout_lock(), true, |_dst, what, e| {
            pump_perror(&mut *ctx.stderr_lock(), what, e)
        });
    }
}
/// Create an anonymous temp fd in append mode for output sync.
///
/// # Safety
/// Always safe; unsafe for C-API compatibility.
pub unsafe fn output_tmpfd(ctx: &ExecContext) -> i32 {
    let fd: i32 = open_anon_tmpfd(ctx);
    fd_set_append(fd);
    fd
}
/// Set up the output-sync temp files for `out`, disabling output sync
/// (with a message) on failure.
///
/// # Safety
/// `out` must point to a valid `output`; must run single-threaded.
pub unsafe fn setup_tmpfile(ctx: &ExecContext, out: *mut output) {
    // Guards against re-entrant tmpfile setup (the C code's recursion check).
    if ctx.output_in_setup.0.load(Ordering::Relaxed) {
        return;
    }
    ctx.output_in_setup.0.store(true, Ordering::Relaxed);
    let io_state = check_io_state(ctx);
    // A fresh close-on-exec temp fd, or `None` when it could not be opened
    // (`open_anon_tmpfd` has already reported why).
    let open_tmpfd = || {
        let fd = output_tmpfd(ctx);
        (fd >= 0).then(|| {
            fd_noinherit(fd);
            fd
        })
    };
    // The block falls through to the error handler below on any failure;
    // reaching its end is the success path (the C code used `goto`).
    'setup: {
        if io_state & (IO_STDOUT_OK | IO_STDERR_OK) == 0 {
            perror_with_name(
                ctx,
                c"output-sync suppressed: ".as_ptr(),
                c"stderr".as_ptr(),
            );
            break 'setup;
        }
        // `out.out` as it stands once stdout is set up; `out` is written
        // field by field (not borrowed) because diagnostics printed while
        // opening a temp file re-enter `_outputs` through `output_context`.
        let out_fd = if io_state & IO_STDOUT_OK != 0 {
            let Some(fd) = open_tmpfd() else {
                break 'setup;
            };
            (*out).out = fd;
            fd
        } else {
            (*out).out
        };
        if io_state & IO_STDERR_OK != 0 {
            let err_fd = if out_fd != OUTPUT_NONE && io_state & IO_COMBINED_OUTERR != 0 {
                out_fd
            } else {
                let Some(fd) = open_tmpfd() else {
                    break 'setup;
                };
                fd
            };
            (*out).err = err_fd;
        }
        ctx.output_in_setup.0.store(false, Ordering::Relaxed);
        return;
    }
    msg::error(
        ctx,
        None,
        "cannot open output-sync lock file: suppressing output-sync",
    );
    output_close(ctx, out);
    crate::entry::with_options(ctx, |o| o.output_sync.set(OUTPUT_SYNC_NONE));
    osync_clear();
    ctx.output_in_setup.0.store(false, Ordering::Relaxed);
}
/// Dump any captured output under the output-sync lock and truncate the
/// temp files for reuse.
///
/// # Safety
/// `out` must point to a valid `output`; must run single-threaded.
pub unsafe fn output_dump(ctx: &ExecContext, out: *mut output) {
    use {
        ::core::mem::ManuallyDrop,
        std::{
            fs::File,
            io::{Seek, SeekFrom},
            os::fd::FromRawFd,
        },
    };
    // Snapshot the descriptors once: nothing below reassigns them, and the
    // diagnostics printed here re-enter `_outputs` through `output_context`
    // (which may borrow this very `output`), so `*out` is not held borrowed.
    let output {
        out: out_fd,
        err: err_fd,
        ..
    } = *out;
    // The temp file behind `fd`, borrowed as a `File` without taking
    // ownership (`ManuallyDrop` keeps it from being closed here).
    let tmp_file = |fd: i32| (fd != OUTPUT_NONE).then(|| ManuallyDrop::new(File::from_raw_fd(fd)));
    let mut out_file = tmp_file(out_fd);
    // A stderr that shares stdout's descriptor is dumped and truncated with
    // stdout, so it has no file of its own here.
    let mut err_file = if err_fd == out_fd {
        None
    } else {
        tmp_file(err_fd)
    };
    // Seeking to the end reports the captured length (an error counts as
    // empty, like the C `lseek(...) > 0` test).
    let not_empty = |f: &mut Option<ManuallyDrop<File>>| {
        f.as_mut()
            .is_some_and(|f| f.seek(SeekFrom::End(0)).is_ok_and(|len| len > 0))
    };
    let out_not_empty = not_empty(&mut out_file);
    let err_not_empty = not_empty(&mut err_file);
    if !out_not_empty && !err_not_empty {
        return;
    }
    if !osync_acquire(ctx) {
        msg::error(
            ctx,
            None,
            "warning: cannot acquire output lock: disabling output sync",
        );
        osync_clear();
    }
    let traced = crate::entry::opt_output_sync(ctx) != OUTPUT_SYNC_RECURSE
        && crate::entry::should_print_dir_mirror(ctx) != 0;
    if traced {
        log_working_directory(ctx, 1);
    }
    if out_not_empty {
        pump_from_tmp(ctx, out_fd, false);
    }
    if err_not_empty {
        pump_from_tmp(ctx, err_fd, true);
    }
    if traced {
        log_working_directory(ctx, 0);
    }
    osync_release(ctx);
    // Rewind and empty the temp files for reuse; `set_len` retries
    // `ftruncate` on EINTR just as the C loop did. Failures are ignored, as
    // in the C original.
    for f in [out_file, err_file].iter_mut().flatten() {
        let _ = f.rewind();
        let _ = f.set_len(0);
    }
}
/// Initialize `out` (or, when null, switch stdout/stderr to append mode).
///
/// # Safety
/// `out` must be null or point to a valid `output`; must run
/// single-threaded.
pub unsafe fn output_init(ctx: &ExecContext, out: *mut output) {
    if let Some(out) = out.as_mut() {
        out.out = OUTPUT_NONE;
        out.err = OUTPUT_NONE;
        out.set_syncout(u32::from(crate::entry::opt_output_sync(ctx) != 0));
        return;
    }
    ctx.stdout_flags
        .0
        .store(fd_set_append(libc::STDOUT_FILENO), Ordering::Relaxed);
    ctx.stderr_flags
        .0
        .store(fd_set_append(libc::STDERR_FILENO), Ordering::Relaxed);
}
/// Dump and close `out`'s temp files (or, when null, restore
/// stdout/stderr).
///
/// # Safety
/// `out` must be null or point to a valid `output`; must run
/// single-threaded.
pub unsafe fn output_close(ctx: &ExecContext, out: *mut output) {
    let Some(out) = out.as_mut() else {
        if stdio_traced(ctx) {
            log_working_directory(ctx, 0);
        }
        fd_reset_append(
            libc::STDOUT_FILENO,
            ctx.stdout_flags.0.load(Ordering::Relaxed),
        );
        fd_reset_append(
            libc::STDERR_FILENO,
            ctx.stderr_flags.0.load(Ordering::Relaxed),
        );
        return;
    };
    output_dump(ctx, out);
    if out.out >= 0 {
        close(out.out);
    }
    if out.err >= 0 && out.err != out.out {
        close(out.err);
    }
    output_init(ctx, out);
}
/// Lazily set up output sync and the enter-directory trace before the
/// first real output.
///
/// # Safety
/// Must run single-threaded: touches output and trace globals.
pub unsafe fn output_start(ctx: &ExecContext) {
    let osync = output_context();
    // The shared borrow ends before `setup_tmpfile`, which writes through
    // `osync` and re-enters the printers that read it.
    let needs_setup = osync
        .as_ref()
        .is_some_and(|o| o.syncout() != 0 && o.out < 0 && o.err < 0);
    if needs_setup {
        setup_tmpfile(ctx, osync);
    }
    if (crate::entry::opt_output_sync(ctx) == OUTPUT_SYNC_NONE
        || crate::entry::opt_output_sync(ctx) == OUTPUT_SYNC_RECURSE)
        && !stdio_traced(ctx)
        && crate::entry::should_print_dir_mirror(ctx) != 0
    {
        set_stdio_traced(ctx, log_working_directory(ctx, 1) != 0);
    }
}
/// Write `msg` to stdout or stderr (or the sync temp file), starting
/// output first.
///
/// # Safety
/// `msg` must be null or a valid NUL-terminated string.
pub unsafe fn outputs(ctx: &ExecContext, is_err: i32, msg: *const ::core::ffi::c_char) {
    if msg.is_null() {
        return;
    }
    let msg = ::core::ffi::CStr::from_ptr(msg);
    if msg.is_empty() {
        return;
    }
    output_start(ctx);
    _outputs(ctx, output_context().as_mut(), is_err != 0, msg);
}
// The former shared, growing printer buffer (`static mut fmtbuf` and its
// `get_buffer` accessor) is gone: each printer builds its line in an owned
// `Vec<u8>` and hands `outputs` a pointer into it — `outputs` copies the
// bytes before returning, so no allocation outlives its call.
/// One argument to the printf-subset formatter that replaced C varargs.
#[derive(Copy, Clone)]
pub enum FmtArg {
    Str(*const ::core::ffi::c_char),
    Int(i64),
    Uint(u64),
    Ptr(*const ::core::ffi::c_void),
}

/// Render printf-style `fmt` with `args` into `out`, byte-for-byte like the
/// C printf subset this codebase uses: %s %d %i %u %x %c %p %% with flags,
/// width and precision (including `*`), and h/l/ll/z length modifiers.
///
/// `FmtArg::Str` carries a raw C string pointer: a null one renders as
/// `(null)`, and a non-null one is turned into its string by `cstr`. The
/// caller owns that conversion (and so the pointer's validity), which keeps
/// the formatter itself free of raw-pointer dereferences.
pub fn format_into<'s>(
    out: &mut Vec<u8>,
    bytes: &[u8],
    args: &[FmtArg],
    cstr: impl Fn(*const ::core::ffi::c_char) -> &'s ::core::ffi::CStr,
) {
    let mut args = args.iter();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'%' {
            out.push(bytes[i]);
            i += 1;
            continue;
        }
        i += 1;
        let mut zero_pad = false;
        let mut left = false;
        while i < bytes.len() {
            match bytes[i] {
                b'0' => zero_pad = true,
                b'-' => left = true,
                _ => break,
            }
            i += 1;
        }
        let mut width = 0usize;
        if i < bytes.len() && bytes[i] == b'*' {
            if let Some(FmtArg::Int(n)) = args.next() {
                width = (*n).max(0) as usize;
            }
            i += 1;
        } else {
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                width = width * 10 + (bytes[i] - b'0') as usize;
                i += 1;
            }
        }
        let mut precision: Option<usize> = None;
        if i < bytes.len() && bytes[i] == b'.' {
            i += 1;
            if i < bytes.len() && bytes[i] == b'*' {
                if let Some(FmtArg::Int(n)) = args.next() {
                    precision = Some((*n).max(0) as usize);
                }
                i += 1;
            } else {
                let mut p = 0usize;
                while i < bytes.len() && bytes[i].is_ascii_digit() {
                    p = p * 10 + (bytes[i] - b'0') as usize;
                    i += 1;
                }
                precision = Some(p);
            }
        }
        while i < bytes.len() && matches!(bytes[i], b'l' | b'h' | b'z') {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let conv = bytes[i];
        i += 1;
        let piece: Vec<u8> = match conv {
            b'%' => vec![b'%'],
            b's' => {
                let p = match args.next() {
                    Some(FmtArg::Str(p)) => *p,
                    _ => ::core::ptr::null(),
                };
                let mut v = if p.is_null() {
                    b"(null)".to_vec()
                } else {
                    cstr(p).to_bytes().to_vec()
                };
                if let Some(prec) = precision {
                    v.truncate(prec);
                }
                v
            }
            b'd' | b'i' => {
                let n = match args.next() {
                    Some(FmtArg::Int(n)) => *n,
                    Some(FmtArg::Uint(n)) => *n as i64,
                    _ => 0,
                };
                n.to_string().into_bytes()
            }
            b'u' => {
                let n = match args.next() {
                    Some(FmtArg::Uint(n)) => *n,
                    Some(FmtArg::Int(n)) => *n as u64,
                    _ => 0,
                };
                n.to_string().into_bytes()
            }
            b'x' => {
                let n = match args.next() {
                    Some(FmtArg::Uint(n)) => *n,
                    Some(FmtArg::Int(n)) => *n as u64,
                    _ => 0,
                };
                format!("{:x}", n).into_bytes()
            }
            b'c' => {
                let n = match args.next() {
                    Some(FmtArg::Int(n)) => *n,
                    Some(FmtArg::Uint(n)) => *n as i64,
                    _ => 0,
                };
                vec![n as u8]
            }
            b'p' => {
                let p = match args.next() {
                    Some(FmtArg::Ptr(p)) => *p as usize,
                    Some(FmtArg::Str(p)) => *p as usize,
                    _ => 0,
                };
                format!("0x{:x}", p).into_bytes()
            }
            other => {
                out.push(b'%');
                vec![other]
            }
        };
        if piece.len() < width {
            let pad = width - piece.len();
            if left {
                out.extend_from_slice(&piece);
                out.extend(::core::iter::repeat(b' ').take(pad));
            } else {
                let fill = if zero_pad { b'0' } else { b' ' };
                out.extend(::core::iter::repeat(fill).take(pad));
                out.extend_from_slice(&piece);
            }
        } else {
            out.extend_from_slice(&piece);
        }
    }
}

/// Append `s`'s bytes to `out`, doing nothing when `s` is `None` (the old
/// NULL-pointer sentinel).
fn push_cstr(out: &mut Vec<u8>, s: Option<&::core::ffi::CStr>) {
    if let Some(s) = s {
        out.extend_from_slice(s.to_bytes());
    }
}

fn push_program_prefix(ctx: &ExecContext, out: &mut Vec<u8>, makelevel: u32, fatal_marker: bool) {
    push_cstr(out, ctx.program_cstring().as_deref());
    if makelevel == 0 {
        out.extend_from_slice(b": ");
    } else {
        out.push(b'[');
        out.extend_from_slice(makelevel.to_string().as_bytes());
        out.extend_from_slice(b"]: ");
    }
    if fatal_marker {
        out.extend_from_slice(b"*** ");
    }
}

/// Append the `file:line: ` prefix for `floc`, or the program-name prefix
/// when there is no location (or it names no file).
fn push_error_prefix(
    ctx: &ExecContext,
    out: &mut Vec<u8>,
    floc: Option<&Floc>,
    makelevel: u32,
    fatal_marker: bool,
) {
    if let Some((fl, filenm)) = floc.and_then(|fl| fl.filenm.map(|f| (fl, f))) {
        push_cstr(out, Some(filenm));
        out.push(b':');
        out.extend_from_slice(fl.lineno.wrapping_add(fl.offset).to_string().as_bytes());
        out.extend_from_slice(b": ");
        if fatal_marker {
            out.extend_from_slice(b"*** ");
        }
    } else {
        push_program_prefix(ctx, out, makelevel, fatal_marker);
    }
}

/// printf-subset message to stdout, optionally prefixed with the program name.
///
/// # Safety
/// `fmt` must be a valid NUL-terminated format string. The format
/// specifiers must match `args`.
pub unsafe fn message(
    ctx: &ExecContext,
    prefix: i32,
    _len: size_t,
    fmt: *const ::core::ffi::c_char,
    args: &[FmtArg],
) {
    let makelevel = ctx.makelevel();
    let mut out: Vec<u8> = Vec::new();
    if prefix != 0 {
        push_program_prefix(ctx, &mut out, makelevel, false);
    }
    let cstr = |p: *const ::core::ffi::c_char| ::core::ffi::CStr::from_ptr(p);
    format_into(&mut out, cstr(fmt).to_bytes(), args, cstr);
    out.push(b'\n');
    out.push(0);
    outputs(ctx, 0, out.as_ptr().cast());
}

/// printf-subset error to stderr with a file:line or program prefix.
///
/// # Safety
/// `flocp` must be null or valid. `fmt` must be a valid NUL-terminated
/// format string and the format specifiers must match `args`.
pub unsafe fn error(
    ctx: &ExecContext,
    flocp: *const Floc,
    _len: size_t,
    fmt: *const ::core::ffi::c_char,
    args: &[FmtArg],
) {
    let makelevel = ctx.makelevel();
    let mut out: Vec<u8> = Vec::new();
    push_error_prefix(ctx, &mut out, flocp.as_ref(), makelevel, false);
    let cstr = |p: *const ::core::ffi::c_char| ::core::ffi::CStr::from_ptr(p);
    format_into(&mut out, cstr(fmt).to_bytes(), args, cstr);
    out.push(b'\n');
    out.push(0);
    outputs(ctx, 1, out.as_ptr().cast());
}

/// Like [`error`] but adds the `*** ` marker and `.  Stop.` suffix, then
/// dies with `MAKE_FAILURE`.
///
/// # Safety
/// Same contract as [`error`].
pub unsafe fn fatal(
    ctx: &ExecContext,
    flocp: *const Floc,
    len: size_t,
    fmt: *const ::core::ffi::c_char,
    args: &[FmtArg],
) -> ! {
    // Share the single formatting+cleanup path with `fatal_err` so the two
    // entry points can never drift (#432 Phase B): format, write, and run
    // `die_cleanup` exactly as before, then exit on the returned status.
    let e = fatal_err(ctx, flocp, len, fmt, args);
    std::process::exit(e.exit_code());
}

/// Non-diverging counterpart to [`fatal`]: does byte-identical work through
/// message formatting/writing, runs the same `die_cleanup` side effects at
/// the same logical point `fatal` runs them today, then *returns*
/// [`crate::build_result::BuildError::Failure`] instead of exiting the
/// process. This lets a leaf function propagate the fatal condition as a
/// `Result` to a caller that has already been migrated off `process::exit`,
/// while `fatal` itself becomes a thin wrapper so both entry points share one
/// formatting+cleanup path and can never drift (#432 Phase B).
///
/// # Safety
/// Same contract as [`error`]/[`fatal`].
pub unsafe fn fatal_err(
    ctx: &ExecContext,
    flocp: *const Floc,
    _len: size_t,
    fmt: *const ::core::ffi::c_char,
    args: &[FmtArg],
) -> crate::build_result::BuildError {
    let makelevel = ctx.makelevel();
    let mut out: Vec<u8> = Vec::new();
    push_error_prefix(ctx, &mut out, flocp.as_ref(), makelevel, true);
    let cstr = |p: *const ::core::ffi::c_char| ::core::ffi::CStr::from_ptr(p);
    format_into(&mut out, cstr(fmt).to_bytes(), args, cstr);
    out.extend_from_slice(b".  Stop.\n");
    out.push(0);
    outputs(ctx, 1, out.as_ptr().cast());
    crate::entry::die_cleanup(ctx, MAKE_FAILURE);
    crate::build_result::BuildError::Failure
}

/// Byte-string counterpart to [`error`]: writes the same prefix, then `text`
/// verbatim (no printf formatting, no UTF-8 requirement) and a newline.
pub fn error_bytes(ctx: &ExecContext, floc: Option<&Floc>, text: &[u8]) {
    let mut out: Vec<u8> = Vec::new();
    push_error_prefix(ctx, &mut out, floc, ctx.makelevel(), false);
    out.extend_from_slice(text);
    out.push(b'\n');
    msg::write_line(ctx, out, true);
}

/// Byte-string counterpart to [`fatal_err`]: writes the `*** `-marked prefix,
/// `text` verbatim and `.  Stop.`, runs `die_cleanup`, and returns
/// [`crate::build_result::BuildError::Failure`].
pub fn fatal_err_bytes(
    ctx: &ExecContext,
    floc: Option<&Floc>,
    text: &[u8],
) -> crate::build_result::BuildError {
    let mut out: Vec<u8> = Vec::new();
    push_error_prefix(ctx, &mut out, floc, ctx.makelevel(), true);
    out.extend_from_slice(text);
    out.extend_from_slice(b".  Stop.\n");
    msg::write_line(ctx, out, true);
    crate::entry::die_cleanup(ctx, MAKE_FAILURE);
    crate::build_result::BuildError::Failure
}

/// Bridge for call sites not yet converted to return `Result` that call an
/// already-converted leaf: `foo(...).unwrap_or_else(exit_on_err)` reproduces
/// today's exact exit behavior, since [`fatal_err`] already ran
/// `die_cleanup` before handing back the error (`ctx.dying`'s swap-once guard
/// makes a stray double `die_cleanup` call harmless, but every fatal path
/// only ever calls it once, inside `fatal_err`).
pub fn exit_on_err(e: crate::build_result::BuildError) -> ! {
    std::process::exit(e.exit_code())
}

/// Report `str``name`: strerror(errno) via [`error`].
///
/// # Safety
/// `str` and `name` must be valid NUL-terminated strings.
pub unsafe fn perror_with_name(
    ctx: &ExecContext,
    str: *const ::core::ffi::c_char,
    name: *const ::core::ffi::c_char,
) {
    let err = last_errno_text();
    error(
        ctx,
        null::<Floc>(),
        0,
        c"%s%s: %s".as_ptr(),
        &[
            FmtArg::Str(str),
            FmtArg::Str(name),
            FmtArg::Str(err.as_ptr()),
        ],
    );
}

/// The C `strerror(errno)` text for the calling thread's current `errno`.
fn last_errno_text() -> ::std::ffi::CString {
    let text = crate::misc::strerror_text(&::std::io::Error::last_os_error());
    // `strerror` text never contains a NUL byte.
    ::std::ffi::CString::new(text).unwrap_or_default()
}
/// Non-diverging counterpart to [`pfatal_with_name`]: same message, but
/// returns the fatal condition as a [`crate::build_result::BuildError`]
/// (via [`fatal_err`]) instead of exiting, for callers already migrated off
/// `process::exit` (#432 Phase B).
///
/// # Safety
/// `name` must be a valid NUL-terminated string.
pub unsafe fn pfatal_with_name_err(
    ctx: &ExecContext,
    name: *const ::core::ffi::c_char,
) -> crate::build_result::BuildError {
    let err: *const ::core::ffi::c_char = strerror(*__errno_location());
    fatal_err(
        ctx,
        null::<Floc>(),
        0,
        c"%s: %s".as_ptr(),
        &[FmtArg::Str(name), FmtArg::Str(err)],
    )
}
/// Report `name`: strerror(errno) via [`fatal`] and die.
///
/// # Safety
/// `name` must be a valid NUL-terminated string.
pub unsafe fn pfatal_with_name(ctx: &ExecContext, name: *const ::core::ffi::c_char) -> ! {
    let e = pfatal_with_name_err(ctx, name);
    std::process::exit(e.exit_code());
}
/// Print the out-of-memory message without allocating and exit with
/// `MAKE_FAILURE`.
pub fn out_of_memory() -> ! {
    // Allocation failure carries no `&ExecContext`, so reach the live one
    // through the borrow channel (same one `trace_out` falls back through)
    // and write through its stdout sink; this can fire before startup
    // installs a context, in which case fall back to the plain program name
    // and the real process stdout — matching `trace_out`'s own fallback.
    crate::entry::try_with_exec_context(write_oom_message_from_ctx)
        .unwrap_or_else(|| write_oom_message(&mut std::io::stdout().lock(), "make"));
    std::process::exit(MAKE_FAILURE)
}
fn write_oom_message_from_ctx(ctx: &crate::execctx::ExecContext) {
    let mut out = ctx.stdout_lock();
    write_oom_message(&mut *out, &msg::program_name(ctx));
}
fn write_oom_message(out: &mut impl std::io::Write, prog: &str) {
    let _ = writeln!(out, "{prog}: *** virtual memory exhausted");
    let _ = out.flush();
}

/// Native-Rust counterparts to the variadic C-ABI `message`/`error`/`fatal`
/// in this module. Callers build their formatted message with `format!`
/// (or any `Display` source) and hand a `&str` here; the prefix and suffix
/// are added in idiomatic Rust.
///
/// Compatibility note: the variadic extern "C" versions still live above
/// for legacy call sites; both produce identical output formats.
pub mod msg {
    use {
        super::{MAKE_FAILURE, outputs},
        crate::{execctx::ExecContext, floc::Floc},
    };

    pub(crate) fn program_name(ctx: &ExecContext) -> String {
        // Startup derives the name from argv[0] before anything can print;
        // unset only occurs pre-startup or on a bare test context, where the
        // plain name is the right prefix.
        ctx.program_cstring().map_or_else(
            || "make".to_string(),
            |name| name.to_string_lossy().into_owned(),
        )
    }

    fn build_prefix(ctx: &ExecContext, loc: Option<&Floc>, fatal_marker: bool) -> String {
        let marker = if fatal_marker { "*** " } else { "" };
        match loc.and_then(|f| f.filenm.map(|name| (f, name))) {
            Some((f, filenm)) => {
                let fnm = filenm.to_string_lossy();
                format!("{}:{}: {}", fnm, f.lineno.wrapping_add(f.offset), marker)
            }
            None => {
                let lvl = ctx.makelevel();
                let prog = program_name(ctx);
                if lvl == 0 {
                    format!("{prog}: {marker}")
                } else {
                    format!("{prog}[{lvl}]: {marker}")
                }
            }
        }
    }

    /// Write an already-formatted `line` (no NUL) to stdout or stderr through
    /// `outputs`, with no prefix added.
    pub(crate) fn write_line(ctx: &ExecContext, line: impl Into<Vec<u8>>, is_err: bool) {
        let mut bytes = line.into();
        bytes.push(0);
        // SAFETY: `outputs` reads up to the trailing NUL we just appended.
        unsafe {
            outputs(ctx, i32::from(is_err), bytes.as_ptr().cast());
        }
    }

    /// Print `msg` to stdout with a trailing newline. If `with_prefix`,
    /// prepend the make program name (and `[LEVEL]` when nested).
    pub fn message(ctx: &ExecContext, with_prefix: bool, msg: &str) {
        let line = if with_prefix {
            format!("{}{msg}\n", build_prefix(ctx, None, false))
        } else {
            format!("{msg}\n")
        };
        write_line(ctx, line, false);
    }

    /// Print `msg` to stderr with the make program/file:line prefix and a
    /// trailing newline.
    pub fn error(ctx: &ExecContext, loc: Option<&Floc>, msg: &str) {
        error_bytes(ctx, loc, msg.as_bytes());
    }

    /// [`error`] for a message that may not be UTF-8 (e.g. it embeds a file
    /// name): the bytes are written verbatim, as the C `%s` printer did.
    pub fn error_bytes(ctx: &ExecContext, loc: Option<&Floc>, msg: &[u8]) {
        let mut line = build_prefix(ctx, loc, false).into_bytes();
        line.extend_from_slice(msg);
        line.push(b'\n');
        write_line(ctx, line, true);
    }

    /// Non-diverging counterpart to [`fatal`]: does byte-identical
    /// formatting/writing and runs the same `die_cleanup` side effects, then
    /// *returns* [`crate::build_result::BuildError::Failure`] instead of
    /// exiting, for callers already migrated off `process::exit` (#432
    /// Phase B). `fatal` becomes a thin wrapper so both share one path.
    pub fn fatal_err(
        ctx: &ExecContext,
        loc: Option<&Floc>,
        msg: &str,
    ) -> crate::build_result::BuildError {
        let line = format!("{}{msg}.  Stop.\n", build_prefix(ctx, loc, true));
        write_line(ctx, line, true);
        crate::entry::die_cleanup(ctx, MAKE_FAILURE);
        crate::build_result::BuildError::Failure
    }

    /// Print `msg` to stderr with the make program/file:line prefix plus
    /// the `*** ` fatal marker, append `.  Stop.\n`, and exit with
    /// `MAKE_FAILURE`.
    pub fn fatal(ctx: &ExecContext, loc: Option<&Floc>, msg: &str) -> ! {
        let e = fatal_err(ctx, loc, msg);
        ::std::process::exit(e.exit_code())
    }
}

/// Print a `<prefix><msg>` line to stderr, formatting `msg` with `format!`
/// syntax. Safe wrapper over [`msg::error`] — `$loc` is an `Option<&Floc>`.
#[macro_export]
macro_rules! error {
    ($ctx:expr, $loc:expr, $($arg:tt)*) => {
        $crate::output::msg::error($ctx, $loc, &::std::format!($($arg)*))
    };
}

/// Print a fatal `<prefix>*** <msg>.  Stop.` line to stderr and exit, formatting
/// `msg` with `format!` syntax. Safe wrapper over [`msg::fatal`]; never returns.
/// `$loc` is an `Option<&Floc>`.
#[macro_export]
macro_rules! fatal {
    ($ctx:expr, $loc:expr, $($arg:tt)*) => {
        $crate::output::msg::fatal($ctx, $loc, &::std::format!($($arg)*))
    };
}

#[cfg(test)]
mod error_prefix_oracle_tests {
    use super::*;

    /// The raw-pointer `push_error_prefix` that `error`/`fatal_err` used
    /// before it took `Option<&Floc>`, kept verbatim as a test oracle.
    unsafe fn push_error_prefix_unsafe_oracle(
        ctx: &ExecContext,
        out: &mut Vec<u8>,
        flocp: *const Floc,
        makelevel: u32,
        fatal_marker: bool,
    ) {
        if let Some((fl, filenm)) = flocp.as_ref().and_then(|fl| fl.filenm.map(|f| (fl, f))) {
            push_cstr(out, Some(filenm));
            out.push(b':');
            out.extend_from_slice(fl.lineno.wrapping_add(fl.offset).to_string().as_bytes());
            out.extend_from_slice(b": ");
            if fatal_marker {
                out.extend_from_slice(b"*** ");
            }
        } else {
            push_program_prefix(ctx, out, makelevel, fatal_marker);
        }
    }

    /// The safe prefix builder `error` now uses matches the preserved
    /// raw-pointer oracle for null, file-less and file-bearing locations,
    /// at top level and nested, with and without the fatal marker.
    #[test]
    fn error_prefix_matches_unsafe_oracle() {
        let ctx = ExecContext::default();
        let with_file = Floc {
            filenm: Some(c"Makefile"),
            lineno: 7,
            offset: 3,
        };
        let no_file = Floc {
            filenm: None,
            lineno: 9,
            offset: 0,
        };
        let locs: [Option<&Floc>; 3] = [None, Some(&no_file), Some(&with_file)];
        for loc in locs {
            for makelevel in [0, 2] {
                for fatal_marker in [false, true] {
                    let mut safe = Vec::new();
                    push_error_prefix(&ctx, &mut safe, loc, makelevel, fatal_marker);
                    let mut oracle = Vec::new();
                    let p = loc.map_or(null::<Floc>(), ::core::ptr::from_ref);
                    unsafe {
                        push_error_prefix_unsafe_oracle(
                            &ctx,
                            &mut oracle,
                            p,
                            makelevel,
                            fatal_marker,
                        );
                    }
                    assert_eq!(safe, oracle);
                }
            }
        }
        let mut out = Vec::new();
        push_error_prefix(&ctx, &mut out, Some(&with_file), 0, true);
        assert_eq!(out, b"Makefile:10: *** ");
    }

    /// `error` itself still runs end to end with a location and arguments.
    #[test]
    fn error_runs_with_location() {
        let ctx = ExecContext::default();
        let loc = Floc {
            filenm: Some(c"Makefile"),
            lineno: 1,
            offset: 0,
        };
        unsafe { error(&ctx, &loc, 0, c"%s".as_ptr(), &[FmtArg::Str(c"".as_ptr())]) };
    }
}

#[cfg(test)]
mod fatal_err_tests {
    use super::*;

    /// [`pfatal_with_name_err`] runs the same `die_cleanup` side effects as
    /// diverging [`pfatal_with_name`] but returns
    /// `BuildError::Failure` instead of exiting, and marks the context
    /// dying (the swap-once guard `die_cleanup` uses to run cleanup exactly
    /// once) — the #432 Phase B non-diverging leaf this slice adds.
    #[test]
    fn pfatal_with_name_err_returns_failure_and_marks_dying() {
        let ctx = ExecContext::default();
        assert!(!ctx.dying.0.load(::std::sync::atomic::Ordering::Relaxed));

        let e = unsafe { pfatal_with_name_err(&ctx, c"probe".as_ptr()) };

        assert_eq!(e, crate::build_result::BuildError::Failure);
        assert!(ctx.dying.0.load(::std::sync::atomic::Ordering::Relaxed));
    }

    /// [`fatal_err`] itself, with a file location and format arguments,
    /// returns `BuildError::Failure` and marks the context dying.
    #[test]
    fn fatal_err_with_location_returns_failure_and_marks_dying() {
        let ctx = ExecContext::default();
        let loc = Floc {
            filenm: Some(c"Makefile"),
            lineno: 4,
            offset: 1,
        };

        let e = unsafe {
            fatal_err(
                &ctx,
                &loc,
                0,
                c"%s %d".as_ptr(),
                &[FmtArg::Str(c"probe".as_ptr()), FmtArg::Int(7)],
            )
        };

        assert_eq!(e, crate::build_result::BuildError::Failure);
        assert!(ctx.dying.0.load(::std::sync::atomic::Ordering::Relaxed));
    }

    /// [`msg::fatal_err`] (the safe-API counterpart) likewise returns
    /// `BuildError::Failure` and runs cleanup exactly once, without
    /// exiting the test process the way diverging [`msg::fatal`] would.
    #[test]
    fn msg_fatal_err_returns_failure_and_marks_dying() {
        let ctx = ExecContext::default();

        let e = msg::fatal_err(&ctx, None, "probe");

        assert_eq!(e, crate::build_result::BuildError::Failure);
        assert!(ctx.dying.0.load(::std::sync::atomic::Ordering::Relaxed));
    }
}

#[cfg(test)]
mod log_working_directory_tests {
    //! #461 review: the plugin ABI can reach `log_working_directory` with a
    //! throwaway `ExecContext` whose `program` is null; the trace must fall
    //! back to the plain "make" name instead of handing null to `strlen`.

    #[test]
    fn tolerates_null_program_context() {
        let ctx = crate::execctx::ExecContext::default();
        assert!(ctx.program.borrow().is_none());
        assert_eq!(super::log_working_directory(&ctx, 1), 1);
        assert_eq!(super::msg::program_name(&ctx), "make");
    }

    /// The other three `makelevel`/`starting_directory` format-string
    /// combinations `tolerates_null_program_context` doesn't reach: a
    /// non-null `starting_directory` (the `'%s'`-quoted forms) at both
    /// `makelevel == 0` and `makelevel != 0`, on both `entering` values.
    #[test]
    fn covers_every_makelevel_and_directory_combination() {
        for makelevel in [0, 2] {
            let ctx = crate::execctx::ExecContext::new(crate::execctx::Config {
                makelevel,
                ..Default::default()
            });
            *ctx.starting_directory.borrow_mut() = Some("/tmp/build".into());
            for entering in [1, 0] {
                assert_eq!(super::log_working_directory(&ctx, entering), 1);
            }
        }
    }

    /// The pre-cleanup `working_directory_line`, kept verbatim as a
    /// differential oracle for the safe byte-building rewrite.
    fn working_directory_line_unsafe_oracle(
        ctx: &crate::execctx::ExecContext,
        entering: i32,
    ) -> Vec<u8> {
        use super::{FmtArg, vformat_into_oracle::vformat_into_unsafe_oracle as vformat_into};
        let makelevel = ctx.makelevel();
        let program_name = ctx.program_cstring();
        let program = program_name.as_deref().unwrap_or(c"make").as_ptr();
        let starting_directory = ctx.starting_directory_bytes().map(|bytes| {
            ::std::ffi::CString::new(bytes).expect("recorded directory has no interior NUL")
        });
        let starting_directory_ptr = starting_directory
            .as_deref()
            .map_or(::core::ptr::null(), ::core::ffi::CStr::as_ptr);
        let fmt: *const ::core::ffi::c_char;
        if makelevel == 0 {
            if starting_directory.is_none() {
                if entering != 0 {
                    fmt = c"%s: Entering an unknown directory\n".as_ptr();
                } else {
                    fmt = c"%s: Leaving an unknown directory\n".as_ptr();
                }
            } else if entering != 0 {
                fmt = c"%s: Entering directory '%s'\n".as_ptr();
            } else {
                fmt = c"%s: Leaving directory '%s'\n".as_ptr();
            }
        } else if starting_directory.is_none() {
            if entering != 0 {
                fmt = c"%s[%u]: Entering an unknown directory\n".as_ptr();
            } else {
                fmt = c"%s[%u]: Leaving an unknown directory\n".as_ptr();
            }
        } else if entering != 0 {
            fmt = c"%s[%u]: Entering directory '%s'\n".as_ptr();
        } else {
            fmt = c"%s[%u]: Leaving directory '%s'\n".as_ptr();
        }
        let mut line: Vec<u8> = Vec::new();
        if crate::entry::opt_print_data_base(ctx) {
            line.extend_from_slice(b"# ");
        }
        let args: &[FmtArg] = if makelevel == 0 {
            &[FmtArg::Str(program), FmtArg::Str(starting_directory_ptr)]
        } else {
            &[
                FmtArg::Str(program),
                FmtArg::Uint(u64::from(makelevel)),
                FmtArg::Str(starting_directory_ptr),
            ]
        };
        // SAFETY: `fmt` is one of the NUL-terminated literals above, and every
        // `Str` arg is a pointer into `program_name`/`starting_directory` (or
        // the `c"make"` literal), all of which outlive this call.
        unsafe { vformat_into(&mut line, fmt, args) };
        line.push(0);
        line
    }

    /// The safe rewrite matches the preserved formatter-based original for
    /// every makelevel/directory/program/entering combination.
    #[test]
    fn working_directory_line_matches_unsafe_oracle() {
        for makelevel in [0, 1, 2, 4_294_967_295] {
            for dir in [None, Some(""), Some("/tmp/build"), Some("/a b/'q'")] {
                for program in [None, Some(""), Some("gmake")] {
                    let ctx = crate::execctx::ExecContext::new(crate::execctx::Config {
                        makelevel,
                        ..Default::default()
                    });
                    *ctx.starting_directory.borrow_mut() = dir.map(Into::into);
                    *ctx.program.borrow_mut() =
                        program.map(|p| ::std::ffi::CString::new(p).unwrap());
                    for entering in [1, 0] {
                        assert_eq!(
                            super::working_directory_line(&ctx, entering != 0),
                            working_directory_line_unsafe_oracle(&ctx, entering),
                            "makelevel={makelevel} dir={dir:?} program={program:?} entering={entering}"
                        );
                    }
                }
            }
        }
    }

    /// The exact line for every `(makelevel, starting_directory, entering)`
    /// combination, captured through a buffer sink: an unset directory reads
    /// "unknown directory", and a recorded one — including the empty path a
    /// failed first `getcwd` leaves — is quoted.
    #[test]
    fn writes_the_exact_line_for_every_combination() {
        let cases: [(u32, Option<&str>, i32, &str); 8] = [
            (0, None, 1, "make: Entering an unknown directory\n"),
            (0, None, 0, "make: Leaving an unknown directory\n"),
            (
                0,
                Some("/tmp/build"),
                1,
                "make: Entering directory '/tmp/build'\n",
            ),
            (
                0,
                Some("/tmp/build"),
                0,
                "make: Leaving directory '/tmp/build'\n",
            ),
            (2, None, 1, "make[2]: Entering an unknown directory\n"),
            (
                2,
                Some("/tmp/build"),
                0,
                "make[2]: Leaving directory '/tmp/build'\n",
            ),
            (
                2,
                Some("/tmp/build"),
                1,
                "make[2]: Entering directory '/tmp/build'\n",
            ),
            (0, Some(""), 1, "make: Entering directory ''\n"),
        ];
        for (makelevel, dir, entering, want) in cases {
            let ctx = crate::execctx::ExecContext::new(crate::execctx::Config {
                makelevel,
                ..Default::default()
            });
            *ctx.starting_directory.borrow_mut() = dir.map(Into::into);
            let line = super::working_directory_line(&ctx, entering != 0);
            assert_eq!(line.last(), Some(&0));
            assert_eq!(String::from_utf8_lossy(&line[..line.len() - 1]), want);
        }
    }

    /// A set program name prefixes the directory line, the `msg` printers and
    /// the error prefix; the empty name an `argv[0]` ending in '/' produces
    /// stays set (and prints as empty) rather than falling back to "make".
    #[test]
    fn a_set_program_name_prefixes_every_printer() {
        for (name, shown) in [("gmake", "gmake"), ("", "")] {
            let ctx = crate::execctx::ExecContext::new(crate::execctx::Config {
                makelevel: 1,
                ..Default::default()
            });
            *ctx.program.borrow_mut() = Some(::std::ffi::CString::new(name).unwrap());
            *ctx.starting_directory.borrow_mut() = Some("/w".into());

            let line = super::working_directory_line(&ctx, true);
            assert_eq!(
                String::from_utf8_lossy(&line[..line.len() - 1]),
                format!("{shown}[1]: Entering directory '/w'\n")
            );
            assert_eq!(line, working_directory_line_unsafe_oracle(&ctx, 1));
            assert_eq!(super::msg::program_name(&ctx), shown);

            let mut prefix = Vec::new();
            super::push_program_prefix(&ctx, &mut prefix, 1, true);
            assert_eq!(
                String::from_utf8_lossy(&prefix),
                format!("{shown}[1]: *** ")
            );
        }
    }
}

#[cfg(test)]
mod output_context_tests {
    //! The former `static mut output_context` is per-run state reached over
    //! the `CTX_PTR` borrow channel; the accessors must round-trip through
    //! the installed context so every printer — including ones handed a
    //! throwaway `ExecContext` — sees the same sync target.

    #[test]
    fn accessors_round_trip_through_the_live_context() {
        let _ctx = crate::entry::install_default_exec_context_for_test();
        let mut record = super::output {
            out: 7,
            err: 8,
            syncout: 1,
        };
        super::set_output_context(&raw mut record);
        assert_eq!(super::output_context(), &raw mut record);
        // The throwaway-context printers read the same live value: the getter
        // takes no `&ExecContext` at all, so there is nothing else it could
        // consult.
        super::set_output_context(::core::ptr::null_mut());
        assert!(super::output_context().is_null());
    }
}

#[cfg(test)]
mod setup_tmpfile_tests {
    use {
        super::{
            ExecContext, IO_COMBINED_OUTERR, IO_STDERR_OK, IO_STDOUT_OK, OUTPUT_NONE, output,
            setup_tmpfile,
        },
        std::sync::atomic::Ordering,
    };

    fn fresh() -> output {
        output {
            out: OUTPUT_NONE,
            err: OUTPUT_NONE,
            syncout: 1,
        }
    }

    /// Run `setup_tmpfile` with a pinned `check_io_state` result.
    fn run(io_state: u32) -> output {
        let ctx = ExecContext::default();
        ctx.io_state.0.store(io_state, Ordering::Relaxed);
        let mut out = fresh();
        unsafe { setup_tmpfile(&ctx, &raw mut out) };
        assert!(!ctx.output_in_setup.0.load(Ordering::Relaxed));
        out
    }

    fn is_cloexec(fd: i32) -> bool {
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
        flags >= 0 && flags & libc::FD_CLOEXEC != 0
    }

    fn close_all(out: output) {
        unsafe {
            libc::close(out.out);
            if out.err != out.out {
                libc::close(out.err);
            }
        }
    }

    #[test]
    fn separate_streams_get_distinct_cloexec_fds() {
        let out = run(IO_STDOUT_OK | IO_STDERR_OK);
        assert!(out.out >= 0 && out.err >= 0);
        assert_ne!(out.out, out.err);
        assert!(is_cloexec(out.out) && is_cloexec(out.err));
        close_all(out);
    }

    #[test]
    fn combined_streams_share_one_fd() {
        let out = run(IO_STDOUT_OK | IO_STDERR_OK | IO_COMBINED_OUTERR);
        assert!(out.out >= 0);
        assert_eq!(out.err, out.out);
        assert!(is_cloexec(out.out));
        close_all(out);
    }

    #[test]
    fn stderr_only_leaves_stdout_unset_even_when_combined() {
        let out = run(IO_STDERR_OK | IO_COMBINED_OUTERR);
        assert_eq!(out.out, OUTPUT_NONE);
        assert!(out.err >= 0 && is_cloexec(out.err));
        unsafe { libc::close(out.err) };
    }

    #[test]
    fn stdout_only_leaves_stderr_unset() {
        let out = run(IO_STDOUT_OK);
        assert!(out.out >= 0);
        assert_eq!(out.err, OUTPUT_NONE);
        unsafe { libc::close(out.out) };
    }

    #[test]
    fn reentrant_call_is_a_noop() {
        let ctx = ExecContext::default();
        ctx.io_state.0.store(IO_STDOUT_OK, Ordering::Relaxed);
        ctx.output_in_setup.0.store(true, Ordering::Relaxed);
        let mut out = fresh();
        unsafe { setup_tmpfile(&ctx, &raw mut out) };
        assert_eq!((out.out, out.err), (OUTPUT_NONE, OUTPUT_NONE));
        assert!(ctx.output_in_setup.0.load(Ordering::Relaxed));
    }
}

#[cfg(test)]
mod outputs_tests {
    use {
        super::{
            _outputs, ExecContext, OUTPUT_NONE, output, pump_copy, pump_perror, write_oom_message,
        },
        std::ffi::CString,
    };

    /// `write_oom_message` formats exactly `<prog>: *** virtual memory
    /// exhausted\n` and flushes — the no-alloc body `out_of_memory` uses on
    /// both its ctx-found and ctx-less fallback paths.
    #[test]
    fn write_oom_message_formats_prog_and_flushes() {
        let mut out: Vec<u8> = Vec::new();
        write_oom_message(&mut out, "make");
        assert_eq!(out, b"make: *** virtual memory exhausted\n");
    }

    /// `outputs` is a no-op on a null or empty message — the early return
    /// before it ever reaches `_outputs`.
    #[test]
    fn outputs_is_a_noop_on_null_or_empty_message() {
        let ctx = ExecContext::default();
        unsafe {
            super::outputs(&ctx, 0, ::core::ptr::null());
            super::outputs(&ctx, 0, c"".as_ptr());
        }
    }

    /// The pre-cleanup `outputs` body, kept verbatim as a differential oracle.
    unsafe fn outputs_entry_unsafe_oracle(
        ctx: &ExecContext,
        is_err: i32,
        msg: *const ::core::ffi::c_char,
    ) {
        use super::{output_context, output_start};
        if msg.is_null() || *msg as i32 == 0 {
            return;
        }
        output_start(ctx);
        _outputs(
            ctx,
            output_context().as_mut(),
            is_err != 0,
            ::core::ffi::CStr::from_ptr(msg),
        );
    }

    /// `outputs` and its preserved oracle agree on every guard case: both
    /// skip null and empty messages, and both route a non-empty one to the
    /// active sync descriptor for the selected stream.
    #[test]
    fn outputs_matches_entry_unsafe_oracle() {
        type Entry = unsafe fn(&ExecContext, i32, *const ::core::ffi::c_char);
        let ctx = crate::entry::install_default_exec_context_for_test();
        let msgs: [*const ::core::ffi::c_char; 4] = [
            ::core::ptr::null(),
            c"".as_ptr(),
            c"x\n".as_ptr(),
            c"line one\nline two\n".as_ptr(),
        ];
        let run = |f: Entry, tag: &str, is_err: i32, msg| {
            let out_path = temp_path(&format!("{tag}o"));
            let err_path = temp_path(&format!("{tag}e"));
            let mut o = unsafe { sync_output(open_temp_fd(&out_path), open_temp_fd(&err_path)) };
            let prev = super::output_context();
            super::set_output_context(&raw mut o);
            unsafe { f(ctx, is_err, msg) };
            super::set_output_context(prev);
            unsafe {
                libc::close(o.out);
                libc::close(o.err);
            }
            let got = (read_all(&out_path), read_all(&err_path));
            let _ = std::fs::remove_file(&out_path);
            let _ = std::fs::remove_file(&err_path);
            got
        };
        for msg in msgs {
            for is_err in [0, 1] {
                assert_eq!(
                    run(super::outputs, "eos", is_err, msg),
                    run(outputs_entry_unsafe_oracle, "eoo", is_err, msg),
                );
            }
        }
        assert_eq!(
            run(super::outputs, "eon", 1, c"x\n".as_ptr()),
            (String::new(), "x\n".to_string()),
            "a non-empty message reaches the selected sync descriptor"
        );
    }

    /// The sticky stdout errno keeps the first recorded error, like libc's
    /// `ferror` flag: a later failure must not overwrite it. One test owns
    /// the process-global so orderings can't race.
    #[test]
    fn record_stdout_error_is_sticky_and_keeps_first_errno() {
        assert_eq!(super::stdout_error(), 0);
        super::record_stdout_error(&std::io::Error::from_raw_os_error(libc::ENOSPC));
        assert_eq!(super::stdout_error(), libc::ENOSPC);
        super::record_stdout_error(&std::io::Error::from_raw_os_error(libc::EPIPE));
        assert_eq!(super::stdout_error(), libc::ENOSPC);
    }

    /// `pump_copy` rewinds first and copies everything: a cursor left
    /// mid-stream still yields the full content, matching the C pump's
    /// `lseek(0)`-then-read loop.
    #[test]
    fn pump_copy_rewinds_and_copies_everything() {
        let mut src = std::io::Cursor::new(b"synced child output\n".to_vec());
        src.set_position(7);
        let mut dst: Vec<u8> = Vec::new();
        pump_copy(&mut src, &mut dst, false, |_, _, _| {});
        assert_eq!(dst, b"synced child output\n");
    }

    /// A reader that yields Interrupted once, then data, then EOF: the
    /// EINTR retry keeps pumping (the C loop's `errno == EINTR` retry).
    #[test]
    fn pump_copy_retries_interrupted_reads() {
        struct EintrOnce {
            hits: u32,
            data: std::io::Cursor<Vec<u8>>,
        }
        impl std::io::Read for EintrOnce {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                if self.hits == 0 {
                    self.hits = 1;
                    return Err(std::io::Error::from(std::io::ErrorKind::Interrupted));
                }
                self.data.read(buf)
            }
        }
        impl std::io::Seek for EintrOnce {
            fn seek(&mut self, pos: std::io::SeekFrom) -> std::io::Result<u64> {
                self.data.seek(pos)
            }
        }
        let mut src = EintrOnce {
            hits: 0,
            data: std::io::Cursor::new(b"after-eintr".to_vec()),
        };
        let mut dst: Vec<u8> = Vec::new();
        pump_copy(&mut src, &mut dst, false, |_, _, _| {});
        assert_eq!(dst, b"after-eintr");
    }

    /// A failing writer stops the pump after the perror line, like the C
    /// loop's `fwrite() < 1` break; partial output stays written.
    #[test]
    fn pump_copy_stops_on_write_error() {
        struct FailAfterFirst {
            wrote: bool,
            sink: Vec<u8>,
        }
        impl std::io::Write for FailAfterFirst {
            fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                if self.wrote {
                    return Err(std::io::Error::from_raw_os_error(libc::ENOSPC));
                }
                self.wrote = true;
                self.sink.extend_from_slice(buf);
                Ok(buf.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        // Two >8KiB-boundary chunks force two writes; the second fails.
        let mut src = std::io::Cursor::new(vec![b'x'; 8192 + 16]);
        let mut dst = FailAfterFirst {
            wrote: false,
            sink: Vec::new(),
        };
        let mut errs: Vec<u8> = Vec::new();
        pump_copy(&mut src, &mut dst, false, |_, what, e| {
            pump_perror(&mut errs, what, e)
        });
        assert_eq!(dst.sink.len(), 8192, "first chunk written, then stopped");
        assert!(
            String::from_utf8_lossy(&errs).starts_with("fwrite(): "),
            "report_err ran for the write failure: {:?}",
            String::from_utf8_lossy(&errs)
        );
    }

    /// A read error (not EINTR) ends the pump after the perror line, like
    /// the C loop's `len < 0` break.
    #[test]
    fn pump_copy_stops_on_read_error() {
        struct BadRead;
        impl std::io::Read for BadRead {
            fn read(&mut self, _buf: &mut [u8]) -> std::io::Result<usize> {
                Err(std::io::Error::from_raw_os_error(libc::EIO))
            }
        }
        impl std::io::Seek for BadRead {
            fn seek(&mut self, _pos: std::io::SeekFrom) -> std::io::Result<u64> {
                Err(std::io::Error::from_raw_os_error(libc::ESPIPE))
            }
        }
        let mut dst: Vec<u8> = Vec::new();
        let mut errs: Vec<u8> = Vec::new();
        pump_copy(&mut BadRead, &mut dst, false, |_, what, e| {
            pump_perror(&mut errs, what, e)
        });
        assert!(dst.is_empty(), "nothing pumped from a failing reader");
        // `BadRead` fails both `seek` and `read`, so `report_err` runs for
        // both the doomed rewind and the read itself.
        assert!(
            String::from_utf8_lossy(&errs).contains("read(): "),
            "report_err ran for the read failure: {:?}",
            String::from_utf8_lossy(&errs)
        );
    }

    /// `pump_perror` formats exactly `<what>: <strerror(errno)>\n`.
    #[test]
    fn pump_perror_formats_what_and_strerror() {
        let mut out: Vec<u8> = Vec::new();
        pump_perror(
            &mut out,
            "lseek()",
            &std::io::Error::from_raw_os_error(libc::ENOENT),
        );
        assert_eq!(out, b"lseek(): No such file or directory\n");
    }

    /// The non-synced fallback writes through `ctx.stderr` when `is_err` is
    /// set. `_outputs` is pinned to the default sink type (real stdout/
    /// stderr) — genericizing it would cascade into `outputs`/`error`/
    /// `fatal`/`message` and everything *they* call, well beyond this
    /// slice's scope — so an empty message keeps the test's real stderr
    /// clean while still covering the branch.
    #[test]
    fn outputs_fallback_writes_stderr_branch() {
        let ctx = ExecContext::default();
        _outputs(&ctx, None, true, c"");
    }

    /// A unique temp path; the file is created by `open_temp_fd`.
    fn temp_path(tag: &str) -> std::path::PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("outputs-{tag}-{nanos}-{}", std::process::id()))
    }

    /// Open `path` for read/write, creating/truncating it, returning a raw fd.
    unsafe fn open_temp_fd(path: &std::path::Path) -> i32 {
        let c = CString::new(path.to_str().unwrap()).unwrap();
        let fd = libc::open(
            c.as_ptr(),
            libc::O_RDWR | libc::O_CREAT | libc::O_TRUNC,
            0o600,
        );
        assert!(fd >= 0, "open temp file");
        fd
    }

    /// Read the whole file at `path` to a string.
    fn read_all(path: &std::path::Path) -> String {
        std::fs::read_to_string(path).expect("read temp file")
    }

    /// Build a zeroed `output` with `syncout` enabled and its stdout/stderr
    /// descriptors pointed at two raw fds.
    unsafe fn sync_output(out_fd: i32, err_fd: i32) -> output {
        let mut o: output = ::core::mem::zeroed();
        o.out = out_fd;
        o.err = err_fd;
        o.set_syncout(1);
        o
    }

    /// With output-sync active and a valid stdout descriptor, `_outputs`
    /// appends the message to that descriptor (the sync/`writebuf` path). The
    /// stderr selection routes to the `err` fd instead. Uses real temp files so
    /// the bytes can be read back; no dependence on the global stdio.
    #[test]
    fn writes_to_sync_descriptor_per_stream() {
        let out_path = temp_path("out");
        let err_path = temp_path("err");
        let ctx = ExecContext::default();
        let mut o = unsafe {
            let out_fd = open_temp_fd(&out_path);
            let err_fd = open_temp_fd(&err_path);
            sync_output(out_fd, err_fd)
        };
        _outputs(&ctx, Some(&mut o), false, c"to-stdout\n");
        _outputs(&ctx, Some(&mut o), true, c"to-stderr\n");
        unsafe {
            libc::close(o.out);
            libc::close(o.err);
        }
        assert_eq!(
            read_all(&out_path),
            "to-stdout\n",
            "is_err==0 writes to the out descriptor"
        );
        assert_eq!(
            read_all(&err_path),
            "to-stderr\n",
            "is_err!=0 writes to the err descriptor"
        );
        let _ = std::fs::remove_file(&out_path);
        let _ = std::fs::remove_file(&err_path);
    }

    /// When the selected descriptor is `OUTPUT_NONE`, the sync fast-path is
    /// skipped and the call falls through to the stdio writer. Driving it
    /// with an empty message keeps the test's real stdout clean while still
    /// exercising the `fd == OUTPUT_NONE` branch and the write/flush tail.
    #[test]
    fn falls_through_when_descriptor_is_none() {
        let ctx = ExecContext::default();
        let mut o = unsafe { sync_output(OUTPUT_NONE, OUTPUT_NONE) };
        _outputs(&ctx, Some(&mut o), false, c"");
    }

    /// A null `output` (no sync context) goes straight to the ctx sink.
    #[test]
    fn null_output_uses_stdio() {
        let ctx = ExecContext::default();
        _outputs(&ctx, None, false, c"");
    }

    /// The pre-cleanup sync-fd body of `_outputs`, kept verbatim as a
    /// differential oracle (AGENTS rule 3).
    fn outputs_unsafe_oracle(out: Option<&mut output>, is_err: bool, msg: &::core::ffi::CStr) {
        use libc::{__errno_location, EINTR, lseek};
        let bytes = msg.to_bytes();
        if let Some(out) = out {
            if out.syncout() as i32 != 0 {
                let fd: i32 = if is_err { out.err } else { out.out };
                if fd != OUTPUT_NONE {
                    unsafe {
                        let mut r: i32;
                        loop {
                            r = lseek(fd, 0, 2) as i32;
                            if !(r == -1 && *__errno_location() == EINTR) {
                                break;
                            }
                        }
                        let _ = crate::misc::writebuf(fd, bytes);
                    }
                }
            }
        }
    }

    /// The safe sync-fd path appends at end-of-file exactly like the oracle,
    /// even after the descriptor's offset was rewound, for both streams.
    #[test]
    fn sync_path_matches_unsafe_oracle() {
        let ctx = ExecContext::default();
        let msgs: [(&::core::ffi::CStr, bool); 4] = [
            (c"first\n", false),
            (c"err line\n", true),
            (c"", false),
            (c"second \xff bytes\n", true),
        ];
        let mut results = Vec::new();
        for use_oracle in [false, true] {
            let out_path = temp_path(if use_oracle { "oro" } else { "ors" });
            let err_path = temp_path(if use_oracle { "ore" } else { "ose" });
            let mut o = unsafe {
                let out_fd = open_temp_fd(&out_path);
                let err_fd = open_temp_fd(&err_path);
                sync_output(out_fd, err_fd)
            };
            for (msg, is_err) in msgs {
                if use_oracle {
                    outputs_unsafe_oracle(Some(&mut o), is_err, msg);
                } else {
                    _outputs(&ctx, Some(&mut o), is_err, msg);
                }
                // Rewind both fds so the next write depends on the SEEK_END.
                unsafe {
                    libc::lseek(o.out, 0, libc::SEEK_SET);
                    libc::lseek(o.err, 0, libc::SEEK_SET);
                }
            }
            unsafe {
                libc::close(o.out);
                libc::close(o.err);
            }
            results.push((
                std::fs::read(&out_path).unwrap(),
                std::fs::read(&err_path).unwrap(),
            ));
            let _ = std::fs::remove_file(&out_path);
            let _ = std::fs::remove_file(&err_path);
        }
        assert_eq!(results[0], results[1]);
        assert_eq!(results[0].0, b"first\n");
        assert_eq!(results[0].1, b"err line\nsecond \xff bytes\n");
    }
}

#[cfg(test)]
mod output_close_unsafe_oracle {
    //! `output_close` now borrows `out` once via `as_mut()` instead of
    //! dereferencing the raw pointer at every field access. This keeps the
    //! verbatim c2rust body as a differential oracle (AGENTS rule 3).

    use super::{ExecContext, OUTPUT_NONE, close, output, output_dump, output_init};

    /// Original c2rust non-null branch of `output_close`, preserved verbatim.
    unsafe fn output_close_unsafe_oracle(ctx: &ExecContext, out: *mut output) {
        output_dump(ctx, out);
        if (*out).out >= 0 {
            close((*out).out);
        }
        if (*out).err >= 0 && (*out).err != (*out).out {
            close((*out).err);
        }
        output_init(ctx, out);
    }

    /// An empty unlinked temp file, so `output_dump` has nothing to print.
    fn empty_fd() -> i32 {
        use std::os::fd::IntoRawFd;
        let path = std::env::temp_dir().join(format!(
            "output-close-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let f = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path)
            .expect("create temp file");
        let _ = std::fs::remove_file(&path);
        f.into_raw_fd()
    }

    /// Run one closer on a fresh `output` built from `shape` (has out, has
    /// err, err shares out's fd) and report the resulting fields.
    fn run(
        shape: (bool, bool, bool),
        close_fn: unsafe fn(&ExecContext, *mut output),
    ) -> (i32, i32, ::core::ffi::c_uint) {
        let (has_out, has_err, shared) = shape;
        let ctx = ExecContext::default();
        let out_fd = if has_out { empty_fd() } else { OUTPUT_NONE };
        let err_fd = if shared {
            out_fd
        } else if has_err {
            empty_fd()
        } else {
            OUTPUT_NONE
        };
        // SAFETY: an all-zero `output` is a valid value of this plain struct.
        let mut o: output = unsafe { ::core::mem::zeroed() };
        o.out = out_fd;
        o.err = err_fd;
        o.set_syncout(1);
        // SAFETY: `o` is a live, exclusively borrowed `output`.
        unsafe { close_fn(&ctx, &raw mut o) };
        (o.out, o.err, o.syncout())
    }

    #[test]
    fn matches_oracle() {
        let shapes = [
            (false, false, false),
            (true, false, false),
            (false, true, false),
            (true, true, false),
            (true, true, true),
        ];
        for shape in shapes {
            let safe = run(shape, super::output_close);
            let oracle = run(shape, output_close_unsafe_oracle);
            assert_eq!(safe, oracle, "mismatch for shape {shape:?}");
            assert_eq!((safe.0, safe.1), (OUTPUT_NONE, OUTPUT_NONE));
        }
    }
}

#[cfg(test)]
mod output_init_unsafe_oracle {
    //! `output_init` now borrows `out` once via `as_mut()` and converts the
    //! sync flag with `u32::from` instead of dereferencing the raw pointer
    //! per field and chaining `as` casts. This keeps the verbatim c2rust
    //! non-null branch as a differential oracle (AGENTS rule 3).

    use super::{ExecContext, OUTPUT_NONE, output};

    /// Original c2rust non-null branch of `output_init`, preserved verbatim.
    unsafe fn output_init_unsafe_oracle(ctx: &ExecContext, out: *mut output) {
        (*out).err = OUTPUT_NONE;
        (*out).out = (*out).err;
        (*out).set_syncout(
            (crate::entry::opt_output_sync(ctx) != 0)
                as i32 as ::core::ffi::c_uint as ::core::ffi::c_uint,
        );
    }

    /// Initialize a pre-dirtied `output` under the given sync mode.
    fn run(
        sync_mode: i32,
        init_fn: unsafe fn(&ExecContext, *mut output),
    ) -> (i32, i32, ::core::ffi::c_uint) {
        let ctx = ExecContext::default();
        ctx.options.output_sync.set(sync_mode);
        // SAFETY: an all-zero `output` is a valid value of this plain struct.
        let mut o: output = unsafe { ::core::mem::zeroed() };
        o.out = 7;
        o.err = 9;
        o.set_syncout(5);
        // SAFETY: `o` is a live, exclusively borrowed `output`.
        unsafe { init_fn(&ctx, &raw mut o) };
        (o.out, o.err, o.syncout())
    }

    #[test]
    fn matches_oracle() {
        for mode in [super::OUTPUT_SYNC_NONE, 1, 2, super::OUTPUT_SYNC_RECURSE] {
            let safe = run(mode, super::output_init);
            let oracle = run(mode, output_init_unsafe_oracle);
            assert_eq!(safe, oracle, "mismatch for sync mode {mode}");
            assert_eq!(safe, (OUTPUT_NONE, OUTPUT_NONE, u32::from(mode != 0)));
        }
    }
}

#[cfg(test)]
mod output_dump_unsafe_oracle {
    //! `output_dump` now snapshots the descriptors once and rewinds/truncates
    //! the temp files through borrowed `File`s instead of raw
    //! `lseek`/`ftruncate`/errno loops. This keeps the verbatim c2rust body
    //! as a differential oracle (AGENTS rule 3).

    use {
        super::{
            __errno_location, ExecContext, Floc, OUTPUT_NONE, OUTPUT_SYNC_RECURSE, error,
            log_working_directory, output, pump_from_tmp,
        },
        crate::posixos::{osync_acquire, osync_clear, osync_release},
        ::core::ptr::null,
        libc::{EINTR, SEEK_END, SEEK_SET, ftruncate, lseek},
        std::{
            io::{Read, Seek, SeekFrom, Write},
            os::fd::{FromRawFd, IntoRawFd},
        },
    };

    /// Original c2rust `output_dump`, preserved verbatim.
    unsafe fn output_dump_unsafe_oracle(ctx: &ExecContext, out: *mut output) {
        let outfd_not_empty: i32 =
            ((*out).out != OUTPUT_NONE && lseek((*out).out, 0, SEEK_END) > 0) as i32;
        let errfd_not_empty: i32 =
            ((*out).err != OUTPUT_NONE && lseek((*out).err, 0, SEEK_END) > 0) as i32;
        if outfd_not_empty != 0 || errfd_not_empty != 0 {
            let mut traced: i32 = 0;
            if !osync_acquire(ctx) {
                error(
                    ctx,
                    null::<Floc>(),
                    0,
                    c"warning: cannot acquire output lock: disabling output sync".as_ptr(),
                    &[],
                );
                osync_clear();
            }
            if crate::entry::opt_output_sync(ctx) != OUTPUT_SYNC_RECURSE
                && crate::entry::should_print_dir_mirror(ctx) != 0
            {
                traced = log_working_directory(ctx, 1);
            }
            if outfd_not_empty != 0 {
                pump_from_tmp(ctx, (*out).out, false);
            }
            if errfd_not_empty != 0 && (*out).err != (*out).out {
                pump_from_tmp(ctx, (*out).err, true);
            }
            if traced != 0 {
                log_working_directory(ctx, 0);
            }
            osync_release(ctx);
            if (*out).out != OUTPUT_NONE {
                let mut e: i32;
                lseek((*out).out, 0, SEEK_SET);
                loop {
                    e = ftruncate((*out).out, 0);
                    if !(e == -1 && *__errno_location() == EINTR) {
                        break;
                    }
                }
            }
            if (*out).err != OUTPUT_NONE && (*out).err != (*out).out {
                let mut e_0: i32;
                lseek((*out).err, 0, SEEK_SET);
                loop {
                    e_0 = ftruncate((*out).err, 0);
                    if !(e_0 == -1 && *__errno_location() == EINTR) {
                        break;
                    }
                }
            }
        }
    }

    /// An unlinked temp file holding `content`, opened append-mode like the
    /// real output-sync temp files.
    fn tmp_fd(content: &[u8]) -> i32 {
        let path = std::env::temp_dir().join(format!(
            "output-dump-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let mut f = std::fs::OpenOptions::new()
            .read(true)
            .append(true)
            .create_new(true)
            .open(&path)
            .expect("create temp file");
        let _ = std::fs::remove_file(&path);
        f.write_all(content).expect("seed temp file");
        f.into_raw_fd()
    }

    /// (length, offset, remaining bytes) of `fd`, which this takes over.
    fn finish(fd: i32) -> (u64, u64, Vec<u8>) {
        // SAFETY: `fd` is an open descriptor created by `tmp_fd` and owned
        // by the test from here on.
        let mut f = unsafe { std::fs::File::from_raw_fd(fd) };
        let len = f.metadata().expect("stat").len();
        let pos = f.stream_position().expect("tell");
        let mut rest = Vec::new();
        f.seek(SeekFrom::Start(0)).expect("rewind");
        f.read_to_end(&mut rest).expect("read back");
        (len, pos, rest)
    }

    type Snapshot = (i32, i32, Option<(u64, u64, Vec<u8>)>, Option<(u64, u64, Vec<u8>)>);

    /// Run one dumper on a fresh `output` built from `shape` (out content,
    /// err content, err shares out's fd) and report descriptors plus the
    /// resulting state of each temp file.
    fn run(
        shape: (Option<&[u8]>, Option<&[u8]>, bool),
        dump: unsafe fn(&ExecContext, *mut output),
    ) -> Snapshot {
        let (out_content, err_content, shared) = shape;
        let ctx = ExecContext::default();
        let out_fd = out_content.map_or(OUTPUT_NONE, tmp_fd);
        let err_fd = if shared {
            out_fd
        } else {
            err_content.map_or(OUTPUT_NONE, tmp_fd)
        };
        // SAFETY: an all-zero `output` is a valid value of this plain struct.
        let mut o: output = unsafe { ::core::mem::zeroed() };
        o.out = out_fd;
        o.err = err_fd;
        o.set_syncout(1);
        // SAFETY: `o` is a live, exclusively borrowed `output` whose fds are
        // open temp files (or `OUTPUT_NONE`).
        unsafe { dump(&ctx, &raw mut o) };
        let (o_out, o_err) = (o.out, o.err);
        let out_state = (o_out != OUTPUT_NONE).then(|| finish(o_out));
        let err_state = (o_err != OUTPUT_NONE && o_err != o_out).then(|| finish(o_err));
        (o_out, o_err, out_state, err_state)
    }

    #[test]
    fn matches_oracle() {
        let shapes: [(Option<&[u8]>, Option<&[u8]>, bool); 7] = [
            (None, None, false),
            (Some(b""), None, false),
            (None, Some(b""), false),
            (Some(b""), Some(b""), false),
            (Some(b"dump-out\n"), None, false),
            (Some(b""), Some(b"dump-err\n"), false),
            (Some(b"dump-shared\n"), None, true),
        ];
        for shape in shapes {
            let safe = run(shape, super::output_dump);
            let oracle = run(shape, output_dump_unsafe_oracle);
            assert_eq!(safe.0 == OUTPUT_NONE, oracle.0 == OUTPUT_NONE);
            assert_eq!(safe.1 == OUTPUT_NONE, oracle.1 == OUTPUT_NONE);
            assert_eq!(
                (safe.2, safe.3),
                (oracle.2, oracle.3),
                "mismatch for {shape:?}"
            );
        }
    }
}

#[cfg(test)]
mod push_cstr_unsafe_oracle {
    //! `push_cstr` now takes `Option<&CStr>` — the NULL-pointer sentinel became
    //! `None`. This keeps the verbatim c2rust pointer-based implementation as a
    //! differential oracle and asserts both append identical bytes onto a
    //! seeded, non-empty buffer (AGENTS rule 3).

    /// Original c2rust pointer-based implementation, preserved verbatim.
    unsafe fn push_cstr(out: &mut Vec<u8>, s: *const ::core::ffi::c_char) {
        if !s.is_null() {
            out.extend_from_slice(::core::ffi::CStr::from_ptr(s).to_bytes());
        }
    }

    #[test]
    fn matches_oracle() {
        let cases: &[Option<&::core::ffi::CStr>] = &[
            None,
            Some(c""),
            Some(c"make"),
            Some(c"foo.mk:12: "),
            Some(c"x"),
        ];
        for &s in cases {
            // Seed both buffers so a replace-instead-of-append mutant is caught.
            let mut safe = vec![b'<'];
            super::push_cstr(&mut safe, s);

            let mut oracle = vec![b'<'];
            let p = s.map_or(::core::ptr::null(), |c| c.as_ptr());
            // SAFETY: `p` is null or a valid NUL-terminated C string.
            unsafe { push_cstr(&mut oracle, p) };

            assert_eq!(safe, oracle, "mismatch for input {s:?}");
        }
    }
}

#[cfg(test)]
mod perror_with_name_unsafe_oracle {
    //! `perror_with_name` now reads `errno` through `io::Error::last_os_error`
    //! instead of a raw `strerror(*__errno_location())`. This keeps the
    //! verbatim c2rust body as an oracle and checks the errno text both paths
    //! hand to `error` is identical for every errno value (AGENTS rule 3).
    use {
        super::{FmtArg, error},
        crate::{execctx::ExecContext, floc::Floc},
        ::core::{ffi::CStr, ptr::null},
        libc::{__errno_location, strerror},
    };

    /// Original c2rust implementation, preserved verbatim.
    unsafe fn perror_with_name_unsafe_oracle(
        ctx: &ExecContext,
        str: *const ::core::ffi::c_char,
        name: *const ::core::ffi::c_char,
    ) {
        let err: *const ::core::ffi::c_char = strerror(*__errno_location());
        error(
            ctx,
            null::<Floc>(),
            0,
            c"%s%s: %s".as_ptr(),
            &[FmtArg::Str(str), FmtArg::Str(name), FmtArg::Str(err)],
        );
    }

    #[test]
    fn errno_text_matches_oracle() {
        for code in 0..=134 {
            // SAFETY: `__errno_location` points at this thread's errno, and
            // `strerror` returns a valid NUL-terminated string.
            let want = unsafe {
                *__errno_location() = code;
                CStr::from_ptr(strerror(*__errno_location())).to_owned()
            };
            // SAFETY: as above.
            unsafe { *__errno_location() = code };
            assert_eq!(super::last_errno_text(), want, "errno {code}");
        }
    }

    #[test]
    fn both_report_without_crashing() {
        let ctx = ExecContext::default();
        // SAFETY: all strings are NUL-terminated literals; errno is ours.
        unsafe {
            *__errno_location() = libc::ENOENT;
            super::perror_with_name(&ctx, c"unlink: ".as_ptr(), c"nofile".as_ptr());
            *__errno_location() = libc::ENOENT;
            perror_with_name_unsafe_oracle(&ctx, c"unlink: ".as_ptr(), c"nofile".as_ptr());
        }
    }
}

#[cfg(test)]
pub(crate) mod vformat_into_oracle {
    //! The pre-cleanup `vformat_into`, kept verbatim as a differential oracle
    //! for the safe `format_into`, which takes the format as bytes and leaves
    //! `%s` pointer conversion to the caller.

    use super::{FmtArg, format_into};

    /// Original raw-pointer formatter.
    ///
    /// # Safety
    /// `fmt` and every non-null `FmtArg::Str` must be valid NUL-terminated
    /// strings.
    pub(crate) unsafe fn vformat_into_unsafe_oracle(
        out: &mut Vec<u8>,
        fmt: *const ::core::ffi::c_char,
        args: &[FmtArg],
    ) {
        let bytes = ::core::ffi::CStr::from_ptr(fmt).to_bytes();
        let mut args = args.iter();
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] != b'%' {
                out.push(bytes[i]);
                i += 1;
                continue;
            }
            i += 1;
            let mut zero_pad = false;
            let mut left = false;
            while i < bytes.len() {
                match bytes[i] {
                    b'0' => zero_pad = true,
                    b'-' => left = true,
                    _ => break,
                }
                i += 1;
            }
            let mut width = 0usize;
            if i < bytes.len() && bytes[i] == b'*' {
                if let Some(FmtArg::Int(n)) = args.next() {
                    width = (*n).max(0) as usize;
                }
                i += 1;
            } else {
                while i < bytes.len() && bytes[i].is_ascii_digit() {
                    width = width * 10 + (bytes[i] - b'0') as usize;
                    i += 1;
                }
            }
            let mut precision: Option<usize> = None;
            if i < bytes.len() && bytes[i] == b'.' {
                i += 1;
                if i < bytes.len() && bytes[i] == b'*' {
                    if let Some(FmtArg::Int(n)) = args.next() {
                        precision = Some((*n).max(0) as usize);
                    }
                    i += 1;
                } else {
                    let mut p = 0usize;
                    while i < bytes.len() && bytes[i].is_ascii_digit() {
                        p = p * 10 + (bytes[i] - b'0') as usize;
                        i += 1;
                    }
                    precision = Some(p);
                }
            }
            while i < bytes.len() && matches!(bytes[i], b'l' | b'h' | b'z') {
                i += 1;
            }
            if i >= bytes.len() {
                break;
            }
            let conv = bytes[i];
            i += 1;
            let piece: Vec<u8> = match conv {
                b'%' => vec![b'%'],
                b's' => {
                    let p = match args.next() {
                        Some(FmtArg::Str(p)) => *p,
                        _ => ::core::ptr::null(),
                    };
                    let mut v = if p.is_null() {
                        b"(null)".to_vec()
                    } else {
                        ::core::ffi::CStr::from_ptr(p).to_bytes().to_vec()
                    };
                    if let Some(prec) = precision {
                        v.truncate(prec);
                    }
                    v
                }
                b'd' | b'i' => {
                    let n = match args.next() {
                        Some(FmtArg::Int(n)) => *n,
                        Some(FmtArg::Uint(n)) => *n as i64,
                        _ => 0,
                    };
                    n.to_string().into_bytes()
                }
                b'u' => {
                    let n = match args.next() {
                        Some(FmtArg::Uint(n)) => *n,
                        Some(FmtArg::Int(n)) => *n as u64,
                        _ => 0,
                    };
                    n.to_string().into_bytes()
                }
                b'x' => {
                    let n = match args.next() {
                        Some(FmtArg::Uint(n)) => *n,
                        Some(FmtArg::Int(n)) => *n as u64,
                        _ => 0,
                    };
                    format!("{:x}", n).into_bytes()
                }
                b'c' => {
                    let n = match args.next() {
                        Some(FmtArg::Int(n)) => *n,
                        Some(FmtArg::Uint(n)) => *n as i64,
                        _ => 0,
                    };
                    vec![n as u8]
                }
                b'p' => {
                    let p = match args.next() {
                        Some(FmtArg::Ptr(p)) => *p as usize,
                        Some(FmtArg::Str(p)) => *p as usize,
                        _ => 0,
                    };
                    format!("0x{:x}", p).into_bytes()
                }
                other => {
                    out.push(b'%');
                    vec![other]
                }
            };
            if piece.len() < width {
                let pad = width - piece.len();
                if left {
                    out.extend_from_slice(&piece);
                    out.extend(::core::iter::repeat(b' ').take(pad));
                } else {
                    let fill = if zero_pad { b'0' } else { b' ' };
                    out.extend(::core::iter::repeat(fill).take(pad));
                    out.extend_from_slice(&piece);
                }
            } else {
                out.extend_from_slice(&piece);
            }
        }
    }

    /// The safe formatter renders every conversion, flag, width, precision
    /// and length modifier byte-for-byte like the preserved original.
    #[test]
    fn format_into_matches_unsafe_oracle() {
        let word = c"hello";
        let empty = c"";
        let null: *const ::core::ffi::c_char = ::core::ptr::null();
        let cases: &[(&::core::ffi::CStr, &[FmtArg])] = &[
            (c"plain text, no conversions", &[]),
            (
                c"%s|%s|%s",
                &[
                    FmtArg::Str(word.as_ptr()),
                    FmtArg::Str(empty.as_ptr()),
                    FmtArg::Str(null),
                ],
            ),
            (
                c"[%8s][%-8s][%.3s][%*s][%.*s]",
                &[
                    FmtArg::Str(word.as_ptr()),
                    FmtArg::Str(word.as_ptr()),
                    FmtArg::Str(word.as_ptr()),
                    FmtArg::Int(7),
                    FmtArg::Str(word.as_ptr()),
                    FmtArg::Int(2),
                    FmtArg::Str(word.as_ptr()),
                ],
            ),
            (
                c"%d %i %ld %lld %zu %hu",
                &[
                    FmtArg::Int(-42),
                    FmtArg::Uint(7),
                    FmtArg::Int(i64::MIN),
                    FmtArg::Int(i64::MAX),
                    FmtArg::Uint(u64::MAX),
                    FmtArg::Int(-1),
                ],
            ),
            (
                c"%05d|%-5d|%x|%08x|%c%c",
                &[
                    FmtArg::Int(42),
                    FmtArg::Int(42),
                    FmtArg::Uint(0xbeef),
                    FmtArg::Int(255),
                    FmtArg::Int(i64::from(b'A')),
                    FmtArg::Uint(u64::from(b'z')),
                ],
            ),
            (
                c"%p %p %%",
                &[
                    FmtArg::Ptr(word.as_ptr().cast()),
                    FmtArg::Str(word.as_ptr()),
                ],
            ),
            (c"%q unknown, missing %s %d, trailing %", &[]),
            (
                c"%*d|%.*s",
                &[
                    FmtArg::Int(-3),
                    FmtArg::Int(5),
                    FmtArg::Int(-1),
                    FmtArg::Str(word.as_ptr()),
                ],
            ),
        ];
        for (fmt, args) in cases {
            let mut safe = b"pre:".to_vec();
            format_into(&mut safe, fmt.to_bytes(), args, |p| {
                // SAFETY: every non-null `Str` above points at a `c"..."` literal.
                unsafe { ::core::ffi::CStr::from_ptr(p) }
            });
            let mut oracle = b"pre:".to_vec();
            // SAFETY: as above; `fmt` is a `c"..."` literal.
            unsafe { vformat_into_unsafe_oracle(&mut oracle, fmt.as_ptr(), args) };
            assert_eq!(
                String::from_utf8_lossy(&safe),
                String::from_utf8_lossy(&oracle),
                "{fmt:?}"
            );
        }
    }
}
