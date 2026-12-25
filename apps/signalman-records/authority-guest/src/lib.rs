wit_bindgen::generate!({
    path: "wit",
    world: "checking-authority-guest",
});

use ::kernel::graph::{Graph, NodeFacetStore};
use exports::mere::script::domain_authority::{Claim, Guest as Authority};
use serde::Deserialize;

use conversation_records as records;

const GRAPH_FORMAT: &str = "mere.graph-snapshot-and-facets/json";

#[derive(Deserialize)]
struct Candidate<S> {
    snapshot: S,
    facets: NodeFacetStore,
}

fn restore(candidate: &[u8]) -> Result<Graph, String> {
    let Candidate { snapshot, facets } = serde_json::from_slice::<Candidate<_>>(candidate)
        .map_err(|error| format!("candidate: {error}"))?;
    let mut graph =
        Graph::try_from_snapshot(&snapshot).map_err(|error| format!("candidate: {error}"))?;
    graph
        .install_facets(facets)
        .map_err(|error| format!("candidate facets: {error:?}"))?;
    Ok(graph)
}

struct Records;

impl Guest for Records {
    fn causal_history() {}
}

impl Authority for Records {
    fn describe() -> Claim {
        Claim {
            domain: records::DOMAIN.into(),
            version: "v1".into(),
            graph_format: GRAPH_FORMAT.into(),
            admission: false,
        }
    }

    fn validate(candidate: Vec<u8>) -> Result<(), String> {
        records::validate(&records::read(&restore(&candidate)?)?)
    }

    fn admit(_: Vec<u8>, _: Vec<u8>) -> Result<(), String> {
        Ok(())
    }
}

mere_records::check_by_changes!(
    Records,
    exports::mere::script::domain_changes,
    |changed: &[_], found: &_| records::VOCABULARY.check(&records::Conversations, changed, found)
);

export!(Records);
