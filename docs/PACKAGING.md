# Hướng dẫn Biên dịch & Đóng gói Đa nền tảng — ZaNeik (`zaneik`)

**ZaNeik** sử dụng **GPUI** (`gpui-pre` + `gpui-component`) dựng giao diện GPU thuần Rust trên **Windows** (Win32 + DirectX), **macOS** (AppKit + Metal) và **Linux** (Wayland/X11 + Vulkan), dùng chung 3 crate nội bộ `crates/zalo-core`, `crates/zalo-app` và `crates/zalo-media` với **0 phụ thuộc Electron/WebView/GTK**.

---

## 1. Tóm tắt kiến trúc theo hệ điều hành

| Thành phần | Windows | macOS | Linux |
| :--- | :--- | :--- | :--- |
| **UI Engine** | GPUI (Win32 + DirectX, `windows_subsystem = "windows"`) | GPUI (AppKit + Metal) | GPUI (Wayland / X11 + Vulkan) |
| **System Tray** | Win32 `Shell_NotifyIconW` (`windows-sys`, DIB ≥ 32px) | Vòng đời cửa sổ AppKit | `ksni` (DBus StatusNotifierItem, 32px) |
| **Khởi động cùng OS** | `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` | `~/Library/LaunchAgents/io.zaneik.ZaNeik.plist` | `~/.config/autostart/zaneik.desktop` |
| **Lưu khóa (Keyring)** | `windows-native` (Credential Manager) | `apple-native` (Keychain) | `sync-secret-service` (D-Bus) |
| **Thư mục dữ liệu** | `%APPDATA%\me.zalo.lite.unofficial` | `~/Library/Application Support/me.zalo.lite.unofficial` | `$XDG_DATA_HOME/me.zalo.lite.unofficial` |
| **Quay Camera** | `ffmpeg -f dshow` (lọc IR tự động + scale UVC) | `ffmpeg -f avfoundation` | `ffmpeg -f v4l2` (lọc IR tự động) |
| **Chia sẻ màn hình** | `ffmpeg -f gdigrab -i desktop` | `ffmpeg -f avfoundation` (`Capture screen 0`) | `xdg-desktop-portal` ScreenCast + `x11grab` |
| **Phát âm thanh** | `ffplay` (`CREATE_NO_WINDOW`) | `afplay` | `gst-play-1.0` / `pw-play` / `paplay` / `aplay` |
| **Auto-Updater** | Hoán đổi `.old` nguyên tử + giải nén `.zip` | Thay thế `.app.tar.gz` + `open -n` | `rename()` nguyên tử trên `.AppImage` / binary |

---

## 2. Biên dịch & Đóng gói cục bộ

### Windows (`x86_64-pc-windows-msvc`)
1. **Cài công cụ bắt buộc:**
   - **Rust toolchain:** `winget install Rustlang.Rustup`
   - **Visual Studio Build Tools:** chọn workload *Desktop development with C++*
   - **Thư viện native** (cho `opus-sys` và `bundled-sqlcipher-vendored-openssl`):
     ```powershell
     winget install Kitware.CMake StrawberryPerl.StrawberryPerl NASM.NASM
     ```
   - **Inno Setup 6** *(để đóng gói bộ cài `.exe`)*: `winget install JRSoftware.InnoSetup`
   - *(Tùy chọn cho runtime video call / chia sẻ màn hình)*: `winget install Gyan.FFmpeg`
2. **Biên dịch & đóng gói** (`build.rs` tự động nhúng `assets/zaneik.ico` qua `embed-resource`):
   ```powershell
   cargo build --release --bin zaneik
   & "C:\Program Files (x86)\Inno Setup 6\ISCC.exe" "packaging\windows\zaneik.iss"
   ```
   - **Bộ cài đặt:** `ZaNeik-Setup-x64.exe` (cài vào `%LOCALAPPDATA%\Programs\ZaNeik`, không yêu cầu quyền Admin/UAC, tự tạo shortcut & trình gỡ cài đặt).
   - **Bản Portable / Auto-Update:** `zaneik-windows-x64.zip`.

---

### Linux (`.AppImage`, `.deb`, `.rpm`)

#### Debian / Ubuntu (`.deb`)
```bash
sudo apt update
sudo apt install -y libvulkan-dev libwayland-dev libxkbcommon-dev libxkbcommon-x11-dev \
  libxcb1-dev libfontconfig1-dev libasound2-dev libopus-dev libdbus-1-dev libssl-dev \
  cmake pkg-config dpkg-dev
./scripts/package-linux.sh deb
```

#### Fedora / RHEL (`.rpm`)
```bash
sudo dnf install -y vulkan-loader-devel wayland-devel libxkbcommon-devel \
  libxkbcommon-x11-devel libxcb-devel fontconfig-devel alsa-lib-devel opus-devel \
  cmake pkg-config rpm-build
./scripts/package-linux.sh rpm
```
*(Ghi chú: `build.rs` tự tạo symlink cục bộ trong `OUT_DIR` nếu hệ thống thiếu gói `libxkbcommon-x11-devel` nhưng có sẵn `libxkbcommon-x11.so.0`.)*

#### Universal Linux (`.AppImage`)
```bash
./scripts/package-linux.sh appimage
```

---

### macOS (`aarch64-apple-darwin` & `x86_64-apple-darwin`)
1. Cài Xcode Command Line Tools và phụ thuộc:
   ```bash
   xcode-select --install
   brew install opus pkg-config cmake
   ```
2. Biên dịch bản Release:
   ```bash
   cargo build --release --bin zaneik
   ```
   *(CI tự động chuyển `assets/zaneik-macos.png` sang `ZaNeik.icns` Retina, đóng gói kèm `libopus.dylib` vào `ZaNeik.app/Contents/Frameworks/`, ký ad-hoc và xuất đồng thời `ZaNeik-macos-<arch>.dmg` cùng `ZaNeik-macos-<arch>.app.tar.gz` cho Auto-Updater.)*

---

## 3. Phát hành tự động qua GitHub Actions & Chữ ký Ed25519

1. **Tạo cặp khóa Ed25519** *(chỉ thực hiện 1 lần và lưu khóa bí mật an toàn)*:
   ```bash
   python scripts/gen-updater-keys.py
   ```
2. **Cấu hình Secrets trên GitHub:** Vào **Settings → Secrets and variables → Actions** của kho `toolbykien/ZaNeik-Ru`, thêm 2 secret:
   - `UPDATER_SIGNING_KEY` *(khóa bí mật dùng để ký `latest.json`)*
   - `UPDATER_PUBLIC_KEY` *(khóa công khai nhúng vào binary qua `ZANEIK_UPDATER_PUBKEY`)*
3. **Chạy thử (Draft Release):**
   - Vào **Actions → Cross-Platform Release → Run workflow**, chọn các nền tảng cần build và điền `draft_release_tag` khớp với `version` trong `Cargo.toml` (ví dụ `v2.1.1`).
4. **Phát hành chính thức:**
   - Cập nhật `version` trong `Cargo.toml`, push lên `main`, sau đó đẩy tag khớp phiên bản:
     ```bash
     git tag v2.1.1 && git push origin v2.1.1
     ```
   - Workflow [.github/workflows/release.yml](../.github/workflows/release.yml) sẽ tự động build cho cả 3 hệ điều hành, sinh `latest.json` + `SHA256SUMS.txt` có chữ ký số và xuất bản lên GitHub Releases.
