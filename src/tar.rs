//! Reading the regular files of a tar archive (ADR 0039).
//!
//! Reads ustar headers, the `path` key of pax extended headers and GNU long names
//! (type `L`). Directories, links and other kinds are skipped without reading their
//! contents. A header whose checksum does not match, and a name that is absolute or has
//! a `..` component, are errors.

use std::io::{self, Read};

const BLOCK: usize = 512;
/// The largest extended header or long name read into memory.
const NAME_LIMIT: u64 = 1 << 20;

/// A tar archive read in order from `R`.
pub struct Archive<R> {
    input: R,
    done: bool,
}

impl<R: Read> Archive<R> {
    pub fn new(input: R) -> Self {
        Self { input, done: false }
    }

    /// Every regular file with its contents, in archive order.
    pub fn files(self) -> impl Iterator<Item = io::Result<(String, Vec<u8>)>> {
        self.select(|_| true, u64::MAX)
    }

    /// The regular files whose name `keep` accepts, each read only when at most `limit`
    /// bytes long. Other files are read past without being kept.
    pub fn select(
        mut self,
        mut keep: impl FnMut(&str) -> bool,
        limit: u64,
    ) -> impl Iterator<Item = io::Result<(String, Vec<u8>)>> {
        std::iter::from_fn(move || {
            if self.done {
                return None;
            }
            let next = self.next_file(&mut keep, limit);
            if !matches!(next, Ok(Some(_))) {
                self.done = true;
            }
            next.transpose()
        })
    }

    fn next_file(
        &mut self,
        keep: &mut impl FnMut(&str) -> bool,
        limit: u64,
    ) -> io::Result<Option<(String, Vec<u8>)>> {
        let mut long_name: Option<String> = None;
        loop {
            let Some(header) = self.header()? else {
                return Ok(None);
            };
            let size = number(&header[124..136])?;
            let kind = header[156];
            match kind {
                b'x' | b'L' => {
                    if size > NAME_LIMIT {
                        return Err(invalid("A tar extended header is too large"));
                    }
                    let data = self.data(size)?;
                    let name = if kind == b'L' {
                        Some(text(until_nul(&data))?)
                    } else {
                        pax_path(&data)?
                    };
                    if name.is_some() {
                        long_name = name;
                    }
                }
                b'0' | b'\0' | b'7' => {
                    let name = match long_name.take() {
                        Some(name) => name,
                        None => header_name(&header)?,
                    };
                    let name = clean(&name)?;
                    if name.is_empty() || name.ends_with('/') {
                        self.skip(size)?;
                        continue;
                    }
                    if !keep(&name) {
                        self.skip(size)?;
                        continue;
                    }
                    if size > limit {
                        return Err(invalid(format!("{name} exceeds {limit} bytes")));
                    }
                    return Ok(Some((name, self.data(size)?)));
                }
                _ => {
                    // Names of skipped entries are still checked.
                    let name = match long_name.take() {
                        Some(name) => name,
                        None => header_name(&header)?,
                    };
                    clean(&name)?;
                    self.skip(size)?;
                }
            }
        }
    }

    /// The next header, or `None` at a zero block or the end of the input.
    fn header(&mut self) -> io::Result<Option<[u8; BLOCK]>> {
        let mut block = [0; BLOCK];
        let mut filled = 0;
        while filled < BLOCK {
            match self.input.read(&mut block[filled..])? {
                0 if filled == 0 => return Ok(None),
                0 => return Err(invalid("A truncated tar header")),
                n => filled += n,
            }
        }
        if block.iter().all(|byte| *byte == 0) {
            return Ok(None);
        }
        let recorded = number(&block[148..156])?;
        let sum: u64 = block
            .iter()
            .enumerate()
            .map(|(at, byte)| {
                if (148..156).contains(&at) {
                    u64::from(b' ')
                } else {
                    u64::from(*byte)
                }
            })
            .sum();
        if sum != recorded {
            return Err(invalid("A tar header checksum does not match"));
        }
        Ok(Some(block))
    }

    fn data(&mut self, size: u64) -> io::Result<Vec<u8>> {
        let mut data = Vec::new();
        (&mut self.input).take(size).read_to_end(&mut data)?;
        if data.len() as u64 != size {
            return Err(invalid("A truncated tar member"));
        }
        self.skip_padding(size)?;
        Ok(data)
    }

    fn skip(&mut self, size: u64) -> io::Result<()> {
        let copied = io::copy(&mut (&mut self.input).take(size), &mut io::sink())?;
        if copied != size {
            return Err(invalid("A truncated tar member"));
        }
        self.skip_padding(size)
    }

    fn skip_padding(&mut self, size: u64) -> io::Result<()> {
        let padding = (BLOCK as u64 - size % BLOCK as u64) % BLOCK as u64;
        let copied = io::copy(&mut (&mut self.input).take(padding), &mut io::sink())?;
        if copied != padding {
            return Err(invalid("A truncated tar member"));
        }
        Ok(())
    }
}

/// The name of a header, joined with the ustar prefix. GNU headers use the prefix field
/// for other data.
fn header_name(header: &[u8; BLOCK]) -> io::Result<String> {
    let name = text(until_nul(&header[..100]))?;
    if &header[257..263] == b"ustar\0" {
        let prefix = text(until_nul(&header[345..500]))?;
        if !prefix.is_empty() {
            return Ok(format!("{prefix}/{name}"));
        }
    }
    Ok(name)
}

/// The `path` record of a pax extended header, if any.
fn pax_path(data: &[u8]) -> io::Result<Option<String>> {
    let mut rest = data;
    let mut path = None;
    while !rest.is_empty() {
        let space = rest
            .iter()
            .position(|byte| *byte == b' ')
            .ok_or_else(|| invalid("An invalid pax record"))?;
        let length: usize = std::str::from_utf8(&rest[..space])
            .ok()
            .and_then(|length| length.parse().ok())
            .filter(|length| *length > space + 1 && *length <= rest.len())
            .ok_or_else(|| invalid("An invalid pax record"))?;
        let record = &rest[space + 1..length];
        let record = record
            .strip_suffix(b"\n")
            .ok_or_else(|| invalid("An invalid pax record"))?;
        let equals = record
            .iter()
            .position(|byte| *byte == b'=')
            .ok_or_else(|| invalid("An invalid pax record"))?;
        if &record[..equals] == b"path" {
            path = Some(text(&record[equals + 1..])?);
        }
        rest = &rest[length..];
    }
    Ok(path)
}

/// Removes `.` components and rejects absolute names and `..` components.
fn clean(name: &str) -> io::Result<String> {
    if name.starts_with('/') {
        return Err(invalid(format!("An absolute tar member name {name}")));
    }
    let directory = name.ends_with('/');
    let parts: Vec<&str> = name
        .split('/')
        .filter(|part| !part.is_empty() && *part != ".")
        .collect();
    if parts.contains(&"..") {
        return Err(invalid(format!("A tar member name with .. {name}")));
    }
    let joined = parts.join("/");
    Ok(if directory && !joined.is_empty() {
        format!("{joined}/")
    } else {
        joined
    })
}

/// An octal field, or a base-256 field when the high bit of the first byte is set.
fn number(field: &[u8]) -> io::Result<u64> {
    if field.first().is_some_and(|byte| byte & 0x80 != 0) {
        return field[1..]
            .iter()
            .try_fold(u64::from(field[0] & 0x7f), |value, byte| {
                value.checked_mul(256).map(|value| value + u64::from(*byte))
            })
            .ok_or_else(|| invalid("A tar number is too large"));
    }
    let digits = std::str::from_utf8(until_nul(field))
        .map_err(|_| invalid("An invalid tar number"))?
        .trim_matches(' ');
    if digits.is_empty() {
        return Ok(0);
    }
    u64::from_str_radix(digits, 8).map_err(|_| invalid("An invalid tar number"))
}

fn until_nul(bytes: &[u8]) -> &[u8] {
    let end = bytes
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(bytes.len());
    &bytes[..end]
}

fn text(bytes: &[u8]) -> io::Result<String> {
    String::from_utf8(bytes.to_vec()).map_err(|_| invalid("A tar member name is not UTF-8"))
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}
