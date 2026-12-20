use core::future::Future;
use core::time::Duration;

use crate::link::Received;
use crate::serial::{RNodeSerialLink, TransmitError};
use crate::{
    direct_phy::MAX_FRAME_LEN as DIRECT_PHY_MAX_FRAME, direct_phy_serial::DirectPhySerialLink,
};

pub trait PacketRadio {
    fn max_frame_len(&self) -> usize;

    fn send_frame(
        &self,
        frame: Vec<u8>,
    ) -> impl Future<Output = Result<Duration, TransmitError>> + Send;

    fn send_announcement(
        &self,
        frame: Vec<u8>,
    ) -> impl Future<Output = Result<Duration, TransmitError>> + Send {
        self.send_frame(frame)
    }

    fn recv_frame(&mut self) -> impl Future<Output = Option<Received>> + Send;
}

#[allow(clippy::manual_async_fn)]
impl PacketRadio for RNodeSerialLink {
    fn max_frame_len(&self) -> usize {
        crate::rnode::HW_MTU
    }

    fn send_frame(
        &self,
        frame: Vec<u8>,
    ) -> impl Future<Output = Result<Duration, TransmitError>> + Send {
        async move { self.send(frame).await }
    }

    fn send_announcement(
        &self,
        frame: Vec<u8>,
    ) -> impl Future<Output = Result<Duration, TransmitError>> + Send {
        async move { self.send_announcement(frame).await }
    }

    fn recv_frame(&mut self) -> impl Future<Output = Option<Received>> + Send {
        async move { self.recv().await }
    }
}

#[allow(clippy::manual_async_fn)]
impl PacketRadio for DirectPhySerialLink {
    fn max_frame_len(&self) -> usize {
        DIRECT_PHY_MAX_FRAME
    }

    fn send_frame(
        &self,
        frame: Vec<u8>,
    ) -> impl Future<Output = Result<Duration, TransmitError>> + Send {
        async move { self.send(frame).await }
    }

    fn send_announcement(
        &self,
        frame: Vec<u8>,
    ) -> impl Future<Output = Result<Duration, TransmitError>> + Send {
        async move { self.send_announcement(frame).await }
    }

    fn recv_frame(&mut self) -> impl Future<Output = Option<Received>> + Send {
        async move { self.recv().await }
    }
}
