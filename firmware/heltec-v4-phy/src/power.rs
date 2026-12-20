#[cfg(not(feature = "host-uart-low-power"))]
pub use stub::*;

#[cfg(not(feature = "host-uart-low-power"))]
mod stub {
    pub struct Awake;

    impl Awake {
        pub fn new() -> Self {
            Self
        }
    }

    pub fn counters() -> (u32, u32) {
        (0, 0)
    }

    pub fn last_sleep_us() -> u32 {
        0
    }
}

#[cfg(feature = "host-uart-low-power")]
pub use low_power::*;

#[cfg(feature = "host-uart-low-power")]
mod low_power {
    use core::cell::RefCell;
    use core::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

    use critical_section::Mutex;
    #[cfg(feature = "rf-sleep-proof")]
    use esp_hal::rtc_cntl::Rtc;
    use esp_hal::rtc_cntl::sleep::{LowPower, RtcSleepConfig};
    #[cfg(feature = "rf-sleep-proof")]
    use esp_hal::time::{Duration, Instant};

    pub const UART_WAKE_EDGES: u16 = 6;

    static HOLDS: AtomicUsize = AtomicUsize::new(1);

    static SLEEP_ENTRIES: AtomicU32 = AtomicU32::new(0);
    static LAST_SLEEP_US: AtomicU32 = AtomicU32::new(0);
    static SLEEP_BLOCKED: AtomicU32 = AtomicU32::new(0);

    static RTC: Mutex<RefCell<Option<LowPower<'static>>>> = Mutex::new(RefCell::new(None));

    fn sleep_light(lp: &mut LowPower<'static>) {
        lp.sleep_light(RtcSleepConfig::default());
    }

    pub fn arm(lp: LowPower<'static>) {
        critical_section::with(|cs| {
            RTC.borrow(cs).replace(Some(lp));
        });
        release();
    }

    fn hold() {
        HOLDS.fetch_add(1, Ordering::Acquire);
    }

    fn release() {
        HOLDS.fetch_sub(1, Ordering::Release);
    }

    pub fn may_sleep() -> bool {
        HOLDS.load(Ordering::Acquire) == 0
    }

    pub fn counters() -> (u32, u32) {
        (
            SLEEP_ENTRIES.load(Ordering::Relaxed),
            SLEEP_BLOCKED.load(Ordering::Relaxed),
        )
    }

    pub fn last_sleep_us() -> u32 {
        LAST_SLEEP_US.load(Ordering::Relaxed)
    }

    #[cfg(feature = "rf-sleep-proof")]
    pub fn sleep_once(lp: &mut LowPower<'static>, rtc: &Rtc<'static>) -> u32 {
        lp.set_wakeup_deadline(Instant::now() + Duration::from_secs(5));
        let started = rtc.current_time_us();
        critical_section::with(|_| sleep_light(lp));
        lp.clear_wakeup_deadline();
        let elapsed = rtc
            .current_time_us()
            .saturating_sub(started)
            .min(u64::from(u32::MAX)) as u32;
        if elapsed >= 1_000 {
            LAST_SLEEP_US.store(elapsed, Ordering::Relaxed);
            SLEEP_ENTRIES.fetch_add(1, Ordering::Relaxed);
        } else {
            SLEEP_BLOCKED.fetch_add(1, Ordering::Relaxed);
        }
        elapsed
    }

    pub struct Awake;

    impl Awake {
        pub fn new() -> Self {
            hold();
            Self
        }
    }

    impl Drop for Awake {
        fn drop(&mut self) {
            release();
        }
    }

    pub extern "C" fn idle() -> ! {
        loop {
            if !may_sleep() {
                SLEEP_BLOCKED.fetch_add(1, Ordering::Relaxed);
                esp_hal::interrupt::wait_for_interrupt();
                continue;
            }

            let slept = critical_section::with(|cs| {
                let mut slot = RTC.borrow(cs).borrow_mut();
                match slot.as_mut() {
                    Some(lp) => {
                        #[cfg(feature = "rf-sleep-proof")]
                        lp.set_wakeup_deadline(Instant::now() + Duration::from_millis(500));
                        sleep_light(lp);
                        #[cfg(feature = "rf-sleep-proof")]
                        lp.clear_wakeup_deadline();
                        true
                    }
                    None => false,
                }
            });
            if slept {
                SLEEP_ENTRIES.fetch_add(1, Ordering::Relaxed);
            } else {
                esp_hal::interrupt::wait_for_interrupt();
            }
        }
    }
}
