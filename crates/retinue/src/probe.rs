use core::cell::Cell;

#[derive(Clone, Copy, Debug)]
pub(crate) enum Probe {
    PacketHash,
    AnnounceVerify,
    LinkProve,
    TokenKeying,
    ReliableSweep,
}

const PROBES: usize = 5;

std::thread_local! {
    static COUNTS: Cell<[u32; PROBES]> = const { Cell::new([0; PROBES]) };
}

pub(crate) fn hit(probe: Probe) {
    COUNTS.with(|counts| {
        let mut all = counts.get();
        all[probe as usize] += 1;
        counts.set(all);
    });
}

pub(crate) fn take(probe: Probe) -> u32 {
    COUNTS.with(|counts| {
        let mut all = counts.get();
        let n = core::mem::take(&mut all[probe as usize]);
        counts.set(all);
        n
    })
}
