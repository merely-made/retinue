#![no_std]
#![no_main]
#![forbid(unsafe_code)]

use cortex_m_rt::entry;

#[entry]
fn main() -> ! {
    if !embassy_nrf::pac::WDT.runstatus().read().runstatus() {
        embassy_nrf::pac::POWER
            .gpregret()
            .write(|value| value.set_gpregret(0x4e));
        cortex_m::peripheral::SCB::sys_reset();
    }
    loop {
        cortex_m::asm::nop();
    }
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    loop {
        cortex_m::asm::nop();
    }
}
