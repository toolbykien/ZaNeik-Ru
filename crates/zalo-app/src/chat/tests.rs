use super::*;


    #[test]
    fn html_entities_and_meaningful_link_text_handle_facebook_og() {
        let raw_title = "25K l&#x1b0;&#x1ee3;t xem &#xb7; &#x1f92f; Renekton &amp; Lolchess.gg";
        assert_eq!(
            decode_basic_html_entities(raw_title),
            "25K lượt xem · 🤯 Renekton & Lolchess.gg"
        );
        assert_eq!(decode_basic_html_entities("a&#39;b&#34;c"), "a'b\"c");

        let fb_url = "https://www.facebook.com/share/r/1JB2owk2KD/?mibextid=wwXIfr";
        assert!(!is_meaningful_link_text("", fb_url));
        assert!(!is_meaningful_link_text(fb_url, fb_url));
        assert!(!is_meaningful_link_text("www.facebook.com", fb_url));
        assert!(!is_meaningful_link_text("facebook.com", fb_url));
        assert!(is_meaningful_link_text("Lolchess.gg", fb_url));

        let html = r#"<meta property="og:title" content="Lolchess.gg" /><meta property="og:image" content="https://cdn.example/img.jpg?a=1&amp;b=2" />"#;
        assert_eq!(extract_html_meta(html, "og:title").as_deref(), Some("Lolchess.gg"));
        assert_eq!(
            extract_html_meta(html, "og:image").as_deref(),
            Some("https://cdn.example/img.jpg?a=1&b=2")
        );

        // Kiểm tra lọc sạch lượt xem / cảm xúc Facebook, giữ tên page + nội dung bài viết.
        let (t1, d1) = clean_facebook_og(
            "25K lượt xem · 175 cảm xúc | 🤯 Renekton to đến mức mỗi chân chiếm một ô cờ! | Lolchess.gg".into(),
            "🤯 Renekton to đến mức mỗi chân chiếm một ô cờ!".into(),
        );
        assert_eq!(t1, "Lolchess.gg");
        assert_eq!(d1, "🤯 Renekton to đến mức mỗi chân chiếm một ô cờ!");

        let (t2, d2) = clean_facebook_og(
            "1.2M views · 45K reactions | Hướng dẫn Rust GPUI | Cộng đồng Rust VN | Facebook".into(),
            String::new(),
        );
        assert_eq!(t2, "Cộng đồng Rust VN");
        assert_eq!(d2, "Hướng dẫn Rust GPUI");
    }

    #[test]
    fn expand_alias_keys_adds_both_id_formats_without_overwriting() {
        use std::collections::HashMap;
        let global = "ABCDEFGHIJKLMNOPQRSTUVWXYZ123456"; // 32 ký tự, dạng globalId
        assert!(looks_like_global_id(global));
        let uid_to_global: HashMap<String, String> =
            HashMap::from([("111".into(), global.into()), ("222".into(), "G".repeat(32))]);
        let by_global: HashMap<String, String> = HashMap::from([(global.into(), "Sếp".into())]);
        let expanded = AppCore::expand_alias_keys(&by_global, &uid_to_global);
        assert_eq!(expanded.get(global).map(String::as_str), Some("Sếp"));
        assert_eq!(expanded.get("111").map(String::as_str), Some("Sếp"));
        let by_uid: HashMap<String, String> = HashMap::from([("222".into(), "Bạn thân".into())]);
        let expanded = AppCore::expand_alias_keys(&by_uid, &uid_to_global);
        assert_eq!(expanded.get("222").map(String::as_str), Some("Bạn thân"));
        assert_eq!(
            expanded.get(&"G".repeat(32)).map(String::as_str),
            Some("Bạn thân")
        );
        let both: HashMap<String, String> =
            HashMap::from([("111".into(), "A".into()), (global.into(), "B".into())]);
        let expanded = AppCore::expand_alias_keys(&both, &uid_to_global);
        assert_eq!(expanded.get("111").map(String::as_str), Some("A"));
        assert_eq!(expanded.get(global).map(String::as_str), Some("B"));
        assert_eq!(
            AppCore::expand_alias_keys(&by_uid, &HashMap::new()),
            by_uid
        );
    }

    #[test]
    fn send_payload_without_quote_matches_legacy_shape() {
        let p = build_send_payload("u1", "hi", 123, "imei1", None, None);
        assert_eq!(
            p,
            json!({
                "message": "hi",
                "clientId": 123,
                "imei": "imei1",
                "ttl": 0,
                "toid": "u1",
            })
        );
        assert!(p.get("quote").is_none());
        assert!(p.get("mentions").is_none());
    }

    #[test]
    fn quote_fallback_requires_a_server_rejection() {
        use zalo_core::ZaloApiError;
        let coded = |code| {
            Err(ZaloApiError::Coded {
                code,
                message: String::new(),
            })
        };
        assert!(quote_rejected(&coded(111)));
        assert!(quote_rejected(&Ok(json!({"data": {"error_code": 102}}))));
        assert!(!quote_rejected(&coded(-1)));
        assert!(!quote_rejected(&Err(ZaloApiError::Message(
            "timeout".into()
        ))));
        assert!(!quote_rejected(&Ok(json!({"msgId": "ok"}))));
    }

    #[test]
    fn build_send_route_matches_pc_bundle_endpoints_and_payloads() {
        // 1) 1-1 plain text -> /api/message/sms
        let (hk, _, path, p) = build_send_route(false, "111", "chào", 10, "im", None, None);
        assert_eq!(hk, &["chat", "chat4"]);
        assert_eq!(path, "/api/message/sms");
        assert_eq!(p["toid"], "111");

        // 2) Group plain text -> /api/group/sendmsg
        let (hk, _, path, p) = build_send_route(true, "999", "chào nhóm", 11, "im", None, None);
        assert_eq!(hk, &["group"]);
        assert_eq!(path, "/api/group/sendmsg");
        assert_eq!(p["grid"], "999");
        assert_eq!(p["visibility"], 0);

        // 3) 1-1 quote -> /api/message/quote (flat qmsg* fields)
        let q = json!({"fromUid": "222", "msgId": "333", "cliMsgId": "444", "cliMsgType": "webchat", "ts": 555, "msg": "gốc"});
        let (_, _, path, p) = build_send_route(false, "111", "trả lời", 12, "im", Some(&q), None);
        assert_eq!(path, "/api/message/quote");
        assert_eq!(p["toid"], "111");
        assert_eq!(p["qmsgOwner"], 222);
        assert_eq!(p["qmsgId"], 333);
        assert_eq!(p["qmsgCliId"], 444);
        assert_eq!(p["qmsgType"], 1);
        assert_eq!(p["qmsg"], "gốc");

        // 4) Group quote -> /api/group/quote
        let (_, _, path, p) = build_send_route(true, "999", "trả lời nhóm", 13, "im", Some(&q), None);
        assert_eq!(path, "/api/group/quote");
        assert_eq!(p["clientId"], 13);
        assert_eq!(p["grid"], "999");
        assert_eq!(p["qmsgId"], 333);

        // 5) Group mention -> /api/group/mention
        let m = json!([{"uid": "222", "pos": 0, "len": 4, "type": 0}]);
        let (_, _, path, p) = build_send_route(true, "999", "@Anh hi", 14, "im", None, Some(&m));
        assert_eq!(path, "/api/group/mention");
        assert_eq!(p["grid"], "999");
        assert!(p["mentionInfo"].is_string());
    }

    #[test]
    fn send_payload_carries_quote_and_mentions() {
        let quote = json!({"msgId": "m1", "text": "gốc"});
        let mentions = json!([{"uid": "u2", "pos": 0, "len": 3}]);
        let p = build_send_payload("u1", "hi @An", 7, "im", Some(&quote), Some(&mentions));
        assert_eq!(p["quote"], quote);
        assert_eq!(p["mentions"], mentions);
        // Base shape giữ nguyên.
        assert_eq!(p["message"], "hi @An");
        assert_eq!(p["toid"], "u1");
    }

    #[test]
    fn send_payload_ignores_null_quote() {
        let p = build_send_payload("u1", "hi", 1, "im", Some(&Value::Null), None);
        assert!(p.get("quote").is_none());
    }

    #[test]
    fn group_detection_matches_tauri() {
        assert!(is_group_thread("12345678901234567g"));
        assert!(is_group_thread("grp-123456789012345"));
        assert!(!is_group_thread("12345678901234567890"));
        assert!(!is_group_thread("12345"));
    }

    #[test]
    fn normalize_group_id_strips_prefix_and_trims() {
        assert_eq!(normalize_group_id("2000000000000000001"), "2000000000000000001");
        assert_eq!(
            normalize_group_id("group/2000000000000000001"),
            "2000000000000000001"
        );
        assert_eq!(normalize_group_id(" group/g123 "), "g123");
        assert_eq!(normalize_group_id("group/"), "");
        assert_eq!(normalize_group_id("  "), "");
        // oneone/ KHÔNG được cắt ở đây (dùng cho thread 1-1, không phải grid).
        assert_eq!(normalize_group_id("oneone/me1"), "oneone/me1");
        // Id toàn chữ số (gid thật) giữ nguyên — input của getmg-v2.
        assert_eq!(normalize_group_id("12345678901234567890"), "12345678901234567890");
    }

    #[test]
    fn missing_group_name_ids_detects_fallbacks_only() {
        let out = vec![
            // Nhóm với tên thật → không cần backfill.
            json!({"id": "g1", "name": "Dự án ZaNeik", "group": true}),
            // Nhóm fallback "Nhóm <id>" (derived registry) → cần backfill.
            json!({"id": "2000000000000000001", "name": "Nhóm 2000000000000000001", "group": true}),
            // Nhóm từ getlg thất bại tên = id → cần backfill.
            json!({"id": "g123", "name": "g123", "group": true}),
            // Nhóm không tên nào → cần backfill.
            json!({"id": "g456", "name": "", "group": true}),
            // Thread người dùng trùng tình huống tên=id → KHÔNG nhóm, bỏ qua.
            json!({"id": "u9", "name": "u9", "group": false}),
            // Nhóm trùng gid → dedupe.
            json!({"id": "2000000000000000001", "name": "Nhóm 2000000000000000001", "group": true}),
        ];
        assert_eq!(
            missing_group_name_ids(&out),
            vec![
                "2000000000000000001".to_string(),
                "g123".to_string(),
                "g456".to_string(),
            ]
        );
    }

    #[test]
    fn member_count_preview_matches_getlg_shape() {
        assert!(is_member_count_preview("0 thành viên"));
        assert!(is_member_count_preview("12 thành viên"));
        assert!(!is_member_count_preview("12 thành viên nhắn tin"));
        assert!(!is_member_count_preview("thành viên"));
        assert!(!is_member_count_preview(""));
    }

    #[test]
    fn normalize_group_info_map_matches_each_grid_key() {
        // getmg-v2 gộp: mỗi gid phải map đúng nhóm của nó.
        let raw = json!({
            "data": {
                "gridInfoMap": {
                    "2000000000000000001": {"name": "Nhóm A", "totalMember": 3},
                    "1234567890123456789": {"name": "Nhóm B", "avt": "https://avt/b.jpg"}
                }
            }
        });
        let map = normalize_group_info_map(&raw);
        assert_eq!(map.len(), 2);
        assert_eq!(
            map.get("2000000000000000001").unwrap()["name"],
            json!("Nhóm A")
        );
        assert_eq!(map.get("1234567890123456789").unwrap()["avatar"], json!("https://avt/b.jpg"));
        // Shape biến thể `groupInfoMap` (server đổi tên trường) vẫn đọc được.
        let alt = json!({
            "data": {"groupInfoMap": {"g9": {"name": "Nhóm C"}}}
        });
        let map = normalize_group_info_map(&alt);
        assert_eq!(map.get("g9").unwrap()["name"], json!("Nhóm C"));
        // Shape rác → map rỗng, không panic.
        assert!(normalize_group_info_map(&json!({"error_code": 999})).is_empty());
    }

    #[test]
    fn typing_throttle_blocks_second_call_within_4s() {
        let dir = std::env::temp_dir().join(format!(
            "zalo-app-chat-typing-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let core = crate::core::AppCore::new(dir.clone(), tx).expect("AppCore::new");
        assert!(!core.typing_throttled("t1"), "lần đầu phải qua");
        assert!(core.typing_throttled("t1"), "lần 2 trong 4s phải chặn");
        assert!(!core.typing_throttled("t2"), "thread khác không bị chặn");
        core.clear_typing("t1");
        assert!(!core.typing_throttled("t1"), "clear xong phải qua lại");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn latest_msg_id_reads_local_map() {        let dir = std::env::temp_dir().join(format!(
            "zalo-app-chat-mid-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let core = crate::core::AppCore::new(dir.clone(), tx).expect("AppCore::new");
        assert!(core.latest_msg_id("u9").is_none());
        core.db.cache_message("u9", "them", "An", "chào", 1_000, Some("m9"), Some("c9"), "chat.text", "");
        assert_eq!(core.latest_msg_id("u9").as_deref(), Some("m9"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn temp_core(tag: &str) -> (crate::core::AppCore, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "zalo-app-chat-a5-{}-{}-{}",
            tag,
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let core = crate::core::AppCore::new(dir.clone(), tx).expect("AppCore::new");
        (core, dir)
    }

    #[test]
    fn thread_delete_drops_stale_preload_after_reopen_without_dropping_new_message() {
        let (core, dir) = temp_core("delete-preload");
        let account = "1001";
        let tid = "2001";
        let replay = |core: &AppCore, mid: &str, cid: &str, text: &str| {
            let guard = core.session_guard_for_uid(account.into());
            ingest_preload_messages_blocking(
                core,
                &guard,
                account,
                &Default::default(),
                vec![(
                    json!({
                        "uidFrom": tid,
                        "idTo": account,
                        "msgId": mid,
                        "cliMsgId": cid,
                        "msgType": "webchat",
                        "content": text,
                        "ts": 1000,
                        "paramsExt": {"countUnread": 1},
                    }),
                    false,
                    false,
                )],
            )
            .expect("fixture session is current")
        };
        core.db.switch_account(&dir, account).unwrap();
        assert!(replay(&core, "100", "c100", "old").1.contains_key(tid));
        let cutoff = core.db.thread_delete_cutoff(tid).unwrap();
        core.db
            .delete_thread_local(tid, cutoff, core.db.current_db_gen())
            .unwrap();
        drop(core);

        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let core = AppCore::new(dir.clone(), tx).unwrap();
        core.db.switch_account(&dir, account).unwrap();
        assert!(!core.db.is_message_deleted("2002", Some("100"), Some("c100"), 1000));
        let old = replay(&core, "100", "c100", "old");
        assert!(!old.0.contains(tid) && !old.1.contains_key(tid) && !old.4);
        assert!(core.db.conversations().iter().all(|c| c.id != tid));
        assert!(core.db.history(tid, None, None, 10).unwrap().is_empty());

        let fresh = replay(&core, "101", "c101", "new");
        assert!(fresh.0.contains(tid) && fresh.1.contains_key(tid));
        let old_again = replay(&core, "100", "c100", "old");
        assert!(!old_again.0.contains(tid) && !old_again.1.contains_key(tid) && !old_again.4);
        let history = core.db.history(tid, None, None, 10).unwrap();
        assert_eq!(history.len(), 1);
        assert_eq!(history[0]["msgId"], "101");
        let conv = core
            .db
            .conversations()
            .into_iter()
            .find(|c| c.id == tid)
            .unwrap();
        assert_eq!(conv.last_msg_id, "101");

        drop(core);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn reaction_code_maps_ui_emoji() {
        assert_eq!(reaction_code("❤"), ("/-heart", 5));
        assert_eq!(reaction_code("👍"), ("/-strong", 3));
        assert_eq!(reaction_code("😂"), (":')", 7));
        assert_eq!(reaction_code("😮"), (":o", 32));
        assert_eq!(reaction_code("lạ"), ("/-heart", 5));
        assert_eq!(reaction_code(""), ("", -1));
        assert_eq!(reaction_code("/-beer"), ("/-beer", 99));
        assert_eq!(reaction_code("/-rose"), ("/-rose", 120));
        assert_eq!(reaction_code("/-ok"), ("/-ok", 68));
        assert_eq!(reaction_code(":-*"), (":-*", 8));
        assert_eq!(reaction_code(";xx"), (";xx", 29));
        // num_or_str giữ số nguyên khi parse được.
        assert_eq!(num_or_str("123"), json!(123));
        assert_eq!(num_or_str("m1"), json!("m1"));
    }

    #[test]
    fn reaction_code_sad_variants_map_to_canonical() {
        assert_eq!(reaction_code("😢"), (":-(( ", 2));
        assert_eq!(reaction_code(":-("), (":-(( ", 2));
        // Picker gửi mã không space cuối.
        assert_eq!(reaction_code(concat!(":-", "(", "(")), (":-(( ", 2));
        // Mã biểu tượng chuẩn từ máy chủ có khoảng trắng ở cuối.
        assert_eq!(reaction_code(":-(( "), (":-(( ", 2));
        assert_eq!(reaction_code(":-((("), (":-(( ", 2));
    }

    #[test]
    fn pin_topic_msg_type_is_numeric() {
        // `topic.params.msg_type` của web là số: text = 1.
        assert_eq!(msg_type_num(""), 1);
        assert_eq!(msg_type_num("text"), 1);
        assert_eq!(msg_type_num("webchat"), 1);
        assert_eq!(msg_type_num("2"), 2);
        assert_eq!(msg_type_num("chat.photo"), 32);
        assert_eq!(msg_type_num("chat.video.msg"), 44);
        assert_eq!(msg_type_num("share.file"), 46);
        assert_eq!(msg_type_num("unknown.custom"), 1);
    }

    #[test]
    fn decode_action_text_pin_unpin_and_reminder() {
        // Fixture pin thật (rút gọn uid): params là JSON string lồng.
        let pin = json!({
            "action": "msginfo.actionlist",
            "description": "",
            "href": "",
            "params": json!({
                "msg": {
                    "vi": "%1$s đã ghim tin nhắn %2$s.",
                    "en": "%1$s pinned %2$s."
                },
                "highLightsV2": [
                    {"uid": 636, "dpn": "Dô La"},
                    {"uid": 777, "dpn": "gì thế ku?"}
                ]
            }).to_string()
        })
        .to_string();
        assert_eq!(
            decode_action_text("webchat", &pin, "[Tin nhắn]").as_deref(),
            Some("Dô La đã ghim tin nhắn gì thế ku.")
        );

        // Fixture unpin: params là object (không bị escape).
        let unpin = json!({
            "action": "msginfo.actionlist",
            "params": {
                "msg": {"vi": "%1$s đã bỏ ghim tin nhắn %2$s."},
                "highLightsV2": [{"dpn": "An"}, {"dpn": "nhé"}]
            }
        })
        .to_string();
        assert_eq!(
            decode_action_text("chat.list.action", &unpin, "[Tin nhắn]").as_deref(),
            Some("An đã bỏ ghim tin nhắn nhé.")
        );

        // Nhắc hẹn: 3 tham số.
        let reminder = json!({
            "action": "msginfo.actionlist",
            "params": {
                "msg": {"vi": "%1$s tạo nhắc hẹn mới %2$s - %3$s."},
                "highLightsV2": [{"dpn": "An"}, {"dpn": "Họp"}, {"dpn": "9:00"}]
            }
        })
        .to_string();
        assert_eq!(
            decode_action_text("webchat", &reminder, "[Tin nhắn]").as_deref(),
            Some("An tạo nhắc hẹn mới Họp - 9:00.")
        );
    }

    #[test]
    fn decode_action_text_missing_arg_leaves_no_placeholder() {
        let content = json!({
            "action": "msginfo.actionlist",
            "params": {
                "msg": {"vi": "%1$s đã ghim tin nhắn %2$s."},
                "highLightsV2": [{"dpn": "An"}]
            }
        })
        .to_string();
        let text = decode_action_text("webchat", &content, "[Tin nhắn]")
            .expect("vẫn decode được phần còn lại");
        assert_eq!(text, "An đã ghim tin nhắn.");
        assert!(!text.contains('%'), "còn placeholder: {text}");
    }

    #[test]
    fn decode_action_text_keeps_highlight_indexes_and_skips_empty_entries() {
        // Entry rỗng đầu tiên vẫn chiếm slot %1$s để %2$s lấy đúng "B".
        let content = json!({
            "action": "msginfo.actionlist",
            "params": {
                "msg": {"vi": "%2$s"},
                "highLightsV2": [{}, {"dpn": "B"}]
            }
        })
        .to_string();
        assert_eq!(
            decode_action_text("webchat", &content, "[Tin nhắn]").as_deref(),
            Some("B")
        );

        // highLightsV2 rỗng/hết sạch → fallback args.
        let fallback = json!({
            "action": "msginfo.actionlist",
            "params": {
                "msg": {"vi": "%2$s"},
                "highLightsV2": [{}],
                "args": ["A", "B"]
            }
        })
        .to_string();
        assert_eq!(
            decode_action_text("webchat", &fallback, "[Tin nhắn]").as_deref(),
            Some("B")
        );
    }

    #[test]
    fn decode_action_text_webcontent_zinstant_item() {
        // Row zinstant thật: params.item, không có customMsg.
        let zinstant = json!({
            "params": {
                "item": {"zinstantdata_id": "1", "data_url": "https://x", "type": 1}
            }
        })
        .to_string();
        assert_eq!(
            decode_action_text("chat.webcontent", &zinstant, "[Tin nhắn]").as_deref(),
            Some("Thẻ Zalo")
        );
        assert_eq!(
            decode_action_text("chat.webcontent.v2", &zinstant, "[Tin nhắn]").as_deref(),
            Some("Thẻ Zalo")
        );

        // Có description/title thì dùng thay vì nhãn chung.
        let titled = json!({
            "description": "Thiệp mời sinh nhật",
            "params": {"item": {"type": 1}}
        })
        .to_string();
        assert_eq!(
            decode_action_text("chat.webcontent", &titled, "[Tin nhắn]").as_deref(),
            Some("Thiệp mời sinh nhật")
        );
    }

    #[test]
    fn group_history_text_decodes_object_content_and_delete() {
        // Content object (không phải string) vẫn decode notice ghim.
        let pin = json!({
            "action": "msginfo.actionlist",
            "params": {
                "msg": {"vi": "%1$s đã ghim tin nhắn %2$s."},
                "highLightsV2": [{"dpn": "Dô La"}, {"dpn": "gì thế ku?"}]
            }
        });
        assert_eq!(
            group_history_text("webchat", &pin).as_deref(),
            Some("Dô La đã ghim tin nhắn gì thế ku.")
        );
        // Ảnh object: lấy description, thiếu thì nhãn media (không "[Tin nhắn]").
        assert_eq!(
            group_history_text("chat.photo", &json!({"description": "ảnh đẹp"}))
                .as_deref(),
            Some("ảnh đẹp")
        );
        assert_eq!(
            group_history_text("chat.photo", &json!({"href": "https://x"})).as_deref(),
            Some("[Ảnh]")
        );
        // chat.delete → None để caller xoá target thay vì cache notice.
        assert_eq!(group_history_text("chat.delete", &json!([])), None);
    }

    #[test]
    fn decode_action_text_webcontent_and_garbage_fallback() {
        let web = json!({
            "params": json!({
                "customMsg": {"msg": {"vi": "Minh Anh đã đồng ý kết bạn"}}
            }).to_string()
        })
        .to_string();
        assert_eq!(
            decode_action_text("chat.webcontent", &web, "[Tin nhắn]").as_deref(),
            Some("Minh Anh đã đồng ý kết bạn")
        );

        // Rác/None → fallback nguyên văn.
        assert_eq!(
            decode_action_text("webchat", "không phải json", "[Tin nhắn]").as_deref(),
            Some("[Tin nhắn]")
        );
        assert_eq!(
            decode_action_text("webchat", "", "gốc").as_deref(),
            Some("gốc")
        );
        // Action-list thiếu template → None để caller dùng fallback.
        let no_template = json!({"action": "msginfo.actionlist", "params": {}}).to_string();
        assert_eq!(decode_action_text("webchat", &no_template, "[Tin nhắn]"), None);
    }

    #[test]
    fn deleted_ids_content_reads_both_global_and_client_id() {
        let content = r#"[{"actionType":0,"clientDelMsgId":987654321,"globalDelMsgId":8434473835257,"type":1,"uidFrom":1,"uidTo":2}]"#;
        let ids = deleted_ids_from_content(content);
        assert!(ids.contains(&"8434473835257".to_string()));
        assert!(ids.contains(&"987654321".to_string()));
        // Content rác không panic.
        assert!(deleted_ids_from_content("rác").is_empty());
    }

    #[tokio::test]
    async fn a5_methods_require_login() {
        let (core, dir) = temp_core("login");
        // Chưa login → lỗi đăng nhập (không chạm mạng).
        let e = core.send_reaction("t", "1", "2", "❤").await.unwrap_err();
        assert!(e.contains("đăng nhập"), "unexpected: {e}");
        let e = core.recall_message("t", "1", "2").await.unwrap_err();
        assert!(e.contains("đăng nhập"), "unexpected: {e}");
        let e = core.delete_message("t", "1", "2", "", true).await.unwrap_err();
        assert!(e.contains("đăng nhập"), "unexpected: {e}");
        let e = core
            .forward_message("t", &json!({"text": "x"}), &["u2".to_string()], "", None)
            .await
            .unwrap_err();
        assert!(e.contains("đăng nhập"), "unexpected: {e}");
        let e = core
            .pin_message("t", "1", "2", "", "An", "chào", "text", "", 2, 1)
            .await
            .unwrap_err();
        assert!(e.contains("đăng nhập"), "unexpected: {e}");
        let e = core.toggle_star("t", 1, "x").unwrap_err();
        assert!(e.contains("không tìm thấy"), "unexpected: {e}");
        let e = core.reminder_create("t", "nhắc", 0, "").await.unwrap_err();
        assert!(e.contains("đăng nhập"), "unexpected: {e}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    // -----------------------------------------------------------------------
    // threads() merge: registry sync + hidden + OA + dedupe + preview DB
    // -----------------------------------------------------------------------

    fn temp_db(tag: &str) -> (crate::db::Db, std::path::PathBuf) {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "zaneik-merge-{tag}-{}-{n}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let db = crate::db::Db::open(&dir).expect("open db");
        (db, dir)
    }

    fn reg_row(id: &str, name: &str, conv_type: &str) -> crate::db::ConversationRow {
        crate::db::ConversationRow {
            id: id.to_string(),
            name: name.to_string(),
            conv_type: conv_type.to_string(),
            ..Default::default()
        }
    }

    #[test]
    fn merge_applies_persisted_group_identity_member_and_avatar() {
        // Nhóm chỉ biết từ nguồn phụ (preload isGroup / sync conv_type=2):
        // registry hội thoại phải giữ tên/avatar/sĩ số đã persist qua
        // getlg/v3 + getmg-v2, `threads()` render đúng ngay từ lượt đầu.
        let (db, dir) = temp_db("group-identity");
        db.remember_group("2000000000000000001", "Dự án ZaNeik", "https://avt/z.png", 7);
        db.update_conversation_last(
            "2000000000000000001",
            "group",
            "họp lúc 9h",
            "webchat",
            12_000,
            "m1",
            "c1",
        );
        let registry = db.conversations();
        let mut out: Vec<Value> = Vec::new();
        merge_thread_sources(
            &mut out,
            &Default::default(),
            &Default::default(),
            &Default::default(),
            &registry,
            &db,
            "me1",
            &Default::default(),
            &db.group_ids(),
        );
        let t = out
            .iter()
            .find(|t| t["id"] == "2000000000000000001")
            .expect("nhóm phải hiện trong threads");
        assert_eq!(t["group"], true);
        assert_eq!(t["name"], "Dự án ZaNeik");
        assert_eq!(t["avatar"], "https://avt/z.png");
        assert_eq!(t["member"], 7);
        assert_eq!(t["last"], "họp lúc 9h");
        // Không còn là fallback tên → enrich_missing_group_names bỏ qua.
        assert!(!missing_group_name_ids(&out).contains(&"2000000000000000001".to_string()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn merge_materializes_local_only_synced_threads() {        let (db, dir) = temp_db("local-only");
        let mut r = reg_row("1100000123", "Người Lạ", "user");
        r.last_text = "Chào bạn".into();
        r.last_ts = 9_000;
        let registry = vec![r.clone()];
        let mut out = vec![json!({"id": "u1", "name": "An", "last": "", "avatar": ""})];
        merge_thread_sources(
            &mut out,
            &Default::default(),
            &Default::default(),
            &Default::default(),
            &registry,
            &db,
            "me1",
            &Default::default(),
            &Default::default(),
        );
        assert_eq!(out.len(), 2, "thread chỉ có trong registry phải hiện");
        let t = out.iter().find(|t| t["id"] == "1100000123").expect("thread sync");
        assert_eq!(t["name"], "Người Lạ");
        assert_eq!(t["last"], "Chào bạn");
        assert_eq!(t["lastTs"], 9_000);
        assert_eq!(t["derived"], true);
        assert_eq!(t["hidden"], false, "mọi dòng đều có khoá hidden");
        assert_eq!(out[0]["hidden"], false, "bạn bè API cũng có hidden");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn merge_keeps_hidden_conversations_and_overlays_flags() {
        let (db, dir) = temp_db("hidden");
        let mut hidden_row = reg_row("u9", "Bạn Ẩn", "user");
        hidden_row.hidden = true;
        hidden_row.muted = true;
        let mut oa_row = reg_row("u1", "An", "oa");
        oa_row.last_text = "Tin qua registry".into();
        oa_row.last_ts = 800;
        let registry = vec![oa_row.clone(), hidden_row.clone()];

        // Registry phải persist thực sự qua Db (không chỉ in-memory).
        db.remember_conversation("u1", "An", "", "oa");
        db.update_conversation_last("u1", "oa", "Tin qua registry", "webchat", 800, "m1", "");
        db.remember_conversation("u9", "Bạn Ẩn", "", "user");
        db.set_conversation_flags("u9", Some(true), Some(true), None, None);
        let loaded = db.conversations();
        assert_eq!(loaded.len(), 2, "registry persist qua cùng connection");

        // Bạn API: server không trả tin cuối (thread ẩn bị get-last-msgs bỏ).
        let mut out = vec![
            json!({"id": "u1", "name": "An", "last": "", "avatar": "", "oa": false}),
            json!({"id": "uX", "name": "Không liên quan", "last": "", "avatar": ""}),
        ];
        merge_thread_sources(
            &mut out,
            &Default::default(),
            &Default::default(),
            &Default::default(),
            &registry,
            &db,
            "me1",
            &Default::default(),
            &Default::default(),
        );
        let u1 = out.iter().find(|t| t["id"] == "u1").expect("u1");
        assert_eq!(u1["oa"], true, "registry conv_type=oa nâng cấp bạn thường");
        assert_eq!(u1["last"], "Tin qua registry");
        assert_eq!(u1["lastTs"], 800);
        assert_eq!(u1["hidden"], false);
        // Thread ẩn: không bị lọc, trả về kèm hidden=true.
        let u9 = out.iter().find(|t| t["id"] == "u9").expect("hidden thread");
        assert_eq!(u9["hidden"], true);
        assert_eq!(u9["muted"], true);
        assert_eq!(u9["name"], "Bạn Ẩn");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn merge_dedupes_and_fills_names_for_fallback_ids() {
        let (db, dir) = temp_db("dedupe");
        // Bạn API không có tên thật (name == id) — registry nhớ tên.
        let mut out = vec![json!({"id": "u2", "name": "u2", "last": "", "avatar": ""})];
        let registry = vec![reg_row("u2", "Bình", "user")];
        let mut last = std::collections::HashMap::new();
        // id trùng cũng nằm trong last_by_thread → không được nhân đôi.
        last.insert("u2".to_string(), ("xin".to_string(), 500i64, 0i64));
        merge_thread_sources(
            &mut out,
            &last,
            &Default::default(),
            &Default::default(),
            &registry,
            &db,
            "me1",
            &Default::default(),
            &Default::default(),
        );
        assert_eq!(out.len(), 1, "dedupe theo id, không nhân đôi");
        assert_eq!(out[0]["name"], "Bình");
        // Tên từ API có trước, không bị registry đè.
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn merge_numeric_group_ids_stay_groups_and_named() {
        let (db, dir) = temp_db("group");
        let gid = "2000000000000000001";
        // Heuristic is_group_thread fail trên id toàn số → registry + group_ids cứu.
        assert!(!is_group_thread(gid));
        let mut group_ids = std::collections::HashSet::new();
        group_ids.insert(gid.to_string());
        let mut r = reg_row(gid, "", "group");
        r.last_text = "Tin nhóm".into();
        r.last_ts = 1_200;
        let mut names = std::collections::HashMap::new();
        names.insert(gid.to_string(), "Nhóm Dev".to_string());
        let mut out: Vec<Value> = Vec::new();
        let mut last = std::collections::HashMap::new();
        last.insert(gid.to_string(), ("Tin nhóm".to_string(), 1_200i64, 2i64));
        merge_thread_sources(
            &mut out,
            &last,
            &Default::default(),
            &Default::default(),
            &[r],
            &db,
            "me1",
            &names,
            &group_ids,
        );
        assert_eq!(out.len(), 1);
        assert_eq!(out[0]["id"], gid, "id số không bị biến dạng");
        assert_eq!(out[0]["group"], true);
        assert_eq!(out[0]["name"], "Nhóm Dev", "DB nhớ tên nhóm → không fallback");
        assert_eq!(out[0]["last"], "Tin nhóm");
        assert_eq!(out[0]["unread"], 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn merge_does_not_double_count_server_hint_and_registry() {
        let (db, dir) = temp_db("dup-unread");
        // Registry đã đếm 5 (tin realtime). Server `paramsExt.countUnread`=2
        // cho tin cuối. Không mốc đọc → MAX(5, 2) = 5, KHÔNG được 7 (cộng dồn).
        let mut r = reg_row("u1", "An", "user");
        r.unread = 5;
        r.last_ts = 2_000;
        let mut out: Vec<Value> = Vec::new();
        let mut last = std::collections::HashMap::new();
        last.insert("u1".to_string(), ("xin".to_string(), 2_000i64, 2i64));
        merge_thread_sources(
            &mut out,
            &last,
            &Default::default(),
            &Default::default(),
            &[r],
            &db,
            "me1",
            &Default::default(),
            &Default::default(),
        );
        assert_eq!(out.len(), 1);
        assert_eq!(
            out[0]["unread"], 5,
            "server hint + registry phải lấy MAX, không cộng (đếm kép)"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn merge_watermark_clears_stale_unread() {
        let (db, dir) = temp_db("stale");
        // Registry còn sót 7 "ghost" (đọc trên điện thoại, app không hay biết).
        let mut r = reg_row("u2", "Bình", "user");
        r.unread = 7;
        r.last_ts = 9_000;
        r.last_msg_id = "9000".into();
        // Cache có đủ tin của thread; server trả mốc đọc = chính tin cuối
        // (`clearUnreads` {idTo:"u2", lastMsgId:"9000"}) → hết unread.
        db.cache_message("u2", "them", "Bình", "tin cuối", 9_000, Some("9000"), None, "webchat", "");
        db.update_conversation_last("u2", "user", "tin cuối", "webchat", 9_000, "9000", "");
        let mut out: Vec<Value> = Vec::new();
        let mut watermarks = std::collections::HashMap::new();
        watermarks.insert("u2".to_string(), "9000".to_string());
        merge_thread_sources(
            &mut out,
            &Default::default(),
            &Default::default(),
            &watermarks,
            &[r],
            &db,
            "me1",
            &Default::default(),
            &Default::default(),
        );
        assert_eq!(
            out[0]["unread"], 0,
            "mốc đọc server phủ tin cuối → xoá số đếm stale"
        );
        // Ghi ngược registry: lần refresh sau (hoặc restart) cũng 0.
        let row = db
            .conversations()
            .into_iter()
            .find(|x| x.id == "u2")
            .expect("registry");
        assert_eq!(row.unread, 0, "số stale phải được persist về 0");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn merge_watermark_counts_unread_from_cache() {
        let (db, dir) = temp_db("watermark-count");
        // Thread chưa từng đọc ở máy này (last_seen_ts=0). Điện thoại đã đọc
        // đến mốc "3000" — các tin sau mốc là chưa đọc thật sự.
        db.cache_message("u3", "them", "Cường", "tin 1", 1_000, Some("1000"), None, "webchat", "");
        db.cache_message("u3", "them", "Cường", "tin 2", 2_000, Some("2000"), None, "webchat", "");
        db.cache_message("u3", "them", "Cường", "mốc đã đọc", 3_000, Some("3000"), None, "webchat", "");
        db.cache_message("u3", "them", "Cường", "tin mới 1", 4_000, Some("4000"), None, "webchat", "");
        db.cache_message("u3", "them", "Cường", "tin mới 2", 5_000, Some("5000"), None, "webchat", "");
        // Notice xoá sau mốc không được tính vào unread.
        let del = r#"[{"globalDelMsgId":"5000","clientDelMsgId":0}]"#;
        db.cache_message("u3", "them", "Cường", "[Tin nhắn]", 6_000, Some("6000"), None, "chat.delete", del);
        db.update_conversation_last("u3", "user", "", "", 6_000, "6000", "");
        let r = reg_row("u3", "Cường", "user");
        let mut out: Vec<Value> = Vec::new();
        let mut watermarks = std::collections::HashMap::new();
        watermarks.insert("u3".to_string(), "3000".to_string());
        let mut unread_set = std::collections::HashSet::new();
        unread_set.insert("u3".to_string());
        merge_thread_sources(
            &mut out,
            &Default::default(),
            &unread_set,
            &watermarks,
            &[r],
            &db,
            "me1",
            &Default::default(),
            &Default::default(),
        );
        assert_eq!(
            out[0]["unread"], 1,
            "đếm tin `them` sau mốc đọc từ cache; notice xoá/tin dưới mốc bị loại"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn merge_hidden_thread_stays_hidden_even_with_unread() {
        let (db, dir) = temp_db("hidden-unread");
        let mut hidden_row = reg_row("u7", "Bạn Ẩn", "user");
        hidden_row.hidden = true;
        hidden_row.unread = 3;
        hidden_row.last_ts = 5_000;
        let registry = vec![hidden_row];
        db.remember_conversation("u7", "Bạn Ẩn", "", "user");
        db.set_conversation_flags("u7", Some(true), None, None, Some(3));
        let mut out = vec![json!({"id": "u7", "name": "u7", "last": "", "avatar": ""})];
        merge_thread_sources(
            &mut out,
            &Default::default(),
            &Default::default(),
            &Default::default(),
            &registry,
            &db,
            "me1",
            &Default::default(),
            &Default::default(),
        );
        let t = out.iter().find(|t| t["id"] == "u7").expect("hidden thread");
        assert_eq!(t["hidden"], true, "thread ẩn có tin chưa đọc vẫn phải ẩn");
        assert_eq!(t["unread"], 3, "ẩn chỉ đổi thứ tự/hiện diện, không xoá đếm");
        assert_eq!(t["muted"].as_bool().unwrap_or(false), false);
        assert_eq!(t["name"], "Bạn Ẩn");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn merge_local_read_state_wins_over_stale_server_hint() {
        let (db, dir) = temp_db("local-read");
        // Người dùng vừa mở thread ở máy này (mốc đọc phủ tin cuối); get-last-
        // msgs chạy trước mark_seen nên còn gợi ý countUnread=1 → không được
        // phục hồi badge ngay sau khi mở.
        let mut r = reg_row("u4", "Dũng", "user");
        r.last_ts = 4_000;
        r.last_msg_id = "4000".into();
        r.last_seen_ts = 4_000;
        db.remember_conversation("u4", "Dũng", "", "user");
        db.mark_thread_read("u4");
        let mut out: Vec<Value> = Vec::new();
        let mut last = std::collections::HashMap::new();
        last.insert("u4".to_string(), ("chào".to_string(), 4_000i64, 1i64));
        let mut unread_set = std::collections::HashSet::new();
        unread_set.insert("u4".to_string());
        merge_thread_sources(
            &mut out,
            &last,
            &unread_set,
            &Default::default(),
            &[r],
            &db,
            "me1",
            &Default::default(),
            &Default::default(),
        );
        assert_eq!(
            out[0]["unread"], 0,
            "đã mở/xem thread ở máy này thì hint stale của server không đè"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn merge_preview_excludes_chat_delete_rows() {
        let (db, dir) = temp_db("preview");
        // DB: tin visible ts 1000, tin bị xoá ts 1500 (notice xoá nhắm vào nó),
        // notice chat.delete ts 3000 — preview phải là "tin visible", không
        // phải notice "[Tin nhắn]" hay tin đã bị xoá.
        assert!(db.cache_message("u8", "them", "A", "tin visible", 1_000, Some("m1"), Some("c1"), "webchat", ""));
        assert!(db.cache_message("u8", "them", "A", "tin bị xoá", 1_500, Some("m2"), Some("c2"), "webchat", ""));
        let del_content = r#"[{"globalDelMsgId":"m2","clientDelMsgId":0}]"#;
        assert!(db.cache_message("u8", "them", "A", "[Tin nhắn]", 3_000, Some("m3"), Some("c3"), "chat.delete", del_content));
        // Registry rỗng preview → merge phải suy từ SQLite (`latest_preview`).
        let r = reg_row("u8", "Bạn Tám", "user");
        let mut out: Vec<Value> = Vec::new();
        merge_thread_sources(
            &mut out,
            &Default::default(),
            &Default::default(),
            &Default::default(),
            &[r],
            &db,
            "me1",
            &Default::default(),
            &Default::default(),
        );
        let t = out.iter().find(|t| t["id"] == "u8").expect("u8");
        assert_eq!(t["last"], "tin visible", "bỏ notice chat.delete + tin đã xoá");
        assert_ne!(t["last"], "[Tin nhắn]");
        assert_eq!(t["lastTs"], 1_000);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cloud_thread_named_from_registry_type() {
        let (db, dir) = temp_db("cloud");
        let mut r = reg_row("me1", "", "cloud");
        r.last_text = "ghi chú".into();
        r.last_ts = 700;
        let mut out: Vec<Value> = Vec::new();
        merge_thread_sources(
            &mut out,
            &Default::default(),
            &Default::default(),
            &Default::default(),
            &[r],
            &db,
            "me1",
            &Default::default(),
            &Default::default(),
        );
        assert_eq!(out.len(), 1);
        assert_eq!(out[0]["name"], "Cloud của tôi");
        assert_eq!(out[0]["cloud"], true);
        assert_eq!(out[0]["last"], "ghi chú");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn friend_and_content_oa_detection_avoids_false_positives() {
        // ftype != 0 — tín hiệu danh bạ (hành vi cũ vẫn đúng).
        assert!(friend_is_oa(&json!({"type": 3}), "An", 3));
        // Cờ official tường minh trên metadata.
        assert!(friend_is_oa(&json!({"type": 0, "isOfficial": true}), "An", 0));
        assert!(friend_is_oa(&json!({"type": 0, "oaInfo": {"id": 1}}), "An", 0));
        // Tên đặc trưng "OA ...".
        assert!(friend_is_oa(&json!({"type": 0}), "OA Shopee", 0));
        assert!(friend_is_oa(&json!({"type": 0}), "Tài khoản chính thức ABC", 0));
        // Dương tính giả phải bị chặn.
        assert!(!friend_is_oa(&json!({"type": 0}), "Bảo Oanh", 0));
        assert!(!friend_is_oa(&json!({"type": 0, "isOfficial": false}), "An", 0));
        assert!(!friend_is_oa(&json!({"type": 0, "oaInfo": {}}), "An", 0));
        assert!(!friend_is_oa(&json!({}), "", 0));

        // Payload tin: chỉ card webcontent/ZInstant có trường OA mới tính.
        assert!(content_hints_oa("chat.webcontent", r#"{"oaId":"123","href":"x"}"#));
        assert!(content_hints_oa("chat.webcontent.v2", "https://oa.zalo.me/abc"));
        assert!(content_hints_oa("webchat", r#"{"zinstantData":{"bizId":"9"}}"#));
        // Webchat thường chứa "oaId" như một substring lạc (vd "loadAll") —
        // không phải card thì bỏ qua.
        assert!(!content_hints_oa("webchat", "tải loadAll nhé"));
        assert!(!content_hints_oa("chat.photo", r#"{"oaId":1}"#));
    }

#[cfg(test)]
mod group_info_tests {
    use super::normalize_group_info;
    use serde_json::json;

    #[test]
    fn normalizes_members_and_puts_admins_first() {
        let raw = json!({
            "data": {
                "gridInfoMap": {
                    "123": {
                        "name": "Nhóm thử",
                        "avt": "https://example.test/g.jpg",
                        "totalMember": 3,
                        "creatorId": "u1",
                        "adminIds": ["u1"],
                        "members": [
                            {"id": "u2", "dName": "Bình", "avatar": "a2"},
                            {"id": "u1", "dName": "An", "avatar": "a1"},
                            {"id": "u3"}
                        ]
                    }
                }
            }
        });
        let out = normalize_group_info(&raw, "123");
        assert_eq!(out["name"], "Nhóm thử");
        assert_eq!(out["total"], 3);
        let members = out["members"].as_array().unwrap();
        assert_eq!(members.len(), 3);
        assert_eq!(members[0]["uid"], "u1");
        assert_eq!(members[0]["admin"], true);
        assert_eq!(members[1]["admin"], false);
        assert_eq!(members[2]["name"], "u3");
    }

    #[test]
    fn falls_back_when_grid_key_differs() {
        let raw = json!({
            "data": {"gridInfoMap": {"999": {"name": "Khác", "members": []}}}
        });
        let out = normalize_group_info(&raw, "123");
        assert_eq!(out["name"], "Khác");
        assert_eq!(out["id"], "123");
        assert!(out["members"].as_array().unwrap().is_empty());
    }

    #[test]
    fn normalize_group_info_extracts_creator_admins_setting_and_member_avatars() {
        let raw = json!({
            "data": {
                "gridInfoMap": {
                    "g55": {
                        "name": "Nhóm Cài Đặt",
                        "avt": "",
                        "totalMember": 5,
                        "creatorId": "u1",
                        "adminIds": ["u1", "u2"],
                        "setting": {
                            "blockName": 1,
                            "signAdminMsg": 1,
                            "setTopicOnly": 0,
                            "enableMsgHistory": 1,
                            "lockCreatePost": true,
                            "lockCreatePoll": 0,
                            "lockSendMsg": 1,
                            "joinAppr": 1,
                            "addMemberOnly": 0,
                            "bannFeature": 0,
                            "dirtyMedia": 1,
                            "banDuration": 24
                        },
                        "linkDetail": { "enabled": 1 },
                        "currentMems": [
                            {"id": "u1", "dName": "A", "avatar": "https://avt/1.jpg"},
                            {"id": "u2", "dName": "B", "avatar": "https://avt/default"},
                            {"id": "u3", "dName": "C", "avatar": "https://avt/2.jpg"},
                            {"id": "u4", "dName": "D", "avatar": "https://avt/3.jpg"},
                            {"id": "u5", "dName": "E", "avatar": "https://avt/4.jpg"},
                            {"id": "u6", "dName": "F", "avatar": "https://avt/5.jpg"}
                        ]
                    }
                }
            }
        });
        let out = normalize_group_info(&raw, "g55");
        assert_eq!(out["creator_id"], "u1");
        assert_eq!(out["admin_ids"], json!(["u1", "u2"]));
        assert_eq!(out["setting"]["blockName"], true);
        assert_eq!(out["setting"]["signAdminMsg"], true);
        assert_eq!(out["setting"]["setTopicOnly"], false);
        assert_eq!(out["setting"]["enableMsgHistory"], true);
        assert_eq!(out["setting"]["lockCreatePost"], true);
        assert_eq!(out["setting"]["lockCreatePoll"], false);
        assert_eq!(out["setting"]["lockSendMsg"], true);
        assert_eq!(out["setting"]["joinAppr"], true);
        assert_eq!(out["setting"]["addMemberOnly"], false);
        assert_eq!(out["setting"]["enableLink"], true);
        assert_eq!(out["setting"]["dirtyMedia"], true);
        assert_eq!(out["setting"]["banDuration"], 24);
        assert_eq!(
            out["member_avatars"],
            json!([
                "https://avt/1.jpg",
                "https://avt/2.jpg",
                "https://avt/3.jpg",
                "https://avt/4.jpg"
            ])
        );
    }

    #[test]
    fn build_group_setting_params_merges_single_toggle_without_clobbering() {
        let current = json!({
            "blockName": true,
            "signAdminMsg": true,
            "addMemberOnly": false,
            "setTopicOnly": true,
            "enableMsgHistory": true,
            "lockCreatePost": false,
            "lockCreatePoll": true,
            "joinAppr": true,
            "lockSendMsg": false,
            "bannFeature": false,
            "dirtyMedia": true,
            "banDuration": 12
        });
        let patch = json!({
            "lockSendMsg": true
        });
        let params = super::build_group_setting_params("g77", &current, &patch);
        assert_eq!(params["grid"], "g77");
        assert_eq!(params["lockSendMsg"], 1);
        assert_eq!(params["blockName"], 1);
        assert_eq!(params["signAdminMsg"], 1);
        assert_eq!(params["addMemberOnly"], 0);
        assert_eq!(params["setTopicOnly"], 1);
        assert_eq!(params["enableMsgHistory"], 1);
        assert_eq!(params["lockCreatePost"], 0);
        assert_eq!(params["lockCreatePoll"], 1);
        assert_eq!(params["joinAppr"], 1);
        assert_eq!(params["dirtyMedia"], 1);
        assert_eq!(params["banDuration"], 12);
    }

    #[test]
    fn collect_getlg_groups_leaves_last_empty_and_extracts_member_avatars() {
        let dir = std::env::temp_dir().join(format!(
            "zaneik-getlg-{}-{}",
            std::process::id(),
            super::now_millis()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let core = super::AppCore::new(dir.clone(), tx).expect("core");
        let arr = vec![
            json!({
                "groupId": "g_str_list",
                "name": "Nhóm Chuỗi",
                "totalMember": 12,
                "avt": "",
                "avtList": [
                    "https://avt/a.jpg",
                    "https://avt/default",
                    "",
                    "https://avt/b.jpg",
                    "https://avt/c.jpg",
                    "https://avt/d.jpg",
                    "https://avt/e.jpg"
                ]
            }),
            json!({
                "groupId": "g_obj_list",
                "name": "Nhóm Obj",
                "totalMember": 4,
                "avt": "https://avt/g.jpg",
                "memList": [
                    {"avatar": "https://avt/m1.jpg"},
                    {"avt": "https://avt/m2.jpg"},
                    {"avt": "https://avt/default"}
                ]
            }),
        ];
        let mut out = Vec::new();
        let ids = super::collect_getlg_groups(&core, &arr, &mut out);
        assert_eq!(ids, vec!["g_str_list", "g_obj_list"]);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0]["last"], "", "không được sinh preview giả 'N thành viên'");
        assert_eq!(out[0]["member"], 12);
        assert_eq!(out[0]["isFriend"], false);
        assert_eq!(
            out[0]["memberAvatars"],
            json!([
                "https://avt/a.jpg",
                "https://avt/b.jpg",
                "https://avt/c.jpg",
                "https://avt/d.jpg"
            ])
        );
        assert_eq!(out[1]["last"], "");
        assert_eq!(
            out[1]["memberAvatars"],
            json!(["https://avt/m1.jpg", "https://avt/m2.jpg"])
        );
        let rows = core.db.conversations();
        let g1 = rows.iter().find(|r| r.id == "g_str_list").expect("g_str_list in db");
        assert_eq!(g1.member_avatars.len(), 4);
        assert_eq!(g1.member_avatars[0], "https://avt/a.jpg");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn friend_rows_and_merge_set_is_friend_and_overlay_member_avatars() {
        let dir = std::env::temp_dir().join(format!(
            "zaneik-isfriend-{}-{}",
            std::process::id(),
            super::now_millis()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let db = crate::db::Db::open(&dir).expect("db");

        let friend_row = super::build_friend_thread_row(
            &json!({"status": "online"}),
            "u_friend",
            "An",
            "https://avt/an.jpg",
            0,
            false,
            false,
        );
        let oa_row = super::build_friend_thread_row(
            &json!({}),
            "u_oa",
            "Báo Mới",
            "https://avt/oa.jpg",
            5,
            true,
            false,
        );
        let cloud_row = super::build_friend_thread_row(
            &json!({}),
            "u_cloud",
            "My Documents",
            "",
            0,
            false,
            true,
        );
        assert_eq!(friend_row["isFriend"], true);
        assert_eq!(oa_row["isFriend"], false);
        assert_eq!(cloud_row["isFriend"], false);

        let mut g_reg = crate::db::ConversationRow {
            id: "g_persisted".into(),
            name: "Nhóm Đã Lưu".into(),
            conv_type: "group".into(),
            last_text: "Chào nhóm".into(),
            last_ts: 5000,
            member_count: 5,
            member_avatars: vec!["https://avt/1.jpg".into(), "https://avt/2.jpg".into()],
            ..Default::default()
        };
        let mut stranger_reg = crate::db::ConversationRow {
            id: "u_stranger".into(),
            name: "Người Lạ".into(),
            conv_type: "user".into(),
            last_text: "Xin chào".into(),
            last_ts: 4000,
            ..Default::default()
        };
        g_reg.pinned = false;
        stranger_reg.pinned = false;
        let registry = vec![g_reg, stranger_reg];

        let mut out = vec![
            friend_row,
            oa_row,
            cloud_row,
            json!({"id": "g_persisted", "name": "Nhóm Đã Lưu", "group": true, "last": ""}),
        ];
        super::merge_thread_sources(
            &mut out,
            &Default::default(),
            &Default::default(),
            &Default::default(),
            &registry,
            &db,
            "me1",
            &Default::default(),
            &Default::default(),
        );
        let g = out.iter().find(|t| t["id"] == "g_persisted").unwrap();
        assert_eq!(
            g["memberAvatars"],
            json!(["https://avt/1.jpg", "https://avt/2.jpg"])
        );
        let s = out.iter().find(|t| t["id"] == "u_stranger").unwrap();
        assert_eq!(s["isFriend"], false);
        assert_eq!(s["derived"], true);
        let _ = std::fs::remove_dir_all(&dir);
    }

}

#[cfg(test)]
mod own_profile_tests {
    use super::normalize_own_profile;
    use serde_json::json;

    #[test]
    fn reads_data_profile_fields() {
        let raw = json!({
            "error_message": "Successful",
            "data": {"profile": {
                "userId": "8812345678901234567",
                "globalId": "g-abc",
                "displayName": "Nguyễn Văn An",
                "avatar": "https://s120-ava-talk.zadn.vn/ava.jpg",
                "status": "Chào buổi sáng",
            }}
        });
        let out = normalize_own_profile(&raw, "000");
        assert_eq!(out["uid"], "8812345678901234567");
        assert_eq!(out["global"], "g-abc");
        assert_eq!(out["name"], "Nguyễn Văn An");
        assert_eq!(out["avatar"], "https://s120-ava-talk.zadn.vn/ava.jpg");
        assert_eq!(out["status"], "Chào buổi sáng");
    }

    #[test]
    fn falls_back_to_session_uid_and_zalo_name() {
        // Không có displayName → dùng zaloName; không có userId → uid phiên.
        let raw = json!({
            "data": {"profile": {"zaloName": "Bình", "avt": "https://a.zdn.vn/b.jpg"}}
        });
        let out = normalize_own_profile(&raw, "sess-uid");
        assert_eq!(out["uid"], "sess-uid");
        assert_eq!(out["name"], "Bình");
        assert_eq!(out["avatar"], "https://a.zdn.vn/b.jpg");
        assert_eq!(out["global"], "");
        assert_eq!(out["status"], "");
    }

    #[test]
    fn empty_profile_keeps_all_fields_empty() {
        let out = normalize_own_profile(&json!({}), "u1");
        assert_eq!(out["uid"], "u1");
        assert_eq!(out["name"], "u1");
        assert_eq!(out["avatar"], "");
        assert_eq!(out["global"], "");
        assert_eq!(out["status"], "");
    }
    #[test]
    fn sanitizes_default_avatar_and_epoch_sdob() {
        let raw = json!({
            "data": {"profile": {
                "userId": "636",
                "displayName": "Dô La",
                "avatar": "https://s160-ava-talk.zadn.vn/default",
                "cover": "https://cover-talk.zadn.vn/default",
                "dob": 0,
                "sdob": "01/01/1970"
            }}
        });
        let out = normalize_own_profile(&raw, "636");
        assert_eq!(out["avatar"], "");
        assert_eq!(out["cover"], "");
        assert_eq!(out["sdob"], "");
    }

    #[test]
    fn detects_my_documents_as_cloud_and_oa_with_oainfo() {
        let my_docs = json!({
            "userId": "4511173271240897382",
            "displayName": "My Documents",
            "zaloName": "Truyền File",
            "username": "t_m7e0gb8n8z",
            "avatar": "https://res-zalo.zadn.vn/zds/v1.0.158/zds_cic_my_documents_container_56.png",
            "type": 0
        });
        let p_doc = super::normalize_user_profile(&my_docs, "");
        assert_eq!(p_doc["cloud"], true);
        assert_eq!(p_doc["oa"], false);
        assert_eq!(p_doc["name"], "My Documents");

        let bao_moi = json!({
            "userId": "3598357340985395475",
            "displayName": "Báo Mới",
            "avatar": "https://s120-ava-talk.zadn.vn/baomoi.jpg",
            "type": 5,
            "oaInfo": {"cateName": "Báo chí"}
        });
        let p_oa = super::normalize_user_profile(&bao_moi, "");
        assert_eq!(p_oa["oa"], true);
        assert_eq!(p_oa["cloud"], false);
        assert_eq!(p_oa["name"], "Báo Mới");
    }

    #[test]
    fn incoming_requests_distinguish_recomm_type_2_from_suggestions() {
        let raw = json!({
            "data": {
                "recommItems": [
                    {
                        "dataInfo": {
                            "userId": "111",
                            "displayName": "Gợi Ý",
                            "recommType": 1,
                            "isSeenFriendReq": false
                        }
                    },
                    {
                        "dataInfo": {
                            "userId": "222",
                            "displayName": "Lời Mời Thật",
                            "recommType": 2,
                            "isSeenFriendReq": false,
                            "recommInfo": {"message": "Kết bạn nhé"}
                        }
                    }
                ]
            }
        });
        let list = super::normalize_incoming_requests(&raw);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0]["incoming"], false);
        assert_eq!(list[1]["incoming"], true);
        assert_eq!(list[1]["msg"], "Kết bạn nhé");
    }
}

#[cfg(test)]
mod live_debug_tests {
    use super::*;
    use std::sync::Arc;

    #[tokio::test]
    #[ignore]
    async fn live_verify_threads_oa_cloud_and_groups() {
        let dir = crate::default_data_dir().expect("data_dir");
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let core = Arc::new(AppCore::new(dir, tx).expect("core"));
        let sess = core.session_status().await;
        if sess.get("logged_in").and_then(Value::as_bool) != Some(true) {
            println!("[live_verify] skipped: session not logged in");
            return;
        }

        let threads = core.threads().await.expect("threads()");
        println!("[live_verify] threads count = {}", threads.len());
        let mut unresolved = Vec::new();
        for t in &threads {
            let id = t.get("id").and_then(Value::as_str).unwrap_or("");
            let name = t.get("name").and_then(Value::as_str).unwrap_or("");
            let oa = t.get("oa").and_then(Value::as_bool).unwrap_or(false);
            let cloud = t.get("cloud").and_then(Value::as_bool).unwrap_or(false);
            let group = t.get("group").and_then(Value::as_bool).unwrap_or(false);
            let avt = t.get("avatar").and_then(Value::as_str).unwrap_or("");
            println!(
                "  thread id={id} name={name:?} group={group} oa={oa} cloud={cloud} avt_len={}",
                avt.len()
            );
            if looks_like_global_id(id)
                || name.starts_with("Người dùng ")
                || (group && name.starts_with("Nhóm ") && name.len() > 20)
            {
                unresolved.push(format!("{id}:{name}"));
            }
            assert!(
                !avt.ends_with("/default"),
                "avatar URL must not end with /default: {avt}"
            );
            if !avt.is_empty() {
                let thumb = core.photo_thumb(avt, 96).await;
                assert!(
                    thumb.is_ok(),
                    "photo_thumb failed for thread {id} ({name}) url={avt}: {thumb:?}"
                );
            }
        }
        assert!(
            unresolved.is_empty(),
            "unresolved fallback threads remained: {unresolved:?}"
        );

        let friends = core.friends_list().await.expect("friends_list()");
        let incoming = core
            .friend_requests_incoming()
            .await
            .expect("friend_requests_incoming()");
        let sent = core
            .friend_requests_sent()
            .await
            .expect("friend_requests_sent()");
        println!(
            "[live_verify] friends={} incoming_and_suggestions={} sent={}",
            friends.len(),
            incoming.len(),
            sent.len()
        );

        for t in threads
            .iter()
            .filter(|t| t.get("group").and_then(Value::as_bool) == Some(true))
        {
            let gid = t.get("id").and_then(Value::as_str).unwrap_or("");
            let ginfo = core.group_info(gid).await.expect("group_info()");
            let mem_len = ginfo
                .get("members")
                .and_then(Value::as_array)
                .map(|a| a.len())
                .unwrap_or(0);
            println!(
                "[live_verify] group {gid} name={:?} total={:?} members_loaded={mem_len}",
                ginfo.get("name"),
                ginfo.get("total")
            );
            assert!(mem_len > 0, "group_info({gid}) returned 0 members!");
        }
    }

    #[tokio::test]
    #[ignore]
    async fn live_audit_all_apis() {
        let dir = crate::default_data_dir().expect("data_dir");
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let core = Arc::new(AppCore::new(dir, tx).expect("core"));
        let sess = core.session_status().await;
        if sess.get("logged_in").and_then(Value::as_bool) != Some(true) {
            println!("[live_audit] skipped: not logged in");
            return;
        }

        // 1) Sticker packs: Zameo Rốn Lồi (12045) + Greeting (10651) + distinct photo_thumb cache!
        for cid in [12045i64, 10651i64] {
            let pk = core.get_pack_stickers(cid).await.expect("get_pack_stickers");
            let arr = pk.get("stickers").and_then(Value::as_array).expect("stickers array");
            println!("[live_audit] pack {cid}: {} stickers, first={:?}", arr.len(), arr.first());
            assert!(arr.len() >= 2, "pack {cid} must have >=2 stickers");
            let id0 = arr[0]["id"].as_i64().unwrap();
            let id1 = arr[1]["id"].as_i64().unwrap();
            assert_ne!(id0, id1);
            let u0 = format!("https://zalo-api.zadn.vn/api/emoticon/sticker/webpc?eid={id0}&size=130");
            let u1 = format!("https://zalo-api.zadn.vn/api/emoticon/sticker/webpc?eid={id1}&size=130");
            let p0 = core.photo_thumb(&u0, 130).await.expect("thumb 0");
            let p1 = core.photo_thumb(&u1, 130).await.expect("thumb 1");
            assert_ne!(p0, p1, "sticker cache paths MUST differ for distinct eids!");
            let b0 = std::fs::read(&p0).unwrap();
            let b1 = std::fs::read(&p1).unwrap();
            assert_ne!(b0, b1, "sticker PNG bytes MUST differ for distinct eids!");
            println!("[live_audit] pack {cid} thumbs DISTINCT: {} ({}B) vs {} ({}B)", p0.display(), b0.len(), p1.display(), b1.len());
        }
        let my_packs = core.my_sticker_packs().await;
        println!("[live_audit] my_sticker_packs: {:?}", my_packs);
        let detail = core.sticker_pack_detail(12045).await;
        println!("[live_audit] sticker_pack_detail(12045): {:?}", detail.as_ref().map(|v| v.to_string().chars().take(200).collect::<String>()));

        // 2) GIF store trending & search
        let gt = core.gif_trending(0, 12).await;
        println!("[live_audit] gif_trending: {:?}", gt.as_ref().map(|v| {
            let n = v.get("data_list").and_then(Value::as_array).map(|a| a.len()).unwrap_or(0);
            format!("data_list.len={n} sample={}", v.to_string().chars().take(260).collect::<String>())
        }));
        let gs = core.gif_search("hello", 0, 12).await;
        println!("[live_audit] gif_search('hello'): {:?}", gs.as_ref().map(|v| {
            let n = v.get("data_list").and_then(Value::as_array).map(|a| a.len()).unwrap_or(0);
            format!("data_list.len={n} sample={}", v.to_string().chars().take(260).collect::<String>())
        }));

        // 3) Context menu & organization APIs
        println!("[live_audit] archived: {:?}", core.get_archived_conversations().await.map(|v| v.to_string().chars().take(200).collect::<String>()));
        println!("[live_audit] labels: {:?}", core.get_conversation_labels().await.map(|v| v.to_string().chars().take(200).collect::<String>()));
        println!("[live_audit] hidden: {:?}", core.get_hidden_conversations().await.map(|v| v.to_string().chars().take(200).collect::<String>()));
        println!("[live_audit] unread_marks: {:?}", core.get_unread_marks().await);
        println!("[live_audit] todo_list: {:?}", core.todo_list().await.map(|v| v.to_string().chars().take(220).collect::<String>()));

        // 4) Unread + mark_seen live verification on a read/safe thread
        let threads = core.threads().await.expect("threads");
        for t in &threads {
            println!(
                "[live_audit] thread id={} name={:?} unread={} lastTs={}",
                t["id"].as_str().unwrap_or(""),
                t["name"].as_str().unwrap_or(""),
                t["unread"],
                t["lastTs"]
            );
        }
        if let Some(t) = threads.iter().find(|t| t["oa"].as_bool() == Some(true) || t["cloud"].as_bool() == Some(true)) {
            let tid = t["id"].as_str().unwrap_or("");
            let seen_res = core.mark_seen(tid, &[]).await;
            println!("[live_audit] mark_seen({tid}): {:?}", seen_res);
            assert!(seen_res.is_ok(), "mark_seen({tid}) failed: {seen_res:?}");
            let deliv_res = core.mark_delivered(tid, &[]).await;
            println!("[live_audit] mark_delivered({tid}): {:?}", deliv_res);
        }
    }

    /// Smoke test toàn diện toàn bộ API đã sửa + API chưa dùng + call short_uid +
    /// kiểm tra gửi/quote/react/thu hồi an toàn **CHỈ** trên hội thoại Cloud (`My Documents`).
    #[tokio::test]
    #[ignore]
    async fn live_smoke_all_apis() {
        let dir = crate::default_data_dir().expect("data_dir");
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let core = Arc::new(AppCore::new(dir, tx).expect("core"));
        let sess = core.session_status().await;
        if sess.get("logged_in").and_then(Value::as_bool) != Some(true) {
            println!("[smoke] skipped: not logged in");
            return;
        }
        let me_uid = core.session_parts().ok().and_then(|p| p.ctx.uid).unwrap_or_default();

        // 1) Call short_uid (nguyên nhân gốc gây our_short=0 → lỗi -106 khi nhận cuộc gọi!)
        let short_uid = crate::call_engine::resolve_own_short_uid(&core).await;
        println!("[smoke] resolve_own_short_uid -> {short_uid}");
        assert!(short_uid > 0, "resolve_own_short_uid MUST return > 0 for calls to work!");

        // 2) Threads + Aliases + Last-seen + Online + Parse-link
        let threads = core.threads().await.expect("threads()");
        println!("[smoke] threads = {}", threads.len());
        assert!(!threads.is_empty(), "threads() must not be empty");

        let aliases = core.get_aliases().await;
        println!("[smoke] get_aliases(12205) -> {:?}", aliases.as_ref().map(|m| m.len()));
        assert!(aliases.is_ok(), "get_aliases failed: {aliases:?}");

        let onlines = core.get_friend_onlines().await;
        println!(
            "[smoke] get_friend_onlines(11290) -> {:?}",
            onlines.as_ref().map(|v| v.to_string().chars().take(180).collect::<String>())
        );

        let parsed = core.parse_link("https://zalo.me").await;
        println!(
            "[smoke] parse_link(11285) -> {:?}",
            parsed.as_ref().map(|v| v.to_string().chars().take(180).collect::<String>())
        );

        let todo = core.todo_list().await;
        println!(
            "[smoke] todo_list(12416) -> {:?}",
            todo.as_ref().map(|v| v.to_string().chars().take(200).collect::<String>())
        );

        let archived = core.get_archived_conversations().await;
        println!(
            "[smoke] archived(12076) -> {:?}",
            archived.as_ref().map(|v| v.to_string().chars().take(160).collect::<String>())
        );

        let labels = core.get_conversation_labels().await;
        println!(
            "[smoke] labels -> {:?}",
            labels.as_ref().map(|v| v.to_string().chars().take(160).collect::<String>())
        );

        let pins = core.get_pin_conversations().await;
        println!(
            "[smoke] pins -> {:?}",
            pins.as_ref().map(|v| v.to_string().chars().take(160).collect::<String>())
        );

        let mutes = core.get_mute().await;
        println!(
            "[smoke] mute -> {:?}",
            mutes.as_ref().map(|v| v.to_string().chars().take(160).collect::<String>())
        );

        // 3) get_msg_status (12016/12017) + get_last_seen_bulk (12009) + reminder_list (GET) + get_last_online (12090)
        let friend_t = threads
            .iter()
            .find(|t| {
                t["group"].as_bool() != Some(true)
                    && t["oa"].as_bool() != Some(true)
                    && t["cloud"].as_bool() != Some(true)
            });
        let group_t = threads.iter().find(|t| t["group"].as_bool() == Some(true));

        let mut oneone_ids = Vec::new();
        if let Some(ft) = friend_t {
            let fid = ft["id"].as_str().unwrap_or("").to_string();
            oneone_ids.push(fid.clone());
            let st1 = core.get_msg_status(&fid, &[]).await;
            println!("[smoke] get_msg_status 1-1({fid}) -> {:?}", st1.as_ref().map(|v| v.to_string().chars().take(200).collect::<String>()));

            let lo = core.get_last_online(&fid).await;
            println!("[smoke] get_last_online({fid}) -> {:?}", lo.as_ref().map(|v| v.to_string().chars().take(180).collect::<String>()));

            let rem1 = core.reminder_list(&fid).await;
            println!("[smoke] reminder_list 1-1 GET({fid}) -> {:?}", rem1.as_ref().map(|v| v.to_string().chars().take(180).collect::<String>()));
        }
        let mut group_ids = Vec::new();
        if let Some(gt) = group_t {
            let gid = gt["id"].as_str().unwrap_or("").to_string();
            group_ids.push(gid.clone());
            let stg = core.get_msg_status(&gid, &[]).await;
            println!("[smoke] get_msg_status group({gid}) -> {:?}", stg.as_ref().map(|v| v.to_string().chars().take(220).collect::<String>()));

            let remg = core.reminder_list(&gid).await;
            println!("[smoke] reminder_list group GET({gid}) -> {:?}", remg.as_ref().map(|v| v.to_string().chars().take(180).collect::<String>()));
        }
        let ls = core.get_last_seen_bulk(&oneone_ids, &group_ids).await;
        println!("[smoke] get_last_seen_bulk(12009) -> {:?}", ls.as_ref().map(|v| v.to_string().chars().take(200).collect::<String>()));

        // Kiểm tra thêm service_map keys & host cho boards/profile/friend
        let smap = core.service_map_value();
        println!(
            "[smoke] hosts: boards={:?} todoUrl={:?} group_board={:?} profile={:?} friend={:?}",
            smap.get("boards"),
            smap.get("todoUrl"),
            smap.get("group_board"),
            smap.get("profile"),
            smap.get("friend")
        );

        // 4) Safe send → quote → react → recall round-trip ONLY on self-cloud (`My Documents`)
        let cloud_t = threads
            .iter()
            .find(|t| t["cloud"].as_bool() == Some(true) || t["name"].as_str() == Some("My Documents"));
        println!("[smoke] self-cloud thread found = {:?}", cloud_t.map(|t| (&t["id"], &t["name"])));
        if let Some(cloud_t) = cloud_t {
            let cid = cloud_t["id"].as_str().unwrap_or("");
            println!("[smoke] testing write/quote/react/recall on self-cloud thread={cid}");
            let s1 = core
                .send_text(cid, "[zaneik-smoke] ping")
                .await
                .expect("send_text on self-cloud");
            let ec1 = s1.pointer("/msg/error_code").and_then(Value::as_i64).unwrap_or(-1);
            let mid1 = s1
                .pointer("/msg/data/msgId")
                .map(|v| match v {
                    Value::String(s) => s.clone(),
                    Value::Number(n) => n.to_string(),
                    _ => String::new(),
                })
                .unwrap_or_default();
            let cli1 = s1
                .get("clientId")
                .map(|v| match v {
                    Value::String(s) => s.clone(),
                    Value::Number(n) => n.to_string(),
                    _ => String::new(),
                })
                .unwrap_or_default();
            println!("[smoke] send_text -> ec={ec1} msgId={mid1} cliId={cli1}");
            assert_eq!(ec1, 0, "send_text error_code != 0: {s1}");
            assert!(!mid1.is_empty(), "send_text must return msgId");

            let q_obj = json!({
                "fromUid": me_uid,
                "msgId": mid1,
                "cliMsgId": cli1,
                "cliMsgType": "webchat",
                "ts": now_millis(),
                "msg": "[zaneik-smoke] ping",
            });
            let s2 = core
                .send_text_with(cid, "[zaneik-smoke] quote reply", Some(q_obj), None)
                .await
                .expect("send_text_with quote on self-cloud");
            let ec2 = s2.pointer("/msg/error_code").and_then(Value::as_i64).unwrap_or(-1);
            let mid2 = s2
                .pointer("/msg/data/msgId")
                .map(|v| match v {
                    Value::String(s) => s.clone(),
                    Value::Number(n) => n.to_string(),
                    _ => String::new(),
                })
                .unwrap_or_default();
            let cli2 = s2
                .get("clientId")
                .map(|v| match v {
                    Value::String(s) => s.clone(),
                    Value::Number(n) => n.to_string(),
                    _ => String::new(),
                })
                .unwrap_or_default();
            println!("[smoke] send_text_with(quote) -> ec={ec2} msgId={mid2}");
            assert_eq!(ec2, 0, "send_text_with quote failed: {s2}");

            let rx = core.send_reaction(cid, &mid1, &cli1, "/-heart").await;
            println!("[smoke] send_reaction -> {:?}", rx.as_ref().map(|v| v.get("error_code")));
            assert!(rx.is_ok(), "send_reaction failed: {rx:?}");

            // Thu hồi sạch cả 2 tin test khỏi My Documents.
            let u2 = core.recall_message(cid, &mid2, &cli2).await;
            let u1 = core.recall_message(cid, &mid1, &cli1).await;
            println!("[smoke] cleanup recall -> u2={:?} u1={:?}", u2.as_ref().map(|v| v.get("error_code")), u1.as_ref().map(|v| v.get("error_code")));
            assert!(u2.is_ok() && u1.is_ok(), "cleanup recall failed: u2={u2:?} u1={u1:?}");
            let _ = core.delete_message(cid, &mid2, &cli2, &me_uid, true).await;
            let _ = core.delete_message(cid, &mid1, &cli1, &me_uid, true).await;
        }
    }

    #[tokio::test]
    #[ignore]
    async fn live_probe_all_apis() {
        let dir = crate::default_data_dir().expect("data_dir");
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let core = Arc::new(AppCore::new(dir, tx).expect("core"));
        let report = core.probe_all_apis().await;
        for c in report["checks"].as_array().into_iter().flatten() {
            let status = if c["ok"].as_bool() == Some(true) { "OK  " } else { "FAIL" };
            println!(
                "[api-probe] {status} {:28} {:>4}ms  {}",
                c["name"].as_str().unwrap_or(""),
                c["ms"].as_u64().unwrap_or(0),
                c["detail"].as_str().unwrap_or(""),
            );
        }
        println!(
            "[api-probe] SUMMARY: {}/{} passed (failed={})",
            report["passed"], report["total"], report["failed"]
        );
        assert_eq!(report["failed"].as_u64(), Some(0), "some APIs failed: {report}");
    }

    #[test]
    fn normalize_profile_handles_phone_bgavatar_and_missing_gender() {
        let raw = json!({
            "userId": "12345",
            "displayName": "Minh",
            "bgavatar": "https://cover.zdn.vn/c1.jpg",
            "phoneNumber": "0901234567",
            "personalSignature": "Xin chào"
        });
        let p = normalize_user_profile(&raw, "12345");
        assert_eq!(p["cover"], "https://cover.zdn.vn/c1.jpg");
        assert_eq!(p["phone"], "0901234567");
        assert_eq!(p["status"], "Xin chào");
        assert_eq!(p["gender"], -1);
    }

    #[test]
    fn merge_profile_extra_fills_only_missing_fields() {
        let mut prof = json!({
            "uid": "u1",
            "cover": "",
            "status": "Bio cũ",
            "sdob": "",
            "phone": ""
        });
        let extra = json!({
            "data": {
                "profile": {
                    "cover": "https://cover.zdn.vn/new.jpg",
                    "status": "Bio mới",
                    "sdob": "15/08/1995",
                    "phone": "0912345678"
                }
            }
        });
        merge_profile_extra(&mut prof, &extra);
        assert_eq!(prof["cover"], "https://cover.zdn.vn/new.jpg");
        assert_eq!(prof["status"], "Bio cũ");
        assert_eq!(prof["sdob"], "15/08/1995");
        assert_eq!(prof["phone"], "0912345678");
    }

    #[test]
    fn parse_status_msg_entries_handles_nested_group_and_flat_1on1_shapes() {
        // Nhóm: statusInfos[].ids[]
        let g = json!({
            "data": {
                "statusInfos": [{
                    "tId": "g1",
                    "ids": [
                        {"id": "u1", "seen": "1005", "deliver": "1008"},
                        {"id": "me1", "seen": "1009", "deliver": "1009"}
                    ]
                }]
            }
        });
        assert_eq!(
            parse_status_msg_entries(&g, "g1", "me1"),
            vec![("u1".to_string(), 1005, 1008)]
        );

        // 1-1 phẳng trực tiếp trên statusInfos[] (không có ids[])
        let flat = json!({
            "data": "{\"statusInfos\":[{\"tId\":\"dola1\",\"seen\":\"77001\",\"deliver\":\"77002\"}]}"
        });
        assert_eq!(
            parse_status_msg_entries(&flat, "dola1", "me1"),
            vec![("dola1".to_string(), 77001, 77002)]
        );
    }

    #[test]
    fn parse_display_seen_status_handles_numeric_bool_and_nested_shapes() {
        assert_eq!(
            parse_display_seen_status(&json!({"error_code": 0, "data": {"display_seen_status": 0}})),
            Some(false)
        );
        assert_eq!(
            parse_display_seen_status(&json!({"error_code": 0, "data": {"setting": {"display_seen_status": 1}}})),
            Some(true)
        );
        assert_eq!(
            parse_display_seen_status(&json!({"data": "{\"display_seen_status\":false}"})),
            Some(false)
        );
        assert_eq!(parse_display_seen_status(&json!({"error_code": 0, "data": {}})), None);
    }

    #[test]
    fn parse_related_group_ids_extracts_unique_ids() {
        let resp = json!({
            "data": {
                "groupRelateds": {
                    "u99": ["g1", 2002, {"groupId": "g3"}, "g1"]
                }
            }
        });
        let ids = parse_related_group_ids(&resp, "u99");
        assert_eq!(ids, vec!["g1", "2002", "g3"]);
    }

    #[tokio::test]
    #[ignore]
    async fn live_inspect_recommendsv2_raw() {
        let dir = crate::default_data_dir().expect("data_dir");
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let core = Arc::new(AppCore::new(dir, tx).expect("core"));
        let sess = core.session_status().await;
        if sess.get("logged_in").and_then(Value::as_bool) != Some(true) {
            println!("[recommendsv2] skipped: not logged in");
            return;
        }
        let parts = core.session_parts().expect("session_parts");
        let mut ctx = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let host = zalo_core::api::resolve_host(&core.service_map_value(), &["friend"])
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
        .expect("recommendsv2/list");
        let items = raw
            .pointer("/data/recommItems")
            .or_else(|| raw.get("recommItems"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        println!(
            "[recommendsv2] error_code={:?} total_items={}",
            raw.get("error_code"),
            items.len()
        );
        let mut type_counts: std::collections::BTreeMap<(i64, i64), usize> =
            std::collections::BTreeMap::new();
        for (idx, it) in items.iter().enumerate() {
            let d = it.get("dataInfo").unwrap_or(it);
            let outer_type = it
                .get("recommItemType")
                .or_else(|| it.get("recommType"))
                .and_then(Value::as_i64)
                .unwrap_or(-1);
            let inner_type = d
                .get("recommType")
                .and_then(Value::as_i64)
                .unwrap_or(-1);
            *type_counts.entry((outer_type, inner_type)).or_default() += 1;
            if idx == 0 || idx == 3 {
                println!("  FULL item[{idx}]: {it}");
            }
        }
        println!("[recommendsv2] (outer_type, inner_type) counts = {type_counts:?}");
        let norm = normalize_incoming_requests(&raw);
        let inc_cnt = norm
            .iter()
            .filter(|x| x.get("incoming").and_then(Value::as_bool) == Some(true))
            .count();
        println!(
            "[recommendsv2] normalized total={} incoming_true={} suggestions={}",
            norm.len(),
            inc_cnt,
            norm.len().saturating_sub(inc_cnt)
        );
    }

    #[test]
    fn parse_muted_ids_handles_chat_and_group_entries_and_expiry() {
        let now = 1_700_000_000i64;
        let payload = json!({
            "data": {
                "chatEntries": [
                    {"id": "u1001", "duration": -1, "startTime": 1_699_000_000},
                    {"uid": "1002", "duration": 3600, "startTime": 1_699_998_000}, // active: +1600s
                    {"id": "1003", "duration": 600, "startTime": 1_699_990_000},  // expired
                    {"id": "1004", "duration": 0}
                ],
                "groupChatEntries": [
                    {"id": "g2001", "duration": -1},
                    {"grid": "2002", "endTime": 1_700_005_000_000i64}, // ms active
                    {"grid": "2003", "endTime": 1_699_000_000},        // sec expired
                    {"id": "group/2004", "duration": -1}
                ]
            }
        });
        let ids = parse_muted_ids(&payload, now);
        assert_eq!(ids, vec!["1001", "1002", "1004", "2001", "2002", "2004"]);

        // Cũng hỗ trợ phản hồi đã bóc lớp `data` (như `get_mute()` trả về).
        let unwrapped = payload.get("data").unwrap();
        assert_eq!(parse_muted_ids(unwrapped, now), ids);
    }

    #[test]
    fn embed_meta_in_content_preserves_mentions_and_extract_mentions_handles_shapes() {
        let m1 = json!({
            "content": "Chào @An",
            "mentions": [{"uid": "u2", "pos": 5, "len": 3, "type": 0}]
        });
        let extracted = extract_mentions_from_msg(&m1).expect("mentions array");
        let embedded = embed_meta_in_content(
            m1.get("content"),
            m1.get("quote"),
            m1.get("propertyExt"),
            Some(&extracted),
        );
        let parsed: Value = serde_json::from_str(&embedded).unwrap();
        assert_eq!(parsed["text"], "Chào @An");
        assert_eq!(parsed["mentions"][0]["uid"], "u2");
        assert_eq!(parsed["mentions"][0]["pos"], 5);
        assert_eq!(parsed["mentions"][0]["len"], 3);

        // `propertyExt` chứa chuỗi JSON `ext` có `mentions`
        let m2 = json!({
            "content": "@All họp",
            "propertyExt": {"ext": r#"{"mentions":[{"uid":"-1","pos":0,"len":4,"type":1}]}"#}
        });
        let extracted2 = extract_mentions_from_msg(&m2).expect("mentions in propertyExt.ext");
        assert_eq!(extracted2[0]["uid"], "-1");

        // `params` chứa chuỗi JSON có `mentions`
        let m3 = json!({
            "content": "Hi @Bình",
            "params": r#"{"mentions":[{"uid":"u9","pos":3,"len":5,"type":0}]}"#
        });
        let extracted3 = extract_mentions_from_msg(&m3).expect("mentions in params");
        assert_eq!(extracted3[0]["uid"], "u9");
    }

    #[test]
    fn verify_thread_pin_is_fail_closed_and_upgrades_legacy_md5_when_owned() {
        let dir = std::env::temp_dir().join(format!(
            "zalo-app-chat-pin-test-{}-{}",
            std::process::id(),
            now_millis()
        ));
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let core = AppCore::new(dir.clone(), tx).expect("AppCore::new");
        core.db
            .switch_account(&dir, "1000777")
            .expect("switch_account");

        // 1) Hội thoại chưa đặt PIN hoặc thread_id rỗng / PIN sai định dạng -> BẮT BUỘC fail-closed (`false`).
        assert!(!core.verify_thread_pin("", "1234"));
        assert!(!core.verify_thread_pin("t_nopin", "1234"));
        assert!(!core.verify_thread_pin("t_nopin", "123"));
        assert!(!core.verify_thread_pin("t_nopin", "12a4"));

        // 2) Đặt PIN Argon2id chuẩn -> chỉ khớp đúng 4 số đã đặt.
        core.set_thread_pin("t_secret", Some("2468"))
            .expect("set_thread_pin");
        assert!(!core.verify_thread_pin("t_secret", "0000"));
        assert!(!core.verify_thread_pin("t_secret", " 2468 "));
        assert!(core.verify_thread_pin("t_secret", "2468"));

        // 3) PIN MD5 cũ trong DB của tài khoản có owner_uid -> xác thực đúng và tự nâng cấp lên Argon2id.
        let legacy_salt = "deadbeef";
        let legacy_md5 = format!("{:x}", md5::compute(format!("{legacy_salt}9876").as_bytes()));
        {
            let conn = core.db.conn.lock().unwrap();
            conn.execute(
                "INSERT INTO conversations (id, pin_salt, pin_hash, hidden, updated_at)
                 VALUES ('t_legacy', ?1, ?2, 1, 100)",
                rusqlite::params![legacy_salt, legacy_md5],
            )
            .unwrap();
        }
        assert!(!core.verify_thread_pin("t_legacy", "1111"));
        assert!(core.verify_thread_pin("t_legacy", "9876"));
        let (_, upgraded_hash) = core.db.conversation_pin("t_legacy").expect("upgraded pin");
        assert!(
            upgraded_hash.starts_with("argon2id$"),
            "PIN MD5 cũ phải được nâng cấp lên Argon2id: {upgraded_hash}"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sync_hidden_flags_enables_server_pin_verify_upgrade_and_unhide() {
        let dir = std::env::temp_dir().join(format!(
            "zalo-app-chat-hidden-sync-test-{}-{}",
            std::process::id(),
            now_millis()
        ));
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let core = AppCore::new(dir.clone(), tx).expect("AppCore::new");
        core.db
            .switch_account(&dir, "1000777")
            .expect("switch_account");
        let md5_2580 = format!("{:x}", md5::compute(b"2580"));
        let md5_9999 = format!("{:x}", md5::compute(b"9999"));

        // Đồng bộ ẩn từ mobile kèm PIN server: nhập đúng PIN 4 số phải khớp
        // (#190), sai PIN bị từ chối fail-closed, và tự nâng cấp lên Argon2id.
        core.sync_hidden_flags(&["t_hidden1".to_string()], Some(&md5_2580));
        assert!(core.thread_pin_ids().iter().any(|id| id == "t_hidden1"));
        assert!(!core.verify_thread_pin("t_hidden1", "0000"));
        assert!(core.verify_thread_pin("t_hidden1", "2580"));
        let (_, upgraded_hash) = core
            .db
            .conversation_pin("t_hidden1")
            .expect("pin sau nâng cấp");
        assert!(
            upgraded_hash.starts_with("argon2id$"),
            "PIN server MD5 phải được nâng cấp lên Argon2id: {upgraded_hash}"
        );
        // Sync lại cùng PIN server không được hạ cấp Argon2id vừa nâng cấp.
        core.sync_hidden_flags(&["t_hidden1".to_string()], Some(&md5_2580));
        assert!(core.verify_thread_pin("t_hidden1", "2580"));

        // Đổi PIN trên mobile: PIN cũ bị từ chối, PIN mới khớp.
        core.sync_hidden_flags(&["t_hidden1".to_string()], Some(&md5_9999));
        assert!(!core.verify_thread_pin("t_hidden1", "2580"));
        assert!(core.verify_thread_pin("t_hidden1", "9999"));

        // Bỏ ẩn trên mobile (#191): hidden=false, hết PIN, verify fail-closed.
        core.sync_hidden_flags(&[], None);
        assert!(!core.db.is_conversation_hidden("t_hidden1").unwrap_or(true));
        assert!(!core.thread_pin_ids().iter().any(|id| id == "t_hidden1"));
        assert!(!core.verify_thread_pin("t_hidden1", "9999"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn merge_thread_sources_never_surfaces_hidden_message_preview() {
        let dir = std::env::temp_dir().join(format!(
            "zalo-app-chat-hidden-preview-{}-{}",
            std::process::id(),
            now_millis()
        ));
        let db = crate::db::Db::open(&dir).expect("Db::open");
        assert!(db.cache_message(
            "u_hid",
            "them",
            "An",
            "Tin hiển thị hợp lệ",
            1_000,
            Some("m_vis"),
            Some("c_vis"),
            "webchat",
            "",
        ));
        assert!(db.cache_message(
            "u_hid",
            "them",
            "An",
            "Mật khẩu ngân hàng tối mật",
            2_000,
            Some("m_hid"),
            Some("c_hid"),
            "webchat",
            "",
        ));
        db.update_conversation_last(
            "u_hid",
            "user",
            "Mật khẩu ngân hàng tối mật",
            "webchat",
            2_000,
            "m_hid",
            "c_hid",
        );
        // Ẩn tin mới nhất (ts = 2000).
        let _ = db.set_message_hidden("u_hid", "m_hid", "c_hid", 2_000, true);

        // Giả lập cả trường hợp row `conversations` cũ trên đĩa vẫn còn kẹt `last_text` của tin ẩn.
        {
            let conn = db.conn.lock().unwrap();
            conn.execute(
                "UPDATE conversations SET last_text = 'Mật khẩu ngân hàng tối mật', last_ts = 2000, last_msg_id = 'm_hid' WHERE id = 'u_hid'",
                [],
            )
            .unwrap();
        }

        let mut out = vec![json!({
            "id": "u_hid",
            "name": "An",
            "last": "Tin hiển thị hợp lệ",
            "lastTs": 1_000,
            "group": false,
        })];
        let registry = db.conversations();
        merge_thread_sources(
            &mut out,
            &Default::default(),
            &Default::default(),
            &Default::default(),
            &registry,
            &db,
            "me1",
            &Default::default(),
            &Default::default(),
        );
        assert_eq!(out[0]["last"], "Tin hiển thị hợp lệ");
        assert_ne!(out[0]["last"], "Mật khẩu ngân hàng tối mật");

        // Kể cả nhánh derived thread (chưa có sẵn trong `out`) cũng phải lấy tin hiển thị hợp lệ `m_vis`.
        let mut derived_out = Vec::new();
        merge_thread_sources(
            &mut derived_out,
            &Default::default(),
            &Default::default(),
            &Default::default(),
            &registry,
            &db,
            "me1",
            &Default::default(),
            &Default::default(),
        );
        assert_eq!(derived_out.len(), 1);
        assert!(
            !derived_out[0]["last"]
                .as_str()
                .unwrap_or("")
                .contains("Mật khẩu ngân hàng"),
            "derived preview={}",
            derived_out[0]["last"]
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn embed_meta_and_oa_extras_preserve_array_broadcast_with_property_ext() {
        let oa_arr = json!([
            {
                "title": "+20% Viettel - Thứ Năm may mắn",
                "description": "Tặng 20% giá trị thẻ nạp",
                "thumb": "https://cdn.zadn.vn/vt.jpg",
                "href": "https://oa.zalo.me/vt"
            },
            {
                "title": "Nạp ngay trên Zalo",
                "description": "null",
                "thumb": "https://cdn.zadn.vn/topup.png",
                "href": "https://oa.zalo.me/topup"
            }
        ]);
        let prop = json!({ "type": 0, "subType": 0 });
        // 1. content là Value::Array kèm propertyExt.
        let out_arr = embed_meta_in_content(Some(&oa_arr), None, Some(&prop), None);
        let parsed: Value = serde_json::from_str(&out_arr).expect("valid json");
        assert_eq!(parsed["title"], "+20% Viettel - Thứ Năm may mắn");
        assert_eq!(parsed["thumb"], "https://cdn.zadn.vn/vt.jpg");
        assert_eq!(parsed["attaches"].as_array().unwrap().len(), 2);

        // 2. content là chuỗi JSON array kèm propertyExt.
        let arr_str = Value::String(oa_arr.to_string());
        let out_str = embed_meta_in_content(Some(&arr_str), None, Some(&prop), None);
        let parsed2: Value = serde_json::from_str(&out_str).expect("valid json");
        assert_eq!(parsed2["attaches"].as_array().unwrap().len(), 2);
        assert_eq!(content_value_text(Some(&oa_arr), "chat.list.action"), "Tặng 20% giá trị thẻ nạp");

        // 3. content là plain text nhưng `m` mang `attaches` cấp ngoài.
        let msg_top = json!({
            "content": "+20% Viettel - Thứ Năm may mắn",
            "attaches": oa_arr
        });
        let merged = embed_oa_extras_in_content("+20% Viettel - Thứ Năm may mắn".into(), &msg_top);
        let p3: Value = serde_json::from_str(&merged).expect("valid json");
        assert_eq!(p3["thumb"], "https://cdn.zadn.vn/vt.jpg");
        assert_eq!(p3["attaches"].as_array().unwrap().len(), 2);
    }

    #[tokio::test]
    #[ignore]
    async fn live_inspect_get_mute_shape() {
        let dir = crate::default_data_dir().expect("data_dir");
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let core = Arc::new(AppCore::new(dir, tx).expect("core"));
        let sess = core.session_status().await;
        if sess.get("logged_in").and_then(Value::as_bool) != Some(true) {
            println!("[get_mute] not logged in");
            return;
        }
        let v = core.get_mute().await.expect("get_mute");
        let now_sec = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let parsed = parse_muted_ids(&v, now_sec);
        println!("[get_mute] raw={v}");
        println!("[get_mute] parsed_active_count={} ids={parsed:?}", parsed.len());
    }
}

#[cfg(test)]
mod send_card_tests {
    use super::{build_contact_card_msg_info, extract_card_qr_url};
    use serde_json::{Value, json};

    #[test]
    fn extracts_card_qr_url_from_every_known_response_shape() {
        let url = "https://zalo.me/g/abc";
        assert_eq!(
            extract_card_qr_url(&json!({ "123": url }), "123").as_deref(),
            Some(url)
        );
        assert_eq!(
            extract_card_qr_url(&json!({ "data": { "123": url } }), "123").as_deref(),
            Some(url)
        );
        assert_eq!(
            extract_card_qr_url(&json!({ "data": "{\"123\":\"https://zalo.me/g/abc\"}" }), "123")
                .as_deref(),
            Some(url)
        );
        assert_eq!(extract_card_qr_url(&json!({ "data": { "123": "  " } }), "123"), None);
        assert_eq!(extract_card_qr_url(&json!({ "data": { "999": url } }), "123"), None);
        assert_eq!(extract_card_qr_url(&json!({}), "123"), None);
    }

    #[test]
    fn builds_contact_card_msg_info_with_optional_phone() {
        let no_phone: Value =
            serde_json::from_str(&build_contact_card_msg_info("u1", "https://qr", None)).unwrap();
        assert_eq!(no_phone["contactUid"], "u1");
        assert_eq!(no_phone["qrCodeUrl"], "https://qr");
        assert!(no_phone.get("phone").is_none());

        let blank_phone: Value =
            serde_json::from_str(&build_contact_card_msg_info("u1", "https://qr", Some("   ")))
                .unwrap();
        assert!(blank_phone.get("phone").is_none());

        let with_phone: Value = serde_json::from_str(&build_contact_card_msg_info(
            "u1",
            "https://qr",
            Some(" +84368983631 "),
        ))
        .unwrap();
        assert_eq!(with_phone["phone"], "+84368983631");

        // Từ chối chuỗi chứa ký tự điều khiển hoặc quá dài (>32 ký tự).
        let bad_ctrl: Value = serde_json::from_str(&build_contact_card_msg_info(
            "u1",
            "https://qr",
            Some("0909\n123456"),
        ))
        .unwrap();
        assert!(bad_ctrl.get("phone").is_none());

        let too_long = "0".repeat(40);
        let bad_len: Value = serde_json::from_str(&build_contact_card_msg_info(
            "u1",
            "https://qr",
            Some(&too_long),
        ))
        .unwrap();
        assert!(bad_len.get("phone").is_none());
    }
}
