//! The station route in the Network section: a request made through the route
//! waits in the window, and the owner's approval there changes the cadence
//! (station route plan, SR3).

use cambium_genet_winit_host::Harness;
use genet_probe::Selector;
use signalman_desktop::state::{DesktopSection, DesktopState};
use signalman_desktop::station::{Mounted, RouteStatus, RouteUpdate, StationEvent};
use signalman_desktop::views::{Child, Logic};
use signalman_desktop::{default_catalog_path, root, sheet};
use station_route::Cadence;

type App = Harness<DesktopState, Logic, Child>;

fn cadence(secs: u32) -> Cadence {
    Cadence::from_secs(secs).unwrap()
}

fn harness(route: Option<&Mounted>, status: RouteStatus) -> App {
    let mut state = DesktopState::new(&default_catalog_path());
    state.show_section(DesktopSection::Network);
    if let Some(route) = route {
        state.apply_station_event(StationEvent::Route(RouteUpdate::Mounted(route.clone())));
    }
    state.apply_station_event(StationEvent::Route(RouteUpdate::Status(status)));
    let mut harness = Harness::new(sheet(), state, root as Logic);
    harness.layout_at(1100.0, 900.0);
    harness
}

fn shows(harness: &mut App, words: &str) -> bool {
    harness.with_surfaces(|surfaces| genet_probe::text_present(surfaces, words))
}

fn button(label: &str) -> Selector {
    Selector::role("button").containing(label)
}

#[test]
fn a_request_waits_in_the_window_and_approval_changes_the_cadence() {
    let root = tempfile::tempdir().unwrap();
    let route = Mounted::local("home", "COM7", root.path()).unwrap();
    let mut harness = harness(Some(&route), RouteStatus::Offered);
    assert!(shows(&mut harness, "Offered at Djinn"));
    assert!(shows(&mut harness, "Every 5 minutes"));
    assert!(harness.resolve(&button("Approve request")).is_none());

    // Two applications ask through the route; nothing changes yet.
    route.viewer("agent.one").ask(route.board(), cadence(60)).unwrap();
    route.viewer("agent.two").ask(route.board(), cadence(3600)).unwrap();
    harness.update(|state| state.apply_station_event(StationEvent::Route(RouteUpdate::Changed)));
    harness.layout_at(1100.0, 900.0);
    assert_eq!(route.cadence(), Some(cadence(300)));
    assert!(shows(&mut harness, "agent.one asks for Board on COM7"));
    assert!(shows(&mut harness, "agent.two asks for Board on COM7"));

    // Refusing one leaves the cadence alone; approving the other sets it.
    assert!(harness.click_on(&button("Refuse request 2")));
    assert_eq!(route.cadence(), Some(cadence(300)));
    assert_eq!(route.pending().len(), 1);
    assert!(harness.click_on(&button("Approve request 1")));
    assert_eq!(route.cadence(), Some(cadence(60)));
    assert!(route.pending().is_empty());
    harness.layout_at(1100.0, 900.0);
    assert!(harness.resolve(&button("Approve request")).is_none());
    assert!(
        harness
            .state()
            .route_notice
            .as_deref()
            .is_some_and(|notice| notice.contains("every minute"))
    );
    // The approval outlives this run.
    let again = Mounted::local("home", "COM7", root.path()).unwrap();
    assert_eq!(again.cadence(), Some(cadence(60)));
}

#[test]
fn a_route_that_is_not_served_says_why_and_a_stopped_station_takes_it_down() {
    let refused = RouteStatus::NotServed("Djinn did not release the readings key".into());
    let mut harness = harness(None, refused);
    assert!(shows(&mut harness, "Not served: Djinn did not release the readings key"));
    assert!(harness.state().station_route.is_none());

    let root = tempfile::tempdir().unwrap();
    let route = Mounted::local("home", "COM7", root.path()).unwrap();
    let mut harness = self::harness(Some(&route), RouteStatus::Offered);
    harness.update(|state| {
        state.apply_station_event(StationEvent::Failed {
            message: "station receive failed".into(),
        });
    });
    assert!(harness.state().station_route.is_none());
    assert_eq!(
        harness.state().route_status,
        Some(RouteStatus::NotServed("the station stopped".into()))
    );
}

#[test]
fn a_station_with_no_route_shows_no_route_block() {
    let mut state = DesktopState::new(&default_catalog_path());
    state.show_section(DesktopSection::Network);
    let mut harness = Harness::new(sheet(), state, root as Logic);
    harness.layout_at(1100.0, 900.0);
    assert!(!shows(&mut harness, "Station route"));
}
