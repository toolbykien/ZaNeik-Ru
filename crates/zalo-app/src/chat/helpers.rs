use super::*;

pub(super) fn id_text(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

/// Map mọi nhóm trong phản hồi `getmg-v2`: `data.gridInfoMap` (shape live
/// đã verify). Chấp nhận biến thể `data.groupInfoMap` và `gridInfoMap` ở
/// gốc khi server đổi shape — key là grid trần.
pub(super) fn normalize_group_info_map(raw: &Value) -> std::collections::HashMap<String, Value> {
    let mut out = std::collections::HashMap::new();
    for pointer in [
        "/data/gridInfoMap",
        "/data/groupInfoMap",
        "/gridInfoMap",
        "/groupInfoMap",
    ] {
        if let Some(map) = raw.pointer(pointer).and_then(Value::as_object) {
            for k in map.keys() {
                out.insert(k.clone(), normalize_group_info(&raw, k));
            }
            if !out.is_empty() {
                return out;
            }
        }
    }
    out
}

pub(crate) fn clean_media_url(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.ends_with("/default") {
        String::new()
    } else {
        trimmed.to_string()
    }
}

pub(super) fn clean_sdob(raw: &str, dob: Option<i64>) -> String {
    let trimmed = raw.trim();
    if dob == Some(0) || trimmed.is_empty() || trimmed == "01/01/1970" || trimmed == "1970-01-01" {
        String::new()
    } else {
        trimmed.to_string()
    }
}

/// Đọc cờ `display_seen_status` (`0|1` hoặc `bool`) từ phản hồi `GET /api/setting/me`.
pub(crate) fn parse_display_seen_status(resp: &Value) -> Option<bool> {
    let unwrap_json = |v: &Value| -> Value {
        match v {
            Value::String(s) => serde_json::from_str::<Value>(s.trim()).unwrap_or(Value::Null),
            other => other.clone(),
        }
    };
    let mut roots = vec![resp.clone()];
    if let Some(d) = resp.get("data") {
        let p = unwrap_json(d);
        if let Some(s) = p.get("setting") {
            roots.push(unwrap_json(s));
        }
        if let Some(d2) = p.get("data") {
            let p2 = unwrap_json(d2);
            if let Some(s2) = p2.get("setting") {
                roots.push(unwrap_json(s2));
            }
            roots.push(p2);
        }
        roots.push(p);
    }
    if let Some(s) = resp.get("setting") {
        roots.push(unwrap_json(s));
    }
    for r in roots {
        if let Some(v) = r.get("display_seen_status") {
            if let Some(b) = v.as_bool() {
                return Some(b);
            }
            if let Some(n) = v.as_i64() {
                return Some(n != 0);
            }
            if let Some(s) = v.as_str() {
                match s.trim().to_ascii_lowercase().as_str() {
                    "1" | "true" => return Some(true),
                    "0" | "false" => return Some(false),
                    _ => {}
                }
            }
        }
    }
    None
}

/// Phân tích phản hồi `getStatusMsg` (1-1 và nhóm) hỗ trợ cả dạng có mảng con `ids[]`
/// lẫn dạng 1-1 phẳng `{tId, seen, deliver}` / `{seenMsgId, deliverMsgId}` trực tiếp trên `statusInfos[]` hoặc `data`.
pub(crate) fn parse_status_msg_entries(
    resp: &Value,
    tid: &str,
    me_uid: &str,
) -> Vec<(String, i64, i64)> {
    let unwrap_json = |v: &Value| -> Value {
        match v {
            Value::String(s) => serde_json::from_str::<Value>(s.trim()).unwrap_or(Value::Null),
            other => other.clone(),
        }
    };
    let mut root_val = resp.clone();
    if let Some(d) = resp.get("data") {
        let parsed = unwrap_json(d);
        if let Some(inner_d) = parsed.get("data") {
            let inner_parsed = unwrap_json(inner_d);
            if inner_parsed.is_object() || inner_parsed.is_array() {
                root_val = inner_parsed;
            } else if parsed.is_object() || parsed.is_array() {
                root_val = parsed;
            }
        } else if parsed.is_object() || parsed.is_array() {
            root_val = parsed;
        }
    }

    let read_i64 = |obj: &Value, keys: &[&str]| -> i64 {
        for k in keys {
            if let Some(v) = obj.get(*k) {
                let n = v
                    .as_i64()
                    .or_else(|| v.as_str().and_then(|s| s.trim().parse::<i64>().ok()))
                    .unwrap_or(0);
                if n > 0 {
                    return n;
                }
            }
        }
        0
    };
    let read_uid = |obj: &Value, keys: &[&str]| -> String {
        for k in keys {
            if let Some(v) = obj.get(*k) {
                let s = v
                    .as_str()
                    .map(|x| x.trim().to_string())
                    .or_else(|| v.as_i64().map(|n| n.to_string()))
                    .unwrap_or_default();
                if !s.is_empty() && s != "0" && s != me_uid {
                    return s;
                }
            }
        }
        String::new()
    };

    let mut out: Vec<(String, i64, i64)> = Vec::new();
    let push_item = |out: &mut Vec<(String, i64, i64)>, item: &Value, fallback_uid: &str| {
        let seen_id = read_i64(item, &["seen", "seenMsgId", "lastSeenMsgId", "seen_msg_id"]);
        let deliv_id = read_i64(
            item,
            &["deliver", "deliverMsgId", "delivered", "lastDeliverMsgId", "deliver_msg_id"],
        );
        if seen_id <= 0 && deliv_id <= 0 {
            return;
        }
        let mut uid = read_uid(item, &["id", "uid", "userId", "idTo", "tId"]);
        if uid.is_empty() && !fallback_uid.is_empty() && fallback_uid != "0" && fallback_uid != me_uid
        {
            uid = fallback_uid.to_string();
        }
        if !uid.is_empty() && uid != "0" && uid != me_uid {
            out.push((uid, seen_id, deliv_id));
        }
    };

    let infos = root_val
        .get("statusInfos")
        .or_else(|| root_val.pointer("/data/statusInfos"))
        .or_else(|| resp.pointer("/data/statusInfos"))
        .or_else(|| resp.get("statusInfos"))
        .and_then(Value::as_array)
        .or_else(|| root_val.as_array())
        .cloned()
        .unwrap_or_default();

    for info in &infos {
        if let Some(arr) = info.get("ids").and_then(Value::as_array) {
            for item in arr {
                push_item(&mut out, item, "");
            }
        } else {
            // 1-1 `getStatusMsg` trả phẳng `{tId, seen, deliver}` trực tiếp trên từng phần tử `statusInfos`.
            push_item(&mut out, info, tid);
        }
    }
    if out.is_empty() {
        if let Some(by_tid) = root_val.get(tid) {
            push_item(&mut out, by_tid, tid);
        } else if root_val.is_object() {
            push_item(&mut out, &root_val, tid);
        }
    }
    out
}

/// Nhận diện hội thoại Cloud của tôi / My Documents / Truyền File hệ thống (`send2me_id`,
/// `displayName == "My Documents" | "Cloud của tôi" | "My Cloud"`, `zaloName == "Truyền File"`,
/// `username == "t_m7e0gb8n8z"`).
pub(crate) fn is_my_documents_profile(v: &Value, name: &str, avatar: &str) -> bool {
    let zname = v
        .get("zaloName")
        .or_else(|| v.get("zalo_name"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    let uname = v.get("username").and_then(Value::as_str).unwrap_or("").trim();
    let n = name.trim();
    let av = avatar.to_ascii_lowercase();
    n.eq_ignore_ascii_case("My Documents")
        || n.eq_ignore_ascii_case("My Cloud")
        || n.to_lowercase() == "cloud của tôi"
        || n.to_lowercase() == "truyền file"
        || zname.eq_ignore_ascii_case("My Documents")
        || zname.to_lowercase() == "truyền file"
        || zname.to_lowercase() == "cloud của tôi"
        || uname == "t_m7e0gb8n8z"
        || av.contains("my_documents")
        || av.contains("zds_cic_cloud")
}

/// `getgi/v2` / `getmg-v2` trả `data.gridInfoMap[grid]`; danh sách thành viên nằm
/// ở `currentMems` (`getgi/v2`) hoặc `members` (`getmg-v2` cũ). Chuẩn hoá phẳng cho UI.
pub(super) fn normalize_group_info(raw: &Value, group_id: &str) -> Value {
    let map = raw
        .pointer("/data/gridInfoMap")
        .or_else(|| raw.pointer("/data/groupInfoMap"))
        .or_else(|| raw.pointer("/gridInfoMap"))
        .or_else(|| raw.pointer("/groupInfoMap"))
        .and_then(|x| x.as_object());
    let info = map
        .and_then(|m| m.get(group_id))
        .or_else(|| map.and_then(|m| m.values().next()))
        .or_else(|| raw.get("data"))
        .cloned()
        .unwrap_or(Value::Null);

    let admin_ids: Vec<String> = info
        .get("adminIds")
        .and_then(|x| x.as_array())
        .map(|a| a.iter().map(|v| id_text(Some(v))).collect())
        .unwrap_or_default();
    let creator = id_text(info.get("creatorId").or_else(|| info.get("creator")));

    let mut members: Vec<Value> = Vec::new();
    let mem_arr = info
        .get("currentMems")
        .and_then(Value::as_array)
        .filter(|a| !a.is_empty())
        .or_else(|| info.get("members").and_then(Value::as_array));
    if let Some(arr) = mem_arr {
        for m in arr {
            let uid = id_text(
                m.get("id")
                    .or_else(|| m.get("userId"))
                    .or_else(|| m.get("uid")),
            );
            if uid.is_empty() {
                continue;
            }
            let name = m
                .get("dName")
                .or_else(|| m.get("displayName"))
                .or_else(|| m.get("zaloName"))
                .or_else(|| m.get("name"))
                .and_then(|x| x.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(&uid)
                .to_string();
            let avatar = clean_media_url(
                m.get("avatar")
                    .or_else(|| m.get("avt"))
                    .and_then(|x| x.as_str())
                    .unwrap_or(""),
            );
            let global = m
                .get("globalId")
                .or_else(|| m.get("global_id"))
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string();
            let admin = admin_ids.iter().any(|a| a == &uid) || creator == uid;
            members.push(json!({
                "uid": uid,
                "name": name,
                "avatar": avatar,
                "global": global,
                "admin": admin,
            }));
        }
    }
    members.sort_by(|a, b| {
        let aa = a.get("admin").and_then(|x| x.as_bool()).unwrap_or(false);
        let bb = b.get("admin").and_then(|x| x.as_bool()).unwrap_or(false);
        bb.cmp(&aa)
    });

    let name = info
        .get("name")
        .or_else(|| info.get("gname"))
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    let desc = info
        .get("desc")
        .or_else(|| info.get("gdesc"))
        .or_else(|| info.get("description"))
        .or_else(|| info.get("groupDesc"))
        .or_else(|| info.get("group_description"))
        .or_else(|| info.get("subDesc"))
        .or_else(|| info.get("status"))
        .and_then(|x| x.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("null"))
        .unwrap_or("")
        .to_string();
    if std::env::var_os("ZANEIK_WS_DEBUG").is_some_and(|v| v == "1") {
        let keys: Vec<&str> = info
            .as_object()
            .map(|o| o.keys().map(String::as_str).collect())
            .unwrap_or_default();
        eprintln!(
            "[group-info] gid={group_id} name={name:?} desc={desc:?} total={total_dbg} keys={keys:?}",
            total_dbg = info.get("totalMember").and_then(Value::as_i64).unwrap_or(-1),
        );
    }
    let avatar = clean_media_url(
        info.get("avt")
            .or_else(|| info.get("avatar"))
            .and_then(|x| x.as_str())
            .unwrap_or(""),
    );
    let global = info
        .get("globalId")
        .or_else(|| info.get("global_id"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let total = info
        .get("totalMember")
        .and_then(|x| x.as_i64())
        .unwrap_or(members.len() as i64);

    let raw_setting = info.get("setting").unwrap_or(&Value::Null);
    let enable_link = if raw_setting.get("enableLink").is_some() {
        setting_flag(raw_setting, "enableLink")
    } else if info.get("enableLink").is_some() {
        setting_flag(&info, "enableLink")
    } else if let Some(ld) = info.get("linkDetail") {
        setting_flag(ld, "enabled") || setting_flag(ld, "enableLink")
    } else {
        false
    };
    let setting = json!({
        "blockName": setting_flag(raw_setting, "blockName"),
        "signAdminMsg": setting_flag(raw_setting, "signAdminMsg"),
        "setTopicOnly": setting_flag(raw_setting, "setTopicOnly"),
        "enableMsgHistory": setting_flag(raw_setting, "enableMsgHistory"),
        "lockCreatePost": setting_flag(raw_setting, "lockCreatePost"),
        "lockCreatePoll": setting_flag(raw_setting, "lockCreatePoll"),
        "lockSendMsg": setting_flag(raw_setting, "lockSendMsg"),
        "lockViewMember": setting_flag(raw_setting, "lockViewMember"),
        "joinAppr": setting_flag(raw_setting, "joinAppr"),
        "addMemberOnly": setting_flag(raw_setting, "addMemberOnly"),
        "enableLink": enable_link,
        "bannFeature": setting_flag(raw_setting, "bannFeature"),
        "dirtyMedia": setting_flag(raw_setting, "dirtyMedia"),
        "banDuration": raw_setting.get("banDuration").and_then(Value::as_i64).unwrap_or(0),
    });

    let mut member_avatars: Vec<String> = Vec::new();
    for m in &members {
        let av = clean_media_url(m.get("avatar").and_then(Value::as_str).unwrap_or(""));
        if !av.is_empty() && !member_avatars.iter().any(|x| x == &av) {
            member_avatars.push(av);
            if member_avatars.len() >= 4 {
                break;
            }
        }
    }
    if member_avatars.is_empty() {
        member_avatars = extract_group_member_avatars(&info);
    }

    json!({
        "id": group_id,
        "global": global,
        "name": name,
        "desc": desc,
        "avatar": avatar,
        "total": total,
        "creator": creator,
        "creator_id": creator,
        "admins": admin_ids,
        "admin_ids": admin_ids,
        "setting": setting,
        "member_avatars": member_avatars,
        "members": members,
    })
}

pub(super) fn setting_flag(obj: &Value, key: &str) -> bool {
    match obj.get(key) {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_i64().map(|v| v != 0).unwrap_or(false),
        Some(Value::String(s)) => matches!(s.trim().to_ascii_lowercase().as_str(), "1" | "true"),
        _ => false,
    }
}

/// Dựng payload cập nhật cấu hình nhóm cho `GET /api/group/setting/update`:
/// gộp `patch` đè lên `current`, quy đổi mọi cờ boolean/int về 0/1.
pub(super) fn build_group_setting_params(group_id: &str, current: &Value, patch: &Value) -> Value {
    let pick_flag = |key: &str, default_val: bool| -> i64 {
        let b = if patch.get(key).is_some() {
            setting_flag(patch, key)
        } else if current.get(key).is_some() {
            setting_flag(current, key)
        } else {
            default_val
        };
        if b { 1 } else { 0 }
    };
    let ban_duration = patch
        .get("banDuration")
        .or_else(|| current.get("banDuration"))
        .and_then(|v| v.as_i64().or_else(|| v.as_str().and_then(|s| s.parse().ok())))
        .unwrap_or(0);
    json!({
        "grid": group_id,
        "blockName": pick_flag("blockName", false),
        "signAdminMsg": pick_flag("signAdminMsg", false),
        "addMemberOnly": pick_flag("addMemberOnly", false),
        "setTopicOnly": pick_flag("setTopicOnly", false),
        "enableMsgHistory": pick_flag("enableMsgHistory", true),
        "lockCreatePost": pick_flag("lockCreatePost", false),
        "lockCreatePoll": pick_flag("lockCreatePoll", false),
        "joinAppr": pick_flag("joinAppr", false),
        "lockSendMsg": pick_flag("lockSendMsg", false),
        "bannFeature": pick_flag("bannFeature", false),
        "dirtyMedia": pick_flag("dirtyMedia", false),
        "banDuration": ban_duration,
    })
}

/// Trích tối đa 4 URL avatar thành viên hợp lệ (không rỗng, không `/default`) từ
/// object nhóm trong `getlg/v3` / `getgi/v2` / `getmg-v2`.
pub(super) fn extract_group_member_avatars(gr: &Value) -> Vec<String> {
    let mut avs: Vec<String> = Vec::new();
    for key in ["avtList", "memberAvatars", "memList", "currentMems", "members"] {
        let Some(arr) = gr.get(key).and_then(Value::as_array) else {
            continue;
        };
        for item in arr {
            let raw = match item {
                Value::String(s) => s.as_str(),
                Value::Object(obj) => obj
                    .get("avatar")
                    .or_else(|| obj.get("avt"))
                    .and_then(Value::as_str)
                    .unwrap_or(""),
                _ => "",
            };
            let cleaned = clean_media_url(raw);
            if cleaned.is_empty() || avs.iter().any(|x| x == &cleaned) {
                continue;
            }
            avs.push(cleaned);
            if avs.len() >= 4 {
                return avs;
            }
        }
        if !avs.is_empty() {
            return avs;
        }
    }
    avs
}

/// Dựng dòng hội thoại cho một bản ghi từ `/api/social/friend/getfriends`,
/// gắn cờ `isFriend` rõ ràng (chỉ `true` với bạn bè cá nhân, `false` với OA & Cloud).
pub(super) fn build_friend_thread_row(
    f: &Value,
    id: &str,
    name: &str,
    avatar: &str,
    ftype: i64,
    is_oa: bool,
    is_cloud: bool,
) -> Value {
    json!({
        "id": id,
        "name": name,
        "last": "",
        "presence": f.get("status").and_then(|x| x.as_str()).unwrap_or(""),
        "is_active": f.get("isActive").and_then(|x| x.as_i64()).unwrap_or(0),
        "last_active": f.get("lastActionTime").and_then(|x| x.as_i64()).unwrap_or(0),
        "avatar": avatar,
        "type": ftype,
        "oa": is_oa,
        "cloud": is_cloud,
        "isFriend": !is_oa && !is_cloud,
    })
}

/// Số dạng chuỗi của Zalo (`globalMsgId`/`cliMsgId`) → giữ dạng số nguyên khi parse được,
/// ngược lại giữ chuỗi gốc.
pub(super) fn num_or_str(s: &str) -> Value {
    s.parse::<i64>().map(Value::from).unwrap_or_else(|_| Value::String(s.to_string()))
}

/// `me-v2` → shape phẳng cho UI: `{uid,global,name,avatar,status}`.
/// Name ưu tiên `displayName` → `zaloName`; uid từ `userId` (số hoặc chuỗi)
/// fallback `fallback_uid`; mọi trường thiếu → rỗng (UI tự fallback chữ cái).
pub(super) fn normalize_own_profile(raw: &Value, fallback_uid: &str) -> Value {
    let p = raw
        .pointer("/data/profile")
        .or_else(|| raw.get("profile"))
        .or_else(|| raw.get("data"))
        .cloned()
        .unwrap_or(Value::Null);
    let uid = id_text(
        p.get("userId")
            .or_else(|| p.get("uid"))
            .filter(|x| !id_text(Some(x)).is_empty()),
    );
    let uid = if uid.is_empty() {
        fallback_uid.to_string()
    } else {
        uid
    };
    let name = p
        .get("displayName")
        .or_else(|| p.get("zaloName"))
        .or_else(|| p.get("name"))
        .and_then(|x| x.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(&uid)
        .to_string();
    let avatar = clean_media_url(
        p.get("avatar")
            .or_else(|| p.get("avt"))
            .and_then(|x| x.as_str())
            .unwrap_or(""),
    );
    let global = p
        .get("globalId")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    let status = p
        .get("status")
        .or_else(|| p.get("personalSignature"))
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    let cover = clean_media_url(p.get("cover").and_then(|x| x.as_str()).unwrap_or(""));
    let gender = p.get("gender").and_then(|x| x.as_i64()).unwrap_or(0);
    let sdob = clean_sdob(
        p.get("sdob").and_then(|x| x.as_str()).unwrap_or(""),
        p.get("dob").and_then(|x| x.as_i64()),
    );
    let phone = p
        .get("phoneNumber")
        .or_else(|| p.get("phone"))
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    json!({
        "uid": uid,
        "global": global,
        "name": name,
        "avatar": avatar,
        "status": status,
        "cover": cover,
        "gender": gender,
        "sdob": sdob,
        "phone": phone,
    })
}

pub(super) fn normalize_user_profile(v: &Value, fallback_uid: &str) -> Value {
    let uid = id_text(v.get("userId").or_else(|| v.get("uid")));
    let uid = if uid.is_empty() {
        fallback_uid.to_string()
    } else {
        uid
    };
    let name = v
        .get("displayName")
        .or_else(|| v.get("zaloName"))
        .or_else(|| v.get("display_name"))
        .or_else(|| v.get("zalo_name"))
        .or_else(|| v.get("name"))
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&uid)
        .to_string();
    let zalo_name = v
        .get("zaloName")
        .or_else(|| v.get("zalo_name"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let avatar = clean_media_url(
        v.get("avatar")
            .or_else(|| v.get("avt"))
            .and_then(Value::as_str)
            .unwrap_or(""),
    );
    let cover = clean_media_url(
        v.get("cover")
            .or_else(|| v.get("bgavatar"))
            .and_then(Value::as_str)
            .unwrap_or(""),
    );
    let status = v
        .get("status")
        .or_else(|| v.get("personalSignature"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let sdob = clean_sdob(
        v.get("sdob").and_then(Value::as_str).unwrap_or(""),
        v.get("dob").and_then(Value::as_i64),
    );
    let phone = v
        .get("phoneNumber")
        .or_else(|| v.get("phone"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let gender = v.get("gender").and_then(Value::as_i64).unwrap_or(-1);
    let ftype = v.get("type").and_then(Value::as_i64).unwrap_or(0);
    let is_cloud = is_my_documents_profile(v, &name, &avatar);
    let is_oa = !is_cloud && friend_is_oa(v, &name, ftype);
    let is_friend = v.get("isFr").and_then(Value::as_i64).unwrap_or(0) == 1;
    // `isActiveWeb` / `isActive` trên hồ sơ chỉ là cờ kích hoạt tài khoản, không phải trạng thái online.
    let online = false;
    json!({
        "uid": uid,
        "name": name,
        "zalo_name": zalo_name,
        "avatar": avatar,
        "cover": cover,
        "status": status,
        "sdob": sdob,
        "phone": phone,
        "gender": gender,
        "is_friend": is_friend,
        "online": online,
        "oa": is_oa,
        "cloud": is_cloud,
    })
}

/// Bổ sung các trường còn thiếu vào hồ sơ đã chuẩn hoá từ phản hồi `/api/social/profile/extra`.
/// Trích cờ chặn xem Nhật ký từ payload Zalo (`isBlockFeed` / `blockFeed` / `isBlockedFeed` / `hideFeed`).
pub(super) fn extract_block_feed_flag(obj: &serde_json::Map<String, Value>) -> Option<bool> {
    for k in [
        "isBlockFeed",
        "blockFeed",
        "isBlockedFeed",
        "is_block_feed",
        "hideFeed",
    ] {
        if let Some(v) = obj.get(k) {
            if let Some(b) = v.as_bool() {
                return Some(b);
            }
            if let Some(n) = v.as_i64() {
                return Some(n != 0);
            }
        }
    }
    None
}

pub(super) fn merge_profile_extra(prof: &mut Value, extra: &Value) {
    let Some(dst) = prof.as_object_mut() else {
        return;
    };
    let src = extra
        .pointer("/data/profile")
        .or_else(|| extra.get("data"))
        .unwrap_or(extra);
    let Some(obj) = src.as_object() else {
        return;
    };
    if let Some(blocked) = extract_block_feed_flag(obj) {
        dst.insert("is_block_feed".into(), Value::Bool(blocked));
    }
    let is_empty_field = |m: &serde_json::Map<String, Value>, k: &str| {
        m.get(k).and_then(Value::as_str).unwrap_or("").trim().is_empty()
    };
    if is_empty_field(dst, "cover") {
        let cov = clean_media_url(
            obj.get("cover")
                .or_else(|| obj.get("bgavatar"))
                .and_then(Value::as_str)
                .unwrap_or(""),
        );
        if !cov.is_empty() {
            dst.insert("cover".into(), Value::String(cov));
        }
    }
    if is_empty_field(dst, "status") {
        let st = obj
            .get("status")
            .or_else(|| obj.get("personalSignature"))
            .or_else(|| obj.get("bio"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        if !st.is_empty() {
            dst.insert("status".into(), Value::String(st));
        }
    }
    if is_empty_field(dst, "sdob") {
        let sd = clean_sdob(
            obj.get("sdob").and_then(Value::as_str).unwrap_or(""),
            obj.get("dob").and_then(Value::as_i64),
        );
        if !sd.is_empty() {
            dst.insert("sdob".into(), Value::String(sd));
        }
    }
    if is_empty_field(dst, "phone") {
        let ph = obj
            .get("phoneNumber")
            .or_else(|| obj.get("phone"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        if !ph.is_empty() {
            dst.insert("phone".into(), Value::String(ph));
        }
    }
}

/// Trích danh sách group ID chung từ phản hồi `/api/friend/group/related`.
pub(super) fn parse_related_group_ids(resp: &Value, fid: &str) -> Vec<String> {
    let root = resp.get("data").unwrap_or(resp);
    let arr = root
        .get("groupRelateds")
        .and_then(|g| g.get(fid))
        .or_else(|| root.get(fid))
        .or_else(|| root.get("gids"))
        .or_else(|| root.get("groups"))
        .and_then(Value::as_array);
    let mut out = Vec::new();
    if let Some(items) = arr {
        for it in items {
            let id = match it {
                Value::String(s) => s.trim().to_string(),
                Value::Number(n) => n.to_string(),
                Value::Object(m) => id_text(m.get("groupId").or_else(|| m.get("gid")).or_else(|| m.get("id"))),
                _ => String::new(),
            };
            if !id.is_empty() && !out.contains(&id) {
                out.push(id);
            }
        }
    }
    out
}

pub(super) fn normalize_incoming_requests(raw: &Value) -> Vec<Value> {
    let mut out = Vec::new();
    let Some(items) = raw
        .pointer("/data/recommItems")
        .or_else(|| raw.get("recommItems"))
        .and_then(Value::as_array)
    else {
        return out;
    };
    for it in items {
        let d = it.get("dataInfo").unwrap_or(it);
        let rtype = d
            .get("recommType")
            .or_else(|| it.get("recommType"))
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let uid = id_text(d.get("userId").or_else(|| d.get("uid")));
        if uid.is_empty() {
            continue;
        }
        let name = d
            .get("displayName")
            .or_else(|| d.get("zaloName"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or(&uid)
            .to_string();
        let avatar = clean_media_url(d.get("avatar").and_then(Value::as_str).unwrap_or(""));
        let msg = d
            .get("recommInfo")
            .and_then(|r| r.get("message"))
            .or_else(|| d.get("message"))
            .or_else(|| d.get("desc"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let ts = d
            .get("recommTime")
            .or_else(|| d.get("time"))
            .and_then(Value::as_i64)
            .unwrap_or(0);
        // `dataInfo.recommType == 2` là lời mời kết bạn đã nhận; `recommType == 1` là gợi ý
        // kết bạn (cũng có `isSeenFriendReq: false` nên KHÔNG dùng `isSeenFriendReq` để phân loại).
        let incoming = rtype == 2;
        out.push(json!({
            "uid": uid,
            "name": name,
            "avatar": avatar,
            "msg": msg,
            "ts": ts,
            "incoming": incoming,
        }));
    }
    out
}

pub(super) fn normalize_sent_requests(raw: &Value) -> Vec<Value> {
    let mut out = Vec::new();
    let Some(data) = raw.get("data") else {
        return out;
    };
    if let Some(map) = data.as_object() {
        for (k, v) in map {
            let Some(obj) = v.as_object() else { continue };
            let uid = id_text(obj.get("userId").or_else(|| obj.get("uid")));
            let uid = if uid.is_empty() { k.clone() } else { uid };
            if uid.is_empty() {
                continue;
            }
            let name = obj
                .get("displayName")
                .or_else(|| obj.get("zaloName"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or(&uid)
                .to_string();
            let avatar = obj.get("avatar").and_then(Value::as_str).unwrap_or("");
            let msg = obj
                .get("fReqInfo")
                .and_then(|r| r.get("message"))
                .or_else(|| obj.get("message"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let ts = obj
                .get("fReqInfo")
                .and_then(|r| r.get("time"))
                .or_else(|| obj.get("time"))
                .and_then(Value::as_i64)
                .unwrap_or(0);
            out.push(json!({
                "uid": uid,
                "name": name,
                "avatar": avatar,
                "msg": msg,
                "ts": ts,
            }));
        }
    } else if let Some(arr) = data.as_array() {
        for v in arr {
            let uid = id_text(v.get("userId").or_else(|| v.get("uid")));
            if uid.is_empty() {
                continue;
            }
            let name = v
                .get("displayName")
                .or_else(|| v.get("zaloName"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or(&uid)
                .to_string();
            let avatar = v.get("avatar").and_then(Value::as_str).unwrap_or("");
            let msg = v.get("message").and_then(Value::as_str).unwrap_or("");
            let ts = v.get("time").and_then(Value::as_i64).unwrap_or(0);
            out.push(json!({
                "uid": uid,
                "name": name,
                "avatar": avatar,
                "msg": msg,
                "ts": ts,
            }));
        }
    }
    out
}

/// `settings.group.topic_colors[0]` mặc định của web (xám xanh).
pub(super) const FRIENDBOARD_TOPIC_COLOR: i64 = -14540254;

/// Rút mảng `mentions` (`[{uid, pos, len, type}]`) từ bản tin Zalo (cấp ngoài `mentions` /
/// `mentionInfo`, bên trong `propertyExt` hoặc `params`).
pub(crate) fn extract_mentions_from_msg(m: &Value) -> Option<Value> {
    fn pick_arr(v: &Value) -> Option<Value> {
        match v {
            Value::Array(arr) if !arr.is_empty() => Some(Value::Array(arr.clone())),
            Value::String(s) => {
                let t = s.trim();
                if t.is_empty() {
                    return None;
                }
                let parsed = serde_json::from_str::<Value>(t).ok()?;
                match parsed {
                    Value::Array(arr) if !arr.is_empty() => Some(Value::Array(arr)),
                    Value::Object(map) => {
                        for k in ["mentions", "mentionInfo", "ext"] {
                            if let Some(sub) = map.get(k) {
                                if let Some(found) = pick_arr(sub) {
                                    return Some(found);
                                }
                            }
                        }
                        None
                    }
                    _ => None,
                }
            }
            Value::Object(map) => {
                for k in ["mentions", "mentionInfo", "ext"] {
                    if let Some(sub) = map.get(k) {
                        if let Some(found) = pick_arr(sub) {
                            return Some(found);
                        }
                    }
                }
                None
            }
            _ => None,
        }
    }

    for key in ["mentions", "mentionInfo", "propertyExt", "params"] {
        if let Some(v) = m.get(key) {
            if let Some(found) = pick_arr(v) {
                return Some(found);
            }
        }
    }
    None
}

/// Gộp `quote`, `propertyExt`, và `mentions` cấp ngoài của Zalo server vào chuỗi `content` JSON
/// để SQLite và UI (`bubbles::quote_of`, `rtf::parse_rtf`, mention highlight) luôn thấy đủ
/// kể cả khi `content` gốc là chuỗi plain text hoặc mảng OA (`chat.list.action`).
pub(crate) fn embed_meta_in_content(
    content: Option<&Value>,
    quote: Option<&Value>,
    property_ext: Option<&Value>,
    mentions: Option<&Value>,
) -> String {
    let valid_quote = quote.filter(|q| match q {
        Value::Object(m) => !m.is_empty(),
        Value::String(s) => s.trim().starts_with('{'),
        _ => false,
    });
    let valid_prop = property_ext.filter(|p| !p.is_null());
    let valid_mentions: Option<Value> = mentions.and_then(|m| match m {
        Value::Array(a) if !a.is_empty() => Some(Value::Array(a.clone())),
        Value::String(s) => serde_json::from_str::<Value>(s.trim()).ok().and_then(|v| {
            if v.as_array().is_some_and(|a| !a.is_empty()) {
                Some(v)
            } else {
                None
            }
        }),
        _ => None,
    });

    if valid_quote.is_none() && valid_prop.is_none() && valid_mentions.is_none() {
        return match content {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Null) | None => String::new(),
            Some(other) => other.to_string(),
        };
    }

    let array_to_map = |items: Vec<Value>| -> serde_json::Map<String, Value> {
        let mut m = items
            .first()
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        if !items.is_empty() {
            m.insert("attaches".to_string(), Value::Array(items));
        }
        m
    };

    let mut map = match content {
        Some(Value::Object(o)) => o.clone(),
        Some(Value::Array(items)) => array_to_map(items.clone()),
        Some(Value::String(s)) => match serde_json::from_str::<Value>(s.trim()) {
            Ok(Value::Object(o)) => o,
            Ok(Value::Array(items)) => array_to_map(items),
            _ => {
                let mut m = serde_json::Map::new();
                if !s.is_empty() {
                    m.insert("text".into(), Value::String(s.clone()));
                }
                m
            }
        },
        _ => serde_json::Map::new(),
    };
    if let Some(q) = valid_quote {
        let qv = match q {
            Value::String(s) => serde_json::from_str::<Value>(s.trim()).unwrap_or_else(|_| q.clone()),
            _ => q.clone(),
        };
        map.entry("quote".to_string()).or_insert(qv);
    }
    if let Some(p) = valid_prop {
        map.entry("propertyExt".to_string()).or_insert_with(|| p.clone());
    }
    if let Some(ms) = valid_mentions {
        map.entry("mentions".to_string()).or_insert(ms);
    }
    Value::Object(map).to_string()
}

/// Bảo toàn các trường cấu trúc OA (`attaches`, `params`, `extraData`, `zinstantData`, `zinstantMsg`,
/// `extInfo`, `remains`, `extra`) khi server gửi ở cấp ngoài của object tin nhắn `m` thay vì bên trong `content`.
pub(crate) fn embed_oa_extras_in_content(base: String, m: &Value) -> String {
    const OA_KEYS: [&str; 8] = [
        "attaches",
        "params",
        "extraData",
        "zinstantData",
        "zinstantMsg",
        "extInfo",
        "remains",
        "extra",
    ];
    let has_extra = OA_KEYS.iter().any(|k| {
        m.get(*k).is_some_and(|v| match v {
            Value::Null => false,
            Value::String(s) => !s.trim().is_empty(),
            Value::Array(a) => !a.is_empty(),
            Value::Object(o) => !o.is_empty(),
            _ => true,
        })
    });
    if !has_extra {
        return base;
    }
    let mut map = match serde_json::from_str::<Value>(base.trim()) {
        Ok(Value::Object(o)) => o,
        Ok(Value::Array(items)) => {
            let mut m0 = items
                .first()
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            if !items.is_empty() {
                m0.insert("attaches".to_string(), Value::Array(items));
            }
            m0
        }
        _ => {
            let mut m0 = serde_json::Map::new();
            if !base.trim().is_empty() {
                m0.insert("text".to_string(), Value::String(base.clone()));
            }
            m0
        }
    };
    for k in OA_KEYS {
        if let Some(v) = m.get(k) {
            let usable = match v {
                Value::Null => false,
                Value::String(s) => !s.trim().is_empty(),
                Value::Array(a) => !a.is_empty(),
                Value::Object(o) => !o.is_empty(),
                _ => true,
            };
            if usable {
                map.entry(k.to_string()).or_insert_with(|| v.clone());
            }
        }
    }
    // Nếu có `attaches[0]` dạng object mà top-level chưa có title/description/thumb/href -> nâng lên.
    if let Some(first) = map
        .get("attaches")
        .and_then(Value::as_array)
        .and_then(|a| a.first())
        .and_then(Value::as_object)
        .cloned()
    {
        for k in ["title", "description", "thumb", "href", "action", "params"] {
            if let Some(v) = first.get(k) {
                if !v.is_null() && v.as_str().map(|s| !s.trim().is_empty()).unwrap_or(true) {
                    map.entry(k.to_string()).or_insert_with(|| v.clone());
                }
            }
        }
    }
    Value::Object(map).to_string()
}

/// Rút văn bản hiển thị an toàn từ trường `content` bất kể là String, Object hay Array (OA broadcast).
pub(crate) fn content_value_text(content: Option<&Value>, msg_type: &str) -> String {
    match content {
        Some(Value::Object(o)) => object_content_text(o, msg_type),
        Some(Value::Array(items)) => items
            .first()
            .and_then(Value::as_object)
            .map(|o| object_content_text(o, msg_type))
            .unwrap_or_else(|| media_label(msg_type).to_string()),
        Some(Value::String(t)) => {
            let trimmed = t.trim();
            if trimmed.starts_with('[') || trimmed.starts_with('{') {
                if let Ok(parsed) = serde_json::from_str::<Value>(trimmed) {
                    match parsed {
                        Value::Object(o) => return object_content_text(&o, msg_type),
                        Value::Array(items) => {
                            if let Some(o) = items.first().and_then(Value::as_object) {
                                return object_content_text(o, msg_type);
                            }
                        }
                        _ => {}
                    }
                }
            }
            t.clone()
        }
        _ => String::new(),
    }
}

/// Chuẩn hoá danh sách thread ID đang bị tắt thông báo (active mute) từ phản hồi
/// `/api/social/profile/getmute` (hỗ trợ cả `chatEntries`, `groupChatEntries` và lớp bọc `data`).
pub(crate) fn parse_muted_ids(v: &Value, now_sec: i64) -> Vec<String> {
    let root = v
        .get("data")
        .filter(|d| d.is_object())
        .unwrap_or(v);
    let parse_i64 = |val: Option<&Value>| -> Option<i64> {
        match val? {
            Value::Number(n) => n.as_i64(),
            Value::String(s) => s.trim().parse::<i64>().ok(),
            _ => None,
        }
    };
    let to_sec = |t: i64| -> i64 {
        if t > 10_000_000_000 { t / 1000 } else { t }
    };
    let normalize_mute_id = |raw: &str| -> String {
        let s = raw
            .trim()
            .strip_prefix("group/")
            .or_else(|| raw.trim().strip_prefix("oneone/"))
            .or_else(|| raw.trim().strip_prefix("oa/"))
            .or_else(|| raw.trim().strip_prefix("page/"))
            .unwrap_or(raw.trim());
        if let Some(rest) = s.strip_prefix('g').or_else(|| s.strip_prefix('u')) {
            if !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()) {
                return rest.to_string();
            }
        }
        s.to_string()
    };

    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for key in ["chatEntries", "groupChatEntries", "muteEntries"] {
        let Some(arr) = root.get(key).and_then(Value::as_array) else {
            continue;
        };
        for entry in arr {
            let raw_id = match entry {
                Value::String(s) => s.clone(),
                Value::Number(n) => n.to_string(),
                Value::Object(_) => id_text(
                    entry
                        .get("id")
                        .or_else(|| entry.get("uid"))
                        .or_else(|| entry.get("grid"))
                        .or_else(|| entry.get("toid"))
                        .or_else(|| entry.get("threadId"))
                        .or_else(|| entry.get("groupId")),
                ),
                _ => String::new(),
            };
            let id = normalize_mute_id(&raw_id);
            if id.is_empty() || id == "0" {
                continue;
            }
            let active = if let Some(obj) = entry.as_object() {
                let ref_now = parse_i64(obj.get("currentTime"))
                    .map(to_sec)
                    .filter(|&t| t > 0)
                    .unwrap_or(now_sec);
                let end_time = parse_i64(
                    obj.get("endTime")
                        .or_else(|| obj.get("muteEndTime"))
                        .or_else(|| obj.get("expireTime")),
                )
                .map(to_sec)
                .unwrap_or(0);
                if end_time > 0 {
                    end_time > ref_now
                } else if let Some(dur) = parse_i64(obj.get("duration")) {
                    let start = parse_i64(obj.get("startTime").or_else(|| obj.get("start_time")))
                        .map(to_sec)
                        .unwrap_or(0);
                    if dur < 0 || dur == 0 {
                        true
                    } else if start > 0 {
                        start.saturating_add(dur) > ref_now
                    } else if dur > 1_000_000_000 {
                        // Một số phiên bản trả timestamp hết hạn trực tiếp vào `duration`.
                        to_sec(dur) > ref_now
                    } else {
                        dur > 0
                    }
                } else {
                    true
                }
            } else {
                true
            };
            if active && seen.insert(id.clone()) {
                out.push(id);
            }
        }
    }
    out
}

/// Nhận diện chuỗi JSON thô (`{"phone":...,"qrCodeUrl":...}` hoặc mảng object)
/// để các đường rút `description`/`title` không bao giờ ghi payload JSON vào cột `text` hiển thị.
pub(crate) fn looks_like_raw_json(s: &str) -> bool {
    let t = s.trim();
    if t.len() < 2 {
        return false;
    }
    let is_obj = t.starts_with('{') && t.ends_with('}');
    let is_arr = t.starts_with('[') && t.ends_with(']') && t.contains("\":");
    if !is_obj && !is_arr {
        return false;
    }
    serde_json::from_str::<Value>(t)
        .map(|v| v.is_object() || v.is_array())
        .unwrap_or(false)
}

/// So sánh nội dung tin nhắn với tiêu đề / mô tả của thẻ link sau khi chuẩn hoá khoảng trắng
/// (vì máy chủ Zalo thường gộp `\n\n` thành `" "` hoặc cắt ngắn kèm `...`), tránh hiển thị lặp
/// mô tả/tiêu đề OpenGraph phía trên ảnh preview khi người dùng xoá link và gửi trống.
pub(crate) fn same_link_card_copy(msg_txt: &str, card_txt: &str) -> bool {
    let norm = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let a = norm(msg_txt);
    let b = norm(card_txt);
    if a.is_empty() || b.is_empty() {
        return false;
    }
    if a == b {
        return true;
    }
    let a_stem = a.trim_end_matches("...").trim_end_matches('…').trim();
    let b_stem = b.trim_end_matches("...").trim_end_matches('…').trim();
    let min_chars = a_stem.chars().count().min(b_stem.chars().count());
    min_chars >= 20 && (a_stem.starts_with(b_stem) || b_stem.starts_with(a_stem))
}

/// Rút text hiển thị từ `content` dạng object mà không để `"description": ""` che mất `"title"`
/// hoặc ghi nhầm chuỗi JSON thô (`{"phone":...,"qrCodeUrl":...}`) vào cột `text`.
pub(crate) fn object_content_text(o: &serde_json::Map<String, Value>, msg_type: &str) -> String {
    let action = o
        .get("action")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    let is_rtf = action.eq_ignore_ascii_case("rtf");
    let is_contact = action.eq_ignore_ascii_case("recommened.user")
        || action.eq_ignore_ascii_case("recommend.user")
        || matches!(msg_type, "chat.contact" | "chat.vcard");
    let non_empty = |k: &str| {
        o.get(k)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty() && !looks_like_raw_json(s))
            .map(str::to_string)
    };
    if is_contact {
        let cap_from_desc = o
            .get("description")
            .and_then(Value::as_str)
            .filter(|s| looks_like_raw_json(s))
            .and_then(|s| serde_json::from_str::<Value>(s.trim()).ok())
            .and_then(|v| {
                v.get("caption")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|c| !c.is_empty() && !looks_like_raw_json(c))
                    .map(str::to_string)
            });
        return cap_from_desc
            .or_else(|| non_empty("title").map(|nm| format!("[Danh thiếp] {nm}")))
            .unwrap_or_else(|| "[Danh thiếp]".to_string());
    }
    if action.eq_ignore_ascii_case("zinstant.bankcard") {
        return "[Tài khoản ngân hàng]".to_string();
    }
    let action_low = action.to_ascii_lowercase();
    let raw_title = o.get("title").and_then(Value::as_str).map(str::trim).unwrap_or("");
    let is_call = action_low.contains("call")
        || raw_title.eq_ignore_ascii_case("sendBubbleMessage")
        || raw_title.eq_ignore_ascii_case("sendGroupCallMessage");
    if is_call {
        return non_empty("description")
            .filter(|d| {
                !d.eq_ignore_ascii_case("sendBubbleMessage")
                    && !d.eq_ignore_ascii_case("sendGroupCallMessage")
            })
            .unwrap_or_else(|| "[Cuộc gọi]".to_string());
    }
    let is_link_card = action_low == "recommened.link"
        || action_low == "recommend.link"
        || msg_type == "chat.link"
        || (msg_type == "chat.recommended"
            && o.get("href")
                .and_then(Value::as_str)
                .is_some_and(|s| !s.trim().is_empty()));
    if is_link_card {
        // Với thẻ link (`recommened.link`), `description` là mô tả OpenGraph của trang web,
        // KHÔNG phải lời nhắn người dùng. Chỉ giữ `title` nếu khác với `mediaTitle` và `description`.
        let desc_raw = o.get("description").and_then(Value::as_str).unwrap_or("");
        let media_title = o
            .get("params")
            .and_then(|p| match p {
                Value::Object(po) => po
                    .get("mediaTitle")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                Value::String(ps) => serde_json::from_str::<Value>(ps.trim())
                    .ok()
                    .and_then(|v| {
                        v.get("mediaTitle")
                            .and_then(Value::as_str)
                            .map(str::to_string)
                    }),
                _ => None,
            })
            .unwrap_or_default();
        if let Some(t) = non_empty("title") {
            if !same_link_card_copy(&t, &media_title) && !same_link_card_copy(&t, desc_raw) {
                return t;
            }
        }
        return "[Liên kết]".to_string();
    }
    let found = if is_rtf {
        non_empty("title").or_else(|| non_empty("description"))
    } else {
        non_empty("description").or_else(|| non_empty("title"))
    };
    found.unwrap_or_else(|| media_label(msg_type).to_string())
}

/// Chuẩn hoá số điện thoại đính kèm danh thiếp (tối đa 32 ký tự, chỉ cho phép số và ký tự định dạng SĐT).
pub(super) fn sanitize_contact_card_phone(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 32 {
        return None;
    }
    if trimmed.chars().any(|c| {
        c.is_control()
            || !(c.is_ascii_digit() || matches!(c, '+' | '-' | ' ' | '(' | ')' | '.'))
    }) {
        return None;
    }
    if !trimmed.chars().any(|c| c.is_ascii_digit()) {
        return None;
    }
    Some(trimmed.to_string())
}

/// Dựng chuỗi JSON `msgInfo` gửi danh thiếp (`msgType = 6`), tuỳ chọn đính kèm `phone`.
pub(super) fn build_contact_card_msg_info(contact_uid: &str, qr_url: &str, phone: Option<&str>) -> String {
    let mut obj = serde_json::Map::new();
    obj.insert("contactUid".into(), json!(contact_uid));
    obj.insert("qrCodeUrl".into(), json!(qr_url));
    if let Some(p) = phone.and_then(sanitize_contact_card_phone) {
        obj.insert("phone".into(), json!(p));
    }
    Value::Object(obj).to_string()
}

/// Kiểm tra `error_code` từ phản hồi API (khác 0 → trả lỗi rõ ràng kèm thông điệp).
/// Rút `qrCodeUrl` của `uid` từ phản hồi `mget-qr` (máy chủ có thể bọc trong `data`, kể cả dạng chuỗi JSON).
pub(super) fn extract_card_qr_url(resp: &Value, uid: &str) -> Option<String> {
    fn pick(v: &Value, uid: &str) -> Option<String> {
        v.get(uid)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|u| !u.is_empty())
            .map(str::to_string)
    }
    if let Some(u) = pick(resp, uid) {
        return Some(u);
    }
    let data = resp.get("data")?;
    if let Some(u) = pick(data, uid) {
        return Some(u);
    }
    let parsed: Value = serde_json::from_str(data.as_str()?).ok()?;
    pick(&parsed, uid).or_else(|| parsed.get("data").and_then(|d| pick(d, uid)))
}

pub(super) fn quote_rejected(result: &zalo_core::Result<Value>) -> bool {
    match result {
        // pc_decode_envelope dùng -1 khi thiếu error_code. Không gửi lại nếu chưa rõ kết quả.
        Err(zalo_core::ZaloApiError::Coded { code, .. }) => !matches!(code, -1 | 0),
        Ok(inner) => check_zalo_ec(inner, "Gửi tin nhắn").is_err(),
        Err(_) => false,
    }
}

pub(super) fn check_zalo_ec(resp: &Value, op: &str) -> Result<(), String> {
    let ec = resp
        .get("error_code")
        .or_else(|| resp.pointer("/data/error_code"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    if ec != 0 {
        let msg = resp
            .get("error_message")
            .or_else(|| resp.pointer("/data/error_message"))
            .and_then(Value::as_str)
            .unwrap_or("");
        if msg.is_empty() {
            return Err(format!("{op} thất bại (mã lỗi {ec})"));
        }
        return Err(format!("{op} thất bại ({ec}): {msg}"));
    }
    Ok(())
}

/// Xây dựng bộ tham số `(mforward_type, single_forward_type, msgInfo)` theo loại nội dung chuyển tiếp.
pub(super) fn build_forward_payload(msg_type: &str, message: &Value) -> (&'static str, i64, Value) {
    let kind = msg_type.trim().to_ascii_lowercase();
    let clean_url = |u: &str| -> String {
        let s = u.trim().trim_start_matches("jxl://");
        if let Some(rest) = s.strip_prefix("http://") {
            format!("https://{rest}")
        } else {
            s.to_string()
        }
    };
    let sfield = |keys: &[&str]| -> String {
        for k in keys {
            if let Some(v) = message.get(*k).and_then(Value::as_str) {
                if !v.trim().is_empty() {
                    return v.trim().to_string();
                }
            }
        }
        String::new()
    };
    let params: Value = match message.get("params") {
        Some(Value::String(s)) => serde_json::from_str(s).unwrap_or(Value::Null),
        Some(v @ Value::Object(_)) => v.clone(),
        _ => Value::Null,
    };
    let pnum = |k: &str| -> i64 {
        params
            .get(k)
            .or_else(|| message.get(k))
            .and_then(|x| x.as_i64().or_else(|| x.as_str()?.parse().ok()))
            .unwrap_or(0)
    };
    let pstr = |k: &str| -> String {
        params
            .get(k)
            .or_else(|| message.get(k))
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string()
    };

    let action_low = sfield(&["action"]).to_ascii_lowercase();
    let is_contact_card = matches!(kind.as_str(), "chat.contact" | "chat.vcard" | "6")
        || action_low == "recommened.user"
        || action_low == "recommend.user";
    if is_contact_card {
        let id_of = |v: &Value, keys: &[&str]| -> String {
            for k in keys {
                match v.get(*k) {
                    Some(Value::String(s)) if !s.trim().is_empty() && s.trim() != "0" => {
                        return s.trim().to_string();
                    }
                    Some(Value::Number(n)) if n.as_i64().unwrap_or(0) != 0 => {
                        return n.to_string();
                    }
                    _ => {}
                }
            }
            String::new()
        };
        let desc_v: Value = match message.get("description") {
            Some(Value::String(s)) => serde_json::from_str(s.trim()).unwrap_or(Value::Null),
            Some(v @ Value::Object(_)) => v.clone(),
            _ => Value::Null,
        };
        let mut contact_uid = id_of(message, &["contactUid", "uid", "gUid"]);
        if contact_uid.is_empty() {
            contact_uid = id_of(&desc_v, &["contactUid", "uid", "gUid"]);
        }
        if contact_uid.is_empty() {
            contact_uid = id_of(&params, &["contactUid", "uid", "gUid"]);
        }
        if contact_uid.is_empty() {
            // Zalo lưu trực tiếp UID dạng chuỗi hoặc số trong `params` của thẻ danh thiếp.
            match message.get("params") {
                Some(Value::String(s)) => {
                    let t = s.trim();
                    if !t.is_empty() && t != "0" && !t.starts_with('{') {
                        contact_uid = t.to_string();
                    }
                }
                Some(Value::Number(n)) if n.as_i64().unwrap_or(0) != 0 => {
                    contact_uid = n.to_string();
                }
                _ => {}
            }
        }
        let qr_url = [
            message.get("qrCodeUrl").and_then(Value::as_str),
            desc_v.get("qrCodeUrl").and_then(Value::as_str),
            params.get("qrCodeUrl").and_then(Value::as_str),
            message.get("href").and_then(Value::as_str),
            message.get("url").and_then(Value::as_str),
        ]
        .into_iter()
        .flatten()
        .map(str::trim)
        .find(|s| !s.is_empty())
        .map(clean_url)
        .unwrap_or_default();
        let phone_opt = [
            desc_v.get("phone").and_then(Value::as_str),
            params.get("phone").and_then(Value::as_str),
            message.get("phone").and_then(Value::as_str),
        ]
        .into_iter()
        .flatten()
        .find_map(sanitize_contact_card_phone);
        if !contact_uid.is_empty() || !qr_url.is_empty() {
            let mut info = json!({
                "contactUid": contact_uid,
                "qrCodeUrl": qr_url,
            });
            if let Some(p) = phone_opt {
                info["phone"] = json!(p);
            }
            return ("1", 6, info);
        }
    }

    match kind.as_str() {
        "chat.photo" | "chat.doodle" | "2" => {
            let ori = clean_url(&sfield(&["href", "oriUrl", "hdUrl", "rawUrl", "url", "thumb"]));
            let thumb = clean_url(&sfield(&["thumb", "thumbUrl", "href", "url"]));
            let hd = clean_url(&sfield(&["hdUrl", "href", "oriUrl", "url"]));
            let info = json!({
                "title": sfield(&["title", "description"]),
                "oriUrl": ori,
                "thumbUrl": thumb,
                "hdUrl": if hd.is_empty() { ori } else { hd },
                "width": pnum("width").max(1),
                "height": pnum("height").max(1),
                "fileSize": pnum("fileSize"),
                "hdSize": pnum("hdSize"),
                "thumbSize": pnum("thumbSize"),
            });
            ("1", 2, info)
        }
        "share.file" | "1" if !sfield(&["href", "url"]).is_empty() && kind == "share.file" => {
            let title = sfield(&["title", "fileName"]);
            let ext = title.rsplit('.').next().unwrap_or("").to_string();
            let f_type = pnum("fType").max(1);
            let mut info = json!({
                "url": clean_url(&sfield(&["href", "url"])),
                "fileName": title,
                "extension": if pstr("fileExt").is_empty() { ext } else { pstr("fileExt") },
                "checksum": pstr("checksum"),
                "size": pnum("fileSize").max(pnum("size")).max(pnum("totalSize")),
                "fType": f_type,
            });
            let fdata = match params.get("fdata").or_else(|| message.get("fdata")) {
                Some(Value::String(s)) => s.trim().to_string(),
                Some(v @ Value::Object(_)) => v.to_string(),
                _ => String::new(),
            };
            if !fdata.is_empty() {
                info["fdata"] = json!(fdata);
            }
            let file_count = pnum("fileCount");
            if file_count > 0 {
                info["fileCount"] = json!(file_count);
            }
            ("1", 1, info)
        }
        "chat.video.msg" | "5" => {
            let info = json!({
                "videoUrl": clean_url(&sfield(&["href", "videoUrl", "url"])),
                "thumbUrl": clean_url(&sfield(&["thumb", "thumbUrl"])),
                "duration": pnum("duration"),
                "width": pnum("video_width").max(pnum("width")),
                "height": pnum("video_height").max(pnum("height")),
                "fileSize": pnum("fileSize"),
                "title": sfield(&["title", "description"]),
            });
            ("1", 5, info)
        }
        "chat.gif" | "4" => {
            let info = json!({
                "gifUrl": clean_url(&sfield(&["href", "gifUrl", "url"])),
                "thumbUrl": clean_url(&sfield(&["thumb", "thumbUrl", "href"])),
                "width": pnum("width"),
                "height": pnum("height"),
                "fileSize": pnum("fileSize"),
            });
            ("1", 4, info)
        }
        "chat.voice" | "chat.voice.msg" | "3" => {
            let info = json!({
                "voiceUrl": clean_url(&sfield(&["href", "voiceUrl", "url"])),
                "duration": pnum("duration").max(pnum("length")),
            });
            ("1", 3, info)
        }
        "chat.sticker" | "9" => {
            let info = json!({
                "emoId": pnum("id").max(pnum("emoId")),
                "catId": pnum("catId").max(pnum("cateId")),
                "type": pnum("type").max(7),
                "extInfo": "",
            });
            ("2", 9, info)
        }
        "chat.link" | "chat.recommended" | "10" if !sfield(&["href", "link", "url"]).is_empty() => {
            let link = sfield(&["href", "link", "url"]);
            let title = sfield(&["title"]);
            let info = json!({
                "link": link,
                "linkTitle": if title.is_empty() { link.clone() } else { title.clone() },
                "linkDesc": sfield(&["description", "linkDesc"]),
                "linkThumb": clean_url(&sfield(&["thumb", "linkThumb"])),
                "linkType": 0,
                "extData": message.get("params").cloned().unwrap_or(Value::String(String::new())),
                "message": if title.is_empty() { link } else { title },
            });
            ("3", 10, info)
        }
        _ => {
            let plain = match message {
                Value::String(s) => s.clone(),
                Value::Object(_) => sfield(&["text", "message", "title", "description"]),
                other => other.to_string(),
            };
            ("1", 8, json!({ "message": plain }))
        }
    }
}

/// Bảng ánh xạ mã số `CLI_MSG_TYPE_*` dùng cho `qmsgType` và `topic.params`.
pub(super) fn msg_type_num(msg_type: &str) -> i64 {
    let t = msg_type.trim().to_ascii_lowercase();
    if let Ok(n) = t.parse::<i64>() {
        return n;
    }
    match t.as_str() {
        "" | "text" | "webchat" => 1,
        "chat.voice" => 31,
        "chat.photo" => 32,
        "chat.sticker" => 36,
        "chat.doodle" => 37,
        "chat.recommended" => 38,
        "chat.link" => 40,
        "chat.location.new" | "chat.location" => 43,
        "chat.video.msg" => 44,
        "chat.undo" => 45,
        "share.file" => 46,
        "chat.gif" => 49,
        "chat.webcontent" => 52,
        "chat.webcontent.v2" => 61,
        _ => 1,
    }
}

/// Map emoji UI sang (rIcon, rType) kiểu Zalo (source luôn 6).
/// Bảng ánh xạ đầy đủ các biểu tượng cảm xúc hỗ trợ trên tin nhắn.
pub(super) fn reaction_code(emoji: &str) -> (&str, i64) {
    match emoji {
        // rỗng = gỡ tất cả cảm xúc của mình trên tin (chuẩn giao thức: rIcon "", rType -1;
        // rType 0 là HAHA `:>` nên KHÔNG dùng 0 khi gỡ cảm xúc!).
        "" => ("", -1),
        "❤" | "️❤" | "❤️" | "/-heart" => ("/-heart", 5),
        "👍" | "/-strong" => ("/-strong", 3),
        "👎" | "/-weak" => ("/-weak", 4),
        "😂" | ":')" => (":')", 7),
        "😮" | ":o" => (":o", 32),
        "😢" | ":-(" | ":-(( " | ":-(((" => (":-(( ", 2),
        // Picker gửi mã không có dấu cách cuối; server canonical là `:-(( `.
        other if other == concat!(":-", "(", "(") => (":-(( ", 2),
        "😡" | ":-h" => (":-h", 20),
        "😆" | ":>" => (":>", 0),
        "😘" | ":-*" => (":-*", 8),
        ";xx" => (";xx", 29),
        "/-rose" => ("/-rose", 120),
        "/-beer" => ("/-beer", 99),
        "/-ok" => ("/-ok", 68),
        "/-thanks" => ("/-thanks", 70),
        "/-clap" | ":handclap" => (":handclap", 46),
        "/-v" => ("/-v", 69),
        "/-cake" | "/-bd" => ("/-bd", 126),
        "/-coffee" => ("/-coffee", 98),
        "/-punch" => ("/-punch", 71),
        "/-share" => ("/-share", 72),
        "/-dig" | ":-dig" => (":-dig", 42),
        "/-fade" => ("/-fade", 121),
        "/-li" => ("/-li", 67),
        "/-bome" => ("/-bome", 127),
        "/-shit" => ("/-shit", 66),
        "/-break" => ("/-break", 65),
        "/-no" => ("/-no", 131),
        "/-bad" => ("/-bad", 132),
        "/-loveu" => ("/-loveu", 133),
        "_()_" => ("_()_", 73),
        ":d" | ";-d" => (";-d", 23),
        ";)" | ";-)" => (";-)", 45),
        ":p" | ";-/" => (";-/", 51),
        "b-)" => ("b-)", 26),
        ":$" | ";-s" => (";-s", 54),
        "x-)" => ("x-)", 21),
        "8-)" => ("8-)", 22),
        ":))" => (":))", 62),
        "$-)" => ("$-)", 63),
        // Mã Zalo thô khác: giữ nguyên, rType 0.
        other if other.starts_with("/-") || other.starts_with(':') || other.starts_with(';') || other.starts_with('_') => (other, 0),
        _ => ("/-heart", 5),
    }
}

/// Nhận diện bạn/OA từ metadata danh bạ. `type != 0` là tín hiệu chính (hành
/// vi cũ); thêm các cờ official phổ biến trong case server gắn trường rõ ràng;
/// fallback theo tên chỉ khớp mẫu đặc trưng — không suy đoán từ mọi tên có
/// chữ "OA" để tránh dương tính trên tài khoản cá nhân.
pub(crate) fn friend_is_oa(f: &Value, name: &str, ftype: i64) -> bool {
    if ftype != 0 {
        return true;
    }
    let truthy = |k: &str| match f.get(k) {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_i64().unwrap_or(0) != 0,
        Some(Value::String(s)) => !s.is_empty() && s != "0",
        _ => false,
    };
    let has_oa_info = f
        .get("oaInfo")
        .map(|v| v.is_object() && !v.as_object().map(|o| o.is_empty()).unwrap_or(true))
        .unwrap_or(false);
    truthy("isOfficial")
        || truthy("isOA")
        || truthy("oa")
        || truthy("officialAccount")
        || has_oa_info
        || oa_name_hint(name)
}

/// Tên chỉ là OA khi mở đầu bằng mẫu rất đặc trưng ("OA ...", "oa-...") hoặc
/// chuỗi chính thức của Zalo.
pub(super) fn oa_name_hint(name: &str) -> bool {
    let lower = name.trim().to_lowercase();
    lower.starts_with("oa ")
        || lower.starts_with("oa-")
        || lower.contains("official account")
        || lower.contains("tài khoản chính thức")
}

/// Tín hiệu OA trong payload tin: `chat.webcontent[.v2]`/ZInstant chứa trường
/// cấu trúc của OA (`oaId`, `bizId`, domain oa.zalo.me). Webchat thường không
/// được soi — liên kết ngẫu nhiên không thành OA.
pub(crate) fn content_hints_oa(msg_type: &str, content: &str) -> bool {
    // Thẻ số tài khoản ngân hàng cá nhân (`zinstant.bankcard`) gửi giữa người với người
    // dùng chung khung ZInstant nên tuyệt đối không coi là OA.
    if content.contains("zinstant.bankcard") || content.contains("\"bankcard\"") {
        return false;
    }
    let is_card = msg_type == "chat.webcontent"
        || msg_type == "chat.webcontent.v2"
        || msg_type == "chat.list.action"
        || content.contains("zinstantData")
        || content.contains("zinstantMsg")
        || content.contains("l.a.header.only");
    if !is_card {
        return false;
    }
    content.contains("oaId")
        || content.contains("\"bizId\"")
        || content.contains("oa.zalo.me")
        || content.contains("official-account")
        || content.contains("broadcastId")
        || content.contains("zinst-stc.zadn.vn")
        || content.contains("zinstantdata_id")
        || content.contains("l.a.header.only")
}

/// Định dạng dòng xem trước tin nhắn cuối ở danh sách hội thoại:
/// - Tin của chính mình → `Bạn: <nội dung>`
/// - Tin nhóm của người khác (có tên thật, không phải globalId/uid thô) → `<Tên>: <nội dung>`
pub(crate) fn format_sidebar_preview(
    is_group: bool,
    direction: &str,
    sender: &str,
    text: &str,
) -> String {
    let body = text.trim();
    if body.is_empty() {
        return String::new();
    }
    if direction == "me" {
        if body.starts_with("Bạn:") || body.starts_with("You:") {
            body.to_string()
        } else {
            format!("Bạn: {body}")
        }
    } else if is_group {
        let s = sender.trim();
        let valid_name = !s.is_empty()
            && !looks_like_global_id(s)
            && !s.bytes().all(|b| b.is_ascii_digit());
        if valid_name && !body.starts_with(&format!("{s}:")) {
            format!("{s}: {body}")
        } else {
            body.to_string()
        }
    } else {
        body.to_string()
    }
}

/// Nhóm? Bản thuần function của `AppCore::is_group` (registry + heuristic).
pub(super) fn thread_is_group(thread_id: &str, group_ids: &std::collections::HashSet<String>) -> bool {
    is_group_thread(thread_id) || group_ids.contains(thread_id)
}

/// Gộp mọi nguồn thread thành danh sách duy nhất, deterministic:
/// - `out` (bạn bè/nhóm từ API) nhận overlay registry: `hidden`/muted/pinned/
///   oa/cloud, avatar + tên đã nhớ, preview khi server thiếu.
/// - Thêm id chỉ có trong `last_by_thread` (người lạ, Cloud của tôi) hoặc chỉ
///   có trong registry sync — thread đồng bộ từ điện thoại mà
///   `get-last-msgs` không trả vẫn hiện.
/// - Mọi dòng đều có khoá `hidden` (backend không lọc ẩn; UI quyết định).
/// - Preview lấy từ bản tin mới nhất còn hiệu lực: so ts giữa server/registry/
///   SQLite (`latest_preview` đã bỏ `chat.delete` và tin bị xoá).
/// - Số chưa đọc: nguồn nào cũng không được cộng dồn (tránh đếm kép giữa
///   server `get-last-msgs`, registry và cache SQLite) — lấy MAX:
///   * mốc đọc server (`clearUnreads[].lastMsgId`) là căn cứ chính thức: số
///     tin `them` trong cache có ts SAU mốc, tối thiểu floor 1 khi server
///     báo thread còn unread;
///   * không có mốc: dùng bộ đếm registry (tăng theo tin realtime, reset khi
///     mở thread) và gợi ý `paramsExt.countUnread` của server — MAX của chúng,
///     không cộng.
/// - Kết quả được ghi ngược registry để số đếm sống qua restart và khớp giữa
///   các lần refresh.
/// Sắp xếp: lastTs giảm dần, rồi tên, rồi id — ổn định tuyệt đối.
#[allow(clippy::too_many_arguments)]
pub(crate) fn merge_thread_sources(
    out: &mut Vec<Value>,
    last_by_thread: &std::collections::HashMap<String, (String, i64, i64)>,
    unread: &std::collections::HashSet<String>,
    watermarks: &std::collections::HashMap<String, String>,
    registry: &[crate::db::ConversationRow],
    db: &crate::db::Db,
    me_uid: &str,
    names: &std::collections::HashMap<String, String>,
    group_ids: &std::collections::HashSet<String>,
) {
    let reg: std::collections::HashMap<&str, &crate::db::ConversationRow> =
        registry.iter().map(|r| (r.id.as_str(), r)).collect();

    // 1) Overlay registry lên các dòng API đã có.
    for t in out.iter_mut() {
        let id = t
            .get("id")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string();
        let r = reg.get(id.as_str());
        // Registry (đã được `sync_hidden_flags` đối chiếu với server) là chân
        // lý khi có dòng: tránh giữ `hidden=true` cũ sau khi đã bỏ ẩn (#191).
        let api_hidden = t.get("hidden").and_then(Value::as_bool).unwrap_or(false);
        let hidden = r.map(|x| x.hidden).unwrap_or(api_hidden);
        t["hidden"] = json!(hidden);
        let Some(r) = r else { continue };
        if r.muted {
            t["muted"] = json!(true);
        }
        if r.pinned {
            t["pinned"] = json!(true);
        }
        if r.conv_type == "oa" {
            t["oa"] = json!(true);
        }
        if r.conv_type == "group" {
            t["group"] = json!(true);
        }
        if r.conv_type == "cloud" || (!me_uid.is_empty() && id == me_uid) {
            t["cloud"] = json!(true);
        }
        if t.get("avatar")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .is_empty()
            && !r.avatar.trim().is_empty()
        {
            t["avatar"] = json!(r.avatar.clone());
        }
        // Sĩ số nhóm đã persist (getlg/getmg) — header hiện "N thành viên"
        // ngay cả khi chưa mở panel thông tin.
        if t.get("group").and_then(Value::as_bool).unwrap_or(false)
            && t.get("member").and_then(Value::as_i64).unwrap_or(0) <= 0
            && r.member_count > 0
        {
            t["member"] = json!(r.member_count);
        }
        // Avatar ghép nhóm đã persist (tối đa 4 thành viên) nếu dòng chưa có.
        if t.get("group").and_then(Value::as_bool).unwrap_or(false) && !r.member_avatars.is_empty() {
            let has_avs = t
                .get("memberAvatars")
                .and_then(Value::as_array)
                .map(|a| !a.is_empty())
                .unwrap_or(false);
            if !has_avs {
                t["memberAvatars"] = json!(r.member_avatars);
            }
        }
        // API fallback tên = id; registry nhớ tên thật (sync/bạn bè cũ).
        let name_is_fallback = t.get("name").and_then(|x| x.as_str()) == Some(id.as_str())
            || t.get("name").and_then(|x| x.as_str()).unwrap_or("").trim().is_empty();
        if name_is_fallback && !r.name.trim().is_empty() {
            t["name"] = json!(r.name.clone());
        }
        // Server thiếu tin cuối → dùng bản registry lưu (sync kể cả khi
        // get-last-msgs bỏ sót thread này), NHƯNG tuyệt đối bỏ qua nếu tin cuối
        // trong `conversations` đang trỏ tới một tin đã bị người dùng ẩn/xoá (`[MED-01]`).
        let reg_last_suppressed = registry_last_is_hidden_or_deleted(db, r);
        let cur_ts = t.get("lastTs").and_then(|x| x.as_i64()).unwrap_or(0);
        if !reg_last_suppressed {
            if r.last_ts > cur_ts {
                t["lastTs"] = json!(r.last_ts);
                if !r.last_text.trim().is_empty() {
                    t["last"] = json!(r.last_text.clone());
                }
            } else if r.last_ts == cur_ts
                && t.get("last")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .trim()
                    .is_empty()
                && !r.last_text.trim().is_empty()
            {
                t["last"] = json!(r.last_text.clone());
            }
        }
    }

    // Số chưa đọc + ghi ngược registry (một lần mỗi thread, gồm cả dòng
    // derived bên dưới — key là id thread).
    let mut computed: std::collections::HashMap<String, i64> =
        std::collections::HashMap::new();
    for t in out.iter_mut() {
        let id = t
            .get("id")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string();
        let hint = last_by_thread
            .get(&id)
            .map(|(_, _, c)| *c)
            .unwrap_or(0);
        let n = resolve_unread(
            reg.get(id.as_str()).copied(),
            hint,
            unread.contains(&id),
            watermarks.get(&id).map(String::as_str),
            db,
            &id,
        );
        t["unread"] = json!(n);
        computed.insert(id, n);
    }
    persist_unread(db, &computed, &reg);

    // 2) Bổ sung id chưa có trong `out`.
    let known: std::collections::HashSet<String> = out
        .iter()
        .filter_map(|t| t.get("id").and_then(|x| x.as_str()).map(str::to_string))
        .collect();
    let mut candidates: std::collections::BTreeSet<&str> = std::collections::BTreeSet::new();
    for id in last_by_thread.keys().map(|k| k.as_str()) {
        candidates.insert(id);
    }
    for r in registry {
        candidates.insert(&r.id);
    }
    let extra_ids: Vec<String> = candidates
        .iter()
        .copied()
        .filter(|id| !id.is_empty() && *id != "0" && !known.contains(*id))
        .map(str::to_string)
        .collect();
    let extra_previews = db.latest_previews_batch(&extra_ids);
    for id in candidates {
        if id.is_empty() || id == "0" || known.contains(id) {
            continue;
        }
        let r = reg.get(id);
        // Preview = nguồn có ts lớn nhất; bằng ts thì ưu tiên server, rồi
        // registry, rồi SQLite. SQLite qua `latest_previews_batch` (đã loại
        // `chat.delete` + tin bị xoá).
        let mut preview = String::new();
        let mut ts = 0i64;
        let mut count = 0i64;
        if let Some((text, t2, c)) = last_by_thread.get(id) {
            ts = *t2;
            count = *c;
            if !text.trim().is_empty() {
                preview = text.chars().take(120).collect();
            }
        }
        if let Some(r) = r {
            if !registry_last_is_hidden_or_deleted(db, r)
                && (r.last_ts > ts || (r.last_ts == ts && preview.trim().is_empty()))
            {
                if r.last_ts >= ts && !r.last_text.trim().is_empty() {
                    preview = r.last_text.clone();
                }
                ts = ts.max(r.last_ts);
            }
            // Lưu ý: KHÔNG gộp r.unread vào `count` — bộ đếm registry đi qua
            // `resolve_unread` riêng (nguồn registry), gộp vào hint sẽ đếm kép.
        }
        let cloud = (!me_uid.is_empty() && id == me_uid)
            || r.map(|x| x.conv_type == "cloud").unwrap_or(false);
        let group = r.map(|x| x.conv_type == "group").unwrap_or(false)
            || thread_is_group(id, group_ids);
        let oa = r.map(|x| x.conv_type == "oa").unwrap_or(false);
        if let Some((mt, text, t2, dir, sender)) = extra_previews.get(id) {
            let t2 = *t2;
            if t2 > 0 && t2 >= ts {
                let label = if text.trim().is_empty() || text == "[Tin nhắn]" {
                    media_label(mt).to_string()
                } else {
                    text.chars().take(120).collect()
                };
                let formatted = format_sidebar_preview(group, dir, sender, &label);
                if !formatted.is_empty() {
                    preview = formatted;
                }
                ts = t2;
            }
        }
        let remembered = r
            .map(|x| x.name.clone())
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                names
                    .get(id)
                    .filter(|s| !s.trim().is_empty())
                    .cloned()
            });
        let name = if !me_uid.is_empty() && id == me_uid {
            "Cloud của tôi".to_string()
        } else if cloud {
            remembered.unwrap_or_else(|| "Cloud của tôi".to_string())
        } else if let Some(n) = remembered {
            n
        } else if group {
            format!("Nhóm {id}")
        } else if id.len() > 6 {
            format!("Người dùng …{}", &id[id.len() - 4..])
        } else {
            format!("Người dùng {id}")
        };
        // Không có gì để hiển thị và registry không nói gì về thread → bỏ
        // (thread sync thuần vẫn có last_ts/tên từ conversation phase).
        if ts == 0 && preview.is_empty() && r.map(|x| x.name.is_empty() && !x.hidden).unwrap_or(true)
        {
            continue;
        }
        let hidden = r.map(|x| x.hidden).unwrap_or(false);
        // Cùng công thức với dòng API phía trên — không đếm kép giữa
        // server/registry/cache; kết quả ghi ngược registry.
        let unread_n = resolve_unread(
            r.copied(),
            count,
            unread.contains(id),
            watermarks.get(id).map(String::as_str),
            db,
            id,
        );
        computed.insert(id.to_string(), unread_n);
        let member_avatars: Vec<String> = if group {
            r.map(|x| x.member_avatars.clone()).unwrap_or_default()
        } else {
            Vec::new()
        };
        out.push(json!({
            "id": id,
            "name": name,
            "last": preview,
            "lastTs": ts,
            "unread": unread_n,
            "avatar": r.map(|x| x.avatar.clone()).unwrap_or_default(),
            "memberAvatars": member_avatars,
            "group": group,
            "oa": oa,
            "cloud": cloud,
            "isFriend": false,
            "hidden": hidden,
            "muted": r.map(|x| x.muted).unwrap_or(false),
            "pinned": r.map(|x| x.pinned).unwrap_or(false),
            "member": r.map(|x| x.member_count).unwrap_or(0),
            "derived": true,
        }));
    }
    persist_unread(db, &computed, &reg);

    out.sort_by(|a, b| {
        let ta = a["lastTs"].as_i64().unwrap_or(0);
        let tb = b["lastTs"].as_i64().unwrap_or(0);
        tb.cmp(&ta).then_with(|| {
            a["name"]
                .as_str()
                .unwrap_or("")
                .cmp(b["name"].as_str().unwrap_or(""))
        }).then_with(|| {
            a["id"]
                .as_str()
                .unwrap_or("")
                .cmp(b["id"].as_str().unwrap_or(""))
        })
    });
}

pub(super) enum FriendConvMode {
    None,
    Cloud,
    Oa,
    ExistingUser,
}

pub(super) struct FriendDbEntry {
    pub(super) uid: String,
    pub(super) name: String,
    pub(super) avatar: String,
    pub(super) mode: FriendConvMode,
}

/// Lưu hàng loạt `send2me_id`, `user_names` và `conversations` cho hàng nghìn bạn bè / hồ sơ
/// trong ĐÚNG 1 transaction `Immediate` (~2ms cho 2.000 dòng thay vì 4.000–10.000 lệnh autocommit).
pub(super) fn batch_persist_friend_identities(
    db: &crate::db::Db,
    send2me_id: Option<&str>,
    entries: &[FriendDbEntry],
) {
    if send2me_id.is_none() && entries.is_empty() {
        return;
    }
    let Ok(mut conn) = db.conn.lock() else {
        return;
    };
    let Ok(tx) = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate) else {
        return;
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    if let Some(cid) = send2me_id.filter(|s| !s.trim().is_empty()) {
        let _ = tx.execute(
            "INSERT INTO settings (key, value) VALUES ('send2me_id', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            rusqlite::params![cid.trim()],
        );
    }
    {
        let mut ins_user = tx
            .prepare_cached(
                "INSERT INTO user_names (uid, name) VALUES (?1, ?2)
                 ON CONFLICT(uid) DO UPDATE SET name = excluded.name",
            )
            .ok();
        let mut up_conv = tx
            .prepare_cached(
                "INSERT INTO conversations (id, name, avatar, conv_type, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(id) DO UPDATE SET
                    name = CASE WHEN conversations.conv_type = 'group' OR trim(excluded.name) = '' THEN conversations.name ELSE excluded.name END,
                    avatar = CASE WHEN conversations.conv_type = 'group' OR trim(excluded.avatar) = '' THEN conversations.avatar ELSE excluded.avatar END,
                    conv_type = CASE
                        WHEN excluded.conv_type = 'unknown' THEN conversations.conv_type
                        WHEN excluded.conv_type = 'cloud' AND conversations.conv_type IN ('unknown', 'user') THEN 'cloud'
                        WHEN excluded.conv_type = 'oa' AND conversations.conv_type IN ('unknown', 'user') THEN 'oa'
                        WHEN excluded.conv_type = 'group' AND conversations.conv_type IN ('unknown', 'user') THEN 'group'
                        WHEN conversations.conv_type = 'unknown' OR excluded.conv_type = conversations.conv_type THEN excluded.conv_type
                        ELSE conversations.conv_type END,
                    updated_at = excluded.updated_at",
            )
            .ok();
        let mut upd_existing = tx
            .prepare_cached(
                "UPDATE conversations SET
                    name = CASE WHEN trim(?2) = '' THEN name ELSE ?2 END,
                    avatar = CASE WHEN trim(?3) = '' THEN avatar ELSE ?3 END,
                    conv_type = CASE WHEN conv_type IN ('unknown', 'oa') THEN 'user' ELSE conv_type END,
                    updated_at = ?4
                 WHERE id = ?1 AND conv_type NOT IN ('group', 'cloud')",
            )
            .ok();
        for e in entries {
            let uid = e.uid.trim();
            let name = e.name.trim();
            if uid.is_empty() || uid == "0" {
                continue;
            }
            if !name.is_empty() {
                if let Some(ref mut st) = ins_user {
                    let _ = st.execute(rusqlite::params![uid, name]);
                }
            }
            let av = {
                let a = e.avatar.trim();
                if a.ends_with("/default") { "" } else { a }
            };
            match e.mode {
                FriendConvMode::None => {}
                FriendConvMode::Cloud => {
                    if let Some(ref mut st) = up_conv {
                        let _ = st.execute(rusqlite::params![uid, name, av, "cloud", now]);
                    }
                }
                FriendConvMode::Oa => {
                    if let Some(ref mut st) = up_conv {
                        let _ = st.execute(rusqlite::params![uid, name, av, "oa", now]);
                    }
                }
                FriendConvMode::ExistingUser => {
                    if let Some(ref mut st) = upd_existing {
                        let _ = st.execute(rusqlite::params![uid, name, av, now]);
                    }
                }
            }
        }
    }
    let _ = tx.commit();
}

/// Kiểm tra nhanh (O(1) RAM) xem `conversations.last_*` đang trỏ tới một tin nhắn đã bị ẩn,
/// chuyển vào thùng rác hoặc xoá hay không để không bao giờ lộ nội dung ẩn lên sidebar (`[MED-01]`).
pub(super) fn registry_last_is_hidden_or_deleted(
    db: &crate::db::Db,
    r: &crate::db::ConversationRow,
) -> bool {
    if r.last_ts <= 0 && r.last_msg_id.trim().is_empty() && r.last_cli_msg_id.trim().is_empty() {
        return false;
    }
    let mid = (!r.last_msg_id.trim().is_empty() && r.last_msg_id != "0")
        .then_some(r.last_msg_id.as_str());
    let cid = (!r.last_cli_msg_id.trim().is_empty() && r.last_cli_msg_id != "0")
        .then_some(r.last_cli_msg_id.as_str());
    db.is_message_trashed_or_hidden(&r.id, mid, cid, r.last_ts)
        || db.is_message_deleted(&r.id, mid, cid, r.last_ts)
}

/// Kiểm tra trên kết nối đọc WAL xem tin `(thread_id, msg_id / cli_msg_id)` trong SQLite đã mang
/// trạng thái thu hồi (`chat.undo` / `recall`) hay chưa, dùng 2 truy vấn đơn khóa B-Tree `O(log N)`
/// (tuyệt đối không dùng mệnh đề `OR` có điều kiện) để chặn tin gốc đến trễ ghi đè lại văn bản nhạy cảm.
pub(crate) fn is_message_recalled_in_db(
    db: &crate::db::Db,
    thread_id: &str,
    msg_id: Option<&str>,
    cli_msg_id: Option<&str>,
) -> bool {
    let mid = msg_id.map(str::trim).filter(|s| !s.is_empty() && *s != "0");
    let cid = cli_msg_id
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "0");
    if mid.is_none() && cid.is_none() {
        return false;
    }
    db.with_read(|conn| {
        if let Some(m) = mid {
            let mt: Option<String> = conn
                .query_row(
                    "SELECT COALESCE(msg_type,'') FROM messages WHERE thread_id = ?1 AND msg_id = ?2 LIMIT 1",
                    rusqlite::params![thread_id, m],
                    |r| r.get(0),
                )
                .ok();
            if matches!(mt.as_deref(), Some("chat.undo" | "recall")) {
                return true;
            }
        }
        if let Some(c) = cid {
            let mt: Option<String> = conn
                .query_row(
                    "SELECT COALESCE(msg_type,'') FROM messages WHERE thread_id = ?1 AND cli_msg_id = ?2 LIMIT 1",
                    rusqlite::params![thread_id, c],
                    |r| r.get(0),
                )
                .ok();
            if matches!(mt.as_deref(), Some("chat.undo" | "recall")) {
                return true;
            }
        }
        false
    })
    .unwrap_or(false)
}

pub(super) type PreloadIngestResult = (
    std::collections::HashSet<String>,
    std::collections::HashMap<String, (String, i64, i64)>,
    std::collections::HashMap<String, i64>,
    std::collections::HashMap<String, i64>,
    bool,
    bool,
);

/// Nạp toàn bộ danh sách tin `preloadconvers/get-last-msgs` trên luồng `spawn_blocking`:
/// - Kiểm tra `SessionGuard` chống ghi chéo tài khoản (`[CRIT-02]`);
/// - Gom ghi `user_names` / đăng ký nhóm / `conversations.last_*` theo lô (`[HIGH-01]`);
/// - Ghi nhận `prev_local_ts` cho TẤT CẢ nhóm có `tip_ts > prev_local_ts` trước khi lưu tin ngọn (`[HIGH-04]`);
/// - Bảo toàn `sender_uid` và trạng thái `chat.undo` đã thu hồi (`[CRIT-06]`, `[HIGH-05]`).
pub(super) fn ingest_preload_messages_blocking(
    core: &AppCore,
    guard: &crate::core::SessionGuard,
    me_uid: &str,
    local_ts_before: &std::collections::HashMap<String, i64>,
    preload_msgs: Vec<(Value, bool, bool)>,
) -> Option<PreloadIngestResult> {
    if !core.check_session_guard(guard) {
        return None;
    }
    let preload_known_names = core.db.user_names();
    let mut unread = std::collections::HashSet::new();
    let mut last_by_thread: std::collections::HashMap<String, (String, i64, i64)> =
        std::collections::HashMap::new();
    let mut new_group_gaps: std::collections::HashMap<String, i64> =
        std::collections::HashMap::new();
    let mut group_tip_ts: std::collections::HashMap<String, i64> =
        std::collections::HashMap::new();
    let mut had_new_1v1 = false;
    let mut had_new_oa = false;
    let mut discovered_groups: Vec<String> = Vec::new();
    let mut user_ops: Vec<FriendDbEntry> = Vec::new();
    let mut conv_last_ops: Vec<(String, String, String, i64, String, String, bool)> = Vec::new();

    for (m, force_group, force_oa) in &preload_msgs {
        if !core.check_session_guard(guard) {
            return None;
        }
        let s = |k: &str| {
            m.get(k)
                .map(|x| match x {
                    Value::String(v) => v.clone(),
                    Value::Number(n) => n.to_string(),
                    _ => String::new(),
                })
                .unwrap_or_default()
        };
        let from = {
            let f = s("uidFrom");
            if !f.is_empty() {
                f
            } else if *force_oa {
                let oa = s("oaId");
                if !oa.is_empty() { oa } else { s("pageId") }
            } else {
                String::new()
            }
        };
        let to = s("idTo");
        let group_flag =
            *force_group || m.get("isGroup").and_then(|x| x.as_bool()).unwrap_or(false);
        let msg_key = s("msgKey");
        let key_is_group = !*force_oa && (msg_key.starts_with("group/") || group_flag);
        let mut thread = if key_is_group {
            if msg_key.is_empty() {
                to.clone()
            } else {
                normalize_group_id(&msg_key)
            }
        } else if *force_oa {
            if !msg_key.is_empty() {
                msg_key
                    .strip_prefix("oa/")
                    .or_else(|| msg_key.strip_prefix("page/"))
                    .or_else(|| msg_key.strip_prefix("oneone/"))
                    .unwrap_or(&msg_key)
                    .to_string()
            } else if from == me_uid || from == "0" {
                to.clone()
            } else if !from.is_empty() {
                from.clone()
            } else {
                to.clone()
            }
        } else if from == me_uid || from == "0" {
            to.clone()
        } else {
            from.clone()
        };
        if let Some(gid) = thread
            .strip_prefix("group/")
            .or_else(|| thread.strip_prefix("oneone/"))
            .or_else(|| thread.strip_prefix("oa/"))
            .or_else(|| thread.strip_prefix("page/"))
        {
            thread = gid.to_string();
        }
        if thread.is_empty() || thread == "0" {
            continue;
        }
        let msg_type = s("msgType");
        let ts = s("ts").parse::<i64>().unwrap_or(0);
        let mid = ["msgId", "globalMsgId", "realMsgId"]
            .into_iter()
            .map(s)
            .find(|id| !id.trim().is_empty() && id.trim() != "0")
            .unwrap_or_default();
        let cid = s("cliMsgId");
        let mid_opt = (!mid.is_empty()).then_some(mid.as_str());
        let cid_opt = (!cid.is_empty()).then_some(cid.as_str());
        // Ignore replay before computing unread counts or scheduling catch-up work.
        if msg_type != "chat.delete"
            && (core.db.is_message_deleted(&thread, mid_opt, cid_opt, ts)
                || core.db.is_message_trashed_or_hidden(&thread, mid_opt, cid_opt, ts))
        {
            continue;
        }
        if key_is_group && !discovered_groups.iter().any(|g| g == &thread) {
            discovered_groups.push(thread.clone());
        }
        let mentions_val = extract_mentions_from_msg(m);
        let content = embed_oa_extras_in_content(
            embed_meta_in_content(
                m.get("content"),
                m.get("quote"),
                m.get("propertyExt"),
                mentions_val.as_ref(),
            ),
            m,
        );
        let mut text = content_value_text(m.get("content"), &msg_type);
        if should_decode_text(&msg_type, &content, &text) {
            if let Some(decoded) = decode_action_text(&msg_type, &content, &text) {
                if !decoded.trim().is_empty() {
                    text = decoded;
                }
            }
        }
        if text.trim().is_empty() {
            text = media_label(&msg_type).to_string();
        }
        let count = m
            .pointer("/paramsExt/countUnread")
            .and_then(|x| x.as_i64())
            .unwrap_or(0);
        let prev_local_ts = local_ts_before.get(&thread).copied().unwrap_or(0);
        if ts > prev_local_ts {
            if key_is_group {
                new_group_gaps.entry(thread.clone()).or_insert(prev_local_ts);
                group_tip_ts
                    .entry(thread.clone())
                    .and_modify(|cur| {
                        if ts > *cur {
                            *cur = ts;
                        }
                    })
                    .or_insert(ts);
            } else if *force_oa {
                had_new_oa = true;
            } else {
                had_new_1v1 = true;
            }
        }
        if !text.is_empty() && ts > 0 {
            let me = from == me_uid || from == "0";
            if from == "0" && to.is_empty() {
                continue;
            }
            let dname = s("dName");
            let person = if from == "0" {
                me_uid.to_string()
            } else {
                from.clone()
            };
            if !dname.is_empty() && !person.is_empty() && person != "0" {
                user_ops.push(FriendDbEntry {
                    uid: person,
                    name: dname.clone(),
                    avatar: String::new(),
                    mode: FriendConvMode::None,
                });
            }
            if msg_type == "chat.delete" {
                let ids = deleted_ids_from_content(&content);
                if !ids.is_empty() {
                    let (_, touched_tids) = core.db.delete_messages_by_ids_with_threads(&ids);
                    core.db.refresh_conversation_last(&thread);
                    let mut notify_tids = touched_tids;
                    if !thread.trim().is_empty()
                        && thread != "0"
                        && !notify_tids.iter().any(|t| t == &thread)
                    {
                        notify_tids.push(thread.clone());
                    }
                    for dtid in notify_tids {
                        core.emit(
                            "chat-event",
                            json!({
                                "type": "delete",
                                "thread_id": dtid,
                                "ids": ids,
                            }),
                        );
                    }
                }
                continue;
            }
            if msg_type == "chat.undo" {
                let ids = recalled_ids_from_content(&content);
                if !ids.is_empty() && core.db.recall_messages_by_ids(&ids) > 0 {
                    text = "Tin nhắn đã được thu hồi".to_string();
                    conv_last_ops.push((
                        thread.clone(),
                        text.clone(),
                        msg_type.clone(),
                        ts,
                        mid,
                        cid,
                        false,
                    ));
                    if count > 0 {
                        unread.insert(thread.clone());
                    }
                    last_by_thread.insert(thread, (text, ts, count));
                    continue;
                }
            }
            let preload_sender: String = if me {
                String::new()
            } else if !dname.is_empty() {
                dname.clone()
            } else if !from.is_empty() && from != "0" {
                preload_known_names
                    .get(&from)
                    .filter(|n| !n.trim().is_empty())
                    .cloned()
                    .unwrap_or_else(|| from.clone())
            } else {
                String::new()
            };
            let sender_uid = if me {
                me_uid.to_string()
            } else {
                from.clone()
            };
            let inserted = core.db.cache_message_with_uid(
                &thread,
                me,
                &preload_sender,
                &sender_uid,
                &text,
                ts,
                mid_opt,
                cid_opt,
                &msg_type,
                &content,
            );
            let _retimed = !matches!(msg_type.as_str(), "chat.delete" | "chat.undo" | "recall")
                && core.db.adopt_server_ts(&thread, mid_opt, ts);
            let already_recalled =
                !inserted && is_message_recalled_in_db(&core.db, &thread, mid_opt, cid_opt);
            if already_recalled {
                text = "Tin nhắn đã được thu hồi".to_string();
            }
            if msg_type != "chat.delete" {
                let eff_type = if already_recalled {
                    "chat.undo".to_string()
                } else {
                    msg_type.clone()
                };
                let label: String = text.chars().take(120).collect();
                let hint_oa = *force_oa || content_hints_oa(&msg_type, &content);
                conv_last_ops.push((thread.clone(), label, eff_type, ts, mid, cid, hint_oa));
            }
        }
        if count > 0 {
            unread.insert(thread.clone());
        }
        last_by_thread.insert(thread, (text, ts, count));
    }

    if !core.check_session_guard(guard) {
        return None;
    }
    if !discovered_groups.is_empty() {
        core.db.merge_group_ids(&discovered_groups);
    }
    if !user_ops.is_empty() || !discovered_groups.is_empty() || !conv_last_ops.is_empty() {
        if let Ok(mut conn) = core.db.conn.lock() {
            if let Ok(tx) =
                conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            {
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs() as i64)
                    .unwrap_or(0);
                {
                    if let Ok(mut ins_u) = tx.prepare_cached(
                        "INSERT INTO user_names (uid, name) VALUES (?1, ?2)
                         ON CONFLICT(uid) DO UPDATE SET name = excluded.name",
                    ) {
                        for u in &user_ops {
                            let uid = u.uid.trim();
                            let nm = u.name.trim();
                            if !uid.is_empty() && !nm.is_empty() {
                                let _ = ins_u.execute(rusqlite::params![uid, nm]);
                            }
                        }
                    }
                    if let Ok(mut ins_grp) = tx.prepare_cached(
                        "INSERT INTO conversations (id, name, avatar, conv_type, updated_at)
                         VALUES (?1, '', '', 'group', ?2)
                         ON CONFLICT(id) DO UPDATE SET
                            conv_type = CASE WHEN conversations.conv_type IN ('unknown', 'user') THEN 'group' ELSE conversations.conv_type END,
                            updated_at = excluded.updated_at",
                    ) {
                        for gid in &discovered_groups {
                            let _ = ins_grp.execute(rusqlite::params![gid, now]);
                        }
                    }
                    if let Ok(mut upd_last) = tx.prepare_cached(
                        "INSERT INTO conversations (id, conv_type, last_text, last_msg_type, last_ts, last_msg_id, last_cli_msg_id, updated_at)
                         VALUES (?1, 'unknown', ?2, ?3, ?4, ?5, ?6, ?7)
                         ON CONFLICT(id) DO UPDATE SET
                            last_text = CASE WHEN excluded.last_ts >= conversations.last_ts AND trim(excluded.last_text) != ''
                                             THEN excluded.last_text ELSE conversations.last_text END,
                            last_msg_type = CASE WHEN excluded.last_ts >= conversations.last_ts
                                             THEN excluded.last_msg_type ELSE conversations.last_msg_type END,
                            last_ts = CASE WHEN excluded.last_ts >= conversations.last_ts THEN excluded.last_ts ELSE conversations.last_ts END,
                            last_msg_id = CASE WHEN excluded.last_ts >= conversations.last_ts AND trim(excluded.last_msg_id) != ''
                                             THEN excluded.last_msg_id ELSE conversations.last_msg_id END,
                            last_cli_msg_id = CASE WHEN excluded.last_ts >= conversations.last_ts AND trim(excluded.last_cli_msg_id) != ''
                                             THEN excluded.last_cli_msg_id ELSE conversations.last_cli_msg_id END,
                            updated_at = excluded.updated_at",
                    ) {
                        for (tid, label, mtype, ts, mid, cid, _) in &conv_last_ops {
                            if core.db.is_message_deleted(tid, Some(mid), Some(cid), *ts) {
                                continue;
                            }
                            let _ = upd_last.execute(rusqlite::params![
                                tid.trim(),
                                label.trim(),
                                mtype.trim(),
                                ts,
                                mid.trim(),
                                cid.trim(),
                                now
                            ]);
                        }
                    }
                    if let Ok(mut hint_st) = tx.prepare_cached(
                        "UPDATE conversations SET conv_type = 'oa', updated_at = ?2
                         WHERE id = ?1 AND conv_type = 'unknown'",
                    ) {
                        for (tid, _, _, _, _, _, hint_oa) in &conv_last_ops {
                            if *hint_oa {
                                let _ = hint_st.execute(rusqlite::params![tid.trim(), now]);
                            }
                        }
                    }
                }
                let _ = tx.commit();
            }
        }
    }
    Some((
        unread,
        last_by_thread,
        new_group_gaps,
        group_tip_ts,
        had_new_1v1,
        had_new_oa,
    ))
}

/// Dựng dòng nhóm từ một trang `getlg/v3` `data.groups` + persist danh tính
/// theo lô 1 transaction (tên/avatar/sĩ số thật; fallback id KHÔNG được ghi đè tên đã nhớ).
/// Trả danh sách gid để merge vào registry nhóm.
pub(super) fn collect_getlg_groups(core: &AppCore, arr: &[Value], out: &mut Vec<Value>) -> Vec<String> {
    let mut group_ids = Vec::with_capacity(arr.len());
    let mut mig_pairs: Vec<(String, String, String)> = Vec::new();
    let mut batch_rows: Vec<(String, String, String, i64, Option<String>)> =
        Vec::with_capacity(arr.len());

    for gr in arr {
        let id = gr
            .get("groupId")
            .and_then(Value::as_str)
            .map(normalize_group_id)
            .unwrap_or_default();
        if id.is_empty() {
            continue;
        }
        group_ids.push(id.clone());
        let total = gr.get("totalMember").and_then(Value::as_i64).unwrap_or(0);
        let server_name = gr
            .get("name")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty());
        let avatar = clean_media_url(
            gr.get("avt")
                .or_else(|| gr.get("avatar"))
                .and_then(Value::as_str)
                .unwrap_or(""),
        );
        if let Some(ggid) = gr
            .get("globalId")
            .or_else(|| gr.get("global_id"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty() && *s != id)
        {
            mig_pairs.push((
                ggid.to_string(),
                id.clone(),
                server_name.unwrap_or("").to_string(),
            ));
        }
        let mem_avs = extract_group_member_avatars(gr);
        let cleaned_avs: Vec<String> = {
            let mut c = Vec::new();
            for raw in &mem_avs {
                let u = raw.trim();
                if !u.is_empty() && !u.ends_with("/default") && !c.iter().any(|x| x == u) {
                    c.push(u.to_string());
                    if c.len() >= 4 {
                        break;
                    }
                }
            }
            c
        };
        let avs_json = (!cleaned_avs.is_empty())
            .then(|| serde_json::to_string(&cleaned_avs).ok())
            .flatten();
        let clean_av = if avatar.trim().ends_with("/default") {
            String::new()
        } else {
            avatar.trim().to_string()
        };
        batch_rows.push((
            id.clone(),
            server_name.unwrap_or("").trim().to_string(),
            clean_av,
            total,
            avs_json,
        ));
        let name = server_name.map(str::to_string).unwrap_or_else(|| id.clone());
        out.push(json!({
            "id": id,
            "name": name,
            "last": "",
            "avatar": avatar,
            "memberAvatars": mem_avs,
            "group": true,
            "isFriend": false,
            "member": total,
        }));
    }
    if !mig_pairs.is_empty() {
        core.db.migrate_global_ids(&mig_pairs, "");
    }
    if !batch_rows.is_empty() {
        if let Ok(mut conn) = core.db.conn.lock() {
            if let Ok(tx) =
                conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            {
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs() as i64)
                    .unwrap_or(0);
                {
                    let mut up_g = tx
                        .prepare_cached(
                            "INSERT INTO conversations (id, name, avatar, conv_type, member_count, updated_at)
                             VALUES (?1, ?2, ?3, 'group', MAX(0, ?4), ?5)
                             ON CONFLICT(id) DO UPDATE SET
                                name = CASE WHEN trim(excluded.name) = '' THEN conversations.name ELSE excluded.name END,
                                avatar = CASE WHEN trim(excluded.avatar) = '' THEN conversations.avatar ELSE excluded.avatar END,
                                conv_type = 'group',
                                member_count = CASE WHEN ?4 > 0 THEN MAX(conversations.member_count, ?4) ELSE conversations.member_count END,
                                updated_at = excluded.updated_at",
                        )
                        .ok();
                    let mut up_avs = tx
                        .prepare_cached(
                            "UPDATE conversations SET member_avatars = ?2 WHERE id = ?1",
                        )
                        .ok();
                    for (id, gname, gav, total, avs_json) in &batch_rows {
                        if let Some(ref mut st) = up_g {
                            let _ = st.execute(rusqlite::params![id, gname, gav, total, now]);
                        }
                        if let (Some(ref mut st), Some(js)) = (&mut up_avs, avs_json.as_deref()) {
                            let _ = st.execute(rusqlite::params![id, js]);
                        }
                    }
                }
                let _ = tx.commit();
            }
        }
    }
    group_ids
}

/// Gid của các dòng nhóm mà tên vẫn là fallback: rỗng, chính id, hay
/// "Nhóm <id>" sinh từ registry. Pure để test.
pub(crate) fn missing_group_name_ids(out: &[Value]) -> Vec<String> {
    let mut ids = Vec::new();
    for t in out {
        let id = t.get("id").and_then(Value::as_str).unwrap_or("").trim();
        if id.is_empty() || !t.get("group").and_then(Value::as_bool).unwrap_or(false) {
            continue;
        }
        let name = t.get("name").and_then(Value::as_str).unwrap_or("").trim();
        let fallback = name.is_empty()
            || name == id
            || name == format!("Nhóm {id}")
            || name == format!("Người dùng {id}");
        if fallback && !ids.iter().any(|x| x == id) {
            ids.push(id.to_string());
        }
    }
    ids
}

/// Preview dạng "N thành viên" do getlg/v3 tự sinh (chỉ thay khi biết sĩ số).
pub(super) fn is_member_count_preview(s: &str) -> bool {
    let Some(rest) = s.strip_suffix(" thành viên") else {
        return false;
    };
    !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit())
}

/// Backfill tên/avatar/sĩ số nhóm thiếu tên: `getmg-v2` gộp một lượt,
/// persist registry rồi áp vào danh sách đang trả về. Tự giới hạn:
/// - chỉ id còn fallback tên;
/// - cooldown 10 phút mỗi gid khi server không trả (AppCore::group_enrich_cooling).
pub(crate) async fn enrich_missing_group_names(core: &AppCore, out: &mut [Value]) {
    let ids: Vec<String> = missing_group_name_ids(out)
        .into_iter()
        .filter(|id| !core.group_enrich_cooling(id))
        .collect();
    if ids.is_empty() {
        return;
    }
    for id in &ids {
        core.mark_group_enrich(id);
    }
    let infos = core.group_infos_bulk(&ids).await;
    let map: std::collections::HashMap<&str, &Value> = infos
        .iter()
        .filter_map(|g| {
            let id = g.get("id").and_then(Value::as_str)?;
            (!id.is_empty()).then_some((id, g))
        })
        .collect();
    if map.is_empty() {
        return;
    }
    for t in out.iter_mut() {
        let id = t.get("id").and_then(Value::as_str).unwrap_or("").to_string();
        let Some(g) = map.get(id.as_str()) else { continue };
        let name = g.get("name").and_then(Value::as_str).unwrap_or("").trim();
        if !name.is_empty() {
            t["name"] = json!(name);
        }
        let avatar = g.get("avatar").and_then(Value::as_str).unwrap_or("");
        if !avatar.is_empty()
            && t.get("avatar")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .is_empty()
        {
            t["avatar"] = json!(avatar);
        }
        if let Some(avs) = g
            .get("memberAvatars")
            .and_then(Value::as_array)
            .filter(|a| !a.is_empty())
        {
            let has_avs = t
                .get("memberAvatars")
                .and_then(Value::as_array)
                .map(|a| !a.is_empty())
                .unwrap_or(false);
            if !has_avs {
                t["memberAvatars"] = json!(avs);
            }
        }
        let total = g.get("total").and_then(Value::as_i64).unwrap_or(0);
        if total > 0 {
            t["member"] = json!(total);
            let last = t.get("last").and_then(Value::as_str).unwrap_or("");
            if is_member_count_preview(last) {
                t["last"] = json!("");
            }
        }
    }
}

/// Backfill tên/avatar cho người dùng chưa có tên thật ("Người dùng …xxxx" hoặc
/// trùng id): gọi gộp `POST /api/social/friend/getprofiles/v2` cho uid số, và
/// fallback tên người gửi gần nhất trong DB (`latest_sender_name`) cho globalId.
pub(crate) async fn enrich_missing_user_names(core: &AppCore, out: &mut [Value]) {
    let mut need_uids = Vec::new();
    for t in out.iter_mut() {
        let is_group = t.get("group").and_then(Value::as_bool).unwrap_or(false);
        let is_cloud = t.get("cloud").and_then(Value::as_bool).unwrap_or(false);
        if is_group || is_cloud {
            continue;
        }
        let id = t.get("id").and_then(Value::as_str).unwrap_or("").trim().to_string();
        if id.is_empty() {
            continue;
        }
        let name = t.get("name").and_then(Value::as_str).unwrap_or("").trim();
        let is_fallback = name.is_empty()
            || name == id
            || name.starts_with("Người dùng ")
            || name.starts_with("Nhóm ")
            || looks_like_global_id(&id);
        // Thiếu avatar ở hội thoại OA (preload không trả avatar) cũng cần nạp hồ sơ
        // để lấy ảnh đại diện, dù tên đã đúng. Chỉ áp cho OA để không quét nạp hồ sơ
        // cho mọi hội thoại thiếu avatar mỗi lần tải danh sách.
        let avatar_empty = t.get("oa").and_then(Value::as_bool) == Some(true)
            && t.get("avatar")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .is_empty();
        if !is_fallback && !avatar_empty {
            continue;
        }
        if !need_uids.iter().any(|x| x == &id) {
            need_uids.push(id);
        }
    }
    if need_uids.is_empty() {
        return;
    }
    let map = core.user_profiles_bulk(&need_uids).await;
    for t in out.iter_mut() {
        let id = t.get("id").and_then(Value::as_str).unwrap_or("").to_string();
        let Some(p) = map.get(&id) else {
            if !id.is_empty()
                && t.get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .starts_with("Người dùng ")
            {
                if let Some(sname) = core.db.latest_sender_name(&id) {
                    t["name"] = json!(sname);
                    core.db.remember_conversation(&id, &sname, "", "");
                }
            }
            continue;
        };
        if let Some(real_uid) = p.get("uid").and_then(Value::as_str).filter(|u| !u.is_empty() && *u != id) {
            t["id"] = json!(real_uid);
        }
        let name = p.get("name").and_then(Value::as_str).unwrap_or("").trim();
        if !name.is_empty() && name != id {
            t["name"] = json!(name);
        }
        let avatar = p.get("avatar").and_then(Value::as_str).unwrap_or("");
        if !avatar.is_empty()
            && t.get("avatar")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .is_empty()
        {
            t["avatar"] = json!(avatar);
            // Ghi bền avatar mới lấy được để lần mở sau (đường instant từ DB) cũng hiện ảnh.
            let fid = t.get("id").and_then(Value::as_str).unwrap_or("").to_string();
            if !fid.is_empty() {
                core.db.remember_conversation(&fid, "", avatar, "");
            }
        }
        if p.get("oa").and_then(Value::as_bool).unwrap_or(false) {
            t["oa"] = json!(true);
        }
        if p.get("cloud").and_then(Value::as_bool).unwrap_or(false) {
            t["cloud"] = json!(true);
        }
    }
}

/// Số chưa đọc của một thread theo đúng thứ tự ưu tiên, không cộng dồn nguồn:
/// 1. Mốc đọc server (`clearUnreads[].lastMsgId`) khi có: là căn cứ chính thức
///    (đọc trên thiết bị nào đó cũng được server ghi nhận) — đếm tin `them`
///    trong cache có ts SAU mốc (quy đổi msgId → ts qua cache); không quy đổi
///    được và mốc ≥ tin cuối registry → server xác nhận đã đọc hết → 0.
/// 2. Không mốc, đã đọc hết ở máy này (`last_seen_ts >= last_ts`): 0 — trạng
///    thái đọc cục bộ thắng gợi ý server (app PC chính thức cũng gate tin
///    `countUnread=1` bằng `isRead(watermark)` trước khi đếm).
/// 3. Không mốc, có mốc đọc cục bộ nhưng tin mới đã đến sau mốc: đếm từ cache
///    sau mốc cục bộ, MAX với bộ đếm registry (tăng theo tin realtime).
/// 4. Không mốc, chưa từng đọc ở máy này: bộ đếm registry.
/// Gợi ý server `paramsExt.countUnread` > 0 nâng số đếm lên giá trị của nó
/// (MAX, không cộng — tránh đếm kép giữa registry/server/cache).
pub(super) fn resolve_unread(
    r: Option<&crate::db::ConversationRow>,
    hint: i64,
    in_unread_set: bool,
    watermark: Option<&str>,
    db: &crate::db::Db,
    id: &str,
) -> i64 {
    let reg_row = r;
    // Đã mở/đọc tới tin cuối ở máy này (kể cả tự chữa các hàng DB cũ còn kẹt `unread > 0`
    // dù `last_seen_ts >= last_ts`), trừ khi người dùng chủ động đánh dấu unread (`in_unread_set`).
    let locally_read = reg_row
        .map(|r| r.last_seen_ts > 0 && r.last_ts <= r.last_seen_ts)
        .unwrap_or(false);
    // Thread hoàn toàn trống (chưa có bất kỳ tin nhắn nào trong cache/server) không được kẹt unread cũ.
    let empty_thread = reg_row
        .map(|r| r.last_ts == 0 && r.last_msg_id.trim().is_empty())
        .unwrap_or(false)
        && hint == 0
        && !in_unread_set;
    if empty_thread {
        return 0;
    }
    let reg_n = match reg_row {
        Some(r) if !locally_read => r.unread.max(0),
        _ => 0,
    };
    let mut n;
    if locally_read {
        // Người dùng đã mở/đọc tới tin cuối ở máy này: watermark/hint cũ từ server
        // KHÔNG được kéo số đếm sống lại.
        n = 0;
    } else if let Some(w) = watermark {
        let local_seen_ts = reg_row.map(|r| r.last_seen_ts).unwrap_or(0);
        n = match db.msg_ts_by_id(id, w) {
            Some(ts_w) => db.count_unread_after(id, ts_w.max(local_seen_ts)),
            None => {
                let last_id = reg_row
                    .map(|r| numeric_id_or_zero(&r.last_msg_id))
                    .unwrap_or(0);
                if last_id > 0 && numeric_id_or_zero(w) >= last_id {
                    // Mốc server ≥ tin cuối ta có → server xác nhận hết unread
                    // (kể cả trường hợp đọc trên thiết bị khác).
                    0
                } else {
                    reg_n
                }
            }
        };
    } else if let Some(ts_seen) = reg_row.map(|r| r.last_seen_ts).filter(|t| *t > 0) {
        // Tin mới sau mốc đọc cục bộ: đếm từ cache (tin sync/import sau này
        // cũng được tính đúng), MAX với counter registry để chống drift.
        n = db.count_unread_after(id, ts_seen).max(reg_n);
    } else {
        n = reg_n;
    }
    if hint > 0 && !locally_read {
        // Gợi ý `countUnread` của server nâng số đếm lên giá trị của nó
        // (MAX, không cộng — tránh đếm kép giữa registry/server/cache).
        // Bỏ qua khi trạng thái đọc cục bộ đã phủ tin cuối (hint có thể
        // là bản stale chụp trước khi mark_seen tới server).
        n = n.max(hint);
    }
    // Floor 1 khi server báo thread còn unread mà mọi nguồn khác đang 0;
    // bỏ qua khi trạng thái đọc cục bộ đã phủ (đang mở/xem thread).
    let floor = if !locally_read && (hint > 0 || in_unread_set) {
        1
    } else {
        0
    };
    n.max(floor)
}

/// Ghi số chưa đọc đã tính ngược registry (khi khác giá trị cũ) trong 1 transaction duy nhất —
/// bộ đếm cục bộ sống qua restart và luôn khớp những gì sidebar hiển thị mà không gây N autocommit.
pub(super) fn persist_unread(
    db: &crate::db::Db,
    computed: &std::collections::HashMap<String, i64>,
    reg: &std::collections::HashMap<&str, &crate::db::ConversationRow>,
) {
    let diffs: Vec<(&str, i64)> = computed
        .iter()
        .filter_map(|(id, n)| {
            let trimmed = id.trim();
            if trimmed.is_empty() || trimmed == "0" {
                return None;
            }
            let cur = reg.get(trimmed).map(|r| r.unread).unwrap_or(0);
            (*n != cur).then_some((trimmed, *n))
        })
        .collect();
    if diffs.is_empty() {
        return;
    }
    let Ok(mut conn) = db.conn.lock() else {
        return;
    };
    let Ok(tx) = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate) else {
        return;
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    if let Ok(mut st) = tx.prepare_cached(
        "INSERT INTO conversations (id, unread, updated_at)
         VALUES (?1, ?2, ?3)
         ON CONFLICT(id) DO UPDATE SET
            unread = excluded.unread,
            updated_at = excluded.updated_at",
    ) {
        for (id, n) in diffs {
            let _ = st.execute(rusqlite::params![id, n, now]);
        }
    }
    let _ = tx.commit();
}

/// So sánh id tin dạng chữ số (globalMsgId). Trả 0 khi không phải số dương.
pub(super) fn numeric_id_or_zero(id: &str) -> i64 {
    id.trim().parse::<i64>().unwrap_or(0)
}

/// Nhận diện `globalId` 32 ký tự chữ HOA + số từ `transfer-sync-v2` (user/OA/Cloud).
/// Những ID này KHÔNG phải id nhóm kiểu cũ.
pub(crate) fn looks_like_global_id(id: &str) -> bool {
    id.len() == 32
        && id
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
}

/// ID nhóm kiểu cũ (dài >15 ký tự và không toàn số) — chỉ còn là fallback:
/// id nhóm Zalo thật cũng có thể toàn chữ số nên phải dựa vào registry
/// (`getlg/v3` lưu ở `Db::save_group_ids`), xem `AppCore::is_group`.
/// Loại trừ `globalId` 32 ký tự viết hoa từ sync-v2 (vốn là user/OA/Cloud).
pub(crate) fn is_group_thread(thread_id: &str) -> bool {
    if looks_like_global_id(thread_id) {
        return false;
    }
    thread_id.len() > 15 && !thread_id.chars().all(|c| c.is_ascii_digit())
}

/// Chuẩn hoá id nhóm: cắt tiền tố `group/` (msgKey của sync/preload/WS) và
/// khoảng trắng. getlg/v3, getmg-v2, group/history… đều cần grid trần.
pub(crate) fn normalize_group_id(thread_id: &str) -> String {
    thread_id
        .trim()
        .strip_prefix("group/")
        .unwrap_or(thread_id.trim())
        .to_string()
}

/// Định tuyến endpoint và dựng payload gửi tin nhắn văn bản cho `send_text_with`:
/// - 1-1 plain text → `/api/message/sms` (11151)
/// - Nhóm plain text → `/api/group/sendmsg` (11163)
/// - 1-1 quote → `/api/message/quote` (11771)
/// - Nhóm quote → `/api/group/quote` (11197)
/// - Nhóm mention (không quote) → `/api/group/mention` (11198)
pub(super) fn build_send_route(
    is_group: bool,
    thread_id: &str,
    text: &str,
    client_id: i64,
    imei: &str,
    quote: Option<&Value>,
    mentions: Option<&Value>,
) -> (&'static [&'static str], &'static str, &'static str, Value) {
    let valid_quote = quote.filter(|q| !q.is_null());
    let valid_mentions = mentions.filter(|m| {
        !m.is_null() && m.as_array().map(|a| !a.is_empty()).unwrap_or(true)
    });

    if let Some(q) = valid_quote {
        let q_owner = q
            .get("fromUid")
            .or_else(|| q.get("qmsgOwner"))
            .or_else(|| q.get("ownerId"))
            .or_else(|| q.get("owner"))
            .and_then(|v| v.as_str().map(str::to_string).or_else(|| v.as_i64().map(|n| n.to_string())))
            .unwrap_or_default();
        let q_msg_id = q
            .get("msgId")
            .or_else(|| q.get("qmsgId"))
            .and_then(|v| v.as_str().map(str::to_string).or_else(|| v.as_i64().map(|n| n.to_string())))
            .unwrap_or_default();
        let q_cli_id = q
            .get("cliMsgId")
            .or_else(|| q.get("qmsgCliId"))
            .and_then(|v| v.as_str().map(str::to_string).or_else(|| v.as_i64().map(|n| n.to_string())))
            .unwrap_or_default();
        let q_ts = q
            .get("ts")
            .or_else(|| q.get("qmsgTs"))
            .and_then(|v| v.as_i64().or_else(|| v.as_str().and_then(|s| s.parse().ok())))
            .unwrap_or(0);
        let q_msg = q
            .get("msg")
            .or_else(|| q.get("qmsg"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let q_type = q
            .get("cliMsgType")
            .or_else(|| q.get("qmsgType"))
            .map(|v| {
                v.as_i64()
                    .unwrap_or_else(|| msg_type_num(v.as_str().unwrap_or("webchat")))
            })
            .unwrap_or(1);

        let q_attach = q
            .get("attach")
            .or_else(|| q.get("qmsgAttach"))
            .and_then(|v| {
                v.as_str()
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .or_else(|| v.is_object().then(|| v.to_string()))
            });

        if is_group {
            let clean_grid = normalize_group_id(thread_id);
            let grid_id = clean_grid.strip_prefix('g').unwrap_or(&clean_grid);
            let mut payload = json!({
                "grid": grid_id,
                "message": text,
                "clientId": client_id,
                "language": "vi",
                "qmsgOwner": num_or_str(&q_owner),
                "qmsgId": num_or_str(&q_msg_id),
                "qmsgCliId": num_or_str(&q_cli_id),
                "qmsgType": q_type,
                "qmsgTs": q_ts,
                "qmsg": q_msg,
                "visibility": 0,
                "imei": imei,
            });
            if let Some(att) = q_attach {
                payload["qmsgAttach"] = Value::String(att);
            }
            if let Some(m) = valid_mentions {
                payload["mentionInfo"] = json!(m.to_string());
            }
            return (
                &["group"],
                "https://tt-group-wpa.chat.zalo.me",
                "/api/group/quote",
                payload,
            );
        }
        let q_id_1v1 = if q_msg_id.is_empty() { "1" } else { q_msg_id.as_str() };
        let mut payload = json!({
            "toid": thread_id,
            "message": text,
            "clientId": client_id,
            "qmsgOwner": num_or_str(&q_owner),
            "qmsgId": num_or_str(q_id_1v1),
            "qmsgCliId": num_or_str(&q_cli_id),
            "qmsgType": q_type,
            "qmsgTs": q_ts,
            "qmsg": q_msg,
            "imei": imei,
            "ttl": 0,
        });
        if let Some(att) = q_attach {
            payload["qmsgAttach"] = Value::String(att);
        }
        return (
            &["chat", "chat4"],
            "https://tt-chat4-wpa.chat.zalo.me",
            "/api/message/quote",
            payload,
        );
    }

    if is_group {
        let clean_grid = normalize_group_id(thread_id);
        let grid_id = clean_grid.strip_prefix('g').unwrap_or(&clean_grid);
        if let Some(m) = valid_mentions {
            return (
                &["group"],
                "https://tt-group-wpa.chat.zalo.me",
                "/api/group/mention",
                json!({
                    "grid": grid_id,
                    "message": text,
                    "clientId": client_id,
                    "mentionInfo": m.to_string(),
                    "language": "vi",
                    "visibility": 0,
                    "imei": imei,
                    "ttl": 0,
                }),
            );
        }
        return (
            &["group"],
            "https://tt-group-wpa.chat.zalo.me",
            "/api/group/sendmsg",
            json!({
                "grid": grid_id,
                "message": text,
                "clientId": client_id,
                "visibility": 0,
                "imei": imei,
                "ttl": 0,
            }),
        );
    }

    (
        &["chat", "chat4"],
        "https://tt-chat4-wpa.chat.zalo.me",
        "/api/message/sms",
        build_send_payload(thread_id, text, client_id, imei, None, None),
    )
}

/// Dựng envelope `/api/message/sms`. Không quote/mentions → đúng shape cũ.
pub(super) fn build_send_payload(
    thread_id: &str,
    text: &str,
    client_id: i64,
    imei: &str,
    quote: Option<&Value>,
    mentions: Option<&Value>,
) -> Value {
    let mut payload = json!({
        "message": text,
        "clientId": client_id,
        "imei": imei,
        "ttl": 0,
        "toid": thread_id,
    });
    if let Some(q) = quote {
        if !q.is_null() {
            payload["quote"] = q.clone();
        }
    }
    if let Some(m) = mentions {
        if !m.is_null() {
            payload["mentions"] = m.clone();
        }
    }
    payload
}

pub(super) fn now_millis() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub(super) fn urlencoding_decode_lossy(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let h1 = (bytes[i + 1] as char).to_digit(16);
            let h2 = (bytes[i + 2] as char).to_digit(16);
            if let (Some(a), Some(b)) = (h1, h2) {
                out.push(((a << 4) | b) as u8);
                i += 3;
                continue;
            }
        }
        if bytes[i] == b'+' {
            out.push(b' ');
        } else {
            out.push(bytes[i]);
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).trim().to_string()
}

pub(super) async fn resolve_fb_lookaside_redirect(url: &str) -> Option<String> {
    static NO_REDIR_CLIENT: std::sync::OnceLock<Result<reqwest::Client, String>> =
        std::sync::OnceLock::new();
    let client = NO_REDIR_CLIENT
        .get_or_init(|| {
            reqwest::Client::builder()
                .connect_timeout(std::time::Duration::from_secs(4))
                .timeout(std::time::Duration::from_secs(5))
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .map_err(|e| e.to_string())
        })
        .as_ref()
        .ok()?;
    let resp = client
        .get(url)
        .header(
            reqwest::header::USER_AGENT,
            "facebookexternalhit/1.1 (+http://www.facebook.com/externalhit_uatext.php)",
        )
        .send()
        .await
        .ok()?;
    if resp.status().is_redirection() {
        if let Some(loc) = resp
            .headers()
            .get(reqwest::header::LOCATION)
            .and_then(|v| v.to_str().ok())
        {
            let trimmed = loc.trim();
            if trimmed.starts_with("https://") && !trimmed.contains("/login") {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

pub(super) fn looks_like_fb_stats_segment(seg: &str) -> bool {
    let low = seg.trim().to_ascii_lowercase();
    if low.is_empty() {
        return false;
    }
    let has_digit = low.chars().any(|c| c.is_ascii_digit());
    if !has_digit {
        return false;
    }
    let stat_keywords = [
        "lượt xem",
        "cảm xúc",
        "lượt thích",
        "bình luận",
        "lượt chia sẻ",
        "chia sẻ",
        "views",
        "view",
        "reactions",
        "reaction",
        "likes",
        "like",
        "comments",
        "comment",
        "shares",
        "share",
    ];
    stat_keywords.iter().any(|k| low.contains(k))
}

/// Làm sạch `og:title` / `og:description` của Facebook:
/// loại bỏ đoạn thống kê lượt xem / cảm xúc / lượt thích (`"25K lượt xem · 175 cảm xúc | ..."`)
/// và tách gọn `title` = tên người / tên page / tên nhóm, `desc` = tiêu đề & nội dung bài viết.
pub(super) fn clean_facebook_og(raw_title: String, raw_desc: String) -> (String, String) {
    let clean_desc_piece = |s: &str| -> String {
        let parts: Vec<&str> = s
            .split('|')
            .map(str::trim)
            .filter(|p| !p.is_empty() && !looks_like_fb_stats_segment(p))
            .collect();
        parts.join(" | ")
    };

    let mut desc = clean_desc_piece(&raw_desc);
    let mut parts: Vec<&str> = raw_title
        .split('|')
        .map(str::trim)
        .filter(|p| !p.is_empty() && !looks_like_fb_stats_segment(p))
        .collect();

    // Bỏ hậu tố thương hiệu `"Facebook"` ở cuối nếu đứng riêng thành 1 đoạn.
    while parts
        .last()
        .is_some_and(|p| p.eq_ignore_ascii_case("facebook"))
    {
        parts.pop();
    }

    let title = match parts.len() {
        0 => String::new(),
        1 => parts[0].to_string(),
        _ => {
            // Định dạng chuẩn Facebook Reel/Post: `[nội dung bài viết, Tên Page/Người/Nhóm]`
            // → lấy đoạn cuối làm `title` (tên người/page/nhóm) và giữ nội dung ở `desc`.
            let author_or_page = parts.pop().unwrap_or_default();
            let body = parts.join(" | ");
            if desc.is_empty() && !body.is_empty() {
                desc = body;
            }
            author_or_page.to_string()
        }
    };

    // Nếu `desc` trùng hệt `title` thì bỏ trống để tránh lặp 2 dòng giống nhau.
    if !title.is_empty() && desc.trim().eq_ignore_ascii_case(title.trim()) {
        desc.clear();
    }

    (title, desc)
}

pub(super) fn is_meaningful_link_text(text: &str, url: &str) -> bool {
    let t = text.trim();
    if t.is_empty() {
        return false;
    }
    let norm = |s: &str| {
        s.trim()
            .trim_start_matches("https://")
            .trim_start_matches("http://")
            .trim_end_matches('/')
            .to_ascii_lowercase()
    };
    let nt = norm(t);
    let nu = norm(url);
    if nt.is_empty() || nt == nu {
        return false;
    }
    if t.starts_with("http://") || t.starts_with("https://") {
        return false;
    }
    // Bỏ qua tiêu đề chung chung/tường đăng nhập (vd. Facebook trả "Facebook" hoặc "Đăng nhập Facebook").
    if matches!(
        nt.as_str(),
        "facebook"
            | "log in or sign up to view"
            | "log into facebook"
            | "log in to facebook"
            | "đăng nhập facebook"
            | "đăng nhập hoặc đăng ký để xem"
            | "instagram"
    ) {
        return false;
    }
    if let Ok(parsed) = url::Url::parse(url) {
        if let Some(host) = parsed.host_str() {
            let h = host.to_ascii_lowercase();
            let h_no_www = h.strip_prefix("www.").unwrap_or(&h);
            if nt == h || nt == h_no_www {
                return false;
            }
        }
    }
    true
}

pub(super) fn is_placeholder_link_thumb(thumb: &str) -> bool {
    let low = thumb.trim().to_ascii_lowercase();
    if low.is_empty() {
        return true;
    }
    low.contains("default_thumb")
        || low.contains("link_default")
        || low.contains("link-default")
        || low.contains("no_thumb")
        || low.contains("placeholder")
        || low.contains("stc-zaloprofile")
        || low.contains("static.xx.fbcdn.net/rsrc.php")
        || low.ends_with("/link.png")
        || low.ends_with("/link.svg")
}

pub(super) fn decode_basic_html_entities(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let bytes = raw.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'&' {
            if let Some(semi_rel) = raw[i + 1..].find(';') {
                if semi_rel <= 12 {
                    let entity = &raw[i + 1..i + 1 + semi_rel];
                    let decoded = match entity {
                        "quot" => Some("\"".to_string()),
                        "apos" => Some("'".to_string()),
                        "amp" => Some("&".to_string()),
                        "lt" => Some("<".to_string()),
                        "gt" => Some(">".to_string()),
                        "nbsp" => Some(" ".to_string()),
                        "middot" => Some("·".to_string()),
                        "ndash" => Some("–".to_string()),
                        "mdash" => Some("—".to_string()),
                        _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                            u32::from_str_radix(&entity[2..], 16)
                                .ok()
                                .and_then(char::from_u32)
                                .map(|c| c.to_string())
                        }
                        _ if entity.starts_with('#') => entity[1..]
                            .parse::<u32>()
                            .ok()
                            .and_then(char::from_u32)
                            .map(|c| c.to_string()),
                        _ => None,
                    };
                    if let Some(s) = decoded {
                        out.push_str(&s);
                        i += semi_rel + 2;
                        continue;
                    }
                }
            }
        }
        let ch = raw[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out.trim().to_string()
}

pub(super) fn extract_html_attr(tag: &str, attr_name: &str) -> Option<String> {
    let low = tag.to_ascii_lowercase();
    let needle = format!("{attr_name}=");
    let pos = low.find(&needle)?;
    let rest = &tag[pos + needle.len()..].trim_start();
    let (quote, after_q) = if let Some(s) = rest.strip_prefix('"') {
        ('"', s)
    } else if let Some(s) = rest.strip_prefix('\'') {
        ('\'', s)
    } else {
        let end = rest
            .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
            .unwrap_or(rest.len());
        return Some(decode_basic_html_entities(&rest[..end]));
    };
    let end = after_q.find(quote)?;
    Some(decode_basic_html_entities(&after_q[..end]))
}

pub(super) fn extract_html_meta(html: &str, target_key: &str) -> Option<String> {
    let low = html.to_ascii_lowercase();
    let mut cursor = 0usize;
    while let Some(rel) = low[cursor..].find("<meta") {
        let start = cursor + rel;
        let end = match low[start..].find('>') {
            Some(e) => start + e + 1,
            None => break,
        };
        let tag = &html[start..end];
        let prop = extract_html_attr(tag, "property")
            .or_else(|| extract_html_attr(tag, "name"))
            .unwrap_or_default();
        if prop.eq_ignore_ascii_case(target_key) {
            if let Some(val) = extract_html_attr(tag, "content") {
                if !val.trim().is_empty() {
                    return Some(val);
                }
            }
        }
        cursor = end;
    }
    None
}

pub(super) fn extract_html_title_tag(html: &str) -> Option<String> {
    let low = html.to_ascii_lowercase();
    let open = low.find("<title")?;
    let gt = low[open..].find('>')? + open + 1;
    let close = low[gt..].find("</title>")? + gt;
    let val = decode_basic_html_entities(&html[gt..close]);
    (!val.is_empty()).then_some(val)
}

/// Nhãn hiển thị cho tin không phải text.
/// Chuẩn hoá topic ghim (1-1 `friendboard/list`, nhóm `board/pin/list`) cho UI.
pub(super) fn normalize_topic(t: Value) -> Value {
    let params: Value = match t.get("params") {
        Some(Value::String(s)) => serde_json::from_str(s).unwrap_or(Value::Null),
        Some(v @ Value::Object(_)) => v.clone(),
        _ => Value::Null,
    };
    json!({
        "topicId": t.get("id").cloned().unwrap_or(Value::Null),
        "topicType": t.get("type").cloned().unwrap_or(Value::Null),
        "msgId": params.get("global_msg_id").cloned().unwrap_or(Value::Null),
        "cliMsgId": params.get("client_msg_id").cloned().unwrap_or(Value::Null),
        "title": params.get("title").cloned().unwrap_or(Value::Null),
        "senderName": params.get("senderName").cloned().unwrap_or(Value::Null),
        "ts": t.get("editTime").or_else(|| t.get("createTime")).cloned().unwrap_or(Value::Null),
    })
}

/// `true` khi text đang là nhãn thay thế và cần giải mã từ `content`.
/// Webcontent/action-list luôn giải mã vì text gốc có thể là chuỗi JSON thô.
pub(crate) fn should_decode_text(msg_type: &str, content: &str, text: &str) -> bool {
    let t = text.trim();
    t.is_empty()
        || t == "[Tin nhắn]"
        || matches!(
            msg_type.trim(),
            "chat.webcontent" | "chat.webcontent.v2" | "chat.list.action" | "group.poll"
        )
        || content_has_action(content)
}

pub(super) fn content_has_action(content: &str) -> bool {
    parse_jsonish(content)
        .and_then(|v| {
            v.as_object()
                .and_then(|o| o.get("action"))
                .and_then(Value::as_str)
                .map(|a| !a.trim().is_empty())
        })
        .unwrap_or(false)
}

/// Giải mã text của các tin hệ thống từ JSON `content`.
///
/// - `msginfo.actionlist`: template `%n$s` trong `params.msg.vi` (fallback `en`),
///   tham số lấy từ `params.highLightsV2[*].dpn` (fallback `params.args/values`).
/// - `chat.webcontent(.v2)`: `params.customMsg.msg.vi/en`.
/// - action khác: `description` rồi `title`.
///
/// Trả `None` khi action-list không có template (caller dùng fallback); các
/// trường hợp không giải mã được khác trả nguyên `fallback`.
pub(crate) fn decode_action_text(
    msg_type: &str,
    content: &str,
    fallback: &str,
) -> Option<String> {
    match decode_action_text_inner(msg_type, content) {
        Some(text) => Some(text),
        None if is_action_list(content) => None,
        None if fallback.is_empty() => None,
        None => Some(fallback.to_string()),
    }
}

pub(super) fn decode_action_text_inner(msg_type: &str, content: &str) -> Option<String> {
    let root = parse_jsonish(content)?;
    let obj = root.as_object()?;
    let msg_type = msg_type.trim().to_lowercase();
    let action = obj
        .get("action")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_lowercase();

    if action == "msginfo.actionlist" || msg_type == "group.poll" {
        if let Some(params) = parse_json_field(obj.get("params")) {
            if let Some(msg) = parse_json_field(params.get("msg")) {
                if let Some(template) = localized_text(&msg) {
                    let args = action_args(&params);
                    let filled = normalize_action_text(&fill_template(&template, &args));
                    if !filled.is_empty() {
                        return Some(filled);
                    }
                }
            }
            if msg_type == "group.poll" {
                if let Some(q) = params
                    .pointer("/pollDetail/question")
                    .or_else(|| params.get("question"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    return Some(format!("Bình chọn: {q}"));
                }
            }
        }
        if action == "msginfo.actionlist" {
            return None;
        }
    }

    let is_webcontent = matches!(msg_type.as_str(), "chat.webcontent" | "chat.webcontent.v2");
    if is_webcontent {
        let params = parse_json_field(obj.get("params"));
        let custom = params
            .as_ref()
            .and_then(|p| parse_json_field(p.get("customMsg")))
            .or_else(|| parse_json_field(obj.get("customMsg")));
        if let Some(custom) = custom {
            if let Some(msg) = parse_json_field(custom.get("msg")) {
                if let Some(text) = localized_text(&msg) {
                    return Some(normalize_action_text(&fill_template(&text, &[])));
                }
            }
        }
        // zinstant: row thật có `params.item` (`zinstantdata_id`, `data_url`,
        // `type`) nhưng không có `customMsg` → trước đây rơi về "[Tin nhắn]".
        let item = params
            .as_ref()
            .and_then(|p| p.get("item"))
            .or_else(|| obj.get("item"))
            .and_then(|v| parse_json_field(Some(v)))
            .filter(|v| !v.is_null());
        if let Some(item) = item {
            let text = ["description", "title"].iter().find_map(|key| {
                obj.get(*key)
                    .or_else(|| item.get(*key))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && !looks_like_raw_json(s))
                    .map(str::to_string)
            });
            return Some(match text {
                Some(text) => normalize_action_text(&text),
                None => "Thẻ Zalo".to_string(),
            });
        }
        return None;
    }

    for key in ["description", "title"] {
        if let Some(text) = obj.get(key).and_then(Value::as_str) {
            let text = text.trim();
            if !text.is_empty() && !looks_like_raw_json(text) {
                return Some(normalize_action_text(text));
            }
        }
    }
    None
}

pub(super) fn is_action_list(content: &str) -> bool {
    parse_jsonish(content)
        .and_then(|v| {
            v.as_object()
                .and_then(|o| o.get("action"))
                .and_then(Value::as_str)
                .map(|a| a.trim().eq_ignore_ascii_case("msginfo.actionlist"))
        })
        .unwrap_or(false)
}

/// Đọc `content` (chuỗi JSON, object hoặc chuỗi lồng JSON) thành `Value`.
pub(crate) fn parse_jsonish(raw: &str) -> Option<Value> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut value: Value = serde_json::from_str(trimmed).ok()?;
    // `content`/`params` đôi khi bị escape 2 lần (JSON string chứa JSON).
    for _ in 0..2 {
        let next = match &value {
            Value::String(s) if looks_like_json(s) => {
                serde_json::from_str::<Value>(s.trim()).ok()
            }
            _ => None,
        };
        match next {
            Some(v) => value = v,
            None => break,
        }
    }
    Some(value)
}

pub(super) fn looks_like_json(s: &str) -> bool {
    let t = s.trim();
    (t.starts_with('{') && t.ends_with('}')) || (t.starts_with('[') && t.ends_with(']'))
}

pub(super) fn parse_json_field(value: Option<&Value>) -> Option<Value> {
    match value? {
        Value::String(s) => parse_jsonish(s),
        other => Some(other.clone()),
    }
}

/// Lấy chuỗi bản địa (`vi` rồi `en`) từ object text; nhận cả chuỗi thuần.
pub(super) fn localized_text(value: &Value) -> Option<String> {
    if let Value::String(s) = value {
        let t = s.trim();
        if !t.is_empty() && !looks_like_json(t) {
            return Some(t.to_string());
        }
    }
    let obj = parse_json_field(Some(value))?;
    let obj = obj.as_object()?;
    for key in ["vi", "en"] {
        if let Some(text) = obj.get(key).and_then(Value::as_str) {
            let text = text.trim();
            if !text.is_empty() {
                return Some(text.to_string());
            }
        }
    }
    None
}

pub(super) fn push_arg(out: &mut Vec<String>, value: &Value) {
    // Luôn giữ đúng 1 slot cho mỗi entry `highLightsV2`: entry rỗng vẫn push
    // placeholder để `%2$s`, `%3$s` không bị lệch index.
    match value {
        Value::String(s) => out.push(s.trim().to_string()),
        Value::Number(n) => out.push(n.to_string()),
        Value::Object(_) => {
            let arg = ["dpn", "value", "text", "name"]
                .iter()
                .find_map(|key| value.get(*key).and_then(Value::as_str))
                .map(str::trim)
                .unwrap_or("");
            out.push(arg.to_string());
        }
        _ => out.push(String::new()),
    }
}

/// Tham số cho template action-list, theo thứ tự `%1$s`, `%2$s`, ...
pub(super) fn action_args(params: &Value) -> Vec<String> {
    let mut args = Vec::new();
    if let Some(hl) = parse_json_field(params.get("highLightsV2")) {
        if let Some(arr) = hl.as_array() {
            for item in arr {
                push_arg(&mut args, item);
            }
        }
    }
    // Chỉ fallback `args/values` khi không có highLightsV2 hữu ích (không
    // tồn tại hoặc mọi slot đều rỗng); nếu có thì giữ nguyên index.
    if args.iter().all(|a| a.trim().is_empty()) {
        args.clear();
        for key in ["args", "values"] {
            if let Some(v) = parse_json_field(params.get(key)) {
                if let Some(arr) = v.as_array() {
                    for item in arr {
                        push_arg(&mut args, item);
                    }
                }
            }
            if !args.is_empty() {
                break;
            }
        }
    }
    args
}

/// Thay `%n$s`; thiếu tham số thì bỏ placeholder (không để `%n$s` sót lại).
pub(super) fn fill_template(template: &str, args: &[String]) -> String {
    let bytes = template.as_bytes();
    let mut out = String::with_capacity(template.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let start = i + 1;
            let mut j = start;
            while j < bytes.len() && bytes[j].is_ascii_digit() {
                j += 1;
            }
            if j > start
                && j + 1 < bytes.len()
                && bytes[j] == b'$'
                && matches!(bytes[j + 1], b's' | b'S')
            {
                let n = template[start..j].parse::<usize>().unwrap_or(0);
                if n >= 1 && n <= args.len() {
                    out.push_str(&args[n - 1]);
                }
                i = j + 2;
                continue;
            }
        }
        let ch = template[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// Gộp khoảng trắng, bỏ space trước dấu câu và gộp dấu câu lặp ở cuối
/// (`gì thế ku?.` → `gì thế ku.`).
pub(super) fn normalize_action_text(text: &str) -> String {
    let mut collapsed = String::with_capacity(text.len());
    let mut pending_space = false;
    for ch in text.chars() {
        if ch.is_whitespace() {
            if !collapsed.is_empty() {
                pending_space = true;
            }
            continue;
        }
        if pending_space && !collapsed.is_empty() && !is_space_punct(ch) {
            collapsed.push(' ');
        }
        pending_space = false;
        collapsed.push(ch);
    }
    let mut chars: Vec<char> = collapsed.trim().chars().collect();
    // Gộp cặp dấu kết câu trộn (`ku?.` → `ku.`) nhưng giữ `...` và `)`/`]`.
    while chars.len() > 1 {
        let last = chars[chars.len() - 1];
        let prev = chars[chars.len() - 2];
        if matches!((prev, last), ('?' | '!', '.') | ('.', '?' | '!')) {
            chars.remove(chars.len() - 2);
        } else {
            break;
        }
    }
    chars.into_iter().collect()
}

pub(super) fn is_space_punct(ch: char) -> bool {
    matches!(ch, '.' | ',' | '!' | '?' | ':' | ';' | ')' | ']')
}

/// Các id tin bị xoá trong `content` của một bản ghi `chat.delete`
/// (hỗ trợ cả mảng, object đơn, lẫn payload lồng trong `params`/`data`/`content`).
pub(crate) fn deleted_ids_from_content(content: &str) -> Vec<String> {
    fn collect(v: &Value, out: &mut Vec<String>) {
        match v {
            Value::Array(arr) => {
                for item in arr {
                    collect(item, out);
                }
            }
            Value::Object(obj) => {
                for key in [
                    "globalDelMsgId",
                    "clientDelMsgId",
                    "globalMsgId",
                    "msgId",
                    "cliMsgId",
                    "realMsgId",
                ] {
                    let Some(value) = obj.get(key) else {
                        continue;
                    };
                    let id = match value {
                        Value::String(s) => s.trim().to_string(),
                        Value::Number(n) => n.to_string(),
                        _ => String::new(),
                    };
                    if !id.is_empty() && id != "0" && !out.contains(&id) {
                        out.push(id);
                    }
                }
                for nested in ["params", "data", "content", "msgs"] {
                    if let Some(val) = obj.get(nested) {
                        match val {
                            Value::String(s) => {
                                if let Some(parsed) = parse_jsonish(s) {
                                    collect(&parsed, out);
                                }
                            }
                            other => collect(other, out),
                        }
                    }
                }
            }
            _ => {}
        }
    }
    let Some(root) = parse_jsonish(content) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    collect(&root, &mut out);
    out
}

/// Các id tin bị thu hồi trong `content` của một bản ghi `chat.undo`
/// (object `{"globalMsgId":..., "cliMsgId":..., "deleteMsg":0}` hoặc mảng/nested `params`).
pub(crate) fn recalled_ids_from_content(content: &str) -> Vec<String> {
    fn collect(v: &Value, out: &mut Vec<String>) {
        match v {
            Value::Object(obj) => {
                for key in ["globalMsgId", "cliMsgId", "msgId", "clientMsgId", "globalDelMsgId", "clientDelMsgId"] {
                    if let Some(value) = obj.get(key) {
                        let id = match value {
                            Value::String(s) => s.trim().to_string(),
                            Value::Number(n) => n.to_string(),
                            _ => String::new(),
                        };
                        if !id.is_empty() && id != "0" && !out.contains(&id) {
                            out.push(id);
                        }
                    }
                }
                for nested in ["params", "data", "content"] {
                    if let Some(child) = obj.get(nested) {
                        match child {
                            Value::String(s) => {
                                if let Some(parsed) = parse_jsonish(s) {
                                    collect(&parsed, out);
                                }
                            }
                            _ => collect(child, out),
                        }
                    }
                }
            }
            Value::Array(arr) => {
                for item in arr {
                    collect(item, out);
                }
            }
            _ => {}
        }
    }
    let Some(root) = parse_jsonish(content) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    collect(&root, &mut out);
    out
}

/// Text cache/hiển thị cho 1 dòng `/api/group/history`.
///
/// `content` có thể là chuỗi text, object (`chat.photo`, notice action-list)
/// hoặc mảng (`chat.delete`). Object JSON trước đây bị bỏ nên notice ghim/
/// đổi tên/xoá nhóm không cache; nay giải mã như luồng 1-1.
/// Trả `None` với `chat.delete` (caller xoá target thay vì cache notice).
pub(crate) fn group_history_text(msg_type: &str, content: &Value) -> Option<String> {
    if msg_type.trim().eq_ignore_ascii_case("chat.delete") {
        return None;
    }
    let raw = match content {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    };
    let mut text = match content {
        Value::String(t) => t.clone(),
        Value::Object(o) => object_content_text(o, msg_type),
        _ => String::new(),
    };
    if should_decode_text(msg_type, &raw, &text) {
        if let Some(decoded) = decode_action_text(msg_type, &raw, &text) {
            if !decoded.trim().is_empty() {
                text = decoded;
            }
        }
    }
    if text.trim().is_empty() {
        text = media_label(msg_type).to_string();
    }
    Some(text)
}

pub(crate) fn media_label(msg_type: &str) -> &'static str {
    match msg_type {
        "chat.photo" => "[Ảnh]",
        "chat.sticker" => "[Sticker]",
        "chat.gif" => "[GIF]",
        "chat.location.new" | "chat.location" => "[Vị trí]",
        "chat.voice" | "chat.voice.msg" => "[Tin nhắn thoại]",
        "chat.video" | "chat.video.msg" => "[Video]",
        "chat.file" | "share.file" => "[Tệp]",
        "chat.doodle" => "[Hình vẽ]",
        "chat.recommended" => "[Cuộc gọi]",
        _ => "[Tin nhắn]",
    }
}
