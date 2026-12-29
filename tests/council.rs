//! Attacks on who may sign blocks. Driven below consensus, so several signers need no votes gathered.
use skyechain::chain::{audit, now_ms, Chain};
use skyechain::exec::*;
use skyechain::keys::{NodeKeys, Wallet};
use skyechain::rules::*;
use skyechain::state::{address, Addr, Read};
use skyechain::types::*;

struct Realm {
    _dir: tempfile::TempDir,
    c: Chain,
}
type Res = Result<(), &'static str>;

fn wallet(n: u8) -> Wallet {
    Wallet::from_seed([n; 32])
}
fn keys(n: u8) -> NodeKeys {
    NodeKeys::from_seed([n + 100; 32])
}
fn addr(n: u8) -> Addr {
    wallet(n).addr
}
fn yes(motion: Motion) -> Action {
    Action::Vote { motion, yes: true }
}

impl Realm {
    /// Player 0 founds an invitation-only realm; 1 to 9 are rich and registered.
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let founders = vec![Founder { addr: addr(0), name: "Founder".into(), gold: 5_000_000, stake: 900_000, keys: keys(0).public() }];
        let g = Genesis { name: "t".into(), time_ms: now_ms() - 400 * 86_400_000, founders, open: false };
        let mut r = Realm { c: Chain::create(dir.path(), &g, true).unwrap(), _dir: dir };
        for n in 1..10 {
            r.block(0, |e| {
                let tx = Tx::sign(&e.meta.chain, &wallet(n).key, 0, Action::Register { name: format!("player_{n}"), work: 0 });
                e.tx(&tx, false)
            })
            .unwrap();
            r.act(0, Action::Send { to: addr(n), gold: 100_000 }).unwrap();
        }
        r
    }
    fn block<T>(&mut self, secs: u64, f: impl FnOnce(&mut Exec<skyechain::chain::Disk>) -> T) -> T {
        let mut meta: Meta = self.c.state.get(K_META).unwrap();
        meta.height += 1;
        meta.time_ms += secs * 1000;
        let mut e = Exec::new(&self.c.state, meta);
        e.open();
        let r = f(&mut e);
        e.close(None);
        audit(&e.s).unwrap();
        let writes = std::mem::take(&mut e.s.writes);
        drop(e);
        self.c.force_state(writes);
        r
    }
    fn act(&mut self, n: u8, a: Action) -> Res {
        let w = wallet(n);
        let nonce = self.account(n).nonce;
        self.block(4, |e| e.tx(&Tx::sign(&e.meta.chain, &w.key, nonce, a), true))
    }
    fn bond(&mut self, n: u8, key: u8, gold: u64) -> Res {
        let chain = self.c.genesis.id();
        self.act(n, keys(key).bond(&chain, &addr(n), gold))
    }
    fn claim(&mut self, n: u8, secs: u64) {
        let (nonce, key) = (self.account(n).nonce, wallet(n).key);
        self.block(4, |e| e.tx(&Tx::sign(&e.meta.chain, &key, nonce, Action::Claim { secs, work: 0 }), false)).unwrap();
    }
    fn account(&self, n: u8) -> Account {
        self.c.account(&addr(n)).unwrap()
    }
    /// Everyone else stays away until they are jailed.
    fn only_online(&mut self, who: &[u8]) {
        self.blocks_signed_by(JAIL_AFTER + 1, who);
    }
    /// The newest signer is only counted from the second block, so they miss one fewer than `count`.
    fn blocks_signed_by(&mut self, count: u32, who: &[u8]) {
        let present: Vec<Addr> = who.iter().map(|n| address(&keys(*n).public().consensus)).collect();
        for _ in 0..count {
            self.block(4, |e| e.attendance(&present));
        }
    }
    /// Player `n` signs everything but lets a turn pass, this many separate times.
    fn skips(&mut self, n: u8, times: usize) {
        let all: Vec<Addr> = self.signers().iter().map(|n| address(&keys(*n).public().consensus)).collect();
        for _ in 0..times {
            self.block(4, |e| {
                e.attendance(&all);
                e.skipped(&addr(n));
            });
        }
    }
    /// Who signs the next block, and with how many votes.
    fn set(&self) -> Vec<(u8, u64)> {
        let set: Vec<Active> = self.c.state.get(K_SET).unwrap();
        let mut all: Vec<_> = set.iter().map(|a| ((0..10).find(|n| addr(*n) == a.owner).unwrap(), a.power)).collect();
        all.sort();
        all
    }
    fn signers(&self) -> Vec<u8> {
        self.set().iter().map(|s| s.0).collect()
    }
    /// The founder plus players up to `n - 1`, all seated.
    fn of(n: u8) -> Self {
        let mut r = Self::new();
        for i in 1..n {
            r.act(0, yes(Motion::Admit(addr(i)))).unwrap();
        }
        for i in 1..n {
            r.bond(i, i, MIN_STAKE).unwrap();
        }
        assert_eq!(r.signers(), (0..n).collect::<Vec<_>>());
        r
    }
}

#[test]
fn nobody_signs_without_an_invitation() {
    let mut r = Realm::new();
    assert_eq!(r.bond(1, 1, 90_000), Err("signing is by invitation"));
    assert_eq!(r.act(1, yes(Motion::Admit(addr(1)))), Err("only seated signers can vote"));
    assert_eq!(r.act(1, yes(Motion::Open)), Err("only seated signers can vote"));
    assert_eq!(r.act(0, yes(Motion::Admit([7; 20]))), Err("no such player"));
    r.act(0, yes(Motion::Admit(addr(1)))).unwrap();
    assert_eq!(r.act(0, yes(Motion::Admit(addr(1)))), Err("already invited"));
    // An invitation alone is no vote either: the deposit comes first.
    assert_eq!(r.act(1, yes(Motion::Open)), Err("only seated signers can vote"));
    assert_eq!(r.bond(1, 1, MIN_STAKE - 1), Err("stake is below the minimum"));
    assert_eq!(r.signers(), [0]);
}

/// An honest player leaves while another has just lost their connection. Three seats with two present
/// could never finish another block, so the absent one must sit out at the same moment.
#[test]
fn leaving_does_not_strand_the_others() {
    let mut r = Realm::of(4);
    r.blocks_signed_by(GONE_AFTER + 1, &[0, 1, 2]);
    assert_eq!(r.signers(), [0, 1, 2, 3], "not jailed yet");
    r.act(2, Action::Unbond(MIN_STAKE)).unwrap();
    assert_eq!(r.signers(), [0, 1]);
}

#[test]
fn voting_someone_out_does_not_strand_the_others() {
    let mut r = Realm::of(4);
    r.blocks_signed_by(GONE_AFTER + 1, &[0, 1, 2]);
    for i in 0..3 {
        r.act(i, yes(Motion::Remove(addr(2)))).unwrap();
    }
    assert_eq!(r.signers(), [0, 1]);
}

/// Three bad signers of ten may propose a few blocks running and leave honest signatures out. If that
/// counted as being away, one of them could unstake, bench those players and stop the realm.
#[test]
fn a_few_missing_signatures_do_not_bench_anyone() {
    let mut r = Realm::of(10);
    r.blocks_signed_by(GONE_AFTER - 1, &[3, 4, 5, 6, 7, 8, 9]);
    r.act(9, Action::Unbond(MIN_STAKE)).unwrap();
    assert_eq!(r.signers(), (0..9).collect::<Vec<_>>());
}

#[test]
fn seats_are_not_given_to_players_who_are_away() {
    let mut r = Realm::new();
    for i in 1..4 {
        r.act(0, yes(Motion::Admit(addr(i)))).unwrap();
    }
    r.bond(1, 1, MIN_STAKE).unwrap();
    r.bond(2, 2, MIN_STAKE).unwrap();
    for i in 1..3 {
        r.claim(i, MIN_HUNT);
    }
    r.block(300, |_| ());
    r.bond(3, 3, MIN_STAKE).unwrap();
    assert_eq!(r.signers(), [0], "players 1 and 2 were last seen five minutes ago");
    // Their games come back and hunt on. No one has to do anything for the seats to fill.
    for i in 1..4 {
        let now = r.c.state.get::<Meta>(K_META).unwrap().now();
        r.claim(i, now - r.account(i).hunt_from);
    }
    assert_eq!(r.signers(), [0, 1, 2, 3]);
}

#[test]
fn seats_fill_only_once_four_can_sit_down() {
    let mut r = Realm::new();
    for i in 1..5 {
        r.act(0, yes(Motion::Admit(addr(i)))).unwrap();
    }
    for i in 1..3 {
        r.bond(i, i, 50_000).unwrap();
        // One of two or three going dark would stop the realm, so the founder carries on alone.
        assert_eq!(r.signers(), [0]);
        assert_eq!(r.act(i, yes(Motion::Open)), Err("only seated signers can vote"));
    }
    r.bond(3, 3, MIN_STAKE).unwrap();
    // One vote each, whatever anyone staked.
    assert_eq!(r.set(), [(0, 1), (1, 1), (2, 1), (3, 1)]);
    r.bond(4, 4, 90_000).unwrap();
    assert_eq!(r.set().len(), 5);
    assert!(r.set().iter().all(|s| s.1 == 1));
}

#[test]
fn a_change_takes_more_than_two_thirds() {
    // Of six, four is exactly two thirds and must not be enough.
    let mut r = Realm::of(6);
    let m = Motion::Admit(addr(6));
    for i in 0..4 {
        r.act(i, yes(m)).unwrap();
        r.act(i, yes(m)).unwrap();
        assert!(!r.c.council().invited.contains(&addr(6)), "passed with {} of 6", i + 1);
    }
    assert_eq!(r.c.council().ballots[0].yes.len(), 4);
    // Votes can be taken back, and a dropped ballot starts from nothing.
    r.act(3, Action::Vote { motion: m, yes: false }).unwrap();
    r.act(4, yes(m)).unwrap();
    assert!(!r.c.council().invited.contains(&addr(6)));
    r.act(5, yes(m)).unwrap();
    assert!(r.c.council().invited.contains(&addr(6)) && r.c.council().ballots.is_empty());
    assert_eq!(r.act(0, Action::Vote { motion: m, yes: false }), Err("nobody proposed that"));
}

#[test]
fn a_removed_signer_is_out_for_good() {
    let mut r = Realm::of(5);
    let (out, new) = (Motion::Remove(addr(4)), Motion::Admit(addr(6)));
    r.act(4, yes(new)).unwrap();
    for i in 0..4 {
        assert_eq!(r.signers().len(), 5);
        r.act(i, yes(out)).unwrap();
    }
    assert_eq!(r.signers(), [0, 1, 2, 3]);
    assert!(r.c.council().ballots.is_empty(), "their open votes left with them");
    assert_eq!(r.act(4, yes(new)), Err("only seated signers can vote"));
    assert_eq!(r.bond(4, 4, MIN_STAKE), Err("signing is by invitation"));
    // The deposit is still theirs, after the usual wait.
    let before = r.account(4).gold;
    r.act(4, Action::Unbond(MIN_STAKE)).unwrap();
    r.block(UNBOND_SECONDS, |_| ());
    assert_eq!(r.account(4).gold, before - TX_FEE + MIN_STAKE);
}

#[test]
fn a_cheat_cannot_return_under_new_keys() {
    let mut r = Realm::of(5);
    r.block(4, |e| e.slash(&address(&keys(4).public().consensus))).unwrap();
    assert_eq!(r.signers(), [0, 1, 2, 3]);
    r.act(4, Action::Unbond(MIN_STAKE / 2)).unwrap();
    r.block(UNBOND_SECONDS, |_| ());
    assert_eq!(r.bond(4, 9, 50_000), Err("signing is by invitation"));
    assert_eq!(r.act(4, yes(Motion::Open)), Err("only seated signers can vote"));

    // A founder caught alone keeps the realm going only until someone invited is ready.
    let mut r = Realm::new();
    r.block(4, |e| e.slash(&address(&keys(0).public().consensus))).unwrap();
    assert_eq!(r.act(0, yes(Motion::Admit(addr(0)))), Err("you cannot invite yourself"));
    for i in 1..5 {
        r.act(0, yes(Motion::Admit(addr(i)))).unwrap();
    }
    r.bond(1, 1, MIN_STAKE).unwrap();
    assert_eq!(r.signers(), [1], "whoever turns up takes over from a cheat");
    r.act(0, Action::Unbond(450_000)).unwrap();
    r.block(UNBOND_SECONDS, |_| ());
    assert_eq!(r.bond(0, 9, 50_000), Err("signing is by invitation"));
}

#[test]
fn knocking_signers_offline_does_not_hand_over_the_vote() {
    let mut r = Realm::of(7);
    r.only_online(&[0, 1, 2, 3, 4]);
    assert_eq!(r.signers(), [0, 1, 2, 3, 4]);
    // Five are left, but it still takes five of seven, not four of five.
    for i in 0..4 {
        r.act(i, yes(Motion::Open)).unwrap();
    }
    assert!(!r.c.council().open);
    // The ones who were away keep their seat and come straight back.
    r.act(5, Action::Unjail).unwrap();
    assert_eq!(r.signers(), [0, 1, 2, 3, 4, 5]);
    r.act(5, yes(Motion::Open)).unwrap();
    assert!(r.c.council().open);
}

#[test]
fn the_realm_always_keeps_a_signer() {
    let mut r = Realm::new();
    assert_eq!(r.act(0, yes(Motion::Remove(addr(0)))), Err("the last signer cannot be removed"));
    assert!(r.c.council().ballots.is_empty(), "a refused motion leaves nothing behind");
    r.act(0, Action::Unbond(900_000)).unwrap();
    assert_eq!(r.signers(), [0]);
    r.act(0, yes(Motion::Admit(addr(1)))).unwrap();
}

#[test]
fn one_signer_cannot_flood_the_ballot() {
    let mut r = Realm::of(4);
    for i in 0..4 {
        r.act(1, yes(Motion::Remove(addr(i)))).unwrap();
    }
    for i in 4..10 {
        r.act(1, yes(Motion::Admit(addr(i)))).unwrap();
    }
    assert_eq!(r.act(1, yes(Motion::Open)), Err("take back one of your other votes first"));
    r.act(1, Action::Vote { motion: Motion::Remove(addr(0)), yes: false }).unwrap();
    r.act(1, yes(Motion::Open)).unwrap();
}

#[test]
fn opening_lets_anyone_stake_and_never_closes() {
    let mut r = Realm::of(4);
    for i in 0..3 {
        r.act(i, yes(Motion::Open)).unwrap();
    }
    r.bond(8, 8, 60_000).unwrap();
    assert_eq!(r.set(), [(0, 900_000), (1, 1000), (2, 1000), (8, 60_000)]);
    r.act(3, Action::Unjail).unwrap();
    assert_eq!(r.set().len(), 5);
    assert_eq!(r.act(0, yes(Motion::Remove(addr(8)))), Err("staking is open to everyone now"));
}

/// Someone voted out keeps their deposit in place and switches off. Counted by stake, they would
/// hold nearly every vote the moment staking opens, and no block could ever pass again.
#[test]
fn opening_does_not_count_the_absent() {
    let mut r = Realm::of(5);
    r.bond(4, 4, 90_000).unwrap();
    for i in 0..4 {
        r.act(i, yes(Motion::Remove(addr(4)))).unwrap();
    }
    r.act(0, Action::Unbond(899_000)).unwrap();
    for i in 0..3 {
        r.act(i, yes(Motion::Open)).unwrap();
    }
    assert_eq!(r.signers(), [0, 1, 2]);
}

#[test]
fn lost_signers_cannot_block_votes_forever() {
    let mut r = Realm::of(7);
    r.only_online(&[0, 1, 2, 3, 4]);
    r.only_online(&[0, 1, 2, 3]);
    let m = Motion::Admit(addr(8));
    for i in 0..4 {
        r.act(i, yes(m)).unwrap();
    }
    assert_eq!(r.c.council().ballots.len(), 1, "four of seven is not enough");
    // A block with its clock set far ahead does not count as waiting.
    r.block(30 * 86_400, |_| ());
    r.act(0, yes(m)).unwrap();
    assert!(!r.c.council().invited.contains(&addr(8)));
    r.block(4, |e| e.meta.height += SEAT_LAPSE);
    r.act(0, yes(m)).unwrap();
    assert!(r.c.council().invited.contains(&addr(8)) && r.c.council().seats.len() == 4);
    // Their invitation stands, so coming back takes no vote.
    r.act(6, Action::Unjail).unwrap();
    assert_eq!(r.signers(), [0, 1, 2, 3, 6]);
}

#[test]
fn those_who_sign_can_still_vote() {
    let mut r = Realm::of(4);
    r.only_online(&[0, 1, 2]);
    for i in 0..3 {
        r.act(i, Action::Unbond(r.c.validator(&addr(i)).unwrap().stake)).unwrap();
    }
    assert_eq!(r.signers(), [2]);
    r.act(2, yes(Motion::Admit(addr(6)))).unwrap();
}

/// Replacing a cheat must not become a way in, nor hand the chain to someone who is not there.
#[test]
fn waiting_players_do_not_inherit_the_realm() {
    let mut r = Realm::new();
    r.act(0, yes(Motion::Admit(addr(1)))).unwrap();
    r.bond(1, 1, MIN_STAKE).unwrap();
    // The founder unstakes one coin too many, which is no crime.
    r.act(0, Action::Unbond(900_000)).unwrap();
    r.bond(1, 1, 1).unwrap();
    assert_eq!(r.signers(), [0]);
    r.bond(0, 0, MIN_STAKE).unwrap();
    assert_eq!(r.act(1, yes(Motion::Remove(addr(0)))), Err("only seated signers can vote"));
    r.act(0, yes(Motion::Admit(addr(2)))).unwrap();

    r.block(4, |e| e.slash(&address(&keys(0).public().consensus))).unwrap();
    assert_eq!(r.signers(), [0], "player 1 may be switched off");
    r.bond(1, 1, 1).unwrap();
    assert_eq!(r.signers(), [1]);
}

#[test]
fn opening_does_not_trust_a_voter_who_has_gone_dark() {
    let mut r = Realm::of(4);
    r.act(0, yes(Motion::Open)).unwrap();
    let present: Vec<Addr> = (1..4).map(|n| address(&keys(n).public().consensus)).collect();
    for _ in 0..JAIL_AFTER - 3 {
        r.block(4, |e| e.attendance(&present));
    }
    assert_eq!(r.signers(), [0, 1, 2, 3], "not jailed yet");
    r.act(1, yes(Motion::Open)).unwrap();
    r.act(2, yes(Motion::Open)).unwrap();
    assert_eq!(r.signers(), [1, 2]);
}

/// Signers who leave a waiting player's claims out of their blocks only win until an honest one is picked.
#[test]
fn a_minority_cannot_keep_a_player_from_their_seat() {
    use skyechain::bft::{Height, ValidatorSet};
    let r = Realm::of(10);
    let mut set = ValidatorSet::new(&r.c.state.get::<Vec<Active>>(K_SET).unwrap(), [0; 32]);
    let bad: Vec<_> = (7..10).map(|n| address(&keys(n).public().consensus)).collect();
    let (mut run, mut longest) = (0, 0);
    for h in 0..1_000_000u64 {
        // Every block has its own seed, as the beacon does.
        set.seed[..8].copy_from_slice(&h.to_le_bytes());
        let p = set.proposer(Height(h), malachite::app::types::core::Round::new(0)).address.0;
        run = if bad.contains(&p) { run + 1 } else { 0 };
        longest = longest.max(run);
    }
    println!("longest run of blocks by 3 bad signers of 10: {longest}");
    assert!(longest < GONE_AFTER as u64);
    // They can also skip a turn when that makes one of them next. The chance of a run of n blocks then
    // follows from the chance of n - 1, tried again after each skip.
    let odds = (0..GONE_AFTER).fold(1.0, |x, _| 1.0 - 0.7 / (1.0 - 0.3 * (1.0 - x)));
    assert!(odds * 21_600.0 * 365.0 * 100.0 < 1.0, "more than once in 100 years");

    // Held back for that long, the claims still earn seats.
    let mut r = Realm::new();
    for i in 1..4 {
        r.act(0, yes(Motion::Admit(addr(i)))).unwrap();
    }
    for i in 1..3 {
        r.bond(i, i, MIN_STAKE).unwrap();
    }
    r.block(3600, |_| ());
    r.bond(3, 3, MIN_STAKE).unwrap();
    assert_eq!(r.signers(), [0]);
    let now = r.c.state.get::<Meta>(K_META).unwrap().now();
    let secs: Vec<u64> = (0..4).map(|i| now - r.account(i).hunt_from).collect();
    for _ in 0..GONE_AFTER {
        r.block(BLOCK_SECONDS, |_| ());
    }
    for i in 1..4 {
        r.claim(i, secs[i as usize]);
    }
    assert_eq!(r.signers(), [0, 1, 2, 3]);
}

#[test]
fn dodging_bad_luck_costs_the_seat() {
    let mut r = Realm::of(6);
    r.skips(3, MAX_SKIPS);
    assert_eq!(r.signers(), [0, 1, 2, 3, 4, 5]);
    r.skips(3, 1);
    assert_eq!(r.signers(), [0, 1, 2, 4, 5]);
    // Only a vote brings them back.
    assert_eq!(r.act(3, yes(Motion::Open)), Err("only seated signers can vote"));
    r.block(100, |_| ());
    let caught_up = |r: &Realm| r.c.meta.now() - r.account(3).hunt_from;
    let secs = caught_up(&r);
    r.claim(3, secs);
    assert_eq!(r.signers(), [0, 1, 2, 4, 5]);
    for n in [0, 1, 2, 4] {
        r.act(n, yes(Motion::Admit(addr(3)))).unwrap();
    }
    r.block(100, |_| ());
    let secs = caught_up(&r);
    r.claim(3, secs);
    assert_eq!(r.signers(), [0, 1, 2, 3, 4, 5]);
    r.skips(3, MAX_SKIPS);
    assert_eq!(r.signers(), [0, 1, 2, 3, 4, 5], "they start afresh");
}

#[test]
fn an_outage_or_an_old_skip_does_not_cost_the_seat() {
    let mut r = Realm::of(6);
    r.skips(3, MAX_SKIPS - 1);
    r.blocks_signed_by(1, &[0, 1, 2, 3, 4, 5]);
    for _ in 0..20 {
        // Away: every turn passes, and nothing is signed in between.
        r.blocks_signed_by(1, &[0, 1, 2, 4, 5]);
        r.block(4, |e| e.skipped(&addr(3)));
    }
    assert_eq!(r.c.validator(&addr(3)).unwrap().skips.len(), MAX_SKIPS);
    assert!(r.c.council().seats.contains(&addr(3)));
    // A day later the slate is clean.
    let mut meta: Meta = r.c.state.get(K_META).unwrap();
    meta.height += SKIP_WINDOW;
    r.c.force_state([(K_META.to_vec(), Some(borsh::to_vec(&meta).unwrap()))].into_iter().collect());
    r.skips(3, MAX_SKIPS);
    assert!(r.c.council().seats.contains(&addr(3)));
}

/// Someone who can knock honest signers offline must not be able to empty the table with it.
#[test]
fn forced_skips_cannot_empty_the_table() {
    let mut r = Realm::of(7);
    for n in 3..7 {
        r.skips(n, MAX_SKIPS + 2);
    }
    assert_eq!(r.signers().len(), 6, "one seat a day at most");
    let mut r = Realm::of(4);
    r.skips(3, 10);
    assert_eq!(r.signers(), [0, 1, 2, 3], "four is the least a realm needs");
}
