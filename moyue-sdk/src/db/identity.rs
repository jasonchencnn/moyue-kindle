use inkread_core::sync::{Session, SyncConfig};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::{SdkError, SdkResult};

#[derive(Serialize, Deserialize)]
pub(crate) struct StoredSession {
    pub(crate) token: Session,
    pub(crate) user_id: String,
    pub(crate) email: Option<String>,
}

pub(crate) fn check_endpoints(connection: &Connection, config: &SyncConfig) -> SdkResult<()> {
    let stored: Option<(String, String)> = connection
        .query_row(
            "SELECT api_base, auth_base FROM auth_session WHERE singleton=1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    if stored.is_some_and(|(api, auth)| api != config.api_base || auth != config.supabase_url) {
        return Err(SdkError::AccountMismatch);
    }
    Ok(())
}

pub(crate) fn load(
    connection: &Connection,
    config: &SyncConfig,
) -> SdkResult<Option<StoredSession>> {
    check_endpoints(connection, config)?;
    let data: Option<String> = connection
        .query_row(
            "SELECT session FROM auth_session WHERE singleton=1",
            [],
            |row| row.get(0),
        )
        .optional()?
        .flatten();
    data.map(|json| Ok(serde_json::from_str(&json)?))
        .transpose()
}

pub(crate) fn save(
    connection: &Connection,
    config: &SyncConfig,
    session: &StoredSession,
) -> SdkResult<()> {
    let updated = connection.execute(
        "INSERT INTO auth_session VALUES (1, ?1, ?2, ?3, ?4)
         ON CONFLICT (singleton) DO UPDATE SET session=excluded.session
         WHERE account_id=excluded.account_id AND api_base=excluded.api_base AND auth_base=excluded.auth_base",
        params![session.user_id, config.api_base, config.supabase_url, serde_json::to_string(session)?],
    )?;
    if updated == 0 {
        return Err(SdkError::AccountMismatch);
    }
    Ok(())
}

pub(crate) fn clear(connection: &Connection) -> SdkResult<()> {
    connection.execute("UPDATE auth_session SET session=NULL WHERE singleton=1", [])?;
    Ok(())
}
