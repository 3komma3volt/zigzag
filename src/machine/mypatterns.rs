//! MyPatterns 1.0.50 file packets. The offline CLI and rehearsal use the
//! lab identity. Only the explicit hardware test in `live` opens a socket.
pub mod live;
use anyhow::{Result, ensure};

const CLIENT: &[u8] = b"00000000-0000-4000-8000-000000000000";
const CHUNK: usize = 256;
pub const MAX_BYTES: usize = 1 << 20; // Lab limit, not a claimed machine limit.

fn checksum(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0, |sum, b| sum ^ b)
}

fn frame<const N: usize>(command: u8) -> [u8; N] {
    let mut bytes = [0; N];
    bytes[..2].copy_from_slice(&((N - 2) as u16).to_le_bytes());
    bytes[3] = command;
    bytes
}

fn connection(select: bool) -> [u8; 61] {
    connection_for(select, "192.0.2.10", CLIENT)
}

fn connection_for(select: bool, ip: &str, client: &[u8]) -> [u8; 61] {
    let mut b = frame(0);
    b[4] = u8::from(select);
    b[5..5 + ip.len()].copy_from_slice(ip.as_bytes());
    b[21..21 + client.len()].copy_from_slice(client);
    b[2] = checksum(&b);
    b
}

fn header(name: &str, design: &[u8]) -> Result<[u8; 76]> {
    header_for(name, design, CLIENT)
}

fn header_for(name: &str, design: &[u8], client: &[u8]) -> Result<[u8; 76]> {
    let mut b = frame(0x0e);
    let label = [client, b"_", name.as_bytes()].concat();
    ensure!(
        name.is_ascii() && label.len() < 64,
        "use an ASCII filename of at most 26 bytes"
    );
    b[4..8].copy_from_slice(&(design.len() as u32).to_le_bytes());
    b[8..8 + label.len()].copy_from_slice(&label);
    let sum: u32 = design.iter().map(|&x| u32::from(x)).sum();
    b[72..].copy_from_slice(&sum.to_le_bytes());
    b[2] = checksum(&b);
    Ok(b)
}

fn chunk(design: &[u8], index: usize, attempt: u8) -> [u8; 273] {
    let mut b = frame(0x10);
    let start = index * CHUNK;
    let end = (start + CHUNK).min(design.len());
    b[4..8].copy_from_slice(&(end as u32).to_le_bytes());
    b[8..12].copy_from_slice(&(design.len().div_ceil(CHUNK) as u32).to_le_bytes());
    b[12..16].copy_from_slice(&(index as u32).to_le_bytes());
    b[16..16 + end - start].copy_from_slice(&design[start..end]);
    // The queue holds zero here. The app's timer writes the attempt and
    // recomputes the XOR immediately before the Qt datagram call.
    b[272] = attempt;
    b[2] = checksum(&b);
    b
}

// Match the lab's reply shapes. Physical machine responses are unconfirmed.
pub fn accepts(request: &[u8], reply: &[u8]) -> bool {
    if !matches!(
        (request.get(3), request.len()),
        (Some(0), 61) | (Some(0x0e), 76) | (Some(0x10), 273)
    ) || reply.len() < 4
        || u16::from_le_bytes([reply[0], reply[1]]) as usize + 2 != reply.len()
        || checksum(reply) != 0
        || reply[3] != request[3] + 1
    {
        return false;
    }
    match request[3] {
        0 => {
            reply.len() == 180
                && request[4] <= 1
                && reply[4] == 1 - request[4]
                && reply[5..61] == request[5..61]
                && reply[77] != 0
        }
        0x0e => reply.len() == 8,
        0x10 => reply.len() == 8 && reply[4..8] == request[12..16],
        _ => false,
    }
}

/// Replay a trace, retrying a file packet if the peer reports a timeout.
pub fn transfer(
    name: &str,
    design: &[u8],
    mut send: impl FnMut(&[u8]) -> Result<bool>,
) -> Result<()> {
    ensure!(
        (1..=MAX_BYTES).contains(&design.len()),
        "lab expects 1 byte to 1 MiB"
    );
    let start = header(name, design)?;
    for request in [connection(false), connection(true)] {
        ensure!(send(&request)?, "no simulated connection reply");
    }
    // The real timer waits 2 seconds between file attempts. The simulator
    // signals a timeout explicitly, so tests don't have to sleep.
    for attempt in 1..=3 {
        if send(&start)? {
            break;
        }
        ensure!(attempt < 3, "file header timed out");
    }
    for index in 0..design.len().div_ceil(CHUNK) {
        for attempt in 1..=3 {
            if send(&chunk(design, index, attempt))? {
                break;
            }
            ensure!(attempt < 3, "chunk {index} timed out");
        }
    }
    Ok(())
}

/// The two synthetic discovery/selection replies used by the offline lab.
pub fn connect() -> Result<()> {
    for select in [false, true] {
        let request = connection(select);
        let mut reply = frame::<180>(1);
        reply[4] = u8::from(!select);
        reply[5..61].copy_from_slice(&request[5..61]);
        reply[77..80].copy_from_slice(b"SIM");
        reply[2] = checksum(&reply);
        ensure!(accepts(&request, &reply), "invalid simulated connection");
    }
    Ok(())
}

fn word(bytes: &[u8], offset: usize) -> usize {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap()) as usize
}

/// An in-memory upload. Advance one acknowledged packet at a time, so the
/// monitor can report actual bytes received and cancel between packets.
#[derive(Debug)]
pub struct Upload {
    source: Vec<u8>,
    received: Vec<u8>,
    sum: u32,
}

impl Upload {
    pub fn new(source: Vec<u8>) -> Result<Self> {
        ensure!(
            (1..=MAX_BYTES).contains(&source.len()),
            "expected 1 byte to 1 MiB"
        );
        let request = header("Design.zhs", &source)?;
        ensure!(
            checksum(&request) == 0 && word(&request, 4) == source.len(),
            "invalid file header"
        );
        let mut ack = frame::<8>(0x0f);
        ack[2] = checksum(&ack);
        ensure!(accepts(&request, &ack), "header not acknowledged");
        Ok(Self {
            received: Vec::with_capacity(source.len()),
            source,
            sum: word(&request, 72) as u32,
        })
    }

    pub fn progress(&self) -> (usize, usize) {
        (self.received.len(), self.source.len())
    }

    fn receive(&mut self, request: &[u8; 273]) -> Result<()> {
        let start = self.received.len();
        let end = word(request, 4);
        let total = self.source.len().div_ceil(CHUNK);
        let index = word(request, 12);
        ensure!(
            checksum(request) == 0
                && request[3] == 0x10
                && word(request, 8) == total
                && index == start / CHUNK
                && start < self.source.len()
                && end == (start + CHUNK).min(self.source.len()),
            "invalid or out-of-order packet"
        );
        let mut ack = frame::<8>(0x11);
        ack[4..].copy_from_slice(&(index as u32).to_le_bytes());
        ack[2] = checksum(&ack);
        ensure!(accepts(request, &ack), "packet not acknowledged");
        self.received
            .extend_from_slice(&request[16..16 + end - start]);
        Ok(())
    }

    /// Return the reassembled payload only once the whole file checks out.
    pub fn advance(&mut self) -> Result<Option<&[u8]>> {
        if self.received.len() < self.source.len() {
            let packet = chunk(&self.source, self.received.len() / CHUNK, 1);
            self.receive(&packet)?;
        }
        if self.received.len() < self.source.len() {
            return Ok(None);
        }
        let sum: u32 = self.received.iter().map(|&b| u32::from(b)).sum();
        ensure!(
            sum == self.sum && self.source == self.received,
            "file checksum mismatch"
        );
        Ok(Some(&self.received))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simulated_upload_checks_order_and_integrity() {
        connect().unwrap();
        let data = vec![0x6a; 513];
        let mut upload = Upload::new(data.clone()).unwrap();
        assert!(upload.receive(&chunk(&data, 1, 1)).is_err());
        let mut bad = chunk(&data, 0, 1);
        bad[21] ^= 8;
        assert!(upload.receive(&bad).is_err());
        assert_eq!(upload.progress(), (0, 513));
        assert_eq!(upload.advance().unwrap(), None);
        assert_eq!(upload.progress(), (256, 513));
        assert_eq!(upload.advance().unwrap(), None);
        assert_eq!(upload.advance().unwrap(), Some(data.as_slice()));
        assert!(Upload::new(vec![0; MAX_BYTES + 1]).is_err());
        assert!(!accepts(&[], &[0; 8]));
    }

    #[test]
    fn boundaries_and_retries() {
        for size in [1, 255, 256, 257, 512, 513] {
            let data = vec![0xab; size];
            let mut received = Vec::new();
            let mut attempts = Vec::new();
            transfer("A.zhs", &data, |b| {
                assert_eq!(checksum(b), 0);
                if b[3] == 0x10 {
                    attempts.push(b[272]);
                    if b[272] < 3 {
                        return Ok(false);
                    }
                    let end = u32::from_le_bytes(b[4..8].try_into().unwrap()) as usize;
                    let next = 16 + end - received.len();
                    assert!(b[next..272].iter().all(|x| *x == 0));
                    received.extend_from_slice(&b[16..next]);
                }
                Ok(true)
            })
            .unwrap();
            assert_eq!(attempts, [1, 2, 3].repeat(size.div_ceil(256)));
            assert_eq!(received, data);
        }
    }

    #[test]
    fn no_fourth_send_or_advance_after_timeout() {
        let mut count = 0;
        let failed = transfer("A.zhs", &[0; 257], |b| {
            if b[3] != 16 {
                return Ok(true);
            }
            count += 1;
            assert_eq!(b[12..16], [0; 4]);
            Ok(false)
        });
        assert!(failed.is_err());
        assert_eq!(count, 3);
    }

    #[test]
    fn validates_reply_and_index() {
        let req = chunk(&[0; 257], 1, 1);
        let mut ack = [6, 0, 0x16, 0x11, 1, 0, 0, 0];
        assert!(accepts(&req, &ack));
        assert!(!accepts(&req, &ack[..7]));
        ack[4] = 0;
        assert!(!accepts(&req, &ack));
        ack[2] ^= 1;
        assert!(!accepts(&req, &ack));
        assert!(header(&"X".repeat(27), &[1]).is_err());
    }
}
