//! Foreground mints and cancellations linearize under `admission`. A cancelled
//! attempt stays fenced even when its first POST has not reached admission.
use super::*;

#[derive(Default)]
pub(super) struct Retirements {
    until: HashMap<(SessionId, Resource, DownloadAttemptId), i64>,
}

impl Retirements {
    pub(super) fn check(
        &mut self,
        session: &SessionId,
        resource: &Resource,
        attempt: &DownloadAttemptId,
    ) -> Result<(), TransferError> {
        let now = DownloadService::now();
        self.until.retain(|_, expiry| *expiry > now);
        if self
            .until
            .contains_key(&(session.clone(), resource.clone(), attempt.clone()))
        {
            return Err(TransferError::Retired);
        }
        Ok(())
    }
}

impl DownloadService {
    pub async fn revoke_attempt(
        &self,
        session: &SessionId,
        resource: Resource,
        attempt: DownloadAttemptId,
    ) -> Result<(), TransferError> {
        let mut retired = self.transfers.admission.lock().await;
        if retired.check(session, &resource, &attempt).is_err() {
            return Ok(());
        }
        let mut grants = self.transfers.grants.lock().await;
        Transfers::retire_locked(&mut grants, |g| g.matches(session, &resource, &attempt));
        // Never evict another cancellation to acknowledge a late DELETE.
        if retired.until.len() >= MAX_GRANTS
            || retired
                .until
                .keys()
                .filter(|(s, _, _)| s == session)
                .count()
                >= PER_USER
        {
            return Err(TransferError::Busy);
        }
        retired
            .until
            .insert((session.clone(), resource, attempt), Self::now() + LIFETIME);
        Ok(())
    }
}

impl Grant {
    fn matches(
        &self,
        session: &SessionId,
        resource: &Resource,
        attempt: &DownloadAttemptId,
    ) -> bool {
        &self.session_id == session
            && &self.resource == resource
            && self.attempt.as_ref() == Some(attempt)
    }
}

impl Transfers {
    pub(super) async fn reconcile_generation(
        &self,
        session: &SessionId,
        resource: &Resource,
        attempt: Option<&DownloadAttemptId>,
        incoming: &manifest::Generation,
        file_size: i64,
    ) -> Result<Option<Ticket>, TransferError> {
        let mut grants = self.grants.lock().await;
        if grants
            .values()
            .any(|g| &g.resource == resource && &g.manifest.generation != incoming)
        {
            // An older open can arrive after a replacement was already minted.
            // Confirm the path still names this generation before retiring it.
            drop(grants);
            incoming.check_path().await?;
            grants = self.grants.lock().await;
        }
        let mut changed = false;
        Self::retire_locked(&mut grants, |g| {
            if &g.resource == resource && &g.manifest.generation != incoming {
                changed |= attempt.is_some_and(|id| g.matches(session, resource, id));
                return true;
            }
            g.check().is_err()
        });
        if changed {
            return Err(TransferError::Changed);
        }
        let Some(id) = attempt else {
            return Ok(None);
        };
        let Some(grant) = grants
            .values()
            .find(|g| g.matches(session, resource, id))
            .cloned()
        else {
            return Ok(None);
        };
        // A lost POST reply cannot be reconstructed from a hash. Issue a new
        // credential for the same grant, expiry, scan and cancellation token.
        // Previous readers stay valid. Bound credential hashes independently.
        if grants.len() >= MAX_GRANTS
            || grants.values().filter(|g| g.owner == grant.owner).count() >= PER_USER
        {
            return Err(TransferError::Busy);
        }
        Ok(Some(self.delegate(&mut grants, grant, file_size)))
    }
}
