# Running a node for others

A node keeps the realm going without the game window. This folder has a container image, a compose file for any
machine with Docker, and Terraform for one node on AWS ECS. To run the program without Docker, see `../README.md`.

**One data folder, one node.** The folder holds your wallet, your signing key and the ledger. Two nodes started from copies
of it sign twice, and that burns half your stake.

## For a signer, on any machine with Docker

You need TCP ports 26656 and 26657 open to the internet, an address that does not change, and a clock set by NTP.
From this folder:

    cp env.example .env          # fill in: the join string, your guild name, a passphrase, the other signers
    docker compose up -d --build
    docker compose logs -f       # one line per block

Without the source, load an image someone you trust made for you (below), and leave out `--build`.

It registers your guild and hunts for gold. Once the others invite you and you have 1000 gold, it stakes by itself.
**List every other signer in `PEERS`.** A node behind a router or a cloud address cannot be found by the others on its own.
Without the list they are all joined only through one node, and the realm stops when that one does.

Back up the wallet once it runs, and keep the passphrase somewhere else:

    docker compose cp node:/data/wallet.key .

To update: get the new source or image, then `docker compose up -d --build`. Running a version with newer rules
counts as your vote for them. They start two days after more than 2/3 of the signers have voted; a node still on the old version stops then.

## Hand out an image

    docker buildx build --platform linux/amd64,linux/arm64 -f deploy/Dockerfile -t REGISTRY/skyechain-node:v1 --push .

Or as a file, for one kind of machine (`linux/amd64` for most servers). The other side runs `docker load -i skyechain-node.tar`:

    docker buildx build --platform linux/amd64 -f deploy/Dockerfile -t skyechain-node --output type=docker,dest=skyechain-node.tar .

Whoever builds the image decides what the signers run. Signers who build it themselves trust nobody for that.

## On AWS ECS

`aws/` makes its own network, one small Arm machine in its own ECS cluster, a disk for the node, a fixed address, daily
disk copies kept for a week, and logs kept for 30 days. It uses ECS on EC2 and not Fargate, because a disk can only be
attached to one machine at a time: ECS cannot run the node twice by accident.

Once per account, make a passphrase. Terraform never sees it. Keep a copy outside AWS:

    aws ssm put-parameter --name /skyechain/passphrase --type SecureString --value "$(openssl rand -hex 24)"

Copy `example.tfvars` to `node.tfvars` and `example.s3.tfbackend` to `node.s3.tfbackend`, fill them in, then in `aws/`:

    terraform init -backend-config=node.s3.tfbackend
    terraform plan -var-file=node.tfvars -out=node.plan      # read it
    terraform apply node.plan

The node starts once its image is there. From the project folder, with the address from `terraform output -raw repository`:

    aws ecr get-login-password | docker login --username AWS --password-stdin "${REPO%%/*}"
    docker buildx build --platform linux/arm64 --provenance=false -f deploy/Dockerfile -t "$REPO:v1" --push .

`terraform output logs` prints the command that shows the join code. Players join with `ADDRESS#CODE`.
While nobody else is connected, the log repeats `NoPeersSubscribedToTopic`. The node is fine as long as the height goes up.

| To | Do |
|---|---|
| Invite a signer | add `"--invite", "NAME"` to `options` and apply, then take it out again and apply |
| Link to the other signers | add `"--peer", "HOST"` to `options` for each |
| Update the node | push a new tag, set `image_tag`, apply |
| Let block explorers read it | set `explorer = true`; `terraform output explorer` gives the HTTPS address. CloudFront bills by the request, without a limit |
| Join another realm | set `folder` to a new name and change `options`; the old wallet and ledger stay on the disk |
| Update the machine | `terraform apply -var-file=... -replace=aws_instance.node` |

Each of these restarts the node. While the founder signs alone, the realm waits for it.

**Removing it.** Terraform refuses to delete the disk. Leave the signers first, copy the wallet, then take out `prevent_destroy`.

**Restoring a daily copy.** While other signers are running, a restored node catches up from them. A founder who signs alone
has nobody to catch up from: the restored realm forgets everything since the copy, and players who saw later blocks cannot
follow it. Never restore while the old node might still run.

**What it cannot promise.** Whoever can administer the AWS account can read the passphrase and copy the disk. Nodes of one
owner, or in one AWS region, count as one when you pick signers.
