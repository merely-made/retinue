use core::fmt::Write as _;
use core::mem::MaybeUninit;
use core::panic::PanicInfo;

use cortex_m_rt::{ExceptionFrame, exception};

const MAGIC: u32 = 0x4352_5348;

pub const MSG_LEN: usize = 96;

pub const CRASH_LOOP_LIMIT: u32 = 3;

#[repr(C)]
struct CrashRecord {
    magic: u32,
    pending: u32,
    count: u32,
    len: u32,
    msg: [u8; MSG_LEN],
}

#[unsafe(link_section = ".uninit.CRASH")]
static mut CRASH: MaybeUninit<CrashRecord> = MaybeUninit::uninit();

unsafe fn record() -> &'static mut CrashRecord {
    let slot = &raw mut CRASH;
    let record = unsafe { (*slot).assume_init_mut() };
    if record.magic != MAGIC {
        record.magic = MAGIC;
        record.pending = 0;
        record.count = 0;
        record.len = 0;
        record.msg = [0; MSG_LEN];
    }
    record
}

struct MsgWriter {
    buf: [u8; MSG_LEN],
    at: usize,
}

impl core::fmt::Write for MsgWriter {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        for &byte in s.as_bytes() {
            if self.at >= MSG_LEN {
                break;
            }
            self.buf[self.at] = if (0x20..0x7f).contains(&byte) {
                byte
            } else {
                b'.'
            };
            self.at += 1;
        }
        Ok(())
    }
}

fn crash_reset(write_msg: impl FnOnce(&mut MsgWriter)) -> ! {
    let mut writer = MsgWriter {
        buf: [0; MSG_LEN],
        at: 0,
    };
    write_msg(&mut writer);
    let record = unsafe { record() };
    record.pending = 1;
    record.count = record.count.saturating_add(1);
    record.len = writer.at as u32;
    record.msg = writer.buf;
    cortex_m::peripheral::SCB::sys_reset();
}

#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    crash_reset(|w| {
        let _ = write!(w, "{info}");
    })
}

#[exception]
unsafe fn HardFault(frame: &ExceptionFrame) -> ! {
    crash_reset(|w| {
        let _ = write!(w, "HARDFAULT pc={:08x} lr={:08x}", frame.pc(), frame.lr());
    })
}

pub struct BootCrash {
    pub count: u32,
    pub fallback: bool,
    pub reset: &'static str,
}

pub fn on_boot() -> BootCrash {
    let resetreas = embassy_nrf::pac::POWER.resetreas().read();
    let reset = if resetreas.dog() {
        "watchdog"
    } else if resetreas.sreq() {
        "soft"
    } else if resetreas.resetpin() {
        "pin"
    } else if resetreas.lockup() {
        "lockup"
    } else {
        "power"
    };
    embassy_nrf::pac::POWER.resetreas().write_value(resetreas);

    let record = unsafe { record() };

    if record.pending != 0 {
        record.pending = 0;
    } else if resetreas.dog() || resetreas.lockup() {
        record.count = record.count.saturating_add(1);
        let label: &[u8] = if resetreas.dog() {
            b"WATCHDOG"
        } else {
            b"LOCKUP"
        };
        record.msg[..label.len()].copy_from_slice(label);
        record.len = label.len() as u32;
    }

    BootCrash {
        count: record.count,
        fallback: record.count >= CRASH_LOOP_LIMIT,
        reset,
    }
}

pub fn residue() -> (u32, &'static [u8]) {
    let record = unsafe { record() };
    let len = (record.len as usize).min(MSG_LEN);
    (record.count, &record.msg[..len])
}

pub fn clear_count() {
    let record = unsafe { record() };
    record.count = 0;
}

pub fn clear_all() {
    let record = unsafe { record() };
    record.count = 0;
    record.len = 0;
    record.msg = [0; MSG_LEN];
}

#[embassy_executor::task]
pub async fn watchdog_task(mut handle: embassy_nrf::wdt::WatchdogHandle) {
    loop {
        handle.pet();
        embassy_time::Timer::after_secs(2).await;
    }
}

#[embassy_executor::task]
pub async fn clean_run_task() {
    embassy_time::Timer::after_secs(60).await;
    clear_count();
}
