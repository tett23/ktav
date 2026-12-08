//! The Google Fonts repository (`google/fonts`) at the head of its default branch
//! (ADR 0017). Each directory directly under `ofl/`, `apache/` and `ufl/` is one family
//! and one distribution of its fonts and license documents.

use super::{
    Fetcher, Plan, Planned, Publisher, PublisherRecord, Request, bundle, encode_path,
    github::tree_blobs, github_head,
};
use crate::Result;
use crate::catalog::AssetResponse;
use serde_json::json;
use std::collections::BTreeMap;

const REPOSITORY: &str = "google/fonts";
const LICENSES: [&str; 3] = ["ofl", "apache", "ufl"];

pub(super) fn enumerate<F: FnMut(&Request<'_>) -> AssetResponse>(
    fetcher: &mut Fetcher<F>,
) -> Result<(PublisherRecord, Vec<Planned>)> {
    let (commit, mut responses) = github_head(fetcher, REPOSITORY)?;
    let url = format!("https://api.github.com/repos/{REPOSITORY}/git/trees/{commit}?recursive=1");
    let (tree, response) = fetcher.json(&url)?;
    responses.push(response);
    let mut families = BTreeMap::<String, Vec<(String, String)>>::new();
    for (path, sha) in tree_blobs(&tree, &url)? {
        let mut parts = path.splitn(3, '/');
        if let (Some(license), Some(family), Some(_)) = (parts.next(), parts.next(), parts.next())
            && LICENSES.contains(&license)
        {
            families
                .entry(format!("{license}/{family}"))
                .or_default()
                .push((path.clone(), sha));
        }
    }
    let planned = families
        .into_iter()
        .map(|(id, blobs)| {
            let paths: Vec<String> = blobs.iter().map(|(path, _)| path.clone()).collect();
            let selected = bundle::selection(&paths);
            let tree: Vec<_> = blobs
                .iter()
                .map(|(path, sha)| json!({"path": path, "sha": sha}))
                .collect();
            let plan = if selected.is_empty() {
                Plan::Excluded("No TTF, OTF, TTC or OTC file".into())
            } else {
                Plan::Tree {
                    release: commit.clone(),
                    files: selected
                        .into_iter()
                        .map(|path| {
                            let url = format!(
                                "https://raw.githubusercontent.com/{REPOSITORY}/{commit}/{}",
                                encode_path(&path)
                            );
                            (path, url)
                        })
                        .collect(),
                }
            };
            Planned {
                metadata: json!({"commit": commit, "tree": tree}),
                id,
                plan,
            }
        })
        .collect();
    Ok((
        PublisherRecord {
            publisher: Publisher::GoogleFonts.name(),
            revision: Some(commit),
            responses,
        },
        planned,
    ))
}
