use retinue::announce::{self, AnnounceBlob, RAND_HASH_LEN};
use retinue::destination::DestinationName;
use retinue::identity::PrivateIdentity;
use retinue::node::Node;

fn flood_identity(index: u8) -> PrivateIdentity {
    let mut seed = [0x50_u8; 64];
    seed[1] = index;
    PrivateIdentity::from_secret_bytes(&seed)
}

#[test]
fn a_flood_fills_the_book_to_its_cap_and_evictions_are_counted() {
    let mut node = Node::<32, 8, 4>::new(
        PrivateIdentity::from_secret_bytes(&[0x99; 64]),
        DestinationName::new("retinue", ["node"]).name_hash(),
    );

    let mut destinations = Vec::new();
    for index in 0..40u8 {
        let identity = flood_identity(index);
        let name = DestinationName::new("retinue", ["floodpeer"]);
        let mut rand_hash = [0_u8; RAND_HASH_LEN];
        rand_hash[..4].copy_from_slice(&u32::from(index).to_le_bytes());
        let blob = AnnounceBlob::from_wire(rand_hash);
        let packet = announce::build(&identity, name.name_hash(), &blob, None, &[]);
        destinations.push(packet.destination);
        let _ = node.ingest(0, &packet, 0);
    }

    assert_eq!(
        node.peers().len(),
        32,
        "the book holds exactly its capacity"
    );
    assert_eq!(node.peers().evicted(), 8, "every eviction is counted");
    assert_eq!(node.refused_peers(), 0);
    for destination in destinations {
        if node.next_hop(destination, 0).is_some() {
            assert!(
                node.peers().knows(destination),
                "a routed peer is never evicted"
            );
        }
    }
}
