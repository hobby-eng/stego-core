"""An independent reader of stego-core's records and sets of photos.

Written from docs/TECHNICAL.md, "The record byte by byte" and "Several photos", not from the crate:
it shares no code, constant or expected answer with it. The standard primitives come from other
libraries: SHA-256 and HMAC from Python's hashlib and hmac, Argon2id, ChaCha20 and
ChaCha20-Poly1305 from OpenSSL (through cryptography), JPEG coefficients from libjpeg (through
jpeglib). libjpeg does not give the blocks that pad an image to whole coding units, so a small
decoder here reads those from sequential scans and from the DC scans of a progressive photo, whose
AC scans hold no padding; it must agree with libjpeg on all it reads of the image. The simplest
form of each step is taken, never the fastest. Versions: requirements-records.txt.

    records.py read FOLDER   reads the photos of FOLDER/cases.txt and compares, one case a line:
                             name|photo,photo…|password[*PIM[*MEMORY]][>inner password]|answer
    records.py answers PHOTO PROGRESSIVE
                             prints the kept answers of records.txt; both photos hold the same
                             coefficients, PROGRESSIVE in progressive scans

An answer is `text:` or `file:NAME:` and the message in hexadecimal, `incomplete:FOUND/NEEDED`,
`conflict` or `nothing`. Public test data only.
"""
import hashlib
import hmac
import sys
import unicodedata
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path

import jpeglib
import numpy as np
from cryptography.exceptions import InvalidTag
from cryptography.hazmat.primitives.ciphers import Cipher
from cryptography.hazmat.primitives.ciphers.aead import ChaCha20Poly1305
from cryptography.hazmat.primitives.ciphers.algorithms import ChaCha20
from cryptography.hazmat.primitives.kdf.argon2 import Argon2id

ZIGZAG = sorted(range(64), key=lambda i: (
    i // 8 + i % 8, i % 8 if (i // 8 + i % 8) % 2 == 0 else i // 8))
MASK = 2**64 - 1
GOLDEN = 0x9E3779B97F4A7C15
STANDARD, DECOY, HIDDEN, INNER, SEPARATE = 1, 2, 3, 4, 5
KEEP2, GROW1, FROZEN1 = 1, 2, 3
RULES = range(1, 10)
SIZES = [64 * 2**a * (4 + b) // 4 for a in range(21) for b in range(4)]
OVERHEAD = 24 + 16


def require(ok, message):
    if not ok:
        raise ValueError(message)


# --- JPEG ---------------------------------------------------------------------------------------

def huffman(raw):
    """The tables of a DHT segment: {(class, slot): {(length, code): symbol}}."""
    tables = {}
    while raw:
        counts, at, code, table = raw[1:17], 17, 0, {}
        for length, count in enumerate(counts, 1):
            for _ in range(count):
                table[length, code] = raw[at]
                code, at = code + 1, at + 1
            code *= 2
        tables[raw[0] >> 4, raw[0] & 15] = table
        raw = raw[at:]
    return tables


class Bits:
    """The bits of one restart interval, its stuffed zeros taken out."""

    def __init__(self, data):
        self.data, self.at = data.replace(b'\xff\x00', b'\xff'), 0

    def take(self, count):
        value = 0
        for _ in range(count):
            value = value * 2 + (self.data[self.at // 8] >> (7 - self.at % 8) & 1)
            self.at += 1
        return value

    def symbol(self, table):
        code = 0
        for length in range(1, 17):
            code = code * 2 + self.take(1)
            if (length, code) in table:
                return table[length, code]
        raise ValueError('no such code')

    def number(self, size):
        value = self.take(size)
        return value if size == 0 or value >> (size - 1) else value - 2**size + 1


class Photo:
    """The first image of a file: its frame header, tables and coefficients in natural order."""

    def __init__(self, path):
        data = Path(path).read_bytes()
        self.quant, self.header, tables, restart, at = {}, None, {}, 0, 2
        while data[at + 1] != 0xD9:
            require(data[at] == 0xFF, 'a marker')
            tag, end = data[at + 1], at + 2 + int.from_bytes(data[at + 2:at + 4], 'big')
            body = data[at + 4:end]
            if tag == 0xDB:
                while body:
                    wide = 1 + (body[0] >> 4)
                    values = [int.from_bytes(body[1 + wide * i:1 + wide * (i + 1)], 'big')
                              for i in range(64)]
                    table = [0] * 64
                    for place, value in zip(ZIGZAG, values):
                        table[place] = value
                    self.quant[body[0] & 15], body = table, body[1 + wide * 64:]
            elif tag in (0xC0, 0xC1, 0xC2):
                self.frame(body, tag == 0xC2)
            elif tag == 0xC4:
                tables |= huffman(body)
            elif tag == 0xDD:
                restart = int.from_bytes(body, 'big')
            at = end
            if tag == 0xDA:
                while data[at] != 0xFF or data[at + 1] in (0, *range(0xD0, 0xD8)):
                    at += 1
                if not self.progressive or body[-3] == 0:
                    self.scan(body, data[end:at], tables, restart)
        self.compare(path)

    def frame(self, body, progressive):
        self.header, self.progressive = body, progressive
        self.height, self.width = (int.from_bytes(body[i:i + 2], 'big') for i in (1, 3))
        parts = [body[6 + 3 * i:9 + 3 * i] for i in range(body[5])]
        self.names = [p[0] for p in parts]
        self.sampling = [(p[1] >> 4, p[1] & 15) for p in parts]
        self.slots = [p[2] for p in parts]
        self.most = tuple(max(s[i] for s in self.sampling) for i in (0, 1))
        self.units = (-(-self.width // (8 * self.most[0])), -(-self.height // (8 * self.most[1])))
        self.planes = [np.zeros((self.units[1] * v, self.units[0] * h, 64), np.int32)
                       for h, v in self.sampling]

    def blocks(self, component):
        """Rows and columns of blocks that hold a part of the image."""
        h, v = self.sampling[component]
        return -(-self.height * v // (8 * self.most[1])), -(-self.width * h // (8 * self.most[0]))

    def scan(self, body, data, tables, restart):
        refined, shift = body[-1] >> 4, body[-1] & 15
        chosen = [(self.names.index(body[1 + 2 * i]), body[2 + 2 * i]) for i in range(body[0])]
        if len(chosen) == 1:
            rows, columns = self.blocks(chosen[0][0])
            units = [[(chosen[0], y, x)] for y in range(rows) for x in range(columns)]
        else:
            units = [[(c, my * self.sampling[c[0]][1] + y, mx * self.sampling[c[0]][0] + x)
                      for c in chosen
                      for y in range(self.sampling[c[0]][1]) for x in range(self.sampling[c[0]][0])]
                     for my in range(self.units[1]) for mx in range(self.units[0])]
        pieces, start = [], 0
        for i in range(len(data) - 1):
            if data[i] == 0xFF and data[i + 1] in range(0xD0, 0xD8):
                pieces.append(data[start:i])
                start = i + 2
        pieces.append(data[start:])
        step = restart or len(units)
        for i in range(0, len(units), step):
            bits, before = Bits(pieces[i // step]), {}
            for unit in units[i:i + step]:
                for (component, slots), y, x in unit:
                    block = self.planes[component][y, x]
                    if refined:
                        block[0] |= bits.take(1) << shift
                        continue
                    before[component] = before.get(component, 0) + bits.number(
                        bits.symbol(tables[0, slots >> 4]))
                    block[0], k = before[component] << shift, 1
                    while k < 64 and not self.progressive:
                        run, size = divmod(bits.symbol(tables[1, slots & 15]), 16)
                        if size == 0 and run != 15:
                            break
                        k += run
                        if size:
                            block[ZIGZAG[k]] = bits.number(size)
                        k += 1

    def compare(self, path):
        """Holds the image's blocks to libjpeg, which alone reads the AC scans of a progressive
        photo here."""
        read = jpeglib.read_dct(str(path))
        for i, name in enumerate(('Y', 'Cb', 'Cr')[:len(self.planes)]):
            theirs = np.asarray(getattr(read, name), np.int32)
            rows, columns = self.blocks(i)
            theirs = theirs.reshape(theirs.shape[0], theirs.shape[1], 64)[:rows, :columns]
            if self.progressive:
                self.planes[i][:rows, :columns, 1:] = theirs[:, :, 1:]
            require((self.planes[i][:rows, :columns] == theirs).all(), 'libjpeg disagrees')

    def context(self):
        digest = hashlib.sha256(b'stego-core 1 photo' + self.header)
        for slot in self.slots:
            digest.update(np.asarray(self.quant[slot], '<u2').tobytes())
        digest.update(self.planes[0][:, :, 0].astype('<i2').tobytes())
        for plane in self.planes[1:]:
            values = np.sign(plane)
            values[:, :, 0] = plane[:, :, 0]
            digest.update(values.astype('<i2').tobytes())
        return digest.digest()

    def sites(self, rule):
        """Positions and values of the sites of a rule, in raster order."""
        plane = self.planes[0]
        position = np.arange(plane.size).reshape(plane.shape)
        full = (slice(self.height // 8), slice(self.width // 8), slice(1, 64))
        position, value = position[full].ravel(), plane[full].ravel()
        taken = {KEEP2: abs(value) >= 2, GROW1: value != 0, FROZEN1: value != 0}
        keep = taken.get(rule, np.ones(value.size, bool))
        return position[keep], value[keep]


# --- Primitives and keys --------------------------------------------------------------------------

def stream(key, start, length):
    """ChaCha20's keystream; `start` is the counter and the nonce, 16 bytes."""
    return Cipher(ChaCha20(key, start), None).encryptor().update(bytes(length))


def subkey(key, nonce):
    """HChaCha20: a block's words 0 to 3 and 12 to 15 before the state is added to them."""
    block = np.frombuffer(stream(key, nonce[:16], 64), '<u4')
    added = np.concatenate([np.frombuffer(b'expand 32-byte k', '<u4'),
                            np.frombuffer(nonce[:16], '<u4')])
    return (block[[0, 1, 2, 3, 12, 13, 14, 15]] - added).astype('<u4').tobytes()


def unseal(key, nonce, sealed, bound):
    """XChaCha20-Poly1305; None when the tag does not hold."""
    try:
        return ChaCha20Poly1305(subkey(key, nonce)).decrypt(bytes(4) + nonce[16:], sealed, bound)
    except InvalidTag:
        return None


def seal(key, nonce, plain, bound):
    return ChaCha20Poly1305(subkey(key, nonce)).encrypt(bytes(4) + nonce[16:], plain, bound)


def root_key(password, context):
    text, pim, level = (password.split('*') + ['0', '0'])[:3]
    pim, level = int(pim), int(level)
    return Argon2id(salt=context, length=32, iterations=3 * (pim + 1), lanes=1,
                    memory_cost=(2 + level % 2) * 2**(16 + level // 2)
                    ).derive(unicodedata.normalize('NFKD', text).encode())


def layer_key(root, label, layer, rule, length):
    """HKDF-SHA-256 of at most 32 bytes: one block of the expansion."""
    secret = hmac.digest(b'stego-core 1 root', root, 'sha256')
    info = b'stego-core 1 ' + label + bytes([layer, rule])
    return hmac.digest(secret, info + b'\x01', 'sha256')[:length]


def order(key, count):
    items, numbers = list(range(count)), iter(np.frombuffer(
        stream(key, bytes(16), 8 * (count + 64)), '<u8').tolist())
    for i in range(count - 1, 0, -1):
        value = next(numbers)
        while value >= MASK - MASK % (i + 1):
            value = next(numbers)
        j = value % (i + 1)
        items[i], items[j] = items[j], items[i]
    return np.array(items, np.int64)


# --- Coders -------------------------------------------------------------------------------------

def mix(z):
    z = z ^ (z >> np.uint64(30))
    z = z * np.uint64(0xBF58476D1CE4E5B9)
    z = z ^ (z >> np.uint64(27))
    z = z * np.uint64(0x94D049BB133111EB)
    return z ^ (z >> np.uint64(31))


class Trellis:
    """The sites that hold a 1, by the bits of their columns: a site flips the bit that owns it
    for bit 0 of its column, the next for bit 1 and so on, inside one segment."""

    def __init__(self, ones, seed):
        steps = np.arange(1, ones.size + 1, dtype=np.uint64) * np.uint64(GOLDEN)
        column = mix(np.uint64(seed ^ GOLDEN) + steps) & np.uint64(1023) | np.uint64(513)
        self.flipping = [np.flatnonzero((ones == 1) & (column >> np.uint64(d) & np.uint64(1) == 1))
                         for d in range(10)]

    def read(self, count, length):
        """`length` bits of the first `count` sites."""
        first = np.arange(length + 1) * count // length
        owner = np.repeat(np.arange(length), np.diff(first))
        flips = np.zeros(length, np.int64)
        for d, sites in enumerate(self.flipping):
            owned = owner[sites[sites < count]]
            bits = owned + d
            bits = bits[(bits < length) & (bits // 1024 == owned // 1024)]
            flips += np.bincount(bits, minlength=length)
        return flips % 2


class Ternary:
    def __init__(self, values, seed):
        self.layers = Trellis(values // 2 % 2, seed ^ 2), Trellis(values % 2, seed ^ 1)

    def read(self, count, length):
        half = length // 2
        return np.concatenate([self.layers[0].read(count, half),
                               self.layers[1].read(count, length - half)])


def wet_bits(positions, ones, seed, length):
    """`length` bits of the secret behind a decoy."""
    step = np.uint64(GOLDEN)
    base = mix(np.uint64(seed) ^ mix(positions[ones == 1].astype(np.uint64) + step))
    words = [np.bitwise_xor.reduce(mix(base + np.uint64(w * GOLDEN & MASK)))
             for w in range(-(-length // 64))]
    return np.array([int(words[i // 64]) >> (i % 64) & 1 for i in range(length)])


# --- Records --------------------------------------------------------------------------------------

def bound_to(context, layer, rule, size):
    return b'stego-core 1 record' + context + bytes([layer, rule]) + size.to_bytes(4, 'big')


def opened(record, key, bound):
    """The part and the padding of a record; None when it does not open."""
    body = unseal(key, record[:24], record[24:], bound)
    if body is None:
        return None
    length = int.from_bytes(body[:4], 'big')
    require(4 + length <= len(body), 'a length past the body')
    return body[4:4 + length], body[4 + length:]


def read_layer(photo, context, root, layer, rule):
    keys = [layer_key(root, label, layer, rule, n)
            for label, n in ((b'order', 32), (b'coder', 8), (b'cipher', 32))]
    seed = int.from_bytes(keys[1], 'little')
    positions, values = photo.sites(rule)
    if layer != HIDDEN:
        shuffled = order(keys[0], values.size)
        positions, values = positions[shuffled], values[shuffled]
    coder = Trellis(values % 2, seed) if layer == DECOY else Ternary(values, seed)
    for size in SIZES:
        length, count = 8 * (size + OVERHEAD), values.size
        if layer == SEPARATE:
            count = length * (20 if rule in (KEEP2, GROW1, FROZEN1) else 80)
        if count > values.size or 2 * length > count or (layer == HIDDEN and length > 8192):
            return None
        if layer == HIDDEN:
            bits = wet_bits(positions, abs(values) // 2 % 2, seed, length)
        else:
            bits = coder.read(count, length)
        found = opened(np.packbits(bits).tobytes(), keys[2], bound_to(context, layer, rule, size))
        if found:
            return found
    return None


def read_photo(path, password):
    """The part of one photo that a password opens; `outer>inner` for a nested secret."""
    outer, _, inner = password.partition('>')
    photo = Photo(path)
    context = photo.context()
    root = root_key(outer, context)
    layers = [(STANDARD, r) for r in RULES] + [(DECOY, GROW1), (HIDDEN, GROW1)] + [
        (SEPARATE, r) for r in RULES]
    for layer, rule in layers[:len(RULES)] if inner else layers:
        found = read_layer(photo, context, root, layer, rule)
        if found and not inner:
            return found[0]
        if found:
            key = layer_key(root_key(inner, context), b'cipher', INNER, rule, 32)
            for size in SIZES:
                if size + OVERHEAD > len(found[1]):
                    return None
                inside = opened(found[1][:size + OVERHEAD], key,
                                bound_to(context, INNER, rule, size))
                if inside:
                    return inside[0]
    return None


# --- Sets of photos -------------------------------------------------------------------------------

def product(a, b, polynomial):
    result = 0
    for i in range(8):
        if b >> i & 1:
            result ^= a << i
    for i in range(14, 7, -1):
        if result >> i & 1:
            result ^= polynomial << (i - 8)
    return result


def inverse(a, polynomial):
    return next(b for b in range(1, 256) if product(a, b, polynomial) == 1)


def value_at(points, x, polynomial):
    """At `x`, the polynomial of least degree through `points`, {x: bytes} (Lagrange)."""
    total = bytes(len(next(iter(points.values()))))
    for i, row in points.items():
        weight = 1
        for j in points:
            if j != i:
                weight = product(weight, product(x ^ j, inverse(i ^ j, polynomial), polynomial),
                                 polynomial)
        total = bytes(t ^ product(weight, byte, polynomial) for t, byte in zip(total, row))
    return total


AES, SHARDS = 0x11B, 0x11D


def split_payload(payload, number):
    """The fields of a payload of scheme 2, held to the form the description gives."""
    k, length = payload[0], int.from_bytes(payload[60:64], 'big')
    require(2 <= k <= 16 and payload[1:4] == bytes([0, 33, number + 1]), 'a share')
    require(length >= 16 and len(payload) == 64 + -(-length // k), 'a piece')
    return (k, payload[36:60], length), payload[4:36], payload[64:]


def assemble(parts):
    """The answer the parts of one set give."""
    if not parts:
        return 'nothing'
    require(len({p[:17] for p in parts}) == 1, 'one set')
    identifier, scheme = parts[0][:16], parts[0][16]
    payloads, count = {}, int.from_bytes(parts[0][19:21], 'big')
    for part in parts:
        number, payload = int.from_bytes(part[17:19], 'big'), part[21:]
        require(number < int.from_bytes(part[19:21], 'big'), 'a number')
        if payloads.setdefault(number, payload) != payload:
            return 'conflict'
    if scheme == 1:
        if len(payloads) < count:
            return f'incomplete:{len(payloads)}/{count}'
        return message(b''.join(payloads[i] for i in range(count)))
    require(scheme == 2, 'a scheme')
    fields = {i: split_payload(payload, i) for i, payload in payloads.items()}
    if len({f[0] for f in fields.values()}) > 1:
        return 'conflict'
    k, nonce, length = next(iter(fields.values()))[0]
    if len(fields) < k:
        return f'incomplete:{len(fields)}/{k}'
    first = sorted(fields)[:k]
    shares, pieces = ({i: fields[i][n] for i in first} for n in (1, 2))
    shares = {i + 1: share for i, share in shares.items()}
    for i in sorted(fields)[k:]:
        if (value_at(shares, i + 1, AES), value_at(pieces, i, SHARDS)) != fields[i][1:]:
            return 'conflict'
    padded = b''.join(value_at(pieces, i, SHARDS) for i in range(k))
    require(not any(padded[length:]), 'padding')
    plain = unseal(value_at(shares, 0, AES), nonce, padded[:length],
                   b'stego-core 1 threshold' + identifier)
    return 'conflict' if plain is None else message(plain)


def message(encoded):
    kind, length = encoded[0], encoded[1]
    name, data = encoded[2:2 + length].decode(), encoded[2 + length:]
    require(kind == 2 or (kind == 1 and not name), 'a kind')
    return f'text:{data.hex()}' if kind == 1 else f'file:{name}:{data.hex()}'


# --- Kept answers ---------------------------------------------------------------------------------

def threshold_parts(identifier, plain, k, count):
    """A k-of-n set of fixed coins, as a writer makes one."""
    key = bytes(range(100, 132))
    coins = [hashlib.sha256(b'coefficient %d' % i).digest() for i in range(1, k)]
    nonce = bytes(range(200, 224))
    sealed = seal(key, nonce, plain, b'stego-core 1 threshold' + identifier)
    size = -(-len(sealed) // k)
    padded = sealed.ljust(size * k, b'\0')
    data = {i: padded[size * i:size * (i + 1)] for i in range(k)}
    parts = []
    for i in range(count):
        share, power = key, 1
        for coin in coins:
            power = product(power, i + 1, AES)
            share = bytes(s ^ product(power, c, AES) for s, c in zip(share, coin))
        parts.append(identifier + bytes([2, 0, i, 0, count, k, 0, 33, i + 1]) + share + nonce
                     + len(sealed).to_bytes(4, 'big') + value_at(data, i, SHARDS))
    return parts


def answers(path, progressive):
    photo = Photo(path)
    context = photo.context()
    require(Photo(progressive).context() == context, 'the same photo, the same context')
    yield 'context', context.hex()
    root = root_key('Ёлка № 1*0*1', context)
    yield 'root', root.hex()
    layer, rule = SEPARATE, 9
    yield 'order-key', layer_key(root, b'order', layer, rule, 32).hex()
    seed = int.from_bytes(layer_key(root, b'coder', layer, rule, 8), 'little')
    yield 'seed', f'{seed:016x}'
    cipher = layer_key(root, b'cipher', layer, rule, 32)
    yield 'cipher', cipher.hex()
    yield 'order', ' '.join(map(str, order(layer_key(root, b'order', layer, rule, 32), 20)))
    values = np.array([(i * i + 3 * i) % 23 - 11 for i in range(30000)])
    for name, length in ('ternary', 832), ('ternary-long', 4416):
        yield name, np.packbits(Ternary(values, seed).read(values.size, length)).tobytes().hex()
    yield 'binary', np.packbits(Trellis(values % 2, seed).read(values.size, 832)).tobytes().hex()
    positions = np.arange(values.size) * 3 + 1
    hidden = wet_bits(positions, abs(values) // 2 % 2, seed, 832)
    yield 'hidden', np.packbits(hidden).tobytes().hex()
    part = bytes(range(16)) + bytes([1, 0, 0, 0, 1]) + b'\x01\x00a public test message'
    body = (len(part).to_bytes(4, 'big') + part).ljust(64, b'\x5a')
    nonce = bytes(range(24))
    yield 'record', (nonce + seal(cipher, nonce, body, bound_to(context, layer, rule, 64))).hex()
    yield 'message', assemble([part])
    encoded = b'\x02\x09notes.txt' + bytes(range(0, 250, 3))
    identifier = bytes(range(16, 32))
    slices = [encoded[:40], encoded[40:41], encoded[41:]]
    parts = {f's{i}': identifier + bytes([1, 0, i, 0, 3]) + piece for i, piece in enumerate(slices)}
    parts |= {f'k{i}': p for i, p in enumerate(threshold_parts(identifier, encoded, 3, 6))}
    # A changed byte of a piece, of a share and of the nonce, and another message's part.
    for name, source, at in ('p1', 'k1', -1), ('h2', 'k2', 21 + 10), ('n1', 'k1', 21 + 40):
        changed = bytearray(parts[source])
        changed[at] ^= 1
        parts[name] = bytes(changed)
    parts['t1'] = parts['s1'][:-1] + b'?'
    for name, part in parts.items():
        yield f'part {name}', part.hex()
    for chosen in ('s0 s1 s2', 's2 s0 s1', 's0 s0 s1 s2', 's0 s2', 's1', 's0 s0', 's0 s1 t1 s2',
                   'k0 k1 k2', 'k5 k3 k1', 'k4 k0 k5', 'k2 k2 k3', 'k3', 'k0 k1 k2 k3 k4 k5',
                   'k0 p1 k2', 'k0 p1 k2 k3', 'k0 k1 h2', 'k5 k4 k3 h2', 'k0 n1 k2', 'k0 k1 p1 k2'):
        yield f'set {chosen}', assemble([parts[name] for name in chosen.split()])


def read_case(folder, line):
    name, photos, password, expected = line.split('|')
    parts = [read_photo(Path(folder, photo), password) for photo in photos.split(',')]
    found = assemble([part for part in parts if part is not None])
    return name, found == expected, found[:120]


def main():
    command, *paths = sys.argv[1:]
    if command == 'answers':
        for name, value in answers(*paths):
            print(f'{name} = {value}')
        return 0
    lines = Path(paths[0], 'cases.txt').read_text().splitlines()
    with ProcessPoolExecutor(5) as pool:
        results = list(pool.map(read_case, paths * len(lines), lines))
    for name, same, found in results:
        if not same:
            print(f'{name}: {found}')
    print(f'{sum(r[1] for r in results)} of {len(results)} cases as expected')
    return int(not results or not all(r[1] for r in results))


if __name__ == '__main__':
    with np.errstate(over='ignore'):
        sys.exit(main())
