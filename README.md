# Skyechain

The peer-to-peer ledger behind Skyechain Heroes, an idle pixel-art RPG without a game server. This repository holds the
rules, the consensus code and the node. The game window is a separate program that uses this code as a library.

It is open so that players and signers can read the rules they play by, build the node themselves and try to break it.

## How it works

```mermaid
flowchart LR
    A["You act in the game.<br/>Your node signs it."] --> B["A signer puts it<br/>into a block"]
    B --> C["More than 2/3 of the<br/>signers check and agree"]
    C --> D["It is final. Every node<br/>checks it again."]
```

**[See how it works, in pictures](docs/how-it-works.md):** hunting, luck, trading, signers and what stops a cheat. No technical knowledge needed.

## Run a node

    cargo build --release
    target/release/skyechain-node --dir FOLDER --join 'HOST#CODE' --hunt NAME

The join code is in the Realm tab of anyone already playing. `skyechain-node --help` lists every option.
`deploy/` has a container image, a compose file and Terraform for AWS. Start with `deploy/README.md`.

**One data folder, one node.** The folder holds your wallet, your signing key and the ledger. Two nodes started from copies of
it sign twice, and that burns half your stake.

## How it is secured

- **Blocks:** Tendermint consensus (the Malachite library), one block every 4 seconds, final once more than 2/3 of the
  signers sign it.
- **Signers are invited, one vote each.** Adding or removing one takes more than 2/3 of them, recorded on the chain. Each
  deposits 1000 gold and loses half for signing twice.
- **Every node checks everything:** it replays each block and compares the resulting state. An edited client or database
  only disagrees with everyone else.
- **Proof of work** (Argon2id) prices new accounts and hunted time. It does not pick blocks and does not secure consensus.
- **Luck** uses verifiable randomness fixed ten blocks (about 40 seconds) after you commit.
- **Rule changes** are voted on by the signers. A signer votes by running a version that knows the new rules. They start two days
  after more than 2/3 have voted, and nodes still on the old version stop there.

## What it cannot promise

- Malachite is alpha software, and neither it nor this code has had an outside security audit.
- Signers who control 1/3 of the votes can halt the realm; more than 2/3 can rewrite it. The founder signs alone until four
  signers are ready, and until then the realm is only as honest as its founder, who could also foresee loot rolls.
- The realm pauses while 1/3 or more of the signers are offline. Several nodes of one owner count as one.
- A node whose connections die on its side alone is not heard until the others give up on them too. It keeps
  connecting again, but a signer may be out of the set for a while and then asks to come back.
- Joining trusts the join code, not the host: get it from someone you trust. More than 1/3 of the signers it names could
  together show a newcomer a false state. With `--full-sync` every block after the first is checked.
- A block's proposer can skip its turn to dodge an unlucky roll. Repeat offenders lose their seat, which limits the cheat and does
  not end it.
- Malware on your PC can steal an unencrypted wallet.

## Tests

    cargo test --release                                                        # rules, attacks, random play
    cargo test --release --test network -- --ignored --nocapture --test-threads=1   # real nodes crashing and cheating
    tests/testnet.sh 4                                                          # a small realm on this machine

A security fix comes with a test that fails without it.

## Found a hole?

Please report it privately: **Security → Report a vulnerability** on this repository, not a public issue.

## License

[MIT](LICENSE-MIT) or [Apache 2.0](LICENSE-APACHE), whichever you prefer. Whatever you send in for this repository is under
both, unless you say otherwise. The game's art and window are not part of it.
