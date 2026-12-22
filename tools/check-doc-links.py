#!/usr/bin/env python3
"""Checks that links between Markdown files in this repository lead somewhere.

    python3 tools/check-doc-links.py

Every relative link has to name a file or folder in the repository, spelled with the
same upper and lower case, and every #anchor into a Markdown file has to match one of
its headings. Links to other sites are not opened, so this needs no network.

Prints "file:line: reason" for each broken link and exits with 1 if there are any.
"""

import html
import re
import subprocess
import sys
from pathlib import Path, PurePosixPath
from urllib.parse import unquote

ROOT = Path(__file__).resolve().parent.parent

FENCE = re.compile(r"^(?:[ \t]|>[ \t]?)*(?:[-*+][ \t]+|\d+[.)][ \t]+)?(`{3,}|~{3,})(.*)$")
COMMENT = re.compile(r"<!--.*?-->", re.S)
CODE = re.compile(r"(?<!`)(`+)(?!`)(.+?)(?<!`)\1(?!`)", re.S)
# The address in [text](address "title") and ![text](address).
INLINE = re.compile(
    r"""\]\(\s*(<[^<>\n]*>|(?:[^\s()\\]|\\.|\([^\s()]*\))*)(?:\s+(?:"[^"]*"|'[^']*'|\([^()]*\)))?\s*\)"""
)
DEFINITION = re.compile(r"^ {0,3}\[(?!\^)([^\]\n]+)\]:[ \t]*(<[^<>\n]*>|\S+)", re.M)
REFERENCE = re.compile(r"\[([^\[\]]+)\]\[([^\[\]]*)\]")
HTML_LINK = re.compile(r"""<(?:a|img)\b[^>]*?\s(?:href|src)\s*=\s*["']([^"']*)["']""", re.I)
HTML_ANCHOR = re.compile(r"""<[a-z][^>]*?\s(?:id|name)\s*=\s*["']([^"']+)["']""", re.I)
HEADING = re.compile(r"^ {0,3}#{1,6}[ \t]+(.*?)(?:[ \t]+#+)?[ \t]*$|^(?! {4})(\S.*)\n {0,3}(?:=+|-+)[ \t]*$", re.M)
OTHER_SITE = re.compile(r"^(?:[a-z][a-z0-9+.-]*:|//)", re.I)


def repository_files():
    """Tracked files, and new ones that git would add. Ignored files don't count."""
    listed = subprocess.run(
        ["git", "ls-files", "-z", "--cached", "--others", "--exclude-standard"],
        cwd=ROOT, check=True, stdout=subprocess.PIPE,
    ).stdout.decode("utf-8")
    return {name for name in listed.split("\0") if name and (ROOT / name).exists()}


def blank(match):
    """Hides text without moving what follows to another line."""
    return re.sub(r"[^\n]", " ", match.group(0))


def without_fences(text):
    """Drops fenced code blocks and comments, and keeps every line number."""
    lines, closing = [], None
    for line in text.split("\n"):
        fence = FENCE.match(line)
        if closing:
            if fence and fence.group(1).startswith(closing) and not fence.group(2).strip():
                closing = None
            lines.append("")
        elif fence and not (fence.group(1)[0] == "`" and "`" in fence.group(2)):
            closing = fence.group(1)
            lines.append("")
        else:
            lines.append(line)
    return COMMENT.sub(blank, "\n".join(lines))


def slug(heading):
    """The anchor that GitHub gives a heading."""
    text = re.sub(r"!?\[([^\]]*)\](?:\([^)]*\)|\[[^\]]*\])", r"\1", heading)
    text = re.sub(r"<[^<>]+>", "", text)
    text = re.sub(r"(?<!\w)(_{1,3})(\S(?:.*?\S)?)\1(?!\w)", r"\2", text)
    text = html.unescape(text).strip().lower()
    return re.sub(r"[^\w\- ]", "", text).replace(" ", "-")


def anchors(text):
    found, seen = set(), {}
    for match in HEADING.finditer(text):
        name = slug(match.group(1) if match.group(1) is not None else match.group(2))
        count = seen.get(name, 0)
        seen[name] = count + 1
        found.add(f"{name}-{count}" if count else name)
    found.update(HTML_ANCHOR.findall(text))
    return found


def links(text):
    """Yields each address in a page with its position, and undefined references."""
    text = CODE.sub(blank, text)
    defined = {match.group(1).strip().lower() for match in DEFINITION.finditer(text)}
    for pattern, group in ((INLINE, 1), (DEFINITION, 2), (HTML_LINK, 1)):
        for match in pattern.finditer(text):
            yield match.start(group), match.group(group).strip("<>"), None
    for match in REFERENCE.finditer(text):
        name = (match.group(2) or match.group(1)).strip().lower()
        if name not in defined:
            yield match.start(), match.group(0), "this reference is not defined on the page"


def resolve(page, path):
    """Where a link leads, from the repository root, or None when it leaves it."""
    parts = [] if path.startswith("/") else list(PurePosixPath(page).parent.parts)
    for part in path.split("/"):
        if part == "..":
            if not parts:
                return None
            parts.pop()
        elif part not in ("", "."):
            parts.append(part)
    return "/".join(parts)


def main():
    files = repository_files()
    folders = {""} | {str(parent) for name in files for parent in PurePosixPath(name).parents}
    pages = {}
    for name in sorted(files):
        if name.lower().endswith(".md"):
            text = (ROOT / name).read_bytes().decode("utf-8-sig").replace("\r\n", "\n")
            pages[name] = without_fences(text)
    known_anchors = {name: anchors(text) for name, text in pages.items()}

    checked, broken = 0, []
    for page, text in pages.items():
        for position, address, problem in links(text):
            if problem is None:
                if OTHER_SITE.match(address):
                    continue
                checked += 1
                path, _, anchor = address.partition("#")
                path = unquote(path.partition("?")[0])
                target = resolve(page, path) if path else page
                if not address:
                    problem = "the link is empty"
                elif target is None:
                    problem = "the link leaves the repository"
                elif target not in files and target not in folders:
                    problem = "there is no such file"
                elif anchor and target in pages and unquote(anchor) not in known_anchors[target]:
                    problem = f"{target} has no heading for this anchor"
            if problem:
                broken.append((page, text.count("\n", 0, position) + 1, address, problem))

    for page, line, address, problem in sorted(broken):
        print(f"{page}:{line}: {address}: {problem}")
    print(f"Checked {checked} links in {len(pages)} Markdown files: {len(broken)} broken.")
    return 1 if broken else 0


if __name__ == "__main__":
    sys.exit(main())
