//! Fontsource (`api.fontsource.org`) (ADR 0017).
//!
//! The family list and the npm package list are read, and each family's desktop ZIP is
//! one distribution, identified by its strong ETag. Both lists and every ETag are read
//! twice, and both reads must agree.

use super::{
    Fetcher, Outcome, Plan, Planned, Publisher, PublisherRecord, Request, ResponseRecord, twice,
};
use crate::Result;
use crate::catalog::{AssetResponse, catalog_error};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

const API: &str = "https://api.fontsource.org/v1";

pub(super) fn enumerate<F: FnMut(&Request<'_>) -> AssetResponse>(
    fetcher: &mut Fetcher<F>,
) -> Result<(PublisherRecord, Vec<Planned>)> {
    let (responses, planned) = twice(fetcher, Publisher::Fontsource, once)?;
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

type Enumeration = ((Vec<ResponseRecord>, Vec<Planned>), Value);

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
    let package_ids: BTreeSet<&str> = packages.keys().map(String::as_str).collect();
    if package_ids != families.keys().map(String::as_str).collect() {
        return Err(catalog_error(format!(
            "{fonts_url} lists {} families, but {packages_url} lists {} packages of other families",
            families.len(),
            packages.len()
        )));
    }

    let mut planned = Vec::new();
    let mut compared = serde_json::Map::new();
    for (id, row) in families {
        let versions = packages[&id].clone();
        let release = release(&versions)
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
        compared.insert(id.clone(), json!([url, etag, versions]));
        planned.push(Planned {
            metadata: json!({"font": row, "packages": versions, "etag": etag}),
            id,
            plan,
        });
    }
    Ok((
        (vec![fonts_response, packages_response], planned),
        Value::Object(compared),
    ))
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
