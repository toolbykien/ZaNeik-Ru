//! Cửa sổ popup thông báo tin nhắn riêng của ZaNeik (góc dưới-phải màn hình):
//! - Hoạt động độc lập ngay cả khi cửa sổ chính đang ẩn dưới khay hệ thống.
//! - Hiển thị nổi trên cùng (`HWND_TOPMOST` + `SWP_NOACTIVATE` trên Windows) mà
//!   không cướp focus bàn phím khi mới xuất hiện.
//! - Hỗ trợ nút **Mở chat**, nút đóng `×`, ô **Trả lời nhanh… (Enter để gửi)**
//!   và thanh tiến trình tự đóng mượt ở đáy (tạm dừng khi rê chuột hoặc đang gõ).

use std::cell::{Cell, RefCell};
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{
    App, AsyncApp, Bounds, Context, Entity, Focusable as _, FontWeight, ImageSource, MouseButton,
    ObjectFit, Point, Render, Subscription, Window, WindowBackgroundAppearance, WindowBounds,
    WindowDecorations, WindowHandle, WindowKind, WindowOptions, div, img, relative, size,
};
use gpui_component::Root;
use gpui_component::Sizable as _;
use gpui_component::input::{Input, InputEvent, InputState};

use crate::api;
use crate::app::{AppEvent, AppStore, CustomNotifyPopup, chat_actions, media_cache, spawn_bg};
use crate::i18n::t;
use crate::ui::common::render_avatar;
use crate::ui::icons::{IconKind, icon};
use crate::ui::theme::{hex, palette};
use crate::ui::zoom::px;

const POPUP_W: f32 = 376.0;
const POPUP_H: f32 = 172.0;
const AUTO_CLOSE_SECS: f32 = 7.0;
const NOTIFY_WIN_TITLE: &str = "ZaNeik Notify";

thread_local! {
    static NOTIFY_WIN: RefCell<Option<WindowHandle<Root>>> = const { RefCell::new(None) };
    static NOTIFY_VIEW: RefCell<Option<Entity<NotifyWindowView>>> = const { RefCell::new(None) };
    static NOTIFY_OPENING: Cell<bool> = const { Cell::new(false) };
    static NOTIFY_PENDING: RefCell<Option<CustomNotifyPopup>> = const { RefCell::new(None) };
}

/// Giữ cửa sổ popup thông báo nổi trên cùng mà không cướp focus bàn phím của ứng dụng đang dùng.
#[cfg(target_os = "windows")]
fn pin_notify_window_topmost() {
    use windows_sys::core::BOOL;
    use windows_sys::Win32::Foundation::{HWND, LPARAM};
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowTextW, GetWindowThreadProcessId, HWND_TOPMOST, IsWindowVisible,
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SetWindowPos,
    };

    struct FindCtx {
        pid: u32,
        found: HWND,
    }

    unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam as *mut FindCtx);
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid != ctx.pid || IsWindowVisible(hwnd) == 0 {
            return 1;
        }
        let mut buf = [0u16; 64];
        let len = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        if len > 0 {
            let title = String::from_utf16_lossy(&buf[..len as usize]);
            if title == NOTIFY_WIN_TITLE {
                ctx.found = hwnd;
                return 0;
            }
        }
        1
    }

    unsafe {
        let mut ctx = FindCtx {
            pid: GetCurrentProcessId(),
            found: core::ptr::null_mut(),
        };
        EnumWindows(Some(enum_cb), &mut ctx as *mut FindCtx as LPARAM);
        if !ctx.found.is_null() {
            SetWindowPos(
                ctx.found,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
    }
}

#[cfg(not(target_os = "windows"))]
fn pin_notify_window_topmost() {}

fn bottom_right_bounds(cx: &App) -> WindowBounds {
    let win_size = size(px(POPUP_W), px(POPUP_H));
    if let Some(display) = cx.primary_display() {
        let b = display.bounds();
        let x = b.origin.x + b.size.width - px(POPUP_W + 16.0);
        let y = b.origin.y + b.size.height - px(POPUP_H + 56.0);
        WindowBounds::Windowed(Bounds::new(Point::new(x, y), win_size))
    } else {
        WindowBounds::centered(None, win_size, cx)
    }
}

/// Hiển thị hoặc cập nhật cửa sổ popup thông báo riêng của ZaNeik.
pub fn show_custom_notification(
    store: Entity<AppStore>,
    popup: CustomNotifyPopup,
    cx: &mut App,
) {
    NOTIFY_PENDING.with(|c| *c.borrow_mut() = Some(popup.clone()));

    let existing_view = NOTIFY_VIEW.with(|c| c.borrow().clone());
    let existing_win = NOTIFY_WIN.with(|c| *c.borrow());
    if let (Some(wh), Some(view)) = (existing_win, existing_view) {
        let ok = wh.update(cx, |_, window, cx| {
            view.update(cx, |v, cx| v.set_popup(popup.clone(), window, cx));
        });
        if ok.is_ok() {
            pin_notify_window_topmost();
            return;
        }
        NOTIFY_WIN.with(|c| *c.borrow_mut() = None);
        NOTIFY_VIEW.with(|c| *c.borrow_mut() = None);
    }

    if NOTIFY_OPENING.with(|f| f.get()) {
        return;
    }
    NOTIFY_OPENING.with(|f| f.set(true));

    let options = WindowOptions {
        window_bounds: Some(bottom_right_bounds(cx)),
        titlebar: None,
        focus: false,
        show: true,
        kind: WindowKind::PopUp,
        is_movable: false,
        is_resizable: false,
        is_minimizable: false,
        window_background: WindowBackgroundAppearance::Transparent,
        window_decorations: Some(WindowDecorations::Client),
        app_id: Some("zaneik-notify".to_string()),
        ..Default::default()
    };

    let store_open = store.clone();
    let initial_popup = popup;
    let open_task = cx.open_window(options, move |window, cx| {
        window.set_window_title(NOTIFY_WIN_TITLE);
        window.on_window_should_close(cx, move |_window, _cx| {
            NOTIFY_WIN.with(|c| *c.borrow_mut() = None);
            NOTIFY_VIEW.with(|c| *c.borrow_mut() = None);
            NOTIFY_OPENING.with(|f| f.set(false));
            true
        });
        let view = cx.new(|cx| NotifyWindowView::new(store_open, initial_popup, window, cx));
        NOTIFY_VIEW.with(|c| *c.borrow_mut() = Some(view.clone()));
        cx.new(|cx| Root::new(view, window, cx))
    });

    cx.spawn(async move |cx: &mut AsyncApp| {
        let res = open_task.await;
        NOTIFY_OPENING.with(|f| f.set(false));
        if let Ok(wh) = res {
            NOTIFY_WIN.with(|c| *c.borrow_mut() = Some(wh));
            let _ = cx.update(|cx| {
                pin_notify_window_topmost();
                if let Some(latest) = NOTIFY_PENDING.with(|c| c.borrow().clone()) {
                    if let Some(view) = NOTIFY_VIEW.with(|c| c.borrow().clone()) {
                        let _ = wh.update(cx, |_, window, cx| {
                            view.update(cx, |v, cx| v.set_popup(latest, window, cx));
                        });
                    }
                }
            });
        }
    })
    .detach();
}

/// Đóng ngay cửa sổ popup thông báo riêng (vd khi đăng xuất hoặc khoá ứng dụng).
#[allow(dead_code)]
pub fn close_custom_notification(cx: &mut App) {
    NOTIFY_PENDING.with(|c| *c.borrow_mut() = None);
    let win = NOTIFY_WIN.with(|c| c.borrow_mut().take());
    NOTIFY_VIEW.with(|c| *c.borrow_mut() = None);
    if let Some(wh) = win {
        let _ = wh.update(cx, |_, window, _| window.remove_window());
    }
}

pub struct NotifyWindowView {
    store: Entity<AppStore>,
    popup: CustomNotifyPopup,
    reply_input: Entity<InputState>,
    hovered: bool,
    sending: bool,
    elapsed_secs: f32,
    last_tick: Instant,
    tick_scheduled: bool,
    closing: bool,
    _subs: Vec<Subscription>,
}

impl NotifyWindowView {
    fn new(
        store: Entity<AppStore>,
        popup: CustomNotifyPopup,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let lang = store.read(cx).lang();
        let ph = t(
            lang,
            "Trả lời nhanh… (Enter để gửi)",
            "Quick reply… (Enter to send)",
        );
        let reply_input = cx.new(|cx| InputState::new(window, cx).placeholder(ph));
        let sub = cx.subscribe_in(
            &reply_input,
            window,
            |this, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.send_quick_reply(window, cx);
                } else {
                    cx.notify();
                }
            },
        );
        let store_sub = cx.observe(&store, |_, _, cx| cx.notify());
        Self {
            store,
            popup,
            reply_input,
            hovered: false,
            sending: false,
            elapsed_secs: 0.0,
            last_tick: Instant::now(),
            tick_scheduled: false,
            closing: false,
            _subs: vec![sub, store_sub],
        }
    }

    fn set_popup(
        &mut self,
        popup: CustomNotifyPopup,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.popup.seq == popup.seq {
            return;
        }
        let same_thread = self.popup.thread_id == popup.thread_id;
        self.popup = popup;
        self.elapsed_secs = 0.0;
        self.last_tick = Instant::now();
        self.closing = false;
        if !same_thread {
            self.reply_input.update(cx, |inp, cx| {
                inp.set_value("", window, cx);
            });
        }
        cx.notify();
    }

    fn dismiss(&mut self, window: &mut Window) {
        if self.closing {
            return;
        }
        self.closing = true;
        NOTIFY_WIN.with(|c| *c.borrow_mut() = None);
        NOTIFY_VIEW.with(|c| *c.borrow_mut() = None);
        window.remove_window();
    }

    fn open_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let tid = self.popup.thread_id.clone();
        self.store.update(cx, |s, cx| {
            s.close_overlay_modals();
            s.rail_tab = 0;
            cx.emit(AppEvent::FocusMainWindow);
            cx.notify();
        });
        if !tid.trim().is_empty() {
            chat_actions::select_thread(self.store.clone(), tid, cx);
        }
        self.dismiss(window);
    }

    fn send_quick_reply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sending {
            return;
        }
        let text = self.reply_input.read(cx).value().trim().to_string();
        if text.is_empty() {
            return;
        }
        let tid = self.popup.thread_id.clone();
        if tid.trim().is_empty() {
            return;
        }
        self.sending = true;
        self.reply_input.update(cx, |inp, cx| {
            inp.set_value("", window, cx);
        });
        let store = self.store.clone();
        cx.spawn(async move |_, cx: &mut AsyncApp| {
            let res = spawn_bg(async move { api::send_text(&tid, &text).await }).await;
            if let Ok(Err(err)) = res {
                let _ = store.update(cx, |s, cx| {
                    let lang = s.lang();
                    s.show_toast(
                        if lang.is_en() {
                            format!("Quick reply failed: {err}")
                        } else {
                            format!("Gửi trả lời nhanh thất bại: {err}")
                        },
                        true,
                        cx,
                    );
                });
            }
        })
        .detach();
        self.dismiss(window);
    }
}

impl Render for NotifyWindowView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (lang, pal) = {
            let s = self.store.read(cx);
            (s.lang(), palette(&s.shell_settings.theme))
        };

        let has_draft = !self.reply_input.read(cx).value().trim().is_empty();
        let input_focused = self.reply_input.read(cx).focus_handle(cx).is_focused(window);
        let paused = self.hovered || has_draft || input_focused || self.sending;

        let now = Instant::now();
        let dt = now
            .saturating_duration_since(self.last_tick)
            .min(Duration::from_millis(120))
            .as_secs_f32();
        self.last_tick = now;

        if !paused && !self.closing {
            self.elapsed_secs = (self.elapsed_secs + dt).min(AUTO_CLOSE_SECS);
            if self.elapsed_secs >= AUTO_CLOSE_SECS {
                self.dismiss(window);
                return div().into_any_element();
            }
            if !self.tick_scheduled {
                self.tick_scheduled = true;
                cx.spawn(async move |this, cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis(33))
                        .await;
                    let _ = this.update(cx, |view, cx| {
                        view.tick_scheduled = false;
                        cx.notify();
                    });
                })
                .detach();
            }
        }

        let remaining_frac = (1.0 - (self.elapsed_secs / AUTO_CLOSE_SECS)).clamp(0.0, 1.0);
        let title = self.popup.title.clone();
        let body = self.popup.body.clone();
        let avatar_url = self.popup.avatar.clone();
        let can_send = has_draft && !self.sending;

        let logo_el: gpui::AnyElement = if let Some(logo) = media_cache::zaneik_logo() {
            img(ImageSource::Render(logo))
                .size(px(18.0))
                .rounded(px(5.0))
                .object_fit(ObjectFit::Cover)
                .flex_shrink_0()
                .into_any_element()
        } else {
            div()
                .size(px(18.0))
                .rounded(px(5.0))
                .bg(pal.accent)
                .flex()
                .items_center()
                .justify_center()
                .flex_shrink_0()
                .child(icon(IconKind::Bell, 11.0, pal.accent_ink))
                .into_any_element()
        };

        let header = div()
            .w_full()
            .px(px(14.0))
            .pt(px(10.0))
            .pb(px(8.0))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .flex()
                    .items_center()
                    .gap(px(7.0))
                    .child(logo_el)
                    .child(
                        div()
                            .text_size(px(12.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text)
                            .whitespace_nowrap()
                            .child("ZaNeik"),
                    )
                    .child(
                        div()
                            .size(px(3.0))
                            .rounded_full()
                            .bg(pal.faint)
                            .flex_shrink_0(),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.muted)
                            .whitespace_nowrap()
                            .truncate()
                            .child(t(lang, "Tin nhắn mới", "New message")),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .flex_shrink_0()
                    .child(
                        div()
                            .id("notify-open-chat")
                            .h(px(24.0))
                            .px(px(10.0))
                            .rounded_full()
                            .bg(pal.accent_soft)
                            .border_1()
                            .border_color(pal.accent_border)
                            .flex()
                            .items_center()
                            .gap(px(4.5))
                            .text_size(px(11.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.accent_fg)
                            .whitespace_nowrap()
                            .cursor_pointer()
                            .hover(move |s| s.bg(pal.accent).text_color(pal.accent_ink))
                            .on_click(cx.listener(|this, _, window, cx| {
                                cx.stop_propagation();
                                this.open_chat(window, cx);
                            }))
                            .child(t(lang, "Mở chat", "Open chat")),
                    )
                    .child(
                        div()
                            .id("notify-close-btn")
                            .size(px(24.0))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(move |s| s.bg(pal.surface3))
                            .on_click(cx.listener(|this, _, window, cx| {
                                cx.stop_propagation();
                                this.dismiss(window);
                            }))
                            .child(icon(IconKind::Close, 13.0, pal.muted)),
                    ),
            );

        let header_sep = div()
            .w_full()
            .px(px(14.0))
            .child(div().w_full().h(px(1.0)).bg(pal.line_soft));

        let avatar_box = div()
            .relative()
            .size(px(44.0))
            .flex_shrink_0()
            .child(render_avatar(
                &self.store,
                &avatar_url,
                &title,
                44.0,
                true,
                pal,
                cx,
            ));

        let body_row = div()
            .id("notify-body-click")
            .w_full()
            .flex_1()
            .px(px(14.0))
            .py(px(8.0))
            .flex()
            .items_center()
            .gap(px(12.0))
            .cursor_pointer()
            .on_click(cx.listener(|this, _, window, cx| {
                cx.stop_propagation();
                this.open_chat(window, cx);
            }))
            .child(avatar_box)
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .flex()
                    .flex_col()
                    .gap(px(2.5))
                    .child(
                        div()
                            .text_size(px(13.5))
                            .font_weight(FontWeight::BOLD)
                            .text_color(pal.text)
                            .whitespace_nowrap()
                            .truncate()
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(px(12.5))
                            .line_height(px(16.5))
                            .max_h(px(33.0))
                            .overflow_hidden()
                            .text_color(pal.text2)
                            .whitespace_normal()
                            .child(body),
                    ),
            );

        let reply_row = div()
            .w_full()
            .px(px(14.0))
            .pb(px(9.0))
            .flex()
            .items_center()
            .gap(px(8.0))
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                cx.stop_propagation();
                window.activate_window();
            })
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .child(Input::new(&self.reply_input).small()),
            )
            .child(
                div()
                    .id("notify-quick-send")
                    .h(px(28.0))
                    .px(px(12.0))
                    .rounded(px(8.0))
                    .bg(if can_send { pal.accent } else { pal.surface2 })
                    .border_1()
                    .border_color(if can_send { pal.accent } else { pal.border })
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(5.0))
                    .flex_shrink_0()
                    .text_size(px(12.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(if can_send { hex(0xffffff) } else { pal.muted })
                    .cursor_pointer()
                    .hover(move |s| {
                        s.bg(if can_send { pal.accent2 } else { pal.accent_soft })
                            .text_color(if can_send {
                                hex(0xffffff)
                            } else {
                                pal.accent_fg
                            })
                    })
                    .on_click(cx.listener(|this, _, window, cx| {
                        cx.stop_propagation();
                        this.send_quick_reply(window, cx);
                    }))
                    .child(icon(
                        IconKind::Send,
                        12.0,
                        if can_send { hex(0xffffff) } else { pal.muted },
                    ))
                    .child(t(lang, "Gửi", "Send")),
            );

        // Thanh đếm ngược đặt gọn bên trong lề và bo tròn hai đầu để không bao giờ
        // lòi ra ngoài bo góc 16px của khung thông báo.
        let progress_bar = div()
            .w_full()
            .px(px(14.0))
            .pb(px(8.0))
            .child(
                div()
                    .w_full()
                    .h(px(3.0))
                    .rounded_full()
                    .bg(pal.surface2)
                    .overflow_hidden()
                    .child(
                        div()
                            .h_full()
                            .w(relative(remaining_frac))
                            .rounded_full()
                            .bg(pal.accent),
                    ),
            );

        div()
            .id("zaneik-custom-notify-card")
            .w_full()
            .h_full()
            .rounded(px(16.0))
            .bg(pal.glass)
            .border_1()
            .border_color(pal.border_strong)
            .shadow_lg()
            .overflow_hidden()
            .flex()
            .flex_col()
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                this.hovered = *hovered;
                this.last_tick = Instant::now();
                cx.notify();
            }))
            .child(header)
            .child(header_sep)
            .child(body_row)
            .child(reply_row)
            .child(progress_bar)
            .into_any_element()
    }
}
