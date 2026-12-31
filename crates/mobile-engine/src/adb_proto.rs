// SPDX-License-Identifier: AGPL-3.0-or-later

//! Direct local ADB smart-socket client (`shell,v2,raw:` over `127.0.0.1:5037`).
//! Avoids spawning the `adb` binary per command while keeping full exit-code and stderr framing.

use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

const MAX_STDOUT: usize = 32 * 1024 * 1024;
const MAX_STDERR: usize = 1024 * 1024;

pub fn local_adb_port() -> Option<u16> {
    if std::env::var("ANYPROFILE_ADB_DIRECT").as_deref() == Ok("0")
        || std::env::var_os("ANDROID_ADB_SERVER_ADDRESS").is_some()
    {
        return None;
    }
    if let Some(socket) = std::env::var_os("ADB_SERVER_SOCKET") {
        return socket
            .to_str()?
            .strip_prefix("tcp:127.0.0.1:")?
            .parse()
            .ok();
    }
    match std::env::var_os("ANDROID_ADB_SERVER_PORT") {
        Some(port) => port.to_str()?.parse().ok(),
        None => Some(5037),
    }
}

pub fn valid_direct_serial(serial: &str) -> bool {
    !serial.is_empty()
        && serial.len() <= 64
        && serial
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b':' | b'-' | b'_'))
}

async fn write_request(stream: &mut TcpStream, service: &str) -> Result<(), String> {
    if service.contains('\0') {
        return Err("invalid ADB service request".into());
    }
    let len = u16::try_from(service.len()).map_err(|_| "ADB service request too long")?;
    let payload = format!("{len:04x}{service}");
    stream
        .write_all(payload.as_bytes())
        .await
        .map_err(|e| format!("adb socket write: {e}"))?;
    let mut status = [0u8; 4];
    stream
        .read_exact(&mut status)
        .await
        .map_err(|e| format!("adb socket status: {e}"))?;
    match &status {
        b"OKAY" => Ok(()),
        b"FAIL" => {
            let mut hdr = [0u8; 4];
            stream
                .read_exact(&mut hdr)
                .await
                .map_err(|e| format!("adb fail len: {e}"))?;
            let n = u16::from_str_radix(
                std::str::from_utf8(&hdr).map_err(|_| "invalid adb fail len")?,
                16,
            )
            .map_err(|_| "invalid adb fail hex")? as usize;
            let mut msg = vec![0u8; n];
            stream
                .read_exact(&mut msg)
                .await
                .map_err(|e| format!("adb fail body: {e}"))?;
            Err(format!("adb FAIL: {}", String::from_utf8_lossy(&msg)))
        }
        _ => Err("invalid adb protocol status".into()),
    }
}

pub enum DirectOutcome {
    /// Connected to daemon, sent command, and received a clean exit frame.
    Completed(Result<Vec<u8>, String>),
    /// Could not connect or select transport before command was sent; safe to fall back to CLI.
    ConnectFailed,
}

/// Runs `shell,v2,raw:<command>` directly against a local ADB server on `127.0.0.1:<port>`.
/// Never retries once the command has been transmitted.
pub async fn run_shell_v2(
    port: u16,
    serial: &str,
    command: &str,
    timeout: Duration,
) -> DirectOutcome {
    let deadline = tokio::time::Instant::now() + timeout;
    let connect_budget = timeout.min(Duration::from_millis(300));
    let mut stream = match tokio::time::timeout(
        connect_budget,
        TcpStream::connect(("127.0.0.1", port)),
    )
    .await
    {
        Ok(Ok(s)) => s,
        Ok(Err(_)) | Err(_) => return DirectOutcome::ConnectFailed,
    };
    let _ = stream.set_nodelay(true);

    let transport_res = tokio::time::timeout_at(
        deadline,
        write_request(&mut stream, &format!("host:transport:{serial}")),
    )
    .await;
    match transport_res {
        Ok(Ok(())) => {}
        Ok(Err(_)) | Err(_) => return DirectOutcome::ConnectFailed,
    }

    let exec_res = tokio::time::timeout_at(deadline, async {
        write_request(&mut stream, &format!("shell,v2,raw:{command}")).await?;
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        loop {
            let mut hdr = [0u8; 5];
            stream
                .read_exact(&mut hdr)
                .await
                .map_err(|e| format!("adb shell v2 header: {e}"))?;
            let len = u32::from_le_bytes(hdr[1..5].try_into().unwrap()) as usize;
            match hdr[0] {
                1 => {
                    if len > MAX_STDOUT.saturating_sub(stdout.len()) {
                        return Err("adb shell stdout exceeded limit".into());
                    }
                    let start = stdout.len();
                    stdout.resize(start + len, 0);
                    stream
                        .read_exact(&mut stdout[start..])
                        .await
                        .map_err(|e| format!("adb shell v2 stdout: {e}"))?;
                }
                2 => {
                    if len > MAX_STDERR.saturating_sub(stderr.len()) {
                        return Err("adb shell stderr exceeded limit".into());
                    }
                    let start = stderr.len();
                    stderr.resize(start + len, 0);
                    stream
                        .read_exact(&mut stderr[start..])
                        .await
                        .map_err(|e| format!("adb shell v2 stderr: {e}"))?;
                }
                3 if len == 1 => {
                    let mut code = [0u8; 1];
                    stream
                        .read_exact(&mut code)
                        .await
                        .map_err(|e| format!("adb shell v2 exit: {e}"))?;
                    if code[0] != 0 {
                        let detail = if stderr.is_empty() { &stdout } else { &stderr };
                        let msg = String::from_utf8_lossy(&detail[..detail.len().min(2048)])
                            .trim()
                            .to_string();
                        return Err(format!("adb shell exited {}: {msg}", code[0]));
                    }
                    return Ok(stdout);
                }
                other => return Err(format!("invalid adb shell v2 packet id {other}")),
            }
        }
    })
    .await;

    match exec_res {
        Ok(res) => DirectOutcome::Completed(res),
        Err(_) => DirectOutcome::Completed(Err("adb shell v2: timeout".into())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;

    async fn read_adb_req(s: &mut TcpStream) -> String {
        let mut len_hex = [0u8; 4];
        s.read_exact(&mut len_hex).await.unwrap();
        let n = usize::from_str_radix(std::str::from_utf8(&len_hex).unwrap(), 16).unwrap();
        let mut buf = vec![0u8; n];
        s.read_exact(&mut buf).await.unwrap();
        String::from_utf8(buf).unwrap()
    }

    async fn send_pkt(s: &mut TcpStream, id: u8, payload: &[u8]) {
        let mut hdr = [0u8; 5];
        hdr[0] = id;
        hdr[1..5].copy_from_slice(&(payload.len() as u32).to_le_bytes());
        s.write_all(&hdr).await.unwrap();
        s.write_all(payload).await.unwrap();
    }

    #[tokio::test]
    async fn direct_shell_v2_reads_stdout_stderr_and_exit_code() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();

        let srv = tokio::spawn(async move {
            // Request 1: exit 0 with stdout
            let (mut s, _) = listener.accept().await.unwrap();
            assert_eq!(read_adb_req(&mut s).await, "host:transport:127.0.0.1:5555");
            s.write_all(b"OKAY").await.unwrap();
            assert_eq!(read_adb_req(&mut s).await, "shell,v2,raw:echo ok");
            s.write_all(b"OKAY").await.unwrap();
            send_pkt(&mut s, 1, b"ok\n").await;
            send_pkt(&mut s, 3, &[0]).await;

            // Request 2: non-zero exit with stderr
            let (mut s, _) = listener.accept().await.unwrap();
            assert_eq!(read_adb_req(&mut s).await, "host:transport:127.0.0.1:5555");
            s.write_all(b"OKAY").await.unwrap();
            assert_eq!(read_adb_req(&mut s).await, "shell,v2,raw:bad");
            s.write_all(b"OKAY").await.unwrap();
            send_pkt(&mut s, 2, b"boom\n").await;
            send_pkt(&mut s, 3, &[1]).await;
        });

        match run_shell_v2(port, "127.0.0.1:5555", "echo ok", Duration::from_secs(3)).await {
            DirectOutcome::Completed(Ok(bytes)) => assert_eq!(bytes, b"ok\n"),
            _ => panic!("expected clean stdout"),
        }
        match run_shell_v2(port, "127.0.0.1:5555", "bad", Duration::from_secs(3)).await {
            DirectOutcome::Completed(Err(e)) => {
                assert!(e.contains("exited 1") && e.contains("boom"), "err={e}");
            }
            _ => panic!("expected non-zero exit error"),
        }
        srv.await.unwrap();
    }
}
