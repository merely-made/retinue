use super::*;

#[test]
fn a_lost_part_is_re_requested_on_poll() {
    let (mut a, mut b, id) = linked();
    let _ = b.poll(0, IFACE, Some(&blob([0; RAND_HASH_LEN])));
    let payload: Vec<u8> = (0..1_024u32).map(|i| (i.wrapping_mul(7)) as u8).collect();

    let started = a
        .publish(
            id,
            IFACE,
            &payload,
            [0xEE; 4],
            &[7; crate::token::IV_LEN],
            0,
        )
        .unwrap();

    let advertisement = sent(&started).unwrap();
    let request = sent(&b.ingest(IFACE, &advertisement, 0)).unwrap();
    let parts: Vec<Packet> = a
        .ingest(IFACE, &request, 0)
        .into_iter()
        .filter_map(|x| match x {
            Action::Send { packet, .. } => Some(packet),
            _ => None,
        })
        .collect();
    assert!(parts.len() >= 2, "the window carries several parts");
    let mut arrived = Vec::new();
    for (index, part) in parts.iter().enumerate() {
        if index == 1 {
            continue;
        }
        arrived.extend(b.ingest(IFACE, part, 0));
    }
    assert!(
        !arrived.iter().any(|x| matches!(x, Action::Send { .. })),
        "with a part outstanding, b waits rather than re-requesting early"
    );
    assert!(b.transfer_active(id), "the transfer is stalled, not dead");

    let due = b.resource_deadline().expect("the part timeout runs");
    assert!(
        b.poll(due - 1, IFACE, Some(&blob([0; RAND_HASH_LEN])))
            .is_empty(),
        "no retry before its time"
    );
    let retry = sent(&b.poll(due, IFACE, Some(&blob([0; RAND_HASH_LEN]))))
        .expect("the poll re-requests the missing part");

    let served: Vec<Packet> = a
        .ingest(IFACE, &retry, 0)
        .into_iter()
        .filter_map(|x| match x {
            Action::Send { packet, .. } => Some(packet),
            _ => None,
        })
        .collect();
    let mut done = Vec::new();
    for part in &served {
        done.extend(b.ingest(IFACE, part, 0));
    }
    let mut to_a: Vec<Packet> = done
        .iter()
        .filter_map(|x| match x {
            Action::Send { packet, .. } => Some(packet.clone()),
            _ => None,
        })
        .collect();
    let mut received: Vec<Vec<u8>> = done
        .iter()
        .filter_map(|x| match x {
            Action::Resource { data, .. } => Some(data.clone()),
            _ => None,
        })
        .collect();
    for _ in 0..16 {
        if to_a.is_empty() {
            break;
        }
        let mut to_b = Vec::new();
        for packet in to_a.drain(..) {
            for action in a.ingest(IFACE, &packet, 0) {
                if let Action::Send { packet, .. } = action {
                    to_b.push(packet);
                }
            }
        }
        for packet in to_b {
            for action in b.ingest(IFACE, &packet, 0) {
                match action {
                    Action::Send { packet, .. } => to_a.push(packet),
                    Action::Resource { data, .. } => received.push(data),
                    _ => {}
                }
            }
        }
    }
    assert_eq!(received, vec![payload], "byte for byte, after the loss");
    assert!(
        !b.transfer_active(id),
        "and the receiver slot is free again"
    );
}

#[test]
fn a_lost_advertisement_is_re_offered_on_poll() {
    let (mut a, mut b, id) = linked();
    let _ = a.poll(0, IFACE, Some(&blob([0; RAND_HASH_LEN])));
    let payload: Vec<u8> = (0..600u32).map(|i| i as u8).collect();

    let _ = a
        .publish(
            id,
            IFACE,
            &payload,
            [0xEF; 4],
            &[8; crate::token::IV_LEN],
            0,
        )
        .unwrap();
    assert!(a.transfer_active(id));

    let due = a.resource_deadline().expect("the advertisement timer runs");
    let again = a
        .poll(due, IFACE, Some(&blob([0; RAND_HASH_LEN])))
        .into_iter()
        .find_map(|action| match action {
            Action::Send { packet, .. } if packet.context == link::CTX_RESOURCE_ADV => Some(packet),
            _ => None,
        })
        .expect("the poll re-advertises the unanswered offer");
    let request = sent(&b.ingest(IFACE, &again, 0));
    assert!(request.is_some(), "and the re-offer starts the transfer");
}

#[test]
fn derived_ivs_never_repeat_across_calls() {
    let (mut a, mut b, id) = linked();
    let payload: Vec<u8> = (0..600u32).map(|i| i as u8).collect();

    let started = a
        .publish(
            id,
            IFACE,
            &payload,
            [0xAA; 4],
            &[9; crate::token::IV_LEN],
            0,
        )
        .unwrap();
    let advertisement = sent(&started).unwrap();
    let first = sent(&b.ingest(IFACE, &advertisement, 0)).expect("first request");
    let due = b.resource_deadline().unwrap();
    let second = sent(&b.poll(due, IFACE, None)).expect("second request");
    assert_ne!(
        first.payload, second.payload,
        "the same request sealed twice must differ, or the IV repeated"
    );
}

#[test]
fn closing_a_link_discards_its_transfer() {
    let (mut a, mut b, id) = linked();
    let payload: Vec<u8> = (0..3_000u32).map(|i| i as u8).collect();

    let started = a
        .publish(
            id,
            IFACE,
            &payload,
            [0xAB; 4],
            &[5; crate::token::IV_LEN],
            0,
        )
        .unwrap();
    let advertisement = sent(&started).unwrap();
    b.ingest(IFACE, &advertisement, 0);
    assert!(b.transfer_active(id), "b is mid-transfer");

    let close = a
        .links
        .iter()
        .find(|(l, _, _)| l.id() == id)
        .map(|(l, _, _)| l.close_packet(&[9; crate::token::IV_LEN]))
        .unwrap();
    let actions = b.ingest(IFACE, &close, 0);

    assert!(actions.iter().any(|x| matches!(x, Action::LinkDown { .. })));
    assert!(!b.transfer_active(id), "the transfer went with the link");
    assert_eq!(b.link_count(), 0);
}

#[test]
fn a_second_publish_on_a_busy_link_is_refused() {
    let (mut a, _b, id) = linked();
    let payload = vec![1_u8; 1_000];

    assert!(
        a.publish(id, IFACE, &payload, [1; 4], &[1; crate::token::IV_LEN], 0)
            .is_some(),
        "the first publish starts"
    );
    assert!(
        a.publish(id, IFACE, &payload, [2; 4], &[2; crate::token::IV_LEN], 0)
            .is_none(),
        "the second is refused while the first runs"
    );
}
