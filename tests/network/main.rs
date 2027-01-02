//! Real node processes on real sockets, some of them crashing and some of them cheating.
//! Slow (blocks take 4 s): `cargo test --release -p skyechain --test network -- --ignored --nocapture`
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use malachite::app::types::core::Round;
use malachite::app::types::Keypair;
use skyechain::bft::{Height, Part};
use skyechain::chain::{now_ms, Chain};
use skyechain::exec::k_acc;
use skyechain::join::Launch;
use skyechain::keys::{NodeKeys, Wallet};
use skyechain::node::{self, Options};
use skyechain::rules::MIN_AUCTION;
use skyechain::state::Overlay;
use skyechain::types::{Account, Action, Founder, Genesis, Motion, Tx};

mod lost;

type Heights = Arc<Mutex<BTreeMap<u64, String>>>;

struct Peer {
    dir: PathBuf,
    port: u16,
    friends: Vec<String>,
    seen: Heights,
    child: Option<Child>,
}

impl Peer {
    fn start(&mut self) {
        let mut child = Command::new(env!("CARGO_BIN_EXE_skyechain-node"))
            .args(["--local", "--dir", self.dir.to_str().unwrap(), "--port", &self.port.to_string()])
            .args(self.friends.iter().flat_map(|f| ["--peer", f]))
            .stdout(Stdio::piped())
            .stderr(std::fs::File::create(self.dir.join("err.log")).unwrap())
            .spawn()
            .unwrap();
        let (out, seen) = (child.stdout.take().unwrap(), self.seen.clone());
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                let w: Vec<&str> = line.split(' ').collect();
                if w[0] == "height" {
                    seen.lock().unwrap().insert(w[1].parse().unwrap(), w[3].into());
                }
            }
        });
        self.child = Some(child);
    }
    fn signal(&self, name: &str) {
        let pid = self.child.as_ref().unwrap().id().to_string();
        assert!(Command::new("kill").args([&format!("-{name}"), &pid]).status().unwrap().success());
    }
    /// Like pulling the plug: no chance to save anything.
    fn kill(&mut self) {
        let mut c = self.child.take().unwrap();
        c.kill().unwrap();
        c.wait().unwrap();
    }
    fn height(&self) -> u64 {
        self.seen.lock().unwrap().keys().last().copied().unwrap_or(0)
    }
    fn wait_for(&self, h: u64, secs: u64) {
        let t = Instant::now();
        while self.height() < h {
            assert!(t.elapsed().as_secs() < secs, "stuck at {} waiting for {h} (see {:?})", self.height(), self.dir);
            std::thread::sleep(Duration::from_millis(200));
        }
    }
}
impl Drop for Peer {
    fn drop(&mut self) {
        if self.child.is_some() {
            self.kill();
        }
    }
}

fn wallet(n: u8) -> Wallet {
    Wallet::from_seed([n + 1; 32])
}
fn keys(n: u8) -> NodeKeys {
    NodeKeys::from_seed([n + 50; 32])
}

/// Two runs of these tests at once must not share ports, or they stall each other.
fn ports(from: u16) -> u16 {
    let free = |b: &u16| (*b..b + 100).all(|p| std::net::TcpListener::bind(("127.0.0.1", p)).is_ok());
    (from..60_000).step_by(1000).find(free).expect("no free ports")
}

/// `n` validators with equal stake, all knowing each other.
fn network(base: u16, n: u8) -> (tempfile::TempDir, Vec<Peer>) {
    let root = tempfile::tempdir().unwrap();
    let founders = (0..n)
        .map(|i| Founder { addr: wallet(i).addr, name: format!("hero_{i}"), gold: 100, stake: 100_000, keys: keys(i).public() })
        .collect();
    let genesis = Genesis { name: "test".into(), time_ms: now_ms(), founders, open: true };
    let port = |i: usize| base + i as u16 * 10;
    let peers = (0..n as usize)
        .map(|i| {
            let dir = root.path().join(i.to_string());
            Chain::create(&dir, &genesis, true).unwrap();
            std::fs::write(dir.join("node.key"), [i as u8 + 50; 32]).unwrap();
            let book: Vec<String> = (0..n as usize)
                .filter(|j| *j != i)
                .map(|j| {
                    let id = Keypair::ed25519_from_bytes(keys(j as u8).network).unwrap().public().to_peer_id();
                    format!("/ip4/127.0.0.1/tcp/{}/p2p/{id}", port(j))
                })
                .collect();
            std::fs::write(dir.join("peers.txt"), book.join("\n")).unwrap();
            Peer { dir, port: port(i), friends: vec![], seen: Default::default(), child: None }
        })
        .collect();
    (root, peers)
}

/// Signers who only hear of each other through `--peer`, some of them not up yet.
#[test]
#[ignore]
fn signers_meet_by_address() {
    let (_root, mut p) = network(ports(27700), 4);
    let all: Vec<String> = p.iter().map(|p| format!("127.0.0.1:{}", p.port)).collect();
    for (i, p) in p.iter_mut().enumerate() {
        std::fs::remove_file(p.dir.join("peers.txt")).unwrap();
        p.friends = all.iter().enumerate().filter(|(j, _)| *j != i).map(|(_, a)| a.clone()).collect();
        p.start();
        std::thread::sleep(Duration::from_secs(2));
    }
    p[0].wait_for(4, 90);
    p[3].wait_for(4, 30);
}

/// Every pair of nodes must report the same state hash for every height both have seen.
fn assert_agreement(peers: &[&Peer]) {
    let mut agreed: BTreeMap<u64, String> = BTreeMap::new();
    for p in peers {
        for (h, r) in p.seen.lock().unwrap().iter() {
            assert_eq!(agreed.entry(*h).or_insert_with(|| r.clone()), r, "split at height {h}");
        }
    }
    println!("{} heights compared across {} nodes: identical", agreed.len(), peers.len());
}

#[test]
#[ignore]
fn survives_crashes_and_halts_rather_than_splits() {
    let (_root, mut p) = network(ports(27100), 4);
    p.iter_mut().for_each(Peer::start);
    p[0].wait_for(3, 60);

    // One of four dies: the other three carry on.
    p[3].kill();
    let h = p[0].height();
    p[0].wait_for(h + 4, 90);

    // Two of four gone: no two-thirds majority, so nothing may be finalised.
    p[2].kill();
    std::thread::sleep(Duration::from_secs(6));
    let h = p[0].height();
    std::thread::sleep(Duration::from_secs(20));
    assert_eq!(p[0].height(), h, "finalised a block without two thirds");
    println!("halted safely at {h} with 2 of 4 validators");

    // They come back from the same disk after being killed mid-write, and the chain resumes.
    p[2].start();
    p[3].start();
    p[0].wait_for(h + 4, 150);
    p[3].wait_for(h + 4, 60);
    assert_agreement(&p.iter().collect::<Vec<_>>());
}

#[test]
#[ignore]
fn a_doctored_ledger_is_outvoted() {
    let (_root, mut p) = network(ports(27200), 4);
    // Validator 3 edits its own database to be rich, commitment included.
    {
        let mut c = Chain::open(&p[3].dir, true).unwrap();
        let mut a: Account = c.account(&wallet(3).addr).unwrap();
        a.gold = 900_000_000;
        let mut o = Overlay::new(&c.state);
        o.put(k_acc(&a.addr), &a);
        let writes = o.writes;
        c.force_state(writes);
    }
    p.iter_mut().for_each(Peer::start);
    p[0].wait_for(8, 150);
    let honest = [&p[0], &p[1], &p[2]];
    assert_agreement(&honest);
    assert_eq!(p[3].height(), 0, "the cheater must not advance a chain of its own");
    p[0].kill();
    let c = Chain::open(&p[0].dir, true).unwrap();
    assert!(c.account(&wallet(3).addr).unwrap().gold <= 100, "the forged gold must not exist for anyone else");
    c.audit().unwrap();
    println!("cheater stuck at height 0; honest nodes agree");
}

/// Four validators, plus a second copy of validator 3 running from a copy of its folder.
fn clone_validator(base: u16, network_key: [u8; 32]) -> (tempfile::TempDir, Vec<Peer>, node::Node, tokio::runtime::Runtime) {
    let (root, mut p) = network(base, 4);
    let dir = root.path().join("clone");
    let copy = |from: &str| std::fs::copy(p[3].dir.join(from), dir.join(from)).unwrap();
    std::fs::create_dir_all(&dir).unwrap();
    for f in std::fs::read_dir(&p[3].dir).unwrap() {
        copy(f.unwrap().file_name().to_str().unwrap());
    }
    let chain = Chain::open(&dir, true).unwrap();
    let mut twin = keys(3);
    twin.network = network_key;
    let peers = std::fs::read_to_string(dir.join("peers.txt")).unwrap().lines().map(String::from).collect();
    p.iter_mut().for_each(Peer::start);
    let rt = tokio::runtime::Runtime::new().unwrap();
    let node = rt.block_on(node::start(chain, twin, Options { dir, port: base + 90, peers, local: true, archive: true })).unwrap();

    (root, p, node, rt)
}

/// A player who copies their whole folder to a second PC. The copy signs its own blocks, but it shares the
/// original's network identity, and the others only ever hear one of the two.
#[test]
#[ignore]
fn a_copied_folder_cannot_split_the_chain() {
    let (_root, p, node, _rt) = clone_validator(ports(27500), keys(3).network);
    p[0].wait_for(15, 150);
    assert!(!node.chain().validator(&wallet(3).addr).unwrap().banned);
    assert_agreement(&p.iter().collect::<Vec<_>>());
}

#[test]
#[ignore]
fn a_cloned_validator_is_caught_and_slashed() {
    // The attacker runs validator 3's signing key a second time under another network identity, so
    // validator 3 signs two different blocks and votes every time it matters.
    let (_root, p, node, _rt) = clone_validator(ports(27300), [99; 32]);
    let t = Instant::now();
    let mut ready = 0;
    let v = loop {
        std::thread::sleep(Duration::from_millis(50));
        let (v, h, turn) = {
            let c = node.chain();
            let h = c.meta.height;
            let turn = c.set.proposer(Height(h + 1), Round::new(0)).address.0 == keys(3).address();
            (c.validator(&wallet(3).addr).unwrap(), h, turn)
        };
        if v.banned {
            println!("slashed from 100000 to {} at height {h}", v.stake);
            break v;
        }
        if turn && ready <= h {
            // Two copies in step agree, because the later one repeats the block it hears from the other, and that
            // harms nobody. Holding both back until their turn has come makes each speak before it can listen.
            std::thread::sleep(Duration::from_secs(3));
            let held = node.chain();
            p[3].signal("STOP");
            std::thread::sleep(Duration::from_millis(1500));
            p[3].signal("CONT");
            drop(held);
        }
        ready = h + 1;
        assert!(t.elapsed().as_secs() < 200, "never caught, height {h}, {} peers", node.status().peers);
    };
    assert_eq!(v.stake, 50_000);
    let h = p[0].height();
    p[0].wait_for(h + 3, 90);
    assert_agreement(&[&p[0], &p[1], &p[2]]);
}

/// Player 1 loots something and auctions it to player 2, who swaps it for gold with player 3. Each uses their own node.
fn trade_between(nodes: &[node::Node], until: &dyn Fn(&str, &dyn Fn() -> bool)) {
    let purse = |i: u8| nodes[0].chain().account(&wallet(i).addr).unwrap();
    let all = |ok: &dyn Fn(&Chain) -> bool| nodes.iter().all(|n| ok(&n.chain()));
    let act = |i: u8, a: Action| nodes[i as usize].act(&wallet(i), a).unwrap();
    skyechain::hunt::spawn(nodes[1].clone(), wallet(1));
    // One hunt a minute, and a bit over half of them find an item: three in a row can come up empty.
    let t = Instant::now();
    while purse(1).bag.is_empty() {
        assert!(t.elapsed().as_secs() < 900, "nothing found in {} kills", purse(1).kills);
        std::thread::sleep(Duration::from_millis(300));
    }
    println!("{:>3} s: player 1 finds something after {} kills", t.elapsed().as_secs(), purse(1).kills);
    let asset = purse(1).bag[0];
    let holds = |c: &Chain, i: u8| c.account(&wallet(i).addr).unwrap().bag.contains(&asset);
    until("everyone knows", &|| all(&|c| holds(c, 1)));

    act(1, Action::Auction { asset, min: 10, buyout: 50, secs: MIN_AUCTION });
    until("it is up for auction", &|| all(&|c| c.auctions().len() == 1 && !holds(c, 1)));
    let auction = nodes[2].chain().auctions()[0].id;
    let before = purse(2).gold;
    act(2, Action::Bid { auction, gold: 50 });
    until("player 2 buys it", &|| all(&|c| c.auctions().is_empty() && holds(c, 2)));
    // Making a block meanwhile earns them a little.
    assert!(purse(2).gold < before - 30, "it was free");

    let to = Some(wallet(3).addr);
    act(2, Action::Offer { to, give: vec![asset], give_gold: 0, want: vec![], want_gold: 80 });
    until("player 2 offers it to player 3", &|| all(&|c| c.offers().len() == 1 && !holds(c, 2)));
    let offer = nodes[3].chain().offers()[0].id;
    let before = purse(3).gold;
    act(3, Action::Accept(offer));
    until("player 3 accepts", &|| all(&|c| c.offers().is_empty() && holds(c, 3) && !holds(c, 1) && !holds(c, 2)));
    assert!(purse(3).gold < before - 60, "it was free");
}

/// The way a real realm grows: one founder, then invited players who take their seats together.
#[test]
#[ignore]
fn a_founder_votes_in_the_other_signers() {
    let root = tempfile::tempdir().unwrap();
    let founders = vec![Founder { addr: wallet(0).addr, name: "Founder".into(), gold: 9000, stake: 1000, keys: keys(0).public() }];
    let genesis = Genesis { name: "test".into(), time_ms: now_ms(), founders, open: false };
    let base = ports(27700);
    let port = |i: u8| base + i as u16 * 10;
    let rt = tokio::runtime::Runtime::new().unwrap();
    let nodes: Vec<node::Node> = (0..4)
        .map(|i| {
            let dir = root.path().join(i.to_string());
            let chain = Chain::create(&dir, &genesis, true).unwrap();
            let id = |j| Keypair::ed25519_from_bytes(keys(j).network).unwrap().public().to_peer_id();
            let peers = (0..4).filter(|j| *j != i).map(|j| format!("/ip4/127.0.0.1/tcp/{}/p2p/{}", port(j), id(j))).collect();
            rt.block_on(node::start(chain, keys(i), Options { dir, port: port(i), peers, local: true, archive: true })).unwrap()
        })
        .collect();
    let until = |what: &str, ok: &dyn Fn() -> bool| {
        let t = Instant::now();
        while !ok() {
            assert!(t.elapsed().as_secs() < 200, "waited too long for {what}");
            std::thread::sleep(Duration::from_millis(300));
        }
        println!("{:>3} s: {what}", t.elapsed().as_secs());
    };
    until("everyone follows the founder", &|| nodes.iter().all(|n| n.synced() && n.chain().meta.height >= 2));
    for (i, n) in nodes.iter().enumerate().skip(1) {
        skyechain::hunt::register(n, &wallet(i as u8), &format!("hero_{i}"), &Default::default()).unwrap();
    }
    until("three join", &|| nodes[0].chain().meta.players == 4);
    let early = nodes[0].chain().join_code();
    for i in 1..4 {
        let to = wallet(i).addr;
        nodes[0].act(&wallet(0), Action::Send { to, gold: 1500 }).unwrap();
        nodes[0].act(&wallet(0), Action::Vote { motion: Motion::Admit(to), yes: true }).unwrap();
    }
    until("three are invited", &|| nodes.iter().all(|n| n.chain().council().invited.len() == 4));
    for i in 1..4u8 {
        assert_eq!(nodes[0].chain().set.list.len(), 1);
        let bond = keys(i).bond(&genesis.id(), &wallet(i).addr, 1000);
        nodes[i as usize].act(&wallet(i), bond).unwrap();
    }
    until("four sign", &|| nodes.iter().all(|n| n.chain().set.list.len() == 4));
    let h = nodes[0].chain().meta.height;
    until("ten more blocks", &|| nodes.iter().all(|n| n.chain().meta.height >= h + 10));
    for i in 0..4 {
        let v = nodes[0].chain().validator(&wallet(i).addr).unwrap();
        assert!(v.skips.is_empty(), "signer {i} was here and still lost turns at {:?}, four sign since {h}", v.skips);
    }
    trade_between(&nodes, &until);
    // A fifth player joins with a code from when the founder was alone, and with today's.
    let opt = Options { dir: root.path().into(), port: port(0), peers: vec![], local: true, archive: true };
    skyechain::join::serve(nodes[0].clone(), wallet(0), &opt).unwrap();
    let late = nodes[0].chain().join_code();
    assert_ne!(early, late);
    for code in [early, late] {
        let dir = tempfile::tempdir().unwrap();
        let join = Some(format!("127.0.0.1:{}#{code}", port(0)));
        let launch = Launch {
            dir: dir.path().into(),
            port: 1,
            new: None,
            test: false,
            join,
            full: false,
            local: true,
            archive: false,
            friends: vec![],
        };
        let (c, ..) = launch.open(&wallet(9)).unwrap();
        println!("joined at height {} with code {code}", c.meta.height);
        c.audit().unwrap();
        let tx = Tx::sign(&genesis.id(), &wallet(9).key, 0, Action::Register { name: "fifth".into(), work: 0 });
        assert!(matches!(c.parcel(tx), Part::Guest(..)), "the founder did not vouch for them");
    }
    let c = nodes[0].chain();
    assert!(c.set.list.iter().all(|v| v.power == 1));
    let made = (0..4).filter(|i| c.validator(&wallet(*i).addr).unwrap().blocks > 0).count();
    println!("{made} of 4 have made blocks by height {}", c.meta.height);
    assert!(made >= 2, "the founder must not be the only one making blocks");
    c.audit().unwrap();
    let (h, root) = (c.meta.height, c.root());
    drop(c);
    for n in &nodes[1..] {
        let c = n.chain();
        assert!(c.meta.height != h || c.root() == root, "split at height {h}");
    }
}
