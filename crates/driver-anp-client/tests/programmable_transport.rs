//! Programmable fake transport for E2E-like driver tests.

use anp_transport::{
    AnpAccepted, AnpCapabilities, AnpError, AnpMessage, AnpTransport, NegotiatedProfile,
    PeerIdentity, PeerRef, ProfileCapabilities, ProfileOffer, VerifiedAnpPeer,
};
use async_trait::async_trait;
use chrono::{Duration, Utc};
use std::collections::BTreeMap;
use std::sync::Arc;
use tokio::sync::Mutex;

/// Programmable fake transport that returns pre-configured responses.
pub struct ProgrammableTransport {
    #[allow(dead_code)]
    peer: PeerIdentity,
    expected: VerifiedAnpPeer,
    responses: Arc<Mutex<BTreeMap<String, serde_json::Value>>>,
}

impl ProgrammableTransport {
    pub fn new(peer: PeerIdentity, expected: VerifiedAnpPeer) -> Self {
        Self {
            peer,
            expected,
            responses: Arc::new(Mutex::new(BTreeMap::new())),
        }
    }

    pub async fn set_response(&self, method: &str, result: serde_json::Value) {
        let mut responses = self.responses.lock().await;
        responses.insert(method.to_string(), result);
    }
}

#[async_trait]
impl AnpTransport for ProgrammableTransport {
    async fn connect(&self, _peer: PeerRef) -> Result<VerifiedAnpPeer, AnpError> {
        Ok(self.expected.clone())
    }

    async fn capabilities(&self, _peer: &VerifiedAnpPeer) -> Result<AnpCapabilities, AnpError> {
        Ok(AnpCapabilities::default())
    }

    async fn negotiate(
        &self,
        _peer: &VerifiedAnpPeer,
        offer: ProfileOffer,
    ) -> Result<NegotiatedProfile, AnpError> {
        let profile_id = offer
            .profiles
            .first()
            .ok_or_else(|| AnpError::NoCommonProfile {
                peer_capabilities: vec![],
                offered: offer.profiles.clone(),
            })?
            .clone();

        Ok(NegotiatedProfile {
            profile_id,
            capabilities: ProfileCapabilities {
                version: 1,
                supports_resume: false,
            },
            negotiation_id: "test-negotiation".into(),
            valid_until: Utc::now() + Duration::minutes(5),
        })
    }

    async fn send(
        &self,
        _peer: &VerifiedAnpPeer,
        message: AnpMessage,
    ) -> Result<AnpAccepted, AnpError> {
        Ok(AnpAccepted {
            message_id: message.message_id,
        })
    }

    async fn send_and_receive(
        &self,
        _peer: &VerifiedAnpPeer,
        message: AnpMessage,
    ) -> Result<serde_json::Value, AnpError> {
        let responses = self.responses.lock().await;
        if let Some(result) = responses.get(&message.kind) {
            Ok(result.clone())
        } else {
            Err(AnpError::Transport(format!(
                "no response configured for method: {}",
                message.kind
            )))
        }
    }
}
