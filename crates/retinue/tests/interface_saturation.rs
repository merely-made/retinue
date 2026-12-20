use retinue::endpoint::Endpoint;
use retinue::identity::PrivateIdentity;
use retinue::packet::Packet;

fn probe(seq: u8) -> Packet {
    retinue::path::path_request(
        retinue::hash::AddressHash::from_bytes([seq; 16]),
        &[0x5A; 16],
    )
}

#[tokio::test]
async fn a_full_router_queue_drops_packets_without_detaching_the_interface() {
    let endpoint = Endpoint::with_network_stamp_policy(
        PrivateIdentity::from_secret_bytes(&[0x11; 64]),
        retinue::network_stamp::NetworkStampPolicy::rns_1_6_0(),
    );
    let sink = endpoint.attach_interface().sink();

    let burst = 4096;
    for seq in 0..burst {
        assert!(
            sink.deliver(probe(seq as u8)),
            "packet {seq} of {burst} reported the endpoint gone; it is not, the queue is \
             merely full, and treating that as terminal is what detached live radios",
        );
    }

    assert!(
        sink.dropped() > 0,
        "a 4096-packet burst into a 128-deep lane must have dropped something",
    );

    tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    assert!(
        sink.deliver(probe(0xFF)),
        "the interface must still deliver after the burst subsides",
    );
}

#[tokio::test]
async fn a_dropped_endpoint_does_stop_the_interface() {
    let endpoint = Endpoint::with_network_stamp_policy(
        PrivateIdentity::from_secret_bytes(&[0x22; 64]),
        retinue::network_stamp::NetworkStampPolicy::rns_1_6_0(),
    );
    let sink = endpoint.attach_interface().sink();
    assert!(sink.deliver(probe(1)), "alive while the endpoint lives");

    drop(endpoint);
    tokio::time::sleep(std::time::Duration::from_millis(250)).await;

    assert!(
        !sink.deliver(probe(2)),
        "a gone endpoint must report gone, so a carrier stops instead of spinning",
    );
}
