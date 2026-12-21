//! Framing for a pre-bound pair of streams and connected datagram sockets.
//! An admission layer must bind both to the same seat before processing input.
//! Stream operations are blocking: keep them outside the authority hot path.
use super::*;
use std::io::{Read, Write};
use std::net::{TcpStream, UdpSocket};

pub struct Link {
    stream: TcpStream,
    udp: UdpSocket,
    race: RaceId,
    participant: ParticipantId,
    pub bytes: u64,
    pub packets: u64,
}
impl Link {
    pub fn new(
        stream: TcpStream,
        udp: UdpSocket,
        race: RaceId,
        participant: ParticipantId,
    ) -> std::io::Result<Self> {
        udp.peer_addr()?;
        udp.set_nonblocking(true)?;
        stream.set_nodelay(true)?;
        Ok(Self {
            stream,
            udp,
            race,
            participant,
            bytes: 0,
            packets: 0,
        })
    }
    pub fn accept(&self, seat: &mut Seat, packet: &[u8]) -> bool {
        self.race == seat.race && self.participant == seat.id && seat.receive(packet)
    }
    pub fn send(&mut self, msg: &Reliable) -> Result<(), String> {
        let body = encode(self.race, msg)?;
        if body.len() > MAX_STREAM {
            return Err("Oversize stream frame".into());
        }
        let mut buf = (body.len() as u32).to_be_bytes().to_vec();
        buf.extend(body);
        self.stream.write_all(&buf).map_err(|e| e.to_string())?;
        self.bytes += buf.len() as u64;
        self.packets += 1;
        Ok(())
    }
    pub fn read(&mut self) -> Result<Reliable, String> {
        let mut len = [0; 4];
        self.stream
            .read_exact(&mut len)
            .map_err(|e| e.to_string())?;
        let n = u32::from_be_bytes(len) as usize;
        if n > MAX_STREAM {
            return Err("Oversize stream frame".into());
        }
        let mut buf = vec![0; n];
        self.stream
            .read_exact(&mut buf)
            .map_err(|e| e.to_string())?;
        decode(self.race, &buf)
    }
    pub fn datagram(&mut self, buf: &[u8]) -> Result<(), String> {
        if buf.len() > MTU {
            return Err(format!("Datagram {} exceeds budget", buf.len()));
        }
        let sent = self.udp.send(buf).map_err(|e| e.to_string())?;
        self.bytes += sent as u64;
        self.packets += 1;
        Ok(())
    }
    pub fn poll(&self) -> std::io::Result<Option<Vec<u8>>> {
        let mut buf = [0; MTU + 1];
        match self.udp.recv(&mut buf) {
            Ok(n) => Ok(Some(buf[..n].to_vec())),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => Ok(None),
            Err(e) => Err(e),
        }
    }
}
