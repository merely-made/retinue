use super::{
    COMMIT_TOKEN_LEN, ControlRuntime, ControlVerifier, DurableScratch, FirstWriteStatus,
    MAX_CONTROL_RESPONSE_FRAME_LEN, QuietWindow, Response, RuntimeError, decode_command_frame,
    decode_verified_command, encode_response_frame, restore_control_verifier,
};
use crate::link::HostLink;

const MAX_RESPONSE_WIRE: usize = 2 + MAX_CONTROL_RESPONSE_FRAME_LEN * 2;

pub trait ControlBoard: QuietWindow {
    fn quiet_ready(&self) -> bool;
    fn commit_entropy(&mut self, out: &mut [u8]) -> Result<(), NoEntropy>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NoEntropy;

pub struct ControlCarrier {
    verifier: Option<ControlVerifier>,
}

impl Default for ControlCarrier {
    fn default() -> Self {
        Self::new()
    }
}

impl ControlCarrier {
    pub const fn new() -> Self {
        Self { verifier: None }
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn serve<B, L>(
        &mut self,
        frame: &[u8],
        board: &mut B,
        runtime: &mut ControlRuntime,
        scratch: &mut DurableScratch<'_>,
        first_write: FirstWriteStatus,
        now: impl Fn() -> u64,
        host: &mut L,
    ) where
        B: ControlBoard,
        L: HostLink,
    {
        let Ok(command) = decode_command_frame(frame) else {
            return;
        };
        if runtime.is_poisoned() || runtime.reset_pending() {
            return;
        }
        if !board.quiet_ready() {
            return;
        }
        let verifier = match self.verifier.as_mut() {
            Some(verifier) => verifier,
            None => {
                let Some(restored) = runtime
                    .state()
                    .and_then(|state| restore_control_verifier(state).ok())
                else {
                    return;
                };
                self.verifier.insert(restored)
            }
        };
        let mut commit_token = [0_u8; COMMIT_TOKEN_LEN];
        if board.commit_entropy(&mut commit_token).is_err() {
            return;
        }
        let Ok(verified) = verifier.verify(command) else {
            return;
        };
        let outcome = match decode_verified_command(&verified) {
            Ok(inbound) => runtime
                .serve_inbound(board, scratch, &inbound, now(), first_write, commit_token)
                .await
                .map(|outcome| Some(outcome.into_value())),
            Err(_) => runtime
                .record_verified_command(board, scratch, &verified)
                .await
                .map(|_| None)
                .map_err(RuntimeError::widen_apply),
        };
        match outcome {
            Ok(Some(response)) => send_response(&response, host).await,
            Ok(None) => {}
            Err(_) => self.verifier = None,
        }
    }
}

pub async fn expire_provisional<B: ControlBoard>(
    board: &mut B,
    runtime: &mut ControlRuntime,
    scratch: &mut DurableScratch<'_>,
    now: impl Fn() -> u64,
) -> bool {
    if runtime.is_poisoned() || runtime.reset_pending() {
        return true;
    }
    if !board.quiet_ready() {
        return false;
    }
    runtime.expire(board, scratch, now()).await.is_ok()
}

async fn send_response<L: HostLink>(response: &Response, host: &mut L) {
    let mut frame = [0_u8; MAX_CONTROL_RESPONSE_FRAME_LEN];
    let mut wire = [0_u8; MAX_RESPONSE_WIRE];
    if let Ok(len) = encode_response_frame(response, &mut frame)
        && let Some(wire_len) = selvage::kiss::encode_into(&frame[..len], &mut wire)
    {
        let _ = host.write_all(&wire[..wire_len]).await;
    }
}
