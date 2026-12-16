#!/usr/bin/env python3
"""Convert the JSC dictionary (MIT, github.com/js8call/jsc) into JSON.

Usage:
    python3 -I tools/extract_jsc_dictionary.py /path/to/jsc/jsc_map.cpp > tables/jsc_map.json

jsc_map.cpp holds 262,144 entries {"word", size, index}. Output:

  {
    "words": [...],               # position == JSC index; Latin-1 text
    "size_overrides": {"81": 7}   # entries whose size field != len(word)
  }

The size field matters: JS8Call's compressor advances its input by `size`
characters, while its decompressor outputs the whole word. Two entries
disagree; we keep them as-is so we match JS8Call byte for byte.
"""
import json
import re
import sys

ENTRY = re.compile(r'^\s*\{"((?:[^"\\]|\\.)*)"\s*(?:/\*.*?\*/)?\s*,\s*(\d+),\s*(\d+)\}', re.M)


def unescape(s: str) -> str:
    # C escapes used by the table: \xNN, \n, \" and \\.
    def one(m: "re.Match[str]") -> str:
        e = m.group(1)
        if e.startswith("x"):
            return chr(int(e[1:], 16))
        return {"n": "\n"}.get(e, e)

    return re.sub(r"\\(x[0-9a-fA-F]{2}|.)", one, s)


def main(path: str) -> None:
    src = open(path, encoding="latin-1").read()
    words = [None] * 262144
    overrides = {}
    for m in ENTRY.finditer(src):
        word, size, index = unescape(m.group(1)), int(m.group(2)), int(m.group(3))
        assert words[index] is None, index
        words[index] = word
        if len(word) != size:
            overrides[str(index)] = size
    assert all(w is not None for w in words)
    json.dump({"words": words, "size_overrides": overrides}, sys.stdout,
              ensure_ascii=False, separators=(",", ":"))
    sys.stdout.write("\n")


if __name__ == "__main__":
    main(sys.argv[1])
