#!/usr/bin/env python3
"""Extract the JS8 LDPC(174,87) tables from a JS8Call checkout into JSON.

Usage:
    python3 -I tools/extract_ldpc_tables.py /path/to/js8call/JS8.cpp > tables/ldpc_174_87.json

The tables are numeric protocol data, needed so our encoder and decoder
produce and accept the same codewords as JS8Call. We copy only the numbers,
not any code. Each table goes through its own consistency check before it
is written out; see tools/js8ref.py for the full encode/check round trip.

Output (all indices 0-based):
  generator : 87 rows of 22 hex chars. Row i, read MSB-first, gives 87 bits
              (the 88th bit is unused); bit j set means message bit j goes
              into parity bit i.
  mn        : 174 rows of 3 check indices (the checks each codeword bit is in).
  nm        : 87 rows of 6 or 7 codeword-bit indices (the bits in each check).
"""
import json
import re
import sys


def block(src: str, start_pat: str) -> str:
    """Return the text of the brace-initialised table after start_pat."""
    i = src.index(start_pat)
    j = src.index("}};", i)
    return src[i:j]


def main(path: str) -> None:
    src = open(path, encoding="utf-8").read()

    gen = re.findall(r'"([0-9a-f]{22})"', block(src, "constexpr std::array<std::string_view, Rows> Data"))
    assert len(gen) == 87, len(gen)

    mn_txt = block(src, "std::array<std::array<int, BP_MAX_CHECKS>, N> Mn")
    mn = [[int(x) for x in t] for t in re.findall(r"\{\s*(\d+),\s*(\d+),\s*(\d+)\}", mn_txt)]
    assert len(mn) == 174, len(mn)

    nm_txt = block(src, "std::array<CheckNode, M> Nm")
    nm = []
    for count, body in re.findall(r"\{(\d+),\s*\{([^}]*)\}\}", nm_txt):
        vals = [int(x) for x in body.split(",")]
        nm.append(vals[: int(count)])
    assert len(nm) == 87, len(nm)

    # Mn and Nm must describe the same bipartite graph.
    edges_mn = {(c, b) for b, cs in enumerate(mn) for c in cs}
    edges_nm = {(c, b) for c, bs in enumerate(nm) for b in bs}
    assert edges_mn == edges_nm, "Mn and Nm disagree"
    assert len(edges_mn) == 174 * 3

    json.dump({"n": 174, "k": 87, "generator": gen, "mn": mn, "nm": nm}, sys.stdout, indent=1)
    sys.stdout.write("\n")


if __name__ == "__main__":
    main(sys.argv[1])
