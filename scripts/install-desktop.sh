#!/usr/bin/env bash
# install-desktop.sh — 编译 release 并安装桌面快捷方式（用户双击启动）
# 用法：bash scripts/install-desktop.sh   （在仓库根目录执行）
set -eu
cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:$PATH"
echo "[1/3] cargo build --release -p dsh-app"
cargo build --release -p dsh-app
echo "[2/3] 安装二进制到 ~/.local/bin/dsh-rust-gui"
mkdir -p "$HOME/.local/bin"
cp target/release/dsh-app "$HOME/.local/bin/dsh-rust-gui"
chmod +x "$HOME/.local/bin/dsh-rust-gui"
echo "[3/3] 桌面快捷方式"
DESKTOP=$(xdg-user-dir DESKTOP 2>/dev/null || echo "$HOME/Desktop")
mkdir -p "$DESKTOP"
cat > "$DESKTOP/dsh-rust-gui.desktop" <<DESK
[Desktop Entry]
Type=Application
Name=dsh-rust-gui
Comment=DeepSeek Harness 终端 GUI（Rust + egui）
Exec=$HOME/.local/bin/dsh-rust-gui
Path=$HOME
Terminal=false
Categories=Development;
StartupNotify=true
DESK
chmod +x "$DESKTOP/dsh-rust-gui.desktop"
gio set "$DESKTOP/dsh-rust-gui.desktop" metadata::trusted true 2>/dev/null || true
echo "完成：桌面双击 dsh-rust-gui 即可启动"
