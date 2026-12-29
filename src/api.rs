//! Lets a block explorer read this node over HTTP. Off unless asked for.
//! It answers GET only, and works on a copy of the ledger taken in one short lock, so however
//! slow a visitor or a query is, consensus does not wait for it.
use std::net::{Ipv4Addr, SocketAddr, TcpListener};
use std::panic::AssertUnwindSafe;
use std::sync::Arc;
use std::time::{Duration, Instant};

use eyre::{Result, WrapErr};
use serde_json::{json, Value};

use crate::chain::{Blocks, Chain, Disk};
use crate::join::Timed;
use crate::state::Hash;
use crate::types::*;

mod http;
mod pages;
mod show;

pub const MAX_REQUEST: usize = 4096;
pub const MAX_VISITORS: usize = 8;
/// The most entries in one answer. A history answer also finishes the block it stopped in.
pub const MAX_PAGE: u64 = 50;
const PATIENCE: Duration = Duration::from_secs(5);
/// How much of the past one history request may look through.
pub const HISTORY_BLOCKS: u64 = 1000;
const HISTORY_BYTES: usize = 8 << 20;

/// `PORT` is this machine only; `IP:PORT` is whoever can reach that address.
pub fn parse_address(s: &str) -> Result<SocketAddr> {
    match s.parse::<u16>() {
        Ok(port) => Ok((Ipv4Addr::LOCALHOST, port).into()),
        Err(_) => s.parse().wrap_err("--api takes PORT or IP:PORT"),
    }
}

/// Everything one request may see. Holds no keys, and no way to send anything.
pub struct View {
    state: Disk,
    blocks: Blocks,
    meta: Meta,
    realm: String,
    root: Hash,
    waiting: usize,
    peers: usize,
    fault: bool,
    archive: bool,
}

impl View {
    pub fn new(c: &Chain, peers: usize, fault: bool, archive: bool) -> Result<Self> {
        let (state, blocks) = c.reader()?;
        let (meta, realm) = (c.meta.clone(), c.genesis.name.clone());
        Ok(View { state, blocks, meta, realm, root: c.root(), waiting: c.pool_len(), peers, fault, archive })
    }
}

/// Each thread serves one visitor at a time; more than that wait in the system's queue.
pub fn serve(l: TcpListener, view: impl Fn() -> Result<View> + Send + Sync + 'static) -> Result<()> {
    let ours = l.local_addr()?.ip().is_loopback();
    let shared = Arc::new((l, view));
    for _ in 0..MAX_VISITORS {
        let shared = shared.clone();
        std::thread::Builder::new().name("explorer".into()).spawn(move || loop {
            let Ok((s, _)) = shared.0.accept() else {
                std::thread::sleep(Duration::from_millis(100));
                continue;
            };
            let mut s = Timed(s, Instant::now() + PATIENCE);
            // Unreadable state panics. That must cost one answer, not the thread.
            let _ = std::panic::catch_unwind(AssertUnwindSafe(|| http::visit(&mut s, ours, &shared.1)));
        })?;
    }
    Ok(())
}

fn problem(why: &str) -> Value {
    json!({ "error": why })
}
type Refusal = (u16, &'static str);

/// Numbers given in the query. Anything unexpected is refused rather than ignored.
fn numbers<const N: usize>(query: &str, names: [&str; N]) -> Result<[Option<u64>; N], Refusal> {
    let mut out = [None; N];
    for part in query.split('&').filter(|p| !p.is_empty()) {
        let (name, value) = part.split_once('=').unwrap_or((part, ""));
        let i = names.iter().position(|n| *n == name).ok_or((400, "unknown option"))?;
        out[i] = Some(number(value).ok_or((400, "options are whole numbers"))?);
    }
    Ok(out)
}
fn number(s: &str) -> Option<u64> {
    s.parse().ok().filter(|_| s.bytes().all(|b| b.is_ascii_digit()))
}
fn page(limit: Option<u64>) -> usize {
    limit.unwrap_or(20).clamp(1, MAX_PAGE) as usize
}

fn route(v: &View, path: &str, query: &str) -> Result<(u16, Value), Refusal> {
    let missing = (404, "not found");
    let parts: Vec<&str> = path[1..].split('/').collect();
    let body = match parts[..] {
        ["status"] => {
            numbers(query, [])?;
            v.status()
        }
        ["blocks"] => {
            let [before, limit] = numbers(query, ["before", "limit"])?;
            v.latest(before, page(limit))
        }
        ["blocks", height] => {
            let [from] = numbers(query, ["from"])?;
            let height = number(height).ok_or((400, "a block is found by its height"))?;
            v.block(height, from.unwrap_or(0))
        }
        ["signers"] => {
            numbers(query, [])?;
            Ok(v.signers())
        }
        ["auctions"] => {
            let [after, limit] = numbers(query, ["after", "limit"])?;
            v.list("u/", after, page(limit), |a: &Auction| a.id, |a| v.auction(a))
        }
        ["offers"] => {
            let [after, limit] = numbers(query, ["after", "limit"])?;
            v.list("o/", after, page(limit), |o: &Offer| o.id, |o| v.offer(o))
        }
        ["players", who] => {
            numbers(query, [])?;
            Ok(v.player(&v.find(who).ok_or(missing)?))
        }
        ["players", who, list @ ("heroes" | "items")] => {
            let [from] = numbers(query, ["from"])?;
            let a = v.find(who).ok_or(missing)?;
            Ok(v.owned(if list == "heroes" { &a.heroes } else { &a.bag }, from.unwrap_or(0)))
        }
        ["players", who, "history"] => {
            let [before] = numbers(query, ["before"])?;
            v.history(&v.find(who).ok_or(missing)?.addr, before)
        }
        _ => return Err(missing),
    };
    match body {
        Ok(Value::Null) => Err(missing),
        Ok(b) => Ok((200, b)),
        Err(_) => Err((500, "cannot read the ledger")),
    }
}
