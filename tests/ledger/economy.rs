//! Markets, and random play that must never create or lose anything.
use super::*;

#[test]
fn markets_move_gold_and_items_exactly() {
    let mut w = World::new();
    let (founder, a, b) = (wallet(1), w.register(2), w.register(3));
    for p in [&a, &b] {
        w.act(&founder, Action::Send { to: p.addr, gold: 10_000 }).unwrap();
    }
    let bag = w.farm(&a, 4);

    let hero = w.acc(&b).unwrap().heroes[0];

    // You cannot sell what you do not own.
    assert!(err(w.act(&b, Action::Auction { asset: bag[0], min: 10, buyout: 0, secs: 3600 })).contains("not in your bag"));
    assert!(err(w.act(&b, Action::Sell(vec![bag[0]]))).contains("not in your bag"));
    assert!(err(w.act(&b, Action::Equip { hero, item: bag[0] })).contains("not in your bag"));

    // Auction: bid, outbid with refund, tax burned at the end.
    w.act(&a, Action::Auction { asset: bag[0], min: 100, buyout: 5000, secs: 3600 }).unwrap();
    let id = w.c.auctions()[0].id;
    let own = w.acc(&a).unwrap().heroes[0];
    assert!(err(w.act(&a, Action::Equip { hero: own, item: bag[0] })).contains("not in your bag"));
    assert!(err(w.act(&a, Action::Bid { auction: id, gold: 200 })).contains("yours"));
    assert!(err(w.act(&b, Action::Bid { auction: id, gold: 99 })).contains("5%"));
    let b0 = w.gold(&b);
    w.act(&b, Action::Bid { auction: id, gold: 100 }).unwrap();
    assert!(err(w.act(&a, Action::Unlist(id))).contains("bid"));
    assert!(err(w.act(&founder, Action::Bid { auction: id, gold: 104 })).contains("5%"));
    w.act(&founder, Action::Bid { auction: id, gold: 200 }).unwrap();
    assert_eq!(w.gold(&b), b0 - TX_FEE);
    let (a0, supply) = (w.gold(&a), w.c.meta.supply);
    w.wait(3600);
    assert_eq!(w.gold(&a), a0 + 190);
    assert_eq!(w.c.meta.supply, supply - 10 + PROPOSER_REWARD);
    assert!(w.acc(&founder).unwrap().bag.contains(&bag[0]));
    assert!(err(w.act(&b, Action::Bid { auction: id, gold: 900 })).contains("over"));

    // Buyout charges the buyout price even if more is offered.
    w.act(&a, Action::Auction { asset: bag[1], min: 100, buyout: 500, secs: 3600 }).unwrap();
    let id = w.c.auctions()[0].id;
    let b0 = w.gold(&b);
    w.act(&b, Action::Bid { auction: id, gold: 9000 }).unwrap();
    assert_eq!(w.gold(&b), b0 - 500 - TX_FEE);

    // A late bid extends the auction.
    w.act(&a, Action::Auction { asset: bag[2], min: 100, buyout: 0, secs: 600 }).unwrap();
    let u = w.c.auctions()[0].clone();
    w.wait(595);
    w.act(&b, Action::Bid { auction: u.id, gold: 100 }).unwrap();
    assert!(w.c.auctions()[0].end > u.end);
    w.wait(10);
    assert_eq!(w.c.auctions().len(), 1);
    w.wait(60);
    assert_eq!(w.c.auctions().len(), 0);
    assert!(w.acc(&b).unwrap().bag.contains(&bag[2]));

    // Atomic swap: both sides or neither.
    let want = w.acc(&b).unwrap().bag[0];
    w.act(&a, Action::Offer { to: Some(b.addr), give: vec![bag[3]], give_gold: 50, want: vec![want], want_gold: 70 }).unwrap();
    let o = w.c.offers()[0].clone();
    assert!(err(w.act(&founder, Action::Accept(o.id))).contains("not for you"));
    w.act(&b, Action::Accept(o.id)).unwrap();
    assert!(w.acc(&a).unwrap().bag.contains(&want) && w.acc(&b).unwrap().bag.contains(&bag[3]));
    assert!(err(w.act(&b, Action::Accept(o.id))).contains("gone"));

    // An unanswered offer returns everything.
    let before = w.gold(&a);
    w.act(&a, Action::Offer { to: None, give: vec![want], give_gold: 50, want: vec![], want_gold: 70 }).unwrap();
    w.wait(OFFER_TTL);
    assert_eq!(w.gold(&a), before - TX_FEE);
    assert!(w.acc(&a).unwrap().bag.contains(&want));
    w.c.audit().unwrap();
}

/// Throw thousands of random actions, valid and not, at the rules. Gold and items must balance
/// exactly after every block, and a failed action must leave no trace.
#[test]
fn random_play_never_breaks_the_economy() {
    random_play(true);
    random_play(false);
}

fn random_play(open: bool) {
    let mut w = World::start(open);
    let mut r = Rng::new(&[42; 32], 7);
    let mut players = vec![wallet(1)];
    for n in 2..8 {
        let p = w.register(n);
        w.act(&players[0], Action::Send { to: p.addr, gold: 20_000 }).unwrap();
        w.act(&p, Action::Summon(10)).unwrap();
        players.push(p);
    }
    let node_keys: Vec<NodeKeys> = (0..8).map(|n| NodeKeys::from_seed([100 + n; 32])).collect();
    let (mut ok, mut refused) = (0, 0);
    for n in 0..400 {
        // The second half plays by the newest rules.
        if n == 200 {
            let meta = Meta { rules: RULES, ..w.c.state.get(K_META).unwrap() };
            w.c.force_state([(K_META.to_vec(), Some(borsh::to_vec(&meta).unwrap()))].into());
        }
        w.ahead += [1, 1, 60, 3600][r.below(4) as usize];
        let mut meta: Meta = w.c.state.get(K_META).unwrap();
        meta.height += 1;
        meta.time_ms = w.time();
        let mut e = Exec::new(&w.c.state, meta);
        e.open();
        for _ in 0..12 {
            let i = r.below(players.len() as u64) as usize;
            let (p, q) = (&players[i], &players[r.below(players.len() as u64) as usize]);
            let a: Account = e.s.get(k_acc(&p.addr)).unwrap();
            let theirs: Account = e.s.get(k_acc(&q.addr)).unwrap();
            // Mostly our own items, sometimes someone else's.
            let one = |r: &mut Rng, of: &[u64]| if of.is_empty() { r.below(50) } else { of[r.below(of.len() as u64) as usize] };
            let pick = |r: &mut Rng, a: &Account| if r.below(4) == 0 { one(r, &a.heroes) } else { one(r, &a.bag) };
            let hero = one(&mut r, &a.heroes);
            let item = if r.below(5) == 0 { pick(&mut r, &theirs) } else { pick(&mut r, &a) };
            let gold = [0, 1, r.below(5000), u64::MAX, a.gold][r.below(5) as usize];
            let auctions: Vec<Auction> = e.s.prefix(b"u/");
            let offers: Vec<Offer> = e.s.prefix(b"o/");
            // Mostly things they have.
            let held: Vec<u8> = a.goods.keys().copied().collect();
            let good = |r: &mut Rng| {
                if held.is_empty() || r.below(5) == 0 {
                    r.below(100) as u8
                } else {
                    held[r.below(held.len() as u64) as usize]
                }
            };
            let crates: Vec<Crate> = e.s.prefix::<Crate>(b"b/").into_iter().filter(|c| c.owner == Some(p.addr)).collect();
            let action = match r.below(46) {
                0 | 16 | 17 => Action::Equip { hero, item },
                1 => Action::Unequip { hero, slot: r.below(7) as u8 },
                2 => Action::Forge([item, pick(&mut r, &a), pick(&mut r, &a)]),
                3 => Action::Sell(vec![item, pick(&mut r, &a)]),
                4 => Action::Send { to: q.addr, gold },
                5 => Action::Offer {
                    to: (r.below(2) == 0).then_some(q.addr),
                    give: vec![item],
                    give_gold: gold.min(900),
                    want: vec![pick(&mut r, &theirs)],
                    want_gold: r.below(100),
                },
                6 | 7 if !offers.is_empty() => Action::Accept(offers[r.below(offers.len() as u64) as usize].id),
                8 if !offers.is_empty() => Action::Withdraw(offers[r.below(offers.len() as u64) as usize].id),
                9 => Action::Auction { asset: item, min: 1 + r.below(50), buyout: r.below(2) * 400, secs: MIN_AUCTION + r.below(9000) },
                10 | 11 if !auctions.is_empty() => Action::Bid { auction: auctions[r.below(auctions.len() as u64) as usize].id, gold },
                12 if !auctions.is_empty() => Action::Unlist(auctions[r.below(auctions.len() as u64) as usize].id),
                13 => node_keys[i].bond(&w.c.meta.chain, &p.addr, gold.min(3000)),
                14 => Action::Unbond(gold.min(1500)),
                18 => Action::Party([Some(hero), None, (r.below(2) == 0).then(|| one(&mut r, &a.heroes)), None]),
                19 => Action::Summon(r.below(5) as u8),
                20 => Action::Ascend { hero, food: [one(&mut r, &a.heroes), one(&mut r, &a.heroes)] },
                21 => Action::Sacrifice { hero, food: vec![pick(&mut r, &a)] },
                22 => Action::Craft { kind: r.below(13) as u8, theme: r.below(6) as u8, tier: r.below(4) as u8 },
                23 => Action::Upgrade(item),
                24 => Action::Salvage(vec![item]),
                27..30 => Action::Claim { secs: MIN_HUNT + r.below(MAX_HUNT), work: 0 },
                30 => Action::Brew { good: r.below(100) as u8, count: r.below(4) },
                31 | 32 => Action::Use { good: good(&mut r), on: pick(&mut r, &a) },
                33 => Action::Pack { good: good(&mut r), count: r.below(6) },
                34 | 35 => Action::Unpack(crates.get(r.below(crates.len().max(1) as u64) as usize).map_or(item, |c| c.id)),
                36..40 => Action::Learn(r.below(256) as u8),
                40 => Action::Forget,
                41..46 => Action::Run([RunStep::Start, RunStep::Fight, RunStep::Fight, RunStep::Take][r.below(4) as usize]),
                25 | 26 if !open => {
                    let c: Council = e.s.get(K_COUNCIL).unwrap();
                    let new = [Motion::Admit(q.addr), Motion::Admit(q.addr), Motion::Remove(q.addr)][r.below(3) as usize];
                    let motion = if c.ballots.is_empty() || r.below(2) == 0 {
                        new
                    } else {
                        c.ballots[r.below(c.ballots.len() as u64) as usize].motion
                    };
                    Action::Vote { motion, yes: r.below(6) > 0 }
                }
                _ => Action::Boss,
            };
            let t = Tx::sign(&w.c.meta.chain, &p.key, a.nonce, action);
            let before = e.s.writes.clone();
            match e.tx(&t, false) {
                Ok(()) => ok += 1,
                Err(_) => {
                    refused += 1;
                    assert!(before == e.s.writes, "a refused action changed the state");
                }
            }
        }
        e.close((r.below(8) > 0).then_some(players[0].addr));
        skyechain::chain::audit(&e.s).unwrap();
        let writes = e.s.writes.clone();
        drop(e);
        w.c.force_state(writes);
    }
    println!("open {open}: {ok} accepted, {refused} refused, council {:?}", w.c.council());
    assert!(ok > 800 && refused > 800);
}
