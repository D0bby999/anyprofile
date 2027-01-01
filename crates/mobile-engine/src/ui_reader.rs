// SPDX-License-Identifier: AGPL-3.0-or-later

//! Optional in-guest accessibility UI reader (`org.mobilerunner.ui/.Reader`).
//! Supports protocol levels `MUI1`, `MUI2` (no waitForIdle), `MUT3` (in-guest input/wait),
//! and `MUT4` (in-guest scaled PNG preview with FNV-1a dirty check).

use crate::adb::Adb;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::timeout;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Protocol {
    Mui1 = 1,
    Mui2 = 2,
    Mut3 = 3,
    Mut4 = 4,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReaderPreview {
    Unchanged,
    Frame {
        hash: u64,
        native_w: u32,
        native_h: u32,
        png: Vec<u8>,
    },
    Unavailable,
}

#[derive(Debug, Default)]
pub(crate) struct Reader {
    stream: Option<(TcpStream, Protocol)>,
    attempted: bool,
}

impl Reader {
    pub(crate) fn is_connected(&self) -> bool {
        self.stream.is_some()
    }

    async fn ensure_connected(&mut self, adb: &Adb) -> Option<Protocol> {
        if let Some((_, proto)) = &self.stream {
            return Some(*proto);
        }
        if !self.attempted {
            self.attempted = true;
            self.stream = timeout(Duration::from_secs(5), connect(adb))
                .await
                .ok()
                .flatten();
        }
        self.stream.as_ref().map(|(_, p)| *p)
    }

    pub(crate) async fn snapshot(&mut self, adb: &Adb) -> Result<String, String> {
        self.ensure_connected(adb).await;
        // Never reuse a socket after cancellation or a partial frame.
        if let Some((mut stream, proto)) = self.stream.take() {
            let cmd = if proto >= Protocol::Mui2 { 2 } else { 1 };
            if let Ok(Some(xml)) = timeout(Duration::from_secs(3), read_xml(&mut stream, cmd)).await
            {
                self.stream = Some((stream, proto));
                return Ok(xml);
            }
        }
        let file = format!("/data/local/tmp/anyprofile-{}.xml", Uuid::new_v4().simple());
        let cmd = format!(
            "umask 077; trap 'rm -f {file}' EXIT; uiautomator dump {file} >/dev/null && cat {file}"
        );
        let budget = Duration::from_secs(if cfg!(windows) { 60 } else { 15 });
        let deadline = tokio::time::Instant::now() + budget;
        let mut delay = Duration::from_millis(300);
        loop {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            match adb.shell(&cmd, remaining).await {
                Err(error)
                    if error.contains("null root node returned by UiTestAutomationBridge")
                        && deadline > tokio::time::Instant::now() + delay + Duration::from_secs(1) =>
                {
                    tokio::time::sleep(delay).await;
                    delay = (delay * 2).min(Duration::from_secs(2));
                }
                result => return result,
            }
        }
    }

    /// Attempts in-guest tap via `MUT3+`. Returns `Ok(true)` if handled by Reader,
    /// `Ok(false)` if Reader does not support input (caller should fall back to ADB),
    /// or `Err` if the gesture was sent and failed/dropped (caller MUST NOT replay).
    pub(crate) async fn try_tap(&mut self, adb: &Adb, x: i32, y: i32) -> Result<bool, String> {
        let Some(proto) = self.ensure_connected(adb).await else {
            return Ok(false);
        };
        if proto < Protocol::Mut3 {
            return Ok(false);
        }
        let Some((mut stream, proto)) = self.stream.take() else {
            return Ok(false);
        };
        match timeout(Duration::from_secs(3), send_tap(&mut stream, x, y)).await {
            Ok(Ok(true)) => {
                self.stream = Some((stream, proto));
                Ok(true)
            }
            Ok(Ok(false)) => Err("in-guest reader rejected tap coordinates".into()),
            _ => Err("in-guest reader tap delivery uncertain; snapshot before retrying".into()),
        }
    }

    /// Attempts in-guest swipe via `MUT3+`. Same no-replay safety contract as `try_tap`.
    pub(crate) async fn try_swipe(
        &mut self,
        adb: &Adb,
        x1: i32,
        y1: i32,
        x2: i32,
        y2: i32,
        duration_ms: i32,
    ) -> Result<bool, String> {
        let Some(proto) = self.ensure_connected(adb).await else {
            return Ok(false);
        };
        if proto < Protocol::Mut3 {
            return Ok(false);
        }
        let Some((mut stream, proto)) = self.stream.take() else {
            return Ok(false);
        };
        let wait_for = Duration::from_millis((duration_ms.clamp(16, 10_000) as u64) + 3_000);
        match timeout(
            wait_for,
            send_swipe(&mut stream, x1, y1, x2, y2, duration_ms),
        )
        .await
        {
            Ok(Ok(true)) => {
                self.stream = Some((stream, proto));
                Ok(true)
            }
            Ok(Ok(false)) => Err("in-guest reader rejected swipe".into()),
            _ => Err("in-guest reader swipe delivery uncertain; snapshot before retrying".into()),
        }
    }

    /// Attempts in-guest keyevent via `MUT3+`. Same no-replay safety contract as `try_tap`.
    pub(crate) async fn try_press_key(&mut self, adb: &Adb, keycode: i32) -> Result<bool, String> {
        let Some(proto) = self.ensure_connected(adb).await else {
            return Ok(false);
        };
        if proto < Protocol::Mut3 {
            return Ok(false);
        }
        let Some((mut stream, proto)) = self.stream.take() else {
            return Ok(false);
        };
        match timeout(Duration::from_secs(3), send_key(&mut stream, keycode)).await {
            Ok(Ok(true)) => {
                self.stream = Some((stream, proto));
                Ok(true)
            }
            Ok(Ok(false)) => Err("in-guest reader rejected key event".into()),
            _ => Err("in-guest reader key delivery uncertain; snapshot before retrying".into()),
        }
    }

    /// Event-driven wait for exact text/id via `MUT3+` (cmd 7). Returns `None` if unavailable.
    pub(crate) async fn try_wait_for_exact(
        &mut self,
        adb: &Adb,
        label: &str,
        timeout_ms: i32,
    ) -> Option<Option<String>> {
        let proto = self.ensure_connected(adb).await?;
        if proto < Protocol::Mut3 || label.is_empty() || label.len() > 4096 {
            return None;
        }
        let (mut stream, proto) = self.stream.take()?;
        let budget = Duration::from_millis((timeout_ms.clamp(0, 120_000) as u64) + 2_000);
        match timeout(
            budget,
            send_wait_exact(&mut stream, label, timeout_ms.clamp(0, 120_000)),
        )
        .await
        {
            Ok(Ok(found)) => {
                self.stream = Some((stream, proto));
                Some(found)
            }
            _ => None,
        }
    }

    /// In-guest scaled PNG preview with FNV-1a dirty check via `MUT4` (cmd 9).
    pub(crate) async fn try_preview(
        &mut self,
        adb: &Adb,
        max_width: i32,
        prev_hash: Option<u64>,
    ) -> Option<ReaderPreview> {
        let proto = self.ensure_connected(adb).await?;
        if proto < Protocol::Mut4 {
            return None;
        }
        let (mut stream, proto) = self.stream.take()?;
        match timeout(
            Duration::from_secs(4),
            send_preview(&mut stream, max_width, prev_hash),
        )
        .await
        {
            Ok(Ok(preview)) => {
                self.stream = Some((stream, proto));
                Some(preview)
            }
            _ => None,
        }
    }
}

async fn connect(adb: &Adb) -> Option<(TcpStream, Protocol)> {
    let pin = std::env::var("ANYPROFILE_UI_READER_SHA256").ok()?;
    if pin.len() != 64
        || !pin.bytes().all(|c| c.is_ascii_hexdigit())
        || adb.serial.strip_prefix("127.0.0.1:")?.parse::<u16>().ok()? == 0
        || [
            "ADB_SERVER_SOCKET",
            "ANDROID_ADB_SERVER_PORT",
            "ANDROID_ADB_SERVER_ADDRESS",
        ]
        .iter()
        .any(|k| std::env::var_os(k).is_some())
    {
        return None;
    }
    let check = "p=$(pm path org.mobilerunner.ui) && test -n \"$p\" && sha256sum \"${p#package:}\"";
    let digest = adb.shell(check, Duration::from_secs(2)).await.ok()?;
    if !pin.eq_ignore_ascii_case(digest.split_whitespace().next()?) {
        return None;
    }
    let socket = format!("mr-ui-{}", Uuid::new_v4().simple());
    let start = format!(
        "am instrument -e socket {socket} -e protocol 3tap -e preview 1 org.mobilerunner.ui/.Reader"
    );
    adb.shell(&start, Duration::from_secs(2)).await.ok()?;
    for _ in 0..20 {
        let mut stream = TcpStream::connect("127.0.0.1:5037").await.ok()?;
        stream.set_nodelay(true).ok()?;
        adb_request(&mut stream, &format!("host:transport:{}", adb.serial)).await?;
        if adb_request(&mut stream, &format!("localabstract:{socket}"))
            .await
            .is_some()
        {
            let mut version = [0; 4];
            stream.read_exact(&mut version).await.ok()?;
            let proto = parse_magic(&version)?;
            return Some((stream, proto));
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    None
}

fn parse_magic(version: &[u8; 4]) -> Option<Protocol> {
    match version {
        b"MUI1" => Some(Protocol::Mui1),
        b"MUI2" => Some(Protocol::Mui2),
        b"MUT3" => Some(Protocol::Mut3),
        b"MUT4" => Some(Protocol::Mut4),
        _ => None,
    }
}

async fn adb_request(stream: &mut TcpStream, cmd: &str) -> Option<()> {
    stream
        .write_all(format!("{:04x}{cmd}", cmd.len()).as_bytes())
        .await
        .ok()?;
    let mut reply = [0; 4];
    stream.read_exact(&mut reply).await.ok()?;
    (&reply == b"OKAY").then_some(())
}

async fn read_xml_body(stream: &mut (impl AsyncReadExt + Unpin)) -> Option<String> {
    let len = stream.read_u32().await.ok()? as usize;
    if !(1..=8 * 1024 * 1024).contains(&len) {
        return None;
    }
    let mut bytes = vec![0; len];
    stream.read_exact(&mut bytes).await.ok()?;
    let xml = String::from_utf8(bytes).ok()?;
    (xml.contains("<hierarchy") && xml.trim_end().ends_with("</hierarchy>")).then_some(xml)
}

async fn read_xml(stream: &mut (impl AsyncReadExt + AsyncWriteExt + Unpin), cmd: u8) -> Option<String> {
    stream.write_u8(cmd).await.ok()?;
    read_xml_body(stream).await
}

async fn send_tap(
    stream: &mut (impl AsyncReadExt + AsyncWriteExt + Unpin),
    x: i32,
    y: i32,
) -> Result<bool, std::io::Error> {
    let mut buf = [0u8; 9];
    buf[0] = 3;
    buf[1..5].copy_from_slice(&x.to_be_bytes());
    buf[5..9].copy_from_slice(&y.to_be_bytes());
    stream.write_all(&buf).await?;
    Ok(stream.read_u8().await? == 1)
}

async fn send_swipe(
    stream: &mut (impl AsyncReadExt + AsyncWriteExt + Unpin),
    x1: i32,
    y1: i32,
    x2: i32,
    y2: i32,
    ms: i32,
) -> Result<bool, std::io::Error> {
    let mut buf = [0u8; 21];
    buf[0] = 4;
    buf[1..5].copy_from_slice(&x1.to_be_bytes());
    buf[5..9].copy_from_slice(&y1.to_be_bytes());
    buf[9..13].copy_from_slice(&x2.to_be_bytes());
    buf[13..17].copy_from_slice(&y2.to_be_bytes());
    buf[17..21].copy_from_slice(&ms.to_be_bytes());
    stream.write_all(&buf).await?;
    Ok(stream.read_u8().await? == 1)
}

async fn send_key(
    stream: &mut (impl AsyncReadExt + AsyncWriteExt + Unpin),
    keycode: i32,
) -> Result<bool, std::io::Error> {
    let mut buf = [0u8; 5];
    buf[0] = 5;
    buf[1..5].copy_from_slice(&keycode.to_be_bytes());
    stream.write_all(&buf).await?;
    Ok(stream.read_u8().await? == 1)
}

async fn send_wait_exact(
    stream: &mut (impl AsyncReadExt + AsyncWriteExt + Unpin),
    label: &str,
    timeout_ms: i32,
) -> Result<Option<String>, std::io::Error> {
    let raw = label.as_bytes();
    let mut hdr = [0u8; 9];
    hdr[0] = 7;
    hdr[1..5].copy_from_slice(&timeout_ms.to_be_bytes());
    hdr[5..9].copy_from_slice(&(raw.len() as i32).to_be_bytes());
    stream.write_all(&hdr).await?;
    stream.write_all(raw).await?;
    let matched = stream.read_u8().await?;
    if matched == 0 {
        return Ok(None);
    }
    if matched != 1 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "invalid waitForExact status",
        ));
    }
    let xml = read_xml_body(stream).await.ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::InvalidData, "invalid waitForExact xml")
    })?;
    Ok(Some(xml))
}

async fn send_preview(
    stream: &mut (impl AsyncReadExt + AsyncWriteExt + Unpin),
    max_width: i32,
    prev_hash: Option<u64>,
) -> Result<ReaderPreview, std::io::Error> {
    let mut hdr = [0u8; 14];
    hdr[0] = 9;
    hdr[1..5].copy_from_slice(&max_width.to_be_bytes());
    hdr[5] = u8::from(prev_hash.is_some());
    hdr[6..14].copy_from_slice(&prev_hash.unwrap_or(0).to_be_bytes());
    stream.write_all(&hdr).await?;
    match stream.read_u8().await? {
        0 => Ok(ReaderPreview::Unchanged),
        2 => Ok(ReaderPreview::Unavailable),
        1 => {
            let hash = stream.read_u64().await?;
            let native_w = stream.read_i32().await?;
            let native_h = stream.read_i32().await?;
            let len = stream.read_u32().await? as usize;
            if native_w <= 0 || native_h <= 0 || !(1..=8 * 1024 * 1024).contains(&len) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "invalid preview frame header",
                ));
            }
            let mut png = vec![0u8; len];
            stream.read_exact(&mut png).await?;
            Ok(ReaderPreview::Frame {
                hash,
                native_w: native_w as u32,
                native_h: native_h as u32,
                png,
            })
        }
        _ => Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "unknown preview status",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[tokio::test]
    async fn retries_null_root_but_not_other_adb_errors() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let bin = tmp.path().join("adb");
        std::fs::write(
            &bin,
            r#"#!/bin/sh
for attempt in 1 2 3; do
  if [ ! -f "$0.$attempt" ]; then
    touch "$0.$attempt"
    echo 'ERROR: null root node returned by UiTestAutomationBridge.' >&2
    exit 1
  fi
done
if [ ! -f "$0.ready" ]; then
  touch "$0.ready"
  echo '<hierarchy></hierarchy>'
  exit 0
fi
echo 'offline' >> "$0.fail"
exit 1
"#,
        )
        .unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o700)).unwrap();
        let adb = Adb::new(bin, "qa");
        let mut reader = Reader::default();
        assert!(reader.snapshot(&adb).await.unwrap().contains("<hierarchy>"));
        assert!(reader.snapshot(&adb).await.is_err());
        assert_eq!(
            std::fs::read_to_string(tmp.path().join("adb.fail")).unwrap(),
            "offline\n"
        );
    }

    #[tokio::test]
    async fn reads_repeated_frames_and_rejects_oversize_or_partial() {
        let (mut client, mut server) = tokio::io::duplex(256);
        let xml = "<hierarchy><node /></hierarchy>";
        for cmd in [1u8, 2u8] {
            server.write_u32(xml.len() as u32).await.unwrap();
            server.write_all(xml.as_bytes()).await.unwrap();
            assert_eq!(read_xml(&mut client, cmd).await.as_deref(), Some(xml));
            assert_eq!(server.read_u8().await.unwrap(), cmd);
        }
        server.write_u32(u32::MAX).await.unwrap();
        assert!(read_xml(&mut client, 2).await.is_none());
        server.write_u32(5).await.unwrap();
        server.shutdown().await.unwrap();
        assert!(read_xml(&mut client, 2).await.is_none());
    }

    #[tokio::test]
    async fn mut3_and_mut4_wire_roundtrip() {
        let (mut client, mut server) = tokio::io::duplex(1024);

        let srv = tokio::spawn(async move {
            // tap
            assert_eq!(server.read_u8().await.unwrap(), 3);
            assert_eq!(server.read_i32().await.unwrap(), 100);
            assert_eq!(server.read_i32().await.unwrap(), 200);
            server.write_u8(1).await.unwrap();

            // swipe
            assert_eq!(server.read_u8().await.unwrap(), 4);
            assert_eq!(server.read_i32().await.unwrap(), 10);
            assert_eq!(server.read_i32().await.unwrap(), 20);
            assert_eq!(server.read_i32().await.unwrap(), 30);
            assert_eq!(server.read_i32().await.unwrap(), 40);
            assert_eq!(server.read_i32().await.unwrap(), 250);
            server.write_u8(1).await.unwrap();

            // key
            assert_eq!(server.read_u8().await.unwrap(), 5);
            assert_eq!(server.read_i32().await.unwrap(), 4);
            server.write_u8(1).await.unwrap();

            // waitForExact matched
            assert_eq!(server.read_u8().await.unwrap(), 7);
            assert_eq!(server.read_i32().await.unwrap(), 1500);
            let n = server.read_i32().await.unwrap() as usize;
            let mut label = vec![0; n];
            server.read_exact(&mut label).await.unwrap();
            assert_eq!(label, b"Continue");
            let xml = b"<hierarchy><node text=\"Continue\"/></hierarchy>";
            server.write_u8(1).await.unwrap();
            server.write_u32(xml.len() as u32).await.unwrap();
            server.write_all(xml).await.unwrap();

            // preview unchanged, then new frame
            assert_eq!(server.read_u8().await.unwrap(), 9);
            assert_eq!(server.read_i32().await.unwrap(), 320);
            assert_eq!(server.read_u8().await.unwrap(), 1);
            assert_eq!(server.read_u64().await.unwrap(), 0xdeadbeef);
            server.write_u8(0).await.unwrap();

            assert_eq!(server.read_u8().await.unwrap(), 9);
            assert_eq!(server.read_i32().await.unwrap(), 320);
            assert_eq!(server.read_u8().await.unwrap(), 0);
            assert_eq!(server.read_u64().await.unwrap(), 0);
            server.write_u8(1).await.unwrap();
            server.write_u64(0x1234).await.unwrap();
            server.write_i32(780).await.unwrap();
            server.write_i32(1688).await.unwrap();
            server.write_u32(4).await.unwrap();
            server.write_all(&[1, 2, 3, 4]).await.unwrap();
        });

        assert!(send_tap(&mut client, 100, 200).await.unwrap());
        assert!(send_swipe(&mut client, 10, 20, 30, 40, 250).await.unwrap());
        assert!(send_key(&mut client, 4).await.unwrap());
        let xml = send_wait_exact(&mut client, "Continue", 1500)
            .await
            .unwrap()
            .unwrap();
        assert!(xml.contains("Continue"));
        assert_eq!(
            send_preview(&mut client, 320, Some(0xdeadbeef))
                .await
                .unwrap(),
            ReaderPreview::Unchanged
        );
        assert_eq!(
            send_preview(&mut client, 320, None).await.unwrap(),
            ReaderPreview::Frame {
                hash: 0x1234,
                native_w: 780,
                native_h: 1688,
                png: vec![1, 2, 3, 4],
            }
        );
        srv.await.unwrap();
    }

    #[test]
    fn parses_supported_protocol_magics() {
        assert_eq!(parse_magic(b"MUI1"), Some(Protocol::Mui1));
        assert_eq!(parse_magic(b"MUI2"), Some(Protocol::Mui2));
        assert_eq!(parse_magic(b"MUT3"), Some(Protocol::Mut3));
        assert_eq!(parse_magic(b"MUT4"), Some(Protocol::Mut4));
        assert_eq!(parse_magic(b"NOPE"), None);
    }
}
