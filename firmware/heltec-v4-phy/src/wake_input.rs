use core::convert::Infallible;
use core::future::{Future, poll_fn};
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use core::task::Poll;

use embedded_hal::digital::ErrorType;
use embedded_hal_async::digital::Wait;
use esp_hal::gpio::Input;

use crate::wake_lease::{WakeRegister, arm_and_check};

const DIO1_GPIO: usize = 14;
static RADIO_WAKE_ARMED: AtomicBool = AtomicBool::new(false);
static RADIO_WAKE_REGISTRATIONS: AtomicU32 = AtomicU32::new(0);

struct Dio1WakeRegister;

impl WakeRegister for Dio1WakeRegister {
    fn set_wake(&mut self, enabled: bool) {
        unsafe {
            (*esp32s3::GPIO::ptr())
                .pin(DIO1_GPIO)
                .modify(|_, w| w.wakeup_enable().bit(enabled));
        }
        if enabled {
            RADIO_WAKE_REGISTRATIONS.fetch_add(1, Ordering::Relaxed);
        }
        RADIO_WAKE_ARMED.store(enabled, Ordering::Release);
    }
}

pub fn radio_wake_armed() -> bool {
    RADIO_WAKE_ARMED.load(Ordering::Acquire)
}

pub fn radio_is_high() -> bool {
    unsafe { (*esp32s3::GPIO::ptr()).in_().read().data_next().bits() & (1 << DIO1_GPIO) != 0 }
}

pub fn radio_wake_registrations() -> u32 {
    RADIO_WAKE_REGISTRATIONS.load(Ordering::Relaxed)
}

pub struct V4Input {
    input: Input<'static>,
    wake_on_high: bool,
}

impl V4Input {
    pub fn new(input: Input<'static>, wake_on_high: bool) -> Self {
        Self {
            input,
            wake_on_high,
        }
    }
}

impl ErrorType for V4Input {
    type Error = Infallible;
}

impl Wait for V4Input {
    async fn wait_for_high(&mut self) -> Result<(), Self::Error> {
        if !self.wake_on_high {
            self.input.wait_for_high().await;
            return Ok(());
        }

        let mut wake_lease = None;
        {
            let mut wait = core::pin::pin!(self.input.wait_for_high());
            poll_fn(|cx| match wait.as_mut().poll(cx) {
                Poll::Ready(()) => Poll::Ready(()),
                Poll::Pending => {
                    if wake_lease.is_none() {
                        let (lease, high) = arm_and_check(Dio1WakeRegister, radio_is_high);
                        wake_lease = Some(lease);
                        if high {
                            return Poll::Ready(());
                        }
                    }
                    Poll::Pending
                }
            })
            .await;
        }
        drop(wake_lease);
        self.input.clear_interrupt();
        RADIO_WAKE_ARMED.store(false, Ordering::Release);
        Ok(())
    }

    async fn wait_for_low(&mut self) -> Result<(), Self::Error> {
        self.input.wait_for_low().await;
        Ok(())
    }

    async fn wait_for_rising_edge(&mut self) -> Result<(), Self::Error> {
        self.input.wait_for_rising_edge().await;
        Ok(())
    }

    async fn wait_for_falling_edge(&mut self) -> Result<(), Self::Error> {
        self.input.wait_for_falling_edge().await;
        Ok(())
    }

    async fn wait_for_any_edge(&mut self) -> Result<(), Self::Error> {
        self.input.wait_for_any_edge().await;
        Ok(())
    }
}
