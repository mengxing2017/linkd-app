# 屏联（LinkDisplay）桌面客户端

`desktop/` 是 GPUI 界面与应用装配入口，Cargo package 为 `linkd-desktop`，可执行文件为 `linkdisplay`（Windows 为 `linkdisplay.exe`）。`session-core/` 是 `DEV-02` 的纯 Rust 会话核心，不依赖 GPUI 或平台库。

启动进入空闲的离线工作台。手输地址只用于进程内仿真，不查找设备、不监听局域网、不连接输入的地址，也不采集屏幕、注入输入、同步剪贴板或修改防火墙。界面中的镜像是合成测试帧。`adapters/sqlite/` 仅保存本地设置；GStreamer 只用于独立的 `DEV-04` 实验入口，默认 `linkdisplay` 不加载它。

最低支持基线：Linux 为 **Ubuntu 20.04 LTS**，Windows 为 **Windows 10**。两端仍需在最低版本的干净环境验收；具体架构、系统构建号和功能支持以实测矩阵为准。

## 从源码启动

- 工具链：使用全局安装的 `rustup` 提供的 `cargo`，自动选用 `rust-toolchain.toml` 固定的 Rust 1.100.1（含 `rustfmt`）。最低为 1.100，因为 `gpui` 0.3.0 使用该版本稳定的 `DropGuard`。`gpui` 与 `gpui_platform` 均固定为 `0.3.0`。首次构建需访问工具链源和 crates.io，或配置可用镜像。
- Linux：使用普通用户的图形桌面会话，通过发行版安装 C/C++ 编译工具、`pkg-config` 和 GPUI 原生依赖。窗口验收先测 X11，Wayland 单独记录。
- Windows：使用 Rust MSVC 工具链、Visual Studio C++ 生成工具和 Windows SDK，在普通用户桌面会话启动。

在本目录运行（Linux 和 Windows 均适用）：

```sh
rustup toolchain install 1.100.1 --profile minimal --component rustfmt
rustup run 1.100.1 cargo run -p linkd-desktop --bin linkdisplay
```

若缺少 `Cargo.lock`，运行 `cargo generate-lockfile` 并将锁文件纳入版本管理；已有锁文件时不要重复生成，构建与测试可追加 `--locked`。

## Ubuntu 20.04 兼容目标

首轮 Linux 验收使用 Ubuntu 20.04 LTS x86_64（系统 GCC 9、glibc 2.31），尚未实测通过。面向该系统的发布产物应在 Ubuntu 20.04 构建环境中编译，使用系统提供的编译器和原生库，不从 Nix shell 构建发布产物。只降 GCC 版本不能防止链接到新版 glibc 或其他系统库。

在 Ubuntu 20.04 构建机安装开发依赖，使用 `rust-toolchain.toml` 指定的 Rust 工具链。已有 `Cargo.lock` 时运行：

```sh
sudo apt-get install build-essential pkg-config libssl-dev \
  libfontconfig1-dev libfreetype6-dev libx11-dev libxcb1-dev libxcb-cursor-dev \
  libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libvulkan-dev
sh scripts/build-linux-release.sh
```

脚本只接受 Ubuntu 20.04 x86_64 / glibc 2.31 构建环境，检查 ELF 解释器、运行库搜索路径、`GLIBC_*` 版本和未解析的动态依赖。产物路径为 `target/ubuntu-20.04/x86_64-unknown-linux-gnu/release/linkdisplay`。单独检查现有产物可运行 `sh scripts/build-linux-release.sh --check target/release/linkdisplay`；该检查不验证目标机上安装了哪些库或驱动。

通过构建检查后，将同一产物拿到未安装 Rust 或 Nix 的干净 Ubuntu 20.04 X11 桌面，验证只安装声明的运行依赖便能开窗、关闭；记录 GPU/驱动。再在计划支持的较新发行版上验证同一产物，Wayland 独立记录，不继承 X11 结论。没有干净环境和图形实测，不声明兼容。

## 构建与验证

```sh
cargo test --locked -p linkd-settings-sqlite
cargo test --locked -p linkd-session-core
cargo fmt --all -- --check
cargo check --locked --workspace
cargo test --locked --workspace
cargo build --locked --release -p linkd-desktop --bin linkdisplay
```

### DEV-02 离线演示

1. 输入 `192.0.2.10`，选择正常场景，点击「开始仿真」。只接受单个 IPv4 或 IPv6 字面量，不接受主机名、端口或地址段。
2. 点击「推进模拟事件」进入配对，再点击「本端确认」。继续推进，依次模拟对端确认和业务通道就绪；只有此时才进入已连接状态，所有能力仍为关闭。
3. 点击「请求镜像授权」，再推进两次，分别模拟批准和镜像替身就绪。收到合成测试帧后可打开独立镜像接收窗；关闭接收窗会清空画面并停止观看，但保留会话。
4. 重新授权后可重放旧帧，验证旧帧不会覆盖当前画面。断开后可重新提交地址；可用失败场景和重放控件验证拒绝、超时以及旧尝试事件不会恢复会话。

### DEV-03 本地设置

- Linux：`$XDG_DATA_HOME/LinkDisplay/settings.sqlite3`，未设置数据目录时默认 `~/.local/share/LinkDisplay/settings.sqlite3`。Windows：`%LOCALAPPDATA%\LinkDisplay\settings.sqlite3`。
- SQLite 随客户端构建，无需单独安装 SQLite 服务或系统开发包。首启接收意图默认关闭，配对区的模拟对端默认在右侧。接收意图仅是一项偏好，不会启动监听。
- 复演：滚动至「本地设置」，选择「对端在左」与「意图开启」，分别等待「已保存本次修改」。运行一次离线配对和镜像后退出并重启，确认偏好仍在、工作台处于空闲且无画面；下一次配对时模拟对端显示在左侧。
- 遇到锁占用时先关闭其他使用该数据库的进程后重试。若数据库损坏、不可写或版本过高，设置区会提示，不会自动删除或重建。请保留原库，检查目录权限、可用空间，或改用兼容版本后重启；不要对真实用户数据库做故障注入。
- 如果关闭接收意图时写入失败，本次仍不监听，但不能保证重启后意图仍显示关闭。请解决存储错误后再次选择「意图关闭」，确认已保存。

### DEV-04 单机合成媒体试验

实验要求 GStreamer 1.16 或同主版本的较新运行时，以及提供 `videotestsrc`、`capsfilter` 和 `appsink` 的插件。运行库由实验按需加载，不需要 GStreamer 开发头文件或 `pkg-config` 条目；缺运行库或插件时只影响实验，不影响正常客户端。安装或更换运行时及插件后，请重新启动实验进程。1.16 是代码的 API 下限，不是已经实测通过的平台声明。

- Ubuntu：使用本机发行版的 GStreamer 核心运行库、Plugins Base 运行库和插件（对应 `libgstreamer1.0-0`、`libgstreamer-plugins-base1.0-0`、`gstreamer1.0-plugins-base`）；图形实测使用可访问的 X11 桌面。
- Windows：使用与实验同架构的 GStreamer MSVC 运行时，把 `LINKD_GSTREAMER_BIN` 设为其 `bin` 目录的绝对路径。使用可信的安装目录，保留同一套运行时的 DLL、插件目录及扫描器，不混用不同版本的文件。

```sh
cargo run --locked -p linkd-desktop --features media-lab --bin linkdisplay-media-lab -- --probe
cargo run --locked -p linkd-desktop --features media-lab --bin linkdisplay-media-lab
cargo test --locked -p linkd-desktop --features media-lab --bin linkdisplay-media-lab gst::tests -- --ignored
```

`--probe` 不打开窗口，要求三帧 BGRA 720p30 测试图至少有一帧发生变化。图形复演：点击「开始试验」，播放 60 秒，最大化和还原并确认图案继续变化；点击「停止试验」应清空画面，待回收结束后可重启。另在播放中关窗并确认进程退出。窗口统计的是提交给 GPUI 的帧和待显帧替换数，不是屏幕实际帧率或媒体管线的总丢帧数。

### 本机真实采集预览（Linux X11 实验入口）

在普通用户的 X11 桌面中运行上述窗口版。真实采集使用 XComposite（至少 0.2），不依赖 GStreamer，也不采集桌面、其他应用或音频，不落盘、不联网。仅在显式确认后采集本实验生成的专用测试窗。Wayland 和 Windows 的真实采集入口会提示不支持；Ubuntu 20.04 X11 尚未实机验收。

1. 停止合成模式。点击两次「生成专用测试窗」（第一次开窗后回到试验窗口），出现两种底色和标记。点击「选择并采集本机测试源」后先点「取消选源」，应保持无画面；再次选择并点击「确认采集测试窗 N」才出画面。
2. 对比预览与所选窗口的标记和运动。用另一测试窗遮挡所选窗口，不应混入另一窗口的画面。拖动调整所选窗口大小，预览应跟随源尺寸等比缩放。
3. 关闭源窗口、点击「停止试验」或播放中关闭试验窗口，分别检查预览清空、可重新选源或进程退出。记录首帧提交耗时，以及采集、归一化、替换待显帧和提交 UI 的计数。

若提示无法连接 X11，请在可访问的桌面终端重新运行，不要用提权或关闭 X11 访问控制来绕过。如果提示缺少 XComposite 或不支持像素格式，实验不会回退到整屏采集。遮挡与缩放的协议集成测试在专用 X11 测试显示上运行：`cargo test --locked -p linkd-desktop --features media-lab --bin linkdisplay-media-lab composite_reads_selected_window_under_cover_and_after_resize -- --ignored`。完整验收范围见[实施方案](../linkd-docs/report/local-capture-implementation-plan.md)。

### Linux x86_64：构建选中了旧版 Rust

如果报 `rustc 1.98.1 is not supported` 或 `linkd-desktop@0.1.0 requires rustc 1.100`，先用 `command -v cargo` 和 `command -v rustc` 检查命令来源。仅用 `rustup run` 切换 Cargo 时，Cargo 仍可能从 `PATH` 找到旧的 `rustc`。在 `linkd-app` 下运行以下命令，同时指定 Cargo、编译器和系统链接器，不用修改全局默认工具链：

```sh
rustup toolchain install 1.100.1 --profile minimal --component rustfmt

CC=/usr/bin/cc PKG_CONFIG=/usr/bin/pkg-config \
  CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER=/usr/bin/cc \
  RUSTC="$(rustup which --toolchain 1.100.1 rustc)" \
  rustup run 1.100.1 cargo build --release -p linkd-desktop --bin linkdisplay
```

如果 `yeslogic-fontconfig-sys` 报找不到 Fontconfig，运行 `/usr/bin/pkg-config --modversion fontconfig`。若仍找不到，先安装发行版提供的 `pkg-config` 和 Fontconfig 开发包（Ubuntu 20.04 上为 `libfontconfig1-dev`）。

如果运行时提示找不到 `libxcb.so.1`，但已安装 `libxcb1`，用 `readelf -l target/release/linkdisplay` 检查加载器。若指向 `/nix/store`，退出 Nix shell，在宿主 shell 用上面的命令重新构建，不要通过设置 `LD_LIBRARY_PATH` 来发布该产物。

- Linux 直接运行 `./target/release/linkdisplay`；Windows PowerShell 直接运行 `.\target\release\linkdisplay.exe`。开发机可通过 `cargo run` 调试，发布包不得依赖 Cargo 或在用户机器上编译。
- 两端分别记录系统、图形会话、工具链和结果。用普通用户打开、关闭窗口，确认退出进程且未启动监听。当前不提供安装器；本地仅构建的产物可通过 `cargo clean` 清理。
- 依据：[桌面技术栈](../linkd-docs/adr/0002-desktop-stack.md)、[开发交接](../linkd-docs/report/development-handoff.md)、[Linux 启动规范](../linkd-docs/runbooks/linux-client.md)、[Windows 启动规范](../linkd-docs/runbooks/windows-client.md)。
