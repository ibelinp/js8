"""Write tables/jsc_words.bin: the JSC dictionary as Latin-1 words, each
terminated by a NUL byte, in index order. The Rust crate embeds this file;
it is derived from tables/jsc_map.json and must be regenerated if that
changes.

    python3 -I tools/gen_jsc_bin.py
"""
import json
import os

HERE = os.path.dirname(os.path.abspath(__file__))
TABLES = os.path.join(HERE, "..", "tables")

with open(os.path.join(TABLES, "jsc_map.json"), encoding="utf-8") as f:
    words = json.load(f)["words"]
assert len(words) == 262144
out = bytearray()
for w in words:
    b = w.encode("latin-1")
    assert b and b"\0" not in b
    out += b + b"\0"
with open(os.path.join(TABLES, "jsc_words.bin"), "wb") as f:
    f.write(out)
print(f"{len(words)} words, {len(out)} bytes")
