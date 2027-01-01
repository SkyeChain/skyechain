//! Floods of fake sign-ups.
use std::time::{Duration, Instant};

use skyechain::chain::{now_ms, Chain};
use skyechain::keys::{NodeKeys, Wallet};
use skyechain::{rules::*, types::*};

#[test]
fn a_registration_flood_does_not_slow_the_ledger() {
    let dir = tempfile::tempdir().unwrap();
    let (w, k) = (Wallet::from_seed([1; 32]), NodeKeys::from_seed([9; 32]));
    let founders = vec![Founder { addr: w.addr, name: "Boss".into(), gold: 1000, stake: 1_000_000, keys: k.public() }];
    let g = Genesis { name: "t".into(), time_ms: now_ms() - 86_400_000, founders, open: true };
    let mut c = Chain::create(dir.path(), &g, true).unwrap();
    let id = c.meta.chain;
    let txs: Vec<Tx> = (0..26_000u64)
        .map(|i| {
            let mut seed = [3; 32];
            seed[..8].copy_from_slice(&i.to_be_bytes());
            Tx::sign(&id, &Wallet::from_seed(seed).key, 0, Action::Register { name: format!("bot_{i}"), work: 0 })
        })
        .collect();
    let mut run = |from: usize, to: usize| {
        let t = Instant::now();
        for tx in &txs[from..to] {
            let _ = c.submit(tx.clone(), false);
        }
        t.elapsed()
    };
    run(0, 2000);
    // The best of four: a pause on a busy computer hits one stretch, a real slowdown hits them all.
    let times: Vec<Duration> = (1..13).map(|i| run(i * 2000, i * 2000 + 2000)).collect();
    let (early, late) = (*times[..4].iter().min().unwrap(), *times[8..].iter().min().unwrap());
    // Under 15 ms, chance decides more than the limiter does.
    assert!(late < early.max(Duration::from_millis(15)) * 3, "limiter slows down under a flood: {early:?} then {late:?} for 2000");
    // Nor may it cost a signature check each. This one is broken, and nobody should have looked.
    let mut last = txs[0].clone();
    last.sig = [0; 64];
    let e = (0..1000).map(|_| c.submit(last.clone(), false).unwrap_err().to_string()).last().unwrap();
    assert!(e.contains("busy"), "still checking signatures: {e}");
}

#[test]
fn a_flood_of_strangers_cannot_keep_a_guest_out() {
    let dir = tempfile::tempdir().unwrap();
    let (host, k) = (Wallet::from_seed([1; 32]), NodeKeys::from_seed([9; 32]));
    let founders = vec![Founder { addr: host.addr, name: "Boss".into(), gold: 1000, stake: 1_000_000, keys: k.public() }];
    let g = Genesis { name: "t".into(), time_ms: now_ms() - 86_400_000, founders, open: true };
    let mut c = Chain::create(dir.path(), &g, true).unwrap();
    let id = c.meta.chain;
    let wallet = |n: u32| Wallet::from_seed([n as u8 + 20; 32]);
    let join = |w: &Wallet, n: u32, work| Tx::sign(&id, &w.key, 0, Action::Register { name: format!("new_{n}"), work });
    // Strangers get one more try every 10 ms, so ask until the answer is no.
    let stuck = |c: &mut Chain, w: &Wallet, pass: Option<Pass>| {
        (0..1000).any(|_| c.receive(join(w, 0, 0), pass, false).unwrap_err().to_string().contains("busy"))
    };
    let (guest, work) = (wallet(1), Work::register(&id, &wallet(1).addr));
    let mut work = work;
    let honest = join(&guest, 1, (0..).find(|n| work.check(*n)).unwrap());

    // The word of nobody helps nobody, and neither does someone else's pass.
    let of = |by: &Wallet, w: &Wallet| Some(Pass::sign(&id, &by.key, &w.addr));
    assert!(stuck(&mut c, &wallet(0), None), "setup: strangers must be stuck");
    assert!(stuck(&mut c, &guest, of(&wallet(7), &guest)));
    assert!(c.receive(honest.clone(), of(&host, &wallet(7)), false).unwrap_err().to_string().contains("signature"));
    assert!(c.receive(honest, of(&host, &guest), false).unwrap(), "a guest must get in");

    // A host whose guests cheat soon vouches for nobody, so passes are no way around the limit.
    const BAD: &str = "bad proof of work";
    let mut tries = 0;
    while c.receive(join(&wallet(10 + tries), 10 + tries, 0), of(&host, &wallet(10 + tries)), false).unwrap_err().to_string() == BAD {
        tries += 1;
        assert!(tries < 100, "this host may vouch for any number of cheats");
        assert!(stuck(&mut c, &wallet(0), None));
    }
    assert!(tries >= 3, "one bad guest must not cost a host everything");
}
