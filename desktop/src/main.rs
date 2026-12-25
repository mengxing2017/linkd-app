#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]

mod settings;
mod simulation;
mod workspace;

use gpui::{
    App, Bounds, QuitMode, TitlebarOptions, WindowBounds, WindowOptions, prelude::*, px, size,
};
use workspace::WorkspaceView;

const PRODUCT_NAME: &str = "屏联（LinkDisplay）";

fn main() {
    gpui_platform::application()
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(|cx: &mut App| {
            let bounds = Bounds::centered(None, size(px(880.0), px(720.0)), cx);
            let open_window = cx.open_window(
                WindowOptions {
                    titlebar: Some(TitlebarOptions {
                        title: Some(PRODUCT_NAME.into()),
                        ..Default::default()
                    }),
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    ..Default::default()
                },
                |window, cx| cx.new(|cx| WorkspaceView::new(window, cx)),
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
