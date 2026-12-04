// SPDX-License-Identifier: AGPL-3.0-only

//! Which server this is, and where it answers on its own network. Clients
//! that reach it through a public URL find out from `serverInfo` and send
//! media bytes the short way, so a stream from across the room doesn't
//! leave through the router and come back through its NAT, which consumer
//! routers do far slower than they switch: 25 Mbit/s against 370 measured
//! on one home network.

use std::{
    net::{IpAddr, SocketAddr},
    path::Path,
    sync::Mutex,
    time::{Duration, Instant},
};

use noflex_graphql::LocalUrls;

/// Interfaces come and go (a lease renews, a cable is plugged in), but not
/// often enough to enumerate them on every `serverInfo`.
const REFRESH: Duration = Duration::from_secs(60);

/// Interface names of container and VM bridges: private addresses nothing
/// outside the host reaches.
const BRIDGES: [&str; 9] = [
    "docker", "br-", "veth", "virbr", "cni", "flannel", "podman", "lxcbr", "lxdbr",
];

/// The server's id, from `<data_dir>/server.id`, made on first use. A
/// server that can't keep it still answers, with an id that lasts until it
/// restarts.
pub fn server_id(data_dir: &Path) -> String {
    let path = data_dir.join("server.id");
    if let Ok(text) = std::fs::read_to_string(&path)
        && let Ok(id) = uuid::Uuid::parse_str(text.trim())
    {
        return id.to_string();
    }
    let id = uuid::Uuid::now_v7().to_string();
    let temp = data_dir.join(format!(".server.id.{id}.tmp"));
    let written = std::fs::write(&temp, &id).and_then(|()| std::fs::rename(&temp, &path));
    if let Err(error) = written {
        let _ = std::fs::remove_file(&temp);
        tracing::warn!(%error, path = %path.display(), "server id not kept; it changes at restart");
    }
    id
}

/// Where the server answers on its own network: what the configuration
/// says, else what [`derive`] makes of `bind` and the interfaces.
pub struct LocalAddresses {
    configured: Vec<String>,
    bind: Option<SocketAddr>,
    derived: Mutex<Option<(Instant, Vec<String>)>>,
}

impl LocalAddresses {
    /// `configured` is `local_urls`, already validated; `bind` the listening
    /// address as configured.
    pub fn new(configured: Vec<String>, bind: &str) -> Self {
        Self {
            configured,
            bind: bind.parse().ok(),
            derived: Mutex::new(None),
        }
    }
}

impl LocalUrls for LocalAddresses {
    fn local_urls(&self) -> Vec<String> {
        if !self.configured.is_empty() {
            return self.configured.clone();
        }
        let Some(bind) = self.bind else {
            return Vec::new();
        };
        let Ok(mut derived) = self.derived.lock() else {
            return Vec::new();
        };
        match &*derived {
            Some((at, urls)) if at.elapsed() < REFRESH => urls.clone(),
            _ => {
                let interfaces: Vec<(String, IpAddr)> =
                    sysinfo::Networks::new_with_refreshed_list()
                        .map(|networks| {
                            networks
                                .iter()
                                .flat_map(|(name, data)| {
                                    let name = name.to_string_lossy().into_owned();
                                    data.ip_networks()
                                        .iter()
                                        .map(move |network| (name.clone(), network.addr))
                                        .collect::<Vec<_>>()
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                let interfaces = interfaces.iter().map(|(name, ip)| (name.as_str(), *ip));
                let urls = derive(bind, interfaces);
                *derived = Some((Instant::now(), urls.clone()));
                urls
            }
        }
    }
}

/// `http://` base URLs for `bind` on `interfaces` (name, address): its own
/// address when that's a private one, and when it listens on every
/// interface, each private address of an interface other than a container
/// bridge, IPv4 first. None for a loopback `bind`, as behind a reverse
/// proxy, which has to be told with `local_urls`.
pub fn derive<'a>(
    bind: SocketAddr,
    interfaces: impl IntoIterator<Item = (&'a str, IpAddr)>,
) -> Vec<String> {
    let port = bind.port();
    let url = |ip: IpAddr| match ip {
        IpAddr::V4(ip) => format!("http://{ip}:{port}"),
        IpAddr::V6(ip) => format!("http://[{ip}]:{port}"),
    };
    if !bind.ip().is_unspecified() {
        return if is_local(bind.ip()) {
            vec![url(bind.ip())]
        } else {
            Vec::new()
        };
    }
    let mut addresses: Vec<IpAddr> = interfaces
        .into_iter()
        .filter(|(name, _)| !BRIDGES.iter().any(|bridge| name.starts_with(bridge)))
        .map(|(_, ip)| ip)
        .filter(|ip| is_local(*ip) && (bind.is_ipv6() || ip.is_ipv4()))
        .collect();
    addresses.sort_by_key(|ip| (ip.is_ipv6(), *ip));
    addresses.dedup();
    addresses.into_iter().map(url).collect()
}

/// A private address: RFC 1918, or an IPv6 unique local one. Link-local
/// addresses need an interface to be named, which a URL can't carry well.
fn is_local(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => ip.is_private(),
        IpAddr::V6(ip) => ip.is_unique_local(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(s: &str) -> IpAddr {
        s.parse().expect("ip")
    }

    #[test]
    fn every_interface_offers_its_private_addresses() {
        let interfaces = [
            ("lo", ip("127.0.0.1")),
            ("enp5s0", ip("192.168.50.100")),
            ("enp5s0", ip("fd12:3456::10")),
            ("enp5s0", ip("2600:4041::1")),
            ("enp5s0", ip("fe80::1")),
            ("docker0", ip("172.17.0.1")),
            ("br-1a2b", ip("172.18.0.1")),
            ("tailscale0", ip("100.101.102.103")),
            ("wlan0", ip("10.0.0.7")),
        ];
        assert_eq!(
            derive("[::]:28793".parse().expect("bind"), interfaces),
            [
                "http://10.0.0.7:28793",
                "http://192.168.50.100:28793",
                "http://[fd12:3456::10]:28793"
            ]
        );
        // Listening on IPv4 alone, there's nothing on IPv6 to offer.
        assert_eq!(
            derive("0.0.0.0:8096".parse().expect("bind"), interfaces),
            ["http://10.0.0.7:8096", "http://192.168.50.100:8096"]
        );
    }

    #[test]
    fn a_single_address_offers_itself_if_it_is_private() {
        let none: [(&str, IpAddr); 0] = [];
        assert_eq!(
            derive("192.168.1.5:28793".parse().expect("bind"), none),
            ["http://192.168.1.5:28793"]
        );
        assert!(derive("127.0.0.1:28793".parse().expect("bind"), none).is_empty());
        assert!(derive("203.0.113.9:28793".parse().expect("bind"), none).is_empty());
    }

    #[test]
    fn configured_urls_win_and_an_unparsed_bind_offers_none() {
        let configured =
            LocalAddresses::new(vec!["http://nas.lan:28793".to_string()], "0.0.0.0:28793");
        assert_eq!(configured.local_urls(), ["http://nas.lan:28793"]);
        assert!(
            LocalAddresses::new(Vec::new(), "localhost:28793")
                .local_urls()
                .is_empty()
        );
    }

    #[test]
    fn the_id_is_kept() {
        let dir = std::env::temp_dir().join(format!("noflex-server-id-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(&dir).expect("dir");
        let id = server_id(&dir);
        assert_eq!(server_id(&dir), id);
        std::fs::write(dir.join("server.id"), "not an id").expect("write");
        assert_ne!(server_id(&dir), id);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
