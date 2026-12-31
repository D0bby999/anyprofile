// SPDX-License-Identifier: AGPL-3.0-or-later

//! Android VM drivers (AVO, VNet smoltcp, Physical, Legacy connectors), ADB, APK inspection, portal control, and realtime streaming.

pub mod adb;
mod adb_proto;
pub mod apk;
pub mod avo;
mod boot_gate;
pub mod capture;
pub mod control;
pub mod drivers;
pub mod realtime;
pub mod snapshot;
pub mod types;
pub mod ui_reader;
pub mod vnet;

#[cfg(test)]
mod tests {
    use std::io::Write;

    use tempfile::tempdir;

    use crate::apk;

    #[cfg(unix)]
    #[tokio::test]
    async fn vnet_dhcp_discover_returns_static_guest_lease() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::UnixStream;

        use crate::types::mac_for;
        use crate::vnet::{GATEWAY_IP, GUEST_IP, Vnet, VnetConfig, VnetDialer};

        let dir = tempdir().unwrap();
        let sock = dir.path().join("net.sock");
        let mac = Vnet::parse_mac(&mac_for("dev-test")).unwrap();
        let vnet = Vnet::start(VnetConfig {
            dialer: VnetDialer::Direct,
            mac,
            socket_path: sock.clone(),
        })
        .unwrap();

        let mut client = UnixStream::connect(&sock).await.unwrap();
        // Build Ethernet + IPv4 + UDP + DHCP DISCOVER frame
        let mut dhcp = vec![0u8; 244];
        dhcp[0] = 1; // BOOTREQUEST
        dhcp[1] = 1;
        dhcp[2] = 6;
        dhcp[4..8].copy_from_slice(&[0x12, 0x34, 0x56, 0x78]); // xid
        dhcp[28..34].copy_from_slice(&mac);
        dhcp[236..240].copy_from_slice(&[99, 130, 83, 99]); // magic
        dhcp[240..244].copy_from_slice(&[53, 1, 1, 255]); // DISCOVER + END

        let udp_len = (8 + dhcp.len()) as u16;
        let ip_len = 20 + udp_len;
        let mut frame = vec![0u8; 14 + ip_len as usize];
        frame[0..6].copy_from_slice(&[0xff; 6]);
        frame[6..12].copy_from_slice(&mac);
        frame[12..14].copy_from_slice(&0x0800u16.to_be_bytes());
        frame[14] = 0x45;
        frame[16..18].copy_from_slice(&ip_len.to_be_bytes());
        frame[22] = 64;
        frame[23] = 17;
        frame[30..34].copy_from_slice(&[255, 255, 255, 255]);
        frame[34..36].copy_from_slice(&68u16.to_be_bytes());
        frame[36..38].copy_from_slice(&67u16.to_be_bytes());
        frame[38..40].copy_from_slice(&udp_len.to_be_bytes());
        frame[42..].copy_from_slice(&dhcp);

        client
            .write_all(&(frame.len() as u32).to_be_bytes())
            .await
            .unwrap();
        client.write_all(&frame).await.unwrap();

        let mut hdr = [0u8; 4];
        client.read_exact(&mut hdr).await.unwrap();
        let reply_len = u32::from_be_bytes(hdr) as usize;
        let mut reply = vec![0u8; reply_len];
        client.read_exact(&mut reply).await.unwrap();

        // Check yiaddr == 192.168.127.2 and siaddr == 192.168.127.1 in DHCP payload (offset 42)
        assert_eq!(&reply[42 + 16..42 + 20], &GUEST_IP.octets());
        assert_eq!(&reply[42 + 20..42 + 24], &GATEWAY_IP.octets());
        vnet.close();
    }

    #[test]
    fn apk_inspect_detects_xapk_split_bundle_and_abis() {
        let dir = tempdir().unwrap();
        let p = dir.path().join("demo.xapk");
        let f = std::fs::File::create(&p).unwrap();
        let mut zw = zip::ZipWriter::new(f);
        let opts = zip::write::SimpleFileOptions::default();
        zw.start_file("manifest.json", opts).unwrap();
        zw.write_all(br#"{"package_name":"com.igg.android.lordsmobile","name":"Lords Mobile","version_name":"2.150","version_code":"2150"}"#).unwrap();
        zw.start_file("base.apk", opts).unwrap();
        zw.write_all(b"fake").unwrap();
        zw.start_file("lib/arm64-v8a/libunity.so", opts).unwrap();
        zw.write_all(b"so").unwrap();
        zw.finish().unwrap();

        let res = apk::inspect_file(&p).unwrap();
        assert!(res.is_split_bundle);
        assert_eq!(res.package, "com.igg.android.lordsmobile");
        assert_eq!(res.label, "Lords Mobile");
        assert_eq!(res.abis, vec!["arm64-v8a"]);
    }
}
