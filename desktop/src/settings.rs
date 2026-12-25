use std::{fs, io, path::PathBuf};

use linkd_settings_sqlite::{SettingChange, Settings, SettingsStore, StoreError};

pub fn app_settings_path() -> Option<PathBuf> {
    dirs::data_local_dir().map(|directory| directory.join("LinkDisplay").join("settings.sqlite3"))
}

pub fn load(path: Option<PathBuf>) -> Result<Settings, StoreError> {
    let path = path.ok_or(StoreError::Unavailable)?;
    let parent = path.parent().ok_or(StoreError::Unavailable)?;
    fs::create_dir_all(parent).map_err(|error| match error.kind() {
        io::ErrorKind::PermissionDenied => StoreError::NotWritable,
        _ => StoreError::Unavailable,
    })?;
    SettingsStore::open(&path)?.read()
}

pub fn save(path: Option<PathBuf>, change: SettingChange) -> Result<Settings, StoreError> {
    let path = path.ok_or(StoreError::Unavailable)?;
    SettingsStore::open_existing(&path)?.write(change)
}

#[derive(Default)]
pub enum SettingsState {
    #[default]
    Loading,
    Unavailable(StoreError),
    Ready(ReadySettings),
}

pub struct ReadySettings {
    saved: Settings,
    status: SaveStatus,
    receive_off_unsaved: bool,
}

#[derive(Clone, Copy)]
enum SaveStatus {
    Idle,
    Saving(SettingChange),
    Saved,
    Failed(StoreError),
}

impl SettingsState {
    pub fn from_load(result: Result<Settings, StoreError>) -> Self {
        match result {
            Ok(saved) => Self::Ready(ReadySettings {
                saved,
                status: SaveStatus::Idle,
                receive_off_unsaved: false,
            }),
            Err(error) => Self::Unavailable(error),
        }
    }

    pub fn visible(&self) -> Settings {
        match self {
            Self::Ready(state) => Settings {
                receive_enabled: state.saved.receive_enabled && !state.receive_off_unsaved,
                ..state.saved
            },
            _ => Settings::default(),
        }
    }

    pub fn can_save(&self) -> bool {
        matches!(self, Self::Ready(state) if !matches!(state.status, SaveStatus::Saving(_)))
    }

    pub fn begin_save(&mut self, change: SettingChange) -> bool {
        if !self.can_save() {
            return false;
        }
        if let Self::Ready(state) = self {
            state.status = SaveStatus::Saving(change);
        }
        true
    }

    pub fn finish_save(&mut self, result: Result<Settings, StoreError>) {
        let Self::Ready(state) = self else { return };
        let SaveStatus::Saving(change) = state.status else {
            return;
        };
        state.status = match result {
            Ok(saved) => {
                state.saved = saved;
                if matches!(change, SettingChange::ReceiveEnabled(_)) {
                    state.receive_off_unsaved = false;
                }
                SaveStatus::Saved
            }
            Err(error) => {
                if change == SettingChange::ReceiveEnabled(false) {
                    state.receive_off_unsaved = true;
                }
                SaveStatus::Failed(error)
            }
        };
    }

    pub fn status(&self) -> String {
        match self {
            Self::Loading => "正在读取本地设置…".into(),
            Self::Unavailable(error) => format!(
                "本地设置不可用：{}；接收保持关闭。请修复后重启或退出。",
                error_label(*error)
            ),
            Self::Ready(state) => {
                let mut status = match state.status {
                    SaveStatus::Idle => "已读取本地设置。".into(),
                    SaveStatus::Saving(_) => "正在保存…".into(),
                    SaveStatus::Saved => "已保存本次修改。".into(),
                    SaveStatus::Failed(error) => {
                        format!("本次修改未保存：{}。", error_label(error))
                    }
                };
                if state.receive_off_unsaved {
                    status.push_str("接收意图本次保持关闭，但关闭未保存，重启后可能仍显示开启。当前未启动监听。");
                }
                status
            }
        }
    }
}

fn error_label(error: StoreError) -> &'static str {
    match error {
        StoreError::Locked => "数据库正被占用",
        StoreError::NotWritable => "无法写入数据库，请检查权限和磁盘空间",
        StoreError::Corrupt => "数据库文件损坏",
        StoreError::UnsupportedVersion(_) => "数据库版本不受支持，请使用兼容版本",
        StoreError::Unavailable => "无法打开或读取数据库",
    }
}

#[cfg(test)]
mod tests;
