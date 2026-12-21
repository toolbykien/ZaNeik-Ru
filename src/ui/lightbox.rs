//! Lightbox toàn màn hình thuần GPUI để xem ảnh và phát video trực tiếp.
//!
//! Tính năng:
//! - Thanh công cụ trên: bộ đếm `index+1 / total`, Thu nhỏ / Đặt lại 100% / Phóng to (`0.5x..3.0x`),
//!   Xoay 90° có lưu đĩa (`chat_actions::media_rot_store`), Lưu vào Cloud (`save_url_to_cloud_now`),
//!   Tải về máy (`open_or_download_file`), Mở ngoài (`open_external`), Đóng (`×`).
//! - Sân khấu chính:
//!   - Ảnh tải bất đồng bộ qua `media_cache::request_image` với xoay 0/90/180/270° và thu phóng,
//!     hỗ trợ kéo pan khi đang phóng to, cuộn chuột để zoom, bấm nền đen để đóng.
//!   - Video hiển thị poster + nút "Mở video bằng trình phát hệ thống" (`open_or_download_file`)
//!     và nút mở trình duyệt (`open_external`).
//! - Mũi tên Trước / Sau ở hai bên + dải filmstrip thumbnail cửa sổ trượt bên dưới.
//! - Phím tắt đầy đủ: `Escape`, `Left`, `Right`, `+`/`=`, `-`/`_`, `0`, `r`.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use gpui::prelude::*;
use crate::ui::zoom::{logical, px};
use gpui::{
    AnimationExt as _, AnyElement, App, AsyncApp, Context, Entity, FocusHandle, Focusable,
    FontWeight, ImageSource, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, ObjectFit, RenderImage, ScrollDelta, ScrollEvent, SharedString, Subscription,
    Window, div, img, relative,
};
use gpui_component::tooltip::Tooltip;

use crate::api;
use crate::app::{
    AppEvent, AppStore, SideCtxMenu, SideCtxTarget, SideMediaKind, chat_actions, media_cache,
    ocr_actions, spawn_bg,
};
use crate::system::ocr::{self, OcrCapability};
use crate::ui::ocr_popup::{
    OcrPopupController, compute_ocr_popup_anchor, ocr_popup_width, render_ocr_bbox_overlays,
    render_ocr_popup,
};
use crate::app::video_player::{VideoPlayer, VideoTickState, fmt_video_time, probe_video};
use crate::i18n::t;
use crate::ui::icons::{IconKind, icon};
use crate::ui::media as m;
use crate::ui::reaction as rx_ui;
use crate::ui::theme::{hex, hexa, palette};

const ZOOM_MIN: f64 = 0.5;
const ZOOM_MAX: f64 = 3.0;
const WHEEL_FACTOR: f64 = 1.15;
const BUTTON_FACTOR: f64 = 1.25;
const FILMSTRIP_WINDOW: usize = 15;

/// Tính lát cắt cửa sổ trượt `[start..end)` tối đa `window` mục căn giữa quanh `index`.
pub(crate) fn filmstrip_window(total: usize, index: usize, window: usize) -> (usize, usize) {
    if total == 0 || window == 0 {
        return (0, 0);
    }
    if total <= window {
        return (0, total);
    }
    let idx = index.min(total - 1);
    let half = window / 2;
    let mut start = idx.saturating_sub(half);
    let mut end = start + window;
    if end > total {
        end = total;
        start = total - window;
    }
    (start, end)
}

fn clamp_lb_zoom(next: f64) -> f64 {
    let rounded = (next * 100.0).round() / 100.0;
    rounded.clamp(ZOOM_MIN, ZOOM_MAX)
}

fn request_lb_image(
    store: &Entity<AppStore>,
    src: &str,
    width_hint: u32,
    rot: u32,
    cx: &mut App,
) -> Option<Arc<RenderImage>> {
    let clean = src.trim();
    if clean.is_empty() {
        return None;
    }
    if let Some(hit) = media_cache::get_cached(clean, width_hint, rot) {
        return Some(hit);
    }
    if media_cache::is_in_fail_backoff(clean, width_hint, rot, false) {
        return None;
    }
    let (tx, rx) = tokio::sync::oneshot::channel::<String>();
    if let Some(hit) = media_cache::request_image(clean.to_string(), width_hint, rot, move |key| {
        let _ = tx.send(key);
    }) {
        return Some(hit);
    }
    let weak = store.downgrade();
    cx.spawn(async move |cx: &mut AsyncApp| {
        if let Ok(key) = rx.await {
            let _ = weak.update(cx, |s, cx| {
                s.media_cache_rev = s.media_cache_rev.wrapping_add(1);
                cx.emit(AppEvent::MediaCacheUpdated(key));
                cx.notify();
            });
        }
    })
    .detach();
    None
}

/// View GPUI độc lập hiển thị Lightbox toàn cửa sổ.
pub struct LightboxView {
    store: Entity<AppStore>,
    focus_handle: FocusHandle,
    zoom: f64,
    pan_x: f64,
    pan_y: f64,
    pan_drag: Option<(f64, f64, f64, f64)>,
    down_on_media: bool,
    video_down_pos: Option<(f64, f64)>,
    backdrop_down_pos: Option<(f64, f64)>,
    last_slide_key: String,
    was_open: bool,
    video_player: VideoPlayer,
    video_url: String,
    video_tick_running: bool,
    video_fullscreen: bool,
    close_reclaim_seq: u64,
    cached_matched_msg_idx: Option<(String, Option<usize>)>,
    /// Popup OCR dùng chung (Slice S9) + trạng thái auto-detect/corner pill.
    ocr_popup: OcrPopupController,
    ocr_detect_key: String,
    ocr_detect_seq: u64,
    ocr_session_gen: u64,
    ocr_has_text: bool,
    ocr_pill_gen: u64,
    ocr_run_seq: u64,
    ocr_pending_run: bool,
    ocr_last_model_rev: u64,
    ocr_current_arc: Option<Arc<RenderImage>>,
    _subs: Vec<Subscription>,
}

impl Focusable for LightboxView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl LightboxView {
    pub fn new(store: Entity<AppStore>, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle();
        let sub = cx.observe(&store, |this, store, cx| {
            let open = store.read(cx).lightbox.is_some();
            if !open {
                let was = this.was_open;
                this.was_open = false;
                this.zoom = 1.0;
                this.pan_x = 0.0;
                this.pan_y = 0.0;
                this.pan_drag = None;
                this.down_on_media = false;
                this.video_down_pos = None;
                this.backdrop_down_pos = None;
                this.last_slide_key.clear();
                this.cached_matched_msg_idx = None;
                this.ocr_popup.close();
                this.ocr_has_text = false;
                this.ocr_detect_key.clear();
                this.ocr_detect_seq = this.ocr_detect_seq.wrapping_add(1);
                this.ocr_run_seq = this.ocr_run_seq.wrapping_add(1);
                this.ocr_session_gen = this.ocr_session_gen.wrapping_add(1);
                this.ocr_pending_run = false;
                this.ocr_current_arc = None;
                this.video_fullscreen = false;
                this.stop_video();
                if was {
                    media_cache::release_after_lightbox();
                    let _ = media_cache::flush_dropped_images(cx);
                    this.schedule_post_close_reclaim(cx);
                }
            }
            cx.notify();
        });
        let ocr_sub = cx.subscribe(&store, |this, _, event, cx| {
            if matches!(event, AppEvent::LightboxRunOcr) {
                this.ocr_pending_run = true;
                cx.notify();
            }
        });
        Self {
            store,
            focus_handle,
            zoom: 1.0,
            pan_x: 0.0,
            pan_y: 0.0,
            pan_drag: None,
            down_on_media: false,
            video_down_pos: None,
            backdrop_down_pos: None,
            last_slide_key: String::new(),
            was_open: false,
            video_player: VideoPlayer::new(),
            video_url: String::new(),
            video_tick_running: false,
            video_fullscreen: false,
            close_reclaim_seq: 0,
            cached_matched_msg_idx: None,
            ocr_popup: OcrPopupController::new(),
            ocr_detect_key: String::new(),
            ocr_detect_seq: 0,
            ocr_session_gen: 0,
            ocr_has_text: false,
            ocr_pill_gen: 0,
            ocr_run_seq: 0,
            ocr_pending_run: false,
            ocr_last_model_rev: 0,
            ocr_current_arc: None,
            _subs: vec![sub, ocr_sub],
        }
    }

    /// Xả RAM/VRAM 2 nhịp trễ sau khi đóng Lightbox:
    /// - Nhịp 1 (~140ms): sau khi GPUI vẽ xong khung không còn Lightbox (`finish_frame` đã xoá texture
    ///   khỏi `WgpuAtlas`), luồng `wgpu-atlas-reclaim` đã poll GPU và `ffmpeg` đã thoát + thả `scratch`.
    /// - Nhịp 2 (+400ms): quét nốt phần driver/allocator hoàn trả muộn để đưa RSS về mức nền.
    fn schedule_post_close_reclaim(&mut self, cx: &mut Context<Self>) {
        self.close_reclaim_seq = self.close_reclaim_seq.wrapping_add(1);
        let my_seq = self.close_reclaim_seq;
        cx.spawn(async move |this, cx| {
            for delay_ms in [140u64, 400u64] {
                cx.background_executor()
                    .timer(Duration::from_millis(delay_ms))
                    .await;
                let keep_going = this
                    .update(cx, |view, cx| {
                        if view.close_reclaim_seq != my_seq
                            || view.was_open
                            || view.store.read(cx).lightbox.is_some()
                        {
                            return false;
                        }
                        let _ = media_cache::flush_dropped_images(cx);
                        media_cache::purge_allocator_memory();
                        true
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        })
        .detach();
    }

    fn stop_video(&mut self) {
        self.video_player.stop();
        self.video_url.clear();
        self.video_fullscreen = false;
    }

    fn start_video_for_url(&mut self, url: String, cx: &mut Context<Self>) {
        self.video_player.stop();
        self.video_url = url.clone();
        if url.trim().is_empty() {
            return;
        }
        self.video_player.set_loading(true);
        self.ensure_video_tick(cx);

        let hint = m::file_name_hint("video", "", &url);
        let url_check = url.clone();
        cx.spawn(async move |this, cx| {
            let local_res = if PathBuf::from(&url).is_file() {
                Ok(PathBuf::from(&url))
            } else {
                spawn_bg(async move { api::save_media(&url, &hint).await })
                    .await
                    .unwrap_or_else(|e| Err(e.to_string()))
                    .map(PathBuf::from)
            };
            // Dò thông số video (`ffprobe`) trên luồng nền thay vì chặn luồng UI GPUI.
            let probed_res = match local_res {
                Ok(path) => {
                    let path_probe = path.clone();
                    let probe = spawn_bg(async move {
                        tokio::task::spawn_blocking(move || probe_video(&path_probe))
                            .await
                            .unwrap_or_default()
                    })
                    .await
                    .unwrap_or_default();
                    Ok((path, probe))
                }
                Err(err) => Err(err),
            };
            let _ = this.update(cx, |view, cx| {
                if view.video_url != url_check {
                    return;
                }
                match probed_res {
                    Ok((path, probe)) => {
                        view.video_player.open_file_probed(path, probe, 0.0);
                        view.ensure_video_tick(cx);
                    }
                    Err(err) => {
                        view.video_player.set_error(err);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn ensure_video_tick(&mut self, cx: &mut Context<Self>) {
        if self.video_tick_running {
            return;
        }
        self.video_tick_running = true;
        cx.spawn(async move |this, cx| {
            let mut last_state = VideoTickState::default();
            let mut sleep_ms = 30u64;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(sleep_ms))
                    .await;
                let next_step = this
                    .update(cx, |view, cx| {
                        if view.video_url.is_empty() {
                            view.video_tick_running = false;
                            return None;
                        }
                        let st = view.video_player.tick_state();
                        if st != last_state {
                            last_state = st;
                            cx.notify();
                        }
                        // Khi tạm dừng hoặc đã kết thúc, hạ tần suất kiểm tra xuống ~6Hz (~0% CPU).
                        let next_ms = if st.playing || st.loading { 30 } else { 150 };
                        Some(next_ms)
                    })
                    .ok()
                    .flatten();
                match next_step {
                    Some(ms) => sleep_ms = ms,
                    None => break,
                }
            }
        })
        .detach();
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        self.stop_video();
        self.zoom = 1.0;
        self.pan_x = 0.0;
        self.pan_y = 0.0;
        self.pan_drag = None;
        self.was_open = false;
        self.last_slide_key.clear();
        self.cached_matched_msg_idx = None;
        self.store.update(cx, |s, cx| {
            s.close_popovers();
            s.lightbox = None;
            cx.notify();
        });
        media_cache::release_after_lightbox();
        let _ = media_cache::flush_dropped_images(cx);
        self.schedule_post_close_reclaim(cx);
    }

    fn step(&mut self, delta: i64, cx: &mut Context<Self>) {
        self.store.update(cx, |s, cx| {
            let Some(lb) = s.lightbox.as_mut() else {
                return;
            };
            if lb.items.is_empty() {
                return;
            }
            let next = lb.clamp_index((lb.index as i64 + delta).max(0) as usize);
            if next != lb.index {
                lb.index = next;
                s.close_popovers();
                cx.notify();
            }
        });
    }

    fn jump_to_index(&mut self, target: usize, cx: &mut Context<Self>) {
        self.store.update(cx, |s, cx| {
            let Some(lb) = s.lightbox.as_mut() else {
                return;
            };
            if target < lb.items.len() && target != lb.index {
                lb.index = target;
                s.close_popovers();
                cx.notify();
            }
        });
    }

    fn zoom_by(&mut self, factor: f64, cx: &mut Context<Self>) {
        let next = clamp_lb_zoom(self.zoom * factor);
        self.zoom = next;
        if m::pan_reset_at_neutral(next) {
            self.pan_x = 0.0;
            self.pan_y = 0.0;
        }
        cx.notify();
    }

    fn reset_zoom(&mut self, cx: &mut Context<Self>) {
        self.zoom = 1.0;
        self.pan_x = 0.0;
        self.pan_y = 0.0;
        self.pan_drag = None;
        cx.notify();
    }

    fn rotate_current(&mut self, cx: &mut Context<Self>) {
        let (url, cur_rot) = {
            let s = self.store.read(cx);
            let Some(item) = s.lightbox.as_ref().and_then(|lb| lb.current()) else {
                return;
            };
            if item.video || item.url.is_empty() {
                return;
            }
            let rot = m::rot_get(&s.media_rot, &item.url);
            (item.url.clone(), rot)
        };
        let next_rot = m::add_deg(cur_rot, 1);
        chat_actions::media_rot_store(self.store.clone(), &url, next_rot, cx);
    }

    fn prefetch_neighbors(&self, cx: &mut App) {
        let mut jobs: Vec<(String, u32, u32)> = Vec::with_capacity(4);
        {
            let s = self.store.read(cx);
            let Some(state) = s.lightbox.as_ref() else {
                return;
            };
            let len = state.items.len();
            let cur_i = state.index;

            // Nạp trước tối đa 1 ảnh kế tiếp ở độ phân giải gốc (`width = 0`) trùng đúng khoá `#orig`
            // với stage chính để lật trang hiển thị sắc nét tức thì.
            if let Some(next_it) = state.items.get(cur_i.saturating_add(1)) {
                if !next_it.video && !next_it.url.is_empty() {
                    let rot = m::rot_get(&s.media_rot, &next_it.url);
                    jobs.push((next_it.url.clone(), 0, rot));
                } else if next_it.video && !next_it.thumb.is_empty() {
                    jobs.push((next_it.thumb.clone(), 640, 0));
                }
            }
            let (ws, we) = filmstrip_window(len, cur_i, FILMSTRIP_WINDOW);
            for extra_i in [we, we.saturating_add(1), ws.saturating_sub(1)] {
                if extra_i < len && (extra_i < ws || extra_i >= we) {
                    let it = &state.items[extra_i];
                    let tsrc = if !it.thumb.is_empty() {
                        &it.thumb
                    } else if !it.video {
                        &it.url
                    } else {
                        ""
                    };
                    if !tsrc.is_empty() {
                        let rot = if it.video {
                            0
                        } else {
                            m::rot_get(&s.media_rot, &it.url)
                        };
                        jobs.push((tsrc.to_string(), 160, rot));
                    }
                }
            }
        }
        for (src, w, rot) in jobs {
            let _ = request_lb_image(&self.store, &src, w, rot, cx);
        }
    }

    fn close_ocr_popup(&mut self) {
        self.ocr_popup.close();
        // Huỷ hiệu lực kết quả đang chạy nền để không tự mở lại popup đã đóng.
        self.ocr_run_seq = self.ocr_run_seq.wrapping_add(1);
    }

    /// Auto-detect chữ (debounce 180ms, chỉ khi capability Ready) + tiêu thụ
    /// yêu cầu chạy OCR (corner pill / menu chuột phải / tải mô hình xong).
    /// Chỉ gọi khi ảnh HD đã nạp xong (`!loading_hd`, không phải video).
    fn maybe_ocr_detect_and_pending(
        &mut self,
        arc_img: Arc<RenderImage>,
        slide_key: &str,
        rot: u32,
        url: &str,
        cx: &mut Context<Self>,
    ) {
        let (rev, ocr_enabled, auto_detect) = {
            let s = self.store.read(cx);
            (
                s.ocr_model_rev,
                s.shell_settings.ocr_enabled,
                s.shell_settings.ocr_auto_detect_lightbox,
            )
        };
        if rev != self.ocr_last_model_rev {
            let was_waiting = self.ocr_popup.waiting_model_download;
            let pending_pack = self
                .ocr_popup
                .pending_download_pack
                .unwrap_or(ocr::OcrLangPack::ViLatin);
            self.ocr_last_model_rev = rev;
            if was_waiting && ocr::is_pack_installed(pending_pack) {
                self.ocr_pending_run = true;
            }
        }
        self.ocr_current_arc = Some(arc_img.clone());
        let cache_key =
            ocr_actions::cache_key_for_lang(url, rot, self.ocr_popup.lang_choice);

        // --- 1C: Chỉ nạp OCR theo yêu cầu (on-demand) khi bấm nút Đọc chữ ---
        // Không tự chạy ONNX detector trong nền khi vừa mở ảnh để tránh nạp 150+ MB vào RAM.
        // Chỉ đọc cache kết quả 0ms nếu ảnh này đã được quét OCR trước đó trong phiên.
        if ocr_enabled && self.ocr_detect_key != slide_key {
            self.ocr_detect_key = slide_key.to_string();
            if let Some(cached) = ocr_actions::cached_result(&cache_key) {
                self.ocr_has_text = !cached.lines.is_empty();
                if self.ocr_has_text {
                    self.ocr_pill_gen = self.ocr_pill_gen.wrapping_add(1);
                }
            }
        }
        let _ = auto_detect;

        // --- Tiêu thụ yêu cầu chạy OCR thật ---
        if !self.ocr_pending_run {
            return;
        }
        if let ocr::OcrLangChoice::Pack(p) = self.ocr_popup.lang_choice {
            if !ocr::is_pack_installed(p) {
                self.ocr_pending_run = false;
                self.ocr_popup.pending_download_pack = Some(p);
                self.ocr_popup.set_needs_download(p.download_size_mb());
                return;
            }
        }
        match ocr::capability() {
            OcrCapability::NeedsModelDownload { size_mb } => {
                self.ocr_pending_run = false;
                self.ocr_popup.set_needs_download(size_mb);
            }
            OcrCapability::Unsupported(msg) => {
                self.ocr_pending_run = false;
                self.ocr_popup.set_error(msg);
            }
            OcrCapability::Ready { .. } => {
                self.ocr_pending_run = false;
                if let Some(cached) = ocr_actions::cached_result(&cache_key) {
                    self.ocr_has_text = !cached.lines.is_empty();
                    self.ocr_popup.set_ready(cached);
                    return;
                }
                self.ocr_run_seq = self.ocr_run_seq.wrapping_add(1);
                let seq = self.ocr_run_seq;
                let session = self.ocr_session_gen;
                let slide_owned = slide_key.to_string();
                let ck = cache_key.clone();
                let ocr_choice = self.ocr_popup.lang_choice;
                let lang = self.store.read(cx).lang();
                let lang_err = lang;
                let arc_run = arc_img.clone();
                self.ocr_popup.set_loading();
                cx.spawn(async move |weak, cx| {
                    let result = spawn_bg(async move {
                        let rgba = tokio::task::spawn_blocking(move || {
                            ocr_actions::render_image_to_rgba(&arc_run)
                        })
                        .await
                        .ok()
                        .flatten();
                        match rgba {
                            Some(r) => ocr::recognize_rgba_with_lang(r, ocr_choice).await,
                            None => Err(t(
                                lang,
                                "Không đọc được khung hình ảnh để quét chữ",
                                "Could not read the image frame for OCR",
                            )
                            .to_string()),
                        }
                    })
                    .await;
                    let result: Result<ocr::OcrResult, String> = match result {
                        Ok(r) => r,
                        Err(e) => Err(t(
                            lang_err,
                            "Tác vụ quét chữ bị gián đoạn",
                            "OCR task was interrupted",
                        )
                        .to_string()
                        + &format!(": {e}")),
                    };
                    let _ = weak.update(cx, |this, cx| {
                        if this.ocr_run_seq == seq
                            && this.ocr_session_gen == session
                            && this.last_slide_key == slide_owned
                        {
                            match result {
                                Ok(res) => {
                                    this.ocr_has_text = !res.lines.is_empty();
                                    ocr_actions::put_cached_result(ck, res.clone());
                                    this.ocr_popup.set_ready(res);
                                }
                                Err(e) => this.ocr_popup.set_error(e),
                            }
                            cx.notify();
                        }
                    });
                })
                .detach();
            }
        }
    }

    fn handle_key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = ev.keystroke.key.as_str();
        let ch = ev.keystroke.key_char.as_deref().unwrap_or("");
        match key {
            "escape" => {
                cx.stop_propagation();
                if self.ocr_popup.is_open() {
                    // Esc đóng CHỈ popup OCR, không đóng Lightbox.
                    self.close_ocr_popup();
                    window.focus(&self.focus_handle, cx);
                    cx.notify();
                } else if self.video_fullscreen {
                    self.video_fullscreen = false;
                    if window.is_fullscreen() {
                        window.toggle_fullscreen();
                    }
                    cx.notify();
                } else {
                    self.close(cx);
                }
            }
            "f" | "F" => {
                if !self.video_url.is_empty() {
                    cx.stop_propagation();
                    self.video_fullscreen = !self.video_fullscreen;
                    window.toggle_fullscreen();
                    cx.notify();
                }
            }
            "space" => {
                if !self.video_url.is_empty() {
                    cx.stop_propagation();
                    self.video_player.toggle_play();
                    cx.notify();
                }
            }
            "left" => {
                cx.stop_propagation();
                self.step(-1, cx);
            }
            "right" => {
                cx.stop_propagation();
                self.step(1, cx);
            }
            "+" | "=" => {
                cx.stop_propagation();
                self.zoom_by(BUTTON_FACTOR, cx);
            }
            "-" | "_" => {
                cx.stop_propagation();
                self.zoom_by(1.0 / BUTTON_FACTOR, cx);
            }
            "0" => {
                cx.stop_propagation();
                self.reset_zoom(cx);
            }
            "r" | "R" => {
                cx.stop_propagation();
                self.rotate_current(cx);
            }
            "c" | "C" if ev.keystroke.modifiers.control || ev.keystroke.modifiers.platform => {
                cx.stop_propagation();
                let copy_target = {
                    let s = self.store.read(cx);
                    s.lightbox
                        .as_ref()
                        .and_then(|lb| lb.current())
                        .filter(|it| !it.video)
                        .map(|it| {
                            let rot = m::rot_get(&s.media_rot, &it.url);
                            (it.url.clone(), rot)
                        })
                };
                if let Some((u, rot)) = copy_target {
                    chat_actions::copy_image_url_now(self.store.clone(), u, rot, cx);
                }
            }
            _ => match ch {
                "+" | "=" => {
                    cx.stop_propagation();
                    self.zoom_by(BUTTON_FACTOR, cx);
                }
                "-" | "_" => {
                    cx.stop_propagation();
                    self.zoom_by(1.0 / BUTTON_FACTOR, cx);
                }
                "0" => {
                    cx.stop_propagation();
                    self.reset_zoom(cx);
                }
                "r" | "R" => {
                    cx.stop_propagation();
                    self.rotate_current(cx);
                }
                _ => {}
            },
        }
    }
}

fn lb_tool_btn(
    id: impl Into<gpui::ElementId>,
    tooltip: &'static str,
    kind: IconKind,
    label: Option<&str>,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let mut btn = div()
        .id(id)
        .h(px(30.0))
        .min_w(px(30.0))
        .px(px(if label.is_some() { 9.0 } else { 0.0 }))
        .rounded(px(8.0))
        .bg(gpui::transparent_black())
        .flex()
        .items_center()
        .justify_center()
        .gap(px(5.0))
        .cursor_pointer()
        .hover(|s| s.bg(hexa(0xffffff, 0.14)))
        .tooltip(move |window, cx| Tooltip::new(tooltip).build(window, cx))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            on_click(window, cx);
        })
        .child(icon(kind, 15.5, hex(0xeef3fb)));

    if let Some(lbl) = label {
        btn = btn.child(
            div()
                .text_size(px(12.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(hex(0xeef3fb))
                .child(lbl.to_string()),
        );
    }
    btn.into_any_element()
}

fn lb_tool_sep() -> AnyElement {
    div()
        .w(px(1.0))
        .h(px(16.0))
        .mx(px(3.0))
        .bg(hexa(0xffffff, 0.14))
        .flex_shrink_0()
        .into_any_element()
}

impl Render for LightboxView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Giải phóng ngay GPU Texture Atlas của khung hình video cũ / ảnh HD đã bị đuổi ở MỖI nhịp render
        // để giữ mức VRAM & RAM ổn định ở ~1–2 khung hình (< 10 MB) bất kể xem bao nhiêu video.
        let _ = media_cache::flush_dropped_images_in_window(window, cx);

        // Chỉ trích đúng mục hiện hành và lát cắt filmstrip (~15 mục), KHÔNG clone toàn bộ danh sách
        // 1.000–3.000 LightboxItem hay HashMap media_rot ở mỗi khung hình video 30fps!
        let (lang, pal, meta_opt) = {
            let s = self.store.read(cx);
            let meta = s.lightbox.as_ref().map(|lb| {
                let total = lb.items.len();
                let index = lb.index;
                let cur = lb.current().cloned();
                let rot = cur
                    .as_ref()
                    .filter(|it| !it.video)
                    .map(|it| m::rot_get(&s.media_rot, &it.url))
                    .unwrap_or(0);
                (total, index, cur, rot)
            });
            (s.lang(), palette(&s.shell_settings.theme), meta)
        };

        let Some((total, index, item_opt, rot)) = meta_opt else {
            return div().into_any_element();
        };
        let Some(item) = item_opt else {
            self.close(cx);
            return div().into_any_element();
        };

        // Tự focus khi Lightbox vừa mở để phím tắt (Esc/←/→/+/−/r) hoạt động tức thì.
        if !self.was_open {
            self.was_open = true;
            window.focus(&self.focus_handle, cx);
        }

        // Reset zoom/pan khi chuyển sang ảnh/video khác + tự phát video trực tiếp + prefetch lân cận.
        let slide_key = format!("{}:{}:{}", index, item.video, item.url);
        if self.last_slide_key != slide_key {
            self.last_slide_key = slide_key.clone();
            self.cached_matched_msg_idx = None;
            self.zoom = 1.0;
            self.pan_x = 0.0;
            self.pan_y = 0.0;
            self.pan_drag = None;
            self.video_down_pos = None;
            // Đổi slide: đóng popup OCR và reset toàn bộ trạng thái detect/run cũ.
            self.ocr_has_text = false;
            self.ocr_detect_key.clear();
            self.ocr_detect_seq = self.ocr_detect_seq.wrapping_add(1);
            self.ocr_run_seq = self.ocr_run_seq.wrapping_add(1);
            self.ocr_session_gen = self.ocr_session_gen.wrapping_add(1);
            self.ocr_pending_run = false;
            self.ocr_current_arc = None;
            self.ocr_popup.close();
            if item.video {
                self.start_video_for_url(item.url.clone(), cx);
            } else {
                self.stop_video();
            }
            let _ = media_cache::flush_dropped_images_in_window(window, cx);
            self.prefetch_neighbors(cx);
        }

        let multi = total > 1;
        let url = item.url.clone();
        let thumb = item.thumb.clone();
        let is_video = item.video;
        let zoom_val = self.zoom;
        let zoom_pct = (zoom_val * 100.0).round() as i32;
        let pan_x = self.pan_x;
        let pan_y = self.pan_y;

        // Tính kích thước khung sân khấu từ viewport thực tế của cửa sổ.
        let vp = window.viewport_size();
        let vw = logical(vp.width).max(1.0);
        let vh = logical(vp.height).max(1.0);
        let vid_fs = is_video && self.video_fullscreen;
        let top_bar_h = if vid_fs { 0.0_f32 } else { 62.0_f32 };
        let strip_h = if vid_fs {
            0.0_f32
        } else if multi {
            90.0_f32
        } else {
            18.0_f32
        };
        let video_ctrl_h = if is_video { 58.0_f32 } else { 0.0_f32 };
        let stage_w = if vid_fs {
            vw
        } else if is_video {
            (vw - if multi { 104.0 } else { 32.0 }).max(1.0)
        } else {
            (vw - 136.0).max(1.0)
        };
        let stage_h = if vid_fs {
            (vh - video_ctrl_h).max(1.0)
        } else if is_video {
            (vh - top_bar_h - strip_h - video_ctrl_h - 8.0).max(1.0)
        } else {
            (vh - top_bar_h - strip_h - 16.0).max(1.0)
        };

        // --- Cụm đảo công cụ nổi phía trên (Floating Glass Pills) ---
        let glass_bg = hexa(0x0c1220, 0.84);
        let glass_border = hexa(0xffffff, 0.13);

        let mut tools = div()
            .id("lb-tools-island")
            .px(px(7.0))
            .py(px(5.0))
            .rounded(px(13.0))
            .bg(glass_bg)
            .border_1()
            .border_color(glass_border)
            .shadow_lg()
            .flex()
            .items_center()
            .gap(px(2.0))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(|_, _, cx| cx.stop_propagation());

        {
            let view_zo = cx.entity().clone();
            tools = tools.child(lb_tool_btn(
                "lb-zoom-out",
                t(lang, "Thu nhỏ (-)", "Zoom out (-)"),
                IconKind::ZoomOut,
                None,
                move |_, cx| {
                    view_zo.update(cx, |this, cx| this.zoom_by(1.0 / BUTTON_FACTOR, cx));
                },
            ));

            let view_zr = cx.entity().clone();
            let pct_label = format!("{zoom_pct}%");
            let zoomed = (zoom_val - 1.0).abs() > 0.01;
            tools = tools.child(
                div()
                    .id("lb-zoom-reset")
                    .h(px(28.0))
                    .px(px(9.0))
                    .rounded(px(7.0))
                    .bg(if zoomed {
                        pal.accent_soft
                    } else {
                        hexa(0xffffff, 0.07)
                    })
                    .border_1()
                    .border_color(if zoomed {
                        pal.accent_border
                    } else {
                        gpui::transparent_black()
                    })
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(11.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(if zoomed { pal.accent_fg } else { hex(0xeef3fb) })
                    .cursor_pointer()
                    .hover(|s| s.bg(hexa(0xffffff, 0.16)))
                    .tooltip(move |window, cx| {
                        Tooltip::new(t(lang, "Đặt lại 100% (0)", "Reset 100% (0)"))
                            .build(window, cx)
                    })
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        view_zr.update(cx, |this, cx| this.reset_zoom(cx));
                    })
                    .child(pct_label),
            );

            let view_zi = cx.entity().clone();
            tools = tools.child(lb_tool_btn(
                "lb-zoom-in",
                t(lang, "Phóng to (+)", "Zoom in (+)"),
                IconKind::ZoomIn,
                None,
                move |_, cx| {
                    view_zi.update(cx, |this, cx| this.zoom_by(BUTTON_FACTOR, cx));
                },
            ));
        }

        if !is_video {
            tools = tools.child(lb_tool_sep());

            let view_rot = cx.entity().clone();
            tools = tools.child(lb_tool_btn(
                "lb-rotate",
                t(lang, "Xoay 90° (R)", "Rotate 90° (R)"),
                IconKind::RotateCw,
                None,
                move |_, cx| {
                    view_rot.update(cx, |this, cx| this.rotate_current(cx));
                },
            ));

            let st_copy = self.store.clone();
            let url_copy = url.clone();
            tools = tools.child(lb_tool_btn(
                "lb-copy-img",
                t(lang, "Sao chép hình ảnh (Ctrl+C)", "Copy image (Ctrl+C)"),
                IconKind::Copy,
                None,
                move |_, cx| {
                    chat_actions::copy_image_url_now(st_copy.clone(), url_copy.clone(), rot, cx);
                },
            ));

            if self.store.read(cx).shell_settings.ocr_enabled {
                let view_ocr = cx.entity().clone();
                tools = tools.child(lb_tool_btn(
                    "lb-ocr-tool",
                    t(lang, "Đọc chữ từ ảnh (OCR)", "Read text from image (OCR)"),
                    IconKind::ScanText,
                    None,
                    move |_, cx| {
                        view_ocr.update(cx, |this, cx| {
                            if this.ocr_popup.is_open() {
                                this.close_ocr_popup();
                            } else {
                                this.ocr_pending_run = true;
                            }
                            cx.notify();
                        });
                    },
                ));
            }
        }

        tools = tools.child(lb_tool_sep());

        // Lưu vào Cloud (ưu tiên chuyển tiếp tin gốc giống chuột phải ở chat để giữ preview ảnh/video)
        let st_cloud = self.store.clone();
        let url_cloud = url.clone();
        let tid_cloud = item.thread_id.clone();
        let mid_cloud = item.msg_id.clone();
        let cid_cloud = item.cli_id.clone();
        let kind_hint = if is_video { "video" } else { "image" };
        tools = tools.child(lb_tool_btn(
            "lb-save-cloud",
            t(lang, "Lưu vào My Documents", "Save to My Documents"),
            IconKind::Cloud,
            None,
            move |_, cx| {
                let name = m::file_name_hint(kind_hint, "", &url_cloud);
                chat_actions::save_media_item_to_cloud_now(
                    st_cloud.clone(),
                    tid_cloud.clone(),
                    mid_cloud.clone(),
                    cid_cloud.clone(),
                    url_cloud.clone(),
                    name,
                    cx,
                );
            },
        ));

        // Tải về máy
        let st_dl = self.store.clone();
        let url_dl = url.clone();
        tools = tools.child(lb_tool_btn(
            "lb-download",
            t(lang, "Tải về máy", "Download"),
            IconKind::Download,
            None,
            move |_, cx| {
                let name = m::file_name_hint(kind_hint, "", &url_dl);
                if is_video {
                    chat_actions::open_or_download_file(st_dl.clone(), url_dl.clone(), name, String::new(), false, cx);
                } else {
                    chat_actions::download_file_save_as(st_dl.clone(), url_dl.clone(), name, cx);
                }
            },
        ));

        // Mở ngoài (chỉ hiển thị cho URL http/https; ảnh data:image/... offline không có link ngoài)
        if !url.trim_start().starts_with("data:") {
            let url_ext = url.clone();
            tools = tools.child(lb_tool_btn(
                "lb-open-ext",
                t(lang, "Mở bằng ứng dụng ngoài", "Open externally"),
                IconKind::ExternalLink,
                None,
                move |_, _| {
                    crate::app::open_external(&url_ext);
                },
            ));
        }

        // Nút đóng tròn tách riêng góc trên-phải
        let view_close = cx.entity().clone();
        let close_pill = div()
            .id("lb-close")
            .size(px(36.0))
            .rounded_full()
            .bg(glass_bg)
            .border_1()
            .border_color(glass_border)
            .shadow_lg()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(|s| {
                s.bg(hexa(0xf05d67, 0.28))
                    .border_color(hexa(0xf05d67, 0.55))
            })
            .tooltip(move |window, cx| Tooltip::new(t(lang, "Đóng (Esc)", "Close (Esc)")).build(window, cx))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                view_close.update(cx, |this, cx| this.close(cx));
            })
            .child(icon(IconKind::Close, 16.0, hex(0xeef3fb)));

        let counter_text = if multi {
            format!("{} / {}", index + 1, total)
        } else if is_video {
            t(lang, "Video", "Video").to_string()
        } else {
            t(lang, "Ảnh", "Photo").to_string()
        };

        let left_badge = div()
            .id("lb-left-badge")
            .h(px(36.0))
            .px(px(12.0))
            .rounded_full()
            .bg(glass_bg)
            .border_1()
            .border_color(glass_border)
            .shadow_lg()
            .flex()
            .items_center()
            .gap(px(8.0))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(icon(
                if is_video { IconKind::Video } else { IconKind::Image },
                14.5,
                pal.accent_fg,
            ))
            .child(
                div()
                    .text_size(px(12.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hex(0xeef3fb))
                    .whitespace_nowrap()
                    .child(counter_text),
            )
            .when(rot != 0, |el| {
                el.child(
                    div()
                        .px(px(6.5))
                        .py(px(1.5))
                        .rounded_full()
                        .bg(pal.accent_soft)
                        .border_1()
                        .border_color(pal.accent_border)
                        .text_size(px(10.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.accent_fg)
                        .child(format!("{rot}°")),
                )
            });

        let top_bar = div()
            .id("lb-top-bar")
            .w_full()
            .h(px(top_bar_h))
            .px(px(18.0))
            .pt(px(10.0))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .child(left_badge)
            .child(tools)
            .child(close_pill);

        // --- Sân khấu chính (Ảnh hoặc Trình phát Video trực tiếp đa nền tảng) ---
        let (stage_inner, video_ctrl_bar): (AnyElement, Option<AnyElement>) = if is_video {
            let snap = self.video_player.snapshot();
            let poster_img = if snap.frame.is_none() && !thumb.is_empty() {
                request_lb_image(&self.store, &thumb, 960, 0, cx)
            } else {
                None
            };
            let avail_w = stage_w;
            let avail_h = stage_h;
            // Tính khung hình vừa khít tỷ lệ thật của video để phóng to tối đa theo màn xem
            // (cả video ngang 16:9 lẫn video dọc 9:16), thanh điều khiển gắn sát dải ảnh nhỏ bên dưới.
            let (vid_w, vid_h) = if snap.width > 0 && snap.height > 0 {
                let fw = snap.width as f32;
                let fh = snap.height as f32;
                let scale = (avail_w / fw).min(avail_h / fh);
                (
                    (fw * scale).round().max(220.0).min(avail_w),
                    (fh * scale).round().max(220.0).min(avail_h),
                )
            } else {
                (avail_w, avail_h)
            };
            let fit_w = (vid_w * zoom_val as f32).max(1.0);
            let fit_h = (vid_h * zoom_val as f32).max(1.0);
            let progress = if snap.duration > 0.0 {
                (snap.position / snap.duration).clamp(0.0, 1.0) as f32
            } else {
                0.0
            };

            let view_toggle = cx.entity().clone();
            let view_btn_play = cx.entity().clone();
            let view_mute = cx.entity().clone();
            let view_fs = cx.entity().clone();
            let view_seek_back = cx.entity().clone();
            let view_seek_fwd = cx.entity().clone();
            let url_browser = url.clone();
            let st_sys = self.store.clone();
            let url_sys = url.clone();
            let cur_pos = snap.position;
            let total_dur = snap.duration;

            let display_frame = snap.frame.or(poster_img);
            let vid_radius = if vid_fs || zoom_val > 1.01 { 0.0 } else { 12.0 };
            let mut canvas = div()
                .id("lb-video-canvas")
                .relative()
                .w(px(fit_w))
                .h(px(fit_h))
                .rounded(px(vid_radius))
                .overflow_hidden()
                .bg(hex(0x06090f))
                .border_1()
                .border_color(hexa(0xffffff, if vid_fs || zoom_val > 1.01 { 0.0 } else { 0.14 }))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, ev: &MouseDownEvent, _, _| {
                        this.down_on_media = true;
                        this.video_down_pos = Some((
                            logical(ev.position.x) as f64,
                            logical(ev.position.y) as f64,
                        ));
                    }),
                )
                .on_click(move |ev, _, cx| {
                    cx.stop_propagation();
                    let click_x = logical(ev.position().x) as f64;
                    let click_y = logical(ev.position().y) as f64;
                    let clicks = ev.click_count();
                    view_toggle.update(cx, |this, cx| {
                        let dragged = this.video_down_pos.take().is_some_and(|(x0, y0)| {
                            (click_x - x0).hypot(click_y - y0) > 5.0
                        });
                        if dragged {
                            return;
                        }
                        if clicks <= 2 {
                            this.video_player.toggle_play();
                            cx.notify();
                        }
                    });
                });

            if let Some(arc_img) = display_frame {
                canvas = canvas.child(
                    img(ImageSource::Render(arc_img))
                        .size_full()
                        .rounded(px(vid_radius))
                        .object_fit(ObjectFit::Contain),
                );
            } else {
                canvas = canvas.child(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(10.0))
                        .child(icon(IconKind::Video, 36.0, pal.accent_fg))
                        .child(
                            div()
                                .text_size(px(13.0))
                                .text_color(hex(0xbcc7d9))
                                .child(if snap.loading {
                                    t(lang, "Đang tải video…", "Loading video…")
                                } else {
                                    t(lang, "Video đính kèm", "Video attachment")
                                }),
                        ),
                );
            }

            // Lớp phủ Play / Loading / Lỗi ngay giữa khung video
            if let Some(err) = snap.error.as_ref() {
                let st_retry = self.store.clone();
                let this_lb = cx.entity();
                let url_retry = self.video_url.clone();
                canvas = canvas.child(
                    div()
                        .absolute()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(8.0))
                        .px(px(16.0))
                        .py(px(10.0))
                        .rounded(px(10.0))
                        .bg(hexa(0x080c14, 0.86))
                        .border_1()
                        .border_color(hexa(0xf05d67, 0.45))
                        .text_size(px(12.5))
                        .text_color(hex(0xffb8be))
                        .child(err.clone())
                        // #84: nút "Tải lại" — xoá cache hỏng + tải lại từ CDN rồi phát lại ngay
                        .child(
                            div()
                                .id("video-retry-btn")
                                .px(px(12.0))
                                .py(px(5.0))
                                .rounded(px(8.0))
                                .bg(hexa(0xf05d67, 0.18))
                                .border_1()
                                .border_color(hexa(0xf05d67, 0.55))
                                .text_color(hex(0xffe2e4))
                                .cursor_pointer()
                                .hover(|s| s.bg(hexa(0xf05d67, 0.32)))
                                .child(t(lang, "Tải lại", "Redownload"))
                                .on_click(move |_, _, cx| {
                                    let st = st_retry.clone();
                                    let this = this_lb.clone();
                                    let url_dl = url_retry.clone();
                                    let url_play = url_retry.clone();
                                    // #0110: dừng pipeline ffmpeg + nhả file cache TRƯỚC khi
                                    // xoá (Windows khoá file đang phát) và hiện trạng thái tải lại.
                                    let _ = this.update(cx, |lb, _| {
                                        lb.video_player.stop();
                                        lb.video_player.set_loading(true);
                                    });
                                    cx.spawn(async move |cx: &mut AsyncApp| {
                                        // Hint tên file thực tế — path URL Zalo kiểu `/download?...`
                                        // không có đuôi, hint rỗng làm sanitize_download_name trả rỗng → retry fail.
                                        let hint = m::file_name_hint("video", "", &url_dl);
                                        let res = spawn_bg(async move {
                                            api::redownload_media(&url_dl, &hint).await
                                        })
                                        .await
                                        .map_err(|e| e.to_string())
                                        .and_then(|r| r);
                                        match res {
                                            Err(e) => {
                                                let _ = this.update(cx, |lb, _| {
                                                    // Chỉ gắn lỗi lại nếu vẫn đang xem đúng video này;
                                                    // user đã chuyển media/đóng lightbox thì không phá state mới.
                                                    if lb.video_url == url_play {
                                                        lb.video_player.set_error(e.clone());
                                                    }
                                                });
                                                let _ = st.update(cx, |s, cx| {
                                                    s.show_toast(e, true, cx);
                                                });
                                            }
                                            Ok(_) => {
                                                let _ = this.update(cx, |lb, cx| {
                                                    // #0110: lightbox đã đóng (`video_url` rỗng) hoặc
                                                    // user chuyển sang media khác trong lúc tải →
                                                    // không phát lại video cũ khi cửa sổ đã ẩn.
                                                    if lb.video_url != url_play {
                                                        return;
                                                    }
                                                    lb.video_player.stop();
                                                    lb.start_video_for_url(url_play, cx);
                                                });
                                            }
                                        }
                                    })
                                    .detach();
                                }),
                        ),
                );
            } else if snap.loading {
                canvas = canvas.child(
                    div()
                        .absolute()
                        .px(px(14.0))
                        .py(px(7.0))
                        .rounded_full()
                        .bg(hexa(0x080c14, 0.78))
                        .border_1()
                        .border_color(hexa(0xffffff, 0.16))
                        .text_size(px(12.0))
                        .text_color(hex(0xeef3fb))
                        .child(t(lang, "Đang tải & giải mã video…", "Buffering video…")),
                );
            } else if !snap.playing {
                canvas = canvas.child(
                    div()
                        .absolute()
                        .size(px(64.0))
                        .rounded_full()
                        .bg(hexa(0x000000, 0.62))
                        .border_2()
                        .border_color(hexa(0xffffff, 0.82))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon(
                            if snap.ended {
                                IconKind::Refresh
                            } else {
                                IconKind::Play
                            },
                            28.0,
                            hex(0xffffff),
                        )),
                );
            }

            // Thanh điều khiển trực tiếp (Play/Pause · -5s/+5s · Thanh tiến trình tua được · Thời lượng · Mute · Phóng to · Tải · Mở ngoài)
            let bar_w = if vid_fs {
                (avail_w * 0.92).clamp(420.0, 980.0)
            } else {
                avail_w.min(860.0).max(420.0).min(avail_w)
            };
            let mut seek_segments = div()
                .flex_1()
                .h(px(22.0))
                .flex()
                .items_center()
                .relative();
            // Chia 24 vùng bấm nhanh trên thanh tiến trình để tua chính xác bằng 1 click mà không cần đo toạ độ tuyệt đối
            let mut hit_row = div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .bottom_0()
                .flex()
                .items_center();
            for step_i in 0..24usize {
                let view_sk = cx.entity().clone();
                let frac = (step_i as f64 + 0.5) / 24.0;
                hit_row = hit_row.child(
                    div()
                        .id(SharedString::from(format!("lb-vseek-{step_i}")))
                        .flex_1()
                        .h_full()
                        .cursor_pointer()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            if total_dur > 0.0 {
                                view_sk.update(cx, |this, cx| {
                                    this.video_player.seek(total_dur * frac);
                                    cx.notify();
                                });
                            }
                        }),
                );
            }
            seek_segments = seek_segments
                .child(
                    div()
                        .w_full()
                        .h(px(5.0))
                        .rounded_full()
                        .bg(hexa(0xffffff, 0.22))
                        .overflow_hidden()
                        .child(
                            div()
                                .h_full()
                                .w(relative(progress))
                                .rounded_full()
                                .bg(pal.accent),
                        ),
                )
                .child(hit_row);

            let time_txt = if total_dur > 0.0 {
                format!(
                    "{} / {}",
                    fmt_video_time(cur_pos),
                    fmt_video_time(total_dur)
                )
            } else {
                fmt_video_time(cur_pos)
            };

            let ctrl_bar = div()
                .id("lb-video-ctrl-bar")
                .w(px(bar_w))
                .px(px(14.0))
                .py(px(8.0))
                .rounded(px(16.0))
                .bg(glass_bg)
                .border_1()
                .border_color(glass_border)
                .shadow_lg()
                .flex()
                .items_center()
                .gap(px(8.0))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .id("lb-vplay-btn")
                        .size(px(32.0))
                        .rounded_full()
                        .bg(pal.accent)
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(move |s| s.bg(pal.accent2))
                        .on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            view_btn_play.update(cx, |this, cx| {
                                this.video_player.toggle_play();
                                cx.notify();
                            });
                        })
                        .child(icon(
                            if snap.playing {
                                IconKind::Pause
                            } else if snap.ended {
                                IconKind::Refresh
                            } else {
                                IconKind::Play
                            },
                            15.0,
                            pal.accent_ink,
                        )),
                )
                .child(
                    div()
                        .id("lb-vback-5s")
                        .px(px(7.0))
                        .py(px(4.0))
                        .rounded(px(7.0))
                        .bg(hexa(0xffffff, 0.08))
                        .text_size(px(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(hex(0xdbe6f6))
                        .cursor_pointer()
                        .hover(|s| s.bg(hexa(0xffffff, 0.16)))
                        .on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            view_seek_back.update(cx, |this, cx| {
                                this.video_player.seek((cur_pos - 5.0).max(0.0));
                                cx.notify();
                            });
                        })
                        .child("-5s"),
                )
                .child(
                    div()
                        .id("lb-vfwd-5s")
                        .px(px(7.0))
                        .py(px(4.0))
                        .rounded(px(7.0))
                        .bg(hexa(0xffffff, 0.08))
                        .text_size(px(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(hex(0xdbe6f6))
                        .cursor_pointer()
                        .hover(|s| s.bg(hexa(0xffffff, 0.16)))
                        .on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            view_seek_fwd.update(cx, |this, cx| {
                                this.video_player.seek(cur_pos + 5.0);
                                cx.notify();
                            });
                        })
                        .child("+5s"),
                )
                .child(seek_segments)
                .child(
                    div()
                        .text_size(px(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(hex(0xcbd5e1))
                        .whitespace_nowrap()
                        .child(time_txt),
                )
                .child(
                    div()
                        .id("lb-vmute-btn")
                        .size(px(30.0))
                        .rounded(px(8.0))
                        .bg(hexa(0xffffff, 0.08))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(|s| s.bg(hexa(0xffffff, 0.18)))
                        .on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            view_mute.update(cx, |this, cx| {
                                this.video_player.toggle_mute();
                                cx.notify();
                            });
                        })
                        .child(icon(
                            if snap.muted {
                                IconKind::VolumeOff
                            } else {
                                IconKind::Volume
                            },
                            15.0,
                            hex(0xeef3fb),
                        )),
                )
                .child(
                    div()
                        .id("lb-vfullscreen-btn")
                        .size(px(30.0))
                        .rounded(px(8.0))
                        .bg(if vid_fs {
                            pal.accent_soft
                        } else {
                            hexa(0xffffff, 0.08)
                        })
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(|s| s.bg(hexa(0xffffff, 0.18)))
                        .tooltip(move |window, cx| {
                            Tooltip::new(if vid_fs {
                                t(lang, "Thu nhỏ video (F / Esc)", "Exit fullscreen (F / Esc)")
                            } else {
                                t(lang, "Phóng to toàn màn hình (F)", "Fullscreen (F)")
                            })
                            .build(window, cx)
                        })
                        .on_click(move |_, window, cx| {
                            cx.stop_propagation();
                            view_fs.update(cx, |this, cx| {
                                this.video_fullscreen = !this.video_fullscreen;
                                window.toggle_fullscreen();
                                cx.notify();
                            });
                        })
                        .child(icon(
                            if vid_fs {
                                IconKind::Minimize
                            } else {
                                IconKind::Maximize
                            },
                            15.0,
                            hex(0xeef3fb),
                        )),
                )
                .child(
                    div()
                        .id("lb-video-open-sys")
                        .size(px(30.0))
                        .rounded(px(8.0))
                        .bg(hexa(0xffffff, 0.08))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(|s| s.bg(hexa(0xffffff, 0.18)))
                        .on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            let name = m::file_name_hint("video", "", &url_sys);
                            chat_actions::open_or_download_file(
                                st_sys.clone(),
                                url_sys.clone(),
                                name,
                                String::new(),
                                true,
                                cx,
                            );
                        })
                        .child(icon(IconKind::Download, 14.0, hex(0xeef3fb))),
                )
                .child(
                    div()
                        .id("lb-video-open-ext")
                        .size(px(30.0))
                        .rounded(px(8.0))
                        .bg(hexa(0xffffff, 0.08))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(|s| s.bg(hexa(0xffffff, 0.18)))
                        .on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            crate::app::open_external(&url_browser);
                        })
                        .child(icon(IconKind::ExternalLink, 14.0, hex(0xeef3fb))),
                );

            let video_stage = div()
                .id("lb-video-stage")
                .relative()
                .w(px(stage_w))
                .h(px(stage_h))
                .overflow_hidden()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .id("lb-video-box")
                        .relative()
                        .left(px(pan_x as f32))
                        .top(px(pan_y as f32))
                        .w(px(fit_w))
                        .h(px(fit_h))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(canvas),
                )
                .into_any_element();

            let docked_ctrl = div()
                .id("lb-video-ctrl-dock")
                .w_full()
                .flex()
                .items_center()
                .justify_center()
                .pt(px(4.0))
                .pb(px(if multi && !vid_fs { 2.0 } else { 10.0 }))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(ctrl_bar)
                .into_any_element();

            (video_stage, Some(docked_ctrl))
        } else {
            // Tải bản gốc 100% độ phân giải (`width = 0` → bucket `#orig`, KHÔNG downscale).
            // Trong lúc bản gốc đang giải mã (~20-80ms), hiện tức thì bản preview từ RAM cache
            // (nếu đã mở trong chat) kèm nhãn nhỏ "Đang tải bản gốc…" thay vì khung trống.
            let loaded_orig = request_lb_image(&self.store, &url, 0, rot, cx);
            let orig_failed = loaded_orig.is_none()
                && media_cache::is_in_fail_backoff(&url, 0, rot, false);
            let (display_img, loading_hd) = if let Some(img) = loaded_orig {
                (Some(img), false)
            } else {
                let preview = media_cache::get_cached(&url, 960, rot)
                    .or_else(|| {
                        if !thumb.is_empty() && thumb != url {
                            media_cache::get_cached(&thumb, 960, rot)
                        } else {
                            None
                        }
                    })
                    .or_else(|| media_cache::get_cached(&url, 160, rot))
                    .or_else(|| {
                        if !thumb.is_empty() {
                            media_cache::get_cached(&thumb, 160, rot)
                        } else {
                            None
                        }
                    });
                (preview, !orig_failed)
            };
            let photo_el = if let Some(arc_img) = display_img {
                let sz = arc_img.size(0);
                let nat_w = (sz.width.0 as f32).max(1.0);
                let nat_h = (sz.height.0 as f32).max(1.0);
                // Giới hạn hệ số phóng mặc định tối đa 2.0x khi đã nạp xong bản gốc để ảnh nhỏ
                // (như avatar 120–240px) không bị kéo giãn vỡ hạt; khi đang tải bản gốc tạm thời
                // vẫn cho preview fill đều khung để tránh giật kích thước khi ảnh HD về.
                let raw_fit = (stage_w / nat_w).min(stage_h / nat_h);
                let fit_scale = if loading_hd { raw_fit } else { raw_fit.min(2.0) };
                let fit_w = (nat_w * fit_scale * zoom_val as f32).max(1.0);
                let fit_h = (nat_h * fit_scale * zoom_val as f32).max(1.0);
                let img_radius = if zoom_val <= 1.01 { 14.0 } else { 0.0 };
                if !loading_hd {
                    self.maybe_ocr_detect_and_pending(arc_img.clone(), &slide_key, rot, &url, cx);
                }
                let ocr_overlays: Vec<AnyElement> = if !loading_hd && self.ocr_popup.show_bboxes {
                    match self.ocr_popup.result().cloned() {
                        Some(res) => {
                            let view_ent = cx.entity().clone();
                            let hl = self.ocr_popup.highlighted_line;
                            render_ocr_bbox_overlays(
                                &res.lines,
                                fit_w,
                                fit_h,
                                hl,
                                pal,
                                move |idx, text, cx| {
                                    view_ent.update(cx, |this, cx| {
                                        this.ocr_popup.highlighted_line = Some(idx);
                                        let txt = text.clone();
                                        let st = this.store.clone();
                                        cx.spawn(async move |weak, cx| {
                                            let ok = spawn_bg(async move {
                                                tokio::task::spawn_blocking(move || {
                                                    crate::app::copy_to_clipboard(&txt)
                                                })
                                                .await
                                                .unwrap_or(false)
                                            })
                                            .await
                                            .unwrap_or(false);
                                            let _ = cx.update(|cx| {
                                                st.update(cx, |s, cx| {
                                                    let lang = s.lang();
                                                    let m = if ok {
                                                        t(
                                                            lang,
                                                            "Đã sao chép dòng chữ OCR",
                                                            "Copied OCR line",
                                                        )
                                                    } else {
                                                        t(
                                                            lang,
                                                            "Không sao chép được dòng chữ",
                                                            "Could not copy the line",
                                                        )
                                                    };
                                                    s.show_toast(m.to_string(), !ok, cx);
                                                });
                                            });
                                            cx.background_executor()
                                                .timer(Duration::from_millis(1200))
                                                .await;
                                            let _ = weak.update(cx, |this, cx| {
                                                if this.ocr_popup.highlighted_line == Some(idx) {
                                                    this.ocr_popup.highlighted_line = None;
                                                    cx.notify();
                                                }
                                            });
                                        })
                                        .detach();
                                        cx.notify();
                                    });
                                },
                            )
                        }
                        None => Vec::new(),
                    }
                } else {
                    Vec::new()
                };
                div()
                    .relative()
                    .w(px(stage_w))
                    .h(px(stage_h))
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .id("lb-photo-box")
                            .relative()
                            .left(px(pan_x as f32))
                            .top(px(pan_y as f32))
                            .w(px(fit_w))
                            .h(px(fit_h))
                            .flex()
                            .items_center()
                            .justify_center()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, _| {
                                    this.down_on_media = true;
                                }),
                            )
                            .on_click(|_, _, cx| cx.stop_propagation())
                            .child(
                                img(ImageSource::Render(arc_img))
                                    .w(px(fit_w))
                                    .h(px(fit_h))
                                    .rounded(px(img_radius))
                                    .object_fit(ObjectFit::Contain),
                            )
                            .children(ocr_overlays),
                    )
                    .when(loading_hd, |el| {
                        el.child(
                            div()
                                .absolute()
                                .bottom(px(12.0))
                                .right(px(14.0))
                                .px(px(10.0))
                                .py(px(5.0))
                                .rounded_full()
                                .bg(hexa(0x0b1019, 0.78))
                                .border_1()
                                .border_color(hexa(0xffffff, 0.14))
                                .text_size(px(11.5))
                                .text_color(hex(0xdce6f5))
                                .child(t(lang, "Đang tải bản gốc HD…", "Loading HD original…")),
                        )
                    })
                    .into_any_element()
            } else {
                div()
                    .w(px(280.0))
                    .h(px(190.0))
                    .rounded(px(14.0))
                    .bg(hexa(0xffffff, 0.06))
                    .border_1()
                    .border_color(hexa(0xffffff, 0.12))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(10.0))
                    .child(icon(IconKind::Image, 30.0, hex(0x8a97ad)))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(hex(0x8a97ad))
                            .child(t(lang, "Đang tải ảnh…", "Loading photo…")),
                    )
                    .into_any_element()
            };
            (photo_el, None)
        };

        // Container sân khấu hỗ trợ cuộn chuột zoom, double-click zoom 2x, kéo pan và chuột phải mở menu giản lược.
        let st_rctx = self.store.clone();
        let rctx_url = url.clone();
        let rctx_thumb = thumb.clone();
        let rctx_tid = item.thread_id.clone();
        let rctx_mid = item.msg_id.clone();
        let rctx_cid = item.cli_id.clone();
        let rctx_ts = item.ts;
        let stage = div()
            .id("lb-stage")
            .relative()
            .flex_1()
            .w_full()
            .min_h(px(0.0))
            .flex()
            .items_center()
            .justify_center()
            .overflow_hidden()
            .on_mouse_down(MouseButton::Right, move |ev, _, cx| {
                cx.stop_propagation();
                let x = logical(ev.position.x) as f64;
                let y = logical(ev.position.y) as f64;
                let u = rctx_url.clone();
                let th = rctx_thumb.clone();
                let tid = rctx_tid.clone();
                let mid = rctx_mid.clone();
                let cid = rctx_cid.clone();
                st_rctx.update(cx, |s, cx| {
                    let eff_tid = if tid.is_empty() {
                        s.active.clone().unwrap_or_default()
                    } else {
                        tid
                    };
                    s.side_ctx = Some(SideCtxMenu {
                        target: SideCtxTarget::MediaItem {
                            kind: if is_video {
                                SideMediaKind::Video
                            } else {
                                SideMediaKind::Photo
                            },
                            url: u,
                            thumb: th,
                            title: String::new(),
                            local_path: String::new(),
                            thread_id: eff_tid,
                            msg_id: mid,
                            cli_id: cid,
                            ts: rctx_ts,
                            from_lightbox: true,
                        },
                        x,
                        y,
                    });
                    cx.notify();
                });
            })
            .on_scroll(cx.listener(move |this, ev: &ScrollEvent, _window, cx| {
                cx.stop_propagation();
                let dy = match ev.delta {
                    ScrollDelta::Lines(p) => p.y as f64,
                    ScrollDelta::Pixels(p) => f32::from(p.y) as f64,
                };
                if dy.abs() < f64::EPSILON {
                    return;
                }
                let factor = if dy > 0.0 {
                    WHEEL_FACTOR
                } else {
                    1.0 / WHEEL_FACTOR
                };
                this.zoom_by(factor, cx);
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, _window, cx| {
                    cx.stop_propagation();
                    let on_media = std::mem::take(&mut this.down_on_media);
                    let mx = logical(ev.position.x) as f64;
                    let my = logical(ev.position.y) as f64;
                    this.backdrop_down_pos = if !on_media && this.zoom <= 1.01 {
                        Some((mx, my))
                    } else {
                        None
                    };
                    if ev.click_count >= 2 {
                        this.backdrop_down_pos = None;
                        if this.zoom > 1.05 {
                            this.reset_zoom(cx);
                        } else {
                            this.zoom = 2.0;
                            cx.notify();
                        }
                        return;
                    }
                    if this.zoom > 1.01 {
                        this.pan_drag = Some((mx, my, this.pan_x, this.pan_y));
                    }
                }),
            )
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _window, cx| {
                let Some((sx, sy, tx0, ty0)) = this.pan_drag else {
                    return;
                };
                // Chỉ di chuyển khi người dùng ĐANG GIỮ chuột trái — thả chuột ở bất kỳ đâu là dừng ngay.
                if ev.pressed_button != Some(MouseButton::Left) {
                    this.pan_drag = None;
                    cx.notify();
                    return;
                }
                let mx = logical(ev.position.x) as f64;
                let my = logical(ev.position.y) as f64;
                this.pan_x = m::clamp_pan(tx0 + (mx - sx));
                this.pan_y = m::clamp_pan(ty0 + (my - sy));
                cx.notify();
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _ev: &MouseUpEvent, _window, cx| {
                    if this.pan_drag.is_some() {
                        this.pan_drag = None;
                        cx.notify();
                    }
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _ev: &MouseUpEvent, _window, cx| {
                    if this.pan_drag.is_some() {
                        this.pan_drag = None;
                        cx.notify();
                    }
                }),
            )
            .on_click(cx.listener(|this, ev: &gpui::ClickEvent, window, cx| {
                cx.stop_propagation();
                let down_pos = this.backdrop_down_pos.take();
                let is_clean_backdrop_click = down_pos.is_some_and(|(x0, y0)| {
                    let x1 = logical(ev.position().x) as f64;
                    let y1 = logical(ev.position().y) as f64;
                    (x1 - x0).abs() <= 6.0 && (y1 - y0).abs() <= 6.0
                });
                if !is_clean_backdrop_click {
                    return;
                }
                if this.video_fullscreen {
                    this.video_fullscreen = false;
                    if window.is_fullscreen() {
                        window.toggle_fullscreen();
                    }
                    cx.notify();
                } else if this.zoom <= 1.01 {
                    this.close(cx);
                }
            }))
            .child(stage_inner);

        // --- Mũi tên Prev / Next hai bên ---
        let mut stage_wrap = div()
            .relative()
            .flex_1()
            .w_full()
            .min_h(px(0.0))
            .flex()
            .items_center()
            .justify_center()
            .child(stage);

        if multi && !vid_fs {
            let can_prev = index > 0;
            let can_next = index + 1 < total;
            let view_prev = cx.entity().clone();
            let view_next = cx.entity().clone();

            stage_wrap = stage_wrap
                .child(
                    div()
                        .id("lb-prev")
                        .absolute()
                        .left(px(18.0))
                        .size(px(44.0))
                        .rounded_full()
                        .bg(if can_prev { glass_bg } else { hexa(0x0c1220, 0.36) })
                        .border_1()
                        .border_color(if can_prev { glass_border } else { hexa(0xffffff, 0.06) })
                        .shadow_lg()
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(can_prev, |el| {
                            el.cursor_pointer()
                                .hover(move |s| s.bg(pal.accent_soft).border_color(pal.accent_border))
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(move |_, _, cx| {
                                    cx.stop_propagation();
                                    view_prev.update(cx, |this, cx| this.step(-1, cx));
                                })
                        })
                        .opacity(if can_prev { 1.0 } else { 0.32 })
                        .child(icon(IconKind::ChevronLeft, 20.0, hex(0xeef3fb))),
                )
                .child(
                    div()
                        .id("lb-next")
                        .absolute()
                        .right(px(18.0))
                        .size(px(44.0))
                        .rounded_full()
                        .bg(if can_next { glass_bg } else { hexa(0x0c1220, 0.36) })
                        .border_1()
                        .border_color(if can_next { glass_border } else { hexa(0xffffff, 0.06) })
                        .shadow_lg()
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(can_next, |el| {
                            el.cursor_pointer()
                                .hover(move |s| s.bg(pal.accent_soft).border_color(pal.accent_border))
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(move |_, _, cx| {
                                    cx.stop_propagation();
                                    view_next.update(cx, |this, cx| this.step(1, cx));
                                })
                        })
                        .opacity(if can_next { 1.0 } else { 0.32 })
                        .child(icon(IconKind::ChevronRight, 20.0, hex(0xeef3fb))),
                );
        }

        // --- Thanh cảm xúc dùng chung (pill tổng số + nút thả nhanh + mở popup chung đồng bộ realtime) ---
        // Dùng chỉ mục đệm O(1) theo `slide_key` để tránh quét tuyến tính `s.messages` 30 lần/giây khi phát video.
        let matched_msg: Option<(usize, api::Message)> = if vid_fs {
            None
        } else {
            let matches_item = |msg: &api::Message| -> bool {
                if (!item.msg_id.is_empty() && msg.id == item.msg_id)
                    || (!item.cli_id.is_empty() && msg.cli_id == item.cli_id)
                {
                    return true;
                }
                msg.attachment.as_ref().is_some_and(|a| {
                    (!item.url.is_empty()
                        && (a.url == item.url || a.href == item.url || a.thumb == item.url))
                        || (!item.thumb.is_empty()
                            && (a.thumb == item.thumb || a.url == item.thumb))
                })
            };
            let s = self.store.read(cx);
            let cached_idx = self
                .cached_matched_msg_idx
                .as_ref()
                .filter(|(k, _)| k == &self.last_slide_key)
                .map(|(_, idx)| *idx);
            let resolved_idx = match cached_idx {
                Some(Some(i)) if s.messages.get(i).is_some_and(matches_item) => Some(i),
                Some(None) => None,
                _ => {
                    let found_idx = if !item.msg_id.is_empty() || !item.cli_id.is_empty() {
                        s.messages.iter().position(|msg| {
                            (!item.msg_id.is_empty() && msg.id == item.msg_id)
                                || (!item.cli_id.is_empty() && msg.cli_id == item.cli_id)
                        })
                    } else {
                        None
                    }
                    .or_else(|| {
                        s.messages.iter().rposition(|msg| {
                            msg.attachment.as_ref().is_some_and(|a| {
                                (!item.url.is_empty()
                                    && (a.url == item.url
                                        || a.href == item.url
                                        || a.thumb == item.url))
                                    || (!item.thumb.is_empty()
                                        && (a.thumb == item.thumb || a.url == item.thumb))
                            })
                        })
                    });
                    self.cached_matched_msg_idx = Some((self.last_slide_key.clone(), found_idx));
                    found_idx
                }
            };
            resolved_idx.and_then(|i| s.messages.get(i).map(|msg| (i, msg.clone())))
        };

        if !vid_fs {
            if let Some((msg_idx, msg)) = matched_msg {
                let lb_pal = palette("dark");
                let can_react = crate::reaction::can_send_reaction(&msg);
                let pills_opt =
                    rx_ui::render_reaction_pills(&self.store, msg_idx, &msg, true, lb_pal, cx);
                let bursts_opt = rx_ui::render_heart_bursts(&self.store, &msg, lb_pal, cx);

                if pills_opt.is_some() || can_react {
                    let st_pick = self.store.clone();
                    let mut rx_dock = div()
                        .id("lb-react-dock")
                        .relative()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .px(px(10.0))
                        .py(px(6.0))
                        .rounded_full()
                        .bg(hexa(0x0b1220, 0.78))
                        .border_1()
                        .border_color(hexa(0xffffff, 0.16))
                        .shadow_lg()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(|_, _, cx| cx.stop_propagation());

                    if let Some((pills_el, _)) = pills_opt {
                        rx_dock = rx_dock.child(pills_el);
                    }
                    if can_react {
                        rx_dock = rx_dock.child(
                            div()
                                .id(SharedString::from(format!("lb-react-more-{msg_idx}")))
                                .size(px(26.0))
                                .rounded_full()
                                .bg(hexa(0xffffff, 0.10))
                                .border_1()
                                .border_color(hexa(0xffffff, 0.16))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .hover(|s| s.bg(hexa(0xffffff, 0.22)))
                                .tooltip(move |window, cx| {
                                    Tooltip::new(t(lang, "Chọn cảm xúc", "Choose reaction"))
                                        .build(window, cx)
                                })
                                .on_mouse_down(MouseButton::Left, move |ev, _, cx| {
                                    cx.stop_propagation();
                                    let x = f32::from(ev.position.x) as f64;
                                    let y = f32::from(ev.position.y) as f64;
                                    st_pick.update(cx, |s, cx| {
                                        let same = s.react_for == Some(msg_idx);
                                        s.close_popovers();
                                        if !same {
                                            s.react_at = (x, y);
                                            s.react_for = Some(msg_idx);
                                            s.react_more_open = false;
                                        }
                                        cx.notify();
                                    });
                                })
                                .child(icon(IconKind::Smile, 14.5, hex(0xe2e8f0))),
                        );
                    }
                    if let Some(bursts) = bursts_opt {
                        rx_dock = rx_dock.child(bursts);
                    }

                    stage_wrap = stage_wrap.child(
                        div()
                            .absolute()
                            .right(px(20.0))
                            .bottom(px(14.0))
                            .child(rx_dock),
                    );
                }
            }
        }

        // Corner pill "Đọc chữ" (on-demand) neo dưới thanh công cụ trên bên phải.
        let ocr_pill_el: Option<AnyElement> = if !is_video
            && self.store.read(cx).shell_settings.ocr_enabled
            && (self.store.read(cx).shell_settings.ocr_auto_detect_lightbox
                || self.ocr_has_text
                || self.ocr_popup.is_open())
        {
            let view_pill = cx.entity().clone();
            let pill_open = self.ocr_popup.is_open();
            let pill_gen = self.ocr_pill_gen;
            let pill = div()
                .id("lb-ocr-corner-pill")
                .absolute()
                .top(px(62.0))
                .right(px(16.0))
                .h(px(34.0))
                .px(px(12.0))
                .rounded_full()
                .bg(if pill_open { pal.accent_soft } else { pal.glass })
                .border_1()
                .border_color(if pill_open { pal.accent } else { pal.border_strong })
                .shadow_lg()
                .flex()
                .items_center()
                .gap(px(6.0))
                .cursor_pointer()
                .hover(|s| s.bg(pal.hover_subtle))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    view_pill.update(cx, |this, cx| {
                        if this.ocr_popup.is_open() {
                            this.close_ocr_popup();
                        } else {
                            this.ocr_pending_run = true;
                        }
                        cx.notify();
                    });
                })
                .child(icon(
                    IconKind::ScanText,
                    15.0,
                    if pill_open { pal.accent_fg } else { pal.accent },
                ))
                .child(
                    div()
                        .text_size(px(12.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text)
                        .child(t(lang, "Đọc chữ", "Read text").to_string()),
                );
            let el: AnyElement = if cx.reduce_motion() {
                pill.into_any_element()
            } else {
                pill.with_animation(
                    ("lb-ocr-corner-pill-anim", pill_gen),
                    gpui::Animation::new(Duration::from_millis(180))
                        .with_easing(gpui::ease_out_quint()),
                    |el, delta| el.opacity(delta).top(px(66.0 - 4.0 * delta)),
                )
                .into_any_element()
            };
            Some(el)
        } else {
            None
        };

        // Popup OCR nổi bên phải ảnh, ngay dưới corner pill (kẹp trong viewport).
        let ocr_popup_el: Option<AnyElement> = if !is_video && self.ocr_popup.is_open() {
            let pw = ocr_popup_width(vw);
            let (pop_x, pop_y) = compute_ocr_popup_anchor(
                vw - 16.0 - pw,
                106.0,
                pw,
                crate::ui::ocr_popup::OCR_POPUP_MAX_H,
                vw,
                vh,
            );
            Some(
                div()
                    .absolute()
                    .left(px(pop_x))
                    .top(px(pop_y))
                    .child(render_ocr_popup(
                        cx.entity().clone(),
                        &mut self.ocr_popup,
                        self.store.clone(),
                        pal,
                        lang,
                        window,
                        cx,
                        vw,
                        true,
                        |this, cx| {
                            this.close_ocr_popup();
                            cx.notify();
                        },
                        |this, cx| {
                            this.ocr_pending_run = true;
                            cx.notify();
                        },
                        |this, _window, cx| {
                            let Some(res) = this.ocr_popup.result().cloned() else {
                                return;
                            };
                            let text = res.full_text;
                            if text.trim().is_empty() {
                                return;
                            }
                            let lang = this.store.read(cx).lang();
                            this.store.update(cx, |s, cx| {
                                cx.emit(AppEvent::ComposerInsertText(text.clone()));
                                cx.emit(AppEvent::FocusComposer);
                                s.show_toast(
                                    t(lang, "Đã chèn chữ vào ô chat", "Inserted text into chat")
                                        .to_string(),
                                    false,
                                    cx,
                                );
                                cx.notify();
                            });
                            this.close_ocr_popup();
                            cx.notify();
                        },
                        |this, cx| {
                            this.ocr_popup.show_bboxes = !this.ocr_popup.show_bboxes;
                            cx.notify();
                        },
                        |this, cx| {
                            this.ocr_popup.waiting_model_download = true;
                            cx.notify();
                        },
                        |this, choice, cx| {
                            this.ocr_popup.lang_choice = choice;
                            match choice {
                                ocr::OcrLangChoice::Pack(p)
                                    if !ocr::is_pack_installed(p) =>
                                {
                                    this.ocr_popup.pending_download_pack = Some(p);
                                    this.ocr_popup
                                        .set_needs_download(p.download_size_mb());
                                }
                                _ => {
                                    this.ocr_popup.pending_download_pack = None;
                                    this.ocr_pending_run = true;
                                }
                            }
                            cx.notify();
                        },
                    ))
                    .into_any_element(),
            )
        } else {
            None
        };

        // --- Dải Filmstrip thumbnail bên dưới ---
        let mut root = div()
            .id("lb-root")
            .occlude()
            .track_focus(&self.focus_handle)
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .bottom_0()
            .bg(hexa(0x050810, 0.92))
            .flex()
            .flex_col()
            .on_key_down(cx.listener(Self::handle_key_down))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _ev: &MouseUpEvent, _window, cx| {
                    if this.pan_drag.is_some() {
                        this.pan_drag = None;
                        cx.notify();
                    }
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _ev: &MouseUpEvent, _window, cx| {
                    if this.pan_drag.is_some() {
                        this.pan_drag = None;
                        cx.notify();
                    }
                }),
            )
            .on_click(cx.listener(|this, _, window, cx| {
                cx.stop_propagation();
                if this.video_fullscreen {
                    this.video_fullscreen = false;
                    if window.is_fullscreen() {
                        window.toggle_fullscreen();
                    }
                    cx.notify();
                } else {
                    this.close(cx);
                }
            }))
            .when(!vid_fs, |el| el.child(top_bar))
            .child(stage_wrap)
            .when_some(video_ctrl_bar, |el, bar| el.child(bar))
            .when_some(ocr_pill_el, |el, p| el.child(p))
            .when_some(ocr_popup_el, |el, p| el.child(p));

        if multi && !vid_fs {
            let (win_start, win_end) = filmstrip_window(total, index, FILMSTRIP_WINDOW);
            let hidden_left = win_start;
            let hidden_right = total.saturating_sub(win_end);

            let mut strip_row = div()
                .id("lb-strip-row")
                .flex()
                .items_center()
                .justify_center()
                .gap(px(6.0))
                .px(px(10.0))
                .py(px(7.0))
                .rounded(px(15.0))
                .bg(glass_bg)
                .border_1()
                .border_color(glass_border)
                .shadow_lg()
                .max_w(px((vw - 36.0).max(160.0)))
                .overflow_x_scroll();

            if hidden_left > 0 {
                let view_ml = cx.entity().clone();
                let jump = -((FILMSTRIP_WINDOW as i64 / 2).max(1));
                strip_row = strip_row.child(
                    div()
                        .id("lb-strip-left")
                        .h(px(54.0))
                        .px(px(10.0))
                        .rounded(px(8.0))
                        .bg(hexa(0xffffff, 0.10))
                        .border_1()
                        .border_color(hexa(0xffffff, 0.14))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(11.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(hex(0xdbe4f5))
                        .cursor_pointer()
                        .hover(|s| s.bg(hexa(0xffffff, 0.18)))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            view_ml.update(cx, |this, cx| this.step(jump, cx));
                        })
                        .child(format!("‹ +{hidden_left}")),
                );
            }

            let filmstrip_entries: Vec<(usize, bool, String, u32)> = {
                let s = self.store.read(cx);
                if let Some(lb) = s.lightbox.as_ref() {
                    let end = win_end.min(lb.items.len());
                    let start = win_start.min(end);
                    (start..end)
                        .map(|i| {
                            let it = &lb.items[i];
                            let thumb_rot = if it.video {
                                0
                            } else {
                                m::rot_get(&s.media_rot, &it.url)
                            };
                            let thumb_src = if !it.thumb.is_empty() {
                                it.thumb.clone()
                            } else if !it.video {
                                it.url.clone()
                            } else {
                                String::new()
                            };
                            (i, it.video, thumb_src, thumb_rot)
                        })
                        .collect()
                } else {
                    Vec::new()
                }
            };

            for (i, is_vid_item, thumb_src, thumb_rot) in filmstrip_entries {
                let active = i == index;
                let thumb_img = if !thumb_src.is_empty() {
                    request_lb_image(&self.store, &thumb_src, 160, thumb_rot, cx)
                } else {
                    None
                };
                let view_t = cx.entity().clone();
                let mut cell = div()
                    .id(SharedString::from(format!("lb-thumb-{i}")))
                    .relative()
                    .size(px(52.0))
                    .flex_shrink_0()
                    .rounded(px(10.0))
                    .overflow_hidden()
                    .bg(hexa(0xffffff, 0.08))
                    .border_2()
                    .border_color(if active {
                        pal.accent
                    } else {
                        hexa(0xffffff, 0.10)
                    })
                    .opacity(if active { 1.0 } else { 0.58 })
                    .cursor_pointer()
                    .hover(|s| s.opacity(1.0))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        view_t.update(cx, |this, cx| this.jump_to_index(i, cx));
                    })
                    .flex()
                    .items_center()
                    .justify_center();

                if let Some(arc_t) = thumb_img {
                    cell = cell.child(
                        img(ImageSource::Render(arc_t))
                            .size(px(52.0))
                            .rounded(px(8.0))
                            .object_fit(ObjectFit::Cover),
                    );
                } else {
                    cell = cell.child(icon(
                        if is_vid_item {
                            IconKind::Play
                        } else {
                            IconKind::Image
                        },
                        18.0,
                        hex(0x94a3b8),
                    ));
                }

                if is_vid_item {
                    cell = cell.child(
                        div()
                            .absolute()
                            .inset_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                div()
                                    .size(px(24.0))
                                    .rounded_full()
                                    .bg(hexa(0x000000, 0.64))
                                    .border_1()
                                    .border_color(hexa(0xffffff, 0.82))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .pl(px(1.5))
                                    .child(icon(IconKind::Play, 11.0, hex(0xffffff))),
                            ),
                    );
                }

                strip_row = strip_row.child(cell);
            }

            if hidden_right > 0 {
                let view_mr = cx.entity().clone();
                let jump = (FILMSTRIP_WINDOW as i64 / 2).max(1);
                strip_row = strip_row.child(
                    div()
                        .id("lb-strip-right")
                        .h(px(54.0))
                        .px(px(10.0))
                        .rounded(px(8.0))
                        .bg(hexa(0xffffff, 0.10))
                        .border_1()
                        .border_color(hexa(0xffffff, 0.14))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(11.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(hex(0xdbe4f5))
                        .cursor_pointer()
                        .hover(|s| s.bg(hexa(0xffffff, 0.18)))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            view_mr.update(cx, |this, cx| this.step(jump, cx));
                        })
                        .child(format!("+{hidden_right} ›")),
                );
            }

            let strip_wrap = div()
                .id("lb-strip-wrap")
                .w_full()
                .h(px(strip_h))
                .pb(px(12.0))
                .flex()
                .items_center()
                .justify_center()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(strip_row);

            root = root.child(strip_wrap);
        }

        root.into_any_element()
    }
}

/// Hàm tiện ích dựng `LightboxView` ở tầng gốc của Shell.
pub fn render_lightbox(view: &Entity<LightboxView>) -> AnyElement {
    view.clone().into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{clamp_lb_zoom, filmstrip_window};

    #[test]
    fn filmstrip_window_centers_and_clamps_smoothly() {
        assert_eq!(filmstrip_window(0, 0, 15), (0, 0));
        assert_eq!(filmstrip_window(10, 4, 15), (0, 10));
        assert_eq!(filmstrip_window(129, 0, 15), (0, 15));
        assert_eq!(filmstrip_window(129, 8, 15), (1, 16));
        assert_eq!(filmstrip_window(129, 60, 15), (53, 68));
        assert_eq!(filmstrip_window(129, 128, 15), (114, 129));
    }

    #[test]
    fn clamp_lb_zoom_bounds_between_half_and_3x() {
        assert_eq!(clamp_lb_zoom(0.1), 0.5);
        assert_eq!(clamp_lb_zoom(1.25), 1.25);
        assert_eq!(clamp_lb_zoom(5.0), 3.0);
    }
}
