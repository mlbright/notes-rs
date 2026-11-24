//! The HTML bulk export's zip, as NotesController#generate_zip writes it
//! with rubyzip 3.4.0's OutputStream (checked against vectors/zip.json):
//! each entry deflated (zlib 1.3.1, level 6, raw), Zip64 extra fields with
//! both sizes in local and central headers (rubyzip writes Zip64 by
//! default), Unix `-rw-r--r--` attributes, the entries' time the moment
//! each was added, as DOS local time. The central directory keeps one entry
//! per name, the last added in the first one's place; an earlier entry with
//! that name keeps its unfinished local header (no CRC, sizes 0).

use std::ffi::c_int;

/// A DOS time and date (`Zip::DOSTime#to_binary_dos_time`/`_date`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DosTime {
    pub time: u16,
    pub date: u16,
}

impl DosTime {
    pub fn new(year: i32, month: u32, day: u32, hour: u32, minute: u32, second: u32) -> DosTime {
        DosTime {
            time: ((hour << 11) | (minute << 5) | (second / 2)) as u16,
            date: ((((year - 1980).max(0) as u32) << 9) | (month << 5) | day) as u16,
        }
    }

    /// `Zip::DOSTime.now`: the local time (TZ, else /etc/localtime).
    pub fn now() -> DosTime {
        let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) as libc::time_t;
        // SAFETY: localtime_r writes the broken-down time into `tm`.
        let tm = unsafe {
            let mut tm: libc::tm = std::mem::zeroed();
            libc::localtime_r(&secs, &mut tm);
            tm
        };
        DosTime::new(tm.tm_year + 1900, (tm.tm_mon + 1) as u32, tm.tm_mday as u32, tm.tm_hour as u32, tm.tm_min as u32, tm.tm_sec as u32)
    }
}

/// Zip::EntryNameError: a name starting with `/`, or longer than 65,535
/// characters.
#[derive(Debug, PartialEq, Eq)]
pub struct EntryNameError;

impl std::fmt::Display for EntryNameError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Zip::EntryNameError: a note's title makes an entry name starting with / or over 65,535 characters")
    }
}

unsafe extern "C" fn zalloc(_: libz_sys::voidpf, items: libz_sys::uInt, size: libz_sys::uInt) -> libz_sys::voidpf {
    // SAFETY: plain allocation for zlib, freed by `zfree`.
    unsafe { libc::calloc(items as usize, size as usize) }
}

unsafe extern "C" fn zfree(_: libz_sys::voidpf, address: libz_sys::voidpf) {
    // SAFETY: `address` came from `zalloc`.
    unsafe { libc::free(address) }
}

/// `Zlib::Deflate.new(Zlib::DEFAULT_COMPRESSION, -Zlib::MAX_WBITS)`, the
/// data fed with NO_FLUSH, then `finish`.
pub(crate) fn deflate(data: &[u8]) -> Vec<u8> {
    const Z_OK: c_int = 0;
    const Z_STREAM_END: c_int = 1;
    const Z_NO_FLUSH: c_int = 0;
    const Z_FINISH: c_int = 4;
    let mut out = Vec::with_capacity(data.len() / 2 + 64);
    let mut buffer = vec![0u8; 16 * 1024];
    // SAFETY: the stream is fully initialized (allocator set, the rest
    // zeroed) before deflateInit2_, every pointer handed to zlib outlives
    // the calls, and deflateEnd releases its state.
    unsafe {
        let mut stream = std::mem::MaybeUninit::<libz_sys::z_stream>::zeroed();
        let p = stream.as_mut_ptr();
        std::ptr::addr_of_mut!((*p).zalloc).write(zalloc);
        std::ptr::addr_of_mut!((*p).zfree).write(zfree);
        let mut stream = stream.assume_init();
        let size = std::mem::size_of::<libz_sys::z_stream>() as c_int;
        let rc = libz_sys::deflateInit2_(&mut stream, -1, 8, -15, 8, 0, libz_sys::zlibVersion(), size);
        assert_eq!(rc, Z_OK, "deflateInit2");
        let mut run = |stream: &mut libz_sys::z_stream, flush: c_int| loop {
            stream.next_out = buffer.as_mut_ptr();
            stream.avail_out = buffer.len() as libz_sys::uInt;
            let rc = libz_sys::deflate(stream, flush);
            let produced = buffer.len() - stream.avail_out as usize;
            out.extend_from_slice(&buffer[..produced]);
            if rc == Z_STREAM_END || (flush == Z_NO_FLUSH && stream.avail_in == 0 && stream.avail_out != 0) {
                break;
            }
            assert!(rc == Z_OK, "deflate");
        };
        if !data.is_empty() {
            stream.next_in = data.as_ptr().cast_mut();
            stream.avail_in = data.len() as libz_sys::uInt;
            run(&mut stream, Z_NO_FLUSH);
        }
        stream.next_in = std::ptr::null_mut();
        stream.avail_in = 0;
        run(&mut stream, Z_FINISH);
        libz_sys::deflateEnd(&mut stream);
    }
    out
}

pub(crate) fn crc32(data: &[u8]) -> u32 {
    // SAFETY: zlib reads `len` bytes from `data`.
    unsafe { libz_sys::crc32(0, data.as_ptr(), data.len() as libz_sys::uInt) as u32 }
}

struct Entry {
    name: Vec<u8>,
    offset: u64,
    crc: u32,
    size: u64,
    compressed: u64,
    time: DosTime,
}

fn local_header(out: &mut Vec<u8>, e: &Entry) {
    out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
    out.extend_from_slice(&45u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&8u16.to_le_bytes());
    out.extend_from_slice(&e.time.time.to_le_bytes());
    out.extend_from_slice(&e.time.date.to_le_bytes());
    out.extend_from_slice(&e.crc.to_le_bytes());
    out.extend_from_slice(&u32::MAX.to_le_bytes());
    out.extend_from_slice(&u32::MAX.to_le_bytes());
    out.extend_from_slice(&(e.name.len() as u16).to_le_bytes());
    out.extend_from_slice(&20u16.to_le_bytes());
    out.extend_from_slice(&e.name);
    zip64_sizes(out, e);
}

/// The Zip64 extra field: original then compressed size.
fn zip64_sizes(out: &mut Vec<u8>, e: &Entry) {
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(&e.size.to_le_bytes());
    out.extend_from_slice(&e.compressed.to_le_bytes());
}

/// `Zip::OutputStream.write_buffer` with one `put_next_entry` and `write`
/// per file, each entry stamped by `time` (called as it is added).
pub fn write(files: &[(String, Vec<u8>)], mut time: impl FnMut() -> DosTime) -> Result<Vec<u8>, EntryNameError> {
    let mut out = Vec::new();
    // The central directory: names in first-added order, last entry wins.
    let mut directory: Vec<Entry> = Vec::new();
    for (name, content) in files {
        if name.starts_with('/') || name.chars().count() > 65_535 {
            return Err(EntryNameError);
        }
        let offset = out.len() as u64;
        let mut entry = Entry { name: name.as_bytes().to_vec(), offset, crc: 0, size: 0, compressed: 0, time: time() };
        // The header as first written: no CRC, sizes 0.
        local_header(&mut out, &entry);
        let data = deflate(content);
        out.extend_from_slice(&data);
        entry.crc = crc32(content);
        entry.size = content.len() as u64;
        entry.compressed = data.len() as u64;
        match directory.iter_mut().find(|e| e.name == entry.name) {
            Some(slot) => *slot = entry,
            None => directory.push(entry),
        }
    }
    // update_local_headers: the entries in the directory get their sizes.
    for e in &directory {
        let mut header = Vec::with_capacity(50 + e.name.len());
        local_header(&mut header, e);
        let at = e.offset as usize;
        out[at..at + header.len()].copy_from_slice(&header);
    }
    let directory_offset = out.len();
    for e in &directory {
        out.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        out.push(52); // made by 5.2
        out.push(3); // Unix
        out.extend_from_slice(&45u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&8u16.to_le_bytes());
        out.extend_from_slice(&e.time.time.to_le_bytes());
        out.extend_from_slice(&e.time.date.to_le_bytes());
        out.extend_from_slice(&e.crc.to_le_bytes());
        out.extend_from_slice(&u32::MAX.to_le_bytes());
        out.extend_from_slice(&u32::MAX.to_le_bytes());
        out.extend_from_slice(&(e.name.len() as u16).to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // comment
        out.extend_from_slice(&0u16.to_le_bytes()); // disk
        out.extend_from_slice(&1u16.to_le_bytes()); // internal: text
        out.extend_from_slice(&(0o100644u32 << 16).to_le_bytes());
        out.extend_from_slice(&(e.offset as u32).to_le_bytes());
        out.extend_from_slice(&e.name);
        zip64_sizes(&mut out, e);
    }
    let directory_size = out.len() - directory_offset;
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(directory.len() as u16).to_le_bytes());
    out.extend_from_slice(&(directory.len() as u16).to_le_bytes());
    out.extend_from_slice(&(directory_size as u32).to_le_bytes());
    out.extend_from_slice(&(directory_offset as u32).to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    Ok(out)
}
