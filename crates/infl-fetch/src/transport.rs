//! How bytes are fetched: over HTTP, or from a fixture.

use std::time::Duration;

use crate::FetchError;

/// Says nothing about the user or the project.
pub const USER_AGENT: &str = "data-fetch/1.0";

const TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Response {
    pub status: u16,
    pub body: Vec<u8>,
}

pub trait Transport {
    fn get(&mut self, url: &str) -> Result<Response, FetchError>;
}

/// HTTP, one blocking request at a time.
pub struct UreqTransport {
    agent: ureq::Agent,
}

impl Default for UreqTransport {
    fn default() -> Self {
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(TIMEOUT))
            .http_status_as_error(false)
            .user_agent(USER_AGENT)
            .build()
            .into();
        Self { agent }
    }
}

impl Transport for UreqTransport {
    fn get(&mut self, url: &str) -> Result<Response, FetchError> {
        let network = |e: ureq::Error| FetchError::Network(e.to_string());
        let mut r = self.agent.get(url).call().map_err(network)?;
        Ok(Response {
            status: r.status().as_u16(),
            body: r.body_mut().read_to_vec().map_err(network)?,
        })
    }
}

/// Always the same answer, and the list of what was asked.
pub struct FixtureTransport {
    answer: Result<Response, String>,
    requested: Vec<String>,
}

impl FixtureTransport {
    pub fn new(status: u16, body: &[u8]) -> Self {
        Self {
            answer: Ok(Response {
                status,
                body: body.to_vec(),
            }),
            requested: Vec::new(),
        }
    }

    /// The network is down.
    pub fn failing(why: &str) -> Self {
        Self {
            answer: Err(why.to_owned()),
            requested: Vec::new(),
        }
    }

    pub fn requested(&self) -> &[String] {
        &self.requested
    }
}

impl Transport for FixtureTransport {
    fn get(&mut self, url: &str) -> Result<Response, FetchError> {
        self.requested.push(url.to_owned());
        self.answer.clone().map_err(FetchError::Network)
    }
}
