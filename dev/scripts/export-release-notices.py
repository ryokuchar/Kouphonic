"""Export the readable notice payload for a release without building the application."""
import argparse
import hashlib
import json
from pathlib import Path
import shutil

from private_output import private_output


ROOT = Path(__file__).resolve().parents[2]
BASE = ROOT / 'assets/licenses'


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--output', type=Path, required=True)
    args = parser.parse_args()
    output = private_output(args.output, area='build', fresh=True)
    catalog = json.loads((BASE / 'catalog.json').read_text(encoding='utf-8'))
    texts = {}
    for digest, item in catalog['objects'].items():
        if len(digest) != 64 or any(c not in '0123456789abcdef' for c in digest):
            raise ValueError('Invalid notice identity')
        text = (BASE / 'text' / (digest + '.txt')).read_bytes()
        if len(text) != item['bytes'] or hashlib.sha256(text).hexdigest() != digest:
            raise ValueError(f'Notice identity differs from the inventory: {digest}')
        text.decode('utf-8')
        texts[digest] = text

    index = ['Kouphonic third-party notices', '']
    for entry in catalog['entries']:
        index.extend((f"{entry['name']} {entry['version']} ({entry['selected']})", entry['scope']))
        for notice in entry['texts']:
            digest = notice['sha256']
            if digest not in texts:
                raise ValueError(f'Missing text for {entry["name"]}: {digest}')
            index.append(f"  {notice['title']}  text/{digest}.txt")
        index.append('')
    index.extend(('Additional notices',
                  '  Rust 1.99.0 library and runtime  rust/COPYRIGHT-library.html',
                  '  Unicode 16 case folding  unicode/CaseFolding-16.0.0.txt',
                  '  Unicode license  unicode/Unicode-license.txt',
                  '  FFmpeg combined work  ffmpeg/Kouphonic-combined-NOTICE.txt',
                  '  FFmpeg upstream notices  ffmpeg/LICENSE.md',
                  '  Opus  opus/COPYING',
                  '  Field icons  assets/FIELD_ICONS_NOTICE.txt'))

    output.mkdir(parents=True, exist_ok=False)
    (output / 'text').mkdir()
    for digest, text in texts.items():
        (output / 'text' / (digest + '.txt')).write_bytes(text)
    (output / 'INDEX.txt').write_text('\n'.join(index) + '\n', encoding='utf-8')
    shutil.copyfile(BASE / 'catalog.json', output / 'catalog.json')
    for area in ('rust', 'unicode'):
        shutil.copytree(BASE / 'distribution' / area, output / area)
    for source, target in (
        ('LICENSE', 'LICENSE'),
        ('assets/licenses/native-combined-NOTICE.txt', 'ffmpeg/Kouphonic-combined-NOTICE.txt'),
        ('native/build-inputs/source/LICENSE.md', 'ffmpeg/LICENSE.md'),
        ('native/build-inputs/source/COPYING.GPLv3', 'ffmpeg/COPYING.GPLv3'),
        ('native/build-inputs/source/COPYING.LGPLv2.1', 'ffmpeg/COPYING.LGPLv2.1'),
        ('native/build-inputs/opus-source/COPYING', 'opus/COPYING'),
        ('assets/icons/FIELD_ICONS_NOTICE.txt', 'assets/FIELD_ICONS_NOTICE.txt'),
    ):
        destination = output / target
        destination.parent.mkdir(exist_ok=True)
        shutil.copyfile(ROOT / source, destination)
    print(f'Exported {len(catalog["entries"])} entries and {len(texts)} exact notice texts.')


if __name__ == '__main__':
    main()
