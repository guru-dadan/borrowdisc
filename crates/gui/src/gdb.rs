//! A server for the GDB remote protocol, so that GDB and editors that drive it
//! can debug the running console. It listens on this computer only.
//!
//! Protocol: <https://sourceware.org/gdb/current/onlinedocs/gdb.html/Remote-Protocol.html>

use std::fmt::Write as _;
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::time::Duration;

use borrowdisc_core::debug::{Access, Breakpoint, Debugger, Stop};
use borrowdisc_core::system::System;

pub const PORT: u16 = 3333;
/// The longest memory block answered in one packet.
const BLOCK: u32 = 0x1000;
/// More than any packet: a client that sends more is not speaking GDB.
const INPUT_LIMIT: usize = 64 * 1024;
/// GDB's numbers for the MIPS registers after the 32 general ones.
const SR: usize = 32;
const LO: usize = 33;
const HI: usize = 34;
const BAD_VADDR: usize = 35;
const CAUSE: usize = 36;
const PC: usize = 37;

struct Client {
    stream: TcpStream,
    input: Vec<u8>,
    /// GDB let the console run and waits to hear that it stopped.
    running: bool,
    /// The breakpoints GDB set, to take away when it leaves.
    breakpoints: Vec<Breakpoint>,
}

pub struct Server {
    listener: TcpListener,
    client: Option<Client>,
}

/// What GDB sent.
#[derive(Debug, PartialEq)]
enum Message {
    Packet(String),
    Interrupt,
}

/// The next message at the start of `input`, which it takes out. An error
/// means that this is not GDB.
fn take(input: &mut Vec<u8>) -> Result<Option<Message>, ()> {
    let skipped = input
        .iter()
        .take_while(|&&byte| byte == b'+' || byte == b'-')
        .count();
    input.drain(..skipped);
    match input.first() {
        None => Ok(None),
        Some(0x03) => {
            input.remove(0);
            Ok(Some(Message::Interrupt))
        }
        Some(b'$') => {
            // Two digits of checksum follow the end mark. TCP already checks
            // what arrives.
            let Some(end) = input.iter().position(|&byte| byte == b'#') else {
                return Ok(None);
            };
            if input.len() < end + 3 {
                return Ok(None);
            }
            let packet = String::from_utf8_lossy(&input[1..end]).into_owned();
            input.drain(..end + 3);
            Ok(Some(Message::Packet(packet)))
        }
        Some(_) => Err(()),
    }
}

fn frame(payload: &str) -> Vec<u8> {
    let sum = payload.bytes().fold(0u8, u8::wrapping_add);
    format!("${payload}#{sum:02x}").into_bytes()
}

fn number(text: &str) -> Option<u32> {
    u32::from_str_radix(text, 16).ok()
}

/// A register as GDB writes it: in the console's byte order.
fn word_hex(value: u32) -> String {
    format!("{:08x}", value.swap_bytes())
}

fn hex_bytes(text: &str) -> Option<Vec<u8>> {
    let pairs = text.as_bytes().chunks(2);
    pairs
        .map(|pair| {
            let pair = std::str::from_utf8(pair).ok()?;
            (pair.len() == 2).then(|| u8::from_str_radix(pair, 16).ok())?
        })
        .collect()
}

fn register(system: &System, index: usize) -> Option<u32> {
    let cpu = &system.cpu;
    Some(match index {
        0..=31 => cpu.reg(index),
        SR => cpu.cop0.sr,
        LO => cpu.lo,
        HI => cpu.hi,
        BAD_VADDR => cpu.cop0.bad_vaddr,
        CAUSE => cpu.cop0.cause(system.bus.irq_pending()),
        PC => cpu.pc(),
        _ => return None,
    })
}

/// The system registers are only for looking at.
fn set_register(system: &mut System, index: usize, value: u32) {
    match index {
        0..=31 => system.cpu.set_reg(index, value),
        LO => system.cpu.lo = value,
        HI => system.cpu.hi = value,
        // GDB writes all registers back, mostly unchanged: a jump would drop
        // a pending branch.
        PC if value != system.cpu.pc() => system.cpu.jump_to(value),
        _ => {}
    }
}

fn stop_reply(stop: Option<Stop>) -> String {
    match stop {
        Some(Stop::Breakpoint(Breakpoint {
            address,
            access: Access::Write,
        })) => format!("T05watch:{address:x};"),
        Some(Stop::Breakpoint(Breakpoint {
            address,
            access: Access::Read,
        })) => format!("T05rwatch:{address:x};"),
        _ => "S05".to_owned(),
    }
}

/// `Z` and `z` packets: what kinds of breakpoint each number stands for.
fn accesses(kind: &str) -> &'static [Access] {
    match kind {
        "0" | "1" => &[Access::Execute],
        "2" => &[Access::Write],
        "3" => &[Access::Read],
        "4" => &[Access::Read, Access::Write],
        _ => &[],
    }
}

impl Client {
    /// Carries out a packet. `None` when the answer comes once the console
    /// stops.
    fn answer(
        &mut self,
        packet: &str,
        system: &mut System,
        debugger: &mut Debugger,
    ) -> Option<String> {
        let mut chars = packet.chars();
        let command = chars.next().unwrap_or(' ');
        let rest = chars.as_str();
        let ok = || "OK".to_owned();
        let failed = || "E01".to_owned();
        Some(match command {
            '?' => stop_reply(debugger.stopped()),
            'g' => (0..=PC)
                .filter_map(|n| register(system, n))
                .map(word_hex)
                .collect(),
            'G' => match hex_bytes(rest) {
                Some(bytes) => {
                    for (n, word) in bytes.as_chunks::<4>().0.iter().enumerate() {
                        set_register(system, n, u32::from_le_bytes(*word));
                    }
                    ok()
                }
                None => failed(),
            },
            'p' => match number(rest) {
                Some(n) => {
                    register(system, n as usize).map_or_else(|| "xxxxxxxx".to_owned(), word_hex)
                }
                None => failed(),
            },
            'P' => match rest.split_once('=') {
                Some((n, value)) => match (number(n), number(value)) {
                    (Some(n), Some(value)) => {
                        set_register(system, n as usize, value.swap_bytes());
                        ok()
                    }
                    _ => failed(),
                },
                None => failed(),
            },
            'm' => read_memory(rest, system).unwrap_or_else(failed),
            'M' => write_memory(rest, system).map_or_else(failed, |()| ok()),
            'c' | 's' => {
                if let Some(address) = number(rest) {
                    system.cpu.jump_to(address);
                }
                if command == 's' {
                    debugger.step(system);
                    return Some(stop_reply(debugger.stopped()));
                }
                debugger.resume();
                self.running = true;
                return None;
            }
            'Z' | 'z' => {
                let mut fields = rest.split(',');
                let kind = accesses(fields.next().unwrap_or(""));
                let address = fields.next().and_then(number);
                match address {
                    _ if kind.is_empty() => String::new(),
                    None => failed(),
                    Some(address) => {
                        for &access in kind {
                            let breakpoint = Breakpoint { address, access };
                            if command == 'Z' {
                                debugger.add(breakpoint);
                                self.breakpoints.push(breakpoint);
                            } else {
                                debugger.remove(breakpoint);
                            }
                        }
                        ok()
                    }
                }
            }
            'H' => ok(),
            'q' if rest.starts_with("Supported") => format!("PacketSize={:x}", 4 * BLOCK),
            'q' if rest == "Attached" => "1".to_owned(),
            // An empty answer says that the packet is not supported.
            _ => String::new(),
        })
    }
}

fn read_memory(rest: &str, system: &System) -> Option<String> {
    let (address, length) = rest.split_once(',')?;
    let (address, length) = (number(address)?, number(length)?.min(BLOCK));
    let mut text = String::new();
    for n in 0..length {
        let Some(byte) = system.peek(address.wrapping_add(n)) else {
            break;
        };
        // Writing to a string cannot fail.
        let _ = write!(text, "{byte:02x}");
    }
    (!text.is_empty() || length == 0).then_some(text)
}

fn write_memory(rest: &str, system: &mut System) -> Option<()> {
    let (place, data) = rest.split_once(':')?;
    let address = number(place.split_once(',')?.0)?;
    for (n, byte) in hex_bytes(data)?.into_iter().enumerate() {
        if !system.poke_memory(address.wrapping_add(n as u32), byte) {
            return None;
        }
    }
    Some(())
}

fn send(stream: &mut TcpStream, bytes: &[u8]) -> io::Result<()> {
    stream.set_nonblocking(false)?;
    stream.set_write_timeout(Some(Duration::from_secs(1)))?;
    stream.write_all(bytes)?;
    stream.set_nonblocking(true)
}

impl Server {
    pub fn start(port: u16) -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))?;
        listener.set_nonblocking(true)?;
        Ok(Self {
            listener,
            client: None,
        })
    }

    pub fn connected(&self) -> bool {
        self.client.is_some()
    }

    /// Takes in what GDB sent and answers it. Returns what to log when GDB
    /// comes or goes.
    pub fn poll(
        &mut self,
        system: Option<&mut System>,
        debugger: &mut Debugger,
    ) -> Option<&'static str> {
        let Some(client) = &mut self.client else {
            let (stream, _) = self.listener.accept().ok()?;
            stream.set_nonblocking(true).ok()?;
            // GDB expects to find the program stopped.
            debugger.pause();
            self.client = Some(Client {
                stream,
                input: Vec::new(),
                running: false,
                breakpoints: Vec::new(),
            });
            return Some("GDB connected");
        };
        // Without a console there is nothing to answer about yet.
        let system = system?;
        if client.serve(system, debugger).is_ok() {
            return None;
        }
        for &breakpoint in &client.breakpoints {
            debugger.remove(breakpoint);
        }
        debugger.resume();
        self.client = None;
        Some("GDB disconnected")
    }
}

impl Client {
    /// An error means that the connection is over.
    fn serve(&mut self, system: &mut System, debugger: &mut Debugger) -> io::Result<()> {
        let over = || io::Error::from(io::ErrorKind::ConnectionAborted);
        let mut buffer = [0; 4096];
        loop {
            match self.stream.read(&mut buffer) {
                Ok(0) => return Err(over()),
                Ok(count) => self.input.extend_from_slice(&buffer[..count]),
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                Err(error) => return Err(error),
            }
            if self.input.len() > INPUT_LIMIT {
                return Err(over());
            }
        }
        while let Some(message) = take(&mut self.input).map_err(|()| over())? {
            match message {
                Message::Interrupt => debugger.pause(),
                Message::Packet(packet) => {
                    send(&mut self.stream, b"+")?;
                    // Detach, and kill, which here only ends the session.
                    if packet.starts_with('D') || packet == "k" {
                        if packet != "k" {
                            send(&mut self.stream, &frame("OK"))?;
                        }
                        return Err(over());
                    }
                    if let Some(reply) = self.answer(&packet, system, debugger) {
                        send(&mut self.stream, &frame(&reply))?;
                    }
                }
            }
        }
        if self.running && debugger.stopped().is_some() {
            self.running = false;
            send(&mut self.stream, &frame(&stop_reply(debugger.stopped())))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sends a packet and returns the server's answer to it.
    fn ask(
        client: &mut TcpStream,
        server: &mut Server,
        system: &mut System,
        debugger: &mut Debugger,
        packet: &str,
    ) -> String {
        client.write_all(&frame(packet)).unwrap();
        let mut got = Vec::new();
        for _ in 0..200 {
            server.poll(Some(system), debugger);
            debugger.run_frame(system);
            let mut buffer = [0; 1024];
            if let Ok(count) = client.read(&mut buffer) {
                got.extend_from_slice(&buffer[..count]);
                if let Ok(Some(Message::Packet(reply))) = take(&mut got.clone()) {
                    return reply;
                }
            }
        }
        panic!("no answer to {packet}");
    }

    #[test]
    fn a_client_reads_writes_and_stops_the_console() {
        let mut server = Server::start(0).unwrap();
        let address = server.listener.local_addr().unwrap();
        let mut system = System::without_bios();
        let mut debugger = Debugger::default();
        // addiu t0, t0, 1; j back; nop
        for (n, opcode) in [0x2508_0001u32, 0x0800_4000, 0].into_iter().enumerate() {
            for (byte, value) in opcode.to_le_bytes().into_iter().enumerate() {
                assert!(system.poke_memory(0x8001_0000 + 4 * n as u32 + byte as u32, value));
            }
        }
        system.cpu.jump_to(0x8001_0000);
        let mut client = TcpStream::connect(address).unwrap();
        client
            .set_read_timeout(Some(Duration::from_millis(10)))
            .unwrap();
        for _ in 0..100 {
            if server.poll(Some(&mut system), &mut debugger).is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(server.connected());
        macro_rules! ask {
            ($packet:expr) => {
                ask(
                    &mut client,
                    &mut server,
                    &mut system,
                    &mut debugger,
                    $packet,
                )
            };
        }
        assert_eq!(ask!("?"), "S05");
        assert_eq!(ask!("g").len(), 38 * 8);
        assert_eq!(ask!("p25"), "00000180");
        assert_eq!(ask!("m80010000,4"), "01000825");
        assert_eq!(ask!("M80020000,2:beef"), "OK");
        assert_eq!(ask!("m80020000,2"), "beef");
        assert_eq!(ask!("P8=05000000"), "OK");
        assert_eq!(ask!("s"), "S05");
        assert_eq!(ask!("p8"), "06000000");
        assert_eq!(ask!("Z0,80010000,4"), "OK");
        assert_eq!(ask!("c"), "S05");
        assert_eq!(ask!("p25"), "00000180");
        assert_eq!(ask!("vMustReplyEmpty"), "");
        assert_eq!(ask!("D"), "OK");
        server.poll(Some(&mut system), &mut debugger);
        assert!(!server.connected());
        assert!(debugger.breakpoints().is_empty() && debugger.stopped().is_none());
    }

    #[test]
    fn a_web_request_is_not_taken_for_gdb() {
        assert_eq!(take(&mut b"POST / HTTP/1.1".to_vec()), Err(()));
        let mut input = b"+\x03$g#67$".to_vec();
        assert_eq!(take(&mut input), Ok(Some(Message::Interrupt)));
        assert_eq!(take(&mut input), Ok(Some(Message::Packet("g".into()))));
        assert_eq!(take(&mut input), Ok(None));
    }
}
