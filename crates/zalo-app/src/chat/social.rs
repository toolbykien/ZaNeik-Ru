use super::*;

impl AppCore {
    /// Trang cá nhân của mình (`social/profile/me-v2`): tên + avatar hiển thị
    /// ở rail/self card. Trả shape phẳng `{uid,global,name,avatar,status}`,
    /// lỗi → Err (UI giữ fallback chữ cái đầu, không tự chế dữ liệu).
    pub async fn own_profile(&self) -> Result<Value, String> {
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let host = zalo_core::api::resolve_host(&self.service_map_value(), &["profile"])
            .unwrap_or_else(|| "https://tt-profile-wpa.chat.zalo.me".to_string());
        let raw = zalo_core::api::pc_get_with_cookies(
            &ctx,
            &parts.secret,
            &host,
            "/api/social/profile/me-v2",
            &json!({"avatar_size": 240, "imei": parts.imei}),
            Some(&parts.cookies),
        )
        .await
        .map_err(|e| e.to_string())?;
        let uid = ctx.uid.clone().unwrap_or_default();
        let mut out = normalize_own_profile(&raw, &uid);
        // Lưu ảnh gốc nét cao từ `/api/social/profile/avatar` vào `full_avatar` (dùng khi bấm phóng to),
        // giữ nguyên `avatar` vuông đã cắt chuẩn của Zalo (`s240-ava-talk`) để hiển thị đúng khung tròn;
        // chỉ dùng `full_avatar` làm fallback nếu `me-v2` chưa trả `avatar`.
        if !uid.is_empty() {
            if let Ok(full_av) = self.full_avatar_url(&uid).await {
                if !full_av.is_empty() {
                    if let Some(obj) = out.as_object_mut() {
                        let has_cropped = obj
                            .get("avatar")
                            .and_then(|v| v.as_str())
                            .is_some_and(|s| !s.trim().is_empty() && !s.trim().ends_with("/default"));
                        if !has_cropped {
                            obj.insert("avatar".into(), Value::String(full_av.clone()));
                        }
                        obj.insert("full_avatar".into(), Value::String(full_av));
                    }
                }
            }
        }
        Ok(out)
    }

    /// Nguồn dữ liệu duy nhất (singleflight + TTL 30s) cho `/api/social/friend/getfriends`.
    /// Dùng chung cho `threads()`, `friends_list()`, `friend_global_ids()` và `sync` để
    /// đồng bộ xuyên suốt và tránh spam rate-limit của máy chủ Zalo.
    pub(crate) async fn fetch_friends_raw(&self, force: bool) -> Result<Vec<Value>, String> {
        const TTL: std::time::Duration = std::time::Duration::from_secs(30);
        if !force {
            if let Ok(g) = self.friends_raw_cache.lock() {
                if let Some((at, list)) = g.as_ref() {
                    if at.elapsed() < TTL {
                        return Ok(list.clone());
                    }
                }
            }
        }
        let _guard = self.friends_fetch_lock.lock().await;
        if !force {
            if let Ok(g) = self.friends_raw_cache.lock() {
                if let Some((at, list)) = g.as_ref() {
                    if at.elapsed() < TTL {
                        return Ok(list.clone());
                    }
                }
            }
        }

        let parts = self.session_parts()?;
        let guard = self.session_guard_for_uid(parts.uid.clone());
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let host = zalo_core::api::resolve_host(&self.service_map_value(), &["profile"])
            .unwrap_or_else(|| "https://tt-profile-wpa.chat.zalo.me".to_string());

        let mut all = Vec::new();
        let mut seen = std::collections::HashSet::<String>::new();
        for page in 1..=5u32 {
            // Tham số truy vấn danh bạ đầy đủ (`count: 20000, incInvalid: 1, actiontime: 0`):
            // lấy trọn danh bạ trong đúng 1 HTTP round-trip thay vì phân trang dày đặc.
            let payload = json!({
                "incInvalid": 1,
                "page": page,
                "count": 20000,
                "avatar_size": 120,
                "actiontime": 0,
                "imei": parts.imei,
            });
            let v = match zalo_core::api::pc_get_with_cookies(
                &ctx,
                &parts.secret,
                &host,
                "/api/social/friend/getfriends",
                &payload,
                Some(&parts.cookies),
            )
            .await
            {
                Ok(v) => v,
                Err(e) if page == 1 => {
                    // Dự phòng cache cũ nếu máy chủ tạm bận (429/timeout) để UI không bị vỡ trắng.
                    if self.check_session_guard(&guard) {
                        if let Ok(g) = self.friends_raw_cache.lock() {
                            if let Some((_, stale)) = g.as_ref() {
                                return Ok(stale.clone());
                            }
                        }
                    }
                    return Err(e.to_string());
                }
                Err(_) => break,
            };
            let Some(arr) = v.get("data").and_then(Value::as_array) else {
                break;
            };
            if arr.is_empty() {
                break;
            }
            for item in arr {
                let uid = id_text(item.get("userId").or_else(|| item.get("uid")));
                if !uid.is_empty() && seen.insert(uid) {
                    all.push(item.clone());
                }
            }
            if arr.len() < 20000 {
                break;
            }
        }
        if !self.check_session_guard(&guard) {
            return Err("phiên đã thay đổi".into());
        }
        if let Ok(mut g) = self.friends_raw_cache.lock() {
            *g = Some((std::time::Instant::now(), all.clone()));
        }
        Ok(all)
    }

    /// Bản đồ uid ngắn → uid dài (globalId) từ danh sách bạn dùng chung, dùng cho `12433 partners`.
    pub async fn friend_global_ids(&self) -> std::collections::HashMap<String, String> {
        let mut out = std::collections::HashMap::new();
        let Ok(arr) = self.fetch_friends_raw(false).await else {
            return out;
        };
        for f in &arr {
            let uid = f.get("userId").and_then(|x| x.as_str()).unwrap_or("");
            let gid = f.get("globalId").and_then(|x| x.as_str()).unwrap_or("");
            if !uid.is_empty() && !gid.is_empty() {
                out.insert(uid.to_string(), gid.to_string());
            }
        }
        out
    }

    /// Đổi tên nhóm (`group/updateinfo`). Thành công thì persist registry:
    /// getlg/v3 có thể trả tên cũ tới vài lượt refresh sau.
    pub async fn rename_group(&self, group_id: &str, name: &str) -> Result<Value, String> {
        self.update_group_info(group_id, name, None).await
    }

    /// Cập nhật tên và/hoặc mô tả nhóm (`POST /api/group/updateinfo`).
    pub async fn update_group_info(
        &self,
        group_id: &str,
        name: &str,
        desc: Option<&str>,
    ) -> Result<Value, String> {
        let group_id = normalize_group_id(group_id);
        let name = name.trim();
        if group_id.is_empty() || name.is_empty() {
            return Err("Thiếu id/tên nhóm".to_string());
        }
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let host = zalo_core::api::resolve_host(&self.service_map_value(), &["group"])
            .unwrap_or_else(|| "https://tt-group-wpa.chat.zalo.me".to_string());
        let mut payload = json!({ "grid": group_id, "gname": name, "imei": parts.imei });
        if let Some(d) = desc {
            payload["gdesc"] = json!(d.trim());
        }
        let out = zalo_core::api::pc_post(
            &ctx,
            &parts.secret,
            &host,
            "/api/group/updateinfo",
            &payload,
            Some(&parts.cookies),
        )
        .await
        .map_err(|e| e.to_string())?;
        check_zalo_ec(&out, "Cập nhật thông tin nhóm")?;
        self.db.remember_group(&group_id, name, "", 0);
        Ok(out)
    }

    // -----------------------------------------------------------------------
    // Hồ sơ người dùng / Cá nhân / Giải mã globalId (`tt-profile-wpa`)
    // -----------------------------------------------------------------------

    /// Giải mã danh sách `globalId` 32 ký tự sang `uid` số qua `GET /api/gid/decrypt`
    /// (`globalUids` là JSON-stringified array, trả `data.data = { "<gid>": "<uid>" }`).
    pub async fn decrypt_global_ids(
        &self,
        gids: &[String],
    ) -> std::collections::HashMap<String, String> {
        let mut out = std::collections::HashMap::new();
        let mut clean: Vec<String> = Vec::new();
        for s in gids {
            let trimmed = s.trim();
            if looks_like_global_id(trimmed) && !clean.iter().any(|x| x == trimmed) {
                clean.push(trimmed.to_string());
            }
        }
        if clean.is_empty() {
            return out;
        }
        let Ok(parts) = self.session_parts() else {
            return out;
        };
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let host = zalo_core::api::resolve_host(&self.service_map_value(), &["profile"])
            .unwrap_or_else(|| "https://tt-profile-wpa.chat.zalo.me".to_string());

        for chunk in clean.chunks(50) {
            let Ok(encoded) = serde_json::to_string(chunk) else {
                continue;
            };
            let Ok(raw) = zalo_core::api::pc_get_with_cookies(
                &ctx,
                &parts.secret,
                &host,
                "/api/gid/decrypt",
                &json!({"globalUids": encoded}),
                Some(&parts.cookies),
            )
            .await
            else {
                continue;
            };
            let map = raw
                .pointer("/data/data")
                .or_else(|| raw.get("data"))
                .and_then(Value::as_object);
            if let Some(map) = map {
                for (gid, v) in map {
                    let uid = id_text(Some(v));
                    if !gid.is_empty() && !uid.is_empty() && uid != "0" {
                        out.insert(gid.clone(), uid);
                    }
                }
            }
        }
        out
    }

    /// UID hội thoại Cloud / My Documents (`send2me_id`) của tài khoản hiện tại.
    pub fn send2me_id(&self) -> Option<String> {
        self.db
            .setting("send2me_id")
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                self.db
                    .conversations()
                    .into_iter()
                    .find(|r| r.conv_type == "cloud" && !r.id.trim().is_empty())
                    .map(|r| r.id)
            })
    }

    /// Tải hồ sơ nhiều người dùng qua `POST /api/social/friend/getprofiles/v2`
    /// (`friend_pversion_map: ["<uid>_0", ...]`, chunk ≤ 50). Nếu nhận vào `globalId`
    /// 32 ký tự thì tự giải mã qua `decrypt_global_ids` trước.
    pub async fn user_profiles_bulk(
        &self,
        uids: &[String],
    ) -> std::collections::HashMap<String, Value> {
        let mut out = std::collections::HashMap::new();
        let mut clean: Vec<String> = Vec::new();
        let mut gids: Vec<String> = Vec::new();
        for s in uids {
            let trimmed = s.trim();
            if trimmed.is_empty() || trimmed == "0" {
                continue;
            }
            if looks_like_global_id(trimmed) {
                if !gids.iter().any(|x| x == trimmed) {
                    gids.push(trimmed.to_string());
                }
            } else if !clean.iter().any(|x| x == trimmed) {
                clean.push(trimmed.to_string());
            }
        }
        let gid_to_uid = if gids.is_empty() {
            std::collections::HashMap::new()
        } else {
            let dec = self.decrypt_global_ids(&gids).await;
            for uid in dec.values() {
                if !clean.iter().any(|x| x == uid) {
                    clean.push(uid.clone());
                }
            }
            dec
        };
        if clean.is_empty() {
            return out;
        }
        let Ok(parts) = self.session_parts() else {
            return out;
        };
        let guard = self.session_guard_for_uid(parts.uid.clone());
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let host = zalo_core::api::resolve_host(&self.service_map_value(), &["profile"])
            .unwrap_or_else(|| "https://tt-profile-wpa.chat.zalo.me".to_string());

        let mut send2me_id_found: Option<String> = None;
        let mut db_ops: Vec<FriendDbEntry> = Vec::new();
        for chunk in clean.chunks(50) {
            let pver: Vec<String> = chunk.iter().map(|id| format!("{id}_0")).collect();
            let payload = json!({
                "phonebook_version": 0,
                "friend_pversion_map": pver,
                "avatar_size": 240,
                "language": "vi",
                "show_online_status": 1,
                "imei": parts.imei,
            });
            let Ok(raw) = zalo_core::api::pc_post(
                &ctx,
                &parts.secret,
                &host,
                "/api/social/friend/getprofiles/v2",
                &payload,
                Some(&parts.cookies),
            )
            .await
            else {
                continue;
            };
            if !self.check_session_guard(&guard) {
                return out;
            }
            let containers = [
                raw.pointer("/data/changed_profiles"),
                raw.pointer("/data/unchanged_profiles"),
                raw.get("data"),
            ];
            for cont in containers.into_iter().flatten() {
                if let Some(map) = cont.as_object() {
                    for (k, v) in map {
                        let Some(obj) = v.as_object() else { continue };
                        let uid = id_text(obj.get("userId").or_else(|| obj.get("uid")));
                        let key_uid = k.split('_').next().unwrap_or(k).to_string();
                        let uid = if uid.is_empty() { key_uid } else { uid };
                        if uid.is_empty() {
                            continue;
                        }
                        let norm = normalize_user_profile(v, &uid);
                        let name = norm.get("name").and_then(Value::as_str).unwrap_or("");
                        let avatar = norm.get("avatar").and_then(Value::as_str).unwrap_or("");
                        let is_cloud = norm.get("cloud").and_then(Value::as_bool).unwrap_or(false);
                        let is_oa = norm.get("oa").and_then(Value::as_bool).unwrap_or(false);
                        if is_cloud {
                            send2me_id_found = Some(uid.clone());
                        }
                        if !name.is_empty() && name != uid {
                            let mode = if self.is_group(&uid) {
                                // Không bao giờ để hồ sơ cá nhân ghi đè lên hội thoại nhóm có ID số trùng.
                                FriendConvMode::None
                            } else if is_cloud {
                                FriendConvMode::Cloud
                            } else if is_oa {
                                FriendConvMode::Oa
                            } else {
                                // Không chèn hàng trăm thành viên nhóm (chưa từng nhắn 1-1)
                                // thành hội thoại rỗng trong bảng `conversations`.
                                FriendConvMode::ExistingUser
                            };
                            db_ops.push(FriendDbEntry {
                                uid: uid.clone(),
                                name: name.to_string(),
                                avatar: avatar.to_string(),
                                mode,
                            });
                        }
                        out.insert(uid, norm);
                    }
                }
            }
        }
        if (send2me_id_found.is_some() || !db_ops.is_empty()) && self.check_session_guard(&guard) {
            batch_persist_friend_identities(&self.db, send2me_id_found.as_deref(), &db_ops);
        }
        for (gid, uid) in gid_to_uid {
            if let Some(norm) = out.get(&uid).cloned() {
                out.insert(gid, norm);
            }
        }
        out
    }

    /// Tải hồ sơ thành viên nhóm ngoài danh bạ qua chuỗi 2 endpoint:
    /// 1) `POST {profile}/api/social/group/members` (cmd `12030`, `friend_pversion_map: ["<uid>_0"]`)
    /// 2) Fallback `POST {profile}/api/social/friend/getminiprofiles` (cmd `12134`, `friend_ids: [...]`).
    pub async fn group_member_profiles_bulk(
        &self,
        uids: &[String],
    ) -> std::collections::HashMap<String, Value> {
        let mut out = std::collections::HashMap::new();
        let mut clean: Vec<String> = Vec::new();
        let mut gids: Vec<String> = Vec::new();
        for s in uids {
            let trimmed = s.trim();
            if trimmed.is_empty() || trimmed == "0" {
                continue;
            }
            if looks_like_global_id(trimmed) {
                if !gids.iter().any(|x| x == trimmed) {
                    gids.push(trimmed.to_string());
                }
            } else if !clean.iter().any(|x| x == trimmed) {
                clean.push(trimmed.to_string());
            }
        }
        let gid_to_uid = if gids.is_empty() {
            std::collections::HashMap::new()
        } else {
            let dec = self.decrypt_global_ids(&gids).await;
            for uid in dec.values() {
                if !uid.is_empty() && uid != "0" && !clean.iter().any(|x| x == uid) {
                    clean.push(uid.clone());
                }
            }
            dec
        };
        if clean.is_empty() {
            return out;
        }
        let Ok(parts) = self.session_parts() else {
            return out;
        };
        let guard = self.session_guard_for_uid(parts.uid.clone());
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let host = zalo_core::api::resolve_host(&self.service_map_value(), &["profile"])
            .unwrap_or_else(|| "https://tt-profile-wpa.chat.zalo.me".to_string());

        let mut user_ops: Vec<FriendDbEntry> = Vec::new();
        let mut ingest_profiles = |raw: &Value, out: &mut std::collections::HashMap<String, Value>| {
            let containers = [
                raw.pointer("/data/profiles"),
                raw.pointer("/data/changed_profiles"),
                raw.pointer("/data/unchanged_profiles"),
                raw.pointer("/data/data"),
                raw.get("data"),
            ];
            for cont in containers.into_iter().flatten() {
                if let Some(map) = cont.as_object() {
                    for (k, v) in map {
                        let Some(obj) = v.as_object() else { continue };
                        let uid = id_text(
                            obj.get("userId")
                                .or_else(|| obj.get("uid"))
                                .or_else(|| obj.get("id")),
                        );
                        let key_uid = k.split('_').next().unwrap_or(k).to_string();
                        let uid = if uid.is_empty() { key_uid } else { uid };
                        if uid.is_empty() {
                            continue;
                        }
                        let norm = normalize_user_profile(v, &uid);
                        let name = norm.get("name").and_then(Value::as_str).unwrap_or("");
                        let avatar = norm.get("avatar").and_then(Value::as_str).unwrap_or("");
                        if (!name.is_empty() && name != uid) || !avatar.is_empty() {
                            user_ops.push(FriendDbEntry {
                                uid: uid.clone(),
                                name: if !name.is_empty() && name != uid {
                                    name.to_string()
                                } else {
                                    String::new()
                                },
                                avatar: avatar.to_string(),
                                mode: FriendConvMode::None,
                            });
                            out.insert(uid, norm);
                        }
                    }
                } else if let Some(arr) = cont.as_array() {
                    for v in arr {
                        let Some(obj) = v.as_object() else { continue };
                        let uid = id_text(
                            obj.get("userId")
                                .or_else(|| obj.get("uid"))
                                .or_else(|| obj.get("id")),
                        );
                        if uid.is_empty() {
                            continue;
                        }
                        let norm = normalize_user_profile(v, &uid);
                        let name = norm.get("name").and_then(Value::as_str).unwrap_or("");
                        let avatar = norm.get("avatar").and_then(Value::as_str).unwrap_or("");
                        if (!name.is_empty() && name != uid) || !avatar.is_empty() {
                            user_ops.push(FriendDbEntry {
                                uid: uid.clone(),
                                name: if !name.is_empty() && name != uid {
                                    name.to_string()
                                } else {
                                    String::new()
                                },
                                avatar: avatar.to_string(),
                                mode: FriendConvMode::None,
                            });
                            out.insert(uid, norm);
                        }
                    }
                }
            }
        };

        // 1) `/api/social/group/members` (cmd 12030)
        for chunk in clean.chunks(50) {
            let pver: Vec<String> = chunk.iter().map(|id| format!("{id}_0")).collect();
            let payload = json!({ "friend_pversion_map": pver });
            if let Ok(raw) = zalo_core::api::pc_post(
                &ctx,
                &parts.secret,
                &host,
                "/api/social/group/members",
                &payload,
                Some(&parts.cookies),
            )
            .await
            {
                if !self.check_session_guard(&guard) {
                    return out;
                }
                ingest_profiles(&raw, &mut out);
            }
        }

        // 2) Fallback `/api/social/friend/getminiprofiles` (cmd 12134) cho các UID còn sót.
        let still_missing: Vec<String> = clean
            .into_iter()
            .filter(|uid| !out.contains_key(uid))
            .collect();
        for chunk in still_missing.chunks(50) {
            let payload = json!({
                "friend_ids": chunk,
                "avatar_size": 120,
                "incInvalid": 1,
                "srcReq": -1,
            });
            if let Ok(raw) = zalo_core::api::pc_post(
                &ctx,
                &parts.secret,
                &host,
                "/api/social/friend/getminiprofiles",
                &payload,
                Some(&parts.cookies),
            )
            .await
            {
                if !self.check_session_guard(&guard) {
                    return out;
                }
                ingest_profiles(&raw, &mut out);
            }
        }
        if !user_ops.is_empty() && self.check_session_guard(&guard) {
            batch_persist_friend_identities(&self.db, None, &user_ops);
        }
        for (gid, uid) in gid_to_uid {
            if let Some(norm) = out.get(&uid).cloned() {
                out.insert(gid, norm);
            }
        }
        out
    }

    /// Hồ sơ chi tiết 1 người dùng qua `/api/social/friend/getprofiles/v2`,
    /// tự động bổ sung best-effort từ `/api/social/profile/extra` nếu thiếu cover/status/phone/sdob.
    pub async fn user_profile(&self, uid: &str) -> Result<Value, String> {
        let uid = uid.trim();
        if uid.is_empty() {
            return Err("Thiếu uid người dùng".into());
        }
        let map = self.user_profiles_bulk(&[uid.to_string()]).await;
        let mut prof = map
            .get(uid)
            .cloned()
            .ok_or_else(|| "Không tải được hồ sơ người dùng".to_string())?;
        // Nếu `uid` truyền vào là `globalId` hoặc chuỗi không thuần số, ưu tiên `uid` chuẩn
        // đã phân giải trong `prof` trước khi gọi `profile_extra` & `full_avatar_url`.
        let resolved_uid = prof
            .get("uid")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit()))
            .unwrap_or(uid)
            .to_string();
        // Gọi song song `profile_extra` và `full_avatar_url` thay vì tuần tự để giảm 50% độ trễ mở thẻ hồ sơ.
        let (extra_res, full_av_res) = tokio::join!(
            self.profile_extra(&resolved_uid),
            self.full_avatar_url(&resolved_uid),
        );
        if let Ok(extra) = extra_res {
            merge_profile_extra(&mut prof, &extra);
        }
        // Đồng bộ 2 chiều trạng thái Chặn xem Nhật ký nếu máy chủ trả về cờ `isBlockFeed`.
        if let Some(blocked) = prof.get("is_block_feed").and_then(Value::as_bool) {
            self.db.set_feed_blocked(&resolved_uid, blocked);
        }
        // Lưu ảnh gốc (`full_avatar`) riêng cho Lightbox phóng to, giữ nguyên `avatar` vuông đã cắt
        // của Zalo (`getprofiles/v2`) cho vòng tròn đại diện; chỉ fallback sang `full_avatar` khi thiếu.
        if let Ok(full_av) = full_av_res {
            if !full_av.is_empty() {
                if let Some(obj) = prof.as_object_mut() {
                    let has_cropped = obj
                        .get("avatar")
                        .and_then(|v| v.as_str())
                        .is_some_and(|s| !s.trim().is_empty() && !s.trim().ends_with("/default"));
                    if !has_cropped {
                        obj.insert("avatar".into(), Value::String(full_av.clone()));
                    }
                    obj.insert("full_avatar".into(), Value::String(full_av));
                }
            }
        }
        Ok(prof)
    }

    /// Lấy URL avatar gốc độ phân giải đầy đủ (`GET /api/social/profile/avatar`, cmd 11860).
    pub async fn full_avatar_url(&self, uid: &str) -> Result<String, String> {
        let uid = uid.trim();
        if uid.is_empty() {
            return Err("Thiếu uid".into());
        }
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let host = zalo_core::api::resolve_host(&self.service_map_value(), &["profile"])
            .unwrap_or_else(|| "https://tt-profile-wpa.chat.zalo.me".to_string());
        let raw = zalo_core::api::pc_get_with_cookies(
            &ctx,
            &parts.secret,
            &host,
            "/api/social/profile/avatar",
            &json!({"fid": uid, "imei": parts.imei}),
            Some(&parts.cookies),
        )
        .await
        .map_err(|e| e.to_string())?;
        let url = raw
            .pointer("/data/full_avatar")
            .or_else(|| raw.pointer("/data/fullAvatar"))
            .or_else(|| raw.pointer("/data/avatar_full"))
            .or_else(|| raw.get("full_avatar"))
            .or_else(|| raw.get("fullAvatar"))
            .or_else(|| raw.pointer("/data/avatar"))
            .or_else(|| raw.pointer("/data/url"))
            .and_then(|v| v.as_str())
            .map(clean_media_url)
            .unwrap_or_default();
        Ok(url)
    }

    /// Hồ sơ mở rộng của 1 người dùng (`GET /api/social/profile/extra`).
    pub async fn profile_extra(&self, uid: &str) -> Result<Value, String> {
        let uid = uid.trim();
        if uid.is_empty() {
            return Err("Thiếu uid".into());
        }
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let host = zalo_core::api::resolve_host(&self.service_map_value(), &["profile"])
            .unwrap_or_else(|| "https://tt-profile-wpa.chat.zalo.me".to_string());
        zalo_core::api::pc_get_with_cookies(
            &ctx,
            &parts.secret,
            &host,
            "/api/social/profile/extra",
            &json!({"profile_id": uid, "imei": parts.imei}),
            Some(&parts.cookies),
        )
        .await
        .map_err(|e| e.to_string())
    }

    /// Cập nhật thông tin cá nhân của chính mình (`POST /api/social/profile/update`).
    /// `gender`: 0 = Nam, 1 = Nữ; `dob`: "YYYY-MM-DD" (vd: "1996-05-20").
    pub async fn update_own_profile(
        &self,
        name: &str,
        gender: i64,
        dob: &str,
    ) -> Result<Value, String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("Tên hiển thị không được trống".into());
        }
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let host = zalo_core::api::resolve_host(&self.service_map_value(), &["profile"])
            .unwrap_or_else(|| "https://tt-profile-wpa.chat.zalo.me".to_string());
        let dob_clean = if dob.trim().is_empty() {
            "1990-01-01"
        } else {
            dob.trim()
        };
        let payload = json!({
            "profile": json!({
                "name": name,
                "dob": dob_clean,
                "gender": gender.clamp(0, 1),
            })
            .to_string(),
            "biz": "{}",
            "language": "vi",
        });
        zalo_core::api::pc_post(
            &ctx,
            &parts.secret,
            &host,
            "/api/social/profile/update",
            &payload,
            Some(&parts.cookies),
        )
        .await
        .map_err(|e| e.to_string())
    }

    /// Cắt ảnh đại diện thành hình vuông 400×400 JPEG theo khung crop `(zoom, off_x, off_y)`
    /// (`zoom` ∈ `[1.0, 3.5]`, `off_x`/`off_y` ∈ `[-0.5, 0.5]` theo tỉ lệ cạnh nhỏ).
    pub fn crop_avatar_jpeg(
        path: &std::path::Path,
        zoom: f32,
        off_x: f32,
        off_y: f32,
    ) -> Result<(Vec<u8>, u32, u32), String> {
        let img = image::open(path).map_err(|e| format!("Không đọc được ảnh: {e}"))?;
        let (w, h) = (img.width(), img.height());
        if w == 0 || h == 0 {
            return Err("Kích thước ảnh không hợp lệ".into());
        }
        let z = zoom.clamp(1.0, 3.5);
        let min_dim = w.min(h) as f32;
        let side = (min_dim / z).round().clamp(32.0, min_dim) as u32;
        let cx = (w as f32 * 0.5) - off_x.clamp(-0.5, 0.5) * min_dim;
        let cy = (h as f32 * 0.5) - off_y.clamp(-0.5, 0.5) * min_dim;
        let x0 = (cx - side as f32 * 0.5)
            .round()
            .clamp(0.0, (w.saturating_sub(side)) as f32) as u32;
        let y0 = (cy - side as f32 * 0.5)
            .round()
            .clamp(0.0, (h.saturating_sub(side)) as f32) as u32;
        let cropped = img.crop_imm(x0, y0, side, side);
        let resized = cropped.resize_exact(400, 400, image::imageops::FilterType::Lanczos3);
        let rgb = resized.to_rgb8();
        let mut out = Vec::new();
        let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90);
        enc.encode_image(&rgb)
            .map_err(|e| format!("Nén JPEG avatar lỗi: {e}"))?;
        Ok((out, 400, 400))
    }

    /// Tải ảnh đại diện đã crop lên Zalo (`POST /api/profile/upavatar`, 11819).
    pub async fn upload_profile_avatar(
        &self,
        path: &std::path::Path,
        zoom: f32,
        off_x: f32,
        off_y: f32,
    ) -> Result<Value, String> {
        let path_owned = path.to_path_buf();
        let (jpeg, w, h) = tokio::task::spawn_blocking(move || {
            Self::crop_avatar_jpeg(&path_owned, zoom, off_x, off_y)
        })
        .await
        .map_err(|e| format!("crop task: {e}"))??;

        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let imei = ctx.imei.clone().unwrap_or_default();
        let client_id = now_millis();

        let params_json = json!({
            "avatarSize": 120,
            "clientId": format!("{imei}_{client_id}"),
            "language": "vi",
            "originWidth": w,
            "originHeight": h,
            "imei": imei,
        })
        .to_string();
        let enc = zalo_core::crypto::encode_aes_secret(&parts.secret, params_json.as_bytes())
            .map_err(|e| format!("mã hoá params upavatar: {e}"))?;
        let enc_q: String = enc
            .bytes()
            .map(|b| match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                    (b as char).to_string()
                }
                _ => format!("%{b:02X}"),
            })
            .collect();

        let host = zalo_core::api::resolve_host(&self.service_map_value(), &["file", "profile"])
            .unwrap_or_else(|| "https://tt-files-wpa.chat.zalo.me".to_string());
        let url = format!(
            "{}/api/profile/upavatar?zpw_ver={}&zpw_type={}&params={}",
            host.trim_end_matches('/'),
            ctx.api_version,
            ctx.api_type,
            enc_q
        );

        let boundary = format!("----ZaNeikAvatar{}", client_id);
        let mut body = Vec::with_capacity(jpeg.len() + 256);
        body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"fileContent\"; filename=\"avatar.jpg\"\r\nContent-Type: image/jpeg\r\n\r\n"
            )
            .as_bytes(),
        );
        body.extend_from_slice(&jpeg);
        body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());

        let client = reqwest::Client::builder()
            .user_agent(zalo_core::context::PC_USER_AGENT)
            .build()
            .map_err(|e| e.to_string())?;
        let resp = client
            .post(&url)
            .header("origin", "https://chat.zalo.me")
            .header("referer", "https://chat.zalo.me/")
            .header("cookie", &parts.cookies)
            .header("content-type", format!("multipart/form-data; boundary={boundary}"))
            .body(body)
            .send()
            .await
            .map_err(|e| format!("gửi upavatar: {e}"))?;
        let raw = resp.text().await.unwrap_or_default();
        let mut parsed: Value = serde_json::from_str(&raw).unwrap_or_else(|_| json!({"raw": raw}));
        if let Some(enc_data) = parsed.get("data").and_then(Value::as_str) {
            if let Ok(dec) = zalo_core::crypto::decode_aes_secret(&parts.secret, enc_data) {
                if let Ok(dv) = serde_json::from_str::<Value>(&dec) {
                    parsed["data"] = dv;
                }
            }
        }
        let ec = parsed
            .get("error_code")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        if ec != 0 {
            let msg = parsed
                .get("error_message")
                .and_then(Value::as_str)
                .unwrap_or("Không thể cập nhật ảnh đại diện");
            return Err(format!("{msg} (mã {ec})"));
        }
        Ok(parsed)
    }

    /// Tải ảnh đại diện nhóm lên Zalo (`POST /api/group/upavatar`), sau đó làm mới
    /// `group_info` để DB và UI nhận ngay URL ảnh mới. Trả URL ảnh đại diện nhóm.
    pub async fn upload_group_avatar(
        &self,
        group_id: &str,
        jpeg_bytes: Vec<u8>,
        size: u32,
    ) -> Result<String, String> {
        let grid = normalize_group_id(group_id);
        if grid.is_empty() {
            return Err("Thiếu id nhóm".into());
        }
        if jpeg_bytes.is_empty() {
            return Err("Dữ liệu ảnh đại diện nhóm trống".into());
        }
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let ts = now_millis();

        let params_json = json!({
            "grid": grid,
            "avatarSize": size.clamp(120, 480),
            "clientId": format!("g{grid}{ts}"),
            "imei": parts.imei,
        })
        .to_string();
        let enc = zalo_core::crypto::encode_aes_secret(&parts.secret, params_json.as_bytes())
            .map_err(|e| format!("mã hoá params group upavatar: {e}"))?;
        let enc_q: String = enc
            .bytes()
            .map(|b| match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                    (b as char).to_string()
                }
                _ => format!("%{b:02X}"),
            })
            .collect();

        let host = zalo_core::api::resolve_host(&self.service_map_value(), &["file"])
            .unwrap_or_else(|| "https://tt-files-wpa.chat.zalo.me".to_string());
        let url = format!(
            "{}/api/group/upavatar?zpw_ver={}&zpw_type={}&params={}",
            host.trim_end_matches('/'),
            ctx.api_version,
            ctx.api_type,
            enc_q
        );

        let boundary = format!("----ZaNeikGroupAvatar{}", ts);
        let mut body = Vec::with_capacity(jpeg_bytes.len() + 256);
        body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"fileContent\"; filename=\"avatar.jpg\"\r\nContent-Type: image/jpeg\r\n\r\n"
            )
            .as_bytes(),
        );
        body.extend_from_slice(&jpeg_bytes);
        body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());

        let mut builder = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(30))
            .user_agent(zalo_core::context::PC_USER_AGENT);
        if let Some(px) = zalo_core::qr::lab_proxy() {
            builder = builder.proxy(reqwest::Proxy::all(px).map_err(|e| e.to_string())?);
        }
        let client = builder.build().map_err(|e| e.to_string())?;
        let resp = client
            .post(&url)
            .header("origin", "https://chat.zalo.me")
            .header("referer", "https://chat.zalo.me/")
            .header("cookie", &parts.cookies)
            .header(
                "content-type",
                format!("multipart/form-data; boundary={boundary}"),
            )
            .body(body)
            .send()
            .await
            .map_err(|e| format!("gửi group upavatar: {}", e.without_url()))?;
        let status = resp.status();
        let raw = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(format!("Không thể cập nhật ảnh đại diện nhóm (HTTP {})", status.as_u16()));
        }
        let mut parsed: Value = serde_json::from_str(&raw)
            .map_err(|_| "Phản hồi máy chủ không hợp lệ khi cập nhật ảnh nhóm".to_string())?;
        if let Some(enc_data) = parsed.get("data").and_then(Value::as_str) {
            if let Ok(dec) = zalo_core::crypto::decode_aes_secret(&parts.secret, enc_data) {
                if let Ok(dv) = serde_json::from_str::<Value>(&dec) {
                    parsed["data"] = dv;
                }
            }
        }
        let ec = parsed
            .get("error_code")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        if ec != 0 {
            let msg = parsed
                .get("error_message")
                .and_then(Value::as_str)
                .unwrap_or("Không thể cập nhật ảnh đại diện nhóm");
            return Err(format!("{msg} (mã {ec})"));
        }

        let mut av_url = clean_media_url(
            parsed
                .pointer("/data/fullAvt")
                .or_else(|| parsed.pointer("/data/avt"))
                .or_else(|| parsed.pointer("/data/avatar"))
                .or_else(|| parsed.pointer("/data/url"))
                .or_else(|| parsed.get("avatar"))
                .or_else(|| parsed.get("avt"))
                .and_then(Value::as_str)
                .unwrap_or(""),
        );
        if let Ok(info) = self.group_info(&grid).await {
            let refreshed =
                clean_media_url(info.get("avatar").and_then(Value::as_str).unwrap_or(""));
            if !refreshed.is_empty() {
                av_url = refreshed;
            }
        } else if !av_url.is_empty() {
            self.db.remember_group(&grid, "", &av_url, 0);
        }
        Ok(av_url)
    }

    // -----------------------------------------------------------------------
    // Bạn bè & Lời mời kết bạn (`tt-profile-wpa` + `tt-friend-wpa`)
    // -----------------------------------------------------------------------

    /// Danh sách bạn bè đầy đủ từ cache singleflight `/api/social/friend/getfriends`
    /// (đồng nhất với `threads()`, tự lọc OA & Cloud và đối chiếu trạng thái online).
    pub async fn friends_list(&self) -> Result<Vec<Value>, String> {
        self.friends_list_refresh(false).await
    }

    pub async fn friends_list_refresh(&self, force: bool) -> Result<Vec<Value>, String> {
        let guard = self.session_guard();
        let raw_friends = self.fetch_friends_raw(force).await?;
        if !self.check_session_guard(&guard) {
            return Err("phiên đã thay đổi".into());
        }
        let mut aliases_map = self.cached_aliases_for_session();
        if force || aliases_map.is_empty() {
            if let Ok(fresh) = self.get_aliases().await {
                if self.check_session_guard(&guard) {
                    self.replace_alias_cache(&fresh);
                    aliases_map = fresh;
                }
            }
        }
        let mut out = Vec::new();
        let mut seen = std::collections::HashSet::<String>::new();
        let mut user_ops: Vec<FriendDbEntry> = Vec::with_capacity(raw_friends.len());
        for f in &raw_friends {
            let uid = id_text(f.get("userId").or_else(|| f.get("uid")));
            if uid.is_empty() || !seen.insert(uid.clone()) {
                continue;
            }
            let ftype = f.get("type").and_then(Value::as_i64).unwrap_or(0);
            let raw_name = f
                .get("displayName")
                .or_else(|| f.get("zaloName"))
                .or_else(|| f.get("username"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or(&uid)
                .to_string();
            let alias = aliases_map
                .get(&uid)
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .unwrap_or("");
            let name = if !alias.is_empty() {
                alias.to_string()
            } else {
                raw_name.clone()
            };
            let avatar = clean_media_url(f.get("avatar").and_then(Value::as_str).unwrap_or(""));
            if is_my_documents_profile(f, &raw_name, &avatar) || friend_is_oa(f, &raw_name, ftype) {
                continue;
            }
            let status = f.get("status").and_then(Value::as_str).unwrap_or("");
            // `getfriends` trả `isActiveWeb` / `isActive` (cờ tài khoản đã kích hoạt web/app)
            // và `lastActionTime` trễ/không tôn trọng cài đặt ẩn trạng thái hoạt động — tuyệt đối
            // không dùng để đánh dấu đang online; trạng thái online thực tế lấy từ `lastOnline` / WS.
            let online = false;
            let sdob = clean_sdob(
                f.get("sdob").and_then(Value::as_str).unwrap_or(""),
                f.get("dob").and_then(Value::as_i64),
            );
            let phone = f
                .get("phoneNumber")
                .or_else(|| f.get("phone"))
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("");
            if let Some(blocked) = f.as_object().and_then(extract_block_feed_flag) {
                self.db.set_feed_blocked(&uid, blocked);
            }
            user_ops.push(FriendDbEntry {
                uid: uid.clone(),
                name: name.clone(),
                avatar: String::new(),
                mode: FriendConvMode::None,
            });
            out.push(json!({
                "uid": uid,
                "name": name,
                "zalo_name": f.get("zaloName").and_then(Value::as_str).unwrap_or(&raw_name),
                "alias": alias,
                "avatar": avatar,
                "status": status,
                "online": online,
                "gender": f.get("gender").and_then(Value::as_i64).unwrap_or(0),
                "sdob": sdob,
                "phone": phone,
            }));
        }
        if !user_ops.is_empty() {
            let db_fr = self.db.clone();
            let core_chk = self.clone();
            let guard_chk = guard.clone();
            let _ = tokio::task::spawn_blocking(move || {
                if core_chk.check_session_guard(&guard_chk) {
                    batch_persist_friend_identities(&db_fr, None, &user_ops);
                }
            })
            .await;
        }
        Ok(out)
    }

    /// Lời mời kết bạn ĐÃ NHẬN (và gợi ý kết bạn) từ `GET /api/friend/recommendsv2/list`.
    /// Máy chủ trả `data.recommItems[]`, trong đó `dataInfo.recommType == 2` là lời mời kết bạn nhận được.
    pub async fn friend_requests_incoming(&self) -> Result<Vec<Value>, String> {
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let host = zalo_core::api::resolve_host(&self.service_map_value(), &["friend"])
            .unwrap_or_else(|| "https://tt-friend-wpa.chat.zalo.me".to_string());
        let raw = zalo_core::api::pc_get_with_cookies(
            &ctx,
            &parts.secret,
            &host,
            "/api/friend/recommendsv2/list",
            &json!({"imei": parts.imei}),
            Some(&parts.cookies),
        )
        .await
        .map_err(|e| e.to_string())?;
        Ok(normalize_incoming_requests(&raw))
    }

    /// Lời mời kết bạn ĐÃ GỬI từ `GET /api/friend/requested/list`.
    /// Khi không có lời mời nào đang chờ, Zalo server trả `error_code: 112` ("Invalid parameter")
    /// thay vì mảng rỗng — chuyển về `Ok(vec![])`.
    pub async fn friend_requests_sent(&self) -> Result<Vec<Value>, String> {
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let host = zalo_core::api::resolve_host(&self.service_map_value(), &["friend"])
            .unwrap_or_else(|| "https://tt-friend-wpa.chat.zalo.me".to_string());
        match zalo_core::api::pc_get_with_cookies(
            &ctx,
            &parts.secret,
            &host,
            "/api/friend/requested/list",
            &json!({"imei": parts.imei}),
            Some(&parts.cookies),
        )
        .await
        {
            Ok(raw) => Ok(normalize_sent_requests(&raw)),
            Err(e) => {
                let s = e.to_string();
                if s.contains("112") {
                    Ok(Vec::new())
                } else {
                    Err(s)
                }
            }
        }
    }

    /// Tìm người dùng theo số điện thoại (`GET /api/friend/profile/get`).
    pub async fn find_user_by_phone(&self, phone: &str) -> Result<Value, String> {
        let digits: String = phone.chars().filter(|c| c.is_ascii_digit()).collect();
        if digits.len() < 8 {
            return Err("Số điện thoại không hợp lệ".into());
        }
        let normalized = if let Some(rest) = digits.strip_prefix('0') {
            format!("84{rest}")
        } else {
            digits
        };
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let host = zalo_core::api::resolve_host(&self.service_map_value(), &["friend"])
            .unwrap_or_else(|| "https://tt-friend-wpa.chat.zalo.me".to_string());
        let raw = zalo_core::api::pc_get_with_cookies(
            &ctx,
            &parts.secret,
            &host,
            "/api/friend/profile/get",
            &json!({
                "phone": normalized,
                "avatar_size": 240,
                "language": "vi",
                "imei": parts.imei,
            }),
            Some(&parts.cookies),
        )
        .await
        .map_err(|e| e.to_string())?;
        check_zalo_ec(&raw, "Tìm theo số điện thoại")?;
        let data = raw.get("data").unwrap_or(&raw);
        let uid = id_text(data.get("uid").or_else(|| data.get("userId")));
        if uid.is_empty() {
            return Err("Không tìm thấy tài khoản Zalo với số điện thoại này".into());
        }
        Ok(normalize_user_profile(data, &uid))
    }

    /// Gửi lời mời kết bạn (`POST /api/friend/sendreq`).
    pub async fn send_friend_request(&self, to_uid: &str, msg: &str) -> Result<Value, String> {
        let to_uid = to_uid.trim();
        if to_uid.is_empty() {
            return Err("Thiếu uid người nhận".into());
        }
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let host = zalo_core::api::resolve_host(&self.service_map_value(), &["friend"])
            .unwrap_or_else(|| "https://tt-friend-wpa.chat.zalo.me".to_string());
        let text = if msg.trim().is_empty() {
            "Xin chào, mình muốn kết bạn với bạn!"
        } else {
            msg.trim()
        };
        zalo_core::api::pc_post(
            &ctx,
            &parts.secret,
            &host,
            "/api/friend/sendreq",
            &json!({
                "toid": to_uid,
                "msg": text,
                "reqsrc": 30,
                "imei": parts.imei,
                "language": "vi",
            }),
            Some(&parts.cookies),
        )
        .await
        .map_err(|e| e.to_string())
    }

    /// Đồng ý lời mời kết bạn (`POST /api/friend/accept`).
    pub async fn accept_friend_request(&self, fid: &str) -> Result<Value, String> {
        let fid = fid.trim();
        if fid.is_empty() {
            return Err("Thiếu fid".into());
        }
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let host = zalo_core::api::resolve_host(&self.service_map_value(), &["friend"])
            .unwrap_or_else(|| "https://tt-friend-wpa.chat.zalo.me".to_string());
        let res = zalo_core::api::pc_post(
            &ctx,
            &parts.secret,
            &host,
            "/api/friend/accept",
            &json!({"fid": fid, "language": "vi"}),
            Some(&parts.cookies),
        )
        .await
        .map_err(|e| e.to_string())?;
        self.invalidate_friends_cache();
        Ok(res)
    }

    /// Từ chối lời mời kết bạn (`POST /api/friend/reject`).
    pub async fn reject_friend_request(&self, fid: &str) -> Result<Value, String> {
        let fid = fid.trim();
        if fid.is_empty() {
            return Err("Thiếu fid".into());
        }
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let host = zalo_core::api::resolve_host(&self.service_map_value(), &["friend"])
            .unwrap_or_else(|| "https://tt-friend-wpa.chat.zalo.me".to_string());
        zalo_core::api::pc_post(
            &ctx,
            &parts.secret,
            &host,
            "/api/friend/reject",
            &json!({"fid": fid}),
            Some(&parts.cookies),
        )
        .await
        .map_err(|e| e.to_string())
    }

    /// Thu hồi lời mời kết bạn đã gửi (`POST /api/friend/undo`).
    pub async fn undo_friend_request(&self, fid: &str) -> Result<Value, String> {
        let fid = fid.trim();
        if fid.is_empty() {
            return Err("Thiếu fid".into());
        }
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let host = zalo_core::api::resolve_host(&self.service_map_value(), &["friend"])
            .unwrap_or_else(|| "https://tt-friend-wpa.chat.zalo.me".to_string());
        zalo_core::api::pc_post(
            &ctx,
            &parts.secret,
            &host,
            "/api/friend/undo",
            &json!({"fid": fid}),
            Some(&parts.cookies),
        )
        .await
        .map_err(|e| e.to_string())
    }

    /// Huỷ kết bạn (`POST /api/friend/remove`).
    pub async fn remove_friend(&self, fid: &str) -> Result<Value, String> {
        let fid = fid.trim();
        if fid.is_empty() {
            return Err("Thiếu fid".into());
        }
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let host = zalo_core::api::resolve_host(&self.service_map_value(), &["friend"])
            .unwrap_or_else(|| "https://tt-friend-wpa.chat.zalo.me".to_string());
        let res = zalo_core::api::pc_post(
            &ctx,
            &parts.secret,
            &host,
            "/api/friend/remove",
            &json!({"fid": fid, "imei": parts.imei}),
            Some(&parts.cookies),
        )
        .await
        .map_err(|e| e.to_string())?;
        self.invalidate_friends_cache();
        Ok(res)
    }

    /// Chặn / Bỏ chặn người dùng (`POST /api/friend/block` hoặc `/unblock`).
    pub async fn set_block_friend(&self, fid: &str, block: bool) -> Result<Value, String> {
        let fid = fid.trim();
        if fid.is_empty() {
            return Err("Thiếu fid".into());
        }
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let host = zalo_core::api::resolve_host(&self.service_map_value(), &["friend"])
            .unwrap_or_else(|| "https://tt-friend-wpa.chat.zalo.me".to_string());
        let path = if block {
            "/api/friend/block"
        } else {
            "/api/friend/unblock"
        };
        let res = zalo_core::api::pc_post(
            &ctx,
            &parts.secret,
            &host,
            path,
            &json!({"fid": fid, "imei": parts.imei}),
            Some(&parts.cookies),
        )
        .await
        .map_err(|e| e.to_string())?;
        self.invalidate_friends_cache();
        Ok(res)
    }

    /// Chặn / Bỏ chặn xem Nhật ký của bạn bè (`POST /api/friend/feed/block`).
    pub async fn set_block_feed(&self, fid: &str, block: bool) -> Result<Value, String> {
        let fid = fid.trim();
        if fid.is_empty() {
            return Err("Thiếu fid".into());
        }
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let host = zalo_core::api::resolve_host(&self.service_map_value(), &["friend"])
            .unwrap_or_else(|| "https://tt-friend-wpa.chat.zalo.me".to_string());
        let res = zalo_core::api::pc_post(
            &ctx,
            &parts.secret,
            &host,
            "/api/friend/feed/block",
            &json!({
                "fid": fid,
                "isBlockFeed": if block { 1 } else { 0 },
                "imei": parts.imei,
            }),
            Some(&parts.cookies),
        )
        .await
        .map_err(|e| e.to_string())?;
        self.db.set_feed_blocked(fid, block);
        Ok(res)
    }

    /// Trả về danh sách UID đang bị chặn xem Nhật ký đã lưu cục bộ trong SQLite.
    pub fn blocked_feed_uids(&self) -> std::collections::HashSet<String> {
        self.db.blocked_feed_uids()
    }

    /// Lấy danh sách ID nhóm chung với 1 người dùng (`POST /api/friend/group/related`).
    pub async fn related_groups(&self, fid: &str) -> Result<Vec<String>, String> {
        let fid = fid.trim();
        if fid.is_empty() {
            return Ok(Vec::new());
        }
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let host = zalo_core::api::resolve_host(&self.service_map_value(), &["friend"])
            .unwrap_or_else(|| "https://tt-friend-wpa.chat.zalo.me".to_string());
        // Endpoint `11439 getRelatedGroup`: trường `friend_ids` là chuỗi JSON mảng (`JSON.stringify([fid])`).
        let friend_ids_str = serde_json::to_string(&[fid]).unwrap_or_else(|_| "[]".into());
        let resp = zalo_core::api::pc_post(
            &ctx,
            &parts.secret,
            &host,
            "/api/friend/group/related",
            &json!({"friend_ids": friend_ids_str, "imei": parts.imei}),
            Some(&parts.cookies),
        )
        .await
        .map_err(|e| e.to_string())?;
        Ok(parse_related_group_ids(&resp, fid))
    }

    // -----------------------------------------------------------------------
    // Quản trị Nhóm chat (`tt-group-wpa`)
    // -----------------------------------------------------------------------

    /// Tạo nhóm chat mới (`GET /api/group/create/v2`). Trả `{ groupId, name }`.
    pub async fn create_group(&self, name: &str, members: &[String]) -> Result<Value, String> {
        let members: Vec<String> = members
            .iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        if members.len() < 2 {
            return Err("Chọn ít nhất 2 thành viên để tạo nhóm".into());
        }
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let host = zalo_core::api::resolve_host(&self.service_map_value(), &["group"])
            .unwrap_or_else(|| "https://tt-group-wpa.chat.zalo.me".to_string());
        let gname = name.trim();
        let member_types: Vec<i64> = vec![-1; members.len()];
        let payload = json!({
            "clientId": now_millis(),
            "gname": gname,
            "gdesc": Value::Null,
            "members": members,
            "memberTypes": member_types,
            "nameChanged": if gname.is_empty() { 0 } else { 1 },
            "createLink": 1,
            "clientLang": "vi",
            "imei": parts.imei,
            "groupType": 1,
        });
        let raw = zalo_core::api::pc_get_with_cookies(
            &ctx,
            &parts.secret,
            &host,
            "/api/group/create/v2",
            &payload,
            Some(&parts.cookies),
        )
        .await
        .map_err(|e| e.to_string())?;
        check_zalo_ec(&raw, "Tạo nhóm")?;
        let gid = id_text(raw.pointer("/data/groupId").or_else(|| raw.get("groupId")));
        if !gid.is_empty() {
            let gid = normalize_group_id(&gid);
            self.db.merge_group_ids(std::slice::from_ref(&gid));
            self.db
                .remember_group(&gid, gname, "", (members.len() + 1) as i64);
        }
        Ok(raw)
    }

    /// Mời thêm thành viên vào nhóm (`POST /api/group/invite/v2`).
    pub async fn group_invite_members(
        &self,
        group_id: &str,
        members: &[String],
    ) -> Result<Value, String> {
        let grid = normalize_group_id(group_id);
        let members: Vec<String> = members
            .iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        if grid.is_empty() || members.is_empty() {
            return Err("Thiếu id nhóm hoặc thành viên cần thêm".into());
        }
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let host = zalo_core::api::resolve_host(&self.service_map_value(), &["group"])
            .unwrap_or_else(|| "https://tt-group-wpa.chat.zalo.me".to_string());
        let member_types: Vec<i64> = vec![-1; members.len()];
        zalo_core::api::pc_post(
            &ctx,
            &parts.secret,
            &host,
            "/api/group/invite/v2",
            &json!({
                "grid": grid,
                "members": members,
                "memberTypes": member_types,
                "imei": parts.imei,
                "clientLang": "vi",
            }),
            Some(&parts.cookies),
        )
        .await
        .map_err(|e| e.to_string())
    }

    /// Mời thành viên ra khỏi nhóm (`POST /api/group/kickout`).
    pub async fn group_remove_members(
        &self,
        group_id: &str,
        members: &[String],
    ) -> Result<Value, String> {
        let grid = normalize_group_id(group_id);
        let members: Vec<String> = members
            .iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        if grid.is_empty() || members.is_empty() {
            return Err("Thiếu id nhóm hoặc thành viên".into());
        }
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let host = zalo_core::api::resolve_host(&self.service_map_value(), &["group"])
            .unwrap_or_else(|| "https://tt-group-wpa.chat.zalo.me".to_string());
        zalo_core::api::pc_post(
            &ctx,
            &parts.secret,
            &host,
            "/api/group/kickout",
            &json!({
                "grid": grid,
                "members": members,
                "imei": parts.imei,
            }),
            Some(&parts.cookies),
        )
        .await
        .map_err(|e| e.to_string())
    }

    /// Rời nhóm (`POST /api/group/leave`).
    pub async fn group_leave(&self, group_id: &str, silent: bool) -> Result<Value, String> {
        let grid = normalize_group_id(group_id);
        if grid.is_empty() {
            return Err("Thiếu id nhóm".into());
        }
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let host = zalo_core::api::resolve_host(&self.service_map_value(), &["group"])
            .unwrap_or_else(|| "https://tt-group-wpa.chat.zalo.me".to_string());
        zalo_core::api::pc_post(
            &ctx,
            &parts.secret,
            &host,
            "/api/group/leave",
            &json!({
                "grids": [grid],
                "imei": parts.imei,
                "silent": if silent { 1 } else { 0 },
                "language": "vi",
            }),
            Some(&parts.cookies),
        )
        .await
        .map_err(|e| e.to_string())
    }

    /// Giải tán nhóm (`POST /api/group/disperse` — chỉ trưởng nhóm).
    pub async fn group_disperse(&self, group_id: &str) -> Result<Value, String> {
        let grid = normalize_group_id(group_id);
        if grid.is_empty() {
            return Err("Thiếu id nhóm".into());
        }
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let host = zalo_core::api::resolve_host(&self.service_map_value(), &["group"])
            .unwrap_or_else(|| "https://tt-group-wpa.chat.zalo.me".to_string());
        zalo_core::api::pc_post(
            &ctx,
            &parts.secret,
            &host,
            "/api/group/disperse",
            &json!({
                "grid": grid,
                "imei": parts.imei,
            }),
            Some(&parts.cookies),
        )
        .await
        .map_err(|e| e.to_string())
    }

    /// Lấy / tạo mới / tắt link tham gia nhóm (`GET /api/group/link/{detail|new|disable}`).
    pub async fn group_link(&self, group_id: &str, action: &str) -> Result<String, String> {
        let grid = normalize_group_id(group_id);
        if grid.is_empty() {
            return Err("Thiếu id nhóm".into());
        }
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let host = zalo_core::api::resolve_host(&self.service_map_value(), &["group"])
            .unwrap_or_else(|| "https://tt-group-wpa.chat.zalo.me".to_string());
        let (path, payload) = match action {
            "new" | "enable" => ("/api/group/link/new", json!({"grid": grid, "imei": parts.imei})),
            "disable" => ("/api/group/link/disable", json!({"grid": grid})),
            _ => ("/api/group/link/detail", json!({"grid": grid, "imei": parts.imei})),
        };
        let raw = zalo_core::api::pc_get_with_cookies(
            &ctx,
            &parts.secret,
            &host,
            path,
            &payload,
            Some(&parts.cookies),
        )
        .await
        .map_err(|e| e.to_string())?;
        let link = raw
            .pointer("/data/link")
            .or_else(|| raw.get("link"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        Ok(link)
    }

    /// Xem trước thông tin nhóm từ link mời công khai (`GET /api/group/link/ginfo`):
    /// tên/mô tả/avatar/số thành viên theo link `zalo.me/g/...` (#122).
    pub async fn group_link_info(&self, link: &str) -> Result<Value, String> {
        let link = link.trim();
        if link.is_empty() {
            return Err("Thiếu link nhóm".into());
        }
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let host = zalo_core::api::resolve_host(&self.service_map_value(), &["group"])
            .unwrap_or_else(|| "https://tt-group-wpa.chat.zalo.me".to_string());
        let raw = zalo_core::api::pc_get_with_cookies(
            &ctx,
            &parts.secret,
            &host,
            "/api/group/link/ginfo",
            &json!({
                "link": link,
                "avatar_size": 120,
                "member_avatar_size": 120,
                "mpage": 1,
            }),
            Some(&parts.cookies),
        )
        .await
        .map_err(|e| e.to_string())?;
        check_zalo_ec(&raw, "Xem thông tin nhóm từ link")?;
        Ok(raw.get("data").cloned().unwrap_or(raw))
    }

    /// Tham gia nhóm qua link mời (`GET /api/group/link/join`, #122).
    /// Trả nguyên response để tầng UI dịch `error_code`
    /// (240 = nhóm bật phê duyệt thành viên, 178 = đã là thành viên).
    pub async fn join_group_by_link(&self, link: &str) -> Result<Value, String> {
        let link = link.trim();
        if link.is_empty() {
            return Err("Thiếu link nhóm".into());
        }
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let host = zalo_core::api::resolve_host(&self.service_map_value(), &["group"])
            .unwrap_or_else(|| "https://tt-group-wpa.chat.zalo.me".to_string());
        zalo_core::api::pc_get_with_cookies(
            &ctx,
            &parts.secret,
            &host,
            "/api/group/link/join",
            &json!({ "link": link, "clientLang": "vi" }),
            Some(&parts.cookies),
        )
        .await
        .map_err(|e| e.to_string())
    }

    /// Cập nhật cài đặt nhóm (`GET /api/group/setting/update`, và `/api/group/link/{new|disable}`
    /// nếu có `enableLink` trong `patch`). Tự nạp cấu hình hiện tại qua `group_info` khi `patch`
    /// chỉ đổi 1-vài cờ để không ghi đè các cài đặt còn lại của nhóm.
    pub async fn update_group_settings(
        &self,
        group_id: &str,
        patch: &Value,
    ) -> Result<Value, String> {
        let grid = normalize_group_id(group_id);
        if grid.is_empty() {
            return Err("Thiếu id nhóm".into());
        }
        let mut link_result: Option<(bool, String)> = None;
        if patch.get("enableLink").is_some() {
            let on = setting_flag(patch, "enableLink");
            let link = self
                .group_link(&grid, if on { "enable" } else { "disable" })
                .await?;
            link_result = Some((on, link));
        }

        const SETTING_KEYS: &[&str] = &[
            "blockName",
            "signAdminMsg",
            "addMemberOnly",
            "setTopicOnly",
            "enableMsgHistory",
            "lockCreatePost",
            "lockCreatePoll",
            "joinAppr",
            "lockSendMsg",
            "bannFeature",
            "dirtyMedia",
            "banDuration",
        ];
        let has_setting_patch = SETTING_KEYS.iter().any(|k| patch.get(*k).is_some());
        if !has_setting_patch {
            if let Some((on, link)) = link_result {
                return Ok(json!({
                    "error_code": 0,
                    "enableLink": on,
                    "link": link,
                }));
            }
            return Ok(json!({"error_code": 0}));
        }

        let has_all_keys = SETTING_KEYS.iter().all(|k| patch.get(*k).is_some());
        let current = if has_all_keys {
            Value::Null
        } else {
            let info = self.group_info(&grid).await?;
            info.get("setting").cloned().unwrap_or(Value::Null)
        };
        let params = build_group_setting_params(&grid, &current, patch);

        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let host = zalo_core::api::resolve_host(&self.service_map_value(), &["group"])
            .unwrap_or_else(|| "https://tt-group-wpa.chat.zalo.me".to_string());
        let mut raw = zalo_core::api::pc_get_with_cookies(
            &ctx,
            &parts.secret,
            &host,
            "/api/group/setting/update",
            &params,
            Some(&parts.cookies),
        )
        .await
        .map_err(|e| e.to_string())?;
        let ec = raw.get("error_code").and_then(Value::as_i64).unwrap_or(0);
        if ec != 0 {
            let msg = raw
                .get("error_message")
                .and_then(Value::as_str)
                .unwrap_or("Không thể cập nhật cài đặt nhóm");
            return Err(format!("{msg} (mã {ec})"));
        }
        if let Some((on, link)) = link_result {
            if let Some(obj) = raw.as_object_mut() {
                obj.insert("enableLink".into(), json!(on));
                obj.insert("link".into(), json!(link));
            }
        }
        Ok(raw)
    }

    /// Bộ kiểm tra sức khoẻ toàn bộ API đọc (không ghi/gửi tin thật) trên phiên hiện hành.
    /// Dùng cho `--api-check`, self-test định kỳ và kiểm chứng trực tiếp ở dev mode.
    pub async fn probe_all_apis(&self) -> Value {
        let mut checks: Vec<Value> = Vec::new();
        let mut push_check = |name: &str, ms: u128, res: Result<String, String>| {
            let (ok, detail) = match res {
                Ok(d) => (true, d),
                Err(e) => (false, e),
            };
            checks.push(json!({
                "name": name,
                "ok": ok,
                "ms": ms as u64,
                "detail": detail,
            }));
        };

        macro_rules! probe {
            ($name:expr, $expr:expr, |$v:ident| $fmt:expr) => {{
                let t0 = std::time::Instant::now();
                let r = ($expr).await.map(|$v| $fmt);
                push_check($name, t0.elapsed().as_millis(), r);
            }};
        }

        let sess = self.session_status().await;
        let logged_in = sess.get("logged_in").and_then(Value::as_bool) == Some(true);
        push_check(
            "session_status",
            0,
            if logged_in {
                Ok("logged_in=true".into())
            } else {
                Err("not_logged_in".into())
            },
        );
        if !logged_in {
            return json!({
                "ok": false,
                "passed": 0,
                "failed": 1,
                "total": 1,
                "checks": checks,
            });
        }

        probe!("own_profile", self.own_profile(), |v| {
            format!("name={}", v["name"].as_str().unwrap_or(""))
        });

        let t0 = std::time::Instant::now();
        let threads_res = self.threads().await;
        let threads_list = threads_res.clone().unwrap_or_default();
        push_check(
            "threads",
            t0.elapsed().as_millis(),
            threads_res.map(|v| format!("count={}", v.len())),
        );

        probe!("friends_list", self.friends_list(), |v| {
            format!("count={}", v.len())
        });
        probe!("friend_requests_incoming", self.friend_requests_incoming(), |v| {
            let inc = v.iter().filter(|x| x["incoming"].as_bool() == Some(true)).count();
            format!("total={} incoming={inc}", v.len())
        });
        probe!("friend_requests_sent", self.friend_requests_sent(), |v| {
            format!("count={}", v.len())
        });
        probe!("get_aliases", self.get_aliases(), |v| format!("count={}", v.len()));
        probe!("get_pin_conversations", self.get_pin_conversations(), |v| {
            let n = v.get("conversations").and_then(Value::as_array).map(|a| a.len()).unwrap_or(0);
            format!("pins={n}")
        });
        probe!("get_mute", self.get_mute(), |v| {
            let n = v.get("chatEntries").and_then(Value::as_array).map(|a| a.len()).unwrap_or(0);
            format!("muted={n}")
        });
        probe!("get_hidden_conversations", self.get_hidden_conversations(), |v| {
            let n = v.get("threads").and_then(Value::as_array).map(|a| a.len()).unwrap_or(0);
            format!("hidden={n}")
        });
        probe!("get_archived_conversations", self.get_archived_conversations(), |v| {
            let n = v.get("items").and_then(Value::as_array).map(|a| a.len()).unwrap_or(0);
            format!("archived={n}")
        });
        probe!("get_conversation_labels", self.get_conversation_labels(), |v| {
            format!("has_data={}", v.get("labelData").is_some())
        });
        probe!("get_unread_marks", self.get_unread_marks(), |v| format!("count={}", v.len()));
        probe!("get_auto_delete_convers", self.get_auto_delete_convers(), |v| {
            format!("count={}", v.len())
        });
        probe!("parse_link", self.parse_link("https://zalo.me"), |v| {
            let t = v
                .pointer("/data/title")
                .or_else(|| v.get("title"))
                .and_then(Value::as_str)
                .unwrap_or("");
            format!("title={}", t.chars().take(40).collect::<String>())
        });
        probe!("get_sticker_hello", self.get_sticker_hello(), |v| {
            let n = v.get("stickers").and_then(Value::as_array).map(|a| a.len()).unwrap_or(0);
            format!("stickers={n}")
        });
        probe!("sticker_store", self.sticker_store(), |v| {
            let n = v.get("packs").and_then(Value::as_array).map(|a| a.len()).unwrap_or(0);
            format!("packs={n}")
        });
        probe!("my_sticker_packs", self.my_sticker_packs(), |v| {
            let n = v.get("catIds").and_then(Value::as_array).map(|a| a.len()).unwrap_or(0);
            format!("packs={n}")
        });
        probe!("gif_trending", self.gif_trending(0, 12), |v| {
            let n = v.get("data_list").and_then(Value::as_array).map(|a| a.len()).unwrap_or(0);
            format!("items={n}")
        });
        probe!("gif_search", self.gif_search("hello", 0, 12), |v| {
            let n = v.get("data_list").and_then(Value::as_array).map(|a| a.len()).unwrap_or(0);
            format!("items={n}")
        });

        let friend_tid = threads_list
            .iter()
            .find(|t| {
                t["group"].as_bool() != Some(true)
                    && t["oa"].as_bool() != Some(true)
                    && t["cloud"].as_bool() != Some(true)
            })
            .and_then(|t| t["id"].as_str())
            .map(str::to_string);
        let group_tid = threads_list
            .iter()
            .find(|t| t["group"].as_bool() == Some(true))
            .and_then(|t| t["id"].as_str())
            .map(str::to_string);

        if let Some(ref fid) = friend_tid {
            probe!("user_profile", self.user_profile(fid), |v| {
                format!("name={}", v["name"].as_str().unwrap_or(""))
            });
            probe!("profile_extra", self.profile_extra(fid), |v| {
                format!("keys={}", v.as_object().map(|o| o.len()).unwrap_or(0))
            });
            probe!("related_groups", self.related_groups(fid), |v| {
                format!("groups={}", v.len())
            });
            probe!("get_last_online", self.get_last_online(fid), |v| {
                format!("lastOnline={}", v["lastOnline"])
            });
            probe!("get_pinned_1on1", self.get_pinned(fid), |v| {
                let n = v.get("items").and_then(Value::as_array).map(|a| a.len()).unwrap_or(0);
                format!("items={n}")
            });
            probe!("reminder_list_1on1", self.reminder_list(fid), |v| {
                format!("ec={}", v.get("error_code").and_then(Value::as_i64).unwrap_or(0))
            });
            probe!("get_msg_status_1on1", self.get_msg_status(fid, &[]), |v| {
                let n = v.get("entries").and_then(Value::as_array).map(|a| a.len()).unwrap_or(0);
                format!("entries={n}")
            });
        }
        if let Some(ref gid) = group_tid {
            probe!("group_info", self.group_info(gid), |v| {
                let n = v.get("members").and_then(Value::as_array).map(|a| a.len()).unwrap_or(0);
                format!("members={n}")
            });
            probe!("group_link_detail", self.group_link(gid, "detail"), |v| {
                format!("has_link={}", !v.is_empty())
            });
            probe!("get_pinned_group", self.get_pinned(gid), |v| {
                let n = v.get("items").and_then(Value::as_array).map(|a| a.len()).unwrap_or(0);
                format!("items={n}")
            });
            probe!("reminder_list_group", self.reminder_list(gid), |v| {
                format!("ec={}", v.get("error_code").and_then(Value::as_i64).unwrap_or(0))
            });
            probe!("get_msg_status_group", self.get_msg_status(gid, &[]), |v| {
                let n = v.get("entries").and_then(Value::as_array).map(|a| a.len()).unwrap_or(0);
                format!("entries={n}")
            });
        }
        let gids: Vec<String> = group_tid.into_iter().collect();
        let fids: Vec<String> = friend_tid.into_iter().collect();
        probe!("get_last_seen_bulk", self.get_last_seen_bulk(&fids, &gids), |v| {
            format!("status={}", v.get("status").and_then(Value::as_i64).unwrap_or(0))
        });

        let passed = checks.iter().filter(|c| c["ok"].as_bool() == Some(true)).count();
        let failed = checks.len().saturating_sub(passed);
        json!({
            "ok": failed == 0,
            "passed": passed,
            "failed": failed,
            "total": checks.len(),
            "checks": checks,
        })
    }
}
