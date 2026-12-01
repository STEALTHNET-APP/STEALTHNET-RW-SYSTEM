import contextlib
import glob
import html.parser
import http.server
import io
import json
import os
import re
import shutil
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

ALLOWED = {'b': set(), 'code': set(), 'a': {'href'}, 'blockquote': {'expandable'}}
REPO = 'https://github.com/STEALTHNET-APP/STEALTHNET-RW-SYSTEM'
UPDATE = 'Обновить: «Настройки → Обновления» или <code>sudo stealthnet update</code>'
TOKEN = '123456:secret-token'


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


class Fake(http.server.BaseHTTPRequestHandler):
    def do_POST(self):
        payload = json.loads(self.rfile.read(int(self.headers['Content-Length'])))
        self.server.calls.append((self.path, payload))
        status, answer = self.server.answers.pop(0) if self.server.answers else (200, {'ok': True, 'result': {'message_id': 100 + len(self.server.calls)}})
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
        self.server.calls, self.server.answers = [], []
        threading.Thread(target=self.server.serve_forever, args=(0.05,), daemon=True).start()
        self.addCleanup(self.server.server_close)
        self.addCleanup(self.server.shutdown)
        folder = tempfile.mkdtemp(prefix='sn-release-telegram.')
        self.addCleanup(shutil.rmtree, folder)
        with open(os.path.join(folder, 'gh'), 'w', encoding='utf-8') as file:
            file.write(
                '#!/bin/sh\n'
                'echo "$*" >> "$0.calls"\n'
                'case "$*" in\n'
                '  "release view v0.1.335 --json body --jq .body"|"release view v0.1.448 --json body --jq .body") cat "$GH_SAMPLES/$3.md" ;;\n'
                '  *) echo "release not found" >&2; exit 1 ;;\n'
                'esac\n'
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


if __name__ == '__main__':
    unittest.main()
