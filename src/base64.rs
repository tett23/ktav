//! Base64 with the standard alphabet and `=` padding (RFC 4648, section 4).

use std::fmt;

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// The standard alphabet with padding, the only encoding ktav uses.
#[derive(Clone, Copy, Debug)]
pub struct Standard;

pub const STANDARD: Standard = Standard;

/// A character outside the alphabet, or padding in the wrong place or of the wrong length.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DecodeError {
    pub offset: usize,
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Invalid Base64 at byte {}", self.offset)
    }
}

impl std::error::Error for DecodeError {}

impl Standard {
    pub fn encode(&self, bytes: impl AsRef<[u8]>) -> String {
        bytes
            .as_ref()
            .chunks(3)
            .flat_map(|chunk| {
                let block = chunk.iter().enumerate().fold(0_u32, |block, (i, byte)| {
                    block | u32::from(*byte) << (16 - 8 * i)
                });
                (0..4).map(move |i| {
                    if i <= chunk.len() {
                        char::from(ALPHABET[(block >> (18 - 6 * i) & 0x3f) as usize])
                    } else {
                        '='
                    }
                })
            })
            .collect()
    }

    /// Decodes canonical padded Base64: no whitespace, and zero bits after the last byte.
    pub fn decode(&self, text: impl AsRef<[u8]>) -> Result<Vec<u8>, DecodeError> {
        let text = text.as_ref();
        if text.len() % 4 != 0 {
            return Err(DecodeError {
                offset: text.len() - text.len() % 4,
            });
        }
        let blocks = text.len() / 4;
        text.chunks(4).enumerate().try_fold(
            Vec::with_capacity(blocks * 3),
            |mut output, (n, chunk)| {
                let offset = n * 4;
                let padding = chunk.iter().rev().take_while(|byte| **byte == b'=').count();
                if padding > 2 || (padding > 0 && n + 1 != blocks) {
                    return Err(DecodeError {
                        offset: offset + 4 - padding,
                    });
                }
                let block = chunk[..4 - padding].iter().enumerate().try_fold(
                    0_u32,
                    |block, (i, byte)| {
                        value(*byte)
                            .map(|value| block | u32::from(value) << (18 - 6 * i))
                            .ok_or(DecodeError { offset: offset + i })
                    },
                )?;
                let bytes = 3 - padding;
                // Non-zero bits after the last byte would decode two texts to the same bytes.
                if block & (0xff_ffff >> (8 * bytes)) != 0 {
                    return Err(DecodeError {
                        offset: offset + 3 - padding,
                    });
                }
                output.extend((0..bytes).map(|i| (block >> (16 - 8 * i)) as u8));
                Ok(output)
            },
        )
    }
}

fn value(byte: u8) -> Option<u8> {
    match byte {
        b'A'..=b'Z' => Some(byte - b'A'),
        b'a'..=b'z' => Some(byte - b'a' + 26),
        b'0'..=b'9' => Some(byte - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}
