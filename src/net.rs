use std::io;
use std::net::{SocketAddr, ToSocketAddrs};

pub struct PreferIpv4;

impl ureq::Resolver for PreferIpv4 {
    fn resolve(&self, netloc: &str) -> io::Result<Vec<SocketAddr>> {
        Ok(order_ipv4_first(netloc.to_socket_addrs()?.collect()))
    }
}

pub fn order_ipv4_first(mut addrs: Vec<SocketAddr>) -> Vec<SocketAddr> {
    addrs.sort_by_key(|a| a.is_ipv6());
    addrs
}

pub fn agent(timeout_secs: u64) -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout(std::time::Duration::from_secs(timeout_secs))
        .resolver(PreferIpv4)
        .build()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ipv4_goes_first_and_order_is_stable() {
        let a = |s: &str| s.parse::<SocketAddr>().unwrap();
        let got = order_ipv4_first(vec![
            a("[2001:db8::1]:443"),
            a("1.1.1.1:443"),
            a("[2001:db8::2]:443"),
            a("2.2.2.2:443"),
        ]);
        assert_eq!(
            got,
            vec![
                a("1.1.1.1:443"),
                a("2.2.2.2:443"),
                a("[2001:db8::1]:443"),
                a("[2001:db8::2]:443")
            ]
        );
        assert!(order_ipv4_first(vec![]).is_empty());
    }
}
