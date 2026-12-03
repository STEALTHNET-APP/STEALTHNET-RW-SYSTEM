import assert from 'node:assert/strict';
import { test } from 'node:test';
import { parseDomain } from './linkDomain.ts';

test('домен ссылки приводится к виду Remnawave', () => {
  assert.deepEqual(parseDomain(''), { value: null, problem: null });
  assert.deepEqual(parseDomain('   '), { value: null, problem: null });
  assert.equal(parseDomain('Sub2.Example.com').value, 'sub2.example.com');
  assert.equal(parseDomain('https://Sub2.Example.com/').value, 'sub2.example.com');
  assert.equal(parseDomain('HTTPS://sub2.example.com/Path/x').value, 'sub2.example.com/Path/x');
  assert.equal(parseDomain('sub2.example.com:08443/s').value, 'sub2.example.com:8443/s');
  assert.equal(parseDomain('xn--d1acufc.xn--p1ai').value, 'xn--d1acufc.xn--p1ai');
});

test('неверный домен ссылки объясняется по-русски', () => {
  assert.match(parseDomain('http://sub2.example.com').problem, /https/);
  assert.match(parseDomain('ftp://sub2.example.com').problem, /например/);
  for (const bad of ['localhost', 'sub2.example.123', '-a.example.com', 'a-.example.com', 'sub 2.example.com', 'суб.example.com', 'a..example.com']) {
    assert.ok(parseDomain(bad).problem, bad);
  }
  assert.match(parseDomain('sub2.example.com:0').problem, /Порт/);
  assert.match(parseDomain('sub2.example.com:70000').problem, /Порт/);
  assert.match(parseDomain('sub2.example.com:').problem, /Порт/);
  assert.match(parseDomain('sub2.example.com/a b').problem, /пути/);
  assert.match(parseDomain('sub2.example.com/../x').problem, /пути/);
  assert.match(parseDomain('sub2.example.com//x').problem, /пути/);
  assert.match(parseDomain(`${'a'.repeat(200)}.com`).problem, /200/);
});
