//! Backend chụp màn hình đa nền tảng 100% Pure Rust / native OS (Slice S6).
//!
//! - Linux Wayland: XDG Desktop Portal `org.freedesktop.portal.Screenshot`
//!   qua `zbus`, fallback CLI native (`grim` / `spectacle` / `gnome-screenshot`)
//!   rồi X11 `x11rb` khi có `DISPLAY`.
//! - Linux X11: pure-Rust `x11rb` `GetImage` trên root window, fallback CLI.
//! - Windows: GDI `BitBlt` + `GetDIBits` qua `windows-sys`.
//! - macOS: `/usr/sbin/screencapture`.
//!
//! Mọi hàm công khai bất đồng bộ trong file này chỉ được gọi trên nền
//! (`crate::app::spawn_bg`), tuyệt đối không chặn luồng UI GPUI.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Gợi ý vùng màn hình đang hoạt động (từ GPUI `window.display(cx)` / `cx.displays()`)
/// để cắt đúng màn hình trên Wayland/macOS và đối chiếu ngược lại `display_id` khi mở overlay 1:1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CaptureMonitorHint {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub scale_factor: f32,
}

/// Ảnh màn hình đã chụp: RGBA thuần + kích thước vật lý + hệ số scale gợi ý.
#[derive(Clone, Debug)]
pub struct CapturedScreen {
    pub rgba: image::RgbaImage,
    pub width: u32,
    pub height: u32,
    pub scale_factor: f32,
    pub origin_x: i32,
    pub origin_y: i32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CaptureError {
    Cancelled,
    PermissionDenied(String),
    BackendUnavailable(String),
    Failed(String),
}

impl CaptureError {
    /// Thông điệp thân thiện theo ngôn ngữ UI, kèm hướng dẫn cấp quyền khi bị từ chối.
    pub fn user_message(&self, lang: crate::i18n::Lang) -> String {
        use crate::i18n::Lang;
        match self {
            CaptureError::Cancelled => match lang {
                Lang::Vi => "Đã huỷ chụp màn hình.".to_string(),
                Lang::En => "Screenshot cancelled.".to_string(),
            },
            CaptureError::PermissionDenied(detail) => {
                #[cfg(target_os = "macos")]
                let (guide_vi, guide_en) = (
                    "Hãy cấp quyền tại System Settings → Privacy & Security → Screen Recording cho ZaNeik, rồi thử lại.",
                    "Grant permission in System Settings → Privacy & Security → Screen Recording for ZaNeik, then try again.",
                );
                #[cfg(target_os = "linux")]
                let (guide_vi, guide_en) = (
                    "Hãy cấp quyền chụp màn hình cho ZaNeik trong cài đặt cổng chụp màn hình (desktop portal) của hệ điều hành, rồi thử lại.",
                    "Grant screenshot permission for ZaNeik in your OS desktop portal settings, then try again.",
                );
                #[cfg(not(any(target_os = "macos", target_os = "linux")))]
                let (guide_vi, guide_en) = (
                    "Hãy cấp quyền ghi hình màn hình cho ZaNeik trong cài đặt hệ điều hành, rồi thử lại.",
                    "Grant screen recording permission for ZaNeik in your OS settings, then try again.",
                );
                match lang {
                    Lang::Vi => {
                        if detail.trim().is_empty() {
                            format!("Không có quyền chụp màn hình. {guide_vi}")
                        } else {
                            format!("Không có quyền chụp màn hình ({detail}). {guide_vi}")
                        }
                    }
                    Lang::En => {
                        if detail.trim().is_empty() {
                            format!("Screenshot permission denied. {guide_en}")
                        } else {
                            format!("Screenshot permission denied ({detail}). {guide_en}")
                        }
                    }
                }
            }
            CaptureError::BackendUnavailable(detail) => match lang {
                Lang::Vi => {
                    if detail.trim().is_empty() {
                        "Hệ điều hành chưa cung cấp backend chụp màn hình khả dụng.".to_string()
                    } else {
                        format!("Backend chụp màn hình không khả dụng: {detail}")
                    }
                }
                Lang::En => {
                    if detail.trim().is_empty() {
                        "No usable screenshot backend is available on this system.".to_string()
                    } else {
                        format!("Screenshot backend unavailable: {detail}")
                    }
                }
            },
            CaptureError::Failed(detail) => match lang {
                Lang::Vi => {
                    if detail.trim().is_empty() {
                        "Chụp màn hình thất bại.".to_string()
                    } else {
                        format!("Chụp màn hình thất bại: {detail}")
                    }
                }
                Lang::En => {
                    if detail.trim().is_empty() {
                        "Screenshot failed.".to_string()
                    } else {
                        format!("Screenshot failed: {detail}")
                    }
                }
            },
        }
    }
}

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn next_temp_seq() -> u64 {
    TEMP_SEQ.fetch_add(1, Ordering::Relaxed)
}

fn unique_temp_png(prefix: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "zaneik-{prefix}-{}-{}.png",
        std::process::id(),
        next_temp_seq()
    ))
}

/// RAII guard tự xoá tệp tạm do chính ZaNeik tạo (CLI fallback / macOS).
struct TempPngGuard {
    path: PathBuf,
}

impl TempPngGuard {
    fn new(path: PathBuf) -> Self {
        Self { path }
    }
}

impl Drop for TempPngGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

fn normalize_scale(scale_hint: f32) -> f32 {
    if scale_hint.is_finite() && scale_hint > 0.0 {
        scale_hint
    } else {
        1.0
    }
}

fn captured_from_rgba(
    rgba: image::RgbaImage,
    scale_hint: f32,
    origin_x: i32,
    origin_y: i32,
) -> CapturedScreen {
    CapturedScreen {
        width: rgba.width(),
        height: rgba.height(),
        rgba,
        scale_factor: normalize_scale(scale_hint),
        origin_x,
        origin_y,
    }
}

fn decode_image_file(path: &Path, scale_hint: f32) -> Result<CapturedScreen, CaptureError> {
    let rgba = image::open(path)
        .map_err(|e| CaptureError::Failed(format!("không đọc được ảnh đã chụp: {e}")))?
        .to_rgba8();
    Ok(captured_from_rgba(rgba, scale_hint, 0, 0))
}

/// Đổi BGRA (Windows `GetDIBits`) sang RGBA, đặt alpha = 255.
/// Trả `None` khi kích thước rỗng hoặc độ dài dữ liệu không khớp `width*height*4`.
pub fn bgra_to_rgba(raw: &[u8], width: u32, height: u32) -> Option<image::RgbaImage> {
    if width == 0 || height == 0 {
        return None;
    }
    let expected = (width as usize).checked_mul(height as usize)?.checked_mul(4)?;
    if raw.len() < expected {
        return None;
    }
    let mut out = Vec::with_capacity(expected);
    for px in raw[..expected].chunks_exact(4) {
        out.push(px[2]);
        out.push(px[1]);
        out.push(px[0]);
        out.push(255);
    }
    image::RgbaImage::from_raw(width, height, out)
}

/// Chuyển dữ liệu X11 ZPixmap (`GetImage`) sang RGBA.
/// Hỗ trợ depth 32 (4 byte/px: BGRA/BGRX khi LSBFirst, XRGB khi MSBFirst)
/// và depth 24 (3 byte/px: BGR khi LSBFirst, RGB khi MSBFirst), alpha = 255.
pub fn x11_zpixmap_to_rgba(
    raw: &[u8],
    width: u32,
    height: u32,
    depth: u8,
    msb_first: bool,
) -> Option<image::RgbaImage> {
    if width == 0 || height == 0 {
        return None;
    }
    let bpp = match depth {
        32 => 4usize,
        24 => 3usize,
        _ => return None,
    };
    let pixels = (width as usize).checked_mul(height as usize)?;
    let expected = pixels.checked_mul(bpp)?;
    if raw.len() < expected {
        return None;
    }
    let mut out = Vec::with_capacity(pixels.checked_mul(4)?);
    for px in raw[..expected].chunks_exact(bpp) {
        if msb_first {
            // MSBFirst: byte đầu là kênh có trọng số cao nhất (X/A), rồi R, G, B.
            if bpp == 4 {
                out.extend_from_slice(&[px[1], px[2], px[3], 255]);
            } else {
                out.extend_from_slice(&[px[0], px[1], px[2], 255]);
            }
        } else {
            // LSBFirst: byte đầu là kênh trọng số thấp nhất: B, G, R (, X/A).
            out.extend_from_slice(&[px[2], px[1], px[0], 255]);
        }
    }
    image::RgbaImage::from_raw(width, height, out)
}

/// Giải mã `file://` URI (kể cả `file://localhost/...`) + percent-decoding UTF-8.
/// Trả `None` với scheme khác `file`, host lạ, hoặc UTF-8 không hợp lệ.
pub fn decode_file_uri(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let path_part: String = if let Some(p) = rest.strip_prefix("localhost/") {
        format!("/{p}")
    } else if rest.starts_with('/') {
        rest.to_string()
    } else {
        return None;
    };
    let bytes = path_part.as_bytes();
    let mut decoded: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok()?;
            let v = u8::from_str_radix(hex, 16).ok()?;
            decoded.push(v);
            i += 3;
        } else {
            decoded.push(bytes[i]);
            i += 1;
        }
    }
    let text = String::from_utf8(decoded).ok()?;
    if text.is_empty() {
        return None;
    }
    Some(PathBuf::from(text))
}

/// Ghi RGBA xuống `<shell_data_dir>/cache/screenshots/zaneik_shot_<ms>_<seq>.png`
/// với quyền `0600` trên Unix (ảnh màn hình có thể chứa nội dung nhạy cảm).
pub fn write_rgba_to_temp_png(rgba: &image::RgbaImage) -> Result<PathBuf, String> {
    let dir = crate::system::window_state::shell_data_dir()
        .join("cache")
        .join("screenshots");
    std::fs::create_dir_all(&dir).map_err(|e| format!("tạo thư mục ảnh chụp: {e}"))?;
    let ms = crate::system::unix_ms();
    let mut last_err = String::new();
    for _ in 0..16 {
        let seq = next_temp_seq();
        let path = dir.join(format!("zaneik_shot_{ms}_{seq}.png"));
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        match opts.open(&path) {
            Ok(mut file) => {
                rgba.write_to(&mut file, image::ImageFormat::Png)
                    .map_err(|e| format!("ghi PNG ảnh chụp: {e}"))?;
                return Ok(path);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                last_err = e.to_string();
                continue;
            }
            Err(e) => return Err(format!("mở tệp ảnh chụp: {e}")),
        }
    }
    Err(format!("tạo tệp ảnh chụp duy nhất: {last_err}"))
}

/// Mã hoá RGBA thành PNG trong RAM.
pub fn encode_rgba_png(rgba: &image::RgbaImage) -> Result<Vec<u8>, String> {
    let mut buf = std::io::Cursor::new(Vec::new());
    rgba.write_to(&mut buf, image::ImageFormat::Png)
        .map_err(|e| format!("mã hoá PNG ảnh chụp: {e}"))?;
    Ok(buf.into_inner())
}

/// Sao chép RGBA vào clipboard hệ thống qua đường dùng chung
/// (`wl-copy`/`xclip` trên Linux, `PERSISTENT_CB` ở nơi khác).
///
/// Tuyệt đối không tạo `arboard::Clipboard` cục bộ rồi drop ngay: trên
/// Linux (Wayland/X11) drop instance sẽ huỷ selection clipboard khiến
/// ảnh chụp tưởng đã chép lại không dán được sang ứng dụng khác.
pub fn copy_rgba_to_clipboard(rgba: &image::RgbaImage) -> Result<(), String> {
    let png = encode_rgba_png(rgba)?;
    if crate::app::copy_image_to_clipboard(
        &png,
        rgba.width() as usize,
        rgba.height() as usize,
        rgba.as_raw().to_vec(),
    ) {
        Ok(())
    } else {
        Err("không ghi được ảnh vào bộ nhớ tạm hệ thống".to_string())
    }
}

/// Định dạng gợi ý phím tắt cho popover composer:
/// `"mod+alt+s"` → `"Ctrl+Alt+S"` (Linux/Windows), `"⌘⌥S"` (macOS).
pub fn format_hotkey_hint(combo: &str, is_macos: bool) -> String {
    let normalized = combo.trim().to_ascii_lowercase();
    if normalized.is_empty() {
        return String::new();
    }
    let tokens: Vec<&str> = normalized.split('+').filter(|s| !s.is_empty()).collect();
    let Some((key, mods)) = tokens.split_last() else {
        return String::new();
    };
    let mut out: Vec<String> = Vec::with_capacity(tokens.len());
    for m in mods.iter().copied() {
        out.push(match (m, is_macos) {
            ("mod", true) | ("cmd", true) | ("command", true) | ("super", true)
            | ("platform", true) => "⌘".to_string(),
            ("mod", false) | ("cmd", false) | ("command", false) | ("super", false)
            | ("platform", false) | ("ctrl", false) | ("control", false) => "Ctrl".to_string(),
            ("ctrl", true) | ("control", true) => "⌃".to_string(),
            ("alt", true) | ("option", true) => "⌥".to_string(),
            ("alt", false) | ("option", false) => "Alt".to_string(),
            ("shift", true) => "⇧".to_string(),
            ("shift", false) => "Shift".to_string(),
            (other, _) => other.to_string(),
        });
    }
    out.push(match *key {
        "escape" | "esc" => "Esc".to_string(),
        "space" => "Space".to_string(),
        "enter" | "return" => "Enter".to_string(),
        "tab" => "Tab".to_string(),
        "backspace" => "Backspace".to_string(),
        "delete" => "Delete".to_string(),
        "printscreen" | "prtsc" | "prtscr" | "print" | "snapshot" => "PrtSc".to_string(),
        single if single.chars().count() == 1 => single.to_ascii_uppercase(),
        named => {
            let mut chars = named.chars();
            match chars.next() {
                Some(first) => first.to_ascii_uppercase().to_string() + chars.as_str(),
                None => String::new(),
            }
        }
    });
    if is_macos {
        out.join("")
    } else {
        out.join("+")
    }
}

/// Chọn hình chữ nhật màn hình `(x, y, w, h)` chứa điểm `(px, py)` (hoặc gần nhất) từ danh sách màn hình.
pub fn select_monitor_rect(
    monitors: &[(i32, i32, u32, u32)],
    px: i32,
    py: i32,
) -> Option<(i32, i32, u32, u32)> {
    let valid: Vec<(i32, i32, u32, u32)> = monitors
        .iter()
        .copied()
        .filter(|&(_, _, w, h)| w > 0 && h > 0)
        .collect();
    if valid.is_empty() {
        return None;
    }
    if let Some(hit) = valid.iter().copied().find(|&(mx, my, mw, mh)| {
        let right = (mx as i64).saturating_add(mw as i64);
        let bottom = (my as i64).saturating_add(mh as i64);
        (px as i64) >= (mx as i64)
            && (px as i64) < right
            && (py as i64) >= (my as i64)
            && (py as i64) < bottom
    }) {
        return Some(hit);
    }
    valid.into_iter().min_by_key(|&(mx, my, mw, mh)| {
        let cx = (mx as i64).saturating_add((mw as i64) / 2);
        let cy = (my as i64).saturating_add((mh as i64) / 2);
        let dx = (px as i64).saturating_sub(cx);
        let dy = (py as i64).saturating_sub(cy);
        dx.saturating_mul(dx).saturating_add(dy.saturating_mul(dy))
    })
}

/// Cắt ảnh chụp gộp nhiều màn hình (vd Wayland portal) về đúng vùng màn hình đang hoạt động
/// dựa trên `hint` (khi ảnh lớn hơn kích thước 1 màn hình).
pub fn crop_captured_to_monitor_hint(
    captured: CapturedScreen,
    hint: CaptureMonitorHint,
) -> CapturedScreen {
    if hint.width == 0 || hint.height == 0 {
        return captured;
    }
    let scale = normalize_scale(hint.scale_factor);
    let phys_w = ((hint.width as f32) * scale).round().max(1.0) as u32;
    let phys_h = ((hint.height as f32) * scale).round().max(1.0) as u32;
    // Nếu ảnh đã khớp (hoặc nhỏ hơn) kích thước 1 màn hình này thì giữ nguyên, chỉ gắn origin.
    if captured.width <= phys_w.saturating_add(4) && captured.height <= phys_h.saturating_add(4) {
        return CapturedScreen {
            origin_x: hint.x,
            origin_y: hint.y,
            scale_factor: scale,
            ..captured
        };
    }
    // Ảnh lớn hơn 1 màn hình (Wayland portal gộp nhiều màn hình): cắt theo toạ độ vật lý tương ứng.
    let cx = ((hint.x as f32) * scale).round().max(0.0) as u32;
    let cy = ((hint.y as f32) * scale).round().max(0.0) as u32;
    if cx < captured.width && cy < captured.height {
        let cw = phys_w.min(captured.width - cx);
        let ch = phys_h.min(captured.height - cy);
        if cw > 0 && ch > 0 {
            let sub = image::imageops::crop_imm(&captured.rgba, cx, cy, cw, ch).to_image();
            return captured_from_rgba(sub, scale, hint.x, hint.y);
        }
    }
    captured
}

/// Chụp đúng màn hình đang hoạt động (theo vị trí con trỏ chuột hoặc cửa sổ ZaNeik).
/// Chỉ chạy trên nền (`spawn_bg`), không chặn UI.
pub async fn capture_screen(
    scale_hint: f32,
    monitor_hint: Option<CaptureMonitorHint>,
) -> Result<CapturedScreen, CaptureError> {
    #[cfg(target_os = "linux")]
    {
        return capture_linux(scale_hint, monitor_hint).await;
    }
    #[cfg(target_os = "windows")]
    {
        return tokio::task::spawn_blocking(move || {
            capture_windows_blocking(scale_hint, monitor_hint)
        })
        .await
        .map_err(|e| CaptureError::Failed(format!("luồng chụp Windows lỗi: {e}")))?;
    }
    #[cfg(target_os = "macos")]
    {
        return tokio::task::spawn_blocking(move || {
            capture_macos_blocking(scale_hint, monitor_hint)
        })
        .await
        .map_err(|e| CaptureError::Failed(format!("luồng chụp macOS lỗi: {e}")))?;
    }
    #[allow(unreachable_code)]
    Err(CaptureError::BackendUnavailable(
        "nền tảng chưa có backend chụp màn hình".to_string(),
    ))
}

// ---------------------------------------------------------------------------
// Linux
// ---------------------------------------------------------------------------

#[cfg(target_os = "linux")]
fn linux_env_present(name: &str) -> bool {
    std::env::var_os(name).is_some_and(|v| !v.is_empty())
}

/// Thử lần lượt các lệnh CLI native ghi PNG ra tệp tạm duy nhất (RAII tự xoá).
/// Placeholder `{tmp}` trong args được thay bằng đường dẫn tệp tạm.
#[cfg(target_os = "linux")]
fn capture_via_cli_linux(
    commands: &[(&str, &[&str])],
    scale_hint: f32,
) -> Result<CapturedScreen, CaptureError> {
    let tmp = unique_temp_png("shot-cli");
    let guard = TempPngGuard::new(tmp.clone());
    let tmp_str = tmp.to_string_lossy().into_owned();
    let mut last_err = String::new();
    for &(prog, args) in commands {
        let _ = std::fs::remove_file(&tmp);
        let resolved: Vec<String> = args
            .iter()
            .map(|a| a.replace("{tmp}", &tmp_str))
            .collect();
        match std::process::Command::new(prog).args(&resolved).output() {
            Ok(out) => {
                let exists = std::fs::metadata(&tmp).is_ok_and(|m| m.is_file() && m.len() > 0);
                if out.status.success() && exists {
                    match decode_image_file(&tmp, scale_hint) {
                        Ok(captured) => return Ok(captured),
                        Err(e) => last_err = format!("{e:?}"),
                    }
                } else {
                    last_err = format!(
                        "{prog} thoát mã {:?}: {}",
                        out.status.code(),
                        String::from_utf8_lossy(&out.stderr).trim()
                    );
                }
            }
            Err(e) => last_err = format!("{prog}: {e}"),
        }
    }
    drop(guard);
    Err(CaptureError::BackendUnavailable(format!(
        "portal và CLI chụp màn hình đều thất bại ({last_err})"
    )))
}

/// Chụp qua X11 `x11rb` + RandR trên đúng màn hình nơi con trỏ chuột đang đứng
/// (chạy đồng bộ, gọi từ `spawn_blocking`).
#[cfg(target_os = "linux")]
fn capture_x11_blocking(
    scale_hint: f32,
    monitor_hint: Option<CaptureMonitorHint>,
) -> Result<CapturedScreen, CaptureError> {
    use x11rb::connection::Connection as _;
    use x11rb::protocol::randr::ConnectionExt as RandrExt;
    use x11rb::protocol::xproto::{ConnectionExt as _, ImageFormat, ImageOrder};

    let (conn, screen_num) = x11rb::connect(None)
        .map_err(|e| CaptureError::BackendUnavailable(format!("kết nối X11: {e}")))?;
    let setup = conn.setup();
    let screen = setup
        .roots
        .get(screen_num)
        .ok_or_else(|| CaptureError::Failed("X11 không có root screen hợp lệ".to_string()))?;
    let root = screen.root;
    let root_w = screen.width_in_pixels;
    let root_h = screen.height_in_pixels;
    if root_w == 0 || root_h == 0 {
        return Err(CaptureError::Failed(
            "X11 root screen có kích thước rỗng".to_string(),
        ));
    }

    // Xác định toạ độ con trỏ chuột (fallback về tâm `monitor_hint`) và chọn đúng màn hình RandR.
    let (ptr_x, ptr_y) = conn
        .query_pointer(root)
        .ok()
        .and_then(|c| c.reply().ok())
        .map(|r| (r.root_x as i32, r.root_y as i32))
        .unwrap_or_else(|| {
            monitor_hint
                .map(|h| (h.x + (h.width as i32) / 2, h.y + (h.height as i32) / 2))
                .unwrap_or((0, 0))
        });

    let randr_monitors: Vec<(i32, i32, u32, u32)> = conn
        .randr_get_monitors(root, true)
        .ok()
        .and_then(|c| c.reply().ok())
        .map(|rep| {
            rep.monitors
                .into_iter()
                .filter(|m| m.width > 0 && m.height > 0)
                .map(|m| (m.x as i32, m.y as i32, m.width as u32, m.height as u32))
                .collect()
        })
        .unwrap_or_default();

    let (cap_x, cap_y, cap_w, cap_h) = select_monitor_rect(&randr_monitors, ptr_x, ptr_y)
        .map(|(mx, my, mw, mh)| {
            let x = mx.clamp(0, (root_w as i32).saturating_sub(1));
            let y = my.clamp(0, (root_h as i32).saturating_sub(1));
            let w = mw.min((root_w as u32).saturating_sub(x as u32)).max(1);
            let h = mh.min((root_h as u32).saturating_sub(y as u32)).max(1);
            (x as i16, y as i16, w as u16, h as u16)
        })
        .unwrap_or((0, 0, root_w, root_h));

    let msb_first = setup.image_byte_order == ImageOrder::MSB_FIRST;
    let reply = conn
        .get_image(ImageFormat::Z_PIXMAP, root, cap_x, cap_y, cap_w, cap_h, u32::MAX)
        .map_err(|e| CaptureError::Failed(format!("X11 GetImage: {e}")))?
        .reply()
        .map_err(|e| CaptureError::Failed(format!("X11 GetImage reply: {e}")))?;
    let rgba = x11_zpixmap_to_rgba(
        &reply.data,
        cap_w as u32,
        cap_h as u32,
        reply.depth,
        msb_first,
    )
    .ok_or_else(|| {
        CaptureError::Failed(format!(
            "dữ liệu X11 không hợp lệ (depth={} {}x{})",
            reply.depth, cap_w, cap_h
        ))
    })?;
    Ok(captured_from_rgba(
        rgba,
        scale_hint,
        cap_x as i32,
        cap_y as i32,
    ))
}

/// Chụp qua XDG Desktop Portal `org.freedesktop.portal.Screenshot` (zbus).
/// Đăng ký signal `Response` TRƯỚC khi gọi method; timeout 30s.
#[cfg(target_os = "linux")]
async fn capture_via_portal_linux(scale_hint: f32) -> Result<CapturedScreen, CaptureError> {
    use std::collections::HashMap;

    use futures_lite::StreamExt;
    use zbus::Variant as Value;
    use zbus::{Connection, ObjectPath, OwnedVariant as OwnedValue};

    let conn = Connection::session()
        .await
        .map_err(|e| CaptureError::BackendUnavailable(format!("kết nối D-Bus session: {e}")))?;
    let sender = conn
        .unique_name()
        .ok_or_else(|| CaptureError::BackendUnavailable("D-Bus chưa có unique_name".to_string()))?
        .as_str()
        .trim_start_matches(':')
        .replace('.', "_");
    let token = format!("zaneik_shot_{}_{}", std::process::id(), next_temp_seq());
    let req_path = format!("/org/freedesktop/portal/desktop/request/{sender}/{token}");
    let req_obj = ObjectPath::try_from(req_path.as_str())
        .map_err(|e| CaptureError::Failed(format!("portal request path: {e}")))?;
    let proxy = zbus::Proxy::new(
        &conn,
        "org.freedesktop.portal.Desktop",
        req_obj,
        "org.freedesktop.portal.Request",
    )
    .await
    .map_err(|e| CaptureError::BackendUnavailable(format!("portal proxy: {e}")))?;
    let mut stream = proxy
        .receive_signal("Response")
        .await
        .map_err(|e| CaptureError::BackendUnavailable(format!("đăng ký signal Response: {e}")))?;

    let mut options: HashMap<&str, Value<'_>> = HashMap::new();
    options.insert("handle_token", Value::from(token.as_str()));
    options.insert("modal", Value::from(false));
    options.insert("interactive", Value::from(false));
    conn.call_method(
        Some("org.freedesktop.portal.Desktop"),
        "/org/freedesktop/portal/desktop",
        Some("org.freedesktop.portal.Screenshot"),
        "Screenshot",
        &("", options),
    )
    .await
    .map_err(|e| CaptureError::BackendUnavailable(format!("portal Screenshot: {e}")))?;

    let sig = match tokio::time::timeout(std::time::Duration::from_secs(30), stream.next()).await {
        Ok(Some(sig)) => sig,
        Ok(None) => {
            return Err(CaptureError::BackendUnavailable(
                "portal đóng kết nối".to_string(),
            ));
        }
        Err(_) => {
            let _ = proxy.call_method("Close", &()).await;
            return Err(CaptureError::BackendUnavailable(
                "hết thời gian chờ portal chụp màn hình".to_string(),
            ));
        }
    };
    let (code, results): (u32, HashMap<String, OwnedValue>) = sig
        .body()
        .deserialize()
        .map_err(|e| CaptureError::Failed(format!("giải mã Response portal: {e}")))?;
    match code {
        1 => Err(CaptureError::Cancelled),
        0 => {
            let uri = results
                .get("uri")
                .and_then(|v| <&str>::try_from(v).ok())
                .map(str::to_string)
                .ok_or_else(|| CaptureError::Failed("portal không trả uri ảnh".to_string()))?;
            let path = decode_file_uri(&uri)
                .ok_or_else(|| CaptureError::Failed(format!("uri portal không hợp lệ: {uri}")))?;
            // Lưu ý: không xoá tệp ảnh do portal tạo (thường nằm ngoài temp_dir —
            // ví dụ ~/Pictures/Screenshots — và có thể là ảnh người dùng muốn giữ).
            let decoded = tokio::task::spawn_blocking(move || {
                decode_image_file(&path, scale_hint)
            })
            .await
            .map_err(|e| CaptureError::Failed(format!("luồng đọc ảnh portal lỗi: {e}")))?;
            decoded
        }
        other => Err(CaptureError::BackendUnavailable(format!(
            "portal Screenshot từ chối (code={other})"
        ))),
    }
}

#[cfg(target_os = "linux")]
async fn capture_linux(
    scale_hint: f32,
    monitor_hint: Option<CaptureMonitorHint>,
) -> Result<CapturedScreen, CaptureError> {
    let apply_hint = |captured: CapturedScreen| match monitor_hint {
        Some(h) => crop_captured_to_monitor_hint(captured, h),
        None => captured,
    };
    let is_wayland = linux_env_present("WAYLAND_DISPLAY");
    if is_wayland {
        match capture_via_portal_linux(scale_hint).await {
            Ok(captured) => return Ok(apply_hint(captured)),
            // Người dùng chủ động huỷ: không chạy fallback nào khác.
            Err(CaptureError::Cancelled) => return Err(CaptureError::Cancelled),
            Err(portal_err) => {
                let cli = tokio::task::spawn_blocking(move || {
                    if let Some(h) = monitor_hint.filter(|h| h.width > 0 && h.height > 0) {
                        let geom = format!("{},{} {}x{}", h.x, h.y, h.width, h.height);
                        if let Ok(mut shot) =
                            capture_via_cli_linux(&[("grim", &["-g", &geom, "{tmp}"])], scale_hint)
                        {
                            shot.origin_x = h.x;
                            shot.origin_y = h.y;
                            return Ok(shot);
                        }
                    }
                    capture_via_cli_linux(
                        &[
                            ("grim", &["{tmp}"]),
                            ("spectacle", &["-b", "-n", "-f", "-o", "{tmp}"]),
                            ("gnome-screenshot", &["-f", "{tmp}"]),
                        ],
                        scale_hint,
                    )
                })
                .await
                .map_err(|e| CaptureError::Failed(format!("luồng chụp CLI lỗi: {e}")))?;
                match cli {
                    Ok(captured) => return Ok(apply_hint(captured)),
                    Err(cli_err) => {
                        if linux_env_present("DISPLAY") {
                            let x11 = tokio::task::spawn_blocking(move || {
                                capture_x11_blocking(scale_hint, monitor_hint)
                            })
                            .await
                            .map_err(|e| {
                                CaptureError::Failed(format!("luồng X11 lỗi: {e}"))
                            })?;
                            if let Ok(captured) = x11 {
                                return Ok(captured);
                            }
                        }
                        return Err(match portal_err {
                            CaptureError::BackendUnavailable(_) => cli_err,
                            other => other,
                        });
                    }
                }
            }
        }
    }

    // Nhánh X11 thuần (hoặc fallback khi Wayland nhưng không có DISPLAY).
    let x11_result =
        tokio::task::spawn_blocking(move || capture_x11_blocking(scale_hint, monitor_hint))
            .await
            .map_err(|e| CaptureError::Failed(format!("luồng X11 lỗi: {e}")))?;
    match x11_result {
        Ok(captured) => Ok(captured),
        Err(x11_err) => {
            let cli = tokio::task::spawn_blocking(move || {
                capture_via_cli_linux(
                    &[
                        ("spectacle", &["-b", "-n", "-f", "-o", "{tmp}"]),
                        ("gnome-screenshot", &["-f", "{tmp}"]),
                        ("import", &["-window", "root", "{tmp}"]),
                    ],
                    scale_hint,
                )
            })
            .await
            .map_err(|e| CaptureError::Failed(format!("luồng chụp CLI lỗi: {e}")))?;
            cli.map(apply_hint).map_err(|cli_err| match x11_err {
                CaptureError::BackendUnavailable(_) => cli_err,
                other => other,
            })
        }
    }
}

// ---------------------------------------------------------------------------
// Windows (GDI — chụp đúng màn hình nơi con trỏ chuột / cửa sổ đang đứng)
// ---------------------------------------------------------------------------

#[cfg(target_os = "windows")]
fn capture_windows_blocking(
    scale_hint: f32,
    monitor_hint: Option<CaptureMonitorHint>,
) -> Result<CapturedScreen, CaptureError> {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::Graphics::Gdi::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    struct ScreenDc(HDC);
    impl Drop for ScreenDc {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    ReleaseDC(std::ptr::null_mut(), self.0);
                }
            }
        }
    }
    struct MemDc(HDC);
    impl Drop for MemDc {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    DeleteDC(self.0);
                }
            }
        }
    }
    struct Bitmap(HBITMAP);
    impl Drop for Bitmap {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    DeleteObject(self.0 as HGDIOBJ);
                }
            }
        }
    }

    unsafe {
        // Ưu tiên màn hình chứa con trỏ chuột (GetCursorPos -> MonitorFromPoint),
        // fallback cửa sổ foreground rồi màn hình chính.
        let mut pt = POINT { x: 0, y: 0 };
        let hmon = if GetCursorPos(&mut pt) != 0 {
            MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST)
        } else if let Some(h) = monitor_hint {
            MonitorFromPoint(
                POINT {
                    x: h.x.saturating_add((h.width as i32) / 2),
                    y: h.y.saturating_add((h.height as i32) / 2),
                },
                MONITOR_DEFAULTTONEAREST,
            )
        } else {
            let fg = GetForegroundWindow();
            if !fg.is_null() {
                MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST)
            } else {
                MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY)
            }
        };

        let mut x = 0;
        let mut y = 0;
        let mut w = 0;
        let mut h = 0;
        if !hmon.is_null() {
            let mut mi: MONITORINFO = std::mem::zeroed();
            mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
            if GetMonitorInfoW(hmon, &mut mi) != 0 {
                x = mi.rcMonitor.left;
                y = mi.rcMonitor.top;
                w = mi.rcMonitor.right - mi.rcMonitor.left;
                h = mi.rcMonitor.bottom - mi.rcMonitor.top;
            }
        }
        if w <= 0 || h <= 0 {
            x = 0;
            y = 0;
            w = GetSystemMetrics(SM_CXSCREEN);
            h = GetSystemMetrics(SM_CYSCREEN);
        }
        if w <= 0 || h <= 0 {
            x = GetSystemMetrics(SM_XVIRTUALSCREEN);
            y = GetSystemMetrics(SM_YVIRTUALSCREEN);
            w = GetSystemMetrics(SM_CXVIRTUALSCREEN);
            h = GetSystemMetrics(SM_CYVIRTUALSCREEN);
        }
        if w <= 0 || h <= 0 {
            return Err(CaptureError::BackendUnavailable(
                "không đọc được kích thước màn hình ảo".to_string(),
            ));
        }

        let screen_dc = ScreenDc(GetDC(std::ptr::null_mut()));
        if screen_dc.0.is_null() {
            return Err(CaptureError::Failed("GetDC thất bại".to_string()));
        }
        let mem_dc = MemDc(CreateCompatibleDC(screen_dc.0));
        if mem_dc.0.is_null() {
            return Err(CaptureError::Failed("CreateCompatibleDC thất bại".to_string()));
        }
        let bitmap = Bitmap(CreateCompatibleBitmap(screen_dc.0, w, h));
        if bitmap.0.is_null() {
            return Err(CaptureError::Failed(
                "CreateCompatibleBitmap thất bại".to_string(),
            ));
        }
        struct SelectedObj {
            dc: HDC,
            old: HGDIOBJ,
        }
        impl Drop for SelectedObj {
            fn drop(&mut self) {
                if !self.dc.is_null() && !self.old.is_null() {
                    unsafe {
                        SelectObject(self.dc, self.old);
                    }
                }
            }
        }
        let old_obj = SelectObject(mem_dc.0, bitmap.0 as HGDIOBJ);
        if old_obj.is_null() {
            return Err(CaptureError::Failed("SelectObject thất bại".to_string()));
        }
        let _selected = SelectedObj {
            dc: mem_dc.0,
            old: old_obj,
        };
        if BitBlt(mem_dc.0, 0, 0, w, h, screen_dc.0, x, y, SRCCOPY | CAPTUREBLT) == 0 {
            return Err(CaptureError::Failed("BitBlt chụp màn hình thất bại".to_string()));
        }
        drop(_selected);

        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                biSizeImage: 0,
                biXPelsPerMeter: 0,
                biYPelsPerMeter: 0,
                biClrUsed: 0,
                biClrImportant: 0,
            },
            bmiColors: [RGBQUAD {
                rgbBlue: 0,
                rgbGreen: 0,
                rgbRed: 0,
                rgbReserved: 0,
            }],
        };
        let mut raw = vec![0u8; (w as usize) * (h as usize) * 4];
        let lines = GetDIBits(
            mem_dc.0,
            bitmap.0,
            0,
            h as u32,
            raw.as_mut_ptr() as *mut core::ffi::c_void,
            &mut bmi,
            DIB_RGB_COLORS,
        );
        if lines != h {
            return Err(CaptureError::Failed(format!(
                "GetDIBits trả {lines}/{h} dòng"
            )));
        }
        let rgba = bgra_to_rgba(&raw, w as u32, h as u32)
            .ok_or_else(|| CaptureError::Failed("dữ liệu GDI không hợp lệ".to_string()))?;
        Ok(captured_from_rgba(rgba, scale_hint, x, y))
    }
}

// ---------------------------------------------------------------------------
// macOS (screencapture)
// ---------------------------------------------------------------------------

#[cfg(target_os = "macos")]
fn capture_macos_blocking(
    scale_hint: f32,
    monitor_hint: Option<CaptureMonitorHint>,
) -> Result<CapturedScreen, CaptureError> {
    let tmp = unique_temp_png("shot-mac");
    let _guard = TempPngGuard::new(tmp.clone());
    let tmp_str = tmp.to_string_lossy().into_owned();
    let mut args: Vec<String> = vec!["-x".to_string()];
    if let Some(h) = monitor_hint.filter(|h| h.width > 0 && h.height > 0) {
        args.push("-R".to_string());
        args.push(format!("{},{},{},{}", h.x, h.y, h.width, h.height));
    }
    args.push("-t".to_string());
    args.push("png".to_string());
    args.push(tmp_str.clone());
    let mut out = std::process::Command::new("/usr/sbin/screencapture")
        .args(&args)
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| CaptureError::BackendUnavailable(format!("chạy screencapture: {e}")))?;
    let mut exists = std::fs::metadata(&tmp).is_ok_and(|m| m.is_file() && m.len() > 0);
    if (!out.status.success() || !exists) && monitor_hint.is_some() {
        let _ = std::fs::remove_file(&tmp);
        out = std::process::Command::new("/usr/sbin/screencapture")
            .args(["-x", "-t", "png", &tmp_str])
            .stdin(std::process::Stdio::null())
            .output()
            .map_err(|e| CaptureError::BackendUnavailable(format!("chạy screencapture: {e}")))?;
        exists = std::fs::metadata(&tmp).is_ok_and(|m| m.is_file() && m.len() > 0);
    }
    if !out.status.success() || !exists {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let low = stderr.to_ascii_lowercase();
        if low.contains("permission")
            || low.contains("denied")
            || low.contains("could not create image")
        {
            return Err(CaptureError::PermissionDenied(if stderr.is_empty() {
                "screencapture bị từ chối quyền ghi hình".to_string()
            } else {
                stderr
            }));
        }
        return Err(CaptureError::Failed(if stderr.is_empty() {
            format!("screencapture thoát mã {:?}", out.status.code())
        } else {
            stderr
        }));
    }
    let mut captured = decode_image_file(&tmp, scale_hint)?;
    if let Some(h) = monitor_hint.filter(|h| h.width > 0 && h.height > 0) {
        captured.origin_x = h.x;
        captured.origin_y = h.y;
    }
    Ok(captured)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bgra_to_rgba_converts_pixels_and_rejects_invalid_len() {
        // BGRA: B=10, G=20, R=30, A=99 -> RGBA (30,20,10,255)
        let img = bgra_to_rgba(&[10, 20, 30, 99, 40, 50, 60, 99], 2, 1).expect("valid BGRA");
        assert_eq!(img.get_pixel(0, 0).0, [30, 20, 10, 255]);
        assert_eq!(img.get_pixel(1, 0).0, [60, 50, 40, 255]);
        assert!(bgra_to_rgba(&[10, 20, 30], 1, 1).is_none());
        assert!(bgra_to_rgba(&[], 0, 0).is_none());
    }

    #[test]
    fn x11_zpixmap_to_rgba_handles_lsb_msb_and_24bpp() {
        // 32bpp LSBFirst BGRA/BGRX: [B,G,R,X]
        let img = x11_zpixmap_to_rgba(&[10, 20, 30, 99], 1, 1, 32, false).expect("32 LSB");
        assert_eq!(img.get_pixel(0, 0).0, [30, 20, 10, 255]);
        // 32bpp MSBFirst XRGB: [X,R,G,B]
        let img = x11_zpixmap_to_rgba(&[99, 30, 20, 10], 1, 1, 32, true).expect("32 MSB");
        assert_eq!(img.get_pixel(0, 0).0, [30, 20, 10, 255]);
        // 24bpp LSBFirst BGR
        let img = x11_zpixmap_to_rgba(&[10, 20, 30], 1, 1, 24, false).expect("24 LSB");
        assert_eq!(img.get_pixel(0, 0).0, [30, 20, 10, 255]);
        // 24bpp MSBFirst RGB
        let img = x11_zpixmap_to_rgba(&[30, 20, 10], 1, 1, 24, true).expect("24 MSB");
        assert_eq!(img.get_pixel(0, 0).0, [30, 20, 10, 255]);
        assert!(x11_zpixmap_to_rgba(&[10, 20], 1, 1, 32, false).is_none());
        assert!(x11_zpixmap_to_rgba(&[0u8; 4], 1, 1, 16, false).is_none());
    }

    #[test]
    fn decode_file_uri_handles_percent_encoding_utf8_and_rejects_non_file() {
        // Dấu cách mã hoá %20 + tiếng Việt UTF-8 percent-encoded ("ảnh đẹp").
        let p = decode_file_uri(
            "file:///tmp/%E1%BA%A3nh%20%C4%91%E1%BA%B9p.png",
        )
        .expect("file uri hợp lệ");
        assert_eq!(p, PathBuf::from("/tmp/ảnh đẹp.png"));
        let p = decode_file_uri("file://localhost/home/u/%C3%A0%20b.png").expect("localhost");
        assert_eq!(p, PathBuf::from("/home/u/à b.png"));
        assert!(decode_file_uri("https://example.com/a.png").is_none());
        assert!(decode_file_uri("file://evilhost/tmp/a.png").is_none());
        assert!(decode_file_uri("file:///tmp/%FF.png").is_none());
    }

    #[test]
    fn format_hotkey_hint_formats_macos_and_linux_windows() {
        assert_eq!(format_hotkey_hint("mod+alt+s", false), "Ctrl+Alt+S");
        assert_eq!(format_hotkey_hint("mod+alt+s", true), "⌘⌥S");
        assert_eq!(format_hotkey_hint("mod+shift+s", false), "Ctrl+Shift+S");
        assert_eq!(format_hotkey_hint("mod+shift+s", true), "⌘⇧S");
        assert_eq!(format_hotkey_hint("", false), "");
    }

    #[test]
    fn capture_error_user_message_covers_vi_and_en() {
        use crate::i18n::Lang;
        let cancelled_vi = CaptureError::Cancelled.user_message(Lang::Vi);
        let cancelled_en = CaptureError::Cancelled.user_message(Lang::En);
        assert!(!cancelled_vi.is_empty() && cancelled_vi != cancelled_en);

        let denied = CaptureError::PermissionDenied("denied-detail".to_string());
        let denied_vi = denied.user_message(Lang::Vi);
        let denied_en = denied.user_message(Lang::En);
        assert!(denied_vi.contains("denied-detail"));
        assert!(denied_en.contains("denied-detail"));
        #[cfg(target_os = "macos")]
        assert!(denied_vi.contains("Screen Recording"));
        #[cfg(target_os = "linux")]
        assert!(denied_vi.contains("portal"));
        #[cfg(target_os = "linux")]
        assert!(denied_en.contains("permission"));

        let unavail = CaptureError::BackendUnavailable("no-backend-xyz".to_string());
        assert!(unavail.user_message(Lang::Vi).contains("no-backend-xyz"));
        assert!(unavail.user_message(Lang::En).contains("no-backend-xyz"));

        let failed = CaptureError::Failed("boom-xyz".to_string());
        assert!(failed.user_message(Lang::Vi).contains("boom-xyz"));
        assert!(failed.user_message(Lang::En).contains("boom-xyz"));
    }
}
