"""Exercise the measurement CLI with the repository's public fixture."""

import json
import struct
import subprocess
import sys
import tempfile
from pathlib import Path


def require(ok):
    if not ok:
        raise ValueError('unexpected command result')


def main():
    lab = Path(sys.argv[1]).resolve()
    source = Path('tests/data/progressive.jpg')
    profile = 'standard/frozen1/juniward'

    def run(*args):
        return subprocess.check_output([lab, *args])

    require(run('help') == run('--help'))
    print(run('--version').decode().strip())
    with tempfile.TemporaryDirectory(dir=sys.argv[2]) as temp:
        path = Path(temp) / 'tail.jpg'
        path.write_bytes(source.read_bytes() + b'data of a kind not known')
        normal, tail = [json.loads(line) for line in run('admit', source, path).splitlines()]
        for item in (normal, tail):
            print('admit', *(item[k] for k in ('after_image', 'writable', 'length_kept', 'as_found')))
        beta = Path(temp) / 'map'
        data = json.loads(run('selection', source, profile, '0.05', beta))
        values = beta.read_bytes()
        require(0 < len(values) == 4 * data['coefficients'])
        require(all(0 <= p <= 1 for p, in struct.iter_unpack('<f', values)))
        print('selection', data['coefficients'])
        result = json.loads(run('code', source, profile, '0.05', '7', '10/1024'))
        row, = result['codes']
        require(row['read_back'] and row['as_written'])
        print('code', row['read_back'], row['as_written'])


if __name__ == '__main__':
    main()
