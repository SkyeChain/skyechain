//! Boss runs: keys, offers, loot and what nobody may do.
use super::*;

fn force(w: &mut World, k: Vec<u8>, v: &impl borsh::BorshSerialize) {
    w.c.force_state([(k, Some(borsh::to_vec(v).unwrap()))].into());
}
fn rules(w: &mut World, rules: u16) {
    w.c.meta.rules = rules;
    let meta = w.c.meta.clone();
    force(w, K_META.to_vec(), &meta);
}
fn run(w: &World, p: &Wallet) -> Run {
    w.c.state.get(k_run(&p.addr)).unwrap_or_default()
}
fn step(w: &mut World, p: &Wallet, s: RunStep) -> eyre::Result<()> {
    w.act(p, Action::Run(s))
}
/// A guild that has beaten 300 bosses and holds every key it can.
fn runner() -> (World, Wallet) {
    let mut w = World::new();
    let p = w.register(2);
    w.act(&wallet(1), Action::Send { to: p.addr, gold: 10_000 }).unwrap();
    rules(&mut w, RUN_RULES);
    let a = Account { best: 301, ..w.acc(&p).unwrap() };
    force(&mut w, k_acc(&p.addr), &a);
    force(&mut w, k_run(&p.addr), &Run { hunted: MAX_KEYS * KEY_HUNT, ..Default::default() });
    (w, p)
}

#[test]
fn runs_wait_for_the_vote_and_keys_for_hunting() {
    let mut w = World::new();
    let p = w.register(2);
    rules(&mut w, RUN_RULES - 1);
    w.wait(3 * MIN_HUNT);
    w.claim(&p, MIN_HUNT).unwrap();
    assert!(w.c.state.get::<Run>(k_run(&p.addr)).is_none(), "older rules must leave no trace of keys");
    for s in [RunStep::Start, RunStep::Fight, RunStep::Take] {
        assert!(err(step(&mut w, &p, s)).contains("not begun"));
    }
    rules(&mut w, RUN_RULES);
    w.claim(&p, MIN_HUNT).unwrap();
    assert_eq!(run(&w, &p).hunted, MIN_HUNT);
    let almost = |hunted| Run { hunted, ..Default::default() };
    force(&mut w, k_run(&p.addr), &almost(KEY_HUNT - 1));
    let best = Account { best: 2, ..w.acc(&p).unwrap() };
    assert!(err(step(&mut w, &p, RunStep::Start)).contains("beat a boss first"));
    force(&mut w, k_acc(&p.addr), &best);
    assert!(err(step(&mut w, &p, RunStep::Start)).contains("find a key"));
    w.claim(&p, MIN_HUNT).unwrap();
    assert_eq!(run(&w, &p).keys(), 1);
    step(&mut w, &p, RunStep::Start).unwrap();
    assert_eq!(run(&w, &p).hunted, MIN_HUNT - 1);
    // Nobody can pile up more than the limit.
    force(&mut w, k_run(&p.addr), &almost(MAX_KEYS * KEY_HUNT - 1));
    w.wait(MIN_HUNT);
    w.claim(&p, MIN_HUNT).unwrap();
    assert_eq!(run(&w, &p).hunted, MAX_KEYS * KEY_HUNT);
    w.c.audit().unwrap();
}

#[test]
fn a_run_pays_what_it_showed_or_nothing() {
    let (mut w, p) = runner();
    let (mut taken, mut lost) = (0, 0);
    while taken < 2 || lost < 2 {
        if run(&w, &p).keys() == 0 {
            force(&mut w, k_run(&p.addr), &Run { hunted: MAX_KEYS * KEY_HUNT, ..Default::default() });
        }
        let keys = run(&w, &p).keys();
        step(&mut w, &p, RunStep::Start).unwrap();
        assert_eq!(run(&w, &p).keys(), keys - 1);
        for s in [RunStep::Start, RunStep::Fight, RunStep::Take] {
            assert!(err(step(&mut w, &p, s)).contains("wait for the run"), "nothing may happen before the roll");
        }
        w.settle();
        assert!(err(step(&mut w, &p, RunStep::Start)).contains("finish the run"));
        assert!(err(step(&mut w, &p, RunStep::Take)).contains("beat a boss of this run"));
        for n in 1..=2 {
            let foe = run(&w, &p).foe.unwrap();
            let goods = w.acc(&p).unwrap().goods;
            step(&mut w, &p, RunStep::Fight).unwrap();
            assert!(err(step(&mut w, &p, RunStep::Take)).contains("wait for the run"), "no backing out of a fight");
            w.settle();
            let r = run(&w, &p);
            assert_eq!(w.acc(&p).unwrap().goods, goods, "the loot stays at stake");
            if r.won.is_empty() {
                assert!(!r.on());
                break;
            }
            assert_eq!((r.won.len(), r.won[n - 1]), (n, foe));
        }
        let r = run(&w, &p);
        if !r.on() {
            lost += 1;
            continue;
        }
        let (before, want) = (w.acc(&p).unwrap(), r.loot());
        step(&mut w, &p, RunStep::Take).unwrap();
        assert!(!run(&w, &p).on());
        w.settle();
        let after = w.acc(&p).unwrap();
        assert_eq!(after.has(TICKET) - before.has(TICKET), want);
        for theme in 0..THEMES as u8 {
            let of = r.won.iter().filter(|f| theme_of(f.stage) as u8 == theme).map(|f| f.prize as u64).sum::<u64>();
            assert_eq!(after.has(theme) - before.has(theme), of * BOSS_SHARDS);
        }
        assert_eq!((after.bag.len() - before.bag.len(), after.best), (2, 301), "one piece of gear a boss, and no new stage");
        taken += 1;
    }
    w.c.audit().unwrap();
}

#[test]
fn a_run_ends_after_its_last_boss() {
    let (mut w, p) = runner();
    let foe = Foe { stage: 300, odds: 60, prize: 1 };
    force(&mut w, k_run(&p.addr), &Run { won: vec![foe; MAX_RUN], ..Default::default() });
    w.c.audit().unwrap();
    assert!(err(step(&mut w, &p, RunStep::Fight)).contains("no boss is waiting"));
    step(&mut w, &p, RunStep::Take).unwrap();
    w.settle();
    assert_eq!(w.acc(&p).unwrap().has(TICKET), MAX_RUN as u64);

    // What a snapshot must not get away with.
    for bad in [
        Run { won: vec![foe; MAX_RUN + 1], ..Default::default() },
        Run { won: vec![foe; MAX_RUN], foe: Some(foe), ..Default::default() },
        Run { hunted: MAX_KEYS * KEY_HUNT + 1, ..Default::default() },
        Run { foe: Some(Foe { stage: 301, ..foe }), ..Default::default() },
        Run { foe: Some(Foe { odds: 95, ..foe }), ..Default::default() },
        Run { won: vec![Foe { prize: 200, ..foe }], ..Default::default() },
    ] {
        force(&mut w, k_run(&p.addr), &bad);
        assert!(w.c.audit().is_err(), "{bad:?}");
    }
}

#[test]
fn bosses_of_a_run_are_ones_the_guild_has_beaten() {
    for best in [2, 3, 50, 201, 202, MAX_STAGE] {
        let mut r = Rng::new(&[3; 32], best as u64);
        let foes: Vec<Foe> = (0..4000).map(|i| r.foe(best, i % MAX_RUN)).collect();
        let (low, high) = (foes.iter().map(|f| f.stage).min().unwrap(), foes.iter().map(|f| f.stage).max().unwrap());
        assert_eq!((low, high), ((best - 1).saturating_sub(199).max(1), best - 1));
        for n in RUN_PRIZES {
            let of = foes.iter().filter(|f| f.prize == n).count();
            assert!((850..1150).contains(&of), "prize {n}: {of} of 4000");
        }
        assert!(foes.iter().enumerate().all(|(i, f)| RUN_ODDS.contains(&(f.odds + RUN_TIRES * (i % MAX_RUN) as u8))));
    }
}
