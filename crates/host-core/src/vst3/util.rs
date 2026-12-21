//! Small conversion helpers between Rust strings and VST3 fixed-size buffers.

use std::ffi::c_char;

use vst3::Steinberg::TUID;

/// Decodes a NUL-terminated ASCII/UTF-8 byte buffer (`char8[]`) into a `String`.
pub(crate) fn cstr_array_to_string(buf: &[c_char]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let bytes: Vec<u8> = buf[..len].iter().map(|&c| c as u8).collect();
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Decodes a NUL-terminated UTF-16 buffer (`TChar[]` / `String128`) into a `String`.
pub(crate) fn wstr_to_string(buf: &[u16]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
}

/// Copies `s` into a fixed-size UTF-16 buffer, always leaving a trailing NUL.
pub(crate) fn write_utf16(dst: &mut [u16], s: &str) {
    let mut written = 0;
    for unit in s.encode_utf16() {
        // Keep at least one slot for the terminating NUL.
        if written + 1 >= dst.len() {
            break;
        }
        dst[written] = unit;
        written += 1;
    }
    for slot in dst.iter_mut().skip(written) {
        *slot = 0;
    }
}

/// Converts a VST3 `TUID` to plain bytes for format-agnostic storage.
pub(crate) fn tuid_to_bytes(tuid: &TUID) -> [u8; 16] {
    let mut out = [0u8; 16];
    for (dst, &src) in out.iter_mut().zip(tuid.iter()) {
        *dst = src as u8;
    }
    out
}

/// Converts plain bytes back to a VST3 `TUID`.
pub(crate) fn bytes_to_tuid(bytes: [u8; 16]) -> TUID {
    bytes.map(|b| b as c_char)
}

/// Formats a class id as uppercase hyphenated hexadecimal.
pub(crate) fn cid_to_hex(cid: &[u8; 16]) -> String {
    let hex: String = cid.iter().map(|b| format!("{b:02X}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    )
}
