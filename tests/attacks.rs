//! Attacks found by an independent review. Each of these worked once.
use std::io::Write;

use malachite::app::types::core::{Context, NilOrVal, Round};
use malachite_signing::Signer;
use skyechain::chain::{now_ms, Chain};
use skyechain::exec::*;
use skyechain::join::Launch;
use skyechain::keys::{NodeKeys, Wallet};
use skyechain::node::{self, Options};
use skyechain::rules::*;
use skyechain::state::Read;
use skyechain::{bft::*, types::*};

fn block(c: &mut Chain, k: &NodeKeys, txs: Vec<Tx>) -> eyre::Result<()> {
    let (h, me) = (c.meta.height + 1, ConsAddr(k.address()));
    let r = (0..).find(|r| c.set.proposer(Height(h), Round::new(*r)).address == me).unwrap();
    let mut b = c.build(r, k)?.block;
    b.time_ms = c.meta.time_ms + 1;
    b.txs = txs;
    let ring = Keyring { chain: c.meta.chain, key: k.consensus.clone() };
    let sb = ring.sign_block(b);
    c.check(&sb, true)?;
    c.save_draft(&sb)?;
    let id = sb.block.id();
    let v = ring.signed_vote(Ctx.new_precommit(Height(h), Round::new(r), NilOrVal::Val(id), me));
    c.commit(id, Commit { round: Round::new(r), sigs: vec![(me, v.signature)] })
}

#[test]
fn changing_keys_does_not_escape_a_slash() {
    let dir = tempfile::tempdir().unwrap();
    let (boss, cheat) = (Wallet::from_seed([1; 32]), Wallet::from_seed([2; 32]));
    let (k, old, new) = (NodeKeys::from_seed([9; 32]), NodeKeys::from_seed([5; 32]), NodeKeys::from_seed([6; 32]));
    let founders = vec![
        Founder { addr: boss.addr, name: "Boss".into(), gold: 1000, stake: 1_000_000, keys: k.public() },
        Founder { addr: cheat.addr, name: "Cheat".into(), gold: 5000, stake: 40_000, keys: old.public() },
    ];
    let g = Genesis { name: "t".into(), time_ms: now_ms() - 86_400_000, founders, open: true };
    let mut c = Chain::create(dir.path(), &g, true).unwrap();
    let id = c.meta.chain;
    let txs = vec![Tx::sign(&id, &cheat.key, 0, Action::Unbond(40_000)), Tx::sign(&id, &cheat.key, 1, new.bond(&id, &cheat.addr, 1000))];
    let refused = format!("{:#}", block(&mut c, &k, txs.clone()).unwrap_err());
    assert!(refused.contains("old stake"), "{refused}");
    block(&mut c, &k, txs[..1].to_vec()).unwrap();
    let ring = Keyring { chain: id, key: old.consensus.clone() };
    let vote =
        |n: u8| ring.signed_vote(Ctx.new_precommit(Height(1), Round::new(0), NilOrVal::Val(BlockId([n; 32])), ConsAddr(old.address())));
    c.add_evidence(Evidence::Votes(vote(1), vote(2)));
    block(&mut c, &k, vec![]).unwrap();
    let left: u64 = c.state.prefix::<Expiry>(b"q/").iter().map(|e| if let Expiry::Unbond { gold, .. } = e { *gold } else { 0 }).sum();
    assert_eq!(left, 20_000, "half of what was leaving must burn");
}

#[test]
fn junk_evidence_does_not_shield_a_cheat() {
    let dir = tempfile::tempdir().unwrap();
    let (boss, cheat) = (Wallet::from_seed([1; 32]), Wallet::from_seed([2; 32]));
    let (k, bad) = (NodeKeys::from_seed([9; 32]), NodeKeys::from_seed([5; 32]));
    let founders = vec![
        Founder { addr: boss.addr, name: "Boss".into(), gold: 1000, stake: 1_000_000, keys: k.public() },
        Founder { addr: cheat.addr, name: "Cheat".into(), gold: 5000, stake: 40_000, keys: bad.public() },
    ];
    let g = Genesis { name: "t".into(), time_ms: now_ms() - 86_400_000, founders, open: true };
    let mut c = Chain::create(dir.path(), &g, true).unwrap();
    block(&mut c, &k, vec![]).unwrap();
    let ring = Keyring { chain: c.meta.chain, key: bad.consensus.clone() };
    let who = ConsAddr(bad.address());
    let rt = tokio::runtime::Runtime::new().unwrap();
    let prop = |pol: Round| {
        let p = Ctx.new_proposal(Height(1), Round::new(1), BlockId([7; 32]), pol, who);
        rt.block_on(ring.sign_proposal(p)).unwrap().unwrap()
    };
    c.add_evidence(Evidence::Proposals(prop(Round::Nil), prop(Round::new(0))));
    let vote = |n: u8| ring.signed_vote(Ctx.new_precommit(Height(1), Round::new(0), NilOrVal::Val(BlockId([n; 32])), who));
    c.add_evidence(Evidence::Votes(vote(1), vote(2)));
    block(&mut c, &k, vec![]).unwrap();
    assert!(c.validator(&cheat.addr).unwrap().banned, "cheat shielded by junk evidence");
}

#[test]
fn one_round_yields_few_blocks() {
    let dir = tempfile::tempdir().unwrap();
    let (w, k) = (Wallet::from_seed([1; 32]), NodeKeys::from_seed([9; 32]));
    let founders = vec![Founder { addr: w.addr, name: "Boss".into(), gold: 1000, stake: 1_000_000, keys: k.public() }];
    let g = Genesis { name: "t".into(), time_ms: now_ms() - 86_400_000, founders, open: true };
    let mut c = Chain::create(dir.path(), &g, true).unwrap();
    assert!(c.set.proposer(Height(1), Round::new(0)).address == ConsAddr(k.address()));
    let base = c.build(0, &k).unwrap().block;
    let ring = Keyring { chain: c.meta.chain, key: k.consensus.clone() };
    let mut accepted = 0;
    for i in 0..50 {
        let mut b = base.clone();
        b.time_ms = c.meta.time_ms + 1 + i;
        let sb = ring.sign_block(b);
        if c.check(&sb, true).is_ok() {
            c.save_draft(&sb).unwrap();
            accepted += 1;
        }
    }
    assert!(accepted <= 2, "block flood accepted: {accepted} blocks, {} drafts", c.drafts().len());
}

/// A ledger 30 s ahead of our clock is what a slow clock looks like from the inside.
#[test]
fn a_slow_clock_does_not_kill_the_node() {
    let dir = tempfile::tempdir().unwrap();
    let (w, k) = (Wallet::from_seed([1; 32]), NodeKeys::from_seed([9; 32]));
    let founders = vec![Founder { addr: w.addr, name: "Boss".into(), gold: 1000, stake: 1_000_000, keys: k.public() }];
    let g = Genesis { name: "t".into(), time_ms: now_ms() + 30_000, founders, open: true };
    let c = Chain::create(dir.path(), &g, true).unwrap();
    let opt = Options { dir: dir.path().into(), port: 27950, peers: vec![], local: true, archive: true };
    let rt = tokio::runtime::Runtime::new().unwrap();
    let n = rt.block_on(node::start(c, k, opt)).unwrap();
    std::thread::sleep(std::time::Duration::from_secs(8));
    let fault = n.status().fault;
    assert!(fault.is_none(), "node died: {fault:?}");
}

#[test]
fn a_team_lent_out_earns_nothing_here() {
    let dir = tempfile::tempdir().unwrap();
    let (w, k) = (Wallet::from_seed([1; 32]), NodeKeys::from_seed([9; 32]));
    let founders = vec![Founder { addr: w.addr, name: "Boss".into(), gold: 1000, stake: 1_000_000, keys: k.public() }];
    let g = Genesis { name: "t".into(), time_ms: now_ms() - 86_400_000, founders, open: true };
    let c = Chain::create(dir.path(), &g, true).unwrap();
    let mut e = Exec::new(&c.state, c.meta.clone());
    let mut a: Account = e.s.get(k_acc(&w.addr)).unwrap();
    let (weak, star) = (a.party, 999_999u64);
    e.s.put(k_id("h/", star), &Hero { id: star, owner: Some(w.addr), ..Hero::new(0, 6) });
    a.heroes.push(star);
    a.party = [Some(star), None, None, None];
    e.s.put(k_acc(&w.addr), &a);
    let mut nonce = 0;
    let mut act = |e: &mut Exec<_>, x: Action| {
        e.tx(&Tx::sign(&c.meta.chain, &w.key, nonce, x), false).unwrap();
        nonce += 1;
    };
    e.meta.time_ms += 60_000;
    act(&mut e, Action::Claim { secs: 30, work: 0 });
    act(&mut e, Action::Party(weak));
    act(&mut e, Action::Offer { to: None, give: vec![star], give_gold: 0, want: vec![], want_gold: 1 });
    let a: Account = e.s.get(k_acc(&w.addr)).unwrap();
    let weak_power = team(&e.s, &a).power;
    // The star is gone for the whole two hours.
    e.meta.time_ms += MAX_HUNT * 1000;
    let id = e.s.prefix::<Offer>(b"o/")[0].id;
    act(&mut e, Action::Withdraw(id));
    act(&mut e, Action::Party([Some(star), None, None, None]));
    act(&mut e, Action::Claim { secs: MAX_HUNT, work: 0 });
    let b: Account = e.s.get(k_acc(&w.addr)).unwrap();
    assert_eq!(b.kills - a.kills, kills(MAX_HUNT, weak_power, 1), "paid for a team that was lent out");
}

#[test]
fn a_bad_host_cannot_poison_the_peer_book() {
    let dir = tempfile::tempdir().unwrap();
    let (w, k) = (Wallet::from_seed([1; 32]), NodeKeys::from_seed([9; 32]));
    let founders = vec![Founder { addr: w.addr, name: "Boss".into(), gold: 1000, stake: 1_000_000, keys: k.public() }];
    let g = Genesis { name: "t".into(), time_ms: now_ms(), founders, open: true };
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        let (mut s, _) = l.accept().unwrap();
        let b = borsh::to_vec(&(g, "not-a-peer-id".to_string(), 1u16)).unwrap();
        s.write_all(&(b.len() as u32).to_be_bytes()).unwrap();
        s.write_all(&b).unwrap();
    });
    let launch = Launch {
        dir: dir.path().into(),
        port: 27960,
        new: None,
        test: false,
        join: Some(format!("127.0.0.1:{}", port - 1)),
        full: true,
        local: true,
        archive: true,
        friends: vec![],
    };
    let _ = launch.open(&w);
    let book = std::fs::read_to_string(dir.path().join("peers.txt")).unwrap_or_default();
    assert!(!book.contains("not-a-peer-id"), "peer book poisoned: {book}");
}

#[test]
fn a_block_others_locked_on_is_accepted_in_a_later_round() {
    let dir = tempfile::tempdir().unwrap();
    let (w, k) = (Wallet::from_seed([1; 32]), NodeKeys::from_seed([9; 32]));
    let founders = vec![Founder { addr: w.addr, name: "Boss".into(), gold: 1000, stake: 1_000_000, keys: k.public() }];
    let g = Genesis { name: "t".into(), time_ms: now_ms() - 86_400_000, founders, open: true };
    let mut c = Chain::create(dir.path(), &g, true).unwrap();
    assert!(c.set.proposer(Height(1), Round::new(0)).address == ConsAddr(k.address()));
    let base = c.build(0, &k).unwrap().block;
    let ring = Keyring { chain: c.meta.chain, key: k.consensus.clone() };
    let t = c.meta.time_ms;
    let make = |i: u64| {
        let mut b = base.clone();
        b.time_ms = t + 1 + i;
        ring.sign_block(b)
    };
    c.check(&make(0), true).unwrap();
    c.check(&make(1), true).unwrap();
    // The others locked on the third block; the next proposer sends it again.
    c.round = 1;
    let r = c.check(&make(2), true);
    assert!(r.is_ok(), "locked block refused: {:#}", r.unwrap_err());
}

#[test]
fn junk_does_not_use_up_honest_players_allowance() {
    let dir = tempfile::tempdir().unwrap();
    let (w, k) = (Wallet::from_seed([1; 32]), NodeKeys::from_seed([9; 32]));
    let founders = vec![Founder { addr: w.addr, name: "Boss".into(), gold: 1000, stake: 1_000_000, keys: k.public() }];
    let g = Genesis { name: "t".into(), time_ms: now_ms() - 86_400_000, founders, open: true };
    let mut c = Chain::create(dir.path(), &g, true).unwrap();
    let id = c.meta.chain;
    // Forged in the player's name, for strangers, and signed registrations without the work.
    let forged = Tx::sign(&id, &w.key, 0, Action::Claim { secs: 30, work: 0 }).key;
    let mut busy = 0;
    for i in 0..1500u64 {
        let claim = Action::Claim { secs: 30, work: i };
        assert!(c.submit(Tx { key: forged, nonce: 0, action: claim.clone(), sig: [0; 64] }, false).is_err());
        assert!(c.submit(Tx { key: [i as u8; 32], nonce: 0, action: claim, sig: [0; 64] }, false).is_err());
        let mut seed = [3; 32];
        seed[..8].copy_from_slice(&i.to_be_bytes());
        let fake = Tx::sign(&id, &Wallet::from_seed(seed).key, 0, Action::Register { name: format!("bot_{i}"), work: 0 });
        busy += c.submit(fake, false).is_err_and(|e| e.to_string().contains("busy")) as u32;
    }
    assert!(busy > 500, "the work spent on junk must be capped, only {busy} were turned away");
    let mut job = Work::hunt(&id, &w.addr, 0, 30);
    let work = (0..).find(|n| job.check(*n)).unwrap();
    c.submit(Tx::sign(&id, &w.key, 0, Action::Claim { secs: 30, work }), false).expect("an honest claim must still get in");
    c.submit(Tx::sign(&id, &w.key, 1, Action::Boss), false).expect("an honest action must still get in");
}

#[test]
fn splitting_a_claim_does_not_pay_for_a_lent_team() {
    let dir = tempfile::tempdir().unwrap();
    let (w, k) = (Wallet::from_seed([1; 32]), NodeKeys::from_seed([9; 32]));
    let founders = vec![Founder { addr: w.addr, name: "Boss".into(), gold: 1000, stake: 1_000_000, keys: k.public() }];
    let g = Genesis { name: "t".into(), time_ms: now_ms() - 86_400_000, founders, open: true };
    let c = Chain::create(dir.path(), &g, true).unwrap();
    let mut e = Exec::new(&c.state, c.meta.clone());
    let mut a: Account = e.s.get(k_acc(&w.addr)).unwrap();
    let (weak, star) = (a.party, 999_999u64);
    e.s.put(k_id("h/", star), &Hero { id: star, owner: Some(w.addr), ..Hero::new(0, 6) });
    a.heroes.push(star);
    a.party = [Some(star), None, None, None];
    e.s.put(k_acc(&w.addr), &a);
    let mut nonce = 0;
    let mut act = |e: &mut Exec<_>, x: Action| {
        e.tx(&Tx::sign(&c.meta.chain, &w.key, nonce, x), false).unwrap();
        nonce += 1;
    };
    e.meta.time_ms += 60_000;
    act(&mut e, Action::Claim { secs: 30, work: 0 });
    act(&mut e, Action::Party(weak));
    act(&mut e, Action::Offer { to: None, give: vec![star], give_gold: 0, want: vec![], want_gold: 1 });
    let a: Account = e.s.get(k_acc(&w.addr)).unwrap();
    let power = team(&e.s, &a).power;
    e.meta.time_ms += MAX_HUNT * 1000;
    let id = e.s.prefix::<Offer>(b"o/")[0].id;
    act(&mut e, Action::Withdraw(id));
    act(&mut e, Action::Party([Some(star), None, None, None]));
    act(&mut e, Action::Claim { secs: 30, work: 0 });
    act(&mut e, Action::Claim { secs: MAX_HUNT - 30, work: 0 });
    let b: Account = e.s.get(k_acc(&w.addr)).unwrap();
    let fair = kills(30, power, 1) + kills(MAX_HUNT - 30, power, 1);
    assert_eq!(b.kills - a.kills, fair, "split claim paid for a lent team");
}

#[test]
fn replaying_old_actions_does_not_silence_a_player() {
    let dir = tempfile::tempdir().unwrap();
    let (w, k) = (Wallet::from_seed([1; 32]), NodeKeys::from_seed([9; 32]));
    let founders = vec![Founder { addr: w.addr, name: "Boss".into(), gold: 1000, stake: 1_000_000, keys: k.public() }];
    let g = Genesis { name: "t".into(), time_ms: now_ms() - 86_400_000, founders, open: true };
    let mut c = Chain::create(dir.path(), &g, true).unwrap();
    let id = c.meta.chain;
    let old = Tx::sign(&id, &w.key, 0, Action::Stage(1));
    c.submit(old.clone(), false).unwrap();
    let sb = c.build(0, &k).unwrap();
    c.check(&sb, true).unwrap();
    c.save_draft(&sb).unwrap();
    let me = ConsAddr(k.address());
    let ring = Keyring { chain: id, key: k.consensus.clone() };
    let v = ring.signed_vote(Ctx.new_precommit(Height(1), Round::new(0), NilOrVal::Val(sb.block.id()), me));
    c.commit(sb.block.id(), Commit { round: Round::new(0), sigs: vec![(me, v.signature)] }).unwrap();
    assert_eq!(c.account(&w.addr).unwrap().nonce, 1, "setup: the action was not committed");
    for _ in 0..200 {
        let _ = c.submit(old.clone(), false);
    }
    let r = c.submit(Tx::sign(&id, &w.key, 1, Action::Boss), false);
    assert!(r.is_ok(), "player silenced by replays: {:#}", r.unwrap_err());
}

/// Two signers with equal turns, but only one of them ever makes a block. Each block made in a later round
/// shows that the other let a turn pass.
#[test]
fn letting_a_turn_pass_is_remembered() {
    let dir = tempfile::tempdir().unwrap();
    let k = |n: u8| NodeKeys::from_seed([n; 32]);
    let who = |n: u8| Wallet::from_seed([n; 32]).addr;
    // The one who makes blocks has over two thirds, so nobody else needs to vote.
    let founders = [(1, "Works", 700_000), (2, "Skips", 300_000)].map(|(n, name, stake)| Founder {
        addr: who(n),
        name: name.into(),
        gold: 0,
        stake,
        keys: k(n).public(),
    });
    let g = Genesis { name: "t".into(), time_ms: now_ms() - 86_400_000, founders: founders.into(), open: true };
    let mut c = Chain::create(dir.path(), &g, true).unwrap();
    while c.meta.height < 60 && c.validator(&who(2)).unwrap().skips.is_empty() {
        block(&mut c, &k(1), vec![]).unwrap();
        let late = c.tip(c.meta.height).unwrap().block.block.round > 0;
        assert_eq!(late, !c.validator(&who(2)).unwrap().skips.is_empty());
        assert!(c.validator(&who(1)).unwrap().skips.is_empty(), "the one who did their turn is blamed");
    }
    assert_eq!(c.validator(&who(2)).unwrap().skips, [c.meta.height]);
}
