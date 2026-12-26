"""Evaluate small public sizing examples without allocating a large image or running a job."""

import math
import json
import sys
import subprocess
import tempfile
from pathlib import Path


def slack(n):
    return n + n // 20


def photo(pixels, size):
    coefficients = pixels * 3
    decoded = coefficients * 2 + (coefficients + 255) // 256
    return size * 3 + decoded, decoded


def extension(second):
    # 4:4:4, 8-aligned dimensions. Full rule, balancing enabled and one browser worker.
    readers = 2 * slack(photo(4000 * 3000, 2000000)[0])
    pixels, size = 8000 * 6000, 10000000
    positions = pixels // 64 * 63
    original, decoded = photo(pixels, size)
    write = max(53 * positions, 2 * pixels + max(16 * positions, 4 * positions + 2 * size))
    write += second * 3 * pixels
    stretch = 128 << 20
    reading = max(stretch, 6 * positions)
    check = 4 * size + decoded
    total = slack((16 << 20) + original + max(write, check + reading))
    retained = slack(original + check)
    return total, readers + retained + max(total - retained, slack((16 << 20) + stretch), stretch)


def sizes():
    classes = [q * (1 << i) for i in range(4, 25) for q in (4, 5, 6, 7)]
    bits = [(body + 40) * 8 for body in classes]

    def capacity(allowance):
        return max(body for body, size in zip(classes, bits) if size <= allowance) - 27

    planned = 12800 * 145 // 1000
    truncated = int(12800 * (145 / 1000))
    print('rate: exact, truncated', planned, truncated, capacity(planned), capacity(truncated))
    decoy = max(v for v in bits if v <= 100000 // 4)
    hidden = min(8192, max(0, int(decoy * 0.05) - 64))
    print('decoy: record bits, estimated hidden bits and text bytes', decoy, hidden, capacity(hidden))
    total = 53280 // 32
    secret = math.ceil(total * 0.5)
    split = [min(v for v in bits if v >= k) for k in (secret, total - secret)]
    print('separate: total, half, classes', total, total / 2, *split)
    print('extension: standard, separate, limit', extension(0), extension(1), 3 << 30)


def samples(lab, folder):
    # Each component is in a separate sequential scan.
    with tempfile.TemporaryDirectory(dir=folder) as temp:
        root = Path(temp)
        script = root / 'scans.txt'
        script.write_text('0; 1; 2;\n')
        data = b'P6\n48 32\n255\n' + bytes(range(256)) * 18
        for factors in ('1x1,1x1,1x1', '2x2,2x2,2x2'):
            path = root / 'sample.jpg'
            encoded = subprocess.run(['cjpeg', '-sample', factors, '-scans', script],
                                     input=data, capture_output=True, check=True)
            path.write_bytes(encoded.stdout)
            subprocess.run(['djpeg', '-strict', path], stdout=subprocess.DEVNULL, check=True)
            row = json.loads(subprocess.check_output([lab, 'admit', path]))
            print('sampling', factors, 'djpeg passed', row.get('refused', row.get('writable')))


if __name__ == '__main__':
    sizes()
    samples(sys.argv[1], sys.argv[2])
