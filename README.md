# 屏联（LinkDisplay）桌面客户端

这是 `DEV-01` 的 Rust 工程骨架。`desktop/` 是 GPUI 界面与应用装配入口，Cargo package 为 `linkd-desktop`，可执行文件为 `linkdisplay`（Windows 为 `linkdisplay.exe`）。源码目录可改名，不影响启动命令。

启动只打开本地预览窗口。不查找设备、不监听局域网、不请求提权，也不修改防火墙。会话核心和 SQLite 分别留给 `DEV-02`、`DEV-03`；媒体试验留给 `DEV-04`，当前不需要 GStreamer，不生成应用数据库或测试业务数据。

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
cargo fmt --all -- --check
cargo check --workspace
cargo test --workspace
cargo build --release -p linkd-desktop --bin linkdisplay
```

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
