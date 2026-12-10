//! Test support shared by the fake servers of `ghast-client` and `ghast-ext` (each test file
//! mounts it with `#[path]`): the captured vanilla sessions of `ghast-protocol/tests/fixtures`
//! and the 26.4 login a vanilla server runs.

#![allow(dead_code)] // each test file uses its own part

use std::io::Read;

use bytes::Bytes;
use ghast_protocol::RawPacket;
use ghast_protocol::codec::Reader;

/// One captured packet: (state, direction, packet).
pub struct Record {
    /// 2 login, 3 configuration, 4 play.
    pub state: u8,
    /// 0 clientbound, 1 serverbound.
    pub dir: u8,
    pub raw: RawPacket,
}

/// The packets of a zlib-compressed capture (`state`, `dir`, id and length-prefixed body).
pub fn records(fixture: &[u8]) -> Vec<Record> {
    let mut data = Vec::new();
    flate2::read::ZlibDecoder::new(fixture)
        .read_to_end(&mut data)
        .unwrap();
    let data = Bytes::from(data);
    let mut r = Reader::new(&data);
    let mut out = Vec::new();
    while r.remaining() > 0 {
        let state = r.read_u8().unwrap();
        let dir = r.read_u8().unwrap();
        let id = r.read_varint().unwrap();
        let len = r.read_varint().unwrap() as usize;
        let body = r.read_bytes(len).unwrap();
        out.push(Record {
            state,
            dir,
            raw: RawPacket::new(id, body),
        });
    }
    out
}

/// The server side of a fake connection, as far as a login needs it.
#[allow(async_fn_in_trait)]
pub trait Wire {
    /// The client's next packet (panics when it closes or goes quiet).
    async fn recv_packet(&mut self) -> RawPacket;
    /// Sends one packet now.
    async fn send_packet(&mut self, p: &RawPacket);
    /// Compresses what the server sends from now on.
    fn compress_out(&mut self, threshold: i32);
    /// Reads the client's packets compressed from now on.
    fn compress_in(&mut self, threshold: i32);
}

/// The offline 26.4 login (protocol 778) as a vanilla server runs it
/// (`ServerLoginPacketListenerImpl`), after the handshake and the login start: the capture's
/// login packets, where `setup_compression` only announces the threshold and `login_finished`
/// carries the compression option (the server compresses from then on); the client's
/// `login_acknowledged` comes uncompressed, everything after it compressed, starting with the
/// brand and the empty `minecraft:mod_list` (`handleLoginFinished`), both read here.
#[cfg(feature = "v26_4")]
pub async fn login_778<C: Wire>(c: &mut C, recs: &[Record]) {
    use ghast_protocol::v26_4::{configuration, login};
    let mut threshold = None;
    for r in recs.iter().filter(|r| r.state == 2 && r.dir == 0) {
        c.send_packet(&r.raw).await;
        match r.raw.id {
            login::clientbound::id::SETUP_COMPRESSION => {
                threshold = Some(Reader::new(&r.raw.body).read_varint().unwrap());
            }
            login::clientbound::id::SUCCESS => {
                c.compress_out(threshold.expect("setup_compression first"));
            }
            _ => {}
        }
    }
    let ack = c.recv_packet().await;
    assert_eq!(ack.id, login::serverbound::id::LOGIN_ACKNOWLEDGED);
    c.compress_in(threshold.unwrap());
    let brand = c.recv_packet().await;
    assert_eq!(brand.id, configuration::serverbound::id::CUSTOM_PAYLOAD);
    assert!(brand.body.starts_with(b"\x0fminecraft:brand"), "{brand:?}");
    let mods = c.recv_packet().await;
    assert_eq!(mods.id, configuration::serverbound::id::CUSTOM_PAYLOAD);
    assert_eq!(&mods.body[..], b"\x12minecraft:mod_list\x00");
}
