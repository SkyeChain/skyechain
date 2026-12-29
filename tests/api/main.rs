//! The explorer's window into a node, over a real socket: read-only, bounded, and silent about keys.
use std::io::{Read as _, Write as _};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use malachite::app::types::core::{Context, NilOrVal, Round};
use serde_json::Value;
use skyechain::api::{self, View, MAX_PAGE, MAX_REQUEST, MAX_VISITORS};
use skyechain::bft::*;
use skyechain::chain::{now_ms, Chain};
use skyechain::exec::*;
use skyechain::keys::{NodeKeys, Wallet};
use skyechain::state::Overlay;
use skyechain::types::*;

mod answers;
mod requests;

const SEEDS: [[u8; 32]; 4] = [[11; 32], [12; 32], [13; 32], [14; 32]];

struct World {
    _dir: tempfile::TempDir,
    chain: Arc<Mutex<Chain>>,
    at: SocketAddr,
}

fn wallet(n: usize) -> Wallet {
    Wallet::from_seed(SEEDS[n])
}
fn keys(n: usize) -> NodeKeys {
    NodeKeys::from_seed([40 + n as u8; 32])
}

impl World {
    /// The first player signs every block; the others only play.
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let founder =
            |n: usize, stake| Founder { addr: wallet(n).addr, name: format!("hero_{n}"), gold: 100_000, stake, keys: keys(n).public() };
        let founders = vec![founder(0, 1_000_000), founder(1, 0), founder(2, 0), founder(3, 0)];
        let g = Genesis { name: "test".into(), time_ms: now_ms() - 60_000, founders, open: true };
        let chain = Arc::new(Mutex::new(Chain::create(dir.path(), &g, true).unwrap()));
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let at = l.local_addr().unwrap();
        let c = chain.clone();
        api::serve(l, move || View::new(&c.lock().unwrap(), 0, false, true)).unwrap();
        World { _dir: dir, chain, at }
    }
    fn block(&self, actions: Vec<(usize, Action)>) {
        let mut c = self.chain.lock().unwrap();
        for (n, a) in actions {
            let w = wallet(n);
            let nonce = c.pending_account(&w.addr).unwrap().nonce;
            let tx = Tx::sign(&c.meta.chain, &w.key, nonce, a);
            c.submit(tx, true).unwrap();
        }
        let sb = c.build(0, &keys(0)).unwrap();
        c.check(&sb, false).unwrap();
        c.save_draft(&sb).unwrap();
        let ring = Keyring { chain: c.meta.chain, key: keys(0).consensus.clone() };
        let id = sb.block.id();
        let vote =
            ring.signed_vote(Ctx.new_precommit(Height(sb.block.height), Round::new(0), NilOrVal::Val(id), ConsAddr(keys(0).address())));
        c.commit(id, Commit { round: Round::new(0), sigs: vec![(vote.message.address, vote.signature)] }).unwrap();
    }
    fn raw(&self, request: &[u8]) -> String {
        let mut s = TcpStream::connect(self.at).unwrap();
        s.write_all(request).unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        out
    }
    fn get(&self, target: &str) -> (u16, String) {
        split(&self.raw(format!("GET {target} HTTP/1.1\r\nHost: {}\r\n\r\n", self.at).as_bytes()))
    }
    fn json(&self, target: &str) -> Value {
        let (code, body) = self.get(target);
        assert_eq!(code, 200, "{target}: {body}");
        serde_json::from_str(&body).unwrap()
    }
}

fn split(answer: &str) -> (u16, String) {
    let (head, body) = answer.split_once("\r\n\r\n").unwrap_or_else(|| panic!("no answer: {answer:?}"));
    (head.split(' ').nth(1).unwrap().parse().unwrap(), body.into())
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|b| format!("{b:02x}")).collect()
}
