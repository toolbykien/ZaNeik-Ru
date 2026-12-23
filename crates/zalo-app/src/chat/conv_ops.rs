use super::*;

impl AppCore {
    /// Danh sách tin đang ghim của hội thoại (1-1 `friendboard/list`,
    /// nhóm `board/pin/list`), chuẩn hoá cho banner đầu khung chat.
    pub async fn get_pinned(&self, thread_id: &str) -> Result<Value, String> {
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        if self.is_group(thread_id) {
            let host = zalo_core::api::resolve_host(&self.service_map_value(), &["group_board"])
                .unwrap_or_else(|| "https://groupboard-wpa.chat.zalo.me".to_string());
            let v = zalo_core::api::pc_get_with_cookies(
                &ctx,
                &parts.secret,
                &host,
                "/api/board/pin/list",
                &json!({"groupId": thread_id, "boardVersion": 0, "imei": parts.imei}),
                Some(&parts.cookies),
            )
            .await
            .map_err(|e| e.to_string())?;
            let items = v
                .pointer("/data/items")
                .and_then(|x| x.as_array())
                .cloned()
                .unwrap_or_default();
            return Ok(json!({"items": items.into_iter().map(normalize_topic).collect::<Vec<_>>()}));
        }
        let v = zalo_core::api::pc_get_with_cookies(
            &ctx,
            &parts.secret,
            "https://friendboard-wpa.chat.zalo.me",
            "/api/friendboard/list",
            &json!({"conversationId": thread_id, "version": 0}),
            Some(&parts.cookies),
        )
        .await
        .map_err(|e| e.to_string())?;
        let items = v
            .pointer("/data/data")
            .and_then(|x| x.as_array())
            .cloned()
            .unwrap_or_default();
        Ok(json!({"items": items.into_iter().map(normalize_topic).collect::<Vec<_>>()}))
    }

    /// Danh sách hội thoại đang ghim (sidebar) — `pinconvers/list`.
    pub async fn get_pin_conversations(&self) -> Result<Value, String> {
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let host = zalo_core::api::resolve_host(&self.service_map_value(), &["conversation"])
            .unwrap_or_else(|| "https://tt-convers-wpa.chat.zalo.me".to_string());
        let v = zalo_core::api::pc_get_with_cookies(
            &ctx,
            &parts.secret,
            &host,
            "/api/pinconvers/list",
            &json!({"imei": parts.imei}),
            Some(&parts.cookies),
        )
        .await
        .map_err(|e| e.to_string())?;
        Ok(v.get("data").cloned().unwrap_or(v))
    }

    /// Trạng thái mute của các hội thoại — `social/profile/getmute`.
    pub async fn get_mute(&self) -> Result<Value, String> {
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let host = zalo_core::api::resolve_host(&self.service_map_value(), &["profile"])
            .unwrap_or_else(|| "https://tt-profile-wpa.chat.zalo.me".to_string());
        let v = zalo_core::api::pc_get_with_cookies(
            &ctx,
            &parts.secret,
            &host,
            "/api/social/profile/getmute",
            &json!({"imei": parts.imei}),
            Some(&parts.cookies),
        )
        .await
        .map_err(|e| e.to_string())?;
        Ok(v.get("data").cloned().unwrap_or(v))
    }

    /// Ghim/bỏ ghim hội thoại trong sidebar (`pinconvers/updatev2`).
    pub async fn set_pin_conversation(&self, thread_id: &str, pinned: bool) -> Result<Value, String> {
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let prefix = if self.is_group(thread_id) { "g" } else { "u" };
        let host = zalo_core::api::resolve_host(&self.service_map_value(), &["conversation"])
            .unwrap_or_else(|| "https://tt-convers-wpa.chat.zalo.me".to_string());
        let r = zalo_core::api::pc_post(
            &ctx,
            &parts.secret,
            &host,
            "/api/pinconvers/updatev2",
            &json!({
                "actionType": if pinned { 1 } else { 2 },
                "conversations": [format!("{prefix}{thread_id}")],
                "tab": 1,
            }),
            Some(&parts.cookies),
        )
        .await
        .map_err(|e| e.to_string());
        if r.is_ok() {
            self.db.set_conversation_flags(thread_id, None, None, Some(pinned), None);
        }
        r
    }

    /// Mute/unmute hội thoại. `action`: 1 = mute, 3 = unmute; `duration` giây
    /// (-1 = mãi mãi).
    pub async fn set_mute(&self, thread_id: &str, action: i64, duration: i64) -> Result<Value, String> {
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let host = zalo_core::api::resolve_host(&self.service_map_value(), &["profile"])
            .unwrap_or_else(|| "https://tt-profile-wpa.chat.zalo.me".to_string());
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let r = zalo_core::api::pc_post(
            &ctx,
            &parts.secret,
            &host,
            "/api/social/profile/setmute",
            &json!({
                "toid": thread_id,
                "duration": duration,
                "action": action,
                "startTime": now,
                "muteType": if self.is_group(thread_id) { 2 } else { 1 },
                "imei": parts.imei,
            }),
            Some(&parts.cookies),
        )
        .await
        .map_err(|e| e.to_string());
        if r.is_ok() {
            // action 1 = mute, 3 = unmute (các action khác: không đổi cờ).
            let muted = match action {
                1 => Some(true),
                3 => Some(false),
                _ => None,
            };
            if let Some(m) = muted {
                self.db.set_conversation_flags(thread_id, None, Some(m), None, None);
            }
        }
        r
    }

    /// Ẩn/hiện hội thoại (`hiddenconvers/add-remove`).
    pub async fn set_hidden(&self, thread_id: &str, hidden: bool) -> Result<Value, String> {
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let host = zalo_core::api::resolve_host(&self.service_map_value(), &["conversation"])
            .unwrap_or_else(|| "https://tt-convers-wpa.chat.zalo.me".to_string());
        let is_group = if self.is_group(thread_id) { 1 } else { 0 };
        // Chuẩn web `updateItemHiddenChat`: add/del_threads là CHUỖI JSON của
        // mảng object `{thread_id, is_group}` — ẩn server-side (đồng bộ mọi thiết bị).
        let list = json!([{ "thread_id": thread_id, "is_group": is_group }]).to_string();
        let payload = if hidden {
            json!({ "add_threads": list, "del_threads": "[]", "imei": parts.imei })
        } else {
            json!({ "add_threads": "[]", "del_threads": list, "imei": parts.imei })
        };
        let r = zalo_core::api::pc_post(
            &ctx,
            &parts.secret,
            &host,
            "/api/hiddenconvers/add-remove",
            &payload,
            Some(&parts.cookies),
        )
        .await
        .map_err(|e| e.to_string())?;
        // Trung thực với server: ẩn THẤT BẠI phải báo rõ (trước đây nuốt lỗi +
        // trả Ok giả → hội thoại vẫn hiện trên điện thoại mà UI báo đã ẩn).
        check_zalo_ec(&r, "Ẩn hội thoại")?;
        // Cờ ẩn cục bộ chỉ ghi khi server đã xác nhận (để UI khớp mọi thiết bị).
        self.db
            .set_conversation_flags(thread_id, Some(hidden), None, None, None);
        if !hidden {
            // Bỏ ẩn: hội thoại không còn khoá PIN cục bộ nữa.
            self.db.set_conversation_pin(thread_id, None);
        }
        Ok(r)
    }

    /// Đặt mã ẩn trò chuyện CẤP TÀI KHOẢN trên server
    /// (`GET {conversation}/api/hiddenconvers/update-pin`, opcode 10050,
    /// mã hoá MD5): gửi `{new_pin: md5(pin), imei}` —
    /// tuyệt đối KHÔNG gửi mã PIN dạng thô lên máy chủ.
    /// PIN này áp dụng cho hội thoại đã ẩn trên MỌI thiết bị.
    pub async fn set_hidden_chat_pin(&self, new_pin: &str) -> Result<Value, String> {
        let pin = new_pin.trim();
        if pin.len() != 4 || !pin.chars().all(|c| c.is_ascii_digit()) {
            return Err("Mã ẩn trò chuyện gồm đúng 4 chữ số".to_string());
        }
        // Chuẩn web: server nhận MD5 hex của PIN (zalo-app đã phụ thuộc md5).
        let pin_md5 = format!("{:x}", md5::compute(pin.as_bytes()));
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let host = zalo_core::api::resolve_host(&self.service_map_value(), &["conversation"])
            .unwrap_or_else(|| "https://tt-convers-wpa.chat.zalo.me".to_string());
        let resp = zalo_core::api::pc_get_with_cookies(
            &ctx,
            &parts.secret,
            &host,
            "/api/hiddenconvers/update-pin",
            &json!({ "new_pin": pin_md5, "imei": parts.imei }),
            Some(&parts.cookies),
        )
        .await
        .map_err(|e| e.to_string())?;
        check_zalo_ec(&resp, "Đặt mã ẩn trò chuyện")?;
        // Lưu MD5 vừa đặt làm mốc server hiện tại để `sync_hidden_flags` kế
        // tiếp không tưởng nhầm là PIN đổi từ thiết bị khác (và không hạ cấp
        // Argon2id vừa đặt trên các dòng đã mở khoá).
        self.db.set_setting("server_hidden_pin_md5", &pin_md5);
        Ok(resp)
    }

    /// DEBUG probe: `hiddenconvers/add-remove` no-op (add+del rỗng — không đổi
    /// gì trên tài khoản) tới lần lượt host CONVERSATION thật và host DEV
    /// (`dev-wpa.chat.zalo.me` — web dùng host này khi flag `live_hidden_chat`
    /// tắt). Timeout 8s từng host, trả log text để in ra stdout.
    pub async fn probe_hidden_hosts(&self) -> String {
        let parts = match self.session_parts() {
            Ok(p) => p,
            Err(e) => return format!("session err: {e}"),
        };
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let hosts = [
            zalo_core::api::resolve_host(&self.service_map_value(), &["conversation"])
                .unwrap_or_else(|| "https://tt-convers-wpa.chat.zalo.me".to_string()),
            "https://dev-wpa.chat.zalo.me".to_string(),
        ];
        let mut out = String::new();
        for host in hosts {
            let t0 = std::time::Instant::now();
            let payload = json!({ "add_threads": "[]", "del_threads": "[]", "imei": parts.imei });
            let fut = zalo_core::api::pc_post(
                &ctx,
                &parts.secret,
                &host,
                "/api/hiddenconvers/add-remove",
                &payload,
                Some(&parts.cookies),
            );
            let res = match tokio::time::timeout(std::time::Duration::from_secs(8), fut).await {
                Err(_) => "TIMEOUT sau 8s".to_string(),
                Ok(Err(e)) => format!("LỖI: {e}"),
                Ok(Ok(v)) => format!("resp={v}"),
            };
            out.push_str(&format!(
                "[hidden-probe] {host} ({}ms): {res}\n",
                t0.elapsed().as_millis()
            ));
        }
        out
    }

    /// Danh sách hội thoại đã ẩn từ server (`hiddenconvers/get-all`).
    pub async fn get_hidden_conversations(&self) -> Result<Value, String> {
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let host = zalo_core::api::resolve_host(&self.service_map_value(), &["conversation"])
            .unwrap_or_else(|| "https://tt-convers-wpa.chat.zalo.me".to_string());
        let v = zalo_core::api::pc_get_with_cookies(
            &ctx,
            &parts.secret,
            &host,
            "/api/hiddenconvers/get-all",
            &json!({"imei": parts.imei}),
            Some(&parts.cookies),
        )
        .await
        .map_err(|e| e.to_string())?;
        Ok(v.get("data").cloned().unwrap_or(v))
    }

    /// Đặt / xoá mật mã ẩn hội thoại (cục bộ, 4 chữ số). `pin = None` → xoá.
    /// Trả lỗi khi PIN không đúng định dạng 4 chữ số.
    pub fn set_thread_pin(&self, thread_id: &str, pin: Option<&str>) -> Result<(), String> {
        if let Some(p) = pin.map(str::trim).filter(|p| !p.is_empty()) {
            if p.len() != 4 || !p.chars().all(|c| c.is_ascii_digit()) {
                return Err("Mật mã hội thoại gồm đúng 4 chữ số".to_string());
            }
        }
        self.db.set_conversation_pin(thread_id, pin);
        Ok(())
    }

    /// Đồng bộ cờ `hidden` + PIN MD5 cấp tài khoản từ server vào SQLite
    /// (xem `Db::sync_hidden_flags`): bỏ ẩn các hội thoại đã bỏ ẩn trên thiết
    /// bị khác (#191) và gán PIN server cho hội thoại ẩn chưa có PIN (#190).
    pub fn sync_hidden_flags(&self, hidden_ids: &[String], server_pin_md5: Option<&str>) {
        self.db.sync_hidden_flags(hidden_ids, server_pin_md5);
    }

    /// Danh sách id hội thoại đã đặt mật mã (cho `Thread.pin_protected`).
    pub fn thread_pin_ids(&self) -> Vec<String> {
        self.db.conversation_pin_ids()
    }

    /// Kiểm tra PIN nhập vào có khớp mật mã đã đặt của hội thoại (Argon2id, tương thích ngược MD5).
    /// FAIL-CLOSED tuyệt đối: từ chối ngay (`false`) nếu `thread_id` rỗng, `pin` không đúng 4 chữ số ASCII,
    /// hội thoại chưa có hàng PIN hoặc DB lỗi/đang khoá. Chỉ tự nâng cấp MD5 -> Argon2id khi khớp và DB có `owner_uid`.
    pub fn verify_thread_pin(&self, thread_id: &str, pin: &str) -> bool {
        if thread_id.trim().is_empty()
            || pin.len() != 4
            || !pin.bytes().all(|b| b.is_ascii_digit())
        {
            return false;
        }
        let Ok(Some((salt, hash))) = self.db.verify_conversation_pin_status(thread_id) else {
            return false;
        };
        let (matched, needs_upgrade) = crate::vault::verify_pin_hash(&salt, &hash, pin);
        if matched && needs_upgrade && self.db.current_owner_uid().is_some() {
            self.db.set_conversation_pin(thread_id, Some(pin));
        }
        matched
    }

    /// Đọc danh sách cấu hình tin nhắn tự xóa (`/api/conv/autodelete/getConvers`, opcode 12022).
    pub async fn get_auto_delete_convers(&self) -> Result<std::collections::HashMap<String, i64>, String> {
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let host = zalo_core::api::resolve_host(&self.service_map_value(), &["conversation", "label"])
            .unwrap_or_else(|| "https://tt-convers-wpa.chat.zalo.me".to_string());
        let v = zalo_core::api::pc_get_with_cookies(
            &ctx,
            &parts.secret,
            &host,
            "/api/conv/autodelete/getConvers",
            &json!({}),
            Some(&parts.cookies),
        )
        .await
        .map_err(|e| e.to_string())?;
        let mut out = std::collections::HashMap::new();
        let data = v.get("data").unwrap_or(&v);
        if let Some(arr) = data.get("convers").and_then(|x| x.as_array()).or_else(|| data.as_array()) {
            for item in arr {
                let id = item
                    .get("destId")
                    .or_else(|| item.get("threadId"))
                    .or_else(|| item.get("id"))
                    .and_then(|x| x.as_str().map(str::to_string).or_else(|| x.as_i64().map(|n| n.to_string())))
                    .unwrap_or_default();
                let ttl = item.get("ttl").and_then(|x| x.as_i64()).unwrap_or(0);
                if !id.is_empty() {
                    out.insert(id, ttl);
                }
            }
        }
        Ok(out)
    }

    /// Cập nhật thời gian tự xóa tin nhắn cho hội thoại (`/api/conv/autodelete/updateConvers`, opcode 12023).
    /// `ttl` tính bằng ms (`0` = Không bao giờ, `86_400_000` = 1 ngày, `604_800_000` = 7 ngày, `2_592_000_000` = 30 ngày).
    pub async fn update_auto_delete_convers(
        &self,
        thread_id: &str,
        ttl_ms: i64,
    ) -> Result<Value, String> {
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let is_group = if self.is_group(thread_id) { 1 } else { 0 };
        let host = zalo_core::api::resolve_host(&self.service_map_value(), &["conversation", "label"])
            .unwrap_or_else(|| "https://tt-convers-wpa.chat.zalo.me".to_string());
        let payload = json!({
            "threadId": thread_id,
            "isGroup": is_group,
            "ttl": ttl_ms.max(0),
            "clientLang": "vi",
        });
        let v = zalo_core::api::pc_post(
            &ctx,
            &parts.secret,
            &host,
            "/api/conv/autodelete/updateConvers",
            &payload,
            Some(&parts.cookies),
        )
        .await
        .map_err(|e| e.to_string())?;
        Ok(v.get("data").cloned().unwrap_or(v))
    }

    /// Danh sách hội thoại thuộc mục "Khác" (`archivedchat/list` trên host `label`).
    pub async fn get_archived_conversations(&self) -> Result<Value, String> {
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let host = zalo_core::api::resolve_host(&self.service_map_value(), &["label"])
            .unwrap_or_else(|| "https://tt-label-wpa.chat.zalo.me".to_string());
        let v = zalo_core::api::pc_get_with_cookies(
            &ctx,
            &parts.secret,
            &host,
            "/api/archivedchat/list",
            &json!({"version": 1, "imei": parts.imei}),
            Some(&parts.cookies),
        )
        .await
        .map_err(|e| e.to_string())?;
        Ok(v.get("data").cloned().unwrap_or(v))
    }

    /// Chuyển hội thoại sang "Khác" (`archived = true`, `actionType = 0`) hoặc
    /// về "Ưu tiên" (`archived = false`, `actionType = 1`) qua `archivedchat/update` (host `label`).
    pub async fn set_archived_conversation(
        &self,
        thread_id: &str,
        archived: bool,
    ) -> Result<Value, String> {
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let host = zalo_core::api::resolve_host(&self.service_map_value(), &["label"])
            .unwrap_or_else(|| "https://tt-label-wpa.chat.zalo.me".to_string());
        let conv_type = if self.is_group(thread_id) { 1 } else { 0 };
        let cur_ver = self
            .get_archived_conversations()
            .await
            .ok()
            .and_then(|v| {
                v.get("version")
                    .or_else(|| v.pointer("/data/version"))
                    .and_then(|x| x.as_i64())
            })
            .unwrap_or(0);
        let payload = json!({
            "actionType": if archived { 0 } else { 1 },
            "ids": [{"id": thread_id, "type": conv_type}],
            "version": cur_ver + 1,
            "imei": parts.imei,
        });
        let res = zalo_core::api::pc_post(
            &ctx,
            &parts.secret,
            &host,
            "/api/archivedchat/update",
            &payload,
            Some(&parts.cookies),
        )
        .await
        .map_err(|e| e.to_string())?;
        self.db.set_thread_archived_local(thread_id, archived);
        Ok(res)
    }

    /// Danh sách thẻ phân loại hội thoại (`convlabel/get`).
    pub async fn get_conversation_labels(&self) -> Result<Value, String> {
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let host = zalo_core::api::resolve_host(&self.service_map_value(), &["label"])
            .unwrap_or_else(|| "https://tt-label-wpa.chat.zalo.me".to_string());
        let v = zalo_core::api::pc_get_with_cookies(
            &ctx,
            &parts.secret,
            &host,
            "/api/convlabel/get",
            &json!({"imei": parts.imei}),
            Some(&parts.cookies),
        )
        .await
        .map_err(|e| e.to_string())?;
        Ok(v.get("data").cloned().unwrap_or(v))
    }

    /// Cập nhật gán thẻ phân loại hội thoại (`convlabel/update`).
    pub async fn update_conversation_labels(
        &self,
        label_data: &str,
        version: i64,
    ) -> Result<Value, String> {
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let host = zalo_core::api::resolve_host(&self.service_map_value(), &["label"])
            .unwrap_or_else(|| "https://tt-label-wpa.chat.zalo.me".to_string());
        zalo_core::api::pc_post(
            &ctx,
            &parts.secret,
            &host,
            "/api/convlabel/update",
            &json!({
                "labelData": label_data,
                "version": version,
                "imei": parts.imei,
            }),
            Some(&parts.cookies),
        )
        .await
        .map_err(|e| e.to_string())
    }

    /// Lấy danh sách hội thoại đang bị đánh dấu "Chưa đọc" thủ công (`GET /api/conv/getUnreadMark`).
    pub async fn get_unread_marks(&self) -> Result<Vec<String>, String> {
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let host = zalo_core::api::resolve_host(&self.service_map_value(), &["conversation"])
            .unwrap_or_else(|| "https://tt-convers-wpa.chat.zalo.me".to_string());
        let v = zalo_core::api::pc_get_with_cookies(
            &ctx,
            &parts.secret,
            &host,
            "/api/conv/getUnreadMark",
            &json!({}),
            Some(&parts.cookies),
        )
        .await
        .map_err(|e| e.to_string())?;
        let data = v.get("data").cloned().unwrap_or(v);
        let inner = match data.get("data") {
            Some(Value::String(s)) => serde_json::from_str::<Value>(s).unwrap_or(Value::Null),
            Some(other) => other.clone(),
            None => data,
        };
        let mut ids = Vec::new();
        for key in ["convsUser", "convsGroup"] {
            if let Some(arr) = inner.get(key).and_then(|x| x.as_array()) {
                for item in arr {
                    let id = match item.get("id") {
                        Some(Value::String(s)) => s.clone(),
                        Some(Value::Number(n)) => n.to_string(),
                        _ => item.as_str().unwrap_or("").to_string(),
                    };
                    if !id.is_empty() && id != "0" {
                        ids.push(id);
                    }
                }
            }
        }
        Ok(ids)
    }

    /// Đánh dấu chưa đọc / đã đọc hội thoại (`conv/addUnreadMark` | `conv/removeUnreadMark`)
    /// theo cấu trúc bọc `{"param": JSON.stringify(...)}`.
    pub async fn set_unread_mark(&self, thread_id: &str, unread: bool) -> Result<Value, String> {
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let host = zalo_core::api::resolve_host(&self.service_map_value(), &["conversation"])
            .unwrap_or_else(|| "https://tt-convers-wpa.chat.zalo.me".to_string());
        let is_group = self.is_group(thread_id);
        let ts = now_millis();
        let (path, payload) = if unread {
            let entry = json!({
                "id": thread_id,
                "cliMsgId": ts.to_string(),
                "fromUid": "0",
                "ts": ts,
            });
            (
                "/api/conv/addUnreadMark",
                json!({
                    "param": json!({
                        "convsGroup": if is_group { json!([entry]) } else { json!([]) },
                        "convsUser": if is_group { json!([]) } else { json!([entry]) },
                        "imei": parts.imei,
                    }).to_string(),
                }),
            )
        } else {
            let data_entry = json!({ "id": thread_id, "ts": ts });
            (
                "/api/conv/removeUnreadMark",
                json!({
                    "param": json!({
                        "convsGroup": if is_group { json!([thread_id]) } else { json!([]) },
                        "convsUser": if is_group { json!([]) } else { json!([thread_id]) },
                        "convsGroupData": if is_group { json!([data_entry]) } else { json!([]) },
                        "convsUserData": if is_group { json!([]) } else { json!([data_entry]) },
                    }).to_string(),
                }),
            )
        };
        let r = zalo_core::api::pc_post(
            &ctx,
            &parts.secret,
            &host,
            path,
            &payload,
            Some(&parts.cookies),
        )
        .await
        .map_err(|e| e.to_string());
        if r.is_ok() {
            if unread {
                self.db.mark_thread_unread(thread_id);
            } else {
                self.db.mark_thread_read(thread_id);
            }
        }
        r
    }

    /// Xoá lịch sử hội thoại phía máy này (`message/deleteconver` hoặc `group/deleteconver`).
    pub async fn delete_conversation(&self, thread_id: &str) -> Result<Value, String> {
        let parts = self.session_parts()?;
        let guard = self.session_guard_for_uid(parts.uid.clone());
        let thread_id = thread_id.trim();
        if thread_id.is_empty() {
            return Err("Thiếu mã hội thoại".into());
        }
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let is_group = self.is_group(thread_id);
        let cutoff = self.db.thread_delete_cutoff(thread_id)?;
        let latest = self.db.history(thread_id, None, None, 1)?.pop();
        if !self.check_session_guard(&guard) {
            return Err("phiên đã thay đổi".into());
        }
        let last_msg_id = latest
            .as_ref()
            .and_then(|m| m.get("msgId").or_else(|| m.get("msg_id")).and_then(|x| x.as_str()))
            .filter(|s| !s.is_empty())
            .unwrap_or("0")
            .to_string();
        let last_cli_id = latest
            .as_ref()
            .and_then(|m| m.get("cliMsgId").or_else(|| m.get("cli_msg_id")).and_then(|x| x.as_str()))
            .filter(|s| !s.is_empty())
            .unwrap_or("0")
            .to_string();
        let last_ts = latest
            .as_ref()
            .and_then(|m| m.get("ts").and_then(|x| x.as_i64()))
            .unwrap_or(0);
        let owner_id = latest
            .as_ref()
            .and_then(|m| m.get("senderUid").and_then(|x| x.as_str()))
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| {
                let from_me = latest
                    .as_ref()
                    .and_then(|m| m.get("from").and_then(|x| x.as_str()))
                    == Some("me");
                if from_me {
                    ctx.uid.clone().unwrap_or_else(|| "0".to_string())
                } else {
                    thread_id.to_string()
                }
            });
        let conver = json!({
            "ownerId": owner_id,
            "cliMsgId": last_cli_id,
            "globalMsgId": last_msg_id,
            "ts": last_ts,
        });
        let smap = self.service_map_value();
        let (host, path, payload) = if is_group {
            let host = zalo_core::api::resolve_host(&smap, &["group"])
                .unwrap_or_else(|| "https://tt-group-wpa.chat.zalo.me".to_string());
            (
                host,
                "/api/group/deleteconver",
                json!({
                    "grid": thread_id,
                    "cliMsgId": last_cli_id,
                    "conver": conver,
                    "onlyMe": 1,
                    "imei": parts.imei,
                }),
            )
        } else {
            let host = zalo_core::api::resolve_host(&smap, &["chat", "chat4"])
                .unwrap_or_else(|| "https://tt-chat4-wpa.chat.zalo.me".to_string());
            (
                host,
                "/api/message/deleteconver",
                json!({
                    "toid": thread_id,
                    "cliMsgId": last_cli_id,
                    "conver": conver,
                    "onlyMe": 1,
                    "imei": parts.imei,
                }),
            )
        };
        let r = zalo_core::api::pc_post(
            &ctx,
            &parts.secret,
            &host,
            path,
            &payload,
            Some(&parts.cookies),
        )
        .await
        .map_err(|e| e.to_string())?;
        if !self.check_session_guard(&guard) {
            return Err("phiên đã thay đổi".into());
        }
        self.db
            .delete_thread_local(thread_id, cutoff, guard.db_gen)
            .map_err(|e| format!("Chưa xoá được lịch sử trên máy: {e}"))?;
        Ok(r)
    }

    fn alias_cache_slot() -> &'static std::sync::Mutex<((u64, String), std::collections::HashMap<String, String>)> {
        static ALIAS_CACHE: std::sync::OnceLock<
            std::sync::Mutex<((u64, String), std::collections::HashMap<String, String>)>,
        > = std::sync::OnceLock::new();
        ALIAS_CACHE.get_or_init(|| {
            std::sync::Mutex::new(((0, String::new()), std::collections::HashMap::new()))
        })
    }

    fn alias_cache_key(&self) -> (u64, String) {
        let guard = self.session_guard();
        (guard.session_gen, guard.uid)
    }

    /// Mở rộng map alias sang cả hai dạng khoá uid số ↔ globalId 32 ký tự (#146):
    /// `alias/list/v2` có thể khoá theo dạng khác với thread id số dùng ở sidebar/contacts,
    /// khiến các lookup đơn khoá trượt và tên gợi nhớ thua tên đối phương tự đặt.
    /// Khoá đã tồn tại không bị ghi đè.
    pub(crate) fn expand_alias_keys(
        map: &std::collections::HashMap<String, String>,
        uid_to_global: &std::collections::HashMap<String, String>,
    ) -> std::collections::HashMap<String, String> {
        let mut out = map.clone();
        if uid_to_global.is_empty() {
            return out;
        }
        let global_to_uid: std::collections::HashMap<&str, &str> = uid_to_global
            .iter()
            .map(|(u, g)| (g.as_str(), u.as_str()))
            .collect();
        for (key, alias) in map {
            if let Some(g) = uid_to_global.get(key) {
                out.entry(g.clone()).or_insert_with(|| alias.clone());
            } else if let Some(u) = global_to_uid.get(key.as_str()) {
                out.entry(u.to_string()).or_insert_with(|| alias.clone());
            }
        }
        out
    }

    pub(crate) fn replace_alias_cache(&self, map: &std::collections::HashMap<String, String>) {
        let key = self.alias_cache_key();
        if let Ok(mut g) = Self::alias_cache_slot().lock() {
            *g = (key, map.clone());
        }
        if let Ok(js) = serde_json::to_string(map) {
            self.db.set_setting("user_aliases", &js);
        }
    }

    pub fn cached_aliases_for_session(&self) -> std::collections::HashMap<String, String> {
        let key = self.alias_cache_key();
        Self::alias_cache_slot()
            .lock()
            .ok()
            .filter(|g| g.0 == key && !g.1.is_empty())
            .map(|g| g.1.clone())
            .or_else(|| {
                self.db
                    .setting("user_aliases")
                    .and_then(|s| serde_json::from_str(&s).ok())
            })
            .unwrap_or_default()
    }

    pub(crate) fn update_alias_cache_entry(&self, user_id: &str, alias: &str) {
        let uid = user_id.trim();
        if uid.is_empty() {
            return;
        }
        let key = self.alias_cache_key();
        let clean = alias.trim();
        let serialized = {
            let Ok(mut g) = Self::alias_cache_slot().lock() else {
                return;
            };
            if g.0 != key {
                let loaded: std::collections::HashMap<String, String> = self
                    .db
                    .setting("user_aliases")
                    .and_then(|s| serde_json::from_str(&s).ok())
                    .unwrap_or_default();
                *g = (key, loaded);
            }
            if clean.is_empty() {
                g.1.remove(uid);
            } else {
                g.1.insert(uid.to_string(), clean.to_string());
            }
            serde_json::to_string(&g.1).ok()
        };
        if let Some(js) = serialized {
            self.db.set_setting("user_aliases", &js);
        }
    }

    /// Danh sách tên gợi nhớ đã đặt cho bạn bè (`GET {alias}/api/alias/list/v2`, 12205).
    /// Phân trang đầy đủ (`page 1..=20`, mỗi trang 200) và kiểm tra `error_code` để không xoá nhầm cache khi API lỗi.
    pub async fn get_aliases(&self) -> Result<std::collections::HashMap<String, String>, String> {
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let host = zalo_core::api::resolve_host(&self.service_map_value(), &["alias"])
            .unwrap_or_else(|| "https://alias-wpa.chat.zalo.me".to_string());
        let mut map = std::collections::HashMap::new();
        const PAGE_SIZE: usize = 200;
        const MAX_PAGES: u32 = 20;
        for page in 1..=MAX_PAGES {
            let v = match zalo_core::api::pc_get_with_cookies(
                &ctx,
                &parts.secret,
                &host,
                "/api/alias/list/v2",
                &json!({ "page": page, "count": PAGE_SIZE, "src": -1, "imei": parts.imei }),
                Some(&parts.cookies),
            )
            .await
            {
                Ok(v) => v,
                Err(e) if page == 1 => return Err(e.to_string()),
                Err(_) => break,
            };
            if let Err(e) = check_zalo_ec(&v, "Tải tên gợi nhớ") {
                if page == 1 {
                    return Err(e);
                }
                break;
            }
            let items = v
                .pointer("/data/items")
                .or_else(|| v.get("items"))
                .and_then(Value::as_array);
            let Some(arr) = items else {
                break;
            };
            let before = map.len();
            for item in arr {
                let uid = item
                    .get("userId")
                    .or_else(|| item.get("friendId"))
                    .or_else(|| item.get("uid"))
                    .or_else(|| item.get("id"))
                    .map(|x| match x {
                        Value::String(s) => s.trim().to_string(),
                        Value::Number(n) => n.to_string(),
                        _ => String::new(),
                    })
                    .unwrap_or_default();
                let alias = item
                    .get("alias")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string();
                if !uid.is_empty() && !alias.is_empty() {
                    map.insert(uid, alias);
                }
            }
            if arr.len() < PAGE_SIZE || map.len() == before {
                break;
            }
        }
        // Mở rộng sang cả hai dạng khoá uid/globalId để mọi lookup đơn khoá phía sau
        // (sidebar, contacts) đều trúng bất kể server khoá alias theo dạng nào (#146).
        let uid_to_global = self.friend_global_ids().await;
        Ok(Self::expand_alias_keys(&map, &uid_to_global))
    }

    /// Đặt/xoá tên gợi nhớ cho bạn (`GET /api/alias/update` 12201 | `GET /api/alias/remove` 12202).
    pub async fn set_alias(&self, user_id: &str, alias: &str) -> Result<Value, String> {
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let host = zalo_core::api::resolve_host(&self.service_map_value(), &["alias"])
            .unwrap_or_else(|| "https://alias-wpa.chat.zalo.me".to_string());
        let clean = alias.trim();
        let (path, payload) = if clean.is_empty() {
            (
                "/api/alias/remove",
                json!({ "friendId": user_id, "imei": parts.imei }),
            )
        } else {
            (
                "/api/alias/update",
                json!({ "friendId": user_id, "alias": clean, "imei": parts.imei }),
            )
        };
        let resp = zalo_core::api::pc_get_with_cookies(
            &ctx,
            &parts.secret,
            &host,
            path,
            &payload,
            Some(&parts.cookies),
        )
        .await
        .map_err(|e| e.to_string())?;
        check_zalo_ec(&resp, "Đặt tên gợi nhớ")?;
        self.update_alias_cache_entry(user_id, clean);
        // Ghi cả dạng khoá còn lại (uid ↔ globalId) như khi nạp toàn bộ map (#146).
        let uid_to_global = self.friend_global_ids().await;
        let alt = if looks_like_global_id(user_id.trim()) {
            uid_to_global
                .iter()
                .find(|(_, g)| g.as_str() == user_id.trim())
                .map(|(u, _)| u.clone())
        } else {
            uid_to_global.get(user_id.trim()).cloned()
        };
        if let Some(alt) = alt {
            self.update_alias_cache_entry(&alt, clean);
        }
        self.invalidate_friends_cache();
        Ok(resp)
    }

    /// Endpoint `/api/social/friend/onlines` (11290) đã bị Zalo đóng (HTTP 404 Not Found).
    /// Giữ chữ ký tương thích trả danh sách rỗng để không bắn request 404 dư thừa; trạng thái
    /// hoạt động thực tế dùng `/api/social/profile/lastOnline` (12090) + `lastActionTime`.
    pub async fn get_friend_onlines(&self) -> Result<Value, String> {
        Ok(json!({ "onlines": [], "retired": true }))
    }

    /// Trạng thái hoạt động / lần truy cập cuối của 1 người (`GET {profile}/api/social/profile/lastOnline`, 12090).
    /// Quy ước `conv_type`: `1` cho hội thoại 1-1 (`0` = nhóm, `2` = OA).
    pub async fn get_last_online(&self, uid: &str) -> Result<Value, String> {
        if uid.trim().is_empty() {
            return Err("thiếu uid".to_string());
        }
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let host = zalo_core::api::resolve_host(&self.service_map_value(), &["profile"])
            .unwrap_or_else(|| "https://tt-profile-wpa.chat.zalo.me".to_string());
        let v = zalo_core::api::pc_get_with_cookies(
            &ctx,
            &parts.secret,
            &host,
            "/api/social/profile/lastOnline",
            &json!({ "uid": uid.trim(), "conv_type": 1, "imei": parts.imei }),
            Some(&parts.cookies),
        )
        .await
        .map_err(|e| e.to_string())?;
        Ok(v.get("data").cloned().unwrap_or(v))
    }

    /// Báo trạng thái hoạt động của chính tài khoản hiện tại lên máy chủ Zalo:
    /// - `active == true`: `GET {profile}/api/social/profile/ping` (`{status: 1, imei}`)
    /// - `active == false`: `GET {profile}/api/social/profile/deactive` (`{status: 0, imei}`)
    pub async fn update_active_status(&self, active: bool) -> Result<Value, String> {
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let host = zalo_core::api::resolve_host(&self.service_map_value(), &["profile"])
            .unwrap_or_else(|| "https://tt-profile-wpa.chat.zalo.me".to_string());
        let path = if active {
            "/api/social/profile/ping"
        } else {
            "/api/social/profile/deactive"
        };
        let v = zalo_core::api::pc_get_with_cookies(
            &ctx,
            &parts.secret,
            &host,
            path,
            &json!({ "status": if active { 1 } else { 0 }, "imei": parts.imei }),
            Some(&parts.cookies),
        )
        .await
        .map_err(|e| e.to_string())?;
        Ok(v.get("data").cloned().unwrap_or(v))
    }

    /// Phân tích preview liên kết (`GET {file}/api/message/parselink`, 11285),
    /// có fallback lấy OpenGraph `<title>`/`og:title`/`og:description`/`og:image`
    /// hoặc giải mã tên tệp cho link file trực tiếp nếu máy chủ Zalo không trả về
    /// tiêu đề/ảnh thật (ví dụ chỉ trả lại chính URL thô cho link Facebook/TikTok).
    pub async fn parse_link(&self, url: &str) -> Result<Value, String> {
        let clean_url = url.trim();
        if clean_url.is_empty() {
            return Err("thiếu link".to_string());
        }
        // Riêng Facebook (`facebook.com` / `fb.com` / `fb.watch`): máy chủ Zalo `parselink` thường bị
        // tường đăng nhập chặn và trả về URL thô / ảnh icon xám giữ chỗ; lấy trực tiếp OpenGraph
        // (qua crawler UA) cho tiêu đề, mô tả tiếng Việt và ảnh thumbnail chuẩn ngay lập tức.
        let is_facebook_url = url::Url::parse(clean_url)
            .ok()
            .and_then(|u| u.host_str().map(|h| h.to_ascii_lowercase()))
            .is_some_and(|h| {
                h == "facebook.com"
                    || h.ends_with(".facebook.com")
                    || h == "fb.com"
                    || h.ends_with(".fb.com")
                    || h == "fb.watch"
                    || h.ends_with(".fb.watch")
            });
        if is_facebook_url {
            if let Some(og) = self.fetch_link_og_fallback(clean_url).await {
                return Ok(og);
            }
        }
        let mut parsed_data: Option<Value> = None;
        if let Ok(parts) = self.session_parts() {
            let mut ctx: Context = parts.ctx;
            ctx.api_type = PC_API_TYPE;
            ctx.api_version = PC_API_VERSION;
            let host = zalo_core::api::resolve_host(&self.service_map_value(), &["file"])
                .unwrap_or_else(|| "https://tt-files-wpa.chat.zalo.me".to_string());
            if let Ok(v) = zalo_core::api::pc_get_with_cookies(
                &ctx,
                &parts.secret,
                &host,
                "/api/message/parselink",
                &json!({ "link": clean_url, "version": 1, "imei": parts.imei }),
                Some(&parts.cookies),
            )
            .await
            {
                let d = v.get("data").cloned().unwrap_or(v);
                let title = d.get("title").and_then(Value::as_str).unwrap_or("");
                let desc = d
                    .get("description")
                    .or_else(|| d.get("desc"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let image = d
                    .get("image")
                    .or_else(|| d.get("thumb"))
                    .or_else(|| d.get("thumbnail"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let has_real_title = is_meaningful_link_text(title, clean_url);
                let has_real_desc = is_meaningful_link_text(desc, clean_url);
                let has_real_image = !image.trim().is_empty() && !is_placeholder_link_thumb(image);
                if (has_real_title || has_real_desc) && has_real_image {
                    return Ok(d);
                }
                parsed_data = Some(d);
            }
        }
        if let Some(og) = self.fetch_link_og_fallback(clean_url).await {
            if let Some(mut base) = parsed_data {
                // Giữ trường tốt đã có từ Zalo, lấp chỗ trống/placeholder bằng OpenGraph thật.
                let base_title = base
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let base_desc = base
                    .get("description")
                    .or_else(|| base.get("desc"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let base_img = base
                    .get("image")
                    .or_else(|| base.get("thumb"))
                    .or_else(|| base.get("thumbnail"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                if let Some(obj) = base.as_object_mut() {
                    if !is_meaningful_link_text(&base_title, clean_url) {
                        if let Some(t) = og.get("title").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                            obj.insert("title".to_string(), Value::String(t.to_string()));
                        }
                    }
                    if !is_meaningful_link_text(&base_desc, clean_url) {
                        if let Some(ds) = og.get("description").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                            obj.insert("description".to_string(), Value::String(ds.to_string()));
                            obj.insert("desc".to_string(), Value::String(ds.to_string()));
                        }
                    }
                    if base_img.trim().is_empty() || is_placeholder_link_thumb(&base_img) {
                        if let Some(im) = og.get("image").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                            obj.insert("image".to_string(), Value::String(im.to_string()));
                            obj.insert("thumb".to_string(), Value::String(im.to_string()));
                        }
                    }
                    return Ok(base);
                }
            }
            return Ok(og);
        }
        parsed_data.ok_or_else(|| "không lấy được thông tin liên kết".to_string())
    }

    async fn fetch_link_og_fallback(&self, url: &str) -> Option<Value> {
        let parsed = url::Url::parse(url).ok()?;
        if !matches!(parsed.scheme(), "https" | "http") {
            return None;
        }
        let host = parsed.host_str()?.to_string();
        if host.eq_ignore_ascii_case("localhost")
            || host.starts_with("127.")
            || host.starts_with("10.")
            || host.starts_with("192.168.")
            || host == "::1"
        {
            return None;
        }
        // Link tải tệp trực tiếp (PDF/Office/Zip/Media...): giải mã tên tệp đẹp ngay lập tức.
        if let Some(seg) = parsed.path_segments().and_then(|s| s.last()) {
            let low = seg.to_ascii_lowercase();
            let file_exts = [
                ".pdf", ".doc", ".docx", ".xls", ".xlsx", ".ppt", ".pptx", ".zip", ".rar", ".7z",
                ".csv", ".txt", ".apk", ".dmg", ".exe", ".deb", ".AppImage",
            ];
            if file_exts.iter().any(|ext| low.ends_with(&ext.to_ascii_lowercase())) {
                let decoded = urlencoding_decode_lossy(seg);
                if !decoded.is_empty() {
                    let ext_label = decoded
                        .rsplit('.')
                        .next()
                        .unwrap_or("")
                        .to_ascii_uppercase();
                    return Some(json!({
                        "title": decoded,
                        "description": format!("Tệp đính kèm ({ext_label})"),
                        "host": host,
                        "url": url,
                    }));
                }
            }
        }
        static OG_CLIENT: std::sync::OnceLock<Result<reqwest::Client, String>> =
            std::sync::OnceLock::new();
        let client = OG_CLIENT
            .get_or_init(|| {
                reqwest::Client::builder()
                    .connect_timeout(std::time::Duration::from_secs(4))
                    .timeout(std::time::Duration::from_secs(8))
                    .redirect(reqwest::redirect::Policy::limited(8))
                    .pool_idle_timeout(std::time::Duration::from_secs(15))
                    .build()
                    .map_err(|e| e.to_string())
            })
            .as_ref()
            .ok()?;

        let low_host = host.to_ascii_lowercase();
        let prefer_crawler_ua = low_host.ends_with("facebook.com")
            || low_host.ends_with("fb.com")
            || low_host.ends_with("fb.watch")
            || low_host.ends_with("instagram.com")
            || low_host.ends_with("threads.net")
            || low_host.ends_with("tiktok.com")
            || low_host.ends_with("x.com")
            || low_host.ends_with("twitter.com");
        const CRAWLER_UA: &str =
            "facebookexternalhit/1.1 (+http://www.facebook.com/externalhit_uatext.php)";
        const BROWSER_UA: &str =
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
        let ua_order = if prefer_crawler_ua {
            [CRAWLER_UA, BROWSER_UA]
        } else {
            [BROWSER_UA, CRAWLER_UA]
        };

        for ua in ua_order {
            let Ok(mut resp) = client
                .get(url)
                .header(reqwest::header::USER_AGENT, ua)
                .header(
                    reqwest::header::ACCEPT,
                    "text/html,application/xhtml+xml;q=0.9,*/*;q=0.1",
                )
                .header(reqwest::header::ACCEPT_LANGUAGE, "vi-VN,vi;q=0.9,en;q=0.8")
                .send()
                .await
            else {
                continue;
            };
            if !resp.status().is_success() {
                continue;
            }
            let ctype = resp
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .to_ascii_lowercase();
            if !ctype.contains("text/html") && !ctype.contains("xhtml") {
                continue;
            }
            // Chỉ đọc stream phần `<head>` (tối đa 128 KB) rồi dừng ngay thay vì tải cả trang ~1 MB.
            let mut buf: Vec<u8> = Vec::with_capacity(32_768);
            while buf.len() < 131_072 {
                match resp.chunk().await {
                    Ok(Some(chunk)) => {
                        let remain = 131_072 - buf.len();
                        let take = chunk.len().min(remain);
                        buf.extend_from_slice(&chunk[..take]);
                        if buf.windows(7).any(|w| w.eq_ignore_ascii_case(b"</head>")) {
                            break;
                        }
                    }
                    _ => break,
                }
            }
            if buf.is_empty() {
                continue;
            }
            let html = String::from_utf8_lossy(&buf);
            let og_title = extract_html_meta(&html, "og:title")
                .or_else(|| extract_html_meta(&html, "twitter:title"))
                .or_else(|| extract_html_title_tag(&html))
                .unwrap_or_default();
            let og_desc = extract_html_meta(&html, "og:description")
                .or_else(|| extract_html_meta(&html, "twitter:description"))
                .or_else(|| extract_html_meta(&html, "description"))
                .unwrap_or_default();
            let og_img_raw = extract_html_meta(&html, "og:image")
                .or_else(|| extract_html_meta(&html, "og:image:secure_url"))
                .or_else(|| extract_html_meta(&html, "og:image:url"))
                .or_else(|| extract_html_meta(&html, "twitter:image"))
                .or_else(|| extract_html_meta(&html, "twitter:image:src"))
                .unwrap_or_default();
            // Nếu Facebook trả `lookaside.fbsbx.com` (thường gặp ở bài viết chỉ có ảnh `/share/p/`),
            // kiểm tra redirect 1 bước bằng crawler UA để lấy URL `scontent.*.fbcdn.net` trực tiếp
            // giúp cả ZaNeik lẫn điện thoại người nhận tải ảnh mượt mà.
            let og_img = if og_img_raw.contains("lookaside.fbsbx.com") {
                resolve_fb_lookaside_redirect(&og_img_raw)
                    .await
                    .unwrap_or(og_img_raw)
            } else {
                og_img_raw
            };
            let og_w: u32 = extract_html_meta(&html, "og:image:width")
                .and_then(|s| s.trim().parse().ok())
                .unwrap_or(0);
            let og_h: u32 = extract_html_meta(&html, "og:image:height")
                .and_then(|s| s.trim().parse().ok())
                .unwrap_or(0);
            let (og_title, og_desc) = if low_host == "facebook.com"
                || low_host.ends_with(".facebook.com")
                || low_host == "fb.com"
                || low_host.ends_with(".fb.com")
                || low_host == "fb.watch"
                || low_host.ends_with(".fb.watch")
            {
                clean_facebook_og(og_title, og_desc)
            } else {
                (og_title, og_desc)
            };
            let has_title = is_meaningful_link_text(&og_title, url);
            let has_desc = is_meaningful_link_text(&og_desc, url);
            if has_title || has_desc || !og_img.is_empty() {
                return Some(json!({
                    "title": if has_title { og_title } else { String::new() },
                    "description": if has_desc { og_desc } else { String::new() },
                    "image": og_img,
                    "width": og_w,
                    "height": og_h,
                    "host": host,
                    "url": url,
                }));
            }
        }
        None
    }

    /// Đăng xuất phía máy chủ Zalo (`POST https://wpa.chat.zalo.me/api/v2/login/logOut`, 12743).
    pub async fn logout_server(&self) -> Result<Value, String> {
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let now_s = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        zalo_core::api::pc_post(
            &ctx,
            &parts.secret,
            "https://wpa.chat.zalo.me",
            "/api/v2/login/logOut",
            &json!({
                "time": now_s,
                "imei": parts.imei,
                "computer_name": "ZaNeik Linux",
                "language": "vi",
            }),
            Some(&parts.cookies),
        )
        .await
        .map_err(|e| e.to_string())
    }

    /// Board version hiện tại của hội thoại 1-1 (`friendboard/list`).
    pub async fn friendboard_version(&self, thread_id: &str) -> Result<i64, String> {
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let v = zalo_core::api::pc_get_with_cookies(
            &ctx,
            &parts.secret,
            "https://friendboard-wpa.chat.zalo.me",
            "/api/friendboard/list",
            &json!({"conversationId": thread_id, "version": 0}),
            Some(&parts.cookies),
        )
        .await
        .map_err(|e| e.to_string())?;
        Ok(v.pointer("/data/version")
            .and_then(Value::as_i64)
            .unwrap_or(0))
    }

    /// Đánh dấu / bỏ đánh dấu tin — LOCAL-ONLY (xem `Db::toggle_starred`).
    pub fn toggle_star(
        &self,
        thread_id: &str,
        ts: i64,
        text: &str,
    ) -> Result<Value, String> {
        if thread_id.is_empty() {
            return Err("thiếu tham số threadId".to_string());
        }
        if text.is_empty() {
            return Err("thiếu tham số text".to_string());
        }
        match self.db.toggle_starred(thread_id, ts, text) {
            Some(true) => Ok(json!({"ok": true, "starred": true})),
            Some(false) => Ok(json!({"ok": true, "starred": false})),
            None => Err("không tìm thấy tin trong DB local".to_string()),
        }
    }

    /// Tạo nhắc hẹn (menu "Tạo nhắc hẹn"). 1-1: `board/oneone/create`,
    /// nhóm: `board/topic/createv2`. Trả về gồm reminderId để xoá sau.
    pub async fn reminder_create(
        &self,
        thread_id: &str,
        title: &str,
        start_ms: i64,
        emoji: &str,
    ) -> Result<Value, String> {
        if thread_id.is_empty() {
            return Err("thiếu tham số threadId".to_string());
        }
        if title.is_empty() {
            return Err("thiếu tham số title".to_string());
        }
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let imei = ctx.imei.clone().unwrap_or_default();
        let uid = ctx.uid.clone().unwrap_or_default();
        let start = if start_ms > 0 { start_ms } else { now_millis() };
        let emo = if emoji.is_empty() { "⏰" } else { emoji };
        let host = zalo_core::api::resolve_host(&self.service_map_value(), &["group_board"])
            .unwrap_or_else(|| "https://groupboard-wpa.chat.zalo.me".to_string());
        let (path, payload) = if self.is_group(thread_id) {
            (
                "/api/board/topic/createv2",
                json!({
                    "grid": thread_id, "type": 0, "color": -16245706, "emoji": emo,
                    "startTime": start, "duration": -1,
                    "params": serde_json::to_string(&json!({"title": title})).unwrap_or_default(),
                    "repeat": 0, "src": 1, "imei": imei, "pinAct": 0,
                }),
            )
        } else {
            (
                "/api/board/oneone/create",
                json!({
                    "objectData": serde_json::to_string(&json!({
                        "toUid": thread_id, "type": 0, "color": -16245706, "emoji": emo,
                        "startTime": start, "duration": -1,
                        "params": { "title": title }, "needPin": false, "repeat": 0,
                        "creatorUid": uid, "src": 1,
                    }))
                    .unwrap_or_default(),
                    "imei": imei,
                }),
            )
        };
        zalo_core::api::pc_post(&ctx, &parts.secret, &host, path, &payload, Some(&parts.cookies))
            .await
            .map_err(|e| e.to_string())
    }

    /// Xoá nhắc hẹn đã tạo (dọn sau probe / menu sau này).
    pub async fn reminder_remove(
        &self,
        thread_id: &str,
        reminder_id: &str,
    ) -> Result<Value, String> {
        if thread_id.is_empty() {
            return Err("thiếu tham số threadId".to_string());
        }
        if reminder_id.is_empty() {
            return Err("thiếu tham số reminderId".to_string());
        }
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let imei = ctx.imei.clone().unwrap_or_default();
        let host = zalo_core::api::resolve_host(&self.service_map_value(), &["group_board"])
            .unwrap_or_else(|| "https://groupboard-wpa.chat.zalo.me".to_string());
        let is_group = self.is_group(thread_id);
        let (path, payload) = if is_group {
            (
                "/api/board/topic/remove",
                json!({"grid": thread_id, "topicId": reminder_id, "imei": imei}),
            )
        } else {
            // 1-1: đúng chuẩn Zalo Web/zca-js (`uid` + `reminderId`, không kèm `imei`).
            (
                "/api/board/oneone/remove",
                json!({"uid": thread_id, "reminderId": reminder_id}),
            )
        };
        let resp = zalo_core::api::pc_post(
            &ctx,
            &parts.secret,
            &host,
            path,
            &payload,
            Some(&parts.cookies),
        )
        .await
        .map_err(|e| e.to_string())?;
        check_zalo_ec(&resp, "Xoá nhắc hẹn")?;
        self.db.record_deleted_reminder(reminder_id);
        Ok(resp)
    }

    /// Cập nhật nhắc hẹn đã có (1-1: `/api/board/oneone/update`, nhóm: `/api/board/topic/updatev2`).
    pub async fn reminder_edit(
        &self,
        thread_id: &str,
        reminder_id: &str,
        title: &str,
        start_ms: i64,
        emoji: &str,
    ) -> Result<Value, String> {
        if thread_id.is_empty() {
            return Err("thiếu tham số threadId".to_string());
        }
        if reminder_id.is_empty() {
            return Err("thiếu tham số reminderId".to_string());
        }
        if title.trim().is_empty() {
            return Err("thiếu nội dung nhắc hẹn".to_string());
        }
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let imei = ctx.imei.clone().unwrap_or_default();
        let start = if start_ms > 0 { start_ms } else { now_millis() };
        let emo = if emoji.is_empty() { "⏰" } else { emoji };
        let host = zalo_core::api::resolve_host(&self.service_map_value(), &["group_board"])
            .unwrap_or_else(|| "https://groupboard-wpa.chat.zalo.me".to_string());
        let (path, payload) = if self.is_group(thread_id) {
            (
                "/api/board/topic/updatev2",
                json!({
                    "grid": thread_id,
                    "type": 0,
                    "color": -16777216,
                    "emoji": emo,
                    "startTime": start,
                    "duration": -1,
                    "params": serde_json::to_string(&json!({"title": title.trim()})).unwrap_or_default(),
                    "topicId": reminder_id,
                    "repeat": 0,
                    "imei": imei,
                    "pinAct": 2,
                }),
            )
        } else {
            (
                "/api/board/oneone/update",
                json!({
                    "objectData": serde_json::to_string(&json!({
                        "toUid": thread_id,
                        "type": 0,
                        "color": -16777216,
                        "emoji": emo,
                        "startTime": start,
                        "duration": -1,
                        "params": { "title": title.trim() },
                        "needPin": false,
                        "reminderId": reminder_id,
                        "repeat": 0,
                    }))
                    .unwrap_or_default(),
                }),
            )
        };
        let resp = zalo_core::api::pc_post(
            &ctx,
            &parts.secret,
            &host,
            path,
            &payload,
            Some(&parts.cookies),
        )
        .await
        .map_err(|e| e.to_string())?;
        check_zalo_ec(&resp, "Sửa nhắc hẹn")?;
        Ok(resp)
    }

    /// Dò endpoint (dev only, gate `ZALO_SIDECAR_DEBUG=1` ở dispatch):
    /// POST/GET thô tuỳ ý qua session hiện tại. Không dùng cho prod.
    pub async fn debug_raw(
        &self,
        host_key: &str,
        path: &str,
        method: &str,
        payload: &Value,
    ) -> Result<Value, String> {
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let keys: Vec<&str> = host_key.split(',').collect();
        let host = if host_key == "login" {
            "https://wpa.chat.zalo.me".to_string()
        } else if host_key.starts_with("http") {
            host_key.to_string()
        } else {
            zalo_core::api::resolve_host(&self.service_map_value(), &keys)
                .ok_or_else(|| format!("không có host cho key {host_key}"))?
        };
        if method == "GET" {
            zalo_core::api::pc_get_with_cookies(&ctx, &parts.secret, &host, path, payload, Some(&parts.cookies))
                .await
                .map_err(|e| e.to_string())
        } else {
            zalo_core::api::pc_post(&ctx, &parts.secret, &host, path, payload, Some(&parts.cookies))
                .await
                .map_err(|e| e.to_string())
        }
    }

    /// Giải `params` (b64url AES) của request web đã bắt được bằng secret session
    /// hiện tại — dev only, gate `ZALO_SIDECAR_DEBUG=1` ở dispatch.
    pub fn debug_decode(&self, data: &str) -> Result<Value, String> {
        let parts = self.session_parts()?;
        let plain = zalo_core::crypto::decode_aes_secret(&parts.secret, data)
            .map_err(|e| e.to_string())?;
        match serde_json::from_str::<Value>(&plain) {
            Ok(v) => Ok(v),
            Err(_) => Ok(json!({ "plain": plain })),
        }
    }
    pub async fn reminder_list(&self, thread_id: &str) -> Result<Value, String> {
        if thread_id.is_empty() {
            return Err("thiếu tham số threadId".to_string());
        }
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let imei = ctx.imei.clone().unwrap_or_default();
        let host = zalo_core::api::resolve_host(&self.service_map_value(), &["group_board"])
            .unwrap_or_else(|| "https://groupboard-wpa.chat.zalo.me".to_string());
        let (path, payload) = if self.is_group(thread_id) {
            (
                "/api/board/listReminder",
                json!({"objectData": serde_json::to_string(&json!({
                    "group_id": thread_id, "board_type": 1, "page": 1,
                    "count": 20, "last_id": 0, "last_type": 0,
                }))
                .unwrap_or_default(), "imei": imei}),
            )
        } else {
            (
                "/api/board/oneone/list",
                json!({"objectData": serde_json::to_string(&json!({
                    "uid": thread_id, "board_type": 1, "page": 1,
                    "count": 20, "last_id": 0, "last_type": 0,
                }))
                .unwrap_or_default()}),
            )
        };
        let resp = zalo_core::api::pc_get_with_cookies(
            &ctx,
            &parts.secret,
            &host,
            path,
            &payload,
            Some(&parts.cookies),
        )
        .await
        .map_err(|e| e.to_string())?;
        // Nhóm chưa từng có nhắc hẹn: Zalo trả `{"error_code":-1,"data":"[]"}` — chuẩn hoá thành danh sách rỗng hợp lệ.
        if resp.get("error_code").and_then(Value::as_i64) == Some(-1)
            && resp
                .get("data")
                .map(|d| d.as_str() == Some("[]") || d.as_array().is_some_and(Vec::is_empty))
                .unwrap_or(false)
        {
            return Ok(json!({ "error_code": 0, "data": [] }));
        }
        Ok(resp)
    }

    /// Thông tin + thành viên nhóm: ưu tiên `GET /api/group/getgi/v2` (trả đầy đủ
    /// `currentMems[]` kèm tên + avatar thành viên), fallback `POST /api/group/getmg-v2`.
    pub async fn group_info(&self, group_id: &str) -> Result<Value, String> {
        let group_id = normalize_group_id(group_id);
        if group_id.is_empty() {
            return Err("id nhóm trống".to_string());
        }
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let host = zalo_core::api::resolve_host(&self.service_map_value(), &["group"])
            .unwrap_or_else(|| "https://tt-group-wpa.chat.zalo.me".to_string());
        let mut used_getmg = false;
        let fetch_getmg = || async {
            let mut grid = serde_json::Map::new();
            grid.insert(group_id.clone(), json!(0));
            let payload = json!({
                "gridVerMap": Value::Object(grid).to_string(),
                "imei": parts.imei,
            });
            zalo_core::api::pc_post(
                &ctx,
                &parts.secret,
                &host,
                "/api/group/getmg-v2",
                &payload,
                Some(&parts.cookies),
            )
            .await
            .map_err(|e| e.to_string())
        };
        let has_valid_gi = |v: &Value| -> bool {
            let ec = v.get("error_code").and_then(Value::as_i64).unwrap_or(0);
            if ec != 0 {
                return false;
            }
            v.pointer("/data/gridInfoMap")
                .and_then(Value::as_object)
                .is_some_and(|m| !m.is_empty())
                || v.pointer("/data/groupInfoMap")
                    .and_then(Value::as_object)
                    .is_some_and(|m| !m.is_empty())
                || v.get("data")
                    .and_then(Value::as_object)
                    .is_some_and(|o| {
                        o.get("name").is_some()
                            || o.get("gname").is_some()
                            || o.get("currentMems").is_some()
                            || o.get("memVerList").is_some()
                            || o.get("totalMember").is_some()
                    })
        };
        let mut raw = match zalo_core::api::pc_get_with_cookies(
            &ctx,
            &parts.secret,
            &host,
            "/api/group/getgi/v2",
            &json!({
                "grid": group_id,
                "avatar_size": 120,
                "member_avatar_size": 60,
                "mpage": 1,
                "mcount": 100,
                "imei": parts.imei,
            }),
            Some(&parts.cookies),
        )
        .await
        {
            Ok(v) if has_valid_gi(&v) => v,
            _ => {
                used_getmg = true;
                fetch_getmg().await?
            }
        };
        let mut out = normalize_group_info(&raw, &group_id);
        let mems_empty = out
            .get("members")
            .and_then(Value::as_array)
            .map(|a| a.is_empty())
            .unwrap_or(true);
        let desc_field_present = raw
            .pointer("/data/desc")
            .or_else(|| raw.pointer("/data/gdesc"))
            .or_else(|| raw.pointer("/data/description"))
            .or_else(|| raw.pointer(&format!("/data/gridInfoMap/{group_id}/desc")))
            .or_else(|| raw.pointer(&format!("/data/gridInfoMap/{group_id}/gdesc")))
            .is_some();
        let desc_empty = out
            .get("desc")
            .and_then(Value::as_str)
            .map(|s| s.trim().is_empty())
            .unwrap_or(true);
        let mut mg_raw_extra: Option<Value> = None;
        if (mems_empty || (desc_empty && !desc_field_present)) && !used_getmg {
            if let Ok(mg_raw) = fetch_getmg().await {
                if has_valid_gi(&mg_raw) {
                    let mg_out = normalize_group_info(&mg_raw, &group_id);
                    let mg_has_mems = mg_out
                        .get("members")
                        .and_then(Value::as_array)
                        .is_some_and(|a| !a.is_empty());
                    if (mems_empty && mg_has_mems)
                        || out.get("name").and_then(Value::as_str).unwrap_or("").is_empty()
                    {
                        raw = mg_raw;
                        out = mg_out;
                    } else {
                        // Bổ sung `desc` (và `avatar`/`total` nếu thiếu) từ `getmg-v2` vì `getgi/v2`
                        // thường bỏ trống mô tả nhóm.
                        if desc_empty {
                            if let Some(d) = mg_out
                                .get("desc")
                                .and_then(Value::as_str)
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                            {
                                out["desc"] = json!(d);
                            }
                        }
                        // Giữ thêm payload `getmg-v2` để trích `memVerList`/`memberIds`/`adminIds`
                        // cho các nhóm cộng đồng bật `lockViewMember = 1` (như THÔNG TIN BQT-BQL).
                        mg_raw_extra = Some(mg_raw);
                    }
                }
            }
        }

        // Bổ sung hồ sơ thật cho các thành viên thiếu avatar/tên hoặc từ `memVerList`/`memberIds`/`adminIds`/`creatorId`
        // (khi `getgi/v2` / `getmg-v2` chỉ trả ID hoặc nhóm cộng đồng bật `lockViewMember = 1`).
        let mut missing_uids: Vec<String> = Vec::new();
        let mut known_uids: std::collections::HashSet<String> = std::collections::HashSet::new();
        if let Some(mems) = out.get("members").and_then(Value::as_array) {
            for m in mems {
                let uid = m.get("uid").and_then(Value::as_str).unwrap_or("").trim();
                if uid.is_empty() {
                    continue;
                }
                known_uids.insert(uid.to_string());
                let mname = m.get("name").and_then(Value::as_str).unwrap_or("").trim();
                let mav = m.get("avatar").and_then(Value::as_str).unwrap_or("").trim();
                if mav.is_empty() || mname.is_empty() || mname == uid {
                    missing_uids.push(uid.to_string());
                }
            }
        }
        // Trích thêm UID từ `memVerList`, `memberIds`, `adminIds`, `creatorId` của cả `getgi/v2` lẫn `getmg-v2`.
        if known_uids.len() < 40 {
            let mut push_uid = |raw_u: &str| {
                let uid = raw_u.split('_').next().unwrap_or("").trim();
                if !uid.is_empty()
                    && uid != "0"
                    && !known_uids.contains(uid)
                    && !missing_uids.iter().any(|x| x == uid)
                {
                    missing_uids.push(uid.to_string());
                }
            };
            // Luôn ưu tiên trưởng nhóm + phó nhóm từ `out` trước (kể cả khi `lockViewMember = 1`).
            if let Some(cid) = out.get("creator_id").and_then(Value::as_str) {
                push_uid(cid);
            }
            if let Some(aids) = out.get("admin_ids").and_then(Value::as_array) {
                for v in aids {
                    push_uid(&id_text(Some(v)));
                }
            }
            for src in std::iter::once(&raw).chain(mg_raw_extra.iter()) {
                let info_obj = src
                    .pointer("/data/gridInfoMap")
                    .or_else(|| src.pointer("/data/groupInfoMap"))
                    .or_else(|| src.pointer("/gridInfoMap"))
                    .or_else(|| src.pointer("/groupInfoMap"))
                    .and_then(Value::as_object)
                    .and_then(|m| m.get(&group_id).or_else(|| m.values().next()))
                    .or_else(|| src.get("data"));
                if let Some(o) = info_obj {
                    if let Some(cid) = o.get("creatorId").or_else(|| o.get("creator")) {
                        push_uid(&id_text(Some(cid)));
                    }
                    for arr_key in ["adminIds", "memberIds", "memVerList", "topMember"] {
                        if let Some(arr) = o.get(arr_key).and_then(Value::as_array) {
                            for item in arr.iter().take(100) {
                                push_uid(&id_text(Some(item)));
                            }
                        }
                    }
                }
            }
        }
        if !missing_uids.is_empty() {
            missing_uids.truncate(100);
            let mut hydrated = self.user_profiles_bulk(&missing_uids).await;
            let still_unhydrated: Vec<String> = missing_uids
                .iter()
                .filter(|uid| {
                    hydrated
                        .get(*uid)
                        .map(|prof| {
                            let pname = prof
                                .get("dName")
                                .or_else(|| prof.get("displayName"))
                                .or_else(|| prof.get("zaloName"))
                                .or_else(|| prof.get("name"))
                                .and_then(Value::as_str)
                                .map(str::trim)
                                .unwrap_or("");
                            let pav = prof
                                .get("avatar")
                                .or_else(|| prof.get("avt"))
                                .and_then(Value::as_str)
                                .map(str::trim)
                                .unwrap_or("");
                            pname.is_empty() || pname == uid.as_str() || pav.is_empty()
                        })
                        .unwrap_or(true)
                })
                .cloned()
                .collect();
            if !still_unhydrated.is_empty() {
                let grp_hydrated = self.group_member_profiles_bulk(&still_unhydrated).await;
                for (k, v) in grp_hydrated {
                    hydrated.entry(k).or_insert(v);
                }
            }
            let local_names = self.db.user_names();
            if !hydrated.is_empty() || !local_names.is_empty() {
                let creator_id = out
                    .get("creator_id")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let admin_ids: Vec<String> = out
                    .get("admin_ids")
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(Value::as_str)
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                if let Some(mems) = out.get_mut("members").and_then(Value::as_array_mut) {
                    let mut present: std::collections::HashSet<String> =
                        std::collections::HashSet::new();
                    for m in mems.iter_mut() {
                        let uid = m
                            .get("uid")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        present.insert(uid.clone());
                        if let Some(prof) = hydrated.get(&uid) {
                            let pname = prof
                                .get("dName")
                                .or_else(|| prof.get("displayName"))
                                .or_else(|| prof.get("zaloName"))
                                .or_else(|| prof.get("name"))
                                .and_then(Value::as_str)
                                .map(str::trim)
                                .unwrap_or("");
                            let pav = clean_media_url(
                                prof.get("avatar")
                                    .or_else(|| prof.get("avt"))
                                    .and_then(Value::as_str)
                                    .unwrap_or(""),
                            );
                            let pgid = prof
                                .get("globalId")
                                .or_else(|| prof.get("global_id"))
                                .and_then(Value::as_str)
                                .unwrap_or("");
                            if let Some(obj) = m.as_object_mut() {
                                let cur_n = obj.get("name").and_then(Value::as_str).unwrap_or("");
                                if !pname.is_empty() && (cur_n.is_empty() || cur_n == uid) {
                                    obj.insert("name".to_string(), json!(pname));
                                }
                                let cur_av =
                                    obj.get("avatar").and_then(Value::as_str).unwrap_or("");
                                if !pav.is_empty() && cur_av.is_empty() {
                                    obj.insert("avatar".to_string(), json!(pav));
                                }
                                let cur_g =
                                    obj.get("global").and_then(Value::as_str).unwrap_or("");
                                if !pgid.is_empty() && cur_g.is_empty() {
                                    obj.insert("global".to_string(), json!(pgid));
                                }
                            }
                        }
                        if let Some(obj) = m.as_object_mut() {
                            let cur_n = obj
                                .get("name")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .trim()
                                .to_string();
                            if cur_n.is_empty() || cur_n == uid {
                                if let Some(ln) = local_names
                                    .get(&uid)
                                    .map(|s| s.trim())
                                    .filter(|s| !s.is_empty() && *s != uid)
                                {
                                    obj.insert("name".to_string(), json!(ln));
                                }
                            }
                        }
                    }
                    for uid in &missing_uids {
                        if present.contains(uid) {
                            continue;
                        }
                        if let Some(prof) = hydrated.get(uid) {
                            let pname = prof
                                .get("dName")
                                .or_else(|| prof.get("displayName"))
                                .or_else(|| prof.get("zaloName"))
                                .or_else(|| prof.get("name"))
                                .and_then(Value::as_str)
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .unwrap_or(uid.as_str());
                            let pav = clean_media_url(
                                prof.get("avatar")
                                    .or_else(|| prof.get("avt"))
                                    .and_then(Value::as_str)
                                    .unwrap_or(""),
                            );
                            let pgid = prof
                                .get("globalId")
                                .or_else(|| prof.get("global_id"))
                                .and_then(Value::as_str)
                                .unwrap_or("");
                            let admin =
                                admin_ids.iter().any(|a| a == uid) || creator_id == *uid;
                            mems.push(json!({
                                "uid": uid,
                                "name": pname,
                                "avatar": pav,
                                "global": pgid,
                                "admin": admin,
                            }));
                            present.insert(uid.clone());
                        } else if let Some(ln) = local_names
                            .get(uid)
                            .map(|s| s.trim())
                            .filter(|s| !s.is_empty() && *s != uid.as_str())
                        {
                            let admin =
                                admin_ids.iter().any(|a| a == uid) || creator_id == *uid;
                            mems.push(json!({
                                "uid": uid,
                                "name": ln,
                                "avatar": "",
                                "global": "",
                                "admin": admin,
                            }));
                            present.insert(uid.clone());
                        }
                    }
                }
                // Cập nhật lại `member_avatars` (tối đa 4 avatar khác rỗng) sau khi đã hydrate.
                let mut refreshed_avs: Vec<String> = Vec::new();
                if let Some(mems) = out.get("members").and_then(Value::as_array) {
                    for m in mems {
                        let av = clean_media_url(
                            m.get("avatar").and_then(Value::as_str).unwrap_or(""),
                        );
                        if !av.is_empty() && !refreshed_avs.iter().any(|x| x == &av) {
                            refreshed_avs.push(av);
                            if refreshed_avs.len() >= 4 {
                                break;
                            }
                        }
                    }
                }
                if !refreshed_avs.is_empty() {
                    if let Some(obj) = out.as_object_mut() {
                        obj.insert("member_avatars".to_string(), json!(refreshed_avs));
                    }
                }
            }
        }
        let gname = out.get("name").and_then(Value::as_str).unwrap_or("");
        let gavatar = out.get("avatar").and_then(Value::as_str).unwrap_or("");
        let gtotal = out.get("total").and_then(Value::as_i64).unwrap_or(0);
        if let Some(ggid) = out
            .get("global")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty() && *s != group_id)
        {
            self.db.migrate_global_ids(
                &[(ggid.to_string(), group_id.clone(), gname.to_string())],
                "",
            );
        }
        if let Some(mems) = out.get("members").and_then(Value::as_array) {
            let mut pairs: Vec<(String, String)> = Vec::new();
            for m in mems {
                let uid = m.get("uid").and_then(Value::as_str).unwrap_or("");
                let mname = m.get("name").and_then(Value::as_str).unwrap_or("");
                let mgid = m.get("global").and_then(Value::as_str).unwrap_or("");
                if !uid.is_empty() && !mname.is_empty() && mname != uid {
                    pairs.push((uid.to_string(), mname.to_string()));
                    if !mgid.is_empty() && mgid != uid {
                        pairs.push((mgid.to_string(), mname.to_string()));
                    }
                }
            }
            if !pairs.is_empty() {
                let _ = self.db.resolve_sender_names(&pairs);
            }
        }
        self.db.remember_group(&group_id, gname, gavatar, gtotal);
        let mem_avs: Vec<String> = out
            .get("member_avatars")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        if !mem_avs.is_empty() {
            self.db.set_group_avatars(&group_id, &mem_avs);
        }
        Ok(out)
    }

    /// Thông tin NHIỀU nhóm trong MỘT lượt `getmg-v2`
    /// (`gridVerMap: {"<grid>":0, ...}`, chunk ≤ 50 id) — dùng để backfill
    /// tên/avatar/sĩ số nhóm thiếu tên. Mỗi kết quả persist vào registry.
    pub async fn group_infos_bulk(&self, ids: &[String]) -> Vec<Value> {
        let ids: Vec<String> = ids
            .iter()
            .map(|s| normalize_group_id(s))
            .filter(|s| !s.is_empty())
            .collect();
        if ids.is_empty() {
            return Vec::new();
        }
        let parts = match self.session_parts() {
            Ok(p) => p,
            Err(_) => return Vec::new(),
        };
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let host = zalo_core::api::resolve_host(&self.service_map_value(), &["group"])
            .unwrap_or_else(|| "https://tt-group-wpa.chat.zalo.me".to_string());
        let mut out = Vec::new();
        for chunk in ids.chunks(50) {
            let mut grid = serde_json::Map::new();
            for id in chunk {
                grid.insert(id.clone(), json!(0));
            }
            let payload = json!({
                "gridVerMap": Value::Object(grid).to_string(),
                "imei": parts.imei,
            });
            let Ok(raw) = zalo_core::api::pc_post(
                &ctx,
                &parts.secret,
                &host,
                "/api/group/getmg-v2",
                &payload,
                Some(&parts.cookies),
            )
            .await
            else {
                continue;
            };
            let map = normalize_group_info_map(&raw);
            for id in chunk {
                let Some(info) = map.get(id.as_str()) else {
                    continue;
                };
                if info.is_null() {
                    continue;
                }
                let name = info.get("name").and_then(Value::as_str).unwrap_or("");
                let avatar = info.get("avatar").and_then(Value::as_str).unwrap_or("");
                let total = info.get("total").and_then(Value::as_i64).unwrap_or(0);
                if let Some(ggid) = info
                    .get("global")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty() && *s != id)
                {
                    self.db
                        .migrate_global_ids(&[(ggid.to_string(), id.clone(), name.to_string())], "");
                }
                let mem_avs: Vec<String> = info
                    .get("member_avatars")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(Value::as_str)
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                if name.is_empty() && avatar.is_empty() && total <= 0 && mem_avs.is_empty() {
                    continue;
                }
                self.db.remember_group(id, name, avatar, total);
                if !mem_avs.is_empty() {
                    self.db.set_group_avatars(id, &mem_avs);
                }
                out.push(json!({
                    "id": id,
                    "name": name,
                    "avatar": avatar,
                    "total": total,
                    "memberAvatars": mem_avs,
                }));
            }
        }
        out
    }
}
