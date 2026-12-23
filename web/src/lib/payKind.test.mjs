import assert from 'node:assert/strict';
import test from 'node:test';
import { payKind } from './payKind.ts';

const kind = (provider, method = null, currency = 'RUB') => payKind({ provider, method, kind: 'external' }, currency);

test('значок зависит от способа, а не от сервиса', () => {
  for (const provider of ['cardlink', 'yookassa', 'platega', 'antilopay', 'freekassa']) {
    assert.equal(kind(provider, 'sbp'), 'transfer');
    assert.equal(kind(provider, provider === 'yookassa' ? 'bank_card' : 'card'), 'card');
    assert.equal(kind(provider, 'page'), 'all');
  }
  assert.equal(kind('payhot', 'applepay'), 'phone');
  assert.equal(kind('yoomoney', 'wallet'), 'wallet');
  assert.equal(kind('anore', 'yoomoney'), 'wallet');
  assert.equal(kind('anore', 'crypto'), 'crypto');
  assert.equal(kind('anore', 'page'), 'all');
  assert.equal(kind('antilopay', 'erip'), 'bill');
  assert.equal(kind('platega', 'subscription'), 'transfer');
  assert.equal(kind('lava', 'subscription'), 'card');
});

test('без отдельного способа значок берётся по сервису и валюте', () => {
  assert.equal(kind('cardlink'), 'card');
  assert.equal(kind('cardlink', null, 'USD'), 'card');
  assert.equal(kind('anore'), 'transfer');
  assert.equal(kind('anore', null, 'USD'), 'card');
  assert.equal(kind('payhot', null, 'USD'), 'card');
  assert.equal(kind('cispay', null, 'USD'), 'crypto');
  assert.equal(kind('cispay'), 'card');
  for (const provider of ['cryptopay', 'heleket', 'cryptomus', 'hotpay', 'gram', 'nano']) {
    assert.equal(kind(provider), 'crypto');
  }
  for (const method of ['page', 'usdt_trc20', 'btc', 'ton', 'ltc']) {
    assert.equal(kind('heleket', method), 'crypto');
  }
  assert.equal(kind('новый'), 'card');
});

test('баланс и звёзды; своё название от оператора значок не меняет', () => {
  assert.equal(payKind({ provider: 'balance', kind: 'balance' }), 'balance');
  assert.equal(payKind({ provider: 'stars', kind: 'stars' }), 'star');
  assert.equal(payKind({ provider: 'heleket', method: 'btc', kind: 'external', title: 'Карта' }), 'crypto');
});
