use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use gpui::{
    Context, IntoElement, ObjectFit, Render, RenderImage, StyledImage, Window, div, img,
    prelude::*, rgb,
};

use crate::{
    TITLE,
    frames::{Frame, LatestFrame},
    gst,
    lifecycle::{Lifecycle, Phase, Source},
};

struct Run {
    id: u64,
    started_at: Instant,
    cancelled: Arc<AtomicBool>,
}

#[derive(Default)]
pub struct MediaLab {
    lifecycle: Lifecycle,
    run: Option<Run>,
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
                    if view.run.is_none() {
                        view.clear_image(window);
                        return true;
                    }
                    view.closing = true;
                    view.stop(window, cx);
                    false
                })
                .unwrap_or(true)
        });
        Self::default()
    }

    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        let Some(id) = self.lifecycle.begin(Source::Synthetic) else {
            return;
        };
        let cancelled = Arc::new(AtomicBool::new(false));
        self.mailbox.lock().unwrap().start(id);
        self.run = Some(Run {
            id,
            started_at: Instant::now(),
            cancelled: cancelled.clone(),
        });
        self.sent = 0;
        self.first_submission_ms = None;
        self.telemetry.clear();
        self.failure = None;

        let mailbox = self.mailbox.clone();
        let executor = cx.background_executor().clone();
        let worker = executor.spawn(async move {
            gst::stream(id, &cancelled, false, |frame| {
                mailbox.lock().unwrap().publish(frame)
            })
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
        let cancellation = self.run.as_ref().and_then(|run| {
            self.lifecycle.stop(run.id).then(|| {
                self.mailbox.lock().unwrap().stop(run.id);
                run.cancelled.clone()
            })
        });
        self.clear_image(window);
        self.telemetry.clear();
        if let Some(cancelled) = cancellation {
            cancelled.store(true, Ordering::Relaxed);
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
        if !self.lifecycle.finish(id) {
            return;
        }
        self.failure = result.err();
        self.mailbox.lock().unwrap().stop(id);
        self.run = None;
        self.clear_image(window);
        self.telemetry.clear();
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
            return true;
        };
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
        self.telemetry = format!(
            "首帧提交 {first_ms} ms · 采样 {sequence} 帧 · 提交 UI {} 帧 · 替换待显帧 {replaced} · 当前采样至提交 {} ms",
            self.sent,
            sampled_at.elapsed().as_millis()
        );
        cx.notify();
        true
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
        let status = if let Some(error) = self.failure {
            error
        } else if phase == Phase::Previewing {
            "正在呈现本机合成画面"
        } else if stop {
            "正在等待合成测试帧…"
        } else if phase == Phase::Stopping {
            "正在回收管线资源…"
        } else {
            "未运行 · 无画面"
        };
        let control = |label, enabled| {
            div()
                .id(label)
                .px_3()
                .py_1()
                .rounded_md()
                .bg(rgb(if enabled { 0x21556b } else { 0x29313d }))
                .when(enabled, |button| button.cursor_pointer())
                .child(label)
        };
        let start_control = control(
            if self.failure.is_some() {
                "重试试验"
            } else {
                "开始试验"
            },
            start,
        )
        .when(start, |button| {
            button.on_click(cx.listener(|view, _, window, cx| view.start(window, cx)))
        });
        let stop_control = control("停止试验", stop).when(stop, |button| {
            button.on_click(cx.listener(|view, _, window, cx| view.stop(window, cx)))
        });
        div()
            .size_full()
            .bg(rgb(0x121b28))
            .text_color(rgb(0xe4edf9))
            .p_4()
            .flex()
            .flex_col()
            .gap_3()
            .child(div().text_xl().child(TITLE))
            .child("1280 × 720 / 30 fps · 不采集屏幕、不连接设备")
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(start_control)
                    .child(stop_control),
            )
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
