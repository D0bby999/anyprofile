// SPDX-License-Identifier: AGPL-3.0-or-later
use crate::adb::Adb;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::timeout;
use uuid::Uuid;

#[derive(Debug, Default)]
pub(crate) struct Reader {
    stream: Option<TcpStream>,
    attempted: bool,
}

impl Reader {
    pub(crate) async fn snapshot(&mut self, adb: &Adb) -> Result<String, String> {
        if !self.attempted {
            self.attempted = true;
            self.stream = timeout(Duration::from_secs(5), connect(adb))
                .await
                .ok()
                .flatten();
        }
        // Never reuse a socket after cancellation or a partial frame.
        if let Some(mut stream) = self.stream.take()
            && let Ok(Some(xml)) = timeout(Duration::from_secs(3), read_xml(&mut stream)).await
        {
            self.stream = Some(stream);
            return Ok(xml);
        }
        let file = format!("/data/local/tmp/anyprofile-{}.xml", Uuid::new_v4().simple());
        let cmd = format!(
            "umask 077; trap 'rm -f {file}' EXIT; uiautomator dump {file} >/dev/null && cat {file}"
        );
        let budget = Duration::from_secs(if cfg!(windows) { 60 } else { 15 });
        let deadline = tokio::time::Instant::now() + budget;
        for attempt in 0..3 {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            match adb.shell(&cmd, remaining).await {
                Err(error)
                    if error.contains("null root node returned by UiTestAutomationBridge")
                        && attempt < 2
                        && deadline > tokio::time::Instant::now() + Duration::from_secs(1) =>
                {
                    tokio::time::sleep(Duration::from_millis(300)).await;
                }
                result => return result,
            }
        }
        Err("Android UI is not ready".into())
    }
}

async fn connect(adb: &Adb) -> Option<TcpStream> {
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
    let start = format!("am instrument -e socket {socket} org.mobilerunner.ui/.Reader");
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
            return (&version == b"MUI1").then_some(stream);
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    None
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

async fn read_xml(stream: &mut (impl AsyncReadExt + AsyncWriteExt + Unpin)) -> Option<String> {
    stream.write_u8(1).await.ok()?;
    let len = stream.read_u32().await.ok()? as usize;
    if !(1..=8 * 1024 * 1024).contains(&len) {
        return None;
    }
    let mut bytes = vec![0; len];
    stream.read_exact(&mut bytes).await.ok()?;
    let xml = String::from_utf8(bytes).ok()?;
    (xml.contains("<hierarchy") && xml.trim_end().ends_with("</hierarchy>")).then_some(xml)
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
if [ ! -f "$0.once" ]; then
  touch "$0.once"
  echo 'ERROR: null root node returned by UiTestAutomationBridge' >&2
  exit 1
fi
if [ ! -f "$0.twice" ]; then
  touch "$0.twice"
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
        for _ in 0..2 {
            server.write_u32(xml.len() as u32).await.unwrap();
            server.write_all(xml.as_bytes()).await.unwrap();
            assert_eq!(read_xml(&mut client).await.as_deref(), Some(xml));
            assert_eq!(server.read_u8().await.unwrap(), 1);
        }
        server.write_u32(u32::MAX).await.unwrap();
        assert!(read_xml(&mut client).await.is_none());
        server.write_u32(5).await.unwrap();
        server.shutdown().await.unwrap();
        assert!(read_xml(&mut client).await.is_none());
    }
}
