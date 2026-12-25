#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]

use gpui::{
    App, Bounds, Context, QuitMode, TitlebarOptions, Window, WindowBounds, WindowOptions, div,
    prelude::*, px, rgb, size,
};

const PRODUCT_NAME: &str = "屏联（LinkDisplay）";

struct WorkspaceView;

impl Render for WorkspaceView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_3()
            .bg(rgb(0x111827))
            .text_color(rgb(0xcbd5e1))
            .child(
                div()
                    .text_xl()
                    .text_color(rgb(0xf9fafb))
                    .child(PRODUCT_NAME),
            )
            .child("桌面客户端 · 工程预览")
            .child("设备连接与接收尚未启用")
    }
}

fn main() {
    gpui_platform::application()
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(|cx: &mut App| {
            let bounds = Bounds::centered(None, size(px(760.0), px(480.0)), cx);
            let open_window = cx.open_window(
                WindowOptions {
                    titlebar: Some(TitlebarOptions {
                        title: Some(PRODUCT_NAME.into()),
                        ..Default::default()
                    }),
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    ..Default::default()
                },
                |_, cx| cx.new(|_| WorkspaceView),
            );

            cx.spawn(async move |cx| {
                let result = open_window.await;
                cx.update(|cx| match result {
                    Ok(_) => cx.activate(true),
                    Err(error) => {
                        eprintln!("无法打开屏联窗口：{error:#}");
                        cx.quit();
                    }
                });
            })
            .detach();
        });
}
