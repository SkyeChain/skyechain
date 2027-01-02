//! Joining a network. A new player connects to any node, learns the genesis and peer id, and
//! downloads the current game state instead of replaying months of blocks. The join code names signers
//! the newcomer's friend knows; the state must carry their signatures.
use std::io::{Read as _, Write as _};
use std::net::{IpAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use borsh::{BorshDeserialize, BorshSerialize};
use eyre::{bail, eyre, Result, WrapErr};
use malachite::app::net::Multiaddr;
use malachite::app::types::core::Round;
use malachite::app::types::Keypair;

use crate::bft::{BlockId, Height, ValidatorSet};
use crate::chain::{audit, join_code, Chain, Tip};
use crate::exec::{K_COUNCIL, K_META, K_PREV_SET, K_SET};
use crate::keys::{NodeKeys, Wallet};
use crate::node::{found, Node, Options};
use crate::state::{Addr, Kv, LtHash, Read};
use crate::types::{Active, Council, Genesis, Meta, Pass};

pub const DEFAULT_PORT: u16 = 26656;
const MAX_FRAME: u32 = 8 << 20;
const MAX_GUESTS: usize = 4;
/// How long a visitor may idle, and the slowest they may be after that, in bytes per second.
const PATIENCE: Duration = Duration::from_secs(8);
const SLOWEST: f64 = 50_000.0;
/// How long the block that signs a snapshot may take to arrive.
const NEXT_BLOCK: Duration = Duration::from_secs(40);
/// shortcut: a joining player holds the whole state in memory; stream it to disk before it nears this.
const MAX_DOWNLOAD: usize = 1 << 30;

#[derive(BorshSerialize, BorshDeserialize)]
struct Hello {
    genesis: Genesis,
    peer: String,
    port: u16,
}

/// A connection with a deadline that only real progress pushes back.
pub(crate) struct Timed(pub(crate) TcpStream, pub(crate) Instant);
impl Timed {
    fn left(&self) -> std::io::Result<Option<Duration>> {
        match self.1.saturating_duration_since(Instant::now()) {
            Duration::ZERO => Err(std::io::ErrorKind::TimedOut.into()),
            d => Ok(Some(d.min(Duration::from_secs(20)))),
        }
    }
    fn moved(&mut self, n: usize) -> usize {
        self.1 += Duration::from_secs_f64(n as f64 / SLOWEST);
        n
    }
}
impl std::io::Read for Timed {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        self.0.set_read_timeout(self.left()?)?;
        self.0.read(b).map(|n| self.moved(n))
    }
}
impl std::io::Write for Timed {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0.set_write_timeout(self.left()?)?;
        self.0.write(b).map(|n| self.moved(n))
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.0.flush()
    }
}

fn send(s: &mut Timed, v: &impl BorshSerialize) -> Result<()> {
    let b = borsh::to_vec(v)?;
    s.write_all(&(b.len() as u32).to_be_bytes())?;
    s.write_all(&b)?;
    Ok(())
}
fn recv<T: BorshDeserialize>(s: &mut Timed) -> Result<T> {
    let mut n = [0; 4];
    s.read_exact(&mut n)?;
    let n = u32::from_be_bytes(n);
    if n > MAX_FRAME {
        bail!("peer sent an oversized message");
    }
    let mut b = vec![0; n as usize];
    s.read_exact(&mut b)?;
    Ok(borsh::from_slice(&b)?)
}

/// Welcome newcomers on the port after the peer-to-peer one.
pub fn serve(node: Node, w: Wallet, opt: &Options) -> Result<()> {
    let host = if opt.local { "127.0.0.1" } else { "0.0.0.0" };
    let l = TcpListener::bind((host, opt.port + 1))?;
    let port = opt.port;
    static GUESTS: Mutex<Vec<IpAddr>> = Mutex::new(vec![]);
    std::thread::Builder::new().name("welcome".into()).spawn(move || {
        for s in l.incoming().flatten() {
            let Ok(ip) = s.peer_addr().map(|a| a.ip()) else { continue };
            {
                let mut g = GUESTS.lock().unwrap();
                if g.len() >= MAX_GUESTS || (!ip.is_loopback() && g.contains(&ip)) {
                    continue;
                }
                g.push(ip);
            }
            let (node, w) = (node.clone(), w.clone());
            std::thread::spawn(move || {
                if let Err(e) = welcome(&node, &w, Timed(s, Instant::now() + PATIENCE), port) {
                    tracing::debug!("newcomer left: {e:#}");
                }
                let mut g = GUESTS.lock().unwrap();
                let at = g.iter().position(|x| *x == ip).unwrap();
                g.remove(at);
            });
        }
    })?;
    Ok(())
}

fn welcome(node: &Node, w: &Wallet, mut s: Timed, port: u16) -> Result<()> {
    let peer = Keypair::ed25519_from_bytes(node.keys.network)?.public().to_peer_id().to_string();
    let genesis = node.chain().genesis.clone();
    send(&mut s, &Hello { genesis, peer, port })?;
    let mut code = [0; CODE];
    s.read_exact(&mut code)?;
    let known = std::str::from_utf8(&code).ok().and_then(|c| node.chain().signers_of(c));
    let mut guest = Addr::default();
    s.read_exact(&mut guest)?;
    // Whoever has the code is a friend of someone here, so we vouch for them when they register.
    let pass = {
        let c = node.chain();
        (known.is_some() && c.account(&w.addr).is_some()).then(|| Pass::sign(&c.meta.chain, &w.key, &guest))
    };
    send(&mut s, &(&known, pass))?;
    let mut want = [0];
    s.read_exact(&mut want)?;
    if want[0] == 0 || known.is_none() {
        return Ok(());
    }
    let (state, tip) = node.chain().snapshot()?;
    let height = tip.as_ref().map_or(0, |t| t.block.block.height);
    let mut last: Option<Vec<u8>> = None;
    loop {
        let page = state.page(last.as_deref(), 2000)?;
        send(&mut s, &page)?;
        match page.last() {
            Some((k, _)) => last = Some(k.clone()),
            None => break,
        }
    }
    send(&mut s, &tip)?;
    // A block signs the state its predecessor left, so the one after the snapshot proves it.
    let until = Instant::now() + NEXT_BLOCK;
    let next = loop {
        let next = node.chain().tip(height + 1);
        if next.is_some() || Instant::now() > until {
            break next;
        }
        std::thread::sleep(Duration::from_millis(200));
    };
    s.1 = s.1.max(Instant::now() + PATIENCE);
    send(&mut s, &next)
}

/// Length of a join code.
const CODE: usize = 20;

/// Split `HOST#CODE`, forgiving the letters people misread.
fn split_code(s: &str) -> (&str, Option<String>) {
    let (host, code) = s.trim().split_once('#').map_or((s.trim(), None), |(h, c)| (h.trim(), Some(c)));
    let tidy = |c: char| match c.to_ascii_lowercase() {
        'o' => '0',
        'i' | 'l' => '1',
        c => c,
    };
    (host, code.map(|c| c.chars().filter(|c| c.is_ascii_alphanumeric()).map(tidy).collect()))
}

pub struct Launch {
    pub dir: PathBuf,
    pub port: u16,
    /// Found a new network, with this founder name.
    pub new: Option<String>,
    /// With `new`: a test realm, where new rules start a minute after the vote.
    pub test: bool,
    /// `HOST[:PORT]#CODE` of any node of an existing network. A saved ledger needs no code to rejoin.
    pub join: Option<String>,
    /// Replay and verify every block from genesis instead of downloading the state.
    pub full: bool,
    pub local: bool,
    pub archive: bool,
    /// `HOST[:PORT]` of other nodes to stay connected to, see `befriend`.
    pub friends: Vec<String>,
}

impl Launch {
    pub fn wallet_path(&self) -> PathBuf {
        self.dir.join("wallet.key")
    }

    /// Open or create the ledger in `dir`.
    pub fn open(&self, w: &Wallet) -> Result<(Chain, NodeKeys, Options)> {
        std::fs::create_dir_all(&self.dir)?;
        let keys = NodeKeys::open(&self.dir.join("node.key"))?;
        let book = self.dir.join("peers.txt");
        let mut peers: Vec<String> = std::fs::read_to_string(&book).unwrap_or_default().lines().map(Into::into).collect();
        let have = Chain::exists(&self.dir);
        let door = self.join.as_ref().map(|j| split_code(j)).map(|(host, code)| (host, code, knock(host)));
        let chain = match (door, &self.new) {
            // A node that already knows the realm restarts without the friend it once joined through.
            (Some((host, _, Err(e))), _) if have => {
                tracing::warn!("{host}: {e:#}. Using the players met before");
                Chain::open(&self.dir, self.archive)?
            }
            (Some((host, code, door)), _) => {
                let (hello, addr, mut stream) = door?;
                let chain = if have {
                    let c = Chain::open(&self.dir, self.archive)?;
                    if c.meta.chain != hello.genesis.id() {
                        bail!("{host} runs a different network than the one saved here");
                    }
                    c
                } else {
                    let code = code.filter(|c| c.len() == CODE).ok_or_else(|| {
                        eyre!("add the join code after the address, like ADDRESS#CODE. Your friend finds it in the Realm tab")
                    })?;
                    let id = hello.genesis.id();
                    let (known, pass) = vouchers(&mut stream, &hello.genesis, &code, &w.addr)?;
                    // Whatever is still wrong with what the host sent shows while the new ledger is first opened.
                    let mut c = std::panic::catch_unwind(AssertUnwindSafe(|| match self.full {
                        true => Chain::create(&self.dir, &hello.genesis, self.archive),
                        false => download(&self.dir, hello.genesis, &known, stream, self.archive),
                    }))
                    .unwrap_or_else(|_| Err(eyre!("the download is damaged")))?;
                    // A bad one would be worse than none: everyone would turn us away.
                    if let Some(p) = pass.filter(|p| p.verify(&id, &w.addr)) {
                        c.keep_pass(p)?;
                    }
                    c
                };
                // Only remember hosts that proved useful.
                // One entry per address: the network layer refuses two identities at the same one.
                let place = |p: &str| p.split("/p2p/").next().map(String::from);
                peers.retain(|p| place(p) != place(&addr));
                peers.push(addr);
                std::fs::write(&book, peers.join("\n"))?;
                chain
            }
            _ if have => Chain::open(&self.dir, self.archive)?,
            (None, Some(name)) => found(&self.dir, name, w, &keys, self.archive, self.test)?,
            (None, None) => bail!("no network yet: found one or join one"),
        };
        let opt = Options { dir: self.dir.clone(), port: self.port, peers, local: self.local, archive: self.archive };
        Ok((chain, keys, opt))
    }
}

/// Stay connected to these hosts as well, trying again until each has answered once.
/// Nodes behind a router or a cloud address only tell others their private one, so nobody can pass it on.
pub async fn befriend(node: Node, mut hosts: Vec<String>) {
    while !hosts.is_empty() {
        for host in std::mem::take(&mut hosts) {
            let h = split_code(&host).0.to_string();
            let met = tokio::task::spawn_blocking(move || knock(&h)).await.unwrap_or_else(|e| Err(e.into()));
            let r = match met {
                Ok((hello, addr, _)) if hello.genesis.id() == node.chain().meta.chain => node.keep(&addr).await,
                Ok(_) => Err(eyre!("runs a different network")),
                Err(e) => Err(e),
            };
            match r {
                Ok(()) => println!("staying connected to {host}"),
                Err(e) => {
                    tracing::warn!("--peer {host}: {e:#}. Trying again soon");
                    hosts.push(host);
                }
            }
        }
        tokio::time::sleep(Duration::from_secs(30)).await;
    }
}

fn knock(host: &str) -> Result<(Hello, String, Timed)> {
    let host = host.trim();
    let target = if host.contains(':') { host.to_string() } else { format!("{host}:{DEFAULT_PORT}") };
    let (name, port) = target.rsplit_once(':').unwrap();
    let port: u16 = port.parse().wrap_err("that is not a valid address")?;
    let welcome = port.checked_add(1).ok_or_else(|| eyre!("that is not a valid address"))?;
    let addr = (name, welcome).to_socket_addrs().wrap_err("cannot find that address")?.find(|a| a.is_ipv4());
    let addr = addr.ok_or_else(|| eyre!("cannot find that address"))?;
    let s = TcpStream::connect_timeout(&addr, Duration::from_secs(8)).wrap_err("nobody answered at that address")?;
    let mut s = Timed(s, Instant::now() + PATIENCE);
    let hello: Hello = recv(&mut s)?;
    let multi = format!("/ip4/{}/tcp/{}/p2p/{}", addr.ip(), hello.port, hello.peer);
    multi.parse::<Multiaddr>().wrap_err("that host sent a bad address")?;
    Ok((hello, multi, s))
}

/// The signers behind a join code. The host tells us who they are; only the right answer fits the code.
/// They also vouch for us, which gets us registered past a flood of strangers.
fn vouchers(s: &mut Timed, genesis: &Genesis, code: &str, me: &Addr) -> Result<(Vec<Active>, Option<Pass>)> {
    s.write_all(code.as_bytes())?;
    s.write_all(me)?;
    let (known, pass): (Option<Vec<Active>>, Option<Pass>) = recv(s)?;
    let known = known.ok_or_else(|| eyre!("that player does not know this join code. Ask for a new one"))?;
    if join_code(&genesis.id(), &known) != code {
        bail!("that host is not part of the realm this join code belongs to");
    }
    Ok((known, pass))
}

fn download(dir: &Path, genesis: Genesis, known: &[Active], mut s: Timed, archive: bool) -> Result<Chain> {
    s.write_all(&[1])?;
    let mut kvs: Vec<Kv> = vec![];
    let mut size = 0;
    loop {
        let page: Vec<Kv> = recv(&mut s)?;
        if page.is_empty() {
            break;
        }
        size += page.iter().map(|(k, v)| k.len() + v.len() + 64).sum::<usize>();
        if size > MAX_DOWNLOAD {
            bail!("the download is too large");
        }
        kvs.extend(page);
    }
    let tip: Option<Tip> = recv(&mut s)?;
    s.1 = s.1.max(Instant::now() + NEXT_BLOCK + PATIENCE);
    let next: Option<Tip> = recv(&mut s)?;
    let next = next.ok_or_else(|| eyre!("the realm is paused. Try again once it makes blocks"))?;
    // A repeated key would be checked in one version and saved in another.
    if !kvs.is_sorted_by(|a, b| a.0 < b.0) {
        bail!("the download is damaged");
    }
    // Entries that do not even decode make the reader panic. Here that is the host's fault, not ours.
    std::panic::catch_unwind(|| inspect(&kvs, &tip, &next, known, &genesis)).map_err(|_| eyre!("the download is damaged"))??;
    Chain::import(dir, &genesis, kvs.into_iter(), tip, archive)
}

fn inspect(kvs: &[Kv], tip: &Option<Tip>, next: &Tip, known: &[Active], genesis: &Genesis) -> Result<()> {
    let state = Downloaded(kvs);
    let meta: Meta = state.get(K_META).ok_or_else(|| eyre!("the download is incomplete"))?;
    let proven = match tip {
        None => meta.height == 0,
        Some(t) => {
            let signers = ValidatorSet::new(&state.get::<Vec<Active>>(K_PREV_SET).unwrap_or_default(), [0; 32]);
            let id = t.block.block.id();
            t.block.block.height == meta.height
                && id == BlockId(meta.last_block)
                && signers.find(&t.block.block.proposer).is_some_and(|v| t.block.verify(&genesis.id(), &v.key))
                && t.commit.proves(&genesis.id(), &signers, meta.height, id)
        }
    };
    state.get::<Council>(K_COUNCIL).ok_or_else(|| eyre!("the download is incomplete"))?;
    let set = state.get::<Vec<Active>>(K_SET).unwrap_or_default();
    // Bad keys or no stake would only surface after saving. Here the caller catches the panic.
    let set = ValidatorSet::new(&set, [0; 32]);
    set.proposer(Height(1), Round::new(0));
    // The next block holds the hash of this very state. Its signers must include enough of those we know.
    let (b, known) = (&next.block.block, ValidatorSet::new(known, [0; 32]));
    let signed = b.height == meta.height + 1
        && b.prev == meta.last_block
        && b.root == LtHash::of(kvs).root()
        && next.commit.proves(&genesis.id(), &set, b.height, b.id())
        && next.commit.vouched_by(&genesis.id(), &known, b.height, b.id());
    if !proven || !signed || meta.chain != genesis.id() {
        bail!("the download does not match the network's signatures");
    }
    audit(&state)
}

/// Sorted entries, as sent by `welcome`.
struct Downloaded<'a>(&'a [Kv]);
impl Read for Downloaded<'_> {
    fn get_raw(&self, k: &[u8]) -> Option<Vec<u8>> {
        self.0.iter().find(|e| e.0 == k).map(|e| e.1.clone())
    }
    fn range(&self, from: &[u8], to: &[u8]) -> Vec<Kv> {
        self.0.iter().filter(|e| &e.0[..] >= from && &e.0[..] < to).cloned().collect()
    }
}
