//! DEFLATE compression (RFC 1951): LZ77 over a 32 KiB window with hash
//! chains and lazy matching, followed by dynamic Huffman blocks.
//!
//! When the whole stream would be longer than storing the input in stored
//! blocks of 65,535 bytes, the stored blocks are returned instead, so the
//! output never exceeds `n + 5 * ceil(n / 65535) + 5` bytes.

const WINDOW: usize = 32 * 1024;
const MIN_MATCH: usize = 3;
const MAX_MATCH: usize = 258;
const HASH_BITS: u32 = 15;
const MAX_CHAIN: usize = 128;
const NICE_MATCH: usize = 128;
const LAZY_LIMIT: usize = 16;
const TOO_FAR: usize = 4096;
const STORED_MAX: usize = 65_535;
/// A block covers at most this many input bytes, so it can fall back to one stored block.
const BLOCK_BYTES: usize = STORED_MAX - 2 * MAX_MATCH;
const BLOCK_TOKENS: usize = 16 * 1024;

const LENGTH_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const LENGTH_EXTRA: [u8; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DISTANCE_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DISTANCE_EXTRA: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];
const CODE_LENGTH_ORDER: [usize; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];

#[derive(Clone, Copy, Debug)]
enum Token {
    Literal(u8),
    Match { length: u16, distance: u16 },
}

/// A run of tokens and the input bytes they cover.
struct Block {
    tokens: Vec<Token>,
    start: usize,
    end: usize,
}

/// Compresses `input` into a raw DEFLATE stream.
pub fn compress(input: &[u8]) -> Vec<u8> {
    let stored = stored_stream(input);
    if input.is_empty() {
        return stored;
    }
    let blocks = tokenize(input);
    let last = blocks.len() - 1;
    let compressed = blocks
        .iter()
        .enumerate()
        .fold(BitWriter::default(), |writer, (index, block)| {
            write_block(writer, input, block, index == last)
        })
        .finish();
    if compressed.len() > stored.len() {
        stored
    } else {
        compressed
    }
}

/// The input as stored blocks of at most 65,535 bytes.
fn stored_stream(input: &[u8]) -> Vec<u8> {
    let chunks = input.chunks(STORED_MAX).collect::<Vec<_>>();
    let chunks = if chunks.is_empty() {
        vec![&input[..0]]
    } else {
        chunks
    };
    let last = chunks.len() - 1;
    chunks
        .iter()
        .enumerate()
        .flat_map(|(index, chunk)| {
            let length = chunk.len() as u16;
            [u8::from(index == last)]
                .into_iter()
                .chain(length.to_le_bytes())
                .chain((!length).to_le_bytes())
                .chain(chunk.iter().copied())
        })
        .collect()
}

struct Matcher<'a> {
    input: &'a [u8],
    head: Vec<usize>,
    prev: Vec<usize>,
}

impl<'a> Matcher<'a> {
    fn new(input: &'a [u8]) -> Self {
        Self {
            input,
            head: vec![0; 1 << HASH_BITS],
            prev: vec![0; WINDOW],
        }
    }

    fn hash(&self, position: usize) -> usize {
        let bytes = &self.input[position..position + MIN_MATCH];
        let value = u32::from(bytes[0]) << 16 | u32::from(bytes[1]) << 8 | u32::from(bytes[2]);
        (value.wrapping_mul(0x9E37_79B1) >> (32 - HASH_BITS)) as usize
    }

    /// Records `position` as the newest entry of its hash chain.
    fn insert(&mut self, position: usize) {
        if position + MIN_MATCH <= self.input.len() {
            let hash = self.hash(position);
            self.prev[position % WINDOW] = self.head[hash];
            self.head[hash] = position + 1;
        }
    }

    /// Finds the longest earlier match for `position`, then inserts it.
    fn find(&mut self, position: usize) -> (usize, usize) {
        let input = self.input;
        let limit = (input.len() - position).min(MAX_MATCH);
        if limit < MIN_MATCH {
            return (0, 0);
        }
        let mut best = (0, 0);
        let mut candidate = self.head[self.hash(position)];
        let mut chain = 0;
        while candidate != 0 && chain < MAX_CHAIN {
            let earlier = candidate - 1;
            let distance = position - earlier;
            if distance > WINDOW {
                break;
            }
            if input[earlier + best.0] == input[position + best.0] || best.0 == 0 {
                let length = input[earlier..earlier + limit]
                    .iter()
                    .zip(&input[position..position + limit])
                    .take_while(|(a, b)| a == b)
                    .count();
                if length > best.0 {
                    best = (length, distance);
                    if length >= NICE_MATCH.min(limit) {
                        break;
                    }
                }
            }
            let next = self.prev[earlier % WINDOW];
            if next >= candidate {
                break;
            }
            candidate = next;
            chain += 1;
        }
        self.insert(position);
        if best.0 < MIN_MATCH || (best.0 == MIN_MATCH && best.1 > TOO_FAR) {
            (0, 0)
        } else {
            best
        }
    }
}

/// Splits the input into LZ77 tokens grouped into blocks.
fn tokenize(input: &[u8]) -> Vec<Block> {
    let mut matcher = Matcher::new(input);
    let mut blocks = Vec::new();
    let mut tokens = Vec::new();
    let mut start = 0;
    // A position whose token is not decided yet, with the match found there.
    let mut held: Option<(usize, usize)> = None;
    let mut position = 0;
    let emit_match = |tokens: &mut Vec<Token>, (length, distance): (usize, usize)| {
        tokens.push(Token::Match {
            length: length as u16,
            distance: distance as u16,
        })
    };
    while position < input.len() {
        let found = matcher.find(position);
        let mut next = position + 1;
        match held {
            Some(previous) if previous.0 >= MIN_MATCH && found.0 <= previous.0 => {
                emit_match(&mut tokens, previous);
                let end = position - 1 + previous.0;
                (position + 1..end).for_each(|skipped| matcher.insert(skipped));
                held = None;
                next = end;
            }
            Some(_) => {
                tokens.push(Token::Literal(input[position - 1]));
                held = Some(found);
            }
            None => held = Some(found),
        }
        if let Some(current) = held.filter(|current| current.0 >= LAZY_LIMIT) {
            emit_match(&mut tokens, current);
            let end = position + current.0;
            (position + 1..end).for_each(|skipped| matcher.insert(skipped));
            held = None;
            next = end;
        }
        position = next;
        let decided = if held.is_some() {
            position - 1
        } else {
            position
        };
        if tokens.len() >= BLOCK_TOKENS || decided - start >= BLOCK_BYTES {
            blocks.push(Block {
                tokens: std::mem::take(&mut tokens),
                start,
                end: decided,
            });
            start = decided;
        }
    }
    if held.is_some() {
        tokens.push(Token::Literal(input[input.len() - 1]));
    }
    if !tokens.is_empty() || blocks.is_empty() {
        blocks.push(Block {
            tokens,
            start,
            end: input.len(),
        });
    }
    blocks
}

fn length_symbol(length: u16) -> usize {
    LENGTH_BASE
        .iter()
        .rposition(|&base| base <= length)
        .unwrap()
}

fn distance_symbol(distance: u16) -> usize {
    DISTANCE_BASE
        .iter()
        .rposition(|&base| base <= distance)
        .unwrap()
}

/// Huffman code lengths limited to `limit` bits; at least two symbols get a code.
fn code_lengths(frequencies: &[u32], limit: u8) -> Vec<u8> {
    let mut used = frequencies
        .iter()
        .enumerate()
        .filter(|(_, frequency)| **frequency > 0)
        .map(|(symbol, frequency)| (*frequency, symbol))
        .collect::<Vec<_>>();
    let padding = (0..frequencies.len())
        .filter(|symbol| frequencies[*symbol] == 0)
        .take(2usize.saturating_sub(used.len()))
        .map(|symbol| (1, symbol))
        .collect::<Vec<_>>();
    used.extend(padding);
    used.sort_unstable();
    let depths = huffman_depths(&used.iter().map(|(f, _)| u64::from(*f)).collect::<Vec<_>>());
    // Count codes per length, clamping long codes, then repair the Kraft sum.
    let limit = usize::from(limit);
    let mut counts = vec![0u32; limit + 1];
    depths
        .iter()
        .for_each(|depth| counts[(*depth).min(limit)] += 1);
    let full = 1u64 << limit;
    let mut total = (1..=limit)
        .map(|length| u64::from(counts[length]) << (limit - length))
        .sum::<u64>();
    while total > full {
        counts[limit] -= 1;
        if let Some(length) = (1..limit).rev().find(|length| counts[*length] > 0) {
            counts[length] -= 1;
            counts[length + 1] += 2;
        }
        total -= 1;
    }
    // The most frequent symbols take the shortest codes.
    let lengths_in_order = (1..=limit)
        .flat_map(|length| std::iter::repeat_n(length as u8, counts[length] as usize))
        .collect::<Vec<_>>();
    let mut lengths = vec![0u8; frequencies.len()];
    used.iter()
        .rev()
        .zip(lengths_in_order)
        .for_each(|((_, symbol), length)| lengths[*symbol] = length);
    lengths
}

/// Depths of the leaves of a Huffman tree built from ascending weights.
fn huffman_depths(weights: &[u64]) -> Vec<usize> {
    let leaves = weights.len();
    let mut parent = vec![usize::MAX; 2 * leaves - 1];
    let mut node_weight = weights.to_vec();
    let (mut next_leaf, mut next_node) = (0, leaves);
    for created in leaves..2 * leaves - 1 {
        let mut pick = || {
            let leaf_first = next_leaf < leaves
                && (next_node >= created || weights[next_leaf] <= node_weight[next_node]);
            if leaf_first {
                next_leaf += 1;
                next_leaf - 1
            } else {
                next_node += 1;
                next_node - 1
            }
        };
        let (a, b) = (pick(), pick());
        node_weight.push(node_weight[a] + node_weight[b]);
        parent[a] = created;
        parent[b] = created;
    }
    let mut depth = vec![0; 2 * leaves - 1];
    (leaves..2 * leaves - 1)
        .rev()
        .skip(1)
        .for_each(|node| depth[node] = depth[parent[node]] + 1);
    (0..leaves).map(|leaf| depth[parent[leaf]] + 1).collect()
}

/// Canonical codes (RFC 1951, 3.2.2), bit-reversed for LSB-first output.
fn canonical_codes(lengths: &[u8]) -> Vec<u16> {
    let max = lengths.iter().copied().max().unwrap_or(0) as usize;
    let mut counts = vec![0u16; max + 1];
    lengths
        .iter()
        .filter(|length| **length > 0)
        .for_each(|length| counts[*length as usize] += 1);
    let mut next = vec![0u16; max + 2];
    (1..=max).fold(0u16, |code, bits| {
        let code = (code + counts[bits - 1]) << 1;
        next[bits] = code;
        code
    });
    lengths
        .iter()
        .map(|&length| {
            if length == 0 {
                return 0;
            }
            let code = next[length as usize];
            next[length as usize] += 1;
            code.reverse_bits() >> (16 - length)
        })
        .collect()
}

/// Run-length encodes code lengths with symbols 16, 17 and 18.
fn encode_lengths(lengths: &[u8]) -> Vec<(u8, u8)> {
    let mut out = Vec::new();
    let mut index = 0;
    while index < lengths.len() {
        let value = lengths[index];
        let run = lengths[index..]
            .iter()
            .take_while(|length| **length == value)
            .count();
        let mut left = run;
        if value == 0 {
            while left >= 11 {
                let take = left.min(138);
                out.push((18, (take - 11) as u8));
                left -= take;
            }
            if left >= 3 {
                out.push((17, (left - 3) as u8));
                left = 0;
            }
        } else {
            out.push((value, 0));
            left -= 1;
            while left >= 3 {
                let take = left.min(6);
                out.push((16, (take - 3) as u8));
                left -= take;
            }
        }
        out.extend(std::iter::repeat_n((value, 0), left));
        index += run;
    }
    out
}

fn extra_bits(symbol: u8) -> u8 {
    match symbol {
        16 => 2,
        17 => 3,
        18 => 7,
        _ => 0,
    }
}

struct DynamicBlock {
    literal_lengths: Vec<u8>,
    distance_lengths: Vec<u8>,
    header: Vec<(u8, u8)>,
    code_length_lengths: Vec<u8>,
    code_length_count: usize,
    bits: u64,
}

fn plan_dynamic(tokens: &[Token]) -> DynamicBlock {
    let mut literal_frequencies = vec![0u32; 286];
    let mut distance_frequencies = vec![0u32; 30];
    literal_frequencies[256] = 1;
    tokens.iter().for_each(|token| match *token {
        Token::Literal(byte) => literal_frequencies[usize::from(byte)] += 1,
        Token::Match { length, distance } => {
            literal_frequencies[257 + length_symbol(length)] += 1;
            distance_frequencies[distance_symbol(distance)] += 1;
        }
    });
    let literal_lengths = code_lengths(&literal_frequencies, 15);
    let distance_lengths = code_lengths(&distance_frequencies, 15);
    let literal_count = 257.max(literal_lengths.iter().rposition(|l| *l > 0).unwrap_or(0) + 1);
    let distance_count = 1.max(distance_lengths.iter().rposition(|l| *l > 0).unwrap_or(0) + 1);
    let header = encode_lengths(
        &[
            &literal_lengths[..literal_count],
            &distance_lengths[..distance_count],
        ]
        .concat(),
    );
    let mut code_length_frequencies = vec![0u32; 19];
    header
        .iter()
        .for_each(|(symbol, _)| code_length_frequencies[usize::from(*symbol)] += 1);
    let code_length_lengths = code_lengths(&code_length_frequencies, 7);
    let code_length_count = 4.max(
        CODE_LENGTH_ORDER
            .iter()
            .rposition(|symbol| code_length_lengths[*symbol] > 0)
            .unwrap_or(0)
            + 1,
    );
    let header_bits = 3
        + 5
        + 5
        + 4
        + 3 * code_length_count as u64
        + header
            .iter()
            .map(|(symbol, _)| {
                u64::from(code_length_lengths[usize::from(*symbol)] + extra_bits(*symbol))
            })
            .sum::<u64>();
    let body_bits = tokens
        .iter()
        .map(|token| match *token {
            Token::Literal(byte) => u64::from(literal_lengths[usize::from(byte)]),
            Token::Match { length, distance } => {
                let l = length_symbol(length);
                let d = distance_symbol(distance);
                u64::from(
                    literal_lengths[257 + l]
                        + LENGTH_EXTRA[l]
                        + distance_lengths[d]
                        + DISTANCE_EXTRA[d],
                )
            }
        })
        .sum::<u64>()
        + u64::from(literal_lengths[256]);
    DynamicBlock {
        literal_lengths: literal_lengths[..literal_count].to_vec(),
        distance_lengths: distance_lengths[..distance_count].to_vec(),
        header,
        code_length_lengths,
        code_length_count,
        bits: header_bits + body_bits,
    }
}

fn write_block(writer: BitWriter, input: &[u8], block: &Block, last: bool) -> BitWriter {
    let plan = plan_dynamic(&block.tokens);
    let length = block.end - block.start;
    let pad = (8 - (writer.bit_count + 3) % 8) % 8;
    let stored_bits = 3 + pad as u64 + 32 + 8 * length as u64;
    if stored_bits <= plan.bits {
        write_stored(writer, &input[block.start..block.end], last)
    } else {
        write_dynamic(writer, &block.tokens, &plan, last)
    }
}

fn write_stored(writer: BitWriter, bytes: &[u8], last: bool) -> BitWriter {
    let length = bytes.len() as u16;
    let mut writer = writer.bits(u32::from(last), 3).align();
    writer.bytes.extend(length.to_le_bytes());
    writer.bytes.extend((!length).to_le_bytes());
    writer.bytes.extend_from_slice(bytes);
    writer.bit_count = 8 * writer.bytes.len();
    writer
}

fn write_dynamic(
    writer: BitWriter,
    tokens: &[Token],
    plan: &DynamicBlock,
    last: bool,
) -> BitWriter {
    let literal_codes = canonical_codes(&plan.literal_lengths);
    let distance_codes = canonical_codes(&plan.distance_lengths);
    let code_length_codes = canonical_codes(&plan.code_length_lengths);
    let writer = writer
        .bits(u32::from(last) | 0b100, 3)
        .bits(plan.literal_lengths.len() as u32 - 257, 5)
        .bits(plan.distance_lengths.len() as u32 - 1, 5)
        .bits(plan.code_length_count as u32 - 4, 4);
    let writer = CODE_LENGTH_ORDER[..plan.code_length_count]
        .iter()
        .fold(writer, |writer, symbol| {
            writer.bits(u32::from(plan.code_length_lengths[*symbol]), 3)
        });
    let writer = plan.header.iter().fold(writer, |writer, (symbol, extra)| {
        let symbol = usize::from(*symbol);
        writer
            .bits(
                u32::from(code_length_codes[symbol]),
                plan.code_length_lengths[symbol],
            )
            .bits(u32::from(*extra), extra_bits(symbol as u8))
    });
    let literal = |writer: BitWriter, symbol: usize| {
        writer.bits(
            u32::from(literal_codes[symbol]),
            plan.literal_lengths[symbol],
        )
    };
    let writer = tokens.iter().fold(writer, |writer, token| match *token {
        Token::Literal(byte) => literal(writer, usize::from(byte)),
        Token::Match { length, distance } => {
            let l = length_symbol(length);
            let d = distance_symbol(distance);
            literal(writer, 257 + l)
                .bits(u32::from(length - LENGTH_BASE[l]), LENGTH_EXTRA[l])
                .bits(u32::from(distance_codes[d]), plan.distance_lengths[d])
                .bits(u32::from(distance - DISTANCE_BASE[d]), DISTANCE_EXTRA[d])
        }
    });
    literal(writer, 256)
}

/// An LSB-first bit writer.
#[derive(Default)]
struct BitWriter {
    bytes: Vec<u8>,
    pending: u64,
    bit_count: usize,
}

impl BitWriter {
    fn bits(mut self, value: u32, count: u8) -> Self {
        self.pending |= u64::from(value) << self.held();
        self.bit_count += usize::from(count);
        self.flush_full()
    }

    fn flush_full(mut self) -> Self {
        while self.held() >= 8 {
            self.bytes.push(self.pending as u8);
            self.pending >>= 8;
        }
        self
    }

    fn held(&self) -> usize {
        self.bit_count - 8 * self.bytes.len()
    }

    fn align(mut self) -> Self {
        if self.held() > 0 {
            self.bytes.push(self.pending as u8);
            self.pending = 0;
        }
        self.bit_count = 8 * self.bytes.len();
        self
    }

    fn finish(self) -> Vec<u8> {
        self.align().bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adr0039_i2_code_lengths_respect_the_limit() {
        // Fibonacci frequencies force a deep tree.
        let frequencies = std::iter::successors(Some((1u32, 1u32)), |(a, b)| Some((*b, a + b)))
            .map(|(a, _)| a)
            .take(30)
            .collect::<Vec<_>>();
        let lengths = code_lengths(&frequencies, 15);
        assert!(lengths.iter().all(|length| (1..=15).contains(length)));
        let kraft = lengths
            .iter()
            .map(|length| 1u64 << (15 - length))
            .sum::<u64>();
        assert_eq!(kraft, 1 << 15);
    }
}
