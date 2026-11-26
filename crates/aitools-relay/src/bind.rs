//! Listener bind policy (`SPEC-018-R5.1`).

use std::net::{IpAddr, SocketAddr, TcpListener};

use crate::error::{RelayError, Result};

/// Returns `true` for loopback, IPv4 private / link-local, IPv6 ULA / link-local addresses.
///
/// Unspecified (`0.0.0.0`, `::`), IPv4-mapped IPv6 and public addresses return `false`.
#[must_use]
pub fn is_private_bind(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback() || v4.is_private() || v4.is_link_local(),
        IpAddr::V6(v6) => {
            let first = v6.segments()[0];
            v6.is_loopback() || (first & 0xfe00) == 0xfc00 || (first & 0xffc0) == 0xfe80
        }
    }
}

/// Binds a TCP listener only on a private address; never widens the address.
///
/// # Errors
///
/// Returns [`RelayError::BindNotPrivate`] for any address rejected by [`is_private_bind`], or
/// [`RelayError::Io`] if the OS bind fails.
pub fn bind_private(addr: SocketAddr) -> Result<TcpListener> {
    if !is_private_bind(addr.ip()) {
        return Err(RelayError::BindNotPrivate(addr.ip()));
    }
    Ok(TcpListener::bind(addr)?)
}
