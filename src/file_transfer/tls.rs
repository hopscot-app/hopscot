use std::{
    collections::HashSet,
    sync::{Arc, RwLock},
};

use rustls::{
    CertificateError, ClientConfig, DigitallySignedStruct, DistinguishedName, Error, ServerConfig,
    SignatureScheme,
    client::{
        Resumption,
        danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    },
    crypto::{WebPkiSupportedAlgorithms, ring, verify_tls13_signature},
    pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime},
    server::{
        NoServerSessionStorage,
        danger::{ClientCertVerified, ClientCertVerifier},
    },
    version::TLS13,
};
use webrtc_dtls::crypto::Certificate;

use crate::crypto::generate_fingerprint;

pub(super) fn server(
    cert: &Certificate,
    allowed: Arc<RwLock<HashSet<String>>>,
) -> Result<ServerConfig, String> {
    let provider = Arc::new(ring::default_provider());
    let verifier = PairedClient {
        allowed,
        algorithms: provider.signature_verification_algorithms,
    };
    let mut config = ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&TLS13])
        .map_err(|e| e.to_string())?
        .with_client_cert_verifier(Arc::new(verifier))
        .with_single_cert(cert.certificate.clone(), private_key(cert))
        .map_err(|e| e.to_string())?;

    // Recheck pairing on every handshake, including reconnects after revocation.
    config.send_tls13_tickets = 0;
    config.session_storage = Arc::new(NoServerSessionStorage {});
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(config)
}

pub(super) fn client(cert: &Certificate, peer: &str) -> Result<ClientConfig, String> {
    let provider = Arc::new(ring::default_provider());
    let verifier = PinnedServer {
        fingerprint: peer.to_owned(),
        algorithms: provider.signature_verification_algorithms,
    };
    let mut config = ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&TLS13])
        .map_err(|e| e.to_string())?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(verifier))
        .with_client_auth_cert(cert.certificate.clone(), private_key(cert))
        .map_err(|e| e.to_string())?;

    config.resumption = Resumption::disabled();
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(config)
}

fn private_key(cert: &Certificate) -> PrivateKeyDer<'static> {
    PrivatePkcs8KeyDer::from(cert.private_key.serialized_der.clone()).into()
}

#[derive(Debug)]
struct PinnedServer {
    fingerprint: String,
    algorithms: WebPkiSupportedAlgorithms,
}

impl ServerCertVerifier for PinnedServer {
    fn verify_server_cert(
        &self,
        cert: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        if generate_fingerprint(cert.as_ref()) != self.fingerprint {
            return Err(CertificateError::UnknownIssuer.into());
        }
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        Err(Error::General("file transfer requires TLS 1.3".to_owned()))
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        verify_tls13_signature(message, cert, signature, &self.algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algorithms.supported_schemes()
    }
}

#[derive(Debug)]
struct PairedClient {
    allowed: Arc<RwLock<HashSet<String>>>,
    algorithms: WebPkiSupportedAlgorithms,
}

impl ClientCertVerifier for PairedClient {
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }

    fn verify_client_cert(
        &self,
        cert: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: UnixTime,
    ) -> Result<ClientCertVerified, Error> {
        let fingerprint = generate_fingerprint(cert.as_ref());
        let authorized = self
            .allowed
            .read()
            .is_ok_and(|allowed| allowed.contains(&fingerprint));
        if !authorized {
            return Err(CertificateError::UnknownIssuer.into());
        }
        Ok(ClientCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        Err(Error::General("file transfer requires TLS 1.3".to_owned()))
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        verify_tls13_signature(message, cert, signature, &self.algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algorithms.supported_schemes()
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::crypto::certificate_fingerprint;
    use tokio_rustls::{TlsAcceptor, TlsConnector};

    #[tokio::test]
    async fn checks_both_peer_certificates_on_each_connection() {
        let receiver = Certificate::generate_self_signed(["receiver".to_owned()]).unwrap();
        let sender = Certificate::generate_self_signed(["sender".to_owned()]).unwrap();
        let sender_fingerprint = certificate_fingerprint(&sender);
        let receiver_fingerprint = certificate_fingerprint(&receiver);
        let allowed = Arc::new(RwLock::new(HashSet::from([sender_fingerprint.clone()])));
        let acceptor = TlsAcceptor::from(Arc::new(server(&receiver, allowed.clone()).unwrap()));

        let handshake = |client_config| {
            let acceptor = acceptor.clone();
            async move {
                let connector = TlsConnector::from(Arc::new(client_config));
                let (outbound, inbound) = tokio::io::duplex(16 * 1024);
                tokio::time::timeout(Duration::from_secs(1), async {
                    tokio::join!(
                        connector.connect(ServerName::try_from("hopscot").unwrap(), outbound),
                        acceptor.accept(inbound),
                    )
                })
                .await
                .expect("TLS handshake should complete")
            }
        };

        let (outbound, inbound) = handshake(client(&sender, &receiver_fingerprint).unwrap()).await;
        let inbound = inbound.unwrap();
        assert!(outbound.is_ok());
        let peer_certificate = &inbound.get_ref().1.peer_certificates().unwrap()[0];
        assert_eq!(
            generate_fingerprint(peer_certificate.as_ref()),
            sender_fingerprint
        );

        let (outbound, _) = handshake(client(&sender, &sender_fingerprint).unwrap()).await;
        assert!(
            outbound.is_err(),
            "a different pinned server certificate must fail"
        );

        allowed.write().unwrap().clear();
        let (_, inbound) = handshake(client(&sender, &receiver_fingerprint).unwrap()).await;
        assert!(inbound.is_err(), "removing trust must reject a reconnect");
    }
}
