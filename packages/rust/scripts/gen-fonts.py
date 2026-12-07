#!/usr/bin/env python3
"""Generates `crates/opentui/src/fonts/generated.rs` from `crates/opentui/src/fonts/data/*.json`.

Usage: python3 scripts/gen-fonts.py [--check]

The JSON files are copies of Core's cfonts tables. `--check` regenerates in memory and exits 1 when the committed
file differs, without writing it.
"""

import json
import pathlib
import sys

CRATE = pathlib.Path(__file__).resolve().parents[1] / "crates" / "opentui"
RELATIVE = CRATE.parent.parent
DATA = CRATE / "src" / "fonts" / "data"
OUT = CRATE / "src" / "fonts" / "generated.rs"

KEYS = ["name", "version", "homepage", "colors", "lines", "buffer", "letterspace", "letterspace_size", "chars"]
GLYPH_COUNT = 57
WIDTH = 118

HEADER = """\
// @generated from packages/core/src/lib/fonts/*.json by packages/rust/scripts/gen-fonts.py. Do not edit.
// Regenerate with `python3 packages/rust/scripts/gen-fonts.py`."""


def literal(value: str) -> str:
    """A Rust string literal for `value`."""
    return json.dumps(value, ensure_ascii=False)


def rows(values: list[str], indent: str) -> str:
    """A Rust slice literal holding `values`, on one line when it fits and one entry per line otherwise."""
    joined = ", ".join(literal(value) for value in values)
    one_line = f"{indent}&[{joined}],"
    if len(one_line) <= WIDTH:
        return one_line
    body = "".join(f"{indent}    {literal(value)},\n" for value in values)
    return f"{indent}&[\n{body}{indent}],"


def load() -> dict[str, dict]:
    fonts = {}
    for path in sorted(DATA.glob("*.json")):
        font = json.loads(path.read_text(encoding="utf-8"))
        if list(font) != KEYS:
            raise SystemExit(f"{path}: unexpected keys {list(font)}")
        if font["name"] != path.stem:
            raise SystemExit(f"{path}: name {font['name']!r} does not match the file name")
        if len(font["chars"]) != GLYPH_COUNT:
            raise SystemExit(f"{path}: {len(font['chars'])} glyphs, expected {GLYPH_COUNT}")
        if len(font["buffer"]) != font["lines"] or len(font["letterspace"]) != font["lines"]:
            raise SystemExit(f"{path}: buffer and letterspace must be one row per line")
        fonts[font["name"]] = font

    if not fonts:
        raise SystemExit(f"{DATA}: no font data")

    order = next(iter(fonts.values()))["chars"]
    for name, font in fonts.items():
        if list(font["chars"]) != list(order):
            raise SystemExit(f"{name}: glyph keys differ from the shared order")
    return fonts


def render() -> str:
    fonts = load()
    order = next(iter(fonts.values()))["chars"]
    parts = [
        HEADER,
        "use super::FontData;",
        "/// The glyph keys, in the order every font's `chars` table uses.",
        "#[rustfmt::skip]",
        f"pub(crate) const GLYPH_ORDER: &str = {literal(''.join(order))};",
    ]

    for name, font in fonts.items():
        parts.append(f"/// The `{name}` font.")
        parts.append("#[rustfmt::skip]")
        parts.append(f"pub(crate) const {name.upper()}: FontData = FontData {{")
        parts.append(f"    name: {literal(name)},")
        parts.append(f"    lines: {font['lines']},")
        parts.append(f"    buffer: {rows(font['buffer'], '')}")
        parts.append(f"    letterspace: {rows(font['letterspace'], '')}")
        parts.append(f"    letterspace_size: {font['letterspace_size']},")
        parts.append(f"    colors: {font['colors']},")
        parts.append("    chars: &[")
        parts.extend(rows(lines, "        ") for lines in font["chars"].values())
        parts.append("    ],")
        parts.append("};")

    return "\n".join(parts) + "\n"


def main() -> int:
    text = render()
    try:
        current = OUT.read_text(encoding="utf-8")
    except FileNotFoundError:
        current = None

    if "--check" in sys.argv[1:]:
        if current == text:
            print(f"{OUT.relative_to(RELATIVE)} is up to date")
            return 0
        print(f"{OUT.relative_to(RELATIVE)} is stale; run python3 scripts/gen-fonts.py", file=sys.stderr)
        return 1

    OUT.write_text(text, encoding="utf-8")
    print(f"wrote {OUT.relative_to(RELATIVE)}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())