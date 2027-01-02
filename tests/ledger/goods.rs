//! Materials, consumables and crates.
use super::*;

const LESSER_MIGHT: u8 = CONSUMABLE;
const MIGHT: u8 = CONSUMABLE + 1;
const TOME: u8 = CONSUMABLE + 12;
const DRAUGHT: u8 = CONSUMABLE + 15;
const ROUGH_WHETSTONE: u8 = CONSUMABLE + 18;
const HOLLOW_RUNE: u8 = CONSUMABLE + 22;
const SALTS: u8 = CONSUMABLE + 26;
const GOLDEN_SCROLL: u8 = CONSUMABLE + 29;

/// Give a player exactly this much of some goods, whatever a hunt has already found.
fn grant(w: &mut World, p: &Wallet, goods: &[(u8, u64)]) {
    let mut a = w.acc(p).unwrap();
    a.goods.extend(goods.iter().copied());
    w.c.force_state([(k_acc(&p.addr), Some(borsh::to_vec(&a).unwrap()))].into());
}
fn has(w: &World, p: &Wallet, good: u8) -> u64 {
    w.acc(p).unwrap().has(good)
}
fn use_on(good: u8, on: u64) -> Action {
    Action::Use { good, on }
}

#[test]
fn brewing_takes_the_recipe_and_nothing_else() {
    let mut w = World::new();
    let p = w.register(2);
    w.act(&wallet(1), Action::Send { to: p.addr, gold: 10_000 }).unwrap();
    grant(&mut w, &p, &[(material(0, 0), 25), (material(2, 0), 20)]);
    let (gold, supply) = (w.gold(&p), w.c.meta.supply);
    w.act(&p, Action::Brew { good: LESSER_MIGHT, count: 2 }).unwrap();
    assert_eq!((has(&w, &p, LESSER_MIGHT), has(&w, &p, material(0, 0)), has(&w, &p, material(2, 0))), (2, 5, 0));
    assert_eq!((gold - w.gold(&p), w.c.meta.supply), (100 + TX_FEE, supply - 100 + PROPOSER_REWARD));

    assert!(w.act(&p, Action::Brew { good: LESSER_MIGHT, count: 1 }).is_err());
    for count in [0, 101, u64::MAX] {
        assert!(err(w.act(&p, Action::Brew { good: LESSER_MIGHT, count })).contains("hundred"));
    }
    for good in [0, material(3, 2), GOODS as u8, 255] {
        assert!(err(w.act(&p, Action::Brew { good, count: 1 })).contains("recipe"));
        assert!(err(w.act(&p, use_on(good, 0))).contains("cannot be used"));
    }
    w.c.audit().unwrap();
}

#[test]
fn a_tonic_works_for_the_hunting_it_lasts_and_no_longer() {
    let mut w = World::new();
    let p = w.register(2);
    grant(&mut w, &p, &[(LESSER_MIGHT, 60), (MIGHT, 1)]);
    // Heroes grow on the way, so each hunt is held against the power it started with.
    let hunt = |w: &mut World, secs, pct| {
        w.wait(secs);
        let before = w.acc(&p).unwrap();
        w.claim(&p, secs).unwrap();
        let found = w.acc(&p).unwrap().kills - before.kills;
        assert_eq!(found, kills(secs, before.hunt.power * pct / 100, 1));
    };
    w.act(&p, use_on(LESSER_MIGHT, 0)).unwrap();
    assert!(err(w.act(&p, use_on(MIGHT, 0))).contains("finish"));
    // Thirty minutes of ten percent, spread over an hour, is five.
    hunt(&mut w, 3600, 105);
    hunt(&mut w, 600, 100);
    w.act(&p, use_on(MIGHT, 0)).unwrap();
    hunt(&mut w, 600, 120);
    hunt(&mut w, 3000, 120);

    // One day in store at most. The hunts may have found another tonic.
    w.settle();
    let had = has(&w, &p, LESSER_MIGHT);
    for _ in 0..48 {
        w.act(&p, use_on(LESSER_MIGHT, 0)).unwrap();
    }
    assert!(err(w.act(&p, use_on(LESSER_MIGHT, 0))).contains("enough"));
    assert_eq!(has(&w, &p, LESSER_MIGHT), had - 48);
    w.c.audit().unwrap();
}

#[test]
fn consumables_help_only_what_is_yours() {
    let mut w = World::new();
    let (p, q) = (w.register(2), w.register(3));
    let bag = w.farm(&p, 5);
    let theirs = w.acc(&q).unwrap().heroes[0];
    let hero = w.acc(&p).unwrap().heroes[0];
    grant(&mut w, &p, &[(TOME, 2), (ROUGH_WHETSTONE, 20), (HOLLOW_RUNE, 2), (SALTS, 2), (DRAUGHT, 2), (GOLDEN_SCROLL, 1)]);
    grant(&mut w, &q, &[(ROUGH_WHETSTONE, 1), (HOLLOW_RUNE, 1)]);

    let xp = |w: &World| match w.c.asset(hero) {
        Some(Asset::Hero(h)) => h.xp,
        _ => panic!("no such hero"),
    };
    let before = xp(&w);
    w.act(&p, use_on(TOME, hero)).unwrap();
    assert_eq!(xp(&w), before + 2000);
    assert!(w.act(&p, use_on(TOME, theirs)).is_err());
    assert_eq!(has(&w, &p, TOME), 1, "a refused action takes nothing");

    let i = bag.iter().filter_map(|id| w.c.item(*id)).find(|i| i.rarity <= 1 && i.theme == 0).unwrap();
    assert!(err(w.act(&q, use_on(ROUGH_WHETSTONE, i.id))).contains("not yours"));
    assert!(err(w.act(&q, use_on(HOLLOW_RUNE, i.id))).contains("not yours"));
    for plus in 1..=MAX_PLUS {
        w.act(&p, use_on(ROUGH_WHETSTONE, i.id)).unwrap();
        assert_eq!(w.c.item(i.id).unwrap().plus, plus);
    }
    assert!(err(w.act(&p, use_on(ROUGH_WHETSTONE, i.id))).contains("further"));
    w.act(&p, use_on(HOLLOW_RUNE, i.id)).unwrap();
    assert_eq!(w.c.item(i.id).unwrap().theme, 1);
    assert!(err(w.act(&p, use_on(HOLLOW_RUNE, i.id))).contains("already"));

    // A draught is gone after one boss, and salts end the rest that follows.
    w.act(&p, use_on(DRAUGHT, 0)).unwrap();
    assert!(err(w.act(&p, use_on(DRAUGHT, 0))).contains("already"));
    assert!(err(w.act(&p, use_on(SALTS, 0))).contains("not tired"));
    w.act(&p, Action::Boss).unwrap();
    assert_eq!(w.acc(&p).unwrap().draught, 0);
    assert!(err(w.act(&p, Action::Boss)).contains("resting"));
    w.act(&p, use_on(SALTS, 0)).unwrap();
    w.act(&p, Action::Boss).unwrap();

    let old = w.acc(&p).unwrap().heroes;
    w.act(&p, use_on(GOLDEN_SCROLL, 0)).unwrap();
    w.settle();
    let new = *w.acc(&p).unwrap().heroes.last().unwrap();
    assert!(!old.contains(&new));
    assert!(matches!(w.c.asset(new), Some(Asset::Hero(h)) if h.rank >= 5));
    w.c.audit().unwrap();
}

#[test]
fn crates_carry_goods_through_the_market() {
    let mut w = World::new();
    let (p, q) = (w.register(2), w.register(3));
    let coal = material(2, 0);
    grant(&mut w, &p, &[(coal, 50), (TICKET, 3)]);
    for (good, count) in [(coal, 51), (coal, 0), (material(9, 0), 1), (255, 1)] {
        assert!(w.act(&p, Action::Pack { good, count }).is_err());
    }
    w.act(&p, Action::Pack { good: coal, count: 40 }).unwrap();
    w.act(&p, Action::Pack { good: TICKET, count: 3 }).unwrap();
    let bag = w.acc(&p).unwrap().bag;
    let (coals, tickets) = (bag[bag.len() - 2], bag[bag.len() - 1]);
    assert_eq!((has(&w, &p, coal), has(&w, &p, TICKET)), (10, 0));
    w.c.audit().unwrap();

    // It is a crate, whatever an action takes it for.
    let hero = w.acc(&p).unwrap().heroes[0];
    let as_item = [
        Action::Equip { hero, item: coals },
        Action::Sell(vec![coals]),
        Action::Salvage(vec![coals]),
        Action::Upgrade(coals),
        Action::Sacrifice { hero, food: vec![coals] },
        use_on(TOME, coals),
    ];
    for a in as_item {
        assert!(w.act(&p, a).is_err());
    }

    w.act(&p, Action::Auction { asset: coals, min: 1, buyout: 5, secs: 600 }).unwrap();
    assert!(err(w.act(&p, Action::Unpack(coals))).contains("not in your bag"));
    let id = w.c.auctions()[0].id;
    w.act(&q, Action::Bid { auction: id, gold: 5 }).unwrap();
    w.act(&p, Action::Offer { to: Some(q.addr), give: vec![tickets], give_gold: 0, want: vec![], want_gold: 1 }).unwrap();
    let id = w.c.offers()[0].id;
    w.act(&q, Action::Accept(id)).unwrap();
    assert!(err(w.act(&p, Action::Unpack(tickets))).contains("not in your bag"));
    w.act(&q, Action::Unpack(coals)).unwrap();
    w.act(&q, Action::Unpack(tickets)).unwrap();
    assert!(err(w.act(&q, Action::Unpack(tickets))).contains("not in your bag"));
    assert_eq!((has(&w, &q, coal), has(&w, &q, TICKET)), (40, 3));
    assert!(w.c.asset(coals).is_none());
    w.c.audit().unwrap();
}

/// Someone who has not updated must stop at the agreed block, not guess at rules they do not have.
#[test]
fn an_upgrade_starts_at_its_block_and_stops_old_programs() {
    let mut w = World::start(false);
    w.c.knows = FIRST_RULES;
    let vote = |rules| Action::Vote { motion: Motion::Upgrade(rules), yes: true };
    assert!(err(w.act(&wallet(2), vote(FIRST_RULES + 1))).contains("no such player"));
    for rules in [0, FIRST_RULES, FIRST_RULES + 2, u16::MAX] {
        assert!(err(w.act(&wallet(1), vote(rules))).contains("next rules"));
    }
    // Only a signer whose program has them asks for new rules, and only once.
    let me = wallet(1).addr;
    assert_eq!(w.c.upgrade_to_ask(&me), None);
    w.c.knows = FIRST_RULES + 1;
    assert_eq!((w.c.upgrade_to_ask(&me), w.c.upgrade_to_ask(&wallet(2).addr)), (Some(FIRST_RULES + 1), None));
    w.act(&wallet(1), vote(FIRST_RULES + 1)).unwrap();
    assert_eq!(w.c.upgrade_to_ask(&me), None);
    w.c.knows = FIRST_RULES;
    assert_eq!(w.c.meta.upgrade, Some((FIRST_RULES + 1, w.c.meta.height + UPGRADE_NOTICE)));
    assert!(err(w.act(&wallet(1), vote(FIRST_RULES + 1))).contains("next rules"));

    // Bring it closer than two days.
    let from = w.c.meta.height + 3;
    w.c.meta.upgrade = Some((FIRST_RULES + 1, from));
    w.c.force_state([(K_META.to_vec(), Some(borsh::to_vec(&w.c.meta).unwrap()))].into());
    w.wait(1);
    w.wait(1);
    assert_eq!((w.c.meta.height + 1, w.c.meta.rules), (from, FIRST_RULES));
    // An old program neither makes that block nor accepts it from others.
    assert!(w.c.build(0, &w.keys).is_err_and(|e| format!("{e:#}").contains("knows them up to")));
    w.c.knows = FIRST_RULES + 1;
    let b = w.draft(vec![]);
    let sb = w.sign(b);
    w.c.knows = FIRST_RULES;
    assert!(w.c.check(&sb, false).is_err_and(|e| format!("{e:#}").contains("knows them up to")));
    w.c.knows = FIRST_RULES + 1;
    w.finish(sb).unwrap();
    assert_eq!((w.c.meta.rules, w.c.meta.upgrade), (FIRST_RULES + 1, None));
}

/// A test realm changes its rules a minute after the vote. Only the name it was founded under makes it one.
#[test]
fn only_a_test_realm_gets_new_rules_quickly() {
    for (realm, notice) in [(TEST_REALM, TEST_NOTICE), ("Skyechain", UPGRADE_NOTICE)] {
        let mut w = World::named(realm, false);
        w.act(&wallet(1), Action::Vote { motion: Motion::Upgrade(FIRST_RULES + 1), yes: true }).unwrap();
        assert_eq!(w.c.meta.upgrade, Some((FIRST_RULES + 1, w.c.meta.height + notice)), "{realm}");
        w.c.audit().unwrap();
    }
}
