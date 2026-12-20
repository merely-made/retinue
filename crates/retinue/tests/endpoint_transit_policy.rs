use std::time::Duration;

use retinue::destination::DestinationName;
use retinue::endpoint::{Endpoint, Interface, InterfaceSelector, RoutingPolicy};
use retinue::identity::PrivateIdentity;
use retinue::packet::{DestinationType, HeaderType, Packet, PacketType, Propagation};

fn hub() -> (Endpoint, Interface, Interface) {
    let ep = Endpoint::with_network_stamp_policy(
        PrivateIdentity::from_secret_bytes(&[9u8; 64]),
        retinue::network_stamp::NetworkStampPolicy::rns_1_6_0(),
    );
    let a = ep.attach_interface();
    let b = ep.attach_interface();
    (ep, a, b)
}

fn transit_packet(hub: &Endpoint, dest: retinue::hash::AddressHash, hops: u8) -> Packet {
    Packet {
        ifac: false,
        header_type: HeaderType::Type2,
        context_flag: false,
        propagation: Propagation::Transport,
        destination_type: DestinationType::Single,
        packet_type: PacketType::Data,
        hops,
        transport: Some(hub.identity().hash()),
        destination: dest,
        context: 0,
        payload: b"someone else's traffic".to_vec(),
    }
}

async fn teach_route(
    hub: &Endpoint,
    via: &Interface,
    peer_seed: u8,
    aspect: &'static str,
) -> retinue::hash::AddressHash {
    let peer = PrivateIdentity::from_secret_bytes(&[peer_seed; 64]);
    let name = DestinationName::new("leaf", [aspect]);
    let dest = name.destination_hash(peer.public());

    let peer_ep = Endpoint::with_network_stamp_policy(
        peer.clone(),
        retinue::network_stamp::NetworkStampPolicy::rns_1_6_0(),
    );
    let mut peer_iface = peer_ep.attach_interface();
    peer_ep.register(name, aspect.as_bytes());
    let announce = tokio::time::timeout(Duration::from_secs(2), peer_iface.next_outbound())
        .await
        .expect("peer should emit its registration announce")
        .expect("interface open");

    assert!(
        via.sink().deliver(announce),
        "hub should accept the announce"
    );
    for _ in 0..20 {
        if hub.route_to(dest).is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(
        hub.route_to(dest).is_some(),
        "hub should have learned a route to {dest}"
    );
    dest
}

#[tokio::test]
async fn default_policy_carries_nothing() {
    let (hub, a, mut b) = hub();
    assert_eq!(hub.routing_policy(), RoutingPolicy::none());

    let dest = teach_route(&hub, &b, 2, "b").await;
    assert!(a.sink().deliver(transit_packet(&hub, dest, 0)));

    let out = tokio::time::timeout(Duration::from_millis(300), b.next_outbound()).await;
    assert!(out.is_err(), "a default endpoint must not carry transit");
    assert_eq!(hub.routing_counters().policy_rejected, 1);
    assert_eq!(hub.routing_counters().forwarded_packets, 0);
}

#[tokio::test]
async fn enable_routing_is_full_transit() {
    let (hub, a, mut b) = hub();
    hub.enable_routing();
    assert_eq!(hub.routing_policy(), RoutingPolicy::transit());

    let dest = teach_route(&hub, &b, 2, "b").await;
    assert!(a.sink().deliver(transit_packet(&hub, dest, 0)));

    let out = tokio::time::timeout(Duration::from_secs(2), b.next_outbound())
        .await
        .expect("transit should be carried")
        .expect("interface open");
    assert_eq!(out.destination, dest);
    assert_eq!(out.hops, 1, "a forwarded packet counts the hop");
    assert_eq!(hub.routing_counters().forwarded_packets, 1);
    assert_eq!(hub.routing_counters().policy_rejected, 0);
}

#[tokio::test]
async fn ingress_selection_is_enforced_per_interface() {
    let (hub, a, mut b) = hub();
    let dest = teach_route(&hub, &b, 2, "b").await;

    hub.set_routing_policy(RoutingPolicy {
        allowed_ingress: InterfaceSelector::Only(vec![a.id()]),
        ..RoutingPolicy::transit()
    });

    assert!(a.sink().deliver(transit_packet(&hub, dest, 0)));
    let carried = tokio::time::timeout(Duration::from_secs(2), b.next_outbound())
        .await
        .expect("transit from a permitted ingress should be carried")
        .expect("interface open");
    assert_eq!(carried.destination, dest);
    assert_eq!(hub.routing_counters().forwarded_packets, 1);

    assert!(b.sink().deliver(transit_packet(&hub, dest, 0)));
    let refused = tokio::time::timeout(Duration::from_millis(300), b.next_outbound()).await;
    assert!(refused.is_err(), "transit from a refused ingress must drop");
    assert_eq!(hub.routing_counters().policy_rejected, 1);
    assert_eq!(
        hub.routing_counters().forwarded_packets,
        1,
        "the refused packet must not be counted as forwarded"
    );
}

#[tokio::test]
async fn egress_selection_is_enforced_per_interface() {
    let (hub, a, mut b) = hub();
    let dest = teach_route(&hub, &b, 2, "b").await;

    hub.set_routing_policy(RoutingPolicy {
        allowed_egress: InterfaceSelector::Only(vec![a.id()]),
        ..RoutingPolicy::transit()
    });

    assert!(a.sink().deliver(transit_packet(&hub, dest, 0)));
    let out = tokio::time::timeout(Duration::from_millis(300), b.next_outbound()).await;
    assert!(out.is_err(), "a refused egress must not emit");
    assert_eq!(hub.routing_counters().policy_rejected, 1);
    assert_eq!(hub.routing_counters().forwarded_packets, 0);
}

#[tokio::test]
async fn max_hops_bounds_what_is_carried() {
    let (hub, a, mut b) = hub();
    let dest = teach_route(&hub, &b, 2, "b").await;

    hub.set_routing_policy(RoutingPolicy {
        max_hops: 3,
        ..RoutingPolicy::transit()
    });

    assert!(a.sink().deliver(transit_packet(&hub, dest, 1)));
    let carried = tokio::time::timeout(Duration::from_secs(2), b.next_outbound())
        .await
        .expect("a packet under the ceiling should be carried")
        .expect("interface open");
    assert_eq!(carried.hops, 2);

    assert!(a.sink().deliver(transit_packet(&hub, dest, 2)));
    let dropped = tokio::time::timeout(Duration::from_millis(300), b.next_outbound()).await;
    assert!(
        dropped.is_err(),
        "a packet at the ceiling must not be carried"
    );
    let counters = hub.routing_counters();
    assert_eq!(counters.hop_limit_dropped, 1);
    assert_eq!(
        counters.policy_rejected, 0,
        "a hop drop is not a policy refusal"
    );
    assert_eq!(counters.forwarded_packets, 1);
}

#[tokio::test]
async fn announces_relay_while_packets_are_refused() {
    let (hub, a, mut b) = hub();
    let dest = teach_route(&hub, &b, 2, "b").await;

    hub.set_routing_policy(RoutingPolicy {
        forward_packets: false,
        ..RoutingPolicy::transit()
    });

    assert!(a.sink().deliver(transit_packet(&hub, dest, 0)));
    let refused = tokio::time::timeout(Duration::from_millis(300), b.next_outbound()).await;
    assert!(refused.is_err(), "packet transit is disabled");
    assert_eq!(hub.routing_counters().policy_rejected, 1);

    let far = teach_route(&hub, &a, 3, "c").await;
    let relayed = tokio::time::timeout(Duration::from_secs(2), b.next_outbound())
        .await
        .expect("announce relaying is still enabled")
        .expect("interface open");
    assert_eq!(relayed.packet_type, PacketType::Announce);
    assert_eq!(relayed.destination, far);
    assert_eq!(relayed.hops, 1, "a relayed announce counts the hop");
    assert_eq!(
        relayed.transport,
        Some(hub.identity().hash()),
        "a relayed announce is stamped with the relaying node"
    );
    assert_eq!(hub.routing_counters().forwarded_announces, 1);
    assert_eq!(
        hub.routing_counters().forwarded_packets,
        0,
        "relaying an announce is not forwarding a packet"
    );
}

#[tokio::test]
async fn relay_jitter_delays_the_relay_without_dropping_it() {
    let (hub, a, mut b) = hub();
    hub.enable_routing();
    hub.set_relay_jitter(Duration::from_millis(300));

    let started = tokio::time::Instant::now();
    let far = teach_route(&hub, &a, 3, "c").await;

    let relayed = tokio::time::timeout(Duration::from_secs(3), b.next_outbound())
        .await
        .expect("a jittered relay still arrives")
        .expect("interface open");
    assert_eq!(relayed.packet_type, PacketType::Announce);
    assert_eq!(relayed.destination, far);
    assert_eq!(relayed.hops, 1);
    assert_eq!(
        hub.routing_counters().forwarded_announces,
        1,
        "a jittered relay is still counted, once"
    );
    assert!(started.elapsed() < Duration::from_secs(3));
}

#[tokio::test]
async fn relay_jitter_defaults_to_the_rns_window() {
    let (hub, a, mut b) = hub();
    hub.enable_routing();

    let far = teach_route(&hub, &a, 3, "c").await;
    let window = Duration::from_millis(retinue::node::REBROADCAST_WINDOW);
    let relayed = tokio::time::timeout(window + Duration::from_secs(2), b.next_outbound())
        .await
        .expect("a relay goes out within the jitter window")
        .expect("interface open");
    assert_eq!(relayed.destination, far);
}

#[tokio::test]
async fn disabling_transit_does_not_affect_local_service() {
    let (hub, _a, mut b) = hub();
    assert_eq!(hub.routing_policy(), RoutingPolicy::none());

    let name = DestinationName::new("hub", ["svc"]);
    let dest = name.destination_hash(hub.identity());
    hub.register(name, b"svc");

    let own = tokio::time::timeout(Duration::from_secs(2), b.next_outbound())
        .await
        .expect("a non-routing endpoint still announces its own destinations")
        .expect("interface open");
    assert_eq!(own.packet_type, PacketType::Announce);
    assert_eq!(own.destination, dest);
    assert_eq!(own.hops, 0, "our own announce originates here");

    assert!(
        b.sink()
            .deliver(retinue::path::path_request(dest, &[0x5A; 16]))
    );
    let response = tokio::time::timeout(Duration::from_secs(2), b.next_outbound())
        .await
        .expect("a path response is local service, not transit")
        .expect("interface open");
    assert_eq!(response.packet_type, PacketType::Announce);
    assert_eq!(response.context, retinue::path::CTX_PATH_RESPONSE);
    assert_eq!(
        hub.routing_counters().forwarded_packets,
        0,
        "answering for ourselves is not transit"
    );
}
