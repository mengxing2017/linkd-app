use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use gpui::{App, Context, IntoElement, Render, Window, div, prelude::*, rgb};

use crate::capture::Target;

pub struct TestSource {
    pub alias: u64,
    pub target: Option<Target>,
    alive: Arc<AtomicBool>,
    opened: Instant,
}

impl TestSource {
    pub fn new(
        alias: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
        on_close: impl FnOnce(&mut App) + 'static,
    ) -> Self {
        let alive = Arc::new(AtomicBool::new(true));
        let target = Target::from_test_window(window, alive.clone());
        cx.on_release(|_, app| on_close(app)).detach();
        let executor = cx.background_executor().clone();
        cx.spawn_in(window, async move |owner, cx| {
            loop {
                executor.timer(Duration::from_millis(67)).await;
                if !cx
                    .update(|_, app| owner.update(app, |_, cx| cx.notify()).is_ok())
                    .unwrap_or(false)
                {
                    break;
                }
            }
        })
        .detach();
        Self {
            alias,
            target,
            alive,
            opened: Instant::now(),
        }
    }
}

impl Drop for TestSource {
    fn drop(&mut self) {
        self.alive.store(false, Ordering::Release);
    }
}

impl Render for TestSource {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let elapsed = self.opened.elapsed().as_millis();
        let marker = elapsed / 100;
        let segment = (elapsed / 60) % 32;
        let position = segment.min(32 - segment) as f32 / 16.0;
        let color = if self.alias.is_multiple_of(2) {
            0x813e21
        } else {
            0x164b76
        };
        div()
            .size_full()
            .bg(rgb(color))
            .text_color(rgb(0xffffff))
            .p_5()
            .flex()
            .flex_col()
            .gap_4()
            .child(div().text_xl().child(format!("测试窗 {}", self.alias)))
            .child(format!("标记 {marker:06}"))
            .child(
                div()
                    .flex()
                    .items_center()
                    .child(div().w(gpui::relative(position * 0.85)))
                    .child(div().size_6().rounded_full().bg(rgb(0xffffff))),
            )
    }
}
