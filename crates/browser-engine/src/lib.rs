// SPDX-License-Identifier: AGPL-3.0-or-later

//! Browser engine manager, profile launcher, fingerprint, cookies, bookmarks, extensions, snapshots, CDP pipe, and local proxy relay.

pub mod bookmarks;
pub mod cdppipe;
pub mod cookies;
pub mod engine;
pub mod extension;
pub mod fingerprint;
pub mod launcher;
pub mod netproxy;
pub mod site;
pub mod snapshot;

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io::Cursor;

    use tempfile::tempdir;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use crate::{bookmarks, cookies, fingerprint, netproxy, site, snapshot};

    #[test]
    fn site_catalog_loads_and_parses() {
        let sites = site::builtin();
        assert!(!sites.is_empty());
    }

    #[test]
    fn netproxy_parse_and_oxylabs() {
        let list = netproxy::parse_list("socks5://alice:s3cr3t@1.2.3.4:1080\n5.6.7.8:8001:isp_demo:pass\n");
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].upstream.scheme, "socks5");
        assert_eq!(list[0].upstream.username, "alice");
        assert_eq!(list[1].upstream.host, "isp.oxylabs.io");
        assert_eq!(list[1].upstream.username, "user-isp_demo");
        assert_eq!(list[1].note, "5.6.7.8");
        assert_eq!(netproxy::normalize_timezone("VN", ""), "Asia/Ho_Chi_Minh");
    }

    #[tokio::test]
    async fn socks5_and_http_relay_loopback() {
        // Echo server on loopback
        let echo_ln = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let echo_port = echo_ln.local_addr().unwrap().port();
        tokio::spawn(async move {
            if let Ok((mut s, _)) = echo_ln.accept().await {
                let mut buf = [0u8; 64];
                if let Ok(n) = s.read(&mut buf).await {
                    let _ = s.write_all(&buf[..n]).await;
                }
            }
        });

        let up = netproxy::Upstream {
            scheme: "direct".into(),
            host: "127.0.0.1".into(),
            port: 0,
            ..Default::default()
        };
        let relay = netproxy::Relay::start(up, 0).await.unwrap();
        let mut client = tokio::net::TcpStream::connect(("127.0.0.1", relay.port()))
            .await
            .unwrap();
        let connect = format!("CONNECT 127.0.0.1:{echo_port} HTTP/1.1\r\nHost: 127.0.0.1:{echo_port}\r\n\r\n");
        client.write_all(connect.as_bytes()).await.unwrap();
        let mut hdr = [0u8; 64];
        let n = client.read(&mut hdr).await.unwrap();
        assert!(String::from_utf8_lossy(&hdr[..n]).contains("200 Connection Established"));

        client.write_all(b"ping").await.unwrap();
        let mut reply = [0u8; 4];
        client.read_exact(&mut reply).await.unwrap();
        assert_eq!(&reply, b"ping");
        relay.close();
    }

    #[test]
    fn cookies_and_bookmarks_roundtrip() {
        let raw = br#"[{"name":"sid","value":"abc","domain":".example.com","path":"/","secure":true,"httpOnly":true,"sameSite":"lax"}]"#;
        let (cs, skipped) = cookies::parse(raw).unwrap();
        assert_eq!(cs.len(), 1);
        assert_eq!(skipped, 0);
        let netscape = cookies::export_netscape(&cs);
        let (cs2, _) = cookies::parse(&netscape).unwrap();
        assert_eq!(cs2.len(), 1);
        assert_eq!(cs2[0].name, "sid");

        let html = b"<DL><DT><H3>Work</H3><DL><DT><A HREF=\"https://example.com\">Example</A></DL></DL>";
        let (root, n) = bookmarks::parse(html).unwrap();
        assert_eq!(n, 1);
        let dir = tempdir().unwrap();
        bookmarks::add_to_profile(dir.path(), "Imported", &root).unwrap();
        assert!(dir.path().join("Default/Bookmarks").exists());
    }

    #[test]
    fn snapshot_apsnap1_roundtrip_and_tamper_fails() {
        let src = tempdir().unwrap();
        let dst = tempdir().unwrap();
        fs::create_dir_all(src.path().join("Default")).unwrap();
        fs::write(src.path().join("Default/Preferences"), b"{\"ok\":true}").unwrap();
        let key = [0x42u8; 32];
        let mut sealed = Vec::new();
        let n = snapshot::write_dir(&mut sealed, src.path(), &key, &|_, _| false).unwrap();
        assert!(n > 24);
        assert!(sealed.starts_with(b"APSNAP1\n"));

        snapshot::restore_dir(Cursor::new(&sealed), dst.path(), &key).unwrap();
        assert_eq!(
            fs::read(dst.path().join("Default/Preferences")).unwrap(),
            b"{\"ok\":true}"
        );

        // Wrong key must fail.
        let bad_key = [0x43u8; 32];
        assert!(snapshot::restore_dir(Cursor::new(&sealed), dst.path(), &bad_key).is_err());
    }

    #[test]
    fn fingerprint_compare_and_checks() {
        let base = fingerprint::Sample {
            ua: "Mozilla/5.0 Chrome/159.0.8154.34".into(),
            platform: "MacIntel".into(),
            tz: "Asia/Saigon".into(),
            langs: "en-US,en".into(),
            hwc: 8,
            ..Default::default()
        };
        let mut got = base.clone();
        got.tz = "Asia/Ho_Chi_Minh".into();
        let (verdict, diff) = fingerprint::compare(&base, &got, "Asia/Ho_Chi_Minh", "en-US,en", false);
        assert_eq!(verdict, "match");
        assert!(diff.is_empty());
    }
}
