//! The `license_kind` of a license document, from its full text (ADR 0017, ADR 0084).
//!
//! Texts are compared as sequences of words: runs of letters and digits, lowercased.
//! Punctuation, quotation marks, Markdown markup and line breaks do not matter, so the
//! same license rendered as plain text, Markdown or a Debian copyright paragraph matches.

use crate::LicenseKind;
use std::sync::OnceLock;

const OFL: &str = include_str!("catalog/ofl-1.1.txt");
// SPDX license-list-data, text/<identifier>.txt.
const MIT: &str = include_str!("catalog/licenses/MIT.txt");
const APACHE: &str = include_str!("catalog/licenses/Apache-2.0.txt");
const IPA: &str = include_str!("catalog/licenses/IPA.txt");
const UBUNTU: &str = include_str!("catalog/licenses/Ubuntu-font-1.0.txt");
const GPL2: &str = include_str!("catalog/licenses/GPL-2.0-only.txt");
const GPL3: &str = include_str!("catalog/licenses/GPL-3.0-only.txt");

/// A license text: the words from `start` to the end of the text, or to and including
/// `end`. A `suffix` text must end the document; others may be followed by more text.
struct Reference {
    kind: LicenseKind,
    words: Vec<String>,
    suffix: bool,
}

fn reference(
    kind: LicenseKind,
    text: &str,
    start: &str,
    end: Option<&str>,
    suffix: bool,
) -> Reference {
    let all = words(text);
    let from = find(&all, &words(start)).expect("the start of a bundled license text");
    let to = end.map_or(all.len(), |end| {
        let end = words(end);
        find(&all[from..], &end).expect("the end of a bundled license text") + from + end.len()
    });
    Reference {
        kind,
        words: all[from..to].to_vec(),
        suffix,
    }
}

fn references() -> &'static [Reference] {
    static REFERENCES: OnceLock<Vec<Reference>> = OnceLock::new();
    REFERENCES.get_or_init(|| {
        let end = Some("END OF TERMS AND CONDITIONS");
        vec![
            reference(LicenseKind::Ofl11, OFL, "PREAMBLE", None, true),
            reference(
                LicenseKind::Mit,
                MIT,
                "Permission is hereby granted",
                None,
                true,
            ),
            reference(
                LicenseKind::Apache20,
                APACHE,
                "TERMS AND CONDITIONS FOR USE, REPRODUCTION, AND DISTRIBUTION 1. Definitions",
                end,
                false,
            ),
            reference(
                LicenseKind::Ipa10,
                IPA,
                "The Licensor provides",
                None,
                false,
            ),
            reference(LicenseKind::Ufl10, UBUNTU, "PREAMBLE", None, true),
            reference(
                LicenseKind::Other,
                GPL2,
                "TERMS AND CONDITIONS FOR COPYING, DISTRIBUTION AND MODIFICATION 0.",
                end,
                false,
            ),
            reference(
                LicenseKind::Other,
                GPL3,
                "TERMS AND CONDITIONS 0. Definitions",
                end,
                false,
            ),
        ]
    })
}

/// The kind of the full license text in `text`, or `None` when it is none of the
/// supported license texts.
pub(crate) fn kind(text: &str) -> Option<LicenseKind> {
    let document = words(text);
    references()
        .iter()
        .find(|reference| {
            if reference.suffix {
                document.ends_with(&reference.words)
            } else {
                find(&document, &reference.words).is_some()
            }
        })
        .map(|reference| reference.kind)
}

/// Whether `text` has a copyright notice: a line that starts with `Copyright` or `©`
/// and names a year, without the `<...>` or `[...]` placeholders of license templates.
pub(crate) fn notice(text: &str) -> bool {
    text.lines().any(|line| {
        let line = line
            .trim_start_matches(|c: char| {
                c.is_whitespace() || matches!(c, '\u{feff}' | '#' | '*' | '>' | '/' | '-' | '`')
            })
            .to_lowercase();
        (line.starts_with("copyright") || line.starts_with('©'))
            && line.chars().any(|c| c.is_ascii_digit())
            && !line.contains(['<', '['])
    })
}

fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect()
}

fn find(haystack: &[String], needle: &[String]) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOTICE: &str = "Copyright (c) 2026 Test Foundry, with Reserved Font Name \"Test\".\n\n";

    #[test]
    fn adr0017_i4_detects_each_license_text_of_the_table() {
        let markdown_ofl = format!(
            "    {NOTICE}This Font Software is licensed under the SIL Open Font License, Version 1.1.\n\n\
             SIL Open Font License\n=====================\n\n{}",
            OFL.lines()
                .skip(2)
                .map(|line| match line {
                    "PREAMBLE" => "Preamble\n--------".to_owned(),
                    line => line.replace('"', "`\""),
                })
                .collect::<Vec<_>>()
                .join("\n")
        );
        let apache_with_appendix =
            format!("{APACHE}\n\nAPPENDIX: How to apply the Apache License.");
        let debian_ofl = format!(
            " {}",
            OFL.lines()
                .map(|line| if line.is_empty() { "." } else { line })
                .collect::<Vec<_>>()
                .join("\n ")
        );
        for (text, expected) in [
            (format!("{NOTICE}{OFL}"), LicenseKind::Ofl11),
            (markdown_ofl, LicenseKind::Ofl11),
            (debian_ofl, LicenseKind::Ofl11),
            (format!("{NOTICE}{MIT}"), LicenseKind::Mit),
            (APACHE.to_owned(), LicenseKind::Apache20),
            (apache_with_appendix, LicenseKind::Apache20),
            (format!("{NOTICE}{IPA}"), LicenseKind::Ipa10),
            (format!("{NOTICE}{UBUNTU}"), LicenseKind::Ufl10),
            (format!("{NOTICE}{GPL2}"), LicenseKind::Other),
            (
                format!(
                    "{NOTICE}{GPL3}\nAs a special exception, if you create a document which uses this font..."
                ),
                LicenseKind::Other,
            ),
        ] {
            assert_eq!(kind(&text), Some(expected), "{}", &text[..80]);
        }
    }

    #[test]
    fn adr0017_i4_rejects_texts_that_match_no_license_of_the_table() {
        let truncated_ofl = OFL.rsplit_once("DEALINGS").unwrap().0;
        for text in [
            "Copyright 2026 Test. This font is licensed under the OFL 1.1.".to_owned(),
            format!("{NOTICE}{truncated_ofl}"),
            format!("{NOTICE}{OFL}\nAdditional restrictions apply to commercial use."),
            format!("{NOTICE}{}", OFL.replace("sold by itself", "sold")),
            APACHE.split_once("END OF TERMS").unwrap().0.to_owned(),
            "Freeware. Do not redistribute.".to_owned(),
        ] {
            assert_eq!(kind(&text), None, "{text:.80}");
        }
    }

    #[test]
    fn adr0017_i4_requires_a_dated_copyright_notice() {
        assert!(notice(NOTICE));
        assert!(notice("# Copyright © 2014 Adobe"));
        assert!(notice("© 2020 Foundry"));
        assert!(!notice(OFL));
        assert!(!notice(MIT));
        assert!(!notice(APACHE));
        assert!(!notice("Copyright Holder. This restriction only applies"));
    }
}
