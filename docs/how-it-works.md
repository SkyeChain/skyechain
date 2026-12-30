# How Skyechain works

Skyechain Heroes is an idle RPG that sits in a strip above your taskbar. Your heroes fight while you work.

![Four heroes fighting monsters in the Verdant Vale](https://skyechain.github.io/art/game_battle0_0.png)

Most online games keep your heroes and gold in a company's database. This one has no such server. Every player's game holds
the same ledger, a shared notebook of who owns what, and checks every new page of it.

- [The big picture](#the-big-picture)
- [From a click to a permanent record](#from-a-click-to-a-permanent-record)
- [How a hunt pays out](#how-a-hunt-pays-out)
- [How luck stays fair](#how-luck-stays-fair)
- [Trading and auctions](#trading-and-auctions)
- [Where gold comes from and where it goes](#where-gold-comes-from-and-where-it-goes)
- [Who signs the blocks](#who-signs-the-blocks)
- [Joining for the first time](#joining-for-the-first-time)
- [What stops a cheat](#what-stops-a-cheat)
- [Words used here](#words-used-here)

## The big picture

```mermaid
flowchart TD
    S["<b>Signers</b><br/>Invited nodes.<br/>They agree on<br/>each block."]
    A["<b>Your PC</b><br/>Game, node and<br/>your copy of the ledger"]
    B["<b>Another player's PC</b><br/>Game, node and<br/>their copy of the ledger"]
    A <-->|"actions<br/>and blocks"| S
    B <-->|"actions<br/>and blocks"| S
    A <-->|"pass both along"| B
```

Everyone runs the same node and checks everything. **Signers** have one extra job: they agree on which page comes next.
A signer is a normal player who has been invited to do it.

## From a click to a permanent record

Say you press **Craft**.

```mermaid
sequenceDiagram
    actor You
    participant Node as Your node
    participant P as Signer whose turn it is
    participant S as The other signers
    participant All as Every player's node
    You->>Node: Press Craft
    Node->>Node: Sign the action with your wallet key
    Node->>P: Pass it along the network
    P->>P: Put waiting actions into a block
    P->>S: Propose the block
    S->>S: Replay every action and check the rules
    S->>P: Vote, in two rounds
    Note over P,S: Final once more than 2/3 have signed
    P->>All: The block and its signatures
    All->>All: Replay it and compare the result
    All-->>You: Your game shows what happened
```

A new block comes about every 4 seconds. Once final, it is not undone. If the signer whose turn it is stays silent, the turn passes
to the next one.

## How a hunt pays out

Your game never tells the network "I found a sword". It can only say "I have been hunting for a minute". The network works out
the rest.

```mermaid
flowchart TD
    A["Your party hunts<br/>about a minute"] --> B["Your PC solves a small puzzle<br/>(proof of work)"]
    B --> C["Your node sends a signed claim:<br/>this long, this puzzle answer"]
    C --> D{"Every node checks:<br/>time really passed?<br/>puzzle right?"}
    D -->|no| X["Refused"]
    D -->|yes| E["Kills, gold, experience and shards<br/>follow from your party's power"]
    E --> F["Loot is rolled<br/>10 blocks later"]
```

The puzzle makes it costly to run thousands of fake players. The game uses at most a quarter of one processor core for
it. The puzzle does **not** choose blocks or protect them. The signers do that.

## How luck stays fair

Loot, crafting, forging, summoning and boss fights all need luck. You commit first, and the dice are thrown afterwards.

```mermaid
flowchart LR
    A["Block 100<br/>You press Summon.<br/>The price is paid."] --> B["Blocks 101 to 109<br/>Each signer in turn<br/>stirs the shared dice"]
    B --> C["Block 110<br/>The dice decide<br/>who answers"]
    C --> D["Every node gets<br/>the same hero"]
```

Each block's signer adds a number that only their key can make and that anyone can check (a *verifiable random function*). They cannot
pick a nicer number. They can see it a moment early and skip their turn to dodge it, so signers who keep skipping
turns can lose their seat. This limits the trick and does not end it.

## Trading and auctions

Things on offer are held by the ledger itself, so neither side can run off with both halves of a trade.

**A direct trade**

```mermaid
sequenceDiagram
    actor A as Ana
    participant L as The ledger
    actor B as Ben
    A->>L: Offer: my sword for 500 gold
    Note over L: The sword is held
    alt Ben accepts
        B->>L: Accept, paying 500 gold
        L->>B: The sword
        L->>A: 500 gold
        Note over L: Both happen in one step, or neither does
    else Ana takes it back, or 24 hours pass
        L->>A: The sword comes back
    end
```

**An auction**

```mermaid
flowchart TD
    A["Seller lists an item, hero or crate<br/>for 5 minutes to 48 hours"] --> B["The ledger holds it"]
    B --> C{"Any bids?"}
    C -->|"none by the end"| D["It returns to the seller"]
    C -->|"a bid"| E["The bidder's gold is held.<br/>Whoever was outbid is<br/>refunded at once"]
    E -->|"a higher bid, by more than 5%"| E
    E -->|"time is up, or<br/>someone pays the buy-now price"| F["Item to the winner.<br/>95% of the gold to the seller,<br/>5% destroyed"]
```

A bid in the last minute gives everyone else another minute to answer.

## Where gold comes from and where it goes

Gold is game money. The rules create it and destroy it, and nobody can print it by hand.

```mermaid
flowchart LR
    H["Hunting"] --> G(("Gold in<br/>the realm"))
    V["Selling gear to the shop"] --> G
    N["New guild: 25 gold"] --> G
    R["Signer reward:<br/>2 gold a block"] --> G
    G --> S["Summoning"]
    G --> C["Crafting, forging,<br/>brewing, upgrades"]
    G --> T["5% of each auction sale"]
    G --> P["Half the deposit of a<br/>signer who signs twice"]
    S --> X["Destroyed"]
    C --> X
    T --> X
    P --> X
```

Most actions also cost 1 gold, which goes to the signer who made the block. Claiming a hunt is free. The founder of a new
realm starts with 500 gold and a signer's deposit.

## Who signs the blocks

```mermaid
stateDiagram-v2
    [*] --> Player
    Player --> Invited: more than 2/3 of the signers vote yes
    Invited --> Ready: deposits 1000 gold and keeps the game running
    Ready --> Signing: at least four signers are ready
    Signing --> Resting: misses 30 blocks in a row
    Resting --> Signing: comes back online
    Resting --> Player: away for 7 days, once a vote is held
    Signing --> Player: voted out, or skips too many turns
    Signing --> Punished: signs two different blocks for one turn
    Punished --> [*]: half the deposit is destroyed
```

Each signer has one vote, however much gold they own. The numbers matter:

| Share of the signers | What they can do |
|---|---|
| Fewer than 1/3 | Skip their own turns to dodge bad luck, but not stop or rewrite the realm |
| 1/3 or more, offline or refusing | Pause the realm |
| More than 2/3, working together | Approve blocks, and so rewrite the realm |

Several signers owned by one person count as one person. The more independent they are, the more the realm can be trusted.
A new realm is signed by its founder alone until four signers are ready.

## Joining for the first time

```mermaid
sequenceDiagram
    participant New as Your new game
    participant Host as Any node in the realm
    New->>Host: Hello, here is my join code
    Host->>New: The ledger as it is now, with the signers' signatures
    New->>New: Do the signatures match<br/>the signers named by the join code?
    New->>New: Does the ledger match<br/>what they signed?
    Note over New: Both must hold, or it refuses to join
    New->>New: Solve a puzzle to register a guild name
    New->>Host: From now on, check every block like everyone else
```

You do not have to trust the computer you connect to, but you do have to trust **the join code**. Get it from someone you trust or from the
official download.

## What stops a cheat

| Someone tries to | What happens |
|---|---|
| Edit their game to have more gold | Only their own copy changes. Every other node still has the true number. |
| Claim loot they never found | There is no such action. The network rolls the loot itself. |
| Claim more hunting time than has passed | Every node refuses the claim. |
| Spend your gold or take your heroes | They need your wallet key to sign for you. |
| Send the same action twice | Actions are numbered, and each number works once. |
| Slip a bad block in as a signer | The other nodes replay it, disagree and refuse it. |
| Sign two different blocks for one turn | The proof goes on the ledger, half their deposit is destroyed and they lose their seat. |

**This is not a promise that nothing can go wrong.** Neither this code nor its consensus library has had an outside security audit, and
malware on your own PC can steal a wallet without a passphrase. Read
[what it cannot promise](../README.md#what-it-cannot-promise).

## Words used here

| Word | Meaning |
|---|---|
| Ledger | The record of every guild, hero, item and coin. Each player has a copy. |
| Block | One page of the ledger: the actions of about 4 seconds. |
| Node | The part of the game that keeps and checks the ledger. |
| Signer | An invited player whose node votes on blocks. Also called a validator. |
| Wallet key | The secret that proves an action is yours. If you lose it, nobody can restore it. |
| Proof of work | A small puzzle that costs computer time. Here it only makes fake players expensive. |
| Realm | One world with its own ledger. |

The rules behind these pictures: [numbers](../src/rules.rs), [actions](../src/exec/apply.rs), [luck, auctions and offers](../src/exec/settle.rs),
[signers](../src/exec/council.rs), [joining](../src/join.rs).
