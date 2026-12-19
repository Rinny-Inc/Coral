use std::sync::Arc;

use bytes::{Buf, Bytes, BytesMut};
use coral_protocol::framing::{
    CompressionEnvelope, decompress_checked, validate_compression_envelope, validate_packet_length,
    validate_uncompressed_size,
};
use coral_protocol::limits::MAX_COMPRESSED_PACKET_SIZE;
use coral_protocol::reader::ReadError;
use coral_protocol::{CONTINUE_BIT, SEGMENT_BITS};
use flate2::{Compress, Compression, FlushCompress, Status};
use futures::SinkExt;
use tokio::net::TcpStream;
use tokio_util::codec::{Decoder, Encoder, Framed};

use crate::ServerContext;
use crate::codec::state::play::{self};
use crate::codec::state::preplay::PrePlayContext;
use crate::codec::state::{PlayerState, make_player_join, throttle};
use coral_protocol::encryption::Encryption;
use coral_protocol::packets::login::disconnect::{LoginDisconnect, PlayDisconnect};
use coral_protocol::packets::{Frame, PacketOut};
use coral_protocol::{
    packets::{PacketKey, PacketRegistry, handshake::EnumProtocol},
    reader::Reader,
    writer::Writer,
};

mod state;

pub struct Codec {
    pub registry: Arc<PacketRegistry>,
    pub pending_writes: u32,
    pub state: EnumProtocol,
    pub encryption: Option<Encryption>,
    compression_threshold: i32,
    decrypted_buf: BytesMut,
    encode_buf: Vec<u8>,
    compress_buf: Vec<u8>,
    compressor: Compress,
}

const MAX_VARINT_BYTES: usize = 5;

fn zlib_compress_into(state: &mut Compress, data: &[u8], out: &mut Vec<u8>) {
    state.reset();
    out.reserve(data.len() / 64 + 64);

    loop {
        if out.len() == out.capacity() {
            out.reserve(out.capacity().max(64));
        }
        let consumed = state.total_in() as usize;
        let status = state
            .compress_vec(&data[consumed..], out, FlushCompress::Finish)
            .expect("in-memory deflate cannot fail");
        if status == Status::StreamEnd {
            return;
        }
        if state.total_in() as usize == consumed {
            out.reserve(out.capacity().max(64));
        }
    }
}

fn put_varint(dst: &mut BytesMut, value: i32) -> usize {
    let mut buf = [0u8; MAX_VARINT_BYTES];
    let mut value = value as u32;
    let mut n = 0;
    loop {
        if value & !(SEGMENT_BITS as u32) == 0 {
            buf[n] = value as u8;
            n += 1;
            break;
        }
        buf[n] = ((value & SEGMENT_BITS as u32) as u8) | CONTINUE_BIT;
        n += 1;
        value >>= 7;
    }
    dst.extend_from_slice(&buf[..n]);
    n
}

fn varint_len(value: i32) -> usize {
    let mut value = value as u32;
    let mut n = 1;
    while value & !(SEGMENT_BITS as u32) != 0 {
        value >>= 7;
        n += 1;
    }
    n
}

impl Decoder for Codec {
    type Item = Frame;
    type Error = std::io::Error;

    fn decode(&mut self, src: &mut BytesMut) -> Result<Option<Self::Item>, Self::Error> {
        // decrypt any new incoming bytes into our persistent decrypted buffer
        if let Some(enc) = &mut self.encryption {
            if !src.is_empty() {
                let mut new_bytes = src.to_vec();
                enc.decrypt(&mut new_bytes);
                self.decrypted_buf.extend_from_slice(&new_bytes);
                src.clear();
            }
        } else {
            if !src.is_empty() {
                self.decrypted_buf.extend_from_slice(src);
                src.clear();
            }
        }

        if self.decrypted_buf.is_empty() {
            return Ok(None);
        }

        if self.decrypted_buf.len() > MAX_COMPRESSED_PACKET_SIZE {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "inbound buffer exceeded maximum packet size",
            ));
        }

        // parse length from decrypted buffer
        let mut reader = Reader::new(&self.decrypted_buf);
        let raw_length = reader.read_varint();

        match reader.error {
            Some(ReadError::UnexpectedEof) => return Ok(None),
            Some(ref e) => return Err(e.clone().into()),
            None => {}
        }

        let length_prefix_size = reader.position;
        let length = validate_packet_length(raw_length)?;

        if self.decrypted_buf.len() < length_prefix_size + length {
            return Ok(None);
        }

        self.decrypted_buf.advance(length_prefix_size);
        // `split_to` hands over an owned `BytesMut` so `freeze()` turns it into `Bytes` by transferring ownership:
        // no allocation, no copy
        let mut payload = self.decrypted_buf.split_to(length);

        let inner: Bytes = if self.compression_threshold >= 0 {
            let mut r = Reader::new(&payload);
            let data_length = r.read_varint();
            r.finish()?;
            let header_size = r.position;
            let threshold = self.compression_threshold as usize;

            match validate_compression_envelope(data_length, threshold)? {
                CompressionEnvelope::Uncompressed => {
                    validate_uncompressed_size(payload.len() - header_size, threshold)?;
                    payload.advance(header_size);
                    payload.freeze()
                }
                CompressionEnvelope::Compressed { uncompressed_size } => Bytes::from(
                    decompress_checked(&payload[header_size..], uncompressed_size)?,
                ),
            }
        } else {
            payload.freeze()
        };

        let mut bytes = inner;

        let id = {
            let mut inner_reader = Reader::new(&bytes);
            let id = inner_reader.read_varint();
            inner_reader.finish()?;
            bytes.advance(inner_reader.position);
            id
        };

        let key = PacketKey {
            state: self.state.clone(),
            id,
        };

        if self.registry.knows(&key) {
            return Ok(Some(Frame::new(id, bytes)));
        }

        if self.state == EnumProtocol::Play {
            tracing::warn!("Ignoring unknown Play packet ID; 0x{:02X} ({})", id, id);
            Ok(None)
        } else if self.state == EnumProtocol::Status {
            Ok(None)
        } else {
            Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("Unknown packet ID: {}", id),
            ))
        }
    }
}

impl<P: PacketOut> Encoder<P> for Codec {
    type Error = std::io::Error;

    fn encode(&mut self, item: P, dst: &mut BytesMut) -> Result<(), Self::Error> {
        self.pending_writes = self.pending_writes.saturating_add(1);
        let mut writer = Writer::with_buffer(std::mem::take(&mut self.encode_buf));
        item.encode(&mut writer)?;

        self.encode_buf = writer.into_data();

        let start = dst.len();
        let body = &self.encode_buf;

        if self.compression_threshold < 0 {
            dst.reserve(MAX_VARINT_BYTES + body.len());
            put_varint(dst, body.len() as i32);
            dst.extend_from_slice(body);
        } else if body.len() >= self.compression_threshold as usize {
            self.compress_buf.clear();
            let mut header = Writer::with_buffer(std::mem::take(&mut self.compress_buf));
            header.write_varint(body.len() as i32);
            self.compress_buf = header.into_data();
            zlib_compress_into(&mut self.compressor, body, &mut self.compress_buf);

            dst.reserve(MAX_VARINT_BYTES + self.compress_buf.len());
            put_varint(dst, self.compress_buf.len() as i32);
            dst.extend_from_slice(&self.compress_buf);
        } else {
            let payload_len = 1 + body.len();
            dst.reserve(varint_len(payload_len as i32) + payload_len);
            put_varint(dst, payload_len as i32);
            dst.extend_from_slice(&[0]);
            dst.extend_from_slice(body);
        }

        if let Some(enc) = &mut self.encryption {
            enc.encrypt(&mut dst[start..]);
        }
        Ok(())
    }
}

async fn send_packet<P: PacketOut + 'static>(framed: &mut Framed<TcpStream, Codec>, packet: P) {
    if let Err(e) = framed.feed(packet).await
        && !is_normal_disconnect(&e)
    {
        tracing::error!("Failed to cleanly buffer packet frame: {e}");
    }
}

async fn flush_packets(framed: &mut Framed<TcpStream, Codec>) {
    framed.codec_mut().pending_writes = 0;
    if let Err(e) = <Framed<TcpStream, Codec> as SinkExt<PlayDisconnect>>::flush(framed).await
        && is_normal_disconnect(&e)
    {
        tracing::error!("Failed to cleanly flush packet frames: {e}");
    }
}

pub async fn process(socket: TcpStream, ctx: ServerContext) {
    let codec = Codec {
        registry: ctx.packet_registry.clone(),
        pending_writes: 0,
        state: EnumProtocol::Handshaking,
        encryption: None,
        compression_threshold: -1,
        decrypted_buf: BytesMut::new(),
        encode_buf: Vec::new(),
        compress_buf: Vec::new(),
        compressor: Compress::new(Compression::default(), true),
    };
    let peer_ip = socket.peer_addr().ok();
    let mut framed = Framed::new(socket, codec);

    let Some((uuid, req)) = state::preplay::pre_play(
        &mut framed,
        PrePlayContext {
            player_registry: ctx.player_registry.clone(),
            config: ctx.config.clone(),
            server_icon: ctx.server_icon.clone(),
            banlist: ctx.banlist.clone(),
            whitelist: ctx.whitelist.clone(),
            ops: ctx.ops.clone(),
            private_key: ctx.private_key.clone(),
            public_key_der: ctx.public_key_der.clone(),
            channels: ctx.channels.clone(),
            bungee_adresses: Arc::new(ctx.config.bungee.addresses.clone()),
            connection_throttle: Arc::new(throttle::ConnectionThrottle::new(
                ctx.config.server.connection_throttle_ms,
            )),
        },
        peer_ip,
    )
    .await
    else {
        return;
    };

    let client_protocol = req.client_protocol;
    // uuid and name are known at this point
    let mut state = PlayerState::new(uuid, req.profile.username.clone(), &ctx.item_registry);

    make_player_join(
        &mut framed,
        &mut state,
        req,
        &ctx.player_registry,
        &ctx.item_registry,
        &ctx.channels.join_tx,
        &ctx.channels.chat_tx,
        &ctx.world,
        &ctx.tile_entities,
        &ctx.server_loaded_chunks,
        &ctx.entity_tracker,
        &ctx.config,
        &ctx.spawn_point,
        &ctx.world_dir,
        &ctx.scoreboard,
        &ctx.teams,
    )
    .await;

    play::play(&mut framed, &mut state, ctx, client_protocol).await;
}

async fn kick(framed: &mut Framed<TcpStream, Codec>, reason: &str) {
    match framed.codec().state {
        EnumProtocol::Login => {
            send_packet(framed, LoginDisconnect::new(reason)).await;
        }
        EnumProtocol::Play => {
            send_packet(framed, PlayDisconnect::new(reason)).await;
        }
        _ => return,
    }
    flush_packets(framed).await;
}

fn is_normal_disconnect(e: &std::io::Error) -> bool {
    matches!(
        e.kind(),
        std::io::ErrorKind::TimedOut
            | std::io::ErrorKind::ConnectionReset
            | std::io::ErrorKind::ConnectionAborted
            | std::io::ErrorKind::BrokenPipe
            | std::io::ErrorKind::UnexpectedEof
            | std::io::ErrorKind::InvalidData
    )
}

#[cfg(test)]
mod encode_tests {
    use coral_protocol::encryption::Encryption;

    use super::*;

    #[derive(Debug, Clone)]
    struct Blob {
        bytes: Vec<u8>,
    }

    impl Blob {
        fn repetitive(len: usize) -> Self {
            Self {
                bytes: vec![0xAB; len],
            }
        }

        fn varied(len: usize) -> Self {
            let mut state = 0x1234_5678u32;
            let bytes = (0..len)
                .map(|_| {
                    state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    (state >> 24) as u8
                })
                .collect();
            Self { bytes }
        }
    }

    impl PacketOut for Blob {
        fn encode(&self, writer: &mut Writer) -> std::io::Result<()> {
            writer.write_varint(self.bytes.len() as i32);
            writer.data.extend_from_slice(&self.bytes);
            Ok(())
        }
    }

    fn codec(compression_threshold: i32, encrypted: bool) -> Codec {
        Codec {
            registry: Arc::new(PacketRegistry::new()),
            pending_writes: 0,
            state: EnumProtocol::Play,
            encryption: encrypted.then(|| Encryption::new(&[7u8; 16])),
            compression_threshold,
            decrypted_buf: BytesMut::new(),
            encode_buf: Vec::new(),
            compress_buf: Vec::new(),
            compressor: Compress::new(Compression::default(), true),
        }
    }

    fn oracle_frame(
        packet: &Blob,
        compression_threshold: i32,
        encryption: &mut Option<Encryption>,
    ) -> Vec<u8> {
        fn zlib_compress(data: &[u8]) -> Vec<u8> {
            use flate2::write::ZlibEncoder;
            use std::io::Write;
            let mut encoder = ZlibEncoder::new(Vec::new(), Default::default());
            encoder.write_all(data).unwrap();
            encoder.finish().unwrap()
        }

        let mut writer = Writer::new();
        packet.encode(&mut writer).unwrap();
        let data = writer.data;

        let body = if compression_threshold >= 0 {
            if data.len() >= compression_threshold as usize {
                let compressed = zlib_compress(&data);
                let mut w = Writer::new();
                w.write_varint(data.len() as i32);
                w.data.extend_from_slice(&compressed);
                w.data
            } else {
                let mut w = Writer::new();
                w.write_varint(0);
                w.data.extend_from_slice(&data);
                w.data
            }
        } else {
            data
        };

        let mut length_writer = Writer::new();
        length_writer.write_varint(body.len() as i32);
        let mut frame = length_writer.data;
        frame.extend_from_slice(&body);

        if let Some(enc) = encryption {
            enc.encrypt(&mut frame);
        }
        frame
    }

    /// Sizes that straddle every boundary
    fn sizes() -> Vec<usize> {
        vec![
            0, 1, 2, 125, 126, 127, 128, 129, 255, 256, 257, 1000, 16383, 16384,
        ]
    }

    fn check(compression_threshold: i32, encrypted: bool) {
        let mut codec = codec(compression_threshold, encrypted);
        let mut oracle_enc = encrypted.then(|| Encryption::new(&[7u8; 16]));
        let mut dst = BytesMut::new();
        let mut expected: Vec<u8> = Vec::new();

        for size in sizes() {
            for packet in [Blob::repetitive(size), Blob::varied(size)] {
                expected.extend_from_slice(&oracle_frame(
                    &packet,
                    compression_threshold,
                    &mut oracle_enc,
                ));
                codec.encode(packet, &mut dst).unwrap();
            }
        }

        assert_eq!(
            dst.len(),
            expected.len(),
            "stream length differs (threshold {compression_threshold}, encrypted {encrypted})"
        );
        assert_eq!(
            &dst[..],
            &expected[..],
            "stream differs (threshold {compression_threshold}, encrypted {encrypted})"
        );
    }

    #[test]
    fn it_frames_exactly_as_before_with_compression_off() {
        check(-1, false);
    }

    #[test]
    fn it_frames_exactly_as_before_below_and_above_the_threshold() {
        check(256, false);
    }

    #[test]
    fn it_frames_exactly_as_before_when_everything_compresses() {
        check(0, false);
    }

    #[test]
    fn it_frames_exactly_as_before_under_encryption() {
        check(-1, true);
        check(256, true);
    }

    #[test]
    fn the_scratch_buffers_are_reused_rather_than_regrown() {
        let mut codec = codec(256, false);
        let mut dst = BytesMut::new();

        codec.encode(Blob::varied(4096), &mut dst).unwrap();
        let (body_cap, compressed_cap) =
            (codec.encode_buf.capacity(), codec.compress_buf.capacity());
        assert!(body_cap >= 4096, "the body buffer did not grow");

        for _ in 0..50 {
            codec.encode(Blob::varied(4096), &mut dst).unwrap();
        }

        assert_eq!(codec.encode_buf.capacity(), body_cap, "body buffer regrew");
        assert_eq!(
            codec.compress_buf.capacity(),
            compressed_cap,
            "compression buffer regrew"
        );
    }
}

#[cfg(test)]
mod chunk_visibility_tests {
    use coral_server::items::ItemRegistry;
    use uuid::Uuid;

    use super::*;

    fn state_with(chunks: &[(i32, i32)]) -> PlayerState {
        let registry = ItemRegistry::new();
        let mut state = PlayerState::new(Uuid::nil(), "tester".to_string(), &registry);
        state.loaded_chunks = chunks.iter().copied().collect();
        state
    }

    #[test]
    fn a_position_inside_a_loaded_chunk_is_visible() {
        let state = state_with(&[(0, 0)]);
        for (x, z) in [(0, 0), (15, 15), (7, 3)] {
            assert!(state.has_chunk_at(x, z), "({x}, {z}) should be visible");
        }
    }

    #[test]
    fn a_position_outside_every_loaded_chunk_is_not() {
        let state = state_with(&[(0, 0)]);
        for (x, z) in [(16, 0), (0, 16), (-1, 0), (0, -1), (1000, 1000)] {
            assert!(!state.has_chunk_at(x, z), "({x}, {z}) should be hidden");
        }
    }

    #[test]
    fn negative_coordinates_map_to_the_chunk_below_zero() {
        let state = state_with(&[(-1, -1)]);
        assert!(state.has_chunk_at(-1, -1));
        assert!(state.has_chunk_at(-16, -16));
        assert!(!state.has_chunk_at(0, 0));
        assert!(!state.has_chunk_at(-17, -17));
    }

    #[test]
    fn a_client_with_nothing_loaded_sees_nothing() {
        let state = state_with(&[]);
        assert!(!state.has_chunk_at(0, 0));
        assert!(!state.has_chunk_at_pos(0.5, 0.5));
    }

    #[test]
    fn float_positions_floor_rather_than_truncate() {
        let state = state_with(&[(-1, -1)]);
        assert!(state.has_chunk_at_pos(-0.5, -0.5));
        assert!(!state.has_chunk_at_pos(0.5, 0.5));
    }

    #[test]
    fn a_position_on_a_chunk_border_belongs_to_the_higher_chunk() {
        let state = state_with(&[(1, 1)]);
        assert!(state.has_chunk_at_pos(16.0, 16.0));
        assert!(!state.has_chunk_at_pos(15.999, 15.999));
    }
}

#[cfg(test)]
mod decode_tests {
    use coral_protocol::packets::play::chat::ChatMessage;
    use coral_protocol::packets::play::keepalive::KeepAlive;
    use flate2::{Compression as FlateCompression, write::ZlibEncoder};
    use std::io::Write as _;

    use super::*;

    fn codec(compression_threshold: i32) -> Codec {
        Codec {
            registry: Arc::new(PacketRegistry::new()),
            pending_writes: 0,
            state: EnumProtocol::Play,
            encryption: None,
            compression_threshold,
            decrypted_buf: BytesMut::new(),
            encode_buf: Vec::new(),
            compress_buf: Vec::new(),
            compressor: Compress::new(Compression::default(), true),
        }
    }

    fn varint(value: i32, out: &mut Vec<u8>) {
        let mut v = value as u32;
        loop {
            if v & !0x7F == 0 {
                out.push(v as u8);
                return;
            }
            out.push((v & 0x7F) as u8 | 0x80);
            v >>= 7;
        }
    }

    fn body(id: i32, payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        varint(id, &mut out);
        out.extend_from_slice(payload);
        out
    }

    fn varint_payload(value: i32) -> Vec<u8> {
        let mut out = Vec::new();
        varint(value, &mut out);
        out
    }

    fn string_payload(text: &str) -> Vec<u8> {
        let mut out = Vec::new();
        varint(text.len() as i32, &mut out);
        out.extend_from_slice(text.as_bytes());
        out
    }

    fn frame(body: &[u8], compression_threshold: i32) -> Vec<u8> {
        let mut framed = Vec::new();
        if compression_threshold < 0 {
            varint(body.len() as i32, &mut framed);
            framed.extend_from_slice(body);
            return framed;
        }

        let mut envelope = Vec::new();
        if body.len() >= compression_threshold as usize {
            varint(body.len() as i32, &mut envelope);
            let mut encoder = ZlibEncoder::new(Vec::new(), FlateCompression::default());
            encoder.write_all(body).unwrap();
            envelope.extend_from_slice(&encoder.finish().unwrap());
        } else {
            varint(0, &mut envelope);
            envelope.extend_from_slice(body);
        }
        varint(envelope.len() as i32, &mut framed);
        framed.extend_from_slice(&envelope);
        framed
    }

    fn decode_one(codec: &mut Codec, bytes: &[u8]) -> Frame {
        let mut buf = BytesMut::from(bytes);
        codec
            .decode(&mut buf)
            .expect("decode should not error")
            .expect("a whole frame should yield a packet")
    }

    #[test]
    fn a_packet_survives_with_compression_off() {
        let mut codec = codec(-1);
        let bytes = frame(&body(0x00, &varint_payload(7)), -1);

        let frame = decode_one(&mut codec, &bytes);
        assert!(frame.is::<KeepAlive>());
        let ka: KeepAlive = frame.decode().expect("should decode as KeepAlive");
        assert_eq!(ka.id, 7);
    }

    #[test]
    fn a_packet_below_the_threshold_survives_the_uncompressed_envelope() {
        let threshold = 256;
        let mut codec = codec(threshold);
        let bytes = frame(&body(0x00, &varint_payload(9)), threshold);

        let frame = decode_one(&mut codec, &bytes);
        assert!(
            frame.is::<KeepAlive>(),
            "the envelope header was not advanced past, so the id was misread"
        );
        let ka: KeepAlive = frame.decode().expect("should decode as KeepAlive");
        assert_eq!(ka.id, 9);
    }

    #[test]
    fn a_packet_above_the_threshold_survives_decompression() {
        let threshold = 16;
        let mut codec = codec(threshold);
        let message = "x".repeat(400);
        let bytes = frame(&body(0x01, &string_payload(&message)), threshold);

        let frame = decode_one(&mut codec, &bytes);
        assert!(frame.is::<ChatMessage>());
        let chat: ChatMessage = frame.decode().expect("should decode as ChatMessage");
        assert_eq!(chat.message, message);
    }

    #[test]
    fn both_envelope_branches_agree_on_the_same_body() {
        let threshold = 64;
        let short = "hello";
        let long = "y".repeat(300);

        for message in [short.to_string(), long] {
            let body = body(0x01, &string_payload(&message));
            let compressed_path = body.len() >= threshold as usize;

            let mut codec = codec(threshold);
            let via_envelope = decode_one(&mut codec, &frame(&body, threshold));

            let mut plain = self::codec(-1);
            let via_plain = decode_one(&mut plain, &frame(&body, -1));

            let a: ChatMessage = via_envelope.decode().expect("envelope path");
            let b: ChatMessage = via_plain.decode().expect("plain path");
            assert_eq!(
                a.message,
                b.message,
                "paths disagreed (compressed={compressed_path}) for a {} byte body",
                body.len()
            );
            assert_eq!(a.message, message);
        }
    }

    #[test]
    fn two_frames_in_one_read_both_decode() {
        let mut codec = codec(-1);
        let mut bytes = frame(&body(0x00, &varint_payload(1)), -1);
        bytes.extend_from_slice(&frame(&body(0x00, &varint_payload(2)), -1));

        let mut buf = BytesMut::from(bytes.as_slice());
        let first = codec.decode(&mut buf).unwrap().expect("first packet");
        let second = codec.decode(&mut buf).unwrap().expect("second packet");

        assert_eq!(first.decode::<KeepAlive>().unwrap().id, 1);
        assert_eq!(second.decode::<KeepAlive>().unwrap().id, 2);
    }

    #[test]
    fn a_partial_frame_yields_nothing_and_waits() {
        let mut codec = codec(-1);
        let bytes = frame(&body(0x00, &varint_payload(5)), -1);

        let mut buf = BytesMut::from(&bytes[..bytes.len() - 2]);
        assert!(
            codec.decode(&mut buf).unwrap().is_none(),
            "an incomplete frame must not decode"
        );

        let mut rest = BytesMut::from(&bytes[bytes.len() - 2..]);
        let packet = codec
            .decode(&mut rest)
            .unwrap()
            .expect("the frame completes once the rest arrives");
        assert_eq!(packet.decode::<KeepAlive>().unwrap().id, 5);
    }
}
