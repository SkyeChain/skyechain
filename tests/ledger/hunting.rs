//! Hunting, luck and growth.
use super::*;

#[test]
fn a_player_hunts_equips_and_grows() {
    let mut w = World::new();
    let p = w.register(2);
    assert_eq!(w.gold(&p), START_GOLD);
    w.farm(&p, 5);
    let a = w.acc(&p).unwrap();
    assert!(a.gold > START_GOLD && a.xp > 0 && a.kills > 0);
    let before = w.team(&p).power;
    assert!(w.equip_all(&p) > 0);
    assert!(w.team(&p).power > before);
    w.c.audit().unwrap();
}

#[test]
fn hunting_cannot_be_faked() {
    let mut w = World::new();
    let p = w.register(2);
    // Claiming time that has not passed.
    assert!(err(w.claim(&p, 600)).contains("too early"));
    w.wait(600);
    // Without doing the work.
    let mut job = Work::hunt(&w.c.meta.chain, &p.addr, 0, 600);
    let bad = (0..).find(|n| !job.check(*n)).unwrap();
    assert!(err(w.act(&p, Action::Claim { secs: 600, work: bad })).contains("proof of work"));
    // Work done for a short hunt does not pay for a long one.
    let mut job = Work::hunt(&w.c.meta.chain, &p.addr, 0, 30);
    let short = (0..).find(|n| job.check(*n)).unwrap();
    assert!(err(w.act(&p, Action::Claim { secs: 600, work: short })).contains("proof of work"));
    // Claiming the same time twice.
    w.claim(&p, 600).unwrap();
    assert!(err(w.claim(&p, 600)).contains("too early"));
    // Being away for a month pays no more than the cap, and absurd numbers do not crash a node.
    w.wait(30 * 86_400);
    assert!(err(w.act(&p, Action::Claim { secs: u64::MAX, work: 0 })).contains("too early"));
    w.claim(&p, MAX_HUNT).unwrap();
    assert!(err(w.claim(&p, 600)).contains("too early"));
}

#[test]
fn borrowed_gear_does_not_count_for_past_hunting() {
    let mut w = World::new();
    let p = w.register(2);
    w.farm(&p, 5);
    w.wait(MAX_HUNT);
    let hunt_power = w.acc(&p).unwrap().hunt.power;
    assert!(w.equip_all(&p) > 0);
    assert!(w.team(&p).power > hunt_power);
    let before = w.acc(&p).unwrap().kills;
    w.claim(&p, 3600).unwrap();
    assert_eq!(w.acc(&p).unwrap().kills - before, kills(3600, hunt_power, 1));
}

#[test]
fn forging_and_bosses_wait_for_an_unknown_beacon() {
    let mut w = World::new();
    let p = w.register(2);
    w.act(&wallet(1), Action::Send { to: p.addr, gold: 10_000 }).unwrap();
    let commons = loop {
        let n = w.acc(&p).unwrap().bag.len();
        w.farm(&p, n + 1);
        let c: Vec<u64> = w.acc(&p).unwrap().bag.into_iter().filter(|i| w.c.item(*i).unwrap().rarity == 0).collect();
        if c.len() >= 3 {
            break c;
        }
    };
    assert!(err(w.act(&p, Action::Forge([commons[0], commons[0], commons[1]]))).contains("not in your bag"));
    w.act(&p, Action::Forge([commons[0], commons[1], commons[2]])).unwrap();
    let n = w.acc(&p).unwrap().bag.len();
    for _ in 1..SETTLE_DELAY {
        w.wait(1);
        assert_eq!(w.acc(&p).unwrap().bag.len(), n, "the roll must not settle before its beacon exists");
    }
    w.wait(1);
    let bag = w.acc(&p).unwrap().bag;
    assert_eq!(bag.len(), n + 1);
    assert_eq!(w.c.item(*bag.last().unwrap()).unwrap().rarity, 1);

    w.equip_all(&p);
    assert!(err(w.act(&p, Action::Stage(2))).contains("locked"));
    let mut tries = 0;
    while w.acc(&p).unwrap().best == 1 {
        w.act(&p, Action::Boss).unwrap();
        assert!(err(w.act(&p, Action::Boss)).contains("resting"));
        w.settle();
        w.wait(BOSS_REST);
        tries += 1;
        assert!(tries < 60);
    }
    assert_eq!(w.acc(&p).unwrap().stage, 2);
    w.c.audit().unwrap();
}

#[test]
fn heroes_are_summoned_ascended_sacrificed_and_traded() {
    let mut w = World::new();
    let (p, q) = (w.register(2), w.register(3));
    w.act(&wallet(1), Action::Send { to: p.addr, gold: 500_000 }).unwrap();
    let starters = w.acc(&p).unwrap().heroes;
    assert_eq!(starters.len(), 3);

    // Summons settle only once a beacon nobody could know exists.
    w.act(&p, Action::Summon(10)).unwrap();
    assert_eq!(w.acc(&p).unwrap().heroes.len(), 3);
    assert!(err(w.act(&p, Action::Summon(11))).contains("one to ten"));
    for _ in 0..4 {
        w.act(&p, Action::Summon(10)).unwrap();
    }
    w.settle();
    let get = |w: &World, id: &u64| match w.c.asset(*id) {
        Some(Asset::Hero(h)) => h,
        _ => panic!("no such hero"),
    };
    let all = w.acc(&p).unwrap().heroes;
    assert_eq!(all.len(), 53);
    assert!(err(w.act(&p, Action::Summon(10))).contains("full"));

    // Starters cannot be traded or eaten, so throwaway accounts are worthless.
    assert!(err(w.act(&p, Action::Auction { asset: starters[0], min: 1, buyout: 0, secs: 600 })).contains("never leave"));
    let f: Vec<u64> = all[3..].iter().copied().filter(|h| get(&w, h).rank == 0).collect();
    assert!(err(w.act(&p, Action::Ascend { hero: f[0], food: [starters[0], f[1]] })).contains("never leave"));
    // Nor can one hero be eaten twice, or by itself, or by a stranger.
    assert!(err(w.act(&p, Action::Ascend { hero: f[0], food: [f[1], f[1]] })).contains("not in your guild"));
    assert!(err(w.act(&p, Action::Ascend { hero: f[0], food: [f[0], f[1]] })).contains("itself"));
    assert!(err(w.act(&q, Action::Sacrifice { hero: w.acc(&q).unwrap().heroes[0], food: vec![f[0]] })).contains("not in your guild"));
    let e = all[3..].iter().copied().find(|h| get(&w, h).rank != 0).unwrap();
    assert!(err(w.act(&p, Action::Ascend { hero: f[0], food: [f[1], e] })).contains("share a rank"));

    w.act(&p, Action::Ascend { hero: f[0], food: [f[1], f[2]] }).unwrap();
    assert_eq!(get(&w, &f[0]).rank, 1);
    assert!(w.c.asset(f[1]).is_none() && w.c.asset(f[2]).is_none());
    w.act(&p, Action::Sacrifice { hero: f[0], food: vec![f[3], f[4]] }).unwrap();
    assert_eq!(get(&w, &f[0]).xp, 2 * soul_xp(0));

    // A hero on duty stays; off duty they can be sold, and the buyer can field them.
    w.act(&p, Action::Party([Some(f[0]), Some(starters[1]), None, None])).unwrap();
    assert!(err(w.act(&p, Action::Party([Some(f[0]), Some(f[0]), None, None]))).contains("one to four"));
    assert!(err(w.act(&q, Action::Party([Some(f[0]), None, None, None]))).contains("one to four"));
    assert!(err(w.act(&p, Action::Auction { asset: f[0], min: 1, buyout: 5, secs: 600 })).contains("in your party"));
    w.act(&p, Action::Party([Some(starters[0]), None, None, None])).unwrap();
    w.act(&p, Action::Auction { asset: f[0], min: 1, buyout: 5, secs: 600 }).unwrap();
    assert!(err(w.act(&p, Action::Party([Some(f[0]), None, None, None]))).contains("one to four"));
    let id = w.c.auctions()[0].id;
    w.act(&q, Action::Bid { auction: id, gold: 5 }).unwrap();
    w.act(&q, Action::Party([Some(f[0]), None, None, None])).unwrap();
    assert_eq!(w.team(&q).power, get(&w, &f[0]).power());
    w.c.audit().unwrap();
}

#[test]
fn crafting_upgrading_and_salvaging_cost_what_they_say() {
    let mut w = World::new();
    let p = w.register(2);
    w.act(&wallet(1), Action::Send { to: p.addr, gold: 50_000 }).unwrap();
    assert!(err(w.act(&p, Action::Craft { kind: 0, theme: 0, tier: 0 })).contains("not enough materials"));
    while w.acc(&p).unwrap().has(0) < 60 {
        w.wait(3600);
        w.claim(&p, 3600).unwrap();
    }
    let a = w.acc(&p).unwrap();
    assert!(err(w.act(&p, Action::Craft { kind: 12, theme: 0, tier: 0 })).contains("recipe"));
    assert!(err(w.act(&p, Action::Craft { kind: 0, theme: 5, tier: 0 })).contains("recipe"));
    w.act(&p, Action::Craft { kind: 0, theme: 0, tier: 0 }).unwrap();
    w.settle();
    let b = w.acc(&p).unwrap();
    assert_eq!((b.has(0), b.gold), (a.has(0) - 30, a.gold - 20 - TX_FEE));
    let id = *b.bag.last().unwrap();
    let i = w.c.item(id).unwrap();
    assert_eq!((i.kind, i.theme), (0, 0));

    // Swords fit the knight and nobody else.
    assert!(err(w.act(&p, Action::Equip { hero: b.heroes[1], item: id })).contains("cannot wield"));
    w.act(&p, Action::Equip { hero: b.heroes[0], item: id }).unwrap();
    // Worn gear can be improved, but not melted, sold or taken by others.
    w.act(&p, Action::Upgrade(id)).unwrap();
    assert_eq!(w.c.item(id).unwrap().plus, 1);
    assert_eq!(w.acc(&p).unwrap().has(0), b.has(0) - upgrade_cost(i.rarity, 0).0);
    assert!(err(w.act(&p, Action::Salvage(vec![id]))).contains("not in your bag"));
    assert!(err(w.act(&wallet(1), Action::Upgrade(id))).contains("not yours"));
    w.act(&p, Action::Unequip { hero: b.heroes[0], slot: 0 }).unwrap();
    let before = w.acc(&p).unwrap().has(0);
    w.act(&p, Action::Salvage(vec![id])).unwrap();
    assert_eq!(w.acc(&p).unwrap().has(0), before + SALVAGE[i.rarity as usize]);
    assert!(w.c.item(id).is_none());
    w.c.audit().unwrap();
}

/// How far a sensible player gets, to tune the numbers. Prints one line per checkpoint.
/// `cargo test --release -p skyechain --test ledger progression -- --ignored --nocapture`
#[test]
#[ignore]
fn progression() {
    // A calm player waits for even odds and never crafts. A pushing one crafts, and tries any boss at 5%.
    let (calm, push) = ((50, false), (5, true));
    let each = |seeds: std::ops::Range<u64>, way, hours| seeds.map(move |s| (s, way, hours));
    let who = each(0..2, calm, 24).chain(each(0..3, push, 24)).chain(each(0..8, push, 4));
    // With and without boss runs.
    let all: Vec<_> = [RUN_RULES - 1, RUN_RULES].into_iter().flat_map(|rules| who.clone().map(move |w| (rules, w))).collect();
    for some in all.chunks(6) {
        std::thread::scope(|s| some.iter().for_each(|(rules, (seed, way, hours))| drop(s.spawn(|| progress(*rules, *seed, *way, *hours)))));
    }
}

fn progress(rules: u16, seed: u64, (odds, crafts): (u64, bool), hours: u64) {
    let w = World::new();
    let p = wallet(2);
    let mut e = Exec::new(&w.c.state, Meta { rules, ..w.c.meta.clone() });
    let (mut nonce, mut runs, mut loot) = (0, 0, 0);
    let start = e.meta.time_ms;
    let settle = |e: &mut Exec<_>| {
        for _ in 0..=SETTLE_DELAY {
            e.meta.height += 1;
            e.meta.beacon = skyechain::state::sha(&[&seed.to_be_bytes(), &e.meta.height.to_be_bytes()]);
            e.open();
        }
    };
    let mut act = |e: &mut Exec<_>, a: Action| {
        let t = Tx::sign(&w.c.meta.chain, &p.key, nonce, a);
        let r = e.tx(&t, false);
        nonce += r.is_ok() as u64;
        r
    };
    act(&mut e, Action::Register { name: "Tester".into(), work: 0 }).unwrap();
    // One step is ten minutes of hunting, then a visit.
    for step in 1..=6 * 24 * 60u64 {
        for _ in 0..3 {
            e.meta.height += 1;
            e.meta.beacon = skyechain::state::sha(&[&seed.to_be_bytes(), &e.meta.height.to_be_bytes()]);
            e.open();
        }
        e.meta.time_ms = start + step * 600_000;
        if step / 6 % 24 >= hours {
            continue;
        }
        act(&mut e, Action::Claim { secs: 600, work: 0 }).unwrap();
        let a: Account = e.s.get(k_acc(&p.addr)).unwrap();
        let hero = |e: &Exec<_>, id: u64| e.s.get::<Hero>(k_id("h/", id)).unwrap();
        let item = |e: &Exec<_>, id: u64| e.s.get::<Item>(k_id("i/", id)).unwrap();
        let summons = (a.gold / 2 / a.summon_cost()).min(10).max(a.has(TICKET).min(10));
        let _ = act(&mut e, Action::Summon(summons as u8));
        // Strongest four fight.
        let mut hs: Vec<Hero> = a.heroes.iter().map(|h| hero(&e, *h)).collect();
        hs.sort_by_key(|h| std::cmp::Reverse((hero_power(&e.s, h), h.id)));
        let mut party = [None; 4];
        hs.iter().take(4).enumerate().for_each(|(i, h)| party[i] = Some(h.id));
        if party != a.party {
            act(&mut e, Action::Party(party)).ok();
        }
        for rank in 0..8u8 {
            let of: Vec<&Hero> = hs.iter().filter(|h| h.rank == rank).collect();
            for main in &of {
                let food: Vec<&&Hero> =
                    of.iter().filter(|f| f.id != main.id && !party.contains(&Some(f.id)) && !f.bound && !f.worn()).collect();
                let kin = food.iter().position(|f| f.info().weapon == main.info().weapon);
                if food.len() < 2 || (ascend_needs_kin(rank) && kin.is_none()) {
                    continue;
                }
                let t = kin.unwrap_or(0);
                let other = (0..food.len()).find(|i| *i != t).unwrap();
                let _ = act(&mut e, Action::Ascend { hero: main.id, food: [food[t].id, food[other].id] });
                break;
            }
        }
        let bag = e.s.get::<Account>(k_acc(&p.addr)).unwrap().bag;
        for id in bag {
            let i = item(&e, id);
            let worse = party
                .iter()
                .flatten()
                .map(|h| hero(&e, *h))
                .filter(|h| gear_slot(i.kind) > 0 || h.info().weapon == i.kind)
                .map(|h| (h.gear[gear_slot(i.kind)].map_or(0, |o| item(&e, o).power()), h.id))
                .min();
            match worse {
                Some((old, h)) if old < i.power() => act(&mut e, Action::Equip { hero: h, item: id }).ok(),
                _ => act(&mut e, Action::Salvage(vec![id])).ok(),
            };
        }
        // Whatever lifts the party: tonics, whetstones for free upgrades, tickets and scrolls.
        for good in (CONSUMABLE..GOODS as u8).filter(|_| crafts) {
            act(&mut e, Action::Brew { good, count: 1 }).ok();
            let of = |a: &Account| match effect(good) {
                Some(Effect::Tome(_)) => a.party[0],
                Some(Effect::Whetstone(_)) => a.party[step as usize % 4].and_then(|h| hero(&e, h).gear[(step / 4) as usize % 5]),
                Some(Effect::Rune(_) | Effect::Salts) => None,
                _ => Some(0),
            };
            let a: Account = e.s.get(k_acc(&p.addr)).unwrap();
            if let Some(on) = of(&a) {
                act(&mut e, Action::Use { good, on }).ok();
            }
        }
        let a: Account = e.s.get(k_acc(&p.addr)).unwrap();
        let worn: Vec<u64> = a.party.iter().flatten().flat_map(|h| hero(&e, *h).gear).flatten().collect();
        for id in worn {
            let _ = act(&mut e, Action::Upgrade(id));
        }
        // Power first, then whatever is open.
        let codex: Codex = e.s.get(k_codex(&p.addr)).unwrap_or_default();
        for t in [0, 4, 1].into_iter().chain(0..=u8::MAX) {
            while act(&mut e, Action::Learn(t)).is_ok() {}
        }
        let a: Account = e.s.get(k_acc(&p.addr)).unwrap();
        let t = team(&e.s, &a);
        for theme in 0..THEMES {
            // The rest of the shards is for upgrades.
            for n in 0..a.has(theme as u8).saturating_sub(2000).min(10_000) / CRAFT_COST[2].0 * crafts as u64 {
                let weapon = hero(&e, a.party[n as usize % 4].unwrap_or(a.heroes[0])).info().weapon;
                let kind = [weapon, 7, 8, 9, 10, 11][(step + n) as usize % 6];
                // The best their materials allow.
                let _ = (1..=2).rev().any(|tier| act(&mut e, Action::Craft { kind, theme: theme as u8, tier }).is_ok());
            }
        }
        // As many bosses as fit before the next visit, one after another.
        for _ in 0..8 {
            let a: Account = e.s.get(k_acc(&p.addr)).unwrap();
            if a.stage < a.best {
                act(&mut e, Action::Stage(a.best)).ok();
            }
            if team_boss_chance(&t, a.best) < odds {
                break;
            }
            // The fee is all that can be missing here: upgrades may have taken the last of the gold.
            if act(&mut e, Action::Boss).is_err() {
                break;
            }
            e.meta.time_ms += a.boss_rest() * 1000;
            settle(&mut e);
        }
        // Every key at once, going on for as long as the next boss is worth more than it risks.
        loop {
            let run: Run = e.s.get(k_run(&p.addr)).unwrap_or_default();
            let step = match run.foe {
                _ if !run.on() => RunStep::Start,
                Some(f) if f.odds as u64 * (run.loot() + f.prize as u64) > 100 * run.loot() => RunStep::Fight,
                _ => RunStep::Take,
            };
            if act(&mut e, Action::Run(step)).is_err() {
                break;
            }
            runs += (step == RunStep::Start) as u64;
            loot += if step == RunStep::Take { run.loot() } else { 0 };
            settle(&mut e);
        }
        let a: Account = e.s.get(k_acc(&p.addr)).unwrap();
        if [1, 3, 6, 36, 144, 432, 1008, 2016, 4320, 8640].contains(&step) {
            let ranks: String =
                a.party.iter().flatten().map(|h| hero(&e, *h)).map(|h| format!("{}{} ", RANK_NAMES[h.rank as usize], h.level())).collect();
            println!(
                    "rules {rules} from {odds}% {hours}h a day, seed {seed} after {:>5.1}h: stage {:>3} power {:>6}/{:<6} gold {:>8} shards {:?} heroes {} [{}] points {} spent {} (level {}, stars {}, met {}, gear {}) runs {runs} loot {loot}",
                    step as f32 / 6.0,
                    a.best,
                    t.power,
                    stage_req(a.best),
                    a.gold,
                    (0..THEMES as u8).map(|t| a.has(t)).collect::<Vec<_>>(),
                    a.heroes.len(),
                    ranks.trim(),
                    codex.points(&a, rules),
                    a.spent(),
                    guild_level(a.xp),
                    codex.all_stars(a.best),
                    codex.heroes_met(),
                    codex.designs_found()
                );
        }
    }
}
