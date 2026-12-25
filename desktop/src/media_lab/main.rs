mod capture;
mod frames;
mod gst;
mod lifecycle;
mod test_source;
mod view;

use std::process::ExitCode;

use gpui::{
    App, Bounds, QuitMode, TitlebarOptions, WindowBounds, WindowOptions, prelude::*, px, size,
};

const TITLE: &str = "LinkDisplay · 单机媒体试验";

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    match args.next() {
        Some(arg) if arg == "--probe" && args.next().is_none() => {
            return match gst::probe() {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    eprintln!("{error}");
                    ExitCode::FAILURE
                }
            };
        }
        Some(_) => {
            eprintln!("用法：linkdisplay-media-lab [--probe]");
            return ExitCode::from(2);
        }
        None => {}
    }

    gpui_platform::application()
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(|cx: &mut App| {
            let bounds = Bounds::centered(None, size(px(960.0), px(640.0)), cx);
            let opening = cx.open_window(
                WindowOptions {
                    titlebar: Some(TitlebarOptions {
                        title: Some(TITLE.into()),
                        ..Default::default()
                    }),
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    ..Default::default()
                },
                |window, cx| cx.new(|cx| view::MediaLab::new(window, cx)),
            );
            cx.spawn(async move |cx| {
                let result = opening.await;
                cx.update(|cx| match result {
                    Ok(_) => cx.activate(true),
                    Err(error) => {
                        eprintln!("无法打开媒体试验窗口：{error:#}");
                        cx.quit();
                    }
                });
            })
            .detach();
        });
    ExitCode::SUCCESS
}
