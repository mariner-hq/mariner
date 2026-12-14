//! Snapshot-only scrubbing for backups.
//!
//! This SQL runs against a standalone SQLite snapshot created by the backup
//! service, never against the live database. It is the one explicit exception
//! to the repository write-actor rule, recorded in the architecture decisions
//! and enforced by its guard.

use std::path::Path;

use super::backup::BackupError;

/// Remove plaintext server secrets and bearer credentials from a backup
/// snapshot before it is stored or offered for download. Secrets can be
/// re-entered after a restore; leaking backup files must not leak them.
pub(super) fn scrub_backup_secrets(path: &Path) -> Result<(), BackupError> {
    let mut conn = rusqlite::Connection::open(path)?;
    conn.execute_batch("PRAGMA secure_delete = ON;")?;
    {
        let tx = conn.transaction()?;
        for def in crate::config::EDITABLE_SETTINGS
            .iter()
            .filter(|def| def.kind.is_secret())
        {
            tx.execute("DELETE FROM app_settings WHERE key = ?1", [def.key])?;
        }
        tx.execute("DELETE FROM sessions", [])?;
        tx.execute("DELETE FROM share_tokens", [])?;
        // Webhook endpoint URLs commonly embed bearer credentials, so the
        // backup does not preserve webhook configurations either.
        tx.execute("DELETE FROM webhook_configs", [])?;
        tx.commit()?;
    }
    // Rebuild the file so deleted values cannot linger in free pages or slack.
    conn.execute_batch("VACUUM;")?;
    Ok(())
}
