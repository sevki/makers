//! Directory-contents cache: remembers which files exist in each
//! directory (keyed by device/inode so symlinked paths share an entry)
//! plus "impossible" targets that make tried and failed to build, and
//! serves glob() from the cache via [`dir_setup_glob`].
//!
//! Port of `dir.c`.

pub use crate::ffi_types::{__ino_t, __off_t, __size_t, dev_t, ino_t, size_t, time_t};
use crate::{
    entry::db_level,
    floc::Floc,
    output::{FmtArg, fatal_err},
    strcache::strcache_add_bytes,
};

use {
    ::core::{
        ffi::{c_char, c_long, c_uchar, c_ushort, c_void},
        ptr::{null, null_mut},
    },
    rustc_hash::FxHashMap,
};

pub use crate::sys_stat::{stat, timespec};

extern "C" {
    fn stat(file: *const c_char, buf: *mut stat) -> i32;
    fn lstat(file: *const c_char, buf: *mut stat) -> i32;
}

/// `glob_t` as laid out by gnulib's glob with `GLOB_ALTDIRFUNC` support;
/// only the callback fields matter to [`dir_setup_glob`].
#[derive(Copy, Clone)]
#[repr(C)]
pub struct glob_t {
    pub gl_pathc: __size_t,
    pub gl_pathv: *mut *mut c_char,
    pub gl_offs: __size_t,
    pub gl_flags: i32,
    pub gl_closedir: Option<unsafe extern "C" fn(*mut c_void)>,
    pub gl_readdir: Option<unsafe extern "C" fn(*mut c_void) -> *mut dirent>,
    pub gl_opendir: Option<unsafe extern "C" fn(*const c_char) -> *mut c_void>,
    pub gl_lstat: Option<unsafe extern "C" fn(*const c_char, *mut stat) -> i32>,
    pub gl_stat: Option<unsafe extern "C" fn(*const c_char, *mut stat) -> i32>,
}

/// `struct dirent` layout handed back to glob by [`read_dirstream`]; the
/// name is truncated/extended to the actual length, so this header is
/// what counts.
#[derive(Copy, Clone, Debug)]
#[repr(C)]
pub struct dirent {
    pub d_ino: __ino_t,
    pub d_off: __off_t,
    pub d_reclen: c_ushort,
    pub d_type: c_uchar,
    pub d_name: [c_char; 256],
}

/// An all-zero [`dirent`], the filler [`read_dirstream`]'s scratch buffer grows
/// with.
pub(crate) const EMPTY_DIRENT: dirent = dirent {
    d_ino: 0,
    d_off: 0,
    d_reclen: 0,
    d_type: 0,
    d_name: [0; 256],
};

/// A directory name; `contents` points to the dev/ino-keyed cache entry
/// shared by every name for the same directory.
#[derive(Copy, Clone)]
#[repr(C)]
pub struct directory {
    pub name: *const c_char,
    /// `Options::command_count` when this name was last stat'd (used only when the
    /// directory could not be stat'd, so there is no `contents`).
    pub counter: u64,
    pub contents: *mut DirectoryContents,
}

/// One cached directory entry: the file's type plus whether it is an
/// "impossible" target (make tried and failed to build it). The name is the
/// [`DirectoryContents::dirfiles`] map key, so it is not stored here.
///
/// `kind` is only ever a hint handed on to glob (see [`read_dirstream`]),
/// which stats for itself when it is absent; `None` is therefore always safe.
#[derive(Copy, Clone, Debug)]
pub struct DirFileEntry {
    pub kind: Option<crate::fs::FileKind>,
    pub impossible: bool,
}

/// How a directory's cached contents are keyed.
///
/// Two names for one directory should share a single cache entry, which the
/// device/inode pair gives us wherever the platform reports one. Where it
/// does not (wasm — see [`crate::fs::file_id`]) the directory's own name
/// stands in: still correct, just unable to notice that `a/../b` and `b` are
/// the same directory and so caching each separately.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum DirKey {
    Id(crate::fs::FileId),
    Path(Box<[u8]>),
}

/// The actual cached contents of a directory, keyed by device and inode.
///
/// `dirfiles` is an idiomatic [`FxHashMap`] from a directory entry's name bytes
/// (no NUL) to its [`DirFileEntry`], replacing the c2rust FFI `HashTable` and
/// its `dirfile_hash_*` callbacks. `None` means the directory could not be
/// opened (the former null `ht_vec`); `Some` (even empty) means it was.
pub struct DirectoryContents {
    /// What this entry is keyed by in the contents table, kept for `-p`
    /// output. `None` for the standalone entry `file_impossible` builds for
    /// a directory that could not be stat'd, which is in no table.
    pub key: Option<DirKey>,
    pub dirfiles: Option<FxHashMap<Box<[u8]>, DirFileEntry>>,
    /// `Options::command_count` when the contents were last read.
    pub counter: u64,
    /// Open stream while the directory is still being read lazily.
    ///
    /// [`crate::fs::ReadDir`] is the same lazy, handle-holding cursor `DIR*`
    /// was — it yields one entry per `next()` and closes on drop — so the
    /// incremental read and the [`MAX_OPEN_DIRECTORIES`] throttle survive the
    /// move off libc unchanged. On wasm it is backed by `fd_readdir`.
    pub dirstream: Option<crate::fs::ReadDir>,
}

/// Glob cursor handed out by `open_dirstream`: an owned snapshot of the
/// directory's non-impossible entries (name + `d_type`) taken once when the
/// stream opens, plus the index of the next one to yield. Snapshotting keeps
/// `read_dirstream` O(1) per call (O(N) total) instead of re-walking the cache
/// map every call, and decouples the cursor from the cache's lifetime. It is
/// `Box`-allocated and freed by [`close_dirstream`] (not libc `free`), so it
/// can own heap data.
pub struct DirStream {
    pub entries: Vec<(Box<[u8]>, Option<crate::fs::FileKind>)>,
    pub index: usize,
}

/// `d_type` value for a cached entry's kind.
///
/// These are the `DT_*` constants from `<dirent.h>`, which exist here only
/// because the C glob reads them out of the `dirent` we synthesize; they are
/// an ABI detail of that one call, not something the cache reasons about.
/// `DT_UNKNOWN` is always a safe answer — it just makes glob stat the name
/// itself — so an unknown kind maps to it.
fn d_type_of(kind: Option<crate::fs::FileKind>) -> c_uchar {
    const DT_UNKNOWN: c_uchar = 0;
    const DT_DIR: c_uchar = 4;
    const DT_REG: c_uchar = 8;
    const DT_LNK: c_uchar = 10;
    match kind {
        Some(crate::fs::FileKind::Dir) => DT_DIR,
        Some(crate::fs::FileKind::File) => DT_REG,
        Some(crate::fs::FileKind::Symlink) => DT_LNK,
        Some(crate::fs::FileKind::Other) | None => DT_UNKNOWN,
    }
}

/// `DB_VERBOSE`: `-d`-style debug output enabled in `db_level`.
const DB_VERBOSE: i32 = 0x2;

pub const MAX_OPEN_DIRECTORIES: u32 = 10;

/// Forget everything cached about `dc`, closing its stream if open.
fn clear_directory_contents(ctx: &crate::execctx::ExecContext, dc: &mut DirectoryContents) {
    dc.counter = 0;
    if dc.dirstream.take().is_some() {
        // Dropping the `ReadDir` closes the underlying handle.
        ctx.open_directories.set(ctx.open_directories.get() - 1);
    }
    // Drop any cached entries; the next `find_directory` reopens the stream
    // and installs a fresh map.
    dc.dirfiles = None;
}

/// Look up (or create) the cache entry for directory `name`, refreshing
/// it when a new command has run since it was cached.
///
/// Returns a copy of the entry, which stays in `ctx.directories` keyed by
/// `name`'s bytes; modify it through that table.
pub fn find_directory(
    ctx: &crate::execctx::ExecContext,
    name: &::core::ffi::CStr,
) -> Result<directory, crate::build_result::BuildError> {
    use ::std::collections::hash_map::Entry;

    let name_bytes = name.to_bytes();
    let command_count = crate::entry::opt_command_count(ctx);
    // Look the directory up by its name bytes in the `FxHashMap` cache on the
    // context. Both tables stay borrowed until the entry is fully refreshed.
    let mut table = ctx.directories.0.borrow_mut();
    let dir: &mut directory = match table.entry(Box::from(name_bytes)) {
        Entry::Occupied(slot) => {
            let dir = slot.into_mut();
            // SAFETY: a non-null `contents` points at a boxed `DirectoryContents`
            // held by `ctx.directory_contents` (or leaked for the run by
            // `impossible_contents`); it is never freed, and no other reference
            // to it is live while this entry is refreshed.
            let contents = unsafe { dir.contents.as_mut() };
            // Cache hit: still valid unless a command has run since. Prefer the
            // shared contents counter: another name for the same directory may
            // have refreshed it already this command.
            let ctr = contents.as_ref().map_or(dir.counter, |dc| dc.counter);
            if ctr == command_count {
                return Ok(**dir);
            }
            if DB_VERBOSE & db_level(ctx) != 0 {
                crate::output::trace_parts(&[
                    b"Directory ",
                    name_bytes,
                    b" cache invalidated (count ",
                    ctr.to_string().as_bytes(),
                    b" != command ",
                    command_count.to_string().as_bytes(),
                    b")\n",
                ]);
            }
            if let Some(dc) = contents {
                clear_directory_contents(ctx, dc);
            }
            dir
        }
        Entry::Vacant(slot) => slot.insert(Box::new(directory {
            name: strcache_add_bytes(ctx, name_bytes),
            counter: 0,
            contents: null_mut(),
        })),
    };
    dir.contents = null_mut();
    dir.counter = command_count;

    let dirpath = crate::fs::path(name_bytes);
    let Ok(meta) = crate::fs::metadata(dirpath) else {
        // Couldn't stat the directory; leave a contents-less entry.
        return Ok(*dir);
    };

    // Directory contents are shared across names via the file-identity key,
    // held in the `FxHashMap` cache on the context.
    let key = match meta.id() {
        Some(id) => DirKey::Id(id),
        None => DirKey::Path(Box::from(name_bytes)),
    };
    let mut contents_table = ctx.directory_contents.0.borrow_mut();
    let dc: &mut DirectoryContents = contents_table.entry(key.clone()).or_insert_with(|| {
        // Freshly created, matching the former `xcalloc`: no file map yet
        // (`None`), no open stream, zero `counter`.
        Box::new(DirectoryContents {
            key: Some(key),
            dirfiles: None,
            counter: 0,
            dirstream: None,
        })
    });

    let mut read_now = false;
    if dc.counter != command_count {
        if dc.counter != 0 {
            clear_directory_contents(ctx, dc);
        }
        dc.counter = command_count;
        dc.dirstream = crate::fs::open_dir(dirpath).ok();
        if dc.dirstream.is_none() {
            // Unreadable: cache that fact with no file map.
            dc.dirfiles = None;
        } else {
            dc.dirfiles = Some(FxHashMap::default());
            ctx.open_directories.set(ctx.open_directories.get() + 1);
            // Too many streams open: read this one to completion now.
            read_now = ctx.open_directories.get() == MAX_OPEN_DIRECTORIES;
        }
    }
    // The `Box` keeps the contents at a stable heap address across later map
    // inserts/rehashes, so this pointer (also handed to the glob dirstream)
    // stays valid for the run.
    dir.contents = ::core::ptr::from_mut(dc);
    let found = *dir;
    drop(contents_table);
    drop(table);

    if !read_now {
        return Ok(found);
    }
    // SAFETY: `found.contents` was just pointed at a live boxed entry of
    // `ctx.directory_contents`, no table borrow is held, and a null filename
    // reads to the end. `map` rather than `?`: the entry is fully built
    // either way, so the read's verdict is threaded out unchanged.
    unsafe { dir_contents_file_exists_p(ctx, &found, null()) }.map(|_| found)
}

/// Does `filename` exist in `dir`? Reads the directory incrementally,
/// caching every entry seen; a null `filename` reads to the end.
unsafe fn dir_contents_file_exists_p(
    ctx: &crate::execctx::ExecContext,
    dir: &directory,
    filename: *const c_char,
) -> Result<i32, crate::build_result::BuildError> {
    let Some(dc) = dir.contents.as_mut() else {
        // The directory could not be stat'd.
        return Ok(0);
    };
    if dc.dirfiles.is_none() {
        // The directory could not be opened.
        return Ok(0);
    }

    if !filename.is_null() {
        let key = ::core::ffi::CStr::from_ptr(filename).to_bytes();
        if key.is_empty() {
            // Checking for the directory itself; it exists.
            return Ok(1);
        }
        if let Some(entry) = dc.dirfiles.as_ref().and_then(|m| m.get(key)) {
            return Ok((!entry.impossible) as i32);
        }
        // `.` and `..` are present in every directory that opened, but a Rust
        // directory iterator — like the `fd_readdir` beneath it on wasm —
        // does not list them, where C's `readdir` did and so cached them.
        // Answer for them directly rather than seeding fake cache entries.
        // Placed after the map lookup so an explicit `impossible` marker on
        // either name still wins.
        if dc.dirfiles.is_some() && (key == b"." || key == b"..") {
            return Ok(1);
        }
    }

    if dc.dirstream.is_none() {
        // The directory has been read in full and the name wasn't there.
        return Ok(0);
    }

    // Keep reading entries (caching each one) until we hit the name or
    // exhaust the directory. The stream is re-borrowed each turn so the
    // cache map can be updated inside the loop.
    loop {
        let Some(next) = dc
            .dirstream
            .as_mut()
            .expect("dirstream is Some while reading")
            .next()
        else {
            break;
        };
        let entry = match next {
            Ok(e) => e,
            Err(e) => {
                // The scan is abandoned mid-directory: the stream stays open
                // and cached entries stay cached, exactly as they were before
                // this failure, so a later scan of the same directory resumes
                // where this one stopped.
                let msg = ::std::ffi::CString::new(e.to_string())
                    .unwrap_or_else(|_| c"read error".to_owned());
                return Err(fatal_err(
                    ctx,
                    null::<Floc>(),
                    0,
                    c"readdir %s: %s".as_ptr(),
                    &[FmtArg::Str(dir.name), FmtArg::Str(msg.as_ptr())],
                ));
            }
        };

        let name = entry.name;
        // Insert (overwriting), matching the C `hash_insert_at`: actually seeing
        // the file during a scan clears any stale `impossible` marker a prior
        // `file_impossible` recorded for the same name.
        dc.dirfiles
            .as_mut()
            .expect("dirfiles is Some when reading")
            .insert(
                Box::from(name.as_slice()),
                DirFileEntry {
                    kind: entry.kind,
                    impossible: false,
                },
            );
        // Early exit once we have cached the name we were asked about.
        if !filename.is_null() && name == ::core::ffi::CStr::from_ptr(filename).to_bytes() {
            return Ok(1);
        }
    }

    // Reached the end of the directory: the stream is exhausted, and dropping
    // it closes the handle.
    if dc.dirstream.take().is_some() {
        ctx.open_directories.set(ctx.open_directories.get() - 1);
    }
    Ok(0)
}

/// Does `filename` exist in directory `dirname`?
///
/// # Safety
///
/// Both must be NUL-terminated; the directory tables must be initialized.
pub unsafe fn dir_file_exists_p(
    ctx: &crate::execctx::ExecContext,
    dirname: *const c_char,
    filename: *const c_char,
) -> Result<i32, crate::build_result::BuildError> {
    // `and_then` rather than `?`: the lookup's verdict is the whole function,
    // so threading it through keeps this frame branch-free.
    find_directory(ctx, ::core::ffi::CStr::from_ptr(dirname))
        .and_then(|d| dir_contents_file_exists_p(ctx, &d, filename))
}

/// Compute how `name` splits at its final slash.
///
/// Returns `(dirname, base_offset)` where `dirname` is the directory part as
/// a NUL-terminated byte buffer (a lone leading slash becomes `/`) and the
/// basename begins at `name[base_offset]`. Returns `None` when there is no
/// slash. Pure: operates purely on the byte view, with no pointer state.
fn split_dir_parts(name: &[u8]) -> Option<(Vec<u8>, usize)> {
    let slash = name.iter().rposition(|&b| b == b'/')?;
    let mut dirname = if slash == 0 {
        b"/".to_vec()
    } else {
        name[..slash].to_vec()
    };
    dirname.push(0);
    Some((dirname, slash + 1))
}

/// Split `name` at its final slash, returning the owned NUL-terminated
/// `dirname` buffer and the basename as a `&CStr` borrowed from `name`.
/// `None` when `name` has no slash.
fn split_dir(name: &::core::ffi::CStr) -> Option<(Vec<u8>, &::core::ffi::CStr)> {
    let (dirname, base_off) = split_dir_parts(name.to_bytes())?;
    // The basename runs from `base_off` to `name`'s own terminator, so the tail
    // of `to_bytes_with_nul` is itself a valid NUL-terminated C string (a `&CStr`
    // borrowing `name`) — no pointer arithmetic needed.
    let base = ::core::ffi::CStr::from_bytes_with_nul(&name.to_bytes_with_nul()[base_off..])
        .expect("base_off indexes within name, whose only NUL is its terminator");
    Some((dirname, base))
}

/// Does file `name` (with optional directory part) exist?
///
/// An `archive(member)` reference exists when the member has a date; any
/// other name is looked up in the directory cache of its directory part
/// (`.` when it has none).
///
/// # Safety
///
/// `name` must be NUL-terminated; the directory tables must be
/// initialized.
pub unsafe fn file_exists_p(
    ctx: &crate::execctx::ExecContext,
    name: *const c_char,
) -> Result<i32, crate::build_result::BuildError> {
    let name = ::core::ffi::CStr::from_ptr(name);
    // `and_then` rather than `?`: the classification's verdict feeds straight
    // into the arm choice, so the seam costs this frame no decision point.
    crate::ar::ar_name_err(ctx, name).and_then(|is_ar| {
        if is_ar {
            return crate::ar::ar_member_date(ctx, name.as_ptr()).map(|date| i32::from(date != -1));
        }
        // A plain path: look it up in the cache of its directory part.
        // `split` owns the dirname buffer, so it must outlive the pointer below.
        let split = split_dir(name);
        let (dirname, base) = match &split {
            None => (c".".as_ptr(), name),
            Some((dirname, base)) => (dirname.as_ptr().cast::<c_char>(), *base),
        };
        dir_file_exists_p(ctx, dirname, base.as_ptr())
    })
}

/// Split `filename` at its final slash, look the directory part up, and
/// return its cached contents — creating a standalone entry when the
/// directory has none — alongside the base name. Split out of
/// [`file_impossible`] so that function needs no raw-pointer access.
///
/// # Safety
/// The directory tables must be initialized. The returned contents borrow
/// is backed by the context's directory cache, which is never freed, and
/// must not be held across another access to the same entry.
unsafe fn impossible_contents<'a, 'n>(
    ctx: &crate::execctx::ExecContext,
    filename: &'n ::core::ffi::CStr,
) -> Result<(&'a mut DirectoryContents, &'n ::core::ffi::CStr), crate::build_result::BuildError> {
    let (mut contents, base) = split_for_contents(ctx, filename)?;
    if contents.is_null() {
        // The directory was never stat'd or couldn't be; create a standalone
        // contents entry just to hold impossible names. It is not in the
        // dev/ino table (there is no stat to key it by), so leak it like the
        // former `xcalloc` did — the cache lives for the whole run.
        //
        // `split_for_contents` just ran `find_directory`, which always leaves
        // an entry keyed by the dirname's bytes (no NUL) in `ctx.directories`,
        // so reach it through the table instead of a raw `directory` pointer.
        let split = split_dir(filename);
        let key = split
            .as_ref()
            .and_then(|(dirname, _)| dirname.split_last())
            .map_or(&b"."[..], |(_nul, bytes)| bytes);
        let mut table = ctx.directories.0.borrow_mut();
        let dir = table
            .get_mut(key)
            .expect("find_directory caches every name it looks up");
        contents = Box::into_raw(Box::new(DirectoryContents {
            key: None,
            dirfiles: None,
            counter: 0,
            dirstream: None,
        }));
        dir.contents = contents;
    }
    Ok((&mut *contents, base))
}

/// Record that `filename` is an impossible target: make tried to build it
/// and couldn't, so don't consider it again this command.
pub fn file_impossible(
    ctx: &crate::execctx::ExecContext,
    filename: &::core::ffi::CStr,
) -> Result<(), crate::build_result::BuildError> {
    // SAFETY: the directory tables live on `ctx`, and `dc` is used only for
    // the single insert below, before any other directory-cache access.
    let (dc, base) = unsafe { impossible_contents(ctx, filename) }?;
    // First record wins, matching the FFI table's no-replace insert: an
    // existing (real) entry for this name is left untouched.
    dc.dirfiles
        .get_or_insert_with(FxHashMap::default)
        .entry(Box::from(base.to_bytes()))
        .or_insert(DirFileEntry {
            kind: None,
            impossible: true,
        });
    Ok(())
}

/// The cached contents of directory `name`, or null when it has none. Split
/// out of [`file_impossible_p`] so both arms share one lookup.
fn dir_contents_of(
    ctx: &crate::execctx::ExecContext,
    name: &::core::ffi::CStr,
) -> Result<*mut DirectoryContents, crate::build_result::BuildError> {
    find_directory(ctx, name).map(|d| d.contents)
}

/// Has `filename` been recorded as impossible?
///
/// # Safety
///
/// `filename` must be NUL-terminated; the directory tables must be
/// initialized.
pub unsafe fn file_impossible_p(
    ctx: &crate::execctx::ExecContext,
    filename: *const c_char,
) -> Result<i32, crate::build_result::BuildError> {
    // `and_then` rather than `?`: the lookup's verdict is the whole function,
    // so threading it through keeps this frame branch-free.
    split_for_contents(ctx, ::core::ffi::CStr::from_ptr(filename))
        .map(|(dir, base)| impossible_flag(dir, base.as_ptr()))
}

/// Split `filename` at its final slash and return the directory part's cached
/// contents (null when it has none) alongside the base name. Split out of
/// [`file_impossible_p`] so both arms share one lookup.
fn split_for_contents<'n>(
    ctx: &crate::execctx::ExecContext,
    filename: &'n ::core::ffi::CStr,
) -> Result<(*mut DirectoryContents, &'n ::core::ffi::CStr), crate::build_result::BuildError> {
    // `split` owns the dirname buffer, so it must outlive the lookup below.
    let split = split_dir(filename);
    let (dirname, base) = match &split {
        None => (c".", filename),
        Some((dirname, base)) => (
            ::core::ffi::CStr::from_bytes_with_nul(dirname)
                .expect("split_dir NUL-terminates dirname exactly once"),
            *base,
        ),
    };
    dir_contents_of(ctx, dirname).map(|d| (d, base))
}

/// Is `filename` marked impossible in `dir`'s cached contents?
///
/// # Safety
/// `dir` must be null or a live contents entry; `filename` NUL-terminated.
unsafe fn impossible_flag(dir: *mut DirectoryContents, filename: *const c_char) -> i32 {
    let Some(dir) = dir.as_mut() else { return 0 };
    let key = ::core::ffi::CStr::from_ptr(filename).to_bytes();
    match dir.dirfiles.as_ref().and_then(|m| m.get(key)) {
        Some(entry) => entry.impossible as i32,
        None => 0,
    }
}

/// Return the canonical (interned) name for directory `dir`.
///
/// # Safety
///
/// `dir` must be NUL-terminated; the directory tables must be
/// initialized.
pub unsafe fn dir_name(
    ctx: &crate::execctx::ExecContext,
    dir: *const c_char,
) -> Result<*const c_char, crate::build_result::BuildError> {
    find_directory(ctx, ::core::ffi::CStr::from_ptr(dir)).map(|d| d.name)
}

/// Append `n`, or `zero_word` when `n` is zero (the "No files" / "no
/// impossibilities" phrasing in the data base dump).
fn push_count(out: &mut Vec<u8>, n: usize, zero_word: &[u8]) {
    if n == 0 {
        out.extend_from_slice(zero_word);
    } else {
        out.extend_from_slice(n.to_string().as_bytes());
    }
}

/// Render a directory's cache key for `make -p`, as GNU make's
/// " (device N, inode M)".
///
/// Empty where the platform reports no file identity (wasm): the key is then
/// the directory name the caller has already printed, so there is nothing
/// further to say about it.
fn describe_key(key: Option<&DirKey>) -> Vec<u8> {
    let Some(DirKey::Id(id)) = key else {
        return Vec::new();
    };
    let mut out = b" (device ".to_vec();
    out.extend_from_slice((id.dev as c_long).to_string().as_bytes());
    out.extend_from_slice(b", inode ");
    out.extend_from_slice((id.ino as c_long).to_string().as_bytes());
    out.push(b')');
    out
}

/// Print the directory cache for `make -p`.
pub fn print_dir_data_base(ctx: &crate::execctx::ExecContext) {
    crate::output::trace_out(&dir_data_base(ctx));
}

/// Render the directory cache dump that [`print_dir_data_base`] prints.
fn dir_data_base(ctx: &crate::execctx::ExecContext) -> Vec<u8> {
    let mut out = b"\n# Directories\n\n".to_vec();
    let mut files = 0;
    let mut impossible = 0;
    // Borrow the name-keyed table; it is not mutated while printing. Each
    // entry is keyed by its own name bytes (the same bytes `directory::name`
    // interns), so the key stands in for reading the C string.
    let table = ctx.directories.0.borrow();
    for (name, dir) in table.iter() {
        out.extend_from_slice(b"# ");
        out.extend_from_slice(name);
        // SAFETY: a non-null `contents` points at a boxed `DirectoryContents`
        // held by `ctx.directory_contents` (or leaked for the run by
        // `impossible_contents`); it is never freed, and nothing mutates it
        // while the dump is rendered.
        let Some(dc) = (unsafe { dir.contents.as_ref() }) else {
            out.extend_from_slice(b": could not be stat'd.\n");
            continue;
        };
        out.extend_from_slice(&describe_key(dc.key.as_ref()));
        let Some(dirfiles) = dc.dirfiles.as_ref() else {
            out.extend_from_slice(b": could not be opened.\n");
            continue;
        };

        let im = dirfiles.values().filter(|entry| entry.impossible).count();
        let f = dirfiles.len() - im;
        out.extend_from_slice(b": ");
        push_count(&mut out, f, b"No");
        out.extend_from_slice(b" files, ");
        push_count(&mut out, im, b"no");
        out.extend_from_slice(b" impossibilities");
        out.extend_from_slice(if dc.dirstream.is_none() {
            b".\n"
        } else {
            b" so far.\n"
        });
        files += f;
        impossible += im;
    }

    out.extend_from_slice(b"\n# ");
    push_count(&mut out, files, b"No");
    out.extend_from_slice(b" files, ");
    push_count(&mut out, impossible, b"no");
    out.extend_from_slice(b" impossibilities in ");
    out.extend_from_slice(table.len().to_string().as_bytes());
    out.extend_from_slice(b" directories.\n");
    out
}

/// glob `opendir` callback: position a cursor over the cached contents of
/// `directory`, reading it to completion first.
///
/// Registered as `glob_t::gl_opendir` by [`dir_setup_glob`] and called by the C
/// `glob` (with `GLOB_ALTDIRFUNC`) through that pointer, so it must be a C-ABI
/// function.
extern "C" fn open_dirstream(directory: *const c_char) -> *mut c_void {
    // This is a glob `gl_opendir` callback invoked by the C glob machinery; its
    // C-ABI signature cannot carry the owned `ExecContext`. The directory cache
    // it populates lives on that context, so we reach the live per-run context
    // through the `CTX_PTR` borrow channel (installed for the extent of
    // `main_0`), exactly as `with_options` does for `Options`.
    // `open_dirstream` returns `*mut c_void` to a C caller: there is no Rust
    // frame between here and the glob machinery to carry a `Result`, so the
    // whole body's verdict bridges once, here, rather than at each fallible
    // call inside it. This is the one site in this cone that keeps bridging
    // (#432 Phase B, #539).
    crate::entry::with_exec_context(|ctx| {
        // SAFETY: glob passes `gl_opendir` the NUL-terminated name of the
        // directory it is about to scan.
        unsafe { open_dirstream_cached(ctx, directory) }
    })
    .unwrap_or_else(|e| crate::output::exit_on_err(e))
    // Hand ownership to glob; `close_dirstream` reclaims it with `Box::from_raw`.
    .map_or(null_mut(), |ds| Box::into_raw(ds).cast())
}

/// The body of [`open_dirstream`], with the fallible directory-cache reads
/// left propagating so the callback's C boundary is the only bridge.
///
/// Returns `None` when the directory could not be stat'd or opened; otherwise
/// a snapshot [`DirStream`] over its fully read contents.
///
/// # Safety
/// As [`open_dirstream`]: `directory` must be NUL-terminated.
unsafe fn open_dirstream_cached(
    ctx: &crate::execctx::ExecContext,
    directory: *const c_char,
) -> Result<Option<Box<DirStream>>, crate::build_result::BuildError> {
    // Look the directory up and read it all in now so the cache is complete.
    // The read is a no-op when the directory could not be stat'd (no
    // contents) or opened (no file map), and never changes which holds.
    dir_file_exists_p(ctx, directory, null())?;
    // The entry was just validated for this command, so this second lookup
    // is a pure cache hit returning the same contents.
    let contents = dir_contents_of(ctx, ::core::ffi::CStr::from_ptr(directory))?;
    let Some(dirfiles) = contents.as_ref().and_then(|dc| dc.dirfiles.as_ref()) else {
        return Ok(None);
    };

    // Snapshot the non-impossible entries once. The cache is fully read and
    // is not mutated during the glob, so a flat `Vec` lets `read_dirstream`
    // advance in O(1) per call (O(N) total) and frees it from the cache's
    // lifetime.
    let entries = dirfiles
        .iter()
        .filter(|(_, e)| !e.impossible)
        .map(|(name, e)| (name.clone(), e.kind))
        .collect();
    Ok(Some(Box::new(DirStream { entries, index: 0 })))
}

/// glob `readdir` callback: synthesize a `dirent` for the next cached
/// (non-impossible) file.
///
/// Safe to call: the C glob machinery invokes it through a function pointer with
/// a `stream` it obtained from `open_dirstream`, and the pointer work is
/// confined to the inner `unsafe` block. The returned dirent lives in the
/// per-run context's reused scratch buffer that the next call overwrites.
pub extern "C" fn read_dirstream(stream: *mut c_void) -> *mut dirent {
    // The reused dirent scratch buffer (the former process-global `static mut
    // buf`/`bufsz`) lives on the per-run `ExecContext`. This glob `gl_readdir`
    // callback's C-ABI signature cannot carry an `&ExecContext`, so it reaches
    // the live context through the `CTX_PTR` borrow channel, exactly as the
    // sibling `gl_opendir` callback `open_dirstream` does.
    crate::entry::with_exec_context(|ctx| {
        let mut buf = ctx.read_dirstream_buf.borrow_mut();
        // SAFETY: glob only hands back the non-null `stream` `open_dirstream`
        // produced via `Box::into_raw`, live until `close_dirstream`, and does
        // not alias it during this call. `fill_dirent` returns a pointer to
        // `name.len() + 1` writable bytes inside `buf`'s allocation.
        unsafe {
            let ds = stream
                .cast::<DirStream>()
                .as_mut()
                .expect("read_dirstream: null stream");
            let Some((name, kind)) = ds.next_entry() else {
                return null_mut();
            };
            let (d, d_name) = fill_dirent(&mut buf, name.len(), kind);
            let d_name = ::core::slice::from_raw_parts_mut(d_name, name.len() + 1);
            // Copy the name and NUL-terminate it (the snapshot name has no
            // terminator).
            for (dst, &b) in d_name.iter_mut().zip(name.iter().chain([&0])) {
                dst.write(b);
            }
            d
        }
    })
}

impl DirStream {
    /// The next snapshot entry, advancing the cursor; O(1).
    fn next_entry(&mut self) -> Option<(&[u8], Option<crate::fs::FileKind>)> {
        let (name, kind) = self.entries.get(self.index)?;
        self.index += 1;
        Some((name, *kind))
    }
}

/// Size `buf` for a `name_len`-byte name and fill in the `dirent` header.
///
/// Returns the `dirent` (element 0) and a pointer to its `d_name`, both
/// derived from the whole allocation, since a name longer than `d_name` runs
/// past element 0 into the elements grown for it. At least `name_len + 1`
/// bytes are writable from the `d_name` pointer.
fn fill_dirent(
    buf: &mut Vec<dirent>,
    name_len: usize,
    kind: Option<crate::fs::FileKind>,
) -> (*mut dirent, *mut ::core::mem::MaybeUninit<u8>) {
    // Bytes needed: the header plus the name and its NUL (the d_name field's
    // declared 256 bytes are replaced by the real length).
    let sz =
        ::core::mem::size_of::<dirent>() - ::core::mem::size_of::<[c_char; 256]>() + name_len + 1;
    // The buffer is a `Vec<dirent>`, so grow it in whole `dirent`s (which also
    // keeps `dirent`'s alignment); it only ever grows, doubling.
    let needed = sz.div_ceil(::core::mem::size_of::<dirent>());
    if buf.len() < needed {
        let grown = (buf.len() * 2).max(needed);
        buf.resize(grown, EMPTY_DIRENT);
    }
    buf[0].d_ino = 1;
    buf[0].d_type = d_type_of(kind);
    let d = buf.as_mut_ptr();
    let d_name = d
        .cast::<::core::mem::MaybeUninit<u8>>()
        .wrapping_add(::core::mem::offset_of!(dirent, d_name));
    (d, d_name)
}

/// glob `closedir` callback: free the cursor [`open_dirstream`] allocated.
///
/// Replaces the former `gl_closedir = free`: the snapshot owns heap data, so it
/// must be dropped through `Box`, not `free`d as a POD.
///
/// Registered as `glob_t::gl_closedir` by [`dir_setup_glob`], and libc's
/// `glob` (with `GLOB_ALTDIRFUNC`) calls it through that pointer, so it must
/// be a C-ABI function.
extern "C" fn close_dirstream(stream: *mut c_void) {
    if stream.is_null() {
        return;
    }
    // SAFETY: a non-null `stream` was produced by `Box::into_raw` in
    // `open_dirstream`; glob hands each one back here exactly once.
    drop(unsafe { Box::from_raw(stream.cast::<DirStream>()) });
}

/// Point `gl` at the directory cache so glob() reads from it instead of
/// the filesystem.
///
/// # Safety
///
/// `gl` must be a valid `glob_t` matching this layout.
pub unsafe fn dir_setup_glob(gl: *mut glob_t) {
    let gl = gl.as_mut().expect("dir_setup_glob: null glob_t");
    gl.gl_offs = 0;
    gl.gl_opendir = Some(open_dirstream);
    gl.gl_readdir = Some(read_dirstream);
    gl.gl_closedir = Some(close_dirstream);
    gl.gl_lstat = Some(lstat);
    gl.gl_stat = Some(stat);
}

#[cfg(test)]
mod close_dirstream_tests {
    use super::{DirStream, close_dirstream};

    #[test]
    fn null_stream_is_ignored() {
        close_dirstream(::core::ptr::null_mut());
    }

    #[test]
    fn frees_boxed_snapshot() {
        let ds = DirStream {
            entries: vec![(Box::from(&b"a.c"[..]), None)],
            index: 0,
        };
        close_dirstream(Box::into_raw(Box::new(ds)).cast());
    }
}

#[cfg(test)]
mod split_dir_tests {
    use super::split_dir_parts;

    #[test]
    fn no_slash_returns_none() {
        assert_eq!(split_dir_parts(b"foo.c"), None);
        assert_eq!(split_dir_parts(b""), None);
    }

    #[test]
    fn leading_slash_only_becomes_root() {
        // "/foo": the only slash is at index 0, so the dirname is "/".
        assert_eq!(split_dir_parts(b"/foo"), Some((b"/\0".to_vec(), 1)));
    }

    #[test]
    fn nested_path_splits_at_final_slash() {
        // "a/b/c": final slash at index 3, dirname "a/b", base offset 4.
        assert_eq!(split_dir_parts(b"a/b/c"), Some((b"a/b\0".to_vec(), 4)));
    }

    #[test]
    fn trailing_slash_yields_empty_basename_offset() {
        // "dir/": slash at index 3, base offset 4 points at the NUL.
        assert_eq!(split_dir_parts(b"dir/"), Some((b"dir\0".to_vec(), 4)));
    }

    #[test]
    fn absolute_nested_keeps_leading_slash_in_dirname() {
        // "/usr/bin": final slash at index 4, dirname "/usr", base offset 5.
        assert_eq!(split_dir_parts(b"/usr/bin"), Some((b"/usr\0".to_vec(), 5)));
    }

    /// The safe `split_dir` wrapper returns the owned NUL-terminated `dirname`
    /// buffer and the basename as a `&CStr` borrowed from `name` (the former
    /// `name.add(base_off)` pointer), `None` when there is no slash.
    #[test]
    fn split_dir_yields_dirname_buffer_and_borrowed_basename() {
        use super::split_dir;
        assert!(split_dir(c"foo.c").is_none());

        let (dir, base) = split_dir(c"a/b/c").unwrap();
        assert_eq!(dir, b"a/b\0");
        assert_eq!(base.to_bytes(), b"c");

        let (dir, base) = split_dir(c"/foo").unwrap();
        assert_eq!(dir, b"/\0");
        assert_eq!(base.to_bytes(), b"foo");

        // Trailing slash: the basename is the empty string at the terminator.
        let (dir, base) = split_dir(c"dir/").unwrap();
        assert_eq!(dir, b"dir\0");
        assert_eq!(base.to_bytes(), b"");
    }
}

#[cfg(test)]
mod split_dir_unsafe_oracle {
    //! `split_dir` was an `unsafe fn` over `*const c_char`; this keeps the
    //! verbatim c2rust-era pointer implementation as a differential oracle and
    //! asserts the safe `&CStr` version produces the identical dirname buffer
    //! and basename bytes (AGENTS rule 3).
    use {
        super::{split_dir, split_dir_parts},
        ::core::ffi::{CStr, c_char},
    };

    /// Verbatim pre-conversion implementation: returns the owned dirname buffer,
    /// a pointer into it, and the basename via `name.add(base_off)`.
    unsafe fn oracle(name: *const c_char) -> Option<(Vec<u8>, *const c_char, *const c_char)> {
        let (buf, base_off) = split_dir_parts(CStr::from_ptr(name).to_bytes())?;
        let dirname = buf.as_ptr() as *const c_char;
        Some((buf, dirname, name.add(base_off)))
    }

    /// Drive both implementations over `name` and assert identical results.
    fn check(name: &CStr) {
        let safe = split_dir(name);
        // SAFETY: `name` is a valid NUL-terminated C string.
        let oracle_res = unsafe { oracle(name.as_ptr()) };
        match (safe, oracle_res) {
            (None, None) => {}
            (Some((safe_dir, safe_base)), Some((oracle_dir, _dirp, basep))) => {
                assert_eq!(safe_dir, oracle_dir, "dirname for {name:?}");
                // SAFETY: `basep` points into `name`, a valid NUL-terminated string.
                let oracle_base = unsafe { CStr::from_ptr(basep) };
                assert_eq!(
                    safe_base.to_bytes(),
                    oracle_base.to_bytes(),
                    "basename for {name:?}"
                );
            }
            (s, o) => {
                panic!(
                    "split_dir disagreed on {name:?}: safe.is_some()={}, oracle.is_some()={}",
                    s.is_some(),
                    o.is_some()
                )
            }
        }
    }

    #[test]
    fn differential() {
        // No slash (None), nested, root, absolute-nested, and trailing-slash
        // (empty basename at the terminator).
        check(c"foo.c");
        check(c"a/b/c");
        check(c"/foo");
        check(c"/usr/bin");
        check(c"dir/");
        check(c"/");
        check(c"a/b/");
    }
}

#[cfg(test)]
mod file_exists_p_unsafe_oracle {
    //! `file_exists_p` used to dispatch through two helper `unsafe fn`s
    //! (`dir_lookup_exists_p` / `ar_member_exists_p`); they were folded into
    //! the one function. The verbatim pre-fold trio is kept here as a
    //! differential oracle (AGENTS rule 3).
    use {
        super::{dir_file_exists_p, file_exists_p, split_dir},
        crate::execctx::ExecContext,
        ::core::ffi::{CStr, c_char},
    };

    unsafe fn file_exists_p_unsafe_oracle(
        ctx: &ExecContext,
        name: *const c_char,
    ) -> Result<i32, crate::build_result::BuildError> {
        crate::ar::ar_name_err(ctx, ::core::ffi::CStr::from_ptr(name)).and_then(|is_ar| {
            if is_ar {
                ar_member_exists_p(ctx, name)
            } else {
                dir_lookup_exists_p(ctx, name)
            }
        })
    }

    unsafe fn dir_lookup_exists_p(
        ctx: &ExecContext,
        name: *const c_char,
    ) -> Result<i32, crate::build_result::BuildError> {
        match split_dir(::core::ffi::CStr::from_ptr(name)) {
            None => dir_file_exists_p(ctx, c".".as_ptr(), name),
            Some((dirname, base)) => dir_file_exists_p(ctx, dirname.as_ptr().cast(), base.as_ptr()),
        }
    }

    unsafe fn ar_member_exists_p(
        ctx: &ExecContext,
        name: *const c_char,
    ) -> Result<i32, crate::build_result::BuildError> {
        crate::ar::ar_member_date(ctx, name).map(|d| (d != -1) as i32)
    }

    /// Run `name` through the new and the preserved implementation, each on a
    /// fresh context so neither sees the other's directory cache.
    fn check(name: &CStr) -> i32 {
        let (new_ctx, oracle_ctx) = (ExecContext::default(), ExecContext::default());
        // SAFETY: `name` is a valid NUL-terminated C string.
        let new = unsafe { file_exists_p(&new_ctx, name.as_ptr()) }.expect("file_exists_p");
        // SAFETY: as above.
        let oracle =
            unsafe { file_exists_p_unsafe_oracle(&oracle_ctx, name.as_ptr()) }.expect("oracle");
        assert_eq!(new, oracle, "file_exists_p disagreed on {name:?}");
        new
    }

    #[test]
    fn differential() {
        let manifest = env!("CARGO_MANIFEST_DIR");
        let existing = std::ffi::CString::new(format!("{manifest}/Cargo.toml")).unwrap();
        let missing = std::ffi::CString::new(format!("{manifest}/no-such-file.xyz")).unwrap();
        let in_dir = std::ffi::CString::new(format!("{manifest}/src/dir.rs")).unwrap();
        assert_eq!(check(&existing), 1);
        assert_eq!(check(&missing), 0);
        assert_eq!(check(&in_dir), 1);
        // Root-directory split (`/` dirname) and the no-slash `.` lookup.
        check(c"/etc");
        check(c"/no-such-entry-in-root.xyz");
        assert_eq!(check(c"no-such-file-in-cwd.xyz"), 0);
        check(c"Cargo.toml");
        // Archive-member syntax whose archive is missing: member has no date.
        assert_eq!(check(c"no-such-archive.a(member.o)"), 0);
    }
}

#[cfg(test)]
mod print_dir_data_base_unsafe_oracle {
    //! `print_dir_data_base` was an `unsafe fn` reading each entry's name via
    //! `CStr::from_ptr`. The pre-conversion body is kept here as a
    //! differential oracle (AGENTS rule 3); its `crate::output::trace_*` calls
    //! are redirected into a buffer so its output can be compared with
    //! [`dir_data_base`]'s.
    use {
        super::{
            DirectoryContents, describe_key, dir_data_base, directory, file_exists_p,
            file_impossible,
        },
        crate::execctx::ExecContext,
        ::core::ffi::c_uint,
        std::ffi::CString,
    };

    fn print_count(out: &mut Vec<u8>, n: c_uint, zero_word: &[u8]) {
        if n == 0 {
            out.extend_from_slice(zero_word);
        } else {
            out.extend_from_slice(n.to_string().as_bytes());
        }
    }

    unsafe fn print_dir_data_base_unsafe_oracle(ctx: &ExecContext) -> Vec<u8> {
        let mut out = Vec::new();
        let o = &mut out;
        o.extend_from_slice(b"\n# Directories\n\n");

        let mut files: c_uint = 0;
        let mut impossible: c_uint = 0;
        let table = ctx.directories.0.borrow();
        for boxed in table.values() {
            let dir: &directory = boxed;
            if dir.contents.is_null() {
                o.extend_from_slice(b"# ");
                o.extend_from_slice(::core::ffi::CStr::from_ptr(dir.name).to_bytes());
                o.extend_from_slice(b": could not be stat'd.\n");
                continue;
            }
            let dc: &DirectoryContents = dir.contents.as_ref().expect("checked non-null above");
            let Some(dirfiles) = dc.dirfiles.as_ref() else {
                o.extend_from_slice(b"# ");
                o.extend_from_slice(::core::ffi::CStr::from_ptr(dir.name).to_bytes());
                o.extend_from_slice(&describe_key(dc.key.as_ref()));
                o.extend_from_slice(b": could not be opened.\n");
                continue;
            };

            let mut f: c_uint = 0;
            let mut im: c_uint = 0;
            for entry in dirfiles.values() {
                if entry.impossible {
                    im += 1;
                } else {
                    f += 1;
                }
            }
            o.extend_from_slice(b"# ");
            o.extend_from_slice(::core::ffi::CStr::from_ptr(dir.name).to_bytes());
            o.extend_from_slice(&describe_key(dc.key.as_ref()));
            o.extend_from_slice(b": ");
            print_count(o, f, b"No");
            o.extend_from_slice(b" files, ");
            print_count(o, im, b"no");
            o.extend_from_slice(b" impossibilities");
            if dc.dirstream.is_none() {
                o.extend_from_slice(b".\n");
            } else {
                o.extend_from_slice(b" so far.\n");
            }
            files += f;
            impossible += im;
        }

        o.extend_from_slice(b"\n# ");
        print_count(o, files, b"No");
        o.extend_from_slice(b" files, ");
        print_count(o, impossible, b"no");
        o.extend_from_slice(b" impossibilities in ");
        o.extend_from_slice((table.len() as u64).to_string().as_bytes());
        o.extend_from_slice(b" directories.\n");
        drop(table);
        out
    }

    fn check(ctx: &ExecContext) -> Vec<u8> {
        let new = dir_data_base(ctx);
        // SAFETY: the directory tables live on `ctx` and are populated only
        // through the cache API.
        let oracle = unsafe { print_dir_data_base_unsafe_oracle(ctx) };
        assert_eq!(
            String::from_utf8_lossy(&new),
            String::from_utf8_lossy(&oracle)
        );
        new
    }

    #[test]
    fn empty_cache() {
        let out = check(&ExecContext::default());
        assert_eq!(
            out,
            b"\n# Directories\n\n\n# No files, no impossibilities in 0 directories.\n"
        );
    }

    #[test]
    fn differential() {
        let ctx = ExecContext::default();
        let manifest = env!("CARGO_MANIFEST_DIR");
        let path = |p: &str| CString::new(format!("{manifest}/{p}")).unwrap();
        for p in ["Cargo.toml", "src/dir.rs", "no-such-dir.xyz/a.c"] {
            // SAFETY: `path` yields a valid NUL-terminated C string.
            unsafe { file_exists_p(&ctx, path(p).as_ptr()) }.expect("file_exists_p");
        }
        // An impossible name in a readable directory and in a missing one
        // (the latter gets a standalone, key-less contents entry).
        file_impossible(&ctx, &path("src/zz-impossible.o")).expect("file_impossible");
        file_impossible(&ctx, &path("missing-dir.xyz/b.o")).expect("file_impossible");
        let out = String::from_utf8(check(&ctx)).unwrap();
        assert!(
            out.contains("no-such-dir.xyz: could not be stat'd.\n"),
            "{out}"
        );
        assert!(
            out.contains(" impossibilities in 4 directories.\n"),
            "{out}"
        );
    }
}

#[cfg(test)]
mod open_directories_tests {
    use crate::execctx::ExecContext;

    /// The open-stream counter now lives on `ExecContext` as a `Cell<u32>`
    /// (no global). A fresh context starts at zero, and the `+= 1`/`-= 1`
    /// stream open/close bookkeeping that `find_directory` /
    /// `dir_contents_file_exists_p` / `clear_directory_contents` perform maps
    /// onto `get()`/`set()` exactly as the former `static mut` did.
    #[test]
    fn counter_tracks_open_and_close() {
        let ctx = ExecContext::default();
        assert_eq!(ctx.open_directories.get(), 0);

        ctx.open_directories.set(ctx.open_directories.get() + 1);
        ctx.open_directories.set(ctx.open_directories.get() + 1);
        assert_eq!(ctx.open_directories.get(), 2);

        ctx.open_directories.set(ctx.open_directories.get() - 1);
        assert_eq!(ctx.open_directories.get(), 1);

        // A second, independent context keeps its own count.
        assert_eq!(ExecContext::default().open_directories.get(), 0);
    }
}

/// `read_dirstream` over its owned `Vec<dirent>` scratch buffer, differentially
/// tested against the `malloc`/`realloc`'d byte block it replaced.
#[cfg(test)]
mod read_dirstream_tests {
    use super::{DirStream, d_type_of, dirent, read_dirstream};
    use crate::fs::FileKind;
    use ::core::ffi::{CStr, c_char, c_void};

    /// The pre-conversion `read_dirstream` body, verbatim, with the
    /// context's `read_dirstream_buf`/`read_dirstream_bufsz` cells replaced by
    /// explicit `buf`/`bufsz` so it can run beside the new code.
    unsafe fn read_dirstream_unsafe_oracle(
        buf: &mut *mut c_char,
        bufsz: &mut usize,
        name: &[u8],
        kind: Option<FileKind>,
    ) -> *mut dirent {
        let len = name.len() + 1;
        let sz = ::core::mem::size_of::<dirent>() - ::core::mem::size_of::<[c_char; 256]>() + len;
        if sz > *bufsz {
            let grown = (*bufsz * 2).max(sz);
            *bufsz = grown;
            *buf = crate::misc::xrealloc(*buf as *mut c_void, grown) as *mut c_char;
        }
        let d = (*buf as *mut dirent)
            .as_mut()
            .expect("xrealloc never returns null");
        d.d_ino = 1;
        d.d_type = d_type_of(kind);
        libc::memcpy(
            d.d_name.as_mut_ptr().cast(),
            name.as_ptr() as *const c_void,
            name.len(),
        );
        *d.d_name.as_mut_ptr().add(name.len()) = 0;
        &raw mut *d
    }

    /// Not run under Miri: Miri flags the oracle itself. Its
    /// `(*buf as *mut dirent).as_mut()` forms a `&mut dirent` over a block
    /// sized to the actual name, which for short names is smaller than a whole
    /// `dirent` — latent undefined behavior in the original that the
    /// `Vec<dirent>` buffer removes (see
    /// `new_buffer_is_sound_and_correct_including_growth` for the Miri-checked
    /// side).
    #[test]
    #[cfg_attr(
        miri,
        ignore = "the preserved oracle has the UB this conversion removes",
    )]
    fn matches_the_realloc_block_oracle_including_growth() {
        let ctx = crate::entry::install_default_exec_context_for_test();
        let long = |n: usize| vec![b'x'; n].into_boxed_slice();
        // Short names, names right at and past `d_name`'s 256 bytes (forcing
        // the buffer to grow beyond one `dirent`), then a short one again
        // (the buffer must not shrink or corrupt).
        let entries: Vec<(Box<[u8]>, Option<FileKind>)> = vec![
            (b"a".to_vec().into_boxed_slice(), None),
            (
                b"Makefile".to_vec().into_boxed_slice(),
                Some(FileKind::File),
            ),
            (long(255), Some(FileKind::Dir)),
            (long(256), Some(FileKind::Symlink)),
            (long(1000), Some(FileKind::Other)),
            (b"z".to_vec().into_boxed_slice(), Some(FileKind::File)),
        ];
        let want_names: Vec<Box<[u8]>> = entries.iter().map(|(n, _)| n.clone()).collect();
        let mut ds = DirStream { entries, index: 0 };
        let stream = &raw mut ds as *mut c_void;

        let mut buf: *mut c_char = ::core::ptr::null_mut();
        let mut bufsz: usize = 0;
        let mut prev_len = 0;
        for (i, want_name) in want_names.iter().enumerate() {
            let kind = ds.entries[i].1;
            // SAFETY: `stream` is a live `DirStream`; each returned pointer is
            // read before the next call can invalidate it.
            unsafe {
                let new = read_dirstream(stream);
                assert!(!new.is_null());
                let old = read_dirstream_unsafe_oracle(&mut buf, &mut bufsz, want_name, kind);
                assert!(!old.is_null());

                assert_eq!((*new).d_ino, (*old).d_ino);
                assert_eq!((*new).d_type, (*old).d_type);
                let new_name = CStr::from_ptr((*new).d_name.as_ptr()).to_bytes();
                let old_name = CStr::from_ptr((*old).d_name.as_ptr()).to_bytes();
                assert_eq!(new_name, &**want_name);
                assert_eq!(new_name, old_name);
            }
            // Only ever grows.
            let len = ctx.read_dirstream_buf.borrow().len();
            assert!(len >= prev_len, "buffer shrank at entry {i}");
            prev_len = len;
        }
        // The 1000-byte name needed more than one `dirent`.
        assert!(prev_len > 1);

        // Exhausted: null, as before.
        assert!(read_dirstream(stream).is_null());
        // SAFETY: `buf` came from `xrealloc` (malloc-family).
        unsafe { libc::free(buf.cast()) };
    }

    /// The new buffer on its own, with no oracle, so it can run under Miri:
    /// every returned `dirent` carries the right fields and name (including
    /// names written past `d_name` into the elements grown for them), the
    /// buffer only grows, and each returned pointer is readable until the next
    /// call.
    #[test]
    fn new_buffer_is_sound_and_correct_including_growth() {
        let ctx = crate::entry::install_default_exec_context_for_test();
        let long = |n: usize| vec![b'y'; n].into_boxed_slice();
        let entries: Vec<(Box<[u8]>, Option<FileKind>)> = vec![
            (b"a".to_vec().into_boxed_slice(), None),
            (long(255), Some(FileKind::Dir)),
            (long(256), Some(FileKind::Symlink)),
            (long(1000), Some(FileKind::Other)),
            (b"z".to_vec().into_boxed_slice(), Some(FileKind::File)),
        ];
        let want: Vec<(Box<[u8]>, u8)> = entries
            .iter()
            .map(|(name, kind)| (name.clone(), d_type_of(*kind)))
            .collect();
        let mut ds = DirStream { entries, index: 0 };
        let stream = &raw mut ds as *mut c_void;

        let mut prev_len = 0;
        for (name, d_type) in &want {
            // SAFETY: `stream` is a live `DirStream`; the returned pointer is
            // read before the next call can invalidate it.
            unsafe {
                let d = read_dirstream(stream);
                assert!(!d.is_null());
                assert_eq!((*d).d_ino, 1);
                assert_eq!((*d).d_type, *d_type);
                let d_name = (&raw const (*d).d_name).cast::<u8>();
                let got = ::core::slice::from_raw_parts(d_name, name.len() + 1);
                assert_eq!(&got[..name.len()], &**name);
                assert_eq!(got[name.len()], 0, "name is NUL-terminated");
            }
            let len = ctx.read_dirstream_buf.borrow().len();
            assert!(len >= prev_len, "buffer must not shrink");
            prev_len = len;
        }
        assert!(prev_len > 1, "the 1000-byte name needed several dirents");
        assert!(read_dirstream(stream).is_null());
    }
}

/// `find_directory` differentially tested against its pre-cleanup body.
#[cfg(test)]
pub(super) mod find_directory_tests {
    use super::{
        DB_VERBOSE, DirKey, DirectoryContents, MAX_OPEN_DIRECTORIES, clear_directory_contents,
        dir_contents_file_exists_p, directory, find_directory,
    };
    use crate::{entry::db_level, execctx::ExecContext, strcache::strcache_add_len};
    use ::core::ffi::{CStr, c_char};
    use ::core::ptr::{null, null_mut};
    use libc::strlen;
    use rustc_hash::FxHashMap;

    /// [`find_directory`] for the raw-pointer test oracles: looks `name` up,
    /// then hands back the address of its entry in `ctx.directories`.
    ///
    /// # Safety
    /// `name` must be NUL-terminated.
    pub(in super::super) unsafe fn find_directory_ptr(
        ctx: &ExecContext,
        name: *const c_char,
    ) -> Result<*mut directory, crate::build_result::BuildError> {
        let name = CStr::from_ptr(name);
        find_directory(ctx, name)?;
        let mut table = ctx.directories.0.borrow_mut();
        let dir = table
            .get_mut(name.to_bytes())
            .expect("find_directory caches every name it looks up");
        Ok(::core::ptr::from_mut(&mut **dir))
    }

    /// The pre-cleanup `find_directory`, verbatim.
    unsafe fn find_directory_unsafe_oracle(
        ctx: &ExecContext,
        name: *const c_char,
    ) -> Result<*mut directory, crate::build_result::BuildError> {
        // Look the directory up by its name bytes in the idiomatic `FxHashMap`
        // cache on the context.
        let key: Box<[u8]> = ::core::ffi::CStr::from_ptr(name).to_bytes().into();
        let dir: *mut directory = {
            let mut table = ctx.directories.0.borrow_mut();
            if let Some(boxed) = table.get_mut(&key) {
                let ctr = match boxed.contents.as_ref() {
                    Some(dc) => dc.counter,
                    None => boxed.counter,
                };
                if ctr == crate::entry::opt_command_count(ctx) {
                    return Ok((&mut **boxed) as *mut directory);
                }
                if DB_VERBOSE & db_level(ctx) != 0 {
                    crate::output::trace_parts(&[
                        b"Directory ",
                        ::core::ffi::CStr::from_ptr(name).to_bytes(),
                        b" cache invalidated (count ",
                        ctr.to_string().as_bytes(),
                        b" != command ",
                        crate::entry::opt_command_count(ctx).to_string().as_bytes(),
                        b")\n",
                    ]);
                }
                if let Some(contents) = boxed.contents.as_mut() {
                    clear_directory_contents(ctx, contents);
                }
                (&mut **boxed) as *mut directory
            } else {
                let len = strlen(name);
                let mut new: Box<directory> = Box::new(::core::mem::zeroed());
                new.name = strcache_add_len(ctx, name, len);
                let boxed = table.entry(key).or_insert(new);
                (&mut **boxed) as *mut directory
            }
        };
        let dir_ref = dir.as_mut().expect("directory entry just selected");
        dir_ref.contents = null_mut();
        dir_ref.counter = crate::entry::opt_command_count(ctx);

        let dirpath = crate::fs::path_from_c(::core::ffi::CStr::from_ptr(name));
        let Ok(meta) = crate::fs::metadata(dirpath) else {
            return Ok(dir);
        };

        let key = match meta.id() {
            Some(id) => DirKey::Id(id),
            None => DirKey::Path(Box::from(::core::ffi::CStr::from_ptr(name).to_bytes())),
        };
        let dc: *mut DirectoryContents = {
            let mut table = ctx.directory_contents.0.borrow_mut();
            let entry = table.entry(key.clone()).or_insert_with(|| {
                Box::new(DirectoryContents {
                    key: Some(key),
                    dirfiles: None,
                    counter: 0,
                    dirstream: None,
                })
            });
            (&mut **entry) as *mut DirectoryContents
        };
        let dc = dc.as_mut().expect("DirectoryContents entry just selected");
        dir_ref.contents = dc;

        if dc.counter != crate::entry::opt_command_count(ctx) {
            if dc.counter != 0 {
                clear_directory_contents(ctx, dc);
            }
            dc.counter = crate::entry::opt_command_count(ctx);
            dc.dirstream = crate::fs::open_dir(dirpath).ok();
            if dc.dirstream.is_none() {
                dc.dirfiles = None;
            } else {
                dc.dirfiles = Some(FxHashMap::default());
                ctx.open_directories.set(ctx.open_directories.get() + 1);
                if ctx.open_directories.get() == MAX_OPEN_DIRECTORIES {
                    return dir_contents_file_exists_p(ctx, &*dir, null()).map(|_| dir);
                }
            }
        }
        Ok(dir)
    }

    /// Everything observable about one lookup's entry: interned name, its
    /// counter, and the contents' key, counter, file names and open stream.
    type Observed = (Vec<u8>, u64, Option<(Option<DirKey>, u64, Option<Vec<Box<[u8]>>>, bool)>);

    fn observe(dir: &directory) -> Observed {
        // SAFETY: `name` is interned (never freed) and NUL-terminated; a
        // non-null `contents` is a live boxed entry of the context's cache.
        let (name, dc) = unsafe { (CStr::from_ptr(dir.name), dir.contents.as_ref()) };
        let dc = dc.map(|dc| {
            let files = dc.dirfiles.as_ref().map(|m| {
                let mut v: Vec<_> = m.keys().cloned().collect();
                v.sort();
                v
            });
            (dc.key.clone(), dc.counter, files, dc.dirstream.is_some())
        });
        (name.to_bytes().to_vec(), dir.counter, dc)
    }

    /// Run `names` through each implementation on its own fresh context,
    /// bumping the command count before the lookups listed in `bump_before`.
    fn run(names: &[&CStr], bump_before: &[usize], oracle: bool) -> Vec<(Observed, u32)> {
        let ctx = ExecContext::default();
        names
            .iter()
            .enumerate()
            .map(|(i, name)| {
                if bump_before.contains(&i) {
                    crate::entry::bump_command_count(&ctx);
                }
                let dir = if oracle {
                    // SAFETY: `name` is NUL-terminated; the result points into
                    // `ctx.directories`.
                    unsafe { *find_directory_unsafe_oracle(&ctx, name.as_ptr()).expect("oracle") }
                } else {
                    find_directory(&ctx, name).expect("new")
                };
                (observe(&dir), ctx.open_directories.get())
            })
            .collect()
    }

    #[test]
    fn matches_oracle() {
        let manifest = env!("CARGO_MANIFEST_DIR");
        let root =
            std::env::temp_dir().join(format!("find_directory_oracle_{}", std::process::id()));
        // More readable directories than `MAX_OPEN_DIRECTORIES`, so the
        // read-to-completion throttle fires.
        let subdirs: Vec<std::ffi::CString> = (0..12)
            .map(|i| {
                let d = root.join(format!("d{i}"));
                std::fs::create_dir_all(&d).unwrap();
                std::fs::write(d.join("f.txt"), b"x").unwrap();
                std::ffi::CString::new(d.to_str().unwrap()).unwrap()
            })
            .collect();
        let src = std::ffi::CString::new(format!("{manifest}/src")).unwrap();
        let missing = std::ffi::CString::new(format!("{manifest}/no-such-dir.xyz")).unwrap();
        let file = std::ffi::CString::new(format!("{manifest}/Cargo.toml")).unwrap();

        let mut names: Vec<&CStr> = vec![c".", &src, &missing, &file, &src, c"."];
        names.extend(subdirs.iter().map(|c| c.as_c_str()));
        // Revisit after the command count moves on: every entry is refreshed.
        names.extend([&src as &CStr, &missing, &file, &subdirs[0]]);
        let bump_before = [names.len() - 4];

        let new = run(&names, &bump_before, false);
        let oracle = run(&names, &bump_before, true);
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(new, oracle);
        // The tenth opened stream was drained on the spot.
        assert!(
            new.iter()
                .any(|(_, open)| *open == MAX_OPEN_DIRECTORIES - 1)
        );
    }
}

/// `open_dirstream_cached` differentially tested against its pre-cleanup body.
#[cfg(test)]
mod open_dirstream_tests {
    use super::find_directory_tests::find_directory_ptr;
    use super::{DirStream, dir_contents_file_exists_p, file_impossible, open_dirstream_cached};
    use crate::execctx::ExecContext;
    use ::core::ffi::{CStr, c_char, c_void};
    use ::core::ptr::{null, null_mut};

    /// The pre-cleanup `open_dirstream_cached` body, verbatim.
    unsafe fn open_dirstream_cached_unsafe_oracle(
        ctx: &ExecContext,
        directory: *const c_char,
    ) -> Result<*mut c_void, crate::build_result::BuildError> {
        {
            let dir = find_directory_ptr(ctx, directory)?
                .as_mut()
                .expect("find_directory never returns null");
            let Some(dc) = dir.contents.as_mut() else {
                // The directory could not be stat'd.
                return Ok(null_mut());
            };
            if dc.dirfiles.is_none() {
                // The directory could not be opened.
                return Ok(null_mut());
            }
            // Read it all in now so the cache is complete.
            dir_contents_file_exists_p(ctx, dir, null())?;

            let entries: Vec<(Box<[u8]>, Option<crate::fs::FileKind>)> = dc
                .dirfiles
                .as_ref()
                .expect("dirfiles is Some (checked above)")
                .iter()
                .filter(|(_, e)| !e.impossible)
                .map(|(name, e)| (name.clone(), e.kind))
                .collect();
            Ok(Box::into_raw(Box::new(DirStream { entries, index: 0 })).cast())
        }
    }

    type Snapshot = Option<Vec<(Box<[u8]>, Option<crate::fs::FileKind>)>>;

    /// Take ownership of a returned stream as a sorted snapshot (`None` = null).
    fn take(stream: *mut c_void) -> Snapshot {
        if stream.is_null() {
            return None;
        }
        // SAFETY: a non-null stream is a fresh `Box::into_raw(DirStream)`.
        let ds = unsafe { Box::from_raw(stream.cast::<DirStream>()) };
        assert_eq!(ds.index, 0);
        let mut entries = ds.entries;
        entries.sort_by(|a, b| a.0.cmp(&b.0));
        Some(entries)
    }

    /// Open `dir` with both implementations, each on a fresh context; `prep`
    /// runs first on each context to seed its cache.
    fn check(dir: &CStr, prep: impl Fn(&ExecContext)) -> Snapshot {
        let (new_ctx, oracle_ctx) = (ExecContext::default(), ExecContext::default());
        prep(&new_ctx);
        prep(&oracle_ctx);
        // SAFETY: `dir` is NUL-terminated.
        let new = unsafe { open_dirstream_cached(&new_ctx, dir.as_ptr()) }
            .expect("new")
            .map(|ds| {
                assert_eq!(ds.index, 0);
                let mut entries = ds.entries;
                entries.sort_by(|a, b| a.0.cmp(&b.0));
                entries
            });
        // SAFETY: as above.
        let oracle = take(
            unsafe { open_dirstream_cached_unsafe_oracle(&oracle_ctx, dir.as_ptr()) }
                .expect("oracle"),
        );
        assert_eq!(new, oracle, "open_dirstream_cached disagreed on {dir:?}");
        new
    }

    #[test]
    fn differential() {
        let manifest = env!("CARGO_MANIFEST_DIR");
        let src = std::ffi::CString::new(format!("{manifest}/src")).unwrap();
        let entries = check(&src, |_| {}).expect("src is a readable directory");
        assert!(entries.iter().any(|(n, _)| &**n == b"dir.rs"));

        // Not stat'able: no contents.
        let missing = std::ffi::CString::new(format!("{manifest}/no-such-dir.xyz")).unwrap();
        assert_eq!(check(&missing, |_| {}), None);

        // Stat'able but not a directory: contents without a file map.
        let file = std::ffi::CString::new(format!("{manifest}/Cargo.toml")).unwrap();
        assert_eq!(check(&file, |_| {}), None);

        // An impossible marker for a name not on disk is left out of the snapshot.
        let ghost = std::ffi::CString::new(format!("{manifest}/src/ghost-impossible.o")).unwrap();
        let with_ghost = check(&src, |ctx| {
            file_impossible(ctx, &ghost).expect("file_impossible");
        }).expect("src is a readable directory");
        assert!(
            !with_ghost
                .iter()
                .any(|(n, _)| &**n == b"ghost-impossible.o")
        );
        assert_eq!(with_ghost, entries);
    }
}

/// `file_impossible` differentially tested against its pre-cleanup body.
#[cfg(test)]
mod file_impossible_tests {
    use super::find_directory_tests::find_directory_ptr as find_directory;
    use super::{
        DirFileEntry, DirectoryContents, dir_contents_of, directory, file_impossible,
        file_impossible_p, split_dir, split_for_contents,
    };
    use crate::execctx::ExecContext;
    use ::core::ffi::{CStr, c_char};
    use rustc_hash::FxHashMap;

    /// The pre-cleanup `split_for_directory`, verbatim.
    unsafe fn split_for_directory(
        ctx: &ExecContext,
        filename: *const c_char,
    ) -> Result<(*mut directory, *const c_char), crate::build_result::BuildError> {
        match split_dir(::core::ffi::CStr::from_ptr(filename)) {
            None => find_directory(ctx, c".".as_ptr()).map(|d| (d, filename)),
            Some((dirname, base)) => {
                find_directory(ctx, dirname.as_ptr().cast()).map(|d| (d, base.as_ptr()))
            }
        }
    }

    /// The pre-cleanup `file_impossible`, verbatim.
    unsafe fn file_impossible_unsafe_oracle(
        ctx: &ExecContext,
        filename: *const c_char,
    ) -> Result<(), crate::build_result::BuildError> {
        let (dir, filename) = split_for_directory(ctx, filename)?;
        let dir = dir.as_mut().expect("find_directory never returns null");

        if dir.contents.is_null() {
            dir.contents = Box::into_raw(Box::new(DirectoryContents {
                key: None,
                dirfiles: None,
                counter: 0,
                dirstream: None,
            }));
        }
        let dc = dir.contents.as_mut().expect("just ensured non-null");
        let key = ::core::ffi::CStr::from_ptr(filename).to_bytes();
        dc.dirfiles
            .get_or_insert_with(FxHashMap::default)
            .entry(Box::from(key))
            .or_insert(DirFileEntry {
                kind: None,
                impossible: true,
            });
        Ok(())
    }

    /// `file_impossible_p` for each probe after marking `marks` with one
    /// implementation on a fresh context.
    fn verdicts(marks: &[&CStr], probes: &[&CStr], oracle: bool) -> Vec<i32> {
        let ctx = ExecContext::default();
        for name in marks {
            if oracle {
                // SAFETY: `name` is NUL-terminated.
                unsafe { file_impossible_unsafe_oracle(&ctx, name.as_ptr()) }.expect("oracle");
            } else {
                file_impossible(&ctx, name).expect("new");
            }
        }
        probes
            .iter()
            .map(|p| {
                // SAFETY: `p` is NUL-terminated.
                unsafe { file_impossible_p(&ctx, p.as_ptr()) }.expect("probe")
            })
            .collect()
    }

    #[test]
    fn differential() {
        let manifest = env!("CARGO_MANIFEST_DIR");
        let in_src = std::ffi::CString::new(format!("{manifest}/src/ghost.o")).unwrap();
        let real = std::ffi::CString::new(format!("{manifest}/src/dir.rs")).unwrap();
        let marks: &[&CStr] = &[
            c"plain-ghost.o",
            c"no-such-dir.xyz/ghost.o",
            c"/ghost-at-root.o",
            &in_src,
            &real,
            c"plain-ghost.o",
        ];
        let probes: &[&CStr] = &[
            c"plain-ghost.o",
            c"no-such-dir.xyz/ghost.o",
            c"no-such-dir.xyz/other.o",
            c"/ghost-at-root.o",
            &in_src,
            &real,
            c"unmarked.o",
        ];
        let new = verdicts(marks, probes, false);
        assert_eq!(new, verdicts(marks, probes, true));
        assert_eq!(new, [1, 0, 0, 1, 1, 1, 0]);
    }

    /// The pre-cleanup `split_for_contents`, verbatim.
    unsafe fn split_for_contents_unsafe_oracle(
        ctx: &ExecContext,
        filename: *const c_char,
    ) -> Result<(*mut DirectoryContents, *const c_char), crate::build_result::BuildError> {
        match split_dir(::core::ffi::CStr::from_ptr(filename)) {
            None => dir_contents_of(ctx, c".").map(|d| (d, filename)),
            Some((dirname, base)) => dir_contents_of(ctx, CStr::from_ptr(dirname.as_ptr().cast()))
                .map(|d| (d, base.as_ptr())),
        }
    }

    #[test]
    fn split_for_contents_matches_oracle() {
        let manifest = env!("CARGO_MANIFEST_DIR");
        let in_src = std::ffi::CString::new(format!("{manifest}/src/dir.rs")).unwrap();
        let names: &[&CStr] = &[
            c"plain.o",
            c"no-such-dir.xyz/ghost.o",
            c"/at-root.o",
            c"dir/",
            &in_src,
        ];
        let ctx = ExecContext::default();
        for name in names {
            let (dir, base) = split_for_contents(&ctx, name).expect("new");
            // SAFETY: `name` is NUL-terminated.
            let (odir, obase) =
                unsafe { split_for_contents_unsafe_oracle(&ctx, name.as_ptr()) }.expect("oracle");
            assert_eq!(dir, odir, "{name:?}");
            assert_eq!(base.as_ptr(), obase, "{name:?}");
        }
    }

    /// The pre-cleanup `impossible_contents`, verbatim.
    unsafe fn impossible_contents_unsafe_oracle<'a, 'n>(
        ctx: &ExecContext,
        filename: &'n CStr,
    ) -> Result<(&'a mut DirectoryContents, &'n CStr), crate::build_result::BuildError> {
        let split = split_dir(filename);
        let (dirname, base) = match &split {
            None => (c".".as_ptr(), filename),
            Some((dirname, base)) => (dirname.as_ptr().cast::<c_char>(), *base),
        };
        find_directory(ctx, dirname).map(|d| {
            let dir = d.as_mut().expect("find_directory never returns null");
            if dir.contents.is_null() {
                dir.contents = Box::into_raw(Box::new(DirectoryContents {
                    key: None,
                    dirfiles: None,
                    counter: 0,
                    dirstream: None,
                }));
            }
            (&mut *dir.contents, base)
        })
    }

    /// Both implementations hand back the same contents entry (the one the
    /// directory now records) and the same borrowed basename, whether the
    /// directory has real contents or needs a standalone entry.
    #[test]
    fn impossible_contents_matches_oracle() {
        let manifest = env!("CARGO_MANIFEST_DIR");
        let in_src = std::ffi::CString::new(format!("{manifest}/src/ghost.o")).unwrap();
        let names: &[&CStr] = &[
            c"plain.o",
            c"no-such-dir.xyz/ghost.o",
            c"no-such-dir.xyz/other.o",
            c"/at-root.o",
            c"dir/",
            &in_src,
        ];
        for new_first in [true, false] {
            let ctx = ExecContext::default();
            for name in names {
                let run = |oracle: bool| {
                    let (dc, base) = if oracle {
                        // SAFETY: the tables live on `ctx`; `dc` is used only
                        // for its address before the next lookup.
                        unsafe { impossible_contents_unsafe_oracle(&ctx, name) }
                    } else {
                        // SAFETY: as above.
                        unsafe { super::impossible_contents(&ctx, name) }
                    }.expect("lookup");
                    (::core::ptr::from_mut(dc), base.as_ptr(), dc.key.is_none())
                };
                // A stat'd directory's second lookup is a cache hit on the same
                // shared entry. A standalone (key-less) entry has counter 0, so
                // every lookup invalidates it and both versions build a new one.
                let first = run(!new_first);
                let second = run(new_first);
                assert_eq!((first.1, first.2), (second.1, second.2), "{name:?}");
                if !first.2 {
                    assert_eq!(first.0, second.0, "{name:?}");
                }
            }
        }
    }
}
