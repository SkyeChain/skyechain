//! Connections that die on one side only.
use std::net::{Shutdown, TcpListener, TcpStream};

use super::*;

/// Passes connections on to a node, and can lose them the way a home router does: one end is cut off while
/// the other still believes in it. Returns the ends left hanging.
fn relay(port: u16, to: u16) -> Arc<Mutex<Vec<[TcpStream; 2]>>> {
    let open: Arc<Mutex<Vec<[TcpStream; 2]>>> = Default::default();
    let (all, door) = (open.clone(), TcpListener::bind(("127.0.0.1", port)).unwrap());
    std::thread::spawn(move || {
        for near in door.incoming().map_while(Result::ok) {
            let Ok(far) = TcpStream::connect(("127.0.0.1", to)) else { continue };
            for (a, b) in [(&near, &far), (&far, &near)] {
                let (mut a, mut b) = (a.try_clone().unwrap(), b.try_clone().unwrap());
                std::thread::spawn(move || std::io::copy(&mut a, &mut b));
            }
            all.lock().unwrap().push([near, far]);
        }
    });
    open
}

/// It happened to a live signer: every connection timed out and was made again, but the others still held the
/// old ones and never said again what they listen to. It followed the chain for hours without being heard.
#[test]
#[ignore]
fn a_node_is_heard_again_after_its_connections_are_lost() {
    let base = ports(27900);
    let (_root, mut p) = network(base, 5);
    let me = p.pop().unwrap();
    let book = std::fs::read_to_string(me.dir.join("peers.txt")).unwrap();
    // Like a home router, nobody can call in.
    let mine = format!("/tcp/{}/", me.port);
    let mut peers: Vec<String> = book.lines().map(String::from).collect();
    let mut links = vec![];
    for (i, p) in p.iter_mut().enumerate() {
        let known = std::fs::read_to_string(p.dir.join("peers.txt")).unwrap();
        std::fs::write(p.dir.join("peers.txt"), known.lines().filter(|l| !l.contains(&mine)).collect::<Vec<_>>().join("\n")).unwrap();
        links.push(relay(base + 60 + i as u16, p.port));
        peers[i] = peers[i].replace(&format!("/tcp/{}/", p.port), &format!("/tcp/{}/", base + 60 + i as u16));
        p.start();
    }
    let rt = tokio::runtime::Runtime::new().unwrap();
    let opt = Options { dir: me.dir.clone(), port: me.port, peers, local: true, archive: true };
    let node = rt.block_on(node::start(Chain::open(&me.dir, true).unwrap(), keys(4), opt)).unwrap();
    let gold = || node.chain().account(&wallet(0).addr).unwrap().gold;
    let say = |secs: u64| {
        let (had, t) = (node.chain().account(&wallet(4).addr).unwrap().nonce, Instant::now());
        node.act(&wallet(4), Action::Send { to: wallet(0).addr, gold: 1 }).unwrap();
        let mut warned = false;
        while node.chain().account(&wallet(4).addr).unwrap().nonce == had {
            assert!(t.elapsed().as_secs() < secs, "not heard at height {} with {} peers", node.chain().meta.height, node.status().peers);
            warned |= node.status().unheard;
            std::thread::sleep(Duration::from_millis(200));
        }
        println!("heard after {} s, gold {}", t.elapsed().as_secs(), gold());
        warned
    };
    p[0].wait_for(3, 150);
    assert!(!say(60));
    let lost: Vec<[TcpStream; 2]> = links.iter().flat_map(|l| std::mem::take(&mut *l.lock().unwrap())).collect();
    println!("losing {} connections", lost.len());
    lost.iter().for_each(|[near, _]| near.shutdown(Shutdown::Both).unwrap());
    // The others give up on them a while later.
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(30));
        lost.iter().for_each(|[_, far]| far.shutdown(Shutdown::Both).unwrap());
    });
    std::thread::sleep(Duration::from_secs(10));
    assert!(say(120), "the player was not told");
    std::thread::sleep(Duration::from_secs(5));
    assert!(!say(60));
}
