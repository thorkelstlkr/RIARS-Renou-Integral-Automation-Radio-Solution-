//! The links to the encoders. Blocking, with short timeouts: they run on the RDS
//! thread only.

use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs, UdpSocket};
use std::path::PathBuf;
use std::time::Duration;

use riars_core::rds::RdsTransport;
use riars_source::hosts::{self, AllowedHost};

const TIMEOUT: Duration = Duration::from_secs(3);

pub(crate) enum Link {
    Tcp(TcpStream),
    Udp(UdpSocket, SocketAddr),
    Serial(Box<dyn serialport::SerialPort>),
    File(PathBuf),
}

/// The address to connect to. With a list of allowed destinations, the answer is checked
/// here and the caller connects to that address, never to the name again: a name that
/// points somewhere else a moment later changes nothing.
fn resolve(host: &str, port: u16, allowed: Option<&[AllowedHost]>) -> io::Result<SocketAddr> {
    let refused = |why: String| io::Error::new(io::ErrorKind::PermissionDenied, why);
    if allowed.is_some_and(|list| !hosts::is_listed(list, host, port)) {
        return Err(refused(format!("this server may not send RDS to {host}:{port}")));
    }
    let mut found = (host, port).to_socket_addrs()?.peekable();
    if found.peek().is_none() {
        return Err(io::Error::new(io::ErrorKind::NotFound, format!("{host} has no address")));
    }
    match allowed {
        None => found.next(),
        Some(_) => found.find(|to| hosts::address_allowed(host, to.ip())),
    }
    .ok_or_else(|| refused(format!("{host} points to a private address: list the address itself")))
}

impl Link {
    /// `allowed`: the destinations over the network; `None` for any.
    pub(crate) fn open(transport: &RdsTransport, allowed: Option<&[AllowedHost]>) -> io::Result<Self> {
        match transport {
            RdsTransport::Tcp { host, port } => {
                let stream = TcpStream::connect_timeout(&resolve(host, *port, allowed)?, TIMEOUT)?;
                stream.set_write_timeout(Some(TIMEOUT))?;
                stream.set_nodelay(true)?;
                Ok(Link::Tcp(stream))
            }
            RdsTransport::Udp { host, port } => {
                let to = resolve(host, *port, allowed)?;
                let local: SocketAddr = if to.is_ipv6() { "[::]:0".parse() } else { "0.0.0.0:0".parse() }
                    .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
                Ok(Link::Udp(UdpSocket::bind(local)?, to))
            }
            RdsTransport::Serial { port, baud } => serialport::new(port, *baud)
                .timeout(TIMEOUT)
                .open()
                .map(Link::Serial)
                .map_err(io::Error::other),
            RdsTransport::File { path } => Ok(Link::File(PathBuf::from(path))),
        }
    }

    pub(crate) fn send(&mut self, bytes: &[u8]) -> io::Result<()> {
        match self {
            Link::Tcp(stream) => {
                stream.write_all(bytes)?;
                drain_tcp(stream)
            }
            Link::Udp(socket, to) => socket.send_to(bytes, *to).map(|_| ()),
            Link::Serial(port) => {
                port.write_all(bytes)?;
                port.flush()?;
                // Encoders answer with acknowledgements nobody reads; do not let them pile up.
                let waiting = port.bytes_to_read().unwrap_or(0) as usize;
                if waiting > 0 {
                    let mut buf = vec![0; waiting.min(4096)];
                    let _ = port.read(&mut buf);
                }
                Ok(())
            }
            Link::File(path) => write_file(path, bytes),
        }
    }
}

/// Read and drop what the encoder sent back (acknowledgements), and notice when it
/// closed the connection.
fn drain_tcp(stream: &mut TcpStream) -> io::Result<()> {
    stream.set_nonblocking(true)?;
    let mut buf = [0u8; 1024];
    let result = loop {
        match stream.read(&mut buf) {
            Ok(0) => break Err(io::Error::new(io::ErrorKind::ConnectionAborted, "the encoder closed the connection")),
            Ok(_) => continue,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => break Ok(()),
            Err(e) => break Err(e),
        }
    };
    stream.set_nonblocking(false)?;
    result
}

/// Replace the file in one step, so a reader never sees half a text.
fn write_file(path: &PathBuf, bytes: &[u8]) -> io::Result<()> {
    // Checked again here: the path may have become a link since it was set.
    if let Ok(meta) = std::fs::symlink_metadata(path) {
        if !meta.file_type().is_file() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "the path is not a plain file"));
        }
    }
    let tmp = path.with_extension("txt.tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_listed_destinations_are_resolved() {
        let list: Vec<AllowedHost> = ["192.168.1.20:7000", "localhost:7000"].iter().map(|h| h.parse().unwrap()).collect();
        let open = |host: &str, port| resolve(host, port, Some(&list)).map_err(|e| e.kind());
        assert_eq!(open("192.168.1.20", 7000).unwrap().to_string(), "192.168.1.20:7000");
        for (host, port) in [("192.168.1.20", 7001), ("192.168.1.21", 7000), ("127.0.0.1", 7000), ("127.1", 7000)] {
            assert_eq!(open(host, port).unwrap_err(), io::ErrorKind::PermissionDenied, "{host}:{port}");
        }
        // A listed name that leads to this server is refused by its address.
        assert_eq!(open("localhost", 7000).unwrap_err(), io::ErrorKind::PermissionDenied);
        // Without a list, anything goes, as always.
        assert!(resolve("127.0.0.1", 9, None).is_ok());
        // An empty list lets nothing out.
        assert!(resolve("192.168.1.20", 7000, Some(&[])).is_err());
    }
}
