#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Post-process built Molock static portal (.site-dist) and emit legacy URL redirect stubs."""

import html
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
MENU_BAR_RE = re.compile(r'(<div\s+id="mdbook-menu-bar")(?![^>]*\brole=)([^>]*>)')
PRE_CODE_RE = re.compile(r'(<pre><code)(?![^>]*\btabindex=)')
MERMAID_GET_EL_RE = re.compile(r"(document\.getElementById\([^)]+\))\.addEventListener\(")
FONTS_CSS_RE = re.compile(r'\s*<link\s+rel="stylesheet"\s+href="[^"]*fonts/fonts[^"]*\.css"[^>]*>')

LEGACY_REDIRECTS = {
    "introduction.html": "./docs/explanation/architecture.html",
    "getting-started.html": "./docs/tutorials/quickstart.html",
    "configuration.html": "./docs/reference/configuration.html",
    "advanced-mocking.html": "./docs/how-to/advanced-mocking.html",
    "admin-api.html": "./docs/how-to/admin-api.html",
    "mcp.html": "./docs/how-to/mcp-and-agents.html",
    "observability.html": "./docs/how-to/observability.html",
    "contributing.html": "./docs/how-to/contributing.html",
    "releases.html": "./docs/reference/releases.html",
}


def postprocess_docs(docs_dir: pathlib.Path) -> tuple[int, int, int]:
    if not docs_dir.is_dir():
        raise SystemExit(f"Docs output directory does not exist: {docs_dir}")

    js_updated = 0
    for js_file in docs_dir.rglob("book*.js"):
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

    for js_file in docs_dir.rglob("mermaid-init*.js"):
        original = js_file.read_text(encoding="utf-8")
        updated = MERMAID_GET_EL_RE.sub(r"\1?.addEventListener(", original)
        if updated != original:
            js_file.write_text(updated, encoding="utf-8")
            js_updated += 1

    html_updated = 0
    mermaid_stripped = 0
    for html_file in docs_dir.rglob("*.html"):
        original = html_file.read_text(encoding="utf-8")
        updated = original

        updated = SIDEBAR_TOGGLE_BLOCK_RE.sub(
            r'<button\1 type="button"\2>\3</button>',
            updated,
        )
        updated = MENU_BAR_RE.sub(r'\1 role="banner"\2', updated)
        updated = MENU_TITLE_RE.sub(r"<div\1>\2</div>", updated)
        table_count = len(TABLE_WRAPPER_RE.findall(updated))
        if table_count == 1:
            updated = TABLE_WRAPPER_RE.sub(
                r'\1 tabindex="0" role="region" aria-label="Scrollable table"\2',
                updated,
            )
        elif table_count > 1:
            idx = 0

            def _label_table(match: re.Match[str]) -> str:
                nonlocal idx
                idx += 1
                return f'{match.group(1)} tabindex="0" role="region" aria-label="Scrollable table {idx}"{match.group(2)}'

            updated = TABLE_WRAPPER_RE.sub(_label_table, updated)
        updated = PRE_CODE_RE.sub(r'\1 tabindex="0"', updated)
        updated = FONTS_CSS_RE.sub("", updated)
        if html_file.name == "roadmap.html":
            updated = updated.replace('href="CHANGELOG.html"', 'href="../reference/releases.html"')
        elif html_file.name == "print.html":
            updated = updated.replace(
                'href="explanation/CHANGELOG.html"', 'href="reference/releases.html"'
            )
        # mdBook renders adr/README.md to adr/index.html while GitHub expects adr/README.md
        if 'href="adr/README.html"' in updated:
            updated = updated.replace('href="adr/README.html"', 'href="adr/index.html"')

        if not HAS_MERMAID_BLOCK_RE.search(updated):
            updated, removed = MERMAID_SCRIPT_RE.subn("", updated)
            if removed > 0:
                mermaid_stripped += 1

        if updated != original:
            html_file.write_text(updated, encoding="utf-8")
            html_updated += 1

    shutil.rmtree(docs_dir / "fonts", ignore_errors=True)
    return js_updated, html_updated, mermaid_stripped


def write_legacy_redirects(dist_dir: pathlib.Path) -> int:
    for old_name, target in LEGACY_REDIRECTS.items():
        safe_target = html.escape(target, quote=True)
        stub = f"""<!doctype html>
<!-- SPDX-License-Identifier: Apache-2.0 -->
<html lang="en">
<head>
  <meta charset="utf-8">
  <title>Redirecting — Molock Documentation</title>
  <meta http-equiv="refresh" content="0; url={safe_target}">
  <link rel="canonical" href="{safe_target}">
</head>
<body>
  <p>This page moved to <a href="{safe_target}">{safe_target}</a>.</p>
</body>
</html>
"""
        (dist_dir / old_name).write_text(stub, encoding="utf-8")
    return len(LEGACY_REDIRECTS)


def main() -> None:
    if len(sys.argv) != 2:
        raise SystemExit("Usage: postprocess-site.py <.site-dist>")
    dist_dir = pathlib.Path(sys.argv[1])
    js_u, html_u, m_s = postprocess_docs(dist_dir / "docs")
    redirects = write_legacy_redirects(dist_dir)
    print(
        f"postprocess-site: updated {js_u} JS file(s), {html_u} HTML file(s), "
        f"stripped Mermaid scripts from {m_s} page(s), wrote {redirects} legacy redirect(s)."
    )


if __name__ == "__main__":
    main()
