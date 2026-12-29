//! What the answers hold, and how much.
use super::*;

#[test]
fn page_limits_hold() {
    let w = World::new();
    let max = MAX_PAGE as usize;
    let top = 60;
    // One block carries more than a page of actions.
    let send = |from: usize| (from, Action::Send { to: wallet(2).addr, gold: 1 });
    w.block((0..16).map(|_| send(0)).chain((0..16).map(|_| send(1))).collect());
    (1..top).for_each(|_| w.block(vec![send(0)]));

    let len = |v: &Value, k: &str| v[k].as_array().unwrap().len();
    let huge = u64::MAX;
    let page = w.json(&format!("/blocks?limit={huge}"));
    assert_eq!((len(&page, "blocks"), &page["before"]), (max, &Value::from(top - max + 1)));
    let rest = w.json(&format!("/blocks?limit={huge}&before={}", page["before"]));
    assert_eq!((len(&rest, "blocks"), &rest["before"]), (top - max, &Value::Null));
    assert_eq!(len(&w.json("/blocks?limit=0"), "blocks"), 1);
    assert_eq!(len(&w.json("/blocks?before=0"), "blocks"), 0);

    let first = w.json("/players/hero_2/history");
    assert!(len(&first, "list") >= max && first["before"].is_u64());
    let rest = w.json(&format!("/players/hero_2/history?before={}", first["before"]));
    assert_eq!(len(&first, "list") + len(&rest, "list"), 32 + top - 1);
    assert_eq!(rest["before"], Value::Null);

    // Far more listings, items and actions than fit one answer.
    {
        let mut c = w.chain.lock().unwrap();
        let mut a = c.account(&wallet(1).addr).unwrap();
        let writes = {
            let mut o = Overlay::new(&c.state);
            a.bag = (1000..1170).collect();
            o.put(k_acc(&a.addr), &a);
            for id in 1..=170 {
                let u = Auction { id, asset: id, seller: a.addr, min: 1, buyout: 0, bid: 0, bidder: None, end: 1 };
                o.put(k_id("u/", id), &u);
            }
            o.writes
        };
        c.force_state(writes);
    }
    let (mut seen, mut after) = (vec![], Value::from(0));
    while after.is_u64() {
        let v = w.json(&format!("/auctions?limit=9999&after={after}"));
        assert!(len(&v, "list") <= max);
        seen.extend(v["list"].as_array().unwrap().iter().map(|a| a["id"].as_u64().unwrap()));
        after = v["after"].clone();
    }
    assert_eq!(seen, (1..=170).collect::<Vec<_>>());
    let v = w.json("/players/hero_1/items");
    assert_eq!((len(&v, "list"), &v["total"], &v["next"]), (max, &Value::from(170), &Value::from(max)));
    assert_eq!(len(&w.json(&format!("/players/hero_1/items?from={huge}")), "list"), 0);
    assert_eq!(len(&w.json(&format!("/blocks/1?from={huge}")), "list"), 0);
}

#[test]
fn a_full_block_is_paged() {
    let w = World::new();
    let send = |from: usize| (from, Action::Send { to: wallet((from + 1) % 4).addr, gold: 1 });
    w.block((0..64).map(|i| send(i % 4)).collect());
    let v = w.json("/blocks/1");
    assert_eq!((v["list"].as_array().unwrap().len(), &v["next"], &v["actions"]), (50, &Value::from(50), &Value::from(64)));
    let v = w.json("/blocks/1?from=50");
    assert_eq!((v["list"].as_array().unwrap().len(), &v["next"]), (14, &Value::Null));
}

#[test]
fn no_key_ever_appears() {
    let w = World::new();
    w.block(vec![
        (0, Action::Send { to: wallet(1).addr, gold: 5 }),
        (1, Action::Offer { to: None, give: vec![], give_gold: 7, want: vec![], want_gold: 1 }),
    ]);
    let network = w.chain.lock().unwrap().meta.chain;
    w.block(vec![(1, keys(1).bond(&network, &wallet(1).addr, 1000))]);
    let mut secrets: Vec<Vec<u8>> = vec![];
    for (n, seed) in SEEDS.into_iter().enumerate() {
        let k = keys(n);
        secrets.extend([seed.to_vec(), vec![40 + n as u8; 32], k.network.to_vec(), k.consensus.inner().to_bytes().to_vec()]);
        // Public, but nobody needs them to read the chain.
        secrets.extend([k.public().consensus.to_vec(), k.public().vrf.to_vec(), wallet(n).key.public_key().as_bytes().to_vec()]);
    }
    let paths = [
        "/status",
        "/blocks",
        "/blocks/1",
        "/blocks/2",
        "/signers",
        "/auctions",
        "/offers",
        "/players/hero_1",
        "/players/hero_1/heroes",
        "/players/hero_1/items",
        "/players/hero_1/history",
        "/wallet.key",
        "/node.key",
    ];
    for path in paths {
        let (_, body) = w.get(path);
        let lower = body.to_lowercase();
        for s in &secrets {
            assert!(!lower.contains(&hex(s)), "{path} shows a key");
            assert!(!body.contains(&format!("{s:?}").replace(' ', "")), "{path} shows a key as numbers");
        }
    }
    let v = w.json("/blocks/2");
    assert_eq!((&v["list"][0]["action"], &v["list"][0]["details"]), (&"Stake".into(), &serde_json::json!({ "gold": 1000 })));
}

#[test]
fn strange_names_come_back_encoded() {
    let w = World::new();
    // The rules only allow letters, digits and _, so this can only come from a broken ledger.
    let name = "<img src=x onerror=\"alert(1)\">\r\n\\\u{0}\u{2028}";
    {
        let mut c = w.chain.lock().unwrap();
        let mut a = c.account(&wallet(1).addr).unwrap();
        a.name = name.into();
        let writes = {
            let mut o = Overlay::new(&c.state);
            o.put(k_acc(&a.addr), &a);
            o.writes
        };
        c.force_state(writes);
    }
    let answer = w.raw(format!("GET /players/{} HTTP/1.1\r\nHost: localhost\r\n\r\n", hex(&wallet(1).addr)).as_bytes());
    let (head, body) = answer.split_once("\r\n\r\n").unwrap();
    assert!(head.contains("Content-Type: application/json\r\n") && head.contains("X-Content-Type-Options: nosniff"));
    assert!(body.contains("\\\"alert(1)\\\"") && !body.contains(['\r', '\n', '\0']));
    assert_eq!(serde_json::from_str::<Value>(body).unwrap()["name"], name);
}
