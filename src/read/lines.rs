//! Raw makefile line reading from an `EBuffer`, split out of `read.rs`.
//!
//! [`readline`] reads one logical line (joining backslash-continuations) from a
//! file-backed buffer, growing it as needed; [`readstring`] does the same for an
//! in-memory string buffer. Behavior-preserving move of the line-reading
//! concern; re-exported from [`crate::read`] so the public paths are unchanged.

use super::*;

/// Owned, buffered replacement for the `FILE*` a makefile `EBuffer` used to
/// carry. `EBuffer` stays `Copy`, so it holds a raw pointer to one of these
/// (`into_raw`/`from_raw`-managed by `eval_makefile`) rather than the reader
/// itself.
pub struct MakefileReader {
    inner: std::io::BufReader<std::fs::File>,
    err: Option<i32>,
}

impl MakefileReader {
    /// Box a freshly opened file and leak it to a raw pointer for `EBuffer.fp`.
    pub fn into_raw(f: std::fs::File) -> *mut MakefileReader {
        Box::into_raw(Box::new(MakefileReader {
            inner: std::io::BufReader::new(f),
            err: None,
        }))
    }

    pub fn as_raw_fd(&self) -> i32 {
        // `std::os::fd` (unlike `std::os::unix::io`) is available on both
        // unix and wasi, and provides the identical `AsRawFd` trait.
        use std::os::fd::AsRawFd;
        self.inner.get_ref().as_raw_fd()
    }

    /// fgets(3) over the buffered reader: read at most `buf.len() - 1` bytes
    /// into `buf`, stopping after a newline, and NUL-terminate. Returns false
    /// at EOF with nothing read or on a read error (recorded for
    /// [`Self::error`], matching fgets returning NULL with ferror set).
    pub fn fgets(&mut self, buf: &mut [u8]) -> bool {
        use std::io::BufRead;
        let Some(max) = buf.len().checked_sub(1).filter(|&m| m > 0) else {
            return false;
        };
        let mut i = 0usize;
        while i < max {
            let avail = loop {
                match self.inner.fill_buf() {
                    Ok(b) => break b,
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(e) => {
                        self.err = Some(e.raw_os_error().unwrap_or(0));
                        return false;
                    }
                }
            };
            if avail.is_empty() {
                break;
            }
            let take = avail.len().min(max - i);
            let nl = avail[..take].iter().position(|&b| b == b'\n');
            let cnt = nl.map_or(take, |x| x + 1);
            buf[i..i + cnt].copy_from_slice(&avail[..cnt]);
            self.inner.consume(cnt);
            i += cnt;
            if nl.is_some() {
                break;
            }
        }
        if i == 0 {
            return false;
        }
        buf[i] = 0;
        true
    }

    /// The errno of the first read error, if any — the ferror(3) check.
    pub fn error(&self) -> Option<i32> {
        self.err
    }
}

/// Split the next logical line out of an in-memory makefile string.
///
/// `buf` is the whole string (without its trailing NUL) and the line starts at
/// `start`. The first newline that is not escaped by an odd run of
/// backslashes is overwritten with NUL, and the offset just past it (where
/// the next line starts) is returned. If the line runs to the end of the
/// string, `buf.len() + 1` is returned so the next call reports end of input.
fn split_string_line(buf: &mut [u8], start: usize) -> usize {
    let mut bol = start;
    while let Some(nl) = buf[bol..].iter().position(|&b| b == b'\n') {
        let eol = bol + nl;
        let backslashes = buf[bol..eol]
            .iter()
            .rev()
            .take_while(|&&b| b == b'\\')
            .count();
        if backslashes % 2 == 0 {
            buf[eol] = 0;
            return eol + 1;
        }
        bol = eol + 1;
    }
    buf.len() + 1
}

/// Read the next logical line from an in-memory (`fp`-less) `EBuffer`.
///
/// On success `buffer` points at the NUL-terminated line, `bufnext` at the
/// start of the following one, and 0 is returned; -1 means end of input.
///
/// # Safety
///
/// `ebuf` must point to a valid `EBuffer` whose `bufstart` is valid for reads
/// and writes of `size` bytes, and whose `bufnext` lies within
/// `bufstart..=bufstart + size + 1`.
pub unsafe fn readstring(ebuf: *mut EBuffer) -> ::core::ffi::c_long {
    let ebuf = &mut *ebuf;
    let next = ebuf.bufnext.addr().wrapping_sub(ebuf.bufstart.addr());
    if next >= ebuf.size {
        return -1;
    }
    ebuf.buffer = ebuf.bufnext;
    // `bufstart` holds `size` initialized bytes (the caller's string minus its
    // NUL), and nothing else references them while the line is split.
    let buf = std::slice::from_raw_parts_mut(ebuf.bufstart.cast::<u8>(), ebuf.size);
    ebuf.bufnext = ebuf.bufstart.wrapping_add(split_string_line(buf, next));
    0
}
/// Read one logical makefile line (backslash-newline continuations joined,
/// trailing CR of a CRLF dropped) into `ebuf`'s buffer, NUL-terminated at
/// `bufstart`, growing the buffer as needed. String-backed buffers are handed
/// to [`readstring`].
///
/// Returns the number of physical lines consumed, `-1` at EOF with nothing
/// read, or `1` for a final unterminated line.
///
/// # Safety
///
/// `ebuf` must point to a valid `EBuffer` whose `fp` is null or a live
/// [`MakefileReader`] and whose `bufstart` is a live `malloc`-family
/// allocation of `size` bytes (`size >= 1`).
pub unsafe fn readline(
    ctx: &crate::execctx::ExecContext,
    ebuf: *mut EBuffer,
) -> ::core::ffi::c_long {
    let eb = &mut *ebuf;
    let Some(reader) = eb.fp.as_mut() else {
        return readstring(ebuf);
    };
    let mut nlines: ::core::ffi::c_long = 0;
    let mut buf = std::slice::from_raw_parts_mut(eb.bufstart.cast::<u8>(), eb.size);
    // Write cursor: everything before `p` belongs to the line being built.
    let mut p = 0usize;
    buf[p] = 0;
    while reader.fgets(&mut buf[p..]) {
        // `fgets` always NUL-terminates what it read; stop at the first NUL
        // exactly like strlen(3) would, discarding anything after it.
        let mut len = buf[p..].iter().position(|&b| b == 0).unwrap_or(0);
        if len == 0 {
            // The line starts with a NUL; synthesize a newline so the next
            // line isn't glued onto this one.
            error(
                ctx,
                ::core::ptr::from_ref(&eb.floc),
                0,
                c"warning: NUL character seen; rest of line ignored".as_ptr(),
                &[],
            );
            buf[p] = b'\n';
            len = 1;
        }
        p += len;
        // No trailing newline: the line didn't fit (or contained a NUL), so
        // grow the buffer and keep reading.
        if buf[p - 1] == b'\n' {
            nlines += 1;
            // CRLF line ending: drop the CR by sliding "\n\0" one byte left.
            if p > 1 && buf[p - 2] == b'\r' {
                p -= 1;
                let tail = buf[p..].iter().position(|&b| b == 0).unwrap_or(0);
                buf.copy_within(p..=p + tail, p - 1);
            }
            let backslashes = buf[..p - 1]
                .iter()
                .rev()
                .take_while(|&&b| b == b'\\')
                .count();
            if backslashes % 2 == 0 {
                buf[p - 1] = 0;
                break;
            }
            // Backslash-newline continuation: read on if there's room left.
            if buf.len() - p >= 80 {
                continue;
            }
        }
        eb.size = eb.size.wrapping_mul(2);
        eb.bufstart = xrealloc(eb.bufstart.cast(), eb.size).cast();
        eb.buffer = eb.bufstart;
        buf = std::slice::from_raw_parts_mut(eb.bufstart.cast::<u8>(), eb.size);
        buf[p] = 0;
    }
    if let Some(e) = reader.error() {
        crate::entry::set_errno(e);
        pfatal_with_name(
            ctx,
            eb.floc.filenm.map_or(::core::ptr::null(), |f| f.as_ptr()),
        );
    }
    if nlines != 0 {
        nlines
    } else if p == 0 {
        -1
    } else {
        1
    }
}

#[cfg(test)]
mod readline_unsafe_oracle {
    use super::*;

    /// The c2rust `readline` preserved verbatim (only the `fgets` call adapted
    /// to the slice signature) as a differential oracle for the safe rewrite.
    unsafe fn readline_unsafe_oracle(
        ctx: &crate::execctx::ExecContext,
        ebuf: *mut EBuffer,
    ) -> ::core::ffi::c_long {
        let mut p: *mut ::core::ffi::c_char;
        let mut end: *mut ::core::ffi::c_char;
        let mut start: *mut ::core::ffi::c_char;
        let mut nlines: ::core::ffi::c_long = 0;
        let reader = match (*ebuf).fp.as_mut() {
            Some(r) => r,
            None => return readstring(ebuf),
        };
        start = (*ebuf).bufstart;
        p = start;
        end = p.add((*ebuf).size);
        *p = 0;
        while reader.fgets(
            std::slice::from_raw_parts_mut(p.cast::<u8>(), end.offset_from(p) as usize),
        ) {
            let mut p2: *mut ::core::ffi::c_char;
            let mut len: size_t;
            let mut backslash: i32;
            len = strlen(p) as size_t;
            if len == 0 {
                error(
                    ctx,
                    &raw mut (*ebuf).floc,
                    0,
                    b"warning: NUL character seen; rest of line ignored\0"
                        as *const u8 as *const ::core::ffi::c_char,
                    &[],
                );
                *p.offset(0_i32 as isize) = '\n' as i32 as ::core::ffi::c_char;
                len = 1;
            }
            p = p.add(len);
            if !(*p.offset(-1_i32 as isize) as i32 != '\n' as i32) {
                nlines += 1;
                if p.offset_from(start) as ::core::ffi::c_long > 1
                    && *p.offset(-2_i32 as isize) as i32 == '\r' as i32
                {
                    p = p.offset(-1_i32 as isize);
                    memmove(
                        p.offset(-(1_i32 as isize)) as *mut ::core::ffi::c_void,
                        p as *const ::core::ffi::c_void,
                        strlen(p).wrapping_add(1),
                    );
                }
                backslash = 0;
                p2 = p.offset(-(2_i32 as isize));
                while p2 >= start {
                    if *p2 as i32 != '\\' as i32 {
                        break;
                    }
                    backslash = (backslash == 0) as i32;
                    p2 = p2.offset(-1_i32 as isize);
                }
                if backslash == 0 {
                    *p.offset(-1_i32 as isize) = 0;
                    break;
                } else if end.offset_from(p) as ::core::ffi::c_long >= 80 {
                    continue;
                }
            }
            let off: size_t = p.offset_from(start) as ::core::ffi::c_long as size_t;
            (*ebuf).size = (*ebuf).size.wrapping_mul(2);
            (*ebuf).bufstart = xrealloc(start as *mut ::core::ffi::c_void, (*ebuf).size)
                as *mut ::core::ffi::c_char;
            (*ebuf).buffer = (*ebuf).bufstart;
            start = (*ebuf).buffer;
            p = start.add(off);
            end = start.add((*ebuf).size);
            *p = 0;
        }
        if let Some(e) = reader.error() {
            *__errno_location() = e;
            pfatal_with_name(
                ctx,
                (*ebuf)
                    .floc
                    .filenm
                    .map_or(::core::ptr::null(), |f| f.as_ptr()),
            );
        }
        if nlines != 0 {
            nlines
        } else {
            (if p == (*ebuf).bufstart { -1_i32 } else { 1 }) as ::core::ffi::c_long
        }
    }

    type Reader = unsafe fn(&crate::execctx::ExecContext, *mut EBuffer) -> ::core::ffi::c_long;

    fn anon_tempfile() -> std::fs::File {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static N: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "readline-oracle-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let f = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(&path)
            .unwrap();
        let _ = std::fs::remove_file(&path);
        f
    }

    /// Drive `read` over `content` with an initial buffer of `size` bytes,
    /// recording each call's return value, line text and buffer size.
    fn run(read: Reader, content: &[u8], size: usize) -> Vec<(i64, Vec<u8>, usize)> {
        use std::io::{Seek, Write};
        let ctx = crate::execctx::ExecContext::default();
        let mut f = anon_tempfile();
        f.write_all(content).unwrap();
        f.rewind().unwrap();
        // SAFETY: test-only setup of a malloc'd buffer and a leaked reader,
        // both released at the end of this function.
        unsafe {
            let start = crate::misc::xmalloc(size).cast::<::core::ffi::c_char>();
            let mut ebuf = EBuffer {
                buffer: start,
                bufnext: start,
                bufstart: start,
                size,
                fp: MakefileReader::into_raw(f),
                floc: crate::floc::Floc {
                    filenm: None,
                    lineno: 0,
                    offset: 0,
                },
            };
            let mut out = Vec::new();
            loop {
                let n = read(&ctx, &raw mut ebuf);
                let line = std::ffi::CStr::from_ptr(ebuf.bufstart).to_bytes().to_vec();
                out.push((i64::from(n), line, ebuf.size));
                if n < 0 {
                    break;
                }
            }
            drop(Box::from_raw(ebuf.fp));
            libc::free(ebuf.bufstart.cast());
            out
        }
    }

    #[test]
    fn readline_matches_unsafe_oracle() {
        let long = "x".repeat(300);
        let cases: Vec<Vec<u8>> = vec![
            b"".to_vec(),
            b"a\n".to_vec(),
            b"no newline".to_vec(),
            b"one\ntwo\nthree\n".to_vec(),
            b"crlf\r\nnext\r\n".to_vec(),
            b"\r\n\n\\\n".to_vec(),
            b"cont \\\nued\nplain\n".to_vec(),
            b"even \\\\\nodd \\\\\\\nx\n".to_vec(),
            b"cr cont \\\r\nmore\r\n".to_vec(),
            b"\0nul start\nafter\n".to_vec(),
            b"mid\0nul\nafter\n".to_vec(),
            format!("{long}\n{long} \\\n{long}\nend").into_bytes(),
            format!("a \\\nb \\\nc \\\n{long}\n").into_bytes(),
        ];
        for content in &cases {
            for size in [2, 3, 16, 81, 200] {
                assert_eq!(
                    run(readline, content, size),
                    run(readline_unsafe_oracle, content, size),
                    "content {content:?} size {size}"
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The c2rust `readstring`, preserved verbatim as a differential oracle.
    unsafe fn readstring_unsafe_oracle(ebuf: *mut EBuffer) -> ::core::ffi::c_long {
        let mut eol: *mut ::core::ffi::c_char;
        if (*ebuf).bufnext >= (*ebuf).bufstart.add((*ebuf).size) {
            return -1_i32 as ::core::ffi::c_long;
        }
        (*ebuf).buffer = (*ebuf).bufnext;
        eol = (*ebuf).buffer;
        loop {
            let mut backslash: i32 = 0;
            let bol: *const ::core::ffi::c_char = eol;
            let mut p: *const ::core::ffi::c_char;
            eol = strchr(eol, '\n' as i32);
            p = eol;
            if eol.is_null() {
                (*ebuf).bufnext = (*ebuf).bufstart.add((*ebuf).size).add(1);
                return 0;
            }
            while p > bol && {
                p = p.offset(-1_i32 as isize);
                *p as i32 == '\\' as i32
            } {
                backslash = (backslash == 0) as i32;
            }
            if backslash == 0 {
                break;
            }
            eol = eol.offset(1_i32 as isize);
        }
        *eol = 0;
        (*ebuf).bufnext = eol.offset(1_i32 as isize);
        0
    }

    /// Every (return value, line start, next start) the reader produces,
    /// plus the buffer contents once input is exhausted.
    fn drive(
        input: &[u8],
        read: unsafe fn(*mut EBuffer) -> ::core::ffi::c_long,
    ) -> (Vec<(::core::ffi::c_long, usize, usize)>, Vec<u8>) {
        let mut storage = input.to_vec();
        storage.push(0);
        let start = storage.as_mut_ptr().cast::<::core::ffi::c_char>();
        let mut ebuf = EBuffer {
            buffer: start,
            bufnext: start,
            bufstart: start,
            size: input.len(),
            fp: ::core::ptr::null_mut(),
            floc: Floc {
                filenm: None,
                lineno: 0,
                offset: 0,
            },
        };
        let mut steps = Vec::new();
        loop {
            // SAFETY: `ebuf` describes `storage`, NUL-terminated at `size`.
            let r = unsafe { read(&raw mut ebuf) };
            steps.push((
                r,
                ebuf.buffer.addr() - start.addr(),
                ebuf.bufnext.addr() - start.addr(),
            ));
            if r < 0 {
                break;
            }
        }
        (steps, storage)
    }

    #[test]
    fn readstring_matches_unsafe_oracle() {
        let cases: &[&[u8]] = &[
            b"",
            b"\n",
            b"a",
            b"a\n",
            b"a\nb",
            b"a\nb\n",
            b"\n\n\n",
            b"x = 1 \\\n  2\ny\n",
            b"x \\\\\ny\n",
            b"x \\\\\\\ny\nz",
            b"\\\n\\\n",
            b"tail \\",
            b"all:\n\techo hi \\\n\t  there\n\nfoo: bar\n",
        ];
        for &case in cases {
            let ours = drive(case, readstring);
            let oracle = drive(case, readstring_unsafe_oracle);
            assert_eq!(ours, oracle, "input {:?}", String::from_utf8_lossy(case));
        }
    }

    #[test]
    fn split_string_line_handles_continuations() {
        let mut buf = b"a \\\nb\nc".to_vec();
        assert_eq!(split_string_line(&mut buf, 0), 6);
        assert_eq!(&buf, b"a \\\nb\0c");
        assert_eq!(split_string_line(&mut buf, 6), 8);
    }
}
