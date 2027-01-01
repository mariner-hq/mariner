//! Short-lived TV sign-in challenges. No lock is held across database work.

use super::auth::{AuthService, ValidatedSession};
use crate::{ModelError, SessionId, UserId, services::ServiceError};
use rand_core::{OsRng, RngCore};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use thiserror::Error;
use uuid::Uuid;

pub const LIFETIME: Duration = Duration::from_secs(300);
pub const INTERVAL: Duration = Duration::from_secs(5);
const MAX_CHALLENGES: usize = 1024;

#[derive(Debug, Error)]
pub enum PairingError {
    #[error("Code is invalid or no longer available")]
    Invalid,
    #[error("Try again later")]
    Limited,
    #[error(transparent)]
    Service(#[from] ServiceError),
}

pub struct Codes {
    pub user_code: UserCode,
    pub device_code: DeviceCode,
}

// Neither code implements Debug or Display. Only the start response exposes them.
#[derive(Clone, PartialEq, Eq)]
pub struct UserCode(String);

impl UserCode {
    // Exactly 32 symbols, excluding easily confused 0/O and 1/I.
    const SYMBOLS: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";

    fn generate() -> Self {
        let mut bytes = [0; 8];
        OsRng.fill_bytes(&mut bytes);
        let mut code: String = bytes
            .iter()
            .map(|b| Self::SYMBOLS[(b & 31) as usize] as char)
            .collect();
        code.insert(4, '-');
        Self(code)
    }

    pub fn parse(code: String) -> Result<Self, PairingError> {
        if code.len() != 9
            || !code.bytes().enumerate().all(|(i, b)| {
                if i == 4 {
                    b == b'-'
                } else {
                    Self::SYMBOLS.contains(&b)
                }
            })
        {
            return Err(PairingError::Invalid);
        }
        Ok(Self(code))
    }

    pub fn into_string(self) -> String {
        self.0
    }
}

#[derive(Clone, Copy, Hash, PartialEq, Eq)]
pub struct DeviceCode(Uuid);

impl DeviceCode {
    pub fn parse(code: &str) -> Result<Self, PairingError> {
        let uuid = Uuid::parse_str(code).map_err(|_| PairingError::Invalid)?;
        if uuid.to_string() != code {
            return Err(PairingError::Invalid);
        }
        Ok(Self(uuid))
    }

    pub fn into_string(self) -> String {
        self.0.to_string()
    }
}

struct Approval {
    account: UserId,
    session: SessionId,
}

enum Decision {
    Pending,
    Approved(Approval),
    Closed,
}

struct Challenge {
    user_code: UserCode,
    deadline: Instant,
    next_poll: Instant,
    decision: Decision,
}

#[derive(Default)]
pub struct PairingService {
    challenges: Mutex<HashMap<DeviceCode, Challenge>>,
}

impl PairingService {
    pub fn start(&self) -> Result<Codes, PairingError> {
        let mut active = self.challenges.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        active.retain(|_, c| c.deadline > now);
        if active.len() >= MAX_CHALLENGES {
            return Err(PairingError::Limited);
        }
        let mut user_code = UserCode::generate();
        while active.values().any(|c| c.user_code == user_code) {
            user_code = UserCode::generate();
        }
        let device_code = DeviceCode(Uuid::new_v4());
        // Keep both codes reserved until expiry, including after a denial.
        active.insert(
            device_code,
            Challenge {
                user_code: user_code.clone(),
                deadline: now + LIFETIME,
                next_poll: now,
                decision: Decision::Pending,
            },
        );
        Ok(Codes {
            user_code,
            device_code,
        })
    }

    pub fn decide(
        &self,
        code: &UserCode,
        account: UserId,
        session: SessionId,
        approve: bool,
    ) -> Result<(), PairingError> {
        let mut active = self.challenges.lock().unwrap_or_else(|e| e.into_inner());
        let challenge = active
            .values_mut()
            .find(|c| &c.user_code == code)
            .filter(|c| c.deadline > Instant::now() && matches!(c.decision, Decision::Pending))
            .ok_or(PairingError::Invalid)?;
        challenge.decision = if approve {
            Decision::Approved(Approval { account, session })
        } else {
            Decision::Closed
        };
        Ok(())
    }

    fn claim(&self, code: &DeviceCode) -> Result<Option<(Approval, Instant)>, PairingError> {
        let mut active = self.challenges.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        let challenge = active
            .get_mut(code)
            .filter(|c| c.deadline > now)
            .ok_or(PairingError::Invalid)?;
        if matches!(challenge.decision, Decision::Closed) {
            return Err(PairingError::Invalid);
        }
        if now < challenge.next_poll {
            return Err(PairingError::Limited);
        }
        if matches!(challenge.decision, Decision::Pending) {
            challenge.next_poll = now + INTERVAL;
            return Ok(None);
        }
        // Consume before yielding to the writer. Cancellation cannot reopen a grant.
        match std::mem::replace(&mut challenge.decision, Decision::Closed) {
            Decision::Approved(approval) => Ok(Some((approval, challenge.deadline))),
            _ => Err(PairingError::Invalid),
        }
    }

    pub async fn poll(
        &self,
        code: &DeviceCode,
        auth: &AuthService,
    ) -> Result<Option<(String, ValidatedSession)>, PairingError> {
        let Some((approval, deadline)) = self.claim(code)? else {
            return Ok(None);
        };
        let token = auth
            .redeem_device(approval.account, approval.session, deadline)
            .await?
            .ok_or(PairingError::Invalid)?;
        // Account-wide logout can commit between issuance and this read.
        let viewer = auth
            .validate_session(&token)
            .await
            .map_err(|error| match error {
                ServiceError::Repository(ModelError::InvalidCredentials) => PairingError::Invalid,
                other => PairingError::Service(other),
            })?;
        Ok(Some((token, viewer)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn pending_poll_preserves_approval_until_cooldown_then_redeems_once() {
        let db = crate::test_support::test_db().await;
        let auth = AuthService::new(db.pool.clone()).with_write_actor(db.handle.clone());
        let user = crate::test_support::seed_user(&db.handle, "viewer", false).await;
        let phone = auth.create_session(user.id.clone()).await.unwrap();
        let session = auth.validate_session(&phone).await.unwrap();
        let service = PairingService::default();
        let codes = service.start().unwrap();
        let code = &codes.device_code;
        assert!(service.poll(code, &auth).await.unwrap().is_none());
        service
            .decide(&codes.user_code, user.id.clone(), session.session_id, true)
            .unwrap();
        assert!(matches!(
            service.poll(code, &auth).await,
            Err(PairingError::Limited)
        ));
        service
            .challenges
            .lock()
            .unwrap()
            .get_mut(code)
            .unwrap()
            .next_poll -= INTERVAL;
        let (token, viewer) = service.poll(code, &auth).await.unwrap().unwrap();
        assert_eq!(viewer.user.id, user.id);
        assert_ne!(token, phone);
        assert!(matches!(
            service.poll(code, &auth).await,
            Err(PairingError::Invalid)
        ));
    }

    #[test]
    fn expiry_applies_before_and_after_approval_and_releases_capacity() {
        let service = PairingService::default();
        let codes = service.start().unwrap();
        service
            .decide(&codes.user_code, UserId::new(), SessionId::new(), true)
            .unwrap();
        let pending = service.start().unwrap();
        for challenge in service.challenges.lock().unwrap().values_mut() {
            challenge.deadline = Instant::now();
        }
        assert!(matches!(
            service.claim(&codes.device_code),
            Err(PairingError::Invalid)
        ));
        assert!(matches!(
            service.decide(&pending.user_code, UserId::new(), SessionId::new(), true),
            Err(PairingError::Invalid)
        ));
        service.start().unwrap();
        assert_eq!(service.challenges.lock().unwrap().len(), 1);
    }
}
