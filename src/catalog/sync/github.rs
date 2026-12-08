//! The public repositories and releases of a GitHub organization: Adobe (`adobe-fonts`)
//! and The League of Moveable Type (`theleagueof`) (ADR 0017).
//!
//! Each `.zip` asset of a release that is not a draft is one distribution. A release
//! without a `.zip` asset is one distribution of the fonts and license documents in the
//! tree of the commit its tag points to.

use super::{
    Fetcher, Plan, Planned, Publisher, PublisherRecord, Request, ResponseRecord, bundle, commit_id,
    encode_path, twice,
};
use crate::catalog::{AssetResponse, catalog_error, check_member_name, check_url};
use crate::{Error, Result};
use serde_json::{Value, json};
use std::collections::BTreeSet;

const API: &str = "https://api.github.com";
const PAGE: usize = 100;
/// More pages than any organization or repository is expected to have.
const MAX_PAGES: usize = 1000;

fn organization(publisher: Publisher) -> &'static str {
    match publisher {
        Publisher::TheLeague => "theleagueof",
        _ => "adobe-fonts",
    }
}

pub(super) fn enumerate<F: FnMut(&Request<'_>) -> AssetResponse>(
    fetcher: &mut Fetcher<F>,
    publisher: Publisher,
) -> Result<(PublisherRecord, Vec<Planned>)> {
    let owner = organization(publisher);
    let (responses, planned) = twice(fetcher, publisher, |fetcher| once(fetcher, owner))?;
    Ok((
        PublisherRecord {
            publisher: publisher.name(),
            revision: None,
            responses,
        },
        planned,
    ))
}

type Enumeration = ((Vec<ResponseRecord>, Vec<Planned>), Value);

/// One enumeration: the entries and the values that two enumerations compare.
fn once<F: FnMut(&Request<'_>) -> AssetResponse>(
    fetcher: &mut Fetcher<F>,
    owner: &str,
) -> Result<Enumeration> {
    let mut responses = Vec::new();
    let mut planned = Vec::new();
    let mut compared = serde_json::Map::new();
    let repositories = pages(
        fetcher,
        &format!("{API}/orgs/{owner}/repos?type=public&per_page={PAGE}"),
        &mut responses,
    )?;
    let mut names = BTreeSet::new();
    for repository in repositories {
        let name = repository["name"]
            .as_str()
            .filter(|name| valid_name(name))
            .ok_or_else(|| catalog_error(format!("{owner}: A repository has no valid name")))?
            .to_owned();
        if !names.insert(name.clone()) {
            return Err(catalog_error(format!(
                "{owner}: The repository {name} is listed twice"
            )));
        }
        let full = format!("{owner}/{name}");
        let releases = pages(
            fetcher,
            &format!("{API}/repos/{full}/releases?per_page={PAGE}"),
            &mut responses,
        )?;
        let mut tags = serde_json::Map::new();
        for release in releases {
            if release["draft"].as_bool() != Some(false) {
                continue;
            }
            let tag = release["tag_name"]
                .as_str()
                .filter(|tag| !tag.is_empty() && !tag.chars().any(char::is_control))
                .ok_or_else(|| catalog_error(format!("{full}: A release has no tag")))?
                .to_owned();
            let (entries, release_compared) =
                read_release(fetcher, owner, &name, &tag, &release, &mut responses)?;
            if tags.insert(tag.clone(), release_compared).is_some() {
                return Err(catalog_error(format!(
                    "{full}: The release {tag} is listed twice"
                )));
            }
            planned.extend(entries);
        }
        if tags.is_empty() {
            planned.push(Planned {
                id: format!("repo:{full}"),
                metadata: repository,
                plan: Plan::Excluded("The repository has no release that is not a draft".into()),
            });
        }
        compared.insert(name, Value::Object(tags));
    }
    Ok(((responses, planned), Value::Object(compared)))
}

/// The entries of one release, and the values compared for it: its assets, or the
/// commit and the selected files of its tree.
fn read_release<F: FnMut(&Request<'_>) -> AssetResponse>(
    fetcher: &mut Fetcher<F>,
    owner: &str,
    name: &str,
    tag: &str,
    release: &Value,
    responses: &mut Vec<ResponseRecord>,
) -> Result<(Vec<Planned>, Value)> {
    let full = format!("{owner}/{name}");
    let prefix = format!("https://github.com/{full}/releases/download/");
    let assets: Vec<&Value> = release["assets"]
        .as_array()
        .ok_or_else(|| catalog_error(format!("{full} {tag}: The release has no assets list")))?
        .iter()
        .filter(|asset| {
            asset["name"]
                .as_str()
                .is_some_and(|name| name.to_ascii_lowercase().ends_with(".zip"))
        })
        .collect();
    if !assets.is_empty() {
        let mut ids = BTreeSet::new();
        let mut entries = Vec::new();
        let mut compared = Vec::new();
        for asset in assets {
            let (Some(id), Some(asset_name), Some(size), Some(url)) = (
                asset["id"].as_u64(),
                asset["name"].as_str(),
                asset["size"].as_u64(),
                asset["browser_download_url"].as_str(),
            ) else {
                return Err(catalog_error(format!("{full} {tag}: An invalid asset")));
            };
            if !url.starts_with(&prefix) || check_url(url).is_err() {
                return Err(catalog_error(format!(
                    "{full} {tag}: The asset URL {url} is not a release download"
                )));
            }
            if !ids.insert(id) {
                return Err(catalog_error(format!(
                    "{full} {tag}: The asset {id} is listed twice"
                )));
            }
            compared.push(json!([id, asset_name, size]));
            entries.push(Planned {
                id: format!("asset:{id}"),
                metadata: json!({"repository": full, "tag": tag, "asset": asset}),
                plan: Plan::Zip {
                    url: url.to_owned(),
                    release: tag.to_owned(),
                    etag: None,
                },
            });
        }
        return Ok((entries, json!({"assets": compared})));
    }

    let commit = tag_commit(fetcher, &full, tag, responses)?;
    let url = format!("{API}/repos/{full}/git/trees/{commit}?recursive=1");
    let (tree, response) = fetcher.json(&url)?;
    responses.push(response);
    let blobs = tree_blobs(&tree, &url)?;
    let paths: Vec<String> = blobs.iter().map(|(path, _)| path.clone()).collect();
    let selected = bundle::selection(&paths);
    let files: Vec<Value> = blobs
        .iter()
        .filter(|(path, _)| selected.contains(path))
        .map(|(path, sha)| json!({"path": path, "sha": sha}))
        .collect();
    let compared = json!({"commit": commit, "files": files});
    let entry = if selected.is_empty() {
        Planned {
            id: format!("release:{full}@{tag}"),
            metadata: json!({"repository": full, "tag": tag, "commit": commit}),
            plan: Plan::Excluded(
                "The release has no .zip asset and its tree has no TTF, OTF, TTC or OTC file"
                    .into(),
            ),
        }
    } else {
        Planned {
            id: format!("tree:{full}@{tag}"),
            metadata: json!({"repository": full, "tag": tag, "commit": commit, "files": files}),
            plan: Plan::Tree {
                release: tag.to_owned(),
                files: selected
                    .iter()
                    .map(|path| {
                        (
                            path.clone(),
                            format!(
                                "https://raw.githubusercontent.com/{full}/{commit}/{}",
                                encode_path(path)
                            ),
                        )
                    })
                    .collect(),
            },
        }
    };
    Ok((vec![entry], compared))
}

/// The commit a tag points to, through an annotated tag object if there is one.
fn tag_commit<F: FnMut(&Request<'_>) -> AssetResponse>(
    fetcher: &mut Fetcher<F>,
    full: &str,
    tag: &str,
    responses: &mut Vec<ResponseRecord>,
) -> Result<String> {
    let url = format!("{API}/repos/{full}/git/ref/tags/{}", encode_path(tag));
    let (reference, response) = fetcher.json(&url)?;
    responses.push(response);
    let mut object = reference["object"].clone();
    if object["type"].as_str() == Some("tag") {
        let sha = object["sha"]
            .as_str()
            .filter(|sha| commit_id(sha))
            .ok_or_else(|| catalog_error(format!("{url}: Invalid tag object")))?;
        let url = format!("{API}/repos/{full}/git/tags/{sha}");
        let (tag_object, response) = fetcher.json(&url)?;
        responses.push(response);
        object = tag_object["object"].clone();
    }
    match (object["type"].as_str(), object["sha"].as_str()) {
        (Some("commit"), Some(sha)) if commit_id(sha) => Ok(sha.to_owned()),
        _ => Err(catalog_error(format!(
            "{url}: The tag does not point to a commit"
        ))),
    }
}

/// The regular files of a recursive tree response, each with its blob SHA.
pub(super) fn tree_blobs(tree: &Value, url: &str) -> Result<Vec<(String, String)>> {
    if tree["truncated"].as_bool() != Some(false) {
        return Err(catalog_error(format!(
            "{url}: The tree is truncated or invalid"
        )));
    }
    let items = tree["tree"]
        .as_array()
        .ok_or_else(|| catalog_error(format!("{url}: The tree has no entries")))?;
    let mut seen = BTreeSet::new();
    let mut blobs = Vec::new();
    for item in items {
        let path = item["path"]
            .as_str()
            .ok_or_else(|| catalog_error(format!("{url}: A tree entry has no path")))?;
        if !seen.insert(path) {
            return Err(catalog_error(format!("{url}: {path} is listed twice")));
        }
        let regular = matches!(item["mode"].as_str(), Some("100644" | "100755"));
        if item["type"].as_str() != Some("blob") || !regular {
            continue;
        }
        check_member_name(path)?;
        let sha = item["sha"]
            .as_str()
            .filter(|sha| commit_id(sha))
            .ok_or_else(|| catalog_error(format!("{url}: {path} has no blob SHA")))?;
        blobs.push((path.to_owned(), sha.to_owned()));
    }
    Ok(blobs)
}

/// Every item of a paginated GitHub list, recording each page's response. A page with
/// fewer than the page size ends the list.
fn pages<F: FnMut(&Request<'_>) -> AssetResponse>(
    fetcher: &mut Fetcher<F>,
    base: &str,
    responses: &mut Vec<ResponseRecord>,
) -> Result<Vec<Value>> {
    let mut items = Vec::new();
    for page in 1..=MAX_PAGES {
        let url = format!("{base}&page={page}");
        let (value, response) = fetcher.json(&url)?;
        responses.push(response);
        let Value::Array(page_items) = value else {
            return Err(catalog_error(format!("{url}: Not a list")));
        };
        let last = page_items.len() < PAGE;
        items.extend(page_items);
        if last {
            return Ok(items);
        }
    }
    Err(Error::new(
        "invalid_catalog",
        format!("{base}: More than {MAX_PAGES} pages"),
    ))
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte))
}
