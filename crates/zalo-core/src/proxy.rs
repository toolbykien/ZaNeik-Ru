//! Tự động nhận diện và định tuyến qua proxy của hệ điều hành hoặc biến môi trường
//! (`HTTPS_PROXY`, `HTTP_PROXY`, `ALL_PROXY`, `NO_PROXY`, `ZALO_LAB_PROXY`).
//!
//! - Các HTTP client dùng `reqwest` (đã bật `system-proxy` + `socks`) tự đi qua proxy hệ thống.
//! - Module này bổ sung phần đường hầm TCP (HTTP CONNECT và SOCKS5/SOCKS5h) cho WebSocket
//!   (`wss://`) và bộ kiểm tra kết nối mạng nền, giúp đăng nhập và nhắn tin bình thường trên
//!   mạng công ty, trường học bắt buộc đi qua proxy.

use crate::{Result, ZaloApiError};
use base64::Engine as _;
use std::net::{IpAddr, SocketAddr};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProxyScheme {
    Http,
    Socks5,
    Socks5h,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProxyTarget {
    pub scheme: ProxyScheme,
    pub host: String,
    pub port: u16,
    /// Giá trị header `Proxy-Authorization` dạng `"Basic ..."` cho HTTP CONNECT.
    pub basic_auth: Option<String>,
    /// Cặp `(username, password)` cho xác thực SOCKS5 (RFC 1929).
    pub raw_auth: Option<(String, String)>,
}

fn normalize_url_for_matcher(target_url: &str) -> Option<http::Uri> {
    let trimmed = target_url.trim();
    let mapped = if let Some(rest) = trimmed.strip_prefix("wss://") {
        format!("https://{rest}")
    } else if let Some(rest) = trimmed.strip_prefix("ws://") {
        format!("http://{rest}")
    } else {
        trimmed.to_string()
    };
    mapped.parse::<http::Uri>().ok()
}

fn parse_proxy_url(
    raw: &str,
    basic_auth_override: Option<String>,
    raw_auth_override: Option<(String, String)>,
) -> Option<ProxyTarget> {
    let with_scheme = if raw.contains("://") {
        raw.to_string()
    } else {
        format!("http://{raw}")
    };
    let parsed = url::Url::parse(&with_scheme).ok()?;
    let scheme = match parsed.scheme().to_ascii_lowercase().as_str() {
        "http" | "https" => ProxyScheme::Http,
        "socks5" => ProxyScheme::Socks5,
        "socks5h" => ProxyScheme::Socks5h,
        _ => return None,
    };
    let host = parsed.host_str()?.trim_matches(['[', ']']).to_string();
    if host.is_empty() {
        return None;
    }
    let default_port = match scheme {
        ProxyScheme::Http => {
            if parsed.scheme().eq_ignore_ascii_case("https") {
                443
            } else {
                8080
            }
        }
        ProxyScheme::Socks5 | ProxyScheme::Socks5h => 1080,
    };
    let port = parsed.port().unwrap_or(default_port);

    let (basic_auth, raw_auth) = if basic_auth_override.is_some() || raw_auth_override.is_some() {
        (basic_auth_override, raw_auth_override)
    } else if !parsed.username().is_empty() || parsed.password().is_some() {
        let user = parsed.username().to_string();
        let pass = parsed.password().unwrap_or_default().to_string();
        let creds = format!("{user}:{pass}");
        let b64 = base64::engine::general_purpose::STANDARD.encode(creds.as_bytes());
        (Some(format!("Basic {b64}")), Some((user, pass)))
    } else {
        (None, None)
    };

    Some(ProxyTarget {
        scheme,
        host,
        port,
        basic_auth,
        raw_auth,
    })
}

fn is_loopback_target(uri: &http::Uri) -> bool {
    let Some(host) = uri.host() else {
        return false;
    };
    let h = host.trim_matches(['[', ']']);
    h.eq_ignore_ascii_case("localhost")
        || h.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

/// Xác định proxy hiệu lực cho `target_url` từ `ZALO_LAB_PROXY`, biến môi trường
/// (`HTTPS_PROXY`/`HTTP_PROXY`/`ALL_PROXY`/`NO_PROXY`) hoặc cấu hình proxy của hệ điều hành
/// (Windows Internet Settings, macOS SystemConfiguration).
pub fn resolve_proxy_for_url(target_url: &str) -> Option<ProxyTarget> {
    let uri = normalize_url_for_matcher(target_url)?;
    if let Some(lab) = crate::qr::lab_proxy() {
        if !is_loopback_target(&uri) {
            if let Some(target) = parse_proxy_url(&lab, None, None) {
                return Some(target);
            }
        }
    }
    let matcher = hyper_util::client::proxy::matcher::Matcher::from_system();
    let intercept = matcher.intercept(&uri)?;
    let basic = intercept
        .basic_auth()
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let raw_auth = intercept
        .raw_auth()
        .map(|(u, p)| (u.to_string(), p.to_string()));
    parse_proxy_url(&intercept.uri().to_string(), basic, raw_auth)
}

/// Mở kết nối TCP tới `(target_host, target_port)` — tự động đi qua proxy nếu hệ thống/biến môi trường
/// yêu cầu cho `target_url`, ngược lại kết nối trực tiếp.
pub async fn connect_tcp_via_proxy(
    target_host: &str,
    target_port: u16,
    target_url: &str,
) -> Result<TcpStream> {
    let Some(proxy) = resolve_proxy_for_url(target_url) else {
        return TcpStream::connect((target_host, target_port))
            .await
            .map_err(|e| ZaloApiError::Message(format!("tcp connect: {e}")));
    };
    connect_via_target(&proxy, target_host, target_port).await
}

pub(crate) async fn connect_via_target(
    proxy: &ProxyTarget,
    target_host: &str,
    target_port: u16,
) -> Result<TcpStream> {
    let stream = TcpStream::connect((proxy.host.as_str(), proxy.port))
        .await
        .map_err(|e| {
            ZaloApiError::Message(format!("proxy connect {}:{}: {e}", proxy.host, proxy.port))
        })?;
    match proxy.scheme {
        ProxyScheme::Http => http_connect_tunnel(stream, proxy, target_host, target_port).await,
        ProxyScheme::Socks5 | ProxyScheme::Socks5h => {
            socks5_tunnel(stream, proxy, target_host, target_port).await
        }
    }
}

async fn http_connect_tunnel(
    mut stream: TcpStream,
    proxy: &ProxyTarget,
    target_host: &str,
    target_port: u16,
) -> Result<TcpStream> {
    let host_port = if target_host.contains(':') && !target_host.starts_with('[') {
        format!("[{target_host}]:{target_port}")
    } else {
        format!("{target_host}:{target_port}")
    };
    let mut req = format!(
        "CONNECT {host_port} HTTP/1.1\r\nHost: {host_port}\r\nProxy-Connection: Keep-Alive\r\n"
    );
    if let Some(auth) = proxy.basic_auth.as_deref() {
        req.push_str("Proxy-Authorization: ");
        req.push_str(auth);
        req.push_str("\r\n");
    }
    req.push_str("\r\n");
    stream
        .write_all(req.as_bytes())
        .await
        .map_err(|e| ZaloApiError::Message(format!("proxy CONNECT write: {e}")))?;

    const MAX_HEADER_BYTES: usize = 16 * 1024;
    let mut buf = Vec::with_capacity(512);
    let mut byte = [0u8; 1];
    while buf.len() < MAX_HEADER_BYTES {
        let n = stream
            .read(&mut byte)
            .await
            .map_err(|e| ZaloApiError::Message(format!("proxy CONNECT read: {e}")))?;
        if n == 0 {
            return Err(ZaloApiError::Message(
                "proxy CONNECT closed before response".into(),
            ));
        }
        buf.push(byte[0]);
        if buf.ends_with(b"\r\n\r\n") {
            break;
        }
    }
    if !buf.ends_with(b"\r\n\r\n") {
        return Err(ZaloApiError::Message(
            "proxy CONNECT response header too large".into(),
        ));
    }
    let header_text = String::from_utf8_lossy(&buf);
    let status_line = header_text.lines().next().unwrap_or_default();
    let code = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(0);
    if !(200..300).contains(&code) {
        return Err(ZaloApiError::Message(format!(
            "proxy CONNECT rejected: {status_line}"
        )));
    }
    Ok(stream)
}

async fn socks5_tunnel(
    mut stream: TcpStream,
    proxy: &ProxyTarget,
    target_host: &str,
    target_port: u16,
) -> Result<TcpStream> {
    // 1. Greeting: VER=5, NMETHODS, METHODS
    let greeting: Vec<u8> = if proxy.raw_auth.is_some() {
        vec![0x05, 0x02, 0x00, 0x02]
    } else {
        vec![0x05, 0x01, 0x00]
    };
    stream
        .write_all(&greeting)
        .await
        .map_err(|e| ZaloApiError::Message(format!("socks5 greeting write: {e}")))?;

    let mut choice = [0u8; 2];
    stream
        .read_exact(&mut choice)
        .await
        .map_err(|e| ZaloApiError::Message(format!("socks5 greeting read: {e}")))?;
    if choice[0] != 0x05 {
        return Err(ZaloApiError::Message(format!(
            "socks5 invalid version: {}",
            choice[0]
        )));
    }
    match choice[1] {
        0x00 => {}
        0x02 => {
            let Some((user, pass)) = proxy.raw_auth.as_ref() else {
                return Err(ZaloApiError::Message(
                    "socks5 proxy requested auth without credentials".into(),
                ));
            };
            let ub = user.as_bytes();
            let pb = pass.as_bytes();
            if ub.len() > 255 || pb.len() > 255 {
                return Err(ZaloApiError::Message(
                    "socks5 credentials exceed 255 bytes".into(),
                ));
            }
            let mut auth_req = Vec::with_capacity(3 + ub.len() + pb.len());
            auth_req.push(0x01);
            auth_req.push(ub.len() as u8);
            auth_req.extend_from_slice(ub);
            auth_req.push(pb.len() as u8);
            auth_req.extend_from_slice(pb);
            stream
                .write_all(&auth_req)
                .await
                .map_err(|e| ZaloApiError::Message(format!("socks5 auth write: {e}")))?;
            let mut auth_resp = [0u8; 2];
            stream
                .read_exact(&mut auth_resp)
                .await
                .map_err(|e| ZaloApiError::Message(format!("socks5 auth read: {e}")))?;
            if auth_resp[1] != 0x00 {
                return Err(ZaloApiError::Message(format!(
                    "socks5 auth rejected (status={})",
                    auth_resp[1]
                )));
            }
        }
        other => {
            return Err(ZaloApiError::Message(format!(
                "socks5 unsupported auth method: 0x{other:02x}"
            )));
        }
    }

    // 2. CONNECT request: VER=5, CMD=1 (CONNECT), RSV=0, ATYP, DST.ADDR, DST.PORT
    let clean_host = target_host.trim_matches(['[', ']']);
    let mut req = Vec::with_capacity(7 + clean_host.len());
    req.extend_from_slice(&[0x05, 0x01, 0x00]);
    if let Ok(ip) = clean_host.parse::<IpAddr>() {
        match ip {
            IpAddr::V4(v4) => {
                req.push(0x01);
                req.extend_from_slice(&v4.octets());
            }
            IpAddr::V6(v6) => {
                req.push(0x04);
                req.extend_from_slice(&v6.octets());
            }
        }
    } else {
        // Gửi tên miền trực tiếp cho proxy phân giải DNS (tương đương socks5h)
        // để hoạt động tốt trong mạng công ty/trường học chặn DNS nội bộ ra ngoài.
        let hb = clean_host.as_bytes();
        if hb.len() > 255 {
            return Err(ZaloApiError::Message(
                "socks5 target hostname exceeds 255 bytes".into(),
            ));
        }
        req.push(0x03);
        req.push(hb.len() as u8);
        req.extend_from_slice(hb);
    }
    req.extend_from_slice(&target_port.to_be_bytes());
    stream
        .write_all(&req)
        .await
        .map_err(|e| ZaloApiError::Message(format!("socks5 connect write: {e}")))?;

    // 3. Reply: VER, REP, RSV, ATYP, BND.ADDR, BND.PORT
    let mut hdr = [0u8; 4];
    stream
        .read_exact(&mut hdr)
        .await
        .map_err(|e| ZaloApiError::Message(format!("socks5 connect read: {e}")))?;
    if hdr[0] != 0x05 {
        return Err(ZaloApiError::Message(format!(
            "socks5 invalid reply version: {}",
            hdr[0]
        )));
    }
    if hdr[1] != 0x00 {
        return Err(ZaloApiError::Message(format!(
            "socks5 connect failed (reply=0x{:02x})",
            hdr[1]
        )));
    }
    match hdr[3] {
        0x01 => {
            let mut skip = [0u8; 4 + 2];
            stream
                .read_exact(&mut skip)
                .await
                .map_err(|e| ZaloApiError::Message(format!("socks5 bound ipv4: {e}")))?;
        }
        0x04 => {
            let mut skip = [0u8; 16 + 2];
            stream
                .read_exact(&mut skip)
                .await
                .map_err(|e| ZaloApiError::Message(format!("socks5 bound ipv6: {e}")))?;
        }
        0x03 => {
            let mut len = [0u8; 1];
            stream
                .read_exact(&mut len)
                .await
                .map_err(|e| ZaloApiError::Message(format!("socks5 bound domain len: {e}")))?;
            let mut skip = vec![0u8; len[0] as usize + 2];
            stream
                .read_exact(&mut skip)
                .await
                .map_err(|e| ZaloApiError::Message(format!("socks5 bound domain: {e}")))?;
        }
        other => {
            return Err(ZaloApiError::Message(format!(
                "socks5 unknown bound atyp: 0x{other:02x}"
            )));
        }
    }
    Ok(stream)
}

#[allow(dead_code)]
fn _assert_socket_addr(_: SocketAddr) {}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;

    #[test]
    fn maps_ws_schemes_to_http_for_system_matcher() {
        let u1 = normalize_url_for_matcher("wss://chat.zalo.me:443/ws").unwrap();
        assert_eq!(u1.scheme_str(), Some("https"));
        assert_eq!(u1.host(), Some("chat.zalo.me"));

        let u2 = normalize_url_for_matcher("ws://127.0.0.1:8080/live").unwrap();
        assert_eq!(u2.scheme_str(), Some("http"));
        assert!(is_loopback_target(&u2));
    }

    #[test]
    fn parses_http_and_socks_proxy_urls_with_credentials() {
        let p = parse_proxy_url("http://alice:secret@proxy.corp.local:3128", None, None).unwrap();
        assert_eq!(p.scheme, ProxyScheme::Http);
        assert_eq!(p.host, "proxy.corp.local");
        assert_eq!(p.port, 3128);
        assert_eq!(
            p.basic_auth.as_deref(),
            Some("Basic YWxpY2U6c2VjcmV0")
        );
        assert_eq!(
            p.raw_auth,
            Some(("alice".into(), "secret".into()))
        );

        let s = parse_proxy_url("socks5h://127.0.0.1:1080", None, None).unwrap();
        assert_eq!(s.scheme, ProxyScheme::Socks5h);
        assert_eq!(s.host, "127.0.0.1");
        assert_eq!(s.port, 1080);
        assert!(s.raw_auth.is_none());
    }

    #[tokio::test]
    async fn http_connect_tunnel_sends_auth_and_passes_traffic() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = Vec::new();
            let mut b = [0u8; 1];
            while !buf.ends_with(b"\r\n\r\n") {
                sock.read_exact(&mut b).await.unwrap();
                buf.push(b[0]);
            }
            let req = String::from_utf8(buf).unwrap();
            assert!(req.starts_with("CONNECT chat.zalo.me:443 HTTP/1.1\r\n"));
            assert!(req.contains("Proxy-Authorization: Basic dTpw\r\n"));
            sock.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
                .await
                .unwrap();
            let mut payload = [0u8; 4];
            sock.read_exact(&mut payload).await.unwrap();
            assert_eq!(&payload, b"ping");
            sock.write_all(b"pong").await.unwrap();
        });

        let proxy = parse_proxy_url(&format!("http://u:p@{addr}"), None, None).unwrap();
        let mut stream = connect_via_target(&proxy, "chat.zalo.me", 443)
            .await
            .unwrap();
        stream.write_all(b"ping").await.unwrap();
        let mut resp = [0u8; 4];
        stream.read_exact(&mut resp).await.unwrap();
        assert_eq!(&resp, b"pong");
        server.await.unwrap();
    }

    #[tokio::test]
    async fn socks5_tunnel_handles_username_password_and_domain_connect() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut greet = [0u8; 4];
            sock.read_exact(&mut greet).await.unwrap();
            assert_eq!(greet, [0x05, 0x02, 0x00, 0x02]);
            // Chọn xác thực username/password
            sock.write_all(&[0x05, 0x02]).await.unwrap();

            let mut auth_hdr = [0u8; 2];
            sock.read_exact(&mut auth_hdr).await.unwrap();
            assert_eq!(auth_hdr, [0x01, 0x03]); // ver=1, ulen=3
            let mut rest = [0u8; 3 + 1 + 4];
            sock.read_exact(&mut rest).await.unwrap();
            assert_eq!(&rest[0..3], b"usr");
            assert_eq!(rest[3], 4);
            assert_eq!(&rest[4..8], b"pass");
            sock.write_all(&[0x01, 0x00]).await.unwrap();

            let mut cmd_hdr = [0u8; 5];
            sock.read_exact(&mut cmd_hdr).await.unwrap();
            assert_eq!(&cmd_hdr[0..4], &[0x05, 0x01, 0x00, 0x03]);
            let dlen = cmd_hdr[4] as usize;
            let mut host_port = vec![0u8; dlen + 2];
            sock.read_exact(&mut host_port).await.unwrap();
            assert_eq!(&host_port[..dlen], b"chat.zalo.me");
            assert_eq!(u16::from_be_bytes([host_port[dlen], host_port[dlen + 1]]), 443);

            // Trả lời thành công (BND.ADDR = 0.0.0.0:0)
            sock.write_all(&[0x05, 0x00, 0x00, 0x01, 0, 0, 0, 0, 0, 0])
                .await
                .unwrap();

            let mut payload = [0u8; 2];
            sock.read_exact(&mut payload).await.unwrap();
            assert_eq!(&payload, b"hi");
            sock.write_all(b"ok").await.unwrap();
        });

        let proxy = parse_proxy_url(&format!("socks5h://usr:pass@{addr}"), None, None).unwrap();
        let mut stream = connect_via_target(&proxy, "chat.zalo.me", 443)
            .await
            .unwrap();
        stream.write_all(b"hi").await.unwrap();
        let mut resp = [0u8; 2];
        stream.read_exact(&mut resp).await.unwrap();
        assert_eq!(&resp, b"ok");
        server.await.unwrap();
    }
}
