//! The name table of an edited font (ADR 0047, 名前の表).

use super::unsupported_source;
use crate::Result;
use crate::font_data::{decode_name, encode_mac_roman};

/// One name record with its string bytes.
#[derive(Clone)]
struct Record {
    platform: u16,
    encoding: u16,
    language: u16,
    id: u16,
    bytes: Vec<u8>,
}

/// A parsed name table: its format, records and language tags (format 1).
pub(crate) struct Names {
    format: u16,
    records: Vec<Record>,
    lang_tags: Vec<Vec<u8>>,
}

fn word(data: &[u8], at: usize) -> Result<u16> {
    data.get(at..at + 2)
        .map(|bytes| u16::from_be_bytes([bytes[0], bytes[1]]))
        .ok_or_else(|| unsupported_source("The name table is truncated."))
}

fn string(data: &[u8], start: usize, length: u16, offset: u16) -> Result<Vec<u8>> {
    let at = start + usize::from(offset);
    data.get(at..at + usize::from(length))
        .map(<[u8]>::to_vec)
        .ok_or_else(|| unsupported_source("A name string is out of bounds."))
}

impl Names {
    pub(crate) fn read(data: &[u8]) -> Result<Names> {
        let format = word(data, 0)?;
        let count = usize::from(word(data, 2)?);
        let storage = usize::from(word(data, 4)?);
        let records = (0..count)
            .map(|index| {
                let at = 6 + index * 12;
                let [platform, encoding, language, id, length, offset] =
                    [0, 2, 4, 6, 8, 10].map(|field| word(data, at + field));
                Ok(Record {
                    platform: platform?,
                    encoding: encoding?,
                    language: language?,
                    id: id?,
                    bytes: string(data, storage, length?, offset?)?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let mut lang_tags = Vec::new();
        if format == 1 {
            let at = 6 + count * 12;
            for index in 0..usize::from(word(data, at)?) {
                let record = at + 2 + index * 4;
                lang_tags.push(string(
                    data,
                    storage,
                    word(data, record)?,
                    word(data, record + 2)?,
                )?);
            }
        }
        Ok(Names {
            format,
            records,
            lang_tags,
        })
    }

    /// The value of a Windows English record of `id`.
    fn windows(&self, id: u16) -> Option<String> {
        self.records
            .iter()
            .find(|record| {
                (record.platform, record.encoding, record.language, record.id) == (3, 1, 0x409, id)
            })
            .map(|record| decode_name(3, 1, &record.bytes))
    }

    /// The subfamily: name ID 17, else name ID 2, else `Regular`.
    pub(crate) fn subfamily(&self) -> String {
        self.windows(17)
            .or_else(|| self.windows(2))
            .unwrap_or_else(|| "Regular".to_owned())
    }

    /// The table with the names of ADR 0047's table.
    pub(crate) fn edited(&self, values: &[(u16, String)], removed: &[u16]) -> Vec<u8> {
        let mac = self.records.iter().any(|record| record.platform == 1);
        let mut records: Vec<Record> = self
            .records
            .iter()
            .filter(|record| {
                !removed.contains(&record.id) && !values.iter().any(|(id, _)| *id == record.id)
            })
            .cloned()
            .collect();
        for (id, value) in values {
            records.push(Record {
                platform: 3,
                encoding: 1,
                language: 0x409,
                id: *id,
                bytes: value.encode_utf16().flat_map(u16::to_be_bytes).collect(),
            });
            if mac && let Some(bytes) = encode_mac_roman(value) {
                records.push(Record {
                    platform: 1,
                    encoding: 0,
                    language: 0,
                    id: *id,
                    bytes,
                });
            }
        }
        records
            .sort_by_key(|record| (record.platform, record.encoding, record.language, record.id));
        let tags = if self.format == 1 {
            2 + 4 * self.lang_tags.len()
        } else {
            0
        };
        let storage_offset = 6 + 12 * records.len() + tags;
        let mut storage: Vec<u8> = Vec::new();
        let mut put = |bytes: &[u8]| {
            let offset = storage.len();
            storage.extend(bytes);
            (bytes.len() as u16, offset as u16)
        };
        let mut table = Vec::new();
        for value in [self.format, records.len() as u16, storage_offset as u16] {
            table.extend(value.to_be_bytes());
        }
        let mut header = Vec::new();
        for record in &records {
            let (length, offset) = put(&record.bytes);
            for value in [
                record.platform,
                record.encoding,
                record.language,
                record.id,
                length,
                offset,
            ] {
                header.extend(value.to_be_bytes());
            }
        }
        if self.format == 1 {
            header.extend((self.lang_tags.len() as u16).to_be_bytes());
            for tag in &self.lang_tags {
                let (length, offset) = put(tag);
                header.extend(length.to_be_bytes());
                header.extend(offset.to_be_bytes());
            }
        }
        table.extend(header);
        table.extend(storage);
        table
    }
}

/// The subfamilies that keep the family in name ID 1.
const RIBBI: [&str; 4] = ["Regular", "Italic", "Bold", "Bold Italic"];

/// The PostScript name (ADR 0047, 名前の表): the family and the subfamily
/// without spaces, or `Ktav-` and a digest when that has other characters
/// than ASCII letters, digits and `-`, or more than 63 characters.
pub(crate) fn postscript_name(family: &str, subfamily: &str) -> String {
    let name = format!("{}-{}", family.replace(' ', ""), subfamily.replace(' ', ""));
    if name.len() <= 63 && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
        name
    } else {
        format!(
            "Ktav-{}",
            &crate::sha256(format!("{family}-{subfamily}").as_bytes())[..24]
        )
    }
}

/// The rewritten names and the removed name IDs of ADR 0047's table.
pub(crate) fn values(
    family: &str,
    subfamily: &str,
    unique_version: &str,
    version: Option<&str>,
    postscript: &str,
) -> (Vec<(u16, String)>, Vec<u16>) {
    let mut values = vec![
        (3, format!("{unique_version};{postscript}")),
        (6, postscript.to_owned()),
    ];
    if let Some(version) = version {
        values.push((5, format!("Version {version}")));
    }
    let mut removed = vec![18, 20, 21, 25];
    if RIBBI.contains(&subfamily) {
        values.push((1, family.to_owned()));
        values.push((2, subfamily.to_owned()));
        values.push((
            4,
            if subfamily == "Regular" {
                family.to_owned()
            } else {
                format!("{family} {subfamily}")
            },
        ));
        removed.extend([16, 17]);
    } else {
        let (rest, style) = ["Bold Italic", "Italic", "Bold"]
            .iter()
            .find_map(|style| {
                subfamily
                    .strip_suffix(style)
                    .and_then(|rest| rest.strip_suffix(' '))
                    .map(|rest| (rest, *style))
            })
            .unwrap_or((subfamily, "Regular"));
        values.push((1, format!("{family} {rest}")));
        values.push((2, style.to_owned()));
        values.push((4, format!("{family} {subfamily}")));
        values.push((16, family.to_owned()));
        values.push((17, subfamily.to_owned()));
    }
    values.sort();
    (values, removed)
}
