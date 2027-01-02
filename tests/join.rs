//! What a dishonest host can do to someone joining through it: nothing but refuse.
use std::io::{Read as _, Write as _};
use std::net::TcpListener;

use malachite::app::types::core::{Context, NilOrVal, Round};
use skyechain::chain::{join_code, now_ms, Chain, Tip};
use skyechain::exec::*;
use skyechain::join::Launch;
use skyechain::keys::{NodeKeys, Wallet};
use skyechain::state::{Kv, LtHash, Read};
use skyechain::{bft::*, types::*};

fn wallet(n: u8) -> Wallet {
    Wallet::from_seed([n; 32])
}
fn keys(n: u8) -> NodeKeys {
    NodeKeys::from_seed([n + 100; 32])
}

/// Player 1 signs alone and is rich; player 2 would like to be.
fn genesis(signer: u8) -> Genesis {
    let f = |n, name: &str, stake, k: &NodeKeys| Founder { addr: wallet(n).addr, name: name.into(), gold: 5000, stake, keys: k.public() };
    let founders = vec![f(1, "Boss", 1_000_000, &keys(signer)), f(2, "Thief", 0, &keys(2))];
    Genesis { name: "t".into(), time_ms: now_ms() - 60_000, founders, open: true }
}

fn grow(c: &mut Chain, k: &NodeKeys) {
    let (h, me) = (c.meta.height + 1, ConsAddr(k.address()));
    let sb = c.build(0, k).unwrap();
    c.check(&sb, true).unwrap();
    c.save_draft(&sb).unwrap();
    let id = sb.block.id();
    let ring = Keyring { chain: c.meta.chain, key: k.consensus.clone() };
    let v = ring.signed_vote(Ctx.new_precommit(Height(h), Round::new(0), NilOrVal::Val(id), me));
    c.commit(id, Commit { round: Round::new(0), sigs: vec![(me, v.signature)] }).unwrap();
}

/// Everything a host sends, so that a test can bend any part of it.
struct Offer {
    genesis: Genesis,
    known: Option<Vec<Active>>,
    state: Vec<Kv>,
    tip: Option<Tip>,
    next: Option<Tip>,
    pass: Option<Pass>,
}

impl Offer {
    /// What an honest host with `blocks + 1` blocks sends, and the join code of its realm.
    fn honest(signer: u8, blocks: usize) -> (Self, String) {
        let dir = tempfile::tempdir().unwrap();
        let genesis = genesis(signer);
        let mut c = Chain::create(dir.path(), &genesis, true).unwrap();
        (0..blocks).for_each(|_| grow(&mut c, &keys(signer)));
        let (state, tip, code) = (c.state.range(b"", b"\xff"), c.tip(blocks as u64), c.join_code());
        let known = c.signers_of(&code);
        grow(&mut c, &keys(signer));
        (Offer { genesis, known, state, tip, next: c.tip(blocks as u64 + 1), pass: None }, code)
    }
    fn set(&mut self, k: &[u8], v: Vec<u8>) {
        self.state.iter_mut().find(|e| e.0 == k).unwrap().1 = v;
    }
    fn get<T: borsh::BorshDeserialize>(&self, k: &[u8]) -> T {
        borsh::from_slice(&self.state.iter().find(|e| e.0 == k).unwrap().1).unwrap()
    }
    /// A next block for exactly this state, signed by these players.
    fn seal(&mut self, by: &[u8]) {
        let (meta, chain): (Meta, _) = (self.get(K_META), self.genesis.id());
        let block = Block {
            height: meta.height + 1,
            round: 0,
            time_ms: meta.time_ms + 1,
            prev: meta.last_block,
            root: LtHash::of(&self.state).root(),
            proposer: ConsAddr(keys(by[0]).address()),
            vrf_out: [0; 32],
            vrf_proof: [0; 64],
            commit: None,
            evidence: vec![],
            txs: vec![],
        };
        let (h, id) = (Height(block.height), block.id());
        let ring = |n: u8| Keyring { chain, key: keys(n).consensus.clone() };
        let vote = |n: u8| {
            let me = ConsAddr(keys(n).address());
            (me, ring(n).signed_vote(Ctx.new_precommit(h, Round::new(0), NilOrVal::Val(id), me)).signature)
        };
        let commit = Commit { round: Round::new(0), sigs: by.iter().map(|n| vote(*n)).collect() };
        self.next = Some(Tip { block: ring(by[0]).sign_block(block), commit });
    }
    /// Player 2 gets all of player 1's gold. The books still balance.
    fn rob(&mut self) {
        let (from, to) = (k_acc(&wallet(1).addr), k_acc(&wallet(2).addr));
        let (mut a, mut b): (Account, Account) = (self.get(&from), self.get(&to));
        (b.gold, a.gold) = (b.gold + a.gold, 0);
        self.set(&from, borsh::to_vec(&a).unwrap());
        self.set(&to, borsh::to_vec(&b).unwrap());
    }
    /// Someone joins through this host. Returns the height they start from.
    fn join(self, code: &str, full: bool) -> Result<u64, String> {
        self.enter(code, full).map(|(height, _)| height)
    }
    /// The same, and whether they came away with the host's word.
    fn enter(self, code: &str, full: bool) -> Result<(u64, bool), String> {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port() - 1;
        std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let peer = malachite::app::types::Keypair::ed25519_from_bytes([3; 32]).unwrap().public().to_peer_id().to_string();
            let mut send = |b: Vec<u8>| {
                let _ = s.write_all(&(b.len() as u32).to_be_bytes()).and_then(|_| s.write_all(&b));
            };
            send(borsh::to_vec(&(self.genesis, peer, port)).unwrap());
            send(borsh::to_vec(&(self.known, self.pass)).unwrap());
            send(borsh::to_vec(&self.state).unwrap());
            send(borsh::to_vec(&Vec::<Kv>::new()).unwrap());
            send(borsh::to_vec(&self.tip).unwrap());
            send(borsh::to_vec(&self.next).unwrap());
            // Hold the line until the newcomer has read everything.
            let _ = s.set_read_timeout(Some(std::time::Duration::from_secs(5)));
            while s.read(&mut [0; 64]).is_ok_and(|n| n > 0) {}
        });
        let dir = tempfile::tempdir().unwrap();
        let join = Some(format!("127.0.0.1:{port}{code}"));
        let launch =
            Launch { dir: dir.path().into(), port: 1, new: None, test: false, join, full, local: true, archive: false, friends: vec![] };
        let r = launch.open(&wallet(9)).map_err(|e| format!("{e:#}")).map(|(c, ..)| {
            c.audit().unwrap();
            drop(c);
            // The host has served its one guest and is gone. The same command still starts the node.
            let (c, ..) = launch.open(&wallet(9)).unwrap();
            let mine = Tx::sign(&c.meta.chain, &wallet(9).key, 0, Action::Register { name: "Nine".into(), work: 0 });
            // A restart must not lose it.
            drop(c);
            let c = Chain::open(dir.path(), false).unwrap();
            (c.meta.height, matches!(c.parcel(mine), Part::Guest(..)))
        });
        assert_eq!(Chain::exists(dir.path()), r.is_ok(), "a refused realm left a ledger behind");
        r
    }
}

#[test]
fn an_honest_host_is_believed() {
    for blocks in [0, 1, 3] {
        let (o, code) = Offer::honest(1, blocks);
        assert_eq!(o.join(&format!("#{code}"), false), Ok(blocks as u64));
    }
    // Read out loud and typed by hand.
    let (o, code) = Offer::honest(1, 1);
    let typed = code.replace('0', "O").replace('1', "l").to_uppercase();
    o.join(&format!(" # {}-{}", &typed[..10], &typed[10..]), false).unwrap();
}

/// The newest block signs the state before it, not after. Shown alone, it once let altered gold through.
#[test]
fn altered_gold_is_refused() {
    for blocks in [0, 2] {
        let (mut o, code) = Offer::honest(1, blocks);
        o.rob();
        assert!(o.join(&format!("#{code}"), false).unwrap_err().contains("signatures"));
    }
    // Nor may the host leave the proof out, or send a block that proves something else.
    let (mut o, code) = Offer::honest(1, 2);
    o.next = None;
    assert!(o.join(&format!("#{code}"), false).unwrap_err().contains("paused"));
    let (mut o, code) = Offer::honest(1, 2);
    o.rob();
    o.next = Offer::honest(1, 2).0.tip;
    assert!(o.join(&format!("#{code}"), false).is_err());
}

/// The host runs a whole realm of its own, correct in every signature, with itself in charge.
#[test]
fn a_realm_of_the_hosts_own_is_refused() {
    let (real, code) = Offer::honest(1, 2);
    let code = format!("#{code}");
    for full in [false, true] {
        // It cannot name signers that fit the code, so it either lies about them or names the real ones.
        let (fake, _) = Offer::honest(7, 2);
        assert!(fake.join(&code, full).unwrap_err().contains("not part of the realm"));
        let (mut fake, _) = Offer::honest(7, 2);
        fake.known = real.known.clone();
        assert!(fake.join(&code, full).is_err());
        let (mut fake, _) = Offer::honest(7, 2);
        fake.known = None;
        assert!(fake.join(&code, full).unwrap_err().contains("Ask for a new one"));
    }
    // The right realm and signers up front, then a state in which the host is the only signer.
    let (mut fake, code) = Offer::honest(1, 0);
    let mut set: Vec<Active> = fake.get(K_SET);
    set[0].keys = keys(7).public();
    fake.set(K_SET, borsh::to_vec(&set).unwrap());
    fake.seal(&[7]);
    assert!(fake.join(&format!("#{code}"), false).unwrap_err().contains("signatures"));
}

/// One of two signers alone cannot make a block final, however well known they are.
#[test]
fn a_block_that_is_not_final_proves_nothing() {
    for (by, ok) in [(&[1][..], false), (&[1, 2][..], true)] {
        let dir = tempfile::tempdir().unwrap();
        let mut genesis = genesis(1);
        genesis.founders[1].stake = 1_000_000;
        let c = Chain::create(dir.path(), &genesis, true).unwrap();
        let code = c.join_code();
        let mut o = Offer { genesis, known: c.signers_of(&code), state: c.state.range(b"", b"\xff"), tip: None, next: None, pass: None };
        o.seal(by);
        assert_eq!(o.join(&format!("#{code}"), false).is_ok(), ok, "signed by {by:?}");
    }
}

#[test]
fn joining_takes_a_code() {
    for bad in ["", "#", "#abc"] {
        assert!(Offer::honest(1, 1).0.join(bad, false).unwrap_err().contains("add the join code"));
    }
    // One wrong character is another realm.
    let (o, code) = Offer::honest(1, 1);
    let other = if code.starts_with('a') { "b" } else { "a" };
    assert!(o.join(&format!("#{other}{}", &code[1..]), false).is_err());
}

/// Signatures of strangers, repeats and copies must not add up to a third of the signers we know.
#[test]
fn a_third_of_the_known_signers_must_vouch() {
    let (o, _) = Offer::honest(1, 1);
    let chain = o.genesis.id();
    let known = |n: u8| Active { owner: wallet(n).addr, keys: keys(n).public(), power: 1 };
    let set = ValidatorSet::new(&(1..=6).map(known).collect::<Vec<_>>(), [0; 32]);
    let id = o.next.unwrap().block.block.id();
    let sign = |n: u8, claim: u8| {
        let who = ConsAddr(keys(claim).address());
        let ring = Keyring { chain, key: keys(n).consensus.clone() };
        (who, ring.signed_vote(Ctx.new_precommit(Height(2), Round::new(0), NilOrVal::Val(id), who)).signature)
    };
    let vouched = |sigs: Vec<_>| Commit { round: Round::new(0), sigs }.vouched_by(&chain, &set, 2, id);
    assert!(vouched(vec![sign(1, 1), sign(2, 2), sign(3, 3)]));
    assert!(vouched(vec![sign(8, 8), sign(1, 1), sign(2, 2), sign(3, 3)]), "newer signers do not hurt");
    assert!(!vouched(vec![sign(1, 1), sign(2, 2)]), "exactly a third could all be dishonest");
    assert!(!vouched(vec![sign(1, 1), sign(1, 1), sign(1, 1)]));
    assert!(!vouched(vec![sign(1, 1), sign(8, 2), sign(8, 3), sign(8, 4)]));
    assert_ne!(join_code(&chain, &[known(1)]), join_code(&chain, &[known(1), known(2)]));
}

/// A second copy of an entry, a roll that is garbage, or a founder whose key is no key. The newcomer must
/// refuse it and still be able to join someone honest.
#[test]
fn a_bad_host_cannot_break_an_installation() {
    type Bend = fn(&mut Offer);
    let bend: [(&str, bool, Bend); 4] = [
        ("repeated entry", false, |o| o.state.push((K_SET.to_vec(), vec![1]))),
        ("broken roll", false, |o| {
            o.state.push((b"p/x".to_vec(), vec![1]));
            o.state.sort();
        }),
        ("broken signers", false, |o| o.set(K_SET, vec![1])),
        ("broken founder", true, |o| o.genesis.founders[0].keys.consensus = [2; 32]),
    ];
    for (what, full, f) in bend {
        let (mut o, mut code) = Offer::honest(1, 1);
        f(&mut o);
        if full {
            // The code itself comes from the bad host.
            code = join_code(&o.genesis.id(), o.known.as_ref().unwrap());
        }
        assert!(o.join(&format!("#{code}"), full).is_err(), "{what}");
    }
}

/// Everyone turns away a registration with a broken pass, so a bad one must not be kept.
#[test]
fn only_a_real_pass_is_kept() {
    for (guest, keep) in [(9, true), (8, false)] {
        let (mut o, code) = Offer::honest(1, 1);
        o.pass = Some(Pass::sign(&o.genesis.id(), &wallet(1).key, &wallet(guest).addr));
        assert_eq!(o.enter(&format!("#{code}"), false).unwrap().1, keep, "pass for {guest}");
    }
}
