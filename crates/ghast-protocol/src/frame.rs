//! Framing: length prefixes, zlib compression and the encryption hook.
//!
//! [`FrameDecoder`] turns received bytes into [`RawPacket`]s, [`FrameEncoder`] turns
//! packets into bytes ready to send. Both are synchronous and transport-agnostic; the
//! `tokio` feature wraps them in [`crate::io`].
//!
//! Wire format (vanilla): `VarInt length | data`, where without compression
//! `data = VarInt id | body` and with compression
//! `data = VarInt uncompressed_len | (id | body), zlib-compressed unless uncompressed_len == 0`.
//! With encryption on, the whole stream is AES-128-CFB8 encrypted.
//!
//! Lazy decoding: the decoder applies a [`PacketFilter`]. Unwanted packets are dropped
//! before anything is decoded; for compressed frames only the first few bytes (enough
//! for the packet id) are inflated, so ignored packets cost almost nothing.

use std::cell::RefCell;

use bytes::{Buf, BufMut, Bytes, BytesMut};
#[cfg(not(feature = "libdeflate"))]
use flate2::{Compress, Compression, FlushCompress, Status};
use flate2::{Decompress, FlushDecompress};

use crate::codec::{McWrite, Reader, read_varint_prefix, varint_len};
use crate::crypto::{Cfb8Decryptor, Cfb8Encryptor};
use crate::error::{DecodeError, EncodeError, FrameError};
use crate::packet::{Packet, PacketFilter, PacketSet, RawPacket};

/// Largest frame length expressible in the 3-byte length prefix vanilla accepts.
pub const MAX_FRAME_LEN: usize = (1 << 21) - 1;

/// Size of the receive buffer between bursts. A frame that does not fit grows it; once
/// [`SHRINK_AFTER`] frames in a row fit again, the buffered bytes move to a buffer of this size,
/// so a 2 MB chunk packet does not leave a 2 MB buffer behind (and a stream of large frames
/// does not reallocate for each).
const READ_BUF: usize = 8 * 1024;

/// Frames of at most [`READ_BUF`] in a row after which a grown receive buffer shrinks.
const SHRINK_AFTER: u16 = 64;

/// Least free space [`FrameDecoder::reserve_read`] leaves for one read.
const MIN_READ: usize = 2 * 1024;

// The (de)compressor states are scratch space used within one call and reset before each use,
// so one per thread serves every connection on it: a streaming inflater alone is ~47 KB, a
// level-6 compressor several hundred KB, which per connection would dominate a light client's
// memory when many share a process.
thread_local! {
    /// Streaming inflater: packet-id peeks (and whole packets without `libdeflate`).
    static INFLATER: RefCell<Decompress> = RefCell::new(Decompress::new(true));
}
#[cfg(feature = "libdeflate")]
thread_local! {
    static LIBDEFLATE_INFLATER: RefCell<libdeflater::Decompressor> =
        RefCell::new(libdeflater::Decompressor::new());
    // Level 6 like Java's `Deflater` default.
    static DEFLATER: RefCell<libdeflater::Compressor> =
        RefCell::new(libdeflater::Compressor::new(libdeflater::CompressionLvl::default()));
}
#[cfg(not(feature = "libdeflate"))]
thread_local! {
    // Level 6 like Java's `Deflater` default (also gives the same `78 9c` header).
    static DEFLATER: RefCell<Compress> = RefCell::new(Compress::new(Compression::default(), true));
}

/// Limits applied by the decoder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameLimits {
    /// Maximum frame length (at most [`MAX_FRAME_LEN`]).
    pub max_frame_len: usize,
    /// Maximum declared uncompressed packet size. Vanilla 1.8 uses 2 MiB, later
    /// versions 8 MiB; the default is 8 MiB.
    pub max_uncompressed_len: usize,
}

impl Default for FrameLimits {
    fn default() -> Self {
        FrameLimits {
            max_frame_len: MAX_FRAME_LEN,
            max_uncompressed_len: 8 << 20,
        }
    }
}

/// Decoder counters (useful for profiling what a server sends).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct DecoderStats {
    /// Frames split off the stream.
    pub frames: u64,
    /// Frames dropped by the filter.
    pub skipped: u64,
    /// Compressed frames dropped after inflating only the packet id.
    pub skipped_compressed: u64,
    /// Bytes produced by inflation.
    pub inflated_bytes: u64,
}

/// Splits a byte stream into packets.
pub struct FrameDecoder {
    buf: BytesMut,
    /// `buf` grew past [`READ_BUF`] for a frame: shrink it once frames fit again.
    grown: bool,
    /// Frames that fit [`READ_BUF`] split off since `buf` grew.
    fitting: u16,
    /// Copy uncompressed frames out of `buf` instead of sharing it.
    detach: bool,
    decryptor: Option<Cfb8Decryptor>,
    compression: bool,
    filter: PacketFilter,
    limits: FrameLimits,
    stats: DecoderStats,
    /// Frames whose id was read in place.
    #[cfg(test)]
    in_place: u64,
}

impl std::fmt::Debug for FrameDecoder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FrameDecoder")
            .field("buffered", &self.buf.len())
            .field("encrypted", &self.decryptor.is_some())
            .field("compression", &self.compression)
            .field("stats", &self.stats)
            .finish_non_exhaustive()
    }
}

impl Default for FrameDecoder {
    fn default() -> Self {
        Self::new()
    }
}

impl FrameDecoder {
    /// A decoder with no compression, no encryption, default limits and no filter.
    pub fn new() -> Self {
        FrameDecoder {
            buf: BytesMut::with_capacity(READ_BUF),
            grown: false,
            fitting: 0,
            detach: false,
            decryptor: None,
            compression: false,
            filter: PacketFilter::all(),
            limits: FrameLimits::default(),
            stats: DecoderStats::default(),
            #[cfg(test)]
            in_place: 0,
        }
    }

    /// Sets the limits.
    pub fn set_limits(&mut self, limits: FrameLimits) {
        self.limits = FrameLimits {
            max_frame_len: limits.max_frame_len.min(MAX_FRAME_LEN),
            ..limits
        };
    }

    /// Turns compression on or off (from the server's Set Compression packet; a
    /// negative threshold means off). Call it right after decoding that packet.
    pub fn set_compression(&mut self, threshold: i32) {
        self.compression = threshold >= 0;
    }

    /// Whether compression is on.
    pub fn compression(&self) -> bool {
        self.compression
    }

    /// Turns on decryption. Bytes already buffered but not yet split into frames are
    /// decrypted too, since the server encrypts everything after its encryption request
    /// was answered.
    pub fn enable_encryption(&mut self, secret: &[u8; 16]) {
        self.enable_decryptor(Cfb8Decryptor::new(secret));
    }

    /// Turns on decryption with its own key and IV (protocol 778+: the server → client key
    /// and IV of the key exchange). Call it right after decoding the packet that switches it
    /// on (`apply_options` with the encryption flag); bytes already buffered behind that packet
    /// are decrypted too.
    pub fn enable_encryption_with_iv(&mut self, key: &[u8; 16], iv: &[u8; 16]) {
        self.enable_decryptor(Cfb8Decryptor::with_iv(key, iv));
    }

    fn enable_decryptor(&mut self, mut d: Cfb8Decryptor) {
        d.decrypt(&mut self.buf);
        self.decryptor = Some(d);
    }

    /// Whether decryption is on.
    pub fn is_encrypted(&self) -> bool {
        self.decryptor.is_some()
    }

    /// Sets the per-id interest filter.
    pub fn set_filter(&mut self, filter: PacketFilter) {
        self.filter = filter;
    }

    /// The current filter.
    pub fn filter(&self) -> &PacketFilter {
        &self.filter
    }

    /// Counters.
    pub fn stats(&self) -> DecoderStats {
        self.stats
    }

    /// Number of buffered, not yet consumed bytes.
    pub fn buffered(&self) -> usize {
        self.buf.len()
    }

    /// Appends received bytes (decrypting them if encryption is on).
    pub fn push(&mut self, data: &[u8]) {
        let start = self.buf.len();
        self.buf.extend_from_slice(data);
        self.decrypt_from(start);
    }

    /// The receive buffer, for reading directly into it. After appending `n` bytes call
    /// [`FrameDecoder::commit`] with the length before the read.
    ///
    /// [`FrameDecoder::reserve_read`] also makes room for the read first.
    pub fn buffer_mut(&mut self) -> &mut BytesMut {
        &mut self.buf
    }

    /// The receive buffer with room for the next read: at least the rest of the frame being
    /// received, at least a couple of KB otherwise. The consumed front is reused in place when
    /// no packet still shares the buffer. After appending call [`FrameDecoder::commit`] with
    /// the length before the read, as with [`FrameDecoder::buffer_mut`].
    pub fn reserve_read(&mut self) -> &mut BytesMut {
        let need = self.needed().unwrap_or(0);
        let len = self.buf.len();
        if self.buf.capacity() - len < need.max(MIN_READ) {
            self.buf
                .reserve(need.max(READ_BUF.saturating_sub(len)).max(MIN_READ));
            self.note_growth();
        }
        &mut self.buf
    }

    /// Decrypts bytes appended to [`FrameDecoder::buffer_mut`] since `old_len`.
    pub fn commit(&mut self, old_len: usize) {
        self.decrypt_from(old_len);
    }

    /// Copies uncompressed frames out of the receive buffer instead of sharing it with the
    /// packets (off by default). A packet body that something keeps (a registry entry, a
    /// profile property) then does not keep a whole receive buffer alive. Meant for the short
    /// login and configuration states: it costs an allocation per frame.
    pub fn set_detach_frames(&mut self, on: bool) {
        self.detach = on;
    }

    /// Moves the buffered bytes to a fresh receive buffer of the standard size. Packets split
    /// off before keep the old buffer (only) to themselves; call it at a state change (the end
    /// of the configuration) so that the packets of the new state do not share a buffer with
    /// data kept from the old one.
    pub fn rehome(&mut self) {
        let mut fresh = BytesMut::with_capacity(READ_BUF.max(self.buf.len()));
        fresh.extend_from_slice(&self.buf);
        self.buf = fresh;
        self.grown = false;
    }

    /// After a reserve: the buffer is larger than the standard size (for a large frame).
    fn note_growth(&mut self) {
        if !self.grown && self.buf.capacity() > READ_BUF {
            self.grown = true;
            self.fitting = 0;
        }
    }

    fn decrypt_from(&mut self, start: usize) {
        if let Some(d) = &mut self.decryptor
            && start < self.buf.len()
        {
            d.decrypt(&mut self.buf[start..]);
        }
    }

    /// How many more bytes are needed to complete the next frame, if known.
    pub fn needed(&self) -> Option<usize> {
        match read_varint_prefix(&self.buf[..self.buf.len().min(3)]) {
            Ok(Some((len, n))) if len >= 0 => (n + len as usize).checked_sub(self.buf.len()),
            _ => None,
        }
    }

    /// Splits off the next packet that passes the filter.
    ///
    /// Returns `Ok(None)` when more bytes are needed. Errors are fatal for the
    /// connection (the stream position is lost).
    pub fn next_packet(&mut self) -> Result<Option<RawPacket>, FrameError> {
        loop {
            let Some((n, len)) = self.frame_head()? else {
                return Ok(None);
            };
            self.stats.frames += 1;
            if let Some((start, id)) = self.small_frame_id(n, len) {
                // The id is read in place: a dropped frame is only stepped over, a kept one
                // makes a single view of the buffer.
                #[cfg(test)]
                {
                    self.in_place += 1;
                }
                if !self.filter.contains(id) {
                    self.buf.advance(n + len);
                    self.note_frame(n + len);
                    self.stats.skipped += 1;
                    continue;
                }
                self.buf.advance(start);
                let body = self.take_front(n + len - start);
                self.note_frame(n + len);
                return Ok(Some(RawPacket::new(id, body)));
            }
            self.buf.advance(n);
            let frame = self.take_front(len);
            self.note_frame(n + len);
            if let Some(p) = self.unpack(frame)? {
                return Ok(Some(p));
            }
            self.stats.skipped += 1;
        }
    }

    /// The next frame's prefix length and frame length, once the whole frame is buffered.
    #[inline]
    fn frame_head(&mut self) -> Result<Option<(usize, usize)>, FrameError> {
        let head = &self.buf[..self.buf.len().min(3)];
        let (len, n) = match read_varint_prefix(head) {
            Ok(Some(v)) => v,
            Ok(None) if head.len() < 3 => return Ok(None),
            _ => return Err(FrameError::BadLength),
        };
        if len <= 0 {
            return Err(FrameError::BadLength);
        }
        let len = len as usize;
        if len > self.limits.max_frame_len {
            return Err(FrameError::FrameTooLarge {
                len,
                max: self.limits.max_frame_len,
            });
        }
        if self.buf.len() < n + len {
            // Make room for the whole frame up front (one allocation).
            self.buf.reserve(n + len - self.buf.len());
            self.note_growth();
            return Ok(None);
        }
        Ok(Some((n, len)))
    }

    /// Where the body starts in the buffer and the packet id, for a frame whose data is not
    /// compressed. `None` = not such a frame, or malformed: [`FrameDecoder::unpack`] decides.
    #[inline]
    fn small_frame_id(&self, n: usize, len: usize) -> Option<(usize, i32)> {
        let mut start = n;
        if self.compression {
            if self.buf[n] != 0 {
                return None;
            }
            start += 1;
        }
        let (id, id_len) = read_varint_prefix(&self.buf[start..n + len]).ok()??;
        Some((start + id_len, id))
    }

    /// Splits `len` bytes off the front of the buffer.
    #[inline]
    fn take_front(&mut self, len: usize) -> Bytes {
        if len == 0 {
            // An empty view would still keep the buffer alive.
            return Bytes::new();
        }
        if self.detach {
            let f = Bytes::copy_from_slice(&self.buf[..len]);
            self.buf.advance(len);
            f
        } else {
            self.buf.split_to(len).freeze()
        }
    }

    /// A frame of `total` bytes (with its prefix) left the buffer: shrinks a grown buffer once
    /// large frames have stopped.
    #[inline]
    fn note_frame(&mut self, total: usize) {
        if !self.grown {
            return;
        }
        if total > READ_BUF {
            self.fitting = 0;
        } else {
            self.fitting = self.fitting.saturating_add(1);
            if self.fitting >= SHRINK_AFTER && self.buf.len() <= READ_BUF / 2 {
                // Large frames have stopped: the grown allocation goes with the last
                // packets that still share it; what follows uses a standard buffer.
                self.rehome();
            }
        }
    }

    /// Turns a frame into a packet, or `None` if the filter drops it.
    fn unpack(&mut self, frame: Bytes) -> Result<Option<RawPacket>, FrameError> {
        if !self.compression {
            return self.split_id(frame);
        }
        let mut r = Reader::new(&frame);
        let data_len = r.read_varint()?;
        if data_len < 0 {
            return Err(FrameError::Decode(DecodeError::NegativeLength(i64::from(
                data_len,
            ))));
        }
        if data_len == 0 {
            let rest = frame.slice(r.position()..);
            return self.split_id(rest);
        }
        let data_len = data_len as usize;
        if data_len > self.limits.max_uncompressed_len {
            return Err(FrameError::DecompressedTooLarge {
                len: data_len,
                max: self.limits.max_uncompressed_len,
            });
        }
        let input = &frame[r.position()..];
        if !self.filter.is_all() {
            // Inflate just the packet id (at most 5 bytes) and decide.
            let mut head = [0u8; 5];
            let want = data_len.min(5);
            let got = INFLATER.with_borrow_mut(|inf| {
                inf.reset(true);
                inf.decompress(input, &mut head[..want], FlushDecompress::None)
                    .map_err(|_| FrameError::BadCompression("corrupt zlib stream"))?;
                Ok::<_, FrameError>(inf.total_out() as usize)
            })?;
            let id = match read_varint_prefix(&head[..got])? {
                Some((id, _)) => id,
                None if got < want => return Err(FrameError::BadCompression("stream ended early")),
                None => return Err(FrameError::Decode(DecodeError::VarIntTooLong)),
            };
            self.stats.inflated_bytes += got as u64;
            if !self.filter.contains(id) {
                self.stats.skipped_compressed += 1;
                return Ok(None);
            }
        }
        let out = self.inflate(input, data_len)?;
        self.stats.inflated_bytes += data_len as u64;
        let data = Bytes::from(out);
        let mut r = Reader::new(&data);
        let id = r.read_varint()?;
        let body = data.slice(r.position()..);
        Ok(Some(RawPacket::new(id, body)))
    }

    /// Inflates a whole zlib stream that must produce exactly `data_len` bytes.
    #[cfg(feature = "libdeflate")]
    fn inflate(&mut self, input: &[u8], data_len: usize) -> Result<Vec<u8>, FrameError> {
        let mut out = vec![0u8; data_len];
        match LIBDEFLATE_INFLATER.with_borrow_mut(|d| d.zlib_decompress(input, &mut out)) {
            Ok(n) if n == data_len => Ok(out),
            Ok(_) | Err(libdeflater::DecompressionError::InsufficientSpace) => Err(
                FrameError::BadCompression("size differs from declared length"),
            ),
            Err(_) => Err(FrameError::BadCompression("corrupt zlib stream")),
        }
    }

    /// Inflates a whole zlib stream that must produce exactly `data_len` bytes.
    #[cfg(not(feature = "libdeflate"))]
    fn inflate(&mut self, input: &[u8], data_len: usize) -> Result<Vec<u8>, FrameError> {
        INFLATER.with_borrow_mut(|inf| inflate_with(inf, input, data_len))
    }

    fn split_id(&self, data: Bytes) -> Result<Option<RawPacket>, FrameError> {
        let mut r = Reader::new(&data);
        let id = r.read_varint()?;
        if !self.filter.contains(id) {
            return Ok(None);
        }
        let body = data.slice(r.position()..);
        Ok(Some(RawPacket::new(id, body)))
    }
}

/// [`FrameDecoder::inflate`] with the thread's streaming inflater.
#[cfg(not(feature = "libdeflate"))]
fn inflate_with(
    inflater: &mut Decompress,
    input: &[u8],
    data_len: usize,
) -> Result<Vec<u8>, FrameError> {
    inflater.reset(true);
    let mut out: Vec<u8> = Vec::with_capacity(data_len);
    let status = inflater
        .decompress_vec(input, &mut out, FlushDecompress::Finish)
        .map_err(|_| FrameError::BadCompression("corrupt zlib stream"))?;
    if out.len() != data_len {
        return Err(FrameError::BadCompression(
            "size differs from declared length",
        ));
    }
    if status != Status::StreamEnd {
        // The output is full; the stream must end without producing more.
        let consumed = inflater.total_in() as usize;
        let mut extra = [0u8; 1];
        let st = inflater
            .decompress(
                &input[consumed.min(input.len())..],
                &mut extra,
                FlushDecompress::Finish,
            )
            .map_err(|_| FrameError::BadCompression("corrupt zlib stream"))?;
        if inflater.total_out() as usize != data_len || st != Status::StreamEnd {
            return Err(FrameError::BadCompression(
                "size differs from declared length",
            ));
        }
    }
    Ok(out)
}

/// Turns packets into wire bytes. Packets are appended to an internal output buffer;
/// take it with [`FrameEncoder::take`] (or let [`crate::io::FramedWriter`] flush it), so
/// several packets of one tick go out in a single write.
pub struct FrameEncoder {
    out: BytesMut,
    scratch: BytesMut,
    compressed: Vec<u8>,
    threshold: Option<usize>,
    encryptor: Option<Cfb8Encryptor>,
}

impl std::fmt::Debug for FrameEncoder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FrameEncoder")
            .field("pending", &self.out.len())
            .field("threshold", &self.threshold)
            .field("encrypted", &self.encryptor.is_some())
            .finish_non_exhaustive()
    }
}

impl Default for FrameEncoder {
    fn default() -> Self {
        Self::new()
    }
}

impl FrameEncoder {
    /// An encoder with no compression and no encryption.
    pub fn new() -> Self {
        FrameEncoder {
            // A tick's packets are a few dozen bytes; both grow when a larger one is written.
            out: BytesMut::with_capacity(256),
            scratch: BytesMut::with_capacity(256),
            compressed: Vec::new(),
            threshold: None,
            encryptor: None,
        }
    }

    /// Sets the compression threshold (negative = off), as received from the server.
    pub fn set_compression(&mut self, threshold: i32) {
        self.threshold = usize::try_from(threshold).ok();
    }

    /// Turns on encryption for everything written from now on.
    pub fn enable_encryption(&mut self, secret: &[u8; 16]) {
        self.encryptor = Some(Cfb8Encryptor::new(secret));
    }

    /// Turns on encryption with its own key and IV for everything written from now on
    /// (protocol 778+: the client → server key and IV of the key exchange). Bytes already
    /// written but not yet taken stay plain: the `options_applied` answer goes out unencrypted.
    pub fn enable_encryption_with_iv(&mut self, key: &[u8; 16], iv: &[u8; 16]) {
        self.encryptor = Some(Cfb8Encryptor::with_iv(key, iv));
    }

    /// Encodes and frames a typed packet.
    pub fn write_packet<P: Packet>(&mut self, p: &P) -> Result<(), EncodeError> {
        self.scratch.clear();
        self.scratch.put_varint(P::ID);
        p.encode(&mut self.scratch)?;
        self.frame_scratch()
    }

    /// Encodes and frames a packet-set enum value.
    pub fn write_set<S: PacketSet>(&mut self, p: &S) -> Result<(), EncodeError> {
        self.scratch.clear();
        self.scratch.put_varint(p.id());
        p.encode_body(&mut self.scratch)?;
        self.frame_scratch()
    }

    /// Frames a raw packet.
    pub fn write_raw(&mut self, p: &RawPacket) -> Result<(), EncodeError> {
        self.scratch.clear();
        self.scratch.put_varint(p.id);
        self.scratch.put_slice(&p.body);
        self.frame_scratch()
    }

    fn frame_scratch(&mut self) -> Result<(), EncodeError> {
        let start = self.out.len();
        let len = self.scratch.len();
        let too_big = |len| EncodeError::LengthOverflow {
            len,
            max: MAX_FRAME_LEN,
        };
        match self.threshold {
            None => {
                if len > MAX_FRAME_LEN {
                    return Err(too_big(len));
                }
                self.out.put_varint(len as i32);
                self.out.put_slice(&self.scratch);
            }
            Some(t) if len < t => {
                if len + 1 > MAX_FRAME_LEN {
                    return Err(too_big(len + 1));
                }
                self.out.put_varint(len as i32 + 1);
                self.out.put_u8(0);
                self.out.put_slice(&self.scratch);
            }
            Some(_) => {
                let len_i = i32::try_from(len).map_err(|_| too_big(len))?;
                self.deflate()?;
                let frame_len = varint_len(len_i) + self.compressed.len();
                if frame_len > MAX_FRAME_LEN {
                    return Err(too_big(frame_len));
                }
                self.out.put_varint(frame_len as i32);
                self.out.put_varint(len_i);
                self.out.put_slice(&self.compressed);
            }
        }
        if let Some(e) = &mut self.encryptor {
            e.encrypt(&mut self.out[start..]);
        }
        Ok(())
    }

    /// Compresses `scratch` into `compressed`.
    #[cfg(feature = "libdeflate")]
    fn deflate(&mut self) -> Result<(), EncodeError> {
        DEFLATER.with_borrow_mut(|deflater| {
            let bound = deflater.zlib_compress_bound(self.scratch.len());
            self.compressed.clear();
            self.compressed.resize(bound, 0);
            let n = deflater
                .zlib_compress(&self.scratch, &mut self.compressed)
                .map_err(|_| EncodeError::Invalid("deflate failed"))?;
            self.compressed.truncate(n);
            Ok(())
        })
    }

    /// Compresses `scratch` into `compressed`.
    #[cfg(not(feature = "libdeflate"))]
    fn deflate(&mut self) -> Result<(), EncodeError> {
        DEFLATER.with_borrow_mut(|deflater| self.deflate_with(deflater))
    }

    #[cfg(not(feature = "libdeflate"))]
    fn deflate_with(&mut self, deflater: &mut Compress) -> Result<(), EncodeError> {
        deflater.reset();
        self.compressed.clear();
        self.compressed
            .reserve(self.scratch.len() + self.scratch.len() / 1000 + 64);
        loop {
            let consumed = deflater.total_in() as usize;
            let st = deflater
                .compress_vec(
                    &self.scratch[consumed..],
                    &mut self.compressed,
                    FlushCompress::Finish,
                )
                .map_err(|_| EncodeError::Invalid("deflate failed"))?;
            if st == Status::StreamEnd {
                return Ok(());
            }
            self.compressed.reserve(self.compressed.capacity().max(64));
        }
    }

    /// Bytes waiting to be sent.
    pub fn pending(&self) -> &[u8] {
        &self.out
    }

    /// Takes the bytes waiting to be sent.
    pub fn take(&mut self) -> BytesMut {
        self.out.split()
    }

    /// The output buffer (for transports that consume it in place).
    pub fn out_mut(&mut self) -> &mut BytesMut {
        &mut self.out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::{Compress, Compression, FlushCompress};

    fn roundtrip(threshold: Option<i32>, secret: Option<[u8; 16]>, filter: PacketFilter) {
        let mut enc = FrameEncoder::new();
        let mut dec = FrameDecoder::new();
        if let Some(t) = threshold {
            enc.set_compression(t);
            dec.set_compression(t);
        }
        if let Some(s) = secret {
            enc.enable_encryption(&s);
            dec.enable_encryption(&s);
        }
        dec.set_filter(filter);
        let packets: Vec<RawPacket> = (0..50)
            .map(|i| {
                let body: Vec<u8> = (0..(i * 37) % 700).map(|j| (j * 7 + i) as u8).collect();
                RawPacket::new(i % 9, Bytes::from(body))
            })
            .collect();
        for p in &packets {
            enc.write_raw(p).unwrap();
        }
        let wire = enc.take();
        // Feed in odd-sized pieces.
        let mut got = Vec::new();
        for chunk in wire.chunks(13) {
            dec.push(chunk);
            while let Some(p) = dec.next_packet().unwrap() {
                got.push(p);
            }
        }
        let want: Vec<RawPacket> = packets
            .into_iter()
            .filter(|p| filter.contains(p.id))
            .collect();
        assert_eq!(got, want);
        assert_eq!(dec.buffered(), 0);
    }

    #[test]
    fn roundtrips() {
        let key = [3u8; 16];
        let f = PacketFilter::none().with(1).with(4);
        for (t, s, filt) in [
            (None, None, PacketFilter::all()),
            (Some(256), None, PacketFilter::all()),
            (Some(0), None, PacketFilter::all()),
            (Some(64), Some(key), PacketFilter::all()),
            (None, Some(key), f),
            (Some(256), None, f),
            (Some(1), Some(key), f),
        ] {
            roundtrip(t, s, filt);
        }
    }

    #[test]
    fn known_answer_frames() {
        // Uncompressed: length 3, id 0x00, body [0x01, 0x02].
        let mut enc = FrameEncoder::new();
        enc.write_raw(&RawPacket::new(0, Bytes::from_static(&[1, 2])))
            .unwrap();
        assert_eq!(&enc.take()[..], &[0x03, 0x00, 0x01, 0x02]);
        // Below the threshold: data length 0 marker.
        enc.set_compression(256);
        enc.write_raw(&RawPacket::new(0x21, Bytes::from_static(&[9])))
            .unwrap();
        assert_eq!(&enc.take()[..], &[0x03, 0x00, 0x21, 0x09]);
        // A zlib frame produced by Java's Deflater (level 6) for id 0x26 + 300 zero bytes
        // decodes back to that packet.
        let mut body = vec![0x26];
        body.extend_from_slice(&[0u8; 300]);
        let mut z = Compress::new(Compression::default(), true);
        let mut c = Vec::with_capacity(400);
        z.compress_vec(&body, &mut c, FlushCompress::Finish)
            .unwrap();
        assert_eq!(&c[..2], &[0x78, 0x9c], "zlib header for the default level");
        let mut frame = BytesMut::new();
        frame.put_varint((varint_len(301) + c.len()) as i32);
        frame.put_varint(301);
        frame.put_slice(&c);
        let mut dec = FrameDecoder::new();
        dec.set_compression(256);
        dec.push(&frame);
        let p = dec.next_packet().unwrap().unwrap();
        assert_eq!(p.id, 0x26);
        assert_eq!(&p.body[..], &[0u8; 300][..]);
    }

    #[test]
    fn rejects_malformed() {
        let mut dec = FrameDecoder::new();
        dec.push(&[0xff, 0xff, 0xff, 0x01]);
        assert!(matches!(dec.next_packet(), Err(FrameError::BadLength)));
        let mut dec = FrameDecoder::new();
        dec.push(&[0x00]);
        assert!(matches!(dec.next_packet(), Err(FrameError::BadLength)));
        // Declared uncompressed size too large.
        let mut dec = FrameDecoder::new();
        dec.set_compression(0);
        dec.push(&[0x05, 0x80, 0x80, 0x80, 0x10, 0x00]);
        assert!(matches!(
            dec.next_packet(),
            Err(FrameError::DecompressedTooLarge { .. })
        ));
        // Garbage instead of zlib.
        let mut dec = FrameDecoder::new();
        dec.set_compression(0);
        dec.push(&[0x04, 0x05, 0x01, 0x02, 0x03]);
        assert!(matches!(
            dec.next_packet(),
            Err(FrameError::BadCompression(_))
        ));
        // Declared size larger than the actual inflated size.
        let mut z = Compress::new(Compression::default(), true);
        let mut c = Vec::with_capacity(64);
        z.compress_vec(&[1, 2, 3], &mut c, FlushCompress::Finish)
            .unwrap();
        let mut frame = BytesMut::new();
        frame.put_varint(1 + c.len() as i32);
        frame.put_varint(4);
        frame.put_slice(&c);
        let mut dec = FrameDecoder::new();
        dec.set_compression(0);
        dec.push(&frame);
        assert!(matches!(
            dec.next_packet(),
            Err(FrameError::BadCompression(_))
        ));
        // ... and smaller.
        let mut frame = BytesMut::new();
        frame.put_varint(1 + c.len() as i32);
        frame.put_varint(2);
        frame.put_slice(&c);
        let mut dec = FrameDecoder::new();
        dec.set_compression(0);
        dec.push(&frame);
        assert!(matches!(
            dec.next_packet(),
            Err(FrameError::BadCompression(_))
        ));
    }

    #[test]
    fn partial_inflation_skips_unwanted() {
        let mut enc = FrameEncoder::new();
        enc.set_compression(16);
        let big = RawPacket::new(0x38, Bytes::from(vec![7u8; 100_000]));
        enc.write_raw(&big).unwrap();
        enc.write_raw(&RawPacket::new(0x00, Bytes::from(vec![1u8; 64])))
            .unwrap();
        let mut dec = FrameDecoder::new();
        dec.set_compression(16);
        dec.set_filter(PacketFilter::all().without(0x38));
        dec.push(&enc.take());
        let p = dec.next_packet().unwrap().unwrap();
        assert_eq!(p.id, 0);
        let s = dec.stats();
        assert_eq!((s.frames, s.skipped, s.skipped_compressed), (2, 1, 1));
        assert!(
            s.inflated_bytes < 100,
            "inflated {} bytes",
            s.inflated_bytes
        );
    }

    #[test]
    fn encryption_enabled_mid_buffer() {
        // Bytes that arrive before `enable_encryption` but belong after the switch are
        // decrypted when it is enabled.
        let key = [9u8; 16];
        let mut plain = FrameEncoder::new();
        plain
            .write_raw(&RawPacket::new(1, Bytes::from_static(b"plain")))
            .unwrap();
        let mut crypt = FrameEncoder::new();
        crypt.enable_encryption(&key);
        crypt
            .write_raw(&RawPacket::new(2, Bytes::from_static(b"secret")))
            .unwrap();
        let mut dec = FrameDecoder::new();
        dec.push(&plain.take());
        dec.push(&crypt.take());
        assert_eq!(dec.next_packet().unwrap().unwrap().id, 1);
        dec.enable_encryption(&key);
        let p = dec.next_packet().unwrap().unwrap();
        assert_eq!((p.id, &p.body[..]), (2, &b"secret"[..]));
    }

    /// Feeds `wire` through `reserve_read` / `commit` in reads of at most `chunk` bytes (like
    /// a socket would) and returns the packets and the largest buffer capacity seen after a
    /// packet was split off.
    fn read_all(dec: &mut FrameDecoder, wire: &[u8], chunk: usize) -> (Vec<RawPacket>, usize) {
        let mut got = Vec::new();
        let mut pos = 0;
        let mut max_after = 0;
        loop {
            while let Some(p) = dec.next_packet().unwrap() {
                max_after = max_after.max(dec.buf.capacity());
                got.push(p);
            }
            if pos == wire.len() {
                return (got, max_after);
            }
            let buf = dec.reserve_read();
            let old = buf.len();
            let free = buf.capacity() - old;
            assert!(free > 0);
            let n = free.min(chunk).min(wire.len() - pos);
            buf.extend_from_slice(&wire[pos..pos + n]);
            pos += n;
            dec.commit(old);
        }
    }

    #[test]
    fn a_large_frame_does_not_leave_a_large_buffer() {
        let mut enc = FrameEncoder::new();
        let small = RawPacket::new(1, Bytes::from_static(b"keep alive"));
        let big = RawPacket::new(
            2,
            Bytes::from((0..300_000).map(|i| i as u8).collect::<Vec<_>>()),
        );
        let mut sent = vec![small.clone(), big.clone(), big.clone()];
        sent.extend(std::iter::repeat_n(
            small.clone(),
            SHRINK_AFTER as usize + 2,
        ));
        for p in &sent {
            enc.write_raw(p).unwrap();
        }
        let wire = enc.take();
        for chunk in [7, 1000, 64 * 1024, usize::MAX] {
            let mut dec = FrameDecoder::new();
            let (got, _) = read_all(&mut dec, &wire, chunk);
            assert_eq!(got, sent);
            assert!(!dec.grown, "chunk {chunk}");
            drop(got);
            // The big frames' allocation went with them; the decoder is back to the standard
            // size.
            assert!(
                dec.buf.capacity() <= READ_BUF,
                "chunk {chunk}: {}",
                dec.buf.capacity()
            );
        }
        // Large frames in a row keep the grown buffer (no reallocation per frame).
        let mut enc = FrameEncoder::new();
        for _ in 0..5 {
            enc.write_raw(&big).unwrap();
        }
        let wire = enc.take();
        let mut dec = FrameDecoder::new();
        let (got, _) = read_all(&mut dec, &wire, 64 * 1024);
        assert_eq!(got.len(), 5);
        assert!(dec.grown);
    }

    #[test]
    fn steady_reads_keep_the_standard_buffer() {
        let mut enc = FrameEncoder::new();
        enc.set_compression(256);
        let packets: Vec<RawPacket> = (0..3000)
            .map(|i| {
                RawPacket::new(
                    i % 50,
                    Bytes::from(vec![i as u8; (i as usize * 131) % 3000]),
                )
            })
            .collect();
        for p in &packets {
            enc.write_raw(p).unwrap();
        }
        let wire = enc.take();
        for chunk in [100, 1500, 9000] {
            let mut dec = FrameDecoder::new();
            dec.set_compression(256);
            let (got, max_after) = read_all(&mut dec, &wire, chunk);
            assert_eq!(got, packets);
            // Packets dropped as they are handled: one standard buffer throughout.
            let mut dec = FrameDecoder::new();
            dec.set_compression(256);
            let mut n = 0;
            let mut pos = 0;
            let mut max_cap = 0;
            while n < packets.len() {
                while let Some(p) = dec.next_packet().unwrap() {
                    assert_eq!(p, packets[n]);
                    n += 1;
                }
                let buf = dec.reserve_read();
                let old = buf.len();
                let k = (buf.capacity() - old).min(chunk).min(wire.len() - pos);
                buf.extend_from_slice(&wire[pos..pos + k]);
                pos += k;
                dec.commit(old);
                max_cap = max_cap.max(dec.buf.capacity() + dec.buf.len());
            }
            assert!(max_cap <= 2 * READ_BUF, "chunk {chunk}: {max_cap}");
            assert!(max_after <= 2 * READ_BUF, "chunk {chunk}: {max_after}");
        }
    }

    #[test]
    fn detached_frames_do_not_share_the_buffer() {
        let mut enc = FrameEncoder::new();
        for i in 0..4 {
            enc.write_raw(&RawPacket::new(i, Bytes::from_static(b"registry entry")))
                .unwrap();
        }
        let wire = enc.take();
        let mut dec = FrameDecoder::new();
        dec.set_detach_frames(true);
        dec.push(&wire[..wire.len() / 2]);
        let a = dec.next_packet().unwrap().unwrap();
        assert!(a.body.is_unique());
        dec.set_detach_frames(false);
        let b = dec.next_packet().unwrap().unwrap();
        assert!(!b.body.is_unique());
        dec.rehome();
        assert!(b.body.is_unique());
        dec.push(&wire[wire.len() / 2..]);
        let rest: Vec<_> = std::iter::from_fn(|| dec.next_packet().unwrap()).collect();
        assert_eq!(rest.len(), 2);
        assert_eq!(a.body, b"registry entry"[..]);
    }

    /// The decoder before small frames were read in place: every frame is split off first.
    /// The reference of [`small_frames_in_place_match_the_reference`].
    impl FrameDecoder {
        /// Splits off the next packet that passes the filter.
        ///
        /// Returns `Ok(None)` when more bytes are needed. Errors are fatal for the
        /// connection (the stream position is lost).
        fn reference_next_packet(&mut self) -> Result<Option<RawPacket>, FrameError> {
            loop {
                let Some(frame) = self.reference_next_frame()? else {
                    return Ok(None);
                };
                self.stats.frames += 1;
                if let Some(p) = self.unpack(frame)? {
                    return Ok(Some(p));
                }
                self.stats.skipped += 1;
            }
        }

        /// Splits off the next raw frame (length prefix removed).
        fn reference_next_frame(&mut self) -> Result<Option<Bytes>, FrameError> {
            let head = &self.buf[..self.buf.len().min(3)];
            let (len, n) = match read_varint_prefix(head) {
                Ok(Some(v)) => v,
                Ok(None) if head.len() < 3 => return Ok(None),
                _ => return Err(FrameError::BadLength),
            };
            if len <= 0 {
                return Err(FrameError::BadLength);
            }
            let len = len as usize;
            if len > self.limits.max_frame_len {
                return Err(FrameError::FrameTooLarge {
                    len,
                    max: self.limits.max_frame_len,
                });
            }
            if self.buf.len() < n + len {
                // Make room for the whole frame up front (one allocation).
                self.buf.reserve(n + len - self.buf.len());
                self.note_growth();
                return Ok(None);
            }
            self.buf.advance(n);
            let frame = if self.detach {
                let f = Bytes::copy_from_slice(&self.buf[..len]);
                self.buf.advance(len);
                f
            } else {
                self.buf.split_to(len).freeze()
            };
            if self.grown {
                if n + len > READ_BUF {
                    self.fitting = 0;
                } else {
                    self.fitting = self.fitting.saturating_add(1);
                    if self.fitting >= SHRINK_AFTER && self.buf.len() <= READ_BUF / 2 {
                        // Large frames have stopped: the grown allocation goes with the last
                        // packets that still share it; what follows uses a standard buffer.
                        self.rehome();
                    }
                }
            }
            Ok(Some(frame))
        }
    }

    /// xorshift64.
    struct Rng(u64);

    impl Rng {
        fn below(&mut self, n: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 11) as usize % n
        }
    }

    /// One frame of a random kind; the last kinds are malformed.
    fn random_frame(r: &mut Rng, compression: bool, broken: bool, wire: &mut BytesMut) {
        let id = [r.below(8) as i32, 200, 300, -1][r.below(20).saturating_sub(16)];
        let size = match r.below(40) {
            0 => 9_000 + r.below(30_000),
            1..=4 => 200 + r.below(3_000),
            5..=9 => 0,
            _ => r.below(40),
        };
        let mut data = BytesMut::new();
        data.put_varint(id);
        data.extend((0..size).map(|i| (i / 3) as u8));
        let mut frame = BytesMut::new();
        let kind = if broken { r.below(8) } else { 9 };
        match kind {
            // Bad frame lengths: zero, more than three bytes, over the limit of the test.
            0 => return wire.put_slice(&[0]),
            1 => return wire.put_slice(&[0xff, 0xff, 0xff, 0x01]),
            2 => return wire.put_varint(60_000),
            // No id, an id that is cut off, an id that is too long.
            3 if compression => frame.put_u8(0),
            3 | 4 => {
                if compression {
                    frame.put_u8(0);
                }
                frame.put_slice(&[0x80, 0x80]);
            }
            5 => {
                if compression {
                    frame.put_u8(0);
                }
                frame.put_slice(&[0xff; 7]);
            }
            // Negative and too large data lengths, a cut off one, garbage for zlib.
            6 => {
                frame.put_varint([-1, 9 << 20, 1 << 30][r.below(3)]);
                frame.put_slice(&data);
            }
            7 => {
                frame.put_varint(5);
                frame.put_slice(&[1, 2, 3, 4]);
            }
            _ if !compression => frame.put_slice(&data),
            _ if size > 256 || r.below(10) == 0 => {
                let mut z = Compress::new(Compression::fast(), true);
                let mut c = Vec::with_capacity(data.len() + 100);
                z.compress_vec(&data, &mut c, FlushCompress::Finish)
                    .unwrap();
                frame.put_varint(data.len() as i32);
                frame.put_slice(&c);
            }
            // Zero written in two bytes is a zero too.
            _ if r.below(30) == 0 => {
                frame.put_slice(&[0x80, 0x00]);
                frame.put_slice(&data);
            }
            _ => {
                frame.put_u8(0);
                frame.put_slice(&data);
            }
        }
        wire.put_varint(frame.len() as i32);
        wire.put_slice(&frame);
    }

    /// Random streams (small, large, compressed and broken frames, random filters, splits at
    /// random points, with and without encryption and detaching): the decoder gives what the
    /// one that splits every frame off first gives, and is in the same state after each call.
    #[test]
    fn small_frames_in_place_match_the_reference() {
        let mut r = Rng(0x9e37_79b9_7f4a_7c15);
        let (mut in_place, mut general, mut dropped, mut kept) = (0, 0, 0, 0);
        let (mut shrunk, mut errors) = (0, std::collections::BTreeMap::new());
        for case in 0..500 {
            let compression = r.below(4) != 0;
            let key = (r.below(4) == 0).then_some([case as u8; 16]);
            let filter = match r.below(4) {
                0 => PacketFilter::all(),
                1 => PacketFilter::none(),
                _ => (0..8)
                    .filter(|_| r.below(2) == 0)
                    .fold(PacketFilter::none(), PacketFilter::with),
            };
            let mut wire = BytesMut::new();
            let frames = 1 + r.below(200);
            for _ in 0..frames {
                random_frame(&mut r, compression, false, &mut wire);
            }
            if r.below(2) == 0 {
                random_frame(&mut r, compression, true, &mut wire);
                random_frame(&mut r, compression, false, &mut wire);
            }
            if let Some(k) = &key {
                Cfb8Encryptor::new(k).encrypt(&mut wire);
            }
            let mut new = FrameDecoder::new();
            let mut old = FrameDecoder::new();
            for d in [&mut new, &mut old] {
                d.set_compression(if compression { 256 } else { -1 });
                d.set_filter(filter);
                d.set_limits(FrameLimits {
                    max_frame_len: 50_000,
                    ..FrameLimits::default()
                });
                if let Some(k) = &key {
                    d.enable_encryption(k);
                }
            }
            let detach = r.below(8) == 0;
            new.set_detach_frames(detach);
            old.set_detach_frames(detach);
            let max_piece = [3, 60, 1500, 20_000][r.below(4)];
            // Some callers keep the packets, so the buffer stays shared.
            let keep = r.below(2) == 0;
            let mut held = Vec::new();
            let mut rest = &wire[..];
            'stream: while !rest.is_empty() {
                let (piece, tail) = rest.split_at((1 + r.below(max_piece)).min(rest.len()));
                rest = tail;
                for d in [&mut new, &mut old] {
                    let buf = d.reserve_read();
                    let start = buf.len();
                    buf.extend_from_slice(piece);
                    d.commit(start);
                }
                loop {
                    let was_grown = new.grown;
                    let (a, b) = (new.next_packet(), old.reference_next_packet());
                    assert_eq!(format!("{a:?}"), format!("{b:?}"), "case {case}");
                    assert_eq!(new.stats, old.stats, "case {case}");
                    assert_eq!(new.buf, old.buf, "case {case}");
                    assert_eq!(
                        (new.grown, new.fitting),
                        (old.grown, old.fitting),
                        "case {case}"
                    );
                    assert_eq!(new.needed(), old.needed(), "case {case}");
                    shrunk += usize::from(was_grown && !new.grown);
                    match (a, b) {
                        (Ok(Some(a)), Ok(Some(b))) => {
                            kept += 1;
                            assert_eq!(a.body.is_unique(), b.body.is_unique(), "case {case}");
                            if keep {
                                held.push((a, b));
                            }
                        }
                        (Ok(None), _) => break,
                        (Err(e), _) => {
                            *errors.entry(e.to_string()).or_insert(0) += 1;
                            break 'stream;
                        }
                        _ => unreachable!(),
                    }
                }
            }
            for (a, b) in &held {
                assert_eq!(a, b, "case {case}: a kept packet changed");
            }
            in_place += new.in_place;
            general += new.stats.frames - new.in_place;
            dropped += new.stats.skipped - new.stats.skipped_compressed;
        }
        assert!(in_place > 15_000, "{in_place}");
        assert!(general > 1_500, "{general}");
        assert!(dropped > 8_000 && kept > 8_000, "{dropped} {kept}");
        assert!(shrunk > 15, "{shrunk}");
        assert!(errors.len() >= 8, "{errors:?}");
    }
}
