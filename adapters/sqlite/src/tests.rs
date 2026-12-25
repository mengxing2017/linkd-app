use super::*;
use rusqlite::OpenFlags;
use std::{fs, time::Instant};

#[test]
fn creates_only_v1_settings_and_keeps_writes_across_reopen() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("settings.sqlite3");
    let mut store = SettingsStore::open(&path).unwrap();
    assert_eq!(schema_version(&store.0).unwrap(), 1);
    assert_eq!(store.read().unwrap(), Settings::default());
    assert_eq!(
        store.write(SettingChange::ReceiveEnabled(true)).unwrap(),
        Settings {
            receive_enabled: true,
            ..Settings::default()
        },
    );
    let expected = Settings {
        receive_enabled: true,
        peer_position: PeerPosition::Left,
    };
    assert_eq!(
        store
            .write(SettingChange::PeerPosition(PeerPosition::Left))
            .unwrap(),
        expected
    );
    drop(store);

    let mut reopened = SettingsStore::open(&path).unwrap();
    assert_eq!(reopened.read().unwrap(), expected);
    let mut query = reopened
        .0
        .prepare("SELECT name FROM sqlite_schema WHERE type = 'table' ORDER BY name")
        .unwrap();
    let tables: Vec<String> = query
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(tables, ["local_settings", "ui_preferences"]);
    for sql in [
        "INSERT INTO local_settings VALUES (2, 0)",
        "UPDATE local_settings SET receive_enabled = 2",
        "INSERT INTO ui_preferences VALUES (2, 'left')",
        "UPDATE ui_preferences SET peer_position = 'center'",
    ] {
        assert_eq!(
            reopened.0.execute(sql, []).unwrap_err().sqlite_error_code(),
            Some(ErrorCode::ConstraintViolation)
        );
    }
}

#[test]
fn migration_failure_rolls_back_schema_rows_and_version() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("settings.sqlite3");
    let migration =
        format!("{V1}\nPRAGMA user_version = 1; INSERT INTO local_settings VALUES (2, 0);");
    let database = Connection::open(&path).unwrap();
    assert!(SettingsStore::initialize(database, &migration).is_err());
    let database = Connection::open(&path).unwrap();
    assert_eq!(schema_version(&database).unwrap(), 0);
    let tables: i64 = database
        .query_row("SELECT count(*) FROM sqlite_schema", [], |row| row.get(0))
        .unwrap();
    assert_eq!(tables, 0);
    assert_eq!(
        SettingsStore::open(&path).unwrap().read().unwrap(),
        Settings::default()
    );
}

#[test]
fn newer_database_and_corrupt_files_remain_untouched() {
    let directory = tempfile::tempdir().unwrap();
    let newer_path = directory.path().join("newer.sqlite3");
    let database = Connection::open(&newer_path).unwrap();
    database.execute_batch("CREATE TABLE future_settings (value TEXT); INSERT INTO future_settings VALUES ('test'); PRAGMA user_version = 2;").unwrap();
    drop(database);
    let before = fs::read(&newer_path).unwrap();
    assert!(matches!(
        SettingsStore::open(&newer_path),
        Err(StoreError::UnsupportedVersion(2))
    ));
    assert_eq!(fs::read(&newer_path).unwrap(), before);

    let broken_path = directory.path().join("broken.sqlite3");
    let broken = b"synthetic invalid SQLite file";
    fs::write(&broken_path, broken).unwrap();
    assert!(matches!(
        SettingsStore::open(&broken_path),
        Err(StoreError::Corrupt)
    ));
    assert_eq!(fs::read(&broken_path).unwrap(), broken);
}

#[test]
fn read_only_database_is_reported_without_changing_it() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("settings.sqlite3");
    SettingsStore::open(&path).unwrap();
    let before = fs::read(&path).unwrap();
    let database = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    assert!(matches!(
        SettingsStore::initialize(database, V1),
        Err(StoreError::NotWritable)
    ));
    assert_eq!(fs::read(&path).unwrap(), before);
}

#[test]
fn a_busy_writer_times_out_without_overwriting_settings() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("settings.sqlite3");
    let mut store = SettingsStore::open(&path).unwrap();
    let mut other = Connection::open(&path).unwrap();
    let lock = other
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .unwrap();
    let started = Instant::now();
    assert_eq!(
        store.write(SettingChange::ReceiveEnabled(true)),
        Err(StoreError::Locked)
    );
    assert!(started.elapsed() < Duration::from_secs(5));
    lock.rollback().unwrap();
    assert_eq!(store.read().unwrap(), Settings::default());
    assert!(
        store
            .write(SettingChange::ReceiveEnabled(true))
            .unwrap()
            .receive_enabled
    );
}

#[test]
fn missing_rows_use_defaults_and_can_be_written_again() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("settings.sqlite3");
    let mut store = SettingsStore::open(&path).unwrap();
    store
        .0
        .execute_batch("DELETE FROM local_settings; DELETE FROM ui_preferences;")
        .unwrap();
    assert_eq!(store.read().unwrap(), Settings::default());
    assert_eq!(
        store
            .write(SettingChange::PeerPosition(PeerPosition::Left))
            .unwrap()
            .peer_position,
        PeerPosition::Left
    );
    assert!(
        store
            .write(SettingChange::ReceiveEnabled(true))
            .unwrap()
            .receive_enabled
    );
}
