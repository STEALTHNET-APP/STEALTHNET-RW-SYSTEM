import { test } from 'node:test';
import assert from 'node:assert/strict';
import { REF_COOKIE, SEEN_COOKIE, UTM_COOKIE, cookieValue, droppedCookie } from './siteCookies.ts';
import { tagsFrom } from './utmTags.ts';
import { cleanReferralCode } from './referralCode.ts';

test('куки своего сайта читаются по имени целиком, со знаками равенства внутри', () => {
  const jar = `theme=dark; ${REF_COOKIE}=ABC123; ${UTM_COOKIE}=utm_source=vk&utm_campaign=zima; ${SEEN_COOKIE}=1`;
  assert.equal(cookieValue(jar, REF_COOKIE), 'ABC123');
  assert.equal(cookieValue(jar, UTM_COOKIE), 'utm_source=vk&utm_campaign=zima');
  assert.equal(cookieValue(jar, SEEN_COOKIE), '1');
  assert.equal(cookieValue(jar, 'sn_utm_'), null);
  assert.equal(cookieValue(`x${REF_COOKIE}=1`, REF_COOKIE), null);
  assert.equal(cookieValue(`${REF_COOKIE}=`, REF_COOKIE), null);
  assert.equal(cookieValue('', REF_COOKIE), null);
});

test('из кук берутся только допустимые код и метки', () => {
  assert.deepEqual(tagsFrom(cookieValue(`${UTM_COOKIE}=utm_source=vk&utm_campaign=zima`, UTM_COOKIE)), { source: 'vk', campaign: 'zima' });
  assert.equal(tagsFrom(cookieValue(`${UTM_COOKIE}=utm_source=<b>`, UTM_COOKIE)), null);
  assert.equal(cleanReferralCode(cookieValue(`${REF_COOKIE}=abc123`, REF_COOKIE)), 'ABC123');
  assert.equal(cleanReferralCode(cookieValue(`${REF_COOKIE}=<script>`, REF_COOKIE)), null);
});

test('кука стирается с тем же путём', () => {
  assert.equal(droppedCookie(REF_COOKIE), 'sn_ref=; Path=/; Max-Age=0; SameSite=Lax');
});
