use std::time::Duration;

use super::*;

const BOARD: &str = "COM7";

fn cadence(secs: u32) -> Cadence {
    Cadence::from_secs(secs).unwrap()
}

fn counts(routes: usize) -> Counts {
    Counts {
        interfaces: 1,
        routes,
        links: 2,
        announces: 3,
        queued: 0,
    }
}

fn ask(route: &Mounted, app: &str, secs: u32) -> RequestId {
    route.viewer(app).ask(route.board(), cadence(secs)).unwrap();
    route.pending().last().unwrap().id
}

#[test]
fn the_board_is_recorded_at_its_cadence_and_at_the_approved_one_after() {
    let root = tempfile::tempdir().unwrap();
    let route = Mounted::local("home", BOARD, root.path()).unwrap();
    assert_eq!(route.cadence(), Some(cadence(300)));
    let start = Instant::now();
    let at = |secs: u64| start + Duration::from_secs(secs);
    let mut feed = Feed::new(route.clone(), 9, start);

    // The first tick records; ticks inside the cadence do not.
    assert_eq!(feed.tick(counts(4), at(0)), Ok(true));
    assert_eq!(feed.tick(counts(5), at(2)), Ok(false));
    assert_eq!(feed.tick(counts(5), at(298)), Ok(false));
    let first = route.latest().unwrap();
    assert_eq!((first.boot, first.sequence, first.uptime_ms), (9, 1, 0));
    assert_eq!(first.measures[1], Measure::new("Routes", 4.0, "known"));
    assert_eq!(feed.tick(counts(6), at(300)), Ok(true));
    let second = route.latest().unwrap();
    assert_eq!((second.sequence, second.uptime_ms), (2, 300_000));
    assert_eq!(second.measures[1].value, 6.0);

    // A request is news for the window and changes nothing else.
    let id = ask(&route, "agent.one", 60);
    assert_eq!(feed.tick(counts(6), at(302)), Ok(true));
    assert_eq!(feed.tick(counts(6), at(304)), Ok(false));
    assert_eq!(route.cadence(), Some(cadence(300)));
    assert_eq!(route.latest().unwrap().sequence, 2);

    // Approved, the shorter cadence is the one the next ticks use.
    route.approve(id).unwrap();
    assert_eq!(route.cadence(), Some(cadence(60)));
    assert_eq!(feed.tick(counts(7), at(358)), Ok(true), "the request left the list");
    assert_eq!(route.latest().unwrap().sequence, 2);
    assert_eq!(feed.tick(counts(7), at(360)), Ok(true));
    assert_eq!(route.latest().unwrap().sequence, 3);
    assert_eq!(feed.tick(counts(7), at(419)), Ok(false));
    assert_eq!(feed.tick(counts(7), at(420)), Ok(true));
    assert_eq!(route.latest().unwrap().sequence, 4);
}

#[test]
fn an_approved_cadence_is_saved_and_a_refused_one_is_not() {
    let root = tempfile::tempdir().unwrap();
    let route = Mounted::local("home", BOARD, root.path()).unwrap();
    let refused = ask(&route, "agent.one", 60);
    assert_eq!(route.refuse(refused).unwrap().app, "agent.one");
    assert!(!root.path().join(CADENCES_FILE).exists());
    assert!(route.refuse(refused).is_err());
    assert!(route.approve(refused).is_err());

    let approved = ask(&route, "agent.two", 900);
    assert_eq!(route.approve(approved).unwrap().every, cadence(900));
    assert!(route.pending().is_empty());

    // The same station opened again, and another board beside it.
    let again = Mounted::local("home", BOARD, root.path()).unwrap();
    assert_eq!(again.cadence(), Some(cadence(900)));
    assert!(again.pending().is_empty(), "waiting requests are not kept");
    let other = Mounted::local("home", "COM9", root.path()).unwrap();
    assert_eq!(other.cadence(), Some(cadence(300)));
    let id = ask(&other, "agent.two", 3600);
    other.approve(id).unwrap();
    assert_eq!(
        read_cadences(root.path()).unwrap(),
        BTreeMap::from([(BOARD.to_owned(), 900), ("COM9".to_owned(), 3600)])
    );
}

#[test]
fn a_saved_cadence_the_station_does_not_offer_is_not_used() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join(CADENCES_FILE), r#"{"COM7": 7}"#).unwrap();
    let route = Mounted::local("home", BOARD, root.path()).unwrap();
    assert_eq!(route.cadence(), Some(cadence(300)));

    // A record that cannot be read is refused, not replaced.
    std::fs::write(root.path().join(CADENCES_FILE), b"broken").unwrap();
    assert!(Mounted::local("home", BOARD, root.path()).is_err());
    assert_eq!(std::fs::read(root.path().join(CADENCES_FILE)).unwrap(), b"broken");
}

#[test]
fn the_route_is_offered_unless_switched_off() {
    assert!(offered(None));
    assert!(offered(Some("")));
    assert!(offered(Some("on")));
    assert!(!offered(Some("off")));
    assert!(!offered(Some(" OFF ")));
    assert!(RouteStatus::Offered.describe().contains(ROUTE));
    assert!(
        RouteStatus::NotServed("Djinn did not release the readings key".into())
            .describe()
            .contains("readings key")
    );
}

#[test]
fn custody_and_the_route_are_one_declaration() {
    let settings = StationSettings {
        data_root: PathBuf::from("unused"),
        port: BOARD.into(),
        name: "home".into(),
        offer_route: false,
    };
    let authority = authority(&settings);
    let declared = authority.declared();
    let custody = station_custody::declaration();
    // Everything custody needs is still stated, and the route beside it.
    assert_eq!(declared.custody, custody.custody);
    assert!(custody.routes.iter().all(|route| declared.routes.contains(route)));
    assert_eq!(declared.routes.len(), custody.routes.len() + 1);
    assert_eq!(declared.offers.len(), 1);
    assert_eq!(declared.offers[0].route.as_str(), ROUTE);
    assert_eq!(declared.offers[0].label, "home");
    // The provider's hello adds nothing to what custody's hello stated.
    let offer = offer(&settings).unwrap();
    assert_eq!(&offering(declared.clone(), &offer.route, &offer.label), declared);
}
