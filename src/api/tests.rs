use super::*;
use super::media::*;
use super::presence::*;
use super::social::*;


    #[test]
    fn sort_threads_giu_thu_tu_ghim_va_tin_moi_nhat() {
        let mut list = vec![
            Thread {
                id: "u_old".into(),
                name: "Cũ".into(),
                last_ts: 1000,
                ..Default::default()
            },
            Thread {
                id: "u_pin2".into(),
                name: "Ghim 2".into(),
                pinned: true,
                pin_order: Some(1),
                last_ts: 9000,
                ..Default::default()
            },
            Thread {
                id: "u_new".into(),
                name: "Mới nhất".into(),
                last_ts: 5000,
                ..Default::default()
            },
            Thread {
                id: "u_pin1".into(),
                name: "Ghim 1".into(),
                pinned: true,
                pin_order: Some(0),
                last_ts: 0,
                ..Default::default()
            },
        ];
        sort_threads(&mut list);
        let ids: Vec<&str> = list.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, vec!["u_pin1", "u_pin2", "u_new", "u_old"]);
    }

    #[test]
    fn parse_tin_anh_va_reaction() {
        let row = json!({
            "from": "them",
            "text": "[Hình ảnh]",
            "sender": "An",
            "ts": 1700000000,
            "msg_type": "chat.photo",
            "content": r#"{"thumb":"https://s120-ava-talk.zadn.vn/a.jpg","href":"https://s120-ava-talk.zadn.vn/b.jpg"}"#,
            "msgId": "111",
            "cliMsgId": "222",
            "starred": true,
            "reactions": {"/-strong": ["u1", "u2"], "/-heart": ["u3"]},
            "reaction_users": {"u1": "An", "u2": "Binh", "u3": "Chi"},
        });
        let m = message_from_row(&row);
        assert_eq!(m.kind, "chat.photo");
        assert!(!m.mine);
        assert!(m.starred);
        let a = m.attachment.expect("phải có ảnh");
        assert_eq!(a.kind, "image");
        assert_eq!(a.url, "https://s120-ava-talk.zadn.vn/a.jpg");
        assert_eq!(m.reactions.len(), 2);
        assert_eq!(m.reactions[0].count, 2);
        assert_eq!(m.reactions[0].emoji, "👍");
        assert_eq!(m.reactions[0].users, "An, Binh");
    }

    #[test]
    fn parse_tin_sticker() {
        let row = json!({
            "from": "me", "text": "[Sticker]", "sender": "", "ts": 1,
            "msg_type": "chat.sticker",
            "content": r#"{"id":12345,"catId":678,"type":7}"#,
            "msgId": "", "cliMsgId": "1",
        });
        let m = message_from_row(&row);
        assert_eq!(m.sticker, Some((12345, 678)));
        assert_eq!(m.id, "1");
    }

    #[test]
    fn parse_reminder_dang_object_va_array() {
        let arr = json!({"data":[{"reminderId":"r1","emoji":"⏰","startTime":10,"params":"{\"title\":\"hop\"}"}]});
        assert_eq!(arr_of(&arr, "data").len(), 1);
    }

    #[test]
    fn me_profile_map_du_se_dat_ten() {
        let v = json!({"uid": "u1", "global": "g1", "name": "An", "avatar": "a.png", "status": "hi"});
        let me = me_profile_from(&v);
        assert_eq!(me.uid, "u1");
        assert_eq!(me.name, "An");
        assert_eq!(me.avatar, "a.png");
        assert_eq!(me.status, "hi");
        assert_eq!(me.global, "g1");
        // Thiếu trường → rỗng, KHÔNG lấy uid làm tên (UI fallback chữ cái).
        let me = me_profile_from(&json!({"uid": "u2"}));
        assert_eq!(me.uid, "u2");
        assert_eq!(me.name, "");
        assert_eq!(me.avatar, "");
        assert_eq!(me.status, "");
    }

    #[test]
    fn webcontent_oa_co_rich_model() {
        // Row y hệt shape DB: content JSON, params là chuỗi escape lồng.
        let content = json!({
            "params": json!({
                "customMsg": {"msg": {"vi": "Cảm ơn %1$s đã quan tâm"}},
                "highLightsV2": [{"dpn": "An"}]
            })
            .to_string()
        })
        .to_string();
        let row = json!({
            "from": "them", "text": "[Tin nhắn]", "sender": "OA", "ts": 5,
            "msg_type": "chat.webcontent", "content": content,
            "msgId": "9", "cliMsgId": "9",
        });
        let m = message_from_row(&row);
        let rich = m.rich.expect("webcontent OA phải có rich model");
        let zalo_app::rich::RichBlock::Paragraph(p) = &rich.blocks[0] else {
            panic!("sai block: {:?}", rich.blocks);
        };
        assert_eq!(p.plain(), "Cảm ơn An đã quan tâm");
        // Text trần (webchat thường) → không rich, giữ bubble text.
        let plain = json!({
            "from": "me", "text": "xin chào", "sender": "", "ts": 6,
            "msg_type": "webchat", "content": "xin chào", "msgId": "10", "cliMsgId": "10",
        });
        assert!(message_from_row(&plain).rich.is_none());
    }

    #[test]
    fn webcontent_content_whitespace_va_zinstant_co_rich() {
        // Content thụt khoảng trắng (WS push lưu qua live.rs) vẫn decode.
        let content = "  ".to_string()
            + &json!({"description": "Thiệp mời họp nhóm", "params": "{\"item\":\"{\\\"data_url\\\":\\\"https://h.zdn.vn/x\\\"}\"}"})
                .to_string();
        let row = json!({
            "from": "them", "text": "[Tin nhắn]", "sender": "OA", "ts": 7,
            "msg_type": "chat.webcontent.v2", "content": content,
            "msgId": "11", "cliMsgId": "11",
        });
        let m = message_from_row(&row);
        let rich = m.rich.expect("whitespace không được làm mất rich");
        assert_eq!(rich.subtitle, "Thiệp mời họp nhóm");
        assert_eq!(rich.data_url, "https://h.zdn.vn/x");
        assert!(rich.renderable());
    }

    #[test]
    fn thread_parse_member_count_and_group_flags() {
        let v = json!({
            "id": "2000000000000000001", "name": "Dự án ZaNeik", "last": "họp lúc 9h",
            "group": true, "member": 7, "unread": 2, "lastTs": 1,
            "pinned": false, "muted": false, "hidden": false,
        });
        let t = thread_from_value(&v, &[], &[]);
        assert!(t.group);
        assert_eq!(t.member, 7, "sĩ số persist phải đi tới header nhóm");
        assert_eq!(t.name, "Dự án ZaNeik");
        assert!(!t.oa && !t.cloud && !t.derived);
        // Ghim theo prefix `g` cho nhóm (server pin list dùng `g<gid>`).
        let t = thread_from_value(&v, &["g2000000000000000001".to_string()], &[]);
        assert!(t.pinned, "ghim qua prefix g phải khớp nhóm");
        // Sĩ số nhóm vắng → 0 (header fallback "Nhóm").
        let t = thread_from_value(
            &json!({"id": "u1", "name": "An", "group": false}),
            &[],
            &[],
        );
        assert_eq!(t.member, 0);
        assert!(!t.group);
    }

    #[test]
    fn sticker_url_dung_cdn_zalo() {
        assert!(sticker_url(1, 130).contains("zalo-api.zadn.vn"));
        // Shape chính xác (sticker-re.md): GET .../sticker/webpc?eid=<id>&size=<size>.
        assert_eq!(
            sticker_url(12345, 130),
            "https://zalo-api.zadn.vn/api/emoticon/sticker/webpc?eid=12345&size=130"
        );
        assert_eq!(
            sticker_url(9, 100),
            "https://zalo-api.zadn.vn/api/emoticon/sticker/webpc?eid=9&size=100"
        );
    }

    #[test]
    fn merge_packs_dedupes_no_double_count() {
        let saved = vec![
            StickerPack { id: 3, name: "Ba".into(), icon: "i3".into(), price: 0, total: 3, ..Default::default() },
            StickerPack { id: 1, name: "Một".into(), icon: "i1".into(), price: 0, total: 1, ..Default::default() },
        ];
        let owned = [1, 2, 0, -5]; // 1 trùng saved, 0/âm bỏ
        let store = vec![
            StickerPack { id: 2, name: "Hai".into(), icon: "i2".into(), price: 0, total: 2, ..Default::default() },
            StickerPack { id: 1, name: "Hai-mỉa-mai".into(), icon: String::new(), price: 0, total: 0, ..Default::default() },
        ];
        let out = merge_packs(&saved, &owned, &store);
        // Mỗi id đếm đúng 1 lần: saved(3,1) + owned(2) → tổng 3, không trùng.
        let ids: Vec<i64> = out.iter().map(|p| p.id).collect();
        assert_eq!(ids, vec![3, 1, 2]);
        assert_eq!(out.len(), 3, "không đếm đôi bộ trùng");
        // Meta của owned mượn từ kho (không ghi đè bộ đã lưu trước đó).
        assert_eq!(out[2].name, "Hai");
        assert_eq!(out[2].icon, "i2");
    }

    #[test]
    fn merge_packs_owned_thieu_ten_duoc_danh_so() {
        let owned = [77];
        let out = merge_packs(&[], &owned, &[]);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].name, "Bộ 77");
        assert!(out[0].icon.is_empty());
    }

    #[test]
    fn merge_packs_bo_sung_meta_placeholder_tu_kho() {
        // Bộ lưu khi kho chưa nạp: tên placeholder "Bộ 9", icon trống.
        let saved = vec![StickerPack {
            id: 9,
            name: "Bộ 9".into(),
            ..Default::default()
        }];
        let store = vec![StickerPack {
            id: 9,
            name: "Mèo Cảnh".into(),
            icon: "https://i9".into(),
            total: 24,
            ..Default::default()
        }];
        let out = merge_packs(&saved, &[], &store);
        assert_eq!(out.len(), 1);
        // Tên/icon/total được BỔ SUNG từ kho đúng id — không còn "Bộ 9" mồ côi.
        assert_eq!(out[0].name, "Mèo Cảnh");
        assert_eq!(out[0].icon, "https://i9");
        assert_eq!(out[0].total, 24);
        // Tên thật của bộ đã lưu → giữ nguyên, không bị kho ghi đè.
        let real = vec![StickerPack {
            id: 9,
            name: "Tên đã lưu".into(),
            icon: "old".into(),
            total: 5,
            ..Default::default()
        }];
        let out = merge_packs(&real, &[], &store);
        assert_eq!(out[0].name, "Tên đã lưu");
        assert_eq!(out[0].total, 5);
        // Kho không có meta → vẫn fallback "Bộ {id}".
        let out = merge_packs(&saved, &[], &[]);
        assert_eq!(out[0].name, "Bộ 9");
    }

    #[test]
    fn recent_king_serde_roundtrip_giu_type_goc() {
        // File cũ không có kind → default 0; file mới giữ type gốc.
        let txt = r#"{"packs":[],"recent":[{"id":5,"cat_id":9},{"id":6,"cat_id":9,"kind":2}]}"#;
        let f = packs_file_from_json(txt).expect("parse recent");
        assert_eq!(f.recent[0].kind, 0, "file cũ default 0");
        assert_eq!(f.recent[1].kind, 2);
        let txt2 = serde_json::to_string(&f).unwrap();
        let f2 = packs_file_from_json(&txt2).expect("roundtrip");
        assert_eq!(f2.recent[1].kind, 2, "kind sống qua persist");
    }

    #[test]
    fn gif_preview_dung_file_gif_thay_thumb_p() {
        // Server trả thumb `.p` + href `.gif`: bubble
        // phải render chính file .gif để giữ animation.
        let row = json!({
            "from": "them", "text": "[GIF]", "sender": "An", "ts": 1,
            "msg_type": "chat.gif",
            "content": r#"{"thumb":"https://s120-ava-talk.zadn.vn/g.p","href":"https://s120-ava-talk.zadn.vn/g.gif"}"#,
            "msgId": "1", "cliMsgId": "2",
        });
        let m = message_from_row(&row);
        let a = m.attachment.expect("phải có attachment");
        assert_eq!(a.kind, "gif");
        assert_eq!(a.url, "https://s120-ava-talk.zadn.vn/g.gif");
        assert_eq!(
            a.thumb, a.url,
            "preview phải là file .gif, không phải thumb .p"
        );
        // Ảnh thường: thumb giữ nguyên (không dính nhánh gif).
        let photo = json!({
            "from": "them", "text": "[Ảnh]", "sender": "", "ts": 1,
            "msg_type": "chat.photo",
            "content": r#"{"thumb":"https://s120-ava-talk.zadn.vn/a.jpg","href":"https://s120-ava-talk.zadn.vn/b.jpg"}"#,
            "msgId": "3", "cliMsgId": "4",
        });
        let m = message_from_row(&photo);
        let a = m.attachment.expect("phải có attachment");
        assert_eq!(a.kind, "image");
        assert_eq!(a.thumb, "https://s120-ava-talk.zadn.vn/a.jpg");
    }

    // --- sprite: chọn asset nét + background-size theo lưới map ---

    fn png_bytes(w: u32, h: u32) -> Vec<u8> {
        let mut v = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A].to_vec();
        v.extend(13u32.to_be_bytes());
        v.extend(b"IHDR");
        v.extend(w.to_be_bytes());
        v.extend(h.to_be_bytes());
        v.extend([8u8, 6, 0, 0, 0]);
        v.extend([0u8; 4]);
        v
    }

    fn webp_vp8x_bytes(w: u32, h: u32) -> Vec<u8> {
        let mut v = b"RIFF\x00\x00\x00\x00WEBPVP8X".to_vec();
        v.extend(10u32.to_le_bytes());
        v.extend([0u8; 4]);
        let enc = |n: u32| [n as u8, (n >> 8) as u8, (n >> 16) as u8];
        v.extend(enc(w - 1));
        v.extend(enc(h - 1));
        v
    }

    fn webp_vp8l_bytes(w: u32, h: u32) -> Vec<u8> {
        let mut v = b"RIFF\x00\x00\x00\x00WEBPVP8L".to_vec();
        v.extend(5u32.to_le_bytes());
        v.push(0x2F);
        let wb = (w - 1) as u16;
        let hb = (h - 1) as u16;
        let b0 = wb as u8;
        let b1 = ((wb >> 8) as u8 & 0x3F) | ((hb as u8 & 0x3) << 6);
        let b2 = ((hb >> 2) & 0xFF) as u8;
        let b3 = ((hb >> 10) & 0x0F) as u8;
        v.extend([b0, b1, b2, b3]);
        v
    }

    #[test]
    fn image_dims_doc_dung_png_va_webp() {
        assert_eq!(image_dims(&png_bytes(3264, 2624)), Some((3264, 2624)));
        assert_eq!(image_dims(&webp_vp8x_bytes(683, 549)), Some((683, 549)));
        assert_eq!(image_dims(&webp_vp8l_bytes(683, 549)), Some((683, 549)));
        // Header sai / file rỗng → None.
        assert_eq!(image_dims(b"not an image"), None);
        assert_eq!(image_dims(&[]), None);
    }

    #[test]
    fn sprite_chon_ban_phan_giai_cao_nhat() {
        // webp 683×549 (bản thu nhỏ) đứng trước png 3264×2624 → chọn PNG.
        let cands = vec![
            ("image/webp".to_string(), webp_vp8x_bytes(683, 549)),
            ("image/png".to_string(), png_bytes(3264, 2624)),
        ];
        let (i, mime, dims) = pick_sprite_asset(&cands).expect("chọn được");
        assert_eq!(i, 1, "PNG 3264×2624 thắng webp thu nhỏ");
        assert_eq!(mime, "image/png");
        assert_eq!(dims, (3264, 2624));
        // Không đọc được dims ở bản nào → dùng bản đọc được đầu tiên.
        let cands = vec![("image/png".to_string(), b"junk".to_vec())];
        assert!(pick_sprite_asset(&cands).is_some());
        assert!(pick_sprite_asset(&[]).is_none());
    }

    #[test]
    fn sprite_grid_va_bg_size_theo_map() {
        // Map chuẩn Zalo: 51 cột (bước x 2%), 41 hàng (bước y 2.5%).
        let mut entries: Vec<EmojiEntry> = Vec::new();
        for col in 0..51usize {
            for row in 0..41usize {
                entries.push(EmojiEntry {
                    code: format!("e{col}-{row}"),
                    pos: format!("{}% {}%", col as f64 * 2.0, row as f64 * 2.5),
                    index: entries.len() + 1,
                });
            }
        }
        let (cols, rows) = sprite_grid(&entries);
        assert_eq!(cols, 51);
        assert_eq!(rows, 41);
        assert_eq!(sprite_bg_size(51), "5100% auto");
        // Lưới 4 cột (bước 100/3 %) → background-size 400%.
        let small: Vec<EmojiEntry> = [0.0, 100.0 / 3.0, 200.0 / 3.0, 100.0]
            .iter()
            .map(|x| EmojiEntry {
                code: "e".into(),
                pos: format!("{x}% 0%"),
                index: 1,
            })
            .collect();
        let (cols, _) = sprite_grid(&small);
        assert_eq!(cols, 4);
        assert_eq!(sprite_bg_size(4), "400% auto");
        // Map trống → fallback lưới Zalo hiện hành.
        assert_eq!(sprite_grid(&[]), (51, 41));
        // 1 cột → không chia 0.
        assert_eq!(sprite_bg_size(1), "5100% auto");
    }

    #[test]
    fn sprite_map_that_va_asset_giong_nhau_51_cot_64px() {
        // Map THẬT của repo + asset THẬT: lưới suy từ map (51 cột) phải khớp
        // kích thước asset (3264×2624 → ô vuông 64px). Đây là契约 giữa map,
        // asset và background-size sinh ra — kéo lệch là emoji lệch ô.
        let map = include_str!("../../ui/assets/emoji-map.json");
        let v: Value = serde_json::from_str(map).expect("map json");
        let entries: Vec<EmojiEntry> = v
            .as_object()
            .expect("map object")
            .into_iter()
            .enumerate()
            .map(|(i, (code, pos))| EmojiEntry {
                code: code.clone(),
                pos: pos.as_str().unwrap_or_default().to_string(),
                index: i + 1,
            })
            .collect();
        let (cols, rows) = sprite_grid(&entries);
        assert_eq!(cols, 51, "số cột suy từ map phải là 51");
        assert_eq!(rows, 41);
        // Asset gốc: PNG 3264×2624 → 3264/51 = 64 = 2624/41 (ô vuông).
        let png = include_bytes!("../../ui/assets/emoji-sprite.png");
        let (w, h) = image_dims(png).expect("png dims");
        assert_eq!((w, h), (3264, 2624));
        assert_eq!(
            sprite_bg_size(cols),
            "5100% auto",
            "bg-size khớp công thức 100×cols"
        );
        // WebP thu nhỏ (683×549) cùng lưới nhưng bị loại khi có PNG.
        let webp = include_bytes!("../../ui/assets/emoji-sprite.webp");
        assert_eq!(image_dims(webp), Some((683, 549)));
    }

    #[test]
    fn emoji_lookup_khop_goc_va_trim() {
        // Map Zalo hiện hành: khoá KHÔNG kèm space (":-(("), server trả mã
        // kèm space cuối → trim khớp.
        let mut map = HashMap::new();
        map.insert(":-((".to_string(), "84% 2.5%".to_string());
        map.insert("/-heart".to_string(), "84% 72.5%".to_string());
        // Bản map kèm space cuối (biến thể dữ liệu) → khớp cả 2 hướng.
        let mut spaced = HashMap::new();
        spaced.insert(":-(( ".to_string(), "84% 2.5%".to_string());
        for m in [&map, &spaced] {
            assert_eq!(
                emoji_lookup(m, ":-(( ").as_deref(),
                Some("84% 2.5%"),
                "mã server kèm space vẫn khớp"
            );
            assert_eq!(
                emoji_lookup(m, ":-((").as_deref(),
                Some("84% 2.5%"),
                "mã trim khớp map 2 kiểu khoá"
            );
        }
        assert_eq!(
            emoji_lookup(&map, "/-heart").as_deref(),
            Some("84% 72.5%")
        );
        // Mã lạ / rỗng / vị trí rỗng → None (caller fallback unicode).
        assert_eq!(emoji_lookup(&map, "/-kiss2"), None);
        assert_eq!(emoji_lookup(&map, ""), None);
        assert_eq!(emoji_lookup(&map, ":- (("), None, "chỉ trim mép");
        let mut m2 = HashMap::new();
        m2.insert("x".to_string(), "  ".to_string());
        assert_eq!(emoji_lookup(&m2, "x"), None, "pos rỗng coi như không có");
    }

    #[test]
    fn toggle_pack_khong_tao_ban_trung() {
        let pack = StickerPack { id: 5, name: "Năm".into(), ..Default::default() };
        // Chưa có → thêm 1 lần.
        let (list, added) = toggle_pack_in_list(Vec::new(), &pack);
        assert!(added);
        assert_eq!(list.len(), 1);
        // Toggle lần nữa (đã có) → xoá, không nhân đôi.
        let (list, added) = toggle_pack_in_list(list, &pack);
        assert!(!added);
        assert!(list.is_empty());
        // Thêm 2 lần liên tiếp vẫn chỉ 1 bản ghi.
        let (list, _) = toggle_pack_in_list(Vec::new(), &pack);
        let (list, added) = toggle_pack_in_list(list, &pack);
        assert!(!added, "đã có sẵn → toggle là xoá, không thêm bản ghi thứ hai");
        assert!(list.is_empty());
    }

    #[test]
    fn recent_dedupes_cap_24_moi_nhat_len_dau() {
        let mut list = Vec::new();
        for id in 1..=30 {
            list = note_recent_in_list(list, id, 100 + id, 7);
        }
        assert_eq!(list.len(), 24, "cap 24 như Zalo");
        assert_eq!(list[0].id, 30, "mới nhất lên đầu");
        assert_eq!(list[23].id, 7);
        // Dùng lại sticker cũ → về đầu, không nhân đôi.
        let len = list.len();
        list = note_recent_in_list(list, 22, 122, 2);
        assert_eq!(list.len(), len, "không double count");
        assert_eq!(list[0].id, 22);
        assert_eq!(list[0].kind, 2, "type gốc được giữ để gửi lại đúng loại");
        // id rác bỏ qua.
        assert_eq!(note_recent_in_list(list.clone(), 0, 0, 7), list);
        assert_eq!(note_recent_in_list(list, -3, 0, 7).len(), 24);
    }

    #[test]
    fn packs_file_doc_cu_ca_dinh_dang_cu_va_moi() {
        // Định dạng cũ: mảng Vec<StickerPack>.
        let old = r#"[{"id": 10, "name": "Mèo", "icon": "i.png"}]"#;
        let f = packs_file_from_json(old).expect("parse mảng cũ");
        assert_eq!(f.packs.len(), 1);
        assert_eq!(f.packs[0].id, 10);
        assert!(f.recent.is_empty());
        // Định dạng v2: object packs + recent.
        let new = r#"{
            "packs": [{"id": 11, "name": "Chó", "icon": "", "price": 0, "total": 0}],
            "recent": [{"id": 5, "cat_id": 9}]
        }"#;
        let f = packs_file_from_json(new).expect("parse v2");
        assert_eq!(f.packs[0].id, 11);
        assert_eq!(f.recent.len(), 1);
        assert_eq!(f.recent[0].cat_id, 9);
        // Rác: id <= 0 và bản ghi trùng bị lọc.
        let bad = r#"[
            {"id": 0, "name": "a"}, {"id": -1, "name": "b"},
            {"id": 3, "name": "c"}, {"id": 3, "name": "d"}
        ]"#;
        let f = packs_file_from_json(bad).expect("parse rác");
        assert_eq!(f.packs.len(), 1);
        assert_eq!(f.packs[0].name, "c");
        assert!(packs_file_from_json("junk").is_none());
    }

    #[test]
    fn group_hits_theo_bo_giu_thu_tu_khong_double_count() {
        let hits = vec![
            StickerHit { id: 1, cat_id: 10, kind: 7, url: String::new() },
            StickerHit { id: 2, cat_id: 11, kind: 7, url: String::new() },
            StickerHit { id: 1, cat_id: 10, kind: 7, url: String::new() }, // trùng id trong bộ → bỏ
            StickerHit { id: 3, cat_id: 10, kind: 7, url: String::new() },
            StickerHit { id: 0, cat_id: 12, kind: 7, url: String::new() }, // id rác → bỏ
        ];
        let groups = group_hits_by_pack(&hits);
        assert_eq!(groups.len(), 2, "2 bộ theo lần đầu gặp");
        assert_eq!(groups[0].0, 10);
        assert_eq!(groups[0].1.len(), 2, "1 và 3, không đếm đôi sticker 1");
        assert_eq!(groups[1].0, 11);
        assert_eq!(groups[1].1.len(), 1);
    }

    #[test]
    fn pack_display_name_uu_tien_cua_toi_roi_kho() {
        let mine = vec![StickerPack { id: 1, name: "Của tôi".into(), ..Default::default() }];
        let store = vec![
            StickerPack { id: 1, name: "Kho-trùng".into(), ..Default::default() },
            StickerPack { id: 2, name: "Trong kho".into(), ..Default::default() },
        ];
        assert_eq!(pack_display_name(1, &mine, &store), "Của tôi");
        assert_eq!(pack_display_name(2, &mine, &store), "Trong kho");
        assert_eq!(pack_display_name(3, &mine, &store), "Bộ 3");
        // Tên rỗng trong mine → rơi xuống kho.
        let empty = vec![StickerPack { id: 2, name: String::new(), ..Default::default() }];
        assert_eq!(pack_display_name(2, &empty, &store), "Trong kho");
    }

    #[test]
    fn emoji_rows_bo_nhom_87_145_va_ma_an_cap_1440() {
        // Dựng map giả 1500 key; key 87..145 là alias, 3 key ẩn, quá 1440 bỏ.
        let mut entries: Vec<EmojiEntry> = Vec::new();
        for i in 1..=1500usize {
            entries.push(EmojiEntry {
                code: format!("e{i}"),
                pos: "0% 0%".to_string(),
                index: i,
            });
        }
        // Cài mã ẩn đúng vị trí của map thật.
        entries[86].code = ":-|".into(); // index 87 (1-based)
        entries[87].code = ":+".into();
        entries[88].code = ";8".into();
        entries[1439].code = "/-jj".into(); // index 1440
        let rows = zalo_emoji_rows(&entries);
        let count = rows.len();
        // Duyệt đúng 1440 key (cap theo chỉ số gốc); bỏ 59 dải 87..=145 và
        // 1 mã ẩn ở 1440 → giữ 1380.
        assert_eq!(count, 1380, "skip 87..=145 + mã ẩn, cap theo chỉ số gốc");
        let idxs: Vec<usize> = rows.iter().map(|(i, _, _)| *i).collect();
        assert!(idxs.contains(&86));
        assert!(!idxs.contains(&87), "dải alias 87..145 bị bỏ");
        assert!(!idxs.contains(&145));
        assert!(idxs.contains(&146));
        assert!(!idxs.contains(&1440), "mã ẩn /-jj bị bỏ");
        assert!(!idxs.contains(&1441), "quá cap 1440 bị bỏ");
        // Không trùng code.
        let codes: Vec<&str> = rows.iter().map(|(_, c, _)| c.as_str()).collect();
        assert_eq!(codes.len(), rows.len(), "không có row nhân đôi");
        // Vị trí rỗng bị bỏ.
        let with_empty = vec![EmojiEntry { code: "x".into(), pos: String::new(), index: 5 }];
        assert!(zalo_emoji_rows(&with_empty).is_empty());
    }

    #[test]
    fn emoji_group_label_theo_bang_zalo() {
        assert_eq!(emoji_group_label(1), "Cảm xúc");
        assert_eq!(emoji_group_label(86), "Con người");
        assert_eq!(emoji_group_label(290), "Tự nhiên");
        assert_eq!(emoji_group_label(437), "Đồ ăn");
        assert_eq!(emoji_group_label(504), "Hoạt động");
        assert_eq!(emoji_group_label(561), "Du lịch");
        assert_eq!(emoji_group_label(676), "Đồ vật");
        assert_eq!(emoji_group_label(854), "Biểu tượng");
        assert_eq!(emoji_group_label(1124), "Quốc gia");
        assert_eq!(emoji_group_label(1440), "Quốc gia");
    }

    #[test]
    fn emoji_map_giu_thu_tu_goc() {
        // Nhóm emoji Zalo đánh theo CHỈ SỐ key — serde_json phải giữ thứ tự
        // chèn (feature `preserve_order` bật ở zalo-app, unify toàn graph).
        let v = serde_json::from_str::<Value>(r#"{"b":1,"a":2,"c":3}"#).unwrap();
        let keys: Vec<String> = v.as_object().unwrap().keys().cloned().collect();
        assert_eq!(keys, vec!["b", "a", "c"], "serde_json mất preserve_order!");
    }

    #[test]
    fn img_cache_chan_lai_url_loi_60_giay() {
        let mut c = ImgCache::default();
        // Chưa có gì → phải fetch.
        assert!(img_fetch_decision(&c, "u", 100).is_err());
        // Lưu URI thành công → dùng cache, không fetch.
        c.ok.insert("u".into(), "data:..".into());
        assert_eq!(img_fetch_decision(&c, "u", 100).unwrap(), Some("data:..".into()));
        // URL lỗi bị chặn tới hạn end.
        c.fail.insert("bad".into(), 160);
        assert_eq!(img_fetch_decision(&c, "bad", 100).unwrap(), None, "đang bị chặn");
        // Hết hạn → fetch lại.
        assert!(img_fetch_decision(&c, "bad", 161).is_err());
    }

    #[test]
    fn preview_theo_loai_tin() {
        let mut m = Message {
            kind: "chat.photo".into(),
            text: "caption".into(),
            ..Default::default()
        };
        assert_eq!(preview_text(&m), "caption");
        m.text.clear();
        assert_eq!(preview_text(&m), "[Ảnh]");
        m.text = "caption".into();
        m.kind = "chat.sticker".into();
        assert_eq!(preview_text(&m), "[Sticker]");
        m.kind = "webchat".into();
        assert_eq!(preview_text(&m), "caption");
    }

    #[test]
    fn preview_rich_oa_dung_title_khi_text_rong() {
        // OA webcontent: text server trả thường "[Tin nhắn]" trống → preview
        // lấy title/subtitle/paragraph từ model rich.
        let mut m = Message {
            kind: "chat.webcontent".into(),
            text: String::new(),
            rich: Some(zalo_app::rich::RichMessage {
                title: "Ưu đãi cuối tuần".into(),
                subtitle: "Từ OA Mini Shop".into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        assert_eq!(preview_text(&m), "Ưu đãi cuối tuần");
        m.rich.as_mut().unwrap().title.clear();
        assert_eq!(preview_text(&m), "Từ OA Mini Shop");
        // Không title/subtitle → đoạn text block đầu.
        let mut m2 = Message {
            kind: "chat.webcontent.v2".into(),
            text: String::new(),
            rich: Some(zalo_app::rich::RichMessage {
                blocks: vec![zalo_app::rich::RichBlock::Paragraph(
                    zalo_app::rich::RichInline::from_text("Nhắn tin để nhận quà"),
                )],
                ..Default::default()
            }),
            ..Default::default()
        };
        assert_eq!(preview_text(&m2), "Nhắn tin để nhận quà");
        // Rich hoàn toàn rỗng → vẫn fallback "[Tin nhắn]".
        m2.rich = Some(zalo_app::rich::RichMessage::default());
        assert_eq!(preview_text(&m2), "[Tin nhắn]");
        // Text không rỗng → text thắng, không bị rich đè.
        m2.text = "có chữ rồi".into();
        assert_eq!(preview_text(&m2), "có chữ rồi");
    }

    #[test]
    fn img_memo_negative_cache_backoff_va_reset() {
        let mut map: HashMap<String, ImageMemoEntry> = HashMap::new();
        let url = "https://cdn.zadn.vn/404.png";
        let t0 = std::time::Instant::now();

        // Lần fail đầu: ghi negative-cache TTL 10'.
        img_record(&mut map, url, None, t0);
        assert!(matches!(img_hit(&map, url, t0), ImgHit::Ready(None)));
        assert!(matches!(img_hit(&map, url, t0 + std::time::Duration::from_secs(599)), ImgHit::Ready(None)));
        // Hết TTL → Miss → được phép fetch lại.
        assert!(matches!(img_hit(&map, url, t0 + std::time::Duration::from_secs(601)), ImgHit::Miss));

        // Fail lần 2 → TTL 20'; lần 3 → 40'; lần 4 → trần 60'.
        img_record(&mut map, url, None, t0);
        img_record(&mut map, url, None, t0);
        img_record(&mut map, url, None, t0);
        let e = map.get(url).unwrap();
        assert_eq!(e.failures, 4);
        assert_eq!(img_fail_ttl(1), 600);
        assert_eq!(img_fail_ttl(2), 1_200);
        assert_eq!(img_fail_ttl(3), 2_400);
        assert_eq!(img_fail_ttl(4), 3_600);
        assert_eq!(img_fail_ttl(9), IMG_FAIL_MAX_SECS);

        // Thành công → uri vĩnh viễn + failures reset về 0.
        img_record(&mut map, url, Some("data:image/png;base64,x".into()), t0);
        let e = map.get(url).unwrap();
        assert_eq!(e.failures, 0);
        assert!(matches!(
            img_hit(&map, url, t0 + std::time::Duration::from_secs(9_999)),
            ImgHit::Ready(_)
        ));
    }

    #[test]
    fn parse_anh_gif_video_giu_href_goc_cho_lightbox() {
        // Ảnh: `url` là thumb, `href` giữ bản gốc — lightbox mở full.
        let m = message_from_row(&json!({
            "msg_type": "chat.photo",
            "content": r#"{"thumb":"https://z/t.jxl","href":"https://z/full.jxl"}"#,
        }));
        let a = m.attachment.clone().unwrap();
        assert_eq!(a.kind, "image");
        assert_eq!(a.url, "https://z/t.jxl");
        assert_eq!(a.href, "https://z/full.jxl");

        // Video: href là file mp4 thật (poster nằm ở thumb).
        let m = message_from_row(&json!({
            "msg_type": "chat.video.msg",
            "content": r#"{"thumb":"https://z/poster.jxl","href":"https://z/v.mp4"}"#,
        }));
        let a = m.attachment.unwrap();
        assert_eq!(a.kind, "video");
        assert_eq!(a.href, "https://z/v.mp4");

        // GIF dạng mp4 (chat.gif href .mp4): url = thumb (ảnh tĩnh), href = mp4
        // — media_src chọn nhánh video dựa trên href này.
        let m = message_from_row(&json!({
            "msg_type": "chat.gif",
            "content": r#"{"thumb":"https://z/g.jxl","href":"https://z/g.mp4"}"#,
        }));
        let a = m.attachment.unwrap();
        assert_eq!(a.kind, "gif");
        assert_eq!(a.url, "https://z/g.jxl");
        assert_eq!(a.href, "https://z/g.mp4");

        // GIF file .gif: url dùng chính file gif thay vì thumb `.p`.
        let m = message_from_row(&json!({
            "msg_type": "chat.gif",
            "content": r#"{"thumb":"https://z/g.p","href":"https://z/g.gif"}"#,
        }));
        let a = m.attachment.unwrap();
        assert_eq!(a.kind, "gif");
        assert_eq!(a.url, "https://z/g.gif");
        assert_eq!(a.href, "https://z/g.gif");
    }

    #[test]
    fn img_bucket_va_cache_key_tach_thumb_full() {
        // 0 → "orig" (Lightbox gốc); ≤560 → "s" (avatar/sticker/grid);
        // 561..=1080 → "m" (bubble preview 720/960); >1080 → "l" — không bao giờ trộn cache!
        assert_eq!(img_bucket(0), "orig");
        assert_eq!(img_bucket(56), "s");
        assert_eq!(img_bucket(130), "s");
        assert_eq!(img_bucket(560), "s");
        assert_eq!(img_bucket(561), "m");
        assert_eq!(img_bucket(720), "m");
        assert_eq!(img_bucket(960), "m");
        assert_eq!(img_bucket(1080), "m");
        assert_eq!(img_bucket(1400), "l");
        assert_eq!(img_cache_key("https://z/a.jxl", 0), "https://z/a.jxl#orig");
        assert_eq!(img_cache_key("https://z/a.jxl", 560), "https://z/a.jxl#s");
        assert_eq!(img_cache_key("https://z/a.jxl", 960), "https://z/a.jxl#m");
        assert_eq!(img_cache_key("https://z/a.jxl", 1400), "https://z/a.jxl#l");
        // Bubble preview (720/960) và Lightbox (0 / 1600) PHẢI khác khoá!
        assert_ne!(img_cache_key("https://z/a.jpg", 720), img_cache_key("https://z/a.jpg", 0));
        assert_ne!(img_cache_key("https://z/a.jpg", 960), img_cache_key("https://z/a.jpg", 0));
        assert_ne!(img_cache_key("https://z/a.jpg", 720), img_cache_key("https://z/a.jpg", 1600));
        // Hai Img cùng URL nhưng khác cỡ → 2 khoá riêng, không trộn cache.
        assert_ne!(img_cache_key("https://z/a.jxl", 320), img_cache_key("https://z/a.jxl", 1400));
        // Cùng cỡ → cùng khoá (dedupe in-flight).
        assert_eq!(img_cache_key("https://z/a.jxl", 320), img_cache_key("https://z/a.jxl", 320));
    }

    #[test]
    fn photo_attachment_prefers_params_hd_over_compressed_href() {
        let m = message_from_row(&serde_json::json!({
            "msg_type": "chat.photo",
            "text": "[Ảnh]",
            "content": serde_json::json!({
                "href": "https://f20-zpc.zdn.vn/1/normal.jpg",
                "thumb": "https://t-f20-zpc.zdn.vn/1/thumb.jpg",
                "params": "{\"hd\":\"https://b-f11-zpc.zdn.vn/1/hd.jpg\",\"width\":1915,\"height\":592}"
            }).to_string()
        }));
        let att = m.attachment.expect("attachment");
        assert_eq!(att.href, "https://b-f11-zpc.zdn.vn/1/hd.jpg");
        assert_eq!(att.thumb, "https://t-f20-zpc.zdn.vn/1/thumb.jpg");
    }

    #[tokio::test]
    async fn image_data_uri_tu_choi_url_khong_hop_le_truoc_network() {
        assert_eq!(image_data_uri("", 300).await, None);
        assert_eq!(image_data_uri("http://insecure.zadn.vn/a.png", 300).await, None);
        assert_eq!(image_data_uri("javascript:alert(1)", 300).await, None);
        // data URI đi thẳng, không fetch.
        assert_eq!(
            image_data_uri("data:image/png;base64,AAA", 300).await.as_deref(),
            Some("data:image/png;base64,AAA")
        );
    }

    #[test]
    fn map_reaction_emoji() {
        assert_eq!(reaction_emoji("/-strong"), "👍");
        assert_eq!(reaction_emoji(":>"), "😆");
        assert_eq!(reaction_emoji("/-heart"), "❤️");
    }

    #[test]
    fn parse_gif_items_zalo_data_list() {
        let payload = json!({
            "data_list": [{
                "id": "3000000000000000001",
                "original": {"width": 461, "height": 498, "url": "https://zgif-v2.zdn.vn/a2334ca777e29ebcc7f3.gif"},
                "normal": {"width": 230, "height": 249, "url": "https://zgif-v2.zdn.vn/small.gif"},
                "hd": {"width": 461, "height": 498, "url": "https://zgif-v2.zdn.vn/hd.gif"}
            }]
        });
        let items = parse_gif_items(&payload);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].id, "3000000000000000001");
        assert_eq!(items[0].url, "https://zgif-v2.zdn.vn/a2334ca777e29ebcc7f3.gif");
        assert_eq!(items[0].preview, "https://zgif-v2.zdn.vn/small.gif");
        assert_eq!(items[0].width, 461);
        assert_eq!(items[0].height, 498);
    }

    #[test]
    fn classify_msg_receipts_separates_seen_and_delivered_by_global_id() {
        let m = Message {
            id: "1000".into(),
            cli_id: "c1".into(),
            mine: true,
            text: "Alo".into(),
            ts: 1700000000000,
            ..Default::default()
        };
        let entries = vec![
            MsgStatusEntry {
                uid: "u1".into(),
                name: "Lan".into(),
                avatar: String::new(),
                seen_msg_id: 1005,
                deliver_msg_id: 1005,
                updated_ts: 1,
            },
            MsgStatusEntry {
                uid: "u2".into(),
                name: "Minh".into(),
                avatar: String::new(),
                seen_msg_id: 990,
                deliver_msg_id: 1002,
                updated_ts: 1,
            },
            MsgStatusEntry {
                uid: "u3".into(),
                name: "Nam".into(),
                avatar: String::new(),
                seen_msg_id: 500,
                deliver_msg_id: 800,
                updated_ts: 1,
            },
        ];
        let members = vec![
            GroupMember { uid: "u1".into(), name: "Lan".into(), ..Default::default() },
            GroupMember { uid: "u2".into(), name: "Minh".into(), ..Default::default() },
            GroupMember { uid: "u3".into(), name: "Nam".into(), ..Default::default() },
            GroupMember { uid: "me".into(), name: "Tôi".into(), ..Default::default() },
        ];
        let rep = classify_msg_receipts(&m, &entries, "me", "", "", true, &members);
        assert_eq!(rep.overall, "Đã xem");
        assert_eq!(rep.seen.len(), 1);
        assert_eq!(rep.seen[0].uid, "u1");
        assert_eq!(rep.delivered.len(), 1);
        assert_eq!(rep.delivered[0].uid, "u2");
        assert_eq!(rep.unseen.len(), 1);
        assert_eq!(rep.unseen[0].uid, "u3");
    }

    #[test]
    fn img_cache_key_preserves_sticker_eid_and_strips_auth_tokens() {
        let k1 = img_cache_key(
            "https://zalo-api.zadn.vn/api/emoticon/sticker/webpc?eid=45678&size=130&sig=abc",
            130,
        );
        let k2 = img_cache_key(
            "https://zalo-api.zadn.vn/api/emoticon/sticker/webpc?eid=99999&size=130&sig=xyz",
            130,
        );
        let k1_reauth = img_cache_key(
            "https://zalo-api.zadn.vn/api/emoticon/sticker/webpc?size=130&eid=45678&token=newtok",
            130,
        );
        assert_ne!(k1, k2, "hai sticker eid khác nhau tuyệt đối không được trùng cache key");
        assert_eq!(k1, k1_reauth, "cùng eid nhưng khác token tạm phải dùng chung cache key");
    }

    #[test]
    fn parse_poll_value_reads_options_and_votes() {
        let v = json!({
            "poll_detail": {
                "poll_id": 778899,
                "question": "Trưa nay ăn gì?",
                "allow_multi_choices": true,
                "allow_add_new_option": true,
                "options": [
                    { "option_id": 1, "content": "Phở", "votes": 3, "voted": true },
                    { "option_id": 2, "content": "Bún chả", "votes": 2, "voted": false }
                ]
            }
        });
        let p = parse_poll_value(&v).expect("poll");
        assert_eq!(p.poll_id, 778899);
        assert_eq!(p.question, "Trưa nay ăn gì?");
        assert!(p.allow_multi);
        assert!(p.allow_add);
        assert_eq!(p.options.len(), 2);
        assert_eq!(p.total_votes, 5);
        assert!(p.options[0].voted);
        assert_eq!(p.options[1].content, "Bún chả");
    }

    #[test]
    fn message_from_row_and_preview_handle_all_14_synced_types() {
        let row = |kind: &str, text: &str, content: &str| {
            message_from_row(&json!({
                "id": 1,
                "direction": "them",
                "sender": "An",
                "text": text,
                "ts": 1_700_000_000_000_i64,
                "msg_type": kind,
                "content": content,
            }))
        };

        // 1. webchat
        let m = row("webchat", "Xin chào", "");
        assert_eq!(preview_text(&m), "Xin chào");

        // 2. chat.photo
        let m = row("chat.photo", "[Ảnh]", r#"{"href":"https://p/1.jpg","thumb":"https://p/t.jpg"}"#);
        assert_eq!(m.attachment.as_ref().unwrap().kind, "image");
        assert_eq!(preview_text(&m), "[Ảnh]");

        // 3. chat.sticker
        let m = row("chat.sticker", "", r#"{"catId":12045,"id":47629}"#);
        assert!(m.sticker.is_some());
        assert_eq!(preview_text(&m), "[Sticker]");

        // 4. chat.recommended (link / contact / call)
        let m_link = row(
            "chat.recommended",
            "[Liên kết]",
            r#"{"action":"recommened.link","href":"https://example.com","title":"Bài viết"}"#,
        );
        assert_eq!(m_link.attachment.as_ref().unwrap().kind, "link");
        assert_eq!(preview_text(&m_link), "[Liên kết]");

        let m_card = row(
            "chat.recommended",
            "[Danh thiếp]",
            r#"{"action":"recommened.user","title":"Minh","params":"123"}"#,
        );
        assert_eq!(m_card.attachment.as_ref().unwrap().kind, "contact");

        let m_call = row(
            "chat.recommended",
            "0:43",
            r#"{"action":"recommened.calltime","title":"sendBubbleMessage","params":"{\"calltype\":0,\"duration\":43}"}"#,
        );
        assert!(
            m_call.rich.is_none(),
            "cuộc gọi 1:1 không được bị RichCard chiếm chỗ"
        );
        assert_eq!(m_call.attachment.as_ref().unwrap().kind, "call");
        assert_eq!(preview_text(&m_call), "Cuộc gọi thoại");

        let m_miss = row(
            "chat.recommended",
            "Cuộc gọi nhỡ",
            r#"{"action":"recommened.misscall","title":"sendBubbleMessage","params":"{\"calltype\":1,\"duration\":0}"}"#,
        );
        assert!(
            m_miss.rich.is_none(),
            "cuộc gọi nhỡ không được bị RichCard chiếm chỗ"
        );
        assert_eq!(m_miss.attachment.as_ref().unwrap().kind, "call");

        let m_gcall = row(
            "chat.recommended",
            "[Cuộc gọi]",
            r#"{"action":"recommened.groupcall","title":"sendGroupCallMessage","description":"Cuộc gọi video nhóm","params":"{\"callId\":1448727589,\"type\":1,\"duration\":45}"}"#,
        );
        assert!(
            m_gcall.rich.is_none(),
            "cuộc gọi nhóm không được bị RichCard chiếm chỗ"
        );
        assert_eq!(m_gcall.attachment.as_ref().unwrap().kind, "call");
        assert!(m_gcall.attachment.as_ref().unwrap().detail.contains("groupcall"));

        let m_live_bubble = row(
            "chat.recommended",
            "Cuộc gọi",
            r#"{"title":"sendBubbleMessage","description":"Cuộc gọi","params":"{\"calltype\":0,\"duration\":12}"}"#,
        );
        assert!(
            m_live_bubble.rich.is_none(),
            "sendBubbleMessage không có action vẫn phải render call bubble"
        );
        assert_eq!(m_live_bubble.attachment.as_ref().unwrap().kind, "call");

        // 5. chat.list.action
        let m = row("chat.list.action", "Đăng nhập Zalo thành công", r#"{"action":"action.open.logindevices"}"#);
        assert_eq!(m.text, "Đăng nhập Zalo thành công");

        // 6. chat.undo
        let m = row("chat.undo", "Tin nhắn đã được thu hồi", r#"{"recalled":true}"#);
        assert_eq!(preview_text(&m), "Tin nhắn đã được thu hồi");

        // 7. share.file
        let m = row("share.file", "report.zip", r#"{"title":"report.zip","href":"https://f/r.zip"}"#);
        assert_eq!(m.attachment.as_ref().unwrap().kind, "file");

        // 8. group.poll
        let m = row("group.poll", "Tạo bình chọn: Ăn gì", r#"{"action":"create","params":"{\"pollId\":\"1\"}"}"#);
        assert_eq!(m.kind, "group.poll");

        // 9. chat.webcontent
        let m = row("chat.webcontent", "Nhắc hẹn: Họp", r#"{"params":"{\"item\":{\"title\":\"Họp\"}}"}"#);
        assert_eq!(m.kind, "chat.webcontent");

        // 10. chat.video.msg
        let m = row("chat.video.msg", "[Video]", r#"{"href":"https://v/a.mp4","thumb":"https://v/t.jpg"}"#);
        assert_eq!(m.attachment.as_ref().unwrap().kind, "video");
        assert_eq!(preview_text(&m), "[Video]");

        // 11. chat.location.new
        let m = row(
            "chat.location.new",
            "[Vị trí]",
            r#"{"params":"{\"latitude\":10.78,\"longitude\":106.75}","description":"95 Tạ Hiện"}"#,
        );
        assert_eq!(m.attachment.as_ref().unwrap().kind, "location");
        assert_eq!(preview_text(&m), "[Vị trí]");

        // 12. chat.gif
        let m = row("chat.gif", "[GIF]", r#"{"href":"https://g/a.gif","thumb":"https://g/a.gif"}"#);
        assert_eq!(m.attachment.as_ref().unwrap().kind, "gif");
        assert_eq!(preview_text(&m), "[GIF]");

        // 13. chat.voice
        let m = row(
            "chat.voice",
            "[Tin nhắn thoại]",
            r#"{"params":"{\"m4a\":\"https://v/a.aac\",\"duration\":4096}"}"#,
        );
        assert_eq!(m.attachment.as_ref().unwrap().kind, "voice");
        assert_eq!(preview_text(&m), "[Tin nhắn thoại]");

        // 14. chat.doodle
        let m = row("chat.doodle", "[Hình vẽ]", r#"{"href":"https://d/1.jpg","thumb":"https://d/1.jpg"}"#);
        assert_eq!(m.attachment.as_ref().unwrap().kind, "image");
        assert_eq!(m.attachment.as_ref().unwrap().title, "");
        assert_eq!(m.attachment.as_ref().unwrap().detail, "");
    }

    #[test]
    fn message_from_row_parses_mentions_from_content_and_property_ext() {
        // 1. Array directly inside content JSON (unsorted + numeric uid + @All -1)
        let m1 = message_from_row(&json!({
            "msg_type": "webchat",
            "text": "Chào @Nguyễn Văn A và @All",
            "content": r#"{"mentions":[{"uid":-1,"pos":22,"len":4},{"uid":"100234","pos":5,"len":13},{"uid":"bad","pos":0,"len":0}]}"#,
            "ts": 1_700_000_000_000_i64,
        }));
        assert_eq!(
            m1.mentions,
            vec![
                MentionSpan { uid: "100234".into(), pos: 5, len: 13 },
                MentionSpan { uid: "-1".into(), pos: 22, len: 4 },
            ]
        );

        // 2. JSON-encoded string in propertyExt.mentions
        let m2 = message_from_row(&json!({
            "msg_type": "webchat",
            "text": "@Bình xem nhé",
            "content": r#"{"propertyExt":{"mentions":"[{\"uid\":555,\"pos\":0,\"len\":5}]"}}"#,
            "ts": 1_700_000_000_001_i64,
        }));
        assert_eq!(
            m2.mentions,
            vec![MentionSpan { uid: "555".into(), pos: 0, len: 5 }]
        );

        // 3. Top-level row mentions (e.g. realtime event)
        let m3 = message_from_event(&json!({
            "msg_type": "webchat",
            "text": "Ping @An",
            "content": "",
            "mentions": [{"uid": "u9", "pos": 5, "len": 3}],
            "ts": 1_700_000_000_002_i64,
        }));
        assert_eq!(
            m3.mentions,
            vec![MentionSpan { uid: "u9".into(), pos: 5, len: 3 }]
        );

        // 4. Recalled message clears mentions
        let m4 = message_from_row(&json!({
            "msg_type": "chat.undo",
            "text": "Tin nhắn đã được thu hồi",
            "content": r#"{"mentions":[{"uid":"1","pos":0,"len":3}]}"#,
            "ts": 1_700_000_000_003_i64,
        }));
        assert!(m4.mentions.is_empty());
    }

    fn global_cache_test_lock() -> &'static Mutex<()> {
        static TEST_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
        TEST_LOCK.get_or_init(|| Mutex::new(()))
    }

    #[test]
    fn image_cache_is_bounded_at_512() {
        let mut map: HashMap<String, ImageMemoEntry> = HashMap::new();
        let base = std::time::Instant::now();
        for i in 0..(IMAGE_CACHE_MAX_ENTRIES + 120) {
            let key = format!("https://cdn.zadn.vn/img/{i}.png#s");
            let t = base + std::time::Duration::from_millis(i as u64);
            img_record(&mut map, &key, Some(format!("zasset://localhost/thumb/{i}.png")), t);
            assert!(map.len() <= IMAGE_CACHE_MAX_ENTRIES);
        }
        // Oldest entries must have been evicted, newest preserved.
        assert!(!map.contains_key("https://cdn.zadn.vn/img/0.png#s"));
        let newest = format!("https://cdn.zadn.vn/img/{}.png#s", IMAGE_CACHE_MAX_ENTRIES + 119);
        assert!(map.contains_key(&newest));
    }

    #[test]
    fn sticker_sprite_cache_is_bounded_at_256() {
        let mut cache = StickerSpriteCache::new();
        for id in 1..=((STICKER_SPRITE_CACHE_MAX as i64) + 50) {
            cache.insert(
                id,
                Some(StickerSpriteMeta {
                    uri: format!("zasset://localhost/thumb/s{id}.png"),
                    frames: 4,
                }),
            );
            assert!(cache.len() <= STICKER_SPRITE_CACHE_MAX);
        }
        assert_eq!(cache.len(), STICKER_SPRITE_CACHE_MAX);
        assert!(cache.get(&1).is_none());
        assert!(cache.get(&((STICKER_SPRITE_CACHE_MAX as i64) + 50)).is_some());
    }

    #[test]
    fn img_lock_cleans_up_on_drop_and_preserves_contended_entries() {
        let key_single = "test-lock-cleanup:single";
        {
            let _lease = img_lock(key_single);
            assert!(img_locks_map().lock().unwrap().contains_key(key_single));
        }
        assert!(
            !img_locks_map().lock().unwrap().contains_key(key_single),
            "single lease must be removed from LOCKS on drop"
        );

        let key_contended = "test-lock-cleanup:contended";
        let lease1 = img_lock(key_contended);
        let lease2 = img_lock(key_contended);
        assert!(std::sync::Arc::ptr_eq(&lease1.lock, &lease2.lock));
        drop(lease1);
        assert!(
            img_locks_map().lock().unwrap().contains_key(key_contended),
            "entry must remain while second lease is still alive"
        );
        drop(lease2);
        assert!(
            !img_locks_map().lock().unwrap().contains_key(key_contended),
            "entry must be cleaned up once last lease drops"
        );
    }

    #[test]
    fn update_thread_msg_cache_caps_at_45_tail_messages() {
        let _guard = global_cache_test_lock().lock().unwrap_or_else(|e| e.into_inner());
        let tid = "test-thread-cap-45";
        let msgs: Vec<Message> = (0..100)
            .map(|i| Message {
                id: format!("m{i}"),
                ts: 1000 + i as i64,
                text: format!("msg {i}"),
                ..Default::default()
            })
            .collect();
        update_thread_msg_cache(tid, &msgs);
        let cached = thread_msg_cache()
            .lock()
            .unwrap()
            .get(tid)
            .cloned()
            .expect("thread cached");
        assert_eq!(cached.len(), THREAD_MSG_CACHE_MAX_LEN);
        assert_eq!(cached.first().unwrap().id, "m55");
        assert_eq!(cached.last().unwrap().id, "m99");
        clear_all_caches();
    }

    #[test]
    fn clear_all_caches_clears_every_static_cache() {
        let _guard = global_cache_test_lock().lock().unwrap_or_else(|e| e.into_inner());

        update_thread_msg_cache("t1", &[Message::default()]);
        older_page_cache()
            .lock()
            .unwrap()
            .insert(("t1".into(), 123), vec![Message::default()]);
        thread_media_cache()
            .lock()
            .unwrap()
            .insert("t1".into(), Media::default());
        user_mini_cache()
            .lock()
            .unwrap()
            .insert("u1".into(), UserMini { name: "A".into(), avatar: String::new() });
        {
            let mut img_map = image_cache().lock().unwrap();
            img_record(
                &mut img_map,
                "https://cdn.zadn.vn/a.png#s",
                Some("zasset://localhost/thumb/a.png".into()),
                std::time::Instant::now(),
            );
        }
        sticker_sprite_cache().lock().unwrap().insert(99, None);
        emoji_cells_cache().lock().unwrap().insert((1, 2), vec![1, 2, 3]);
        {
            let mut slot = emoji_sheet_slot().lock().unwrap();
            slot.sheet = Some(image::DynamicImage::new_rgba8(2, 2));
        }
        *hello_sticker_cache().lock().unwrap() = Some(vec![StickerHit::default()]);
        suggest_stickers_cache()
            .lock()
            .unwrap()
            .insert("hi".into(), vec![StickerHit::default()]);
        {
            let mut lbl = labels_cache().lock().unwrap();
            lbl.version = 42;
            lbl.labels.clear();
        }
        note_friend_presence("u_presence_1", Some("online".into()));
        *aux_thread_cache().lock().unwrap() = (
            "u_prev".into(),
            vec!["p1".into()],
            vec!["h1".into()],
            vec!["a1".into()],
        );

        clear_all_caches();

        assert!(thread_msg_cache().lock().unwrap().is_empty());
        assert!(older_page_cache().lock().unwrap().is_empty());
        assert!(thread_media_cache().lock().unwrap().is_empty());
        assert!(user_mini_cache().lock().unwrap().is_empty());
        assert!(image_cache().lock().unwrap().is_empty());
        assert!(last_online_cache().lock().unwrap().is_empty());
        assert!(aux_thread_cache().lock().unwrap().0.is_empty());
        assert_eq!(sticker_sprite_cache().lock().unwrap().len(), 0);
        assert_eq!(emoji_cells_cache().lock().unwrap().len(), 0);
        assert!(emoji_sheet_slot().lock().unwrap().sheet.is_none());
        assert!(hello_sticker_cache().lock().unwrap().is_none());
        assert!(suggest_stickers_cache().lock().unwrap().is_empty());
        {
            let lbl = labels_cache().lock().unwrap();
            assert_eq!(lbl.version, 0);
            assert!(!lbl.labels.is_empty());
        }
    }

    #[test]
    fn compact_raw_for_ram_drops_giant_rich_html_and_preserves_ui_metadata() {
        let giant_oa = format!(r#"{{"zinstantData":"{}"}}"#, "x".repeat(4096));
        assert!(compact_raw_for_ram(giant_oa.clone(), true).is_empty());
        assert_eq!(compact_raw_for_ram(giant_oa.clone(), false), giant_oa);

        let giant_with_quote = format!(r#"{{"quote":{{}},"body":"{}"}}"#, "y".repeat(4096));
        assert_eq!(compact_raw_for_ram(giant_with_quote.clone(), true), giant_with_quote);

        let small = r#"{"title":"short"}"#.to_string();
        assert_eq!(compact_raw_for_ram(small.clone(), true), small);
    }

    #[test]
    fn update_thread_msg_cache_evicts_empty_and_invalidate_all_clears_msg_caches() {
        let _guard = global_cache_test_lock().lock().unwrap_or_else(|e| e.into_inner());
        clear_all_caches();

        // Không được lưu mảng rỗng vào cache (tránh đầu độc cache khi sync chưa đổ xong SQLite).
        update_thread_msg_cache("t_empty", &[]);
        assert!(!thread_msg_cache().lock().unwrap().contains_key("t_empty"));

        // Cập nhật rỗng lên hội thoại đã từng cache -> xoá khỏi cache để buộc đọc lại SQLite.
        update_thread_msg_cache("t1", &[Message::default()]);
        assert!(thread_msg_cache().lock().unwrap().contains_key("t1"));
        update_thread_msg_cache("t1", &[]);
        assert!(!thread_msg_cache().lock().unwrap().contains_key("t1"));

        // `invalidate_all_msg_caches` xả sạch 3 cache tin nhắn/media nhưng giữ user_mini_cache.
        update_thread_msg_cache("t2", &[Message::default()]);
        older_page_cache()
            .lock()
            .unwrap()
            .insert(("t2".into(), 100), vec![Message::default()]);
        thread_media_cache()
            .lock()
            .unwrap()
            .insert("t2".into(), Media::default());
        user_mini_cache()
            .lock()
            .unwrap()
            .insert("u_keep".into(), UserMini { name: "Keep".into(), avatar: String::new() });

        invalidate_all_msg_caches();

        assert!(thread_msg_cache().lock().unwrap().is_empty());
        assert!(older_page_cache().lock().unwrap().is_empty());
        assert!(thread_media_cache().lock().unwrap().is_empty());
        assert!(user_mini_cache().lock().unwrap().contains_key("u_keep"));
        clear_all_caches();
    }

    #[test]
    fn message_from_row_handles_bankcard_contact_caption_and_compacted_rtf() {
        // 1) zinstant.bankcard -> Attachment kind="bank" với data_url từ bubbleItem fallback.
        let bank_row = json!({
            "msg_type": "chat.webcontent",
            "text": "[Tài khoản ngân hàng]",
            "content": json!({
                "action": "zinstant.bankcard",
                "params": json!({
                    "bubbleItem": {"data_url": "https://zinst-stc.zadn.vn/static/3m/11845/abc"},
                    "customMsg": {"msg": "VCB 0123456789"}
                }).to_string()
            }).to_string(),
        });
        let m_bank = message_from_row(&bank_row);
        let att_b = m_bank.attachment.expect("bank attachment");
        assert_eq!(att_b.kind, "bank");
        assert_eq!(att_b.url, "https://zinst-stc.zadn.vn/static/3m/11845/abc");
        assert_eq!(att_b.detail, "VCB 0123456789");
        assert!(m_bank.rich.is_none());

        // 2) recommened.user -> lấy đủ phone, qrCodeUrl, gUid fallback và caption.
        let contact_row = json!({
            "msg_type": "chat.recommended",
            "text": "[Danh thiếp]",
            "content": json!({
                "action": "recommened.user",
                "title": "Nguyễn Văn A",
                "thumb": "https://s120-ava-talk.zadn.vn/a.jpg",
                "description": json!({
                    "phone": "0901234567",
                    "qrCodeUrl": "https://qr-talk.zdn.vn/1/qr.jpg",
                    "gUid": "987654321",
                    "caption": "Số liên hệ anh A nhé"
                }).to_string()
            }).to_string(),
        });
        let m_c = message_from_row(&contact_row);
        let att_c = m_c.attachment.expect("contact attachment");
        assert_eq!(att_c.kind, "contact");
        assert_eq!(att_c.detail, "0901234567");
        assert_eq!(att_c.url, "https://qr-talk.zdn.vn/1/qr.jpg");
        assert_eq!(att_c.href, "987654321");
        assert_eq!(m_c.text, "Số liên hệ anh A nhé");

        // 2b) recommened.user khi cột `text` cũ chứa JSON `{"phone":...,"qrCodeUrl":...}` không có caption:
        // tuyệt đối không rò rỉ JSON ra bong bóng hay sidebar preview (không biến thành "[Cuộc gọi]").
        let raw_json_desc = r#"{"phone":"0902881869","qrCodeUrl":"https:\/\/qr-talk.zdn.vn\/24\/3866654\/9cb2ebf4eeb807e65ea9.jpg"}"#;
        let contact_raw_text = json!({
            "msg_type": "chat.recommended",
            "text": raw_json_desc,
            "content": json!({
                "action": "recommened.user",
                "title": "Lan Phương",
                "thumb": "https://s120-ava-talk.zadn.vn/lp.jpg",
                "description": raw_json_desc,
                "params": "3866654"
            }).to_string(),
        });
        let m_lp = message_from_row(&contact_raw_text);
        assert_eq!(m_lp.text, "", "không được giữ nguyên chuỗi JSON thô của danh thiếp làm text");
        let att_lp = m_lp.attachment.as_ref().expect("contact attachment");
        assert_eq!(att_lp.kind, "contact");
        assert_eq!(att_lp.detail, "0902881869");
        assert_eq!(preview_text(&m_lp), "[Danh thiếp] Lan Phương");

        // 3) Compacted RTF (`action:"rtf"` không có `title` trong JSON, nội dung ở cột `text`).
        let rtf_row = json!({
            "msg_type": "webchat",
            "text": "Thông báo khẩn",
            "content": r#"{"action":"rtf","params":"{\"styles\":[{\"start\":0,\"len\":9,\"st\":\"b,c_db342e\"}],\"ver\":0}","remains":[]}"#,
        });
        let m_r = message_from_row(&rtf_row);
        let doc = m_r.rtf.expect("compacted rtf parsed via text fallback");
        assert_eq!(doc.lines[0].runs[0].text, "Thông báo");
        assert!(doc.lines[0].runs[0].bold);
        assert_eq!(doc.lines[0].runs[0].color.as_deref(), Some("#db342e"));
    }

    #[test]
    fn group_member_index_resolves_uid_and_never_collides_duplicate_display_names() {
        let members = vec![
            GroupMember {
                uid: "1001".into(),
                global: "G_MINH_1".into(),
                name: "Minh".into(),
                avatar: "https://ava/minh1.jpg".into(),
                admin: true,
            },
            GroupMember {
                uid: "1002".into(),
                global: "G_MINH_2".into(),
                name: "Minh".into(),
                avatar: "https://ava/minh2.jpg".into(),
                admin: false,
            },
            GroupMember {
                uid: "1003".into(),
                global: "G_LAN".into(),
                name: "Lan".into(),
                avatar: "https://ava/lan.jpg".into(),
                admin: false,
            },
        ];

        let idx = GroupMemberIndex::from_members(&members);

        // 1) Cùng tên "Minh" nhưng khác sender_uid/globalId -> phân biệt chính xác 100%, không bao giờ đụng nhau.
        assert_eq!(idx.resolve("1001", "Minh").map(|m| m.uid.as_str()), Some("1001"));
        assert_eq!(idx.resolve("1002", "Minh").map(|m| m.uid.as_str()), Some("1002"));
        assert_eq!(idx.resolve("G_MINH_2", "Minh").map(|m| m.uid.as_str()), Some("1002"));

        // 2) sender_uid khác rỗng nhưng nằm ngoài danh sách -> trả None (TUYỆT ĐỐI không fallback sang người trùng tên!).
        assert!(idx.resolve("9999", "Lan").is_none());
        assert!(idx.resolve("9999", "Minh").is_none());

        // 3) Tin lịch sử cũ mất sender_uid (""): chỉ fallback theo tên khi tên đó là DUY NHẤT trong nhóm.
        assert!(
            idx.resolve("", "Minh").is_none(),
            "2 thành viên trùng tên Minh không được đoán bừa khi thiếu sender_uid"
        );
        assert_eq!(idx.resolve("", "Lan").map(|m| m.uid.as_str()), Some("1003"));
    }

    #[test]
    fn message_from_row_preparses_quote_meta_and_clears_on_undo() {
        let row = json!({
            "msgId": "888",
            "cliMsgId": "777",
            "from": "them",
            "sender": "Bình",
            "senderUid": "2002",
            "text": "Đồng ý nhé",
            "ts": 1_700_000_100_000_i64,
            "msg_type": "webchat",
            "content": json!({
                "text": "Đồng ý nhé",
                "quote": {
                    "owner": "An",
                    "ownerId": "1001",
                    "msg": "",
                    "globalMsgId": "555",
                    "cliMsgId": "444",
                    "cliMsgType": 32,
                    "ts": 1_700_000_050_000_i64,
                    "attach": "{\"thumb\":\"https://cdn.zadn.vn/qthumb.jpg\"}"
                }
            }).to_string(),
        });
        let m = message_from_row(&row);
        let q = m.quote.expect("pre-parsed QuoteMeta");
        assert_eq!(q.owner, "An");
        assert_eq!(q.owner_id, "1001");
        assert_eq!(q.msg, "[Hình ảnh]");
        assert_eq!(q.msg_id, "555");
        assert_eq!(q.cli_id, "444");
        assert_eq!(q.ts, 1_700_000_050_000_i64);
        assert_eq!(q.thumb, "https://cdn.zadn.vn/qthumb.jpg");
        assert_eq!(q.media_type, "32");

        // Tin thu hồi phải xoá sạch quote để không lộ trích dẫn cũ.
        let recalled = message_from_row(&json!({
            "msgId": "888",
            "msg_type": "chat.undo",
            "text": "Tin nhắn đã được thu hồi",
            "content": row["content"].clone(),
        }));
        assert!(recalled.quote.is_none());
    }

    #[test]
    fn extract_hidden_pin_hash_reads_top_or_nested_and_rejects_invalid() {
        // MD5 của "123456" — chỉ là dữ liệu mẫu 32-hex hợp lệ.
        let md5 = "e10adc3949ba59abbe56e057f20f883e";
        assert_eq!(
            extract_hidden_pin_hash(&json!({ "pin": md5, "threads": [] })).as_deref(),
            Some(md5)
        );
        assert_eq!(
            extract_hidden_pin_hash(&json!({ "data": { "pin": md5.to_uppercase() } })).as_deref(),
            Some(md5),
            "nested /data/pin + lowercase"
        );
        assert_eq!(extract_hidden_pin_hash(&json!({ "pin": "" })), None);
        assert_eq!(extract_hidden_pin_hash(&json!({ "pin": "0" })), None);
        assert_eq!(extract_hidden_pin_hash(&json!({ "pin": "khong-phai-hex" })), None);
        assert_eq!(extract_hidden_pin_hash(&json!({ "threads": [] })), None);
    }

    #[test]
    fn parse_hidden_msg_item_preserves_thread_name_and_presence_cache_is_bounded() {
        let item = parse_hidden_msg_item(json!({
            "thread_id": "g_team_01",
            "thread_name": "Nhóm Kỹ Thuật",
            "msg_id": "m10",
            "cli_msg_id": "c10",
            "sender": "Minh",
            "text": "Nội dung đã ẩn",
            "ts": 1_700_000_000_000_i64,
            "hidden": true,
            "trashed": false,
            "msg_type": "webchat",
            "content": "{}"
        }))
        .expect("hidden msg item");
        assert_eq!(item.thread_id, "g_team_01");
        assert_eq!(item.thread_name, "Nhóm Kỹ Thuật");
        assert!(item.hidden);

        let mut map = HashMap::new();
        for i in 0..(LAST_ONLINE_CACHE_CAP + 200) {
            record_friend_presence_capped(
                &mut map,
                &format!("u_{i}"),
                Some("online".into()),
                1_700_000_000_000 + i as i64,
            );
            assert!(map.len() <= LAST_ONLINE_CACHE_CAP);
        }
        assert!(map.contains_key(&format!("u_{}", LAST_ONLINE_CACHE_CAP + 199)));
    }

    #[test]
    fn voice_attachment_uses_m4a_params_with_href_fallback() {
        for kind in ["chat.voice", "chat.voice.msg"] {
            for params in [
                json!({"m4a": " https://v/clip.m4a "}),
                json!(r#"{"m4a":" https://v/clip.m4a "}"#),
            ] {
                let m = message_from_row(&json!({
                    "msg_type": kind,
                    "content": json!({
                        "href": "https://v/clip.amr",
                        "params": params,
                    }).to_string(),
                }));
                let att = m.attachment.unwrap();
                assert_eq!(att.href, "https://v/clip.m4a");
                assert_eq!(att.url, att.href);
            }
            for params in [Value::Null, json!("invalid json"), json!({"m4a": "  "})] {
                let m = message_from_row(&json!({
                    "msg_type": kind,
                    "content": json!({
                        "href": "https://v/clip.aac",
                        "params": params,
                    }).to_string(),
                }));
                let att = m.attachment.unwrap();
                assert_eq!(att.href, "https://v/clip.aac");
                assert_eq!(att.url, att.href);
            }
        }
    }

    #[test]
    fn e2ee_ciphertext_detector_matches_signal_v3_and_ignores_plain_text() {
        let sample1 = "AjMKIQU6V7Bn9KiJc0TtI53Z5R1+8EhwcXIU+g5XvrXrDDYZJRAFGAAiEJqjzK/O4ebJ0pabQ0iUyCx8ecil/NacYw==";
        let sample2 = "ATMKIQUIDDCO1PXTVuRvcifS6x5OHmnnHcjZN/lR5hh4eWPIExACGAAiIPJq0W17ANeC9LPfht8Mq8T/ZTkMuqVBN0bik/rAZjlG448Sr7Yc4fk=";
        assert!(is_e2ee_ciphertext(sample1));
        assert!(is_e2ee_ciphertext(sample2));
        assert!(!is_e2ee_ciphertext("thấy khách than quá kk"));
        assert!(!is_e2ee_ciphertext("https://example.com/some/very/long/path/without/spaces"));
        assert!(!is_e2ee_ciphertext("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"));

        // Base64 có dấu '=' nằm giữa chuỗi phải bị từ chối.
        let bad_pad = "AjMKIQU6V7Bn9KiJc0TtI53Z5R1+8Ehw=XIU+g5XvrXrDDYZJRAFGAAiEJqjzK/O4ebJ0pabQ0iUyCx8ecil/NacYw==";
        assert!(!is_e2ee_ciphertext(bad_pad));

        // Nhánh PreKeySignalMessage (0x08): >= 64 byte hợp lệ, < 64 byte bị từ chối.
        let mut prekey_ok = vec![0u8; 72];
        prekey_ok[0] = 0x01;
        prekey_ok[1] = 0x33;
        prekey_ok[2] = 0x08;
        let prekey_ok_b64 = base64::engine::general_purpose::STANDARD.encode(&prekey_ok);
        assert!(is_e2ee_ciphertext(&prekey_ok_b64));

        let mut prekey_short = vec![0u8; 52];
        prekey_short[0] = 0x01;
        prekey_short[1] = 0x33;
        prekey_short[2] = 0x08;
        let prekey_short_b64 = base64::engine::general_purpose::STANDARD.encode(&prekey_short);
        assert!(!is_e2ee_ciphertext(&prekey_short_b64));

        let m = Message {
            text: sample2.to_string(),
            ..Default::default()
        };
        assert!(is_e2ee_message(&m));
        assert_eq!(preview_text(&m), "[Tin nhắn mã hoá đầu cuối]");

        let m_file = Message {
            kind: "share.file".to_string(),
            attachment: Some(Attachment {
                kind: "file".to_string(),
                title: sample1.to_string(),
                ..Default::default()
            }),
            ..Default::default()
        };
        assert!(is_e2ee_message(&m_file));
        assert_eq!(preview_text(&m_file), "[Tin nhắn mã hoá đầu cuối]");

        // Ảnh E2EE không được gom vào album với ảnh khác.
        let m_e2ee_photo = Message {
            kind: "chat.photo".to_string(),
            attachment: Some(Attachment {
                kind: "image".to_string(),
                url: sample1.to_string(),
                ..Default::default()
            }),
            ..Default::default()
        };
        assert!(!is_groupable_photo(&m_e2ee_photo));
    }

    #[test]
    fn composer_emoji_spans_inline_rules() {
        let mut map = HashMap::new();
        for (code, pos) in [
            (":v", "-1px 0px"),
            (":3", "-2px 0px"),
            (":D", "-3px 0px"),
            (":)", "-4px 0px"),
            (":))", "-5px 0px"),
            ("<3", "-6px 0px"),
            ("/-heart", "-7px 0px"),
            ("😄", "-3px 0px"),
            ("❤", "-8px 0px"),
        ] {
            map.insert(code.to_string(), pos.to_string());
        }
        let spans = |t: &str| find_composer_emoji_spans_with_map(t, &map);

        // Mã gõ xong và không còn mã dài hơn: đổi ngay, không cần dấu cách.
        assert_eq!(spans(":v"), vec![(0..2, "-1px 0px".to_string())]);
        assert_eq!(spans("haha :3"), vec![(5..7, "-2px 0px".to_string())]);
        assert_eq!(spans("yêu <3"), vec![(5..7, "-6px 0px".to_string())]);
        assert_eq!(spans("/-heart"), vec![(0..7, "-7px 0px".to_string())]);

        // `:)` còn có thể gõ tiếp thành `:))` nên chờ dấu cách; `:))` đổi ngay.
        assert!(spans(":)").is_empty());
        assert_eq!(spans(":) "), vec![(0..2, "-4px 0px".to_string())]);
        assert_eq!(spans(":))"), vec![(0..3, "-5px 0px".to_string())]);

        // Có dấu cách / xuống dòng ngay sau thì đổi như thường.
        assert_eq!(
            spans("haha :3 :D\n"),
            vec![
                (5..7, "-2px 0px".to_string()),
                (8..10, "-3px 0px".to_string()),
            ]
        );

        // Không bao giờ nhận nhầm giờ giấc, URL, từ dính liền hay mã nằm giữa chữ.
        assert!(spans("12:30 ").is_empty());
        assert!(spans("https://zalo.me:3 ").is_empty());
        assert!(spans("ok:v").is_empty());
        assert!(spans(":vui").is_empty());

        // Emoji Unicode khớp ngay và ôm trọn Variation Selector-16.
        assert_eq!(
            spans("ok 😄"),
            vec![(3.."ok 😄".len(), "-3px 0px".to_string())]
        );
        let heart = "❤️";
        assert_eq!(spans(heart), vec![(0..heart.len(), "-8px 0px".to_string())]);

        // Văn bản tiếng Việt dài không chứa emoji không được quét nặng và không có kết quả giả.
        let vi = "Tiếng Việt có dấu đầy đủ, không có emoji nào cả. ".repeat(400);
        assert!(spans(&vi).is_empty());
    }

    #[test]
    fn parses_zalo_pc_folder_share_file_payload() {
        let raw_content = r#"{"title":"plan.zip","description":"","href":"https://file-stal-21.dlfl.vn/no/abc/def","thumb":"","childnumber":0,"action":"","params":"{\"fileSize\":\"452441\", \"checksum\":\"8f5faf85fac78affcfe01e213a8f74b7\", \"checksumSha\":\"null\", \"fileExt\":\"zip\", \"fdata\":\"{\\\"type\\\":1,\\\"cntImg\\\":0,\\\"total\\\":17,\\\"ver\\\":2,\\\"suffix\\\":\\\"[ZaloPC_Folder]\\\"}\", \"fType\":2}","type":""}"#;
        let row = json!({
            "msgId": "8591819331699",
            "from": "them",
            "sender": "Dô La",
            "text": "plan.zip",
            "ts": 1797095265995i64,
            "msg_type": "share.file",
            "content": raw_content,
        });
        let msg = message_from_row(&row);
        let att = msg.attachment.expect("folder attachment");
        assert_eq!(att.kind, "file");
        assert!(att.is_folder);
        assert_eq!(att.file_count, 17);
        assert_eq!(att.size, 452441);
        assert_eq!(att.title, "plan.zip");

        let plain_zip = json!({
            "msgId": "8591803592000",
            "from": "me",
            "text": "cordis-tutorial.zip",
            "ts": 1797094392955i64,
            "msg_type": "share.file",
            "content": r#"{"title":"cordis-tutorial.zip","href":"https://ot146.dlfl.vn/a/b","params":"{\"fileSize\":\"40550\",\"fileExt\":\"zip\",\"fdata\":\"{}\",\"fType\":1}"}"#,
        });
        let m_zip = message_from_row(&plain_zip);
        let att_zip = m_zip.attachment.expect("zip attachment");
        assert!(!att_zip.is_folder);
        assert_eq!(att_zip.file_count, 0);
    }

    #[test]
    fn oa_maincontent_text_only_message_flattens_to_plain_text() {
        let bundle_data = json!({
            "mainContent": {
                "imgUrl": "",
                "title": "",
                "description": "Chào mừng Quý khách đã đến với kênh hỗ trợ.",
                "buttons": []
            },
            "buttons": []
        })
        .to_string();
        let item = json!({
            "zinstantdata_id": "templateId=16471",
            "data_type": 2,
            "bundle_data": bundle_data,
            "data_url": "https://zinst-stc.zadn.vn/static/x"
        });
        let custom = json!({
            "msg": {"vi": "Bạn có một tin nhắn mới"},
            "highLightsV2": []
        });
        let params = json!({ "item": item, "customMsg": custom }).to_string();
        let content = json!({
            "title": "", "description": "", "href": "", "thumb": "", "action": "",
            "params": params
        })
        .to_string();
        let m = message_from_row(&json!({
            "msg_type": "chat.webcontent",
            "content": content,
            "text": "Bạn có một tin nhắn mới",
            "from": "them",
            "sender": "OA",
            "ts": 1_i64,
        }));
        assert!(m.rich.is_none(), "thẻ chỉ-có-chữ phải hạ xuống tin thường: {:?}", m.rich);
        assert!(m.text.contains("Chào mừng Quý khách"), "text phải là mô tả thật: {}", m.text);
        assert!(!m.text.contains("Bạn có một tin nhắn mới"));
    }

    #[test]
    fn file_too_large_error_is_localized_at_facade() {
        use crate::i18n::Lang;
        assert_eq!(
            localize_send_error_for("file_too_large:10485761:10485760".into(), Lang::Vi),
            "Tệp quá lớn (10.000001 MB). Giới hạn cho loại tệp này là 10.000000 MB."
        );
        assert_eq!(
            localize_send_error_for("file_too_large:10485761:10485760".into(), Lang::En),
            "File too large (10.000001 MB). The limit for this file type is 10.000000 MB."
        );
        assert_eq!(
            localize_send_error_for("file_too_large:15500000:10485760".into(), Lang::En),
            "File too large (14.78 MB). The limit for this file type is 10.00 MB."
        );
        assert_eq!(
            localize_send_error_for("đăng nhập trước đã bạn ơi".into(), Lang::En),
            "đăng nhập trước đã bạn ơi"
        );
        assert_eq!(
            localize_send_error_for("file_too_large:abc:def".into(), Lang::Vi),
            "file_too_large:abc:def"
        );
    }

    #[test]
    fn group_invite_link_code_matches_zalo_me_g_only() {
        assert_eq!(
            group_invite_link_code("https://zalo.me/g/abc123XYZ"),
            Some("abc123XYZ".into())
        );
        assert_eq!(
            group_invite_link_code("zalo.me/g/xyz789?from=chat"),
            Some("xyz789".into())
        );
        assert_eq!(
            group_invite_link_code("https://www.zalo.me/g/code42/extra"),
            Some("code42".into())
        );
        assert_eq!(group_invite_link_code("https://zalo.me/g/"), None);
        assert_eq!(group_invite_link_code("https://example.com/g/abc"), None);
        assert_eq!(group_invite_link_code("https://zalo.me/someuser"), None);
        assert_eq!(group_invite_link_code("not a url"), None);
    }
