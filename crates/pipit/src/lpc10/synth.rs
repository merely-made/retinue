use super::{FRAME_SAMPLES, ORDER, Params, analysis};
use crate::math;

const SUBFRAMES: usize = 4;
const SUBFRAME_LEN: usize = FRAME_SAMPLES / SUBFRAMES;

const PRE_EMPHASIS: f32 = 0.9375;

const STATE_LIMIT: f32 = 1.0e6;

pub struct Synthesizer {
    previous: Params,
    filter_memory: [f32; ORDER],
    deemphasis: f32,
    pulse_countdown: usize,
    rng: u32,
}

impl Default for Synthesizer {
    fn default() -> Self {
        Self::new()
    }
}

impl Synthesizer {
    pub const fn new() -> Self {
        Self {
            previous: Params::silence(),
            filter_memory: [0.0; ORDER],
            deemphasis: 0.0,
            pulse_countdown: 0,
            rng: 0x2545_f491,
        }
    }

    fn noise(&mut self) -> f32 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 17;
        self.rng ^= self.rng << 5;
        (self.rng as f32 / u32::MAX as f32) * 2.0 - 1.0
    }

    pub fn synthesize(&mut self, params: &Params, out: &mut [i16]) {
        debug_assert_eq!(out.len(), FRAME_SAMPLES);

        for subframe in 0..SUBFRAMES {
            let t = (subframe as f32 + 0.5) / SUBFRAMES as f32;
            let mut rc = [0.0f32; ORDER];
            for (i, slot) in rc.iter_mut().enumerate() {
                *slot = self.previous.rc[i] + t * (params.rc[i] - self.previous.rc[i]);
            }
            let gain = self.previous.gain + t * (params.gain - self.previous.gain);
            let predictor = analysis::reflection_to_predictor(&rc);

            let period = if params.voiced {
                params.pitch.max(1) as usize
            } else {
                0
            };

            let start = subframe * SUBFRAME_LEN;
            for sample in &mut out[start..start + SUBFRAME_LEN] {
                let excitation = if params.voiced {
                    if self.pulse_countdown == 0 {
                        self.pulse_countdown = period.saturating_sub(1);
                        gain * math::sqrt(period as f32)
                    } else {
                        self.pulse_countdown -= 1;
                        0.0
                    }
                } else {
                    self.noise() * gain * 1.732_050_8
                };

                let mut value = excitation;
                for (j, &memory) in self.filter_memory.iter().enumerate() {
                    value += predictor[j + 1] * memory;
                }
                if !value.is_finite() {
                    value = 0.0;
                }
                let value = value.clamp(-STATE_LIMIT, STATE_LIMIT);

                self.filter_memory.copy_within(..ORDER - 1, 1);
                self.filter_memory[0] = value;

                let output = value + PRE_EMPHASIS * self.deemphasis;
                let output = if output.is_finite() {
                    output.clamp(-STATE_LIMIT, STATE_LIMIT)
                } else {
                    0.0
                };
                self.deemphasis = output;

                *sample = output.clamp(i16::MIN as f32, i16::MAX as f32) as i16;
            }
        }
        self.previous = *params;
    }
}
