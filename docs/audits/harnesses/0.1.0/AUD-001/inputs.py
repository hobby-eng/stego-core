"""Inventory the audited tree, generated reference and offline registry inputs from the crate root."""

import hashlib
import os
import re
import subprocess
import sys
import tomllib
from pathlib import Path

COMMIT = '22579eb50b0b66d8b9f137f1b57ac306ef3f2e09'


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def area(path):
    for pattern, label in [
        ('src/jpeg/container|src/inspect|src/notice|tests/(container|raw_file)', 'container'),
        ('src/jpeg|tests/(data|progressive|restarts|as_found|length)', 'JPEG'),
        ('src/(algorithm|coding|sites|length|tuning|research|profile)|lab/src|tests/(reference|research)', 'models and lab'),
        ('src/(lib|strict|memory|plain|random|progress|password|keys|self_test)|tests/(strict|progress)', 'runtime'),
        ('src/|tests/', 'records and jobs'),
        ('docs/|.*[.]md$', 'documentation'),
        ('wasm/|fuzz/|xtask/', 'tools and runners'),
    ]:
        if re.match(pattern, path):
            return label
    return 'build and distribution'


def collect(folder):
    def git(*args):
        return subprocess.check_output(['git', *args]).decode().strip()

    if git('rev-parse', 'HEAD') != COMMIT or git('diff', '--name-only', 'HEAD'):
        raise SystemExit('Use the unmodified audited revision')
    names = git('ls-tree', '-r', '--name-only', 'HEAD').splitlines()
    with (folder / 'inventory.tsv').open('w') as out:
        print('path', 'sha256', 'trace', sep='\t', file=out)
        for name in names:
            print(name, digest(Path(name)), area(name), sep='\t', file=out)
    group = ''
    with (folder / 'public-api.tsv').open('w') as out:
        print('line', 'group', 'item', 'form', sep='\t', file=out)
        for n, line in enumerate(Path('docs/API.md').read_text().splitlines(), 1):
            if line.startswith('## '):
                group = line[3:].strip(chr(96))
            match = re.fullmatch(r'(###|####) \x60([^\x60]+)\x60(?: \((.+)\))?', line)
            if match:
                kind = match[3] or ('member' if match[1] == '####' else 're-export')
                print(n, group, match[2], kind, sep='\t', file=out)
            elif line.startswith('stego-lab '):
                print(n, group, line, 'CLI', sep='\t', file=out)
    with (folder / 'other-operations.tsv').open('w') as out:
        print('source', 'line', 'form', 'operation', sep='\t', file=out)
        for source, entry, kind, ops in [
            ('lab/src/main.rs', 'fn run(', 'CLI', ['help', '--help', '--version']),
            ('xtask/src/main.rs', 'fn main(', 'developer', ['cargo xtask api', 'cargo xtask api --check']),
            ('wasm/src/lib.rs', 'pub extern "C" fn ', 'WASM', ['known_answers', 'round_trip',
                                                               'memory_limit', 'strict_mode']),
        ]:
            lines = Path(source).read_text().splitlines()
            for op in ops:
                prefix = entry + op if kind == 'WASM' else entry
                number = next(i for i, line in enumerate(lines, 1) if line.startswith(prefix))
                if not any(op.split()[-1] in line for line in lines):
                    raise ValueError(op)
                print(source, number, kind, op, sep='\t', file=out)
    cache = Path(os.environ['CARGO_HOME']) / 'registry/cache'
    seen = {}
    with (folder / 'dependencies.tsv').open('w') as out:
        print('package', 'version', 'sha256', 'locks', 'archive', sep='\t', file=out)
        for lock in ('Cargo.lock', 'wasm/Cargo.lock', 'fuzz/Cargo.lock'):
            for pkg in tomllib.loads(Path(lock).read_text())['package']:
                if 'source' not in pkg:
                    continue
                if pkg['source'] != 'registry+https://github.com/rust-lang/crates.io-index':
                    raise SystemExit('Unexpected registry')
                k = (pkg['name'], pkg['version'], pkg['checksum'])
                seen.setdefault(k, []).append(lock)
        for (name, version, sha), locks in sorted(seen.items()):
            paths = list(cache.glob(f'*/{name}-{version}.crate'))
            state = 'absent' if not paths else 'verified' if all(digest(p) == sha for p in paths) else 'different'
            print(name, version, sha, ','.join(locks), state, sep='\t', file=out)


if __name__ == '__main__':
    collect(Path(sys.argv[1]))
