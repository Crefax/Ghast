// The offline login of 26.1 – 26.3 for the live click tools (included by their rows after the
// shared body): `login_compression` switches compression on for everything after it.

/// One login packet; `true` once `login_finished` was answered (the configuration starts).
fn login_packet(c: &mut Conn, raw: &RawPacket, _pending_threshold: &mut i32) -> bool {
    use login::clientbound::ClientboundLoginPacket as L;
    match L::decode_raw(raw).expect("login") {
        L::Compress(t) => {
            c.dec.set_compression(t.threshold);
            c.enc.set_compression(t.threshold);
            false
        }
        L::Success(_) => {
            c.send(&login::serverbound::LoginAcknowledged {});
            true
        }
        L::Disconnect(d) => panic!("login disconnect: {}", d.reason),
        _ => false,
    }
}
