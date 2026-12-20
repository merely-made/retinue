#![no_std]
#![no_main]
#![deny(unsafe_op_in_unsafe_fn)]

#[cfg(all(feature = "host-usb", feature = "host-uart-low-power"))]
compile_error!("select exactly one V4 host transport: host-usb or host-uart-low-power");
#[cfg(not(any(feature = "host-usb", feature = "host-uart-low-power")))]
compile_error!("select exactly one V4 host transport: host-usb or host-uart-low-power");

#[cfg(all(feature = "host-uart-low-power", feature = "rf-sleep-proof"))]
use core::future::{Future, poll_fn};
#[cfg(all(feature = "host-uart-low-power", feature = "rf-sleep-proof"))]
use core::task::Poll;

use core::fmt::Write;
use embassy_executor::Spawner;
#[cfg(feature = "host-uart-low-power")]
use embassy_futures::select::select;
use embassy_futures::select::{Either, Either3};
#[cfg(all(feature = "host-usb", not(feature = "host-uart-low-power")))]
use embassy_futures::select::{select, select3};
#[cfg(all(feature = "host-usb", not(feature = "host-uart-low-power")))]
use embassy_time::Timer;
use embassy_time::{Delay, Duration, Instant};
use embedded_hal_bus::spi::ExclusiveDevice;
use esp_backtrace as _;
use esp_hal::Config;
#[cfg(feature = "rf-sleep-proof")]
use esp_hal::delay::Delay as BlockingDelay;
use esp_hal::gpio::{Input, InputConfig, Level, Output, OutputConfig, Pull};
use esp_hal::i2c::master::{Config as I2cConfig, I2c};
use esp_hal::spi::{
    Mode,
    master::{Config as SpiConfig, Spi},
};
use esp_hal::time::Rate;
use esp_hal::timer::timg::TimerGroup;
#[cfg(feature = "host-uart-low-power")]
use esp_hal::uart::{Config as UartConfig, Uart};
#[cfg(all(feature = "host-usb", not(feature = "host-uart-low-power")))]
use esp_hal::usb::usb_serial_jtag::UsbSerialJtag;
use lora_modulation::{Bandwidth, CodingRate, SpreadingFactor};
use lora_phy::LoRa;
use lora_phy::iv::GenericSx126xInterfaceVariant;
use lora_phy::sx126x::{Config as Sx126xConfig, Sx126x, Sx1262, TcxoCtrlVoltage};
use radio_hand::dispatch;
use radio_hand::executive::{ChipDiagnostics, Face, RadioState};
use radio_hand::link::HostLink;
use selvage::WAKE_BYTE;
use selvage::{
    CommandStream, EVENT_DIAGNOSTIC, EVENT_EXCURSION, EVENT_RX, ExcursionByte, ExcursionStream,
    MAX_COMMAND_LEN, MESHTASTIC_SYNC_WORD, decode_excursion_command,
};

mod board;
mod channels;
mod commissioning_store;
mod control_boot;
#[cfg(all(feature = "host-usb", not(feature = "host-uart-low-power")))]
mod control_carrier;
mod control_fixture;
mod control_store;
mod front_end;
mod gnss;
#[cfg(feature = "node")]
mod heap;
mod host;
mod murmuration;
#[cfg(feature = "node")]
mod node;
#[cfg(all(feature = "host-usb", not(feature = "host-uart-low-power")))]
mod physical_presence;
mod power;
mod radio_owner;
#[cfg(feature = "rf-sleep-proof")]
mod sleep_proof;
mod store;
mod ui;
mod wake_input;

mod wake_lease;

esp_bootloader_esp_idf::esp_app_desc!();

#[cfg(feature = "host-uart-low-power")]
const HOST_UART_BAUD: u32 = 115_200;

const MAX_RADIO_FRAME: usize = 255;

struct Sx126xDiagnostics;

impl<SPI, IV, C, DLY> ChipDiagnostics<Sx126x<SPI, IV, C>, DLY> for Sx126xDiagnostics
where
    SPI: embedded_hal_async::spi::SpiDevice<u8>,
    IV: lora_phy::mod_traits::InterfaceVariant,
    C: lora_phy::sx126x::Sx126xVariant,
    DLY: lora_phy::DelayNs,
{
    async fn read(&self, lora: &mut LoRa<Sx126x<SPI, IV, C>, DLY>) -> [u8; 7] {
        match lora.sx126x_diagnostics().await {
            Ok(d) => {
                let irq = d.irq_status.to_le_bytes();
                let errors = d.device_errors.to_le_bytes();
                [
                    EVENT_DIAGNOSTIC,
                    irq[0],
                    irq[1],
                    errors[0],
                    errors[1],
                    d.sync_word[0],
                    d.sync_word[1],
                ]
            }
            Err(_) => [EVENT_DIAGNOSTIC, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff],
        }
    }
}

#[cfg(feature = "rf-sleep-proof")]
async fn ignore_host<R: embedded_io_async::Read>(
    _rx: &mut R,
    _buffer: &mut [u8],
) -> Result<usize, R::Error> {
    core::future::pending().await
}

#[esp_rtos::main]
async fn main(spawner: Spawner) {
    control_fixture::verify();
    #[cfg(feature = "node")]
    unsafe {
        heap::init()
    };
    let peripherals = esp_hal::init(Config::default());
    #[cfg(feature = "rf-sleep-proof")]
    let proof_reset_reason = esp_hal::system::reset_reason()
        .map(|reason| reason as u32)
        .unwrap_or_default();

    let mut store = store::SettingsStore::new(peripherals.FLASH, peripherals.RNG, peripherals.ADC1);
    let mut identity_line = [0_u8; 48];
    let (settings, identity_line_len) = match store.load_or_create() {
        Ok((settings, outcome)) => (Some(settings), store::describe(outcome, &mut identity_line)),
        Err(_) => {
            let message = b"identity=unavailable\r\n";
            identity_line[..message.len()].copy_from_slice(message);
            (None, message.len())
        }
    };

    let timg0 = TimerGroup::new(peripherals.TIMG0);

    #[cfg(any(
        all(feature = "host-usb", not(feature = "host-uart-low-power")),
        feature = "rf-sleep-proof"
    ))]
    esp_rtos::start(timg0.timer0, peripherals.FROM_CPU_INTR0);

    #[cfg(all(feature = "host-uart-low-power", not(feature = "rf-sleep-proof")))]
    esp_rtos::start_with_idle_hook(timg0.timer0, peripherals.FROM_CPU_INTR0, power::idle);

    #[cfg(all(feature = "host-usb", not(feature = "host-uart-low-power")))]
    let (usb_rx, mut usb_tx) = UsbSerialJtag::new(peripherals.USB_DEVICE)
        .into_async()
        .split();

    #[cfg(feature = "host-uart-low-power")]
    let (mut usb_rx, mut usb_tx) = {
        let uart = Uart::new(
            peripherals.UART0,
            UartConfig::default().with_baudrate(HOST_UART_BAUD),
        )
        .unwrap()
        .with_rx(peripherals.GPIO44)
        .with_tx(peripherals.GPIO43)
        .into_async();
        uart.split()
    };
    #[cfg(feature = "host-uart-low-power")]
    usb_rx
        .enable_wakeup(
            &esp_hal::uart::WakeupConfig::default().with_rising_edges(power::UART_WAKE_EDGES),
        )
        .unwrap();

    let i2c = I2c::new(
        peripherals.I2C0,
        I2cConfig::default().with_frequency(Rate::from_khz(400)),
    )
    .unwrap()
    .with_sda(peripherals.GPIO17)
    .with_scl(peripherals.GPIO18)
    .into_async();
    let button = Input::new(
        peripherals.GPIO0,
        InputConfig::default().with_pull(Pull::Up),
    );
    let oled_reset = Output::new(peripherals.GPIO21, Level::High, OutputConfig::default());
    let vext = Output::new(peripherals.GPIO36, Level::Low, OutputConfig::default());
    let led = Output::new(peripherals.GPIO35, Level::Low, OutputConfig::default());

    let gnss_rx = esp_hal::uart::UartRx::new(
        peripherals.UART1,
        esp_hal::uart::Config::default().with_baudrate(gnss::BAUD),
    )
    .unwrap()
    .with_rx(peripherals.GPIO39)
    .into_async();
    let gnss_pins = gnss::ControlPins {
        enable: Output::new(peripherals.GPIO34, Level::Low, OutputConfig::default()),
        reset: Output::new(peripherals.GPIO42, Level::High, OutputConfig::default()),
        standby: Output::new(peripherals.GPIO40, Level::High, OutputConfig::default()),
    };
    spawner.spawn(gnss::gnss_task(gnss_rx, gnss_pins).unwrap());
    let mut usb_rx = host::BootRx::new(usb_rx);
    let mut local_status = board::initial_status(settings);
    spawner.spawn(ui::screen_task(i2c, oled_reset, vext, led, local_status).unwrap());

    let spi = Spi::new(
        peripherals.SPI2,
        SpiConfig::default()
            .with_frequency(Rate::from_mhz(1))
            .with_mode(Mode::_0),
    )
    .unwrap()
    .with_sck(peripherals.GPIO9)
    .with_mosi(peripherals.GPIO10)
    .with_miso(peripherals.GPIO11)
    .into_async();
    front_end::power_up(peripherals.GPIO7, peripherals.GPIO2, peripherals.GPIO46);
    let cs = Output::new(peripherals.GPIO8, Level::High, OutputConfig::default());
    let spi = ExclusiveDevice::new(spi, cs, Delay).unwrap();

    let reset = Output::new(peripherals.GPIO12, Level::High, OutputConfig::default());
    let busy = wake_input::V4Input::new(
        Input::new(peripherals.GPIO13, InputConfig::default()),
        false,
    );
    let dio1 = wake_input::V4Input::new(
        Input::new(peripherals.GPIO14, InputConfig::default()),
        cfg!(feature = "host-uart-low-power"),
    );
    let interface = GenericSx126xInterfaceVariant::new(reset, dio1, busy, None, None).unwrap();
    let radio = Sx126x::new(
        spi,
        interface,
        Sx126xConfig {
            chip: Sx1262,
            tcxo_ctrl: Some(TcxoCtrlVoltage::Ctrl1V8),
            use_dcdc: true,
            rx_boost: true,
        },
    );
    let mut lora = match LoRa::new_with_sync_word(radio, MESHTASTIC_SYNC_WORD, Delay).await {
        Ok(lora) => lora,
        Err(_) => {
            local_status.radio = radio_face::RadioState::Fault;
            local_status.fault = Some(radio_face::Fault {
                code: 1,
                message: radio_face::Text::from_truncated("SX1262 INIT"),
            });
            ui::publish(local_status, radio_face::LedSignal::Idle);
            host::serve_status_only(
                usb_rx,
                usb_tx,
                b"tulle/heltec-v4 phy online; sx1262 init failed\r\n",
            )
            .await
        }
    };

    let modulation = match lora.create_modulation_params(
        SpreadingFactor::_11,
        Bandwidth::_250KHz,
        CodingRate::_4_5,
        board::DEFAULT_FREQUENCY_HZ,
    ) {
        Ok(params) => params,
        Err(_) => {
            local_status.radio = radio_face::RadioState::Fault;
            local_status.fault = Some(radio_face::Fault {
                code: 2,
                message: radio_face::Text::from_truncated("PHY PARAMS"),
            });
            ui::publish(local_status, radio_face::LedSignal::Idle);
            host::serve_status_only(
                usb_rx,
                usb_tx,
                b"tulle/heltec-v4 phy modulation invalid\r\n",
            )
            .await
        }
    };
    let tx_params = match lora.create_tx_packet_params(16, false, true, false, &modulation) {
        Ok(params) => params,
        Err(_) => {
            local_status.radio = radio_face::RadioState::Fault;
            local_status.fault = Some(radio_face::Fault {
                code: 3,
                message: radio_face::Text::from_truncated("TX PARAMS"),
            });
            ui::publish(local_status, radio_face::LedSignal::Idle);
            host::serve_status_only(
                usb_rx,
                usb_tx,
                b"tulle/heltec-v4 phy tx parameters invalid\r\n",
            )
            .await
        }
    };
    let rx_params = match lora.create_rx_packet_params(16, false, 255, true, false, &modulation) {
        Ok(params) => params,
        Err(_) => {
            local_status.radio = radio_face::RadioState::Fault;
            local_status.fault = Some(radio_face::Fault {
                code: 4,
                message: radio_face::Text::from_truncated("RX PARAMS"),
            });
            ui::publish(local_status, radio_face::LedSignal::Idle);
            host::serve_status_only(
                usb_rx,
                usb_tx,
                b"tulle/heltec-v4 phy rx parameters invalid\r\n",
            )
            .await
        }
    };

    local_status.radio = radio_face::RadioState::Online;
    local_status.fault = None;
    ui::publish(local_status, radio_face::LedSignal::Idle);

    let boot_tx = front_end::CHAIN.plan(board::DEFAULT_TX_POWER_DBM);
    front_end::CHAIN.select(boot_tx.pa);
    let mut boot_profile = selvage::PhyProfile::meshtastic_long_fast(board::DEFAULT_FREQUENCY_HZ);
    boot_profile.tx_power_dbm = boot_tx.antenna_dbm;
    let radio = RadioState {
        profile: boot_profile,
        modulation,
        tx: tx_params,
        rx: rx_params,
        tx_power_dbm: i32::from(boot_tx.chip_dbm),
        prepare_rx: true,
        front_end: front_end::CHAIN,
    };
    let face = Face {
        publish: ui::publish,
        publish_host: ui::publish_host,
    };
    let mut owner =
        radio_owner::V4RadioOwner::new(lora, radio, local_status, face, store, settings);
    let mut murmuration =
        murmuration::BoardExcursion::new(owner.profile(), embassy_time::Instant::now().as_millis());

    #[cfg_attr(feature = "host-uart-low-power", allow(unused_mut))]
    let (button, mut control_ready) = if let Some(settings) = settings {
        let reset = unsafe { control_boot::after_hardware_reset() };
        let (button, boot) = control_boot::boot_pre_radio_owner(
            reset,
            &mut owner,
            &settings.identity,
            button,
            &mut usb_rx,
            &mut usb_tx,
        )
        .await;
        match boot {
            Ok(control_boot::ControlBootOutcome::ControlReady(ready)) => (button, Some(ready)),
            Ok(control_boot::ControlBootOutcome::BlankUncommissioned) => (button, None),
            Ok(control_boot::ControlBootOutcome::FirstWritePending) => {
                owner.radio_fault(8, "CONTROL PENDING");
                host::serve_status_only(
                    usb_rx,
                    usb_tx,
                    b"tulle/heltec-v4 phy control first-write pending\r\n",
                )
                .await
            }
            Err(control_boot::ControlBootError::FirstWriteStore(error)) => {
                let _ = error;
                owner.radio_fault(9, "FIRSTWRITE STORE");
                host::serve_status_only(
                    usb_rx,
                    usb_tx,
                    b"tulle/heltec-v4 phy first-write storage failed\r\n",
                )
                .await
            }
            Err(control_boot::ControlBootError::EntropyUnavailable) => {
                owner.radio_fault(10, "CLAIM ENTROPY");
                host::serve_status_only(
                    usb_rx,
                    usb_tx,
                    b"tulle/heltec-v4 phy claim entropy unavailable\r\n",
                )
                .await
            }
            Err(control_boot::ControlBootError::OwnerUnavailable) => {
                owner.radio_fault(11, "CONTROL OWNER");
                host::serve_status_only(
                    usb_rx,
                    usb_tx,
                    b"tulle/heltec-v4 phy control boot owner unavailable\r\n",
                )
                .await
            }
            Err(error @ control_boot::ControlBootError::Runtime(_)) => {
                owner.radio_fault(12, "CONTROL BOOT");
                let line = control_boot::runtime_failure_line(&error);
                host::serve_status_only(usb_rx, usb_tx, line).await
            }
        }
    } else {
        (button, None)
    };

    let applied = owner.applied();
    let mut online_line = radio_face::Text::<320>::empty();
    let _ = write!(
        &mut online_line,
        "tulle/heltec-v4 phy online; version={}; sx1262 online; sync={:02x} reg={:04x}; longfast=906875000; build={}; image={}",
        env!("CARGO_PKG_VERSION"),
        applied.sync_word,
        applied.sync_register(),
        option_env!("RETINUE_FIRMWARE_REVISION").unwrap_or("unidentified"),
        if cfg!(feature = "host-uart-low-power") {
            "v4-modem-uart"
        } else if cfg!(feature = "node") {
            "v4-node-usb"
        } else {
            "v4-modem-usb"
        },
    );

    owner.enable_observations();

    spawner.spawn(ui::button_task(button).unwrap());

    let mut host = host::SplitHost::new(usb_rx, usb_tx);

    #[cfg(feature = "node")]
    let node = settings
        .filter(|stored| stored.channel.requests_native_node())
        .map(|stored| node::assemble(&mut owner, &stored));
    #[cfg(feature = "node")]
    if matches!(node, Some(Err(_))) {
        owner.radio_fault(7, "TIMEBASE");
        let _ = write!(&mut online_line, "; timebase=fault FALLBACK=modem");
    }
    let _ = write!(&mut online_line, "\r\n");
    let online = online_line.as_str().as_bytes();
    #[cfg(feature = "node")]
    if let Some(Ok(channel)) = node {
        node::serve(
            owner,
            channel,
            control_ready,
            online,
            &identity_line[..identity_line_len],
            host,
        )
        .await
    }

    #[cfg(not(feature = "rf-sleep-proof"))]
    if settings.map(|s| s.channel) == Some(radio_hand::settings::Channel::Rnode) {
        channels::serve_rnode(owner, online, &identity_line[..identity_line_len], host).await
    }

    host.boot_status(online, &identity_line[..identity_line_len])
        .await;
    let mut command_stream = CommandStream::new();
    let mut excursion_stream = ExcursionStream::new();
    let mut usb_command = [0_u8; MAX_COMMAND_LEN];
    let mut control_stream = channels::ControlFrameStream::new();
    #[cfg(all(feature = "host-usb", not(feature = "host-uart-low-power")))]
    let mut control_carrier = control_carrier::ControlCarrier::new();

    #[cfg(all(feature = "host-uart-low-power", feature = "rf-sleep-proof"))]
    let proof_rtc = esp_hal::rtc_cntl::Rtc::new(peripherals.RTC_TIMER);
    #[cfg(all(feature = "host-uart-low-power", feature = "rf-sleep-proof"))]
    let mut proof_lp = esp_hal::rtc_cntl::sleep::LowPower::new(peripherals.LPWR);
    #[cfg(all(feature = "host-uart-low-power", feature = "rf-sleep-proof"))]
    let mut proof_sleep_enabled = false;

    #[cfg(all(feature = "host-uart-low-power", not(feature = "rf-sleep-proof")))]
    power::arm(esp_hal::rtc_cntl::sleep::LowPower::new(peripherals.LPWR));

    loop {
        let board_now = embassy_time::Instant::now().as_millis();
        if murmuration.is_active()
            && murmuration
                .next_deadline()
                .is_some_and(|deadline| board_now >= deadline.saturating_add(2_000))
        {
            esp_hal::system::software_reset();
        }
        if owner.quiet_preflight() == radio_owner::V4QuietPreflight::Ready {
            match murmuration.tick(board_now) {
                Ok(Some(transition)) => {
                    let returning = transition.to == selvage::personality::PersonalityId(0);
                    if !matches!(
                        embassy_time::with_timeout(
                            Duration::from_millis(1_500),
                            murmuration.apply(&mut owner, transition)
                        )
                        .await,
                        Ok(Ok(()))
                    ) {
                        esp_hal::system::software_reset();
                    }
                    if returning {
                        let mut report = [0_u8; 18];
                        report[0] = EVENT_EXCURSION;
                        report[1] = 1;
                        report[2..10].copy_from_slice(&murmuration.last_deadline().to_le_bytes());
                        report[10..].copy_from_slice(
                            &embassy_time::Instant::now().as_millis().to_le_bytes(),
                        );
                        let _ = embassy_time::with_timeout(
                            Duration::from_millis(20),
                            host.write_all(&report),
                        )
                        .await;
                    }
                }
                Ok(None) => {}
                Err(_) => {
                    esp_hal::system::software_reset();
                }
            }
        }
        {
            let _awake = power::Awake::new();
            let setup = if murmuration.is_active() {
                match embassy_time::with_timeout(Duration::from_millis(1_500), owner.ensure_rx())
                    .await
                {
                    Ok(result) => result,
                    Err(_) => esp_hal::system::software_reset(),
                }
            } else {
                owner.ensure_rx().await
            };
            match setup {
                Ok(true) => owner.radio_online(),
                Ok(false) => {}
                Err(radio_owner::RxSetupFault::Prepare) => {
                    if murmuration.is_active() {
                        esp_hal::system::software_reset();
                    }
                    owner.radio_fault(5, "RX SETUP");
                    let _ = host.write_all(b"radio rx setup failed\r\n").await;
                    continue;
                }
                Err(radio_owner::RxSetupFault::Arm) => {
                    if murmuration.is_active() {
                        esp_hal::system::software_reset();
                    }
                    let _ = host.write_all(b"radio rx arm failed\n").await;
                    continue;
                }
            }
        }

        let mut usb_packet = [0_u8; 64];
        let mut radio_frame = [0_u8; MAX_RADIO_FRAME];
        #[cfg(not(feature = "rf-sleep-proof"))]
        let host_read = host.read(&mut usb_packet);
        #[cfg(feature = "rf-sleep-proof")]
        let host_read = core::future::pending::<Result<usize, radio_hand::link::LinkFault>>();
        #[cfg(all(feature = "host-uart-low-power", feature = "rf-sleep-proof"))]
        let radio_receive = async {
            if !proof_sleep_enabled {
                return owner.wait_rx_irq().await;
            }

            let mut receive = core::pin::pin!(owner.wait_rx_irq());
            poll_fn(|cx| match receive.as_mut().poll(cx) {
                Poll::Ready(outcome) => Poll::Ready(outcome),
                Poll::Pending if wake_input::radio_wake_armed() && !wake_input::radio_is_high() => {
                    let elapsed = power::sleep_once(&mut proof_lp, &proof_rtc);
                    if elapsed >= 4_500_000 {
                        cx.waker().wake_by_ref();
                    }
                    Poll::Pending
                }
                Poll::Pending => {
                    cx.waker().wake_by_ref();
                    Poll::Pending
                }
            })
            .await
        };
        #[cfg(not(all(feature = "host-uart-low-power", feature = "rf-sleep-proof")))]
        let radio_receive = async {
            if wake_input::radio_is_high() {
                Ok(())
            } else {
                owner.wait_rx_irq().await
            }
        };
        #[cfg(all(feature = "host-usb", not(feature = "host-uart-low-power")))]
        let expiry = async {
            match control_ready
                .as_ref()
                .and_then(|ready| ready.runtime.provisional_deadline_ms())
            {
                Some(deadline_ms) => Timer::at(Instant::from_millis(deadline_ms)).await,
                None => core::future::pending::<()>().await,
            }
        };
        #[cfg(all(feature = "host-usb", not(feature = "host-uart-low-power")))]
        let excursion_expiry = async {
            match murmuration.next_deadline() {
                Some(deadline_ms) => Timer::at(Instant::from_millis(deadline_ms)).await,
                None => core::future::pending::<()>().await,
            }
        };
        #[cfg(all(feature = "host-usb", not(feature = "host-uart-low-power")))]
        let waiting = async {
            match select3(radio_receive, host_read, async {
                match select(expiry, excursion_expiry).await {
                    Either::First(()) => 0_u8,
                    Either::Second(()) => 1_u8,
                }
            })
            .await
            {
                Either3::First(radio) => Either3::Second(radio),
                Either3::Second(host) => Either3::First(host),
                Either3::Third(expiry) => Either3::Third(expiry),
            }
        };
        #[cfg(not(all(feature = "host-usb", not(feature = "host-uart-low-power"))))]
        let waiting = async {
            match select(host_read, radio_receive).await {
                Either::First(host) => Either3::First(host),
                Either::Second(radio) => Either3::Second(radio),
            }
        };
        let outcome = if command_stream.is_boundary() {
            waiting.await
        } else {
            let _awake = power::Awake::new();
            waiting.await
        };
        let _awake = power::Awake::new();
        match outcome {
            Either3::Third(0) => {
                #[cfg(all(feature = "host-usb", not(feature = "host-uart-low-power")))]
                if let Some(ready) = control_ready.as_mut()
                    && !control_carrier::expire_provisional(&mut owner, ready).await
                {
                    Timer::after_millis(200).await;
                }
            }
            Either3::Third(1) => {}
            Either3::Third(_) => unreachable!("only two deadline sources are constructed"),
            Either3::Second(Ok(())) => {
                let Some(frame) = (match owner.collect(&mut radio_frame).await {
                    Ok(frame) => frame,
                    Err(_) => {
                        if murmuration.is_active() {
                            esp_hal::system::software_reset();
                        }
                        owner.radio_fault(6, "RADIO RX");
                        if host.write_all(b"radio rx failed\r\n").await.is_err() {
                            break;
                        }
                        continue;
                    }
                }) else {
                    continue;
                };
                let length = frame.len;
                owner.note_radio_frame(&frame);
                if murmuration.is_active() {
                    continue;
                }

                #[cfg(feature = "rf-sleep-proof")]
                if let Some(nonce) = sleep_proof::nonce(&radio_frame[..length]) {
                    let (sleep_entries, _) = power::counters();
                    let status = owner.status();
                    let receipt = sleep_proof::receipt(
                        nonce,
                        sleep_entries,
                        wake_input::radio_wake_registrations(),
                        status.rx_frames,
                        power::last_sleep_us(),
                        proof_sleep_enabled,
                        proof_reset_reason,
                    );
                    BlockingDelay::new().delay_millis(250);
                    let sent = owner.proof_transmit(&receipt).await;
                    owner.note_proof_tx(receipt.len(), sent);
                    #[cfg(all(feature = "host-uart-low-power", feature = "rf-sleep-proof"))]
                    {
                        proof_sleep_enabled = true;
                    }
                }

                let mut event = [0_u8; 7 + MAX_RADIO_FRAME];
                event[0] = EVENT_RX;
                event[1..3].copy_from_slice(&(length as u16).to_le_bytes());
                event[3..5].copy_from_slice(&frame.rssi.to_le_bytes());
                event[5..7].copy_from_slice(&frame.snr.to_le_bytes());
                event[7..7 + length].copy_from_slice(&radio_frame[..length]);
                let _ = host.write_all(&event[..7 + length]).await;
            }
            Either3::Second(Err(_)) => {
                if murmuration.is_active() {
                    esp_hal::system::software_reset();
                }
                owner.radio_fault(6, "RADIO RX");
                let _ = host.write_all(b"radio rx failed\r\n").await;
            }
            Either3::First(Err(_)) => {}
            Either3::First(Ok(0)) => {}
            Either3::First(Ok(length)) => {
                owner.note_host_activity();
                let mut packet = &usb_packet[..length];
                if command_stream.is_boundary()
                    && !excursion_stream.pending()
                    && !control_stream.in_frame()
                {
                    let skip = packet
                        .iter()
                        .position(|byte| *byte != WAKE_BYTE)
                        .unwrap_or(packet.len());
                    packet = &packet[skip..];
                    if packet.is_empty() {
                        continue;
                    }
                }
                let at_boundary = command_stream.is_boundary();
                if murmuration.is_active() {
                    continue;
                }
                if excursion_stream.pending()
                    || packet.contains(&selvage::CMD_EXCURSION)
                    || control_stream.in_frame()
                    || packet.contains(&selvage::kiss::FEND)
                {
                    for &byte in packet {
                        if murmuration.is_active() {
                            break;
                        }
                        let byte = match excursion_stream.push(
                            command_stream.is_boundary() && !control_stream.in_frame(),
                            byte,
                        ) {
                            ExcursionByte::Ordinary(byte) => byte,
                            ExcursionByte::Pending => continue,
                            ExcursionByte::Complete(command) => {
                                #[cfg(not(all(
                                    feature = "host-usb",
                                    not(feature = "host-uart-low-power"),
                                    not(feature = "rf-sleep-proof")
                                )))]
                                let admitted = false;
                                #[cfg(all(
                                    feature = "host-usb",
                                    not(feature = "host-uart-low-power"),
                                    not(feature = "rf-sleep-proof")
                                ))]
                                let admitted = {
                                    control_ready
                                        .as_ref()
                                        .and_then(|ready| ready.runtime.provisional_deadline_ms())
                                        .is_none()
                                        && owner.quiet_preflight()
                                            == radio_owner::V4QuietPreflight::Ready
                                };
                                let mut report = [0_u8; 18];
                                report[0] = EVENT_EXCURSION;
                                report[1] = 2;
                                if admitted
                                    && let Ok((profile, duration)) =
                                        decode_excursion_command(&command)
                                    && owner.excursion_profile_admitted(&profile)
                                {
                                    match murmuration.request(
                                        Instant::now().as_millis(),
                                        owner.profile(),
                                        profile,
                                        duration,
                                    ) {
                                        Ok(transition) => {
                                            match embassy_time::with_timeout(
                                                Duration::from_millis(1_500),
                                                murmuration.apply(&mut owner, transition),
                                            )
                                            .await
                                            {
                                                Ok(Ok(())) => report[1] = 0,
                                                _ => esp_hal::system::software_reset(),
                                            }
                                        }
                                        Err(_) => report[1] = 2,
                                    }
                                }
                                report[2..10]
                                    .copy_from_slice(&murmuration.last_deadline().to_le_bytes());
                                report[10..]
                                    .copy_from_slice(&Instant::now().as_millis().to_le_bytes());
                                let _ = embassy_time::with_timeout(
                                    Duration::from_millis(20),
                                    host.write_all(&report),
                                )
                                .await;
                                continue;
                            }
                        };
                        let demux = control_stream.demux_byte(command_stream.is_boundary(), byte);
                        match demux {
                            channels::ControlDemux::Ordinary => {
                                let mut exec = owner.executive();
                                let outcome = dispatch::on_host_bytes(
                                    &mut host,
                                    &mut exec,
                                    &mut command_stream,
                                    &mut usb_command,
                                    &Sx126xDiagnostics,
                                    &[byte],
                                )
                                .await;
                                if outcome.flow == radio_hand::link::Flow::Detach {
                                    break;
                                }
                            }
                            channels::ControlDemux::Consumed => {}
                            channels::ControlDemux::StatusRequest(request) => {
                                if let Some(ready) = control_ready.as_ref() {
                                    channels::send_control_status(
                                        ready.snapshot.with_query_nonce(request.nonce()),
                                        &mut host,
                                    )
                                    .await;
                                }
                            }
                            #[cfg(all(feature = "host-usb", not(feature = "host-uart-low-power")))]
                            channels::ControlDemux::Command => {
                                if let Some(ready) = control_ready.as_mut() {
                                    control_carrier
                                        .serve(control_stream.frame(), &mut owner, ready, &mut host)
                                        .await;
                                }
                            }
                        }
                    }
                    continue;
                }
                if at_boundary
                    && matches!(
                        owner
                            .probe(
                                packet,
                                online,
                                &identity_line[..identity_line_len],
                                &mut host
                            )
                            .await,
                        channels::Outcome::Served
                    )
                {
                    continue;
                }
                #[cfg(feature = "ui-bench")]
                if at_boundary && (packet == b"fault\n" || packet == b"fault\r\n") {
                    owner.radio_fault(0xfe, "BENCH FAULT");
                    let _ = host.write_all(b"ui bench fault set\r\n").await;
                    continue;
                }
                #[cfg(feature = "ui-bench")]
                if at_boundary && (packet == b"clear\n" || packet == b"clear\r\n") {
                    owner.radio_online();
                    let _ = host.write_all(b"ui bench fault cleared\r\n").await;
                    continue;
                }
                if at_boundary && (packet == b"sleep\n" || packet == b"sleep\r\n") {
                    let (entries, blocked) = power::counters();
                    let mut report = [0_u8; 9];
                    report[0] = EVENT_DIAGNOSTIC;
                    report[1..5].copy_from_slice(&entries.to_le_bytes());
                    report[5..9].copy_from_slice(&blocked.to_le_bytes());
                    let _ = host.write_all(&report).await;
                    continue;
                }

                let mut exec = owner.executive();
                let outcome = dispatch::on_host_bytes(
                    &mut host,
                    &mut exec,
                    &mut command_stream,
                    &mut usb_command,
                    &Sx126xDiagnostics,
                    packet,
                )
                .await;
                let _ = outcome;
            }
        }
    }
}
