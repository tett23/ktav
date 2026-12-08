//! gzip decompression of a whole input with `sofel-inflate` (ADR 0039).

use std::io;

/// The largest decompressed output.
pub const LIMIT: usize = 1 << 30;

/// Decompresses every gzip member of `bytes`. Output longer than [`LIMIT`] is an error.
pub fn decompress(bytes: &[u8]) -> io::Result<Vec<u8>> {
    decompress_with_limit(bytes, LIMIT)
}

fn decompress_with_limit(bytes: &[u8], limit: usize) -> io::Result<Vec<u8>> {
    sofel_inflate::gzip(bytes, limit).map_err(|error| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Invalid gzip data: {error:?}"),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A gzip member around ktav's deflate output.
    fn gzip(data: &[u8]) -> Vec<u8> {
        let mut bytes = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 255];
        bytes.extend(crate::deflate::compress(data));
        bytes.extend(sofel_inflate::crc32(data).to_le_bytes());
        bytes.extend((data.len() as u32).to_le_bytes());
        bytes
    }

    #[test]
    fn adr0039_i15_rejects_output_beyond_the_limit() {
        let limit = 1 << 20;
        let exact = vec![0; limit];
        assert_eq!(decompress_with_limit(&gzip(&exact), limit).unwrap(), exact);
        let over = vec![0; limit + 1];
        assert!(decompress_with_limit(&gzip(&over), limit).is_err());
        assert_eq!(LIMIT, 1 << 30);
    }
}
