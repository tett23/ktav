//! The part of JSON Schema draft-07 that the CycloneDX 1.6 schema uses (ADR 0093).
//!
//! A keyword, pattern or format that this checker does not know is a panic, so that
//! a rule is never skipped silently.

use serde_json::Value;
use std::{collections::BTreeMap, sync::OnceLock};

const BOM: &str = "bom-1.6.schema.json";

fn schemas() -> &'static BTreeMap<&'static str, Value> {
    static SCHEMAS: OnceLock<BTreeMap<&'static str, Value>> = OnceLock::new();
    SCHEMAS.get_or_init(|| {
        [
            (BOM, include_str!("../fixtures/adr0093/bom-1.6.schema.json")),
            (
                "spdx.schema.json",
                include_str!("../fixtures/adr0093/spdx.schema.json"),
            ),
            (
                "jsf-0.82.schema.json",
                include_str!("../fixtures/adr0093/jsf-0.82.schema.json"),
            ),
        ]
        .map(|(name, text)| (name, serde_json::from_str(text).unwrap()))
        .into()
    })
}

/// Where `document` breaks the CycloneDX 1.6 schema.
pub fn cyclonedx_errors(document: &Value) -> Vec<String> {
    errors(BOM, &schemas()[BOM], document, "$")
}

fn errors(file: &str, schema: &Value, value: &Value, at: &str) -> Vec<String> {
    let rules = match schema {
        Value::Bool(true) => return Vec::new(),
        Value::Bool(false) => return vec![format!("{at}: not allowed")],
        _ => schema.as_object().unwrap(),
    };
    // Draft-07 ignores everything next to a reference.
    if let Some(reference) = rules.get("$ref") {
        let (name, pointer) = reference
            .as_str()
            .unwrap()
            .split_once('#')
            .unwrap_or((reference.as_str().unwrap(), ""));
        let name = if name.is_empty() { file } else { name };
        let target = schemas()[name].pointer(pointer).unwrap();
        return errors(name, target, value, at);
    }
    rules
        .iter()
        .flat_map(|(keyword, rule)| keyword_errors(file, rules, keyword, rule, value, at))
        .collect()
}

fn keyword_errors(
    file: &str,
    rules: &serde_json::Map<String, Value>,
    keyword: &str,
    rule: &Value,
    value: &Value,
    at: &str,
) -> Vec<String> {
    let check = |schema: &Value| errors(file, schema, value, at);
    let passing = || {
        let schemas = rule.as_array().unwrap();
        schemas
            .iter()
            .filter(|schema| check(schema).is_empty())
            .count()
    };
    let expect = |holds: bool| {
        if holds {
            Vec::new()
        } else {
            vec![format!("{at}: {keyword} {}", brief(rule))]
        }
    };
    let size = rule.as_u64().unwrap_or_default() as usize;
    match keyword {
        "$schema" | "$id" | "$comment" | "title" | "description" | "examples" | "default"
        | "definitions" | "deprecated" | "meta:enum" | "then" | "additionalItems" => Vec::new(),
        "type" => expect(match rule {
            Value::String(name) => is_type(name, value),
            names => names
                .as_array()
                .unwrap()
                .iter()
                .any(|name| is_type(name.as_str().unwrap(), value)),
        }),
        "enum" => expect(rule.as_array().unwrap().contains(value)),
        "const" => expect(rule == value),
        "anyOf" => expect(passing() > 0),
        "oneOf" => expect(passing() == 1),
        "allOf" => rule.as_array().unwrap().iter().flat_map(check).collect(),
        "if" => match rules.get("then") {
            Some(then) if check(rule).is_empty() => check(then),
            _ => Vec::new(),
        },
        "pattern" => expect(
            value
                .as_str()
                .is_none_or(|text| matches(rule.as_str().unwrap(), text)),
        ),
        "format" => expect(
            value
                .as_str()
                .is_none_or(|text| has_format(rule.as_str().unwrap(), text)),
        ),
        "minLength" => expect(
            value
                .as_str()
                .is_none_or(|text| text.chars().count() >= size),
        ),
        "maxLength" => expect(
            value
                .as_str()
                .is_none_or(|text| text.chars().count() <= size),
        ),
        "minimum" => expect(value.as_f64().is_none_or(|n| n >= rule.as_f64().unwrap())),
        "maximum" => expect(value.as_f64().is_none_or(|n| n <= rule.as_f64().unwrap())),
        "minItems" => expect(value.as_array().is_none_or(|items| items.len() >= size)),
        "maxItems" => expect(value.as_array().is_none_or(|items| items.len() <= size)),
        "uniqueItems" => expect(value.as_array().is_none_or(|items| {
            items
                .iter()
                .enumerate()
                .all(|(index, item)| !items[..index].contains(item))
        })),
        "items" => {
            let items = value.as_array().map_or(&[][..], Vec::as_slice);
            items
                .iter()
                .enumerate()
                .flat_map(|(index, item)| {
                    let schema = match rule.as_array() {
                        Some(tuple) => tuple.get(index).unwrap_or(&rules["additionalItems"]),
                        None => rule,
                    };
                    errors(file, schema, item, &format!("{at}[{index}]"))
                })
                .collect()
        }
        "required" => {
            let Some(object) = value.as_object() else {
                return Vec::new();
            };
            rule.as_array()
                .unwrap()
                .iter()
                .map(|name| name.as_str().unwrap())
                .filter(|name| !object.contains_key(*name))
                .map(|name| format!("{at}: no {name}"))
                .collect()
        }
        "properties" => {
            let Some(object) = value.as_object() else {
                return Vec::new();
            };
            rule.as_object()
                .unwrap()
                .iter()
                .filter_map(|(name, schema)| Some((name, schema, object.get(name)?)))
                .flat_map(|(name, schema, value)| {
                    errors(file, schema, value, &format!("{at}.{name}"))
                })
                .collect()
        }
        "additionalProperties" => {
            let Some(object) = value.as_object() else {
                return Vec::new();
            };
            let known = rules.get("properties").and_then(Value::as_object);
            object
                .iter()
                .filter(|(name, _)| !known.is_some_and(|known| known.contains_key(*name)))
                .flat_map(|(name, value)| errors(file, rule, value, &format!("{at}.{name}")))
                .collect()
        }
        "dependencies" => {
            let Some(object) = value.as_object() else {
                return Vec::new();
            };
            rule.as_object()
                .unwrap()
                .iter()
                .filter(|(name, _)| object.contains_key(*name))
                .flat_map(|(_, names)| names.as_array().unwrap())
                .map(|name| name.as_str().unwrap())
                .filter(|name| !object.contains_key(*name))
                .map(|name| format!("{at}: no {name}"))
                .collect()
        }
        _ => panic!("{file} at {at}: the checker does not know {keyword}"),
    }
}

fn brief(rule: &Value) -> String {
    rule.to_string().chars().take(80).collect()
}

fn is_type(name: &str, value: &Value) -> bool {
    match name {
        "object" => value.is_object(),
        "array" => value.is_array(),
        "string" => value.is_string(),
        "boolean" => value.is_boolean(),
        "number" => value.is_number(),
        "integer" => value.is_i64() || value.is_u64(),
        "null" => value.is_null(),
        _ => panic!("the checker does not know the type {name}"),
    }
}

fn matches(pattern: &str, text: &str) -> bool {
    let hex = |text: &str| text.bytes().all(|byte| byte.is_ascii_hexdigit());
    let media = |text: &str| {
        !text.is_empty()
            && text.bytes().all(|byte| {
                byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"-+.".contains(&byte)
            })
    };
    match pattern {
        "^([a-fA-F0-9]{32}|[a-fA-F0-9]{40}|[a-fA-F0-9]{64}|[a-fA-F0-9]{96}|[a-fA-F0-9]{128})$" => {
            matches!(text.len(), 32 | 40 | 64 | 96 | 128) && hex(text)
        }
        "^[-+a-z0-9.]+/[-+a-z0-9.]+$" => text
            .split_once('/')
            .is_some_and(|(kind, subtype)| media(kind) && media(subtype)),
        // The BOM-Link alternative of a URL. ktav does not write one.
        _ if pattern.starts_with("^urn:cdx:") => {
            assert!(!text.starts_with("urn:cdx:"), "unexpected BOM-Link {text}");
            false
        }
        _ => panic!("the checker does not know the pattern {pattern}"),
    }
}

fn has_format(format: &str, text: &str) -> bool {
    match format {
        "iri-reference" => is_iri_reference(text),
        _ => panic!("the checker does not know the format {format}"),
    }
}

/// RFC 3987 IRI-reference, without the syntax inside an authority.
pub fn is_iri_reference(text: &str) -> bool {
    let bytes = text.as_bytes();
    let characters = text.char_indices().all(|(at, character)| match character {
        '%' => bytes
            .get(at + 1..at + 3)
            .is_some_and(|digits| digits.iter().all(u8::is_ascii_hexdigit)),
        'a'..='z' | 'A'..='Z' | '0'..='9' => true,
        _ if character.is_ascii() => "-._~:/?#@!$&'()*+,;=".contains(character),
        '\u{a0}'..='\u{d7ff}' | '\u{f900}'..='\u{fdcf}' | '\u{fdf0}'..='\u{ffef}' => {
            // RFC 3987 4.1: bidirectional formatting characters are not allowed.
            !matches!(character, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}')
        }
        _ => character >= '\u{10000}' && (character as u32 & 0xffff) < 0xfffe,
    });
    let path = text.split(['?', '#']).next().unwrap_or_default();
    let scheme = path
        .split('/')
        .next()
        .and_then(|segment| segment.split_once(':'))
        .map(|(scheme, _)| scheme);
    characters
        && text.matches('#').count() <= 1
        && scheme.is_none_or(|scheme| {
            scheme.starts_with(|first: char| first.is_ascii_alphabetic())
                && scheme
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"+-.".contains(&byte))
        })
}
