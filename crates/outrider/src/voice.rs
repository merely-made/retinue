use pipit::{ClipHeader, Codec};
use rmpv::Value;

use crate::codec::LxmfPayload;

pub const DEFAULT_MAX_CLIP_BYTES: usize = 256 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FieldKey(pub u64);

impl FieldKey {
    pub const AUDIO: Self = Self(crate::fields::AUDIO as u64);
}

pub const AM_CUSTOM: u8 = crate::fields::audio::CUSTOM;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClipInfo {
    pub codec: Codec,
    pub sample_rate: u32,
    pub duration_ms: u32,
    pub bytes: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum VoiceError {
    #[error("not a pipit clip")]
    NotAClip,
    #[error("clip header declares {declared} bytes but {actual} are present")]
    Truncated { declared: usize, actual: usize },
    #[error("clip is {bytes} bytes, over the {limit} byte limit")]
    TooLarge { bytes: usize, limit: usize },
    #[error("message fields are not a map")]
    FieldsNotAMap,
}

pub fn describe(clip: &[u8]) -> Result<ClipInfo, VoiceError> {
    let header = ClipHeader::parse(clip).map_err(|_| VoiceError::NotAClip)?;
    let declared = header.encoded_len();
    if clip.len() < declared {
        return Err(VoiceError::Truncated {
            declared,
            actual: clip.len(),
        });
    }
    Ok(ClipInfo {
        codec: header.codec,
        sample_rate: header.sample_rate,
        duration_ms: header.duration_ms(),
        bytes: declared,
    })
}

pub fn attach(
    payload: &mut LxmfPayload,
    key: FieldKey,
    clip: &[u8],
) -> Result<ClipInfo, VoiceError> {
    attach_bounded(payload, key, clip, DEFAULT_MAX_CLIP_BYTES)
}

pub fn attach_bounded(
    payload: &mut LxmfPayload,
    key: FieldKey,
    clip: &[u8],
    max_clip_bytes: usize,
) -> Result<ClipInfo, VoiceError> {
    let info = describe(clip)?;
    if info.bytes > max_clip_bytes {
        return Err(VoiceError::TooLarge {
            bytes: info.bytes,
            limit: max_clip_bytes,
        });
    }
    let Value::Map(entries) = &mut payload.fields else {
        return Err(VoiceError::FieldsNotAMap);
    };
    let carried = Value::Array(vec![
        Value::from(AM_CUSTOM),
        Value::Binary(clip[..info.bytes].to_vec()),
    ]);
    match entries.iter_mut().find(|(k, _)| key_of(k) == Some(key)) {
        Some((_, slot)) => *slot = carried,
        None => entries.push((Value::from(key.0), carried)),
    }
    Ok(info)
}

pub fn audio_at(payload: &LxmfPayload, key: FieldKey) -> Option<(u8, &[u8])> {
    let Value::Map(entries) = &payload.fields else {
        return None;
    };
    let (_, value) = entries.iter().find(|(k, _)| key_of(k) == Some(key))?;
    audio_value(value)
}

fn audio_value(value: &Value) -> Option<(u8, &[u8])> {
    match value {
        Value::Array(items) if items.len() == 2 => {
            let mode = u8::try_from(items[0].as_u64()?).ok()?;
            Some((mode, items[1].as_slice()?))
        }
        other => Some((AM_CUSTOM, other.as_slice()?)),
    }
}

pub fn clip_at(payload: &LxmfPayload, key: FieldKey) -> Option<(&[u8], ClipInfo)> {
    let (_, bytes) = audio_at(payload, key)?;
    let info = describe(bytes).ok()?;
    Some((&bytes[..info.bytes], info))
}

pub fn find_clip(payload: &LxmfPayload) -> Option<(FieldKey, &[u8], ClipInfo)> {
    let Value::Map(entries) = &payload.fields else {
        return None;
    };
    entries.iter().find_map(|(k, v)| {
        let key = key_of(k)?;
        let (_, bytes) = audio_value(v)?;
        let info = describe(bytes).ok()?;
        Some((key, &bytes[..info.bytes], info))
    })
}

pub fn detach(payload: &mut LxmfPayload, key: FieldKey) -> bool {
    let Value::Map(entries) = &mut payload.fields else {
        return false;
    };
    let before = entries.len();
    entries.retain(|(k, _)| key_of(k) != Some(key));
    entries.len() != before
}

fn key_of(value: &Value) -> Option<FieldKey> {
    value.as_u64().map(FieldKey)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::{decode, prepare};

    fn clip() -> Vec<u8> {
        let pcm: Vec<i16> = (0..8_000)
            .map(|i| {
                let t = i as f32 / 8000.0;
                let v = (t * 180.0 * core::f32::consts::TAU).sin() * 0.6
                    + (t * 400.0 * core::f32::consts::TAU).sin() * 0.2;
                (v * 8000.0) as i16
            })
            .collect();
        pipit::encode_clip(&pcm, pipit::ClipParams::lpc10()).unwrap()
    }

    fn payload() -> LxmfPayload {
        LxmfPayload::text(1_753_603_200.5, b"voice", b"")
    }

    #[test]
    fn a_clip_describes_itself_without_being_decoded() {
        let info = describe(&clip()).unwrap();
        assert_eq!(info.codec, pipit::Codec::Lpc10);
        assert_eq!(info.sample_rate, 8_000);
        assert_eq!(info.duration_ms, 1_000);
        assert_eq!(info.bytes, 333);
    }

    #[test]
    fn attach_and_recover_by_key() {
        let clip = clip();
        let mut payload = payload();
        let info = attach(&mut payload, FieldKey(7), &clip).unwrap();

        let (recovered, recovered_info) = clip_at(&payload, FieldKey(7)).unwrap();
        assert_eq!(recovered, &clip[..]);
        assert_eq!(recovered_info, info);
        assert!(clip_at(&payload, FieldKey(8)).is_none());
    }

    #[test]
    fn a_clip_is_found_without_agreeing_a_field_number() {
        let clip = clip();
        let mut payload = payload();
        attach(&mut payload, FieldKey(1234), &clip).unwrap();

        let (key, found, info) = find_clip(&payload).unwrap();
        assert_eq!(key, FieldKey(1234));
        assert_eq!(found, &clip[..]);
        assert_eq!(info.duration_ms, 1_000);
    }

    #[test]
    fn other_fields_are_stepped_over_not_refused() {
        let clip = clip();
        let mut payload = payload();
        if let Value::Map(entries) = &mut payload.fields {
            entries.push((Value::from(2u64), Value::Binary(b"telemetry".to_vec())));
            entries.push((Value::from(3u64), Value::from("a string")));
        }
        attach(&mut payload, FieldKey(9), &clip).unwrap();

        let (key, _, _) = find_clip(&payload).unwrap();
        assert_eq!(key, FieldKey(9), "the non-clip fields must not match");
    }

    #[test]
    fn a_clip_survives_the_message_codec() {
        let clip = clip();
        let mut payload = payload();
        attach(&mut payload, FieldKey(7), &clip).unwrap();

        let prepared = prepare([1; 16], [2; 16], &payload).unwrap();
        let decoded = decode(&prepared.finish([4; 64])).unwrap();

        let (recovered, info) = clip_at(&decoded.payload, FieldKey(7)).unwrap();
        assert_eq!(recovered, &clip[..], "clip must round-trip unchanged");
        assert_eq!(info.duration_ms, 1_000);
    }

    #[test]
    fn a_decoded_clip_still_renders_speech() {
        let clip = clip();
        let mut payload = payload();
        attach(&mut payload, FieldKey(7), &clip).unwrap();
        let prepared = prepare([1; 16], [2; 16], &payload).unwrap();
        let decoded = decode(&prepared.finish([4; 64])).unwrap();

        let (bytes, _) = clip_at(&decoded.payload, FieldKey(7)).unwrap();
        let (header, pcm) = pipit::decode_clip(bytes).unwrap();
        assert_eq!(header.sample_rate, 8_000);
        assert_eq!(pcm.len(), 8_000);
        let energy: f64 = pcm.iter().map(|s| (*s as f64) * (*s as f64)).sum();
        assert!(
            (energy / pcm.len() as f64).sqrt() > 100.0,
            "silence came back"
        );
    }

    #[test]
    fn a_half_rate_clip_carries_and_identifies_itself() {
        let pcm: Vec<i16> = (0..8_000)
            .map(|i| {
                let t = i as f32 / 8000.0;
                ((t * 180.0 * core::f32::consts::TAU).sin() * 7000.0) as i16
            })
            .collect();
        let clip = pipit::encode_clip(&pcm, pipit::ClipParams::lpc10_half()).unwrap();

        let mut payload = payload();
        let info = attach(&mut payload, FieldKey(7), &clip).unwrap();
        assert_eq!(info.codec, pipit::Codec::Lpc10Half);
        assert_eq!(info.duration_ms, 1_000);

        let prepared = prepare([1; 16], [2; 16], &payload).unwrap();
        let decoded = decode(&prepared.finish([4; 64])).unwrap();
        let (found_key, bytes, found) = find_clip(&decoded.payload).unwrap();
        assert_eq!(found_key, FieldKey(7));
        assert_eq!(found.codec, pipit::Codec::Lpc10Half);

        let (_, out) = pipit::decode_clip(bytes).unwrap();
        assert_eq!(out.len(), pcm.len());

        let full = pipit::encode_clip(&pcm, pipit::ClipParams::lpc10()).unwrap();
        assert!(
            clip.len() < full.len() * 7 / 10,
            "{} vs {}",
            clip.len(),
            full.len()
        );
    }

    #[test]
    fn a_clip_travels_in_the_stock_audio_shape() {
        let clip = clip();
        let mut payload = payload();
        attach(&mut payload, FieldKey::AUDIO, &clip).unwrap();

        let Value::Map(entries) = &payload.fields else {
            unreachable!()
        };
        let (key, value) = entries
            .iter()
            .find(|(k, _)| key_of(k) == Some(FieldKey::AUDIO))
            .unwrap();
        assert_eq!(key.as_u64(), Some(7));
        let Value::Array(items) = value else {
            panic!("audio must be a two-element list, got {value:?}")
        };
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].as_u64(), Some(AM_CUSTOM as u64));
        assert_eq!(items[1].as_slice(), Some(&clip[..]));
    }

    #[test]
    fn a_stock_codec2_message_is_seen_but_not_claimed() {
        let mut payload = payload();
        if let Value::Map(entries) = &mut payload.fields {
            entries.push((
                Value::from(7u64),
                Value::Array(vec![Value::from(8u8), Value::Binary(vec![0xAB; 64])]),
            ));
        }

        let (mode, bytes) = audio_at(&payload, FieldKey::AUDIO).unwrap();
        assert_eq!(mode, 8, "the codec2 mode is readable");
        assert_eq!(bytes.len(), 64);

        assert!(
            find_clip(&payload).is_none(),
            "a codec we cannot decode must not be taken for one we can"
        );
        assert!(clip_at(&payload, FieldKey::AUDIO).is_none());
    }

    #[test]
    fn a_bare_binary_is_still_readable() {
        let clip = clip();
        let mut payload = payload();
        if let Value::Map(entries) = &mut payload.fields {
            entries.push((Value::from(7u64), Value::Binary(clip.clone())));
        }
        let (recovered, _) = clip_at(&payload, FieldKey::AUDIO).unwrap();
        assert_eq!(recovered, &clip[..]);
    }

    #[test]
    fn replacing_a_clip_does_not_duplicate_the_field() {
        let mut payload = payload();
        attach(&mut payload, FieldKey(7), &clip()).unwrap();
        attach(&mut payload, FieldKey(7), &clip()).unwrap();
        let Value::Map(entries) = &payload.fields else {
            unreachable!()
        };
        assert_eq!(
            entries
                .iter()
                .filter(|(k, _)| key_of(k) == Some(FieldKey(7)))
                .count(),
            1
        );
        assert!(detach(&mut payload, FieldKey(7)));
        assert!(!detach(&mut payload, FieldKey(7)));
        assert!(find_clip(&payload).is_none());
    }

    #[test]
    fn malformed_clips_never_reach_the_wire() {
        let mut payload = payload();
        assert_eq!(
            attach(&mut payload, FieldKey(7), b"not audio at all"),
            Err(VoiceError::NotAClip)
        );

        let clip = clip();
        let truncated = &clip[..clip.len() - 40];
        assert!(matches!(
            attach(&mut payload, FieldKey(7), truncated),
            Err(VoiceError::Truncated { .. })
        ));

        assert!(matches!(
            attach_bounded(&mut payload, FieldKey(7), &clip, 100),
            Err(VoiceError::TooLarge {
                bytes: 333,
                limit: 100
            })
        ));

        assert!(find_clip(&payload).is_none());
    }

    #[test]
    fn trailing_slack_is_not_carried() {
        let mut clip = clip();
        let real_len = clip.len();
        clip.extend_from_slice(&[0xAB; 64]);
        let mut payload = payload();
        let info = attach(&mut payload, FieldKey(7), &clip).unwrap();
        assert_eq!(info.bytes, real_len);
        let (carried, _) = clip_at(&payload, FieldKey(7)).unwrap();
        assert_eq!(carried.len(), real_len);
    }

    #[test]
    fn a_hostile_field_is_not_mistaken_for_a_clip() {
        let mut payload = payload();
        if let Value::Map(entries) = &mut payload.fields {
            entries.push((Value::from(5u64), Value::Binary(b"PIPIT".to_vec())));
            let mut lying = b"PIPIT\x01\x02\x00".to_vec();
            lying.extend_from_slice(&8000u32.to_le_bytes());
            lying.extend_from_slice(&180u16.to_le_bytes());
            lying.extend_from_slice(&u32::MAX.to_le_bytes());
            entries.push((Value::from(6u64), Value::Binary(lying)));
        }
        assert!(find_clip(&payload).is_none());
    }
}
