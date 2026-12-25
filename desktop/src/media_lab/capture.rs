use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64},
};

use gpui::Window;

use crate::frames::Frame;

#[cfg(target_os = "linux")]
mod x11;

pub const UNSUPPORTED: &str = "真实采集暂只支持 X11 测试窗；不采整屏";
pub const CLOSED: &str = "测试源已关闭、隐藏或不可用，请重新选择";

#[derive(Clone)]
pub struct Target {
    #[cfg(target_os = "linux")]
    xid: u32,
    pub alive: Arc<AtomicBool>,
}

impl Target {
    pub fn from_test_window(window: &Window, alive: Arc<AtomicBool>) -> Option<Self> {
        #[cfg(target_os = "linux")]
        {
            Some(Self {
                xid: x11::window_id(window)?,
                alive,
            })
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = (window, alive);
            None
        }
    }
}

pub fn supported(window: &Window) -> bool {
    #[cfg(target_os = "linux")]
    {
        x11::window_id(window).is_some()
            && !std::env::var("XDG_SESSION_TYPE").is_ok_and(|kind| kind == "wayland")
            && std::env::var_os("WAYLAND_DISPLAY").is_none_or(|display| display.is_empty())
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = window;
        false
    }
}

#[derive(Default)]
pub struct Counts {
    pub sampled: AtomicU64,
    pub normalized: AtomicU64,
    pub failed: AtomicU64,
}

pub fn stream(
    target: Target,
    run: u64,
    cancelled: &AtomicBool,
    counts: &Counts,
    publish: impl FnMut(Frame),
) -> Result<u64, &'static str> {
    #[cfg(target_os = "linux")]
    {
        x11::stream(target, run, cancelled, counts, publish)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (target, run, cancelled, counts, publish);
        Err(UNSUPPORTED)
    }
}
