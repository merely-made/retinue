//! The station's route in the Network section: where it stands, the attached
//! board's cadence and last reading, and what is waiting for the owner
//! (station route plan, SR3, D8).

use cambium::{button, el, text};

use crate::state::DesktopState;

use super::{Child, field};

pub(super) fn station_route(state: &DesktopState) -> Child {
    let Some(status) = &state.route_status else {
        return Box::new(el("div", ()).attr("class", "station-route-none"));
    };
    let mut rows: Vec<Child> = vec![field("Route", status.describe())];
    if let Some(route) = &state.station_route {
        let cadence = route
            .cadence()
            .map_or_else(|| "No cadence.".to_owned(), |cadence| cadence.label());
        rows.push(field(route.board_label(), cadence));
        let reading = match route.latest() {
            Some(reading) => format!(
                "Reading {}: {}.",
                reading.sequence,
                reading
                    .measures
                    .iter()
                    .map(|measure| format!("{} {} {}", measure.name, measure.value, measure.unit))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            None => "No reading yet.".to_owned(),
        };
        rows.push(field("Last reading", reading));
        let waiting = route.pending();
        if waiting.is_empty() {
            rows.push(field("Waiting requests", "None."));
        }
        for pending in waiting {
            let id = pending.id;
            let board = if &pending.board == route.board() {
                route.board_label()
            } else {
                pending.board.0.as_str()
            };
            let ask = format!(
                "Request {}: {} asks for {} to be recorded {}.",
                id.0,
                pending.app,
                board,
                pending.every.label().to_lowercase()
            );
            rows.push(Box::new(
                el(
                    "div",
                    (
                        el("div", text(ask)).attr("class", "field-value"),
                        el(
                            "div",
                            (
                                button(
                                    format!("Approve request {}", id.0),
                                    move |s: &mut DesktopState, _| s.approve_route_request(id),
                                ),
                                button(
                                    format!("Refuse request {}", id.0),
                                    move |s: &mut DesktopState, _| s.refuse_route_request(id),
                                ),
                            ),
                        )
                        .attr("class", "settings-controls"),
                    ),
                )
                .attr("class", "route-request"),
            ));
        }
    }
    if let Some(notice) = &state.route_notice {
        rows.push(Box::new(
            el("div", text(notice.clone()))
                .attr("class", "station-status")
                .attr("role", "status"),
        ));
    }
    Box::new(
        el(
            "section",
            (
                el("h2", text("Station route")).attr("class", "network-heading"),
                el("div", rows).attr("class", "route-rows"),
            ),
        )
        .attr("class", "station-route")
        .attr("aria-label", "Station route"),
    )
}
