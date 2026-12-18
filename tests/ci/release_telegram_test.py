import contextlib
import email.parser
import email.policy
import glob
import html.parser
import http.server
import io
import json
import os
import re
import shutil
import struct
import sys
import tempfile
import threading
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.abspath(os.path.join(HERE, '..', '..'))
sys.dont_write_bytecode = True
sys.path.insert(0, os.path.join(ROOT, '.github'))

import release_telegram as rt

sys.path.insert(0, HERE)

import changes_media

ALLOWED = {'b': set(), 'code': set(), 'a': {'href'}, 'blockquote': {'expandable'}}
REPO = 'https://github.com/STEALTHNET-APP/STEALTHNET-RW-SYSTEM'
UPDATE = 'Обновить: «Настройки → Обновления» или <code>sudo stealthnet update</code>'
TOKEN = '123456:secret-token'
METHODS = ('sendMessage', 'sendPhoto', 'sendMediaGroup')


def jpeg(width, height, weight=0):
    data = (b'\xff\xd8\xff\xe0' + struct.pack('>H', 16) + b'JFIF\x00' + bytes(9)
            + b'\xff\xc0' + struct.pack('>HBHHB', 17, 8, height, width, 3) + bytes(9) + b'\xff\xd9')
    return data + bytes(max(0, weight - len(data)))


def png(width, height):
    return b'\x89PNG\r\n\x1a\n' + struct.pack('>I', 13) + b'IHDR' + struct.pack('>II', width, height) + bytes(5)


def sample(tag):
    with open(os.path.join(HERE, 'releases', tag + '.md'), encoding='utf-8') as file:
        return file.read()


def note_body(paths):
    parts = []
    for path in paths:
        with open(path, encoding='utf-8') as file:
            text = file.read()
        first, _, rest = text.partition('\n')
        if first.startswith('# '):
            heading = first[2:]
        else:
            heading, rest = os.path.basename(path)[:-3], text
        parts.append('## ' + heading + '\n\n' + rest.lstrip('\n').rstrip('\n') + '\n\n')
    return ''.join(parts)


class Telegram(html.parser.HTMLParser):
    def __init__(self, text):
        super().__init__(convert_charrefs=True)
        self.stack, self.parts, self.problems = [], [], []
        self.feed(text)
        self.close()
        if self.stack:
            self.problems.append('не закрыты ' + ', '.join(self.stack))
        outside = re.sub(r'<[^>]*>', '', text)
        if re.search(r'[<>]|&(?!(?:amp|lt|gt|quot);)', outside):
            self.problems.append('не экранировано: ' + outside)

    def handle_starttag(self, tag, attrs):
        names = {name for name, _ in attrs}
        if tag not in ALLOWED or not names <= ALLOWED[tag]:
            self.problems.append('лишний тег ' + self.get_starttag_text())
        elif 'code' in self.stack or tag == 'blockquote' and self.stack:
            self.problems.append(tag + ' внутри ' + ', '.join(self.stack))
        elif tag == 'code' and ('b' in self.stack or 'a' in self.stack):
            self.problems.append('code внутри ' + ', '.join(self.stack))
        elif tag == 'a' and not re.match(r'https?://', dict(attrs)['href']):
            self.problems.append('ссылка ' + dict(attrs)['href'])
        self.stack.append(tag)

    def handle_endtag(self, tag):
        if not self.stack or self.stack[-1] != tag:
            self.problems.append('закрыт ' + tag + ' при ' + ', '.join(self.stack))
        else:
            self.stack.pop()

    def handle_data(self, data):
        self.parts.append(data)


class Render(unittest.TestCase):
    def check(self, messages, limit=rt.LIMIT):
        for text in messages:
            parsed = Telegram(text)
            self.assertEqual(parsed.problems, [], text)
            self.assertEqual(rt.units(''.join(parsed.parts)), rt.visible(text))
            self.assertLessEqual(rt.visible(text), limit, text)
        self.assertTrue(messages[0].startswith('🆕 <b>STEALTHNET-RW '))
        self.assertEqual(sum(text.count('🆕') for text in messages), 1)
        self.assertEqual(sum(text.count('Обновить:') for text in messages), 1)
        self.assertTrue(re.search(re.escape(UPDATE) + r'(\n<a href="[^"]+">Изменения в коде</a>)?$', messages[-1]), messages[-1])

    def titles(self, messages):
        return [title for text in messages for title in re.findall(r'(?m)^<b>(.*)</b>\n<blockquote expandable>', text)]

    def bullets(self, messages):
        return sum(len(re.findall(r'(?m)^(?:<blockquote expandable>)?• ', text)) for text in messages)

    def test_release_with_code_and_angle_brackets(self):
        self.assertEqual(rt.render('0.1.448', sample('v0.1.448')), [
            '🆕 <b>STEALTHNET-RW 0.1.448</b>\n'
            '\n'
            '<b>Модули из архива: раздел в карточке клиента, кнопка в боте и награды</b>\n'
            '<blockquote expandable>'
            '• Модуль из архива может показать свой раздел в карточке клиента: он появляется под «Рефералами», с темой админки и высотой по содержимому.\n'
            '• В главном меню бота может появиться кнопка модуля со своим экраном. Её место задаётся на вкладке «Порядок кнопок» в ячейке «Кнопки внешних модулей».\n'
            '• У модуля из архива есть входящий адрес <code>/api/ext/&lt;модуль&gt;/…</code>: сторонний сервис шлёт туда запросы, панель пересылает их модулю. Адрес виден в карточке модуля.\n'
            '• Модуль может выдать клиенту дни, устройства или личный промокод на скидку — ровно один раз на каждую награду. В истории клиента такие действия подписаны названием модуля.\n'
            '• В событии «Покупка выдана» теперь есть оплаченный срок и число докупленных устройств, добавлено событие «Клиент привязал Telegram».'
            '</blockquote>\n'
            '\n'
            + UPDATE + '\n'
            '<a href="' + REPO + '/compare/v0.1.447...v0.1.448">Изменения в коде</a>'
        ])

    def test_release_with_several_sections(self):
        body = sample('v0.1.461')
        messages = rt.render('0.1.461', body)
        self.check(messages)
        self.assertEqual(len(messages), 1)
        self.assertEqual(self.titles(messages), re.findall(r'(?m)^## (.*)$', body))
        self.assertIn('или командой <code>sudo stealthnet update</code>.\n', messages[0])
        self.assertIn('</blockquote>\n\n<b>Обновление из админки: свежая проверка перед установкой</b>\n<blockquote expandable>• Перед', messages[0])
        self.assertEqual(self.bullets(messages), len(re.findall(r'(?m)^- ', body)))

    def test_markdown(self):
        body = (
            '## Ключи `snk_…` и «ёлочки» & <теги>\n'
            '\n'
            '- Код `a < b && c > d`, ссылка [руководство](https://example.com/a?b=1&c="2"), **жирный** и **жирный с `кодом`**.\n'
            '- Без пары: `не код, ** одна звезда, [текст](docs/guide/install.md) и <b>не тег</b> & «ёлочки».\n'
            '- Экранирование: \\*звёздочки\\*, \\` и ``код с ` внутри``.\n'
        )
        messages = rt.render('0.1.1', body)
        self.check(messages)
        self.assertEqual(messages, [
            '🆕 <b>STEALTHNET-RW 0.1.1</b>\n'
            '\n'
            '<b>Ключи </b><code>snk_…</code><b> и «ёлочки» &amp; &lt;теги&gt;</b>\n'
            '<blockquote expandable>'
            '• Код <code>a &lt; b &amp;&amp; c &gt; d</code>, ссылка <a href="https://example.com/a?b=1&amp;c=&quot;2&quot;">руководство</a>, <b>жирный</b> и <b>жирный с </b><code>кодом</code>.\n'
            '• Без пары: `не код, ** одна звезда, текст и &lt;b&gt;не тег&lt;/b&gt; &amp; «ёлочки».\n'
            '• Экранирование: *звёздочки*, ` и <code>код с ` внутри</code>.'
            '</blockquote>\n'
            '\n'
            + UPDATE
        ])

    def test_subheadings_and_paragraphs(self):
        body = '## Первый релиз\n\nВсё, что есть.\n\n### Установка\n\n- Один.\n- Два.\n\n\n### Бот\n\n- Три.\n\n'
        self.assertEqual(rt.render('0.1.83', body)[0].split('\n\n', 1)[1], (
            '<b>Первый релиз</b>\n'
            '<blockquote expandable>Всё, что есть.\n\n<b>Установка</b>\n• Один.\n• Два.\n\n<b>Бот</b>\n• Три.</blockquote>\n'
            '\n'
            + UPDATE
        ))

    def test_windows_line_breaks(self):
        body = sample('v0.1.462')
        self.assertEqual(rt.render('0.1.462', body.replace('\n', '\r\n')), rt.render('0.1.462', body))

    def test_long_release_keeps_sections_whole(self):
        body = sample('v0.1.335')
        messages = rt.render('0.1.335', body)
        self.check(messages)
        self.assertGreater(len(messages), 2)
        self.assertEqual(self.titles(messages), re.findall(r'(?m)^## (.*)$', body))
        self.assertEqual(self.bullets(messages), len(re.findall(r'(?m)^- ', body)))
        self.assertTrue(all(text.startswith('<b>') for text in messages[1:]))
        self.assertTrue(messages[-1].endswith('<a href="' + REPO + '/compare/v0.1.305...v0.1.335">Изменения в коде</a>'))
        for first, second in zip(messages, messages[1:]):
            self.assertGreater(rt.visible(first + '\n\n' + second.split('\n\n')[0]), rt.LIMIT)

    def test_small_limits(self):
        body = sample('v0.1.461')
        titles = re.findall(r'(?m)^## (.*)$', body)
        for limit in range(700, 3200, 23):
            messages = rt.render('0.1.461', body, limit)
            self.check(messages, limit)
            found = self.titles(messages)
            self.assertEqual(sorted(set(found), key=found.index), titles)
            self.assertEqual(found, sorted(found, key=titles.index))
            last = messages[-1].split('\n\n')
            self.assertTrue(len(last) > 1 or len(messages) == 2 and len(messages[0].split('\n\n')) == 2, (limit, messages))

    def test_section_longer_than_message(self):
        items = ['Пункт %d: ' % n + 'слово ' * 30 for n in range(60)]
        body = '## Большой раздел\n\n' + ''.join('- ' + item + '\n' for item in items) + '\n## Маленький\n\n- Последний.\n'
        messages = rt.render('0.1.2', body)
        self.check(messages)
        self.assertGreater(len(messages), 2)
        found = [line[2:] for text in messages for line in ''.join(Telegram(text).parts).split('\n') if line.startswith('• Пункт')]
        self.assertEqual(found, [item.strip() for item in items])
        self.assertEqual(self.titles(messages)[-1], 'Маленький')
        self.assertEqual(set(self.titles(messages)[:-1]), {'Большой раздел'})

    def test_item_longer_than_message(self):
        words = ['слово%d' % n for n in range(1500)]
        body = '## Раздел\n\n- Начало `код` ' + ' '.join(words) + ' ' + 'ж' * 5000 + ' ' + '😀' * 3000 + '\n'
        messages = rt.render('0.1.3', body)
        self.check(messages)
        text = ''.join(''.join(Telegram(message).parts) for message in messages)
        self.assertEqual(re.findall(r'слово\d+', text), words)
        self.assertEqual(text.count('ж'), 5000)
        self.assertEqual(text.count('😀'), 3000)
        self.assertIn('• Начало код слово0', text)

    def test_every_note(self):
        paths = sorted(path for path in glob.glob(os.path.join(ROOT, 'docs', 'changes', '*.md')) if not path.endswith('README.md'))
        self.assertTrue(paths)
        for path in paths:
            body = note_body([path])
            messages = rt.render('0.1.9', body)
            self.check(messages)
            self.assertEqual(len(messages), 1, path)
            self.assertEqual(self.bullets(messages), len(re.findall(r'(?m)^- ', body)), path)
        body = note_body(paths) + '[Изменения в коде с v0.1.1](' + REPO + '/compare/v0.1.1...v0.1.9)\n'
        messages = rt.render('0.1.9', body)
        self.check(messages)
        self.assertGreater(len(messages), 10)
        self.assertEqual(sum(text.count('<blockquote expandable>') for text in messages), len(paths))
        self.assertEqual(self.bullets(messages), len(re.findall(r'(?m)^- ', body)))

    def test_first_release_has_no_compare_link(self):
        messages = rt.render('0.1.83', '## Первый релиз\n\n- Всё сразу.\n')
        self.assertTrue(messages[0].endswith('</blockquote>\n\n' + UPDATE))


PICTURE_NOTE = (
    '## Видео в рассылках на сайте\n'
    '\n'
    '- В рассылку можно добавить видео.\n'
    '- Обложку можно выбрать кадром из ролика.\n'
    '\n'
    '![Настройка рассылки](https://example.com/media/a-1.jpg)\n'
    '![Лента в кабинете](https://example.com/media/a-2.jpg) ![Телефон](https://example.com/media/a-3.jpg)\n'
    '\n'
)
COMPARE = '[Изменения в коде с v0.1.739](' + REPO + '/compare/v0.1.739...v0.1.740)\n'


def long_note(title, count, size=180):
    return '## ' + title + '\n\n' + ''.join('- Пункт ' + str(n) + ' ' + 'слово ' * (size // 6) + '\n' for n in range(count)) + '\n'


class Album(unittest.TestCase):
    def check(self, texts):
        Render.check(self, texts)
        self.assertLessEqual(rt.visible(texts[0]), rt.CAPTION, texts[0])

    def test_pictures_are_taken_from_their_own_lines(self):
        body = PICTURE_NOTE + '- Текст со ссылкой ![не картинка](https://example.com/x.jpg) внутри.\n' + COMPARE
        self.assertEqual(rt.pictures(body), [
            ('Настройка рассылки', 'https://example.com/media/a-1.jpg'),
            ('Лента в кабинете', 'https://example.com/media/a-2.jpg'),
            ('Телефон', 'https://example.com/media/a-3.jpg'),
        ])
        text = '\n'.join(rt.render('0.1.740', body))
        self.assertNotIn('a-1.jpg', text)
        self.assertNotIn('a-3.jpg', text)
        self.assertIn('Текст со ссылкой !', text)

    def test_pictures_do_not_change_the_text(self):
        body = PICTURE_NOTE + COMPARE
        plain = re.sub(r'(?m)^!\[.*\n', '', body)
        self.assertEqual(rt.render('0.1.740', body), rt.render('0.1.740', plain))

    def test_short_release_fits_in_the_caption(self):
        body = PICTURE_NOTE + COMPARE
        texts = rt.album_texts('0.1.740', body)
        self.check(texts)
        self.assertEqual(texts, rt.render('0.1.740', body))

    def test_long_release_continues_after_the_album(self):
        body = PICTURE_NOTE + long_note('Вторая', 3) + long_note('Третья', 4) + long_note('Четвёртая', 2) + COMPARE
        texts = rt.album_texts('0.1.740', body)
        self.check(texts)
        self.assertGreater(len(texts), 1)
        self.assertIn('<b>Видео в рассылках на сайте</b>', texts[0])
        self.assertNotIn('Обновить:', texts[0])
        self.assertEqual(Render.titles(self, texts), ['Видео в рассылках на сайте', 'Вторая', 'Третья', 'Четвёртая'])
        self.assertEqual(Render.bullets(self, texts), len(re.findall(r'(?m)^- ', body)))

    def test_update_line_is_not_left_alone(self):
        for size in range(6, 600, 6):
            body = PICTURE_NOTE + long_note('Вторая', 3, size) + COMPARE
            whole = rt.render('0.1.740', body)[0]
            if rt.visible(whole.rsplit('\n\n', 1)[0]) <= rt.CAPTION < rt.visible(whole):
                break
        else:
            self.fail('не нашлось текста без места для строки «Обновить»')
        texts = rt.album_texts('0.1.740', body)
        self.check(texts)
        self.assertEqual(len(texts), 2)
        self.assertIn('<b>Вторая</b>', texts[1])

    def test_first_note_longer_than_the_caption_is_split(self):
        body = long_note('Большая', 12) + long_note('Следом', 2) + COMPARE
        texts = rt.album_texts('0.1.740', body)
        self.check(texts)
        self.assertIn('<b>Большая</b>\n<blockquote expandable>• Пункт 0 ', texts[0])
        self.assertEqual(Render.bullets(self, texts), len(re.findall(r'(?m)^- ', body)))
        self.assertEqual(sorted(set(Render.titles(self, texts))), ['Большая', 'Следом'])

    def test_subheading_stays_with_its_item(self):
        body = (
            '## Видео в ленте\n\n' + ''.join('- Пункт ' + str(n) + ' ' + 'слово ' * 25 + '\n' for n in range(4))
            + '\n### Что меняется у установленных панелей\n\n- Миграция ' + 'слово ' * 70 + '\n\n'
            + '![Экран](https://example.com/a.jpg)\n\n' + COMPARE
        )
        texts = rt.album_texts('0.1.733', body)
        self.check(texts)
        self.assertEqual(len(texts), 2)
        self.assertNotIn('установленных панелей', texts[0])
        self.assertIn('<blockquote expandable><b>Что меняется у установленных панелей</b>\n• Миграция', texts[1])
        for text in texts:
            self.assertNotIn('<blockquote expandable>\n', text)
            self.assertNotIn('\n</blockquote>', text)
        self.assertEqual(Render.bullets(self, texts), 5)
        whole = PICTURE_NOTE.replace('\n\n![', '\n\n### Что меняется у установленных панелей\n\n- Ничего.\n\n![', 1) + COMPARE
        self.assertEqual(rt.album_texts('0.1.733', whole), rt.render('0.1.733', whole))

    def test_every_note_with_pictures(self):
        paths = sorted(path for path in glob.glob(os.path.join(ROOT, 'docs', 'changes', '*.md')) if not path.endswith('README.md'))
        for path in paths:
            body = note_body([path])
            texts = rt.album_texts('0.1.9', body)
            self.check(texts)
            self.assertEqual(Render.bullets(self, texts), len(re.findall(r'(?m)^- ', body)), path)
        body = note_body(paths) + COMPARE
        texts = rt.album_texts('0.1.9', body)
        self.check(texts)
        self.assertEqual(Render.bullets(self, texts), len(re.findall(r'(?m)^- ', body)))


def multipart(kind, data):
    message = email.parser.BytesParser(policy=email.policy.HTTP).parsebytes(b'Content-Type: ' + kind.encode() + b'\r\n\r\n' + data)
    payload, files = {}, {}
    for part in message.iter_parts():
        name = part.get_param('name', header='content-disposition')
        if part.get_filename():
            files[name] = (part.get_filename(), part.get_payload(decode=True))
        else:
            value = part.get_payload(decode=True).decode()
            payload[name] = json.loads(value) if name in ('media', 'message_thread_id') else value
    payload['files'] = files
    return payload


class Fake(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        self.server.downloads.append(self.path)
        data = self.server.images.get(self.path)
        self.send_response(200 if data is not None else 404)
        self.send_header('Content-Length', str(len(data or b'')))
        self.end_headers()
        self.wfile.write(data or b'')

    def do_POST(self):
        data = self.rfile.read(int(self.headers['Content-Length']))
        kind = self.headers['Content-Type']
        payload = multipart(kind, data) if kind.startswith('multipart/form-data') else json.loads(data)
        self.server.calls.append((self.path, payload))
        status, answer = self.server.answers.pop(0) if self.server.answers else (200, {'ok': True, 'result': {'message_id': 100 + len(self.server.calls)}})
        if status == 200 and self.path.endswith('/sendMediaGroup') and answer.get('ok'):
            answer = dict(answer, result=[{'message_id': 100 + len(self.server.calls) + n} for n in range(len(payload['media']))])
        data = json.dumps(answer).encode()
        self.send_response(status)
        self.send_header('Content-Type', 'application/json')
        self.send_header('Content-Length', str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def log_message(self, *args):
        pass


class Send(unittest.TestCase):
    def setUp(self):
        self.server = http.server.HTTPServer(('127.0.0.1', 0), Fake)
        self.server.calls, self.server.answers, self.server.images, self.server.downloads = [], [], {}, []
        threading.Thread(target=self.server.serve_forever, args=(0.05,), daemon=True).start()
        self.addCleanup(self.server.server_close)
        self.addCleanup(self.server.shutdown)
        folder = tempfile.mkdtemp(prefix='sn-release-telegram.')
        self.addCleanup(shutil.rmtree, folder)
        with open(os.path.join(folder, 'gh'), 'w', encoding='utf-8') as file:
            file.write(
                '#!/bin/sh\n'
                'echo "$*" >> "$0.calls"\n'
                'if [ "$1 $2 $4 $5 $6 $7" = "release view --json body --jq .body" ] && [ -f "$GH_SAMPLES/$3.md" ]; then\n'
                '  cat "$GH_SAMPLES/$3.md"\n'
                'else\n'
                '  echo "release not found" >&2; exit 1\n'
                'fi\n'
            )
        os.chmod(os.path.join(folder, 'gh'), 0o755)
        self.gh_calls = os.path.join(folder, 'gh.calls')
        self.env = {
            'PATH': folder + os.pathsep + os.environ['PATH'],
            'GH_SAMPLES': os.path.join(HERE, 'releases'),
            'TG_RELEASE_BOT_TOKEN': TOKEN,
            'TG_RELEASE_CHAT_ID': '-1001234567890',
            'TG_RELEASE_THREAD_ID': '153110',
        }
        self.sleep = mock.patch.object(rt.time, 'sleep').start()
        self.addCleanup(mock.patch.stopall)
        mock.patch.object(rt, 'API', 'http://127.0.0.1:%d' % self.server.server_port).start()

    def run_main(self, *args, **env):
        out = io.StringIO()
        with mock.patch.dict(os.environ, dict(self.env, **env)), contextlib.redirect_stdout(out):
            code = rt.main(list(args))
        self.assertNotIn(TOKEN, out.getvalue())
        self.assertNotIn('secret-token', out.getvalue())
        for path, _ in self.server.calls:
            self.assertIn(path.rsplit('/', 1)[-1], METHODS)
        return code, out.getvalue()

    def test_sends_release_to_topic(self):
        code, out = self.run_main('send', 'v0.1.448')
        self.assertEqual(code, 0, out)
        self.assertEqual(self.server.calls, [('/bot' + TOKEN + '/sendMessage', {
            'chat_id': '-1001234567890',
            'message_thread_id': 153110,
            'parse_mode': 'HTML',
            'link_preview_options': {'is_disabled': True},
            'text': rt.render('0.1.448', sample('v0.1.448'))[0],
        })])
        self.assertIn('v0.1.448: сообщение 1 из 1 отправлено, message_id 101', out)

    def test_tag_without_v(self):
        code, out = self.run_main('send', '0.1.448')
        self.assertEqual(code, 0, out)
        self.assertEqual(len(self.server.calls), 1)

    def test_long_release_is_sent_in_parts(self):
        code, out = self.run_main('send', 'v0.1.335')
        self.assertEqual(code, 0, out)
        self.assertEqual([payload['text'] for _, payload in self.server.calls], rt.render('0.1.335', sample('v0.1.335')))
        self.assertIn('сообщение 4 из 4 отправлено', out)

    def test_without_secrets_nothing_is_sent(self):
        code, out = self.run_main('send', 'v0.1.448', TG_RELEASE_BOT_TOKEN='')
        self.assertEqual(code, 0)
        self.assertEqual(self.server.calls, [])
        self.assertFalse(os.path.exists(self.gh_calls))
        self.assertNotIn('::warning', out)

    def test_without_thread_goes_to_the_chat(self):
        code, out = self.run_main('send', 'v0.1.448', TG_RELEASE_THREAD_ID='')
        self.assertEqual(code, 0, out)
        self.assertNotIn('message_thread_id', self.server.calls[0][1])

    def test_telegram_error_is_reported_without_token(self):
        self.server.answers = [(400, {'ok': False, 'error_code': 400, 'description': "Bad Request: can't parse entities: " + TOKEN})]
        code, out = self.run_main('send', 'v0.1.448')
        self.assertEqual(code, 1)
        self.assertEqual(len(self.server.calls), 1)
        self.assertIn("::warning title=Telegram::v0.1.448: сообщение 1 из 1 не отправлено: 400 Bad Request: can't parse entities: ***", out)

    def test_stops_after_failed_part(self):
        self.server.answers = [(200, {'ok': True, 'result': {'message_id': 7}}), (400, {'ok': False, 'error_code': 400, 'description': 'Bad Request: message is too long'})]
        code, out = self.run_main('send', 'v0.1.335')
        self.assertEqual(code, 1)
        self.assertEqual(len(self.server.calls), 2)
        self.assertIn('сообщение 2 из 4 не отправлено: 400 Bad Request: message is too long', out)

    def test_waits_when_telegram_asks(self):
        self.server.answers = [(429, {'ok': False, 'error_code': 429, 'description': 'Too Many Requests: retry after 3', 'parameters': {'retry_after': 3}})]
        code, out = self.run_main('send', 'v0.1.448')
        self.assertEqual(code, 0, out)
        self.assertEqual(len(self.server.calls), 2)
        self.sleep.assert_called_with(3)

    def test_no_connection(self):
        mock.patch.object(rt, 'API', 'http://127.0.0.1:1').start()
        code, out = self.run_main('send', 'v0.1.448')
        self.assertEqual(code, 1)
        self.assertEqual(self.sleep.call_count, 3)
        self.assertIn('::warning title=Telegram::v0.1.448: сообщение 1 из 1 не отправлено: нет связи с Telegram', out)

    def test_unknown_release(self):
        code, out = self.run_main('send', 'v0.1.999')
        self.assertEqual(code, 1)
        self.assertEqual(self.server.calls, [])
        self.assertIn('::warning title=Telegram::релиз v0.1.999 не прочитан: release not found', out)

    def test_bad_tag(self):
        code, out = self.run_main('send', 'main; rm -rf /')
        self.assertEqual(code, 1)
        self.assertFalse(os.path.exists(self.gh_calls))
        self.assertIn('нужен тег релиза вида v0.1.123', out)

    def test_show_prints_without_sending(self):
        code, out = self.run_main('show', 'v0.1.335')
        self.assertEqual(code, 0)
        self.assertEqual(self.server.calls, [])
        self.assertEqual(out.count('--- сообщение '), 4)


    def album_release(self, urls, extra=''):
        folder = tempfile.mkdtemp(prefix='sn-release-album.')
        self.addCleanup(shutil.rmtree, folder)
        base = 'http://127.0.0.1:%d' % self.server.server_port
        lines = ''.join('![Картинка ' + str(n) + '](' + (url if '://' in url or url.startswith('media/') else base + url) + ')\n' for n, url in enumerate(urls, 1))
        body = '## С картинками\n\n- Первый пункт.\n- Второй пункт.\n\n' + lines + '\n' + extra + COMPARE
        with open(os.path.join(folder, 'v0.1.740.md'), 'w', encoding='utf-8') as file:
            file.write(body)
        return body, {'GH_SAMPLES': folder}

    def test_album_with_caption(self):
        pictures = {'/m/a-1.jpg': jpeg(1600, 1000, 900), '/m/a-2.jpg': jpeg(1600, 1000, 700), '/m/a-3.png': png(780, 1688)}
        self.server.images.update(pictures)
        body, env = self.album_release(list(pictures))
        code, out = self.run_main('send', 'v0.1.740', **env)
        self.assertEqual(code, 0, out)
        self.assertEqual(len(self.server.calls), 1)
        path, payload = self.server.calls[0]
        self.assertEqual(path, '/bot' + TOKEN + '/sendMediaGroup')
        caption = rt.album_texts('0.1.740', body)
        self.assertEqual(len(caption), 1)
        self.assertEqual(payload['chat_id'], '-1001234567890')
        self.assertEqual(payload['message_thread_id'], 153110)
        self.assertEqual(payload['media'], [
            {'type': 'photo', 'media': 'attach://photo0', 'caption': caption[0], 'parse_mode': 'HTML'},
            {'type': 'photo', 'media': 'attach://photo1'},
            {'type': 'photo', 'media': 'attach://photo2'},
        ])
        self.assertEqual(payload['files'], {
            'photo0': ('photo0.jpg', pictures['/m/a-1.jpg']),
            'photo1': ('photo1.jpg', pictures['/m/a-2.jpg']),
            'photo2': ('photo2.png', pictures['/m/a-3.png']),
        })
        self.assertIn('Обновить:', caption[0])
        self.assertNotIn('a-1.jpg', caption[0])
        self.assertIn('v0.1.740: картинки с подписью отправлены (3), message_id 101', out)
        self.assertNotIn('::warning', out)

    def test_one_picture_goes_as_a_photo(self):
        self.server.images['/m/a-1.jpg'] = jpeg(1200, 800)
        body, env = self.album_release(['/m/a-1.jpg'])
        code, out = self.run_main('send', 'v0.1.740', **env)
        self.assertEqual(code, 0, out)
        path, payload = self.server.calls[0]
        self.assertEqual(path, '/bot' + TOKEN + '/sendPhoto')
        self.assertEqual(payload['photo'], 'attach://photo0')
        self.assertEqual(payload['caption'], rt.album_texts('0.1.740', body)[0])
        self.assertEqual(payload['parse_mode'], 'HTML')
        self.assertEqual(payload['message_thread_id'], 153110)
        self.assertEqual(len(self.server.calls), 1)

    def test_long_text_follows_the_album(self):
        self.server.images.update({'/m/a-1.jpg': jpeg(100, 100), '/m/a-2.jpg': jpeg(100, 100)})
        body, env = self.album_release(['/m/a-1.jpg', '/m/a-2.jpg'], long_note('Вторая', 6) + long_note('Третья', 6))
        code, out = self.run_main('send', 'v0.1.740', **env)
        self.assertEqual(code, 0, out)
        texts = rt.album_texts('0.1.740', body)
        self.assertGreater(len(texts), 1)
        self.assertEqual([path.rsplit('/', 1)[-1] for path, _ in self.server.calls], ['sendMediaGroup'] + ['sendMessage'] * (len(texts) - 1))
        self.assertEqual(self.server.calls[0][1]['media'][0]['caption'], texts[0])
        self.assertEqual([payload['text'] for _, payload in self.server.calls[1:]], texts[1:])
        self.assertEqual(self.server.calls[1][1]['message_thread_id'], 153110)

    def test_broken_picture_is_skipped(self):
        self.server.images.update({'/m/a-1.jpg': jpeg(100, 100), '/m/a-3.jpg': b'<html>not a picture</html>'})
        body, env = self.album_release(['/m/a-1.jpg', '/m/a-2.jpg', '/m/a-3.jpg', 'media/a-4.jpg'])
        code, out = self.run_main('send', 'v0.1.740', **env)
        self.assertEqual(code, 0, out)
        self.assertEqual(len(self.server.calls), 1)
        path, payload = self.server.calls[0]
        self.assertEqual(path, '/bot' + TOKEN + '/sendPhoto')
        self.assertIn('/m/a-2.jpg пропущена: Not Found', out)
        self.assertIn('/m/a-3.jpg пропущена: не JPEG и не PNG', out)
        self.assertIn('media/a-4.jpg пропущена: нужен адрес http(s)', out)
        self.assertEqual(self.server.downloads.count('/m/a-2.jpg'), 1)

    def test_text_goes_when_no_picture_loads(self):
        body, env = self.album_release(['/m/missing.jpg'])
        code, out = self.run_main('send', 'v0.1.740', **env)
        self.assertEqual(code, 0, out)
        self.assertEqual([payload['text'] for _, payload in self.server.calls], rt.render('0.1.740', body))
        self.assertIn('::warning title=Telegram::v0.1.740: картинка', out)

    def test_text_goes_when_telegram_rejects_the_album(self):
        self.server.images.update({'/m/a-1.jpg': jpeg(100, 100), '/m/a-2.jpg': jpeg(100, 100)})
        self.server.answers = [(400, {'ok': False, 'error_code': 400, 'description': 'Bad Request: IMAGE_PROCESS_FAILED ' + TOKEN})]
        body, env = self.album_release(['/m/a-1.jpg', '/m/a-2.jpg'])
        code, out = self.run_main('send', 'v0.1.740', **env)
        self.assertEqual(code, 0, out)
        self.assertEqual([path.rsplit('/', 1)[-1] for path, _ in self.server.calls], ['sendMediaGroup', 'sendMessage'])
        self.assertEqual(self.server.calls[1][1]['text'], rt.render('0.1.740', body)[0])
        self.assertIn('::warning title=Telegram::v0.1.740: альбом не отправлен, уходит только текст: 400 Bad Request: IMAGE_PROCESS_FAILED ***', out)

    def test_album_takes_ten_pictures(self):
        urls = ['/m/p-%d.jpg' % n for n in range(12)]
        self.server.images.update({url: jpeg(100, 100) for url in urls})
        body, env = self.album_release(urls)
        code, out = self.run_main('send', 'v0.1.740', **env)
        self.assertEqual(code, 0, out)
        self.assertEqual(len(self.server.calls[0][1]['media']), 10)
        self.assertEqual(self.server.downloads, urls[:10])
        self.assertIn('в альбоме 10 картинок из 12, остальные видны на странице выпуска', out)
        self.assertIn('/m/p-11.jpg', out)

    def test_show_lists_pictures_and_caption(self):
        body, env = self.album_release(['/m/a-1.jpg', '/m/a-2.jpg'], long_note('Вторая', 6) + long_note('Третья', 6))
        code, out = self.run_main('show', 'v0.1.740', **env)
        self.assertEqual(code, 0, out)
        self.assertEqual(self.server.calls, [])
        self.assertEqual(self.server.downloads, [])
        self.assertIn('--- альбом, 2 из 2 картинок ---\n1. Картинка 1 — http://127.0.0.1:', out)
        self.assertIn('--- подпись к альбому, ', out)
        self.assertEqual(out.count('--- сообщение '), len(rt.album_texts('0.1.740', body)) - 1)


class Media(unittest.TestCase):
    def setUp(self):
        self.root = tempfile.mkdtemp(prefix='sn-changes-media.')
        self.addCleanup(shutil.rmtree, self.root)
        os.makedirs(os.path.join(self.root, 'docs', 'changes', 'media'))

    def note(self, name, text):
        with open(os.path.join(self.root, 'docs', 'changes', name), 'w', encoding='utf-8') as file:
            file.write(text)

    def picture(self, name, data):
        with open(os.path.join(self.root, 'docs', 'changes', 'media', name), 'wb') as file:
            file.write(data)

    def test_repository_pictures(self):
        self.assertEqual(changes_media.problems(ROOT), [])

    def test_good_pictures(self):
        self.note('2026-12-18-a.md', '# А\n\n- Пункт.\n\n![Экран](media/2026-12-18-a-1.jpg)\n![Телефон](media/2026-12-18-a-2.png)\n')
        self.picture('2026-12-18-a-1.jpg', jpeg(1600, 1000, 150 * 1024))
        self.picture('2026-12-18-a-2.png', png(780, 1688))
        self.note('README.md', '![Пример](media/none.jpg)\n')
        self.assertEqual(changes_media.problems(self.root), [])

    def test_bad_pictures(self):
        self.note('2026-12-18-a.md', (
            '# А\n\n- Пункт с ![картинкой](media/x.jpg) внутри.\n\n'
            '![Раз](media/a-1.jpg) ![Два](media/a-2.jpg)\n![Три](media/a-3.jpg)\n![Четыре](media/a-4.jpg)\n'
            '![](media/a-5.jpg)\n![Чужая](https://example.com/a.jpg)\n![Папка](media/sub/a.jpg)\n![Нет](media/missing.jpg)\n'
        ))
        self.picture('a-1.jpg', jpeg(1700, 1000))
        self.picture('a-2.jpg', jpeg(800, 600, 201 * 1024))
        self.picture('a-3.jpg', png(800, 600))
        self.picture('a-4.jpg', b'GIF89a' + bytes(20))
        self.picture('a-5.jpg', jpeg(100, 2500))
        self.picture('lonely.jpg', jpeg(100, 100))
        found = changes_media.problems(self.root)
        expected = [
            '2026-12-18-a.md: картинка не на отдельной строке',
            '2026-12-18-a.md: у картинки media/a-5.jpg нет подписи',
            '2026-12-18-a.md: картинка https://example.com/a.jpg должна лежать в media/',
            '2026-12-18-a.md: картинка media/sub/a.jpg должна лежать в media/',
            '2026-12-18-a.md: нет файла media/missing.jpg',
            '2026-12-18-a.md: 8 картинок, можно не больше 3',
            'media/a-1.jpg: ширина 1700 px, можно до 1600',
            'media/a-2.jpg: 201 КБ, можно до 200',
            'media/a-3.jpg: внутри PNG, а расширение .jpg',
            'media/a-4.jpg: не JPEG и не PNG',
            'media/a-5.jpg: 100×2500 px, Telegram не примет такие пропорции',
            'media/lonely.jpg: на картинку не ссылается ни одна заметка',
        ]
        for line in expected:
            self.assertTrue(any(problem.startswith(line) for problem in found), line + '\n' + '\n'.join(found))
        self.assertEqual(len(found), len(expected), '\n'.join(found))


if __name__ == '__main__':
    unittest.main()
