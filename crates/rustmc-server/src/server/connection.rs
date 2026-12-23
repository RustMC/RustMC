//! One client connection: a reader thread that runs the login sequence and
//! then forwards play packets to the game loop, and a writer thread that
//! frames, compresses and encrypts everything sent to the client.
//!
//! Why: blocking sockets on two threads per player keep each connection
//! simple and isolated; the game loop never touches a socket.
//! Done: all that waits is written at once; the login hand-off, ordered framing switches, a read-rate limit,
//! a login deadline, bounded outbound queues (a full queue disconnects the
//! client instead of growing), clean close from either side.

use std::io::{self, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::thread;
use std::time::{Duration, Instant};

use super::config::ServerConfig;
use crate::net::chat_keys::ServiceKeys;
use crate::net::crypto::SHARED_SECRET_BYTES;
use crate::net::framing::{FrameDecoder, FrameEncoder, Packet, Reused};
use crate::net::login::{Action, JoinRequest, Login, LoginContext};

/// Identifies one connection for the lifetime of the server.
pub type ConnectionId = u64;

/// Bytes read from the socket per call.
const READ_CHUNK: usize = 8 * 1024;
/// How long a blocking read waits before the reader re-checks its deadline.
const READ_POLL: Duration = Duration::from_millis(250);
/// Longest a write may block before the client counts as stalled.
const WRITE_TIMEOUT: Duration = Duration::from_secs(10);
/// Window over which the read-rate limit is applied.
const RATE_WINDOW: Duration = Duration::from_secs(1);

/// Bytes the writer collects before it hands them to the socket.
const WRITE_CHUNK: usize = 64 * 1024;

/// Something for the writer thread to do, in order.
#[derive(Debug)]
pub enum Outgoing {
    Packet(Packet),
    /// A packet shared by several players (a broadcast).
    Shared(Arc<Packet>),
    /// A large packet shared by several players, compressed only once.
    Reused(Arc<Reused>),
    /// Packets about several entities, shared by all who see them.
    About {
        packets: Arc<Vec<(i32, Packet)>>,
        /// The entity whose packets are left out: the receiver itself.
        except: i32,
    },
    EnableCompression(usize),
    EnableEncryption([u8; SHARED_SECRET_BYTES]),
    /// Flush and close the socket.
    Close,
}

/// The game loop's way to reach one connection.
#[derive(Debug, Clone)]
pub struct ConnectionHandle {
    pub id: ConnectionId,
    pub peer: SocketAddr,
    outbound: SyncSender<Outgoing>,
    /// Set once a packet did not fit into the queue.
    behind: Arc<AtomicBool>,
    /// Set when the queue had no room for the request to close.
    abandoned: Arc<AtomicBool>,
}

impl ConnectionHandle {
    fn new(id: ConnectionId, peer: SocketAddr, outbound: SyncSender<Outgoing>) -> Self {
        Self {
            id,
            peer,
            outbound,
            behind: Arc::new(AtomicBool::new(false)),
            abandoned: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Queues a packet without waiting. `false` means the client is not
    /// keeping up or is gone. Callers may ignore it: the game loop drops
    /// every player whose connection `is_behind` on its next tick.
    pub fn send(&self, outgoing: Outgoing) -> bool {
        match self.outbound.try_send(outgoing) {
            Ok(()) => true,
            Err(TrySendError::Full(_)) => {
                self.behind.store(true, Ordering::Relaxed);
                false
            }
            // The reader reports a connection that is gone.
            Err(TrySendError::Disconnected(_)) => false,
        }
    }

    /// Whether a packet was lost, after which the client's view of the world
    /// can no longer be trusted.
    pub fn is_behind(&self) -> bool {
        self.behind.load(Ordering::Relaxed)
    }

    /// Asks the writer to close the connection after what is queued. When
    /// the queue is full, the reader shuts the socket down instead.
    pub fn close(&self) {
        if let Err(TrySendError::Full(_)) = self.outbound.try_send(Outgoing::Close) {
            self.abandoned.store(true, Ordering::Relaxed);
        }
    }

    fn is_abandoned(&self) -> bool {
        self.abandoned.load(Ordering::Relaxed)
    }
}

/// Everything the game loop receives: connection events and finished work
/// from the chunk workers.
#[derive(Debug)]
pub enum Event {
    /// A worker finished generating and encoding a column.
    ChunkReady(Box<super::world::store::ReadyChunk>),
    Joined {
        handle: ConnectionHandle,
        join: Box<JoinRequest>,
    },
    Packet {
        id: ConnectionId,
        packet: Packet,
    },
    Left {
        id: ConnectionId,
        reason: String,
    },
    /// A line typed at the server console.
    Console(String),
    /// Mojang answered who a player name belongs to.
    ProfileLookedUp(Box<super::profiles::Answer>),
    /// The account service named the keys that signed chat rests on.
    ChatKeys(Box<ServiceKeys>),
}

/// Starts the reader and writer threads for an accepted socket. `guard` is
/// dropped when the reader ends, which lets the listener count open sockets.
pub fn spawn<G: Send + 'static>(
    stream: TcpStream,
    id: ConnectionId,
    config: Arc<ServerConfig>,
    context: Arc<LoginContext>,
    events: SyncSender<Event>,
    guard: G,
) -> io::Result<()> {
    let peer = stream.peer_addr()?;
    stream.set_nodelay(true)?;
    stream.set_read_timeout(Some(READ_POLL))?;
    stream.set_write_timeout(Some(WRITE_TIMEOUT))?;
    let write_stream = stream.try_clone()?;
    let (outbound, queue) = sync_channel(config.outbound_queue_packets);
    let handle = ConnectionHandle::new(id, peer, outbound);
    thread::Builder::new()
        .name(format!("conn-{id}-write"))
        .spawn(move || write_loop(write_stream, queue))?;
    thread::Builder::new()
        .name(format!("conn-{id}-read"))
        .spawn(move || {
            let reason = read_loop(stream, &handle, &config, context, &events)
                .err()
                .unwrap_or_else(|| "closed".to_owned());
            handle.close();
            let _ = events.send(Event::Left { id, reason });
            drop(guard);
        })?;
    Ok(())
}

/// Writes what is queued, all that waits at once: a system call and a network
/// packet for each of a crowd's small packets would cost more than the packets.
fn write_loop(mut stream: TcpStream, queue: Receiver<Outgoing>) {
    let mut encoder = FrameEncoder::new();
    let mut buffer = Vec::new();
    let mut open = true;
    while open && let Ok(first) = queue.recv() {
        buffer.clear();
        let mut next = Some(first);
        while let Some(outgoing) = next {
            // What was framed before the end is still written.
            open = frame_into(&mut encoder, outgoing, &mut buffer);
            next = (open && buffer.len() < WRITE_CHUNK)
                .then(|| queue.try_recv().ok())
                .flatten();
        }
        if stream.write_all(&buffer).is_err() {
            break;
        }
        buffer.shrink_to(WRITE_CHUNK);
    }
    let _ = stream.flush();
    let _ = stream.shutdown(Shutdown::Both);
}

/// Appends the bytes of `outgoing` to `buffer`. Returns whether the connection
/// goes on.
fn frame_into(encoder: &mut FrameEncoder, outgoing: Outgoing, buffer: &mut Vec<u8>) -> bool {
    let mut encode = |packet: &Packet| encoder.encode(packet.id, &packet.body, buffer).is_ok();
    match outgoing {
        Outgoing::Packet(packet) => encode(&packet),
        Outgoing::Shared(packet) => encode(&packet),
        Outgoing::Reused(packet) => encoder.encode_reused(&packet, buffer).is_ok(),
        Outgoing::About { packets, except } => packets
            .iter()
            .filter(|(entity, _)| *entity != except)
            .all(|(_, packet)| encode(packet)),
        Outgoing::EnableCompression(threshold) => {
            encoder.enable_compression(threshold);
            true
        }
        Outgoing::EnableEncryption(secret) => {
            encoder.enable_encryption(&secret);
            true
        }
        Outgoing::Close => false,
    }
}

/// Limits how many bytes a client may send per window.
struct RateLimit {
    budget: usize,
    window_start: Instant,
    used: usize,
}

impl RateLimit {
    fn new(budget: usize) -> Self {
        Self {
            budget,
            window_start: Instant::now(),
            used: 0,
        }
    }

    /// Bytes the next read may take; waits for the next window when the
    /// budget is spent, so a flooding client is slowed by TCP backpressure.
    fn allowance(&mut self) -> usize {
        let elapsed = self.window_start.elapsed();
        if elapsed >= RATE_WINDOW {
            self.window_start = Instant::now();
            self.used = 0;
        } else if self.used >= self.budget {
            thread::sleep(RATE_WINDOW - elapsed);
            self.window_start = Instant::now();
            self.used = 0;
        }
        (self.budget - self.used).min(READ_CHUNK)
    }
}

fn read_loop(
    mut stream: TcpStream,
    handle: &ConnectionHandle,
    config: &ServerConfig,
    context: Arc<LoginContext>,
    events: &SyncSender<Event>,
) -> Result<(), String> {
    let mut decoder = FrameDecoder::new(config.max_packet_bytes);
    let mut login = Some(Login::new(context, handle.peer.ip()));
    let deadline = Instant::now() + Duration::from_millis(config.login_timeout_ms);
    let mut rate = RateLimit::new(config.read_bytes_per_second);
    let mut buffer = [0u8; READ_CHUNK];
    loop {
        if handle.is_abandoned() {
            let _ = stream.shutdown(Shutdown::Both);
            return Err("client is not reading".to_owned());
        }
        if login.is_some() && Instant::now() > deadline {
            return Err("login timed out".to_owned());
        }
        let allowance = rate.allowance();
        let read = match stream.read(&mut buffer[..allowance]) {
            Ok(0) => return Ok(()),
            Ok(read) => read,
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock
                        | io::ErrorKind::TimedOut
                        | io::ErrorKind::Interrupted
                ) =>
            {
                continue;
            }
            Err(error) => return Err(error.to_string()),
        };
        rate.used += read;
        decoder.push(&buffer[..read]).map_err(|e| e.to_string())?;
        while let Some(packet) = decoder.next_packet().map_err(|e| e.to_string())? {
            let Some(state) = login.as_mut() else {
                events
                    .send(Event::Packet {
                        id: handle.id,
                        packet,
                    })
                    .map_err(|_| "server stopped".to_owned())?;
                continue;
            };
            for action in state.handle(packet).map_err(|e| e.to_string())? {
                match action {
                    Action::Send(packet) => queue(handle, Outgoing::Packet(packet))?,
                    Action::EnableCompression(threshold) => {
                        decoder.enable_compression(threshold);
                        queue(handle, Outgoing::EnableCompression(threshold))?;
                    }
                    Action::EnableEncryption(secret) => {
                        decoder.enable_encryption(&secret);
                        queue(handle, Outgoing::EnableEncryption(secret))?;
                    }
                    Action::Close => {
                        handle.close();
                        return Ok(());
                    }
                    Action::Join(join) => {
                        login = None;
                        events
                            .send(Event::Joined {
                                handle: handle.clone(),
                                join,
                            })
                            .map_err(|_| "server stopped".to_owned())?;
                    }
                }
            }
        }
    }
}

/// Queues a login packet; during login the queue only fills if the client
/// stops reading, which ends the connection.
fn queue(handle: &ConnectionHandle, outgoing: Outgoing) -> Result<(), String> {
    if handle.send(outgoing) {
        Ok(())
    } else {
        Err("client is not reading".to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_packet_lost_to_a_full_queue_marks_the_connection_for_good() {
        let (outbound, queue) = sync_channel(1);
        let handle = ConnectionHandle::new(1, SocketAddr::from(([127, 0, 0, 1], 1)), outbound);
        assert!(handle.send(Outgoing::EnableCompression(0)));
        assert!(!handle.is_behind());
        assert!(!handle.send(Outgoing::EnableCompression(0)));
        assert!(queue.try_recv().is_ok());
        assert!(handle.send(Outgoing::EnableCompression(0)), "room again");
        assert!(handle.clone().is_behind(), "but a packet is missing");
    }

    fn packet(id: u32) -> Packet {
        Packet { id, body: vec![7] }
    }

    /// What a client gets when `queued` waits before the writer starts.
    fn received(queued: Vec<Outgoing>) -> Vec<u32> {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("listen");
        let address = listener.local_addr().expect("address");
        let mut client = TcpStream::connect(address).expect("connect");
        let (stream, _) = listener.accept().expect("accept");
        let (outbound, queue) = sync_channel(queued.len());
        for outgoing in queued {
            outbound.try_send(outgoing).expect("room");
        }
        drop(outbound);
        write_loop(stream, queue);
        let mut bytes = Vec::new();
        client.read_to_end(&mut bytes).expect("read");
        // Without compression: the length, the id and one byte each.
        let packets = bytes.chunks(3);
        packets
            .map(|frame| {
                assert_eq!((frame[0], frame[2]), (2, 7));
                u32::from(frame[1])
            })
            .collect()
    }

    #[test]
    fn everything_queued_before_the_end_arrives_in_order() {
        let shared = Arc::new(packet(2));
        let queued = vec![
            Outgoing::Packet(packet(1)),
            Outgoing::Shared(Arc::clone(&shared)),
            Outgoing::Packet(packet(3)),
            Outgoing::Close,
            Outgoing::Packet(packet(4)),
        ];
        assert_eq!(received(queued), [1, 2, 3]);
        let many = || (0..50_000).map(|_| Outgoing::Shared(Arc::clone(&shared)));
        assert_eq!(received(many().collect()).len(), 50_000);
    }

    #[test]
    fn players_are_not_told_about_themselves() {
        let packets = Arc::new(vec![(10, packet(1)), (20, packet(2)), (10, packet(3))]);
        let about = |except| {
            let packets = Arc::clone(&packets);
            received(vec![Outgoing::About { packets, except }])
        };
        assert_eq!(about(10), [2]);
        assert_eq!(about(20), [1, 3]);
        assert_eq!(about(30), [1, 2, 3]);
    }

    #[test]
    fn closing_with_a_full_queue_leaves_the_socket_to_the_reader() {
        let (outbound, queue) = sync_channel(1);
        let handle = ConnectionHandle::new(1, SocketAddr::from(([127, 0, 0, 1], 1)), outbound);
        handle.close();
        assert!(matches!(queue.try_recv(), Ok(Outgoing::Close)));
        assert!(!handle.is_abandoned(), "the writer closes it");
        assert!(handle.send(Outgoing::EnableCompression(0)));
        handle.close();
        assert!(handle.clone().is_abandoned());
    }
}
