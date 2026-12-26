//! Movie affinity is independent of localized titles, user collections and
//! popularity. Lexicographic tiers keep weaker signals from buying a promotion.

use super::{BrowseService, ItemSummary, LibraryItem, PaginatedLibraryResult};
use crate::ItemId;
use crate::services::{ServiceError, viewer::Viewer};
use mariner_db::models::ModelError;
use mariner_db::models::browse_query::{
    MovieAccess, MovieSignals, related_movies, visible_movie_cards,
};
use std::{cmp::Reverse, collections::HashSet};

#[cfg(test)]
mod tests;

const RAIL_SIZE: usize = 20;

impl BrowseService {
    pub async fn related_movies(
        &self,
        id: &ItemId,
        viewer: &Viewer,
        profile_rating: Option<&str>,
    ) -> Result<PaginatedLibraryResult, ServiceError> {
        let (seed, candidates) = related_movies(
            &self.pool,
            id,
            viewer.allowed_libraries(),
            viewer.restriction(),
        )
        .await?;
        self.related_page(id, &rank(&seed, &candidates), viewer, profile_rating)
            .await
    }

    async fn related_page(
        &self,
        id: &ItemId,
        ranked: &[ItemId],
        viewer: &Viewer,
        profile_rating: Option<&str>,
    ) -> Result<PaginatedLibraryResult, ServiceError> {
        let user = viewer
            .user_id
            .as_ref()
            .ok_or_else(|| ModelError::MediaItemNotFound(id.to_string()))?;
        let cards = visible_movie_cards(
            &self.pool,
            id,
            ranked,
            MovieAccess {
                user,
                allowed: viewer.allowed_libraries(),
                restriction: viewer.restriction(),
                profile_rating,
            },
        )
        .await?;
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

fn country(movie: &MovieSignals) -> Option<&str> {
    movie
        .original_country
        .as_deref()
        .map(str::trim)
        .filter(|s| s.len() == 2 && s.bytes().all(|c| c.is_ascii_alphabetic()))
}

fn language(movie: &MovieSignals) -> Option<String> {
    movie
        .original_language
        .as_deref()
        .and_then(mariner_types::normalize_language)
}

fn affinity(
    seed: &MovieSignals,
    seed_language: Option<&str>,
    other: &MovieSignals,
) -> Option<Affinity> {
    let franchise = seed.franchise_id.is_some()
        && seed.franchise_id == other.franchise_id
        && seed.provider.is_some()
        && seed.provider == other.provider;
    let billing = seed
        .leads
        .iter()
        .filter_map(|(person, order)| {
            other
                .leads
                .iter()
                .find(|(id, _)| id == person)
                .map(|(_, rank)| (*order, *rank))
        })
        .min();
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
    let lead_only = billing.is_some_and(|(a, b)| a <= 1 && b <= 1)
        && (seed.genres.is_empty() || other.genres.is_empty());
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

fn identities(movie: &MovieSignals) -> impl Iterator<Item = (String, &str)> {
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
            // Direct movie ids may include the provider's movie namespace;
            // remote bridges carry the bare id.
            let key = k.strip_prefix(&format!("{provider}-movie-")).unwrap_or(k);
            (provider, key)
        })
}

fn rank(seed: &MovieSignals, candidates: &[MovieSignals]) -> Vec<ItemId> {
    let seed_language = language(seed);
    let mut ranked: Vec<_> = candidates
        .iter()
        .filter_map(|movie| {
            Some((
                Reverse(affinity(seed, seed_language.as_deref(), movie)?),
                movie,
            ))
        })
        .collect();
    ranked
        .sort_unstable_by(|(a, x), (b, y)| a.cmp(b).then_with(|| x.id.as_str().cmp(y.id.as_str())));
    let mut seen: HashSet<_> = identities(seed).collect();
    ranked
        .into_iter()
        .filter_map(|(_, movie)| {
            if identities(movie).any(|identity| seen.contains(&identity)) {
                return None;
            }
            seen.extend(identities(movie));
            Some(movie.id.clone())
        })
        .take(RAIL_SIZE)
        .collect()
}
