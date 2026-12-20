use core::cell::Cell;

use embassy_sync::blocking_mutex::{Mutex, raw::CriticalSectionRawMutex};
use embassy_time::Instant;
use esp_hal::Async;
use esp_hal::gpio::Output;
use esp_hal::uart::UartRx;
use radio_face::GnssState;
use radio_hand::gnss::NmeaParser;

pub const BAUD: u32 = 9_600;

static LATEST: Mutex<CriticalSectionRawMutex, Cell<GnssState>> =
    Mutex::new(Cell::new(GnssState::Absent));

pub fn latest() -> GnssState {
    LATEST.lock(|cell| cell.get())
}

static COUNTERS: Mutex<CriticalSectionRawMutex, Cell<(u32, u32, u32, u32)>> =
    Mutex::new(Cell::new((0, 0, 0, 0)));

pub fn counters() -> (u32, u32, u32, u32) {
    COUNTERS.lock(|cell| cell.get())
}

#[allow(dead_code)]
pub struct ControlPins {
    pub enable: Output<'static>,
    pub reset: Output<'static>,
    pub standby: Output<'static>,
}

#[embassy_executor::task]
pub async fn gnss_task(mut rx: UartRx<'static, Async>, _pins: ControlPins) {
    let mut parser = NmeaParser::new();
    let mut buf = [0u8; 64];
    loop {
        let read = match rx.read_async(&mut buf).await {
            Ok(n) => n,
            Err(_) => {
                COUNTERS.lock(|cell| {
                    let (accepted, dropped, bytes, errors) = cell.get();
                    cell.set((accepted, dropped, bytes, errors.saturating_add(1)));
                });
                continue;
            }
        };
        let uptime = Instant::now().as_secs() as u32;
        for &byte in &buf[..read] {
            if let Some(state) = parser.push(byte, uptime) {
                LATEST.lock(|cell| cell.set(state));
            }
        }
        COUNTERS.lock(|cell| {
            let (_, _, bytes, errors) = cell.get();
            cell.set((
                parser.accepted(),
                parser.dropped(),
                bytes.saturating_add(read as u32),
                errors,
            ));
        });
    }
}
