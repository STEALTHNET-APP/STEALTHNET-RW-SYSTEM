import os
import re
import struct
import sys

PER_NOTE = 3
WIDTH = 1600
WEIGHT = 200 * 1024
IMAGE = re.compile(r'!\[([^\[\]]*)\]\(([^\s()]+)\)')
LINE = re.compile(r'(?:!\[[^\[\]]*\]\([^\s()]+\)\s*)+')
NAME = re.compile(r'media/([a-z0-9][a-z0-9.-]*\.(?:jpg|jpeg|png))')
SOF = {0xC0, 0xC1, 0xC2, 0xC3, 0xC5, 0xC6, 0xC7, 0xC9, 0xCA, 0xCB, 0xCD, 0xCE, 0xCF}


def size(data):
    if data[:8] == b'\x89PNG\r\n\x1a\n' and data[12:16] == b'IHDR':
        width, height = struct.unpack('>II', data[16:24])
        return 'png', width, height
    if data[:3] != b'\xff\xd8\xff':
        return None, 0, 0
    i = 2
    while i + 9 < len(data):
        if data[i] != 0xFF:
            return None, 0, 0
        marker = data[i + 1]
        if marker == 0xFF:
            i += 1
            continue
        if marker in (0xD8, 0x01) or 0xD0 <= marker <= 0xD7:
            i += 2
            continue
        length = struct.unpack('>H', data[i + 2:i + 4])[0]
        if marker in SOF:
            height, width = struct.unpack('>HH', data[i + 5:i + 9])
            return 'jpg', width, height
        i += 2 + length
    return None, 0, 0


def problems(root):
    folder = os.path.join(root, 'docs', 'changes')
    media = os.path.join(folder, 'media')
    found, used = [], set()
    for name in sorted(os.listdir(folder)):
        if not name.endswith('.md') or name == 'README.md':
            continue
        with open(os.path.join(folder, name), encoding='utf-8') as file:
            text = file.read()
        count = 0
        for line in text.split('\n'):
            if '![' not in line:
                continue
            if not LINE.fullmatch(line.strip()):
                found.append(f'{name}: картинка не на отдельной строке: {line.strip()}')
                continue
            for alt, path in IMAGE.findall(line):
                count += 1
                match = NAME.fullmatch(path)
                if not alt.strip():
                    found.append(f'{name}: у картинки {path} нет подписи')
                if not match:
                    found.append(f'{name}: картинка {path} должна лежать в media/, имя из строчных латинских букв, цифр, точек и дефисов, .jpg или .png')
                    continue
                used.add(match.group(1))
                if not os.path.isfile(os.path.join(media, match.group(1))):
                    found.append(f'{name}: нет файла {path}')
        if count > PER_NOTE:
            found.append(f'{name}: {count} картинок, можно не больше {PER_NOTE}')
    files = sorted(os.listdir(media)) if os.path.isdir(media) else []
    for name in files:
        path = os.path.join(media, name)
        if not os.path.isfile(path):
            found.append(f'media/{name}: в media/ только файлы, без папок')
            continue
        if name not in used:
            found.append(f'media/{name}: на картинку не ссылается ни одна заметка')
        with open(path, 'rb') as file:
            data = file.read()
        kind, width, height = size(data)
        extension = name.rsplit('.', 1)[-1].replace('jpeg', 'jpg')
        if kind is None:
            found.append(f'media/{name}: не JPEG и не PNG')
        elif kind != extension:
            found.append(f'media/{name}: внутри {kind.upper()}, а расширение .{extension}')
        if width > WIDTH:
            found.append(f'media/{name}: ширина {width} px, можно до {WIDTH}')
        if width and (width + height > 10000 or max(width, height) > 20 * min(width, height)):
            found.append(f'media/{name}: {width}×{height} px, Telegram не примет такие пропорции')
        if len(data) > WEIGHT:
            found.append(f'media/{name}: {len(data) // 1024} КБ, можно до {WEIGHT // 1024}')
    return found


if __name__ == '__main__':
    here = os.path.dirname(os.path.abspath(__file__))
    result = problems(os.path.abspath(os.path.join(here, '..', '..')))
    for line in result:
        print(line)
    sys.exit(1 if result else 0)
