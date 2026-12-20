use super::*;

#[tokio::test]
async fn accepted_links_report_their_own_interface() {
    let hub_id = PrivateIdentity::from_secret_bytes(&[9u8; 64]);
    let hub = Endpoint::with_network_stamp_policy(
        hub_id.clone(),
        retinue::network_stamp::NetworkStampPolicy::rns_1_6_0(),
    );
    let addr = hub
        .listen_tcp("127.0.0.1:0".parse().unwrap())
        .await
        .unwrap();
    let hub_name = DestinationName::new("hub", ["svc"]);
    let hub_dest = hub_name.destination_hash(hub_id.public());
    hub.register(hub_name.clone(), b"svc");

    let a = Endpoint::with_network_stamp_policy(
        PrivateIdentity::from_secret_bytes(&[2u8; 64]),
        retinue::network_stamp::NetworkStampPolicy::rns_1_6_0(),
    );
    a.attach_tcp_client(addr).await.unwrap();
    let b = Endpoint::with_network_stamp_policy(
        PrivateIdentity::from_secret_bytes(&[3u8; 64]),
        retinue::network_stamp::NetworkStampPolicy::rns_1_6_0(),
    );
    b.attach_tcp_client(addr).await.unwrap();

    for _ in 0..4 {
        hub.announce(&hub_name, b"svc");
        tokio::time::sleep(Duration::from_millis(120)).await;
    }
    await_resolve(&a, hub_dest).await;
    await_resolve(&b, hub_dest).await;

    let hub_identity = *hub_id.public();
    let _a_stream = a.open(hub_dest, hub_identity).await.unwrap();
    let first = tokio::time::timeout(Duration::from_secs(5), hub.accept_on_any())
        .await
        .expect("first accept should not time out")
        .unwrap();

    let _b_stream = b.open(hub_dest, hub_identity).await.unwrap();
    let second = tokio::time::timeout(Duration::from_secs(5), hub.accept_on_any())
        .await
        .expect("second accept should not time out")
        .unwrap();

    assert_eq!(
        first.interface,
        first.stream.interface(),
        "Accepted.interface must agree with LinkStream::interface"
    );
    assert_eq!(second.interface, second.stream.interface());

    assert_ne!(
        first.interface, second.interface,
        "links from different interfaces must report different ingress"
    );

    assert_eq!(first.destination, hub_dest);
    assert_eq!(second.destination, hub_dest);
}

#[tokio::test]
async fn links_from_one_peer_share_an_interface() {
    let hub_id = PrivateIdentity::from_secret_bytes(&[11u8; 64]);
    let hub = Endpoint::with_network_stamp_policy(
        hub_id.clone(),
        retinue::network_stamp::NetworkStampPolicy::rns_1_6_0(),
    );
    let addr = hub
        .listen_tcp("127.0.0.1:0".parse().unwrap())
        .await
        .unwrap();
    let hub_name = DestinationName::new("hub", ["twice"]);
    let hub_dest = hub_name.destination_hash(hub_id.public());
    hub.register(hub_name.clone(), b"twice");

    let leaf = Endpoint::with_network_stamp_policy(
        PrivateIdentity::from_secret_bytes(&[12u8; 64]),
        retinue::network_stamp::NetworkStampPolicy::rns_1_6_0(),
    );
    leaf.attach_tcp_client(addr).await.unwrap();
    for _ in 0..4 {
        hub.announce(&hub_name, b"twice");
        tokio::time::sleep(Duration::from_millis(120)).await;
    }
    await_resolve(&leaf, hub_dest).await;

    let hub_identity = *hub_id.public();
    let _one = leaf.open(hub_dest, hub_identity).await.unwrap();
    let first = tokio::time::timeout(Duration::from_secs(5), hub.accept_on_any())
        .await
        .expect("first accept")
        .unwrap();
    let _two = leaf.open(hub_dest, hub_identity).await.unwrap();
    let second = tokio::time::timeout(Duration::from_secs(5), hub.accept_on_any())
        .await
        .expect("second accept")
        .unwrap();

    assert_eq!(
        first.interface, second.interface,
        "two links over one bearer share ingress"
    );
}

#[tokio::test]
async fn reliable_accept_preserves_the_same_ingress_as_best_effort() {
    let hub_id = PrivateIdentity::from_secret_bytes(&[21u8; 64]);
    let hub = Endpoint::with_network_stamp_policy(
        hub_id.clone(),
        retinue::network_stamp::NetworkStampPolicy::rns_1_6_0(),
    );
    let addr = hub
        .listen_tcp("127.0.0.1:0".parse().unwrap())
        .await
        .unwrap();

    let be_name = DestinationName::new("hub", ["besteffort"]);
    let be_dest = be_name.destination_hash(hub_id.public());
    hub.register(be_name.clone(), b"be");
    let rel_name = DestinationName::new("hub", ["reliable"]);
    let rel_dest = rel_name.destination_hash(hub_id.public());
    hub.register_reliable(rel_name.clone(), b"rel");

    let leaf = Endpoint::with_network_stamp_policy(
        PrivateIdentity::from_secret_bytes(&[22u8; 64]),
        retinue::network_stamp::NetworkStampPolicy::rns_1_6_0(),
    );
    let leaf_iface = leaf.attach_tcp_client(addr).await.unwrap();
    for _ in 0..4 {
        hub.announce(&be_name, b"be");
        hub.announce(&rel_name, b"rel");
        tokio::time::sleep(Duration::from_millis(120)).await;
    }
    await_resolve(&leaf, be_dest).await;
    await_resolve(&leaf, rel_dest).await;

    let hub_identity = *hub_id.public();

    let _be_client = leaf.open(be_dest, hub_identity).await.unwrap();
    let be_accepted = tokio::time::timeout(Duration::from_secs(5), hub.accept_on_any())
        .await
        .expect("best-effort accept should not time out")
        .unwrap();

    let rel_client = leaf.open_reliable(rel_dest, hub_identity).await.unwrap();
    let rel_accepted = tokio::time::timeout(Duration::from_secs(10), hub.accept_reliable_on_any())
        .await
        .expect("reliable accept should not time out")
        .unwrap();

    assert_eq!(
        rel_accepted.interface, be_accepted.interface,
        "a reliable accept must report the same ingress as a best-effort accept \
         over the same bearer"
    );
    assert_eq!(
        rel_accepted.destination, rel_dest,
        "reliable dispatch retains the destination it targeted"
    );
    assert_eq!(
        rel_client.interface(),
        leaf_iface,
        "an outbound reliable stream reports the interface it was opened over"
    );
}

#[tokio::test]
async fn outbound_stream_reports_its_interface() {
    let hub_id = PrivateIdentity::from_secret_bytes(&[31u8; 64]);
    let hub = Endpoint::with_network_stamp_policy(
        hub_id.clone(),
        retinue::network_stamp::NetworkStampPolicy::rns_1_6_0(),
    );
    let addr = hub
        .listen_tcp("127.0.0.1:0".parse().unwrap())
        .await
        .unwrap();
    let hub_name = DestinationName::new("hub", ["out"]);
    let hub_dest = hub_name.destination_hash(hub_id.public());
    hub.register(hub_name.clone(), b"out");

    let leaf = Endpoint::with_network_stamp_policy(
        PrivateIdentity::from_secret_bytes(&[32u8; 64]),
        retinue::network_stamp::NetworkStampPolicy::rns_1_6_0(),
    );
    let iface = leaf.attach_tcp_client(addr).await.unwrap();
    for _ in 0..4 {
        hub.announce(&hub_name, b"out");
        tokio::time::sleep(Duration::from_millis(120)).await;
    }
    await_resolve(&leaf, hub_dest).await;

    let stream = leaf.open(hub_dest, *hub_id.public()).await.unwrap();
    assert_eq!(
        stream.interface(),
        iface,
        "an outbound stream reports the interface it was opened over"
    );
}
