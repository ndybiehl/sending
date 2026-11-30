//! Ask the home router to forward our UDP port, so a friend across the
//! internet can reach us without anyone touching router settings.
//!
//! Tries NAT-PMP (RFC 6886; Apple and many other routers) and then UPnP IGD
//! (most consumer routers). Both only ever talk to the router on the local
//! network; no outside server learns anything. The router also tells us our
//! public IP, so invites can carry it without a STUN lookup.
//!
//! A mapping is renewed while it is alive and removed when dropped.

use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const NATPMP_PORT: u16 = 5351;
const LEASE_SECS: u32 = 3600;
const RENEW_EVERY: Duration = Duration::from_secs(20 * 60);
const DESCRIPTION: &str = "sending voice call";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    NatPmp,
    Upnp,
}

impl Method {
    pub fn name(self) -> &'static str {
        match self {
            Method::NatPmp => "NAT-PMP",
            Method::Upnp => "UPnP",
        }
    }
}

/// What the router told us.
#[derive(Debug, Clone)]
pub struct Opened {
    pub method: Method,
    /// Public address friends should use. `None` if the router would not say.
    pub public: Option<SocketAddrV4>,
}

impl Opened {
    /// True if the "public" IP is really another private network, i.e. the
    /// internet provider shares one address among many customers (CGNAT).
    /// Port forwarding cannot help then.
    pub fn behind_cgnat(&self) -> bool {
        self.public.is_some_and(|a| !is_public(*a.ip()))
    }
}

pub fn is_public(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    !(ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_unspecified()
        || (o[0] == 100 && (64..128).contains(&o[1])))
}

/// A live port forward. Renewed in the background; removed on drop.
pub struct Mapping {
    pub opened: Opened,
    stop: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<()>>,
}

impl Drop for Mapping {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(w) = self.worker.take() {
            let _ = w.join();
        }
    }
}

/// Forward UDP `port` on the router to this computer and keep it open until
/// the returned `Mapping` is dropped.
pub fn open(port: u16) -> io::Result<Mapping> {
    let gw = gateway().ok_or_else(|| io::Error::other("couldn't find your router"))?;
    let (opened, renew): (Opened, Box<dyn Fn(u32) -> io::Result<()> + Send>) =
        match natpmp_map(gw, port, LEASE_SECS) {
            Ok(ext_port) => {
                let ip = natpmp_public_ip(gw).ok();
                (
                    Opened {
                        method: Method::NatPmp,
                        public: ip.map(|ip| SocketAddrV4::new(ip, ext_port)),
                    },
                    Box::new(move |lease| natpmp_map(gw, port, lease).map(|_| ())),
                )
            }
            Err(_) => {
                let igd = Igd::discover()?;
                igd.add(port, LEASE_SECS)?;
                let ip = igd.external_ip().ok();
                let opened = Opened {
                    method: Method::Upnp,
                    public: ip.map(|ip| SocketAddrV4::new(ip, port)),
                };
                (
                    opened,
                    Box::new(move |lease| {
                        if lease == 0 {
                            igd.delete(port)
                        } else {
                            igd.add(port, lease)
                        }
                    }),
                )
            }
        };
    let stop = Arc::new(AtomicBool::new(false));
    let stop2 = stop.clone();
    let worker = thread::Builder::new()
        .name("portmap".into())
        .spawn(move || {
            let mut last = Instant::now();
            while !stop2.load(Ordering::Relaxed) {
                thread::sleep(Duration::from_millis(200));
                if last.elapsed() >= RENEW_EVERY {
                    let _ = renew(LEASE_SECS);
                    last = Instant::now();
                }
            }
            let _ = renew(0); // close the port again
        })?;
    Ok(Mapping {
        opened,
        stop,
        worker: Some(worker),
    })
}

/// Just ask the router for our public IP (no port is opened).
pub fn public_ip() -> Option<Ipv4Addr> {
    let gw = gateway()?;
    natpmp_public_ip(gw)
        .ok()
        .or_else(|| Igd::discover().ok()?.external_ip().ok())
}

/// Opens `port` in the background and records what happened, for UIs that
/// must not wait on the router.
pub struct Background {
    pub status: Arc<Mutex<Status>>,
    _keep: Arc<Mutex<Option<Mapping>>>,
}

#[derive(Debug, Clone)]
pub enum Status {
    Trying,
    Open(Opened),
    Failed(String),
}

pub fn open_in_background(port: u16) -> Background {
    let status = Arc::new(Mutex::new(Status::Trying));
    let keep = Arc::new(Mutex::new(None));
    let (s2, k2) = (status.clone(), keep.clone());
    let _ = thread::Builder::new()
        .name("portmap-open".into())
        .spawn(move || match open(port) {
            Ok(m) => {
                *s2.lock().unwrap() = Status::Open(m.opened.clone());
                *k2.lock().unwrap() = Some(m);
            }
            Err(e) => *s2.lock().unwrap() = Status::Failed(e.to_string()),
        });
    Background {
        status,
        _keep: keep,
    }
}

// ------------------------------------------------------------ gateway ---

/// The default gateway (your router), from the OS routing table.
pub fn gateway() -> Option<Ipv4Addr> {
    #[cfg(target_os = "linux")]
    {
        linux_gateway()
    }
    #[cfg(target_os = "macos")]
    {
        macos_gateway()
    }
    #[cfg(target_os = "windows")]
    {
        windows_gateway()
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        None
    }
}

#[cfg(target_os = "linux")]
fn linux_gateway() -> Option<Ipv4Addr> {
    let table = std::fs::read_to_string("/proc/net/route").ok()?;
    for line in table.lines().skip(1) {
        let f: Vec<&str> = line.split_whitespace().collect();
        if f.len() > 2 && f[1] == "00000000" {
            let g = u32::from_str_radix(f[2], 16).ok()?;
            return Some(Ipv4Addr::from(g.to_le_bytes()));
        }
    }
    None
}

#[cfg(target_os = "macos")]
fn macos_gateway() -> Option<Ipv4Addr> {
    let out = std::process::Command::new("/sbin/route")
        .args(["-n", "get", "default"])
        .output()
        .ok()?;
    parse_bsd_gateway(&String::from_utf8_lossy(&out.stdout))
}

#[cfg(target_os = "windows")]
fn windows_gateway() -> Option<Ipv4Addr> {
    let out = std::process::Command::new("route")
        .args(["print", "-4"])
        .output()
        .ok()?;
    parse_windows_route(&String::from_utf8_lossy(&out.stdout))
}

/// `route -n get default` on macOS prints `gateway: 192.168.1.1`.
pub fn parse_bsd_gateway(text: &str) -> Option<Ipv4Addr> {
    text.lines()
        .find_map(|l| l.trim().strip_prefix("gateway:")?.trim().parse().ok())
}

/// `route print -4` on Windows. Several default routes: the lowest metric wins.
pub fn parse_windows_route(text: &str) -> Option<Ipv4Addr> {
    let mut best: Option<(u32, Ipv4Addr)> = None;
    for line in text.lines() {
        let f: Vec<&str> = line.split_whitespace().collect();
        if f.len() >= 5 && f[0] == "0.0.0.0" && f[1] == "0.0.0.0" {
            let Ok(gw) = f[2].parse::<Ipv4Addr>() else {
                continue;
            };
            let metric: u32 = f[4].parse().unwrap_or(u32::MAX);
            if best.map(|(m, _)| metric < m).unwrap_or(true) {
                best = Some((metric, gw));
            }
        }
    }
    best.map(|(_, gw)| gw)
}

// ------------------------------------------------------------ NAT-PMP ---

fn natpmp_request(gw: Ipv4Addr, req: &[u8], resp_len: usize) -> io::Result<Vec<u8>> {
    let s = UdpSocket::bind("0.0.0.0:0")?;
    let to = SocketAddr::from((gw, NATPMP_PORT));
    let mut buf = [0u8; 16];
    // RFC 6886 suggests 250 ms doubling; three tries keeps a dead router quick.
    for wait in [250u64, 500, 1000] {
        s.send_to(req, to)?;
        s.set_read_timeout(Some(Duration::from_millis(wait)))?;
        if let Ok((n, from)) = s.recv_from(&mut buf) {
            if from == to && n >= resp_len && buf[1] == req[1] + 128 {
                let result = u16::from_be_bytes([buf[2], buf[3]]);
                if result != 0 {
                    return Err(io::Error::other(format!("NAT-PMP refused ({result})")));
                }
                return Ok(buf[..n].to_vec());
            }
        }
    }
    Err(io::Error::new(io::ErrorKind::TimedOut, "no NAT-PMP"))
}

fn natpmp_public_ip(gw: Ipv4Addr) -> io::Result<Ipv4Addr> {
    let r = natpmp_request(gw, &[0, 0], 12)?;
    Ok(Ipv4Addr::new(r[8], r[9], r[10], r[11]))
}

/// Returns the external port the router assigned.
fn natpmp_map(gw: Ipv4Addr, port: u16, lease: u32) -> io::Result<u16> {
    let mut req = vec![0u8, 1, 0, 0];
    req.extend_from_slice(&port.to_be_bytes());
    req.extend_from_slice(&(if lease == 0 { 0 } else { port }).to_be_bytes());
    req.extend_from_slice(&lease.to_be_bytes());
    let r = natpmp_request(gw, &req, 16)?;
    Ok(u16::from_be_bytes([r[10], r[11]]))
}

// --------------------------------------------------------------- UPnP ---

struct Igd {
    host: SocketAddr,
    control_path: String,
    service: String,
    local_ip: Ipv4Addr,
}

impl Igd {
    fn discover() -> io::Result<Igd> {
        let s = UdpSocket::bind("0.0.0.0:0")?;
        s.set_read_timeout(Some(Duration::from_millis(300)))?;
        let deadline = Instant::now() + Duration::from_millis(2500);
        let mut buf = [0u8; 2048];
        let mut next_send = Instant::now();
        while Instant::now() < deadline {
            if Instant::now() >= next_send {
                for st in [
                    "urn:schemas-upnp-org:device:InternetGatewayDevice:1",
                    "urn:schemas-upnp-org:device:InternetGatewayDevice:2",
                    "urn:schemas-upnp-org:service:WANIPConnection:1",
                ] {
                    let msg = format!(
                        "M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\n\
                         MAN: \"ssdp:discover\"\r\nMX: 2\r\nST: {st}\r\n\r\n"
                    );
                    let _ = s.send_to(msg.as_bytes(), "239.255.255.250:1900");
                }
                next_send = Instant::now() + Duration::from_millis(800);
            }
            let Ok((n, from)) = s.recv_from(&mut buf) else {
                continue;
            };
            let text = String::from_utf8_lossy(&buf[..n]);
            let Some(loc) = header(&text, "location") else {
                continue;
            };
            // Only follow a description URL on the device that answered, and
            // only on the local network: an answer can't send us off to make
            // requests to some other host.
            if !location_ok(loc.trim(), from) {
                continue;
            }
            if let Ok(igd) = Igd::from_location(loc.trim()) {
                return Ok(igd);
            }
        }
        Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "no UPnP router found",
        ))
    }

    fn from_location(loc: &str) -> io::Result<Igd> {
        let (host, path) = split_url(loc).ok_or_else(|| io::Error::other("bad UPnP URL"))?;
        let (body, local_ip) = http(host, "GET", &path, &[], "")?;
        for service in [
            "urn:schemas-upnp-org:service:WANIPConnection:2",
            "urn:schemas-upnp-org:service:WANIPConnection:1",
            "urn:schemas-upnp-org:service:WANPPPConnection:1",
        ] {
            let Some(at) = body.find(service) else {
                continue;
            };
            let rest = &body[at..];
            let end = rest.find("</service>").unwrap_or(rest.len());
            let Some(ctl) = tag(&rest[..end], "controlURL") else {
                continue;
            };
            let control_path = if ctl.starts_with("http") {
                split_url(ctl).map(|(_, p)| p).unwrap_or_default()
            } else if ctl.starts_with('/') {
                ctl.to_string()
            } else {
                format!("/{ctl}")
            };
            return Ok(Igd {
                host,
                control_path,
                service: service.to_string(),
                local_ip,
            });
        }
        Err(io::Error::other("router has no WAN connection service"))
    }

    fn soap(&self, action: &str, args: &str) -> io::Result<String> {
        let body = format!(
            "<?xml version=\"1.0\"?>\r\n<s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" \
             s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\"><s:Body>\
             <u:{action} xmlns:u=\"{svc}\">{args}</u:{action}></s:Body></s:Envelope>",
            svc = self.service
        );
        let soap_action = format!("\"{}#{action}\"", self.service);
        let (resp, _) = http(
            self.host,
            "POST",
            &self.control_path,
            &[
                ("Content-Type", "text/xml; charset=\"utf-8\""),
                ("SOAPAction", &soap_action),
            ],
            &body,
        )?;
        if resp.contains("<s:Fault") || resp.contains(":Fault>") || resp.contains("<Fault") {
            let code = tag(&resp, "errorCode").unwrap_or("?");
            return Err(io::Error::other(format!("UPnP {action} refused ({code})")));
        }
        Ok(resp)
    }

    fn add(&self, port: u16, lease: u32) -> io::Result<()> {
        let args = format!(
            "<NewRemoteHost></NewRemoteHost><NewExternalPort>{port}</NewExternalPort>\
             <NewProtocol>UDP</NewProtocol><NewInternalPort>{port}</NewInternalPort>\
             <NewInternalClient>{}</NewInternalClient><NewEnabled>1</NewEnabled>\
             <NewPortMappingDescription>{DESCRIPTION}</NewPortMappingDescription>\
             <NewLeaseDuration>{lease}</NewLeaseDuration>",
            self.local_ip
        );
        match self.soap("AddPortMapping", &args) {
            // Some routers only allow permanent mappings (error 725); we remove it on exit.
            Err(e) if lease != 0 && e.to_string().contains("725") => self.add(port, 0),
            r => r.map(|_| ()),
        }
    }

    fn delete(&self, port: u16) -> io::Result<()> {
        let args = format!(
            "<NewRemoteHost></NewRemoteHost><NewExternalPort>{port}</NewExternalPort>\
             <NewProtocol>UDP</NewProtocol>"
        );
        self.soap("DeletePortMapping", &args).map(|_| ())
    }

    fn external_ip(&self) -> io::Result<Ipv4Addr> {
        let r = self.soap("GetExternalIPAddress", "")?;
        tag(&r, "NewExternalIPAddress")
            .and_then(|s| s.trim().parse().ok())
            .ok_or_else(|| io::Error::other("router did not say its public IP"))
    }
}

/// Minimal HTTP/1.1 for talking to the router on the LAN. Returns the body
/// and our own local IP on that connection.
fn http(
    host: SocketAddr,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &str,
) -> io::Result<(String, Ipv4Addr)> {
    let mut s = TcpStream::connect_timeout(&host, Duration::from_secs(2))?;
    s.set_read_timeout(Some(Duration::from_secs(3)))?;
    s.set_write_timeout(Some(Duration::from_secs(3)))?;
    let local_ip = match s.local_addr()? {
        SocketAddr::V4(a) => *a.ip(),
        SocketAddr::V6(_) => return Err(io::Error::other("router is IPv6-only")),
    };
    let mut req = format!(
        "{method} {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\nContent-Length: {}\r\n",
        body.len()
    );
    for (k, v) in headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    req.push_str("\r\n");
    req.push_str(body);
    s.write_all(req.as_bytes())?;
    let mut raw = Vec::new();
    // Cap what we read from the router.
    let _ = s.take(256 * 1024).read_to_end(&mut raw);
    let text = String::from_utf8_lossy(&raw).into_owned();
    let body = text
        .split_once("\r\n\r\n")
        .map(|(_, b)| b.to_string())
        .unwrap_or_default();
    Ok((body, local_ip))
}

/// Is `loc` (a UPnP description URL from an SSDP answer that came from
/// `from`) on that same device, at a private or link-local IPv4 address?
fn location_ok(loc: &str, from: SocketAddr) -> bool {
    match (split_url(loc), from) {
        (Some((SocketAddr::V4(at), _)), SocketAddr::V4(f)) => {
            at.ip() == f.ip() && (at.ip().is_private() || at.ip().is_link_local())
        }
        _ => false,
    }
}

fn split_url(url: &str) -> Option<(SocketAddr, String)> {
    let rest = url.strip_prefix("http://")?;
    let (hostport, path) = match rest.find('/') {
        Some(i) => (&rest[..i], rest[i..].to_string()),
        None => (rest, "/".to_string()),
    };
    let addr = if hostport.contains(':') {
        hostport.parse().ok()?
    } else {
        SocketAddr::new(hostport.parse().ok()?, 80)
    };
    Some((addr, path))
}

fn header<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    text.lines().find_map(|l| {
        let (k, v) = l.split_once(':')?;
        k.trim().eq_ignore_ascii_case(name).then_some(v.trim())
    })
}

/// Text of the first `<name>...</name>`, ignoring any namespace prefix.
fn tag<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    let mut from = 0;
    while let Some(i) = xml[from..].find(name) {
        let at = from + i;
        let open_end = xml[at..].find('>')? + at;
        let is_open = xml[..at].ends_with('<') || xml[..at].rsplit('<').next()?.ends_with(':');
        if is_open && !xml[..at].ends_with("</") {
            let close = xml[open_end..].find("</")? + open_end;
            return Some(xml[open_end + 1..close].trim());
        }
        from = at + name.len();
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_gateway_tables() {
        let bsd = "   route to: default\n   gateway: 192.168.1.1\n";
        assert_eq!(parse_bsd_gateway(bsd), Some("192.168.1.1".parse().unwrap()));
        let win = "\
Network Destination        Netmask          Gateway       Interface  Metric
          0.0.0.0          0.0.0.0         10.0.0.1         10.0.0.5     50
          0.0.0.0          0.0.0.0      192.168.1.1      192.168.1.9     25
";
        assert_eq!(
            parse_windows_route(win),
            Some("192.168.1.1".parse().unwrap())
        );
        assert_eq!(parse_windows_route("no table here"), None);
    }

    #[test]
    fn parses_router_xml_and_urls() {
        assert_eq!(
            split_url("http://192.168.1.1:5000/rootDesc.xml"),
            Some(("192.168.1.1:5000".parse().unwrap(), "/rootDesc.xml".into()))
        );
        assert_eq!(
            split_url("http://10.0.0.1/x"),
            Some(("10.0.0.1:80".parse().unwrap(), "/x".into()))
        );
        let resp = "<s:Envelope><s:Body><u:GetExternalIPAddressResponse>\
                    <NewExternalIPAddress>203.0.113.7</NewExternalIPAddress>\
                    </u:GetExternalIPAddressResponse></s:Body></s:Envelope>";
        assert_eq!(tag(resp, "NewExternalIPAddress"), Some("203.0.113.7"));
        let desc = "<service><serviceType>urn:x</serviceType><controlURL>/ctl/IPConn</controlURL></service>";
        assert_eq!(tag(desc, "controlURL"), Some("/ctl/IPConn"));
        assert_eq!(
            header("HTTP/1.1 200 OK\r\nLOCATION: http://a/b\r\n", "location"),
            Some("http://a/b")
        );
    }

    #[test]
    fn upnp_descriptions_must_come_from_the_router_that_answered() {
        let router: SocketAddr = "192.168.1.1:1900".parse().unwrap();
        assert!(location_ok("http://192.168.1.1:5000/rootDesc.xml", router));
        // Pointing somewhere else (another LAN host, the internet) is refused.
        assert!(!location_ok("http://192.168.1.50:80/x.xml", router));
        assert!(!location_ok("http://203.0.113.9/x.xml", router));
        let public: SocketAddr = "203.0.113.9:1900".parse().unwrap();
        assert!(!location_ok("http://203.0.113.9/x.xml", public));
        assert!(!location_ok("https://192.168.1.1/x.xml", router));
    }

    #[test]
    fn recognises_shared_addresses() {
        assert!(is_public("203.0.113.7".parse().unwrap()));
        assert!(!is_public("100.89.169.3".parse().unwrap())); // CGNAT range
        assert!(!is_public("192.168.1.5".parse().unwrap()));
        assert!(!is_public("10.1.2.3".parse().unwrap()));
    }
}
