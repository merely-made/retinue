use station_route::RequestId;

use crate::station::{RouteStatus, RouteUpdate};

use super::DesktopState;

impl DesktopState {
    pub fn apply_route_update(&mut self, update: RouteUpdate) {
        match update {
            RouteUpdate::Mounted(route) => self.station_route = Some(route),
            RouteUpdate::Status(status) => self.route_status = Some(status),
            RouteUpdate::Changed => {}
        }
    }

    pub(super) fn clear_station_route(&mut self) {
        self.station_route = None;
        self.route_notice = None;
        if self.route_status.is_some() {
            self.route_status = Some(RouteStatus::NotServed("the station stopped".into()));
        }
    }

    pub fn approve_route_request(&mut self, id: RequestId) {
        let Some(route) = &self.station_route else {
            return;
        };
        self.route_notice = Some(match route.approve(id) {
            Ok(approved) => {
                let dropped = match approved.superseded.len() {
                    0 => String::new(),
                    1 => " One other request for this board was dropped.".into(),
                    n => format!(" {n} other requests for this board were dropped."),
                };
                format!(
                    "Approved: {} is recorded {}.{dropped}",
                    route.board_label(),
                    approved.every.label().to_lowercase()
                )
            }
            Err(error) => format!("Not approved: {error}."),
        });
    }

    pub fn refuse_route_request(&mut self, id: RequestId) {
        let Some(route) = &self.station_route else {
            return;
        };
        self.route_notice = Some(match route.refuse(id) {
            Ok(refused) => format!("Refused the request from {}.", refused.app),
            Err(error) => format!("Not refused: {error}."),
        });
    }
}
