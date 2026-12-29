//! Title affinity is independent of localized titles, user collections and
//! popularity. Lexicographic tiers keep weaker signals from buying a promotion.

use super::{BrowseService, ItemSummary, LibraryItem, PaginatedLibraryResult};
use crate::services::{ServiceError, viewer::Viewer};
use crate::{ItemId, ShowId};
use mariner_db::models::ModelError;
use mariner_db::models::browse_query::{
    MovieAccess, TitleAccess, TitleSignals, related_movies, related_shows, visible_movie_cards,
    visible_show_cards,
};
use std::{
    cmp::Reverse,
    collections::{HashMap, HashSet},
};

#[cfg(test)]
mod tests;

const RAIL_SIZE: usize = 20;

impl BrowseService {
    pub async fn related_shows(
        &self,
        id: &ShowId,
        viewer: &Viewer,
        profile_rating: Option<&str>,
    ) -> Result<Vec<mariner_db::models::TvShow>, ServiceError> {
        let access = TitleAccess {
            user: viewer
                .user_id
                .as_ref()
                .ok_or_else(|| ModelError::TvShowNotFound(id.to_string()))?,
            allowed: viewer.allowed_libraries(),
            restriction: viewer.restriction(),
            profile_rating,
        };
        let mut tx = self.pool.begin().await.map_err(ModelError::from)?;
        let (seed, candidates) = related_shows(&mut tx, id, &access).await?;
        let ranked = rank(&seed, &candidates);
        let cards = visible_show_cards(&mut tx, &ranked, &access).await?;
        tx.commit().await.map_err(ModelError::from)?;
        Ok(cards)
    }

    pub async fn related_movies(
        &self,
        id: &ItemId,
        viewer: &Viewer,
        profile_rating: Option<&str>,
    ) -> Result<PaginatedLibraryResult, ServiceError> {
        // Keep identities, eligibility and hydrated cards on one read snapshot.
        let mut tx = self.pool.begin().await.map_err(ModelError::from)?;
        let (seed, candidates) = related_movies(
            &mut *tx,
            id,
            viewer.allowed_libraries(),
            viewer.restriction(),
        )
        .await?;
        let ranked = rank(&seed, &candidates);
        let user = viewer
            .user_id
            .as_ref()
            .ok_or_else(|| ModelError::MediaItemNotFound(id.to_string()))?;
        let cards = visible_movie_cards(
            &mut *tx,
            id,
            &ranked,
            MovieAccess {
                user,
                allowed: viewer.allowed_libraries(),
                restriction: viewer.restriction(),
                profile_rating,
            },
        )
        .await?;
        tx.commit().await.map_err(ModelError::from)?;
        let items: Vec<_> = cards
            .into_iter()
            .map(|card| {
                LibraryItem::Movie(ItemSummary {
                    item: card.item,
                    metadata: Some(card.metadata),
                    favorited: card.favorited,
                })
            })
            .collect();
        Ok(PaginatedLibraryResult {
            total: items.len() as i64,
            items,
            offset: 0,
            limit: RAIL_SIZE as i64,
            next_cursor: None,
        })
    }
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Affinity {
    franchise: bool,
    // Franchise members play in release order, unknown dates last.
    release: Reverse<i64>,
    billing: Option<Reverse<(i64, i64)>>,
    country: bool,
    language: bool,
    overlap: usize,
    precision: Reverse<usize>,
    distance: Reverse<u64>,
}

fn country<Id>(movie: &TitleSignals<Id>) -> Option<&str> {
    movie
        .original_country
        .as_deref()
        .map(str::trim)
        .filter(|s| s.len() == 2 && s.bytes().all(|c| c.is_ascii_alphabetic()))
}

fn language<Id>(movie: &TitleSignals<Id>) -> Option<String> {
    movie
        .original_language
        .as_deref()
        .and_then(mariner_types::normalize_language)
}

fn affinity<Id>(
    seed: &TitleSignals<Id>,
    seed_language: Option<&str>,
    other: &TitleSignals<Id>,
) -> Option<Affinity> {
    let franchise = seed.franchise_id.is_some()
        && seed.franchise_id == other.franchise_id
        && seed.provider.is_some()
        && seed.provider == other.provider;
    let shared = seed.leads.iter().filter_map(|(person, order)| {
        other
            .leads
            .iter()
            .find(|(id, _)| id == person)
            .map(|(_, rank)| (*order, *rank))
    });
    let shared_lead = shared.clone().any(|(a, b)| a <= 1 && b <= 1);
    let billing = shared.min();
    let overlap = seed
        .genres
        .iter()
        .filter(|g| other.genres.contains(g))
        .count();
    let country = country(seed)
        .zip(country(other))
        .is_some_and(|(a, b)| a.eq_ignore_ascii_case(b));
    let language = seed_language.is_some_and(|l| language(other).as_deref() == Some(l));
    // A cameo, a shared locale alone or a single uncorroborated genre is
    // weak evidence. Allow a top-billed pair to rescue missing genre tags.
    let lead_only = shared_lead && (seed.genres.is_empty() || other.genres.is_empty());
    let genre_match = overlap >= 2 || overlap == 1 && (billing.is_some() || country || language);
    if !(franchise || lead_only || genre_match) {
        return None;
    }
    Some(Affinity {
        franchise,
        release: Reverse(if franchise {
            other.year.unwrap_or(i64::MAX)
        } else {
            0
        }),
        billing: billing.map(Reverse),
        country,
        language,
        overlap,
        precision: Reverse(other.genres.len()),
        distance: Reverse(
            seed.year
                .zip(other.year)
                .map_or(u64::MAX, |(a, b)| a.abs_diff(b)),
        ),
    })
}

trait TitleId: Ord + Clone {
    const NAMESPACE: &'static str;
}

impl TitleId for ItemId {
    const NAMESPACE: &'static str = "movie";
}

impl TitleId for ShowId {
    const NAMESPACE: &'static str = "tv";
}

fn identities<Id: TitleId>(movie: &TitleSignals<Id>) -> impl Iterator<Item = (String, &str)> {
    movie
        .provider
        .iter()
        .zip(&movie.provider_id)
        .chain(
            movie
                .aliases
                .iter()
                .flat_map(|(provider, keys)| keys.iter().map(move |key| (provider, key))),
        )
        .filter(|(p, k)| !p.is_empty() && !k.is_empty())
        .map(|(p, k)| {
            let provider = p.to_ascii_lowercase();
            // Direct ids may include the provider's media namespace;
            // remote bridges carry the bare id.
            let key = k
                .strip_prefix(&format!("{provider}-{}-", Id::NAMESPACE))
                .unwrap_or(k);
            (provider, key)
        })
}

// A lower-ranked edition can bridge two higher-ranked editions through
// different providers. Resolve the connected components before taking winners.
fn identity_groups<'a, Id: TitleId + 'a>(
    movies: impl Iterator<Item = &'a TitleSignals<Id>>,
) -> Vec<usize> {
    let mut groups = Vec::new();
    let mut owners = HashMap::new();
    for (index, movie) in movies.enumerate() {
        groups.push(index);
        for key in identities(movie) {
            if let Some(other) = owners.insert(key, index) {
                let a = root(&mut groups, other);
                let b = root(&mut groups, index);
                groups[a.max(b)] = a.min(b);
            }
        }
    }
    for i in 0..groups.len() {
        groups[i] = root(&mut groups, i);
    }
    groups
}

fn root(groups: &mut [usize], mut i: usize) -> usize {
    while groups[i] != i {
        groups[i] = groups[groups[i]];
        i = groups[i];
    }
    i
}

fn rank<Id: TitleId>(seed: &TitleSignals<Id>, candidates: &[TitleSignals<Id>]) -> Vec<Id> {
    let groups = identity_groups(std::iter::once(seed).chain(candidates));
    let seed_language = language(seed);
    let mut ranked: Vec<_> = candidates
        .iter()
        .zip(groups.into_iter().skip(1))
        .filter_map(|(movie, group)| {
            Some((
                Reverse(affinity(seed, seed_language.as_deref(), movie)?),
                movie,
                group,
            ))
        })
        .collect();
    ranked.sort_unstable_by(|(a, x, _), (b, y, _)| a.cmp(b).then_with(|| x.id.cmp(&y.id)));
    let mut seen = HashSet::from([0]);
    ranked
        .into_iter()
        .filter(|(_, _, group)| seen.insert(*group))
        .map(|(_, movie, _)| movie.id.clone())
        .take(RAIL_SIZE)
        .collect()
}
