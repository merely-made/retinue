use alloc::collections::BTreeMap;
use alloc::format;
use alloc::vec::Vec;
use core::fmt;
use std::io;
use std::time::Duration;

use crate::destination::DestinationName;
use crate::endpoint::{
    AcceptedResource, Endpoint, PayloadMode, ReceivedRequest, ResourceReceiveLimits,
    ResourceSession, ResourceTransferConfig,
};
use crate::hash::AddressHash;
use crate::identity::Identity;
use crate::request::{Request, Response};

pub const NODE_NAME: &str = "nomadnetwork";
pub const NODE_ASPECT: &str = "node";
pub const INDEX_PATH: &[u8] = b"/page/index.mu";

pub fn page_path_hash(path: &[u8]) -> AddressHash {
    AddressHash::of(path)
}

#[derive(Clone, Copy, Debug)]
pub struct StaticPageConfig {
    pub max_page_bytes: usize,
    pub transfer: ResourceTransferConfig,
}

#[derive(Clone, Copy, Debug)]
pub struct FetchPageConfig {
    pub max_page_bytes: usize,
    pub transfer: ResourceTransferConfig,
}

impl Default for FetchPageConfig {
    fn default() -> Self {
        Self {
            max_page_bytes: StaticPageConfig::default().max_page_bytes,
            transfer: StaticPageConfig::default().transfer,
        }
    }
}

impl Default for StaticPageConfig {
    fn default() -> Self {
        Self {
            max_page_bytes: 4 * 1024 * 1024,
            transfer: ResourceTransferConfig {
                timeout: Duration::from_secs(60),
                ..ResourceTransferConfig::default()
            },
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ServedPage {
    pub path_hash: AddressHash,
    pub body_bytes: usize,
    pub mode: PayloadMode,
}

#[derive(Clone, Debug)]
pub struct StaticNode {
    name: DestinationName,
    pages: BTreeMap<AddressHash, Vec<u8>>,
    config: StaticPageConfig,
    app_data: Vec<u8>,
}

impl Default for StaticNode {
    fn default() -> Self {
        Self::new()
    }
}

impl StaticNode {
    pub fn new() -> Self {
        Self {
            name: DestinationName::new(NODE_NAME, [NODE_ASPECT]),
            pages: BTreeMap::new(),
            config: StaticPageConfig::default(),
            app_data: Vec::new(),
        }
    }

    pub fn config(&self) -> StaticPageConfig {
        self.config
    }

    pub fn set_config(&mut self, config: StaticPageConfig) {
        self.config = config;
    }

    pub fn set_app_data(&mut self, app_data: Vec<u8>) {
        self.app_data = app_data;
    }

    pub fn name(&self) -> &DestinationName {
        &self.name
    }

    pub fn destination(&self, identity: &Identity) -> AddressHash {
        self.name.destination_hash(identity)
    }

    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    pub fn insert_page(&mut self, path: &[u8], body: Vec<u8>) -> Result<(), PageError> {
        validate_path(path)?;
        if body.len() > self.config.max_page_bytes {
            return Err(PageError::BodyTooLarge {
                actual: body.len(),
                maximum: self.config.max_page_bytes,
            });
        }
        self.pages.insert(page_path_hash(path), body);
        Ok(())
    }

    pub fn register(&self, endpoint: &Endpoint) {
        endpoint.register_resource(self.name.clone(), &self.app_data);
    }

    pub async fn serve_once(
        &self,
        endpoint: &Endpoint,
    ) -> io::Result<(ResourceSession, ServedPage)> {
        let mut accepted = endpoint.accept_resource().await?;
        let page = self.serve_accepted(endpoint, &mut accepted).await?;
        Ok((accepted.session, page))
    }

    pub async fn serve_accepted(
        &self,
        endpoint: &Endpoint,
        accepted: &mut AcceptedResource,
    ) -> io::Result<ServedPage> {
        if accepted.destination != self.destination(endpoint.identity()) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "unexpected Nomad Network destination",
            ));
        }
        self.serve_request(&mut accepted.session).await
    }

    pub async fn serve_request(&self, session: &mut ResourceSession) -> io::Result<ServedPage> {
        session.set_config(self.config.transfer);
        let received = session.receive_request().await?;
        self.respond_to_request(session, received).await
    }

    pub async fn respond_to_request(
        &self,
        session: &mut ResourceSession,
        received: ReceivedRequest,
    ) -> io::Result<ServedPage> {
        session.set_config(self.config.transfer);
        let request = received.request;
        if !request.data.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "static page request carries unexpected data",
            ));
        }
        let Some(body) = self.pages.get(&request.path_hash) else {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "static page not registered",
            ));
        };
        let body_len = body.len();
        let mode = session
            .respond_auto(received.request_id, body.clone())
            .await?;
        Ok(ServedPage {
            path_hash: request.path_hash,
            body_bytes: body_len,
            mode,
        })
    }
}

pub async fn fetch_page(
    endpoint: &Endpoint,
    destination: AddressHash,
    peer: Identity,
    path: &[u8],
) -> io::Result<Vec<u8>> {
    fetch_page_with_config(
        endpoint,
        destination,
        peer,
        path,
        FetchPageConfig::default(),
    )
    .await
}

pub async fn fetch_page_with_config(
    endpoint: &Endpoint,
    destination: AddressHash,
    peer: Identity,
    path: &[u8],
    config: FetchPageConfig,
) -> io::Result<Vec<u8>> {
    fetch_page_with_limits(
        endpoint,
        destination,
        peer,
        path,
        config,
        ResourceReceiveLimits::default(),
    )
    .await
}

pub async fn fetch_page_with_limits(
    endpoint: &Endpoint,
    destination: AddressHash,
    peer: Identity,
    path: &[u8],
    config: FetchPageConfig,
    limits: ResourceReceiveLimits,
) -> io::Result<Vec<u8>> {
    validate_path(path).map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))?;
    let packed = Request::pack_without_data(path, 0.0);
    let mut session = endpoint.open_resource(destination, peer).await?;
    session.set_config(config.transfer);
    let raw = session.request_raw_with_limits(&packed, limits).await?;
    Response::unpack_with_limit(&raw.packed, config.max_page_bytes)
        .map(|response| response.data)
        .map_err(|error| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                match error {
                    crate::Error::CapacityExceeded => {
                        format!("page response exceeds {} byte cap", config.max_page_bytes)
                    }
                    _ => "invalid byte response payload".into(),
                },
            )
        })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageError {
    InvalidPath,
    BodyTooLarge { actual: usize, maximum: usize },
}

impl fmt::Display for PageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidPath => f.write_str("page path must be absolute, non-empty, and NUL-free"),
            Self::BodyTooLarge { actual, maximum } => {
                write!(f, "page body is {actual} bytes, maximum is {maximum}")
            }
        }
    }
}

impl std::error::Error for PageError {}

fn validate_path(path: &[u8]) -> Result<(), PageError> {
    if path.is_empty() || path[0] != b'/' || path.contains(&0) {
        return Err(PageError::InvalidPath);
    }
    Ok(())
}

#[cfg(test)]
#[path = "nomadnet_limits_tests.rs"]
mod limits_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::identity::PrivateIdentity;
    use alloc::string::ToString;
    use alloc::vec;

    #[test]
    fn stock_index_path_hash_is_stable() {
        assert_eq!(
            page_path_hash(INDEX_PATH).to_string(),
            "fb40abf359b3f25fa0086107c5eee516"
        );
    }

    #[test]
    fn registry_keeps_opaque_page_bytes_by_path_hash() {
        let mut node = StaticNode::new();
        node.insert_page(INDEX_PATH, b"Native Retinue page\n".to_vec())
            .unwrap();
        assert_eq!(node.page_count(), 1);
        assert_eq!(
            node.pages.get(&page_path_hash(INDEX_PATH)).unwrap(),
            b"Native Retinue page\n"
        );
    }

    #[test]
    fn registry_rejects_unsafe_or_oversize_pages() {
        let mut node = StaticNode::new();
        assert_eq!(
            node.insert_page(b"page/index.mu", Vec::new()),
            Err(PageError::InvalidPath)
        );
        assert_eq!(
            node.insert_page(b"/page/\0.mu", Vec::new()),
            Err(PageError::InvalidPath)
        );
        node.set_config(StaticPageConfig {
            max_page_bytes: 3,
            ..node.config()
        });
        assert_eq!(
            node.insert_page(b"/page/x.mu", b"four".to_vec()),
            Err(PageError::BodyTooLarge {
                actual: 4,
                maximum: 3
            })
        );
    }

    #[tokio::test]
    async fn a_page_fetch_puts_nil_in_the_request_data_slot() {
        let mut node = StaticNode::new();
        node.insert_page(INDEX_PATH, b"nil page\n".to_vec())
            .unwrap();

        let server = Endpoint::with_network_stamp_policy(
            PrivateIdentity::from_secret_bytes(&[0x68; 64]),
            crate::network_stamp::NetworkStampPolicy::rns_1_6_0(),
        );
        let destination = node.destination(server.identity());
        let peer = *server.identity();
        let addr = server
            .listen_tcp("127.0.0.1:0".parse().unwrap())
            .await
            .unwrap();
        node.register(&server);
        let server_task = tokio::spawn(async move {
            let mut accepted = server.accept_resource().await.unwrap();
            let raw = accepted.session.receive_raw_request().await.unwrap();
            let received = ReceivedRequest {
                request: Request::unpack(&raw.packed).unwrap(),
                request_id: raw.request_id,
                peer: raw.peer,
            };
            node.respond_to_request(&mut accepted.session, received)
                .await
                .unwrap();
            (raw.packed, accepted.session, server)
        });

        let client = Endpoint::with_network_stamp_policy(
            PrivateIdentity::from_secret_bytes(&[0x69; 64]),
            crate::network_stamp::NetworkStampPolicy::rns_1_6_0(),
        );
        client.attach_tcp_client(addr).await.unwrap();
        let body = fetch_page(&client, destination, peer, INDEX_PATH)
            .await
            .unwrap();
        assert_eq!(body, b"nil page\n");

        let (packed, _session, _server) = server_task.await.unwrap();
        assert_eq!(packed.len(), 1 + 9 + 18 + 1);
        assert_eq!(packed.last(), Some(&0xc0));
        let request = Request::unpack(&packed).unwrap();
        assert!(request.data.is_empty());
        assert_eq!(request.path_hash, page_path_hash(INDEX_PATH));
        client.close();
    }

    #[tokio::test]
    async fn loopback_adapter_serves_pages_and_refuses_unregistered_requests() {
        let mut node = StaticNode::new();
        node.insert_page(INDEX_PATH, b"small page\n".to_vec())
            .unwrap();
        node.insert_page(b"/page/large.mu", vec![b'x'; 128 * 1024])
            .unwrap();

        let server = Endpoint::with_network_stamp_policy(
            PrivateIdentity::from_secret_bytes(&[0x66; 64]),
            crate::network_stamp::NetworkStampPolicy::rns_1_6_0(),
        );
        let destination = node.destination(server.identity());
        let peer = *server.identity();
        let addr = server
            .listen_tcp("127.0.0.1:0".parse().unwrap())
            .await
            .unwrap();
        node.register(&server);
        let server_task = tokio::spawn(async move {
            let mut results = Vec::new();
            for _ in 0..4 {
                results.push(node.serve_once(&server).await);
            }
            results
        });

        let client = Endpoint::with_network_stamp_policy(
            PrivateIdentity::from_secret_bytes(&[0x67; 64]),
            crate::network_stamp::NetworkStampPolicy::rns_1_6_0(),
        );
        client.attach_tcp_client(addr).await.unwrap();
        let fetch_config = FetchPageConfig {
            max_page_bytes: 4 * 1024 * 1024,
            transfer: ResourceTransferConfig {
                timeout: Duration::from_secs(5),
                ..ResourceTransferConfig::default()
            },
        };
        let small = fetch_page_with_config(&client, destination, peer, INDEX_PATH, fetch_config)
            .await
            .unwrap();
        assert_eq!(small, b"small page\n");
        let large =
            fetch_page_with_config(&client, destination, peer, b"/page/large.mu", fetch_config)
                .await
                .unwrap();
        assert_eq!(large.len(), 128 * 1024);
        assert!(
            fetch_page_with_config(
                &client,
                destination,
                peer,
                b"/page/missing.mu",
                fetch_config,
            )
            .await
            .is_err()
        );
        let nonempty = Request::new(INDEX_PATH, b"unexpected".to_vec(), 0.0);
        let nonempty_result = tokio::time::timeout(
            Duration::from_secs(5),
            client.request(destination, peer, &nonempty),
        )
        .await;
        assert!(nonempty_result.is_err() || nonempty_result.unwrap().is_err());

        let results = server_task.await.unwrap();
        assert!(results[0].is_ok());
        assert!(results[1].is_ok());
        assert!(results[2].is_err());
        assert!(results[3].is_err());
        client.close();
    }
}
