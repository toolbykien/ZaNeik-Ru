(() => {
  "use strict";

  const REPO_LATEST_JSON =
    "https://github.com/toolbykien/zaneik-ru/releases/latest/download/latest.json";
  const GITHUB_API_LATEST =
    "https://api.github.com/repos/toolbykien/zaneik-ru/releases/latest";
  const RELEASES_PAGE = "https://github.com/toolbykien/zaneik-ru/releases";

  const root = document.documentElement;

  // =========================================================================
  // 1. Live ZaNeik Signature Themes & Primary Accent (from src/ui/theme.rs)
  // =========================================================================
  const THEME_DEFAULT_ACCENT = {
    obsidian: "#0b7cff",
    light: "#0068ff",
    ocean: "#0ea5e9",
    oled: "#38bdf8",
    catppuccin: "#89b4fa",
    nord: "#88c0d0",
    emerald: "#10b981",
    amethyst: "#a855f7",
    sakura: "#db2777"
  };

  function hexToRgbTriplet(hex) {
    const clean = hex.replace("#", "");
    const num = parseInt(clean, 16);
    return [(num >> 16) & 255, (num >> 8) & 255, num & 255];
  }

  function relativeLuminance(r, g, b) {
    const lin = (c) => {
      const s = c / 255;
      return s <= 0.04045 ? s / 12.92 : Math.pow((s + 0.055) / 1.055, 2.4);
    };
    return 0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b);
  }

  function applyAccent(hex) {
    const [r, g, b] = hexToRgbTriplet(hex);
    const isLight =
      root.dataset.theme === "light" || root.dataset.theme === "sakura";
    const lum = relativeLuminance(r, g, b);

    root.style.setProperty("--accent", hex);
    root.style.setProperty("--accent-rgb", `${r}, ${g}, ${b}`);
    root.style.setProperty("--accent-ink", lum > 0.35 ? "#0b1220" : "#ffffff");
    root.style.setProperty(
      "--accent-fg",
      isLight
        ? hex
        : `rgb(${Math.min(255, r + 68)}, ${Math.min(255, g + 68)}, ${Math.min(255, b + 68)})`
    );

    document.querySelectorAll(".accent-dot").forEach((btn) => {
      btn.classList.toggle(
        "is-active",
        btn.dataset.accentHex?.toLowerCase() === hex.toLowerCase()
      );
    });
  }

  function applyTheme(themeId, keepAccent = false) {
    const id = THEME_DEFAULT_ACCENT[themeId] ? themeId : "obsidian";
    root.dataset.theme = id;

    let activeName = "Obsidian Dark";
    document.querySelectorAll(".theme-chip").forEach((btn) => {
      const active = btn.dataset.themeId === id;
      btn.classList.toggle("is-active", active);
      btn.setAttribute("aria-checked", String(active));
      if (active && btn.dataset.themeName) activeName = btn.dataset.themeName;
    });

    const themeLabel = document.getElementById("activeThemeLabel");
    if (themeLabel) themeLabel.textContent = activeName;

    const accent = keepAccent
      ? root.style.getPropertyValue("--accent").trim() || THEME_DEFAULT_ACCENT[id]
      : THEME_DEFAULT_ACCENT[id];
    applyAccent(accent);

    const metaTheme = document.querySelector('meta[name="theme-color"]');
    if (metaTheme) {
      const bg = getComputedStyle(root).getPropertyValue("--bg").trim();
      if (bg) metaTheme.setAttribute("content", bg);
    }
  }

  document.querySelectorAll(".theme-chip").forEach((btn) => {
    btn.addEventListener("click", () => {
      if (btn.dataset.themeId) applyTheme(btn.dataset.themeId, false);
    });
  });

  document.querySelectorAll(".accent-dot").forEach((btn) => {
    btn.addEventListener("click", () => {
      if (btn.dataset.accentHex) applyAccent(btn.dataset.accentHex);
    });
  });

  const quickThemeToggle = document.getElementById("quickThemeToggle");
  if (quickThemeToggle) {
    quickThemeToggle.addEventListener("click", () => {
      const isLight =
        root.dataset.theme === "light" || root.dataset.theme === "sakura";
      applyTheme(isLight ? "obsidian" : "light", false);
    });
  }

  // Mobile menu
  const mobileMenuBtn = document.getElementById("mobileMenuBtn");
  const mobileDrawer = document.getElementById("mobileDrawer");
  if (mobileMenuBtn && mobileDrawer) {
    mobileMenuBtn.addEventListener("click", () => {
      const isOpen = !mobileDrawer.hidden;
      mobileDrawer.hidden = isOpen;
      mobileMenuBtn.setAttribute("aria-expanded", String(!isOpen));
    });
    mobileDrawer.querySelectorAll("a").forEach((link) => {
      link.addEventListener("click", () => {
        mobileDrawer.hidden = true;
        mobileMenuBtn.setAttribute("aria-expanded", "false");
      });
    });
  }

  // =========================================================================
  // 2. Local OCR Engine Switcher
  // =========================================================================
  const OCR_ENGINES = {
    winlinux: {
      title: "PP-OCRv5 (tract-onnx) thuần Rust",
      badge: "Xác thực SHA-256",
      desc: "Tải theo nhu cầu 5 gói ngôn ngữ độc lập ngay trong Cài đặt, chạy hoàn toàn cục bộ trên máy bạn mà không gửi ảnh ra máy chủ ngoài.",
      langs: ["Việt / Anh", "Trung / Nhật", "Hàn Quốc", "Nga / Cyrillic", "Thái Lan"]
    },
    macos: {
      title: "Apple Vision (Tích hợp sẵn macOS)",
      badge: "0 MB tải thêm",
      desc: "Gọi trực tiếp framework Apple Vision gốc qua objc2-vision, tận dụng Neural Engine trên Apple Silicon để nhận diện chữ tức thì và không tốn dung lượng cài đặt.",
      langs: ["Tiếng Việt", "Tiếng Anh", "Đa ngôn ngữ hệ thống", "Neural Engine"]
    }
  };

  document.querySelectorAll(".ocr-tab").forEach((btn) => {
    btn.addEventListener("click", () => {
      const info = OCR_ENGINES[btn.dataset.ocrEngine];
      if (!info) return;

      document.querySelectorAll(".ocr-tab").forEach((t) => {
        const active = t === btn;
        t.classList.toggle("is-active", active);
        t.setAttribute("aria-selected", String(active));
      });

      const titleEl = document.getElementById("ocrEngineTitle");
      const badgeEl = document.getElementById("ocrEngineBadge");
      const descEl = document.getElementById("ocrEngineDesc");
      const pillsEl = document.getElementById("ocrLangPills");

      if (titleEl) titleEl.textContent = info.title;
      if (badgeEl) badgeEl.textContent = info.badge;
      if (descEl) descEl.textContent = info.desc;
      if (pillsEl) {
        pillsEl.innerHTML = "";
        info.langs.forEach((lang) => {
          const span = document.createElement("span");
          span.textContent = lang;
          pillsEl.appendChild(span);
        });
      }
    });
  });

  // Interactive Screenshot Toolbar & Live OCR Scan Toggle
  const ocrCanvasMock = document.getElementById("ocrCanvasMock");
  const ocrToggleBtn = document.getElementById("ocrToggleBtn");
  const ocrScanStatus = document.getElementById("ocrScanStatus");
  if (ocrCanvasMock && ocrToggleBtn) {
    ocrCanvasMock.classList.add("is-ocr-scanning");
    if (ocrScanStatus) ocrScanStatus.textContent = "OCR Cục bộ · Đã quét";
    ocrToggleBtn.addEventListener("click", () => {
      const active = ocrCanvasMock.classList.toggle("is-ocr-scanning");
      ocrToggleBtn.classList.toggle("is-active", active);
      if (ocrScanStatus) {
        ocrScanStatus.textContent = active ? "OCR Cục bộ · Đã quét" : "Sẵn sàng OCR";
      }
    });
  }
  document.querySelectorAll(".tb-icon-btn").forEach((btn) => {
    btn.addEventListener("click", () => {
      document.querySelectorAll(".tb-icon-btn").forEach((b) => {
        b.classList.toggle("is-active", b === btn);
      });
    });
  });

  // Interactive ZStyle Formatter & 8/8 Reaction Clicker
  const zstylePreview = document.getElementById("zstylePreviewText");
  document.querySelectorAll("[data-fmt]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const fmt = btn.dataset.fmt;
      btn.classList.toggle("is-on");
      if (zstylePreview && fmt) {
        zstylePreview.classList.toggle(`is-${fmt}`);
      }
    });
  });

  const reactCounts = document.getElementById("reactCounts");
  document.querySelectorAll("[data-react]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const em = btn.dataset.react;
      if (!em || !reactCounts) return;
      let chip = reactCounts.querySelector(`[data-chip="${em}"]`);
      if (chip) {
        const cur = parseInt(chip.textContent.replace(/[^\d]/g, ""), 10) || 1;
        chip.textContent = `${em} ${cur + 1}`;
      } else {
        chip = document.createElement("span");
        chip.className = "react-chip";
        chip.dataset.chip = em;
        chip.textContent = `${em} 1`;
        reactCounts.appendChild(chip);
      }
    });
  });

  // =========================================================================
  // 3. Pure Rust VoIP Calls — Interactive GPUI Mockups
  // =========================================================================
  const CALL_TABS = {
    group: {
      title: "Gọi nhóm & Chia sẻ màn hình",
      badge: "Opus · H.264 · SRTP",
      desc: "Hỗ trợ trọn vẹn gọi thoại, gọi video 1:1 và hội thoại nhóm nhiều người kèm chia sẻ màn hình, chọn thiết bị âm thanh/camera ngay trong cuộc gọi.",
      html: `
        <div class="call-stage-v2">
          <div class="call-screen-stage">
            <div class="call-screen-topbar">
              <span class="call-live-pill">
                <span class="call-live-dot" aria-hidden="true"></span>
                <span>Đang chia sẻ màn hình · H.264 60fps</span>
              </span>
              <span class="call-presenter-tag">Minh Hoàng</span>
            </div>
            <div class="call-screen-canvas">
              <div class="call-mock-ide">
                <div class="call-ide-bar">
                  <span class="ide-dots"><i></i><i></i><i></i></span>
                  <span class="ide-tab">ZaNeik — Kiến trúc GPUI &amp; <span data-latest-version>v2.4.6</span></span>
                </div>
                <div class="call-ide-body">
                  <div class="call-ide-code">
                    <div class="code-ln"><span class="tk-kw">pub fn</span> <span class="tk-fn">render_frame</span>(<span class="tk-var">cx</span>: &amp;<span class="tk-kw">mut</span> Context) {</div>
                    <div class="code-ln">  <span class="tk-cm">// 100% Pure Rust · 120Hz GPU</span></div>
                    <div class="code-ln">  <span class="tk-var">pipeline</span>.<span class="tk-fn">encode_h264</span>(<span class="tk-num">60</span>, <span class="tk-str">"SRTP"</span>);</div>
                    <div class="code-ln">  <span class="tk-var">audio</span>.<span class="tk-fn">stream_opus</span>(<span class="tk-num">48_000</span>);</div>
                    <div class="code-ln">}</div>
                  </div>
                  <div class="call-ide-metrics">
                    <div class="ide-metric"><span>RAM</span><strong>148 MB</strong></div>
                    <div class="ide-metric"><span>FPS</span><strong>120 Hz</strong></div>
                    <div class="ide-metric"><span>Bitrate</span><strong>2.4 Mbps</strong></div>
                  </div>
                </div>
                <div class="call-share-cursor" aria-hidden="true">
                  <svg width="14" height="14" viewBox="0 0 24 24" fill="currentColor"><path d="M4 3l7.2 17 2.6-6.2L20 11.2 4 3z"/></svg>
                  <span>Minh Hoàng</span>
                </div>
              </div>
            </div>
          </div>

          <div class="call-members-col">
            <div class="call-member-tile is-speaking">
              <div class="call-member-head">
                <span class="mock-avatar av-accent"><svg viewBox="0 0 32 32" width="32" height="32"><text x="16" y="16" text-anchor="middle" dominant-baseline="central" fill="currentColor" font-size="11.5" font-weight="700" font-family="Inter,sans-serif">MH</text></svg></span>
                <div class="call-member-info">
                  <strong>Minh Hoàng</strong>
                  <span class="muted-xs">Đang nói · Opus 48kHz</span>
                </div>
                <span class="call-eq" aria-hidden="true"><i></i><i></i><i></i></span>
              </div>
            </div>

            <div class="call-member-tile is-cam">
              <div class="call-member-head">
                <span class="mock-avatar av-green"><svg viewBox="0 0 32 32" width="32" height="32"><text x="16" y="16" text-anchor="middle" dominant-baseline="central" fill="currentColor" font-size="11.5" font-weight="700" font-family="Inter,sans-serif">LA</text></svg></span>
                <div class="call-member-info">
                  <strong>Lan Anh</strong>
                  <span class="muted-xs">Camera bật · PipeWire</span>
                </div>
                <span class="call-cam-dot" aria-hidden="true"></span>
              </div>
            </div>

            <div class="call-member-tile">
              <div class="call-member-head">
                <span class="mock-avatar av-purple"><svg viewBox="0 0 32 32" width="32" height="32"><text x="16" y="16" text-anchor="middle" dominant-baseline="central" fill="currentColor" font-size="11.5" font-weight="700" font-family="Inter,sans-serif">DA</text></svg></span>
                <div class="call-member-info">
                  <strong>Đức Anh</strong>
                  <span class="muted-xs">Đang xem · +2 người</span>
                </div>
              </div>
            </div>
          </div>
        </div>

        <div class="call-controls-dock">
          <span class="call-ctrl">
            <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 2a3 3 0 0 0-3 3v7a3 3 0 0 0 6 0V5a3 3 0 0 0-3-3Z"/><path d="M19 10v2a7 7 0 0 1-14 0v-2"/><line x1="12" x2="12" y1="19" y2="22"/></svg>
            <span>Micro</span>
          </span>
          <span class="call-ctrl">
            <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="2" y="6" width="14" height="12" rx="2"/><path d="m22 8-6 4 6 4V8Z"/></svg>
            <span>Camera</span>
          </span>
          <span class="call-ctrl is-active">
            <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="2" y="3" width="20" height="14" rx="2"/><line x1="8" x2="16" y1="21" y2="21"/><line x1="12" x2="12" y1="17" y2="21"/></svg>
            <span>Đang chia sẻ</span>
          </span>
          <span class="call-ctrl">
            <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="12" cy="12" r="3"/><path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 1 1-4 0v-.09A1.65 1.65 0 0 0 9 19.4a1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 1 1 0-4h.09A1.65 1.65 0 0 0 4.6 9a1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06a1.65 1.65 0 0 0 1.82.33H9a1.65 1.65 0 0 0 1-1.51V3a2 2 0 1 1 4 0v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82V9a1.65 1.65 0 0 0 1.51 1H21a2 2 0 1 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1Z"/></svg>
            <span>Thiết bị</span>
          </span>
          <span class="call-ctrl call-ctrl-end">
            <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M10.68 13.31a16 16 0 0 0 3.41 2.6l1.27-1.27a2 2 0 0 1 2.11-.45c.91.34 1.85.57 2.81.7A2 2 0 0 1 22 16.92v3a2 2 0 0 1-2.18 2 19.79 19.79 0 0 1-8.63-3.07 19.42 19.42 0 0 1-6-6 19.79 19.79 0 0 1-3.07-8.67A2 2 0 0 1 4.11 2h3a2 2 0 0 1 2 1.72c.13.96.36 1.9.7 2.81a2 2 0 0 1-.45 2.11L8.09 9.91"/><line x1="22" x2="2" y1="2" y2="22"/></svg>
            <span>Kết thúc</span>
          </span>
        </div>
      `
    },
    incoming: {
      title: "Gọi 1:1 & Từ chối gửi tin nhắn nhanh",
      badge: "Quick Reply",
      desc: "Khi không tiện nghe máy, rê chuột vào nút Từ chối để mở nhanh danh sách câu trả lời mẫu và gửi thẳng vào hội thoại.",
      html: `
        <div class="inc-call-wrap">
          <div class="inc-call-card">
            <div class="inc-call-top">
              <span class="inc-call-pill">
                <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="2" y="6" width="14" height="12" rx="2"/><path d="m22 8-6 4 6 4V8Z"/></svg>
                <span>Cuộc gọi video đến</span>
              </span>
              <span class="inc-call-close" aria-hidden="true">&#10005;</span>
            </div>

            <div class="inc-call-caller">
              <div class="inc-call-avatar-ring">
                <span class="mock-avatar inc-call-avatar av-accent">
                  <svg viewBox="0 0 56 56" width="56" height="56"><text x="28" y="28" text-anchor="middle" dominant-baseline="central" fill="currentColor" font-size="20" font-weight="700" font-family="Inter,sans-serif">LA</text></svg>
                </span>
              </div>
              <strong class="inc-call-name">Lan Anh</strong>
              <span class="inc-call-status">Đang đổ chuông...</span>
            </div>

            <div class="inc-call-actions" aria-hidden="true">
              <div class="inc-act">
                <span class="inc-act-circle inc-act-muted">
                  <svg width="19" height="19" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M10.66 6H14a2 2 0 0 1 2 2v2.34l1 1L22 8v8"/><path d="M16 16a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h2"/><line x1="2" y1="2" x2="22" y2="22"/></svg>
                </span>
                <small>Không mở cam</small>
              </div>
              <div class="inc-act">
                <span class="inc-act-circle inc-act-accept">
                  <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.1" stroke-linecap="round" stroke-linejoin="round"><rect x="2" y="6" width="14" height="12" rx="2"/><path d="m22 8-6 4 6 4V8Z"/></svg>
                </span>
                <small>Trả lời video</small>
              </div>
              <div class="inc-act">
                <span class="inc-act-circle inc-act-decline">
                  <svg width="20" height="20" viewBox="0 0 24 24" fill="currentColor"><path d="M12 9c-3.1 0-6 .8-8.4 2.2-.6.3-.9 1-.8 1.6l.6 2.5c.2.8 1 1.2 1.8 1l2.7-.8c.7-.2 1.1-.9 1-1.6l-.2-1.4c1-.3 2.1-.5 3.3-.5s2.3.2 3.3.5l-.2 1.4c-.1.7.3 1.4 1 1.6l2.7.8c.8.2 1.6-.2 1.8-1l.6-2.5c.2-.6-.2-1.3-.8-1.6C18 9.8 15.1 9 12 9Z"/></svg>
                </span>
                <small>Từ chối</small>
              </div>
            </div>
          </div>

          <div class="inc-qr-card">
            <div class="inc-qr-head">
              <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.1" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M21 12a8 8 0 0 1-8 8H7l-4 3V12a8 8 0 0 1 8-8h2a8 8 0 0 1 8 8Z"/></svg>
              <span>Từ chối &amp; gửi tin nhắn nhanh</span>
            </div>
            <div class="inc-qr-list">
              <div class="inc-qr-row">
                <span>Anh/em đang bận chút, lát gọi lại nhé!</span>
                <svg width="13" height="13" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><path d="M2.01 21 23 12 2.01 3 2 10l15 2-15 2 .01 7Z"/></svg>
              </div>
              <div class="inc-qr-row">
                <span>Đang trong cuộc họp, nhắn tin giúp mình nhé.</span>
                <svg width="13" height="13" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><path d="M2.01 21 23 12 2.01 3 2 10l15 2-15 2 .01 7Z"/></svg>
              </div>
              <div class="inc-qr-row">
                <span>Hiện không tiện nghe máy, có việc gì gấp không?</span>
                <svg width="13" height="13" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><path d="M2.01 21 23 12 2.01 3 2 10l15 2-15 2 .01 7Z"/></svg>
              </div>
              <div class="inc-qr-row">
                <span>Đang ngoài đường ồn quá, lát về mình gọi lại nhé!</span>
                <svg width="13" height="13" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><path d="M2.01 21 23 12 2.01 3 2 10l15 2-15 2 .01 7Z"/></svg>
              </div>
            </div>
          </div>
        </div>
      `
    },
    pill: {
      title: "Popover cuộc gọi gọn trong chat",
      badge: "Rê chuột để thử",
      desc: "Tab cuộc gọi neo gọn vào mép phải cửa sổ chat. Rê chuột vào để mở rộng tức thì các nút tắt micro hoặc kết thúc, rời chuột ra tự thu gọn lại không che nội dung trò chuyện.",
      html: `
        <div class="pill-chat-stage">
          <!-- Chat Header -->
          <div class="mock-chat-head">
            <div class="mock-chat-title">
              <span class="mock-avatar mock-avatar-sm av-green">
                <svg viewBox="0 0 36 36" width="30" height="30"><text x="18" y="18" text-anchor="middle" dominant-baseline="central" fill="currentColor" font-size="13" font-weight="700" font-family="Inter,sans-serif">LA</text></svg>
              </span>
              <strong>Lan Anh</strong>
            </div>
            <div class="zk-head-icons" aria-hidden="true">
              <span><svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><circle cx="11" cy="11" r="7"/><line x1="21" y1="21" x2="16.65" y2="16.65"/></svg></span>
              <span><svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M22 16.92v3a2 2 0 0 1-2.18 2 19.79 19.79 0 0 1-8.63-3.07 19.5 19.5 0 0 1-6-6 19.79 19.79 0 0 1-3.07-8.67A2 2 0 0 1 4.11 2h3a2 2 0 0 1 2 1.72c.12.96.36 1.9.7 2.81a2 2 0 0 1-.45 2.11L8.09 9.91a16 16 0 0 0 6 6l1.27-1.27a2 2 0 0 1 2.11-.45c.91.34 1.85.58 2.81.7A2 2 0 0 1 22 16.92Z"/></svg></span>
              <span><svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><rect x="2" y="6" width="14" height="12" rx="2"/><path d="m22 8-6 4 6 4V8Z"/></svg></span>
              <span class="is-active"><svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><circle cx="12" cy="12" r="9"/><line x1="12" y1="16" x2="12" y2="12"/><line x1="12" y1="8" x2="12.01" y2="8"/></svg></span>
            </div>
          </div>

          <!-- Chat Body + Right-Edge Sliding Call Pill -->
          <div class="pill-chat-body">
            <!-- Right-Edge Docked Call Pill (Hover or Click to Expand!) -->
            <div class="edge-call-pill" tabindex="0" role="button" aria-label="Rê chuột hoặc bấm để mở rộng tab cuộc gọi nổi">
              <span class="edge-pill-grip" aria-hidden="true">⋮</span>
              <span class="edge-pill-avatar-wrap">
                <span class="mock-avatar mock-avatar-sm av-green">
                  <svg viewBox="0 0 36 36" width="30" height="30"><text x="18" y="18" text-anchor="middle" dominant-baseline="central" fill="currentColor" font-size="13" font-weight="700" font-family="Inter,sans-serif">LA</text></svg>
                </span>
                <span class="edge-pill-dot" aria-hidden="true"></span>
              </span>
              <div class="edge-pill-expand">
                <div class="edge-pill-info">
                  <strong>Lan Anh</strong>
                  <span class="mono">Đang gọi · 02:17</span>
                </div>
                <div class="edge-pill-btns" aria-hidden="true">
                  <span class="edge-pill-btn edge-pill-mic">
                    <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.1" stroke-linecap="round" stroke-linejoin="round"><path d="M12 2a3 3 0 0 0-3 3v7a3 3 0 0 0 6 0V5a3 3 0 0 0-3-3Z"/><path d="M19 10v2a7 7 0 0 1-14 0v-2"/><line x1="12" y1="19" x2="12" y2="22"/></svg>
                  </span>
                  <span class="edge-pill-btn edge-pill-end">
                    <svg width="14" height="14" viewBox="0 0 24 24" fill="currentColor"><path d="M12 9c-3.1 0-6 .8-8.4 2.2-.6.3-.9 1-.8 1.6l.6 2.5c.2.8 1 1.2 1.8 1l2.7-.8c.7-.2 1.1-.9 1-1.6l-.2-1.4c1-.3 2.1-.5 3.3-.5s2.3.2 3.3.5l-.2 1.4c-.1.7.3 1.4 1 1.6l2.7.8c.8.2 1.6-.2 1.8-1l.6-2.5c.2-.6-.2-1.3-.8-1.6C18 9.8 15.1 9 12 9Z"/></svg>
                  </span>
                </div>
              </div>
            </div>

            <div class="pill-hover-hint" aria-hidden="true">Rê chuột vào tab gọi bên phải để thử ↗</div>

            <div class="msg-group">
              <span class="mock-avatar mock-avatar-xs av-green">
                <svg viewBox="0 0 36 36" width="24" height="24"><text x="18" y="18" text-anchor="middle" dominant-baseline="central" fill="currentColor" font-size="13" font-weight="700" font-family="Inter,sans-serif">LA</text></svg>
              </span>
              <div class="msg-stack">
                <div class="msg-bubble">Mình gửi file tài liệu bản chốt để vừa gọi vừa đối chiếu nhé.<span class="msg-inline-time">20:08</span></div>
              </div>
            </div>

            <div class="msg-row is-mine">
              <div class="msg-bubble">Ok mình mở xem ngay trong khi gọi luôn.<span class="msg-inline-time">20:09 ✓✓</span></div>
            </div>

            <div class="msg-group">
              <span class="mock-avatar mock-avatar-xs av-green">
                <svg viewBox="0 0 36 36" width="24" height="24"><text x="18" y="18" text-anchor="middle" dominant-baseline="central" fill="currentColor" font-size="13" font-weight="700" font-family="Inter,sans-serif">LA</text></svg>
              </span>
              <div class="missed-call-card">
                <strong class="missed-title">Bạn bị nhỡ</strong>
                <span class="missed-sub">📹 Cuộc gọi video</span>
                <span class="missed-btn">📹 Gọi lại</span>
                <span class="missed-time">21:41</span>
              </div>
            </div>
          </div>

          <!-- Compact Composer Footer -->
          <div class="pill-chat-foot">
            <span>Nhập tin nhắn...</span>
            <span class="zk-like-btn" aria-hidden="true">
              <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M7 10v12"/><path d="M15 5.88 14 10h5.83a2 2 0 0 1 1.92 2.56l-2.33 8A2 2 0 0 1 17.5 22H4a2 2 0 0 1-2-2v-8a2 2 0 0 1 2-2h2.76a2 2 0 0 0 1.79-1.11L12 2a3.13 3.13 0 0 1 3 3.88Z"/></svg>
            </span>
          </div>
        </div>
      `
    },
    setup: {
      title: "Phản hồi mẫu & 12 Nhạc chuông",
      badge: "12 Chuông · 14 Âm báo",
      desc: "Cá nhân hóa 5 câu phản hồi khi từ chối cuộc gọi cùng 12 nhạc chuông và 14 âm thông báo có sẵn ngay trong Cài đặt.",
      html: `
        <div class="snd-mock">
          <div class="snd-card">
            <div class="snd-head">
              <div class="snd-title-wrap">
                <span class="priv-icon" aria-hidden="true">
                  <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.1" stroke-linecap="round" stroke-linejoin="round"><polygon points="11 5 6 9 2 9 2 15 6 15 11 19 11 5"/><path d="M15.54 8.46a5 5 0 0 1 0 7.07"/><path d="M19.07 4.93a10 10 0 0 1 0 14.14"/></svg>
                </span>
                <div>
                  <strong>Âm thanh &amp; Nhạc chuông bản địa</strong>
                  <span>Phát trực tiếp qua cpal Pure Rust · Không độ trễ</span>
                </div>
              </div>
              <span class="status-pill status-accent mono">cpal</span>
            </div>

            <div class="snd-rows">
              <div class="snd-row">
                <span class="snd-play is-ok" aria-hidden="true">▶</span>
                <div class="snd-row-meta">
                  <strong>Nhạc chuông cuộc gọi</strong>
                  <span>12 mẫu tích hợp sẵn · Phát thử ngay</span>
                </div>
                <div class="snd-wave" aria-hidden="true"><i></i><i></i><i></i><i></i></div>
                <span class="status-pill status-ok">Aurora Bell</span>
              </div>

              <div class="snd-row">
                <span class="snd-play is-accent" aria-hidden="true">▶</span>
                <div class="snd-row-meta">
                  <strong>Âm thông báo tin nhắn</strong>
                  <span>14 mẫu · Tự tắt khi đang mở đúng hội thoại</span>
                </div>
                <div class="snd-wave is-muted" aria-hidden="true"><i></i><i></i><i></i><i></i></div>
                <span class="status-pill status-accent">Soft Pop</span>
              </div>
            </div>
          </div>

          <div class="snd-card">
            <div class="snd-head">
              <strong>Mẫu câu phản hồi khi từ chối cuộc gọi</strong>
              <span class="status-pill status-muted mono">3 / 5 mẫu</span>
            </div>
            <div class="snd-qr-chips">
              <span>1. Anh/em đang bận chút, lát gọi lại nhé!</span>
              <span>2. Đang trong cuộc họp, nhắn tin giúp mình nhé.</span>
              <span>3. Hiện không tiện nghe máy, có việc gì gấp không?</span>
            </div>
          </div>
        </div>
      `
    }
  };

  function renderCallTab(key) {
    const item = CALL_TABS[key];
    if (!item) return;

    document.querySelectorAll("[data-call-tab]").forEach((t) => {
      const active = t.dataset.callTab === key;
      t.classList.toggle("is-active", active);
      t.setAttribute("aria-selected", String(active));
    });

    const titleEl = document.getElementById("callTabTitle");
    const badgeEl = document.getElementById("callTabBadge");
    const stageEl = document.getElementById("callMockStage");
    const descEl = document.getElementById("callTabDesc");

    if (titleEl) titleEl.textContent = item.title;
    if (badgeEl) badgeEl.textContent = item.badge;
    if (stageEl) stageEl.innerHTML = item.html;
    if (descEl) descEl.textContent = item.desc;
    syncVersionBadges();
  }

  document.querySelectorAll("[data-call-tab]").forEach((btn) => {
    btn.addEventListener("click", () => renderCallTab(btn.dataset.callTab));
  });

  document.addEventListener("click", (ev) => {
    const pill = ev.target.closest(".edge-call-pill");
    if (pill) pill.classList.toggle("is-expanded");
  });

  // =========================================================================
  // 3b. Privacy Dashboard Interactivity (Switches, PIN 4/6/8, Recall Filter)
  // =========================================================================
  const privSwitchList = document.getElementById("privSwitchList");
  const privActiveCount = document.getElementById("privActiveCount");
  if (privSwitchList && privActiveCount) {
    const syncSwitchCount = () => {
      const inputs = Array.from(privSwitchList.querySelectorAll("input[type='checkbox']"));
      const onCount = inputs.filter((i) => i.checked).length;
      privActiveCount.textContent = `${onCount}/${inputs.length} bật`;
      privActiveCount.className = `status-pill ${onCount > 0 ? "status-ok" : "status-muted"}`;
    };
    privSwitchList.addEventListener("change", syncSwitchCount);
  }

  document.querySelectorAll("[data-pin-len]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const len = Number(btn.dataset.pinLen) || 6;
      document.querySelectorAll("[data-pin-len]").forEach((b) => {
        b.classList.toggle("is-active", b === btn);
      });
      const dotsWrap = document.getElementById("pinDotsWrap");
      const hintEl = document.getElementById("pinLenHint");
      if (dotsWrap) {
        dotsWrap.innerHTML = "";
        for (let i = 0; i < len; i++) {
          const dot = document.createElement("span");
          if (i < len - 1) dot.className = "is-filled";
          dotsWrap.appendChild(dot);
        }
      }
      if (hintEl) {
        hintEl.textContent = `Khung chấm tự mở rộng · ${len} chữ số`;
      }
    });
  });

  document.querySelectorAll("[data-recall-filter]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const filter = btn.dataset.recallFilter || "all";
      document.querySelectorAll("[data-recall-filter]").forEach((b) => {
        b.classList.toggle("is-active", b === btn);
      });
      document.querySelectorAll("#recallList .recall-item").forEach((item) => {
        item.hidden = filter !== "all" && item.dataset.recallType !== filter;
      });
    });
  });

  // =========================================================================
  // 4. Utilities & Sync — Interactive GPUI Mockups
  // =========================================================================
  const GALLERY_TABS = {
    storage: {
      title: "Quản lý dữ liệu",
      badge: "Theo dõi dung lượng & dọn cache",
      desc: "Theo dõi dung lượng theo tài khoản, tuỳ chỉnh thư mục tải xuống mặc định và dọn sạch cache/tệp cục bộ theo từng hội thoại mà tuyệt đối không mất lịch sử tin nhắn.",
      html: `
        <div class="st-mock">
          <div class="st-card st-overview">
            <div class="st-ov-top">
              <div class="st-ov-left">
                <span class="st-muted-xs">Tài khoản đang dùng</span>
                <strong class="st-big-num">476.0 MB</strong>
              </div>
              <div class="st-ov-right">
                <div class="st-disk-meta">
                  <span class="st-muted-xs">Trống trên ổ đĩa</span>
                  <strong class="st-disk-free">21.97 GB / 119.13 GB</strong>
                </div>
                <span class="st-icon-btn" aria-hidden="true">
                  <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M21 12a9 9 0 1 1-2.64-6.36"/><polyline points="21 3 21 9 15 9"/></svg>
                </span>
              </div>
            </div>

            <div class="st-seg-bar" aria-hidden="true">
              <span class="st-seg-files" style="width:6%"></span>
              <span class="st-seg-cache" style="width:64%"></span>
              <span class="st-seg-db" style="width:30%"></span>
            </div>

            <div class="st-legend">
              <span><i class="st-dot dot-files"></i>Tệp &amp; Media hội thoại: 28.4 MB</span>
              <span><i class="st-dot dot-cache"></i>Cache ảnh xem trước: 303.9 MB</span>
              <span><i class="st-dot dot-db"></i>Tin nhắn DB (giữ nguyên): 143.8 MB</span>
            </div>

            <div class="st-disk-row">
              <div class="st-disk-head">
                <span>Tình trạng ổ đĩa hệ thống</span>
                <span>82%</span>
              </div>
              <div class="st-disk-track" aria-hidden="true"><span style="width:82%"></span></div>
            </div>
          </div>

          <div class="st-card st-dl-card">
            <div class="st-dl-left">
              <span class="st-badge-ic ic-accent" aria-hidden="true">
                <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4"/><polyline points="7 10 12 15 17 10"/><line x1="12" x2="12" y1="15" y2="3"/></svg>
              </span>
              <div class="st-dl-info">
                <div class="st-dl-title">
                  <strong>Thư mục tải xuống mặc định</strong>
                  <span class="st-tag tag-accent">Tuỳ chỉnh</span>
                </div>
                <span class="st-dl-path">~/Downloads/ZaNeik Received Files</span>
              </div>
            </div>
            <div class="st-dl-actions">
              <span class="st-btn is-accent">Đổi</span>
              <span class="st-btn">Mở</span>
              <span class="st-btn">Mặc định</span>
            </div>
          </div>

          <div class="st-filter-row">
            <div class="st-pills">
              <span class="st-pill is-active">Tất cả</span>
              <span class="st-pill">Ảnh &amp; Video</span>
              <span class="st-pill">Tệp đính kèm</span>
            </div>
            <span class="st-select-all"><i class="st-chk"></i>Chọn tất cả</span>
          </div>

          <div class="st-card st-item-row">
            <i class="st-chk"></i>
            <span class="st-badge-ic ic-purple" aria-hidden="true">
              <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="3" width="18" height="18" rx="2"/><circle cx="9" cy="9" r="2"/><path d="m21 15-3.086-3.086a2 2 0 0 0-2.828 0L6 21"/></svg>
            </span>
            <div class="st-item-meta">
              <div class="st-item-head">
                <strong>Cache ảnh xem trước</strong>
                <span class="st-tag tag-green">An toàn xoá</span>
              </div>
              <span class="st-muted-xs">2466 ảnh thu nhỏ/đệm · tự tải lại từ Zalo khi mở xem</span>
            </div>
            <strong class="st-size">303.9 MB</strong>
          </div>

          <div class="st-subbar">
            <span>Tệp &amp; ảnh đã tải theo từng hội thoại (2)</span>
            <span class="st-search-mock">Tìm hội thoại hoặc tên tệp…</span>
          </div>

          <div class="st-card st-item-row">
            <i class="st-chk"></i>
            <span class="st-av av-green">T</span>
            <div class="st-item-meta">
              <strong>Tệp chung / chưa phân hội thoại</strong>
              <span class="st-muted-xs">3 ảnh/video (16.0 MB) · 1 tệp (49 KB)</span>
            </div>
            <strong class="st-size">16.0 MB</strong>
          </div>

          <div class="st-card st-item-row">
            <i class="st-chk"></i>
            <span class="st-av av-accent">LA</span>
            <div class="st-item-meta">
              <strong>Lan Anh</strong>
              <span class="st-muted-xs">1 ảnh/video (12.4 MB)</span>
            </div>
            <strong class="st-size">12.4 MB</strong>
          </div>

          <div class="st-footer">
            <span class="st-safe-note">
              <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 22s8-4 8-10V5l-8-3-8 3v7c0 6 8 10 8 10"/></svg>
              <span>Chỉ xoá tệp &amp; ảnh cục bộ — toàn bộ tin nhắn và tệp trong Downloads được giữ nguyên.</span>
            </span>
            <span class="st-clear-btn">Dọn dữ liệu đã chọn</span>
          </div>
        </div>
      `
    },
    sync: {
      title: "Đồng bộ tin nhắn từ điện thoại",
      badge: "3 bước · 1 phiên",
      desc: "Mở Zalo trên điện thoại và bấm Đồng ý để đồng bộ liên tục toàn bộ hội thoại và tin nhắn vào cơ sở dữ liệu SQLCipher cục bộ chỉ trong một phiên duy nhất.",
      html: `
        <div class="sync-mock">
          <div class="sync-head">
            <strong>Đồng bộ tin nhắn</strong>
            <span class="sync-close" aria-hidden="true">×</span>
          </div>
          <div class="sync-body">
            <p class="sync-lead">Mở Zalo trên điện thoại và bấm Đồng ý khi được hỏi. Toàn bộ dữ liệu sẽ đồng bộ liên tục trong một phiên duy nhất.</p>
            <div class="sync-progress-card">
              <div class="sync-steps">
                <div class="sync-step is-done">1. Xác nhận</div>
                <div class="sync-step is-done">2. Chuẩn bị</div>
                <div class="sync-step is-done">3. Đang tải tin</div>
              </div>
              <div class="sync-bar-track"><span class="sync-bar-fill" style="width: 100%"></span></div>
              <div class="sync-progress-meta">
                <strong>100%</strong>
                <span>47 tin nhắn · 250 hội thoại</span>
              </div>
            </div>
            <div class="sync-status-banner">Đồng bộ hoàn tất: 47 tin nhắn (250 hội thoại)</div>
          </div>
          <div class="sync-footer">
            <span class="sync-btn sync-btn-primary">Bắt đầu đồng bộ</span>
            <span class="sync-btn">Đồng bộ lại toàn bộ</span>
            <span class="sync-btn">Đóng</span>
          </div>
        </div>
      `
    },
    groups: {
      title: "Quản lý nhóm & rời nhóm im lặng",
      badge: "49 nhóm · Rời im lặng",
      desc: "Xem toàn bộ nhóm đã đồng bộ từ Zalo, tìm nhanh theo tên, mở nhóm tức thì hoặc lọc nhóm im ắng để rời nhóm im lặng gọn gàng.",
      html: `
        <div class="grp-mock">
          <aside class="grp-side">
            <div class="grp-side-head">
              <div>
                <strong>Danh bạ</strong>
                <span>163 bạn bè · 49 nhóm</span>
              </div>
              <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M21 12a9 9 0 1 1-2.64-6.36"/><polyline points="21 3 21 9 15 9"/></svg>
            </div>
            <div class="grp-nav">
              <div class="grp-nav-item"><span>Danh sách bạn bè</span><span class="grp-badge">163</span></div>
              <div class="grp-nav-item is-active"><span>Danh sách nhóm</span><span class="grp-badge">49</span></div>
              <div class="grp-nav-item"><span>Lời mời kết bạn</span></div>
              <div class="grp-nav-item"><span>Tìm &amp; Thêm bạn (SĐT)</span></div>
            </div>
            <div class="grp-create-btn">+ Tạo nhóm mới</div>
          </aside>
          <div class="grp-main">
            <div class="grp-head">
              <div>
                <strong>Danh sách nhóm (49)</strong>
                <span>Nhóm đã tham gia đồng bộ từ Zalo</span>
              </div>
              <div class="grp-head-acts">
                <span class="grp-manage-btn">
                  <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2"/><circle cx="9" cy="7" r="4"/><path d="M22 21v-2a4 4 0 0 0-3-3.87"/><path d="M16 3.13a4 4 0 0 1 0 7.75"/></svg>
                  Quản lý nhóm
                </span>
                <span class="grp-icon-btn" aria-hidden="true">
                  <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M21 12a9 9 0 1 1-2.64-6.36"/><polyline points="21 3 21 9 15 9"/></svg>
                </span>
              </div>
            </div>
            <div class="grp-search-row">
              <div class="grp-search-box">Tìm bạn bè hoặc nhóm theo tên...</div>
              <span class="grp-count">49 nhóm</span>
            </div>
            <div class="grp-list">
              <div class="grp-row">
                <div class="grp-row-left">
                  <span class="grp-av" style="background: rgba(59,130,246,0.2); color: #60a5fa">C</span>
                  <div class="grp-meta">
                    <strong>Cộng đồng Rust Việt Nam</strong>
                    <span>967 thành viên</span>
                  </div>
                </div>
                <div class="grp-row-acts">
                  <span class="grp-btn-open">Mở nhóm</span>
                  <span class="grp-btn-leave">Rời nhóm</span>
                </div>
              </div>
              <div class="grp-row">
                <div class="grp-row-left">
                  <span class="grp-av" style="background: rgba(99,102,241,0.25); color: #a5b4fc">E</span>
                  <div class="grp-meta">
                    <strong>Engineering · Release v2.4</strong>
                    <span>42 thành viên</span>
                  </div>
                </div>
                <div class="grp-row-acts">
                  <span class="grp-btn-open">Mở nhóm</span>
                  <span class="grp-btn-leave">Rời nhóm</span>
                </div>
              </div>
              <div class="grp-row">
                <div class="grp-row-left">
                  <span class="grp-av" style="background: rgba(239,68,68,0.22); color: #f87171">T</span>
                  <div class="grp-meta">
                    <strong>Team Sản Phẩm &amp; Thiết Kế</strong>
                    <span>24 thành viên</span>
                  </div>
                </div>
                <div class="grp-row-acts">
                  <span class="grp-btn-open">Mở nhóm</span>
                  <span class="grp-btn-leave">Rời nhóm</span>
                </div>
              </div>
              <div class="grp-row">
                <div class="grp-row-left">
                  <span class="grp-av" style="background: rgba(236,72,153,0.22); color: #f472b6">S</span>
                  <div class="grp-meta">
                    <strong>Sự kiện Hội thảo Q2</strong>
                    <span>86 thành viên</span>
                  </div>
                </div>
                <div class="grp-row-acts">
                  <span class="grp-btn-open">Mở nhóm</span>
                  <span class="grp-btn-leave">Rời nhóm</span>
                </div>
              </div>
            </div>
          </div>
        </div>
      `
    },
    friends: {
      title: "Quản lý danh bạ & bạn bè",
      badge: "Lọc theo nhãn",
      desc: "Lọc bạn bè 0 tin nhắn, ít tương tác hoặc theo nhãn màu để dễ dàng sắp xếp và quản trị danh bạ.",
      html: `
        <div class="fr-mock">
          <div class="fr-head">
            <div class="fr-title-wrap">
              <strong>Phân loại danh bạ (163)</strong>
              <span>Lọc nhanh liên hệ ít tương tác hoặc theo nhãn màu</span>
            </div>
            <div class="seg-filter-bar" role="tablist" aria-label="Bộ lọc bạn bè">
              <span class="seg-filter-pill is-active">0 tin nhắn</span>
              <span class="seg-filter-pill">Ít tương tác</span>
              <span class="seg-filter-pill">Nhãn màu</span>
            </div>
          </div>

          <div class="fr-list">
            <div class="fr-row">
              <span class="mock-avatar mock-avatar-sm av-accent">
                <svg viewBox="0 0 36 36" width="30" height="30"><text x="18" y="18" text-anchor="middle" dominant-baseline="central" fill="currentColor" font-size="13" font-weight="700" font-family="Inter,sans-serif">QB</text></svg>
              </span>
              <div class="fr-meta">
                <strong>Trần Quốc Bảo</strong>
                <span>Kết bạn 14 tháng · 0 tin nhắn</span>
              </div>
              <span class="fr-tag tag-blue"><i></i>Khách hàng</span>
            </div>

            <div class="fr-row">
              <span class="mock-avatar mock-avatar-sm av-green">
                <svg viewBox="0 0 36 36" width="30" height="30"><text x="18" y="18" text-anchor="middle" dominant-baseline="central" fill="currentColor" font-size="13" font-weight="700" font-family="Inter,sans-serif">HN</text></svg>
              </span>
              <div class="fr-meta">
                <strong>Nguyễn Hải Nam</strong>
                <span>Tin cuối: 9 tháng trước</span>
              </div>
              <span class="fr-tag tag-green"><i></i>Đối tác</span>
            </div>

            <div class="fr-row">
              <span class="mock-avatar mock-avatar-sm av-amber">
                <svg viewBox="0 0 36 36" width="30" height="30"><text x="18" y="18" text-anchor="middle" dominant-baseline="central" fill="currentColor" font-size="13" font-weight="700" font-family="Inter,sans-serif">TT</text></svg>
              </span>
              <div class="fr-meta">
                <strong>Phạm Thu Trang</strong>
                <span>Tin cuối: 12 tháng trước</span>
              </div>
              <span class="fr-tag tag-muted">Chưa gắn nhãn</span>
            </div>
          </div>

          <div class="fr-foot">
            <span>Tìm thấy <strong>18 liên hệ</strong> ít tương tác</span>
            <span class="fr-foot-btn">Dọn danh bạ gọn</span>
          </div>
        </div>
      `
    },
    polls: {
      title: "Tạo bình chọn tương tự 1 click",
      badge: "Nhân bản tức thì",
      desc: "Nhân bản nhanh các bình chọn lặp lại hằng ngày (đặt cơm trưa, chốt lịch họp) ngay từ khung ghim chỉ với một cú click.",
      html: `
        <div class="pl-mock">
          <div class="pl-head">
            <div class="pl-title-wrap">
              <span class="priv-icon" aria-hidden="true">
                <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.1" stroke-linecap="round" stroke-linejoin="round"><line x1="18" y1="20" x2="18" y2="10"/><line x1="12" y1="20" x2="12" y2="4"/><line x1="6" y1="20" x2="6" y2="14"/></svg>
              </span>
              <div>
                <strong>Đặt cơm trưa hôm nay</strong>
                <span>16 lượt bình chọn · Ghim trong Team Rust</span>
              </div>
            </div>
            <span class="pl-clone-btn">
              <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.1" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="9" y="9" width="13" height="13" rx="2"/><path d="M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1"/></svg>
              <span>Nhân bản 1 click</span>
            </span>
          </div>

          <div class="pl-options">
            <div class="pl-opt is-win" style="--pct: 50%">
              <div class="pl-opt-left">
                <span class="pl-check is-on" aria-hidden="true">✓</span>
                <strong>Cơm sườn nướng</strong>
                <span class="pl-win-tag">Dẫn đầu</span>
              </div>
              <div class="pl-opt-right">
                <span class="mono pl-pct">50%</span>
                <span class="mono pl-votes">8 phiếu</span>
              </div>
            </div>

            <div class="pl-opt" style="--pct: 31%">
              <div class="pl-opt-left">
                <span class="pl-check" aria-hidden="true"></span>
                <strong>Bún chả Hà Nội</strong>
              </div>
              <div class="pl-opt-right">
                <span class="mono pl-pct">31%</span>
                <span class="mono pl-votes">5 phiếu</span>
              </div>
            </div>

            <div class="pl-opt" style="--pct: 19%">
              <div class="pl-opt-left">
                <span class="pl-check" aria-hidden="true"></span>
                <strong>Cơm gà xối mỡ</strong>
              </div>
              <div class="pl-opt-right">
                <span class="mono pl-pct">19%</span>
                <span class="mono pl-votes">3 phiếu</span>
              </div>
            </div>
          </div>

          <div class="pl-foot">
            <span>Nhân bản giữ nguyên toàn bộ lựa chọn &amp; cài đặt</span>
            <span class="mono accent-text">+ Tạo mới tức thì</span>
          </div>
        </div>
      `
    },
    lightbox: {
      title: "Trình xem ảnh Lightbox toàn màn hình + OCR",
      badge: "Floating Glass · OCR",
      desc: "Thanh công cụ nổi Floating Glass Islands, thu phóng GPU mượt mà, dải thumbnail cuộn nhanh và quét trích xuất văn bản OCR cục bộ kèm khung chữ trực tiếp trên ảnh.",
      html: `
        <div class="lb-mock">
          <div class="lb-top">
            <span class="lb-counter">7 / 7</span>
            <div class="lb-toolbar">
              <span class="lb-tb-icon" aria-hidden="true">−</span>
              <span class="lb-tb-zoom">100%</span>
              <span class="lb-tb-icon" aria-hidden="true">+</span>
              <span class="lb-tb-sep"></span>
              <span class="lb-tb-icon" aria-hidden="true">↻</span>
              <span class="lb-tb-icon" aria-hidden="true">⧉</span>
              <span class="lb-tb-icon is-active" aria-hidden="true">⛶</span>
              <span class="lb-tb-icon" aria-hidden="true">↓</span>
            </div>
            <span class="lb-close" aria-hidden="true">×</span>
          </div>

          <div class="lb-stage">
            <span class="lb-nav-arrow" aria-hidden="true">‹</span>

            <div class="lb-doc-sheet">
              <div class="lb-doc-top">
                <span class="lb-ocr-box">ĐẠI HỌC QUỐC GIA HÀ NỘI</span>
                <span class="lb-ocr-box">CỘNG HOÀ XÃ HỘI CHỦ NGHĨA VIỆT NAM</span>
              </div>
              <div class="lb-doc-title">
                <span class="lb-ocr-box is-strong">SƠ YẾU LÝ LỊCH</span>
              </div>
              <div class="lb-doc-lines">
                <div class="lb-doc-line"><span class="lb-ocr-box">Họ và tên: <strong>NGUYỄN VĂN ANH</strong></span><span class="lb-ocr-box">Nam</span></div>
                <div class="lb-doc-line"><span class="lb-ocr-box">Ngày sinh: 07/06/2002</span><span class="lb-ocr-box">Mã SV: 20002345</span></div>
                <div class="lb-doc-line"><span class="lb-ocr-box">Ngành: Máy tính và khoa học thông tin</span></div>
                <div class="lb-doc-line"><span class="lb-ocr-box">Nơi sinh: Huyện Chương Mỹ - Thành phố Hà Nội</span></div>
                <div class="lb-doc-line"><span class="lb-ocr-box">Email: nguyenvananh@example.com</span></div>
              </div>
              <div class="lb-doc-table">
                <span class="lb-ocr-box">09/2017 – 08/2020</span>
                <span class="lb-ocr-box">Học sinh THPT</span>
                <span class="lb-ocr-box">Hà Nội</span>
              </div>
            </div>

            <div class="lb-ocr-col">
              <span class="lb-ocr-trigger">⛶ Đọc chữ</span>
              <div class="lb-ocr-panel">
                <div class="lb-ocr-head">
                  <strong>⛶ Văn bản từ ảnh</strong>
                  <div class="lb-ocr-head-right">
                    <span class="lb-ocr-stat">67 dòng · 967 ms</span>
                    <span aria-hidden="true">×</span>
                  </div>
                </div>
                <div class="lb-ocr-langs">
                  <span class="is-active">Tự động</span>
                  <span>Việt·Anh</span>
                  <span>Trung·Nhật</span>
                  <span>Hàn</span>
                  <span>Nga</span>
                </div>
                <div class="lb-ocr-text">
                  <div>ĐẠI HỌC QUỐC GIA HÀ NỘI · CỘNG HOÀ XÃ HỘI CHỦ NGHĨA VIỆT NAM</div>
                  <div>SƠ YẾU LÝ LỊCH · KHOÁ QH.2020.T.CQ</div>
                  <div>Ngành: Máy tính và khoa học thông tin.</div>
                  <div>Họ và tên: NGUYỄN VĂN ANH · Mã SV: 20002345</div>
                </div>
                <div class="lb-ocr-foot">
                  <div class="lb-ocr-foot-left">
                    <span class="lb-ocr-btn">Chép hết</span>
                    <span class="lb-ocr-btn is-on">Khung chữ</span>
                  </div>
                  <span class="lb-ocr-btn is-primary">Chèn vào chat</span>
                </div>
              </div>
            </div>
          </div>

          <div class="lb-bottom">
            <div class="lb-filmstrip">
              <span class="lb-thumb"></span>
              <span class="lb-thumb"></span>
              <span class="lb-thumb"></span>
              <span class="lb-thumb"></span>
              <span class="lb-thumb is-active"></span>
            </div>
            <div class="lb-react-pill" aria-hidden="true">
              <span>❤️</span>
              <span>☺</span>
            </div>
          </div>
        </div>
      `
    }
  };

  function renderGalleryTab(key) {
    const item = GALLERY_TABS[key];
    if (!item) return;

    document.querySelectorAll("[data-gal-tab]").forEach((t) => {
      const active = t.dataset.galTab === key;
      t.classList.toggle("is-active", active);
      t.setAttribute("aria-selected", String(active));
    });

    const titleEl = document.getElementById("galTitle");
    const badgeEl = document.getElementById("galBadge");
    const stageEl = document.getElementById("utilMockStage");
    const descEl = document.getElementById("galDesc");

    if (titleEl) titleEl.textContent = item.title;
    if (badgeEl) badgeEl.textContent = item.badge;
    if (stageEl) stageEl.innerHTML = item.html;
    if (descEl) descEl.textContent = item.desc;
    syncVersionBadges();
  }

  document.querySelectorAll("[data-gal-tab]").forEach((btn) => {
    btn.addEventListener("click", () => renderGalleryTab(btn.dataset.galTab));
  });

  // =========================================================================
  // 5. Scroll Reveal Observer
  // =========================================================================
  const reveals = document.querySelectorAll(".reveal");
  if ("IntersectionObserver" in window) {
    const io = new IntersectionObserver(
      (entries) => {
        entries.forEach((entry) => {
          if (entry.isIntersecting) {
            entry.target.classList.add("is-visible");
            io.unobserve(entry.target);
          }
        });
      },
      { threshold: 0.08, rootMargin: "0px 0px -24px 0px" }
    );
    reveals.forEach((el) => io.observe(el));
  } else {
    reveals.forEach((el) => el.classList.add("is-visible"));
  }

  // =========================================================================
  // 6. Smart OS Detection & Live GitHub Releases Hydration
  // =========================================================================
  const OS_CATALOG = {
    windows: {
      name: "Windows",
      archTitle: "Windows 10 (1903+) / 11 x64 · DirectX GPUI",
      noteHtml:
        "Yêu cầu Windows 10 1903+ hoặc Windows 11 x64.",
      primaryUrl: `${RELEASES_PAGE}/latest`,
      sizeLabel: "",
      packages: [
        { label: ".exe (Cài đặt)", url: `${RELEASES_PAGE}/latest` },
        { label: ".zip (Portable)", url: `${RELEASES_PAGE}/latest` }
      ]
    },
    macos: {
      name: "macOS",
      archTitle: "Apple Silicon & Intel · Metal GPUI · Apple Vision OCR",
      noteHtml:
        "Hỗ trợ tự động cập nhật trực tiếp và nhận diện chữ OCR cục bộ qua Apple Vision sẵn có (0 MB tải thêm).",
      primaryUrl: `${RELEASES_PAGE}/latest`,
      sizeLabel: "",
      packages: [
        { label: ".dmg (Apple Silicon)", url: `${RELEASES_PAGE}/latest` },
        { label: ".dmg (Intel)", url: `${RELEASES_PAGE}/latest` },
        { label: ".app.tar.gz", url: `${RELEASES_PAGE}/latest` }
      ]
    },
    linux: {
      name: "Linux",
      archTitle: "x86_64 · Wayland & X11 · Vulkan GPUI",
      noteHtml:
        'Tự động cập nhật trực tiếp trên <code>.AppImage</code>. Nếu gặp màn hình đen trên driver GPU cũ, chạy <code>zaneik --lavapipe</code>.',
      primaryUrl: `${RELEASES_PAGE}/latest`,
      sizeLabel: "",
      packages: [
        { label: ".AppImage", url: `${RELEASES_PAGE}/latest` },
        { label: ".deb", url: `${RELEASES_PAGE}/latest` },
        { label: ".rpm", url: `${RELEASES_PAGE}/latest` }
      ]
    }
  };

  let detectedOs = "windows";
  let selectedOs = "windows";
  let releaseVersion = "";

  function detectVisitorOs() {
    const ua = (
      navigator.userAgentData?.platform ||
      navigator.platform ||
      navigator.userAgent ||
      ""
    ).toLowerCase();
    if (ua.includes("win")) return "windows";
    if (ua.includes("mac") || ua.includes("darwin")) return "macos";
    if (ua.includes("linux") || ua.includes("x11")) return "linux";
    return "windows";
  }

  function formatBytes(bytes) {
    if (!bytes || bytes <= 0) return "";
    return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
  }

  function renderSelectedOs(osKey) {
    selectedOs = OS_CATALOG[osKey] ? osKey : "windows";
    const info = OS_CATALOG[selectedOs];

    document.querySelectorAll(".os-tab").forEach((tab) => {
      const active = tab.dataset.osTab === selectedOs;
      tab.classList.toggle("is-selected", active);
      tab.setAttribute("aria-selected", String(active));
    });

    const archEl = document.getElementById("osArchTitle");
    const detectEl = document.getElementById("osDetectBadge");
    const primaryBtn = document.getElementById("primaryOsDownload");
    const primaryLabel = document.getElementById("primaryOsLabel");
    const pkgRow = document.getElementById("activePkgLinks");
    const noteEl = document.getElementById("osNoteText");
    const heroLabel = document.getElementById("heroDownloadLabel");

    if (archEl) archEl.textContent = info.archTitle;
    if (detectEl) detectEl.classList.toggle("is-hidden", selectedOs !== detectedOs);
    if (primaryBtn) primaryBtn.href = info.primaryUrl || RELEASES_PAGE;
    if (noteEl) noteEl.innerHTML = info.noteHtml;

    const ver = releaseVersion ? ` ${releaseVersion}` : "";
    const sz = info.sizeLabel ? ` (${info.sizeLabel})` : "";
    if (primaryLabel) {
      primaryLabel.textContent = `Tải cho ${info.name}${ver}${sz}`;
    }
    if (heroLabel && selectedOs === detectedOs) {
      heroLabel.textContent = `Tải về cho ${info.name}${ver}`;
    }

    if (pkgRow) {
      pkgRow.innerHTML = "";
      info.packages.forEach((pkg) => {
        const a = document.createElement("a");
        a.href = pkg.url || RELEASES_PAGE;
        a.className = "pkg-pill";
        a.target = "_blank";
        a.rel = "noopener noreferrer";
        a.textContent = pkg.label;
        pkgRow.appendChild(a);
      });
    }
  }

  document.querySelectorAll(".os-tab").forEach((tab) => {
    tab.addEventListener("click", () => {
      if (tab.dataset.osTab) renderSelectedOs(tab.dataset.osTab);
    });
  });

  function syncVersionBadges() {
    if (!releaseVersion) return;
    const navPill = document.getElementById("navVersionPill");
    const metaText = document.getElementById("releaseMetaText");
    if (navPill) navPill.textContent = releaseVersion;
    document.querySelectorAll("[data-latest-version]").forEach((el) => {
      el.textContent = releaseVersion;
    });
    if (metaText) {
      metaText.textContent = `Phiên bản mới nhất ${releaseVersion} trên GitHub Releases.`;
    }
  }

  function applyLatestJson(manifest) {
    if (manifest.version) {
      releaseVersion = `v${String(manifest.version).replace(/^v/, "")}`;
    }
    const platforms = manifest.platforms || {};
    const pick = (prefix) =>
      Object.entries(platforms).find(([k]) => k.toLowerCase().startsWith(prefix))?.[1];

    const linuxEntry = pick("linux");
    const winEntry = pick("windows");
    const macEntry = pick("darwin") || pick("macos");

    if (linuxEntry?.url) {
      OS_CATALOG.linux.primaryUrl = linuxEntry.url;
      OS_CATALOG.linux.sizeLabel = formatBytes(linuxEntry.size);
      const p = OS_CATALOG.linux.packages.find((x) => x.label.startsWith(".AppImage"));
      if (p) p.url = linuxEntry.url;
    }
    if (winEntry?.url) {
      OS_CATALOG.windows.primaryUrl = winEntry.url;
      OS_CATALOG.windows.sizeLabel = formatBytes(winEntry.size);
      const p = OS_CATALOG.windows.packages.find((x) => x.label.startsWith(".zip"));
      if (p) p.url = winEntry.url;
    }
    if (macEntry?.url) {
      OS_CATALOG.macos.primaryUrl = macEntry.url;
      OS_CATALOG.macos.sizeLabel = formatBytes(macEntry.size);
      const p = OS_CATALOG.macos.packages.find((x) => x.label.includes("tar.gz"));
      if (p) p.url = macEntry.url;
    }
    syncVersionBadges();
  }

  function applyGithubRelease(rel) {
    const assets = Array.isArray(rel.assets) ? rel.assets : [];
    if (!assets.length) return;
    if (rel.tag_name) {
      releaseVersion = rel.tag_name;
      syncVersionBadges();
    }

    const cleanExtLabel = (name, multiMac = false) => {
      const lower = name.toLowerCase();
      if (lower.endsWith(".appimage")) return ".AppImage";
      if (lower.endsWith(".deb")) return ".deb";
      if (lower.endsWith(".rpm")) return ".rpm";
      if (lower.endsWith(".msi")) return ".msi";
      if (lower.endsWith(".exe")) return ".exe (Cài đặt)";
      if (lower.endsWith(".zip")) return ".zip (Portable)";
      const macTag = multiMac
        ? /arm64|aarch64/.test(lower)
          ? " (Apple Silicon)"
          : /x64|x86_64|intel/.test(lower)
            ? " (Intel)"
            : ""
        : "";
      if (lower.endsWith(".dmg")) return `.dmg${macTag}`;
      if (lower.endsWith(".app.tar.gz") || lower.endsWith(".tar.gz")) {
        return `.tar.gz${macTag}`;
      }
      return name;
    };

    const linuxRank = (n) => (n.endsWith(".appimage") ? 0 : n.endsWith(".deb") ? 1 : n.endsWith(".rpm") ? 2 : 9);
    const winRank = (n) => (n.endsWith(".exe") ? 0 : n.endsWith(".msi") ? 1 : n.endsWith(".zip") ? 2 : 9);
    const macRank = (n) => {
      const isDmg = n.endsWith(".dmg");
      const isArm = /arm64|aarch64/.test(n);
      if (isDmg && isArm) return 0;
      if (isDmg) return 1;
      if (isArm) return 2;
      return 3;
    };

    const linuxAssets = assets
      .filter((a) => /\.(appimage|deb|rpm)$/i.test(a.name))
      .sort((a, b) => linuxRank(a.name.toLowerCase()) - linuxRank(b.name.toLowerCase()));
    const winAssets = assets
      .filter((a) => /\.(zip|exe|msi)$/i.test(a.name) && /win|x64|portable|setup/i.test(a.name))
      .sort((a, b) => winRank(a.name.toLowerCase()) - winRank(b.name.toLowerCase()));
    const macAssets = assets
      .filter((a) => /\.(dmg|tar\.gz)$/i.test(a.name) && /mac|darwin|apple|aarch64|universal/i.test(a.name))
      .sort((a, b) => macRank(a.name.toLowerCase()) - macRank(b.name.toLowerCase()));

    if (linuxAssets.length) {
      const pref = linuxAssets.find((a) => /\.appimage$/i.test(a.name)) || linuxAssets[0];
      OS_CATALOG.linux.primaryUrl = pref.browser_download_url;
      OS_CATALOG.linux.sizeLabel = formatBytes(pref.size) || OS_CATALOG.linux.sizeLabel;
      OS_CATALOG.linux.packages = linuxAssets.map((a) => ({
        label: cleanExtLabel(a.name),
        url: a.browser_download_url
      }));
    }
    if (winAssets.length) {
      const pref = winAssets.find((a) => /\.exe$/i.test(a.name)) || winAssets[0];
      OS_CATALOG.windows.primaryUrl = pref.browser_download_url;
      OS_CATALOG.windows.sizeLabel = formatBytes(pref.size) || OS_CATALOG.windows.sizeLabel;
      OS_CATALOG.windows.packages = winAssets.map((a) => ({
        label: cleanExtLabel(a.name),
        url: a.browser_download_url
      }));
    }
    if (macAssets.length) {
      const multiMac = macAssets.filter((a) => /\.dmg$/i.test(a.name)).length > 1;
      const pref =
        macAssets.find((a) => /arm64|aarch64/i.test(a.name) && /\.dmg$/i.test(a.name)) ||
        macAssets.find((a) => /\.dmg$/i.test(a.name)) ||
        macAssets[0];
      OS_CATALOG.macos.primaryUrl = pref.browser_download_url;
      OS_CATALOG.macos.sizeLabel = formatBytes(pref.size) || OS_CATALOG.macos.sizeLabel;
      OS_CATALOG.macos.packages = macAssets.map((a) => ({
        label: cleanExtLabel(a.name, multiMac),
        url: a.browser_download_url
      }));
    }
  }

  async function hydrateLatestRelease() {
    detectedOs = detectVisitorOs();
    renderSelectedOs(detectedOs);

    let hasManifest = false;
    try {
      const res = await fetch(REPO_LATEST_JSON, { cache: "no-store" });
      if (res.ok) {
        applyLatestJson(await res.json());
        hasManifest = true;
      }
    } catch (_) {
      // ignore offline / unpublished manifest
    }

    try {
      const apiRes = await fetch(GITHUB_API_LATEST, {
        headers: { Accept: "application/vnd.github+json" }
      });
      if (apiRes.ok) {
        applyGithubRelease(await apiRes.json());
      } else if (!hasManifest) {
        OS_CATALOG.linux.primaryUrl = RELEASES_PAGE;
        OS_CATALOG.windows.primaryUrl = RELEASES_PAGE;
        OS_CATALOG.macos.primaryUrl = RELEASES_PAGE;
      }
    } catch (_) {
      // keep fallback links
    }

    renderSelectedOs(selectedOs);
  }

  window.addEventListener("DOMContentLoaded", () => {
    applyTheme("obsidian", false);
    renderCallTab("group");
    renderGalleryTab("storage");
    hydrateLatestRelease();
  });
})();
