#!/usr/bin/env python3
"""Post-process built mdBook HTML/JS output for accessibility, performance, and console cleanliness."""

import pathlib
import re
import shutil
import sys

UNLOAD_RE = re.compile(r"window\.onunload\s*=\s*function\s*\(\)\s*\{\s*\};?")
SIDEBAR_CLICK_RE = re.compile(
    r"(sidebarToggleButton\.addEventListener\('click',\s*\(\)\s*=>\s*\{.*?\n\s*if\s*\(!sidebarCheckbox\.checked\)\s*\{.*?\n\s*\}\n)(\s*\}\);)",
    re.DOTALL,
)
MENU_TITLE_RE = re.compile(r'<h1(\s+class="menu-title"[^>]*)>(.*?)</h1>', re.DOTALL)
SIDEBAR_TOGGLE_BLOCK_RE = re.compile(
    r'<label(\s+id="mdbook-sidebar-toggle"[^>]*?)\s+for="mdbook-sidebar-toggle-anchor"([^>]*)>(.*?)</label>',
    re.DOTALL,
)
MERMAID_SCRIPT_RE = re.compile(r'\s*<script\s+[^>]*src="[^"]*mermaid[^"]*\.js"[^>]*></script>')
HAS_MERMAID_BLOCK_RE = re.compile(r'class=["\'][^"\']*\bmermaid\b')
TABLE_WRAPPER_RE = re.compile(r'(<div\s+class="table-wrapper")(?![^>]*\btabindex=)([^>]*>)')
FONTS_CSS_RE = re.compile(r'\s*<link\s+rel="stylesheet"\s+href="[^"]*fonts/fonts[^"]*\.css"[^>]*>')


def postprocess_book(out_dir: pathlib.Path) -> None:
    if not out_dir.is_dir():
        raise SystemExit(f"Book output directory does not exist: {out_dir}")

    js_updated = 0
    for js_file in out_dir.rglob("book*.js"):
        original = js_file.read_text(encoding="utf-8")
        updated = UNLOAD_RE.sub(
            "/* unload listener omitted for Permissions-Policy and bfcache compatibility */",
            original,
        )
        if "sidebarToggleButton.tagName === 'BUTTON'" not in updated:
            updated = SIDEBAR_CLICK_RE.sub(
                r"\1        if (sidebarToggleButton.tagName === 'BUTTON') { sidebarCheckbox.click(); }\n\2",
                updated,
            )
        if updated != original:
            js_file.write_text(updated, encoding="utf-8")
            js_updated += 1

    html_updated = 0
    mermaid_stripped = 0
    for html_file in out_dir.rglob("*.html"):
        original = html_file.read_text(encoding="utf-8")
        updated = original

        # Convert <label id="mdbook-sidebar-toggle" for="..."> into a native <button type="button">
        updated = SIDEBAR_TOGGLE_BLOCK_RE.sub(
            r'<button\1 type="button"\2>\3</button>',
            updated,
        )

        # Avoid duplicate <h1> per page by turning top menu-title into <div>
        updated = MENU_TITLE_RE.sub(r"<div\1>\2</div>", updated)

        # Make horizontal-overflow table wrappers keyboard accessible
        updated = TABLE_WRAPPER_RE.sub(
            r'\1 tabindex="0" role="region" aria-label="Scrollable table"\2',
            updated,
        )

        # Strip unused Open Sans font stylesheet so system UI fonts render with zero blocking requests
        updated = FONTS_CSS_RE.sub("", updated)

        # Strip ~2.67 MB Mermaid scripts from pages that contain no Mermaid diagrams
        if not HAS_MERMAID_BLOCK_RE.search(updated):
            updated, removed = MERMAID_SCRIPT_RE.subn("", updated)
            if removed > 0:
                mermaid_stripped += 1

        if updated != original:
            html_file.write_text(updated, encoding="utf-8")
            html_updated += 1

    shutil.rmtree(out_dir / "fonts", ignore_errors=True)

    docs_book_root = pathlib.Path(__file__).resolve().parent.parent
    well_known_src = docs_book_root / ".well-known" / "security.txt"
    if well_known_src.is_file():
        well_known_dst = out_dir / ".well-known"
        well_known_dst.mkdir(parents=True, exist_ok=True)
        shutil.copy2(well_known_src, well_known_dst / "security.txt")

    print(
        f"postprocess_book: updated {js_updated} JS file(s), "
        f"{html_updated} HTML file(s), stripped Mermaid scripts from {mermaid_stripped} page(s)."
    )


def main() -> None:
    if len(sys.argv) != 2:
        raise SystemExit("Usage: postprocess_book.py <book-output-dir>")
    postprocess_book(pathlib.Path(sys.argv[1]))


if __name__ == "__main__":
    main()
