//! Addresses as a person writes them, one (`192.168.1.10`) or a range (`192.168.1.0/24`): what `FINSTATS_TRUST_PROXY`
//! lists, and where an API key may be used from.

use std::net::IpAddr;

/// An IPv4 address written inside IPv6 is that address.
pub fn canonical(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(ip, IpAddr::V4),
        v4 => v4,
    }
}

/// What is wrong with a range that could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bad {
    Address,
    Prefix,
}

/// One address, or every address that begins as it does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Range {
    net: IpAddr,
    bits: u8,
}

impl Range {
    pub fn parse(entry: &str) -> Result<Range, Bad> {
        let (addr, bits) = entry.split_once('/').map_or((entry, None), |(a, b)| (a, Some(b)));
        let net = canonical(addr.parse().map_err(|_| Bad::Address)?);
        let max = if net.is_ipv4() { 32 } else { 128 };
        let bits = match bits {
            None => max,
            Some(b) => b.parse::<u8>().ok().filter(|b| *b <= max).ok_or(Bad::Prefix)?,
        };
        Ok(Range { net, bits })
    }

    pub fn holds(self, ip: IpAddr) -> bool {
        let mask = |width: u32| if self.bits == 0 { 0 } else { u128::MAX << (width - u32::from(self.bits)) };
        match (canonical(ip), self.net) {
            (IpAddr::V4(a), IpAddr::V4(n)) => (u128::from(u32::from(a)) ^ u128::from(u32::from(n))) & mask(32) & u128::from(u32::MAX) == 0,
            (IpAddr::V6(a), IpAddr::V6(n)) => (u128::from(a) ^ u128::from(n)) & mask(128) == 0,
            _ => false,
        }
    }

    /// With the part the range does not look at taken out: `192.168.1.7/24` is `192.168.1.0/24`.
    fn plain(self) -> Range {
        let keep = |width: u32| if self.bits == 0 { 0 } else { u128::MAX << (width - u32::from(self.bits)) };
        let net = match self.net {
            IpAddr::V4(a) => IpAddr::V4(((u128::from(u32::from(a)) & keep(32)) as u32).into()),
            IpAddr::V6(a) => IpAddr::V6((u128::from(a) & keep(128)).into()),
        };
        Range { net, ..self }
    }
}

impl std::fmt::Display for Range {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{}/{}", self.net, self.bits)
    }
}

/// From where something may be used: not from `deny`, and from `allow` alone when it names anything.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Filter {
    pub allow: Vec<Range>,
    pub deny: Vec<Range>,
}

impl Filter {
    pub fn is_empty(&self) -> bool {
        self.allow.is_empty() && self.deny.is_empty()
    }

    /// Whether a request from here is let through. `None` is an address nobody can judge (a proxy FinStats does not
    /// believe, or one that does not say whose request it passes on), which no filter lets through.
    pub fn admits(&self, from: Option<IpAddr>) -> bool {
        if self.is_empty() {
            return true;
        }
        from.is_some_and(|ip| !self.deny.iter().any(|r| r.holds(ip)) && (self.allow.is_empty() || self.allow.iter().any(|r| r.holds(ip))))
    }
}

/// A list as it is kept and shown: each range once, one address without its `/32`.
pub fn names(list: &[Range]) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for r in list {
        let r = r.plain();
        let one = r.bits == if r.net.is_ipv4() { 32 } else { 128 };
        let s = if one { r.net.to_string() } else { r.to_string() };
        if !out.contains(&s) {
            out.push(s);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ranges(list: &[&str]) -> Vec<Range> {
        list.iter().map(|s| Range::parse(s).unwrap()).collect()
    }

    #[test]
    fn a_range_is_read_and_holds_what_begins_as_it_does() {
        let holds = |r: &str, ip: &str| Range::parse(r).unwrap().holds(ip.parse().unwrap());
        assert!(holds("192.168.1.0/24", "192.168.1.200") && !holds("192.168.1.0/24", "192.168.2.1"));
        assert!(holds("192.168.1.10", "192.168.1.10") && !holds("192.168.1.10", "192.168.1.11"), "one address");
        assert!(holds("2001:db8::/32", "2001:db8:1::7") && !holds("2001:db8::/32", "2001:db9::7"));
        assert!(holds("192.168.1.0/24", "::ffff:192.168.1.5"), "IPv4 written inside IPv6");
        assert!(!holds("0.0.0.0/0", "2001:db8::7") && holds("0.0.0.0/0", "203.0.113.5"), "all of IPv4 is no IPv6");
        assert_eq!([Range::parse("nas"), Range::parse("192.168.1.0/33"), Range::parse("192.168.1.0/"), Range::parse("")], [Err(Bad::Address), Err(Bad::Prefix), Err(Bad::Prefix), Err(Bad::Address)]);
    }

    #[test]
    fn a_filter_refuses_before_it_allows_and_fails_closed() {
        let from = |ip: &str| Some(ip.parse().unwrap());
        assert!(Filter::default().admits(None), "no filter asks nothing");
        let home = Filter { allow: ranges(&["192.168.1.0/24"]), deny: vec![] };
        assert!(home.admits(from("192.168.1.7")) && !home.admits(from("203.0.113.5")));
        let but = Filter { deny: ranges(&["192.168.1.7"]), ..home.clone() };
        assert!(!but.admits(from("192.168.1.7")) && but.admits(from("192.168.1.8")), "refused wins");
        let not = Filter { allow: vec![], deny: ranges(&["203.0.113.0/24"]) };
        assert!(not.admits(from("198.51.100.1")) && !not.admits(from("203.0.113.5")));
        for f in [&home, &not] {
            assert!(!f.admits(None), "an address nobody can judge: {f:?}");
        }
    }

    #[test]
    fn a_list_is_kept_as_it_is_judged() {
        assert_eq!(names(&ranges(&["192.168.1.7/24", "192.168.1.0/24", "10.0.0.2", "2001:db8::1/32", "0.0.0.0/0"])), ["192.168.1.0/24", "10.0.0.2", "2001:db8::/32", "0.0.0.0/0"]);
    }
}
