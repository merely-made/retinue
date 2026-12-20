use crate::Error;

mod analysis;
pub mod half;
mod quant;
mod synth;

#[cfg(test)]
mod tests;

pub const FRAME_SAMPLES: usize = 180;

pub const FRAME_BYTES: usize = 7;

pub const ORDER: usize = 10;

pub const PITCH_MIN: usize = 20;

pub const PITCH_MAX: usize = 156;

const HISTORY: usize = PITCH_MAX + FRAME_SAMPLES;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Params {
    pub voiced: bool,
    pub pitch: u8,
    pub gain: f32,
    pub rc: [f32; ORDER],
}

impl Params {
    pub const fn silence() -> Self {
        Self {
            voiced: false,
            pitch: PITCH_MIN as u8,
            gain: 0.0,
            rc: [0.0; ORDER],
        }
    }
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

    pub fn encode_frame(&mut self, pcm: &[i16], out: &mut [u8]) -> Result<usize, Error> {
        if pcm.len() != FRAME_SAMPLES {
            return Err(Error::InvalidHeader);
        }
        if out.len() < FRAME_BYTES {
            return Err(Error::ShortBuffer);
        }
        let params = self.analyzer.analyze(pcm);
        out[..FRAME_BYTES].copy_from_slice(&quant::pack(&params));
        Ok(FRAME_BYTES)
    }

    pub fn analyze(&mut self, pcm: &[i16]) -> Result<Params, Error> {
        if pcm.len() != FRAME_SAMPLES {
            return Err(Error::InvalidHeader);
        }
        Ok(self.analyzer.analyze(pcm))
    }
}

#[derive(Default)]
pub struct Decoder {
    synthesizer: synth::Synthesizer,
}

impl Decoder {
    pub const fn new() -> Self {
        Self {
            synthesizer: synth::Synthesizer::new(),
        }
    }

    pub fn decode_frame(&mut self, frame: &[u8], pcm: &mut [i16]) -> Result<usize, Error> {
        if frame.len() < FRAME_BYTES {
            return Err(Error::Truncated);
        }
        if pcm.len() != FRAME_SAMPLES {
            return Err(Error::ShortBuffer);
        }
        let params = quant::unpack(frame);
        self.synthesizer.synthesize(&params, pcm);
        Ok(FRAME_SAMPLES)
    }
}
