# Hướng dẫn Đóng góp cho ZaNeik

Cảm ơn bạn đã quan tâm và đóng góp cho **ZaNeik** (`zaneik`). Tài liệu này mô tả quy chuẩn kỹ thuật, phạm vi tiếp nhận và quy trình gửi Pull Request để đảm bảo mã nguồn luôn ổn định, nhẹ tài nguyên và đa nền tảng.

---

## 1. Nguyên tắc kỹ thuật bắt buộc

1. **100% Pure Rust + GPUI:** Không thêm Electron, Tauri, WebView, Dioxus, GTK, GDK, WebKitGTK hoặc Cairo vào dependency.
2. **Không chặn luồng UI chính:** Mọi tác vụ SQLite, HTTP/WebSocket, giải mã ảnh/video, băm Argon2id, đọc/ghi tệp lớn hoặc tải bản cập nhật phải chạy trên Tokio (`crate::app::spawn_bg`), sau đó đẩy kết quả về `Entity<AppStore>` và gọi `cx.notify()`.
3. **Sẵn sàng đa nền tảng (Windows · macOS · Linux):** Mọi phụ thuộc hoặc syscall đặc thù hệ điều hành (`windows-sys`, `objc2`, `wayland`, `x11`, `ksni`, `zbus`) phải được cô lập bằng `#[cfg(target_os = "...")]` và `[target.'cfg(...)'.dependencies]` trong `Cargo.toml`.
4. **Tối ưu RAM & GPU Texture:** Tuân thủ giới hạn LRU trong `src/app/media_cache.rs`, giải phóng texture khi bị loại bỏ (`drop_image`) và tránh tạo animation lặp vô hạn trên các thành phần luôn hiển thị.

---

## 2. Quy chuẩn quyền riêng tư & Phạm vi không tiếp nhận

ZaNeik chỉ hỗ trợ người dùng quản lý dữ liệu hợp lệ của chính tài khoản đang đăng nhập. Dự án **từ chối tiếp nhận** mọi Issue hoặc Pull Request liên quan đến:
- Vượt quyền riêng tư của người dùng khác (tìm tài khoản đã ẩn số điện thoại/thông tin, nhắn tin hoặc kết bạn vượt thiết lập chặn).
- Vượt giới hạn máy chủ (rate-limit bypass), gửi tin nhắn hàng loạt, spam, seeding hoặc tự động hóa nuôi tài khoản.
- Thu thập dữ liệu trái phép hoặc gửi thông tin đăng nhập/tin nhắn về máy chủ bên thứ ba.

---

## 3. Quy trình gửi Pull Request

1. **Fork** kho lưu trữ `https://github.com/toolbykien/ZaNeik-Ru` và tạo nhánh mới từ `main` (ví dụ `fix/tray-badge-size` hoặc `feat/mute-active-thread`).
2. Thực hiện thay đổi gọn gàng, bám sát phạm vi của Issue/PR; bổ sung unit test cho logic mới hoặc lỗi vừa sửa.
3. **Bắt buộc chạy cổng kiểm chứng trước khi tạo PR:**
   ```bash
   cargo check
   cargo test
   cargo test -p zalo-app
   cargo clippy --bin zaneik -- -D clippy::correctness -D clippy::let_underscore_future
   ```
4. Mở Pull Request kèm mô tả rõ: *nguyên nhân / mục đích*, *cách kiểm thử*, và *ảnh chụp màn hình* (nếu có thay đổi giao diện).

---

## 4. Giấy phép đóng góp

Mọi đóng góp gửi vào kho lưu trữ này được phân phối theo cùng giấy phép **GNU GPL v3.0 (`GPL-3.0-only`)** — xem [LICENSE](LICENSE).
