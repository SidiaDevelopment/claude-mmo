//! `host:port` parsing, name lookup, and trying several addresses of a host.

use std::future::Future;
use std::net::SocketAddr;
use std::time::Duration;

use tokio::task::JoinSet;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid address {address:?}: {problem}")]
pub struct BadAddress {
    pub address: String,
    pub problem: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HostPort {
    /// Without the brackets of an IPv6 literal.
    pub host: String,
    pub port: u16,
}

impl HostPort {
    pub fn parse(address: &str, default_port: Option<u16>) -> Result<Self, BadAddress> {
        let bad = |problem| BadAddress {
            address: address.to_owned(),
            problem,
        };
        let (host, port) = if let Some(rest) = address.strip_prefix('[') {
            let (host, after) = rest.split_once(']').ok_or_else(|| bad("missing ']'"))?;
            match after {
                "" => (host, None),
                _ => (
                    host,
                    Some(
                        after
                            .strip_prefix(':')
                            .ok_or_else(|| bad("expected ':port' after ']'"))?,
                    ),
                ),
            }
        } else {
            match address.split_once(':') {
                Some((host, port)) => (host, Some(port)),
                None => (address, None),
            }
        };
        let port = match port {
            Some(port) => port
                .parse()
                .map_err(|_| bad("the port is not a number from 1 to 65535"))?,
            None => default_port.ok_or_else(|| bad("expected host:port"))?,
        };
        if port == 0 {
            return Err(bad("the port is not a number from 1 to 65535"));
        }
        if rustls::pki_types::ServerName::try_from(host).is_err() {
            return Err(bad("the host is not a valid name or IP address"));
        }
        Ok(Self {
            host: host.to_owned(),
            port,
        })
    }

    /// IPv4 first: development servers listen on 0.0.0.0, while Windows
    /// resolves `localhost` to ::1 first and would waste time there.
    pub async fn resolve(&self) -> std::io::Result<Vec<SocketAddr>> {
        let mut addrs: Vec<_> = tokio::net::lookup_host((self.host.as_str(), self.port))
            .await?
            .collect();
        addrs.sort_by_key(SocketAddr::is_ipv6);
        addrs.dedup();
        Ok(addrs)
    }
}

const NEXT_ADDRESS_AFTER: Duration = Duration::from_millis(500);

/// Tries the addresses in order, starting the next one when an attempt fails
/// or takes longer than half a second, and returns the first success. An error
/// for which `definitive` is true (the server answered and refused) ends the
/// search. `None`: there was no address to try.
pub(crate) async fn first_success<T, E, F>(
    addrs: Vec<SocketAddr>,
    attempt: impl Fn(SocketAddr) -> F,
    definitive: impl Fn(&E) -> bool,
) -> Option<Result<T, E>>
where
    F: Future<Output = Result<T, E>> + Send + 'static,
    T: Send + 'static,
    E: Send + 'static,
{
    let mut waiting = addrs.into_iter();
    let mut running = JoinSet::new();
    let mut first_error = None;
    running.spawn(attempt(waiting.next()?));
    loop {
        let finished = tokio::select! {
            finished = running.join_next() => finished,
            () = tokio::time::sleep(NEXT_ADDRESS_AFTER), if waiting.len() > 0 => None,
        };
        match finished {
            Some(Ok(Ok(value))) => return Some(Ok(value)),
            Some(Ok(Err(error))) if definitive(&error) => return Some(Err(error)),
            Some(Ok(Err(error))) => {
                first_error.get_or_insert(error);
            }
            // An attempt never panics or gets cancelled on its own; treat it
            // like any other failed attempt if it ever does.
            Some(Err(_)) | None => {}
        }
        if let Some(addr) = waiting.next() {
            running.spawn(attempt(addr));
        } else if running.is_empty() {
            return first_error.map(Err);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hosts_and_ports() {
        let ok = |s: &str, d| HostPort::parse(s, d).map(|h| (h.host, h.port));
        assert_eq!(ok("localhost:4433", None), Ok(("localhost".into(), 4433)));
        assert_eq!(ok("10.0.0.7:1", None), Ok(("10.0.0.7".into(), 1)));
        assert_eq!(ok("[::1]:4433", None), Ok(("::1".into(), 4433)));
        assert_eq!(
            ok("example.test", Some(443)),
            Ok(("example.test".into(), 443))
        );
        for bad in [
            "",
            "localhost",
            ":4433",
            "a:b",
            "a:0",
            "a:70000",
            "[::1:5",
            "[::1]5",
            "::1",
            "a b:1",
            "a/b:1",
        ] {
            assert!(
                HostPort::parse(bad, None).is_err(),
                "{bad:?} must be refused"
            );
        }
    }

    #[tokio::test]
    async fn moves_on_to_the_next_address() {
        let addrs: Vec<SocketAddr> = vec![
            "127.0.0.1:1".parse().unwrap(),
            "127.0.0.1:2".parse().unwrap(),
        ];
        // First address never answers.
        let hang = |a: SocketAddr| async move {
            if a.port() == 1 {
                std::future::pending::<()>().await;
            }
            Ok::<_, &str>(a.port())
        };
        assert_eq!(
            first_success(addrs.clone(), hang, |_| false).await,
            Some(Ok(2))
        );
        // First address fails.
        let fail = |a: SocketAddr| async move {
            if a.port() == 1 {
                Err("no")
            } else {
                Ok(2)
            }
        };
        assert_eq!(
            first_success(addrs.clone(), fail, |_| false).await,
            Some(Ok(2))
        );
        assert_eq!(
            first_success(addrs.clone(), fail, |_| true).await,
            Some(Err("no"))
        );
        assert_eq!(first_success(vec![], fail, |_| true).await, None);
    }
}
