"""Read synthetic JPEGs through libjpeg, then check the reported coefficient deltas."""

import hashlib
import json
import struct
import subprocess
import sys
import tempfile
from pathlib import Path


def command(*args, data=None):
    result = subprocess.run(args, input=data, capture_output=True, check=True)
    if result.stderr:
        raise ValueError(result.stderr.decode())
    return result.stdout


def require(ok, message):
    if not ok:
        raise ValueError(message)


def headers(data):
    """Only the marker layout of cjpeg/jpegtran samples, including restarts."""
    pos = 2
    while data[pos:pos + 2] != b'\xff\xd9':
        require(data[pos] == 255, 'marker')
        tag = data[pos + 1]
        end = pos + 2 + int.from_bytes(data[pos + 2:pos + 4], 'big')
        yield tag, data[pos + 4:end], end
        pos = end
        if tag == 218:
            while True:
                pos = data.index(255, pos)
                if data[pos + 1] not in (0, *range(208, 216)):
                    break
                if data[pos + 1]:
                    yield data[pos + 1], b'', pos
                pos += 2


def decode_table(raw, tables):
    while raw:
        number = raw[0]
        index = 17
        code = 0
        table = {}
        for width, count in enumerate(raw[1:17], 1):
            for _ in range(count):
                table[width, code] = raw[index]
                code += 1
                index += 1
            code *= 2
        tables[number] = table
        raw = raw[index:]


def coefficients(path):
    """jpegtran decodes the input and emits a single, sequential scan without restarts."""
    data = command('jpegtran', '-copy', 'none', '-restart', '0', '-optimize', path)
    tables = {}
    for tag, body, end in headers(data):
        if tag == 196:
            decode_table(body, tables)
        if tag == 192:
            height, width = struct.unpack('>HH', body[1:5])
            sizes = [(v >> 4, v & 15) for v in body[7::3]]
        if tag == 218:
            selectors = body[2:-3:2]
            scan = data[end:-2].replace(b'\xff\x00', b'\xff')
            break
    bits = iter((b >> n) & 1 for b in scan for n in range(7, -1, -1))

    def symbol(table):
        value = 0
        for n in range(1, 17):
            value = value * 2 + next(bits)
            if (n, value) in tables[table]:
                return tables[table][n, value]
        raise ValueError('code')

    def amplitude(n):
        value = 0
        for _ in range(n):
            value = value * 2 + next(bits)
        return value if not n or value >= 1 << (n - 1) else value + 1 - (1 << n)

    order = sorted(range(64), key=lambda i: (i // 8 + i % 8,
                                            i if (i // 8 + i % 8) % 2 else -i))
    dx, dy = (8 * max(group) for group in zip(*sizes))
    dc = [0] * len(sizes)
    image = {}
    for y in range(0, height, dy):
        for x in range(0, width, dx):
            for channel, ((nx, ny), sel) in enumerate(zip(sizes, selectors)):
                for row in range(ny):
                    for col in range(nx):
                        key = channel, y // dy * ny + row, x // dx * nx + col
                        dc[channel] += amplitude(symbol(sel >> 4))
                        block = [dc[channel]] + [0] * 63
                        k = 1
                        while k < 64:
                            token = symbol(16 + (sel & 15))
                            if token == 0:
                                break
                            k += token >> 4
                            block[order[k]] = amplitude(token & 15)
                            k += 1
                        image[key] = block
    return image


def exercise(lab, source, work):
    out, changes, weights = (work / name for name in ('out.jpg', 'delta', 'weights'))
    profile = ['standard/frozen1/juniward', '0.05', '0', '7']
    result = json.loads(command(lab, 'write', source, *profile, out, changes, weights))
    require(result['read_back'], 'writer check')
    read = command(lab, 'read', out, *profile, str(result['secret_bytes']), '-')
    require(json.loads(read)['recovered'], 'second process')
    command('djpeg', '-strict', out)
    before = coefficients(source)
    after = coefficients(out)
    delta = changes.read_bytes()
    count = int.from_bytes(delta[:8], 'little')
    require(0 < count == result['changes'] and len(delta) == 8 + 10 * count, 'count')
    for y, x, i, step in struct.iter_unpack('<IIBb', delta[8:]):
        require(0 < i < 64 and abs(step) == 1, 'AC change')
        before[0, y, x][i] += step
    require(before == after, 'coefficient mismatch')

    def layout(path):
        return [(tag, body if tag != 196 else b'') for tag, body, _ in headers(path.read_bytes())]

    require(layout(source) == layout(out), 'scan layout')
    scans = sum(tag == 218 for tag, _ in layout(out))
    print(source.name, scans, len(after), count, hashlib.sha256(out.read_bytes()).hexdigest())


def main():
    lab = Path(sys.argv[1]).resolve()
    failures = 0
    with tempfile.TemporaryDirectory(dir=sys.argv[2]) as temp:
        work = Path(temp)
        sources = sorted(Path('tests/data').glob('progressive*.jpg'))
        require(len(sources) == 2, 'fixture count')
        width, height = 239, 173
        pixels = bytes((i * 73 + (i // 17) * 31 + i // 73) % 256
                       for i in range(width * height * 3))
        ppm = f'P6\n{width} {height}\n255\n'.encode() + pixels
        for kind in ['gray', '1x1', '2x1', '2x2']:
            sampling = ['-grayscale'] if kind == 'gray' else ['-sample', kind]
            for restart in ('0', '3B'):
                path = work / f'{kind}-{restart}.jpg'
                path.write_bytes(command('cjpeg', '-progressive', *sampling, '-restart',
                                         restart, '-quality', '90', data=ppm))
                sources.append(path)
        for path in sources:
            try:
                exercise(lab, path, work)
            except subprocess.CalledProcessError as err:
                print(path.name, err.returncode, err.stdout[:250], err.stderr[:250])
                failures += 1
            except ValueError as err:
                print(path.name, str(err))
                failures += 1
    return int(failures > 0)


if __name__ == '__main__':
    sys.exit(main())
