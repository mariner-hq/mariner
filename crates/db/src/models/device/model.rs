//! Client device model (MAR-096).

use crate::{DeviceId, UserId};

/// A client device — one browser installation (or, later, a native app)
/// belonging to a user. Its opaque `token` is server-issued and groups every
/// session from that installation.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct Device {
    pub id: DeviceId,
    pub user_id: UserId,
    pub token: String,
    pub kind: String,
    pub label: Option<String>,
    pub name: Option<String>,
    pub platform: Option<String>,
    pub browser: Option<String>,
    pub model: Option<String>,
    pub first_seen_at: i64,
    pub last_seen_at: i64,
    pub merged_into_id: Option<DeviceId>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Fields for the first insert of a device.
#[derive(Debug, Clone)]
pub struct NewDevice {
    pub id: DeviceId,
    pub user_id: UserId,
    pub token: String,
    pub kind: String,
    pub label: Option<String>,
    pub platform: Option<String>,
    pub browser: Option<String>,
    pub model: Option<String>,
    pub first_seen_at: i64,
    pub last_seen_at: i64,
}

/// A device with its session counts — the self-service device list.
///
/// Devices that were merged into another are hidden from the list, so a
/// merge removes a duplicate entry without destroying history.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct DeviceWithCounts {
    pub id: DeviceId,
    pub user_id: UserId,
    pub kind: String,
    pub label: Option<String>,
    pub name: Option<String>,
    pub platform: Option<String>,
    pub browser: Option<String>,
    pub model: Option<String>,
    pub first_seen_at: i64,
    pub last_seen_at: i64,
    pub session_count: i64,
    pub active_session_count: i64,
}

/// A device joined with its owner's identity — the admin device list.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct DeviceWithUser {
    pub id: DeviceId,
    pub user_id: UserId,
    pub username: String,
    pub display_name: Option<String>,
    pub kind: String,
    pub label: Option<String>,
    pub name: Option<String>,
    pub platform: Option<String>,
    pub browser: Option<String>,
    pub model: Option<String>,
    pub first_seen_at: i64,
    pub last_seen_at: i64,
    pub session_count: i64,
    pub active_session_count: i64,
}
