//! Short-lived TV sign-in challenges. No lock is held across database work.

use super::auth::AuthService;
use crate::{SessionId, UserId, services::ServiceError};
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
    pub user_code: String,
    pub device_code: String,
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
    user_code: String,
    deadline: Instant,
    next_poll: Instant,
    decision: Decision,
}

#[derive(Default)]
pub struct PairingService {
    challenges: Mutex<HashMap<String, Challenge>>,
}

fn display_code() -> String {
    // Exactly 32 symbols, excluding easily confused 0/O and 1/I.
    const SYMBOLS: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let mut bytes = [0; 8];
    OsRng.fill_bytes(&mut bytes);
    let mut code: String = bytes
        .iter()
        .map(|b| SYMBOLS[(b & 31) as usize] as char)
        .collect();
    code.insert(4, '-');
    code
}

impl PairingService {
    pub fn start(&self) -> Result<Codes, PairingError> {
        let mut active = self.challenges.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        active.retain(|_, c| c.deadline > now);
        if active.len() >= MAX_CHALLENGES {
            return Err(PairingError::Limited);
        }
        let mut user_code = display_code();
        while active.values().any(|c| c.user_code == user_code) {
            user_code = display_code();
        }
        let device_code = Uuid::new_v4().to_string();
        // Keep both codes reserved until expiry, including after a denial.
        active.insert(
            device_code.clone(),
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
        code: &str,
        account: UserId,
        session: SessionId,
        approve: bool,
    ) -> Result<(), PairingError> {
        let mut active = self.challenges.lock().unwrap_or_else(|e| e.into_inner());
        let challenge = active
            .values_mut()
            .find(|c| c.user_code == code)
            .filter(|c| c.deadline > Instant::now() && matches!(c.decision, Decision::Pending))
            .ok_or(PairingError::Invalid)?;
        challenge.decision = if approve {
            Decision::Approved(Approval { account, session })
        } else {
            Decision::Closed
        };
        Ok(())
    }

    fn claim(&self, code: &str) -> Result<Option<(Approval, Instant)>, PairingError> {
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
        code: &str,
        auth: &AuthService,
    ) -> Result<Option<String>, PairingError> {
        let Some((approval, deadline)) = self.claim(code)? else {
            return Ok(None);
        };
        let token = auth
            .redeem_device(approval.account, approval.session, deadline)
            .await?;
        token.map(Some).ok_or(PairingError::Invalid)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
