// SPDX-License-Identifier: AGPL-3.0-or-later
#![cfg_attr(not(unix), allow(dead_code, unused_imports))]

//! Userspace TCP/IP stack (smoltcp) replacing gvisor-tap-vsock for Android VM networking.
//!
//! Framing: QemuProtocol on Unix stream socket (`net.sock`, mode 0600):
//! 4-byte big-endian Ethernet frame length followed by raw Ethernet II frame.
//!
//! Security & reliability invariants:
//! - Guest sees 192.168.127.0/24, gateway 192.168.127.1 (5a:94:ef:e4:0c:dd),
//!   static DHCP lease 192.168.127.2 -> guest MAC.
//! - Every outbound TCP connection goes exclusively through the swappable `VnetDialer`.
//! - Hot-swapping `set_dialer` immediately aborts all existing TCP flows so live sockets
//!   cannot keep leaking traffic over a previous proxy or direct host IP.
//! - DNS uses DoH (HTTPS 443 via `dialer`) first so HTTP CONNECT proxies blocking port 53 work,
//!   falling back to TCP:53, and sets the DNS TC bit if a UDP reply exceeds the 1472-byte payload MTU.
//! - Non-DNS UDP and ICMP are dropped so the guest can never leak the host IP.

use std::collections::{HashMap, VecDeque};
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, RwLock};
use std::time::{Duration, Instant};

use browser_engine::netproxy::Upstream;
use rustls::pki_types::ServerName;
use smoltcp::iface::{Config as IfaceConfig, Interface, SocketHandle, SocketSet};
use smoltcp::phy::{Device, DeviceCapabilities, Medium, RxToken, TxToken};
use smoltcp::socket::tcp::{self, State as TcpState};
use smoltcp::time::Instant as SmolInstant;
use smoltcp::wire::{
    EthernetFrame, EthernetProtocol, HardwareAddress, IpAddress, IpCidr,
    IpListenEndpoint, IpProtocol, Ipv4Packet, TcpPacket, UdpPacket,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
#[cfg(unix)]
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{Notify, mpsc, watch};
use tokio::task::JoinHandle;
use tokio_rustls::TlsConnector;

pub const SUBNET_PREFIX: [u8; 3] = [192, 168, 127];
pub const GATEWAY_IP: Ipv4Addr = Ipv4Addr::new(192, 168, 127, 1);
pub const GUEST_IP: Ipv4Addr = Ipv4Addr::new(192, 168, 127, 2);
pub const GATEWAY_MAC: [u8; 6] = [0x5a, 0x94, 0xef, 0xe4, 0x0c, 0xdd];

const MTU: usize = 1500;
const MAX_UDP_DNS_PAYLOAD: usize = MTU - 20 - 8;
const TCP_BUF: usize = 128 * 1024;
const MAX_PENDING_FROM_REMOTE: usize = 512 * 1024;
const MAX_FLOWS: usize = 1024;

const DOH_ADDR: &str = "1.1.1.1:443";
const DOH_HOST: &str = "cloudflare-dns.com";
const TCP_DNS_ADDR: &str = "1.1.1.1:53";
const DNS_TIMEOUT: Duration = Duration::from_secs(8);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VnetDialer {
    Direct,
    Proxy(Upstream),
}

impl VnetDialer {
    pub async fn dial(&self, target: &str) -> Result<TcpStream, String> {
        match self {
            Self::Direct => TcpStream::connect(target)
                .await
                .map_err(|e| format!("direct dial {target}: {e}")),
            Self::Proxy(up) => up.dial_tunnel(target).await,
        }
    }
}

pub struct VnetConfig {
    pub dialer: VnetDialer,
    pub mac: [u8; 6],
    pub socket_path: PathBuf,
}

pub struct Vnet {
    dialer: Arc<RwLock<VnetDialer>>,
    dialer_epoch: watch::Sender<u64>,
    socket_path: PathBuf,
    stop_tx: watch::Sender<bool>,
}

impl Vnet {
    pub fn parse_mac(s: &str) -> Result<[u8; 6], String> {
        let parts: Vec<&str> = s.split(':').collect();
        if parts.len() != 6 {
            return Err(format!("invalid mac: {s}"));
        }
        let mut out = [0u8; 6];
        for (i, p) in parts.iter().enumerate() {
            out[i] = u8::from_str_radix(p, 16).map_err(|_| format!("invalid mac: {s}"))?;
        }
        Ok(out)
    }

    #[cfg(unix)]
    pub fn start(cfg: VnetConfig) -> Result<Self, String> {
        let _ = std::fs::remove_file(&cfg.socket_path);
        let ln = UnixListener::bind(&cfg.socket_path)
            .map_err(|e| format!("bind vnet {}: {e}", cfg.socket_path.display()))?;
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(
                &cfg.socket_path,
                std::fs::Permissions::from_mode(0o600),
            );
        }

        let dialer = Arc::new(RwLock::new(cfg.dialer));
        let (dialer_epoch, epoch_rx) = watch::channel(0u64);
        let (stop_tx, stop_rx) = watch::channel(false);
        let d_clone = Arc::clone(&dialer);
        let guest_mac = cfg.mac;

        tokio::spawn(async move {
            run_vnet_server(ln, guest_mac, d_clone, epoch_rx, stop_rx).await;
        });

        Ok(Self {
            dialer,
            dialer_epoch,
            socket_path: cfg.socket_path,
            stop_tx,
        })
    }

    #[cfg(windows)]
    pub fn start(cfg: VnetConfig) -> Result<Self, String> {
        let _ = std::fs::remove_file(&cfg.socket_path);
        let ln = uds_windows::UnixListener::bind(&cfg.socket_path)
            .map_err(|e| format!("bind vnet {}: {e}", cfg.socket_path.display()))?;
        let _ = ln.set_nonblocking(true);

        let dialer = Arc::new(RwLock::new(cfg.dialer));
        let (dialer_epoch, epoch_rx) = watch::channel(0u64);
        let (stop_tx, stop_rx) = watch::channel(false);
        let d_clone = Arc::clone(&dialer);
        let guest_mac = cfg.mac;
        let handle = tokio::runtime::Handle::current();

        std::thread::Builder::new()
            .name("avo-vnet-win".into())
            .spawn(move || {
                run_vnet_server_win(handle, ln, guest_mac, d_clone, epoch_rx, stop_rx);
            })
            .map_err(|e| format!("spawn vnet thread: {e}"))?;

        Ok(Self {
            dialer,
            dialer_epoch,
            socket_path: cfg.socket_path,
            stop_tx,
        })
    }

    #[cfg(not(any(unix, windows)))]
    pub fn start(_cfg: VnetConfig) -> Result<Self, String> {
        Err("AF_UNIX vnet transport is not supported on this platform".into())
    }

    pub fn set_dialer(&self, dialer: VnetDialer) {
        if let Ok(mut current) = self.dialer.write()
            && *current != dialer
        {
            *current = dialer;
            self.dialer_epoch.send_modify(|epoch| *epoch = epoch.wrapping_add(1));
        }
    }

    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }

    pub fn close(&self) {
        let _ = self.stop_tx.send(true);
        let _ = std::fs::remove_file(&self.socket_path);
    }
}

impl Drop for Vnet {
    fn drop(&mut self) {
        self.close();
    }
}

struct QueueDevice {
    rx: VecDeque<Vec<u8>>,
    tx: VecDeque<Vec<u8>>,
}

struct VecRxToken(Vec<u8>);
impl RxToken for VecRxToken {
    fn consume<R, F>(self, f: F) -> R
    where
        F: FnOnce(&[u8]) -> R,
    {
        f(&self.0)
    }
}

struct VecTxToken<'a>(&'a mut VecDeque<Vec<u8>>);
impl<'a> TxToken for VecTxToken<'a> {
    fn consume<R, F>(self, len: usize, f: F) -> R
    where
        F: FnOnce(&mut [u8]) -> R,
    {
        let mut buf = vec![0u8; len];
        let r = f(&mut buf);
        self.0.push_back(buf);
        r
    }
}

impl Device for QueueDevice {
    type RxToken<'a> = VecRxToken;
    type TxToken<'a> = VecTxToken<'a>;

    fn receive(&mut self, _ts: SmolInstant) -> Option<(Self::RxToken<'_>, Self::TxToken<'_>)> {
        let frame = self.rx.pop_front()?;
        Some((VecRxToken(frame), VecTxToken(&mut self.tx)))
    }

    fn transmit(&mut self, _ts: SmolInstant) -> Option<Self::TxToken<'_>> {
        Some(VecTxToken(&mut self.tx))
    }

    fn capabilities(&self) -> DeviceCapabilities {
        let mut caps = DeviceCapabilities::default();
        caps.medium = Medium::Ip;
        caps.max_transmission_unit = MTU;
        caps
    }
}

#[cfg(unix)]
async fn run_vnet_server(
    ln: UnixListener,
    guest_mac: [u8; 6],
    dialer: Arc<RwLock<VnetDialer>>,
    epoch_rx: watch::Receiver<u64>,
    mut stop_rx: watch::Receiver<bool>,
) {
    loop {
        tokio::select! {
            _ = stop_rx.changed() => break,
            res = ln.accept() => {
                let Ok((stream, _)) = res else { break };
                let d = Arc::clone(&dialer);
                let erx = epoch_rx.clone();
                let srx = stop_rx.clone();
                tokio::spawn(async move {
                    run_guest_link(stream, guest_mac, d, erx, srx).await;
                });
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct FlowKey {
    src_ip: Ipv4Addr,
    src_port: u16,
    dst_ip: Ipv4Addr,
    dst_port: u16,
}

struct ActiveFlow {
    key: FlowKey,
    to_remote: mpsc::Sender<Vec<u8>>,
    from_remote: mpsc::Receiver<Vec<u8>>,
    pending_from_remote: VecDeque<u8>,
    remote_closed: bool,
    task: JoinHandle<()>,
}

impl ActiveFlow {
    fn abort(self) {
        self.task.abort();
    }
}

#[cfg(windows)]
fn run_vnet_server_win(
    rt: tokio::runtime::Handle,
    ln: uds_windows::UnixListener,
    guest_mac: [u8; 6],
    dialer: Arc<RwLock<VnetDialer>>,
    epoch_rx: watch::Receiver<u64>,
    stop_rx: watch::Receiver<bool>,
) {
    use std::io::{Read, Write};
    loop {
        if *stop_rx.borrow() {
            break;
        }
        match ln.accept() {
            Ok((mut r_stream, _)) => {
                let _ = r_stream.set_nonblocking(false);
                let Ok(mut w_stream) = r_stream.try_clone() else { continue };
                let (frame_in_tx, frame_in_rx) = mpsc::channel::<Vec<u8>>(512);
                let (frame_out_tx, mut frame_out_rx) = mpsc::channel::<Vec<u8>>(512);

                let rt_read = std::thread::spawn(move || {
                    let mut len_buf = [0u8; 4];
                    loop {
                        if r_stream.read_exact(&mut len_buf).is_err() {
                            break;
                        }
                        let n = u32::from_be_bytes(len_buf) as usize;
                        if n == 0 || n > 65536 {
                            break;
                        }
                        let mut frame = vec![0u8; n];
                        if r_stream.read_exact(&mut frame).is_err() {
                            break;
                        }
                        if frame_in_tx.blocking_send(frame).is_err() {
                            break;
                        }
                    }
                });
                let rt_write = std::thread::spawn(move || {
                    while let Some(frame) = frame_out_rx.blocking_recv() {
                        let hdr = (frame.len() as u32).to_be_bytes();
                        if w_stream.write_all(&hdr).is_err() || w_stream.write_all(&frame).is_err() {
                            break;
                        }
                    }
                });

                rt.block_on(run_guest_frames(
                    frame_in_rx,
                    frame_out_tx,
                    guest_mac,
                    Arc::clone(&dialer),
                    epoch_rx.clone(),
                    stop_rx.clone(),
                ));
                let _ = rt_read.join();
                let _ = rt_write.join();
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(_) => break,
        }
    }
}

#[cfg(unix)]
async fn run_guest_link(
    stream: UnixStream,
    guest_mac: [u8; 6],
    dialer: Arc<RwLock<VnetDialer>>,
    epoch_rx: watch::Receiver<u64>,
    stop_rx: watch::Receiver<bool>,
) {
    let (mut u_read, mut u_write) = stream.into_split();
    let (frame_in_tx, frame_in_rx) = mpsc::channel::<Vec<u8>>(512);
    let (frame_out_tx, mut frame_out_rx) = mpsc::channel::<Vec<u8>>(512);

    tokio::spawn(async move {
        let mut len_buf = [0u8; 4];
        loop {
            if u_read.read_exact(&mut len_buf).await.is_err() {
                break;
            }
            let n = u32::from_be_bytes(len_buf) as usize;
            if n == 0 || n > 65536 {
                break;
            }
            let mut frame = vec![0u8; n];
            if u_read.read_exact(&mut frame).await.is_err() {
                break;
            }
            if frame_in_tx.send(frame).await.is_err() {
                break;
            }
        }
    });

    tokio::spawn(async move {
        while let Some(frame) = frame_out_rx.recv().await {
            let hdr = (frame.len() as u32).to_be_bytes();
            if u_write.write_all(&hdr).await.is_err() || u_write.write_all(&frame).await.is_err() {
                break;
            }
        }
    });

    run_guest_frames(frame_in_rx, frame_out_tx, guest_mac, dialer, epoch_rx, stop_rx).await;
}

async fn run_guest_frames(
    mut frame_in_rx: mpsc::Receiver<Vec<u8>>,
    frame_out_tx: mpsc::Sender<Vec<u8>>,
    guest_mac: [u8; 6],
    dialer: Arc<RwLock<VnetDialer>>,
    mut epoch_rx: watch::Receiver<u64>,
    mut stop_rx: watch::Receiver<bool>,
) {

    let epoch = Instant::now();
    let now_smol = |e: Instant| SmolInstant::from_micros(e.elapsed().as_micros() as i64);

    let mut dev = QueueDevice {
        rx: VecDeque::new(),
        tx: VecDeque::new(),
    };
    let mut iface = new_ip_interface(&mut dev, now_smol(epoch));
    let mut last_guest_mac = guest_mac;

    let mut sockets = SocketSet::new(vec![]);
    let mut flows: HashMap<SocketHandle, ActiveFlow> = HashMap::new();
    let mut flow_keys: HashMap<FlowKey, SocketHandle> = HashMap::new();
    let wake = Arc::new(Notify::new());
    let mut tick = tokio::time::interval(Duration::from_millis(10));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    loop {
        tokio::select! {
            _ = stop_rx.changed() => break,
            Ok(()) = epoch_rx.changed() => {
                // Cut every live socket immediately when the upstream proxy changes so no flow leaks the old IP.
                let aborted: Vec<SocketHandle> = flows
                    .drain()
                    .map(|(h, flow)| {
                        sockets.get_mut::<tcp::Socket>(h).abort();
                        flow.abort();
                        h
                    })
                    .collect();
                flow_keys.clear();
                if !aborted.is_empty() {
                    iface.poll(now_smol(epoch), &mut dev, &mut sockets);
                    for h in aborted {
                        sockets.remove(h);
                    }
                }
            }
            frame = frame_in_rx.recv() => {
                let Some(frame) = frame else { break };
                handle_guest_frame(
                    frame,
                    guest_mac,
                    &mut last_guest_mac,
                    &mut iface,
                    now_smol(epoch),
                    &mut dev,
                    &mut sockets,
                    &mut flows,
                    &mut flow_keys,
                    &dialer,
                    &wake,
                    &frame_out_tx,
                );
            }
            _ = wake.notified() => {}
            _ = tick.tick(), if !flows.is_empty() => {}
        }

        let ts = now_smol(epoch);
        iface.poll(ts, &mut dev, &mut sockets);

        let mut to_remove = Vec::new();
        for (&handle, flow) in flows.iter_mut() {
            let sock = sockets.get_mut::<tcp::Socket>(handle);

            // True TCP backpressure: only consume from smoltcp when outbound channel has capacity.
            while sock.can_recv() {
                let Ok(permit) = flow.to_remote.try_reserve() else {
                    break;
                };
                let mut tmp = [0u8; 8192];
                match sock.recv_slice(&mut tmp) {
                    Ok(n) if n > 0 => permit.send(tmp[..n].to_vec()),
                    _ => break,
                }
            }

            // Bounded receive buffer from remote so a slow guest cannot OOM the host.
            while !flow.remote_closed && flow.pending_from_remote.len() < MAX_PENDING_FROM_REMOTE {
                match flow.from_remote.try_recv() {
                    Ok(chunk) => flow.pending_from_remote.extend(chunk),
                    Err(mpsc::error::TryRecvError::Empty) => break,
                    Err(mpsc::error::TryRecvError::Disconnected) => {
                        flow.remote_closed = true;
                        break;
                    }
                }
            }

            while sock.can_send() && !flow.pending_from_remote.is_empty() {
                let (s1, _) = flow.pending_from_remote.as_slices();
                match sock.send_slice(s1) {
                    Ok(n) if n > 0 => {
                        flow.pending_from_remote.drain(..n);
                    }
                    _ => break,
                }
            }

            if flow.remote_closed && flow.pending_from_remote.is_empty() && sock.is_open() {
                sock.close();
            }
            if matches!(sock.state(), TcpState::Closed) {
                to_remove.push(handle);
            }
        }

        for h in to_remove {
            if let Some(flow) = flows.remove(&h) {
                flow_keys.remove(&flow.key);
                flow.abort();
            }
            sockets.remove(h);
        }

        iface.poll(now_smol(epoch), &mut dev, &mut sockets);
        while let Some(ip_pkt) = dev.tx.pop_front() {
            let eth_frame = wrap_ipv4_ethernet(last_guest_mac, &ip_pkt);
            if frame_out_tx.send(eth_frame).await.is_err() {
                break;
            }
        }
    }

    for (_, flow) in flows.drain() {
        flow.abort();
    }
}

/// smoltcp runs at Medium::Ip with any_ip + default route so outbound TCP works without
/// Ethernet ARP/neighbor interference (ARP and DHCP are handled directly on Ethernet frames).
fn new_ip_interface(dev: &mut QueueDevice, now: SmolInstant) -> Interface {
    let mut cfg = IfaceConfig::new(HardwareAddress::Ip);
    cfg.random_seed = 0x51525;
    let mut iface = Interface::new(cfg, dev, now);
    iface.update_ip_addrs(|addrs| {
        let _ = addrs.push(IpCidr::new(IpAddress::Ipv4(GATEWAY_IP), 24));
    });
    let _ = iface.routes_mut().add_default_ipv4_route(GATEWAY_IP);
    iface.set_any_ip(true);
    iface
}

fn wrap_ipv4_ethernet(dst_mac: [u8; 6], ip_pkt: &[u8]) -> Vec<u8> {
    let mut frame = Vec::with_capacity(14 + ip_pkt.len());
    frame.extend_from_slice(&dst_mac);
    frame.extend_from_slice(&GATEWAY_MAC);
    frame.extend_from_slice(&0x0800u16.to_be_bytes());
    frame.extend_from_slice(ip_pkt);
    frame
}

fn build_arp_reply(src_mac: [u8; 6], pkt: &[u8]) -> Option<Vec<u8>> {
    if pkt.len() < 28 || pkt[0..6] != [0, 1, 8, 0, 6, 4] || pkt[6..8] != [0, 1] {
        return None;
    }
    let sender_ip = Ipv4Addr::new(pkt[14], pkt[15], pkt[16], pkt[17]);
    let target_ip = Ipv4Addr::new(pkt[24], pkt[25], pkt[26], pkt[27]);
    if target_ip != GATEWAY_IP || sender_ip == target_ip {
        return None;
    }
    let mut frame = Vec::with_capacity(42);
    frame.extend_from_slice(&src_mac);
    frame.extend_from_slice(&GATEWAY_MAC);
    frame.extend_from_slice(&0x0806u16.to_be_bytes());
    frame.extend_from_slice(&[0, 1, 8, 0, 6, 4, 0, 2]);
    frame.extend_from_slice(&GATEWAY_MAC);
    frame.extend_from_slice(&GATEWAY_IP.octets());
    frame.extend_from_slice(&pkt[8..14]);
    frame.extend_from_slice(&sender_ip.octets());
    Some(frame)
}

#[allow(clippy::too_many_arguments)]
fn handle_guest_frame(
    frame: Vec<u8>,
    guest_mac: [u8; 6],
    last_guest_mac: &mut [u8; 6],
    iface: &mut Interface,
    now: SmolInstant,
    dev: &mut QueueDevice,
    sockets: &mut SocketSet<'static>,
    flows: &mut HashMap<SocketHandle, ActiveFlow>,
    flow_keys: &mut HashMap<FlowKey, SocketHandle>,
    dialer: &Arc<RwLock<VnetDialer>>,
    wake: &Arc<Notify>,
    frame_out_tx: &mpsc::Sender<Vec<u8>>,
) {
    let Ok(eth) = EthernetFrame::new_checked(&frame) else {
        return;
    };
    let src_mac = eth.src_addr().0;
    if src_mac != [0; 6] && src_mac != [0xff; 6] {
        *last_guest_mac = src_mac;
    }
    match eth.ethertype() {
        EthernetProtocol::Arp => {
            if let Some(reply) = build_arp_reply(src_mac, eth.payload()) {
                let out_tx = frame_out_tx.clone();
                tokio::spawn(async move {
                    let _ = out_tx.send(reply).await;
                });
            }
        }
        EthernetProtocol::Ipv4 => {
            let Ok(ip) = Ipv4Packet::new_checked(eth.payload()) else {
                return;
            };
            let total_len = ip.total_len() as usize;
            if total_len < 20 || total_len > eth.payload().len() {
                return;
            }
            let src = ip.src_addr();
            let dst = ip.dst_addr();
            match ip.next_header() {
                IpProtocol::Udp => {
                    if let Ok(udp) = UdpPacket::new_checked(ip.payload()) {
                        let dport = udp.dst_port();
                        if dport == 67 {
                            if let Some(reply) = build_dhcp_reply(guest_mac, udp.payload()) {
                                let out_tx = frame_out_tx.clone();
                                tokio::spawn(async move {
                                    let _ = out_tx.send(reply).await;
                                });
                            }
                            return;
                        }
                        if dst == GATEWAY_IP && dport == 53 {
                            let query = udp.payload().to_vec();
                            let src_port = udp.src_port();
                            let d = dialer
                                .read()
                                .map(|g| g.clone())
                                .unwrap_or(VnetDialer::Direct);
                            let out_tx = frame_out_tx.clone();
                            tokio::spawn(async move {
                                if let Ok(ans) = resolve_dns(&d, &query).await {
                                    let payload = truncate_udp_dns(&ans);
                                    let reply = build_udp_frame(
                                        GATEWAY_MAC,
                                        src_mac,
                                        GATEWAY_IP,
                                        src,
                                        53,
                                        src_port,
                                        &payload,
                                    );
                                    let _ = out_tx.send(reply).await;
                                }
                            });
                        }
                    }
                    // Drop all other UDP packets to prevent host IP leaks.
                }
                IpProtocol::Tcp => {
                    if let Ok(tcp_pkt) = TcpPacket::new_checked(ip.payload()) {
                        let is_syn = tcp_pkt.syn() && !tcp_pkt.ack();
                        let dport = tcp_pkt.dst_port();
                        let sport = tcp_pkt.src_port();
                        let key = FlowKey {
                            src_ip: src,
                            src_port: sport,
                            dst_ip: dst,
                            dst_port: dport,
                        };
                        let is_gateway_dns = dst == GATEWAY_IP && dport == 53;
                        if is_syn && (!is_internal_ip(dst) || is_gateway_dns) {
                            if let Some(&old_h) = flow_keys.get(&key) {
                                let state = sockets.get::<tcp::Socket>(old_h).state();
                                if !matches!(state, TcpState::Listen | TcpState::SynReceived) {
                                    if let Some(old_flow) = flows.remove(&old_h) {
                                        old_flow.abort();
                                    }
                                    flow_keys.remove(&key);
                                    sockets.get_mut::<tcp::Socket>(old_h).abort();
                                    sockets.remove(old_h);
                                }
                            }
                            if !flow_keys.contains_key(&key) && flows.len() < MAX_FLOWS {
                                let mut sock = tcp::Socket::new(
                                    tcp::SocketBuffer::new(vec![0u8; TCP_BUF]),
                                    tcp::SocketBuffer::new(vec![0u8; TCP_BUF]),
                                );
                                sock.set_nagle_enabled(false);
                                let ep = IpListenEndpoint {
                                    addr: Some(IpAddress::Ipv4(dst)),
                                    port: dport,
                                };
                                if sock.listen(ep).is_ok() {
                                    let handle = sockets.add(sock);
                                    let (to_rem_tx, mut to_rem_rx) = mpsc::channel::<Vec<u8>>(64);
                                    let (from_rem_tx, from_rem_rx) = mpsc::channel::<Vec<u8>>(32);
                                    let d = dialer
                                        .read()
                                        .map(|g| g.clone())
                                        .unwrap_or(VnetDialer::Direct);
                                    let wake_cb = Arc::clone(wake);

                                    let task = if is_gateway_dns {
                                        tokio::spawn(async move {
                                            serve_tcp_dns_flow(d, to_rem_rx, from_rem_tx, wake_cb)
                                                .await;
                                        })
                                    } else {
                                        let target = format!("{dst}:{dport}");
                                        tokio::spawn(async move {
                                            if let Ok(remote) = d.dial(&target).await {
                                                let _ = remote.set_nodelay(true);
                                                let (mut r_in, mut r_out) = remote.into_split();
                                                let w_task = tokio::spawn(async move {
                                                    while let Some(chunk) = to_rem_rx.recv().await {
                                                        if r_out.write_all(&chunk).await.is_err() {
                                                            break;
                                                        }
                                                    }
                                                });
                                                let mut buf = [0u8; 8192];
                                                loop {
                                                    match r_in.read(&mut buf).await {
                                                        Ok(0) | Err(_) => break,
                                                        Ok(n) => {
                                                            if from_rem_tx
                                                                .send(buf[..n].to_vec())
                                                                .await
                                                                .is_err()
                                                            {
                                                                break;
                                                            }
                                                            wake_cb.notify_one();
                                                        }
                                                    }
                                                }
                                                w_task.abort();
                                            }
                                            drop(from_rem_tx);
                                            wake_cb.notify_one();
                                        })
                                    };

                                    flow_keys.insert(key, handle);
                                    flows.insert(
                                        handle,
                                        ActiveFlow {
                                            key,
                                            to_remote: to_rem_tx,
                                            from_remote: from_rem_rx,
                                            pending_from_remote: VecDeque::new(),
                                            remote_closed: false,
                                            task,
                                        },
                                    );
                                    // Poll immediately so this listening socket binds the SYN before another SYN to the same dst arrives.
                                    dev.rx.push_back(eth.payload()[..total_len].to_vec());
                                    iface.poll(now, dev, sockets);
                                    return;
                                }
                            }
                        }
                        dev.rx.push_back(eth.payload()[..total_len].to_vec());
                    }
                }
                _ => {}
            }
        }
        _ => {}
    }
}

async fn serve_tcp_dns_flow(
    dialer: VnetDialer,
    mut to_rem_rx: mpsc::Receiver<Vec<u8>>,
    from_rem_tx: mpsc::Sender<Vec<u8>>,
    wake: Arc<Notify>,
) {
    let mut buf = Vec::new();
    while let Some(chunk) = to_rem_rx.recv().await {
        buf.extend_from_slice(&chunk);
        while buf.len() >= 2 {
            let msg_len = u16::from_be_bytes([buf[0], buf[1]]) as usize;
            if buf.len() < 2 + msg_len {
                break;
            }
            let query = buf[2..2 + msg_len].to_vec();
            buf.drain(..2 + msg_len);
            if let Ok(ans) = resolve_dns(&dialer, &query).await {
                let mut framed = Vec::with_capacity(2 + ans.len());
                framed.extend_from_slice(&(ans.len() as u16).to_be_bytes());
                framed.extend_from_slice(&ans);
                if from_rem_tx.send(framed).await.is_err() {
                    return;
                }
                wake.notify_one();
            } else {
                return;
            }
        }
    }
}

fn is_internal_ip(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    (o[0] == SUBNET_PREFIX[0] && o[1] == SUBNET_PREFIX[1] && o[2] == SUBNET_PREFIX[2])
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_unspecified()
}

fn doh_tls_config() -> Arc<rustls::ClientConfig> {
    static CFG: OnceLock<Arc<rustls::ClientConfig>> = OnceLock::new();
    Arc::clone(CFG.get_or_init(|| {
        let roots = rustls::RootCertStore {
            roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
        };
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let cfg = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .expect("rustls ring protocol versions")
            .with_root_certificates(roots)
            .with_no_client_auth();
        Arc::new(cfg)
    }))
}

async fn resolve_dns(dialer: &VnetDialer, query: &[u8]) -> Result<Vec<u8>, String> {
    if let Ok(ans) = dns_over_https(dialer, query).await {
        return Ok(ans);
    }
    dns_over_tcp(dialer, query).await
}

async fn dns_over_https(dialer: &VnetDialer, query: &[u8]) -> Result<Vec<u8>, String> {
    if query.len() > 65535 {
        return Err("dns query too large".into());
    }
    let stream = tokio::time::timeout(DNS_TIMEOUT, dialer.dial(DOH_ADDR))
        .await
        .map_err(|_| "doh dial timeout".to_string())??;
    let connector = TlsConnector::from(doh_tls_config());
    let server_name =
        ServerName::try_from(DOH_HOST.to_string()).map_err(|e| format!("sni: {e}"))?;
    let mut tls = tokio::time::timeout(DNS_TIMEOUT, connector.connect(server_name, stream))
        .await
        .map_err(|_| "doh tls timeout".to_string())?
        .map_err(|e| format!("doh tls: {e}"))?;

    let req_hdr = format!(
        "POST /dns-query HTTP/1.1\r\nHost: {DOH_HOST}\r\nContent-Type: application/dns-message\r\nAccept: application/dns-message\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        query.len()
    );
    tls.write_all(req_hdr.as_bytes())
        .await
        .map_err(|e| e.to_string())?;
    tls.write_all(query).await.map_err(|e| e.to_string())?;
    tls.flush().await.map_err(|e| e.to_string())?;

    let mut resp = Vec::new();
    let mut tmp = [0u8; 4096];
    let read_res = tokio::time::timeout(DNS_TIMEOUT, async {
        loop {
            let n = tls.read(&mut tmp).await.map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            if resp.len() + n > 128 * 1024 {
                return Err("doh response too large".to_string());
            }
            resp.extend_from_slice(&tmp[..n]);
        }
        Ok::<(), String>(())
    })
    .await
    .map_err(|_| "doh read timeout".to_string())?;
    read_res?;

    let sep = resp
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| "doh invalid http response".to_string())?;
    let head = std::str::from_utf8(&resp[..sep]).unwrap_or_default();
    let status_ok = head
        .lines()
        .next()
        .is_some_and(|l| l.contains(" 200 "));
    if !status_ok {
        return Err(format!("doh status: {}", head.lines().next().unwrap_or("")));
    }
    let body = &resp[sep + 4..];
    let is_chunked = head
        .lines()
        .any(|l| l.to_ascii_lowercase().starts_with("transfer-encoding:") && l.to_ascii_lowercase().contains("chunked"));
    if is_chunked {
        decode_chunked_http(body)
    } else {
        Ok(body.to_vec())
    }
}

fn decode_chunked_http(mut data: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    while !data.is_empty() {
        let Some(crlf) = data.windows(2).position(|w| w == b"\r\n") else {
            break;
        };
        let size_str = std::str::from_utf8(&data[..crlf])
            .unwrap_or_default()
            .split(';')
            .next()
            .unwrap_or_default()
            .trim();
        let sz = usize::from_str_radix(size_str, 16)
            .map_err(|_| "invalid chunked size".to_string())?;
        data = &data[crlf + 2..];
        if sz == 0 {
            break;
        }
        if data.len() < sz {
            return Err("truncated chunked body".to_string());
        }
        out.extend_from_slice(&data[..sz]);
        data = &data[sz..];
        if data.starts_with(b"\r\n") {
            data = &data[2..];
        }
    }
    Ok(out)
}

async fn dns_over_tcp(dialer: &VnetDialer, query: &[u8]) -> Result<Vec<u8>, String> {
    if query.len() > 65535 {
        return Err("dns query too large".into());
    }
    let mut stream = tokio::time::timeout(DNS_TIMEOUT, dialer.dial(TCP_DNS_ADDR))
        .await
        .map_err(|_| "dns dial timeout".to_string())??;
    let mut framed = Vec::with_capacity(2 + query.len());
    framed.extend_from_slice(&(query.len() as u16).to_be_bytes());
    framed.extend_from_slice(query);
    stream
        .write_all(&framed)
        .await
        .map_err(|e| e.to_string())?;
    let mut len_b = [0u8; 2];
    stream
        .read_exact(&mut len_b)
        .await
        .map_err(|e| e.to_string())?;
    let n = u16::from_be_bytes(len_b) as usize;
    let mut ans = vec![0u8; n];
    stream.read_exact(&mut ans).await.map_err(|e| e.to_string())?;
    Ok(ans)
}

pub(crate) fn truncate_udp_dns(ans: &[u8]) -> Vec<u8> {
    if ans.len() <= MAX_UDP_DNS_PAYLOAD {
        return ans.to_vec();
    }
    // Set TC (Truncated) flag in DNS header so stub resolver retries over TCP (192.168.127.1:53).
    let mut out = ans[..MAX_UDP_DNS_PAYLOAD.min(ans.len())].to_vec();
    if out.len() >= 12 {
        out[2] |= 0x02;
        // Zero answer/authority/additional counts when truncating mid-RR to keep packet valid.
        out[6..12].fill(0);
    }
    out
}

fn build_dhcp_reply(guest_mac: [u8; 6], req: &[u8]) -> Option<Vec<u8>> {
    if req.len() < 244 || req[0] != 1 {
        return None;
    }
    if req[236..240] != [99, 130, 83, 99] {
        return None;
    }
    let mut msg_type = 0u8;
    let mut i = 240usize;
    while i < req.len() {
        let opt = req[i];
        if opt == 255 {
            break;
        }
        if opt == 0 {
            i += 1;
            continue;
        }
        if i + 1 >= req.len() {
            break;
        }
        let len = req[i + 1] as usize;
        if i + 2 + len > req.len() {
            break;
        }
        if opt == 53 && len == 1 {
            msg_type = req[i + 2];
        }
        i += 2 + len;
    }
    let reply_type = match msg_type {
        1 => 2u8, // DISCOVER -> OFFER
        3 => 5u8, // REQUEST -> ACK
        _ => return None,
    };

    let mut out = vec![0u8; 300];
    out[0] = 2; // BOOTREPLY
    out[1] = 1; // Ethernet
    out[2] = 6; // MAC len
    out[4..8].copy_from_slice(&req[4..8]);
    out[16..20].copy_from_slice(&GUEST_IP.octets());
    out[20..24].copy_from_slice(&GATEWAY_IP.octets());
    out[28..34].copy_from_slice(&guest_mac);
    out[236..240].copy_from_slice(&[99, 130, 83, 99]);

    let mut o = 240usize;
    let opts: &[&[u8]] = &[
        &[53, 1, reply_type],
        &[54, 4, 192, 168, 127, 1],
        &[51, 4, 0, 1, 81, 128],
        &[1, 4, 255, 255, 255, 0],
        &[3, 4, 192, 168, 127, 1],
        &[6, 4, 192, 168, 127, 1],
        &[255],
    ];
    for chunk in opts {
        out[o..o + chunk.len()].copy_from_slice(chunk);
        o += chunk.len();
    }
    out.truncate(o);

    Some(build_udp_frame(
        GATEWAY_MAC,
        [0xff; 6],
        GATEWAY_IP,
        Ipv4Addr::BROADCAST,
        67,
        68,
        &out,
    ))
}

fn build_udp_frame(
    src_mac: [u8; 6],
    dst_mac: [u8; 6],
    src_ip: Ipv4Addr,
    dst_ip: Ipv4Addr,
    src_port: u16,
    dst_port: u16,
    payload: &[u8],
) -> Vec<u8> {
    let udp_len = (8 + payload.len()) as u16;
    let ip_len = 20 + udp_len;
    let mut frame = vec![0u8; 14 + ip_len as usize];

    frame[0..6].copy_from_slice(&dst_mac);
    frame[6..12].copy_from_slice(&src_mac);
    frame[12..14].copy_from_slice(&0x0800u16.to_be_bytes());

    let ip = &mut frame[14..34];
    ip[0] = 0x45;
    ip[2..4].copy_from_slice(&ip_len.to_be_bytes());
    ip[8] = 64;
    ip[9] = 17;
    ip[12..16].copy_from_slice(&src_ip.octets());
    ip[16..20].copy_from_slice(&dst_ip.octets());
    let csum = ipv4_checksum(ip);
    ip[10..12].copy_from_slice(&csum.to_be_bytes());

    let udp = &mut frame[34..42];
    udp[0..2].copy_from_slice(&src_port.to_be_bytes());
    udp[2..4].copy_from_slice(&dst_port.to_be_bytes());
    udp[4..6].copy_from_slice(&udp_len.to_be_bytes());
    frame[42..].copy_from_slice(payload);
    frame
}

fn ipv4_checksum(hdr: &[u8]) -> u16 {
    let mut sum = 0u32;
    for &chunk in hdr.as_chunks::<2>().0 {
        sum += u16::from_be_bytes(chunk) as u32;
    }
    while (sum >> 16) != 0 {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    !(sum as u16)
}

#[cfg(test)]
mod vnet_unit_tests {
    use super::*;

    #[test]
    fn repeated_apk_launch_preserves_flows_until_route_changes() {
        let td = tempfile::tempdir().unwrap();
        let (dialer_epoch, epoch) = watch::channel(0);
        let vnet = Vnet {
            dialer: Arc::new(RwLock::new(VnetDialer::Direct)),
            dialer_epoch,
            socket_path: td.path().join("test.sock"),
            stop_tx: watch::channel(false).0,
        };
        vnet.set_dialer(VnetDialer::Direct);
        assert_eq!(*epoch.borrow(), 0);
        let mut proxy = Upstream { port: 8080, ..Default::default() };
        vnet.set_dialer(VnetDialer::Proxy(proxy.clone()));
        vnet.set_dialer(VnetDialer::Proxy(proxy.clone()));
        assert_eq!(*epoch.borrow(), 1);
        proxy.port += 1;
        vnet.set_dialer(VnetDialer::Proxy(proxy));
        assert_eq!(*epoch.borrow(), 2);
        vnet.set_dialer(VnetDialer::Direct);
        assert_eq!(*epoch.borrow(), 3);
    }

    #[test]
    fn truncates_oversized_udp_dns_with_tc_flag() {
        let mut big = vec![0u8; 2000];
        big[0] = 0x12;
        big[1] = 0x34;
        big[2] = 0x81;
        big[6] = 0;
        big[7] = 5;
        let out = truncate_udp_dns(&big);
        assert_eq!(out.len(), MAX_UDP_DNS_PAYLOAD);
        assert_ne!(out[2] & 0x02, 0, "TC bit must be set");
        assert_eq!(&out[6..12], &[0u8; 6]);
    }

    #[test]
    fn decodes_chunked_doh_body() {
        let raw = b"4\r\nABCD\r\n2\r\nEF\r\n0\r\n\r\n";
        assert_eq!(decode_chunked_http(raw).unwrap(), b"ABCDEF");
    }

    #[test]
    fn arp_answers_gateway_only_never_guest_ip() {
        let guest_mac = [0x52, 0x54, 0x00, 0xaa, 0xbb, 0xcc];
        let mk_arp = |sender: Ipv4Addr, target: Ipv4Addr| {
            let mut p = vec![0, 1, 8, 0, 6, 4, 0, 1];
            p.extend_from_slice(&guest_mac);
            p.extend_from_slice(&sender.octets());
            p.extend_from_slice(&[0; 6]);
            p.extend_from_slice(&target.octets());
            p
        };
        let gw_reply = build_arp_reply(guest_mac, &mk_arp(GUEST_IP, GATEWAY_IP));
        assert!(gw_reply.is_some(), "must answer ARP for gateway");
        let self_reply = build_arp_reply(guest_mac, &mk_arp(Ipv4Addr::UNSPECIFIED, GUEST_IP));
        assert!(self_reply.is_none(), "must never answer ARP for guest IP");
    }

    #[test]
    fn tcp_syn_to_public_ip_produces_synack_via_ip_medium() {
        use smoltcp::wire::{Ipv4Repr, TcpRepr};

        let mut dev = QueueDevice {
            rx: VecDeque::new(),
            tx: VecDeque::new(),
        };
        let now = SmolInstant::from_millis(100);
        let mut iface = new_ip_interface(&mut dev, now);
        let mut sockets = SocketSet::new(vec![]);

        let dst_ip = Ipv4Addr::new(93, 184, 216, 34);
        let mut sock = tcp::Socket::new(
            tcp::SocketBuffer::new(vec![0u8; TCP_BUF]),
            tcp::SocketBuffer::new(vec![0u8; TCP_BUF]),
        );
        sock.set_nagle_enabled(false);
        sock.listen(IpListenEndpoint {
            addr: Some(IpAddress::Ipv4(dst_ip)),
            port: 443,
        })
        .unwrap();
        let h = sockets.add(sock);

        let tcp_repr = TcpRepr {
            src_port: 45123,
            dst_port: 443,
            control: smoltcp::wire::TcpControl::Syn,
            seq_number: smoltcp::wire::TcpSeqNumber(1000),
            ack_number: None,
            window_len: 65535,
            window_scale: None,
            max_seg_size: Some(1460),
            sack_permitted: false,
            sack_ranges: [None, None, None],
            timestamp: None,
            payload: &[],
        };
        let ip_repr = Ipv4Repr {
            src_addr: GUEST_IP,
            dst_addr: dst_ip,
            next_header: IpProtocol::Tcp,
            payload_len: tcp_repr.buffer_len(),
            hop_limit: 64,
        };
        let mut ip_buf = vec![0u8; ip_repr.buffer_len() + tcp_repr.buffer_len()];
        let mut ip_pkt = Ipv4Packet::new_unchecked(&mut ip_buf);
        ip_repr.emit(&mut ip_pkt, &smoltcp::phy::ChecksumCapabilities::default());
        let mut tcp_pkt = TcpPacket::new_unchecked(ip_pkt.payload_mut());
        tcp_repr.emit(
            &mut tcp_pkt,
            &IpAddress::Ipv4(GUEST_IP),
            &IpAddress::Ipv4(dst_ip),
            &smoltcp::phy::ChecksumCapabilities::default(),
        );

        dev.rx.push_back(ip_buf);
        iface.poll(now, &mut dev, &mut sockets);

        assert_eq!(sockets.get::<tcp::Socket>(h).state(), TcpState::SynReceived);
        let reply = dev.tx.pop_front().expect("smoltcp must emit SYN-ACK packet");
        let rep_ip = Ipv4Packet::new_checked(&reply).unwrap();
        assert_eq!(rep_ip.src_addr(), dst_ip);
        assert_eq!(rep_ip.dst_addr(), GUEST_IP);
        let rep_tcp = TcpPacket::new_checked(rep_ip.payload()).unwrap();
        assert!(rep_tcp.syn() && rep_tcp.ack(), "reply must be SYN-ACK");
    }
}
