use super::*;
use crate::simulation::{Action, Simulation};
use linkd_session_core::{Capability, CapabilityState, Phase};
use linkd_settings_sqlite::PeerPosition;

#[test]
fn only_preferences_survive_restarting_after_an_offline_session() {
    let directory = tempfile::tempdir().unwrap();
    let path = Some(
        directory
            .path()
            .join("LinkDisplay")
            .join("settings.sqlite3"),
    );
    let mut settings = SettingsState::from_load(load(path.clone()));
    assert_eq!(settings.visible(), Settings::default());
    for change in [
        SettingChange::ReceiveEnabled(true),
        SettingChange::PeerPosition(PeerPosition::Left),
    ] {
        assert!(settings.begin_save(change));
        assert!(!settings.begin_save(change));
        assert!(!settings.status().contains("已保存"));
        settings.finish_save(save(path.clone(), change));
        assert!(settings.status().contains("已保存"));
    }

    let mut simulation = Simulation::default();
    simulation.submit("192.0.2.10").unwrap();
    for action in [
        Action::Step,
        Action::ConfirmPairing,
        Action::Step,
        Action::Step,
        Action::RequestMirror,
        Action::Step,
        Action::Step,
    ] {
        simulation.act(action);
    }
    assert!(simulation.frame().is_some());
    simulation.act(Action::Disconnect);
    simulation.shutdown();

    let reopened = SettingsState::from_load(load(path));
    assert_eq!(
        reopened.visible(),
        Settings {
            receive_enabled: true,
            peer_position: PeerPosition::Left
        }
    );
    let restarted = Simulation::default();
    assert_eq!(restarted.snapshot().phase, Phase::Idle);
    assert_eq!(
        restarted.snapshot().capability(Capability::Mirror),
        CapabilityState::Off
    );
    assert!(restarted.frame().is_none());
    assert!(!restarted.has_pending());
}

#[test]
fn invalid_storage_keeps_defaults_and_does_not_offer_writes() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("settings.sqlite3");
    let bytes = b"synthetic broken database";
    fs::write(&path, bytes).unwrap();
    let mut state = SettingsState::from_load(load(Some(path.clone())));
    assert_eq!(state.visible(), Settings::default());
    assert!(state.status().contains("数据库文件损坏"));
    assert!(!state.begin_save(SettingChange::ReceiveEnabled(true)));
    assert_eq!(fs::read(path).unwrap(), bytes);
}

#[test]
fn failed_receive_disable_remains_visible_until_a_receive_write_succeeds() {
    let saved = Settings {
        receive_enabled: true,
        ..Settings::default()
    };
    let mut state = SettingsState::from_load(Ok(saved));
    assert!(state.begin_save(SettingChange::ReceiveEnabled(false)));
    state.finish_save(Err(StoreError::Locked));
    assert!(!state.visible().receive_enabled);
    assert!(state.status().contains("重启后可能仍显示开启"));
    assert!(state.begin_save(SettingChange::PeerPosition(PeerPosition::Left)));
    state.finish_save(Ok(Settings {
        peer_position: PeerPosition::Left,
        ..saved
    }));
    assert_eq!(state.visible().peer_position, PeerPosition::Left);
    assert!(!state.visible().receive_enabled);
    assert!(state.status().contains("关闭未保存"));
    assert!(state.begin_save(SettingChange::ReceiveEnabled(false)));
    state.finish_save(Ok(Settings {
        receive_enabled: false,
        peer_position: PeerPosition::Left,
    }));
    assert!(!state.status().contains("关闭未保存"));
}

#[test]
fn failed_layout_save_does_not_change_the_display_or_claim_success() {
    let mut state = SettingsState::from_load(Ok(Settings::default()));
    assert!(state.begin_save(SettingChange::PeerPosition(PeerPosition::Left)));
    state.finish_save(Err(StoreError::NotWritable));
    assert_eq!(state.visible().peer_position, PeerPosition::Right);
    assert!(state.status().contains("本次修改未保存"));
    assert!(!state.status().contains("已保存"));
}

#[test]
fn saving_does_not_recreate_a_missing_database() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("settings.sqlite3");
    assert!(save(Some(path.clone()), SettingChange::ReceiveEnabled(true)).is_err());
    assert!(!path.exists());
}
