#!/usr/bin/env python3
"""Keep release build signing invocations explicitly ad-hoc."""
import pathlib, re, sys
paths = sys.argv[1:] or ['tools/build-release.sh', 'tools/release-signature.sh']
for name in paths:
    for number, line in enumerate(pathlib.Path(name).read_text().splitlines(), 1):
        line = line.split('#', 1)[0].strip()
        if not re.search(r'\bcodesign\b', line):
            continue
        if re.search(r'(?<![\w-])(?:--sign|-s)(?:\s|=)', line):
            if (not re.search(r'\bcodesign --force --sign - --identifier ', line) or
                    len(re.findall(r'(?<![\w-])(?:--sign|-s)(?:\s|=)', line)) != 1):
                raise SystemExit(f'{name}:{number}: only explicit ad-hoc signing is allowed')
        elif not re.search(r'\bcodesign (?:-dv|--remove-signature|--verify|-d\s)', line):
            raise SystemExit(f'{name}:{number}: unrecognized codesign operation')
print('PASS release signing is ad-hoc only')
