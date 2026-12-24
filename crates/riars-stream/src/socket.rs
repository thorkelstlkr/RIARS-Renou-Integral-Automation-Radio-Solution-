//! The connection to an Icecast server, plain or with TLS.
//!
//! With TLS the certificate must be valid for the host and signed by a public authority
//! (the Mozilla list). There is no way to skip that check: without it, whoever is in the
//! middle could read the password. A riars-server with a certificate of its own
//! (`direct.rs`) is known by the fingerprint in its connection code instead, which must
//! match exactly.

use std::io::{Read, Write};
use std::net::{IpAddr, Shutdown, SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use riars_source::hosts::address_allowed;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{verify_tls13_signature, WebPkiSupportedAlgorithms};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{CertificateError, DigitallySignedStruct, SignatureScheme};
use rustls::{ClientConfig, ClientConnection, RootCertStore, StreamOwned};

use crate::code::{fingerprint_bytes, same, sha256};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
/// The name in the certificate of a direct entrance, whatever its address is.
pub(crate) const PINNED_NAME: &str = "riars-dj";

pub(crate) enum Socket {
    Plain(TcpStream),
    Tls(Box<StreamOwned<ClientConnection, TcpStream>>),
}

impl Socket {
    /// Connect, and with `tls` finish the handshake too, so nothing is sent before the
    /// certificate was checked. With a `fingerprint` it is always TLS.
    pub fn open(host: &str, port: u16, tls: bool, fingerprint: Option<&str>) -> Result<Self, String> {
        Self::open_where(host, port, tls, fingerprint, |_| true)
    }

    /// `open` to a server that a user of a shared server chose: never this server, nor its
    /// network through a name (`riars_source::hosts::address_allowed`).
    pub fn open_outside(host: &str, port: u16, tls: bool, fingerprint: Option<&str>) -> Result<Self, String> {
        Self::open_where(host, port, tls, fingerprint, |ip| address_allowed(host, ip))
    }

    fn open_where(host: &str, port: u16, tls: bool, fingerprint: Option<&str>, allowed: impl Fn(IpAddr) -> bool) -> Result<Self, String> {
        if let Some(text) = fingerprint {
            let config = pinned_config(fingerprint_bytes(text).ok_or("The fingerprint of the server is not valid")?)?;
            return secure(connect(host, port, allowed)?, host, PINNED_NAME, config);
        }
        let socket = connect(host, port, allowed)?;
        if tls {
            secure(socket, host, host, client_config()?)
        } else {
            Ok(Self::Plain(socket))
        }
    }

    pub fn set_timeouts(&self, read: Duration, write: Duration) -> Result<(), String> {
        let socket = self.tcp();
        socket.set_read_timeout(Some(read)).map_err(|e| e.to_string())?;
        socket.set_write_timeout(Some(write)).map_err(|e| e.to_string())
    }

    /// Say goodbye, so the server does not take the end for a cut.
    pub fn close(mut self) {
        if let Self::Tls(stream) = &mut self {
            stream.conn.send_close_notify();
            let _ = stream.flush();
        }
        let _ = self.tcp().shutdown(Shutdown::Write);
    }

    /// The address actually reached, after the name was looked up.
    pub fn peer(&self) -> Result<std::net::SocketAddr, String> {
        self.tcp().peer_addr().map_err(|e| e.to_string())
    }

    fn tcp(&self) -> &TcpStream {
        match self {
            Self::Plain(socket) => socket,
            Self::Tls(stream) => &stream.sock,
        }
    }
}

impl Read for Socket {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Self::Plain(socket) => socket.read(buf),
            Self::Tls(stream) => stream.read(buf),
        }
    }
}

impl Write for Socket {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        match self {
            Self::Plain(socket) => socket.write(buf),
            Self::Tls(stream) => stream.write(buf),
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            Self::Plain(socket) => socket.flush(),
            Self::Tls(stream) => stream.flush(),
        }
    }
}

/// Try every allowed address of the host.
fn connect(host: &str, port: u16, allowed: impl Fn(IpAddr) -> bool) -> Result<TcpStream, String> {
    let addresses: Vec<SocketAddr> =
        (host, port).to_socket_addrs().map_err(|e| format!("Cannot resolve {host}: {e}"))?.collect();
    let mut error = format!("Cannot resolve {host}");
    for addr in addresses {
        if !allowed(addr.ip()) {
            error = format!("{host} is an address this server may not use");
            continue;
        }
        match TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT) {
            Ok(socket) => {
                #[cfg(target_os = "android")]
                give_up_on_lost_network(&socket);
                return Ok(socket);
            }
            Err(e) => error = format!("Cannot connect to {addr}: {e}"),
        }
    }
    Err(error)
}

/// Out of coverage, what is sent waits in the system for minutes and nothing fails. End the
/// connection when the server confirms nothing for a while, so the app connects again.
#[cfg(target_os = "android")]
fn give_up_on_lost_network(socket: &TcpStream) {
    if let Err(e) = socket2::SockRef::from(socket).set_tcp_user_timeout(Some(Duration::from_secs(10))) {
        log::warn!("Cannot limit the wait for a lost network: {e}");
    }
}

fn client_config() -> Result<Arc<ClientConfig>, String> {
    static CONFIG: OnceLock<Result<Arc<ClientConfig>, String>> = OnceLock::new();
    CONFIG
        .get_or_init(|| config_with(RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() }))
        .clone()
}

fn config_with(roots: RootCertStore) -> Result<Arc<ClientConfig>, String> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| format!("Cannot prepare the encryption: {e}"))?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(Arc::new(config))
}

/// Accepts one certificate, known by its fingerprint, and checks that the server has its key.
#[derive(Debug)]
struct Pinned {
    fingerprint: [u8; 32],
    algorithms: WebPkiSupportedAlgorithms,
}

impl ServerCertVerifier for Pinned {
    fn verify_server_cert(
        &self,
        certificate: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _name: &ServerName<'_>,
        _ocsp: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        if same(&sha256(certificate), &self.fingerprint) {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(CertificateError::ApplicationVerificationFailure.into())
        }
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _certificate: &CertificateDer<'_>,
        _signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Err(rustls::Error::General("only TLS 1.3".to_string()))
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(message, certificate, signature, &self.algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algorithms.supported_schemes()
    }
}

fn pinned_config(fingerprint: [u8; 32]) -> Result<Arc<ClientConfig>, String> {
    let provider = rustls::crypto::ring::default_provider();
    let algorithms = provider.signature_verification_algorithms;
    let config = ClientConfig::builder_with_provider(Arc::new(provider))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|e| format!("Cannot prepare the encryption: {e}"))?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(Pinned { fingerprint, algorithms }))
        .with_no_client_auth();
    Ok(Arc::new(config))
}

/// `name` is the one its certificate must have.
fn secure(mut socket: TcpStream, host: &str, name: &str, config: Arc<ClientConfig>) -> Result<Socket, String> {
    let name = ServerName::try_from(name.trim().to_string()).map_err(|_| format!("{host} is not a valid host name"))?;
    let mut conn = ClientConnection::new(config, name).map_err(|e| format!("Cannot prepare the encryption: {e}"))?;
    socket.set_read_timeout(Some(CONNECT_TIMEOUT)).map_err(|e| e.to_string())?;
    socket.set_write_timeout(Some(CONNECT_TIMEOUT)).map_err(|e| e.to_string())?;
    let start = Instant::now();
    while conn.is_handshaking() {
        if start.elapsed() > HANDSHAKE_TIMEOUT {
            return Err(format!("{host} does not answer with encryption (TLS) on this port"));
        }
        step(&mut conn, &mut socket).map_err(|e| handshake_error(host, &e))?;
    }
    Ok(Socket::Tls(Box::new(StreamOwned::new(conn, socket))))
}

/// One turn of the handshake: send what is ready, or else read once.
fn step(conn: &mut ClientConnection, socket: &mut TcpStream) -> std::io::Result<()> {
    use std::io::{Error, ErrorKind};
    if conn.wants_write() {
        conn.write_tls(socket)?;
        return Ok(());
    }
    if conn.read_tls(socket)? == 0 {
        return Err(ErrorKind::UnexpectedEof.into());
    }
    if let Err(e) = conn.process_new_packets() {
        let _ = conn.write_tls(socket); // tell the server why
        return Err(Error::new(ErrorKind::InvalidData, e));
    }
    Ok(())
}

fn handshake_error(host: &str, error: &std::io::Error) -> String {
    match error.get_ref().and_then(|e| e.downcast_ref::<rustls::Error>()) {
        Some(rustls::Error::InvalidCertificate(CertificateError::ApplicationVerificationFailure)) => {
            format!("{host} is not the station of the connection code: nothing was sent")
        }
        Some(rustls::Error::InvalidCertificate(why)) => {
            format!("The certificate of {host} is not valid ({why}): nothing was sent")
        }
        _ => format!("{host} does not answer with encryption (TLS) on this port: {error}"),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use rustls::{ServerConfig, ServerConnection};
    use std::net::TcpListener;

    /// A TLS server on this computer that runs `serve` once, and the settings that trust it.
    fn server(
        name: &str,
        serve: impl FnOnce(StreamOwned<ServerConnection, TcpStream>) + Send + 'static,
    ) -> (u16, Arc<ClientConfig>, std::thread::JoinHandle<()>) {
        let made = rcgen::generate_simple_self_signed(vec![name.to_string()]).unwrap();
        let cert = made.cert.der().clone();
        let key = rustls::pki_types::PrivateKeyDer::Pkcs8(made.signing_key.serialize_der().into());
        let config = ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![cert.clone()], key)
            .unwrap();
        let mut roots = RootCertStore::empty();
        roots.add(cert).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let thread = std::thread::spawn(move || {
            let (socket, _) = listener.accept().unwrap();
            serve(StreamOwned::new(ServerConnection::new(Arc::new(config)).unwrap(), socket));
        });
        (port, config_with(roots).unwrap(), thread)
    }

    #[test]
    fn talks_and_says_goodbye() {
        let (port, config, thread) = server("localhost", |mut stream| {
            let mut hello = [0u8; 5];
            stream.read_exact(&mut hello).unwrap();
            stream.write_all(&hello).unwrap();
            // A clean end: no error for a missing goodbye.
            assert_eq!(stream.read_to_end(&mut Vec::new()).unwrap(), 200_000);
        });
        let mut socket = secure(connect("127.0.0.1", port, |_| true).unwrap(), "localhost", "localhost", config).unwrap();
        socket.write_all(b"hello").unwrap();
        let mut back = [0u8; 5];
        socket.read_exact(&mut back).unwrap();
        assert_eq!(&back, b"hello");
        socket.write_all(&vec![7; 200_000]).unwrap();
        socket.close();
        thread.join().unwrap();
    }

    #[test]
    fn a_read_that_times_out_can_go_on() {
        let (port, config, thread) = server("localhost", |mut stream| {
            stream.write_all(b"a").unwrap();
            std::thread::sleep(Duration::from_millis(400));
            stream.write_all(b"b").unwrap();
            let _ = stream.read(&mut [0]);
        });
        let mut socket = secure(connect("127.0.0.1", port, |_| true).unwrap(), "localhost", "localhost", config).unwrap();
        socket.set_timeouts(Duration::from_millis(50), CONNECT_TIMEOUT).unwrap();
        let (mut got, mut waits) = (Vec::new(), 0);
        while got.len() < 2 {
            let mut byte = [0];
            match socket.read(&mut byte) {
                Ok(n) => got.extend_from_slice(&byte[..n]),
                Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => waits += 1,
                Err(e) => panic!("{e}"),
            }
        }
        assert_eq!(got, b"ab");
        assert!(waits > 0);
        socket.close();
        thread.join().unwrap();
    }

    #[test]
    fn a_certificate_nobody_vouches_for_or_of_another_host_is_refused() {
        let refused = |config: Option<Arc<ClientConfig>>, port| {
            let config = config.unwrap_or_else(|| client_config().unwrap());
            secure(connect("127.0.0.1", port, |_| true).unwrap(), "localhost", "localhost", config).err().unwrap()
        };
        let got_nothing = |mut stream: StreamOwned<ServerConnection, TcpStream>| {
            assert!(stream.read(&mut [0u8; 1]).is_err());
        };
        let (port, _, thread) = server("localhost", got_nothing);
        assert!(refused(None, port).contains("certificate"));
        thread.join().unwrap();
        let (port, config, thread) = server("radio.example.com", got_nothing);
        assert!(refused(Some(config), port).contains("certificate"));
        thread.join().unwrap();
    }

    #[test]
    fn a_server_without_tls_gets_no_password() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let thread = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            let _ = socket.read(&mut [0u8; 1024]);
            let _ = socket.write_all(b"HTTP/1.0 400 Bad Request\r\n\r\n");
        });
        let error = Socket::open("127.0.0.1", port, true, None).err().unwrap();
        assert!(error.contains("TLS"), "{error}");
        thread.join().unwrap();
    }
}
