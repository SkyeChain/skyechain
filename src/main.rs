//! Headless node: strengthens the network without the game window.
use std::net::TcpListener;
use std::sync::atomic::AtomicU32;
use std::time::Duration;

use eyre::{bail, Result, WrapErr};
use skyechain::chain::Chain;
use skyechain::join::{befriend, serve, Launch, DEFAULT_PORT};
use skyechain::keys::Wallet;
use skyechain::rules::TX_FEE;
use skyechain::types::{Action, Motion};
use skyechain::{hunt, node};

const HELP: &str = "skyechain-node [options]
  --dir PATH      data folder (default ./skyechain-data)
  --port N        peer-to-peer port; N+1 welcomes newcomers (default 26656)
  --new NAME      found a new network as NAME
  --test          with --new: a realm for testing, where new rules start a minute after the vote
  --join HOST#CODE
                  join the realm HOST[:PORT] belongs to. CODE is the join code its players see
  --peer HOST     stay connected to HOST[:PORT] too. Repeat it for every other signer, or the realm
                  stops when the one you joined through does
  --full-sync     with --join: verify every block since genesis (needs archive peers)
  --archive       keep every block forever
  --local         listen on this machine only
  --hunt NAME     register as NAME if needed, and hunt
  --stake GOLD    stake GOLD and become a validator once invited and affordable
  --invite NAME   vote to let NAME sign blocks
  --remove NAME   vote to take that away again
  --open-staking  vote to let anyone stake and sign, for good
  --api [IP:]PORT let the block explorer read this node over HTTP. Read-only, and this
                  machine only unless you give an IP
  --audit         check the saved ledger and exit";

#[tokio::main(worker_threads = 2)]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "warn,skyechain=info".into()))
        .init();
    let mut l = Launch {
        dir: "skyechain-data".into(),
        port: DEFAULT_PORT,
        new: None,
        test: false,
        join: None,
        full: false,
        local: false,
        archive: false,
        friends: vec![],
    };
    let (mut hunter, mut stake, mut audit, mut api) = (None, None, false, None);
    let mut votes: Vec<(String, Option<String>)> = vec![];
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        let mut value = || args.next().ok_or_else(|| eyre::eyre!("{a} needs a value"));
        match a.as_str() {
            "--dir" => l.dir = value()?.into(),
            "--port" => l.port = value()?.parse()?,
            "--new" => l.new = Some(value()?),
            "--test" => l.test = true,
            "--join" => l.join = Some(value()?),
            "--peer" => l.friends.push(value()?),
            "--full-sync" => l.full = true,
            "--archive" => l.archive = true,
            "--local" => l.local = true,
            "--hunt" => hunter = Some(value()?),
            "--stake" => stake = Some(value()?.parse::<u64>()?),
            "--invite" | "--remove" => votes.push((a.clone(), Some(value()?))),
            "--open-staking" => votes.push((a, None)),
            "--api" => api = Some(skyechain::api::parse_address(&value()?)?),
            "--audit" => audit = true,
            "--help" | "-h" => {
                println!("{HELP}");
                return Ok(());
            }
            _ => bail!("unknown option {a}\n{HELP}"),
        }
    }
    // A container's first process ignores these unless it asks for them. Stopping at any moment is safe.
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        let (mut term, mut int) = (signal(SignalKind::terminate())?, signal(SignalKind::interrupt())?);
        tokio::spawn(async move {
            tokio::select! { _ = term.recv() => {}, _ = int.recv() => {} }
            println!("stopping");
            std::process::exit(0);
        });
    }

    if audit {
        let c = Chain::open(&l.dir, true)?;
        c.audit()?;
        println!("height {} supply {} players {}: ledger is consistent", c.meta.height, c.meta.supply, c.meta.players);
        return Ok(());
    }

    l.friends.extend(l.join.clone());
    std::fs::create_dir_all(&l.dir)?;
    let wallet = Wallet::open(&l.wallet_path(), &std::env::var("SKYECHAIN_PASSPHRASE").unwrap_or_default())?;
    let (chain, keys, opt) = l.open(&wallet)?;
    println!("network {} as {}", hex::encode(&chain.meta.chain[..8]), hex::encode(wallet.addr));
    println!("join code {} (others join with YOUR-ADDRESS#CODE)", chain.join_code());
    let n = node::start(chain, keys, opt.clone()).await?;
    serve(n.clone(), wallet.clone(), &opt)?;
    tokio::spawn(befriend(n.clone(), l.friends));
    if let Some(at) = api {
        let (n, archive) = (n.clone(), opt.archive);
        let l = TcpListener::bind(at).wrap_err("cannot open the explorer port")?;
        println!("explorer data at http://{at}/");
        skyechain::api::serve(l, move || {
            let s = n.status();
            skyechain::api::View::new(&n.chain(), s.peers, s.fault.is_some(), archive)
        })?;
    }

    if hunter.is_some() || stake.is_some() || !votes.is_empty() || l.new.is_some() {
        let (n, w) = (n.clone(), wallet.clone());
        hunt::spawn(n.clone(), w.clone());
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_secs(3));
            if !n.synced() {
                continue;
            }
            for (kind, name) in votes.drain(..) {
                let who = name.as_ref().map(|n2| n.chain().find(n2).ok_or_else(|| eyre::eyre!("no player is called {n2}"))).transpose();
                let r = who.and_then(|who| {
                    let motion = match who {
                        Some(w) if kind == "--invite" => Motion::Admit(w),
                        Some(w) => Motion::Remove(w),
                        None => Motion::Open,
                    };
                    n.act(&w, Action::Vote { motion, yes: true })
                });
                match r {
                    Ok(()) => println!("voted: {kind} {}", name.unwrap_or_default()),
                    Err(e) => println!("vote failed: {kind} {}: {e:#}", name.unwrap_or_default()),
                }
            }
            let (account, wait) = {
                let c = n.chain();
                let council = c.council();
                let welcome = council.open || council.invited.contains(&w.addr);
                (c.pending_account(&w.addr), !welcome || c.validator(&w.addr).is_some())
            };
            let r = match (account, &hunter, stake) {
                (None, Some(name), _) => hunt::register(&n, &w, name, &AtomicU32::new(0)),
                (Some(a), _, Some(g)) if !wait && a.gold >= g + TX_FEE => {
                    let chain = n.chain().meta.chain;
                    n.act(&w, n.keys.bond(&chain, &w.addr, g))
                }
                _ => Ok(()),
            };
            if let Err(e) = r {
                tracing::warn!("{e:#}");
            }
        });
    }

    let mut last = u64::MAX;
    loop {
        tokio::time::sleep(Duration::from_secs(1)).await;
        let s = n.status();
        if s.stopped {
            bail!("the node stopped: {}", s.fault.unwrap_or_default());
        }
        let (h, players, vals, pool, root) = {
            let c = n.chain();
            (c.meta.height, c.meta.players, c.set.list.len(), c.pool_len(), c.root())
        };
        if h != last {
            last = h;
            println!("height {h} root {} players {players} validators {vals} peers {} waiting {pool}", hex::encode(&root[..6]), s.peers);
        }
    }
}
