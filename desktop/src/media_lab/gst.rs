use std::{
    ffi::{CStr, c_char, c_int, c_uint, c_void},
    ptr,
    sync::{
        OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use libloading::Library;

use crate::frames::{
    Frame, PackedBgra, SYNTHETIC_HEIGHT as HEIGHT, SYNTHETIC_WIDTH as WIDTH, pack_bgra,
};

type Handle = *mut c_void;
type LabResult<T> = Result<T, &'static str>;

const STATE_NULL: c_int = 1;
const STATE_PLAYING: c_int = 4;
const MESSAGE_ERROR: c_uint = 1 << 1;
const MAP_READ: c_int = 1;
const PARSE_FATAL_ERRORS: c_uint = 1;
const PULL_NS: u64 = 50_000_000;

#[repr(C)]
struct MapInfo {
    memory: Handle,
    flags: c_int,
    data: *mut u8,
    size: usize,
    maxsize: usize,
    user_data: [Handle; 4],
    reserved: [Handle; 4],
}

macro_rules! gst_api {
    ([$core:ident, $app:ident, $video:ident]; $($library:ident: $symbol:ident($($arg:ty),*) $(-> $result:ty)?;)*) => {
        struct Api {
            $($symbol: unsafe extern "C" fn($($arg),*) $(-> $result)?,)*
            _libraries: [Library; 3],
        }

        impl Api {
            fn load() -> LabResult<Self> {
                let [$core, $app, $video] = libraries()?;
                Ok(Self {
                    $($symbol: *unsafe { $library.get(concat!(stringify!($symbol), "\0").as_bytes()) }
                        .map_err(|_| "GStreamer 运行库缺少所需 API，请检查版本和架构。")?,)*
                    _libraries: [$core, $app, $video],
                })
            }
        }
    };
}

gst_api! {
    [core, app, video];
    core: gst_version(*mut c_uint, *mut c_uint, *mut c_uint, *mut c_uint);
    core: gst_init_check(Handle, Handle, Handle) -> c_int;
    core: gst_element_factory_find(*const c_char) -> Handle;
    core: gst_parse_launch_full(*const c_char, Handle, c_uint, Handle) -> Handle;
    core: gst_bin_get_by_name(Handle, *const c_char) -> Handle;
    core: gst_element_get_bus(Handle) -> Handle;
    core: gst_element_set_state(Handle, c_int) -> c_int;
    core: gst_bus_timed_pop_filtered(Handle, u64, c_uint) -> Handle;
    core: gst_object_unref(Handle);
    core: gst_mini_object_unref(Handle);
    core: gst_sample_get_caps(Handle) -> Handle;
    core: gst_sample_get_buffer(Handle) -> Handle;
    core: gst_caps_get_size(Handle) -> c_uint;
    core: gst_caps_get_structure(Handle, c_uint) -> Handle;
    core: gst_structure_get_string(Handle, *const c_char) -> *const c_char;
    core: gst_structure_get_int(Handle, *const c_char, *mut c_int) -> c_int;
    core: gst_structure_get_fraction(Handle, *const c_char, *mut c_int, *mut c_int) -> c_int;
    core: gst_buffer_map(Handle, *mut MapInfo, c_int) -> c_int;
    core: gst_buffer_unmap(Handle, *mut MapInfo);
    app: gst_app_sink_try_pull_sample(Handle, u64) -> Handle;
    app: gst_app_sink_is_eos(Handle) -> c_int;
    video: gst_buffer_get_video_meta(Handle) -> Handle;
    video: gst_video_meta_map(Handle, c_uint, *mut MapInfo, *mut Handle, *mut c_int, c_int) -> c_int;
    video: gst_video_meta_unmap(Handle, c_uint, *mut MapInfo) -> c_int;
}

#[cfg(target_os = "linux")]
fn libraries() -> LabResult<[Library; 3]> {
    let open = |name: &str| {
        unsafe { Library::new(name) }
            .map_err(|_| "未能加载 GStreamer 运行库；请安装核心、App 和 Video 运行库。")
    };
    Ok([
        open("libgstreamer-1.0.so.0")?,
        open("libgstapp-1.0.so.0")?,
        open("libgstvideo-1.0.so.0")?,
    ])
}

#[cfg(target_os = "windows")]
fn libraries() -> LabResult<[Library; 3]> {
    use libloading::os::windows::{
        LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32, Library as WindowsLibrary,
    };
    use std::path::PathBuf;

    let directory = std::env::var_os("LINKD_GSTREAMER_BIN")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .ok_or("请将 LINKD_GSTREAMER_BIN 设为 GStreamer MSVC 运行时 bin 的绝对路径。")?;
    let open = |stem: &str| {
        [format!("{stem}-1.0-0.dll"), format!("lib{stem}-1.0-0.dll")]
            .into_iter()
            .find_map(|name| unsafe {
                WindowsLibrary::load_with_flags(
                    directory.join(name),
                    LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
                )
                .ok()
                .map(Library::from)
            })
            .ok_or("未能加载 GStreamer MSVC 运行库；请检查安装目录、DLL 依赖和架构。")
    };
    Ok([open("gstreamer")?, open("gstapp")?, open("gstvideo")?])
}

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
fn libraries() -> LabResult<[Library; 3]> {
    Err("媒体试验只配置了 Linux 和 Windows 运行库。")
}

fn runtime() -> LabResult<&'static Api> {
    static RUNTIME: OnceLock<LabResult<Api>> = OnceLock::new();
    RUNTIME
        .get_or_init(|| {
            let api = Api::load()?;
            let (major, minor, _, _) = api.version();
            if major != 1 || minor < 16 {
                return Err("媒体试验要求 GStreamer 1.16 或同主版本的较新运行时。");
            }
            Ok(api)
        })
        .as_ref()
        .map_err(|error| *error)
}

struct Object<'api> {
    api: &'api Api,
    handle: Handle,
    stop_on_drop: bool,
}

impl Object<'_> {
    fn stop(&mut self) -> LabResult<()> {
        if unsafe { (self.api.gst_element_set_state)(self.handle, STATE_NULL) } == 0 {
            return Err("GStreamer 未能确认管线已停止。");
        }
        self.stop_on_drop = false;
        Ok(())
    }
}

impl Drop for Object<'_> {
    fn drop(&mut self) {
        unsafe {
            if self.stop_on_drop {
                (self.api.gst_element_set_state)(self.handle, STATE_NULL);
            }
            (self.api.gst_object_unref)(self.handle);
        }
    }
}

impl Api {
    fn version(&self) -> (c_uint, c_uint, c_uint, c_uint) {
        let (mut major, mut minor, mut patch, mut nano) = (0, 0, 0, 0);
        unsafe { (self.gst_version)(&mut major, &mut minor, &mut patch, &mut nano) };
        (major, minor, patch, nano)
    }

    fn object(
        &self,
        handle: Handle,
        stop_on_drop: bool,
        failure: &'static str,
    ) -> LabResult<Object<'_>> {
        if handle.is_null() {
            return Err(failure);
        }
        Ok(Object {
            api: self,
            handle,
            stop_on_drop,
        })
    }

    fn check_bus(&self, bus: &Object<'_>) -> LabResult<()> {
        let message = unsafe { (self.gst_bus_timed_pop_filtered)(bus.handle, 0, MESSAGE_ERROR) };
        if message.is_null() {
            Ok(())
        } else {
            unsafe { (self.gst_mini_object_unref)(message) };
            Err("GStreamer 报告了管线运行错误。")
        }
    }

    fn pixels(&self, sample: Handle) -> Option<PackedBgra> {
        unsafe {
            let caps = (self.gst_sample_get_caps)(sample);
            let buffer = (self.gst_sample_get_buffer)(sample);
            if caps.is_null() || buffer.is_null() || (self.gst_caps_get_size)(caps) != 1 {
                return None;
            }
            let layout = (self.gst_caps_get_structure)(caps, 0);
            if layout.is_null() {
                return None;
            }
            let format = (self.gst_structure_get_string)(layout, c"format".as_ptr());
            let (mut width, mut height, mut rate, mut denominator) = (0, 0, 0, 0);
            if format.is_null()
                || CStr::from_ptr(format) != c"BGRA"
                || (self.gst_structure_get_int)(layout, c"width".as_ptr(), &mut width) == 0
                || (self.gst_structure_get_int)(layout, c"height".as_ptr(), &mut height) == 0
                || (self.gst_structure_get_fraction)(
                    layout,
                    c"framerate".as_ptr(),
                    &mut rate,
                    &mut denominator,
                ) == 0
                || (width, height, rate, denominator) != (WIDTH as c_int, HEIGHT as c_int, 30, 1)
            {
                return None;
            }

            let mut map: MapInfo = std::mem::zeroed();
            let meta = (self.gst_buffer_get_video_meta)(buffer);
            let mut stride = width * 4;
            let bytes = if meta.is_null() {
                if (self.gst_buffer_map)(buffer, &mut map, MAP_READ) == 0 {
                    return None;
                }
                map.data
            } else {
                let mut plane = ptr::null_mut();
                if (self.gst_video_meta_map)(meta, 0, &mut map, &mut plane, &mut stride, MAP_READ)
                    == 0
                {
                    return None;
                }
                plane.cast()
            };

            let packed = if !map.data.is_null()
                && !bytes.is_null()
                && map.size <= isize::MAX as usize
                && (!meta.is_null() || map.size == (stride * height) as usize)
            {
                bytes
                    .addr()
                    .checked_sub(map.data.addr())
                    .filter(|offset| *offset < map.size)
                    .and_then(|offset| {
                        let region =
                            std::slice::from_raw_parts(map.data.add(offset), map.size - offset);
                        pack_bgra(
                            CStr::from_ptr(format),
                            width as u32,
                            height as u32,
                            stride,
                            region,
                        )
                        .ok()
                    })
            } else {
                None
            };
            if meta.is_null() {
                (self.gst_buffer_unmap)(buffer, &mut map);
            } else {
                (self.gst_video_meta_unmap)(meta, 0, &mut map);
            }
            packed
        }
    }
}

pub fn stream(
    run: u64,
    cancelled: &AtomicBool,
    probe: bool,
    publish: impl FnMut(Frame),
) -> LabResult<u64> {
    let api = runtime()?;
    if unsafe { (api.gst_init_check)(ptr::null_mut(), ptr::null_mut(), ptr::null_mut()) } == 0 {
        return Err("GStreamer 初始化失败，请检查运行时配置和插件扫描器。");
    }
    for (name, error) in [
        (c"videotestsrc", "缺少 GStreamer videotestsrc 插件。"),
        (c"capsfilter", "缺少 GStreamer capsfilter 插件。"),
        (c"appsink", "缺少 GStreamer appsink 插件。"),
    ] {
        api.object(
            unsafe { (api.gst_element_factory_find)(name.as_ptr()) },
            false,
            error,
        )?;
    }
    let description = if probe {
        c"videotestsrc is-live=true pattern=ball num-buffers=3 ! video/x-raw,format=BGRA,width=1280,height=720,framerate=30/1 ! appsink name=frames max-buffers=1 sync=false"
    } else {
        c"videotestsrc is-live=true pattern=ball ! video/x-raw,format=BGRA,width=1280,height=720,framerate=30/1 ! appsink name=frames max-buffers=1 drop=true sync=false"
    };
    let mut pipeline = api.object(
        unsafe {
            (api.gst_parse_launch_full)(
                description.as_ptr(),
                ptr::null_mut(),
                PARSE_FATAL_ERRORS,
                ptr::null_mut(),
            )
        },
        true,
        "无法构建本地 GStreamer 管线。",
    )?;
    let sink = api.object(
        unsafe { (api.gst_bin_get_by_name)(pipeline.handle, c"frames".as_ptr()) },
        false,
        "找不到 GStreamer 接收端。",
    )?;
    let bus = api.object(
        unsafe { (api.gst_element_get_bus)(pipeline.handle) },
        false,
        "找不到 GStreamer 消息总线。",
    )?;
    if cancelled.load(Ordering::Relaxed) {
        return Ok(0);
    }
    if unsafe { (api.gst_element_set_state)(pipeline.handle, STATE_PLAYING) } == 0 {
        return Err("无法启动本地 GStreamer 管线。");
    }
    let result = receive(&sink, &bus, run, cancelled, probe, publish);
    pipeline.stop()?;
    result
}

fn receive(
    sink: &Object<'_>,
    bus: &Object<'_>,
    run: u64,
    cancelled: &AtomicBool,
    probe: bool,
    mut publish: impl FnMut(Frame),
) -> LabResult<u64> {
    let api = sink.api;
    let mut sequence = 0;
    let mut last_sample = Instant::now();
    while !cancelled.load(Ordering::Relaxed) {
        api.check_bus(bus)?;
        let sample = unsafe { (api.gst_app_sink_try_pull_sample)(sink.handle, PULL_NS) };
        if sample.is_null() {
            api.check_bus(bus)?;
            if unsafe { (api.gst_app_sink_is_eos)(sink.handle) } != 0 {
                return if probe {
                    Ok(sequence)
                } else {
                    Err("本地媒体管线意外结束。")
                };
            }
            if last_sample.elapsed() >= Duration::from_secs(3) {
                return Err("本地媒体管线等待合成帧超时。");
            }
            continue;
        }
        last_sample = Instant::now();
        let pixels = api.pixels(sample);
        unsafe { (api.gst_mini_object_unref)(sample) };
        let pixels = pixels.ok_or("收到不符合 BGRA 720p30 契约的测试帧。")?;
        sequence += 1;
        publish(Frame {
            run,
            sequence,
            sampled_at: last_sample,
            image: pixels,
        });
    }
    Ok(sequence)
}

pub fn probe() -> LabResult<()> {
    let api = runtime()?;
    let mut first = None;
    let mut changed = false;
    let count = stream(1, &AtomicBool::new(false), true, |frame| {
        if let Some(previous) = &first {
            changed |= previous != &frame.image;
        } else {
            first = Some(frame.image);
        }
    })?;
    if count != 3 || !changed {
        return Err("探测未收到三帧动态测试画面。");
    }
    let (major, minor, patch, _) = api.version();
    println!("GStreamer {major}.{minor}.{patch}: {count} 帧动态 BGRA 720p30，管线已停止。");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires GStreamer runtime and plugins"]
    fn restarts_ten_times_after_cancelling_a_live_pipeline() {
        for run in 1..=10 {
            let cancelled = AtomicBool::new(false);
            let count = stream(run, &cancelled, false, |frame| {
                assert_eq!((frame.run, frame.sequence), (run, 1));
                cancelled.store(true, Ordering::Relaxed);
            })
            .unwrap();
            assert_eq!(count, 1);
        }
    }
}
