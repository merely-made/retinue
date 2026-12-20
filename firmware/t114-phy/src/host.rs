use embassy_usb::class::cdc_acm::CdcAcmClass;
use embassy_usb::driver::Driver;
use radio_hand::link::{HostLink, LinkFault};

const USB_PACKET: usize = 64;

pub struct UsbHost<'d, D: Driver<'d>> {
    class: CdcAcmClass<'d, D>,
    retired: core::cell::Cell<bool>,
}

impl<'d, D: Driver<'d>> UsbHost<'d, D> {
    pub fn new(class: CdcAcmClass<'d, D>) -> Self {
        Self {
            class,
            retired: core::cell::Cell::new(false),
        }
    }

    async fn write_bounded(
        &mut self,
        bytes: &[u8],
        deadline: embassy_time::Duration,
    ) -> Result<(), LinkFault> {
        radio_hand::link::retire_incomplete_write(&self.retired, async {
            embassy_time::with_timeout(deadline, write_packets(&mut self.class, bytes))
                .await
                .map_err(|_| LinkFault::Detached)?
        })
        .await
    }

    pub fn require_detach(&self) {
        self.retired.set(true);
    }
}

pub async fn serve_status_only<'d, D: Driver<'d>>(
    mut class: CdcAcmClass<'d, D>,
    status: &'static [u8],
) -> ! {
    loop {
        class.wait_connection().await;
        while !class.dtr() {
            embassy_time::Timer::after_millis(50).await;
        }
        let mut host = UsbHost::new(class);
        if host.write_all(status).await.is_ok() {
            let mut buffer = [0_u8; USB_PACKET];
            while let Ok(length) = host.read(&mut buffer).await {
                let reply = if &buffer[..length] == b"sync\n" || &buffer[..length] == b"sync\r\n" {
                    b"2b 24b4\r\n".as_slice()
                } else {
                    status
                };
                if host.write_all(reply).await.is_err() {
                    break;
                }
            }
        }
        host.detached().await;
        class = host.class;
    }
}

impl<'d, D: Driver<'d>> HostLink for UsbHost<'d, D> {
    fn is_attached(&self) -> bool {
        if self.retired.get() {
            if !self.class.dtr() {
                self.retired.set(false);
            }
            return false;
        }
        self.class.dtr()
    }

    async fn detached(&mut self) {
        while self.class.dtr() {
            embassy_time::Timer::after_millis(50).await;
        }
    }

    async fn attached(&mut self) {
        while self.retired.get() {
            if !self.class.dtr() {
                self.retired.set(false);
                break;
            }
            embassy_time::Timer::after_millis(50).await;
        }
        self.class.wait_connection().await;
        while !self.class.dtr() {
            embassy_time::Timer::after_millis(50).await;
        }
    }

    async fn read(&mut self, buf: &mut [u8]) -> Result<usize, LinkFault> {
        let limit = buf.len().min(USB_PACKET);
        loop {
            if self.retired.get() || !self.class.dtr() {
                return Err(LinkFault::Detached);
            }
            if let Ok(result) = embassy_time::with_timeout(
                embassy_time::Duration::from_millis(50),
                self.class.read_packet(&mut buf[..limit]),
            )
            .await
            {
                return result.map_err(|_| LinkFault::Detached);
            }
        }
    }

    async fn write_all(&mut self, bytes: &[u8]) -> Result<(), LinkFault> {
        self.write_bounded(bytes, embassy_time::Duration::from_millis(25))
            .await
    }

    async fn write_diagnostic(&mut self, bytes: &[u8]) -> Result<(), LinkFault> {
        self.write_bounded(bytes, embassy_time::Duration::from_millis(5))
            .await
    }
}

async fn write_packets<'d, D: Driver<'d>>(
    class: &mut CdcAcmClass<'d, D>,
    bytes: &[u8],
) -> Result<(), LinkFault> {
    for chunk in bytes.chunks(USB_PACKET) {
        class
            .write_packet(chunk)
            .await
            .map_err(|_| LinkFault::Detached)?;
    }
    if !bytes.is_empty() && bytes.len().is_multiple_of(USB_PACKET) {
        class
            .write_packet(&[])
            .await
            .map_err(|_| LinkFault::Detached)?;
    }
    Ok(())
}
