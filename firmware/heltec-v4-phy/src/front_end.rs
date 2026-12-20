use core::cell::RefCell;

use embassy_sync::blocking_mutex::{Mutex, raw::CriticalSectionRawMutex};
use esp_hal::delay::Delay;
use esp_hal::gpio::{Level, Output, OutputConfig};
use esp_hal::peripherals::{GPIO2, GPIO7, GPIO46};
use radio_hand::front_end::FrontEnd;

pub const CHAIN: FrontEnd = FrontEnd::PadAndPa {
    pad_db: 17,
    pa_gain_db: 30,
    bypass_loss_db: 1,
    cap_dbm: 20,
    pa_input_max_dbm: 5,
    select_pa,
};

struct Lines {
    _supply: Output<'static>,
    _enable: Output<'static>,
    pa_select: Output<'static>,
}

static LINES: Mutex<CriticalSectionRawMutex, RefCell<Option<Lines>>> =
    Mutex::new(RefCell::new(None));

pub fn power_up(supply: GPIO7<'static>, enable: GPIO2<'static>, pa_select: GPIO46<'static>) {
    let pa_select = Output::new(pa_select, Level::Low, OutputConfig::default());
    let supply = Output::new(supply, Level::High, OutputConfig::default());
    Delay::new().delay_millis(1);
    let enable = Output::new(enable, Level::High, OutputConfig::default());
    LINES.lock(|lines| {
        *lines.borrow_mut() = Some(Lines {
            _supply: supply,
            _enable: enable,
            pa_select,
        });
    });
}

fn select_pa(pa: bool) {
    LINES.lock(|lines| {
        if let Some(lines) = lines.borrow_mut().as_mut() {
            lines
                .pa_select
                .set_level(if pa { Level::High } else { Level::Low });
        }
    });
}
