//! What a guild learns, and what its codex counts.
use super::*;

/// A guild that has earned plenty of points, as if it had played for months.
fn veteran() -> (World, Wallet) {
    let mut w = World::new();
    let p = w.register(2);
    w.act(&wallet(1), Action::Send { to: p.addr, gold: 100_000 }).unwrap();
    let xp = 81 * 200u64.pow(4);
    let a = Account { xp, ..w.acc(&p).unwrap() };
    force(&mut w, k_acc(&p.addr), &a);
    (w, p)
}
fn force(w: &mut World, k: Vec<u8>, v: &impl borsh::BorshSerialize) {
    w.c.force_state([(k, Some(borsh::to_vec(v).unwrap()))].into());
}
fn learn(w: &mut World, p: &Wallet, t: Talent, ranks: u8) {
    (0..ranks).for_each(|_| w.act(p, Action::Learn(t as u8)).unwrap());
}
fn codex(w: &World, p: &Wallet) -> Codex {
    w.c.state.get(k_codex(&p.addr)).unwrap_or_default()
}

#[test]
fn talents_cost_points_nobody_can_invent() {
    let mut w = World::new();
    let p = w.register(2);
    assert_eq!(codex(&w, &p).points(&w.acc(&p).unwrap()), 0);
    assert!(err(w.act(&p, Action::Learn(0))).contains("not enough talent points"));
    assert!(err(w.act(&p, Action::Learn(TALENTS as u8))).contains("no such talent"));
    assert!(err(w.act(&p, Action::Learn(255))).contains("no such talent"));
    assert!(err(w.act(&p, Action::Forget)).contains("no talents"));
    w.wait(1800);
    w.claim(&p, 1800).unwrap();
    let a = w.acc(&p).unwrap();
    let points = codex(&w, &p).points(&a);
    assert!(points > 0, "half an hour of hunting earns a first point");
    for _ in 0..points {
        w.act(&p, Action::Learn(Talent::Drill as u8)).unwrap();
    }
    assert!(err(w.act(&p, Action::Learn(Talent::Drill as u8))).contains("not enough talent points"));
    w.c.audit().unwrap();
}

#[test]
fn a_branch_opens_step_by_step_and_can_be_unlearned() {
    let (mut w, p) = veteran();
    assert!(err(w.act(&p, Action::Learn(Talent::Giantslayer as u8))).contains("more of that branch"));
    learn(&mut w, &p, Talent::Drill, 10);
    assert!(err(w.act(&p, Action::Learn(Talent::Drill as u8))).contains("complete"));
    assert!(err(w.act(&p, Action::Learn(Talent::Warlord as u8))).contains("more of that branch"));
    let plain = Team { power: 0, ..w.team(&p) };
    assert_eq!(plain.perks[Perk::Might as usize] - might(&w, &p), 20);
    learn(&mut w, &p, Talent::Giantslayer, 10);
    learn(&mut w, &p, Talent::Warlord, 1);
    assert_eq!(w.acc(&p).unwrap().spent(), 30);
    // Points in one branch open nothing in another.
    assert!(err(w.act(&p, Action::Learn(Talent::Legends as u8))).contains("more of that branch"));

    let gold = w.gold(&p);
    w.act(&p, Action::Forget).unwrap();
    assert_eq!(w.gold(&p), gold - TX_FEE - 30 * FORGET_FEE);
    assert_eq!(w.acc(&p).unwrap().spent(), 0);
    assert_eq!(w.team(&p).perks[Perk::Might as usize], might(&w, &p));
    w.c.audit().unwrap();
}
/// What the heroes alone add to power.
fn might(w: &World, p: &Wallet) -> u64 {
    team(&w.c.state, &Account { talents: Default::default(), ..w.acc(p).unwrap() }).perks[Perk::Might as usize]
}

#[test]
fn talents_learned_late_do_not_pay_for_past_hunting() {
    let (mut w, p) = veteran();
    w.wait(600);
    let power = w.team(&p).power;
    learn(&mut w, &p, Talent::Drill, 10);
    assert!(w.team(&p).power > power);
    w.claim(&p, 600).unwrap();
    assert_eq!(w.acc(&p).unwrap().kills, kills(600, power, 1));
    // Forgotten before the claim, they do not count either. The heroes have grown meanwhile, so it can be less.
    w.wait(600);
    w.act(&p, Action::Forget).unwrap();
    let before = w.acc(&p).unwrap().kills;
    w.claim(&p, 600).unwrap();
    assert!(w.acc(&p).unwrap().kills - before <= kills(600, w.team(&p).power, 1));
}

#[test]
fn each_talent_does_what_it_says() {
    let (mut w, p) = veteran();
    learn(&mut w, &p, Talent::Drill, 10);
    learn(&mut w, &p, Talent::SecondWind, 6);
    learn(&mut w, &p, Talent::NightWatch, 1);
    learn(&mut w, &p, Talent::OldStories, 10);
    learn(&mut w, &p, Talent::OpenGates, 10);
    learn(&mut w, &p, Talent::Legends, 1);
    learn(&mut w, &p, Talent::CarefulHands, 10);
    learn(&mut w, &p, Talent::HotCoals, 10);
    learn(&mut w, &p, Talent::Masterwork, 1);
    learn(&mut w, &p, Talent::CoinSense, 10);
    learn(&mut w, &p, Talent::KeenEyes, 10);
    learn(&mut w, &p, Talent::TreasureHunters, 1);

    // Half an hour more piles up, and not a minute more.
    w.wait(10 * 3600);
    assert!(err(w.claim(&p, MAX_HUNT + 1801)).contains("too early"));
    let before = w.acc(&p).unwrap();
    w.claim(&p, MAX_HUNT + 1800).unwrap();
    let a = w.acc(&p).unwrap();
    assert_eq!(a.has(0) - before.has(0), shards(a.kills - before.kills) * 140 / 100);

    let gold = w.gold(&p);
    w.act(&p, Action::Summon(10)).unwrap();
    assert_eq!(gold - w.gold(&p), 10 * SUMMON_COST * 80 / 100 + TX_FEE);
    w.settle();
    let a = w.acc(&p).unwrap();
    let rank = |id: &u64| if let Some(Asset::Hero(h)) = w.c.asset(*id) { h.rank } else { panic!("no such hero") };
    assert!(a.heroes[3..].iter().map(rank).all(|r| r >= 2));

    // Bosses rest half as long, and each defeat leaves two items behind.
    let items = |w: &World| w.acc(&p).unwrap().bag.len();
    loop {
        let (had, best) = (items(&w), w.acc(&p).unwrap().best);
        w.act(&p, Action::Boss).unwrap();
        assert!(err(w.act(&p, Action::Boss)).contains("resting"));
        w.wait(30);
        w.settle();
        if w.acc(&p).unwrap().best > best {
            assert_eq!(items(&w), had + 2);
            break;
        }
    }

    let tier = CRAFT_COST[0];
    assert!(w.acc(&p).unwrap().has(0) >= tier.0);
    let had = w.acc(&p).unwrap().bag;
    w.act(&p, Action::Craft { kind: 7, theme: 0, tier: 0 }).unwrap();
    w.settle();
    let new = w.acc(&p).unwrap().bag.into_iter().find(|id| !had.contains(id)).unwrap();
    assert_eq!(w.c.item(new).unwrap().plus, 1);
    let (a, i) = (w.acc(&p).unwrap(), w.c.item(new).unwrap());
    let (full, less) = (upgrade_cost(i.rarity, 1), a.upgrade_cost(&i));
    assert_eq!(less, ((full.0 * 70).div_ceil(100), (full.1 * 70).div_ceil(100)));
    w.act(&p, Action::Upgrade(new)).unwrap();
    assert_eq!(a.has(i.theme) - w.acc(&p).unwrap().has(i.theme), less.0);
    w.c.audit().unwrap();
}

#[test]
fn the_codex_ignores_what_was_given_or_bought() {
    let (mut w, p) = veteran();
    let q = w.register(3);
    assert_eq!(codex(&w, &q).heroes_met(), 3, "the first heroes");
    w.act(&p, Action::Summon(10)).unwrap();
    w.settle();
    let mine = codex(&w, &p);
    assert!(mine.heroes_met() > 3);
    let hero = w.acc(&p).unwrap().heroes[3];
    let item = w.farm(&p, 1)[0];
    let theirs = codex(&w, &q);
    let gift = Action::Offer { to: Some(q.addr), give: vec![hero, item], give_gold: 0, want: vec![], want_gold: 0 };
    w.act(&p, gift).unwrap();
    let offer = w.c.offers().iter().find(|o| o.to == Some(q.addr)).unwrap().id;
    w.act(&q, Action::Accept(offer)).unwrap();
    assert!(w.acc(&q).unwrap().heroes.contains(&hero) && w.acc(&q).unwrap().bag.contains(&item));
    assert_eq!(codex(&w, &q), theirs);
    // What was seen stays seen.
    assert!(codex(&w, &p).heroes_met() == mine.heroes_met() && codex(&w, &p).designs_found() > 0);
}

#[test]
fn a_snapshot_with_invented_knowledge_is_refused() {
    let (mut w, p) = veteran();
    w.c.audit().unwrap();
    let good = w.acc(&p).unwrap();
    let mut talents = [0; TALENTS];
    talents[0] = 11;
    force(&mut w, k_acc(&p.addr), &Account { talents, ..good.clone() });
    assert!(format!("{:#}", w.c.audit().unwrap_err()).contains("more than there is"));
    talents[0] = 5;
    force(&mut w, k_acc(&p.addr), &Account { talents, xp: 0, ..good.clone() });
    assert!(w.c.audit().is_err(), "talents without the points for them");
    force(&mut w, k_acc(&p.addr), &good);
    force(&mut w, k_codex(&p.addr), &Codex { heroes: vec![255; 1000], ..Default::default() });
    assert!(w.c.audit().is_err(), "heroes that do not exist");
}
