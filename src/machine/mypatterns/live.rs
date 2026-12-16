//! Experimental local MyPatterns discovery and transfer for a physical NCH05AX
//! or Florence. Nothing in the simulated exchange calls this code.
//!
//! Only discovery/selection, status, hoop, design information, stitch
//! position and the two file packets are supported. No settings writes,
//! erase, initialization, page changes or motion commands.
use super::{CHUNK, MAX_BYTES, checksum, chunk, connection_for, frame, header_for, word};
use anyhow::{Context, Result, bail, ensure};
use std::{
    io::ErrorKind,
    net::{Ipv4Addr, SocketAddrV4, UdpSocket},
    time::{Duration, Instant},
};

const SEND: u16 = 8888;
const REPLY: u16 = 8889;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Identity {
    peer: Ipv4Addr,
    name: Vec<u8>,
    model: u16,
    version: u16,
    beta: usize,
}

#[derive(Clone, Debug)]
pub struct Machine {
    identity: Identity,
    pub hoop: Option<(u16, u16)>,
    pub busy: bool,
    pub initialized: bool,
    pub stored: usize,
    pub sum: usize,
    pub stitch: Option<usize>,
}

impl Machine {
    pub fn model(&self) -> u16 {
        self.identity.model
    }
    pub fn version(&self) -> u16 {
        self.identity.version
    }
    pub fn ready(&self, hoop: (u16, u16)) -> bool {
        !self.busy && self.initialized && self.stored == 0 && self.hoop == Some(hoop)
    }
}

/// No raw datagrams, filenames, addresses or client/device identities in
/// the diagnostic log. Keep the progress stream separate from the log.
pub enum Event {
    Poll,
    Note(String),
    Acknowledged(usize),
}

/// One MyPatterns responder. Keep the identity from discovery so that
/// selecting an address reassigned to another machine fails closed.
#[derive(Clone, Debug)]
pub struct Client {
    address: Ipv4Addr,
    id: String,
    listed: Identity,
}

fn client_id(mut id: [u8; 16]) -> String {
    id[6] = (id[6] & 15) | 0x40;
    id[8] = (id[8] & 63) | 0x80;
    let raw = format!("{:032x}", u128::from_be_bytes(id));
    format!(
        "{}-{}-{}-{}-{}",
        &raw[..8],
        &raw[8..12],
        &raw[12..16],
        &raw[16..20],
        &raw[20..]
    )
}

fn identity(peer: Ipv4Addr, req: &[u8], r: &[u8]) -> Result<Identity> {
    ensure!(
        (178..=512).contains(&r.len())
            && r[3] == 1
            && r[4] == 1 - req[4]
            && u16::from_le_bytes([r[0], r[1]]) as usize + 2 == r.len()
            && checksum(r) == 0,
        "Unknown MyPatterns connection reply"
    );
    ensure!(
        r[5..21] == req[5..21] && r[21..57] == req[21..57],
        "Connection reply did not echo the client identity"
    );
    let name = r[77..95].split(|b| *b == 0).next().unwrap_or_default();
    ensure!(!name.is_empty(), "Missing machine identity");
    Ok(Identity {
        peer,
        name: name.to_vec(),
        version: u16::from_le_bytes([r[168], r[169]]),
        model: u16::from_le_bytes([r[170], r[171]]),
        beta: word(r, 172),
    })
}

/// Limited broadcast stays on the LAN. The route lookup obtains the
/// return address; no search of individual hosts or other ports.
pub fn discover(random: [u8; 16], events: impl FnMut(Event) -> bool) -> Result<Vec<Client>> {
    let target = SocketAddrV4::new(Ipv4Addr::BROADCAST, SEND);
    let route = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
    route.set_broadcast(true)?;
    route.connect(target)?;
    let std::net::SocketAddr::V4(local) = route.local_addr()? else {
        bail!("IPv4 required")
    };
    let local = *local.ip();
    ensure!(
        local.is_private() || local.is_link_local(),
        "No private IPv4 network"
    );
    drop(route);
    let socket = UdpSocket::bind((local, REPLY)).context("Cannot listen on UDP 8889")?;
    socket.set_broadcast(true)?;
    socket.set_ttl(1)?;
    scan(
        &socket,
        local,
        target,
        random,
        Duration::from_millis(900),
        events,
    )
}

fn scan(
    socket: &UdpSocket,
    local: Ipv4Addr,
    target: SocketAddrV4,
    random: [u8; 16],
    interval: Duration,
    mut events: impl FnMut(Event) -> bool,
) -> Result<Vec<Client>> {
    let id = client_id(random);
    let request = connection_for(false, &local.to_string(), id.as_bytes());
    let mut machines = Vec::<Client>::new();
    let mut ignored = 0;
    let mut buf = [0u8; 513];
    socket.set_read_timeout(Some(Duration::from_millis(60)))?;
    for _ in 0..2 {
        ensure!(events(Event::Note("TX 00 discovery".into())), "Cancelled");
        socket.send_to(&request, target)?;
        let until = Instant::now() + interval;
        while Instant::now() < until {
            ensure!(events(Event::Poll), "Cancelled");
            let (n, from) = match socket.recv_from(&mut buf) {
                Ok(r) => r,
                Err(e)
                    if matches!(
                        e.kind(),
                        ErrorKind::TimedOut | ErrorKind::WouldBlock | ErrorKind::Interrupted
                    ) =>
                {
                    continue;
                }
                Err(e) => return Err(e.into()),
            };
            let std::net::SocketAddr::V4(from) = from else {
                continue;
            };
            let address = *from.ip();
            if !target.ip().is_loopback()
                && (address == local || !(address.is_private() || address.is_link_local()))
            {
                continue;
            }
            let r = &buf[..n];
            let Ok(listed) = identity(address, &request, r) else {
                if r.get(3) == Some(&1) && ignored < 3 {
                    ignored += 1;
                    ensure!(
                        events(Event::Note(format!(
                            "RX 01 ignored len={n} xor-ok={} echo={}",
                            checksum(r) == 0,
                            r.get(5..57) == Some(&request[5..57])
                        ))),
                        "Cancelled"
                    );
                }
                continue;
            };
            if machines.len() < 64 && !machines.iter().any(|m| m.address == address) {
                ensure!(
                    events(Event::Note(format!(
                        "RX 01 model={} fw={}",
                        listed.model, listed.version
                    ))),
                    "Cancelled"
                );
                machines.push(Client {
                    address,
                    id: id.clone(),
                    listed,
                });
            }
        }
    }
    machines.sort_by_key(|c| c.address);
    Ok(machines)
}

impl Client {
    /// Short machine label from the selection reply. Do not log it.
    pub fn name(&self) -> String {
        let text = String::from_utf8_lossy(&self.listed.name);
        text.chars().filter(|c| !c.is_control()).collect()
    }

    pub fn address(&self) -> Ipv4Addr {
        self.address
    }
    pub fn model(&self) -> u16 {
        self.listed.model
    }
    pub fn version(&self) -> u16 {
        self.listed.version
    }

    /// Run on a worker thread. Returning false cancels before the next write.
    pub fn inspect(&self, events: impl FnMut(Event) -> bool) -> Result<Machine> {
        Link::open(self, events)?.inspect()
    }

    /// Require a previous successful test and repeat it immediately before
    /// the header. Never resume a partial file or replace existing work.
    pub fn send(
        &self,
        tested: &Machine,
        hoop: (u16, u16),
        bytes: &[u8],
        events: impl FnMut(Event) -> bool,
    ) -> Result<Machine> {
        Link::open(self, events)?.send(tested, hoop, bytes)
    }
}

struct Link<'a, F> {
    client: &'a Client,
    local: Ipv4Addr,
    socket: UdpSocket,
    peer: SocketAddrV4,
    timeout: Duration,
    events: F,
}

impl<'a, F: FnMut(Event) -> bool> Link<'a, F> {
    fn open(client: &'a Client, events: F) -> Result<Self> {
        let peer = SocketAddrV4::new(client.address, SEND);
        // Ask the OS which interface routes to this one machine. UDP
        // connect does not send a packet. Keep broadcast disabled.
        let route = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
        route.connect(peer)?;
        let std::net::SocketAddr::V4(local) = route.local_addr()? else {
            bail!("IPv4 required")
        };
        let local = *local.ip();
        ensure!(local != client.address, "Choose the machine's address");
        drop(route);
        let socket = UdpSocket::bind((local, REPLY)).context("Cannot listen on UDP 8889")?;
        socket.set_write_timeout(Some(Duration::from_secs(1)))?;
        Ok(Self {
            client,
            local,
            socket,
            peer,
            events,
            timeout: Duration::from_secs(3),
        })
    }

    fn event(&mut self, e: Event) -> Result<()> {
        ensure!((self.events)(e), "Cancelled");
        Ok(())
    }

    fn note(&mut self, text: String) -> Result<()> {
        self.event(Event::Note(text))
    }

    // Match only the requested command at the selected address. Some units
    // may send from a port other than the one accepting commands.
    fn exchange(&mut self, request: &[u8], wait: Duration) -> Result<Option<Vec<u8>>> {
        let cmd = request[3];
        if cmd != 0x10 {
            self.note(format!("TX {cmd:02x} len={}", request.len()))?;
        }
        self.event(Event::Poll)?;
        self.socket.send_to(request, self.peer)?;
        let deadline = Instant::now() + wait;
        let mut buf = [0u8; 513];
        while let Some(left) = deadline.checked_duration_since(Instant::now()) {
            self.event(Event::Poll)?;
            if left.is_zero() {
                break;
            }
            self.socket
                .set_read_timeout(Some(left.min(Duration::from_millis(100))))?;
            let (n, from) = match self.socket.recv_from(&mut buf) {
                Ok(r) => r,
                Err(e)
                    if matches!(
                        e.kind(),
                        ErrorKind::TimedOut | ErrorKind::WouldBlock | ErrorKind::Interrupted
                    ) =>
                {
                    self.event(Event::Poll)?;
                    continue;
                }
                Err(e) => return Err(e.into()),
            };
            if from.ip() != *self.peer.ip() {
                continue;
            }
            let packet = &buf[..n];
            if !(4..=512).contains(&n)
                || u16::from_le_bytes([buf[0], buf[1]]) as usize + 2 != n
                || checksum(packet) != 0
            {
                self.note(format!("RX invalid len={n}"))?;
                continue;
            }
            if buf[3] != cmd + 1 {
                continue;
            }
            // A delayed discovery reply can arrive while selecting. Old
            // chunk acknowledgments must not advance the upload either.
            if cmd == 0 && packet.get(4) != Some(&(1 - request[4])) {
                continue;
            }
            if cmd == 0x10 && packet.get(4..8) != Some(&request[12..16]) {
                continue;
            }
            if cmd != 0x10 {
                self.note(format!("RX {:02x} len={n}", packet[3]))?;
            }
            return Ok(Some(packet.to_vec()));
        }
        self.note(format!("timeout {cmd:02x}"))?;
        Ok(None)
    }

    fn ask(&mut self, request: &[u8]) -> Result<Vec<u8>> {
        self.exchange(request, self.timeout)?
            .with_context(|| format!("No matching reply to MyPatterns {:02x}", request[3]))
    }

    fn query(&mut self, cmd: u8, min: usize) -> Result<Vec<u8>> {
        let mut req = frame::<4>(cmd);
        req[2] = checksum(&req);
        let reply = self.ask(&req)?;
        ensure!(reply.len() >= min, "Short MyPatterns {cmd:02x} reply");
        Ok(reply)
    }

    fn info(&mut self) -> Result<(usize, usize, u8)> {
        let reply = self.query(0x12, 77)?;
        let values = (word(&reply, 4), word(&reply, 72), reply[76]);
        self.note(format!("stored={} page={}", values.0, values.2))?;
        Ok(values)
    }

    fn identify(&mut self) -> Result<(Identity, Vec<u8>)> {
        let req = connection_for(true, &self.local.to_string(), self.client.id.as_bytes());
        let r = self.ask(&req)?;
        let identity = identity(self.client.address, &req, &r)?;
        self.note(format!(
            "model={} fw={}.{} init={} sewing={} page={} bytes={}",
            identity.model,
            identity.version,
            identity.beta,
            r[176],
            r[177],
            r[167],
            word(&r, 95)
        ))?;
        Ok((identity, r))
    }

    fn inspect(&mut self) -> Result<Machine> {
        let listed = self.client.listed.clone();
        let (identity, reply) = self.identify()?;
        ensure!(
            identity == listed,
            "Machine identity changed during selection"
        );
        let mut req = frame::<5>(0x1e);
        req[4] = 4; // ask only for the busy bit
        req[2] = checksum(&req);
        let status = self.ask(&req)?;
        ensure!(status.len() >= 5, "Missing machine status");
        let area = self.query(0x18, 8)?;
        let code = word(&area, 4);
        let hoop = match code {
            1 => Some((120, 180)),
            2 => Some((50, 70)),
            _ => None,
        };
        self.note(format!("status={:02x} hoop={code}", status[4]))?;
        let (stored, sum, page) = self.info()?;
        let busy = status[4] & 4 != 0 || reply[177] != 0 || reply[167] != 0 || page != 0;
        let stitch = if stored > 0 && page == 1 {
            let progress = self.query(0x0a, 72)?;
            Some(word(&progress, 68))
        } else {
            None
        };
        let stored = stored.max(word(&reply, 95));
        Ok(Machine {
            identity,
            hoop,
            busy,
            initialized: reply[176] == 1,
            stored,
            sum,
            stitch,
        })
    }

    fn send(&mut self, tested: &Machine, hoop: (u16, u16), bytes: &[u8]) -> Result<Machine> {
        ensure!(
            tested.identity.peer == self.client.address && tested.ready(hoop),
            "Test the idle machine and hoop first"
        );
        ensure!(
            (48..=MAX_BYTES).contains(&bytes.len()) && bytes.starts_with(b"HSING12"),
            "Invalid ZHS file"
        );
        let dim = |i: usize| u16::from_le_bytes([bytes[i], bytes[i + 1]]);
        ensure!(
            (dim(44), dim(46)) == (hoop.0 * 10, hoop.1 * 10),
            "ZHS hoop mismatch"
        );
        let file = crate::formats::read::read_stitch_file(bytes, "zhs")?;
        ensure!(
            file.notes.is_empty()
                && file
                    .blocks
                    .iter()
                    .flat_map(|b| &b.runs)
                    .flatten()
                    .all(|p| p.x.abs() <= f64::from(hoop.0) * 5.
                        && p.y.abs() <= f64::from(hoop.1) * 5.),
            "Check ZHS bounds and header"
        );
        let mut device = self.inspect()?;
        ensure!(
            tested.identity == device.identity,
            "Machine changed since the connection test"
        );
        ensure!(
            device.ready(hoop),
            "Machine state or hoop changed, no file sent"
        );
        let header = header_for("Design.zhs", bytes, self.client.id.as_bytes())?;
        let wait = self.timeout.min(Duration::from_secs(2));
        // A missing header reply leaves the machine state unknown. Do not
        // re-enter file mode automatically, even though the app retries.
        let reply = self
            .exchange(&header, wait)?
            .context("No file header acknowledgment")?;
        ensure!(
            reply.len() == 4 || (reply.len() == 8 && word(&reply, 4) == 0),
            "Unrecognized file header acknowledgment"
        );
        let count = bytes.len().div_ceil(CHUNK);
        self.note(format!("TX 10 chunks={count} bytes={}", bytes.len()))?;
        for index in 0..count {
            for attempt in 1..=3 {
                if attempt > 1 {
                    self.note(format!("retry chunk={index} attempt={attempt}"))?;
                }
                let request = chunk(bytes, index, attempt);
                if let Some(ack) = self.exchange(&request, wait)? {
                    ensure!(ack.len() == 8, "Unrecognized file data acknowledgment");
                    self.event(Event::Acknowledged(word(&request, 4)))?;
                    break;
                }
                ensure!(attempt < 3, "No acknowledgment for chunk {index}");
            }
        }
        self.note(format!("RX 11 acknowledged={count}"))?;
        let (size, sum, page) = self
            .info()
            .context("Upload acknowledged, storage unverified")?;
        ensure!(
            size == bytes.len() && sum == word(&header, 72),
            "Stored file length or checksum did not match"
        );
        device.stored = size;
        device.sum = sum;
        device.busy = page != 0;
        Ok(device)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::SocketAddr;

    // Exercise actual datagrams on ephemeral local ports with a receiver
    // independent of the offline Upload simulator. Never touch the LAN.
    fn pair<'a, F: FnMut(Event) -> bool>(
        client: &'a Client,
        events: F,
    ) -> (Link<'a, F>, UdpSocket) {
        let local = Ipv4Addr::LOCALHOST;
        let socket = UdpSocket::bind((local, 0)).unwrap();
        let peer = UdpSocket::bind((local, 0)).unwrap();
        peer.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let SocketAddr::V4(addr) = peer.local_addr().unwrap() else {
            unreachable!()
        };
        peer.connect(socket.local_addr().unwrap()).unwrap();
        (
            Link {
                client,
                local,
                socket,
                peer: addr,
                events,
                timeout: Duration::from_millis(150),
            },
            peer,
        )
    }
    fn client() -> Client {
        Client {
            listed: Identity {
                peer: Ipv4Addr::LOCALHOST,
                name: b"CH05AX1".to_vec(),
                model: 5,
                version: 0,
                beta: 0,
            },
            address: Ipv4Addr::LOCALHOST,
            id: "6caf0161-68d4-4ec2-8577-63de01813796".into(),
        }
    }
    fn recv(peer: &UdpSocket, cmd: u8) -> Vec<u8> {
        let mut buf = [0; 512];
        let n = peer.recv(&mut buf).unwrap();
        assert_eq!(buf[3], cmd);
        assert_eq!(u16::from_le_bytes([buf[0], buf[1]]) as usize + 2, n);
        assert_eq!(checksum(&buf[..n]), 0);
        buf[..n].to_vec()
    }
    fn respond(peer: &UdpSocket, cmd: u8, payload: &[u8]) {
        let mut b = vec![(payload.len() + 2) as u8, 0, 0, cmd];
        b.extend(payload);
        b[2] = checksum(&b);
        peer.send(&b).unwrap();
    }
    fn inspect(peer: &UdpSocket, flags: u8, area: u8, stored: u8) {
        {
            let mode = 1;
            let req = recv(peer, 0);
            assert_eq!(req.len(), 61);
            assert_eq!(req[4], mode);
            assert_eq!(&req[5..14], b"127.0.0.1");
            assert_eq!(&req[21..57], client().id.as_bytes());
            let mut payload = [0; 176];
            payload[0] = 1 - mode;
            payload[1..57].copy_from_slice(&req[5..]);
            payload[73..80].copy_from_slice(b"CH05AX1");
            payload[166] = 5;
            payload[172] = 1;
            respond(peer, 1, &payload);
        }
        assert_eq!(recv(peer, 0x1e), [3, 0, 0x19, 0x1e, 4]);
        respond(peer, 0x1f, &[flags]);
        assert_eq!(recv(peer, 0x18), [2, 0, 0x1a, 0x18]);
        respond(peer, 0x19, &[area, 0, 0, 0]);
        assert_eq!(recv(peer, 0x12), [2, 0, 0x10, 0x12]);
        let mut info = [0; 73];
        info[0] = stored;
        respond(peer, 0x13, &info);
    }
    fn data() -> Vec<u8> {
        let mut b = vec![0; 134];
        b[..7].copy_from_slice(b"HSING12");
        b[7] = 42;
        b[11] = 41;
        b[15] = 147;
        b[19] = 134;
        b[23] = 142;
        b[44..48].copy_from_slice(&[176, 4, 8, 7]);
        b[101] = 1;
        b.extend([1, 4, 5, 6, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        for _ in 0..41 {
            b.extend([2, 1, 0]);
        }
        b.extend([128, 0, 0, 16, 251, 0]);
        b
    }
    #[test]
    fn real_udp_test_then_transfer_recovers_and_checks_storage() {
        let c = client();
        let mut got = Vec::new();
        let (mut link, peer) = pair(&c, |e| {
            if let Event::Acknowledged(n) = e {
                got.push(n);
            }
            true
        });
        let handle = std::thread::spawn(move || {
            inspect(&peer, 0, 1, 0);
            inspect(&peer, 0, 1, 0);
            let header = recv(&peer, 14);
            assert_eq!(word(&header, 4), data().len());
            assert_eq!(&header[8..44], client().id.as_bytes());
            respond(&peer, 15, &[0; 4]);
            let first = recv(&peer, 16);
            assert_eq!(first[272], 1);
            // Invalid XOR and an unrelated index do not acknowledge chunk 0.
            peer.send(&[6, 0, 0, 17, 0, 0, 0, 0]).unwrap();
            respond(&peer, 17, &1u32.to_le_bytes());
            let again = recv(&peer, 16);
            assert_eq!(&first[3..272], &again[3..272]);
            assert_eq!(again[272], 2);
            respond(&peer, 17, &[0; 4]);
            let second = recv(&peer, 16);
            let bytes = [&first[16..272], &second[16..16 + word(&second, 4) - 256]].concat();
            assert_eq!(bytes, data());
            respond(&peer, 17, &1u32.to_le_bytes());
            recv(&peer, 0x12);
            let mut info = [0; 73];
            info[..4].copy_from_slice(&(bytes.len() as u32).to_le_bytes());
            info[68..72].copy_from_slice(
                &bytes
                    .iter()
                    .map(|b| u32::from(*b))
                    .sum::<u32>()
                    .to_le_bytes(),
            );
            respond(&peer, 0x13, &info);
        });
        let tested = link.inspect().unwrap();
        assert!(tested.ready((120, 180)));
        let stored = link.send(&tested, (120, 180), &data()).unwrap();
        assert_eq!(stored.stored, data().len());
        assert_eq!(got, [256, data().len()]);
        handle.join().unwrap();
    }
    #[test]
    fn changed_state_blocks_header() {
        for (busy, area, stored) in [(4, 1, 0), (0, 1, 1), (0, 2, 0), (0, 0, 0)] {
            let c = client();
            let (mut link, peer) = pair(&c, |_| true);
            let handle = std::thread::spawn(move || {
                inspect(&peer, 0, 1, 0);
                inspect(&peer, busy, area, stored);
                peer
            });
            let tested = link.inspect().unwrap();
            let error = link.send(&tested, (120, 180), &data()).unwrap_err();
            assert!(error.to_string().contains("no file sent"), "{error}");
            let peer = handle.join().unwrap();
            peer.set_nonblocking(true).unwrap();
            assert_eq!(
                peer.recv(&mut [0; 512]).unwrap_err().kind(),
                ErrorKind::WouldBlock
            );
        }
    }
    #[test]
    fn discovery_only_accepts_matching_replies() {
        let req = connection_for(false, "192.168.2.4", client().id.as_bytes());
        let addr = Ipv4Addr::new(192, 168, 2, 66);
        let mut reply = frame::<180>(1);
        reply[4] = 1;
        reply[5..61].copy_from_slice(&req[5..61]);
        reply[77] = b'M';
        reply[2] = checksum(&reply);
        assert_eq!(identity(addr, &req, &reply).unwrap().peer, addr);
        for i in [0, 2, 3, 4, 5, 21, 77] {
            let mut bad = reply;
            bad[i] ^= if i == 77 { b'M' } else { 1 };
            if i != 2 {
                bad[2] ^= checksum(&bad);
            }
            assert!(identity(addr, &req, &bad).is_err());
        }
        for len in 0..178 {
            assert!(identity(addr, &req, &reply[..len]).is_err());
        }
    }

    #[test]
    fn scan_deduplicates_and_never_selects() {
        let c = client();
        let (link, peer) = pair(&c, |_| true);
        let handle = std::thread::spawn(move || {
            for _ in 0..2 {
                let req = recv(&peer, 0);
                assert_eq!(req[4], 0);
                let mut payload = [0; 176];
                payload[0] = 1;
                payload[1..57].copy_from_slice(&req[5..]);
                payload[166] = 5;
                respond(&peer, 1, &payload); // no identity
                payload[73] = b'A';
                respond(&peer, 1, &payload);
                respond(&peer, 1, &payload);
            }
        });
        let found = scan(
            &link.socket,
            link.local,
            link.peer,
            [1; 16],
            Duration::from_millis(150),
            |_| true,
        )
        .unwrap();
        handle.join().unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].address(), Ipv4Addr::LOCALHOST);
        assert_eq!(found[0].model(), 5);
    }
    #[test]
    fn cancel_before_network_io() {
        assert_eq!(client_id([0; 16]), "00000000-0000-4000-8000-000000000000");
        let c = client();
        let (mut link, peer) = pair(&c, |_| false);
        assert!(link.inspect().is_err());
        peer.set_nonblocking(true).unwrap();
        assert_eq!(
            peer.recv(&mut [0; 512]).unwrap_err().kind(),
            ErrorKind::WouldBlock
        );
    }
}
