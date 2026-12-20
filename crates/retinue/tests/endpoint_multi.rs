use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};

use retinue::announce_admission::AnnounceIngressPolicy;
use retinue::destination::DestinationName;
use retinue::endpoint::Endpoint;
use retinue::identity::PrivateIdentity;

async fn spawn_leaf(seed: [u8; 64], aspect: &'static str, hub_addr: std::net::SocketAddr) {
    let id = PrivateIdentity::from_secret_bytes(&seed);
    let ep = Endpoint::with_network_stamp_policy(
        id,
        retinue::network_stamp::NetworkStampPolicy::rns_1_6_0(),
    );
    ep.attach_tcp_client(hub_addr).await.unwrap();
    ep.register(DestinationName::new("leaf", [aspect]), aspect.as_bytes());
    tokio::spawn(async move {
        let name = DestinationName::new("leaf", [aspect]);
        for _ in 0..3 {
            ep.announce(&name, aspect.as_bytes());
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
        while let Ok(mut stream) = ep.accept().await {
            tokio::spawn(async move {
                let mut buf = [0u8; 256];
                while let Ok(n) = stream.read(&mut buf).await {
                    if n == 0 {
                        break;
                    }
                    let mut reply = b"echo:".to_vec();
                    reply.extend_from_slice(&buf[..n]);
                    if stream.write_all(&reply).await.is_err() {
                        break;
                    }
                }
            });
        }
    });
}

#[tokio::test]
async fn transport_node_forwards_announces() {
    let no_ingress = AnnounceIngressPolicy {
        enabled: false,
        ..AnnounceIngressPolicy::default()
    };
    let hub = Endpoint::with_network_stamp_policy(
        PrivateIdentity::from_secret_bytes(&[9u8; 64]),
        retinue::network_stamp::NetworkStampPolicy::rns_1_6_0(),
    );
    hub.set_announce_ingress_policy(no_ingress);
    let addr = hub
        .listen_tcp("127.0.0.1:0".parse().unwrap())
        .await
        .unwrap();
    hub.enable_routing();

    let a_id = PrivateIdentity::from_secret_bytes(&[2u8; 64]);
    let a = Endpoint::with_network_stamp_policy(
        a_id.clone(),
        retinue::network_stamp::NetworkStampPolicy::rns_1_6_0(),
    );
    a.set_announce_ingress_policy(no_ingress);
    a.attach_tcp_client(addr).await.unwrap();
    let a_name = DestinationName::new("leaf", ["a"]);
    let a_dest = a_name.destination_hash(a_id.public());

    let b_id = PrivateIdentity::from_secret_bytes(&[3u8; 64]);
    let b = Endpoint::with_network_stamp_policy(
        b_id.clone(),
        retinue::network_stamp::NetworkStampPolicy::rns_1_6_0(),
    );
    b.set_announce_ingress_policy(no_ingress);
    b.attach_tcp_client(addr).await.unwrap();
    let b_name = DestinationName::new("leaf", ["b"]);
    let b_dest = b_name.destination_hash(b_id.public());

    for _ in 0..4 {
        a.announce(&a_name, b"a");
        b.announce(&b_name, b"b");
        tokio::time::sleep(Duration::from_millis(120)).await;
    }

    let deadline = tokio::time::Instant::now() + Duration::from_secs(4);
    while (a.resolve(b_dest).is_none() || b.resolve(a_dest).is_none())
        && tokio::time::Instant::now() < deadline
    {
        let _ = tokio::time::timeout(Duration::from_millis(250), a.next_announcement()).await;
        let _ = tokio::time::timeout(Duration::from_millis(250), b.next_announcement()).await;
    }
    assert!(
        a.resolve(b_dest).is_some(),
        "A should learn B's dest via the hub"
    );
    assert!(
        b.resolve(a_dest).is_some(),
        "B should learn A's dest via the hub"
    );

    assert_eq!(hub.route_to(a_dest).map(|(_, h)| h), Some(0));
    assert_eq!(hub.route_to(b_dest).map(|(_, h)| h), Some(0));
}

#[tokio::test]
async fn link_forwards_through_transport_node() {
    let hub = Endpoint::with_network_stamp_policy(
        PrivateIdentity::from_secret_bytes(&[9u8; 64]),
        retinue::network_stamp::NetworkStampPolicy::rns_1_6_0(),
    );
    let addr = hub
        .listen_tcp("127.0.0.1:0".parse().unwrap())
        .await
        .unwrap();
    hub.enable_routing();

    let b_id = PrivateIdentity::from_secret_bytes(&[3u8; 64]);
    let b = Endpoint::with_network_stamp_policy(
        b_id.clone(),
        retinue::network_stamp::NetworkStampPolicy::rns_1_6_0(),
    );
    b.attach_tcp_client(addr).await.unwrap();
    let b_name = DestinationName::new("leaf", ["b"]);
    let b_dest = b_name.destination_hash(b_id.public());
    b.register(b_name.clone(), b"b");
    tokio::spawn(async move {
        loop {
            let name = DestinationName::new("leaf", ["b"]);
            b.announce(&name, b"b");
            tokio::select! {
                s = b.accept() => {
                    if let Ok(mut stream) = s {
                        tokio::spawn(async move {
                            let mut buf = [0u8; 256];
                            while let Ok(n) = stream.read(&mut buf).await {
                                if n == 0 { break; }
                                let mut r = b"echo:".to_vec();
                                r.extend_from_slice(&buf[..n]);
                                if stream.write_all(&r).await.is_err() { break; }
                            }
                        });
                    }
                }
                _ = tokio::time::sleep(Duration::from_millis(300)) => {}
            }
        }
    });

    let a_id = PrivateIdentity::from_secret_bytes(&[2u8; 64]);
    let a = Endpoint::with_network_stamp_policy(
        a_id.clone(),
        retinue::network_stamp::NetworkStampPolicy::rns_1_6_0(),
    );
    a.attach_tcp_client(addr).await.unwrap();
    let a_name = DestinationName::new("leaf", ["a"]);
    a.register(a_name.clone(), b"a");

    let deadline = tokio::time::Instant::now() + Duration::from_secs(6);
    while a.resolve(b_dest).is_none() && tokio::time::Instant::now() < deadline {
        a.announce(&a_name, b"a");
        let _ = tokio::time::timeout(Duration::from_millis(400), a.next_announcement()).await;
    }
    let identity = a.resolve(b_dest).expect("A learns B through the hub");
    tokio::time::sleep(Duration::from_millis(600)).await;

    let mut stream = tokio::time::timeout(Duration::from_secs(8), a.open(b_dest, identity))
        .await
        .expect("link within timeout")
        .expect("link opens through the hub");
    stream.write_all(b"ping-fwd").await.unwrap();
    stream.flush().await.unwrap();
    let mut buf = [0u8; 256];
    let n = tokio::time::timeout(Duration::from_secs(5), stream.read(&mut buf))
        .await
        .expect("echo within timeout")
        .expect("read ok");
    assert_eq!(
        &buf[..n],
        b"echo:ping-fwd",
        "byte stream traverses the transport node"
    );
}

#[tokio::test]
async fn hub_reaches_two_leaves_over_two_interfaces() {
    let hub_id = PrivateIdentity::from_secret_bytes(&[1u8; 64]);
    let hub = Endpoint::with_network_stamp_policy(
        hub_id,
        retinue::network_stamp::NetworkStampPolicy::rns_1_6_0(),
    );
    let addr = hub
        .listen_tcp("127.0.0.1:0".parse().unwrap())
        .await
        .unwrap();

    spawn_leaf([2u8; 64], "a", addr).await;
    spawn_leaf([3u8; 64], "b", addr).await;

    let mut peers = std::collections::HashMap::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while peers.len() < 2 && tokio::time::Instant::now() < deadline {
        if let Ok(Ok(a)) =
            tokio::time::timeout(Duration::from_secs(2), hub.next_announcement()).await
        {
            peers.insert(a.destination, a.identity);
        }
    }
    assert_eq!(peers.len(), 2, "hub should learn both leaves");
    assert_eq!(hub.interface_count(), 2, "hub should have two interfaces");

    for (dest, identity) in peers {
        let mut stream = hub.open(dest, identity).await.expect("open link");
        let msg = format!("hi-{}", &dest.to_string()[..4]);
        stream.write_all(msg.as_bytes()).await.unwrap();
        stream.flush().await.unwrap();

        let mut buf = [0u8; 256];
        let n = tokio::time::timeout(Duration::from_secs(5), stream.read(&mut buf))
            .await
            .expect("read within timeout")
            .expect("read ok");
        let got = String::from_utf8_lossy(&buf[..n]);
        assert_eq!(
            got,
            format!("echo:{msg}"),
            "each leaf echoes its own stream"
        );
    }
}
