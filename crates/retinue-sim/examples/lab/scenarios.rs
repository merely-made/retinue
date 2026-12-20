use retinue_sim::{Cut, Edge, NodeSpec, Scenario, Send, Timing, Topology};

pub fn topology() -> Topology {
    let edge = |a: &str, b: &str| Edge {
        a: a.into(),
        b: b.into(),
    };
    Topology {
        nodes: ["fire", "church", "water", "ridge", "garage"]
            .into_iter()
            .map(|name| NodeSpec {
                name: name.into(),
                transit: !matches!(name, "fire" | "garage"),
            })
            .collect(),
        edges: vec![
            edge("fire", "church"),
            edge("church", "water"),
            edge("water", "ridge"),
            edge("water", "garage"),
            edge("fire", "water"),
        ],
    }
}

fn shortcut_cut(at: u64) -> Cut {
    Cut {
        at,
        a: "fire".into(),
        b: "water".into(),
    }
}

fn send(at: u64, n: u32) -> Send {
    Send {
        at,
        from: "fire".into(),
        to: "garage".into(),
        payload: format!("message {n}"),
    }
}

pub fn cold() -> Scenario {
    Scenario {
        name: "cold-cut".into(),
        topology: topology(),
        cuts: vec![shortcut_cut(0)],
        sends: vec![send(10_000, 1)],
        timing: Timing::defaults(20_000),
    }
}

pub fn warm() -> Scenario {
    Scenario {
        name: "warm-cut".into(),
        topology: topology(),
        cuts: vec![shortcut_cut(60_000)],
        sends: vec![
            send(10_000, 1),
            send(180_000, 2),
            send(360_000, 3),
            send(540_000, 4),
            send(720_000, 5),
        ],
        timing: Timing::defaults(760_000),
    }
}
