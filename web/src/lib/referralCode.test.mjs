import assert from 'node:assert/strict';
import test from 'node:test';
import { REFERRAL_CODE_MAX, REFERRAL_CODE_MIN, cleanReferralCode } from './referralCode.ts';

test('код приглашения длиннее 16 знаков принимается с сайта', () => {
  assert.equal(cleanReferralCode('PARTNER1234567890'), 'PARTNER1234567890');
  assert.equal(cleanReferralCode(' partner1234567890 '), 'PARTNER1234567890');
  assert.equal(cleanReferralCode('P'.repeat(REFERRAL_CODE_MAX)), 'P'.repeat(REFERRAL_CODE_MAX));
  assert.equal(cleanReferralCode('K7M2'), 'K7M2');
});

test('код из ссылки старой панели принимается без дефиса', () => {
  assert.equal(cleanReferralCode('REF-1A2B3C'), 'REF1A2B3C');
  assert.equal(cleanReferralCode('ref_1a2b3c'), 'REF1A2B3C');
});

test('код приглашения вне правила не принимается', () => {
  assert.equal(REFERRAL_CODE_MIN, 4);
  assert.equal(cleanReferralCode('P'.repeat(REFERRAL_CODE_MAX + 1)), null);
  assert.equal(cleanReferralCode('ABC'), null);
  assert.equal(cleanReferralCode('AB-C'), null);
  assert.equal(cleanReferralCode('AB.CD'), null);
  assert.equal(cleanReferralCode('ЛЕТО2026'), null);
  assert.equal(cleanReferralCode('straße12'), null);
  assert.equal(cleanReferralCode(''), null);
  assert.equal(cleanReferralCode(null), null);
  assert.equal(cleanReferralCode(17), null);
});
