use std::path::PathBuf;

use gpui::{
    Bounds, Context, FocusHandle, IntoElement, KeyDownEvent, MouseButton, Render, Stateful,
    TitlebarOptions, WeakEntity, Window, WindowBounds, WindowHandle, WindowOptions, div,
    prelude::*, px, rgb, size,
};
use linkd_session_core::{Capability, CapabilityState, Failure, Grant, Phase, Reason, SubmitError};
use linkd_settings_sqlite::{PeerPosition, SettingChange};

use crate::{
    PRODUCT_NAME,
    settings::{self, SettingsState},
    simulation::{Action, Frame, Scenario, Simulation},
};

pub struct WorkspaceView {
    simulation: Simulation,
    address: AddressInput,
    address_focus: FocusHandle,
    message: Option<&'static str>,
    preview: Option<WindowHandle<MirrorView>>,
    opening_preview: Option<Grant>,
    settings_path: Option<PathBuf>,
    settings: SettingsState,
}

impl WorkspaceView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let address_focus = cx.focus_handle();
        address_focus.focus(window, cx);
        let owner = cx.weak_entity();
        window.on_window_should_close(cx, move |_, cx| {
            let _ = owner.update(cx, |view, cx| {
                view.simulation.shutdown();
                view.close_preview(cx);
            });
            true
        });
        let settings_path = settings::app_settings_path();
        let path = settings_path.clone();
        let loading = cx
            .background_executor()
            .spawn(async move { settings::load(path) });
        cx.spawn(async move |owner, cx| {
            let result = loading.await;
            cx.update(|cx| {
                let _ = owner.update(cx, |view, cx| {
                    view.settings = SettingsState::from_load(result);
                    cx.notify();
                });
            });
        })
        .detach();
        Self {
            simulation: Simulation::default(),
            address: AddressInput::default(),
            address_focus,
            message: None,
            preview: None,
            opening_preview: None,
            settings_path,
            settings: SettingsState::Loading,
        }
    }

    fn save_setting(&mut self, change: SettingChange, cx: &mut Context<Self>) {
        if !self.settings.begin_save(change) {
            return;
        }
        let path = self.settings_path.clone();
        let saving = cx
            .background_executor()
            .spawn(async move { settings::save(path, change) });
        cx.spawn(async move |owner, cx| {
            let result = saving.await;
            cx.update(|cx| {
                let _ = owner.update(cx, |view, cx| {
                    view.settings.finish_save(result);
                    cx.notify();
                });
            });
        })
        .detach();
        cx.notify();
    }

    fn settings_panel(&self, cx: &Context<Self>) -> gpui::Div {
        let current = self.settings.visible();
        let enabled = self.settings.can_save();
        let control = |title, selected, change| {
            button(title, enabled, selected).when(enabled, |button| {
                button.on_click(cx.listener(move |view, _, _, cx| view.save_setting(change, cx)))
            })
        };
        card("5 · 本地设置")
            .child(
                row()
                    .child("接收意图（不启动监听）")
                    .child(control(
                        "意图关闭",
                        !current.receive_enabled,
                        SettingChange::ReceiveEnabled(false),
                    ))
                    .child(control(
                        "意图开启",
                        current.receive_enabled,
                        SettingChange::ReceiveEnabled(true),
                    )),
            )
            .child(
                row()
                    .child("配对区模拟对端位置")
                    .child(control(
                        "对端在左",
                        current.peer_position == PeerPosition::Left,
                        SettingChange::PeerPosition(PeerPosition::Left),
                    ))
                    .child(control(
                        "对端在右",
                        current.peer_position == PeerPosition::Right,
                        SettingChange::PeerPosition(PeerPosition::Right),
                    )),
            )
            .child(self.settings.status())
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        self.message = match self.simulation.submit(&self.address.text) {
            Ok(()) => None,
            Err(SubmitError::InvalidAddress) => {
                Some("请输入单个 IPv4 或 IPv6 地址，不含端口或网段。")
            }
            Err(SubmitError::Busy) => Some("请先结束当前仿真。"),
        };
        cx.notify();
    }

    fn act(&mut self, action: Action, cx: &mut Context<Self>) {
        let before = self.simulation.snapshot();
        let frame = self.simulation.frame();
        self.simulation.act(action);
        self.message = match action {
            Action::ReplayOldAttempt if before == self.simulation.snapshot() => {
                Some("旧会话事件已丢弃。")
            }
            Action::ReplayOldFrame if frame == self.simulation.frame() => {
                Some("旧授权画面已丢弃。")
            }
            _ => None,
        };
        if self.simulation.frame().is_none() {
            self.close_preview(cx);
        }
        cx.notify();
    }

    fn close_preview(&mut self, cx: &mut Context<Self>) {
        self.opening_preview = None;
        if let Some(preview) = self.preview.take() {
            let _ = preview.update(cx, |_, window, _| window.remove_window());
        }
    }

    fn open_preview(&mut self, cx: &mut Context<Self>) {
        let Some(frame) = self.simulation.frame() else {
            return;
        };
        if self.opening_preview.is_some() || self.preview.is_some() {
            return;
        }
        let grant = frame.grant;
        self.opening_preview = Some(grant);
        let owner = cx.weak_entity();
        let bounds = Bounds::centered(None, size(px(640.0), px(400.0)), cx);
        let opening = cx.open_window(
            WindowOptions {
                titlebar: Some(TitlebarOptions {
                    title: Some("离线仿真 · 镜像接收".into()),
                    ..Default::default()
                }),
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            move |window, cx| {
                let close_owner = owner.clone();
                window.on_window_should_close(cx, move |_, cx| {
                    let _ = close_owner.update(cx, |view, cx| {
                        if view
                            .simulation
                            .frame()
                            .is_some_and(|frame| frame.grant == grant)
                        {
                            view.preview = None;
                            view.act(Action::StopWatching, cx);
                        }
                    });
                    true
                });
                cx.new(|cx: &mut Context<MirrorView>| {
                    if let Some(owner) = owner.upgrade() {
                        cx.observe(&owner, |_, _, cx| cx.notify()).detach();
                    }
                    MirrorView { owner, grant }
                })
            },
        );

        cx.spawn(async move |owner, cx| {
            let result = opening.await;
            cx.update(|cx| {
                let Some(owner) = owner.upgrade() else {
                    if let Ok(preview) = result {
                        let _ = preview.update(cx, |_, window, _| window.remove_window());
                    }
                    return;
                };
                owner.update(cx, |view, cx| {
                    if view.opening_preview != Some(grant) {
                        if let Ok(preview) = result {
                            let _ = preview.update(cx, |_, window, _| window.remove_window());
                        }
                        return;
                    }
                    view.opening_preview = None;
                    match result {
                        Ok(preview) => view.preview = Some(preview),
                        Err(_) => view.message = Some("无法打开镜像接收窗；仿真主窗口仍可使用。"),
                    }
                    cx.notify();
                });
            });
        })
        .detach();
        cx.notify();
    }

    fn address_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.simulation.snapshot().phase != Phase::Idle || !self.address_focus.is_focused(window)
        {
            return;
        }
        let key = &event.keystroke;
        if key.key == "enter" {
            self.submit(cx);
        } else if self.address.edit(key) {
            self.message = None;
            cx.notify();
        } else {
            return;
        }
        cx.stop_propagation();
    }
}

impl Render for WorkspaceView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.simulation.snapshot();
        let phase = state.phase;
        let idle = phase == Phase::Idle;
        let pairing = phase == Phase::AwaitingPairing && !state.local_confirmed;
        let waiting = matches!(
            phase,
            Phase::ResolvingTarget | Phase::AwaitingPairing | Phase::Connecting
        );
        let connected = phase == Phase::Connected;
        let mirror = state.capability(Capability::Mirror);
        let framed = self.simulation.frame().is_some();
        let action = |title, enabled, action| {
            button(title, enabled, false).when(enabled, |button| {
                button.on_click(cx.listener(move |view, _, _, cx| view.act(action, cx)))
            })
        };
        let address_focused = idle && self.address_focus.is_focused(window);
        let submit = button("开始仿真", idle, true).when(idle, |button| {
            button.on_click(cx.listener(|view, _, _, cx| view.submit(cx)))
        });
        let can_open = framed && self.preview.is_none() && self.opening_preview.is_none();
        let open_preview = button("打开镜像接收窗", can_open, true).when(can_open, |button| {
            button.on_click(cx.listener(|view, _, _, cx| view.open_preview(cx)))
        });

        div()
            .id("workspace")
            .size_full()
            .overflow_y_scroll()
            .bg(rgb(0x0b1220))
            .text_color(rgb(0xe4edf9))
            .text_sm()
            .p_6()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().text_xl().child(PRODUCT_NAME))
                    .child(
                        div()
                            .rounded_md()
                            .px_3()
                            .py_1()
                            .bg(rgb(0x123b43))
                            .text_color(rgb(0x93f5df))
                            .child("离线仿真"),
                    ),
            )
            .child(
                div()
                    .text_color(rgb(0x9caec5))
                    .child("所有事件在本机进程内模拟，不连接设备、不监听网络、不采集屏幕。"),
            )
            .when(
                matches!(self.settings, SettingsState::Unavailable(_)),
                |workspace| {
                    workspace.child(
                        div()
                            .text_color(rgb(0xf5a3a3))
                            .child(self.settings.status()),
                    )
                },
            )
            .child(
                card("1 · 目标与模拟场景")
                    .child(
                        row()
                            .child(
                                div()
                                    .id("target-address")
                                    .track_focus(&self.address_focus)
                                    .flex_1()
                                    .min_w_0()
                                    .px_3()
                                    .py_2()
                                    .rounded_md()
                                    .border_1()
                                    .border_color(rgb(if address_focused {
                                        0x53d9c7
                                    } else {
                                        0x344760
                                    }))
                                    .bg(rgb(0x0b1220))
                                    .cursor_text()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|view, _, window, cx| {
                                            if view.simulation.snapshot().phase == Phase::Idle {
                                                view.address_focus.focus(window, cx);
                                                cx.notify();
                                            }
                                        }),
                                    )
                                    .on_key_down(cx.listener(Self::address_key))
                                    .child(self.address.display(address_focused)),
                            )
                            .child(submit),
                    )
                    .child(row().children(Scenario::ALL.into_iter().map(|scenario| {
                        button(
                            scenario.label(),
                            idle,
                            scenario == self.simulation.scenario(),
                        )
                        .when(idle, |button| {
                            button.on_click(cx.listener(move |view, _, _, cx| {
                                view.simulation.select(scenario);
                                view.message = None;
                                cx.notify();
                            }))
                        })
                    })))
                    .when_some(self.message, |panel, message| {
                        panel.child(div().text_color(rgb(0xf5d08c)).child(message))
                    }),
            )
            .child(
                card("2 · 会话控制")
                    .child(div().text_color(rgb(0x93f5df)).child(phase_label(phase)))
                    .when_some(state.target, |panel, target| {
                        panel.child(format!("模拟目标：{target}"))
                    })
                    .when(phase == Phase::AwaitingPairing, |panel| {
                        let local = pairing_status("本端", state.local_confirmed);
                        let remote = pairing_status("模拟对端", state.remote_confirmed);
                        panel.child(match self.settings.visible().peer_position {
                            PeerPosition::Left => row().child(remote).child(local),
                            PeerPosition::Right => row().child(local).child(remote),
                        })
                    })
                    .when_some(state.failure, |panel, failure| {
                        panel.child(
                            div()
                                .text_color(rgb(0xf5a3a3))
                                .child(failure_label(failure)),
                        )
                    })
                    .child(
                        row()
                            .child(action(
                                "推进模拟事件",
                                self.simulation.has_pending(),
                                Action::Step,
                            ))
                            .child(action("本端确认", pairing, Action::ConfirmPairing))
                            .child(action("本端拒绝", pairing, Action::RejectPairing))
                            .child(action("取消尝试", waiting, Action::Cancel))
                            .child(action("模拟超时", waiting, Action::Timeout))
                            .child(action("断开会话", connected, Action::Disconnect))
                            .child(action("模拟对端断线", connected, Action::PeerDisconnect)),
                    ),
            )
            .child(
                card("3 · 镜像授权与画面")
                    .child(div().text_color(rgb(0x9caec5)).child(match mirror {
                        CapabilityState::Off => "镜像关闭 · 不会默认授权",
                        CapabilityState::AwaitingConsent(_) => "等待模拟权限响应 · 尚无画面",
                        CapabilityState::Starting(_) => "等待模拟画面就绪 · 尚无画面",
                        CapabilityState::Active(_) => "镜像已授权 · 当前为合成画面",
                    }))
                    .child(
                        row()
                            .child(action(
                                "请求镜像授权",
                                connected && mirror == CapabilityState::Off,
                                Action::RequestMirror,
                            ))
                            .child(action(
                                "停止观看",
                                mirror != CapabilityState::Off,
                                Action::StopWatching,
                            ))
                            .child(action("下一合成帧", framed, Action::NextFrame))
                            .child(open_preview),
                    )
                    .child(preview_surface(self.simulation.frame()).min_h(px(100.0))),
            )
            .child(
                card("4 · 迟到事件回归").child(
                    row()
                        .child(action(
                            "重放旧会话就绪",
                            self.simulation.has_old_attempt(),
                            Action::ReplayOldAttempt,
                        ))
                        .child(action(
                            "重放旧授权帧",
                            self.simulation.has_old_frame(),
                            Action::ReplayOldFrame,
                        )),
                ),
            )
            .child(self.settings_panel(cx))
    }
}

struct MirrorView {
    owner: WeakEntity<WorkspaceView>,
    grant: Grant,
}

impl Render for MirrorView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let frame = self
            .owner
            .upgrade()
            .and_then(|owner| owner.read(cx).simulation.frame())
            .filter(|frame| frame.grant == self.grant);
        preview_surface(frame).size_full()
    }
}

fn pairing_status(label: &str, confirmed: bool) -> gpui::Div {
    let status = if confirmed { "已确认" } else { "待确认" };
    div().flex_1().child(format!("{label}：{status}"))
}

fn button(title: &'static str, enabled: bool, selected: bool) -> Stateful<gpui::Div> {
    div()
        .id(title)
        .rounded_md()
        .border_1()
        .border_color(rgb(if selected { 0x44acac } else { 0x344760 }))
        .bg(rgb(if selected { 0x123b43 } else { 0x16243a }))
        .px_3()
        .py_1()
        .text_color(rgb(if enabled { 0xe4edf9 } else { 0x7f93ab }))
        .when(enabled, |button| {
            button
                .cursor_pointer()
                .hover(|style| style.bg(rgb(0x294661)))
        })
        .child(title)
}

fn card(title: &'static str) -> gpui::Div {
    div()
        .flex_shrink_0()
        .flex()
        .flex_col()
        .gap_2()
        .rounded_lg()
        .p_4()
        .border_1()
        .border_color(rgb(0x283950))
        .bg(rgb(0x111d2f))
        .child(div().text_base().child(title))
}

fn row() -> gpui::Div {
    div().flex().flex_wrap().items_center().gap_2()
}

fn preview_surface(frame: Option<Frame>) -> gpui::Div {
    div()
        .rounded_md()
        .bg(rgb(0x091321))
        .text_color(rgb(0xa9c0db))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_2()
        .p_3()
        .when_some(frame, |panel, frame| {
            panel
                .child(div().flex().gap_1().children((0..6).map(move |band| {
                    let colors = [0x44acac, 0x5979b5, 0xe6ba6c];
                    div().w(px(24.0)).h(px(20.0)).rounded_sm().bg(rgb(
                        colors[(band + (frame.number % 3) as usize) % colors.len()]
                    ))
                })))
                .child(format!("离线仿真 · 合成帧 {:03}", frame.number))
        })
        .when(frame.is_none(), |panel| {
            panel.child("无画面 · 未授权或已停止")
        })
}

fn phase_label(phase: Phase) -> &'static str {
    match phase {
        Phase::Idle => "空闲",
        Phase::ResolvingTarget => "模拟定位中",
        Phase::AwaitingPairing => "等待双方确认",
        Phase::Connecting => "等待模拟业务通道",
        Phase::Connected => "仿真会话已连接",
        Phase::Closing => "正在清理会话",
    }
}

fn failure_label(failure: Failure) -> String {
    let reason = match failure.reason {
        Reason::SignalUnreachable => "模拟信令不可达",
        Reason::PairingDenied => "配对被拒绝",
        Reason::TransportUnavailable => "模拟业务通道不可用",
        Reason::PermissionDenied => "模拟镜像权限被拒绝",
        Reason::CapabilityUnavailable => "模拟镜像启动失败",
        Reason::TimedOut => "本轮尝试超时",
        Reason::Cancelled => "本轮尝试已取消",
        Reason::PeerDisconnected => "模拟对端已断开",
    };
    format!("{}：{reason}", phase_label(failure.phase))
}

#[derive(Default)]
struct AddressInput {
    text: String,
    cursor: usize,
    select_all: bool,
}

impl AddressInput {
    fn edit(&mut self, key: &gpui::Keystroke) -> bool {
        if (key.modifiers.control || key.modifiers.platform) && key.key == "a" {
            self.select_all = !self.text.is_empty();
            return true;
        }
        if key.modifiers.control || key.modifiers.platform || key.modifiers.alt {
            return false;
        }
        match key.key.as_str() {
            "left" => {
                self.cursor = if self.select_all {
                    0
                } else {
                    self.cursor.saturating_sub(1)
                }
            }
            "right" => {
                self.cursor = if self.select_all {
                    self.text.len()
                } else {
                    (self.cursor + 1).min(self.text.len())
                }
            }
            "home" => self.cursor = 0,
            "end" => self.cursor = self.text.len(),
            "backspace" | "delete" if self.select_all => self.clear(),
            "backspace" => {
                if self.cursor > 0 {
                    self.cursor -= 1;
                    self.text.remove(self.cursor);
                }
            }
            "delete" => {
                if self.cursor < self.text.len() {
                    self.text.remove(self.cursor);
                }
            }
            _ => {
                let typed = key.key_char.as_deref().unwrap_or(&key.key);
                if typed.len() != 1
                    || !typed
                        .bytes()
                        .all(|byte| byte.is_ascii_graphic() || byte == b' ')
                {
                    return false;
                }
                if self.select_all {
                    self.clear();
                }
                if self.text.len() < 128 {
                    self.text.insert_str(self.cursor, typed);
                    self.cursor += typed.len();
                }
            }
        }
        self.select_all = false;
        true
    }

    fn clear(&mut self) {
        self.text.clear();
        self.cursor = 0;
    }

    fn display(&self, focused: bool) -> String {
        if self.text.is_empty() {
            "输入单个 IP，例如 192.0.2.10".into()
        } else if focused && self.select_all {
            format!("⟦{}⟧", self.text)
        } else if focused {
            format!(
                "{}▏{}",
                &self.text[..self.cursor],
                &self.text[self.cursor..]
            )
        } else {
            self.text.clone()
        }
    }
}
