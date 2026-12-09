// The offline login of 26.4 for the live click tools (included by the 26.4 row after the shared
// body, see `ghast_protocol::login`): `setup_compression` only records the threshold;
// `login_finished` switches the inbound direction, is acknowledged uncompressed, then the
// outbound direction switches; the client sends its brand and an empty mod list first.

/// One login packet; `true` once `login_finished` was answered (the configuration starts).
fn login_packet(c: &mut Conn, raw: &RawPacket, pending_threshold: &mut i32) -> bool {
    use ghast_protocol::login::ConnectionOptions;
    use login::clientbound::ClientboundLoginPacket as L;
    match L::decode_raw(raw).expect("login") {
        L::SetupCompression(t) => {
            *pending_threshold = t.threshold;
            false
        }
        L::Success(s) => {
            assert!(
                !s.options.contains(ConnectionOptions::ENCRYPTION),
                "offline login only"
            );
            let compress = s.options.contains(ConnectionOptions::COMPRESSION);
            if compress {
                c.dec.set_compression(*pending_threshold);
            }
            c.send(&login::serverbound::LoginAcknowledged {});
            if compress {
                c.enc.set_compression(*pending_threshold);
            }
            c.state = 3;
            let mut brand = BytesMut::new();
            ghast_protocol::McWrite::put_string(&mut brand, "vanilla").unwrap();
            c.send(&configuration::serverbound::CustomPayload {
                channel: "minecraft:brand".into(),
                data: brand.freeze(),
            });
            c.send(&configuration::serverbound::CustomPayload {
                channel: "minecraft:mod_list".into(),
                data: bytes::Bytes::from_static(&[0]),
            });
            true
        }
        L::Key(_) => panic!("online-mode server: the live click tool logs in offline"),
        L::Disconnect(d) => panic!("login disconnect: {}", d.reason),
        _ => false,
    }
}
