package ghast.oracle.modern;

import ghast.oracle.Json;
import ghast.oracle.Rng;
import io.netty.buffer.Unpooled;
import net.minecraft.SharedConstants;
import net.minecraft.network.FriendlyByteBuf;
import net.minecraft.network.protocol.login.ClientboundKeyPacket;
import net.minecraft.network.protocol.login.ServerboundKeyPacket;
import net.minecraft.util.crypto.PublicPeerInfo;
import net.minecraft.util.crypto.SessionCommonInfo;
import net.minecraft.util.crypto.SessionKeyExchange;
import net.minecraft.util.crypto.SessionKeys;
import net.minecraft.util.crypto.StreamCryptoUtils;

import java.security.KeyPair;
import java.security.SecureRandom;
import java.util.Arrays;
import java.util.Base64;
import java.util.HexFormat;
import java.util.function.Consumer;
import javax.crypto.Cipher;
import javax.crypto.KeyAgreement;

/**
 * 26.4 login key exchange vectors, computed with the real classes both sides use: a server
 * {@link SessionKeyExchange} (side A, the vanilla server names itself {@code "server"}) and a client one (side B,
 * named by the player's name), each with its own X25519 key pair; {@code createSessionKeys} on both sides (checked to
 * agree), the integrity digest the client sends in {@code ServerboundKeyPacket} and the server checks
 * ({@code SessionKeys.computeIntegrityDigest}), the session-server digest ({@code computeKeysAuthenticationDigest}),
 * the IV pair both sides seed from the integrity digest ({@code StreamCryptoUtils.IVGenerator}: server-to-client
 * first) and the AES/CFB8 stream ciphers of both directions ({@code StreamCryptoUtils.getCipher}; the client's
 * outbound key is {@code b_to_a} with the client-to-server IV, its inbound key {@code a_to_b} with the
 * server-to-client IV, as {@code ClientHandshakePacketListenerImpl} installs them). The key packets go through their
 * own stream codecs. Schema: oracle/README.md, "net_crypto.jsonl.gz (26.4)".
 *
 * <p>Deterministic: both key pairs come from seeded {@code SHA1PRNG}s, everything else from {@link Rng}.
 */
final class NetCryptoDump {
    static final int CASES = 12;

    private NetCryptoDump() {}

    static void lines(Consumer<String> sink) {
        try {
            Rng rng = new Rng(0x6b6579783235L);
            HexFormat hex = HexFormat.of();
            Base64.Encoder b64 = Base64.getEncoder();
            SharedConstants.tryDetectVersion();
            // what ClientHandshakePacketListenerImpl.handleKey passes: the current version's protocol (778)
            int protocol = SharedConstants.getCurrentVersion().protocolVersion();
            for (int i = 0; i < CASES; i++) {
                KeyPair server = keyPair(2000L + i);
                KeyPair client = keyPair(3000L + i);
                long salt = rng.nextLong();
                String serverName = switch (i % 4) {
                    case 0, 1 -> "server";
                    case 2 -> "";
                    default -> "srv-" + rng.nextInt(1_000_000);
                };
                String clientName = switch (i % 3) {
                    case 0 -> "Player" + rng.nextInt(1000);
                    case 1 -> "a";
                    default -> "ghast_oracle_16c";
                };
                boolean authenticate = i % 3 != 2;
                SessionCommonInfo info = new SessionCommonInfo(protocol, salt, authenticate);
                SessionKeyExchange serverSide = new SessionKeyExchange(info, SessionKeyExchange.DEFAULT_SERVER_SIDE, serverName, server);
                SessionKeyExchange clientSide = new SessionKeyExchange(info, SessionKeyExchange.DEFAULT_CLIENT_SIDE, clientName, client);

                // What the server sends, what the client derives (ClientHandshakePacketListenerImpl.handleKey) ...
                FriendlyByteBuf keyOut = new FriendlyByteBuf(Unpooled.buffer());
                ClientboundKeyPacket.STREAM_CODEC.encode(keyOut, new ClientboundKeyPacket(salt, serverName, serverSide.publicKey(), authenticate));
                ClientboundKeyPacket hello = ClientboundKeyPacket.STREAM_CODEC.decode(new FriendlyByteBuf(keyOut.copy()));
                SessionKeys keys = clientSide.createSessionKeys(new PublicPeerInfo(hello.serverKey(), hello.serverId()));
                byte[] signature = keys.computeIntegrityDigest();
                FriendlyByteBuf keyBack = new FriendlyByteBuf(Unpooled.buffer());
                ServerboundKeyPacket.STREAM_CODEC.encode(keyBack, new ServerboundKeyPacket(client.getPublic(), signature));
                // ... and what the server derives from the client's key packet (ServerLoginPacketListenerImpl.handleKey).
                ServerboundKeyPacket answer = ServerboundKeyPacket.STREAM_CODEC.decode(new FriendlyByteBuf(keyBack.copy()));
                SessionKeys serverKeys = serverSide.createSessionKeys(new PublicPeerInfo(answer.clientKey(), clientName));
                if (!Arrays.equals(serverKeys.computeIntegrityDigest(), answer.signature())
                        || !Arrays.equals(serverKeys.streamAToB().getEncoded(), keys.streamAToB().getEncoded())
                        || !Arrays.equals(serverKeys.streamBToA().getEncoded(), keys.streamBToA().getEncoded())
                        || !serverKeys.computeKeysAuthenticationDigest().equals(keys.computeKeysAuthenticationDigest())) {
                    throw new IllegalStateException("the two sides disagree");
                }
                KeyAgreement agreement = KeyAgreement.getInstance("XDH");
                agreement.init(client.getPrivate());
                agreement.doPhase(server.getPublic(), true);
                byte[] shared = agreement.generateSecret();

                StreamCryptoUtils.IVPair ivs = new StreamCryptoUtils.IVGenerator(signature).generatePair();
                Cipher encrypt = StreamCryptoUtils.getCipher(Cipher.ENCRYPT_MODE,
                        keys.outboundStreamKey(SessionKeyExchange.DEFAULT_CLIENT_SIDE), ivs.clientToServer());
                Cipher decrypt = StreamCryptoUtils.getCipher(Cipher.DECRYPT_MODE,
                        keys.inboundStreamKey(SessionKeyExchange.DEFAULT_CLIENT_SIDE), ivs.serverToClient());

                Json j = new Json().beginObject().field("type", "case").field("index", i)
                        .field("protocol", protocol)
                        .field("salt", salt)
                        .field("server_name", serverName)
                        .field("client_name", clientName)
                        .field("should_authenticate", authenticate)
                        .field("server_public_x509", b64.encodeToString(server.getPublic().getEncoded()))
                        .field("server_private_pkcs8", b64.encodeToString(server.getPrivate().getEncoded()))
                        .field("client_public_x509", b64.encodeToString(client.getPublic().getEncoded()))
                        .field("client_private_pkcs8", b64.encodeToString(client.getPrivate().getEncoded()))
                        .field("x25519_shared", hex.formatHex(shared))
                        .field("key_a_to_b", hex.formatHex(keys.streamAToB().getEncoded()))
                        .field("key_b_to_a", hex.formatHex(keys.streamBToA().getEncoded()))
                        .field("key_authenticate", hex.formatHex(keys.authSignature().getEncoded()))
                        .field("key_verify", hex.formatHex(keys.integritySignature().getEncoded()))
                        .field("integrity_digest", hex.formatHex(signature))
                        .field("session_digest", keys.computeKeysAuthenticationDigest())
                        .field("iv_server_to_client", hex.formatHex(ivs.serverToClient().getIV()))
                        .field("iv_client_to_server", hex.formatHex(ivs.clientToServer().getIV()))
                        .field("clientbound_key_body", hex.formatHex(bytes(keyOut)))
                        .field("serverbound_key_body", hex.formatHex(bytes(keyBack)));
                // Stream ciphers: a few chunks per direction, one cipher object each (the stream continues).
                j.key("encrypt").beginArray();
                for (int c = 0; c < 4; c++) {
                    byte[] plain = random(rng, c == 0 ? 1 : rng.nextInt(300) + 1);
                    byte[] out = encrypt.update(plain);
                    j.beginArray().value(hex.formatHex(plain)).value(hex.formatHex(out)).endArray();
                }
                j.endArray();
                j.key("decrypt").beginArray();
                for (int c = 0; c < 4; c++) {
                    byte[] wire = random(rng, rng.nextInt(300) + 1);
                    byte[] out = decrypt.update(wire);
                    j.beginArray().value(hex.formatHex(wire)).value(hex.formatHex(out)).endArray();
                }
                j.endArray();
                sink.accept(j.endObject().toString());
            }
        } catch (Exception e) {
            throw new IllegalStateException(e);
        }
    }

    /** {@code SessionKeyExchange.createKeyPair} with a seeded random (X25519). */
    private static KeyPair keyPair(long seed) throws Exception {
        SecureRandom r = SecureRandom.getInstance("SHA1PRNG");
        r.setSeed(seed);
        return SessionKeyExchange.createKeyPair(r);
    }

    private static byte[] random(Rng rng, int n) {
        byte[] b = new byte[n];
        for (int k = 0; k < n; k++) {
            b[k] = (byte) rng.nextLong();
        }
        return b;
    }

    private static byte[] bytes(FriendlyByteBuf buf) {
        byte[] b = new byte[buf.readableBytes()];
        buf.readBytes(b);
        return b;
    }
}
