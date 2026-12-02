import { test } from 'node:test';
import assert from 'node:assert/strict';
import { accessCode } from './accessCode.ts';

const CODE = 'SN-7K4M-Q2XD-9HPA-RT6W-ZC3B';

test('код доступа приводится к одному виду', () => {
  for (const raw of ['sn-7k4m-q2xd-9hpa-rt6w-zc3b', ' SN 7K4M Q2XD 9HPA RT6W ZC3B ', 'SN7K4MQ2XD9HPART6WZC3B', 'SN-7K4M-Q2XD-9HPA-RT6W-ZC3B ']) {
    assert.equal(accessCode(raw), CODE, raw);
  }
});

test('чужие строки кодом не считаются', () => {
  for (const raw of ['', 'SN-1234', 'SN-OOOO-OOOO-OOOO-OOOO-OOOO', 'SN-IIII-LLLL-UUUU-0000-0000', 'XX-7K4M-Q2XD-9HPA-RT6W-ZC3B', `${CODE}-1`, 'SN-１２３４-１２３４-１２３４-１２３４-１２３４']) {
    assert.equal(accessCode(raw), null, raw);
  }
});
