use super::K;
use std::arch::x86_64::*;

pub(super) fn available() -> bool {
    std::arch::is_x86_feature_detected!("sha") && std::arch::is_x86_feature_detected!("ssse3")
}

#[target_feature(enable = "sha,ssse3")]
pub(super) unsafe fn compress(state: [u32; 8], blocks: &[[u8; 64]]) -> [u32; 8] {
    let [a, b, c, d, e, f, g, h] = state;
    // SHA256RNDS2 uses the most-significant lane first, with state split into ABEF and CDGH.
    let mut abef = _mm_set_epi32(a as i32, b as i32, e as i32, f as i32);
    let mut cdgh = _mm_set_epi32(c as i32, d as i32, g as i32, h as i32);
    let byte_order = _mm_setr_epi8(3, 2, 1, 0, 7, 6, 5, 4, 11, 10, 9, 8, 15, 14, 13, 12);

    for block in blocks {
        let initial_abef = abef;
        let initial_cdgh = cdgh;
        let (chunks, _) = block.as_chunks::<16>();
        let mut message: [__m128i; 4] = std::array::from_fn(|i| {
            // SAFETY: Each chunk holds sixteen bytes and the load allows unaligned addresses.
            let bytes = unsafe { _mm_loadu_si128(chunks[i].as_ptr().cast()) };
            _mm_shuffle_epi8(bytes, byte_order)
        });

        for (i, constants) in K.as_chunks::<4>().0.iter().enumerate() {
            let slot = i % 4;
            if i >= 4 {
                let prior = message[(slot + 3) % 4];
                let partial = _mm_sha256msg1_epu32(message[slot], message[(slot + 1) % 4]);
                let words = _mm_alignr_epi8::<4>(prior, message[(slot + 2) % 4]);
                message[slot] = _mm_sha256msg2_epu32(_mm_add_epi32(partial, words), prior);
            }

            // SAFETY: The chunk holds sixteen bytes and the load allows unaligned addresses.
            let constants = unsafe { _mm_loadu_si128(constants.as_ptr().cast()) };
            let schedule = _mm_add_epi32(message[slot], constants);
            cdgh = _mm_sha256rnds2_epu32(cdgh, abef, schedule);
            abef = _mm_sha256rnds2_epu32(abef, cdgh, _mm_shuffle_epi32::<0x0e>(schedule));
        }

        abef = _mm_add_epi32(abef, initial_abef);
        cdgh = _mm_add_epi32(cdgh, initial_cdgh);
    }

    let mut abef_words = [0u32; 4];
    let mut cdgh_words = [0u32; 4];
    // SAFETY: Both destinations hold sixteen bytes and the stores allow unaligned addresses.
    unsafe {
        _mm_storeu_si128(abef_words.as_mut_ptr().cast(), abef);
        _mm_storeu_si128(cdgh_words.as_mut_ptr().cast(), cdgh);
    }
    let [f, e, b, a] = abef_words;
    let [h, g, d, c] = cdgh_words;
    [a, b, c, d, e, f, g, h]
}
