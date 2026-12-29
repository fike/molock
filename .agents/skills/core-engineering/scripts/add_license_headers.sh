#!/bin/bash
# add_license_headers.sh
# Ensures all Rust source and test files have the project's SPDX Apache-2.0 header.

set -euo pipefail

SPDX_LINE_1="// SPDX-FileCopyrightText: 2026 Molock Team"
SPDX_LINE_2="// SPDX-License-Identifier: Apache-2.0"

echo "Checking SPDX Apache-2.0 headers in Rust files..."
echo "================================================="

while IFS= read -r -d '' file; do
    if grep -qE "SPDX-License-Identifier|Copyright|Licensed under" < <(head -n 5 "$file"); then
        echo "  ✓ $file"
        continue
    fi

    TEMP_FILE=$(mktemp)
    {
        echo "$SPDX_LINE_1"
        echo "$SPDX_LINE_2"
        echo ""
        cat "$file"
    } > "$TEMP_FILE"
    mv "$TEMP_FILE" "$file"
    echo "  + Added SPDX header to $file"
done < <(find src tests -name "*.rs" -type f -print0 2>/dev/null)

echo "Done."
