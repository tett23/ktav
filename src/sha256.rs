//! SHA-256 as defined by FIPS 180-4.

#[cfg(any(
    all(target_arch = "aarch64", target_endian = "little"),
    target_arch = "x86_64"
))]
#[cfg_attr(target_arch = "aarch64", path = "sha256/aarch64.rs")]
#[cfg_attr(target_arch = "x86_64", path = "sha256/x86_64.rs")]
mod accelerated;

const K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

const INITIAL: [u32; 8] = [
    0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
];

pub(crate) const STREAM_BUFFER_SIZE: usize = 128 * 1024;

/// An incremental SHA-256 computation.
#[derive(Clone, Debug)]
pub struct Sha256 {
    state: [u32; 8],
    block: [u8; 64],
    filled: usize,
    length: u64,
    backend: Backend,
}

impl Default for Sha256 {
    fn default() -> Self {
        Self::new()
    }
}

impl Sha256 {
    pub fn new() -> Self {
        Self {
            state: INITIAL,
            block: [0; 64],
            filled: 0,
            length: 0,
            backend: Backend::detect(),
        }
    }

    pub fn update(&mut self, bytes: impl AsRef<[u8]>) {
        let backend = self.backend;
        self.update_with(bytes.as_ref(), |state, blocks| {
            compress_blocks(backend, state, blocks)
        });
    }

    fn update_with(
        &mut self,
        mut bytes: &[u8],
        compress: impl Fn([u32; 8], &[[u8; 64]]) -> [u32; 8],
    ) {
        self.length = self.length.wrapping_add(bytes.len() as u64);
        if self.filled > 0 {
            let take = bytes.len().min(64 - self.filled);
            self.block[self.filled..self.filled + take].copy_from_slice(&bytes[..take]);
            self.filled += take;
            bytes = &bytes[take..];
            if self.filled < 64 {
                return;
            }
            self.state = compress(self.state, std::slice::from_ref(&self.block));
            self.filled = 0;
        }
        let (blocks, rest) = bytes.as_chunks::<64>();
        self.state = compress(self.state, blocks);
        self.block[..rest.len()].copy_from_slice(rest);
        self.filled = rest.len();
    }

    pub fn finalize(self) -> [u8; 32] {
        let backend = self.backend;
        self.finalize_with(|state, blocks| compress_blocks(backend, state, blocks))
    }

    fn finalize_with(mut self, compress: impl Fn([u32; 8], &[[u8; 64]]) -> [u32; 8]) -> [u8; 32] {
        let bits = self.length.wrapping_mul(8);
        let length_offset = 1 + (119 - self.filled) % 64;
        let mut padding = [0; 72];
        padding[0] = 0x80;
        padding[length_offset..length_offset + 8].copy_from_slice(&bits.to_be_bytes());
        self.update_with(&padding[..length_offset + 8], compress);
        debug_assert_eq!(self.filled, 0);
        let mut digest = [0; 32];
        digest
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(self.state)
            .for_each(|(out, word)| out.copy_from_slice(&word.to_be_bytes()));
        digest
    }
}

/// Returns the SHA-256 digest of `bytes`.
pub fn digest(bytes: impl AsRef<[u8]>) -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.update(bytes);
    hash.finalize()
}

/// Returns `digest` as lowercase hexadecimal.
pub fn hex(digest: [u8; 32]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = [0u8; 64];
    for (i, byte) in digest.into_iter().enumerate() {
        out[i * 2] = HEX[(byte >> 4) as usize];
        out[i * 2 + 1] = HEX[(byte & 0x0f) as usize];
    }
    String::from_utf8(out.into()).expect("hex digits are ASCII")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Backend {
    Scalar,
    #[cfg(any(
        all(target_arch = "aarch64", target_endian = "little"),
        target_arch = "x86_64"
    ))]
    Accelerated,
}

impl Backend {
    fn detect() -> Self {
        #[cfg(any(
            all(target_arch = "aarch64", target_endian = "little"),
            target_arch = "x86_64"
        ))]
        let available = accelerated::available();
        #[cfg(not(any(
            all(target_arch = "aarch64", target_endian = "little"),
            target_arch = "x86_64"
        )))]
        let available = false;
        Self::select(available)
    }

    fn select(available: bool) -> Self {
        match available {
            #[cfg(any(
                all(target_arch = "aarch64", target_endian = "little"),
                target_arch = "x86_64"
            ))]
            true => Self::Accelerated,
            _ => Self::Scalar,
        }
    }
}

fn compress_blocks(backend: Backend, state: [u32; 8], blocks: &[[u8; 64]]) -> [u32; 8] {
    if blocks.is_empty() {
        return state;
    }
    match backend {
        Backend::Scalar => compress_scalar(state, blocks),
        #[cfg(any(
            all(target_arch = "aarch64", target_endian = "little"),
            target_arch = "x86_64"
        ))]
        Backend::Accelerated => {
            // SAFETY: Backend::detect checked every target feature used by accelerated::compress.
            unsafe { accelerated::compress(state, blocks) }
        }
    }
}

fn compress_scalar(state: [u32; 8], blocks: &[[u8; 64]]) -> [u32; 8] {
    blocks.iter().fold(state, compress)
}

fn compress(state: [u32; 8], block: &[u8; 64]) -> [u32; 8] {
    let mut w = [0u32; 64];
    block
        .as_chunks::<4>()
        .0
        .iter()
        .enumerate()
        .for_each(|(i, word)| w[i] = u32::from_be_bytes(*word));
    for i in 16..64 {
        let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
        let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
        w[i] = w[i - 16]
            .wrapping_add(s0)
            .wrapping_add(w[i - 7])
            .wrapping_add(s1);
    }
    let [a, b, c, d, e, f, g, h] = (0..64).fold(state, |[a, b, c, d, e, f, g, h], i| {
        let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
        let ch = (e & f) ^ (!e & g);
        let t1 = h
            .wrapping_add(s1)
            .wrapping_add(ch)
            .wrapping_add(K[i])
            .wrapping_add(w[i]);
        let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
        let maj = (a & b) ^ (a & c) ^ (b & c);
        let t2 = s0.wrapping_add(maj);
        [t1.wrapping_add(t2), a, b, c, d.wrapping_add(t1), e, f, g]
    });
    let mixed = [a, b, c, d, e, f, g, h];
    std::array::from_fn(|i| state[i].wrapping_add(mixed[i]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scalar_digest(input: &[u8], chunk_size: usize) -> [u8; 32] {
        let mut hash = Sha256::new();
        for chunk in input.chunks(chunk_size) {
            hash.update_with(chunk, compress_scalar);
        }
        hash.finalize_with(compress_scalar)
    }

    #[test]
    fn adr0064_i1_all_paths_match_known_answers() {
        for (input, expected) in [
            (
                &b""[..],
                "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
            ),
            (
                &b"abc"[..],
                "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            ),
            (
                &b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"[..],
                "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1",
            ),
        ] {
            assert_eq!(hex(digest(input)), expected);
            assert_eq!(hex(scalar_digest(input, 3)), expected);
        }

        let million_a = vec![b'a'; 1_000_000];
        let expected = "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0";
        assert_eq!(hex(digest(&million_a)), expected);
        assert_eq!(hex(scalar_digest(&million_a, 97)), expected);
    }

    #[test]
    fn adr0064_i1_padding_alignment_and_update_boundaries_match_scalar() {
        let mut seed = 0x6ac1_e273u32;
        let bytes: Vec<_> = (0..1025)
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                seed as u8
            })
            .collect();

        for start in 0..16 {
            for length in [0, 1, 55, 56, 63, 64, 65, 119, 120, 127, 128, 129, 1000] {
                let input = &bytes[start..start + length];
                let expected = scalar_digest(input, 256);
                assert_eq!(digest(input), expected, "start {start}, length {length}");
                for chunk_size in [1, 7, 55, 63, 64, 65, 201] {
                    let mut hash = Sha256::new();
                    for chunk in input.chunks(chunk_size) {
                        hash.update(chunk);
                        hash.update([]);
                    }
                    assert_eq!(
                        hash.finalize(),
                        expected,
                        "start {start}, length {length}, chunk size {chunk_size}"
                    );
                }
            }
        }
    }

    #[test]
    fn adr0064_i2_backend_requires_cpu_features() {
        assert_eq!(Backend::select(false), Backend::Scalar);
        #[cfg(all(target_arch = "aarch64", target_endian = "little"))]
        assert_eq!(
            Backend::detect() == Backend::Accelerated,
            std::arch::is_aarch64_feature_detected!("sha2")
        );
        #[cfg(target_arch = "x86_64")]
        assert_eq!(
            Backend::detect() == Backend::Accelerated,
            std::arch::is_x86_feature_detected!("sha")
                && std::arch::is_x86_feature_detected!("ssse3")
        );
        #[cfg(not(any(
            all(target_arch = "aarch64", target_endian = "little"),
            target_arch = "x86_64"
        )))]
        assert_eq!(Backend::detect(), Backend::Scalar);
    }

    #[test]
    fn adr0070_i1_hex_matches_lowercase_formatting() {
        let reference = |bytes: [u8; 32]| -> String {
            bytes.iter().map(|byte| format!("{byte:02x}")).collect()
        };
        assert_eq!(hex([0u8; 32]), reference([0u8; 32]));
        assert_eq!(hex([0xffu8; 32]), reference([0xffu8; 32]));
        for start in (0..=255u8).step_by(32) {
            let sample = std::array::from_fn(|i| start.wrapping_add(i as u8));
            assert_eq!(hex(sample), reference(sample));
        }
    }

    #[test]
    fn adr0072_i1_streamed_sha256_matches_oneshot() {
        fn digest_reader(mut reader: impl std::io::Read) -> std::io::Result<[u8; 32]> {
            let mut hash = Sha256::new();
            let mut buffer = vec![0u8; STREAM_BUFFER_SIZE];
            loop {
                match reader.read(&mut buffer) {
                    Ok(0) => return Ok(hash.finalize()),
                    Ok(n) => hash.update(&buffer[..n]),
                    Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(error) => return Err(error),
                }
            }
        }

        struct ChunkedReader<'a> {
            data: &'a [u8],
            max_read: usize,
        }

        impl std::io::Read for ChunkedReader<'_> {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                if self.data.is_empty() || buf.is_empty() {
                    return Ok(0);
                }
                let take = self.data.len().min(buf.len()).min(self.max_read);
                buf[..take].copy_from_slice(&self.data[..take]);
                self.data = &self.data[take..];
                Ok(take)
            }
        }

        let max_len = STREAM_BUFFER_SIZE * 2 + 123;
        let mut seed = 0x1357_9bdfu32;
        let payload: Vec<u8> = (0..max_len)
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                seed as u8
            })
            .collect();

        for length in [
            0,
            1,
            63,
            64,
            65,
            STREAM_BUFFER_SIZE - 1,
            STREAM_BUFFER_SIZE,
            STREAM_BUFFER_SIZE + 1,
            max_len,
        ] {
            let input = &payload[..length];
            let expected = digest(input);
            for chunk_size in [1, 64, STREAM_BUFFER_SIZE, max_len.max(1)] {
                let mut hash = Sha256::new();
                for chunk in input.chunks(chunk_size) {
                    hash.update(chunk);
                }
                assert_eq!(
                    hash.finalize(),
                    expected,
                    "length {length}, chunk_size {chunk_size}"
                );
            }
            for max_read in [1, 64, STREAM_BUFFER_SIZE] {
                let got = digest_reader(ChunkedReader {
                    data: input,
                    max_read,
                })
                .unwrap();
                assert_eq!(got, expected, "reader length {length}, max_read {max_read}");
            }
        }
    }
}
