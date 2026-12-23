//! One ordered stream and latest-value datagrams per authenticated seat.
//! All I/O runs on Tokio workers. The authority only polls bounded queues.
use super::*;
use quinn::{Connection, Endpoint, RecvStream, SendStream};
use ring::{
    digest,
    rand::{SecureRandom, SystemRandom},
};
use std::{net::SocketAddr, sync::Arc, time::Duration};
use subtle::ConstantTimeEq;
use tokio::sync::{mpsc, watch, Semaphore};

pub type Error = Box<dyn std::error::Error + Send + Sync>;
pub type Outcome<T> = Result<T, Error>;
pub type Token = [u8; 32];
const AGREEMENT_REJECTED: u32 = 3;
pub fn random() -> Outcome<Token> {
    let mut t = [0; 32];
    SystemRandom::new()
        .fill(&mut t)
        .map_err(|_| "OS randomness unavailable")?;
    Ok(t)
}
pub fn fingerprint(cert: &[u8]) -> String {
    digest::digest(&digest::SHA256, cert)
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
fn config() -> Arc<quinn::TransportConfig> {
    let mut c = quinn::TransportConfig::default();
    // Variable packet delay can reorder several ticks. Use delivery-rate
    // congestion control so random loss does not starve the input datagrams.
    c.packet_threshold(8)
        .congestion_controller_factory(Arc::new(quinn::congestion::BbrConfig::default()));
    c.max_concurrent_bidi_streams(1u32.into())
        .max_concurrent_uni_streams(0u32.into())
        .receive_window((256 * 1024u32).into())
        .send_window(256 * 1024)
        .datagram_receive_buffer_size(Some(8 * MTU))
        .datagram_send_buffer_size(2 * MTU)
        .max_idle_timeout(Some(Duration::from_secs(10).try_into().unwrap()))
        .keep_alive_interval(Some(Duration::from_secs(2)));
    Arc::new(c)
}
pub fn server(bind: SocketAddr) -> Outcome<(Endpoint, Vec<u8>)> {
    let key = rcgen::generate_simple_self_signed(vec!["openkart.local".into()])?;
    let cert = key.cert.der().clone();
    let mut cfg = quinn::ServerConfig::with_single_cert(
        vec![cert.clone()],
        rustls::pki_types::PrivatePkcs8KeyDer::from(key.signing_key.serialize_der()).into(),
    )?;
    cfg.transport_config(config());
    Ok((Endpoint::server(cfg, bind)?, cert.to_vec()))
}
#[derive(Serialize, Deserialize)]
pub struct Hello {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub predict_grid: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub render_grid: bool,
    pub seat: u8,
    pub token: Token,
    pub loaded: Agreement,
}
async fn write(s: &mut SendStream, b: &[u8]) -> Outcome<()> {
    if b.len() > MAX_STREAM {
        return Err("frame too large".into());
    }
    s.write_all(&(b.len() as u32).to_be_bytes()).await?;
    s.write_all(b).await?;
    Ok(())
}
async fn read(s: &mut RecvStream, max: usize) -> Outcome<Vec<u8>> {
    let mut h = [0; 4];
    s.read_exact(&mut h).await?;
    let n = u32::from_be_bytes(h) as usize;
    if n > max {
        return Err("frame too large".into());
    }
    let mut b = vec![0; n];
    s.read_exact(&mut b).await?;
    Ok(b)
}
pub struct Pending(Connection, SendStream, RecvStream);
pub fn listen(ep: Endpoint, race: RaceId) -> mpsc::Receiver<(Hello, Pending)> {
    listen_room(ep, race).0
}

// A separate short request carries no input or agreement. It cannot replace
// a link, spend a retry, rotate an invitation or make a driver ready.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Preparing {
    pub reloading: u8,
    pub token: Token,
}
const PREPARING: u32 = 4;
const PREPARATION_EXPIRED: u32 = 5;
type Requests<T> = mpsc::Receiver<(T, Pending)>;

pub(crate) fn listen_room(ep: Endpoint, race: RaceId) -> (Requests<Hello>, Requests<Preparing>) {
    let (tx, rx) = mpsc::channel(16);
    let (prepare, requests) = mpsc::channel(16);
    tokio::spawn(async move {
        let permits = Arc::new(Semaphore::new(16));
        while let Some(incoming) = ep.accept().await {
            let Ok(permit) = permits.clone().try_acquire_owned() else {
                incoming.refuse();
                continue;
            };
            let tx = tx.clone();
            let prepare = prepare.clone();
            tokio::spawn(async move {
                let _permit = permit;
                let _ = tokio::time::timeout(Duration::from_secs(5), async {
                    let conn = incoming.await?;
                    let (send, mut recv) = conn.accept_bi().await?;
                    let bytes = read(&mut recv, 8192).await?;
                    let h = match decode::<Hello>(race, &bytes) {
                        Ok(h) => h,
                        Err(_) => {
                            if bytes.len() <= 256 {
                                if let Ok(request) = decode::<Preparing>(race, &bytes) {
                                    let _ = prepare.try_send((request, Pending(conn, send, recv)));
                                    return Ok(());
                                }
                            }
                            // Advertise only the public envelope version before authentication.
                            conn.close(AGREEMENT_REJECTED.into(), invalid_invitation().as_bytes());
                            return Ok(());
                        }
                    };
                    let _ = tx.try_send((h, Pending(conn, send, recv)));
                    Ok::<_, Error>(())
                })
                .await;
            });
        }
    });
    (rx, requests)
}

async fn open(addr: SocketAddr, der: &[u8], pin: &str) -> Outcome<(Endpoint, Connection)> {
    if fingerprint(der) != pin {
        return Err("certificate pin mismatch".into());
    }
    let mut roots = rustls::RootCertStore::empty();
    roots.add(der.to_vec().into())?;
    let mut cfg = quinn::ClientConfig::with_root_certificates(Arc::new(roots))?;
    cfg.transport_config(config());
    let mut ep = Endpoint::client(
        if addr.is_ipv4() {
            "0.0.0.0:0"
        } else {
            "[::]:0"
        }
        .parse()?,
    )?;
    ep.set_default_client_config(cfg);
    let c = ep.connect(addr, "openkart.local")?.await?;
    Ok((ep, c))
}

/// Only an authenticated response can distinguish an expired window from
/// an available one. Either still requires normal admission.
pub(crate) async fn preparing(
    addr: SocketAddr,
    der: &[u8],
    pin: &str,
    race: RaceId,
    request: Preparing,
) -> Outcome<bool> {
    let (_ep, c) = open(addr, der, pin).await?;
    let (mut s, _r) = c.open_bi().await?;
    write(&mut s, &encode(race, &request)?).await?;
    match c.closed().await {
        quinn::ConnectionError::ApplicationClosed(close)
            if close.error_code == PREPARING.into() =>
        {
            Ok(true)
        }
        quinn::ConnectionError::ApplicationClosed(close)
            if close.error_code == PREPARATION_EXPIRED.into() =>
        {
            Ok(false)
        }
        _ => Err("Reconnect preparation unavailable".into()),
    }
}

pub async fn connect(
    addr: SocketAddr,
    der: &[u8],
    pin: &str,
    race: RaceId,
    hello: Hello,
) -> Outcome<(Endpoint, Link, Token)> {
    let (ep, c) = open(addr, der, pin).await?;
    let (mut s, mut r) = c.open_bi().await?;
    write(&mut s, &encode(race, &hello)?).await?;
    let reply = read(&mut r, 256)
        .await
        .map_err(|error| match c.close_reason() {
            Some(quinn::ConnectionError::ApplicationClosed(close))
                if close.error_code == AGREEMENT_REJECTED.into() =>
            {
                Error::from(format!(
                    "Room rejected: {}",
                    String::from_utf8_lossy(&close.reason)
                ))
            }
            _ => error,
        })?;
    let token = decode(race, &reply)?;
    Ok((ep, Pending(c, s, r).start(race, None), token))
}
pub(crate) fn invalid_invitation() -> String {
    format!("Invalid invitation or agreement (expected direct protocol {VERSION})")
}

pub struct Ticket {
    seat: u8,
    secret: Token,
    retry: Option<(Token, std::time::Instant)>,
}
impl Ticket {
    pub fn new(seat: u8) -> Outcome<Self> {
        Ok(Self {
            seat,
            secret: random()?,
            retry: None,
        })
    }
    pub fn initial(&self) -> Token {
        self.secret
    }
    pub(crate) fn current(&self, request: &Preparing) -> bool {
        self.seat != 0
            && self.seat == request.reloading
            && bool::from(self.secret.ct_eq(&request.token))
    }
    pub fn saved(&mut self) {
        self.retry = None
    }
    pub fn reclaim(
        &mut self,
        seat: u8,
        token: &Token,
        expired: bool,
        disconnected: bool,
    ) -> Outcome<Token> {
        self.reclaim_checked(seat, token, expired, disconnected, || Ok(()))
    }

    pub(crate) fn admit(
        &mut self,
        hello: &Hello,
        expired: bool,
        disconnected: bool,
        manifest: &Manifest,
    ) -> Outcome<Token> {
        self.reclaim_checked(hello.seat, &hello.token, expired, disconnected, || {
            hello.loaded.check(manifest)
        })
    }

    // Authenticate before revealing field differences. A rejected agreement
    // must never rotate the invitation or consume the lost-ack retry.
    fn reclaim_checked(
        &mut self,
        seat: u8,
        token: &Token,
        expired: bool,
        disconnected: bool,
        check: impl FnOnce() -> Result<(), String>,
    ) -> Outcome<Token> {
        // Only a current credential may learn that a seat is retired.
        // A lost-ack retry cannot reclaim a retired seat or reveal its status.
        let retry = !expired
            && disconnected
            && self.retry.as_ref().is_some_and(|(old, at)| {
                at.elapsed() < Duration::from_secs(4) && bool::from(old.ct_eq(token))
            });
        if seat != self.seat || (!retry && !bool::from(self.secret.ct_eq(token))) {
            return Err(invalid_invitation().into());
        }
        if expired {
            return Err("Driver marked DNF, reconnect window closed".into());
        }
        check()?;
        if retry {
            self.saved();
            return Ok(self.secret);
        }
        self.rotate(seat, token, expired)
    }
    pub fn rotate(&mut self, seat: u8, token: &Token, expired: bool) -> Outcome<Token> {
        if expired || seat != self.seat || !bool::from(self.secret.ct_eq(token)) {
            return Err("invalid ticket".into());
        }
        let next = random()?;
        self.retry = Some((self.secret, std::time::Instant::now()));
        self.secret = next;
        Ok(self.secret)
    }
}
pub struct Link {
    pub conn: Connection,
    outgoing: mpsc::Sender<Reliable>,
    incoming: mpsc::Receiver<Reliable>,
    latest: watch::Sender<Vec<u8>>,
    packets: mpsc::Receiver<Vec<u8>>,
}
impl Drop for Link {
    fn drop(&mut self) {
        self.conn.close(0u32.into(), b"done")
    }
}
impl Pending {
    pub(crate) fn preparation(self, available: bool) {
        let code = if available {
            PREPARING
        } else {
            PREPARATION_EXPIRED
        };
        self.0.close(code.into(), b"")
    }
    pub(crate) fn reject(self, reason: &str) {
        self.0.close(AGREEMENT_REJECTED.into(), reason.as_bytes());
    }

    pub fn start(self, race: RaceId, token: Option<Token>) -> Link {
        let Pending(conn, mut s, mut r) = self;
        let (outgoing, mut send) = mpsc::channel(64);
        // A single eight-car tick can emit 28 pair contacts plus gates and items.
        let (receive, incoming) = mpsc::channel(if token.is_some() { 16 } else { 64 });
        let (latest, mut updates) = watch::channel(Vec::<u8>::new());
        let (data, packets) = mpsc::channel(16);
        let c = conn.clone();
        tokio::spawn(async move {
            let writer = async {
                if let Some(ref t) = token {
                    write(&mut s, &encode(race, t)?).await?
                }
                while let Some(m) = send.recv().await {
                    write(&mut s, &encode(race, &m)?).await?
                }
                Ok::<_, Error>(())
            };
            let reader = async {
                let max = if token.is_some() { 4096 } else { MAX_STREAM };
                loop {
                    let msg = decode(race, &read(&mut r, max).await?)?;
                    // A lost segment can release many ordered frames at once.
                    // Apply stream backpressure on the client. Keep the server's
                    // strict bound for untrusted commands.
                    if token.is_none() {
                        receive.send(msg).await.map_err(|_| "receiver closed")?;
                    } else if receive.try_send(msg).is_err() {
                        return Err::<(), Error>("stream overflow".into());
                    }
                }
            };
            let transmit = async {
                while updates.changed().await.is_ok() {
                    let bytes = updates.borrow_and_update().clone();
                    if c.send_datagram(bytes.into()).is_err() {
                        break;
                    }
                }
            };
            let receive_packets = async {
                while let Ok(bytes) = c.read_datagram().await {
                    if bytes.len() <= MTU {
                        let _ = data.try_send(bytes.to_vec());
                    }
                }
            };
            tokio::select! {
                _ = writer => (),
                _ = reader => (),
                _ = transmit => (),
                _ = receive_packets => (),
            }
            c.close(1u32.into(), b"stream ended");
        });
        Link {
            conn,
            outgoing,
            incoming,
            latest,
            packets,
        }
    }
}
impl Link {
    pub fn send(&self, m: Reliable) -> bool {
        if self.outgoing.try_send(m).is_err() {
            self.conn.close(2u32.into(), b"slow consumer");
            return false;
        }
        true
    }
    pub(crate) fn queued(&self) -> usize {
        self.outgoing.max_capacity() - self.outgoing.capacity()
    }
    pub fn poll(&mut self) -> Option<Reliable> {
        self.incoming.try_recv().ok()
    }
    pub fn packet(&mut self) -> Option<Vec<u8>> {
        self.packets.try_recv().ok()
    }
    pub fn datagram(&self, b: Vec<u8>) {
        if b.len() <= MTU {
            self.latest.send_replace(b);
        }
    }
    // Quinn reports the path's smoothed RTT. A snapshot already spent
    // half a round trip in transit. Budget the return leg and two ticks.
    pub fn ahead(&self) -> u32 {
        lead(self.conn.rtt())
    }
}
fn lead(rtt: Duration) -> u32 {
    (rtt.as_millis()
        .div_ceil(u128::from(openkart_race_host::TICK_MS))
        + 2)
    .clamp(4, 20) as u32
}
#[test]
fn rotation_and_limits() {
    let mut t = Ticket::new(1).unwrap();
    let k = t.initial();
    assert!(t.rotate(2, &k, false).is_err());
    assert!(t.rotate(1, &k, true).is_err());
    let next = t.rotate(1, &k, false).unwrap();
    assert!(t.rotate(1, &k, false).is_err());
    assert_ne!(next, t.rotate(1, &next, false).unwrap());
    assert_eq!(
        [1, 100, 500].map(|ms| lead(Duration::from_millis(ms))),
        [4, 9, 20]
    );
}

#[tokio::test]
async fn stalled_writer_is_bounded() -> Outcome<()> {
    // A current-thread runtime cannot run the writer until this test yields.
    let (ep, der) = server("127.0.0.1:0".parse()?)?;
    let mut roots = rustls::RootCertStore::empty();
    roots.add(der.into())?;
    let mut peer = Endpoint::client("127.0.0.1:0".parse()?)?;
    peer.set_default_client_config(quinn::ClientConfig::with_root_certificates(Arc::new(
        roots,
    ))?);
    let connect = peer.connect(ep.local_addr()?, "openkart.local")?;
    let (client, host) = tokio::join!(connect, async { ep.accept().await.unwrap().await });
    let client = client?;
    let host = host?;
    let (mut send, _recv) = client.open_bi().await?;
    send.write_all(b"open").await?;
    let (send, recv) = host.accept_bi().await?;
    let link = Pending(host, send, recv).start(RaceId(1), None);
    for i in 0..=255 {
        link.datagram(vec![i]);
    }
    assert_eq!(&*link.latest.borrow(), &[255]);
    for _ in 0..64 {
        assert!(link.send(Reliable::Resync));
    }
    assert!(!link.send(Reliable::Resync));
    assert!(link.conn.close_reason().is_some());
    Ok(())
}

#[test]
fn preparation_requires_current_driver_without_spending_retry() -> Outcome<()> {
    let mut ticket = Ticket::new(8)?;
    let old = ticket.initial();
    let next = ticket.rotate(8, &old, false)?;
    let request = |seat, token| Preparing {
        reloading: seat,
        token,
    };
    assert!(!ticket.current(&request(8, old)));
    assert!(!ticket.current(&request(7, next)));
    let watch = Ticket::new(0)?;
    assert!(!watch.current(&request(0, watch.initial())));
    assert!(ticket.current(&request(8, next)));
    assert!(ticket.reclaim(8, &old, false, true)? == next);
    Ok(())
}

#[test]
fn m5_ticket_lost_before_save() -> Outcome<()> {
    let mut t = Ticket::new(2)?;
    let old = t.initial();
    let next = t.rotate(2, &old, false)?;
    assert!(t.reclaim(2, &old, false, false).is_err());
    for (seat, token) in [(2, old), (1, next), (2, [0; 32])] {
        let error = t
            .reclaim(seat, &token, true, true)
            .err()
            .ok_or("invalid invite admitted")?;
        assert_eq!(error.to_string(), invalid_invitation());
    }
    let error = t
        .reclaim(2, &next, true, true)
        .err()
        .ok_or("retired driver admitted")?;
    assert!(error.to_string().contains("Driver marked DNF"));
    // No rejection consumed the current credential or the retry.
    assert!(next == t.reclaim(2, &old, false, true)?);
    assert!(t.reclaim(2, &old, false, true).is_err());
    t.rotate(2, &next, false)?;
    t.saved();
    assert!(t.reclaim(2, &next, false, true).is_err());
    Ok(())
}
