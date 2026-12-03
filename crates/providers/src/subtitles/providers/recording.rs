//! A test double that records the last search query, so core tests can assert
//! what the service built (e.g. that an episode searched its show anchor) without
//! a network.

use std::sync::{Arc, Mutex};

use async_trait::async_trait;

use super::super::error::SubtitleProviderError;
use super::super::traits::SubtitleProvider;
use super::super::types::{SubtitleCandidate, SubtitleQuery};

/// Records every `search` query and always reports `NotFound` so the gateway
/// stops.
#[derive(Debug, Clone, Default)]
pub struct RecordingSubtitleProvider {
    last_query: Arc<Mutex<Option<SubtitleQuery>>>,
}

impl RecordingSubtitleProvider {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn last_query(&self) -> Option<SubtitleQuery> {
        self.last_query
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

#[async_trait]
impl SubtitleProvider for RecordingSubtitleProvider {
    fn name(&self) -> &'static str {
        "recording"
    }

    async fn search(
        &self,
        query: &SubtitleQuery,
    ) -> Result<Vec<SubtitleCandidate>, SubtitleProviderError> {
        *self
            .last_query
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(query.clone());
        Err(SubtitleProviderError::NotFound("recorded".into()))
    }

    async fn download(
        &self,
        _candidate: &SubtitleCandidate,
    ) -> Result<Vec<u8>, SubtitleProviderError> {
        Ok(b"1\n00:00:01,000 --> 00:00:03,000\nrecorded\n\n".to_vec())
    }
}
