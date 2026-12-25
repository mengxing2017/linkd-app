use std::{path::Path, time::Duration};

use rusqlite::{
    Connection, DatabaseName, ErrorCode, OpenFlags, OptionalExtension, TransactionBehavior,
};

const SCHEMA_VERSION: i64 = 1;
const V1: &str = include_str!("v1.sql");
const LOCK_TIMEOUT: Duration = Duration::from_millis(250);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PeerPosition {
    Left,
    #[default]
    Right,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Settings {
    pub receive_enabled: bool,
    pub peer_position: PeerPosition,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingChange {
    ReceiveEnabled(bool),
    PeerPosition(PeerPosition),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoreError {
    Locked,
    NotWritable,
    Corrupt,
    UnsupportedVersion(i64),
    Unavailable,
}

impl From<rusqlite::Error> for StoreError {
    fn from(error: rusqlite::Error) -> Self {
        match error.sqlite_error_code() {
            Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked) => Self::Locked,
            Some(ErrorCode::ReadOnly | ErrorCode::PermissionDenied | ErrorCode::DiskFull) => {
                Self::NotWritable
            }
            Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase) => Self::Corrupt,
            _ => Self::Unavailable,
        }
    }
}

pub struct SettingsStore(Connection);

impl SettingsStore {
    pub fn open(path: &Path) -> Result<Self, StoreError> {
        Self::initialize(Connection::open(path)?, V1)
    }

    pub fn open_existing(path: &Path) -> Result<Self, StoreError> {
        Self::initialize(
            Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?,
            V1,
        )
    }

    fn initialize(mut database: Connection, migration: &str) -> Result<Self, StoreError> {
        database.busy_timeout(LOCK_TIMEOUT)?;
        let version = schema_version(&database)?;
        check_version(version)?;
        if database.is_readonly(DatabaseName::Main)? {
            return Err(StoreError::NotWritable);
        }
        if version == 0 {
            let transaction = database.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let version = schema_version(&transaction)?;
            check_version(version)?;
            if version == 0 {
                transaction.execute_batch(migration)?;
                transaction.pragma_update(None, "user_version", SCHEMA_VERSION)?;
            }
            transaction.commit()?;
        }
        Ok(Self(database))
    }

    pub fn read(&mut self) -> Result<Settings, StoreError> {
        let transaction = self.0.transaction()?;
        let settings = read_settings(&transaction)?;
        transaction.commit()?;
        Ok(settings)
    }

    pub fn write(&mut self, change: SettingChange) -> Result<Settings, StoreError> {
        let transaction = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        match change {
            SettingChange::ReceiveEnabled(enabled) => transaction.execute(
                "INSERT INTO local_settings (settings_id, receive_enabled) VALUES (1, ?1)
                 ON CONFLICT(settings_id) DO UPDATE SET receive_enabled = excluded.receive_enabled",
                [enabled],
            )?,
            SettingChange::PeerPosition(position) => transaction.execute(
                "INSERT INTO ui_preferences (preferences_id, peer_position) VALUES (1, ?1)
                 ON CONFLICT(preferences_id) DO UPDATE SET peer_position = excluded.peer_position",
                [match position {
                    PeerPosition::Left => "left",
                    PeerPosition::Right => "right",
                }],
            )?,
        };
        let settings = read_settings(&transaction)?;
        transaction.commit()?;
        Ok(settings)
    }
}

fn schema_version(database: &Connection) -> rusqlite::Result<i64> {
    database.pragma_query_value(None, "user_version", |row| row.get(0))
}

fn check_version(version: i64) -> Result<(), StoreError> {
    match version {
        0 | SCHEMA_VERSION => Ok(()),
        _ => Err(StoreError::UnsupportedVersion(version)),
    }
}

fn read_settings(database: &Connection) -> Result<Settings, StoreError> {
    let enabled: Option<i64> = database
        .query_row(
            "SELECT receive_enabled FROM local_settings WHERE settings_id = 1",
            [],
            |row| row.get(0),
        )
        .optional()?;
    let position: Option<String> = database
        .query_row(
            "SELECT peer_position FROM ui_preferences WHERE preferences_id = 1",
            [],
            |row| row.get(0),
        )
        .optional()?;
    Ok(Settings {
        receive_enabled: match enabled {
            None | Some(0) => false,
            Some(1) => true,
            _ => return Err(StoreError::Corrupt),
        },
        peer_position: match position.as_deref() {
            Some("left") => PeerPosition::Left,
            None | Some("right") => PeerPosition::Right,
            _ => return Err(StoreError::Corrupt),
        },
    })
}

#[cfg(test)]
mod tests;
