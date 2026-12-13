use super::K;
use std::arch::aarch64::*;

pub(super) fn available() -> bool {
    std::arch::is_aarch64_feature_detected!("sha2")
}

#[target_feature(enable = "sha2")]
pub(super) unsafe fn compress(mut state: [u32; 8], blocks: &[[u8; 64]]) -> [u32; 8] {
    let (lanes, _) = state.as_chunks_mut::<4>();
    // SAFETY: Each lane holds four u32 values. The loads and stores allow unaligned addresses.
    let mut abcd = unsafe { vld1q_u32(lanes[0].as_ptr()) };
    let mut efgh = unsafe { vld1q_u32(lanes[1].as_ptr()) };

    for block in blocks {
        let initial_abcd = abcd;
        let initial_efgh = efgh;
        let (chunks, _) = block.as_chunks::<16>();
        let mut message: [uint32x4_t; 4] = std::array::from_fn(|i| {
            // SAFETY: Each chunk holds sixteen bytes and the load allows unaligned addresses.
            let bytes = unsafe { vld1q_u8(chunks[i].as_ptr()) };
            vreinterpretq_u32_u8(vrev32q_u8(bytes))
        });

        for (i, constants) in K.as_chunks::<4>().0.iter().enumerate() {
            let slot = i % 4;
            if i >= 4 {
                let partial = vsha256su0q_u32(message[slot], message[(slot + 1) % 4]);
                message[slot] =
                    vsha256su1q_u32(partial, message[(slot + 2) % 4], message[(slot + 3) % 4]);
            }

            // SAFETY: The chunk holds four u32 values and the load allows unaligned addresses.
            let constants = unsafe { vld1q_u32(constants.as_ptr()) };
            let schedule = vaddq_u32(message[slot], constants);
            let next_abcd = vsha256hq_u32(abcd, efgh, schedule);
            efgh = vsha256h2q_u32(efgh, abcd, schedule);
            abcd = next_abcd;
        }

        abcd = vaddq_u32(abcd, initial_abcd);
        efgh = vaddq_u32(efgh, initial_efgh);
    }

    // SAFETY: Both destinations hold four u32 values and the stores allow unaligned addresses.
    unsafe {
        vst1q_u32(lanes[0].as_mut_ptr(), abcd);
        vst1q_u32(lanes[1].as_mut_ptr(), efgh);
    }
    state
}
