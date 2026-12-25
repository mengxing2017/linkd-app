use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use gpui::{
    Bounds, Context, IntoElement, ObjectFit, Render, RenderImage, SharedString, StyledImage,
    TitlebarOptions, Window, WindowBounds, WindowHandle, WindowOptions, div, img, prelude::*, px,
    rgb, size,
};

use crate::{
    TITLE,
    capture::{self, Counts, Target},
    frames::{Frame, LatestFrame},
    gst,
    lifecycle::{Lifecycle, Phase, Selection, SelectionEffect, Source},
    test_source::TestSource,
};

const FIRST_FRAME_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone)]
struct LocalRun {
    alias: u64,
    target: Target,
    counts: Arc<Counts>,
}

struct Run {
    id: u64,
    started_at: Instant,
    cancelled: Arc<AtomicBool>,
    local: Option<LocalRun>,
}

#[derive(Default)]
pub struct MediaLab {
    lifecycle: Lifecycle,
    run: Option<Run>,
    selection: Option<u64>,
    sources: Vec<WindowHandle<TestSource>>,
    next_alias: u64,
    opening_source: bool,
    mailbox: Arc<Mutex<LatestFrame>>,
    image: Option<Arc<RenderImage>>,
    closing: bool,
    failure: Option<&'static str>,
    sent: u64,
    first_submission_ms: Option<u128>,
    telemetry: String,
}

impl MediaLab {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let owner = cx.weak_entity();
        window.on_window_should_close(cx, move |window, app| {
            owner
                .update(app, |view, cx| {
                    view.closing = true;
                    view.close_sources(cx);
                    if view.run.is_none() {
                        view.clear_image(window);
                        return true;
                    }
                    view.stop(window, cx);
                    false
                })
                .unwrap_or(true)
        });
        Self::default()
    }

    fn close_sources(&mut self, cx: &mut Context<Self>) {
        for handle in self.sources.drain(..) {
            let _ = handle.update(cx, |_, window, _| window.remove_window());
        }
    }

    fn make_source(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sources.retain(|handle| handle.read(cx).is_ok());
        if self.closing || self.opening_source || self.sources.len() >= 2 {
            return;
        }
        if !capture::supported(window) {
            self.failure = Some(capture::UNSUPPORTED);
            cx.notify();
            return;
        }
        self.opening_source = true;
        self.next_alias += 1;
        let alias = self.next_alias;
        let owner = cx.weak_entity();
        let observer = owner.clone();
        let bounds = Bounds::centered(None, size(px(460.0), px(300.0)), cx);
        let opening = cx.open_window(
            WindowOptions {
                titlebar: Some(TitlebarOptions {
                    title: Some(format!("LinkDisplay · 测试窗 {alias}").into()),
                    ..Default::default()
                }),
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            move |window, cx| {
                cx.new(|cx| {
                    TestSource::new(alias, window, cx, move |app| {
                        let _ = observer.update(app, |_, cx| cx.notify());
                    })
                })
            },
        );
        cx.spawn(async move |_, cx| {
            let result = opening.await;
            let handle = result.ok();
            cx.update(|app| {
                let keep = owner
                    .update(app, |view, cx| {
                        view.opening_source = false;
                        if view.closing {
                            return false;
                        }
                        if let Some(handle) = handle {
                            view.sources.push(handle);
                            view.failure = None;
                        } else {
                            view.failure = Some("无法打开专用测试窗");
                        }
                        cx.notify();
                        true
                    })
                    .unwrap_or(false);
                if !keep && let Some(handle) = handle {
                    let _ = handle.update(app, |_, window, _| window.remove_window());
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn select(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        let Some(id) = self.lifecycle.begin(Source::LocalCapture) else {
            return;
        };
        self.telemetry.clear();
        self.failure = None;
        if capture::supported(window) {
            self.selection = Some(id);
        } else {
            self.lifecycle.resolve_selection(id, Selection::Unsupported);
            self.failure = Some(capture::UNSUPPORTED);
        }
        cx.notify();
    }

    fn confirm(
        &mut self,
        id: u64,
        handle: WindowHandle<TestSource>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.selection != Some(id) || self.closing {
            return;
        }
        let local = handle.read(cx).ok().and_then(|source| {
            source.target.clone().map(|target| LocalRun {
                alias: source.alias,
                target,
                counts: Arc::default(),
            })
        });
        self.selection = None;
        if let Some(local) = local {
            if self.lifecycle.resolve_selection(id, Selection::Confirmed)
                == SelectionEffect::StartCapture
            {
                self.start_run(id, Some(local), window, cx);
            }
        } else {
            self.lifecycle.resolve_selection(id, Selection::Cancelled);
            self.failure = Some(capture::CLOSED);
            cx.notify();
        }
    }

    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        let Some(id) = self.lifecycle.begin(Source::Synthetic) else {
            return;
        };
        self.start_run(id, None, window, cx);
    }

    fn start_run(
        &mut self,
        id: u64,
        local: Option<LocalRun>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cancelled = Arc::new(AtomicBool::new(false));
        self.mailbox.lock().unwrap().start(id);
        self.run = Some(Run {
            id,
            started_at: Instant::now(),
            cancelled: cancelled.clone(),
            local: local.clone(),
        });
        self.sent = 0;
        self.first_submission_ms = None;
        self.telemetry.clear();
        self.failure = None;

        let mailbox = self.mailbox.clone();
        let executor = cx.background_executor().clone();
        let worker = executor.spawn(async move {
            let publish = |frame| mailbox.lock().unwrap().publish(frame);
            match local {
                Some(local) => {
                    capture::stream(local.target, id, &cancelled, &local.counts, publish)
                }
                None => gst::stream(id, &cancelled, false, publish),
            }
        });
        cx.spawn_in(window, async move |owner, cx| {
            let result = worker.await;
            let _ = cx.update(|window, app| {
                let _ = owner.update(app, |view, cx| view.finish(id, result, window, cx));
            });
        })
        .detach();

        cx.spawn_in(window, async move |owner, cx| {
            loop {
                executor.timer(Duration::from_millis(16)).await;
                let active = cx.update(|window, app| {
                    owner
                        .update(app, |view, cx| view.update_frame(id, window, cx))
                        .unwrap_or(false)
                });
                if !active.unwrap_or(false) {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    fn clear_image(&mut self, window: &mut Window) {
        if let Some(image) = self.image.take() {
            let _ = window.drop_image(image);
        }
    }

    fn stop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.selection.take() {
            self.lifecycle.resolve_selection(id, Selection::Cancelled);
            self.failure = Some("已取消选源 · 未开始采集");
        }
        let cancellation = self.run.as_ref().and_then(|run| {
            self.lifecycle.stop(run.id).then(|| {
                self.mailbox.lock().unwrap().stop(run.id);
                run.cancelled.clone()
            })
        });
        self.clear_image(window);
        self.telemetry.clear();
        if let Some(cancelled) = cancellation {
            cancelled.store(true, Ordering::Release);
        }
        cx.notify();
    }

    fn finish(
        &mut self,
        id: u64,
        result: Result<u64, &'static str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let was_stopping = self.lifecycle.phase() == Phase::Stopping;
        if !self.lifecycle.finish(id) {
            return;
        }
        if !was_stopping {
            self.failure = result.err();
        }
        self.mailbox.lock().unwrap().stop(id);
        if self.failure.is_some()
            && let Some(local) = self.run.as_ref().and_then(|run| run.local.as_ref())
        {
            self.telemetry = format!("{} · 提交 UI {} 帧", Self::capture_counts(local), self.sent);
        }
        self.run = None;
        self.clear_image(window);
        if self.failure.is_none() {
            self.telemetry.clear();
        }
        cx.notify();
        if self.closing {
            window.remove_window();
        }
    }

    fn update_frame(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(run) = &self.run else { return false };
        if !self.lifecycle.accepts_frames(id) {
            return false;
        }
        let started_at = run.started_at;
        if let Some(local) = &run.local
            && !local.target.alive.load(Ordering::Acquire)
        {
            self.failure = Some(capture::CLOSED);
            self.stop(window, cx);
            return false;
        }
        let pending = self.mailbox.lock().unwrap().take(id);
        let Some((
            Frame {
                sequence,
                sampled_at,
                image,
                ..
            },
            replaced,
        )) = pending
        else {
            if run.local.is_some()
                && self.lifecycle.phase() == Phase::WaitingForFrame
                && started_at.elapsed() >= FIRST_FRAME_TIMEOUT
            {
                self.failure = Some("等待本机采集首帧超时，请检查测试窗后重新选择");
                self.stop(window, cx);
                return false;
            }
            return true;
        };
        let capture_counts = run.local.as_ref().map(Self::capture_counts);
        let (width, height, pixels) = image.into_parts();
        let Some(buffer) = image::RgbaImage::from_raw(width, height, pixels) else {
            return true;
        };
        let image = Arc::new(RenderImage::new([image::Frame::new(buffer)]));
        self.clear_image(window);
        self.image = Some(image);
        self.lifecycle.submitted_frame(id);
        self.sent += 1;
        let first_ms = self
            .first_submission_ms
            .get_or_insert_with(|| started_at.elapsed().as_millis());
        let counts = capture_counts.unwrap_or_else(|| format!("采样 {sequence} 帧"));
        self.telemetry = format!(
            "首帧提交 {first_ms} ms · {counts} · 提交 UI {} 帧 · 替换待显帧 {replaced} · 当前采样至提交 {} ms",
            self.sent,
            sampled_at.elapsed().as_millis()
        );
        cx.notify();
        true
    }

    fn capture_counts(local: &LocalRun) -> String {
        format!(
            "采集 {} 帧 · 归一化成功 {} / 失败 {}",
            local.counts.sampled.load(Ordering::Relaxed),
            local.counts.normalized.load(Ordering::Relaxed),
            local.counts.failed.load(Ordering::Relaxed),
        )
    }
}

impl Render for MediaLab {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let phase = self.lifecycle.phase();
        let start = phase == Phase::Idle && !self.closing;
        let stop = matches!(
            phase,
            Phase::Selecting | Phase::WaitingForFrame | Phase::Previewing
        );
        let local = self.run.as_ref().and_then(|run| run.local.as_ref());
        let status = if phase == Phase::Stopping {
            "正在回收管线资源…"
        } else if let Some(error) = self.failure {
            error
        } else if phase == Phase::Selecting {
            "请选择一个专用测试窗。确认前不会采集。"
        } else if phase == Phase::Previewing {
            if local.is_some() {
                "正在呈现所选测试窗 · 仅本机预览"
            } else {
                "正在呈现本机合成画面"
            }
        } else if stop {
            if local.is_some() {
                "正在等待测试窗首帧…"
            } else {
                "正在等待合成测试帧…"
            }
        } else {
            "未运行 · 无画面"
        };
        let control = |label: SharedString, enabled| {
            div()
                .id(label.clone())
                .px_3()
                .py_1()
                .rounded_md()
                .bg(rgb(if enabled { 0x21556b } else { 0x29313d }))
                .when(enabled, |button| button.cursor_pointer())
                .child(label)
        };
        let start_control = control("开始试验".into(), start).when(start, |button| {
            button.on_click(cx.listener(|view, _, window, cx| view.start(window, cx)))
        });
        let stop_label = if self.selection.is_some() {
            "取消选源"
        } else {
            "停止试验"
        };
        let stop_control = control(stop_label.into(), stop).when(stop, |button| {
            button.on_click(cx.listener(|view, _, window, cx| view.stop(window, cx)))
        });
        let sources: Vec<_> = self
            .sources
            .iter()
            .filter_map(|handle| handle.read(cx).ok().map(|source| (*handle, source.alias)))
            .collect();
        let can_open_source = !self.closing && !self.opening_source && sources.len() < 2;
        let make_source =
            control("生成专用测试窗".into(), can_open_source).when(can_open_source, |button| {
                button.on_click(cx.listener(|view, _, window, cx| view.make_source(window, cx)))
            });
        let select_source = control("选择并采集本机测试源".into(), start).when(start, |button| {
            button.on_click(cx.listener(|view, _, window, cx| view.select(window, cx)))
        });
        let choices = self.selection.map(|id| {
            let empty = sources.is_empty();
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .when(empty, |row| row.child("无可选测试窗，请先生成专用测试窗。"))
                .children(sources.into_iter().map(|(handle, alias)| {
                    control(format!("确认采集测试窗 {alias}").into(), true).on_click(
                        cx.listener(move |view, _, window, cx| {
                            view.confirm(id, handle, window, cx)
                        }),
                    )
                }))
        });
        let subtitle = local.map_or_else(
            || "合成模式 1280 × 720 / 30 fps · 不连接设备".to_owned(),
            |local| format!("仅本机预览 · 测试窗 {} · 不连接设备", local.alias),
        );
        div()
            .size_full()
            .bg(rgb(0x121b28))
            .text_color(rgb(0xe4edf9))
            .p_4()
            .flex()
            .flex_col()
            .gap_3()
            .child(div().text_xl().child(TITLE))
            .child(subtitle)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(start_control)
                    .child(make_source)
                    .child(select_source)
                    .child(stop_control),
            )
            .children(choices)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .bg(rgb(0x070b12))
                    .flex()
                    .items_center()
                    .justify_center()
                    .when_some(self.image.clone(), |area, image| {
                        area.child(img(image).size_full().object_fit(ObjectFit::Contain))
                    })
                    .when(self.image.is_none(), |area| area.child("暂无画面")),
            )
            .child(status)
            .child(div().text_sm().child(self.telemetry.clone()))
    }
}
