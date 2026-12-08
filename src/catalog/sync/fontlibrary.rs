//! The Font Library catalogue (`fontlibrary.org/api/catalogue`) (ADR 0017).
//!
//! The catalogue pages list projects; each project's detail names its distribution ZIP
//! and the `commit.hash` that identifies it. The pages and details are read twice, and
//! both reads must agree before any ZIP is fetched.

use super::{Fetcher, Plan, Planned, Publisher, PublisherRecord, Request, ResponseRecord, twice};
use crate::Result;
use crate::catalog::{AssetResponse, catalog_error};
use serde_json::{Value, json};
use std::collections::BTreeSet;

const BASE: &str = "https://fontlibrary.org";
/// More pages than the catalogue is expected to have.
const MAX_PAGES: u64 = 10_000;

pub(super) fn enumerate<F: FnMut(&Request<'_>) -> AssetResponse>(
    fetcher: &mut Fetcher<F>,
) -> Result<(PublisherRecord, Vec<Planned>)> {
    let (responses, planned) = twice(fetcher, Publisher::FontLibrary, once)?;
    Ok((
        PublisherRecord {
            publisher: Publisher::FontLibrary.name(),
            revision: None,
            responses,
        },
        planned,
    ))
}

type Enumeration = ((Vec<ResponseRecord>, Vec<Planned>), Value);

fn once<F: FnMut(&Request<'_>) -> AssetResponse>(fetcher: &mut Fetcher<F>) -> Result<Enumeration> {
    let mut responses = Vec::new();
    let mut projects = Vec::new();
    let mut seen = BTreeSet::new();
    let mut total = None;
    for page in 1..=MAX_PAGES {
        let url = format!("{BASE}/api/catalogue?limit=100&order=new&page={page}");
        let (value, response) = fetcher.json(&url)?;
        responses.push(response);
        let invalid = |what: &str| catalog_error(format!("{url}: {what}"));
        if value["page"].as_u64() != Some(page) {
            return Err(invalid("The page number differs"));
        }
        let page_total = value["total"].as_u64().ok_or_else(|| invalid("No total"))?;
        if *total.get_or_insert(page_total) != page_total {
            return Err(invalid("The total changed between pages"));
        }
        let families = value["families"]
            .as_array()
            .ok_or_else(|| invalid("No families"))?;
        for family in families {
            let project = family["project_name"]
                .as_str()
                .filter(|name| valid_project(name))
                .ok_or_else(|| invalid("A family has no valid project name"))?;
            if !seen.insert(project.to_owned()) {
                return Err(invalid(&format!("The project {project} is listed twice")));
            }
            projects.push(project.to_owned());
        }
        if seen.len() as u64 >= page_total {
            break;
        }
        if families.is_empty() {
            return Err(invalid("The pages end before the total"));
        }
    }
    if Some(seen.len() as u64) != total {
        return Err(catalog_error(format!(
            "{BASE}/api/catalogue: {} projects were listed, but the total is {}",
            seen.len(),
            total.unwrap_or_default()
        )));
    }

    let mut planned = Vec::new();
    let mut compared = serde_json::Map::new();
    for project in projects {
        let url = format!("{BASE}/api/catalogue/{project}");
        let (detail, response) = fetcher.json(&url)?;
        responses.push(response);
        if detail["family"]["project_name"].as_str() != Some(project.as_str()) {
            return Err(catalog_error(format!(
                "{url}: The detail is of another project"
            )));
        }
        let hash = detail["commit"]["hash"]
            .as_str()
            .filter(|hash| !hash.is_empty() && hash.bytes().all(|b| b.is_ascii_alphanumeric()));
        let path = detail["download_url"].as_str();
        let expected = match (hash, detail["commit"]["download"].as_str()) {
            (Some(hash), Some(download)) => {
                Some(format!("/assets/downloads/{project}/{hash}/{download}"))
            }
            _ => None,
        };
        let distribution = match (hash, path) {
            (Some(hash), Some(path))
                if expected.as_deref() == Some(path)
                    && path.to_ascii_lowercase().ends_with(".zip")
                    && path
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-_./".contains(&b)) =>
            {
                Some((hash.to_owned(), format!("{BASE}{path}")))
            }
            _ => None,
        };
        compared.insert(
            project.clone(),
            json!([hash, distribution.as_ref().map(|d| &d.1)]),
        );
        planned.push(match distribution {
            Some((hash, url)) => Planned {
                id: format!("{project}@{hash}"),
                metadata: detail,
                plan: Plan::Zip {
                    url,
                    release: hash,
                    etag: None,
                },
            },
            None => Planned {
                id: format!("{project}@{}", hash.unwrap_or_default()),
                metadata: detail,
                plan: Plan::Excluded("The project has no distribution ZIP".into()),
            },
        });
    }
    Ok(((responses, planned), Value::Object(compared)))
}

fn valid_project(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte))
}
