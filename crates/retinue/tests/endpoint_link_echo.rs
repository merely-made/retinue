use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc;

use retinue::destination::DestinationName;
use retinue::endpoint::{Endpoint, InterfaceSink, LinkStream, OutboundPackets};
use retinue::hash::AddressHash;
use retinue::identity::PrivateIdentity;
use retinue::link::{CTX_CHANNEL, CTX_LINKIDENTIFY};
use retinue::packet::{Packet, PacketType};

const WAIT: Duration = Duration::from_secs(5);
const QUIET: Duration = Duration::from_secs(1);
const CTX_DATA: u8 = 0x00;

struct Wire {
    into_a: InterfaceSink,
    into_b: InterfaceSink,
    from_a: mpsc::UnboundedReceiver<Packet>,
    from_b: mpsc::UnboundedReceiver<Packet>,
}

fn wire(a: &Endpoint, b: &Endpoint) -> Wire {
    let (a_out, into_a) = a.attach_interface().split();
    let (b_out, into_b) = b.attach_interface().split();
    let (a_copies, from_a) = mpsc::unbounded_channel();
    let (b_copies, from_b) = mpsc::unbounded_channel();
    tokio::spawn(tap(a_out, into_b.clone(), a_copies));
    tokio::spawn(tap(b_out, into_a.clone(), b_copies));
    Wire {
        into_a,
        into_b,
        from_a,
        from_b,
    }
}

async fn tap(mut out: OutboundPackets, sink: InterfaceSink, copies: mpsc::UnboundedSender<Packet>) {
    while let Some(packet) = out.recv().await {
        if !sink.deliver(packet.clone()) {
            break;
        }
        let _ = copies.send(packet);
    }
}

async fn next_on_link(
    copies: &mut mpsc::UnboundedReceiver<Packet>,
    link: AddressHash,
    context: u8,
) -> Packet {
    tokio::time::timeout(WAIT, async {
        loop {
            let packet = copies.recv().await.expect("the tap stays open");
            if packet.packet_type == PacketType::Data
                && packet.destination == link
                && packet.context == context
            {
                return packet;
            }
        }
    })
    .await
    .expect("the packet reaches the wire")
}

fn relayed(packet: &Packet) -> Packet {
    let mut copy = packet.clone();
    copy.hops += 1;
    assert_eq!(
        copy.hash(),
        packet.hash(),
        "hops are outside the packet hash"
    );
    copy
}

async fn read_n(stream: &mut LinkStream, n: usize) -> String {
    let mut buf = vec![0; n];
    tokio::time::timeout(WAIT, stream.read_exact(&mut buf))
        .await
        .expect("bytes arrive")
        .expect("stream stays open");
    String::from_utf8_lossy(&buf).into_owned()
}

fn drops(endpoint: &Endpoint) -> (u64, u64) {
    let counters = endpoint.routing_counters();
    (counters.own_echo_dropped, counters.duplicate_dropped)
}

async fn write(stream: &mut LinkStream, bytes: &[u8]) {
    stream.write_all(bytes).await.unwrap();
    stream.flush().await.unwrap();
}

fn identity(seed: u8) -> PrivateIdentity {
    PrivateIdentity::from_secret_bytes(&[seed; 64])
}

async fn best_effort() -> (Endpoint, Endpoint, Wire, LinkStream, LinkStream) {
    let a = Endpoint::with_network_stamp_policy(
        identity(0x11),
        retinue::network_stamp::NetworkStampPolicy::rns_1_6_0(),
    );
    let b_id = identity(0x22);
    let b = Endpoint::with_network_stamp_policy(
        b_id.clone(),
        retinue::network_stamp::NetworkStampPolicy::rns_1_6_0(),
    );
    let name = DestinationName::new("retinue", ["echo"]);
    let dest = name.destination_hash(b_id.public());
    b.register(name, b"");
    let w = wire(&a, &b);
    let a_stream = tokio::time::timeout(WAIT, a.open(dest, *b_id.public()))
        .await
        .expect("link opens")
        .unwrap();
    let b_stream = tokio::time::timeout(WAIT, b.accept())
        .await
        .expect("link accepted")
        .unwrap();
    (a, b, w, a_stream, b_stream)
}

async fn reliable() -> (Endpoint, Endpoint, Wire, LinkStream, LinkStream) {
    let a = Endpoint::with_network_stamp_policy(
        identity(0x11),
        retinue::network_stamp::NetworkStampPolicy::rns_1_6_0(),
    );
    let b_id = identity(0x22);
    let b = Endpoint::with_network_stamp_policy(
        b_id.clone(),
        retinue::network_stamp::NetworkStampPolicy::rns_1_6_0(),
    );
    let name = DestinationName::new("retinue", ["echo"]);
    let dest = name.destination_hash(b_id.public());
    b.register_reliable(name, b"");
    let w = wire(&a, &b);
    let a_stream = tokio::time::timeout(WAIT, a.open_reliable(dest, *b_id.public()))
        .await
        .expect("link opens")
        .unwrap();
    let b_stream = tokio::time::timeout(WAIT, b.accept_reliable())
        .await
        .expect("link accepted")
        .unwrap();
    (a, b, w, a_stream, b_stream)
}

#[tokio::test]
async fn own_link_data_echoed_by_a_relay_is_not_received() {
    let (a, b, mut w, mut a_stream, mut b_stream) = best_effort().await;
    let link = a_stream.link_id();

    write(&mut a_stream, b"from A").await;
    let own = next_on_link(&mut w.from_a, link, CTX_DATA).await;
    assert!(w.into_a.deliver(relayed(&own)));
    assert_eq!(read_n(&mut b_stream, 6).await, "from A", "B hears A once");

    write(&mut b_stream, b"from B").await;
    assert_eq!(
        read_n(&mut a_stream, 6).await,
        "from B",
        "A must not surface its own payload as received data"
    );
    assert_eq!(drops(&a), (1, 0), "the echo counts once, as A's own");
    assert_eq!(drops(&b), (0, 0), "B's delivered packet is not counted");

    write(&mut b_stream, b"from A").await;
    assert_eq!(read_n(&mut a_stream, 6).await, "from A");
    assert_eq!(drops(&a), (1, 0), "a delivered packet is not counted");

    let reply = next_on_link(&mut w.from_b, link, CTX_DATA).await;
    assert!(w.into_b.deliver(relayed(&reply)));
    write(&mut a_stream, b"next A").await;
    assert_eq!(read_n(&mut b_stream, 6).await, "next A");
    assert_eq!(drops(&b), (1, 0));
    assert_eq!(drops(&a), (1, 0));
}

#[tokio::test]
async fn own_channel_message_echoed_by_a_relay_is_not_received() {
    let (a, b, mut w, mut a_stream, mut b_stream) = reliable().await;
    let link = a_stream.link_id();

    write(&mut a_stream, b"from A").await;
    let own = next_on_link(&mut w.from_a, link, CTX_CHANNEL).await;
    assert!(w.into_a.deliver(relayed(&own)));
    assert_eq!(read_n(&mut b_stream, 6).await, "from A", "B hears A once");

    write(&mut b_stream, b"from B").await;
    assert_eq!(
        read_n(&mut a_stream, 6).await,
        "from B",
        "A must not take its own sequence 0 for the far end's, nor lose the far end's"
    );
    assert_eq!(drops(&a), (1, 0), "the echo counts once, as A's own");

    assert!(w.into_a.deliver(relayed(&own)));
    write(&mut a_stream, b"next A").await;
    assert_eq!(read_n(&mut b_stream, 6).await, "next A");
    write(&mut b_stream, b"next B").await;
    assert_eq!(read_n(&mut a_stream, 6).await, "next B");
    assert_eq!(drops(&a), (2, 0), "the late copy counts once more");
    assert_eq!(drops(&b), (0, 0), "B's delivered packets are not counted");
}

#[tokio::test]
async fn far_end_link_data_heard_twice_is_received_once() {
    let (a, b, mut w, mut a_stream, mut b_stream) = best_effort().await;
    let link = a_stream.link_id();

    write(&mut b_stream, b"from B").await;
    let theirs = next_on_link(&mut w.from_b, link, CTX_DATA).await;
    assert!(w.into_a.deliver(theirs.clone()));
    assert!(w.into_a.deliver(relayed(&theirs)));
    write(&mut b_stream, b"second").await;

    assert_eq!(
        read_n(&mut a_stream, 12).await,
        "from Bsecond",
        "each far-end packet reaches the application once"
    );
    assert_eq!(drops(&a), (0, 2), "each copy counts once, as a duplicate");
    assert_eq!(drops(&b), (0, 0), "A's delivered packets are not counted");
}

#[tokio::test]
async fn far_end_channel_message_heard_twice_is_received_once() {
    let (a, b, mut w, mut a_stream, mut b_stream) = reliable().await;
    let link = a_stream.link_id();

    write(&mut b_stream, b"from B").await;
    let theirs = next_on_link(&mut w.from_b, link, CTX_CHANNEL).await;
    assert!(w.into_a.deliver(theirs.clone()));
    assert!(w.into_a.deliver(relayed(&theirs)));
    write(&mut b_stream, b"second").await;

    assert_eq!(
        read_n(&mut a_stream, 12).await,
        "from Bsecond",
        "each far-end Channel message reaches the application once"
    );
    assert_eq!(drops(&a), (0, 2), "each copy counts once, as a duplicate");
    assert_eq!(drops(&b), (0, 0), "A's delivered packets are not counted");
}

#[tokio::test]
async fn identify_re_sends_are_new_packets() {
    let (_a, b, mut w, mut a_stream, mut b_stream) = reliable().await;
    let link = a_stream.link_id();

    let mut sends = Vec::new();
    while let Ok(packet) = tokio::time::timeout(QUIET, w.from_a.recv()).await {
        let packet = packet.expect("the tap stays open");
        if packet.destination == link && packet.context == CTX_LINKIDENTIFY {
            sends.push(packet);
        }
    }
    assert!(
        sends.len() > 1,
        "A re-sends its IDENTIFY: {} sent",
        sends.len()
    );

    write(&mut a_stream, b"after").await;
    assert_eq!(read_n(&mut b_stream, 5).await, "after");
    assert_eq!(
        drops(&b),
        (0, 0),
        "{} IDENTIFY sends, none a duplicate",
        sends.len()
    );

    let mut hashes: Vec<_> = sends.iter().map(Packet::hash).collect();
    hashes.sort_unstable();
    hashes.dedup();
    assert_eq!(hashes.len(), sends.len(), "each send is a new packet");

    let learned = b
        .link_facts()
        .into_iter()
        .find(|fact| fact.id == link)
        .expect("B holds the link")
        .remote
        .identity;
    assert_eq!(learned, Some(*identity(0x11).public()), "B learns A");
}
