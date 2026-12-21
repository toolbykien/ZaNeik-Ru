<div align="center">

<img src="assets/zaneik.png" alt="ZaNeik Logo" width="112" height="112" />

# ZaNeik (`ZaNeik-Ru`)

**Ứng dụng nhắn tin & gọi điện máy tính viết 100% thuần Rust trên GPUI.**  
Không Electron · Không WebView · Nhẹ RAM · Một tệp thực thi gốc cho **Windows · macOS · Linux**

[![Release](https://img.shields.io/github/v/release/toolbykien/ZaNeik-Ru?style=flat-square&color=0078D4&label=Phiên%20bản)](https://github.com/toolbykien/ZaNeik-Ru/releases/latest)
[![License: GPL-3.0](https://img.shields.io/badge/Giấy%20phép-GPL--3.0--only-2ea44f?style=flat-square)](LICENSE)
[![Rust](https://img.shields.io/badge/Rust-Pure%20Rust%20%2B%20GPUI-orange?style=flat-square&logo=rust)](Cargo.toml)
[![Platforms](https://img.shields.io/badge/Nền%20tảng-Windows%20%7C%20macOS%20%7C%20Linux-555?style=flat-square)](#tải-về-đa-nền-tảng)

[**Tải về bản mới nhất**](https://github.com/toolbykien/ZaNeik-Ru/releases/latest) · [**Ghi chú phát hành**](https://github.com/toolbykien/ZaNeik-Ru/releases) · [**Hướng dẫn đóng gói**](docs/PACKAGING.md) · [**Báo lỗi / Đề xuất**](https://github.com/toolbykien/ZaNeik-Ru/issues)

</div>

---

## Giới thiệu

**ZaNeik** được xây dựng từ gốc bằng **Rust** và **GPUI** (engine dựng giao diện GPU của Zed), biên dịch trực tiếp xuống API đồ họa gốc của từng hệ điều hành (**DirectX** trên Windows, **Metal** trên macOS, **Vulkan** trên Linux). Ứng dụng mang lại trải nghiệm làm việc mượt mà ở tần số quét cao với đầy đủ tính năng nhắn tin, gọi thoại/video và quản trị dữ liệu hằng ngày — mà không phải gánh lớp trình duyệt nhúng cồng kềnh như Electron hay WebView.

---

## Tính năng nổi bật

### Hiệu năng & Giao diện gốc (Native GPU)
- **Tiết kiệm tài nguyên vượt trội:** Tiêu thụ chỉ khoảng **130-210 MB RAM** ngay cả với kho lịch sử và media lớn (nhẹ hơn ~8× so với mức 1.5–1.8 GB của app gốc hoặc wrapper Electron).
- **Dựng hình GPU mượt mà:** Hỗ trợ đầy đủ chế độ giao diện **Sáng**, **Tối** và **Theo hệ thống**, tối ưu bộ đệm ảnh/GPU texture và tự thu gọn RAM khi ẩn xuống khay hệ thống.
- **Tích hợp hệ điều hành sâu:** Khay hệ thống (System Tray) kèm badge số tin chưa đọc rõ nét, thông báo desktop native, khởi động cùng hệ thống và ghi nhớ vị trí/kích thước cửa sổ.

### Nhắn tin & Làm việc trọn vẹn
- **Soạn thảo phong phú:** Hỗ trợ định dạng văn bản (`Aa` / ZStyle), dán HTML/Markdown giữ nguyên định dạng, nhắc tên (`@mention`), trả lời trích dẫn và biểu cảm (reaction).
- **Media, Lightbox & Kéo thả đa tệp:** Gom cụm ảnh/video gọn gàng, trình xem **Lightbox** toàn màn hình (thu phóng, xoay ảnh, dải thumbnail, quét chữ OCR), **bấm xem trước ảnh/video/tệp chưa gửi** ngay trong khung soạn tin, kéo thả gửi nhiều tệp hoặc cả thư mục trực tiếp vào khung chat, sticker động và bộ emoji đầy đủ.
- **Thao tác hàng loạt & Tìm kiếm nhanh:** Quét chọn nhiều tin nhắn không giới hạn (kéo chọn dải, `Ctrl/Cmd + click`, `Shift + click`), đánh dấu tất cả đã đọc đồng bộ trực tiếp máy chủ Zalo, tìm kiếm nổi trong hội thoại (`Ctrl/Cmd + F`), tìm toàn cục (`Ctrl/Cmd + Shift + F`) và tuỳ biến toàn bộ phím tắt trong **Cài đặt → Phím tắt**.
- **Cộng tác nhóm:** Bình chọn nhóm (**Poll**) hỗ trợ nhân bản nhanh, nhắc hẹn (**Reminders**), giao việc (**Todos**), thẻ OA và mã **VietQR**.

### Chụp màn hình & Nhận diện chữ (OCR 100% cục bộ)
- **Chụp & chỉnh sửa màn hình 2 chế độ (toàn hệ thống):** Hỗ trợ chụp kèm hoặc ẩn cửa sổ ZaNeik, hoạt động cả khi chạy ngầm dưới khay hệ thống với phím tắt tuỳ chỉnh (bao gồm gán duy nhất phím `PrtSc`).
- **Công cụ chú thích & căn chỉnh chuyên sâu:** Kính lúp phóng đại (cuộn chuột đổi độ phóng, phím mũi tên căn từng pixel), viền mảnh vùng chọn kèm con trỏ đổi kích thước theo hướng, thanh công cụ kéo thả tự do trong phiên chụp và bộ chú thích đầy đủ (hình chữ nhật, elip, mũi tên, đường thẳng, bút tự do, bút dạ quang, văn bản hỗ trợ bộ gõ tiếng Việt, bong bóng thoại, đánh số bước, làm mờ/khảm).
- **Xuất nhanh đa nền tảng:** Sao chép clipboard bền vững trên cả Linux (Wayland/X11), Windows và macOS, lưu PNG, đính kèm vào khung chat hoặc gửi ngay.
- **OCR cục bộ & đa ngôn ngữ:** Nhận diện chữ trực tiếp ngay trong trình chụp màn hình, cửa sổ Lightbox và menu chuột phải (không gửi ảnh ra máy chủ ngoài). macOS dùng **Apple Vision** sẵn có (0 MB); Windows và Linux dùng **PP-OCRv5** cục bộ hỗ trợ tải theo nhu cầu 5 gói ngôn ngữ (*Việt/Anh, Trung/Nhật, Hàn, Nga/Cyrillic, Thái*) kèm xác thực **SHA-256**.

### Nghe gọi 1:1 & Họp nhóm
- **Engine VoIP thuần Rust:** Hỗ trợ codec **Opus**, **H.264**, **SRTP/Zavi SFU** cho cả gọi 1:1 và họp nhóm.
- **Chia sẻ màn hình & Âm thanh trực tiếp:** Kết nối trực tiếp qua âm thanh hệ thống (**WASAPI** / **CoreAudio** / **PipeWire**), có cửa sổ cuộc gọi nổi và khung trả lời nhanh ngay khi từ chối cuộc gọi.

### Quyền riêng tư & Dữ liệu tại chỗ (*Local-First*)
- **Kiểm soát trạng thái hiển thị:** Chặn gửi trạng thái *Đang soạn tin*, *Đã nhận*, *Đã xem*.
- **Thông báo thông minh:** Tự động tắt âm báo khi cửa sổ đang mở và bạn đang xem đúng hội thoại có tin nhắn mới; vẫn phát tiếng khi ở hội thoại khác hoặc khi cửa sổ đang ẩn/thu nhỏ.
- **Lưu tin nhắn đã thu hồi:** Giữ lại nội dung tin nhắn bị thu hồi và thùng rác ngay trên thanh điều hướng.
- **Khóa ứng dụng & Ẩn hội thoại:** Bảo vệ ứng dụng bằng **mã PIN 4, 6 hoặc 8 chữ số (Argon2id)** kèm khung chấm tự mở rộng và xác thực hệ điều hành; hỗ trợ ẩn hội thoại xác thực mã PIN trực tiếp với máy chủ Zalo, đồng bộ hai chiều khi bỏ ẩn từ điện thoại và lưu mốc xoá hội thoại bền vững.
- **Mã hóa cục bộ AES-256:** Toàn bộ cơ sở dữ liệu được mã hóa bằng **SQLCipher AES-256**, khóa chủ lưu an toàn trong **OS Keyring** (Windows Credential Manager / Apple Keychain / Linux Secret Service), hỗ trợ tìm kiếm ngoại tuyến **FTS5 tiếng Việt không dấu < 50 ms**.

### Tiện ích thực tế & Tự động cập nhật
- **Quản lý dung lượng:** Phân tách rõ tệp hội thoại, cache ảnh xem trước và CSDL tin nhắn; dọn sạch bộ đệm không làm mất lịch sử.
- **Quản lý danh bạ:** Lọc bạn bè 0 tin nhắn, ít tương tác hoặc theo nhãn để dọn gọn danh sách.
- **Đồng bộ lịch sử từ điện thoại:** Quy trình 3 bước trực quan, đồng bộ hàng trăm hội thoại trong một phiên và có thể mở lại bất cứ lúc nào trong *Cài đặt → Riêng tư & Đồng bộ*.
- **Tự động cập nhật (Auto-Updater):** Kiểm tra và cài bản mới trực tiếp từ GitHub Releases trong mục *Cài đặt → Hệ thống*, xác thực toàn vẹn bằng **SHA-256 + chữ ký số Ed25519**.

---

## Tải về đa nền tảng

Tải trực tiếp gói cài đặt mới nhất tại [**GitHub Releases**](https://github.com/toolbykien/ZaNeik-Ru/releases/latest):

| Hệ điều hành | Đồ họa GPU | Gói cài đặt | Tự động cập nhật |
|---|---|---|---|
| **Windows** (10 1903+ / 11 x64) | DirectX (GPUI) | `ZaNeik-Setup-x64.exe` (Cài đặt) · `zaneik-windows-x64.zip` (Portable) | Hỗ trợ trực tiếp |
| **macOS** (Apple Silicon & Intel) | Metal (GPUI) | `ZaNeik-macos-arm64.dmg` · `ZaNeik-macos-x64.dmg` · `.app.tar.gz` | Hỗ trợ trực tiếp |
| **Linux** (x86_64 · Wayland & X11) | Vulkan (GPUI) | `ZaNeik-*-x86_64.AppImage` · `.deb` (Ubuntu/Debian) · `.rpm` (Fedora) | Hỗ trợ trực tiếp trên `.AppImage` |

> **Lưu ý Windows:** Yêu cầu tối thiểu **Windows 10 phiên bản 1903 (build 18362)** trở lên (hoặc Windows 11 x64) do GPUI sử dụng API DPI `GetSystemMetricsForDpi` và thư viện ICU tích hợp sẵn của hệ điều hành. Nếu dùng tính năng gọi video / chia sẻ màn hình, nên cài thêm `ffmpeg` (`winget install Gyan.FFmpeg`).

> **Lưu ý Linux (màn hình đen):** Nếu gặp màn hình đen trên một số driver GPU cũ, hãy thoát hẳn ZaNeik từ khay hệ thống rồi chạy `zaneik --lavapipe` (với AppImage, thêm `--lavapipe` sau tên tệp). Chế độ này dùng Mesa Lavapipe (CPU rendering). Mở lại bình thường để quay về GPU.

---

## Kiến trúc & Cấu trúc dự án

Toàn bộ các crate nằm trọn trong Cargo workspace, không phụ thuộc kho mã nguồn ngoài:

```text
ZaNeik/
├── src/                        Giao diện GPUI, AppStore, tích hợp hệ thống & Auto-Updater
│   ├── main.rs                 Khởi chạy GPUI + Tokio, quản lý cửa sổ chính & cửa sổ gọi
│   ├── api.rs                  Lớp cầu nối bất đồng bộ giữa UI và AppCore
│   ├── app/                    AppStore, event pump realtime, actions (chat/social/media/call)
│   ├── ui/                     Thành phần giao diện thuần GPUI (rail, sidebar, chat, screenshot editor, settings…)
│   └── system/                 System tray, global hotkey, chụp màn hình, OCR cục bộ, thông báo, updater (Ed25519)
├── crates/
│   ├── zalo-core/              Giao thức lõi: login QR, mã hóa, HTTP envelope, WS, sync-v2, VoIP
│   ├── zalo-app/               AppCore, SQLCipher AES-256 + FTS5, realtime, sync, call & media
│   └── zalo-media/             Codec & thiết bị âm thanh/hình ảnh (Opus, H.264, cpal/PipeWire)
├── assets/                     Biểu trưng (zaneik.ico / .png), font chữ (Inter, Be Vietnam Pro), âm thanh
├── packaging/                  Cấu hình đóng gói Windows (Inno Setup `.iss`, `.rc`) & Linux (`.desktop`, Polkit)
├── scripts/                    Script đóng gói Linux, tạo khóa Ed25519 & sinh `latest.json`
├── docs/                       Tài liệu đóng gói (`PACKAGING.md`) & trang giới thiệu (`site/`)
└── .github/workflows/          CI kiểm thử đa nền tảng (`ci.yml`) & phát hành tự động (`release.yml`)
```

---

## Tự biên dịch & Kiểm thử

### 1. Yêu cầu môi trường

<details>
<summary><b>Windows (x86_64-pc-windows-msvc)</b></summary>

1. Cài **Rust** (`winget install Rustlang.Rustup`) và **Visual Studio Build Tools** (workload *Desktop development with C++*).
2. Cài công cụ biên dịch native cho `opus-sys` và `bundled-sqlcipher-vendored-openssl`:
   ```powershell
   winget install Kitware.CMake StrawberryPerl.StrawberryPerl NASM.NASM
   ```
3. *(Tùy chọn)* Cài **Inno Setup 6** (`winget install JRSoftware.InnoSetup`) nếu muốn tự đóng gói `ZaNeik-Setup-x64.exe`.

</details>

<details>
<summary><b>Linux (Ubuntu/Debian & Fedora)</b></summary>

- **Debian / Ubuntu:**
  ```bash
  sudo apt install -y libvulkan-dev libwayland-dev libxkbcommon-dev libxkbcommon-x11-dev \
    libxcb1-dev libfontconfig1-dev libasound2-dev libopus-dev libdbus-1-dev libssl-dev cmake pkg-config
  ```
- **Fedora / RHEL:**
  ```bash
  sudo dnf install -y vulkan-loader-devel wayland-devel libxkbcommon-devel \
    libxkbcommon-x11-devel libxcb-devel fontconfig-devel alsa-lib-devel opus-devel cmake pkg-config
  ```

</details>

<details>
<summary><b>macOS (Apple Silicon & Intel)</b></summary>

```bash
xcode-select --install
brew install opus pkg-config cmake
```

</details>

### 2. Các lệnh phát triển & kiểm chứng

```bash
# Chạy thử chế độ phát triển
cargo run --bin zaneik

# Kiểm tra biên dịch, unit test và clippy
cargo check
cargo test
cargo test -p zalo-app
cargo clippy --bin zaneik -- -D clippy::correctness -D clippy::let_underscore_future

# Build nhanh cho máy cá nhân (bỏ LTO)
cargo build --profile fast --bin zaneik

# Build bản Release chính thức (opt-level=3, thin LTO, strip)
cargo build --release --bin zaneik
```

Xem chi tiết đóng gói `.exe`, `.dmg`, `.AppImage`, `.deb`, `.rpm` tại [docs/PACKAGING.md](docs/PACKAGING.md).

---

## Phát hành & Tự động cập nhật (CI/CD)

Dự án tích hợp sẵn workflow [.github/workflows/release.yml](.github/workflows/release.yml) để tự động biên dịch cho **Windows, macOS và Linux** trên GitHub Actions:

1. **Tạo cặp khóa chữ ký số Ed25519** *(chỉ làm 1 lần)*:
   ```bash
   python scripts/gen-updater-keys.py
   ```
2. **Thêm 2 GitHub Secrets** trong **Settings → Secrets and variables → Actions**:
   - `UPDATER_SIGNING_KEY`: khóa bí mật Ed25519 dùng để ký `latest.json` *(giữ bí mật tuyệt đối)*.
   - `UPDATER_PUBLIC_KEY`: khóa công khai Ed25519 được nhúng vào binary qua biến `ZANEIK_UPDATER_PUBKEY`.
3. **Xuất bản phiên bản mới:** Cập nhật `version` trong [Cargo.toml](Cargo.toml), push lên `main`, sau đó đẩy tag trùng phiên bản (ví dụ `git tag v1.2.2 && git push origin v1.2.2`) hoặc chạy trực tiếp từ **Actions → Cross-Platform Release → Run workflow**.

---

## Giấy phép, Nhãn hiệu & Đóng góp

- **Mã nguồn mở:** Phát hành theo giấy phép **GNU GPL v3.0 (`GPL-3.0-only`)** — xem [LICENSE](LICENSE). Mọi bản phân phối lại có sửa đổi đều phải giữ mở mã nguồn theo cùng giấy phép.
- **Nhãn hiệu:** Tên gọi **"ZaNeik"** và biểu trưng chính thức tuân theo [TRADEMARK.md](TRADEMARK.md).
- **Đóng góp & Bảo mật:** Xem [CONTRIBUTING.md](CONTRIBUTING.md) và [SECURITY.md](SECURITY.md).
- **Chính sách quyền riêng tư & Chống lạm dụng:** ZaNeik chỉ hỗ trợ quản lý dữ liệu hợp lệ của chính tài khoản đang đăng nhập. Dự án **không tiếp nhận** các tính năng vượt quyền riêng tư của người dùng khác (tìm tài khoản đã ẩn, nhắn tin/kết bạn vượt thiết lập chặn), vượt giới hạn máy chủ, spam hay tự động hóa nuôi tài khoản.

## Miễn trừ trách nhiệm & Lưu ý pháp lý

- **Tính chất dự án:** ZaNeik là dự án mã nguồn mở độc lập, phi lợi nhuận, **không thuộc, không được tài trợ hay liên kết** dưới bất kỳ hình thức nào với Công ty Cổ phần VNG hoặc Zalo. Tên gọi **"Zalo"** là nhãn hiệu đã đăng ký của Công ty Cổ phần VNG và chỉ được nhắc tới nhằm mô tả khả năng tương thích.
- **Rủi ro tài khoản:** Việc sử dụng ứng dụng khách từ bên thứ ba không nằm trong danh sách phần mềm được Zalo phê duyệt chính thức. Dù ứng dụng phục vụ nhắn tin cá nhân thông thường và không hỗ trợ spam hay tự động hóa, việc đăng nhập vẫn tiềm ẩn nguy cơ bị hệ thống tự động của nền tảng hạn chế hoặc khóa tài khoản. **Người dùng tự chịu hoàn toàn trách nhiệm về mọi rủi ro đối với tài khoản của mình.**
- **Bảo mật dữ liệu:** Ứng dụng hoạt động hoàn toàn cục bộ (*local-first*), mã hóa dữ liệu ngay trên máy người dùng; không thu thập, không lưu trữ và không truyền tải thông tin đăng nhập hay nội dung tin nhắn về bất kỳ máy chủ trung gian nào (ngoài kết nối trực tiếp tới máy chủ Zalo, ứng dụng chỉ truy vấn GitHub Releases công khai khi kiểm tra bản cập nhật).
- **Cung cấp nguyên trạng (AS-IS):** Theo Điều 15 và 16 của giấy phép **GNU GPL v3.0**, phần mềm được cung cấp nguyên trạng không kèm bất kỳ cam kết hay bảo đảm nào; tác giả và cộng đồng đóng góp không chịu trách nhiệm pháp lý đối với mọi thiệt hại trực tiếp hoặc gián tiếp phát sinh từ việc sử dụng phần mềm.
