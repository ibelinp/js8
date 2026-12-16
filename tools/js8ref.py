#!/usr/bin/env python3
"""Executable reference for JS8_SPEC.md (MIT).

This is the spec written as Python, so the Rust crate has something to check
its answers against. It is written for clarity, not speed. Section numbers
(e.g. "§3.2") refer to JS8_SPEC.md.

    python3 -I tools/js8ref.py selftest          # run the internal checks
    python3 -I tools/js8ref.py vectors > tests/vectors.json
"""
from __future__ import annotations

import json
import math
import os
import random
import sys
import zlib

HERE = os.path.dirname(os.path.abspath(__file__))
TABLES = os.path.join(HERE, "..", "tables")

# ---------------------------------------------------------------------------
# §2  Submodes and physical layer
# ---------------------------------------------------------------------------

SAMPLE_RATE = 12000
NUM_SYMBOLS = 79

# name: (samples/symbol, period s, start delay ms, costas set)
SUBMODES = {
    "normal": (1920, 15, 500, "original"),
    "fast": (1200, 10, 200, "modified"),
    "turbo": (600, 6, 100, "modified"),
    "slow": (3840, 30, 500, "modified"),
    "ultra": (384, 4, 100, "modified"),  # defined but disabled in JS8Call
}

COSTAS = {
    "original": [[4, 2, 5, 6, 1, 3, 0]] * 3,
    "modified": [[0, 6, 2, 3, 5, 4, 1], [1, 5, 0, 2, 3, 6, 4], [2, 5, 0, 6, 4, 1, 3]],
}

# §3.1  12-character frame alphabet (6 bits per character)
ALPHABET64 = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz-+"

# §3.3  i3 "transmission type" bits sent alongside the 72-bit frame
I3_FIRST, I3_LAST, I3_DATA = 1, 2, 4


def crc12(data: bytes) -> int:
    """§3.2  Augmented CRC-12, poly 0xC06 (x^12 implicit), init 0, MSB-first,
    no reflection, then XOR 42."""
    reg = 0
    for byte in data:
        for k in range(7, -1, -1):
            top = reg & 0x800
            reg = ((reg << 1) | ((byte >> k) & 1)) & 0xFFF
            if top:
                reg ^= 0xC06
    return reg ^ 42


def frame_to_bits87(frame: str, i3: int) -> list[int]:
    """§3.2  12 chars + 3-bit i3 + CRC-12 -> 87 bits (MSB first)."""
    assert len(frame) == 12
    v = 0
    for ch in frame:
        v = (v << 6) | ALPHABET64.index(ch)
    v = (v << 3) | (i3 & 7)                      # 75 bits
    buf = (v << 13).to_bytes(11, "big")          # 75 bits + 13 zero bits = 88
    crc = crc12(buf)
    v87 = (v << 12) | crc
    return [(v87 >> (86 - i)) & 1 for i in range(87)]


def bits87_to_frame(bits: list[int]) -> tuple[str, int] | None:
    """Inverse of frame_to_bits87; None if the CRC fails."""
    v = 0
    for b in bits:
        v = (v << 1) | b
    crc_rx = v & 0xFFF
    v75 = v >> 12
    if crc12((v75 << 13).to_bytes(11, "big")) != crc_rx:
        return None
    i3 = v75 & 7
    v72 = v75 >> 3
    frame = "".join(ALPHABET64[(v72 >> (66 - 6 * i)) & 63] for i in range(12))
    return frame, i3


def load_ldpc() -> dict:
    with open(os.path.join(TABLES, "ldpc_174_87.json")) as f:
        t = json.load(f)
    gen = []
    for row in t["generator"]:
        val = int(row, 16)                       # 88 bits, last one unused
        gen.append([(val >> (87 - j)) & 1 for j in range(87)])
    t["gen_bits"] = gen
    return t


LDPC = load_ldpc()


def ldpc_encode(msg87: list[int]) -> list[int]:
    """§3.4  codeword = [87 parity bits][87 message bits]."""
    parity = [sum(g & m for g, m in zip(row, msg87)) & 1 for row in LDPC["gen_bits"]]
    return parity + list(msg87)


def syndrome_ok(cw: list[int]) -> bool:
    return all(sum(cw[b] for b in check) % 2 == 0 for check in LDPC["nm"])


def tones(frame: str, i3: int, costas: str = "original") -> list[int]:
    """§3.5  79 tones: S7 P29 S7 M29 S7. Plain binary, no Gray code."""
    cw = ldpc_encode(frame_to_bits87(frame, i3))
    sym = lambda bits, j: bits[3 * j] * 4 + bits[3 * j + 1] * 2 + bits[3 * j + 2]
    a, b, c = COSTAS[costas]
    parity, message = cw[:87], cw[87:]
    return (a + [sym(parity, j) for j in range(29)] + b
            + [sym(message, j) for j in range(29)] + c)


def modulate(tone_list: list[int], f0: float, submode: str = "normal",
             fs: int = SAMPLE_RATE) -> list[float]:
    """§3.6  Continuous-phase 8-FSK, no Gaussian shaping. f0 = tone 0."""
    nsps = SUBMODES[submode][0] * fs // SAMPLE_RATE
    spacing = SAMPLE_RATE / SUBMODES[submode][0]
    out, phi = [], 0.0
    for t in tone_list:
        dphi = 2 * math.pi * (f0 + t * spacing) / fs
        for _ in range(nsps):
            phi += dphi
            if phi > 2 * math.pi:
                phi -= 2 * math.pi
            out.append(math.sin(phi))
    return out


# ---------------------------------------------------------------------------
# §4  Frame payload layer (72 bits = 12 chars)
# ---------------------------------------------------------------------------

ALNUM = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ /@"      # §4.2
NBASECALL = 37 * 36 * 10 * 27 * 27 * 27              # 262,177,560
NBASEGRID = 180 * 180                                # 32,400
NUSERGRID = NBASEGRID + 10                           # 32,410
NMAXGRID = (1 << 15) - 1                             # 32,767

GROUPS = ["<....>", "@ALLCALL", "@JS8NET", "@DX/NA", "@DX/SA", "@DX/EU", "@DX/AS",
          "@DX/AF", "@DX/OC", "@DX/AN", "@REGION/1", "@REGION/2", "@REGION/3",
          "@GROUP/0", "@GROUP/1", "@GROUP/2", "@GROUP/3", "@GROUP/4", "@GROUP/5",
          "@GROUP/6", "@GROUP/7", "@GROUP/8", "@GROUP/9", "@COMMAND", "@CONTROL",
          "@NET", "@NTS", "@RESERVE/0", "@RESERVE/1", "@RESERVE/2", "@RESERVE/3",
          "@RESERVE/4", "@APRSIS", "@RAGCHEW", "@JS8", "@EMCOMM", "@ARES", "@MARS",
          "@AMRRON", "@RACES", "@RAYNET", "@RADAR", "@SKYWARN", "@CQ", "@HB", "@QSO",
          "@QSOPARTY", "@CONTEST", "@FIELDDAY", "@SOTA", "@IOTA", "@POTA", "@QRP", "@QRO"]
BASECALLS = {g: NBASECALL + 1 + i for i, g in enumerate(GROUPS)}

CQS = ["CQ CQ CQ", "CQ DX", "CQ QRP", "CQ CONTEST", "CQ FIELD", "CQ FD", "CQ CQ", "CQ"]

# §4.6  directed command codes; several spellings share a code.
DIRECTED_CMDS = {
    " SNR?": 0, "?": 0, " DIT DIT": 1, " NACK": 2, " HEARING?": 3, " GRID?": 4, ">": 5,
    " STATUS?": 6, " STATUS": 7, " HEARING": 8, " MSG": 9, " MSG TO:": 10, " QUERY": 11,
    " QUERY MSGS": 12, " QUERY MSGS?": 12, " QUERY CALL": 13, " ACK": 14, " GRID": 15,
    " INFO?": 16, " INFO": 17, " FB": 18, " HW CPY?": 19, " SK": 20, " RR": 21,
    " QSL?": 22, " QSL": 23, " CMD": 24, " SNR": 25, " NO": 26, " YES": 27, " 73": 28,
    " HEARTBEAT SNR": 29, " AGN?": 30, "  ": 31, " ": 31,
}
SNR_CMDS = {25, 29}
# Decoding a code picks the smallest spelling in string order (QMap::key).
CMD_NAME = {}
for _k, _v in sorted(DIRECTED_CMDS.items()):
    CMD_NAME.setdefault(_v, _k)


def bits_to_frame72(v: int) -> str:
    return "".join(ALPHABET64[(v >> (66 - 6 * i)) & 63] for i in range(12))


def frame72_to_bits(frame: str) -> int:
    v = 0
    for ch in frame:
        v = (v << 6) | ALPHABET64.index(ch)
    return v


def pack_callsign28(call: str) -> tuple[int, bool]:
    """§4.3  Standard callsign -> 28 bits (+ /P flag). 0 = cannot pack."""
    call = call.upper().strip()
    if call in BASECALLS:
        return BASECALLS[call], False
    portable = False
    if call.endswith("/P"):
        call, portable = call[:-2], True
    if call.startswith("3DA0"):
        call = "3D0" + call[4:]
    if call.startswith("3X") and len(call) > 2 and "A" <= call[2] <= "Z":
        call = "Q" + call[2:]
    if not 2 <= len(call) <= 6:
        return 0, portable
    # Align so the digit is in position 2: try the forms JS8Call tries, last match wins.
    forms = [call]
    n = len(call)
    if n == 2: forms.append(" " + call + "   ")
    if n == 3: forms += [" " + call + "  ", call + "   "]
    if n == 4: forms += [" " + call + " ", call + "  "]
    if n == 5: forms += [" " + call, call + " "]
    import re
    pat = re.compile(r"([0-9A-Z ])([0-9A-Z])([0-9])([A-Z ])([A-Z ])([A-Z ])")
    matched = None
    for f in forms:
        m = pat.search(f)
        if m:
            matched = m.group(0)
    if not matched:
        return 0, portable
    ix = ALNUM.index
    v = ix(matched[0])
    v = 36 * v + ix(matched[1])
    v = 10 * v + ix(matched[2])
    for c in matched[3:]:
        v = 27 * v + ix(c) - 10
    return v, portable


def unpack_callsign28(v: int, portable: bool) -> str:
    for g, code in BASECALLS.items():
        if code == v:
            return g
    w = [""] * 6
    for pos in (5, 4, 3):
        w[pos] = ALNUM[v % 27 + 10]; v //= 27
    w[2] = ALNUM[v % 10]; v //= 10
    w[1] = ALNUM[v % 36]; v //= 36
    w[0] = ALNUM[v]
    call = "".join(w)
    if call.startswith("3D0"):
        call = "3DA0" + call[3:]
    if call.startswith("Q") and "A" <= call[1] <= "Z":
        call = "3X" + call[1:]
    if portable:
        call = call.strip() + "/P"
    return call.strip()


# §4.4  radices of the 11 positions, most significant first
ALNUM50_RADIX = [39, 38, 38, 2, 38, 38, 38, 2, 38, 38, 38]


def pack_alnum50(value: str) -> int:
    import re
    w = re.sub(r"[^A-Z0-9 /@]", "", value)
    if len(w) > 3 and w[3] != "/":
        w = w[:3] + " " + w[3:]
    if len(w) > 7 and w[7] != "/":
        w = w[:7] + " " + w[7:]
    w = (w + " " * 11)[:11] if len(w) < 11 else w
    v = 0
    for pos, (ch, radix) in enumerate(zip(w, ALNUM50_RADIX)):
        d = int(ch == "/") if radix == 2 else ALNUM.index(ch)
        v = v * radix + d
    return v


def unpack_alnum50(v: int) -> str:
    out = []
    for radix in reversed(ALNUM50_RADIX):
        d = v % radix; v //= radix
        out.append(("/" if d else " ") if radix == 2 else ALNUM[d])
    return "".join(reversed(out)).replace(" ", "")


def pack_grid(grid: str) -> int:
    """§4.5  4-char Maidenhead -> 0..32399; anything shorter -> 32767."""
    g = grid.strip()
    if len(g) < 4:
        return NMAXGRID
    a, b = ord(g[0].upper()) - 65, ord(g[1].upper()) - 65
    n, m = ord(g[2]) - 48, ord(g[3]) - 48
    return (179 - 10 * a - n) * 180 + (10 * b + m)


def unpack_grid(v: int) -> str:
    if v > NBASEGRID:
        return ""
    lon_idx, lat = divmod(v, 180)
    t = 179 - lon_idx
    a, n = divmod(t, 10)
    b, m = divmod(lat, 10)
    return f"{chr(65 + a)}{chr(65 + b)}{n}{m}"


def format_snr(snr: int) -> str:
    if snr < -60 or snr > 60:
        return ""
    return f"{snr:+03d}"


def pack_num(num: str | None) -> int:
    if num is None or num.strip() == "":
        return 0
    return max(-30, min(int(num), 31)) + 31


# --- §4.7 heartbeat / §4.8 compound (shared layout) ----------------------

def pack_compound_frame(callsign: str, ftype: int, num16: int, bits3: int) -> str | None:
    """[3 type][50 alnum][11 = num>>5] + rem8 [(num & 31)][3 bits3]."""
    if ftype in (3, 4):
        return None
    c = pack_alnum50(callsign)
    if c == 0:
        return None
    v64 = (ftype << 61) | (c << 11) | ((num16 >> 5) & 0x7FF)
    rem8 = ((num16 & 31) << 3) | (bits3 & 7)
    return bits_to_frame72((v64 << 8) | rem8)


def unpack_compound_frame(frame: str):
    v = frame72_to_bits(frame)
    v64, rem8 = v >> 8, v & 0xFF
    ftype = v64 >> 61
    if ftype in (3, 4):            # directed, or data (bit pattern 100)
        return None
    call = unpack_alnum50((v64 >> 11) & ((1 << 50) - 1))
    num16 = (((v64 & 0x7FF) << 5) | (rem8 >> 3)) & 0xFFFF
    return ftype, call, num16, rem8 & 7


def pack_heartbeat(callsign: str, kind: str, grid: str | None) -> str:
    """kind: 'HB' or one of CQS. Frame type 000."""
    extra = pack_grid(grid) if grid and len(grid) == 4 else NMAXGRID
    if kind.startswith("CQ"):
        extra |= 1 << 15
        bits3 = CQS.index(kind)
    else:
        bits3 = 0
    return pack_compound_frame(callsign, 0, extra, bits3)


def unpack_heartbeat(frame: str) -> dict | None:
    r = unpack_compound_frame(frame)
    if not r or r[0] != 0:
        return None
    _, call, num, bits3 = r
    is_cq = bool(num & (1 << 15))
    grid = unpack_grid(num & 0x7FFF)
    text = f"{call}: " + (f"@ALLCALL {CQS[bits3]}" if is_cq else "@HB HEARTBEAT") + f" {grid} "
    return {"type": "heartbeat", "call": call, "cq": CQS[bits3] if is_cq else None,
            "grid": grid, "text": text}


def pack_cmd(cmd_code: int, inum: int) -> int:
    if cmd_code in SNR_CMDS:
        return (((1 << 1) | int(cmd_code == 29)) << 6) + (inum & 63)
    return cmd_code & 127


def unpack_cmd(v: int) -> tuple[int, int]:
    if v & 0x80:
        return (29 if v & 0x40 else 25), v & 63
    return v & 127, 0


def pack_compound(callsign: str, grid: str | None = None, cmd: str | None = None,
                  num: str | None = None) -> str:
    if cmd:
        extra = NUSERGRID + pack_cmd(DIRECTED_CMDS[cmd], pack_num(num))
        return pack_compound_frame(callsign, 2, extra, 0)
    extra = pack_grid(grid) if grid else NMAXGRID
    return pack_compound_frame(callsign, 1, extra, 0)


def unpack_compound(frame: str) -> dict | None:
    r = unpack_compound_frame(frame)
    if not r or r[0] not in (1, 2):
        return None
    ftype, call, extra, _ = r
    parts = []
    if extra <= NBASEGRID:
        parts.append(" " + unpack_grid(extra))
    elif NUSERGRID <= extra < NMAXGRID:
        code, n = unpack_cmd(extra - NUSERGRID)
        name = CMD_NAME.get(code, "")
        parts.append(name)
        if code in SNR_CMDS:
            parts.append(format_snr(n - 31))
    extra_txt = " ".join(parts)
    if ftype == 1:
        text = f"{call}: "
    else:
        text = f"{call}{extra_txt} "
    return {"type": "compound" if ftype == 1 else "compound_directed",
            "call": call, "extra": extra_txt, "text": text}


# --- §4.6 directed ------------------------------------------------------

def pack_directed(frm: str, to: str, cmd: str, num: str | None = None) -> str | None:
    pf_v, pf = pack_callsign28(frm)
    pt_v, pt = pack_callsign28(to)
    if pf_v == 0 or pt_v == 0:
        return None
    code = DIRECTED_CMDS[cmd]
    v64 = (3 << 61) | (pf_v << 33) | (pt_v << 5) | (code % 32)
    rem8 = (int(pf) << 7) | (int(pt) << 6) | pack_num(num)
    return bits_to_frame72((v64 << 8) | rem8)


def unpack_directed(frame: str) -> dict | None:
    v = frame72_to_bits(frame)
    v64, extra = v >> 8, v & 0xFF
    if v64 >> 61 != 3:
        return None
    frm = unpack_callsign28((v64 >> 33) & 0xFFFFFFF, bool(extra & 0x80))
    to = unpack_callsign28((v64 >> 5) & 0xFFFFFFF, bool(extra & 0x40))
    code = v64 & 31
    cmd = CMD_NAME.get(code, "")
    n = extra % 64
    parts = [frm, to, cmd]
    if n:
        parts.append(format_snr(n - 31) if code in SNR_CMDS else str(n - 31))
    if len(parts) in (3, 4):
        text = f"{parts[0]}: {parts[1]}" + " ".join(parts[2:]) + " "
    return {"type": "directed", "from": frm, "to": to, "cmd": cmd,
            "num": parts[3] if len(parts) == 4 else None, "text": text}


# --- §4.9 data frames: Huffman and JSC ----------------------------------

HUFF = {
    " ": "01", "E": "100", "T": "1101", "A": "0011", "O": "11111", "I": "11100",
    "N": "10111", "S": "10100", "H": "00011", "R": "00000", "D": "111011",
    "L": "110011", "C": "110001", "U": "101101", "M": "101011", "W": "001011",
    "F": "001001", "G": "000101", "Y": "000011", "P": "1111011", "B": "1111001",
    ".": "1110100", "V": "1100101", "K": "1100100", "-": "1100001", "+": "1100000",
    "?": "1011001", "!": "1011000", '"': "1010101", "X": "1010100", "0": "0010101",
    "J": "0010100", "1": "0010001", "Q": "0010000", "2": "0001001", "Z": "0001000",
    "3": "0000101", "5": "0000100", "4": "11110101", "9": "11110100", "8": "11110001",
    "6": "11110000", "7": "11101011", "/": "11101010",
}
HUFF_DEC = {v: k for k, v in HUFF.items()}


def _pad72(bits: str) -> str:
    """§4.9.1  pad: one 0, then 1s up to 72 bits."""
    pad = 72 - len(bits)
    return bits + ("0" + "1" * (pad - 1) if pad else "")


def _strip_pad(bits: str) -> str:
    return bits[: bits.rfind("0")]


def huff_pack(text: str, prefix: str) -> tuple[str, int]:
    if any(c.upper() not in HUFF for c in text):
        return "", 0
    bits, n = prefix, 0
    for c in text:
        code = HUFF.get(c)
        if code is None:          # lower case passes the check but has no code
            n += 1
            continue
        if len(bits) + len(code) < 72:
            bits += code; n += 1
        else:
            break
    return _pad72(bits), n


def huff_unpack(bits: str) -> str:
    out = []
    while bits:
        for code, ch in HUFF_DEC.items():
            if bits.startswith(code):
                out.append(ch); bits = bits[len(code):]
                break
        else:
            break
    return "".join(out)


# §4.9.2  JSC: (s,c)-dense code over a 262,144-word dictionary, 4-bit digits.
JSC_S, JSC_C = 7, 9


class Jsc:
    def __init__(self, path: str = os.path.join(TABLES, "jsc_map.json")):
        with open(path, encoding="utf-8") as f:
            d = json.load(f)
        self.words = d["words"]
        # §4.9.2  The encoder matches and advances by the real word length,
        # with one rule copied from JS8Call: a word starting with "@" is
        # always sent as a bare "@" first (so entry 81 "@ALLCALL" is never
        # sent). d["size_overrides"] records two broken size fields in
        # JS8Call's table; we deliberately do not copy them (see spec).
        self.size = [len(w) for w in self.words]
        self.by_key: dict[str, int] = {}
        for i, w in enumerate(self.words):
            if w.startswith("@") and len(w) > 1:
                continue
            self.by_key.setdefault(w, i)
        self.maxlen = max(self.size)

    def lookup(self, w: str) -> int | None:
        for n in range(min(len(w), self.maxlen), 0, -1):
            i = self.by_key.get(w[:n])
            if i is not None:
                return i
        return None

    @staticmethod
    def codeword(index: int, separate: bool) -> str:
        v = ((index % JSC_S) << 1) | int(separate)
        out = format(v, "05b")                   # last digit: 4 bits + separator bit
        x = index // JSC_S
        while x > 0:
            x -= 1
            out = format((x % JSC_C) + JSC_S, "04b") + out
            x //= JSC_C
        return out

    def compress(self, text: str) -> list[tuple[str, int]]:
        out = []
        words = text.split(" ")
        for i, w in enumerate(words):
            last_word = i == len(words) - 1
            is_space = False
            if w == "" and not last_word:
                w, is_space = " ", True
            while w:
                idx = self.lookup(w)
                if idx is None:
                    break
                w = w[self.size[idx]:]
                sep = (w == "") and not is_space and not last_word
                out.append((self.codeword(idx, sep), self.size[idx] + int(sep)))
        return out

    def decompress(self, bits: str) -> str:
        base = [0]
        for k in range(1, 8):
            base.append(base[-1] + JSC_S * JSC_C ** (k - 1))
        digits, seps, i = [], [], 0
        while i + 4 <= len(bits):
            d = int(bits[i:i + 4], 2); digits.append(d); i += 4
            if d < JSC_S:
                if i < len(bits) and bits[i] == "1":
                    seps.append(len(digits) - 1)
                i += 1
        out, start = [], 0
        while start < len(digits):
            j = k = 0
            while start + k < len(digits) and digits[start + k] >= JSC_S:
                j = j * JSC_C + digits[start + k] - JSC_S; k += 1
            if j >= 262144 or start + k >= len(digits):
                break
            j = j * JSC_S + digits[start + k] + base[k]
            if j >= 262144:
                break
            out.append(self.words[j])
            if seps and seps[0] == start + k:
                out.append(" "); seps.pop(0)
            start += k + 1
        return "".join(out)

    def pack(self, text: str, prefix: str) -> tuple[str, int]:
        bits, n = prefix, 0
        for cw, chars in self.compress(text):
            if len(bits) + len(cw) < 72:
                bits += cw; n += chars
            else:
                break
        return _pad72(bits), n


_JSC: Jsc | None = None


def jsc() -> Jsc:
    global _JSC
    if _JSC is None:
        _JSC = Jsc()
    return _JSC


def pack_data(text: str, submode: str = "normal") -> tuple[str, int, int]:
    """Returns (frame, chars consumed, i3 data flag)."""
    if submode != "normal":
        bits, n = jsc().pack(text, "")
        return bits_to_frame72(int(bits, 2)), n, I3_DATA
    hb, hn = huff_pack(text, "10")
    cb, cn = jsc().pack(text, "11")
    bits, n = (hb, hn) if hn > cn else (cb, cn)
    return bits_to_frame72(int(bits, 2)), n, 0


def unpack_data(frame: str, i3: int) -> dict | None:
    bits = format(frame72_to_bits(frame), "072b")
    if i3 & I3_DATA:
        return {"type": "data", "text": jsc().decompress(_strip_pad(bits))}
    if bits[0] != "1":
        return None
    body = bits[1:]
    compressed = body[0] == "1"
    payload = body[1: body.rfind("0")]
    text = jsc().decompress(payload) if compressed else huff_unpack(payload)
    return {"type": "data", "text": text}


def decode_frame(frame: str, i3: int) -> dict | None:
    """§4.10  Same order as JS8Call's DecodedText."""
    if i3 & I3_DATA:
        return unpack_data(frame, i3)
    return (unpack_data(frame, i3) or unpack_heartbeat(frame)
            or unpack_compound(frame) or unpack_directed(frame))


# §4.11  message checksums (CRC-16/KERMIT, CRC-32/BZIP2) in base-41
ALPHABET41 = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ+-./?"


def _base41_16(v: int) -> str:
    return ALPHABET41[v // 1681] + ALPHABET41[(v // 41) % 41] + ALPHABET41[v % 41]


def crc16_kermit(data: bytes) -> int:
    crc = 0
    for b in data:
        crc ^= b
        for _ in range(8):
            crc = (crc >> 1) ^ 0x8408 if crc & 1 else crc >> 1
    return crc


def crc32_bzip2(data: bytes) -> int:
    crc = 0xFFFFFFFF
    for b in data:
        crc ^= b << 24
        for _ in range(8):
            crc = ((crc << 1) ^ 0x04C11DB7) & 0xFFFFFFFF if crc & 0x80000000 else (crc << 1) & 0xFFFFFFFF
    return crc ^ 0xFFFFFFFF


def checksum16(text: str) -> str:
    return _base41_16(crc16_kermit(text.encode("latin-1")))


def checksum32(text: str) -> str:
    v = crc32_bzip2(text.encode("latin-1"))
    return _base41_16(v >> 16) + _base41_16(v & 0xFFFF)


# ---------------------------------------------------------------------------
# §5  Typed text -> frames (JS8Call's buildMessageFrames, ported from the MIT
#     js8call/jsc varicode.cpp). Patterns are the originals with Python's
#     (?P<name>) syntax, matched in ASCII mode as PCRE2 (Qt) does.
# ---------------------------------------------------------------------------

import re as _re

_A = _re.ASCII
CALLSIGN_PAT = r"(?P<callsign>[@]?[A-Z0-9/]+)"
CMD_PAT = (r"(?P<cmd>\s?(?:AGN[?]|QSL[?]|HW CPY[?]|MSG TO[:]|SNR[?]|INFO[?]|GRID[?]|STATUS[?]|"
           r"QUERY MSGS[?]|HEARING[?]|(?:(?:STATUS|HEARING|QUERY CALL|QUERY MSGS|QUERY|CMD|MSG|"
           r"NACK|ACK|73|YES|NO|HEARTBEAT SNR|SNR|QSL|RR|SK|FB|INFO|GRID|DIT DIT)(?=[ ]|$))|[?> ]))?")
GRID_OPT_PAT = r"(?P<grid>\s?[A-R]{2}[0-9]{2})?"
NUM_PAT = r"(?P<num>(?<=SNR)\s?[-+]?(?:3[01]|[0-2]?[0-9]))?"
DIRECTED_RE = _re.compile("^" + CALLSIGN_PAT + CMD_PAT + NUM_PAT, _A)
HEARTBEAT_RE = _re.compile(
    r"^\s*(?P<callsign>[@](?:ALLCALL|HB)\s+)?(?P<type>CQ CQ CQ|CQ DX|CQ QRP|CQ CONTEST|CQ FIELD|"
    r"CQ FD|CQ CQ|CQ|HB|HEARTBEAT(?!\s+SNR))(?:\s(?P<grid>[A-R]{2}[0-9]{2}))?\b", _A)
COMPOUND_RE = _re.compile(r"^\s*[`]" + CALLSIGN_PAT + "(?P<extra>" + GRID_OPT_PAT + CMD_PAT + NUM_PAT + ")", _A)
GRID_RE = _re.compile(r"(?P<grid>[A-X]{2}[0-9]{2}(?:[A-X]{2}(?:[0-9]{2})?)*)+", _A)
BASE_CALL_RE = _re.compile(
    r"(?P<callsign>\b(?P<base>([0-9A-Z])?([0-9A-Z])([0-9])([A-Z])?([A-Z])?([A-Z])?)(?P<portable>[/][P])?\b)", _A)
COMPOUND_CALL_PAT = (r"(?P<callsign>(?:[@]?|\b)(?P<extended>[A-Z0-9\/@][A-Z0-9\/]{0,2}[\/]?"
                     r"[A-Z0-9\/]{0,3}[\/]?[A-Z0-9\/]{0,3})\b)")
COMPOUND_CALL_RE = _re.compile(COMPOUND_CALL_PAT, _A)
COMPOUND_CALL_START_RE = _re.compile("^" + COMPOUND_CALL_PAT, _A)
ALNUM_MIX_RE = _re.compile(r"[0-9][A-Z]|[A-Z][0-9]", _A)

BUFFERED_CMDS = {5, 9, 10, 11, 12, 13, 15, 24}
CHECKSUM_CMDS = {5: 16, 9: 16, 10: 16, 11: 16, 12: 16, 13: 16, 15: 0, 24: 16}


def _is_space(c: str) -> bool:
    # Qt's QChar::isSpace: Python's isspace() minus the \x1c-\x1f separators.
    return c.isspace() and c not in "\x1c\x1d\x1e\x1f"


def lstrip(s: str) -> str:
    i = 0
    while i < len(s) and _is_space(s[i]):
        i += 1
    return s[i:]


def _full(rx, s: str):
    m = rx.search(s)
    return m if m and len(m.group(0)) == len(s) else None


def _valid_compound(c: str) -> bool:
    if len(c.replace("/", "")) > 9:
        return False
    if "/" in c:
        return c[:c.index("/")] not in BASECALLS
    if c.startswith("@"):
        return True
    return len(c) > 2 and bool(ALNUM_MIX_RE.search(c))


def is_valid_callsign(c: str) -> tuple[bool, bool]:
    """Returns (valid, compound)."""
    if c in BASECALLS:
        return True, False
    if _full(BASE_CALL_RE, c):
        return len(c) > 2 and bool(ALNUM_MIX_RE.search(c)), False
    m = COMPOUND_CALL_START_RE.match(c)
    if m and len(m.group(0)) == len(c):
        v = _valid_compound(m.group(0))
        return v, v
    return False, False


def is_compound_callsign(c: str) -> bool:
    if c in BASECALLS and not c.startswith("@"):
        return False
    if _full(BASE_CALL_RE, c):
        return False
    m = COMPOUND_CALL_START_RE.match(c)
    if not m or len(m.group(0)) != len(c):
        return False
    return _valid_compound(m.group(0))


def parse_callsigns(text: str) -> list[str]:
    out = []
    for m in COMPOUND_CALL_RE.finditer(text):
        c = m.group("callsign").strip()
        if not is_valid_callsign(c)[0] or GRID_RE.search(c):
            continue
        out.append(c)
    return out


def _cmd_code(cmd: str):
    if cmd in (" HEARTBEAT", " HB", " CQ"):
        return -1
    return DIRECTED_CMDS.get(cmd)


def _pack_num_str(num: str) -> tuple[int, bool]:
    if num == "":
        return 0, False
    try:
        v, ok = int(num), True
    except ValueError:
        v, ok = 0, False
    return max(-30, min(v, 31)) + 31, ok


def pack_heartbeat_message(text: str, mycall: str) -> tuple[str, int]:
    m = HEARTBEAT_RE.search(text)
    if not m or not mycall:
        return "", 0
    extra = m.group("grid") or ""
    kind = m.group("type")
    packed = NMAXGRID
    if len(extra) == 4 and GRID_RE.search(extra):
        packed = pack_grid(extra)
    bits3 = 0
    if kind.startswith("CQ"):
        packed |= 1 << 15
        bits3 = CQS.index(kind)
    f = pack_compound_frame(mycall, 0, packed, bits3)
    return (f, len(m.group(0))) if f else ("", 0)


def pack_compound_message(text: str) -> tuple[str, int]:
    m = COMPOUND_RE.search(text)
    if not m:
        return "", 0
    call, grid = m.group("callsign"), m.group("grid") or ""
    cmd, num = m.group("cmd") or "", (m.group("num") or "").strip()
    if not call:
        return "", 0
    ftype, extra = 1, NMAXGRID
    code = _cmd_code(cmd)
    if cmd and code is not None:
        extra = NUSERGRID + pack_cmd(code % 256, _pack_num_str(num)[0])
        ftype = 2
    elif grid:
        extra = pack_grid(grid)
    return pack_compound_frame(call, ftype, extra, 0) or "", len(m.group(0))


def pack_directed_message(text: str, mycall: str) -> dict:
    """Returns {frame, n, to, to_compound, cmd, num}; n = 0 if not directed."""
    out = {"frame": "", "n": 0, "to": "", "to_compound": False, "cmd": "", "num": ""}
    m = DIRECTED_RE.search(text)
    if not m:
        return out
    frm = "<....>" if is_compound_callsign(mycall) else mycall
    to, cmd, num = m.group("callsign"), m.group("cmd") or "", m.group("num") or ""
    if not cmd:
        return out
    valid, to_compound = is_valid_callsign(to)
    if to == mycall or not valid:
        return out
    out["to"], out["to_compound"] = to, to_compound
    if to_compound:
        to = "<....>"
    if _cmd_code(cmd) is None and _cmd_code(cmd.strip()) is None:
        return out
    inum, ok = _pack_num_str(num.strip())
    if ok:
        out["num"] = num
    pf_v, pf = pack_callsign28(frm)
    pt_v, pt = pack_callsign28(to)
    if pf_v == 0 or pt_v == 0:
        return out
    cmd_out, code = "", 0
    if cmd in DIRECTED_CMDS:
        cmd_out, code = cmd, DIRECTED_CMDS[cmd]
    if cmd.strip() in DIRECTED_CMDS:
        cmd_out, code = cmd.strip(), DIRECTED_CMDS[cmd.strip()]
    v64 = (3 << 61) | (pf_v << 33) | (pt_v << 5) | (code % 32)
    rem8 = ((int(pf) << 7) + (int(pt) << 6) + inum) & 0xFF
    out.update(frame=bits_to_frame72((v64 << 8) | rem8), n=len(m.group(0)), cmd=cmd_out)
    return out


def _is_buffered(cmd: str) -> bool:
    return cmd in DIRECTED_CMDS and (" " in cmd or DIRECTED_CMDS[cmd] in BUFFERED_CMDS)


def build_message_frames(mycall: str, mygrid: str, selected: str, text: str,
                         force_identify: bool = False, force_data: bool = False,
                         submode: str = "normal") -> list[tuple[str, int]]:
    """§5  Typed text -> [(frame, i3)]. `text` is upper-cased first, as
    JS8Call's message box does; `mygrid` is cut to 4 characters."""
    line, mygrid = text.upper(), mygrid[:4]
    my_compound = is_compound_callsign(mycall)
    frames: list[tuple[str, int]] = []
    has_directed = has_data = False
    if force_data:
        force_identify, has_data = False, True
    if line.startswith(mycall + ":") or line.startswith(mycall + " "):
        line = lstrip(line[len(mycall) + 1:])
    if selected and not line.startswith(selected) and not line.startswith("`") and not force_data:
        base = line.startswith("@ALLCALL") or any(line.startswith(c) for c in CQS) or line.startswith("HB")
        calls = parse_callsigns(line)
        std = bool(calls) and line.startswith(calls[0]) and len(calls[0]) > 3
        if not (base or std):
            line = selected + ("" if line.startswith(" ") else " ") + line
    while line:
        bcn, l = pack_heartbeat_message(line, mycall)
        cmp_, o = pack_compound_message(line)
        d = pack_directed_message(line, mycall)
        n = d["n"]
        likely_data = not frames and not selected and not d["to"] and l == 0 and o == 0
        if force_identify and likely_data and mycall not in line:
            line = f"{mycall}: {line}"
        dat, m, fast = pack_data(line, submode)
        if not has_directed and not has_data and l > 0:
            frames.append((bcn, 0)); line = line[l:]
        elif not has_directed and not has_data and o > 0:
            if cmp_:     # JS8Call would queue an empty frame here
                frames.append((cmp_, 0))
            line = line[o:]
        elif not has_directed and not has_data and n > 0:
            has_directed = True
            if my_compound or d["to_compound"]:
                f, _ = pack_compound_message(f"`{mycall} {mygrid}")
                if f:
                    frames.append((f, 0))
                f, _ = pack_compound_message(f"`{d['to']}{d['cmd']}{d['num']}")
                if f:
                    frames.append((f, 0))
            else:
                frames.append((d["frame"], 0))
            line = line[n:]
            if _is_buffered(d["cmd"]) and line:
                line = lstrip(line)
                size = CHECKSUM_CMDS.get(DIRECTED_CMDS[d["cmd"]], 0)
                if size == 32:
                    line += " " + checksum32(line)
                elif size == 16:
                    line += " " + checksum16(line)
        elif m > 0:
            has_data = True
            frames.append((dat, fast)); line = line[m:]
        else:
            break   # nothing fits (JS8Call would loop forever here)
    if frames:
        frames[0] = (frames[0][0], frames[0][1] | I3_FIRST)
        frames[-1] = (frames[-1][0], frames[-1][1] | I3_LAST)
    return frames


# ---------------------------------------------------------------------------
# Self-test and vector generation
# ---------------------------------------------------------------------------

def selftest() -> None:
    rnd = random.Random(8)
    # LDPC: every codeword from the generator satisfies every parity check.
    for _ in range(200):
        frame = "".join(rnd.choice(ALPHABET64) for _ in range(12))
        i3 = rnd.randrange(8)
        bits = frame_to_bits87(frame, i3)
        assert syndrome_ok(ldpc_encode(bits))
        assert bits87_to_frame(bits) == (frame, i3)
        bad = bits[:]; bad[rnd.randrange(87)] ^= 1
        assert bits87_to_frame(bad) is None
    # Grid: closed form round-trips every 4-char grid.
    for a in range(18):
        for b in range(18):
            for n in range(10):
                for m in range(10):
                    g = f"{chr(65+a)}{chr(65+b)}{n}{m}"
                    assert unpack_grid(pack_grid(g)) == g
    # Callsigns and alnum50
    for c in ["K1ABC", "KN4CRD", "W1AW", "G4ABC", "VK1MIC", "3DA0XYZ", "K1ABC/P", "@ALLCALL"]:
        v, p = pack_callsign28(c)
        assert v and unpack_callsign28(v, p) == c, c
    # Digit must land in position 3 of 6: N0CALL does not fit (sent as compound).
    assert pack_callsign28("N0CALL")[0] == 0
    for c in ["VE7/KN4CRD", "KN4CRD/P", "@GROUP/4", "PJ4/K1ABC", "N0CALL"]:
        assert unpack_alnum50(pack_alnum50(c)) == c, c
    # Data
    j = jsc()
    for t in ["HELLO WORLD", "THE QUICK BROWN FOX", "TEST 123", "CQ CQ DE N0CALL"]:
        bits = "".join(cw for cw, _ in j.compress(t))
        assert j.decompress(bits) == t, (t, j.decompress(bits))
    print("selftest ok")


def vectors() -> dict:
    out = {"_note": "Generated by tools/js8ref.py; see JS8_SPEC.md §6.", "crc12": [],
           "tones": [], "frames": [], "grids": [], "checksums": []}
    for frame, i3 in [("000000000000", 0), ("SN5-lUuJkby0", 1), ("++++++++++++", 7)]:
        buf = frame_to_bits87(frame, i3)
        v = 0
        for b in buf[:75]:
            v = (v << 1) | b
        out["crc12"].append({"frame": frame, "i3": i3,
                             "crc12": crc12((v << 13).to_bytes(11, "big"))})
    for frame, i3, cs in [("000000000000", 0, "original"), ("SN5-lUuJkby0", 3, "original"),
                          ("SN5-lUuJkby0", 3, "modified")]:
        out["tones"].append({"frame": frame, "i3": i3, "costas": cs,
                             "tones": "".join(map(str, tones(frame, i3, cs)))})
    cases = [
        ("heartbeat", pack_heartbeat("N0CALL", "HB", "EM73"), 3),
        ("heartbeat", pack_heartbeat("N0CALL", "CQ", "EM73"), 3),
        ("heartbeat", pack_heartbeat("VE7/KN4CRD", "CQ DX", None), 3),
        ("compound", pack_compound("KN4CRD/P", grid="EM73"), 0),
        ("compound_directed", pack_compound("J1Y/P", cmd=" ACK"), 0),
        ("compound_directed", pack_compound("K0OG", cmd=" SNR", num="-12"), 0),
        ("directed", pack_directed("KN4CRD", "K0OG", " SNR", "-5"), 3),
        ("directed", pack_directed("KN4CRD", "@ALLCALL", " GRID?"), 3),
        ("directed", pack_directed("K1ABC/P", "W1AW", " MSG"), 1),
        ("directed", "SN5-lUuJkby0", 1),   # JS8Call's own test frame
    ]
    for t in ["HELLO WORLD", "TNX FER THE QSO 73"]:
        f, n, i3 = pack_data(t, "normal")
        cases.append(("data", f, i3 | 2))
        f, n, i3 = pack_data(t, "fast")
        cases.append(("data", f, i3 | 2))
    for kind, frame, i3 in cases:
        d = decode_frame(frame, i3)
        assert d and d["type"] == kind, (kind, frame, d)
        out["frames"].append({"frame": frame, "i3": i3, "decoded": d})
    for g in ["AA00", "FN42", "EM73", "JO22", "RR99", "IO91"]:
        out["grids"].append({"grid": g, "packed": pack_grid(g)})
    for t in ["HELLO WORLD", "TEST MESSAGE 123"]:
        out["checksums"].append({"text": t, "crc16_kermit": crc16_kermit(t.encode()),
                                 "checksum16": checksum16(t),
                                 "crc32_bzip2": crc32_bzip2(t.encode()),
                                 "checksum32": checksum32(t)})
    # Waveform fingerprint (not bit-exact across float libraries; see §6)
    w = modulate(tones("SN5-lUuJkby0", 3), 1000.0)
    out["waveform"] = {"frame": "SN5-lUuJkby0", "i3": 3, "f0_hz": 1000.0,
                       "samples": len(w),
                       "crc32_of_int16": zlib.crc32(b"".join(
                           int(round(x * 32767)).to_bytes(2, "little", signed=True) for x in w))}
    return out


if __name__ == "__main__":
    cmd = sys.argv[1] if len(sys.argv) > 1 else "selftest"
    if cmd == "selftest":
        selftest()
    elif cmd == "vectors":
        json.dump(vectors(), sys.stdout, indent=1)
        sys.stdout.write("\n")
    else:
        sys.exit(__doc__)
