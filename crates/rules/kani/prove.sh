#!/bin/bash
# Runs inside the container (see run.ps1), with the repository mounted
# read-only at /src. Works on a copy of this crate and of the one
# it needs, so that Kani does not have to fetch the dependencies of the whole workspace.
#
#   prove.sh          prove the rules
#   prove.sh --demo   break one rule at a time in the copy and check that
#                     Kani notices each time
set -euo pipefail

mkdir -p /work/crates
cp -r /src/crates/rules /src/crates/ids /work/crates/
cp /src/Cargo.lock /work/
# The same workspace settings, with these crates as the only members.
sed '/^members = \[/,/^\]/c members = ["crates/rules", "crates/ids"]' /src/Cargo.toml > /work/Cargo.toml
cd /work/crates/rules

if [ "${1:-}" != "--demo" ]; then
    cargo kani --output-format terse
    exit
fi

machine=src/trade/machine.rs
cp "$machine" /tmp/original.rs

# break_rule <what> <line to replace> <replacement>
break_rule() {
    echo
    echo "=== broken on purpose: $1"
    cp /tmp/original.rs "$machine"
    if [ "$(grep -cF "$2" "$machine")" != 1 ]; then
        echo "cannot find the rule to break: $2"
        exit 1
    fi
    python3 - "$machine" "$2" "$3" <<'PY'
import sys
path, old, new = sys.argv[1:]
text = open(path).read()
open(path, "w").write(text.replace(old, new))
PY
    # Kani must have run and refuted something, not just failed to compile.
    cargo kani --output-format terse > /tmp/output 2>&1 && status=0 || status=$?
    grep -E "^Failed Checks|^VERIFICATION|^Checking harness|^Complete" /tmp/output || true
    if [ "$status" = 0 ] || ! grep -q "^Failed Checks" /tmp/output; then
        echo "NOT NOTICED"
        tail -20 /tmp/output
        exit 1
    fi
    echo "=== noticed"
}

break_rule "an offer change keeps the confirmations" \
    "self.confirmed = [false; 2];" ""
break_rule "a confirmation of an old version counts" \
    "if version != self.version {" "if false {"
break_rule "one confirmation is enough" \
    "if self.confirmed == [true; 2] {" "if self.confirmed != [false; 2] {"
break_rule "a completed trade is still open" \
    "self.status = TradeStatus::Completed;" ""
echo
echo "Kani noticed every broken rule."
