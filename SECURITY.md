# Chính sách Bảo mật — ZaNeik

**ZaNeik** được thiết kế theo triết lý *local-first* và bảo vệ quyền riêng tư tối đa cho người dùng. Chúng tôi đánh giá cao mọi báo cáo lỗ hổng bảo mật có trách nhiệm.

---

## 1. Kiến trúc bảo mật của ZaNeik

- **Mã hóa dữ liệu tại chỗ:** Cơ sở dữ liệu tin nhắn cục bộ được mã hóa bằng **SQLCipher AES-256**; khóa chủ được lưu trong **OS Keyring** (Windows Credential Manager / Apple Keychain / Linux Secret Service), không lưu cookie hay khóa phiên dạng văn bản rõ trên đĩa.
- **Bảo vệ truy cập ứng dụng:** Mã PIN 4 số khóa ứng dụng và ẩn hội thoại được băm bằng **Argon2id**.
- **Không máy chủ trung gian:** Ứng dụng chỉ kết nối trực tiếp tới hạ tầng Zalo để nhắn tin/gọi điện và truy vấn GitHub Releases công khai (`https://github.com/toolbykien/ZaNeik-Ru/releases`) khi kiểm tra bản cập nhật.
- **Xác thực Auto-Updater nghiêm ngặt:** Trình cập nhật (`src/system/updater.rs`) chỉ chấp nhận tải gói qua **HTTPS** từ `github.com/toolbykien/ZaNeik-Ru/releases/` (và các host release-asset chính thức của GitHub), đồng thời bắt buộc kiểm tra **mã băm SHA-256** và **chữ ký số Ed25519** trước khi giải nén hay thay thế tệp thực thi.

---

## 2. Các phiên bản được hỗ trợ

| Phiên bản | Trạng thái hỗ trợ bảo mật |
| :--- | :--- |
| Bản phát hành mới nhất (`latest`) | Được hỗ trợ đầy đủ |
| Các phiên bản cũ hơn | Không hỗ trợ — vui lòng cập nhật lên bản mới nhất |

---

## 3. Cách báo cáo lỗ hổng bảo mật

**Vui lòng không mở Issue công khai** cho các lỗ hổng bảo mật chưa được vá (rò rỉ khóa/phiên, vượt kiểm tra chữ ký cập nhật, thực thi mã từ xa, lỗi giải mã bộ nhớ…).

Hãy gửi báo cáo riêng tư qua **GitHub Security Advisories**:
- Truy cập: **`https://github.com/toolbykien/ZaNeik-Ru/security/advisories/new`**

Vui lòng đính kèm trong báo cáo:
1. Phiên bản ZaNeik và hệ điều hành (Windows / macOS / Linux).
2. Mô tả chi tiết lỗ hổng và mức độ ảnh hưởng.
3. Các bước tái hiện tối thiểu (PoC) hoặc đề xuất bản vá nếu có.

Chúng tôi sẽ xác nhận tiếp nhận trong thời gian sớm nhất, phối hợp kiểm chứng và phát hành bản vá trước khi công bố chi tiết lỗ hổng.
