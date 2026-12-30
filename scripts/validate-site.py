#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Deterministic validator for the built Molock static portal (.site-dist)."""

import html.parser
import pathlib
import posixpath
import sys
import urllib.parse

REQUIRED_FILES = [
    "index.html",
    "404.html",
    ".nojekyll",
    ".well-known/security.txt",
    "assets/favicon.svg",
    "assets/fonts/bricolage-grotesque-latin.woff2",
    "assets/fonts/bricolage-grotesque-latin-ext.woff2",
    "assets/fonts/work-sans-latin.woff2",
    "assets/fonts/work-sans-latin-ext.woff2",
    "assets/fonts/jetbrains-mono-latin.woff2",
    "assets/fonts/jetbrains-mono-latin-ext.woff2",
    "styles/main.css",
    "scripts/main.js",
    "scripts/theme-init.js",
    "docs/index.html",
    "docs/tutorials/quickstart.html",
    "docs/tutorials/openapi-and-recording.html",
    "docs/how-to/mcp-and-agents.html",
    "docs/how-to/advanced-mocking.html",
    "docs/how-to/admin-api.html",
    "docs/how-to/observability.html",
    "docs/how-to/contributing.html",
    "docs/reference/configuration.html",
    "docs/reference/cli.html",
    "docs/reference/benchmarks.html",
    "docs/reference/releases.html",
    "docs/explanation/architecture.html",
    "docs/explanation/roadmap.html",
    "docs/security/threat-model.html",
    "docs/security/assurance-case.html",
    "docs/adr/index.html",
    "introduction.html",
    "getting-started.html",
    "configuration.html",
    "advanced-mocking.html",
    "admin-api.html",
    "mcp.html",
    "observability.html",
    "contributing.html",
    "releases.html",
]

REQUIRED_INDEX_SNIPPETS = [
    "<title>",
    'name="description"',
    'rel="canonical"',
    'property="og:title"',
    'property="og:description"',
    'property="og:url"',
    'name="color-scheme"',
]

BASE_PREFIX = "/molock/"


class LinkCollector(html.parser.HTMLParser):
    def __init__(self) -> None:
        super().__init__()
        self.refs: list[tuple[str, str]] = []

    def handle_starttag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
        attr_map = dict(attrs)
        if tag in ("a", "link") and attr_map.get("href"):
            self.refs.append((tag, attr_map["href"] or ""))
        if tag in ("script", "img") and attr_map.get("src"):
            self.refs.append((tag, attr_map["src"] or ""))


def resolve_target(dist_root: pathlib.Path, current_html: pathlib.Path, raw_ref: str) -> pathlib.Path | None:
    parsed = urllib.parse.urlsplit(raw_ref)
    if parsed.scheme or parsed.netloc:
        return None
    path_str = parsed.path
    if not path_str:
        return None

    # Skip template placeholders emitted in unused mdBook inline scripts
    if "{{" in path_str or "}}" in path_str:
        return None

    if path_str.startswith(BASE_PREFIX):
        rel = path_str[len(BASE_PREFIX) :]
        candidate = dist_root / rel
    elif path_str.startswith("/"):
        candidate = dist_root / path_str.lstrip("/")
    else:
        rel_dir = current_html.parent.relative_to(dist_root).as_posix()
        joined = posixpath.normpath(posixpath.join(rel_dir, path_str))
        if joined.startswith(".."):
            return dist_root / "__escaped_root__"
        candidate = dist_root / joined

    if candidate.is_dir():
        return candidate / "index.html"
    if path_str.endswith("/"):
        return candidate / "index.html"
    return candidate


def main() -> None:
    if len(sys.argv) != 2:
        raise SystemExit("Usage: validate-site.py <.site-dist>")
    dist_root = pathlib.Path(sys.argv[1]).resolve()
    errors: list[str] = []

    for rel in REQUIRED_FILES:
        if not (dist_root / rel).is_file():
            errors.append(f"Missing required artifact: {rel}")

    index_html = dist_root / "index.html"
    if index_html.is_file():
        content = index_html.read_text(encoding="utf-8")
        for snippet in REQUIRED_INDEX_SNIPPETS:
            if snippet not in content:
                errors.append(f"index.html missing required head/SEO snippet: {snippet}")

    checked_links = 0
    for html_file in sorted(dist_root.rglob("*.html")):
        if html_file.name == "toc.html":
            continue
        parser = LinkCollector()
        parser.feed(html_file.read_text(encoding="utf-8"))
        for tag, ref in parser.refs:
            # Skip canonical external or redirect links checked separately
            if tag == "link" and ref.startswith("http"):
                continue
            target = resolve_target(dist_root, html_file, ref)
            if target is None:
                continue
            checked_links += 1
            if not target.is_file():
                rel_src = html_file.relative_to(dist_root)
                errors.append(f"Broken {tag} reference in {rel_src}: '{ref}' -> {target}")

    if errors:
        for err in errors:
            print(f"ERROR: {err}", file=sys.stderr)
        raise SystemExit(1)

    print(
        f"validate-site: OK ({len(REQUIRED_FILES)} required files, {checked_links} internal links verified, 0 broken)."
    )


if __name__ == "__main__":
    main()
