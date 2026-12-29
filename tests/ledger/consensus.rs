//! Forged transactions, dishonest blocks and punished signers.
use super::*;

#[test]
fn transactions_cannot_be_forged_replayed_or_altered() {
    let mut w = World::new();
    let founder = wallet(1);
    let thief = w.register(2);

    // Spending someone else's gold with your own signature.
    let mut t = w.tx(&thief, Action::Send { to: thief.addr, gold: 500 });
    t.key = *founder.key.public_key().as_bytes();
    assert!(err(w.block(vec![t])).contains("not signed"));

    // Changing the amount after signing.
    let good = w.tx(&founder, Action::Send { to: thief.addr, gold: 5 });
    let mut t = good.clone();
    t.action = Action::Send { to: thief.addr, gold: 500_000 };
    assert!(err(w.block(vec![t])).contains("not signed"));

    // Replaying a real payment.
    w.block(vec![good.clone()]).unwrap();
    assert!(err(w.block(vec![good.clone()])).contains("nonce"));
    assert!(err(w.block(vec![w.tx(&founder, Action::Unequip { hero: w.acc(&founder).unwrap().heroes[0], slot: 200 })]))
        .contains("nothing equipped"));

    // Replaying a payment signed for another network.
    let t = Tx::sign(&[7; 32], &founder.key, w.acc(&founder).unwrap().nonce, Action::Send { to: thief.addr, gold: 5 });
    assert!(err(w.block(vec![t])).contains("not signed"));

    // Spending the same gold twice in one block.
    let all = w.gold(&founder) - TX_FEE;
    let n = w.acc(&founder).unwrap().nonce;
    let pay = |n| Tx::sign(&w.c.meta.chain, &founder.key, n, Action::Send { to: thief.addr, gold: all });
    let (a, b) = (pay(n), pay(n + 1));
    assert!(err(w.block(vec![a, b])).contains("not enough gold"));

    // Amounts that would overflow.
    assert!(err(w.act(&thief, Action::Send { to: founder.addr, gold: u64::MAX })).contains("not enough gold"));
    w.c.audit().unwrap();
}

#[test]
fn a_dishonest_proposer_cannot_get_a_block_accepted() {
    let mut w = World::new();
    w.wait(10);
    let honest = w.draft(vec![]);

    let refuse = |w: &mut World, change: &dyn Fn(&mut Block), why: &str| {
        let mut b = honest.clone();
        change(&mut b);
        let sb = w.sign(b);
        let e = err(w.c.check(&sb, why == "time"));
        assert!(e.contains(why), "{e} should mention {why}");
    };
    refuse(&mut w, &|b| b.root[0] ^= 1, "game state");
    refuse(&mut w, &|b| b.prev[0] ^= 1, "extend");
    refuse(&mut w, &|b| b.height += 1, "extend");
    refuse(&mut w, &|b| b.vrf_out[3] ^= 1, "beacon");
    refuse(&mut w, &|b| b.vrf_proof[3] ^= 1, "beacon");
    refuse(&mut w, &|b| b.time_ms = 1, "time");
    refuse(&mut w, &|b| b.time_ms = now_ms() + 60_000, "time");
    refuse(&mut w, &|b| b.commit = None, "commit");
    refuse(&mut w, &|b| b.commit.as_mut().unwrap().sigs.clear(), "final");
    refuse(&mut w, &|b| b.commit.as_mut().unwrap().sigs[0].1 .0[0] ^= 1, "final");
    refuse(&mut w, &|b| b.proposer.0[0] ^= 1, "validator");

    // A stranger's signature, and a block altered after signing.
    let stranger = NodeKeys::random();
    let sb = Keyring { chain: w.c.meta.chain, key: stranger.consensus.clone() }.sign_block(honest.clone());
    assert!(err(w.c.check(&sb, true)).contains("signature"));
    let mut sb = w.sign(honest.clone());
    sb.block.txs.push(w.tx(&wallet(1), Action::Boss));
    assert!(err(w.c.check(&sb, true)).contains("signature"));

    // Signatures counted twice, or by outsiders, do not add up to two thirds.
    let id = honest.id();
    let v = precommit(&w.keys, &w.c.meta.chain, honest.height, 0, id);
    let one = (v.message.address, v.signature);
    assert!(Commit { round: Round::new(0), sigs: vec![one] }.proves(&w.c.meta.chain, &w.c.set, honest.height, id));
    assert!(!Commit { round: Round::new(0), sigs: vec![one, one] }.proves(&w.c.meta.chain, &w.c.set, honest.height, id));
    let v = precommit(&stranger, &w.c.meta.chain, honest.height, 0, id);
    assert!(!Commit { round: Round::new(0), sigs: vec![(v.message.address, v.signature)] }.proves(
        &w.c.meta.chain,
        &w.c.set,
        honest.height,
        id
    ));

    let sb = w.sign(honest.clone());
    w.finish(sb).unwrap();
}

#[test]
fn double_signing_burns_half_the_stake_and_bans_the_key() {
    let mut w = World::new();
    let founder = wallet(1);
    let cheat = w.register(2);
    let cheat_keys = NodeKeys::from_seed([5; 32]);
    w.act(&founder, Action::Send { to: cheat.addr, gold: 60_000 }).unwrap();
    let chain = w.c.meta.chain;

    // Bonding a key you do not hold fails.
    let Action::Bond { gold, keys, .. } = cheat_keys.bond(&chain, &cheat.addr, 40_000) else { unreachable!() };
    let Action::Bond { proof, .. } = NodeKeys::random().bond(&chain, &cheat.addr, 40_000) else { unreachable!() };
    assert!(err(w.act(&cheat, Action::Bond { gold, keys, proof })).contains("bad validator keys"));

    w.act(&cheat, cheat_keys.bond(&chain, &cheat.addr, 40_000)).unwrap();
    assert_eq!(w.c.set.list.len(), 2);
    assert!(err(w.act(&founder, cheat_keys.bond(&chain, &founder.addr, 5000))).contains("unstake"));
    // Trying to run with the money does not help.
    w.act(&cheat, Action::Unbond(20_000)).unwrap();

    let h = w.c.meta.height;
    let a = precommit(&cheat_keys, &chain, h, 0, BlockId([1; 32]));
    let b = precommit(&cheat_keys, &chain, h, 0, BlockId([2; 32]));
    // Framing someone with one real vote, or with votes from different rounds, does not work.
    let other = precommit(&cheat_keys, &chain, h, 1, BlockId([2; 32]));
    for fake in [Evidence::Votes(a.clone(), a.clone()), Evidence::Votes(a.clone(), other)] {
        let mut blk = w.draft(vec![]);
        blk.evidence = vec![fake];
        let sb = w.sign(blk);
        assert!(err(w.c.check(&sb, true)).contains("evidence"));
    }

    w.c.add_evidence(Evidence::Votes(a, b));
    // Only 20k of a million is staked by the cheat, so the founder proposes nearly every round.
    let supply = w.c.meta.supply;
    w.block(vec![]).unwrap();
    let v = w.c.validator(&cheat.addr).unwrap();
    assert!(v.banned);
    assert_eq!(v.stake, 10_000);
    assert_eq!(w.c.meta.supply, supply - 20_000 + PROPOSER_REWARD);
    assert_eq!(w.c.set.list.len(), 1);
    let before = w.gold(&cheat);
    w.wait(UNBOND_SECONDS);
    assert_eq!(w.gold(&cheat), before + 10_000);
    w.c.audit().unwrap();
}

#[test]
fn absent_validators_are_jailed_so_the_rest_can_continue() {
    let mut w = World::new();
    let p = w.register(2);
    w.act(&wallet(1), Action::Send { to: p.addr, gold: 6000 }).unwrap();
    let k = NodeKeys::from_seed([5; 32]);
    let bond = k.bond(&w.c.meta.chain, &p.addr, 5000);
    w.act(&p, bond).unwrap();
    for _ in 0..JAIL_AFTER + 1 {
        assert_eq!(w.c.set.list.len(), 2);
        w.wait(4);
    }
    assert_eq!(w.c.set.list.len(), 1);
    assert_eq!(w.c.validator(&p.addr).unwrap().stake, 5000, "being offline costs no stake");
    w.act(&p, Action::Unjail).unwrap();
    assert_eq!(w.c.set.list.len(), 2);
    w.c.audit().unwrap();
}

#[test]
fn a_replayed_chain_reaches_the_identical_state() {
    let mut w = World::new();
    let p = w.register(2);
    w.farm(&p, 2);
    let dir = tempfile::tempdir().unwrap();
    let mut other = Chain::create(dir.path(), &w.c.genesis, true).unwrap();
    for h in 1..=w.c.meta.height {
        let t = w.c.tip(h).unwrap();
        other.check(&t.block, false).unwrap();
        other.save_draft(&t.block).unwrap();
        other.commit(t.block.block.id(), t.commit).unwrap();
    }
    assert_eq!(other.root(), w.c.root());
    drop(other);
    // And it survives a restart.
    let again = Chain::open(dir.path(), true).unwrap();
    assert_eq!(again.root(), w.c.root());
    again.audit().unwrap();
}
