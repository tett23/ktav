//! Fontsource (`api.fontsource.org`) (ADR 0017).
//!
//! The family list and the npm package list are read, and each family's desktop ZIP is
//! one distribution, identified by its strong ETag. A family listed in only one of the
//! two lists is skipped without a request for its ZIP (ADR 0044). Both lists and every
//! ETag are read twice and compared family by family: a family whose value differs
//! between the two reads, or that the second read lacks, is skipped (ADR 0048).

use super::{Fetcher, Outcome, Plan, Planned, Publisher, PublisherRecord, Request, ResponseRecord};
use crate::Result;
use crate::catalog::{AssetResponse, catalog_error};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

const API: &str = "https://api.fontsource.org/v1";

/// The reason a family is skipped when the two enumerations disagree on it (ADR 0048).
const CHANGED: &str = "changed between two enumerations";

pub(super) fn enumerate<F: FnMut(&Request<'_>) -> AssetResponse>(
    fetcher: &mut Fetcher<F>,
) -> Result<(PublisherRecord, Vec<Planned>)> {
    let ((responses, planned), first) = once(fetcher)?;
    let (_, second) = once(fetcher)?;
    let planned = planned
        .into_iter()
        .map(|planned| settle(planned, &first, &second))
        .collect();
    Ok((
        PublisherRecord {
            publisher: Publisher::Fontsource.name(),
            revision: None,
            responses,
        },
        planned,
    ))
}

/// The npm version of a family's packages: the static package's, or else the variable
/// package's.
pub(super) fn release(packages: &Value) -> Option<String> {
    ["static", "variable"]
        .iter()
        .find_map(|kind| packages[kind].as_str())
        .filter(|version| {
            !version.is_empty()
                && version
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b".-+".contains(&byte))
        })
        .map(str::to_owned)
}

/// The value of each family ID that the two enumerations compare.
type Compared = BTreeMap<String, Value>;

type Enumeration = ((Vec<ResponseRecord>, Vec<Planned>), Compared);

/// Keeps a family of the first enumeration as planned when the second enumeration has
/// the same value for it, and skips it otherwise, whatever its first plan.
fn settle(planned: Planned, first: &Compared, second: &Compared) -> Planned {
    if first.get(&planned.id) == second.get(&planned.id) {
        planned
    } else {
        Planned {
            plan: Plan::Excluded(CHANGED.into()),
            ..planned
        }
    }
}

fn once<F: FnMut(&Request<'_>) -> AssetResponse>(fetcher: &mut Fetcher<F>) -> Result<Enumeration> {
    let fonts_url = format!("{API}/fonts");
    let packages_url = format!("{API}/packages");
    let (fonts, fonts_response) = fetcher.json(&fonts_url)?;
    let (packages, packages_response) = fetcher.json(&packages_url)?;
    let rows = fonts
        .as_array()
        .ok_or_else(|| catalog_error(format!("{fonts_url}: Not a list")))?;
    let packages = packages
        .as_object()
        .ok_or_else(|| catalog_error(format!("{packages_url}: Not an object")))?;
    let mut families = BTreeMap::new();
    for row in rows {
        let id = row["id"]
            .as_str()
            .filter(|id| valid_id(id))
            .ok_or_else(|| catalog_error(format!("{fonts_url}: A family has no valid ID")))?;
        if families.insert(id.to_owned(), row.clone()).is_some() {
            return Err(catalog_error(format!(
                "{fonts_url}: The family {id} is listed twice"
            )));
        }
    }
    if !packages.keys().all(|id| valid_id(id)) {
        return Err(catalog_error(format!(
            "{packages_url}: A package has no valid family ID"
        )));
    }
    let ids: BTreeSet<&str> = families
        .keys()
        .chain(packages.keys())
        .map(String::as_str)
        .collect();

    let mut planned = Vec::new();
    let mut compared = Compared::new();
    for id in ids {
        let (value, plan, metadata) = match (families.get(id), packages.get(id)) {
            (Some(row), Some(versions)) => {
                let (value, plan, etag) = listed_in_both(fetcher, id, versions, &packages_url)?;
                (
                    value,
                    plan,
                    json!({"font": row, "packages": versions, "etag": etag}),
                )
            }
            (Some(row), None) => (
                json!([fonts_url, null]),
                Plan::Excluded("not listed in /v1/packages".into()),
                json!({"font": row, "packages": null, "etag": null}),
            ),
            (None, Some(versions)) => (
                json!([packages_url, versions]),
                Plan::Excluded("not listed in /v1/fonts".into()),
                json!({"font": null, "packages": versions, "etag": null}),
            ),
            (None, None) => unreachable!("{id} comes from one of the two lists"),
        };
        compared.insert(id.to_owned(), value);
        planned.push(Planned {
            metadata,
            id: id.to_owned(),
            plan,
        });
    }
    Ok(((vec![fonts_response, packages_response], planned), compared))
}

/// A family in both lists: its ZIP is planned by its strong ETag. Returns the value that
/// the two enumerations compare, the plan, and the ETag.
fn listed_in_both<F: FnMut(&Request<'_>) -> AssetResponse>(
    fetcher: &mut Fetcher<F>,
    id: &str,
    versions: &Value,
    packages_url: &str,
) -> Result<(Value, Plan, Option<String>)> {
    let release = release(versions)
        .ok_or_else(|| catalog_error(format!("{packages_url}: {id} has no valid version")))?;
    let url = format!("{API}/download/{id}");
    let (etag, plan) = match fetcher.etag(&url)? {
        Outcome::Done(Some(etag)) if strong(&etag) => (
            Some(etag.clone()),
            Plan::Zip {
                url: url.clone(),
                release,
                etag: Some(etag),
            },
        ),
        Outcome::Done(_) => (None, Plan::Excluded("The ZIP has no strong ETag".into())),
        Outcome::Gone(status) => (None, Plan::Excluded(format!("HTTP {status}"))),
        Outcome::Exhausted(error) => return Err(error),
    };
    Ok((json!([url, etag, versions]), plan, etag))
}

/// A strong entity tag: quoted, without the `W/` prefix.
fn strong(etag: &str) -> bool {
    etag.len() >= 2 && etag.starts_with('"') && etag.ends_with('"')
}

fn valid_id(id: &str) -> bool {
    id.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        && id
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"-_".contains(&byte))
}
