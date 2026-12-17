use super::*;

use super::people::person_headshot_route;

/// Lightweight cast reference for embedding in item responses.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct CastSummary {
    pub id: String,
    pub person_id: String,
    pub name: String,
    pub character_name: Option<String>,
    pub headshot_url: Option<String>,
    pub billing_order: Option<i64>,
}

impl CastSummary {
    /// Build from a domain cast-with-person join row.
    pub fn from_cast_with_person(c: &CastWithPerson) -> Self {
        CastSummary {
            id: c.id.to_string(),
            person_id: c.person_id.to_string(),
            name: c.name.clone(),
            character_name: c.character_name.clone(),
            headshot_url: c
                .headshot_url
                .clone()
                .map(|_| person_headshot_route(&c.person_id)),
            billing_order: c.billing_order,
        }
    }

    /// Build from a cast row with a localized display name.
    pub fn from_cast_with_person_localized(
        c: &CastWithPerson,
        translations: Option<&mariner_core::TranslationMap>,
        locale: &str,
    ) -> Self {
        let mut summary = Self::from_cast_with_person(c);
        if let Some(name) =
            translations.and_then(|tr| mariner_core::localized_value(tr, "name", locale))
        {
            summary.name = name.to_owned();
        }
        summary
    }

    /// Build from an episode-aggregated cast row with a localized display name.
    pub fn from_aggregated_localized(
        c: &AggregatedCast,
        translations: Option<&mariner_core::TranslationMap>,
        locale: &str,
    ) -> Self {
        let mut summary = Self::from_aggregated(c);
        if let Some(name) =
            translations.and_then(|tr| mariner_core::localized_value(tr, "name", locale))
        {
            summary.name = name.to_owned();
        }
        summary
    }

    /// Build from an episode-aggregated cast row (show/season rollup). There is
    /// no join-row id — the person id stands in, and `character_name` carries
    /// the comma-joined distinct characters.
    pub fn from_aggregated(c: &AggregatedCast) -> Self {
        CastSummary {
            id: c.person_id.to_string(),
            person_id: c.person_id.to_string(),
            name: c.name.clone(),
            character_name: c.characters.clone(),
            headshot_url: c
                .headshot_url
                .clone()
                .map(|_| person_headshot_route(&c.person_id)),
            billing_order: None,
        }
    }
}

/// Lightweight crew reference for embedding in item responses.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct CrewSummary {
    pub id: String,
    pub person_id: String,
    pub name: String,
    pub job: String,
    pub headshot_url: Option<String>,
}

impl CrewSummary {
    /// Build from a domain crew-with-person join row.
    pub fn from_crew_with_person(c: &CrewWithPerson) -> Self {
        CrewSummary {
            id: c.id.to_string(),
            person_id: c.person_id.to_string(),
            name: c.name.clone(),
            job: c.job.clone(),
            headshot_url: c
                .headshot_url
                .clone()
                .map(|_| person_headshot_route(&c.person_id)),
        }
    }

    /// Build from a crew row with a localized display name.
    pub fn from_crew_with_person_localized(
        c: &CrewWithPerson,
        translations: Option<&mariner_core::TranslationMap>,
        locale: &str,
    ) -> Self {
        let mut summary = Self::from_crew_with_person(c);
        if let Some(name) =
            translations.and_then(|tr| mariner_core::localized_value(tr, "name", locale))
        {
            summary.name = name.to_owned();
        }
        summary
    }

    /// Build from an episode-aggregated crew row with a localized display name.
    pub fn from_aggregated_localized(
        c: &AggregatedCrew,
        translations: Option<&mariner_core::TranslationMap>,
        locale: &str,
    ) -> Self {
        let mut summary = Self::from_aggregated(c);
        if let Some(name) =
            translations.and_then(|tr| mariner_core::localized_value(tr, "name", locale))
        {
            summary.name = name.to_owned();
        }
        summary
    }

    /// Build from an episode-aggregated crew row (show/season rollup). The
    /// person id stands in for the missing join-row id.
    pub fn from_aggregated(c: &AggregatedCrew) -> Self {
        CrewSummary {
            id: c.person_id.to_string(),
            person_id: c.person_id.to_string(),
            name: c.name.clone(),
            job: c.job.clone(),
            headshot_url: c
                .headshot_url
                .clone()
                .map(|_| person_headshot_route(&c.person_id)),
        }
    }
}

/// A trailer/video link as exposed to the UI — enough to render a "watch
/// trailer" button (open the resolved URL) without leaking provider ids.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct TrailerSummary {
    pub name: Option<String>,
    /// Resolved playable URL (YouTube/Vimeo).
    pub url: Option<String>,
    pub site: Option<String>,
    pub kind: Option<String>,
    /// True when the studio marked it official.
    pub is_official: bool,
}

impl TrailerSummary {
    /// Build from a domain trailer row.
    pub fn from_trailer(t: &Trailer) -> Self {
        TrailerSummary {
            name: t.name.clone(),
            url: t.url.clone(),
            site: t.site.clone(),
            kind: t.kind.clone(),
            is_official: t.is_official.unwrap_or(0) != 0,
        }
    }
}

/// A production company / studio as exposed to the UI.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct CompanySummary {
    pub id: String,
    pub name: String,
    pub slug: Option<String>,
}

impl CompanySummary {
    /// Build from a domain company row.
    pub fn from_company(c: &Company) -> Self {
        CompanySummary {
            id: c.id.to_string(),
            name: c.name.clone(),
            slug: c.slug.clone(),
        }
    }
}
