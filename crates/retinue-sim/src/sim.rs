mod events;
mod perform;
mod report;
mod state;

use retinue::node::InterfaceId;

use crate::scenario::Scenario;
use crate::trace::Trace;
use state::Sim;

const RADIO: InterfaceId = 0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SimError {
    DuplicateNode(String),
    BadNodeName(String),
    UnknownNode(String),
    NoSuchEdge(String, String),
    ActionsOverflowed {
        node: String,
        t: u64,
    },
    Undecodable {
        frame: u32,
    },
    Timebase,
}

impl core::fmt::Display for SimError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for SimError {}

pub fn run(scenario: &Scenario) -> Result<Trace, SimError> {
    run_with::<32, 8, 4, 16>(scenario)
}

pub fn run_with<
    const PEERS: usize,
    const ACTIONS: usize,
    const LINKS: usize,
    const ROUTES: usize,
>(
    scenario: &Scenario,
) -> Result<Trace, SimError> {
    Sim::<PEERS, ACTIONS, LINKS, ROUTES>::new(scenario)?.run()
}
