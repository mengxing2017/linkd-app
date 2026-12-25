use std::{
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use x11rb::{
    connection::{Connection, RequestConnection},
    errors::ReplyError,
    protocol::{
        ErrorKind,
        composite::{self, ConnectionExt as _},
        xproto::{ConnectionExt as _, ImageFormat, ImageOrder, MapState, VisualClass},
    },
    rust_connection::RustConnection,
};

use super::{CLOSED, Counts, Target};
use crate::frames::{Frame, MAX_HEIGHT, MAX_PACKED_BYTES, MAX_WIDTH, PackedBgra, pack_bgra};

const CONNECTION: &str = "无法连接当前 X11 显示服务，请检查桌面会话及授权";
const PERMISSION: &str = "X11 拒绝读取测试窗，请检查会话权限或合成器策略";
const COMPOSITE: &str = "当前 X11 缺少 XComposite 0.2 或更高版本；不采整屏";
const FORMAT: &str = "测试窗的 X11 像素格式不受支持";
const SIZE: &str = "测试窗尺寸超出预览上限，请缩小窗口后重新选择";
const NORMALIZATION: &str = "X11 像素归一化失败";
const INTERVAL: Duration = Duration::from_millis(67);

pub(super) fn window_id(window: &gpui::Window) -> Option<u32> {
    let raw = HasWindowHandle::window_handle(window).ok()?.as_raw();
    match raw {
        RawWindowHandle::Xcb(handle) => Some(handle.window.get()),
        RawWindowHandle::Xlib(handle) => u32::try_from(handle.window).ok(),
        _ => None,
    }
}

fn reply_error(error: ReplyError) -> &'static str {
    match error {
        ReplyError::X11Error(error) => match error.error_kind {
            ErrorKind::Access => PERMISSION,
            ErrorKind::Window | ErrorKind::Drawable | ErrorKind::Pixmap | ErrorKind::Match => {
                CLOSED
            }
            _ => CONNECTION,
        },
        _ => CONNECTION,
    }
}

struct Capture {
    conn: RustConnection,
    window: u32,
    visual: u32,
    depth: u8,
}

impl Capture {
    fn open(window: u32) -> Result<Self, &'static str> {
        let (conn, _) = x11rb::connect(None).map_err(|_| CONNECTION)?;
        let setup = conn.setup();
        if window == 0 || setup.roots.iter().any(|screen| screen.root == window) {
            return Err(CLOSED);
        }
        if conn
            .extension_information(composite::X11_EXTENSION_NAME)
            .map_err(|_| CONNECTION)?
            .is_none()
        {
            return Err(COMPOSITE);
        }
        let version = conn
            .composite_query_version(0, 4)
            .map_err(|_| CONNECTION)?
            .reply()
            .map_err(reply_error)?;
        if (version.major_version, version.minor_version) < (0, 2) {
            return Err(COMPOSITE);
        }
        let attrs = conn
            .get_window_attributes(window)
            .map_err(|_| CONNECTION)?
            .reply()
            .map_err(reply_error)?;
        let (depth, visual) = setup
            .roots
            .iter()
            .flat_map(|screen| &screen.allowed_depths)
            .find_map(|depth| {
                depth
                    .visuals
                    .iter()
                    .find(|visual| visual.visual_id == attrs.visual)
                    .map(|visual| (depth.depth, visual))
            })
            .ok_or(FORMAT)?;
        if setup.image_byte_order != ImageOrder::LSB_FIRST
            || visual.class != VisualClass::TRUE_COLOR
            || !setup.pixmap_formats.iter().any(|format| {
                format.depth == depth && format.bits_per_pixel == 32 && format.scanline_pad == 32
            })
            || (visual.red_mask, visual.green_mask, visual.blue_mask) != (0xff0000, 0x00ff00, 0xff)
        {
            return Err(FORMAT);
        }
        conn.composite_redirect_window(window, composite::Redirect::AUTOMATIC)
            .map_err(|_| CONNECTION)?
            .check()
            .map_err(reply_error)?;
        Ok(Self {
            conn,
            window,
            visual: attrs.visual,
            depth,
        })
    }

    fn sample(&self, counts: &Counts) -> Result<PackedBgra, &'static str> {
        let attrs = self
            .conn
            .get_window_attributes(self.window)
            .map_err(|_| CONNECTION)?
            .reply()
            .map_err(reply_error)?;
        if attrs.map_state != MapState::VIEWABLE || attrs.visual != self.visual {
            return Err(CLOSED);
        }
        let pixmap = self.conn.generate_id().map_err(|_| CONNECTION)?;
        self.conn
            .composite_name_window_pixmap(self.window, pixmap)
            .map_err(|_| CONNECTION)?
            .check()
            .map_err(reply_error)?;
        let result = self.read_pixmap(pixmap, counts);
        if let Ok(free) = self.conn.free_pixmap(pixmap) {
            free.ignore_error();
        }
        result
    }

    fn read_pixmap(&self, pixmap: u32, counts: &Counts) -> Result<PackedBgra, &'static str> {
        let geometry = self
            .conn
            .get_geometry(pixmap)
            .map_err(|_| CONNECTION)?
            .reply()
            .map_err(reply_error)?;
        let (width, height) = (u32::from(geometry.width), u32::from(geometry.height));
        if width == 0
            || height == 0
            || width > MAX_WIDTH
            || height > MAX_HEIGHT
            || width as usize * height as usize * 4 > MAX_PACKED_BYTES
        {
            return Err(SIZE);
        }
        let reply = self
            .conn
            .get_image(
                ImageFormat::Z_PIXMAP,
                pixmap,
                0,
                0,
                geometry.width,
                geometry.height,
                u32::MAX,
            )
            .map_err(|_| CONNECTION)?
            .reply()
            .map_err(reply_error)?;
        counts.sampled.fetch_add(1, Ordering::Relaxed);
        let packed = (reply.depth == self.depth)
            .then(|| pack_opaque(width, height, reply.data))
            .and_then(Result::ok);
        match packed {
            Some(image) => {
                counts.normalized.fetch_add(1, Ordering::Relaxed);
                Ok(image)
            }
            None => {
                counts.failed.fetch_add(1, Ordering::Relaxed);
                Err(NORMALIZATION)
            }
        }
    }
}

fn pack_opaque(width: u32, height: u32, mut bytes: Vec<u8>) -> Result<PackedBgra, &'static str> {
    for pixel in bytes.chunks_exact_mut(4) {
        pixel[3] = 255;
    }
    pack_bgra(c"BGRA", width, height, (width * 4) as i32, &bytes).map_err(|_| NORMALIZATION)
}

pub(super) fn stream(
    target: Target,
    run: u64,
    cancelled: &AtomicBool,
    counts: &Counts,
    mut publish: impl FnMut(Frame),
) -> Result<u64, &'static str> {
    if cancelled.load(Ordering::Acquire) {
        return Ok(0);
    }
    if !target.alive.load(Ordering::Acquire) {
        return Err(CLOSED);
    }
    let capture = Capture::open(target.xid)?;
    let mut sequence = 0;
    while !cancelled.load(Ordering::Acquire) {
        if !target.alive.load(Ordering::Acquire) {
            return Err(CLOSED);
        }
        let sampled_at = Instant::now();
        let image = capture.sample(counts)?;
        if !target.alive.load(Ordering::Acquire) {
            return Err(CLOSED);
        }
        if cancelled.load(Ordering::Acquire) {
            break;
        }
        sequence += 1;
        publish(Frame {
            run,
            sequence,
            sampled_at,
            image,
        });
        thread::sleep(INTERVAL.saturating_sub(sampled_at.elapsed()));
    }
    Ok(sequence)
}

#[cfg(test)]
mod tests {
    use super::*;
    use x11rb::protocol::xproto::{ConfigureWindowAux, CreateWindowAux, StackMode, WindowClass};

    #[test]
    fn x11_padding_byte_does_not_make_preview_transparent() {
        let image = pack_opaque(2, 1, vec![1, 2, 3, 0, 4, 5, 6, 127]).unwrap();
        assert_eq!(image.into_parts(), (2, 1, vec![1, 2, 3, 255, 4, 5, 6, 255]));
        assert!(pack_opaque(2, 1, vec![0; 7]).is_err());
    }

    #[test]
    #[ignore = "requires a dedicated X11 test display with Composite"]
    fn composite_reads_selected_window_under_cover_and_after_resize() {
        let (conn, screen) = x11rb::connect(None).expect("X11 test display");
        let root = conn.setup().roots[screen].root;
        let open = |color| {
            let window = conn.generate_id().unwrap();
            conn.create_window(
                x11rb::COPY_DEPTH_FROM_PARENT,
                window,
                root,
                0,
                0,
                64,
                64,
                0,
                WindowClass::INPUT_OUTPUT,
                x11rb::COPY_FROM_PARENT,
                &CreateWindowAux::new()
                    .override_redirect(1)
                    .background_pixel(color),
            )
            .unwrap()
            .check()
            .unwrap();
            conn.map_window(window).unwrap().check().unwrap();
            window
        };
        assert!(matches!(Capture::open(root), Err(CLOSED)));
        let source = open(0xff0000);
        let capture = Capture::open(source).unwrap();
        let cover = open(0x0000ff);
        conn.configure_window(
            cover,
            &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE),
        )
        .unwrap()
        .check()
        .unwrap();
        let counts = Counts::default();
        let check = |width| {
            conn.clear_area(false, source, 0, 0, 0, 0)
                .unwrap()
                .check()
                .unwrap();
            let (actual_width, height, pixels) = capture.sample(&counts).unwrap().into_parts();
            assert_eq!((actual_width, height), (width, 64));
            assert!(
                pixels
                    .chunks_exact(4)
                    .all(|pixel| pixel == [0, 0, 255, 255])
            );
        };
        check(64);
        conn.configure_window(source, &ConfigureWindowAux::new().width(80))
            .unwrap()
            .check()
            .unwrap();
        check(80);
        conn.destroy_window(source).unwrap().check().unwrap();
        assert!(matches!(capture.sample(&counts), Err(CLOSED)));
        assert_eq!(counts.sampled.load(Ordering::Relaxed), 2);
        assert_eq!(counts.normalized.load(Ordering::Relaxed), 2);
    }
}
