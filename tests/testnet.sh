#!/bin/bash
# Starts a founder and N-1 joiners on this machine. Usage: tests/testnet.sh [N] ; logs in .testnet/
cd "$(dirname "$0")/.." || exit 1
n=${1:-4}; bin=target/release/skyechain-node
[ -x $bin ] || bin=../$bin # built as part of the game
rm -rf .testnet; mkdir .testnet
nohup $bin --dir .testnet/0 --port 27000 --local --new Founder --hunt Founder > .testnet/0.log 2>&1 &
sleep 12
code=$(grep -m1 '^join code' .testnet/0.log | cut -d' ' -f3)
for i in $(seq 1 $((n - 1))); do
  nohup $bin --dir .testnet/$i --port $((27000 + i * 10)) --local --join "127.0.0.1:27000#$code" --hunt hero_$i > .testnet/$i.log 2>&1 &
done
