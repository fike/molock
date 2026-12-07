#!/bin/bash
# find_code_smells.sh
# Runs cargo clippy with pedantic, style, and nursery lints to identify areas for improvement.

set -euo pipefail

FILE="${1:-}"

if [ -n "$FILE" ]; then
    echo "Running pedantic clippy filtered to $FILE..."
    cargo clippy --all-targets --features otel --message-format=short -- \
        -W clippy::pedantic -W clippy::style -W clippy::nursery 2>&1 \
        | grep -F "$FILE" || true
else
    echo "Running pedantic clippy on the whole project..."
    cargo clippy --all-targets --features otel -- \
        -W clippy::pedantic -W clippy::style -W clippy::nursery
fi
