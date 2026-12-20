```rust
use pipit::{ClipParams, decode_clip, encode_clip};

let pcm: Vec<i16> = (0..8_000).map(|i| ((i as f32 / 8.0).sin() * 8000.0) as i16).collect();

let clip = encode_clip(&pcm, ClipParams::lpc10_half())?;
assert_eq!(clip.len(), 225);

let (header, decoded) = decode_clip(&clip)?;
assert_eq!(header.duration_ms(), 1000);
assert_eq!(decoded.len(), pcm.len());
Ok::<(), pipit::Error>(())
```
