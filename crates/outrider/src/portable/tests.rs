use super::msgpack::{MAX_NESTING, skip};
use super::*;
use alloc::vec;

#[derive(serde::Deserialize)]
struct OracleCapture {
    destination: String,
    source: String,
    message_id: String,
    signature: String,
    packed: String,
}

fn array<const N: usize>(hex_value: &str) -> [u8; N] {
    hex::decode(hex_value).unwrap().try_into().unwrap()
}

fn oracle() -> OracleCapture {
    serde_json::from_str(include_str!("../../tests/fixtures/lxmf_message.json")).unwrap()
}

#[cfg(feature = "codec")]
#[test]
fn the_oracle_capture_decodes_to_the_same_facts() {
    let oracle = oracle();
    let packed = hex::decode(&oracle.packed).unwrap();
    let mine = decode(&packed).unwrap();
    let theirs = crate::codec::decode(&packed).unwrap();

    assert_eq!(mine.destination, array(&oracle.destination));
    assert_eq!(mine.source, array(&oracle.source));
    assert_eq!(mine.signature, array(&oracle.signature));
    assert_eq!(mine.message_id, array::<32>(&oracle.message_id));
    assert_eq!(mine.payload.timestamp, 1_753_603_200.5);
    assert_eq!(mine.payload.title, b"TITLE");
    assert_eq!(mine.payload.content, b"BODY");
    assert_eq!(
        mine.payload.fields,
        vec![0x81, 0x07, 0xc4, 0x04, b'm', b'e', b't', b'a']
    );

    assert_eq!(mine.message_id, theirs.message_id);
    assert_eq!(mine.signing_bytes(), theirs.signing_bytes());
}

#[test]
fn re_encoding_the_oracle_payload_reproduces_its_exact_bytes() {
    let oracle = oracle();
    let packed = hex::decode(&oracle.packed).unwrap();
    let decoded = decode(&packed).unwrap();

    let re_encoded = encode_payload(&decoded.payload, false).unwrap();
    assert_eq!(
        re_encoded,
        &packed[HEADER_LEN..],
        "a decoded payload must re-encode to the bytes it came from",
    );
}

#[cfg(feature = "codec")]
#[test]
fn the_two_codecs_agree_across_the_binary_length_boundary() {
    for len in [0_usize, 1, 31, 254, 255, 256, 257, 1000] {
        let content = vec![0xab_u8; len];
        let payload = crate::codec::LxmfPayload::text(1_753_603_200.5, b"t", content.clone());
        let prepared = crate::codec::prepare([9; 16], [8; 16], &payload).unwrap();
        let packed = prepared.finish([7; 64]);

        let mine = decode(&packed).unwrap();
        let theirs = crate::codec::decode(&packed).unwrap();
        assert_eq!(mine.message_id, theirs.message_id, "len {len}");
        assert_eq!(mine.signing_bytes(), theirs.signing_bytes(), "len {len}");
        assert_eq!(mine.payload.content, content, "len {len}");
        assert_eq!(
            encode_payload(&mine.payload, false).unwrap(),
            &packed[HEADER_LEN..],
            "len {len}: re-encode must be byte-exact",
        );
    }
}

#[test]
fn a_stamp_does_not_change_the_message_id() {
    let mut payload = Payload::text(1_753_603_200.5, b"title", b"body");
    let unstamped = encode_payload(&payload, false).unwrap();
    let id = message_id([1; 16], [2; 16], &unstamped);

    payload.stamp = Some(vec![3; 16]);
    let stamped = encode_payload(&payload, true).unwrap();
    let mut packed = Vec::new();
    packed.extend_from_slice(&[1_u8; 16]);
    packed.extend_from_slice(&[2_u8; 16]);
    packed.extend_from_slice(&[4_u8; 64]);
    packed.extend_from_slice(&stamped);

    let decoded = decode(&packed).unwrap();
    assert_eq!(decoded.message_id, id);
    assert_eq!(decoded.payload.stamp, Some(vec![3; 16]));
}

#[test]
fn the_skipper_measures_every_value_shape() {
    let cases: Vec<Vec<u8>> = vec![
        vec![0xc0],
        vec![0xc2],
        vec![0x07],
        vec![0xff],
        vec![0xcc, 0x80],
        vec![0xcd, 0x01, 0x02],
        vec![0xce, 1, 2, 3, 4],
        vec![0xcf, 1, 2, 3, 4, 5, 6, 7, 8],
        vec![0xca, 1, 2, 3, 4],
        vec![0xcb, 1, 2, 3, 4, 5, 6, 7, 8],
        vec![0xa3, b'a', b'b', b'c'],
        vec![0xd9, 2, b'h', b'i'],
        vec![0xc4, 2, 1, 2],
        vec![0xc5, 0, 2, 1, 2],
        vec![0x80],
        vec![0x81, 0x07, 0xc4, 0x01, 0x09],
        vec![0x92, 0x01, 0x02],
        vec![0x81, 0x01, 0x92, 0x01, 0x81, 0x02, 0x03],
        vec![0xd4, 0x00, 0x01],
        vec![0xc7, 0x02, 0x00, 0x01, 0x02],
    ];
    for case in cases {
        let mut at = 0;
        skip(&case, &mut at).unwrap_or_else(|error| panic!("{case:02x?}: {error}"));
        assert_eq!(at, case.len(), "{case:02x?} was mis-measured");
    }

    let mut at = 0;
    assert!(skip(&[0xc4, 40, 1, 2], &mut at).is_err());
}

#[test]
fn deep_nesting_is_refused_rather_than_recursed() {
    let mut shallow = alloc::vec![0x91_u8; MAX_NESTING as usize - 2];
    shallow.push(0xc0);
    let mut at = 0;
    assert!(
        skip(&shallow, &mut at).is_ok(),
        "ordinary nesting still parses"
    );

    let mut deep = alloc::vec![0x91_u8; 400];
    deep.push(0xc0);
    let mut at = 0;
    assert_eq!(
        skip(&deep, &mut at),
        Err(CodecError::MalformedMessagePack),
        "a nest deeper than the limit is refused, not followed",
    );
}

#[test]
fn an_absurd_map_count_is_refused() {
    let mut bytes = alloc::vec![0xdf_u8];
    bytes.extend_from_slice(&u32::MAX.to_be_bytes());
    let mut at = 0;
    assert_eq!(
        skip(&bytes, &mut at),
        Err(CodecError::MalformedMessagePack),
        "four billion entries in five bytes is refused, not attempted",
    );
}

#[test]
fn malformed_messages_are_refused() {
    assert_eq!(decode(&[0; 95]), Err(CodecError::TruncatedHeader));
    let oracle = oracle();
    let mut trailing = hex::decode(&oracle.packed).unwrap();
    trailing.push(0);
    assert_eq!(decode(&trailing), Err(CodecError::MalformedMessagePack));
    let mut payload = Payload::text(1.0, b"t", b"b");
    payload.fields = vec![0x92, 0x01, 0x02];
    assert_eq!(
        encode_payload(&payload, false),
        Err(CodecError::InvalidFields)
    );
}

fn packed(payload: &[u8]) -> Vec<u8> {
    let mut packed = [[1_u8; 16].as_slice(), &[2; 16], &[4; 64]].concat();
    packed.extend_from_slice(payload);
    packed
}

fn id_over(hashed: &[u8]) -> [u8; 32] {
    message_id([1; 16], [2; 16], hashed)
}

#[test]
fn string_typed_text_parts_are_read_and_written_back() {
    let payload = [
        &[0x94, 0xcb][..],
        &1.5_f64.to_be_bytes(),
        &[0xa2, b'H', b'i', 0xa4, b'B', b'o', b'd', b'y', 0x80],
    ]
    .concat();
    let bytes = packed(&payload);
    let mine = decode(&bytes).unwrap();
    assert_eq!(mine.payload.title, b"Hi");
    assert_eq!(mine.payload.content, b"Body");
    assert_eq!(
        mine.payload.str_parts,
        StrParts {
            title: true,
            content: true
        }
    );
    assert_eq!(mine.message_id, id_over(&payload));
    assert_eq!(encode_payload(&mine.payload, false).unwrap(), payload);

    #[cfg(feature = "codec")]
    {
        let theirs = crate::codec::decode(&bytes).unwrap();
        assert_eq!(theirs.message_id, mine.message_id);
        assert_eq!(theirs.payload.str_parts, mine.payload.str_parts);
        let prepared = crate::codec::prepare([1; 16], [2; 16], &theirs.payload).unwrap();
        assert_eq!(prepared.finish([4; 64]), bytes);
    }

    let mut invalid = payload.clone();
    invalid[11] = 0xff;
    assert_eq!(decode(&packed(&invalid)), Err(CodecError::InvalidTextParts));
    let mut flagged = Payload::text(1.0, [0xff], b"");
    flagged.str_parts.title = true;
    assert_eq!(
        encode_payload(&flagged, false),
        Err(CodecError::InvalidTextParts)
    );
}

#[test]
fn a_stamped_payload_is_hashed_over_its_body_as_received() {
    let body = [
        &[0xcb][..],
        &1.5_f64.to_be_bytes(),
        &[0xc5, 0x00, 0x02, b'H', b'i', 0xc4, 0x00, 0x80],
    ]
    .concat();
    let stamp = [0xc4, 0x02, 0xaa, 0xbb];
    let hashed = [&[0x94][..], &body].concat();
    for header in [&[0x95][..], &[0xdc, 0x00, 0x05]] {
        let bytes = packed(&[header, &body, &stamp].concat());
        let mine = decode(&bytes).unwrap();
        assert_eq!(mine.message_id, id_over(&hashed), "header {header:02x?}");
        assert_eq!(mine.payload.stamp.as_deref(), Some(&[0xaa, 0xbb][..]));
        #[cfg(feature = "codec")]
        {
            let theirs = crate::codec::decode(&bytes).unwrap();
            assert_eq!(theirs.message_id, mine.message_id);
            assert_eq!(theirs.signing_bytes(), mine.signing_bytes());
        }
    }
}

#[test]
fn more_than_five_elements_are_refused() {
    let payload = [
        &[0x96, 0xcb][..],
        &1.5_f64.to_be_bytes(),
        &[0xc4, 0x00, 0xc4, 0x00, 0x80, 0xc4, 0x00, 0xc0],
    ]
    .concat();
    let bytes = packed(&payload);
    assert_eq!(decode(&bytes), Err(CodecError::InvalidPayloadShape));
    #[cfg(feature = "codec")]
    assert_eq!(
        crate::codec::decode(&bytes),
        Err(CodecError::InvalidPayloadShape)
    );
}
