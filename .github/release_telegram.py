import html
import json
import os
import re
import subprocess
import sys
import time
import urllib.error
import urllib.request
import uuid

API = 'https://api.telegram.org'
LIMIT = 4096
CAPTION = 1024
ALBUM = 10
PHOTO_MAX = 10 * 1024 * 1024
HEAD = '🆕 <b>STEALTHNET-RW {}</b>'
UPDATE = 'Обновить: «Настройки → Обновления» или <code>sudo stealthnet update</code>'
CHANGES = '<a href="{}">Изменения в коде</a>'
COMPARE = re.compile(r'\[Изменения в коде[^\]]*\]\((https?://[^\s()]+)\)')
SECTION = re.compile(r'##\s+(.*?)(?:\s+#+)?\s*')
SUBHEAD = re.compile(r'#{3,6}\s+(.*?)(?:\s+#+)?\s*')
ITEM = re.compile(r'(\s*)[-*+]\s+(.*)')
LINK = re.compile(r'\[((?:[^\[\]`]|`[^`]*`)*)\]\(([^\s()]+)\)')
IMAGE = re.compile(r'!\[([^\[\]]*)\]\(([^\s()]+)\)')
IMAGES = re.compile(r'(?:!\[[^\[\]]*\]\([^\s()]+\)\s*)+')
WEB = re.compile(r'https?://', re.I)
QUOTE_EDGE = re.compile(r'(<blockquote expandable>)\n+|\n+(?=</blockquote>)')
SCHEME = re.compile(r'(?:https?|tg)://|mailto:', re.I)
TAG = re.compile(r'<[^>]*>')
TAG_NAME = re.compile(r'v\d+(?:\.\d+)+')
PUNCT = '!"#$%&\'()*+,-./:;<=>?@[\\]^_`{|}~'


class Failure(Exception):
    pass


def escape(text):
    return text.replace('&', '&amp;').replace('<', '&lt;').replace('>', '&gt;')


def attr(text):
    return escape(text).replace('"', '&quot;')


def units(text):
    return len(text.encode('utf-16-le')) // 2


def visible(text):
    return units(html.unescape(TAG.sub('', text)))


def code_text(text):
    text = text.replace('\n', ' ')
    if len(text) > 1 and text[0] == ' ' and text[-1] == ' ' and text.strip():
        text = text[1:-1]
    return text


def tokens(text):
    out, plain, i = [], '', 0
    while i < len(text):
        char = text[i]
        if char == '\\' and i + 1 < len(text) and text[i + 1] in PUNCT:
            plain += text[i + 1]
            i += 2
            continue
        if char == '`':
            end = i
            while end < len(text) and text[end] == '`':
                end += 1
            close = re.compile('(?<!`)' + text[i:end] + '(?!`)').search(text, end)
            if not close:
                plain += text[i:end]
                i = end
                continue
            token, i = ('code', code_text(text[end:close.start()])), close.end()
        elif char == '[' and (match := LINK.match(text, i)):
            token, i = ('link', match.group(1), match.group(2)), match.end()
        elif text.startswith('**', i):
            token, i = ('star',), i + 2
        else:
            plain += char
            i += 1
            continue
        if plain:
            out.append(('text', plain))
            plain = ''
        out.append(token)
    if plain:
        out.append(('text', plain))
    return out


def wrap(text, bold):
    return '<b>' + text + '</b>' if bold and text.strip() else text


def link(label, url, bold):
    shown = ''.join(escape(part[1]) for part in tokens(label) if part[0] in ('text', 'code')) or escape(url)
    if not SCHEME.match(url):
        return wrap(shown, bold)
    return '<a href="' + attr(url) + '">' + wrap(shown, bold) + '</a>'


def inline(text, title=False):
    parts = tokens(text)
    if title:
        parts = [part for part in parts if part[0] != 'star']
    else:
        stars = [n for n, part in enumerate(parts) if part[0] == 'star']
        if len(stars) % 2:
            parts[stars[-1]] = ('text', '**')
    merged = []
    for part in parts:
        if part[0] == 'text' and merged and merged[-1][0] == 'text':
            merged[-1] = ('text', merged[-1][1] + part[1])
        else:
            merged.append(part)
    out, bold = [], title
    for part in merged:
        if part[0] == 'star':
            bold = not bold
        elif part[0] == 'code':
            out.append('<code>' + escape(part[1]) + '</code>')
        elif part[0] == 'link':
            out.append(link(part[1], part[2], bold))
        else:
            out.append(wrap(escape(part[1]), bold))
    return ''.join(out)


def parse(body):
    lines = body.replace('\r\n', '\n').replace('\r', '\n').split('\n')
    while lines and not lines[-1].strip():
        lines.pop()
    compare = None
    if lines:
        match = COMPARE.fullmatch(lines[-1].strip())
        if match:
            compare = match.group(1)
            lines.pop()
    sections = []
    for line in lines:
        if IMAGES.fullmatch(line.strip()):
            continue
        match = SECTION.fullmatch(line.rstrip())
        if match:
            sections.append((match.group(1), []))
        elif sections:
            sections[-1][1].append(line)
        elif line.strip():
            sections.append(('', [line]))
    return sections, compare


def quote_lines(lines, keep_heads=False):
    out, gap, after_head, held = [], False, False, []
    for line in lines:
        text = line.strip()
        if not text:
            gap = bool(out or held) and not after_head
            continue
        if gap:
            held.append('')
        gap = False
        item = ITEM.fullmatch(line.rstrip())
        head = SUBHEAD.fullmatch(text)
        after_head = bool(head)
        if item:
            held.append(item.group(1) + '• ' + inline(item.group(2)))
        elif head:
            held.append(inline(head.group(1), title=True))
        else:
            held.append(inline(text))
        if not keep_heads:
            out.extend(held)
            held = []
        elif not head:
            out.append('\n'.join(held))
            held = []
    if held:
        out.append('\n'.join(held))
    return out


def cut(line, room):
    pieces, current = [], ''
    for word in re.findall(r'\S+\s*', html.unescape(TAG.sub('', line))):
        if units(current + word.rstrip()) <= room:
            current += word
            continue
        if current.strip():
            pieces.append(current)
        while units(word.rstrip()) > room:
            size = room
            while units(word[:size]) > room:
                size -= 1
            pieces.append(word[:size])
            word = word[size:]
        current = word
    if current.strip():
        pieces.append(current)
    return [escape(piece.strip()) for piece in pieces]


def block(title, lines):
    parts = [title] if title else []
    if lines:
        parts.append('<blockquote expandable>' + '\n'.join(lines) + '</blockquote>')
    return '\n'.join(parts)


def section_blocks(title, lines, budget):
    if title and visible(title) > budget // 2:
        title = '<b>' + cut(title, budget // 2)[0] + '</b>'
    whole = block(title, lines)
    if not whole or visible(whole) <= budget:
        return [whole] if whole else []
    room = budget - (visible(title) + 1 if title else 0)
    pieces = []
    for line in lines:
        pieces.extend(cut(line, room) if visible(line) > room else [line])
    blocks, chunk = [], []
    for piece in pieces:
        if chunk and visible(block(title, chunk + [piece])) > budget:
            blocks.append(block(title, chunk))
            chunk = []
        chunk.append(piece)
    if chunk:
        blocks.append(block(title, chunk))
    return blocks


def pack(head, blocks, foot, limit):
    messages = [[head]]
    for item in blocks:
        if visible('\n\n'.join(messages[-1] + [item])) <= limit:
            messages[-1].append(item)
        else:
            messages.append([item])
    last = messages[-1]
    if visible('\n\n'.join(last + [foot])) <= limit:
        last.append(foot)
    elif len(last) > (2 if len(messages) == 1 else 1):
        messages.append([last.pop(), foot])
    else:
        messages.append([foot])
    return ['\n\n'.join(parts) for parts in messages]


def pictures(body):
    found = []
    for line in body.replace('\r\n', '\n').replace('\r', '\n').split('\n'):
        if IMAGES.fullmatch(line.strip()):
            found.extend(IMAGE.findall(line))
    return found


def frame(version, body, keep_heads=False):
    sections, compare = parse(body)
    head = HEAD.format(escape(version))
    foot = UPDATE + ('\n' + CHANGES.format(attr(compare)) if compare else '')
    parts = [(inline(title, title=True) if title else '', quote_lines(lines, keep_heads)) for title, lines in sections]
    return head, parts, foot


def render(version, body, limit=LIMIT):
    head, parts, foot = frame(version, body)
    budget = limit - max(visible(head), visible(foot)) - 2
    blocks = []
    for title, lines in parts:
        blocks.extend(section_blocks(title, lines, budget))
    return pack(head, blocks, foot, limit)


def album_texts(version, body, caption=CAPTION, limit=LIMIT):
    head, parts, foot = frame(version, body, keep_heads=True)
    budget = limit - max(visible(head), visible(foot)) - 2
    blocks = []
    for title, lines in parts:
        blocks.extend(section_blocks(title, lines, budget))
    whole = '\n\n'.join([head] + blocks + [foot])
    if visible(whole) <= caption:
        return [whole]
    first, rest = [head], list(blocks)
    while rest and visible('\n\n'.join(first + [rest[0]])) <= caption:
        first.append(rest.pop(0))
    if len(first) == 1 and parts:
        room = caption - visible(head) - 2
        title, lines = parts[0]
        pieces = section_blocks(title, lines, room) if room > 0 else []
        if pieces and visible(pieces[0]) <= room:
            first.append(pieces[0])
            rest = pieces[1:] + blocks[len(section_blocks(title, lines, budget)):]
    elif not rest and len(first) > 2:
        rest.append(first.pop())
    tail = pack(rest[0], rest[1:], foot, limit) if rest else [foot]
    return [QUOTE_EDGE.sub(r'\1', text) for text in ['\n\n'.join(first)] + tail]


def tag_of(value):
    value = value.strip()
    if value[:1].isdigit():
        value = 'v' + value
    if not TAG_NAME.fullmatch(value):
        raise Failure('нужен тег релиза вида v0.1.123, а не ' + value)
    return value


def release_body(tag):
    for attempt in range(1, 4):
        result = subprocess.run(['gh', 'release', 'view', tag, '--json', 'body', '--jq', '.body'], capture_output=True, text=True)
        if result.returncode == 0:
            return result.stdout
        if attempt < 3:
            time.sleep(10)
    raise Failure('релиз ' + tag + ' не прочитан: ' + result.stderr.strip())


def form(payload, files):
    boundary = uuid.uuid4().hex
    out = []
    for name, value in payload.items():
        text = value if isinstance(value, str) else json.dumps(value, ensure_ascii=False)
        out.append(f'--{boundary}\r\nContent-Disposition: form-data; name="{name}"\r\n\r\n'.encode() + text.encode() + b'\r\n')
    for name, (filename, data) in files.items():
        out.append(
            f'--{boundary}\r\nContent-Disposition: form-data; name="{name}"; filename="{filename}"\r\n'
            f'Content-Type: application/octet-stream\r\n\r\n'.encode() + data + b'\r\n'
        )
    out.append(f'--{boundary}--\r\n'.encode())
    return b''.join(out), 'multipart/form-data; boundary=' + boundary


def call(token, payload, method='sendMessage', files=None):
    if files:
        data, kind = form(payload, files)
    else:
        data, kind = json.dumps(payload).encode(), 'application/json'
    request = urllib.request.Request(API + '/bot' + token + '/' + method, data=data, headers={'Content-Type': kind})
    try:
        with urllib.request.urlopen(request, timeout=30) as response:
            return json.load(response)
    except urllib.error.HTTPError as error:
        with error:
            try:
                return json.load(error)
            except ValueError:
                return {'ok': False, 'error_code': error.code, 'description': str(error.reason)}


def post(token, payload, method='sendMessage', files=None):
    for attempt in range(1, 5):
        try:
            answer = call(token, payload, method, files)
        except urllib.error.URLError as error:
            answer = {'ok': False, 'description': 'нет связи с Telegram: ' + str(error.reason)}
            wait = 5 * attempt
        else:
            wait = (answer.get('parameters') or {}).get('retry_after')
            if wait is None and (answer.get('error_code') or 0) >= 500:
                wait = 5 * attempt
        if answer.get('ok') or wait is None or attempt == 4:
            return answer
        time.sleep(min(int(wait), 60))


def reason(answer):
    code = answer.get('error_code')
    return (str(code) + ' ' if code else '') + str(answer.get('description') or answer)


def warn(text):
    token = os.environ.get('TG_RELEASE_BOT_TOKEN', '').strip()
    if token:
        text = text.replace(token, '***')
    print('::warning title=Telegram::' + ' '.join(text.split()).replace('%', '%25'))


def image_kind(data):
    if data[:3] == b'\xff\xd8\xff':
        return 'jpg'
    if data[:8] == b'\x89PNG\r\n\x1a\n':
        return 'png'
    return None


def download(url):
    error = None
    for attempt in range(1, 4):
        try:
            with urllib.request.urlopen(urllib.request.Request(url), timeout=30) as response:
                data = response.read(PHOTO_MAX + 1)
        except (urllib.error.URLError, OSError) as failure:
            error = str(getattr(failure, 'reason', failure))
            if isinstance(failure, urllib.error.HTTPError):
                failure.close()
                if failure.code < 500:
                    break
            if attempt < 3:
                time.sleep(5 * attempt)
            continue
        if len(data) > PHOTO_MAX:
            return None, 'больше 10 МБ'
        if not image_kind(data):
            return None, 'не JPEG и не PNG'
        return data, None
    return None, error or 'не загружена'


def album(tag, found):
    if len(found) > ALBUM:
        print(f'{tag}: в альбоме {ALBUM} картинок из {len(found)}, остальные видны на странице выпуска: '
              + ', '.join(url for _, url in found[ALBUM:]))
    photos = []
    for alt, url in found[:ALBUM]:
        if not WEB.match(url):
            warn(f'{tag}: картинка {url} пропущена: нужен адрес http(s)')
            continue
        data, error = download(url)
        if data is None:
            warn(f'{tag}: картинка {url} пропущена: {error}')
            continue
        photos.append((f'photo{len(photos)}.{image_kind(data)}', data))
    return photos


def send_album(token, base, photos, caption):
    head = {key: value for key, value in base.items() if key in ('chat_id', 'message_thread_id')}
    if len(photos) == 1:
        payload = dict(head, photo='attach://photo0', caption=caption, parse_mode='HTML')
        return post(token, payload, 'sendPhoto', {'photo0': photos[0]})
    media = [{'type': 'photo', 'media': f'attach://photo{n}'} for n in range(len(photos))]
    media[0].update(caption=caption, parse_mode='HTML')
    payload = dict(head, media=media)
    return post(token, payload, 'sendMediaGroup', {f'photo{n}': photo for n, photo in enumerate(photos)})


def send(tag):
    token = os.environ.get('TG_RELEASE_BOT_TOKEN', '').strip()
    chat = os.environ.get('TG_RELEASE_CHAT_ID', '').strip()
    thread = os.environ.get('TG_RELEASE_THREAD_ID', '').strip()
    if not token or not chat:
        print('TG_RELEASE_BOT_TOKEN и TG_RELEASE_CHAT_ID не заданы, в Telegram не отправляется')
        return 0
    base = {'chat_id': chat, 'parse_mode': 'HTML', 'link_preview_options': {'is_disabled': True}}
    if thread:
        base['message_thread_id'] = int(thread)
    body = release_body(tag)
    messages = render(tag[1:], body)
    photos = album(tag, pictures(body))
    if photos:
        texts = album_texts(tag[1:], body)
        answer = send_album(token, base, photos, texts[0])
        if answer.get('ok'):
            sent = answer['result']
            first = sent[0] if isinstance(sent, list) else sent
            print(f'{tag}: картинки с подписью отправлены ({len(photos)}), message_id {first["message_id"]}')
            messages = texts[1:]
            if messages:
                time.sleep(1)
        else:
            warn(f'{tag}: альбом не отправлен, уходит только текст: {reason(answer)}')
    for number, text in enumerate(messages, 1):
        if number > 1:
            time.sleep(1)
        answer = post(token, dict(base, text=text))
        if not answer.get('ok'):
            raise Failure(f'{tag}: сообщение {number} из {len(messages)} не отправлено: {reason(answer)}')
        print(f'{tag}: сообщение {number} из {len(messages)} отправлено, message_id {answer["result"]["message_id"]}')
    return 0


def show(tag, path):
    if path:
        with open(path, encoding='utf-8') as file:
            body = file.read()
    else:
        body = release_body(tag)
    found = pictures(body)
    if not found:
        for number, text in enumerate(render(tag[1:], body), 1):
            print(f'--- сообщение {number}, {visible(text)} знаков ---')
            print(text)
        return 0
    print(f'--- альбом, {min(len(found), ALBUM)} из {len(found)} картинок ---')
    for number, (alt, url) in enumerate(found, 1):
        print(f'{number}. {alt} — {url}' + ('' if number <= ALBUM else ' (только на GitHub)'))
    texts = album_texts(tag[1:], body)
    print(f'--- подпись к альбому, {visible(texts[0])} знаков ---')
    print(texts[0])
    for number, text in enumerate(texts[1:], 2):
        print(f'--- сообщение {number}, {visible(text)} знаков ---')
        print(text)
    return 0


def main(args):
    if not (args[:1] == ['send'] and len(args) == 2 or args[:1] == ['show'] and len(args) in (2, 3)):
        print('release_telegram.py send v0.1.N | show v0.1.N [файл с текстом релиза]', file=sys.stderr)
        return 2
    try:
        tag = tag_of(args[1])
        return send(tag) if args[0] == 'send' else show(tag, args[2] if len(args) == 3 else None)
    except Exception as error:
        warn(str(error) if isinstance(error, Failure) else f'{type(error).__name__}: {error}')
        return 1


if __name__ == '__main__':
    sys.exit(main(sys.argv[1:]))
