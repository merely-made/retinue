use super::{Error, FRAME_SAMPLES, ORDER, Params, analysis, quant, synth};

pub const FRAMES: usize = 2;

pub const SUPERFRAME_SAMPLES: usize = FRAME_SAMPLES * FRAMES;

pub const SUPERFRAME_BYTES: usize = 9;

fn pack(first: &Params, second: &Params) -> [u8; SUPERFRAME_BYTES] {
    let mut writer = quant::BitWriter::<SUPERFRAME_BYTES>::new();
    for params in [first, second] {
        writer.write(u32::from(params.voiced), 1);
        writer.write(quant::pitch_code(params.pitch), quant::PITCH_BITS);
        writer.write(quant::gain_code(params.gain), quant::GAIN_BITS);
    }
    for (i, &k) in second.rc.iter().enumerate() {
        writer.write(quant::rc_code(i, k), quant::RC_BITS[i]);
    }
    writer.bytes
}

fn unpack(bytes: &[u8]) -> (Params, Params) {
    let mut reader = quant::BitReader::new(bytes);
    let mut frames = [Params::silence(); FRAMES];
    for frame in &mut frames {
        frame.voiced = reader.read(1) == 1;
        frame.pitch = quant::pitch_from_code(reader.read(quant::PITCH_BITS));
        frame.gain = quant::gain_from_code(reader.read(quant::GAIN_BITS));
    }
    let mut rc = [0.0f32; ORDER];
    for (i, slot) in rc.iter_mut().enumerate() {
        *slot = quant::rc_from_code(i, reader.read(quant::RC_BITS[i]));
    }
    frames[0].rc = rc;
    frames[1].rc = rc;
    (frames[0], frames[1])
}

#[derive(Default)]
pub struct Encoder {
    analyzer: analysis::Analyzer,
}

impl Encoder {
    pub const fn new() -> Self {
        Self {
            analyzer: analysis::Analyzer::new(),
        }
    }

    pub fn encode_superframe(&mut self, pcm: &[i16], out: &mut [u8]) -> Result<usize, Error> {
        if pcm.len() != SUPERFRAME_SAMPLES {
            return Err(Error::InvalidHeader);
        }
        if out.len() < SUPERFRAME_BYTES {
            return Err(Error::ShortBuffer);
        }
        let first = self.analyzer.analyze(&pcm[..FRAME_SAMPLES]);
        let second = self.analyzer.analyze(&pcm[FRAME_SAMPLES..]);
        out[..SUPERFRAME_BYTES].copy_from_slice(&pack(&first, &second));
        Ok(SUPERFRAME_BYTES)
    }
}

pub struct Decoder {
    synthesizer: synth::Synthesizer,
    previous_rc: [f32; ORDER],
}

impl Default for Decoder {
    fn default() -> Self {
        Self::new()
    }
}

impl Decoder {
    pub const fn new() -> Self {
        Self {
            synthesizer: synth::Synthesizer::new(),
            previous_rc: [0.0; ORDER],
        }
    }

    pub fn decode_superframe(&mut self, frame: &[u8], pcm: &mut [i16]) -> Result<usize, Error> {
        if frame.len() < SUPERFRAME_BYTES {
            return Err(Error::Truncated);
        }
        if pcm.len() != SUPERFRAME_SAMPLES {
            return Err(Error::ShortBuffer);
        }
        let (mut first, second) = unpack(frame);
        for (slot, (&previous, &current)) in first
            .rc
            .iter_mut()
            .zip(self.previous_rc.iter().zip(second.rc.iter()))
        {
            *slot = 0.5 * (previous + current);
        }
        self.synthesizer
            .synthesize(&first, &mut pcm[..FRAME_SAMPLES]);
        self.synthesizer
            .synthesize(&second, &mut pcm[FRAME_SAMPLES..]);
        self.previous_rc = second.rc;
        Ok(SUPERFRAME_SAMPLES)
    }
}

#[cfg(test)]
pub(crate) fn tests_unpack(bytes: &[u8]) -> (Params, Params) {
    unpack(bytes)
}
