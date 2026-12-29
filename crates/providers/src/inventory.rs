//! Replacement evidence is scoped to one provider snapshot, not local files.
//! Mirror the registry key: entity kind, lowercase source, case-sensitive id.
use crate::{ProviderError, ProviderMetadata, ProviderRemoteId};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Kind {
    Season,
    Episode,
}

pub(crate) struct Inventory<'a> {
    provider: &'a str,
    seasons: HashSet<i64>,
    slots: HashSet<(i64, i64)>,
    identities: HashMap<(Kind, String, String), usize>,
    records: usize,
}

fn conflict() -> ProviderError {
    ProviderError::ProviderFailure(
        "conflicting provider inventory identities or coordinates".into(),
    )
}

impl<'a> Inventory<'a> {
    pub(crate) fn new(provider: &'a str) -> Self {
        Self {
            provider,
            seasons: HashSet::new(),
            slots: HashSet::new(),
            identities: HashMap::new(),
            records: 0,
        }
    }

    fn record(
        &mut self,
        kind: Kind,
        id: Option<&str>,
        aliases: &[ProviderRemoteId],
    ) -> Result<(), ProviderError> {
        self.records += 1;
        let primary = id.map(|key| (self.provider, key));
        for (source, key) in primary
            .into_iter()
            .chain(aliases.iter().map(|r| (r.source.as_str(), r.id.as_str())))
        {
            if source.trim().is_empty() || key.trim().is_empty() {
                return Err(conflict());
            }
            let owner = self
                .identities
                .entry((kind, source.to_ascii_lowercase(), key.to_owned()))
                .or_insert(self.records);
            // Repeating a primary key as an alias on the same record is harmless.
            if *owner != self.records {
                return Err(conflict());
            }
        }
        Ok(())
    }

    pub(crate) fn season(
        &mut self,
        number: i64,
        id: Option<&str>,
        aliases: &[ProviderRemoteId],
    ) -> Result<(), ProviderError> {
        if !self.seasons.insert(number) {
            return Err(conflict());
        }
        self.record(Kind::Season, id, aliases)
    }

    pub(crate) fn episode(
        &mut self,
        season: i64,
        number: Option<i64>,
        id: Option<&str>,
        aliases: &[ProviderRemoteId],
    ) -> Result<(), ProviderError> {
        if !self.seasons.contains(&season)
            || number.is_some_and(|n| !self.slots.insert((season, n)))
        {
            return Err(conflict());
        }
        self.record(Kind::Episode, id, aliases)
    }
}

pub(crate) fn validate(metadata: &ProviderMetadata) -> Result<(), ProviderError> {
    let mut inventory = Inventory::new(&metadata.provider);
    for season in &metadata.seasons {
        inventory.season(
            season.season_number,
            season.provider_id.as_deref(),
            &season.remote_ids,
        )?;
        if season
            .episode_count
            .is_some_and(|count| usize::try_from(count) != Ok(season.episodes.len()))
        {
            return Err(ProviderError::ProviderFailure(
                "incomplete replacement episode count".into(),
            ));
        }
        for id in &season.unnumbered_special_ids {
            inventory.episode(season.season_number, None, Some(id), &[])?;
        }
        for ep in &season.episodes {
            if ep.season_number != season.season_number {
                return Err(conflict());
            }
            inventory.episode(
                ep.season_number,
                Some(ep.episode_number),
                ep.provider_id.as_deref(),
                &ep.remote_ids,
            )?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ProviderEpisode, ProviderSeason};

    #[test]
    fn primary_and_alias_keys_have_one_owner_per_kind_and_source() {
        let alias = |source: &str, id: &str| ProviderRemoteId {
            source: source.into(),
            id: id.into(),
        };
        let mut data = ProviderMetadata {
            provider: "source".into(),
            seasons: (1..=2)
                .map(|n| ProviderSeason {
                    season_number: n,
                    provider_id: Some(n.to_string()),
                    episodes: vec![ProviderEpisode {
                        season_number: n,
                        episode_number: 1,
                        provider_id: Some(n.to_string()),
                        remote_ids: vec![alias("Other", if n == 1 { "X" } else { "x" })],
                        ..Default::default()
                    }],
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        };
        data.seasons[0].episodes[0]
            .remote_ids
            .push(alias("SOURCE", "1"));
        validate(&data).unwrap();
        let second = &mut data.seasons[1];
        second.episodes[0].remote_ids.push(alias("OTHER", "X"));
        assert!(validate(&data).is_err());
        data.seasons[1].episodes[0].remote_ids.clear();
        data.seasons[1].remote_ids.push(alias("Source", "1"));
        assert!(validate(&data).is_err());
        data.seasons[1].remote_ids.clear();
        data.seasons[1].provider_id = Some("1".into());
        assert!(validate(&data).is_err());
        data.seasons[1].provider_id = Some("2".into());
        data.seasons[1].unnumbered_special_ids.push("1".into());
        assert!(validate(&data).is_err());
        data.seasons[1].unnumbered_special_ids.clear();
        data.seasons[1].episodes[0].provider_id = Some("1".into());
        assert!(validate(&data).is_err());
    }
}
