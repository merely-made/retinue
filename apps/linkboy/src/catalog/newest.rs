use std::cmp::Ordering;

use super::PackageListing;
use crate::package::BoardFamily;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleaseVersion {
    pub triple: (u32, u32, u32),
    pub build: Option<String>,
}

impl ReleaseVersion {
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        let text = text.strip_prefix('v').unwrap_or(text);
        let (numbers, build) = match text.split_once('-') {
            Some((numbers, build)) => (numbers, Some(build)),
            None => (text, None),
        };
        let mut pieces = numbers.split('.');
        let mut number = || pieces.next()?.parse::<u32>().ok();
        let triple = (number()?, number()?, number()?);
        let build = match (pieces.next(), build) {
            (None, None) => None,
            (Some(commit), None) | (None, Some(commit)) => Some(commit),
            (Some(_), Some(_)) => return None,
        };
        if pieces.next().is_some()
            || build.is_some_and(|commit| {
                !(7..=40).contains(&commit.len()) || !commit.bytes().all(|b| b.is_ascii_hexdigit())
            })
        {
            return None;
        }
        Some(Self {
            triple,
            build: build.map(str::to_ascii_lowercase),
        })
    }

    pub fn same_release(&self, other: &Self) -> bool {
        self.triple == other.triple
            && match (&self.build, &other.build) {
                (Some(a), Some(b)) => a.starts_with(b.as_str()) || b.starts_with(a.as_str()),
                _ => true,
            }
    }
}

fn candidates<'a>(
    listings: &'a [PackageListing],
    publisher: &str,
    board: &BoardFamily,
) -> Vec<(&'a PackageListing, Option<ReleaseVersion>)> {
    listings
        .iter()
        .filter(|listing| {
            listing.entry.firmware_publisher == publisher
                && listing.manifest.targets.iter().any(|t| &t.family == board)
        })
        .map(|listing| (listing, ReleaseVersion::parse(&listing.manifest.version)))
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NewestError {
    Unordered { package_id: String, version: String },
    Ambiguous { package_ids: Vec<String> },
}

pub fn newest<'a>(
    listings: &'a [PackageListing],
    publisher: &str,
    board: &BoardFamily,
) -> Result<Option<&'a PackageListing>, NewestError> {
    let mut best: Vec<(&PackageListing, ReleaseVersion)> = Vec::new();
    for (listing, version) in candidates(listings, publisher, board) {
        let version = version.ok_or_else(|| NewestError::Unordered {
            package_id: listing.entry.package_id.clone(),
            version: listing.manifest.version.clone(),
        })?;
        match best.first().map(|(_, top)| version.triple.cmp(&top.triple)) {
            None | Some(Ordering::Equal) => best.push((listing, version)),
            Some(Ordering::Greater) => best = vec![(listing, version)],
            Some(Ordering::Less) => {}
        }
    }
    match best.as_slice() {
        [] => Ok(None),
        [(listing, _)] => Ok(Some(listing)),
        many => Err(NewestError::Ambiguous {
            package_ids: many
                .iter()
                .map(|(listing, _)| listing.entry.package_id.clone())
                .collect(),
        }),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Standing<'a> {
    Listed {
        current: &'a PackageListing,
        newer: Option<&'a PackageListing>,
    },
    NotListed { reported: String },
    Unknown { reason: String },
}

pub fn standing<'a>(
    listings: &'a [PackageListing],
    publisher: &str,
    board: Option<&BoardFamily>,
    reported: Option<&str>,
) -> Standing<'a> {
    let unknown = |reason: String| Standing::Unknown { reason };
    let (Some(board), Some(reported)) = (board, reported) else {
        return unknown("the radio's board or firmware version was not read".into());
    };
    let Some(running) = ReleaseVersion::parse(reported) else {
        return Standing::NotListed {
            reported: reported.into(),
        };
    };
    let newest = match newest(listings, publisher, board) {
        Ok(newest) => newest,
        Err(error) => return unknown(format!("the list cannot be ordered: {error:?}")),
    };
    let current = candidates(listings, publisher, board)
        .into_iter()
        .find(|(_, version)| version.as_ref().is_some_and(|v| v.same_release(&running)));
    match current {
        Some((current, Some(version))) => Standing::Listed {
            current,
            newer: newest.filter(|top| {
                ReleaseVersion::parse(&top.manifest.version)
                    .is_some_and(|top| top.triple > version.triple)
            }),
        },
        _ => Standing::NotListed {
            reported: reported.into(),
        },
    }
}

#[cfg(test)]
mod tests;
