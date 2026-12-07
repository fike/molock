#!/bin/bash
# find_untested_functions.sh
# Identifies non-test functions in a Rust source file that do not appear in its test module or tests/.

set -euo pipefail

if [ $# -eq 0 ]; then
    echo "Usage: $0 <rust_source_file>"
    echo "Example: $0 src/telemetry/metrics.rs"
    exit 1
fi

FILE="$1"

if [ ! -f "$FILE" ]; then
    echo "Error: File '$FILE' not found"
    exit 1
fi

echo "=============================================="
echo "Analyzing: $FILE"
echo "=============================================="
echo ""

PROD_CODE=$(awk '/^#\[cfg\(test\)\]/{exit} {print}' "$FILE")
TEST_CODE=$(awk '/^#\[cfg\(test\)\]/{flag=1} flag{print}' "$FILE")

TOTAL_FUNCTIONS=$(printf '%s\n' "$PROD_CODE" | grep -cE '^\s*(pub(\([^)]*\))?\s+)?(async\s+)?(const\s+)?fn\s+[a-z_]' || true)
echo "Total non-test functions found: $TOTAL_FUNCTIONS"
echo ""
echo "Functions coverage scan (unit test module + tests/):"
echo "----------------------------------------------------------------"

LINE_NUMBER=0
while IFS= read -r line; do
    LINE_NUMBER=$((LINE_NUMBER + 1))

    if printf '%s\n' "$line" | grep -qE '^\s*(pub(\([^)]*\))?\s+)?(async\s+)?(const\s+)?fn\s+[a-z_]'; then
        FUNC_NAME=$(printf '%s\n' "$line" | sed -nE 's/.*fn[[:space:]]+([a-zA-Z_][a-zA-Z0-9_]*).*/\1/p')
        [ -z "$FUNC_NAME" ] && continue

        if printf '%s\n' "$TEST_CODE" | grep -qw "$FUNC_NAME" || { [ -d tests ] && grep -rqw "$FUNC_NAME" tests/; }; then
            echo "✓ line $LINE_NUMBER: $FUNC_NAME"
        else
            echo "✗ line $LINE_NUMBER: $FUNC_NAME (no test reference found)"
        fi
    fi
done <<< "$PROD_CODE"

echo ""
echo "Run 'make test-coverage' (minimum 80%) for line/branch verification."
